// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::browser::Browser;
use crate::schedule::{Hosts, Outcome};
use cloudflare_skip::{Clearance, Error, Session, with_clearance};
use encoding_rs::WINDOWS_1252;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use hickory_resolver::TokioResolver;
use hickory_resolver::config::ServerOrderingStrategy;
use hickory_resolver::config::{NameServerConfig, ResolverConfig, ResolverOpts};
use hickory_resolver::net::runtime::TokioRuntimeProvider;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderName, LAST_MODIFIED, LOCATION, RETRY_AFTER, SERVER};
use reqwest::{Client, Response, Url};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub const AGENT: &str = concat!(
    "shelf-crawler/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/shelf-books/crawler)"
);
const MIN_DELAY: Duration = Duration::from_secs(1);
const ROBOTS_FRESH: Duration = Duration::from_secs(86_400);
const ROBOTS_RETRY: Duration = Duration::from_secs(3600);
const ROBOTS_UNREACHABLE: Duration = Duration::from_secs(60);
const MAX_DELAY: Duration = Duration::from_secs(30);
const FRESH: i64 = 7 * 86400;
const REMOVE_AFTER: i64 = FRESH + 3600;
const MAX_BYTES: usize = 4 << 20;
const THIN_PAGE: usize = 600;
const RESOLVERS_USED: usize = 6;
const ATTEMPTS: usize = 3;
const PAGES_IN_MEMORY: usize = 32;
const GOODREADS: &str = "https://www.goodreads.com";
const RENDER_FOR: Duration = Duration::from_secs(3600);
const BROWSER_IDLE: Duration = Duration::from_secs(300);
const PRAGMAS: &str = "
PRAGMA busy_timeout = 10000;
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA journal_size_limit = 134217728;
";

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Robots {
    pub disallowed: Vec<String>,
    pub allowed: Vec<String>,
    pub delay: Duration,
}

struct Cached {
    compressed: Vec<u8>,
    modified: String,
    fetched: i64,
}

impl Cached {
    fn text(&self) -> Option<String> {
        let mut body = String::new();
        let mut decoder = GzDecoder::new(self.compressed.as_slice());
        decoder.read_to_string(&mut body).ok()?;
        Some(body)
    }

    fn fresh(&self) -> bool {
        now() - self.fetched < FRESH
    }

    fn misread(&self) -> bool {
        self.text()
            .is_none_or(|text| text.contains(char::REPLACEMENT_CHARACTER))
    }
}

enum Fetched {
    Page(String),
    Missing,
    Slowed(Option<Duration>),
    Failed,
}

pub struct Body {
    text: String,
    _permit: OwnedSemaphorePermit,
}

impl std::ops::Deref for Body {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

pub struct Fetcher {
    client: Client,
    hosts: Hosts,
    pages: Arc<Semaphore>,
    robots: Mutex<HashMap<String, (Robots, Instant)>>,
    cache: Mutex<Connection>,
    browser_program: String,
    browser: Mutex<Option<(Arc<Browser>, Instant)>>,
    rendered_until: Mutex<HashMap<String, Instant>>,
    goodreads_build: Mutex<Option<String>>,
    clearances: Clearances,
}

pub fn open_database(path: &str) -> rusqlite::Result<Connection> {
    let mut connection = Connection::open(path)?;
    connection.set_transaction_behavior(TransactionBehavior::Immediate);
    connection.execute_batch(PRAGMAS)?;
    Ok(connection)
}

pub fn now() -> i64 {
    let elapsed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    elapsed.map_or(0, |time| time.as_secs() as i64)
}

pub fn section(url: &str) -> String {
    let Ok(parsed) = Url::parse(url) else {
        return String::new();
    };
    let first = parsed.path().split('/').find(|part| !part.is_empty());
    format!(
        "{}/{}",
        parsed.host_str().unwrap_or_default(),
        first.unwrap_or_default()
    )
}

pub fn host(url: &str) -> String {
    let parsed = Url::parse(url).ok();
    parsed
        .and_then(|url| url.host_str().map(String::from))
        .unwrap_or_default()
}

pub fn fetchable(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let public_name = |name: &str| {
        name.contains('.')
            && ![".local", ".internal", ".localhost", ".lan", ".home"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
    };
    matches!(parsed.scheme(), "https" | "http")
        && parsed.port().is_none()
        && matches!(parsed.host(), Some(url::Host::Domain(name)) if public_name(name))
}

pub fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            let [first, second, ..] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_documentation()
                || ip.is_unspecified()
                || ip.is_multicast()
                || first == 0
                || first >= 240
                || (first == 100 && (64..128).contains(&second)))
        }
        IpAddr::V6(ip) => {
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return is_public(IpAddr::V4(mapped));
            }
            let first = ip.segments()[0];
            !(ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
                || first == 0x2001 && ip.segments()[1] == 0xdb8)
        }
    }
}

