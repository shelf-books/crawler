use crate::fetch::{Fetcher, now};
use crate::sites::{self, Entity, Site, Target};
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use rusqlite::{Connection, params};
use std::collections::HashSet;
use std::sync::Mutex;

const ROUNDS: usize = 3;

const SCHEMA: &str = "
PRAGMA journal_mode = WAL;
PRAGMA busy_timeout = 10000;
PRAGMA synchronous = NORMAL;
CREATE TABLE IF NOT EXISTS records (
    site TEXT NOT NULL, kind TEXT NOT NULL, id TEXT NOT NULL, url TEXT NOT NULL,
    target TEXT NOT NULL, facts TEXT NOT NULL, fetched INTEGER NOT NULL,
    PRIMARY KEY (site, kind, id, target));
";

pub struct Crawler {
    pub fetcher: Fetcher,
    sites: Vec<Box<dyn Site>>,
    records: Mutex<Connection>,
}

pub fn visits(sites: &[Box<dyn Site>], target: &Target) -> Vec<(usize, String)> {
    let found = sites.iter().enumerate().flat_map(|(index, site)| {
        site.urls(target).into_iter().map(move |url| (index, url))
    });
    found.collect()
}

pub fn address(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

impl Crawler {
    pub fn new(database: &str, fetcher: Fetcher) -> Crawler {
        let records = Connection::open(database).expect("open database");
        records.execute_batch(SCHEMA).expect("records schema");
        Crawler {
            fetcher,
            sites: sites::all(),
            records: Mutex::new(records),
        }
    }

    pub async fn run(&self, target: &Target) -> Option<(usize, bool)> {
        let mut target = target.clone();
        let mut visited = HashSet::new();
        let mut saved = 0;
        let mut complete = true;
        for round in 0..ROUNDS {
            let mut planned = visits(&self.sites, &target);
            planned.retain(|(_, url)| visited.insert(url.clone()));
            let busy = |(_, url): &(usize, String)| self.fetcher.busy(address(url));
            complete &= !planned.iter().any(busy);
            planned.retain(|visit| !busy(visit));
            if round == 0 && planned.is_empty() && !complete {
                return None;
            }
            if planned.is_empty() {
                break;
            }
            let mut pages: FuturesUnordered<_> = planned
                .iter()
                .map(|(site, url)| async move {
                    let body = self.fetcher.get(address(url)).await;
                    let page = body.map(|body| self.sites[*site].parse(url, &body));
                    (*site, url, page)
                })
                .collect();
            while let Some((site, url, page)) = pages.next().await {
                let Some(page) = page else {
                    complete &= !self.fetcher.busy(address(url));
                    continue;
                };
                saved += self.save(self.sites[site].name(), &target, &page.entities);
                for link in page.links {
                    if !target.links.contains(&link) {
                        target.links.push(link);
                    }
                }
            }
        }
        Some((saved, complete))
    }

    fn save(&self, site: &str, target: &Target, entities: &[Entity]) -> usize {
        let reference = format!("{}:{}", target.kind.name(), target.id);
        let mut records = self.records.lock().unwrap();
        let saved = records.transaction().and_then(|transaction| {
            let mut saved = 0;
            {
                let sql = "INSERT OR REPLACE INTO records VALUES (?, ?, ?, ?, ?, ?, ?)";
                let mut insert = transaction.prepare_cached(sql)?;
                let useful = entities.iter().filter(|entity| !entity.id.is_empty());
                for entity in useful.filter(|entity| !entity.facts.is_empty()) {
                    let facts = serde_json::to_string(&entity.facts).expect("facts json");
                    let kind = entity.kind.name();
                    let values = params![
                        site,
                        kind,
                        entity.id,
                        entity.url,
                        reference,
                        facts,
                        now()
                    ];
                    saved += insert.execute(values)?;
                }
            }
            transaction.commit()?;
            Ok(saved)
        });
        saved.unwrap_or_default()
    }
}
