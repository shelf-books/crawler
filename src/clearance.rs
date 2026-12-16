use crate::browser::Browser;
use crate::fetch::{host, now, read_text};
use reqwest::Client;
use reqwest::header::{COOKIE, USER_AGENT};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const HOSTS: [&str; 1] = ["isfdb.org"];
const DELAY: Duration = Duration::from_secs(3);
const SOLVE_TIMEOUT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(250);
const RETICK: Duration = Duration::from_secs(2);
const SESSION_LIFETIME: i64 = 1800;
const STRIKES: u32 = 2;
const TURNSTILE_HOST: &str = "challenges.cloudflare.com";
const MARKERS: [&str; 3] = [
    "_cf_chl_opt",
    "<title>Just a moment",
    "cf-turnstile-response",
];
const PAGE_HTML: &str =
    "document.readyState === 'complete' && document.documentElement.outerHTML";

#[derive(Clone, Debug, PartialEq)]
pub struct Clearance {
    pub cookies: String,
    pub agent: String,
    pub expires: i64,
}

enum Answer {
    Page(String),
    Missing,
    Challenge,
}

struct Tab {
    browser: Browser,
    target: String,
    session: String,
    agent: String,
}

pub struct Clearances {
    program: String,
    database: Mutex<Connection>,
    memory: Mutex<HashMap<String, Clearance>>,
    strikes: Mutex<HashMap<String, u32>>,
    protected: Mutex<HashSet<String>>,
    tab: tokio::sync::Mutex<Option<Tab>>,
}

pub fn needed(host: &str) -> bool {
    HOSTS
        .iter()
        .any(|name| host == *name || host.ends_with(&format!(".{name}")))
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
    server == "cloudflare"
        && (status == 403 || matches!(status, 429 | 503) && challenged(body))
}

pub fn challenged(html: &str) -> bool {
    MARKERS.iter().any(|marker| html.contains(marker))
}

pub fn browser_agent(version: &str) -> Option<String> {
    let major = version.split_whitespace().find_map(|word| {
        let (major, _) = word.split_once('.')?;
        major.parse::<u32>().ok()
    })?;
    Some(format!(
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) \
         Chrome/{major}.0.0.0 Safari/537.36"
    ))
}

pub fn clearance(cookies: &Value, agent: &str) -> Option<Clearance> {
    let cookies = cookies.as_array()?;
    let pass = cookies
        .iter()
        .find(|cookie| cookie["name"] == "cf_clearance")?;
    let expires = pass["expires"].as_f64().unwrap_or(-1.0) as i64;
    let expires = if expires > 0 {
        expires
    } else {
        now() + SESSION_LIFETIME
    };
    let pairs = cookies.iter().filter_map(|cookie| {
        Some(format!(
            "{}={}",
            cookie["name"].as_str()?,
            cookie["value"].as_str()?
        ))
    });
    Some(Clearance {
        cookies: pairs.collect::<Vec<_>>().join("; "),
        agent: agent.into(),
        expires,
    })
}

fn turnstile(target: &Value) -> bool {
    let url = target["url"].as_str().unwrap_or_default();
    target["type"] == "iframe" && url.contains(TURNSTILE_HOST)
}

pub fn challenge_showing(targets: &[Value], page: &str) -> bool {
    let Some(page) = targets.iter().find(|target| target["targetId"] == page) else {
        return true;
    };
    let title = page["title"].as_str().unwrap_or_default();
    targets.iter().any(turnstile)
        || page["url"] == "about:blank"
        || title.starts_with("Just a moment")
}

pub fn find_checkbox(node: &Value) -> Option<i64> {
    let attributes = node["attributes"].as_array();
    let checkbox =
        attributes.is_some_and(|list| list.iter().any(|item| item == "checkbox"));
    if node["nodeName"] == "INPUT" && checkbox {
        return node["nodeId"].as_i64();
    }
    let children = ["children", "shadowRoots", "contentDocument"].map(|key| &node[key]);
    let nested = children.into_iter().flat_map(|child| match child {
        Value::Array(list) => list.iter().collect(),
        Value::Object(_) => vec![child],
        _ => Vec::new(),
    });
    nested.into_iter().find_map(find_checkbox)
}