pub fn resolver_addresses(text: &str) -> Vec<IpAddr> {
    let lines = text
        .lines()
        .map(|line| line.split('#').next().unwrap_or("").trim());
    lines.filter_map(|line| line.parse().ok()).collect()
}

struct PublicResolver {
    resolver: Option<TokioResolver>,
}

impl PublicResolver {
    fn new(resolvers_file: &str) -> PublicResolver {
        if resolvers_file.is_empty() {
            return PublicResolver { resolver: None };
        }
        let text = std::fs::read_to_string(resolvers_file).expect("read resolvers file");
        let mut addresses = resolver_addresses(&text);
        assert!(
            !addresses.is_empty(),
            "no resolver addresses in {resolvers_file}"
        );
        let start = std::process::id() as usize % addresses.len();
        addresses.rotate_left(start);
        let servers = addresses.into_iter().take(RESOLVERS_USED);
        let config = ResolverConfig::from_name_servers(
            servers.map(NameServerConfig::udp_and_tcp).collect(),
        );
        let mut options = ResolverOpts::default();
        options.server_ordering_strategy = ServerOrderingStrategy::RoundRobin;
        options.try_tcp_on_error = true;
        options.cache_size = 4096;
        options.negative_min_ttl = Some(Duration::from_secs(300));
        let builder =
            TokioResolver::builder_with_config(config, TokioRuntimeProvider::default());
        let resolver = builder.with_options(options).build().expect("dns resolver");
        PublicResolver {
            resolver: Some(resolver),
        }
    }

    async fn lookup(&self, name: &str) -> std::io::Result<Vec<IpAddr>> {
        let Some(resolver) = &self.resolver else {
            let found = tokio::net::lookup_host((name, 0)).await?;
            return Ok(found.map(|address| address.ip()).collect());
        };
        let found = resolver
            .lookup_ip(name)
            .await
            .map_err(std::io::Error::other)?;
        Ok(found.iter().collect())
    }
}

