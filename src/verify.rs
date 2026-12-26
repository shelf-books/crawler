// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::sites::fields::*;
use crate::sites::{Kind, LANGUAGES, all};
use facts::{Fact, Row, isbn13};
use std::collections::{HashMap, HashSet};

pub const MATCH: &str = "match";
pub const CONFLICT: &str = "conflict";
pub const CHANGED: &str = "changed";
pub const MODIFIED: &str = "modified";
const DERIVED: [&str; 4] = [MATCH, CONFLICT, CHANGED, MODIFIED];
const DATES: [&str; 4] = [BORN, DIED, FIRST_PUBLISHED, PUBLISHED];
const SINGLE: [&str; 7] = [
    BORN,
    DIED,
    BIRTHPLACE,
    DEATHPLACE,
    GENDER,
    FIRST_PUBLISHED,
    ORIGINAL_LANGUAGE,
];
const PLACES: [&str; 2] = [BIRTHPLACE, DEATHPLACE];
const NAMES: [&str; 4] = [TITLE, ORIGINAL_TITLE, NAME, ORIGINAL_NAME];
const ISBNS: [&str; 3] = [ISBN13, ISBN10, EDITION];
const BOOK: [&str; 6] = [TITLE, AUTHOR, FIRST_PUBLISHED, ISBN13, LANGUAGE, GENRE];
const AUTHOR_FIELDS: [&str; 5] = [NAME, BORN, NATIONALITY, IMAGE, GENRE];
const SERIES_FIELDS: [&str; 2] = [TITLE, PART];

pub fn expected(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Book => &BOOK,
        Kind::Author => &AUTHOR_FIELDS,
        Kind::Series => &SERIES_FIELDS,
    }
}

fn family(field: &str) -> &str {
    match field {
        ISBN10 | EDITION => ISBN13,
        ALT_TITLE | ORIGINAL_TITLE => TITLE,
        ALT_NAME | ORIGINAL_NAME | LEGAL_NAME => NAME,
        LANGUAGE => ORIGINAL_LANGUAGE,
        other => other,
    }
}

fn canonical(field: &str, value: &str) -> String {
    if family(field) == ISBN13 {
        return isbn13(value).unwrap_or_else(|| value.to_string());
    }
    if DATES.contains(&field) {
        return value.trim().to_string();
    }
    if family(field) == ORIGINAL_LANGUAGE {
        return language(value);
    }
    if PLACES.contains(&field) {
        return normal(value.split(',').next().unwrap_or_default());
    }
    let kept = normal(value);
    if kept.is_empty() {
        return value.to_lowercase();
    }
    kept
}

fn language(value: &str) -> String {
    let named = normal(value);
    let code = LANGUAGES
        .iter()
        .find(|(name, _)| named.ends_with(&normal(name)));
    code.map_or(named, |(_, code)| code.to_string())
}

fn agrees(field: &str, left: &str, right: &str) -> bool {
    if !DATES.contains(&field) {
        return left == right;
    }
    let within = |long: &str, short: &str| {
        long.strip_prefix(short)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
    };
    within(left, right) || within(right, left)
}

fn linked_site(prefix: &str, sites: &[&str]) -> Option<String> {
    if prefix == "goodreads-work" {
        return Some("goodreads-editions".into());
    }
    if sites.contains(&prefix) {
        return Some(prefix.into());
    }
    let (base, _) = prefix.rsplit_once('-')?;
    sites.contains(&base).then(|| base.into())
}

fn id_keys(row: &Row, sites: &[&str]) -> Vec<String> {
    let kind = row.kind.name();
    let own = format!("{}:{kind}:{}", row.site, row.id);
    let links = row.facts.iter().filter(|fact| fact.field == LINK);
    let links = links.filter_map(|fact| {
        let (prefix, id) = fact.value.split_once(':')?;
        Some(format!("{}:{kind}:{id}", linked_site(prefix, sites)?))
    });
    let books = row.facts.iter().filter(|_| row.kind == Kind::Book);
    let isbns = books.filter(|fact| ISBNS.contains(&fact.field.as_str()));
    let isbns = isbns.filter_map(|fact| Some(format!("isbn:{}", isbn13(&fact.value)?)));
    [own].into_iter().chain(links).chain(isbns).collect()
}

fn name_keys(row: &Row) -> Vec<String> {
    let names = row
        .facts
        .iter()
        .filter(|fact| NAMES.contains(&fact.field.as_str()));
    let names = names.map(|fact| normal(&fact.value));
    let names = names.filter(|name| name.chars().count() >= 3);
    names
        .map(|name| format!("{}:{name}", row.kind.name()))
        .collect()
}

fn root(parents: &mut [usize], mut item: usize) -> usize {
    while parents[item] != item {
        parents[item] = parents[parents[item]];
        item = parents[item];
    }
    item
}

