use crate::fetch::{Fetcher, now};
use crate::sites::{self, Entity, Fact, Site, Target};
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
CREATE TABLE IF NOT EXISTS history (
    site TEXT NOT NULL, kind TEXT NOT NULL, id TEXT NOT NULL, target TEXT NOT NULL,
    facts TEXT NOT NULL, until INTEGER NOT NULL);
";

const COLUMNS: [&str; 2] = [
    "ALTER TABLE records ADD COLUMN changed INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE records ADD COLUMN modified TEXT NOT NULL DEFAULT ''",
];

pub fn open_records(database: &str) -> Connection {
    let records = Connection::open(database).expect("open database");
    records.execute_batch(SCHEMA).expect("records schema");
    for column in COLUMNS {
        let _ = records.execute(column, []);
    }
    records
}

fn save_entity(
    transaction: &rusqlite::Transaction,
    site: &str,
    reference: &str,
    entity: &Entity,
    modified: &str,
) -> rusqlite::Result<usize> {
    let kind = entity.kind.name();
    let key = params![site, kind, entity.id, reference];
    let facts = serde_json::to_string(&entity.facts).expect("facts json");
    let sql =
        "SELECT facts FROM records WHERE site = ? AND kind = ? AND id = ? AND target = ?";
    let mut select = transaction.prepare_cached(sql)?;
    let old: Option<String> = select.query_row(key, |row| row.get(0)).ok();
    if old.as_deref() == Some(facts.as_str()) {
        let sql = "UPDATE records SET url = ?, fetched = ?, modified = ?
                   WHERE site = ? AND kind = ? AND id = ? AND target = ?";
        let values = params![
            entity.url,
            now(),
            modified,
            site,
            kind,
            entity.id,
            reference
        ];
        return transaction.prepare_cached(sql)?.execute(values);
    }
    let old: Vec<Fact> = old
        .and_then(|old| serde_json::from_str(&old).ok())
        .unwrap_or_default();
    let removed: Vec<&Fact> = old
        .iter()
        .filter(|fact| !entity.facts.contains(fact))
        .collect();
    if !removed.is_empty() {
        let removed = serde_json::to_string(&removed).expect("facts json");
        let sql = "INSERT INTO history VALUES (?, ?, ?, ?, ?, ?)";
        let values = params![site, kind, entity.id, reference, removed, now()];
        transaction.prepare_cached(sql)?.execute(values)?;
    }
    let sql = "INSERT OR REPLACE INTO records
               (site, kind, id, url, target, facts, fetched, changed, modified)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)";
    let values = params![
        site,
        kind,
        entity.id,
        entity.url,
        reference,
        facts,
        now(),
        now(),
        modified
    ];
    transaction.prepare_cached(sql)?.execute(values)
}

pub fn save(
    records: &mut Connection,
    site: &str,
    target: &Target,
    entities: &[Entity],
    modified: &str,
) -> rusqlite::Result<usize> {
    let reference = format!("{}:{}", target.kind.name(), target.id);
    let transaction = records.transaction()?;
    let mut saved = 0;
    let useful = entities.iter().filter(|entity| !entity.id.is_empty());
    for entity in useful.filter(|entity| !entity.facts.is_empty()) {
        saved += save_entity(&transaction, site, &reference, entity, modified)?;
    }
    transaction.commit()?;
    Ok(saved)
}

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
        Crawler {
            fetcher,
            sites: sites::all(),
            records: Mutex::new(open_records(database)),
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
                let modified = self.fetcher.modified(address(url));
                let name = self.sites[site].name();
                let mut records = self.records.lock().unwrap();
                let stored = save(&mut records, name, &target, &page.entities, &modified);
                saved += stored.unwrap_or_default();
                for link in page.links {
                    if !target.links.contains(&link) {
                        target.links.push(link);
                    }
                }
            }
        }
        Some((saved, complete))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sites::Kind;

    #[test]
    fn keeps_replaced_facts_and_the_time_of_the_change() {
        let mut records = open_records(":memory:");
        let target = Target {
            kind: Kind::Book,
            id: 7,
            name: "The Glass Orchard".into(),
            author: "Mira Holloway".into(),
            language: "en".into(),
            links: Vec::new(),
        };
        let mut book = Entity::new(Kind::Book, "4242", "https://isfdb.example/4242");
        book.add("rating", "8.1", "10");
        book.add("title", "The Glass Orchard", "");
        assert_eq!(
            save(&mut records, "isfdb", &target, &[book.clone()], "").unwrap(),
            1
        );
        records
            .execute("UPDATE records SET changed = 5", [])
            .unwrap();
        save(
            &mut records,
            "isfdb",
            &target,
            &[book.clone()],
            "2026-12-01",
        )
        .unwrap();
        let read = |records: &Connection, sql: &str| -> String {
            records.query_row(sql, [], |row| row.get(0)).unwrap()
        };
        let stamp = "SELECT changed || ' ' || modified FROM records";
        assert_eq!(read(&records, stamp), "5 2026-12-01");

        book.facts[0].value = "8.3".into();
        save(&mut records, "isfdb", &target, &[book], "").unwrap();
        assert_ne!(
            read(&records, "SELECT CAST(changed AS TEXT) FROM records"),
            "5"
        );
        let removed = read(&records, "SELECT facts FROM history");
        assert_eq!(
            removed,
            r#"[{"field":"rating","value":"8.1","detail":"10"}]"#
        );
    }
}