impl Resolve for PublicResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let resolver = PublicResolver {
            resolver: self.resolver.clone(),
        };
        Box::pin(async move {
            let found = resolver.lookup(name.as_str()).await?;
            let public: Vec<SocketAddr> = found
                .into_iter()
                .filter(|address| is_public(*address))
                .map(|address| SocketAddr::new(address, 0))
                .collect();
            if public.is_empty() {
                return Err("no public address".into());
            }
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

impl Fetcher {
    pub fn new(database: &str, browser_program: &str, resolvers_file: &str) -> Fetcher {
        let client = Client::builder()
            .user_agent(AGENT)
            .dns_resolver(Arc::new(PublicResolver::new(resolvers_file)))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(2)
            .tcp_keepalive(Duration::from_secs(60))
            .http2_adaptive_window(true)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                let safe = fetchable(attempt.url().as_str());
                let from = attempt.previous().last().map_or("", Url::path);
                let found = from.starts_with("/book/isbn/");
                if safe && !found && attempt.previous().len() < 5 {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .build()
            .expect("http client");
        let cache = open_database(database).expect("open database");
        cache
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS pages (
                    url TEXT PRIMARY KEY, body BLOB NOT NULL, etag TEXT NOT NULL,
                    modified TEXT NOT NULL, fetched INTEGER NOT NULL);",
            )
            .expect("pages table");
        Fetcher {
            client: client.clone(),
            hosts: Hosts::default(),
            pages: Arc::new(Semaphore::new(PAGES_IN_MEMORY)),
            robots: Mutex::default(),
            cache: Mutex::new(cache),
            browser_program: browser_program.into(),
            browser: Mutex::default(),
            rendered_until: Mutex::default(),
            goodreads_build: Mutex::default(),
            clearances: Clearances::new(database, browser_program, client),
        }
    }

    pub fn modified(&self, url: &str) -> String {
        let modified = self.cached(url).map(|cached| cached.modified);
        let modified = modified.filter(|modified| !modified.is_empty());
        modified.map_or_else(String::new, |modified| {
            crate::sites::fields::date(&modified)
        })
    }

    pub fn served(&self) -> Vec<(String, u64, usize)> {
        self.hosts.served()
    }

    pub fn busy(&self, url: &str) -> bool {
        if !self.hosts.busy(&host(url)) {
            return false;
        }
        !self.cached(url).is_some_and(|cached| cached.fresh())
    }

    pub async fn plain(&self, url: &str) -> Option<String> {
        read_body(self.client.get(url).send().await.ok()?).await
    }

    pub async fn get(&self, url: &str) -> Option<Body> {
        if !fetchable(url) {
            return None;
        }
        if let Some(cached) = self.cached(url).filter(Cached::fresh) {
            let permit = self.pages.clone().acquire_owned().await.ok()?;
            let text = cached.text()?;
            return Some(Body {
                text,
                _permit: permit,
            });
        }
        let host = host(url);
        for _ in 0..ATTEMPTS {
            let mut turn = self.hosts.turn(&host, MIN_DELAY).await?;
            let robots = self.robots(url).await;
            let delay = robots.delay.max(self.clearances.delay(&host));
            turn.delay = delay.clamp(MIN_DELAY, MAX_DELAY);
            if !allowed(&robots, url) {
                turn.done(Outcome::Done);
                return None;
            }
            let permit = self.pages.clone().acquire_owned().await.ok()?;
            let outcome = match self.fetch(url, &robots).await {
                Fetched::Page(text) => {
                    turn.done(Outcome::Done);
                    return Some(Body {
                        text,
                        _permit: permit,
                    });
                }
                Fetched::Slowed(retry_after) => {
                    eprintln!("slowed by {host}, retry after {retry_after:?}");
                    turn.done(Outcome::Slowed(retry_after));
                    continue;
                }
                Fetched::Missing => Outcome::Done,
                Fetched::Failed => Outcome::Failed,
            };
            turn.done(outcome);
            return None;
        }
        None
    }

    async fn fetch(&self, url: &str, robots: &Robots) -> Fetched {
        let page = match self.goodreads_page(url).await {
            Ok(page) => page,
            Err(fetched) => return fetched,
        };
        if let Some(body) = self.goodreads_data(&page, robots).await {
            self.store(url, &body, "");
            return Fetched::Page(body);
        }
        let fetched = self.fetch_page(&page, url).await;
        if let Fetched::Page(body) = &fetched
            && let Some(build) = goodreads_build(&page, body)
        {
            *self.goodreads_build.lock().unwrap() = Some(build);
        }
        fetched
    }

    async fn goodreads_page(&self, url: &str) -> Result<String, Fetched> {
        let lookups = format!("{GOODREADS}/book/isbn/");
        if !url.starts_with(&lookups) || self.needs_rendering(&lookups) {
            return Ok(url.into());
        }
        let Ok(response) = self.client.get(url).send().await else {
            return Err(Fetched::Failed);
        };
        let page = response.headers().get(LOCATION);
        let page = page.and_then(|page| page.to_str().ok()).unwrap_or_default();
        match response.status().as_u16() {
            301 if goodreads_book(page).is_some() => Ok(page.into()),
            301 | 404 => Err(Fetched::Missing),
            429 => Err(Fetched::Slowed(None)),
            _ => {
                self.render_for_a_while(lookups);
                Ok(url.into())
            }
        }
    }

    async fn goodreads_data(&self, page: &str, robots: &Robots) -> Option<String> {
        let book = goodreads_book(page)?;
        let build = self.goodreads_build.lock().unwrap().clone()?;
        let address = format!(
            "{GOODREADS}/_next/data/{build}/book/show/{book}.json?book_id={book}"
        );
        let section = section(&address);
        if self.needs_rendering(&section) || !allowed(robots, &address) {
            return None;
        }
        let response = self.client.get(address).send().await.ok()?;
        match response.status().as_u16() {
            200 => {}
            404 => return self.goodreads_build.lock().unwrap().take().and(None),
            _ => {
                self.render_for_a_while(section);
                return None;
            }
        }
        let body = read_text(response).await?;
        body.contains("apolloState").then_some(body)
    }

    async fn fetch_page(&self, url: &str, stored_as: &str) -> Fetched {
        let section = section(url);
        if self.needs_rendering(&section) {
            let Some(body) = self.rendered(url).await.filter(|body| !thin(body)) else {
                return Fetched::Failed;
            };
            self.store(stored_as, &body, "");
            return Fetched::Page(body);
        }
        if self.clearances.protects(&host(url)) {
            let Some(body) = self.clearances.get(url).await else {
                return Fetched::Missing;
            };
            self.store(stored_as, &body, "");
            return Fetched::Page(body);
        }
        let response = self.client.get(url).send().await.ok();
        let status = response
            .as_ref()
            .map_or(0, |response| response.status().as_u16());
        let header = |name| {
            let value = response
                .as_ref()
                .and_then(|response| response.headers().get(name));
            let value = value.and_then(|value| value.to_str().ok());
            value.unwrap_or_default().to_string()
        };
        let modified = header(LAST_MODIFIED);
        let mitigated = header(HeaderName::from_static("cf-mitigated"));
        let server = header(SERVER);
        let retry_after = header(RETRY_AFTER).parse().ok().map(Duration::from_secs);
        match status {
            404 | 410 => return Fetched::Missing,
            429 => return Fetched::Slowed(retry_after),
            _ => {}
        }
        let body = match response {
            Some(response) => read_text(response).await,
            None => None,
        };
        let text = body.as_deref().unwrap_or_default();
        if cloudflare_challenge(&mitigated, &server, status, text) {
            self.clearances.protect(&host(url));
            let Some(body) = self.clearances.get(url).await else {
                return Fetched::Missing;
            };
            self.store(stored_as, &body, "");
            return Fetched::Page(body);
        }
        if status == 503 {
            return Fetched::Slowed(retry_after);
        }
        let challenged = body.as_deref().is_some_and(crate::browser::challenge);
        let usable = |body: &String| !thin(body);
        let needs_browser = match &body {
            Some(body) => challenged || status == 202 || !usable(body),
            None => false,
        };
        if let Some(body) = body.filter(|_| !needs_browser) {
            self.store(stored_as, &body, &modified);
            return Fetched::Page(body);
        }
        if let Some(body) = self.rendered(url).await.filter(usable) {
            if needs_browser {
                self.render_for_a_while(section);
            }
            self.store(stored_as, &body, "");
            return Fetched::Page(body);
        }
        match status {
            0 | 403 | 500.. => Fetched::Failed,
            _ => Fetched::Missing,
        }
    }

    fn render_for_a_while(&self, section: String) {
        let until = Instant::now() + RENDER_FOR;
        self.rendered_until.lock().unwrap().insert(section, until);
    }

    fn needs_rendering(&self, section: &str) -> bool {
        let rendered_until = self.rendered_until.lock().unwrap();
        rendered_until
            .get(section)
            .is_some_and(|until| Instant::now() < *until)
    }

    async fn robots(&self, url: &str) -> Robots {
        let Ok(parsed) = Url::parse(url) else {
            return Robots::default();
        };
        let origin = parsed.origin().ascii_serialization();
        let known = self.robots.lock().unwrap().get(&origin).cloned();
        if let Some((robots, _)) = known.filter(|(_, until)| Instant::now() < *until) {
            return robots;
        }
        let response = self.client.get(format!("{origin}/robots.txt")).send().await;
        let (status, text) = match response {
            Ok(response) => (Some(response.status().as_u16()), read_body(response).await),
            Err(_) => (None, None),
        };
        let status = status.filter(|status| *status != 200 || text.is_some());
        let (robots, fresh) = robots_answer(status, &text.unwrap_or_default());
        let until = Instant::now() + fresh;
        self.robots
            .lock()
            .unwrap()
            .insert(origin, (robots.clone(), until));
        robots
    }

    fn browser(&self) -> Option<Arc<Browser>> {
        if self.browser_program.is_empty() {
            return None;
        }
        let mut browser = self.browser.lock().unwrap();
        let running = browser.as_ref().map(|(running, _)| running.clone());
        if let Some(running) = running.filter(|running| running.alive()) {
            *browser = Some((running.clone(), Instant::now()));
            return Some(running);
        }
        let profile = std::env::temp_dir().join("crawler-browser");
        let launched =
            Browser::launch(&self.browser_program, &profile.to_string_lossy(), AGENT)
                .inspect_err(|error| eprintln!("browser unavailable: {error}"))
                .ok()
                .map(Arc::new);
        *browser = launched.clone().map(|launched| (launched, Instant::now()));
        launched
    }

    pub fn close_idle_browser(&self) {
        let mut browser = self.browser.lock().unwrap();
        let idle = browser.as_ref().is_some_and(|(running, used)| {
            used.elapsed() > BROWSER_IDLE && Arc::strong_count(running) == 1
        });
        if idle {
            *browser = None;
        }
    }

    async fn rendered(&self, url: &str) -> Option<String> {
        let html = self.browser()?.html(url).await?;
        Some(html.chars().take(MAX_BYTES).collect())
    }

    fn cached(&self, url: &str) -> Option<Cached> {
        let cache = self.cache.lock().unwrap();
        let sql = "SELECT body, modified, fetched FROM pages WHERE url = ?";
        let mut select = cache.prepare_cached(sql).ok()?;
        let row = select.query_row([url], |row| {
            Ok(Cached {
                compressed: row.get(0)?,
                modified: row.get(1)?,
                fetched: row.get(2)?,
            })
        });
        let cached = row.optional().ok().flatten();
        cached.filter(|cached| !cached.misread())
    }

    fn store(&self, url: &str, body: &str, modified: &str) {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        let compressed = encoder
            .write_all(body.as_bytes())
            .and_then(|_| encoder.finish());
        let Ok(compressed) = compressed else { return };
        let cache = self.cache.lock().unwrap();
        let insert = "INSERT OR REPLACE INTO pages VALUES (?, ?, '', ?, ?)";
        let values = params![url, compressed, modified, now()];
        let delete = "DELETE FROM pages WHERE fetched < ? AND rowid IN (
                   SELECT rowid FROM pages ORDER BY rowid LIMIT 4)";
        let stored = cache
            .prepare_cached(insert)
            .and_then(|mut insert| insert.execute(values))
            .and_then(|_| cache.prepare_cached(delete))
            .and_then(|mut delete| delete.execute([now() - REMOVE_AFTER]));
        if let Err(error) = stored {
            eprintln!("storing {url} failed: {error}");
        }
    }
}

pub async fn read_text(response: Response) -> Option<String> {
    let content_type = response.headers().get("content-type");
    let content_type = content_type
        .and_then(|value| value.to_str().ok())
        .unwrap_or("text");
    let textual = ["html", "text", "json", "xml"]
        .iter()
        .any(|kind| content_type.contains(kind));
    if !textual {
        return None;
    }
    read_body(response).await
}

async fn read_body(mut response: Response) -> Option<String> {
    if !response.status().is_success() {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() >= MAX_BYTES {
            bytes.truncate(MAX_BYTES);
            break;
        }
    }
    Some(decode(bytes))
}

fn decode(bytes: Vec<u8>) -> String {
    match str::from_utf8(&bytes) {
        Err(error) if error.error_len().is_some() => {
            WINDOWS_1252.decode(&bytes).0.into_owned()
        }
        Err(error) => decode(bytes[..error.valid_up_to()].to_vec()),
        Ok(text) => text.into(),
    }
}

fn goodreads_book(page: &str) -> Option<&str> {
    let book = page.strip_prefix(GOODREADS)?.strip_prefix("/book/show/")?;
    let id = book
        .split(|character: char| !character.is_ascii_digit())
        .next()?;
    (!id.is_empty()).then_some(id)
}

fn goodreads_build(page: &str, body: &str) -> Option<String> {
    page.strip_prefix(GOODREADS)?.strip_prefix("/book/")?;
    let (_, build) = body.split_once("\"buildId\":\"")?;
    build.split('"').next().map(String::from)
}

fn thin(body: &str) -> bool {
    let json = body.trim_start().starts_with(['{', '[']);
    body.len() <= THIN_PAGE && !json
}

fn allowed(robots: &Robots, url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let query = parsed
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    let path = format!("{}{query}", parsed.path());
    let longest = |rules: &[String]| {
        let matching = rules.iter().filter(|rule| blocks(rule, &path));
        matching.map(String::len).max()
    };
    match (longest(&robots.disallowed), longest(&robots.allowed)) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(disallow), Some(allow)) => allow >= disallow,
    }
}