fn grouped(keys: &[Vec<String>]) -> Vec<usize> {
    let mut parents: Vec<usize> = (0..keys.len()).collect();
    let mut first: HashMap<&str, usize> = HashMap::new();
    for (index, row_keys) in keys.iter().enumerate() {
        for key in row_keys {
            let other = *first.entry(key).or_insert(index);
            let (left, right) = (root(&mut parents, other), root(&mut parents, index));
            parents[left] = right;
        }
    }
    (0..keys.len())
        .map(|item| root(&mut parents, item))
        .collect()
}

fn sizes(groups: &[usize]) -> HashMap<usize, usize> {
    let mut sizes = HashMap::new();
    for group in groups {
        *sizes.entry(*group).or_default() += 1;
    }
    sizes
}

pub struct Matched {
    pub clusters: Vec<usize>,
    pub bases: Vec<&'static str>,
}

pub fn matched(rows: &[Row], target: Kind) -> Matched {
    let names: Vec<&str> = all().iter().map(|site| site.name()).collect();
    let strong: Vec<Vec<String>> = rows.iter().map(|row| id_keys(row, &names)).collect();
    let mut every = strong.clone();
    for (keys, row) in every.iter_mut().zip(rows) {
        keys.extend(name_keys(row));
    }
    let (strong, every) = (grouped(&strong), grouped(&every));
    let (strong_sizes, every_sizes) = (sizes(&strong), sizes(&every));
    let mut numbers: HashMap<usize, usize> = HashMap::new();
    let mut clusters = Vec::new();
    let mut bases = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let next = numbers.len() + 1;
        let cluster = match row.kind == target {
            true => 0,
            false => *numbers.entry(every[index]).or_insert(next),
        };
        clusters.push(cluster);
        let basis = if strong_sizes[&strong[index]] > 1 {
            "id"
        } else if every_sizes[&every[index]] > 1 {
            "name"
        } else if row.kind == target {
            "target"
        } else {
            "single"
        };
        bases.push(basis);
    }
    Matched { clusters, bases }
}

type Said = HashMap<(usize, String), Vec<(String, String)>>;
type Exact = HashMap<(usize, String, String), HashSet<String>>;

fn said(rows: &[Row], clusters: &[usize]) -> (Said, Exact) {
    let mut said: Said = HashMap::new();
    let mut exact: Exact = HashMap::new();
    for (row, cluster) in rows.iter().zip(clusters) {
        let facts = row
            .facts
            .iter()
            .filter(|fact| !DERIVED.contains(&&*fact.field));
        for fact in facts {
            let field = family(&fact.field).to_string();
            let value = canonical(&fact.field, &fact.value);
            let key = (*cluster, field.clone(), value.clone());
            exact.entry(key).or_default().insert(row.site.clone());
            if DATES.contains(&field.as_str()) || SINGLE.contains(&field.as_str()) {
                let entry = said.entry((*cluster, field)).or_default();
                entry.push((value, row.site.clone()));
            }
        }
    }
    (said, exact)
}

fn support(field: &str, value: &str, cluster: usize, said: &Said, exact: &Exact) -> u64 {
    if !DATES.contains(&field) {
        let key = (cluster, field.to_string(), value.to_string());
        return exact.get(&key).map_or(0, |sites| sites.len() as u64);
    }
    let others = &said[&(cluster, field.to_string())];
    let agreeing = others
        .iter()
        .filter(|(other, _)| agrees(field, value, other));
    let sites: HashSet<&str> = agreeing.map(|(_, site)| site.as_str()).collect();
    sites.len() as u64
}

fn conflict(field: &str, value: &str, site: &str, said: &[(String, String)]) -> Fact {
    let mut others: Vec<&str> = said
        .iter()
        .filter(|(other, by)| by != site && !agrees(field, value, other))
        .map(|(other, _)| other.as_str())
        .collect();
    others.sort_unstable();
    others.dedup();
    derived(CONFLICT, field, &others.join(" | "))
}

pub fn derived(field: &str, value: &str, detail: &str) -> Fact {
    Fact {
        field: field.into(),
        value: value.into(),
        detail: detail.into(),
        sites: 0,
    }
}

pub fn verify(group: &mut [Row]) -> Vec<&'static str> {
    let Some(target) = group.first().map(|row| row.target.0) else {
        return Vec::new();
    };
    let Matched { clusters, bases } = matched(group, target);
    let (said, exact) = said(group, &clusters);
    for (index, row) in group.iter_mut().enumerate() {
        let mut conflicts = Vec::new();
        for fact in row.facts.iter_mut() {
            if DERIVED.contains(&fact.field.as_str()) {
                continue;
            }
            let field = family(&fact.field);
            let value = canonical(&fact.field, &fact.value);
            let cluster = clusters[index];
            fact.sites = support(field, &value, cluster, &said, &exact);
            if SINGLE.contains(&field) {
                let others = &said[&(cluster, field.to_string())];
                conflicts.push(conflict(field, &value, &row.site, others));
            }
        }
        conflicts.retain(|fact| !fact.detail.is_empty());
        conflicts.dedup_by(|left, right| left.value == right.value);
        row.facts.extend(conflicts);
        let cluster = clusters[index].to_string();
        row.facts.push(derived(MATCH, &cluster, bases[index]));
    }
    missing(group, target)
}

