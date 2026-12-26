// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::edits::{Detached, removed};
use crate::fetch::{Fetcher, now, open_database};
use crate::identity::fits;
use crate::sites::{self, Entity, Fact, Kind, Page, Site, Target};
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use rusqlite::{Connection, Transaction, params};
use std::collections::HashSet;
use std::sync::{Mutex, RwLock};

const ROUNDS: usize = 3;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS records (
    site TEXT NOT NULL, kind TEXT NOT NULL, id TEXT NOT NULL, url TEXT NOT NULL,
    target TEXT NOT NULL, facts TEXT NOT NULL, fetched INTEGER NOT NULL,
    PRIMARY KEY (site, kind, id, target));
CREATE TABLE IF NOT EXISTS history (
    site TEXT NOT NULL, kind TEXT NOT NULL, id TEXT NOT NULL, target TEXT NOT NULL,
    facts TEXT NOT NULL, until INTEGER NOT NULL);
";

const RETIRE: [&str; 2] = [
    "INSERT INTO history SELECT site, kind, id, target, facts, ?1 FROM records
     WHERE target = ?2 AND site = ?3 AND kind = ?4 AND id = ?5",
    "DELETE FROM records WHERE target = ?2 AND site = ?3 AND kind = ?4 AND id = ?5",
];

const SERIES_AS_BOOKS: &str = "SELECT target, site, kind, id FROM records AS book
    WHERE kind = 'book' AND EXISTS (SELECT 1 FROM records WHERE site = book.site
        AND kind = 'series' AND id = book.id AND target = book.target)";

type Key = (String, String, String);

const COLUMNS: [&str; 2] = [
    "ALTER TABLE records ADD COLUMN changed INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE records ADD COLUMN modified TEXT NOT NULL DEFAULT ''",
];

pub fn open_records(database: &str) -> Connection {
    let records = open_database(database).expect("open database");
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

fn retire(
    transaction: &Transaction,
    reference: &str,
    keys: &[Key],
) -> rusqlite::Result<()> {
    for (site, kind, id) in keys {
        for sql in RETIRE {
            let values = params![now(), reference, site, kind, id];
            transaction.prepare_cached(sql)?.execute(values)?;
        }
    }
    Ok(())
}

fn keys_where(
    records: &Connection,
    sql: &str,
    values: &[&str],
) -> rusqlite::Result<Vec<Key>> {
    let mut select = records.prepare_cached(sql)?;
    let rows = select.query_map(rusqlite::params_from_iter(values), |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })?;
    rows.collect()
}

pub fn prune(
    records: &mut Connection,
    target: &Target,
    kept: &HashSet<Key>,
    failed: &HashSet<&str>,
) -> rusqlite::Result<()> {
    let reference = format!("{}:{}", target.kind.name(), target.id);
    let sql = "SELECT site, kind, id FROM records WHERE target = ?";
    let mut stale = keys_where(records, sql, &[&reference])?;
    stale.retain(|key| !kept.contains(key) && !failed.contains(key.0.as_str()));
    let transaction = records.transaction()?;
    retire(&transaction, &reference, &stale)?;
    transaction.commit()
}

const STORED: &str = "SELECT site, records.kind, records.id, url, facts,
        records.target, queue.target
    FROM records LEFT JOIN queue
    ON queue.kind = substr(records.target, 1, instr(records.target, ':') - 1)
        AND queue.id = CAST(substr(records.target, instr(records.target, ':') + 1)
            AS INTEGER)";

fn misplaced(target: Option<&str>, entity: Entity) -> bool {
    let Some(target) = target else {
        return true;
    };
    let Ok(target) = serde_json::from_str::<Target>(target) else {
        return false;
    };
    let subject = target.kind == Kind::Author || target.kind == entity.kind;
    let page = Page {
        entities: vec![entity],
        links: Vec::new(),
    };
    subject && !fits(&target, &page)
}

fn misplaced_records(records: &Connection) -> rusqlite::Result<Vec<(String, Key)>> {
    let mut select = records.prepare(STORED)?;
    let mut rows = select.query([])?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        let (site, kind, id): Key = (row.get(0)?, row.get(1)?, row.get(2)?);
        let facts = serde_json::from_str(&row.get::<_, String>(4)?);
        let (Some(known), Ok(facts)) = (Kind::parse(&kind), facts) else {
            continue;
        };
        let entity = Entity {
            kind: known,
            id: id.clone(),
            url: row.get(3)?,
            facts,
        };
        if misplaced(row.get::<_, Option<String>>(6)?.as_deref(), entity) {
            found.push((row.get(5)?, (site, kind, id)));
        }
    }
    Ok(found)
}

fn series_as_books(records: &Connection) -> rusqlite::Result<Vec<(String, Key)>> {
    let mut select = records.prepare(SERIES_AS_BOOKS)?;
    let rows = select.query_map([], |row| {
        Ok((row.get(0)?, (row.get(1)?, row.get(2)?, row.get(3)?)))
    })?;
    rows.collect()
}