pub fn robots_answer(status: Option<u16>, text: &str) -> (Robots, Duration) {
    match status {
        Some(200) => (parse_robots(text), ROBOTS_FRESH),
        Some(400..=428 | 430..=499) => (Robots::default(), ROBOTS_FRESH),
        _ => {
            let closed = Robots {
                disallowed: vec!["/".into()],
                ..Robots::default()
            };
            (closed, status.map_or(ROBOTS_UNREACHABLE, |_| ROBOTS_RETRY))
        }
    }
}

pub fn parse_robots(text: &str) -> Robots {
    let mut robots = Robots::default();
    let mut applies = false;
    let mut in_agents = false;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
        if key == "user-agent" {
            let matches = value == "*" || value.eq_ignore_ascii_case("shelf-crawler");
            applies = matches || (in_agents && applies);
            in_agents = true;
            continue;
        }
        in_agents = false;
        if !applies {
            continue;
        }
        if key == "disallow" && !value.is_empty() {
            robots.disallowed.push(value.to_string());
        }
        if key == "allow" && !value.is_empty() {
            robots.allowed.push(value.to_string());
        }
        if let ("crawl-delay", Ok(seconds)) = (key.as_str(), value.parse::<f64>()) {
            robots.delay = Duration::from_secs_f64(seconds.clamp(0.0, 3600.0));
        }
    }
    robots
}

