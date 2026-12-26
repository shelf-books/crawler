// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crawler::crawl::{self, Crawler};
use crawler::fetch::{self, Fetcher};
use crawler::schedule::Queue;
use crawler::{browser, catalogue, dump, edits, reader, sites};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const CATALOGUE_CHECK: Duration = Duration::from_secs(600);
const EDITS_CHECK: Duration = Duration::from_secs(3600);
const METRICS: Duration = Duration::from_secs(60);
const IDLE: Duration = Duration::from_secs(60);
const BUSY: Duration = Duration::from_secs(5);

struct Settings {
    database: String,
    output: PathBuf,
    parallel: usize,
    browser: String,
    resolvers: String,
    dump_hours: i64,
    catalogue: PathBuf,
}

fn setting(name: &str, default: &str) -> String {
    std::env::var(format!("CRAWLER_{name}")).unwrap_or_else(|_| default.into())
}

impl Settings {
    fn read() -> Settings {
        Settings {
            database: setting("DB", "crawler.db"),
            output: setting("OUTPUT", "dumps").into(),
            parallel: setting("PARALLEL", "128")
                .parse()
                .expect("CRAWLER_PARALLEL"),
            browser: setting("BROWSER", "chromium"),
            resolvers: setting("RESOLVERS", ""),
            dump_hours: setting("DUMP_HOURS", "24")
                .parse()
                .expect("CRAWLER_DUMP_HOURS"),
            catalogue: setting("CATALOGUE", "/srv/shelf/catalogue").into(),
        }
    }
}

struct Service {
    settings: Settings,
    queue: Queue,
    crawler: Crawler,
}

impl Service {
    fn new() -> Arc<Service> {
        let settings = Settings::read();
        let fetcher =
            Fetcher::new(&settings.database, &settings.browser, &settings.resolvers);
        let crawler = Crawler::new(&settings.database, fetcher);
        let queue = Queue::open(&settings.database);
        Arc::new(Service {
            settings,
            queue,
            crawler,
        })
    }

    async fn seed(self: &Arc<Service>) {
        let known = self.queue.state("release");
        let catalogue = &self.settings.catalogue;
        let found = std::fs::canonicalize(catalogue).and_then(|directory| {
            catalogue::release(&directory).map(|release| (directory, release))
        });
        let (directory, release) = match found {
            Ok(found) => found,
            Err(error) => return eprintln!("catalogue {}: {error}", catalogue.display()),
        };
        if release == known {
            return;
        }
        let service = self.clone();
        let seeded = tokio::task::spawn_blocking(move || {
            let queue = &service.queue;
            let seeded = queue.seed(|insert| catalogue::each_target(&directory, insert));
            seeded.map_err(|error| error.to_string())
        });
        match seeded.await.expect("seed task") {
            Ok(changed) => {
                self.queue.set_state("release", &release);
                eprintln!("catalogue {release}: {changed} targets queued or changed");
            }
            Err(error) => eprintln!("seeding failed: {error}"),
        }
    }

    async fn edits(self: &Arc<Service>) {
        let Some(lines) = self.crawler.fetcher.plain(edits::URL).await else {
            return eprintln!("edits unavailable at {}", edits::URL);
        };
        match self.crawler.set_detached(edits::detached(&lines)) {
            Ok(count) => eprintln!("edits: {count} detached records removed"),
            Err(error) => eprintln!("applying edits failed: {error}"),
        }
    }

    async fn work(self: Arc<Service>) {
        loop {
            let Some(target) = self.queue.claim() else {
                tokio::time::sleep(IDLE).await;
                continue;
            };
            let Some((saved, complete)) = self.crawler.run(&target).await else {
                self.queue.release(&target);
                tokio::time::sleep(BUSY).await;
                continue;
            };
            self.queue.finish(&target, complete);
            if saved > 0 {
                eprintln!(
                    "{} {} {}: {saved} records",
                    target.kind.name(),
                    target.id,
                    target.name
                );
            }
        }
    }