pub fn recheck(records: &mut Connection) -> rusqlite::Result<usize> {
    let mut misplaced = misplaced_records(records)?;
    misplaced.extend(series_as_books(records)?);
    let transaction = records.transaction()?;
    for (reference, key) in &misplaced {
        retire(&transaction, reference, std::slice::from_ref(key))?;
    }
    transaction.commit()?;
    Ok(misplaced.len())
}

pub fn detach(records: &mut Connection, detached: &Detached) -> rusqlite::Result<usize> {
    let sql = "SELECT site, kind, id FROM records
               WHERE target = ?1 AND (url = ?2 OR site || ':' || id = ?2)";
    let transaction = records.transaction()?;
    let mut count = 0;
    for ((kind, id), links) in detached {
        let reference = format!("{}:{id}", kind.name());
        for link in links {
            let found = keys_where(&transaction, sql, &[&reference, link])?;
            count += found.len();
            retire(&transaction, &reference, &found)?;
        }
    }
    transaction.commit()?;
    Ok(count)
}

fn accepted(target: &Target, site: &str, page: Page, detached: &HashSet<String>) -> Page {
    let subject = page.entities.first();
    if subject.is_some_and(|subject| removed(detached, site, subject))
        || !fits(target, &page)
    {
        return Page::default();
    }
    let mut page = page;
    page.entities
        .retain(|entity| !removed(detached, site, entity));
    page
}