pub fn blocks(rule: &str, path: &str) -> bool {
    let (rule, anchored) = rule
        .strip_suffix('$')
        .map_or((rule, false), |rule| (rule, true));
    let mut parts = rule.split('*');
    let Some(mut rest) = path.strip_prefix(parts.next().unwrap_or_default()) else {
        return false;
    };
    for part in parts {
        let Some(found) = rest.find(part) else {
            return false;
        };
        rest = &rest[found + part.len()..];
    }
    !anchored || rest.is_empty()
}

const CLEARANCE_DELAY: Duration = Duration::from_secs(3);
const UNSOLVED_FOR: Duration = Duration::from_secs(6 * 3600);
const MARKERS: [&str; 2] = ["_cf_chl_opt", "<title>Just a moment"];

pub struct Clearances {
    enabled: bool,
    client: Client,
    database: Mutex<Connection>,
    protected: Mutex<HashSet<String>>,
    unsolved_until: Mutex<HashMap<String, Instant>>,
}

pub fn cloudflare_challenge(
    mitigated: &str,
    server: &str,
    status: u16,
    body: &str,
) -> bool {
    if mitigated == "challenge" {
        return true;
    }
    let challenged = MARKERS.iter().any(|marker| body.contains(marker));
    server == "cloudflare" && (status == 403 || matches!(status, 429 | 503) && challenged)
}