async fn request(client: &Client, url: &str, clearance: &Clearance) -> Answer {
    let sent = client
        .get(url)
        .header(COOKIE, &clearance.cookies)
        .header(USER_AGENT, &clearance.agent)
        .send()
        .await;
    let Ok(response) = sent else {
        return Answer::Missing;
    };
    let mitigated = response.headers().get("cf-mitigated");
    let blocked = matches!(response.status().as_u16(), 403 | 429 | 503);
    if blocked || mitigated.is_some_and(|value| value == "challenge") {
        return Answer::Challenge;
    }
    match read_text(response).await {
        Some(body) if challenged(&body) => Answer::Challenge,
        Some(body) => Answer::Page(body),
        None => Answer::Missing,
    }
}

impl Tab {
    async fn open(program: &str) -> Option<Tab> {
        let version = Command::new(program).arg("--version").output().ok()?;
        let agent = browser_agent(&String::from_utf8_lossy(&version.stdout))?;
        let profile = std::env::temp_dir().join("crawler-clearance");
        let browser = Browser::launch(program, &profile.to_string_lossy(), &agent)
            .inspect_err(|error| eprintln!("clearance browser unavailable: {error}"))
            .ok()?;
        let created = browser
            .call(None, "Target.createTarget", json!({"url": "about:blank"}))
            .await?;
        let target = created["targetId"].as_str()?.to_string();
        let attach = json!({"targetId": target, "flatten": true});
        let attached = browser.call(None, "Target.attachToTarget", attach).await?;
        let session = attached["sessionId"].as_str()?.to_string();
        Some(Tab {
            browser,
            target,
            session,
            agent,
        })
    }

    async fn page(&self, method: &str, params: Value) -> Option<Value> {
        self.browser.call(Some(&self.session), method, params).await
    }

    async fn evaluate(&self, expression: &str) -> Option<Value> {
        let params = json!({"expression": expression, "returnByValue": true});
        let reply = self.page("Runtime.evaluate", params).await?;
        Some(reply["result"]["value"].clone())
    }

    async fn visit(&self, url: &str) -> Option<(String, Clearance)> {
        self.page("Page.navigate", json!({"url": "about:blank"}))
            .await?;
        self.page("Page.navigate", json!({"url": url})).await?;
        let started = Instant::now();
        let mut ticked = started.checked_sub(RETICK).unwrap_or(started);
        while started.elapsed() < SOLVE_TIMEOUT {
            tokio::time::sleep(POLL).await;
            let targets = self
                .browser
                .call(None, "Target.getTargets", json!({}))
                .await?;
            let targets = targets["targetInfos"].as_array()?;
            if !challenge_showing(targets, &self.target) {
                if let Some(solved) = self.cleared(url).await {
                    return Some(solved);
                }
                continue;
            }
            if ticked.elapsed() >= RETICK && self.tick(targets).await.is_some() {
                ticked = Instant::now();
            }
        }
        None
    }

    async fn cleared(&self, url: &str) -> Option<(String, Clearance)> {
        let cookies = self
            .page("Network.getCookies", json!({"urls": [url]}))
            .await?;
        let solved = clearance(&cookies["cookies"], &self.agent)?;
        let html = self.evaluate(PAGE_HTML).await?;
        let html = html.as_str().filter(|html| !challenged(html))?;
        Some((html.into(), solved))
    }

    async fn tick(&self, targets: &[Value]) -> Option<()> {
        let frame = targets.iter().find(|target| turnstile(target))?;
        let target = json!({"targetId": frame["targetId"], "flatten": true});
        let attached = self
            .browser
            .call(None, "Target.attachToTarget", target)
            .await?;
        let frame_session = attached["sessionId"].as_str()?;
        let focused = self.focus_checkbox(frame_session).await;
        let detach = json!({"sessionId": frame_session});
        self.browser
            .call(None, "Target.detachFromTarget", detach)
            .await;
        focused?;
        self.press_space().await
    }