    async fn dump(self: &Arc<Service>) {
        let service = self.clone();
        let written = tokio::task::spawn_blocking(move || {
            let release = service.queue.state("release");
            let settings = &service.settings;
            dump::run(&settings.database, &settings.output, &release)
        });
        match written.await.expect("dump task") {
            Ok(path) => {
                self.queue.set_state("dumped", &fetch::now().to_string());
                eprintln!("dump written to {}", path.display());
            }
            Err(error) => eprintln!("dump failed: {error}"),
        }
    }

    async fn page(self: &Arc<Service>, site: &str, url: &str) {
        let Some(body) = self.crawler.fetcher.get(crawl::address(url)).await else {
            return eprintln!("no page at {url}");
        };
        let Some(site) = sites::all().into_iter().find(|known| known.name() == site)
        else {
            return println!("{}", &*body);
        };
        let page = site.parse(url, &body);
        for entity in &page.entities {
            println!("{}", serde_json::to_string(entity).expect("entity json"));
        }
        for link in &page.links {
            println!("link {link}");
        }
    }

    async fn report(self: Arc<Service>) {
        loop {
            tokio::time::sleep(METRICS).await;
            self.crawler.fetcher.close_idle_browser();
            let served = self.crawler.fetcher.served();
            let hosts: Vec<String> = served
                .iter()
                .map(|(host, pages, waiting)| {
                    format!("{host} {pages}/min {waiting} waiting")
                })
                .collect();
            eprintln!("metrics: pages {}", hosts.join(", "));
        }
    }

    async fn run(self: &Arc<Service>) {
        tokio::spawn(self.clone().report());
        let workers =
            (0..self.settings.parallel).map(|_| tokio::spawn(self.clone().work()));
        futures::future::join_all(workers).await;
    }

    async fn serve(self: &Arc<Service>) {
        browser::remove_abandoned_profiles(&std::env::temp_dir());
        let seeder = self.clone();
        tokio::spawn(async move {
            loop {
                seeder.seed().await;
                tokio::time::sleep(CATALOGUE_CHECK).await;
            }
        });
        let editor = self.clone();
        tokio::spawn(async move {
            loop {
                editor.edits().await;
                tokio::time::sleep(EDITS_CHECK).await;
            }
        });
        let dumper = self.clone();
        tokio::spawn(async move {
            loop {
                let last: i64 = dumper.queue.state("dumped").parse().unwrap_or(0);
                if fetch::now() - last >= dumper.settings.dump_hours * 3600 {
                    dumper.dump().await;
                }
                tokio::time::sleep(IDLE).await;
            }
        });
        self.run().await;
    }
}

#[tokio::main(worker_threads = 2)]
async fn main() {
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
    let command = std::env::args().nth(1).unwrap_or_default();
    if command == "lookup" {
        let query = std::env::args().nth(2).unwrap_or_default();
        let output = PathBuf::from(setting("OUTPUT", "dumps"));
        match reader::lookup(&output, &query) {
            Ok(lines) => lines.iter().for_each(|line| println!("{line}")),
            Err(error) => eprintln!("lookup failed: {error}"),
        }
        return;
    }
    let commands = ["serve", "seed", "run", "dump", "page"];
    if !commands.contains(&command.as_str()) {
        return eprintln!(concat!(
            "usage: crawler [serve | seed | run | dump | lookup <query> | ",
            "page <site | -> <url>]"
        ));
    }
    let service = Service::new();
    match command.as_str() {
        "serve" => service.serve().await,
        "seed" => service.seed().await,
        "run" => service.run().await,
        "dump" => service.dump().await,
        "page" => {
            let argument = |index| std::env::args().nth(index).unwrap_or_default();
            service.page(&argument(2), &argument(3)).await
        }
        _ => {}
    }
}