impl Clearances {
    pub fn new(database: &str, program: &str, client: Client) -> Clearances {
        let connection = open_database(database).expect("open database");
        connection
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS clearances (
                    host TEXT PRIMARY KEY, clearance TEXT);
                CREATE TABLE IF NOT EXISTS protected (host TEXT PRIMARY KEY);
                DELETE FROM protected WHERE host LIKE 'render %';",
            )
            .expect("clearance tables");
        let protected = connection
            .prepare("SELECT host FROM protected")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get(0))?
                    .collect::<Result<HashSet<String>, _>>()
            })
            .expect("protected hosts");
        Clearances {
            enabled: !program.is_empty(),
            client,
            database: Mutex::new(connection),
            protected: Mutex::new(protected),
            unsolved_until: Mutex::default(),
        }
    }

    pub fn protects(&self, host: &str) -> bool {
        self.protected.lock().unwrap().contains(host)
    }

    pub fn delay(&self, host: &str) -> Duration {
        if self.protects(host) {
            CLEARANCE_DELAY
        } else {
            Duration::ZERO
        }
    }

    pub fn protect(&self, host: &str) {
        if !self.protected.lock().unwrap().insert(host.to_string()) {
            return;
        }
        let database = self.database.lock().unwrap();
        let insert = "INSERT OR IGNORE INTO protected (host) VALUES (?1)";
        database.execute(insert, params![host]).ok();
    }

    pub async fn get(&self, url: &str) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let host = host(url);
        if self.is_unsolved(&host) {
            return None;
        }
        let session = Session::with_client(self.client.clone());
        if let Some(stored) = self.stored(&host) {
            session.insert(&host, stored);
        }
        let page = session.get(url).await;
        let clearance = session.clearance(&host);
        // Closes the browser, or the solved page keeps running in it. Waits for its end.
        tokio::task::spawn_blocking(move || drop(session));
        if matches!(page, Err(Error::Timeout)) {
            self.leave_alone(&host);
        }
        let page = page.ok()?;
        if let Some(clearance) = &clearance {
            self.store(&host, clearance);
        }
        if page.status >= 400 {
            return None;
        }
        if !page.body.contains(char::REPLACEMENT_CHARACTER) {
            return Some(page.body);
        }
        tokio::time::sleep(CLEARANCE_DELAY).await;
        self.raw(url, clearance).await
    }

    /// A failed solve costs half a minute of processor time, and the next one fails too.
    fn leave_alone(&self, host: &str) {
        let until = Instant::now() + UNSOLVED_FOR;
        let mut unsolved_until = self.unsolved_until.lock().unwrap();
        unsolved_until.insert(host.into(), until);
    }

    fn is_unsolved(&self, host: &str) -> bool {
        let unsolved_until = self.unsolved_until.lock().unwrap();
        unsolved_until
            .get(host)
            .is_some_and(|until| Instant::now() < *until)
    }

    async fn raw(&self, url: &str, clearance: Option<Clearance>) -> Option<String> {
        let request = self.client.get(url);
        let request = match clearance {
            Some(clearance) => with_clearance(request, &clearance),
            None => request,
        };
        read_text(request.send().await.ok()?).await
    }

    fn stored(&self, host: &str) -> Option<Clearance> {
        let database = self.database.lock().unwrap();
        let select = "SELECT clearance FROM clearances WHERE host = ?1";
        let text: Option<String> = database
            .query_row(select, params![host], |row| row.get(0))
            .optional()
            .ok()
            .flatten();
        let clearance: Clearance = serde_json::from_str(&text?).ok()?;
        (!clearance.expired()).then_some(clearance)
    }

    fn store(&self, host: &str, clearance: &Clearance) {
        let Ok(text) = serde_json::to_string(clearance) else {
            return;
        };
        let database = self.database.lock().unwrap();
        let insert =
            "INSERT OR REPLACE INTO clearances (host, clearance) VALUES (?1, ?2)";
        database.execute(insert, params![host, text]).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn reads_goodreads_addresses_and_builds() {
        let page = format!("{GOODREADS}/book/show/77.The_Glass_Orchard");
        assert_eq!(goodreads_book(&page), Some("77"));
        assert_eq!(goodreads_book(&format!("{GOODREADS}/author/show/5")), None);
        let body = r#"{"buildId":"xYz_1","page":"/book/show/[book_id]"}"#;
        assert_eq!(goodreads_build(&page, body).as_deref(), Some("xYz_1"));
        assert_eq!(goodreads_build("https://example.org/", body), None);
    }

    #[test]
    fn reads_windows_1252_and_cut_utf8_pages() {
        let decoded = |bytes: &[u8]| decode(bytes.to_vec());
        assert_eq!(decoded(b"Holloway\x97\xc9tude"), "Holloway—Étude");
        assert_eq!(decoded("Étude".as_bytes()), "Étude");
        assert_eq!(decoded(b"\xc3\x89tude \xe2\x80"), "Étude ");
    }

    #[tokio::test]
    async fn reads_lines_served_as_binary_file() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/edits.jsonl", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]).unwrap();
            let answer = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\
                Content-Type: application/octet-stream\r\n\r\n{}";
            stream.write_all(answer.as_bytes()).unwrap();
        });
        let fetcher = Fetcher::new(":memory:", "", "");
        assert_eq!(fetcher.plain(&url).await.as_deref(), Some("{}"));
        server.join().unwrap();
    }

    #[test]
    fn fetches_misread_pages_again() {
        let database = std::env::temp_dir().join("crawler-misread-test.db");
        let _ = std::fs::remove_file(&database);
        let fetcher = Fetcher::new(&database.to_string_lossy(), "", "");
        let url = "https://isfdb.example/4242";
        fetcher.store(url, "Mira Hollow\u{fffd}y", "");
        assert!(fetcher.cached(url).is_none());
        fetcher.store(url, "Mira Holloway", "");
        assert!(fetcher.cached(url).is_some());
        std::fs::remove_file(database).unwrap();
    }

    #[test]
    fn removes_old_pages_when_a_new_one_is_stored() {
        let fetcher = Fetcher::new(":memory:", "", "");
        for url in ["old", "older", "fresh"] {
            fetcher.store(url, "Mira Holloway", "");
        }
        let sql = "UPDATE pages SET fetched = ? WHERE url != 'fresh'";
        let old = now() - REMOVE_AFTER - 1;
        fetcher.cache.lock().unwrap().execute(sql, [old]).unwrap();
        fetcher.store("new", "Ada Quill", "");
        let stored = |url: &&str| fetcher.cached(url).is_some();
        let mut left = vec!["old", "older", "fresh", "new"];
        left.retain(stored);
        assert_eq!(left, ["fresh", "new"]);
    }

    #[test]
    fn shrinks_the_write_ahead_log_after_a_large_transaction() {
        let database = std::env::temp_dir().join("crawler-log-test.db");
        let log = database.with_extension("db-wal");
        let _ = std::fs::remove_file(&database);
        let connection = open_database(database.to_str().unwrap()).unwrap();
        let size = || std::fs::metadata(&log).unwrap().len();
        let large = "CREATE TABLE large AS SELECT zeroblob(140000000)";
        connection.execute_batch(large).unwrap();
        assert!(size() > 134_217_728);
        let next = "PRAGMA wal_checkpoint; CREATE TABLE next (id INTEGER)";
        connection.execute_batch(next).unwrap();
        assert_eq!(size(), 134_217_728);
        drop(connection);
        std::fs::remove_file(database).unwrap();
    }

    #[test]
    fn remembers_hosts_and_clearances() {
        let database = std::env::temp_dir().join("crawler-clearance-test.db");
        std::fs::remove_file(&database).ok();
        let path = database.to_str().unwrap();
        let clearances = Clearances::new(path, "chromium", Client::new());
        assert_eq!(clearances.delay("books.example.org"), Duration::ZERO);
        clearances.protect("books.example.org");
        let reopened = Clearances::new(path, "chromium", Client::new());
        assert!(reopened.protects("books.example.org"));
        assert_eq!(reopened.delay("books.example.org"), CLEARANCE_DELAY);
        let clearance = Clearance {
            cookies: "cf_clearance=abc".into(),
            user_agent: "Mozilla/5.0".into(),
            expires: i64::MAX,
        };
        reopened.store("books.example.org", &clearance);
        assert_eq!(reopened.stored("books.example.org"), Some(clearance));
        reopened.leave_alone("books.example.org");
        assert!(reopened.is_unsolved("books.example.org"));
        assert!(!reopened.is_unsolved("other.example.org"));
        std::fs::remove_file(&database).ok();
    }

    #[test]
    fn blocks_only_other_challenges() {
        let aws = "<script>window.awsWafCookieDomainList = [];</script>";
        assert!(crate::browser::challenge(aws));
        assert!(!crate::browser::challenge(
            "<title>Just a moment...</title>"
        ));
    }

    #[test]
    fn recognises_cloudflare_challenges() {
        let page = "<html><title>Just a moment...</title></html>";
        assert!(cloudflare_challenge("challenge", "", 403, ""));
        assert!(cloudflare_challenge("", "cloudflare", 403, page));
        assert!(cloudflare_challenge("", "cloudflare", 403, "Forbidden"));
        assert!(cloudflare_challenge("", "cloudflare", 503, page));
        assert!(!cloudflare_challenge("", "cloudflare", 503, "Busy"));
        assert!(!cloudflare_challenge("", "cloudflare", 200, page));
        assert!(!cloudflare_challenge("", "nginx", 403, page));
    }

    #[test]
    fn closes_hosts_whose_robots_cannot_be_read_and_reads_them_again() {
        let page = "https://example.org/book/1";
        let (missing, fresh) = robots_answer(Some(404), "");
        assert!(allowed(&missing, page));
        assert_eq!(fresh, ROBOTS_FRESH);
        for (status, retry) in [
            (Some(429), ROBOTS_RETRY),
            (Some(503), ROBOTS_RETRY),
            (None, ROBOTS_UNREACHABLE),
        ] {
            let (closed, fresh) = robots_answer(status, "");
            assert!(!allowed(&closed, page));
            assert_eq!(fresh, retry);
        }
        let (read, _) = robots_answer(Some(200), "User-agent: *\nDisallow: /book\n");
        assert!(!allowed(&read, page));
    }

    #[test]
    fn reads_robots_rules_for_everyone_and_us() {
        let robots = parse_robots(
            "User-agent: other\nDisallow: /\n\nUser-agent: *\nUser-agent: shelf-crawler\n\
             Disallow: /search\nDisallow: /*.pdf$\nCrawl-delay: 5\n",
        );
        assert_eq!(robots.disallowed, ["/search", "/*.pdf$"]);
        assert_eq!(robots.delay, Duration::from_secs(5));
        assert!(!allowed(&robots, "https://example.org/search?q=x"));
        assert!(!allowed(&robots, "https://example.org/files/a.pdf"));
        assert!(allowed(&robots, "https://example.org/files/a.pdf.html"));
        assert!(allowed(&robots, "https://example.org/book/show/1"));
    }

    #[test]
    fn groups_pages_by_host_and_first_folder() {
        let author = "https://books.example.org/author/show/7.Ada_Quill";
        assert_eq!(section(author), "books.example.org/author");
        assert_eq!(section("https://books.example.org/"), "books.example.org/");
    }

    #[test]
    fn lets_the_longest_rule_win() {
        let robots = parse_robots(
            "User-agent: *\nAllow: /work/*/t/\nDisallow: /work/\n\
             Disallow: /work/77/t/Glass\n",
        );
        assert!(allowed(
            &robots,
            "https://example.org/work/12/t/Glass-Orchard"
        ));
        assert!(!allowed(&robots, "https://example.org/work/12"));
        assert!(!allowed(
            &robots,
            "https://example.org/work/77/t/Glass-Orchard"
        ));
        let tie = parse_robots("User-agent: *\nAllow: /page\nDisallow: /page\n");
        assert!(allowed(&tie, "https://example.org/page"));
    }

    #[test]
    fn allows_only_public_hosts() {
        assert!(fetchable("https://www.example.org/book/1"));
        assert!(!fetchable("https://localhost/x"));
        assert!(!fetchable("https://printer.local/x"));
        assert!(!fetchable("https://127.0.0.1/x"));
        assert!(!fetchable("https://example.org:8080/x"));
        assert!(!fetchable("file:///etc/passwd"));
        assert!(is_public("93.184.216.34".parse().unwrap()));
        for private in [
            "10.0.0.1",
            "192.168.1.1",
            "100.64.0.1",
            "::1",
            "fd00::1",
            "fe80::1",
        ] {
            assert!(!is_public(private.parse().unwrap()), "{private}");
        }
    }

    #[test]
    fn reads_resolver_list() {
        let text = "# public resolvers\n\n192.0.2.53\n2001:db8::53 # second\nnot an ip\n";
        let addresses = resolver_addresses(text);
        assert_eq!(addresses.len(), 2);
    }
}