    async fn focus_checkbox(&self, frame_session: &str) -> Option<()> {
        let params = json!({"depth": -1, "pierce": true});
        let session = Some(frame_session);
        let document = self
            .browser
            .call(session, "DOM.getDocument", params)
            .await?;
        let checkbox = find_checkbox(&document["root"])?;
        let focus = json!({"nodeId": checkbox});
        self.browser.call(session, "DOM.focus", focus).await?;
        Some(())
    }

    async fn press_space(&self) -> Option<()> {
        let key = json!({"key": " ", "code": "Space", "windowsVirtualKeyCode": 32});
        let mut down = key.clone();
        down["type"] = json!("keyDown");
        down["text"] = json!(" ");
        let mut up = key;
        up["type"] = json!("keyUp");
        self.page("Input.dispatchKeyEvent", down).await?;
        self.page("Input.dispatchKeyEvent", up).await?;
        Some(())
    }
}

impl Clearances {
    pub fn new(database: &str, program: &str) -> Clearances {
        let connection = Connection::open(database).expect("open database");
        connection
            .execute_batch(
                "PRAGMA busy_timeout = 10000;
                CREATE TABLE IF NOT EXISTS clearances (
                    host TEXT PRIMARY KEY, cookies TEXT NOT NULL, agent TEXT NOT NULL,
                    expires INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS protected (host TEXT PRIMARY KEY);",
            )
            .expect("clearances table");
        let protected = connection
            .prepare("SELECT host FROM protected")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get(0))?
                    .collect::<Result<HashSet<String>, _>>()
            })
            .expect("protected hosts");
        Clearances {
            program: program.into(),
            database: Mutex::new(connection),
            memory: Mutex::default(),
            strikes: Mutex::default(),
            protected: Mutex::new(protected),
            tab: tokio::sync::Mutex::default(),
        }
    }

    pub fn protects(&self, host: &str) -> bool {
        needed(host) || self.protected.lock().unwrap().contains(host)
    }

    pub fn delay(&self, host: &str) -> Duration {
        if self.protects(host) {
            DELAY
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

    pub async fn get(&self, client: &Client, url: &str) -> Option<String> {
        let host = host(url);
        let strikes = self.strikes.lock().unwrap().get(&host).copied();
        if strikes.unwrap_or(0) >= STRIKES {
            return self.solve(&host, url).await;
        }
        let Some(clearance) = self.known(&host) else {
            return self.solve(&host, url).await;
        };
        match request(client, url, &clearance).await {
            Answer::Page(body) => {
                self.strikes.lock().unwrap().remove(&host);
                Some(body)
            }
            Answer::Missing => None,
            Answer::Challenge => {
                *self
                    .strikes
                    .lock()
                    .unwrap()
                    .entry(host.clone())
                    .or_default() += 1;
                tokio::time::sleep(DELAY).await;
                self.solve(&host, url).await
            }
        }
    }

    async fn solve(&self, host: &str, url: &str) -> Option<String> {
        if self.program.is_empty() {
            return None;
        }
        let mut tab = self.tab.lock().await;
        if tab.as_ref().is_none_or(|open| !open.browser.alive()) {
            *tab = Tab::open(&self.program).await;
        }
        let tab = tab.as_ref()?;
        let (html, solved) = tab.visit(url).await?;
        self.remember(host, solved);
        Some(html)
    }

    fn known(&self, host: &str) -> Option<Clearance> {
        let mut memory = self.memory.lock().unwrap();
        if let Some(known) = memory.get(host).filter(|known| known.expires > now()) {
            return Some(known.clone());
        }
        let stored = self.database.lock().unwrap().query_row(
            "SELECT cookies, agent, expires FROM clearances
            WHERE host = ? AND expires > ?",
            params![host, now()],
            |row| {
                Ok(Clearance {
                    cookies: row.get(0)?,
                    agent: row.get(1)?,
                    expires: row.get(2)?,
                })
            },
        );
        let stored = stored.optional().ok().flatten()?;
        memory.insert(host.into(), stored.clone());
        Some(stored)
    }

    fn remember(&self, host: &str, clearance: Clearance) {
        let _ = self.database.lock().unwrap().execute(
            "INSERT OR REPLACE INTO clearances VALUES (?, ?, ?, ?)",
            params![host, clearance.cookies, clearance.agent, clearance.expires],
        );
        self.memory.lock().unwrap().insert(host.into(), clearance);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_hosts_and_detects_challenges() {
        assert!(needed("www.isfdb.org"));
        assert!(!needed("notisfdb.org"));
        assert!(challenged("<html><title>Just a moment...</title></html>"));
        assert!(!challenged("<html><title>The Glass Orchard</title></html>"));
    }

    #[test]
    fn remembers_hosts_that_answer_with_a_challenge() {
        let database = std::env::temp_dir().join("crawler-protected-test.db");
        std::fs::remove_file(&database).ok();
        let path = database.to_str().unwrap();
        let clearances = Clearances::new(path, "chromium");
        assert_eq!(clearances.delay("books.example.org"), Duration::ZERO);
        clearances.protect("books.example.org");
        assert!(Clearances::new(path, "chromium").protects("books.example.org"));
        assert_eq!(clearances.delay("books.example.org"), DELAY);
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
        assert!(!cloudflare_challenge("", "cloudflare", 200, page));
        assert!(!cloudflare_challenge("", "nginx", 403, page));
        assert!(cloudflare_challenge("", "cloudflare", 403, "Forbidden"));
        assert!(!cloudflare_challenge("", "cloudflare", 503, "Busy"));
    }

    #[test]
    fn builds_agent_without_headless_marker() {
        let agent = browser_agent("Chromium 140.0.7339.80 Arch Linux").unwrap();
        assert!(agent.contains("Chrome/140.0.0.0 Safari"));
        assert!(!agent.contains("Headless"));
        assert_eq!(browser_agent("no version"), None);
    }

    #[test]
    fn reads_clearance_cookies() {
        let cookies = json!([
            {"name": "session", "value": "abc", "expires": -1},
            {"name": "cf_clearance", "value": "pass", "expires": 4102444800.5}
        ]);
        let solved = clearance(&cookies, "agent").unwrap();
        assert_eq!(solved.cookies, "session=abc; cf_clearance=pass");
        assert_eq!(solved.expires, 4102444800);
        assert_eq!(
            clearance(&json!([{"name": "session", "value": "abc"}]), "a"),
            None
        );
    }

    #[test]
    fn sees_challenge_in_targets() {
        let page = json!({"targetId": "A", "type": "page", "url": "https://example.org/1",
                          "title": "Just a moment..."});
        let frame = json!({"targetId": "B", "type": "iframe",
                           "url": "https://challenges.cloudflare.com/x"});
        let done = json!({"targetId": "A", "type": "page", "url": "https://example.org/1",
                          "title": "The Glass Orchard"});
        assert!(challenge_showing(&[page], "A"));
        assert!(challenge_showing(&[done.clone(), frame], "A"));
        assert!(challenge_showing(std::slice::from_ref(&done), "C"));
        assert!(!challenge_showing(&[done], "A"));
    }

    #[test]
    fn finds_checkbox_inside_shadow_root() {
        let document = json!({"nodeName": "#document", "children": [
            {"nodeName": "DIV", "shadowRoots": [{"nodeName": "#document-fragment",
              "children": [{"nodeName": "INPUT", "nodeId": 7,
                            "attributes": ["type", "checkbox"]}]}]}
        ]});
        assert_eq!(find_checkbox(&document), Some(7));
        assert_eq!(find_checkbox(&json!({"nodeName": "BODY"})), None);
    }
}
