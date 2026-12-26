// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::sites::{Kind, Target};
use catalogue::database::Database;
use catalogue::model::{AuthorRow, Details, EditionRow, Person, Records, read_card};
use catalogue::text::Cursor;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;

/// Works from this number on come from libraries, not from Open Library.
const LIBRARY_WORKS: u32 = 1_000_000_000;
const RELEASE_EVERY: usize = 10_000;
const ISBN_LINKS: usize = 3;
const NAMES: usize = 32;

#[derive(Deserialize)]
struct Index {
    release: String,
}

pub fn release(directory: &Path) -> std::io::Result<String> {
    let index = std::fs::read(directory.join("books.json"))?;
    let index: Index = serde_json::from_slice(&index)?;
    Ok(index.release)
}

/// The identifiers of a work's record and its own Open Library id, which it leaves out.
fn identifiers(details: &Details, work: u32) -> Vec<String> {
    let mut cursor = Cursor(&details.extras);
    cursor.pairs();
    let own = (work < LIBRARY_WORKS).then(|| format!("ol:OL{work}W"));
    let stated = cursor.texts().into_iter();
    let stated = stated.filter(|link| link.contains(':') && Some(link) != own.as_ref());
    own.clone().into_iter().chain(stated).collect()
}

fn isbn_links(details: &Details) -> impl Iterator<Item = String> + '_ {
    let isbns = details.isbns.iter().take(ISBN_LINKS);
    isbns.map(|key| format!("isbn:{}", catalogue::catalog::isbn13(*key)))
}

fn prefix(link: &str) -> &str {
    link.split_once(':').map_or("", |(prefix, _)| prefix)
}

fn majority(links: impl Iterator<Item = String>) -> Vec<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for link in links {
        *counts.entry(link).or_default() += 1;
    }
    let mut most: HashMap<&str, usize> = HashMap::new();
    for (link, count) in &counts {
        let best = most.entry(prefix(link)).or_default();
        *best = (*best).max(*count);
    }
    let kept = counts
        .iter()
        .filter(|(link, count)| most[prefix(link)] == **count);
    let mut kept: Vec<String> = kept.map(|(link, _)| link.clone()).collect();
    kept.sort_unstable();
    kept
}

fn common(names: impl Iterator<Item = String>, except: &str) -> Vec<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for name in names.filter(|name| !name.is_empty() && name != except) {
        *counts.entry(name).or_default() += 1;
    }
    let mut names: Vec<(String, usize)> = counts.into_iter().collect();
    names.sort_unstable_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(&right.0)));
    names.truncate(NAMES);
    names.into_iter().map(|(name, _)| name).collect()
}

fn most_common(names: impl Iterator<Item = String>) -> (String, Vec<String>) {
    let mut names = common(names, "");
    match names.is_empty() {
        true => (String::new(), names),
        false => (names.remove(0), names),
    }
}

fn languages(database: &Database) -> Vec<String> {
    let meta = String::from_utf8_lossy(database.bytes("meta"));
    let line = meta
        .lines()
        .find_map(|line| line.strip_prefix("languages="));
    line.unwrap_or_default()
        .split(',')
        .map(String::from)
        .collect()
}

fn ranks(keys: &[(u8, f32)]) -> Vec<u32> {
    let mut order: Vec<u32> = (0..keys.len() as u32).collect();
    order.sort_by(|&left, &right| {
        let (left, right) = (keys[left as usize], keys[right as usize]);
        left.0.cmp(&right.0).then(right.1.total_cmp(&left.1))
    });
    let mut ranks = vec![0; keys.len()];
    let mut rank = 0;
    for (place, &row) in order.iter().enumerate() {
        let previous = place.checked_sub(1).map(|place| order[place] as usize);
        let language = keys[row as usize].0;
        rank = match previous.is_some_and(|previous| keys[previous].0 == language) {
            true => rank + 1,
            false => 0,
        };
        ranks[row as usize] = rank;
    }
    ranks
}

/// Exact ranks shift with every release, which would rewrite the whole queue each time.
fn priority(rank: u32) -> i64 {
    i64::from(u32::BITS - rank.leading_zeros())
}

#[derive(Clone, Copy)]
struct Best {
    id: u32,
    row: u32,
    credit: u32,
}

fn release_now(database: &Database, count: usize) {
    if count.is_multiple_of(RELEASE_EVERY) {
        database.release_memory();
    }
}

