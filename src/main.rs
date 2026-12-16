mod browser;
mod catalogue;
mod clearance;
mod crawl;
mod dump;
mod fetch;
mod reader;
mod schedule;
mod sites;

use crawl::Crawler;
use fetch::Fetcher;
use schedule::Queue;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const CATALOGUE_CHECK: Duration = Duration::from_secs(6 * 3600);
const IDLE: Duration = Duration::from_secs(60);

struct Settings {
    database: String,
    output: PathBuf,
    parallel: usize,
    browser: String,
    resolvers: String,
    dump_hours: i64,
    catalogue_url: String,
}

fn setting(name: &str, default: &str) -> String {
    std::env::var(format!("CRAWLER_{name}")).unwrap_or_else(|_| default.into())
}

impl Settings {
    fn read() -> Settings {
        Settings {
            database: setting("DB", "crawler.db"),
            output: setting("OUTPUT", "dumps").into(),
            parallel: setting("PARALLEL", "32").parse().expect("CRAWLER_PARALLEL"),
            browser: setting("BROWSER", "chromium"),
            resolvers: setting("RESOLVERS", ""),
            dump_hours: setting("DUMP_HOURS", "24")
                .parse()
                .expect("CRAWLER_DUMP_HOURS"),
            catalogue_url: setting("CATALOGUE_URL", "https://dl.shlf.bid/catalogue/"),
        }
    }

    fn catalogue_directory(&self) -> PathBuf {
        let parent = Path::new(&self.database).parent().unwrap_or(Path::new(""));
        parent.join("catalogue")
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
        let directory = self.settings.catalogue_directory();
        let client = self.crawler.fetcher.client();
        let url = &self.settings.catalogue_url;
        let refreshed = catalogue::refresh(client, url, &directory, &known).await;
        let (release, path) = match refreshed {
            Ok(Some(found)) => found,
            Ok(None) => return eprintln!("catalogue {known} is current"),
            Err(error) => return eprintln!("catalogue download failed: {error}"),
        };
        let service = self.clone();
        let seeded = tokio::task::spawn_blocking(move || {
            let targets = catalogue::targets(&path).map_err(|error| error.to_string())?;
            service
                .queue
                .seed(&targets)
                .map_err(|error| error.to_string())
        });
        match seeded.await.expect("seed task") {
            Ok(changed) => {
                self.queue.set_state("release", &release);
                eprintln!("catalogue {release}: {changed} targets queued or changed");
            }
            Err(error) => eprintln!("seeding failed: {error}"),
        }
    }

    async fn work(self: Arc<Service>) {
        loop {
            let Some(target) = self.queue.claim() else {
                tokio::time::sleep(IDLE).await;
                continue;
            };
            let saved = self.crawler.run(&target).await;
            self.queue.finish(&target);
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
        let Some(site) = sites::all().into_iter().find(|known| known.name() == site)
        else {
            return eprintln!("unknown site {site}");
        };
        let Some(body) = self.crawler.fetcher.get(crawl::address(url)).await else {
            return eprintln!("no page at {url}");
        };
        let page = site.parse(url, &body);
        for entity in &page.entities {
            println!("{}", serde_json::to_string(entity).expect("entity json"));
        }
        for link in &page.links {
            println!("link {link}");
        }
    }

    async fn run(self: &Arc<Service>) {
        let workers =
            (0..self.settings.parallel).map(|_| tokio::spawn(self.clone().work()));
        futures::future::join_all(workers).await;
    }

    async fn serve(self: &Arc<Service>) {
        let seeder = self.clone();
        tokio::spawn(async move {
            loop {
                seeder.seed().await;
                tokio::time::sleep(CATALOGUE_CHECK).await;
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

#[tokio::main]
async fn main() {
    let command = std::env::args().nth(1).unwrap_or_else(|| "serve".into());
    if command == "lookup" {
        let query = std::env::args().nth(2).unwrap_or_default();
        let output = PathBuf::from(setting("OUTPUT", "dumps"));
        match reader::lookup(&output, &query) {
            Ok(lines) => lines.iter().for_each(|line| println!("{line}")),
            Err(error) => eprintln!("lookup failed: {error}"),
        }
        return;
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
        _ => eprintln!(concat!(
            "usage: crawler [serve | seed | run | dump | lookup <query> | ",
            "page <site> <url>]"
        )),
    }
}