pub struct Crawler {
    pub fetcher: Fetcher,
    sites: Vec<Box<dyn Site>>,
    records: Mutex<Connection>,
    detached: RwLock<Detached>,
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
            detached: RwLock::default(),
        }
    }

    pub fn set_detached(&self, detached: Detached) -> rusqlite::Result<usize> {
        let removed = detach(&mut self.records.lock().unwrap(), &detached)?;
        *self.detached.write().unwrap() = detached;
        Ok(removed)
    }

    fn detached(&self, target: &Target) -> HashSet<String> {
        let detached = self.detached.read().unwrap();
        let found = detached.get(&(target.kind, target.id)).cloned();
        found.unwrap_or_default()
    }

    pub async fn run(&self, target: &Target) -> Option<(usize, bool)> {
        let detached = self.detached(target);
        let mut target = target.clone();
        target.links.retain(|link| !detached.contains(link));
        let mut visited = HashSet::new();
        let mut kept = HashSet::new();
        let mut failed = HashSet::new();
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
                let name = self.sites[site].name();
                let Some(page) = page else {
                    failed.insert(name);
                    complete &= !self.fetcher.busy(address(url));
                    continue;
                };
                let page = accepted(&target, name, page, &detached);
                let modified = self.fetcher.modified(address(url));
                let mut records = self.records.lock().unwrap();
                match save(&mut records, name, &target, &page.entities, &modified) {
                    Ok(count) => saved += count,
                    Err(error) => {
                        eprintln!("saving {url} failed: {error}");
                        complete = false;
                    }
                }
                for entity in &page.entities {
                    kept.insert((
                        name.into(),
                        entity.kind.name().into(),
                        entity.id.clone(),
                    ));
                }
                for link in page.links {
                    if !target.links.contains(&link) {
                        target.links.push(link);
                    }
                }
            }
        }
        if complete {
            let pruned =
                prune(&mut self.records.lock().unwrap(), &target, &kept, &failed);
            pruned.unwrap_or_else(|error| eprintln!("pruning failed: {error}"));
        }
        Some((saved, complete))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::Queue;

    #[test]
    fn keeps_replaced_facts_and_the_time_of_the_change() {
        let mut records = open_records(":memory:");
        let target = Target {
            kind: Kind::Book,
            id: 7,
            name: "The Glass Orchard".into(),
            names: Vec::new(),
            author: "Mira Holloway".into(),
            authors: Vec::new(),
            born: 0,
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

    #[test]
    fn saving_waits_for_another_writer() {
        let database = std::env::temp_dir().join("crawler-writers-test.db");
        let _ = std::fs::remove_file(&database);
        let path = database.to_str().unwrap();
        let (mut records, mut other) = (open_records(path), open_records(path));
        let target = Target {
            kind: Kind::Book,
            id: 7,
            name: "The Glass Orchard".into(),
            names: Vec::new(),
            author: "Mira Holloway".into(),
            authors: Vec::new(),
            born: 0,
            language: "en".into(),
            links: Vec::new(),
        };
        let mut book = Entity::new(Kind::Book, "4242", "https://isfdb.example/4242");
        book.add("title", "The Glass Orchard", "");
        let writing = other.transaction().unwrap();
        let insert = "INSERT INTO history VALUES ('', '', '', '', '', 0)";
        writing.execute(insert, []).unwrap();
        let saved = std::thread::scope(|scope| {
            let saving =
                scope.spawn(|| save(&mut records, "isfdb", &target, &[book], ""));
            std::thread::sleep(std::time::Duration::from_millis(100));
            writing.commit().unwrap();
            saving.join().unwrap()
        });
        assert_eq!(saved, Ok(1));
        std::fs::remove_file(database).unwrap();
    }

    #[test]
    fn a_series_is_no_book_as_well() {
        let mut records = open_records(":memory:");
        let target = Target {
            kind: Kind::Book,
            id: 7,
            name: "The Glass Orchard".into(),
            names: Vec::new(),
            author: String::new(),
            authors: Vec::new(),
            born: 0,
            language: "en".into(),
            links: Vec::new(),
        };
        let entity = |kind, id| {
            let mut entity = Entity::new(kind, id, "https://fantlab.example");
            entity.add("title", "Orchards", "");
            entity
        };
        let found = [
            entity(Kind::Book, "1"),
            entity(Kind::Series, "1"),
            entity(Kind::Book, "2"),
        ];
        save(&mut records, "fantlab", &target, &found, "").unwrap();
        let key = ("fantlab".into(), "book".into(), "1".into());
        assert_eq!(
            series_as_books(&records).unwrap(),
            [("book:7".to_string(), key)]
        );
    }

    #[test]
    fn retires_stale_and_detached_records() {
        let mut records = open_records(":memory:");
        let target = Target {
            kind: Kind::Author,
            id: 3,
            name: "Mira Holloway".into(),
            names: Vec::new(),
            author: String::new(),
            authors: Vec::new(),
            born: 0,
            language: "en".into(),
            links: Vec::new(),
        };
        let entity = |id: &str| {
            let mut author =
                Entity::new(Kind::Author, id, &format!("https://w.example/{id}"));
            author.add("name", "Mira Holloway", "");
            author
        };
        let found = [entity("Q900002"), entity("Q900009")];
        save(&mut records, "wikidata", &target, &found, "").unwrap();
        save(&mut records, "isfdb", &target, &[entity("901")], "").unwrap();
        let count = |records: &Connection, table: &str| -> i64 {
            let sql = format!("SELECT count(*) FROM {table}");
            records.query_row(&sql, [], |row| row.get(0)).unwrap()
        };

        let kept =
            HashSet::from([("wikidata".into(), "author".into(), "Q900002".into())]);
        prune(&mut records, &target, &kept, &HashSet::from(["isfdb"])).unwrap();
        assert_eq!(count(&records, "records"), 2);
        assert_eq!(count(&records, "history"), 1);

        let detached = Detached::from([(
            (Kind::Author, 3),
            HashSet::from(["wikidata:Q900002".to_string()]),
        )]);
        assert_eq!(detach(&mut records, &detached).unwrap(), 1);
        assert_eq!(count(&records, "records"), 1);

        let links = &detached[&(Kind::Author, 3)];
        let page = Page {
            entities: vec![entity("Q900002")],
            links: vec!["isfdb-author:902".into()],
        };
        let page = accepted(&target, "wikidata", page, links);
        assert!(page.entities.is_empty() && page.links.is_empty());
    }

    #[test]
    fn retires_records_of_other_people_and_of_targets_no_longer_queued() {
        let database = std::env::temp_dir().join("crawler-recheck-test.db");
        let _ = std::fs::remove_file(&database);
        let path = database.to_string_lossy();
        let author = |id, name: &str| Target {
            kind: Kind::Author,
            id,
            name: name.into(),
            names: Vec::new(),
            author: String::new(),
            authors: Vec::new(),
            born: 0,
            language: "en".into(),
            links: Vec::new(),
        };
        let mira = author(3, "Mira Holloway");
        let merged = author(4, "Ola Brenn");
        let person = |id, name| {
            let mut person = Entity::new(Kind::Author, id, "https://w.example");
            person.add("name", name, "");
            person
        };
        let people = [person("Q1", "Mira Holloway"), person("Q2", "Ola Brenn")];
        let mut records = open_records(&path);
        save(&mut records, "wikidata", &mira, &people, "").unwrap();
        save(&mut records, "wikidata", &merged, &people[1..], "").unwrap();
        let queue = Queue::open(&path);
        let seeded = queue.seed(|insert| {
            insert(&mira, 1);
            Ok(())
        });
        assert_eq!(seeded.unwrap(), 1);

        assert_eq!(recheck(&mut records).unwrap(), 2);
        let left = "SELECT group_concat(target || id) FROM records";
        let left: String = records.query_row(left, [], |row| row.get(0)).unwrap();
        assert_eq!(left, "author:3Q1");
        assert_eq!(recheck(&mut records).unwrap(), 0);
        std::fs::remove_file(database).unwrap();
    }
}