fn missing(group: &[Row], target: Kind) -> Vec<&'static str> {
    let own = group.iter().filter(|row| row.kind == target);
    let present: HashSet<&str> = own
        .flat_map(|row| &row.facts)
        .map(|fact| family(&fact.field))
        .collect();
    let wanted = expected(target).iter();
    wanted
        .filter(|field| !present.contains(family(field)))
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dump::tests::row;

    fn with(mut row: Row, facts: &[(&str, &str, &str)]) -> Row {
        for (field, value, detail) in facts {
            row.facts.push(derived(field, value, detail));
        }
        row
    }

    fn fact<'a>(row: &'a Row, field: &str) -> &'a Fact {
        row.facts.iter().find(|fact| fact.field == field).unwrap()
    }

    #[test]
    fn counts_support_within_one_entity_only() {
        let book = (Kind::Book, 7);
        let mut group = vec![
            with(
                row("wikidata", Kind::Book, "Q900001", book),
                &[
                    ("isbn13", "9780306406157", ""),
                    ("link", "isfdb-title:4242", ""),
                ],
            ),
            with(
                row("isfdb", Kind::Book, "4242", book),
                &[
                    ("isbn10", "0-306-40615-2", ""),
                    ("first_published", "1987-03", ""),
                ],
            ),
            with(
                row("goodreads", Kind::Book, "77", book),
                &[
                    ("first_published", "1987", ""),
                    ("title", "The Glass Orchard", ""),
                ],
            ),
            with(
                row("wikidata", Kind::Author, "Q900002", book),
                &[("name", "Mira Holloway", ""), ("born", "1950-05-12", "")],
            ),
            with(
                row("goodreads", Kind::Author, "5", book),
                &[("name", "Mira  Holloway", ""), ("born", "1950", "")],
            ),
            with(
                row("isfdb", Kind::Author, "903", book),
                &[("name", "Ola Brenn", ""), ("born", "1950", "")],
            ),
        ];
        let missing = verify(&mut group);
        assert_eq!(fact(&group[0], "isbn13").sites, 2);
        assert_eq!(fact(&group[1], "first_published").sites, 2);
        assert_eq!(fact(&group[3], "born").sites, 2);
        assert_eq!(fact(&group[5], "born").sites, 1);
        let matches: Vec<(&str, &str)> = group
            .iter()
            .map(|row| fact(row, "match"))
            .map(|fact| (fact.value.as_str(), fact.detail.as_str()))
            .collect();
        assert_eq!(
            matches,
            [
                ("0", "id"),
                ("0", "id"),
                ("0", "target"),
                ("1", "name"),
                ("1", "name"),
                ("2", "single")
            ]
        );
        assert_eq!(missing, ["author", "language", "genre"]);
    }

    #[test]
    fn flags_contradictions_instead_of_choosing() {
        let author = (Kind::Author, 3);
        let mut group = vec![
            with(
                row("wikidata", Kind::Author, "Q900002", author),
                &[
                    ("born", "1950-05-12", ""),
                    ("gender", "female", ""),
                    ("birthplace", "Port Elva", ""),
                    ("deathplace", "Oak Bay", ""),
                ],
            ),
            with(
                row("fantlab", Kind::Author, "31", author),
                &[
                    ("born", "1951", ""),
                    ("gender", "Female", ""),
                    ("birthplace", "Port Elva, Northmark", ""),
                    ("deathplace", "Lund", ""),
                ],
            ),
            with(
                row("isfdb", Kind::Author, "901", author),
                &[("language", "American English", "Q7976")],
            ),
            with(
                row("goodreads", Kind::Author, "5", author),
                &[("original_language", "en", "")],
            ),
        ];
        verify(&mut group);
        let conflicts: Vec<&Fact> = group[0]
            .facts
            .iter()
            .filter(|fact| fact.field == CONFLICT)
            .collect();
        let conflicts: Vec<(&str, &str)> = conflicts
            .iter()
            .map(|fact| (fact.value.as_str(), fact.detail.as_str()))
            .collect();
        assert_eq!(conflicts, [("born", "1951"), ("deathplace", "lund")]);
        assert_eq!(fact(&group[0], "birthplace").sites, 2);
        assert_eq!(fact(&group[1], "conflict").detail, "1950-05-12");
        assert_eq!(fact(&group[1], "gender").sites, 2);
        assert_eq!(fact(&group[2], "language").sites, 2);
        assert!(!group[3].facts.iter().any(|fact| fact.field == CONFLICT));
    }
}