pub fn each_target(
    path: &Path,
    mut visit: impl FnMut(&Target, i64),
) -> std::io::Result<()> {
    let (_, database) = Database::map_release(path)?;
    let languages = languages(&database);
    let rows: &[EditionRow] = database.column("editions");
    let authors: &[AuthorRow] = database.column("authors");
    let credit_authors: &[u32] = database.column("credit_authors");
    let credit_names = database.lists::<u8>("credit_starts", "credits");
    let cards = database.bytes("cards");

    let keys = rows.iter().enumerate().map(|(row, edition)| {
        release_now(&database, row);
        (edition.language, edition.popularity)
    });
    let ranks = ranks(&keys.collect::<Vec<_>>());
    let rank = |best: &Best| ranks[best.row as usize];

    let credit_name = |credit: u32| {
        let mut cursor = Cursor(credit_names.get(credit as usize));
        cursor.numbers();
        cursor.text()
    };
    let language = |row: u32| {
        let code = languages.get(rows[row as usize].language as usize);
        code.cloned().unwrap_or_default()
    };
    let people_records = Records::new(&database, "people");
    let mut records = people_records.reader();
    let details = Records::new(&database, "details");
    let mut details = details.reader();
    let titles = |edition: &Best| {
        let card = read_card(cards, rows[edition.row as usize].card);
        [card.title, card.alternate]
    };
    let mut books = Vec::with_capacity(rows.len());
    for (row, edition) in rows.iter().enumerate() {
        release_now(&database, row);
        books.push(Best {
            id: edition.work,
            row: row as u32,
            credit: 0,
        });
    }
    books.sort_unstable_by_key(|best| (best.id, rank(best), best.row));
    for (count, work) in books
        .chunk_by(|left, right| left.id == right.id)
        .enumerate()
    {
        release_now(&database, count);
        let best = work[0];
        let card = read_card(cards, rows[best.row as usize].card);
        let person = card.credits.first().and_then(|&credit| {
            Person::decode(&records(credit_authors[credit as usize] as usize))
        });
        let credited = |edition: &Best| {
            let credits = read_card(cards, rows[edition.row as usize].card).credits;
            credits.into_iter().map(credit_name).collect::<Vec<_>>()
        };
        let firsts = work
            .iter()
            .filter_map(|edition| credited(edition).into_iter().next());
        let (author, _) = most_common(firsts);
        let person_names = person.unwrap_or_default().names.into_iter();
        let everyone = work.iter().flat_map(credited).chain(person_names);
        let found = work.iter().map(|edition| details(edition.row as usize));
        let found: Vec<Details> =
            found.map(|record| Details::unpacked(&record)).collect();
        let works = work.iter().map(|edition| rows[edition.row as usize].work);
        let linked = found.iter().zip(works);
        let links =
            majority(linked.flat_map(|(details, work)| identifiers(details, work)));
        let (name, names) = most_common(work.iter().flat_map(titles));
        let book = Target {
            kind: Kind::Book,
            id: best.id,
            names,
            name,
            authors: common(everyone, &author),
            author,
            born: 0,
            language: language(best.row),
            links: links.into_iter().chain(isbn_links(&found[0])).collect(),
        };
        visit(&book, priority(rank(&best)));
    }
    // Each list has hundreds of megabytes, so they never exist at the same time.
    drop(books);
    let mut people = Vec::new();
    for (row, edition) in rows.iter().enumerate() {
        release_now(&database, row);
        for credit in read_card(cards, edition.card).credits {
            let id = authors[credit_authors[credit as usize] as usize].number;
            people.push(Best {
                id,
                row: row as u32,
                credit,
            });
        }
    }
    people.sort_unstable_by_key(|best| (best.id, rank(best), best.row));
    for (count, credits) in people
        .chunk_by(|left, right| left.id == right.id)
        .enumerate()
    {
        release_now(&database, count);
        let best = credits[0];
        let row = credit_authors[best.credit as usize] as usize;
        let person = Person::decode(&records(row)).unwrap_or_default();
        let credited = credits.iter().map(|credit| credit_name(credit.credit));
        let (name, mut names) = most_common(credited);
        names.extend(common(person.names.into_iter(), &name));
        let author = Target {
            kind: Kind::Author,
            id: best.id,
            names,
            name,
            author: String::new(),
            authors: Vec::new(),
            born: authors[row].born,
            language: language(best.row),
            links: person.identifiers,
        };
        visit(&author, priority(rank(&best)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_release_name() {
        let directory =
            std::env::temp_dir().join(format!("release-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let index = r#"{"format": 3, "release": "r7", "parts": []}"#;
        std::fs::write(directory.join("books.json"), index).unwrap();
        assert_eq!(release(&directory).unwrap(), "r7");
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn links_the_isbns_of_an_edition() {
        let key = catalogue::catalog::isbn_key("9780306406157").unwrap();
        let details = Details {
            isbns: vec![key],
            ..Details::default()
        };
        let links: Vec<String> = isbn_links(&details).collect();
        assert_eq!(links, ["isbn:9780306406157"]);
        assert_eq!(identifiers(&Details::default(), 7), ["ol:OL7W"]);
        assert!(identifiers(&Details::default(), LIBRARY_WORKS).is_empty());
    }

    #[test]
    fn keeps_the_links_most_editions_agree_on() {
        let links = [
            "wikidata:Q900001",
            "ol:OL7W",
            "wikidata:Q900002",
            "wikidata:Q900002",
            "ol:OL7W",
            "viaf:41",
            "viaf:42",
        ];
        let kept = majority(links.into_iter().map(String::from));
        let expected = ["ol:OL7W", "viaf:41", "viaf:42", "wikidata:Q900002"];
        assert_eq!(kept, expected);
    }

    #[test]
    fn keeps_the_most_common_other_titles() {
        let titles = [
            "Glass",
            "",
            "Orchard",
            "Glass",
            "The Glass Orchard",
            "Orchard",
        ];
        let titles = titles.into_iter().chain(["Glass"]).map(String::from);
        assert_eq!(
            common(titles.clone(), "The Glass Orchard"),
            ["Glass", "Orchard"]
        );
        let (name, others) = most_common(titles);
        assert_eq!((name.as_str(), others.len()), ("Glass", 2));
    }

    #[test]
    fn ranks_by_popularity_within_each_language() {
        let keys = [(1, 0.5), (0, 0.1), (1, 0.9), (0, 0.7)];
        assert_eq!(ranks(&keys), [1, 1, 0, 0]);
    }

    #[test]
    fn keeps_the_priority_of_a_slightly_shifted_rank() {
        assert_eq!([0, 1, 2, 3, 4].map(priority), [0, 1, 2, 2, 3]);
        assert_eq!(priority(1_500_000), priority(1_510_000));
    }
}
