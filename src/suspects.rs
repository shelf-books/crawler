// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::sites::fields::*;
use facts::{Fact, Kind, Row};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};

pub const FILE: &str = "suspects.jsonl";
const YEARS_APART: u32 = 2;
const ERA_UNCLEAR: u32 = 1000;
const OTHERS_SHOWN: usize = 5;
const TEXTS: [&str; 13] = [
    TITLE,
    ALT_TITLE,
    ORIGINAL_TITLE,
    AUTHOR,
    SERIES,
    NAME,
    ALT_NAME,
    ORIGINAL_NAME,
    LEGAL_NAME,
    PSEUDONYM,
    INFLUENCE,
    BIRTHPLACE,
    DEATHPLACE,
];
const SHARED: &str =
    "SELECT site, kind, id, group_concat(substr(target, length(kind) + 2))
    FROM records WHERE target >= kind || ':' AND target < kind || ';'
    GROUP BY site, kind, id HAVING count(*) > 1";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Suspect {
    pub kind: Kind,
    pub id: u32,
    pub check: &'static str,
    pub detail: String,
}

pub struct Report<W: Write> {
    output: W,
    pub counts: BTreeMap<&'static str, u64>,
}

impl<W: Write> Report<W> {
    pub fn new(output: W) -> Report<W> {
        Report {
            output,
            counts: BTreeMap::new(),
        }
    }

    pub fn add(&mut self, suspect: &Suspect) -> io::Result<()> {
        serde_json::to_writer(&mut self.output, suspect)?;
        self.output.write_all(b"\n")?;
        *self.counts.entry(suspect.check).or_default() += 1;
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<BTreeMap<&'static str, u64>> {
        self.output.flush()?;
        Ok(self.counts)
    }
}

fn facts<'a>(rows: &[&'a Row], field: &str) -> impl Iterator<Item = (&'a Row, &'a Fact)> {
    rows.iter().flat_map(move |row| {
        let found = row.facts.iter().filter(move |fact| fact.field == field);
        found.map(move |fact| (*row, fact))
    })
}

fn year(text: &str) -> Option<u32> {
    let year = text.split('-').next()?;
    (year.len() == 4).then(|| year.parse().ok())?
}

fn years<'a>(rows: &[&'a Row], field: &str) -> Vec<(u32, &'a Row)> {
    let dated = facts(rows, field);
    dated
        .filter_map(|(row, fact)| Some((year(&fact.value)?, row)))
        .collect()
}

fn source(row: &Row) -> String {
    format!("{}:{}", row.site, row.id)
}

fn apart(rows: &[&Row], field: &str) -> Option<String> {
    let stated = rows.iter().map(|row| (*row, years(&[*row], field)));
    let stated: Vec<_> = stated.filter(|(_, years)| !years.is_empty()).collect();
    let differ = |left: &[(u32, &Row)], right: &[(u32, &Row)]| {
        let close = |year: u32| right.iter().any(|(other, _)| near(year, *other));
        !left.iter().any(|(year, _)| close(*year))
    };
    let conflicting = stated
        .iter()
        .any(|(_, left)| stated.iter().any(|(_, right)| differ(left, right)));
    let shown = stated.iter().flat_map(|(row, years)| {
        let years = years.iter().map(|(year, _)| *year).collect::<BTreeSet<_>>();
        years
            .into_iter()
            .map(|year| format!("{year} {}", source(row)))
    });
    conflicting.then(|| shown.collect::<Vec<_>>().join(" | "))
}

fn near(left: u32, right: u32) -> bool {
    left.abs_diff(right) < YEARS_APART
}

fn died_first(rows: &[&Row]) -> Option<String> {
    rows.iter().find_map(|row| {
        let born = years(&[*row], BORN)
            .into_iter()
            .map(|found| found.0)
            .min()?;
        let died = years(&[*row], DIED)
            .into_iter()
            .map(|found| found.0)
            .max()?;
        (died < born && born >= ERA_UNCLEAR)
            .then(|| format!("born {born}, died {died} {}", source(row)))
    })
}

fn early_award(rows: &[&Row]) -> Option<String> {
    let published = years(rows, FIRST_PUBLISHED);
    let first = published.iter().map(|found| found.0).min()?;
    facts(rows, AWARD).find_map(|(row, fact)| {
        let won = fact.detail.split(' ').find_map(year)?;
        let shown = format!("{} {won}, published {first}", fact.value);
        (won + YEARS_APART <= first).then(|| format!("{shown} {}", source(row)))
    })
}

fn series_title(rows: &[&Row]) -> Option<String> {
    let mut originals = facts(rows, ORIGINAL_TITLE);
    let (row, title) = originals.find(|(row, title)| later_part(row, &title.value))?;
    Some(format!("{} {}", title.value, source(row)))
}

fn later_part(row: &Row, title: &str) -> bool {
    let rows = [row];
    let series = facts(&rows, SERIES);
    let named = series.filter(|(_, series)| normal(&series.value) == normal(title));
    let ids: Vec<&str> = named.map(|(_, series)| series.detail.as_str()).collect();
    let mut positions = facts(&rows, SERIES_POSITION);
    positions.any(|(_, position)| {
        let number: f32 = position.value.parse().unwrap_or_default();
        number > 1.0 && ids.contains(&position.detail.as_str())
    })
}

fn broken(row: &Row) -> Option<String> {
    let texts = row
        .facts
        .iter()
        .filter(|fact| TEXTS.contains(&&*fact.field));
    let texts: Vec<&Fact> = texts.collect();
    let cut = |fact: &Fact| {
        texts.iter().any(|other| {
            let rest = other.value.strip_prefix(&fact.value);
            let same = other.field == fact.field && other.detail == fact.detail;
            let inside = rest.is_some_and(|rest| rest.starts_with(char::is_alphabetic));
            same && fact.field == INFLUENCE && inside
        })
    };
    let found = texts
        .iter()
        .find(|fact| fact.value.contains(char::REPLACEMENT_CHARACTER) || cut(fact))?;
    Some(format!("{} {} {}", found.field, found.value, source(row)))
}

pub fn suspects(group: &[Row]) -> Vec<Suspect> {
    let Some((kind, id)) = group.first().map(|row| row.target) else {
        return Vec::new();
    };
    let own: Vec<&Row> = group.iter().filter(|row| row.kind == kind).collect();
    let checks = [
        ("birth_dates", apart(&own, BORN)),
        ("death_dates", apart(&own, DIED)),
        ("died_before_born", died_first(&own)),
        ("award_before_publication", early_award(&own)),
        ("original_title_is_series", series_title(&own)),
        ("broken_text", own.iter().find_map(|row| broken(row))),
    ];
    let found = checks.into_iter().filter_map(|(check, detail)| {
        Some(Suspect {
            kind,
            id,
            check,
            detail: detail?,
        })
    });
    found.collect()
}

pub fn shared(
    records: &Connection,
    mut visit: impl FnMut(&Suspect) -> io::Result<()>,
) -> io::Result<()> {
    let mut select = records.prepare(SHARED).map_err(io::Error::other)?;
    let mut rows = select.query([]).map_err(io::Error::other)?;
    while let Some(row) = rows.next().map_err(io::Error::other)? {
        let text = |column| row.get::<_, String>(column).map_err(io::Error::other);
        let (site, kind, id, targets) = (text(0)?, text(1)?, text(2)?, text(3)?);
        let Some(kind) = Kind::parse(&kind) else {
            continue;
        };
        let targets: Vec<u32> = targets.split(',').flat_map(str::parse).collect();
        for &target in &targets {
            let others = targets.iter().filter(|other| **other != target);
            let others = others.take(OTHERS_SHOWN).map(u32::to_string);
            let others: Vec<String> = others.collect();
            visit(&Suspect {
                kind,
                id: target,
                check: "shared_record",
                detail: format!("{site}:{id} also on {}", others.join(", ")),
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dump::tests::row;
    use crate::verify::derived;

    const BOOK: (Kind, u32) = (Kind::Book, 7);
    const AUTHOR: (Kind, u32) = (Kind::Author, 3);

    fn with(site: &str, target: (Kind, u32), facts: &[(&str, &str, &str)]) -> Row {
        let mut row = row(site, target.0, "42", target);
        let facts = facts
            .iter()
            .map(|(field, value, detail)| derived(field, value, detail));
        row.facts.extend(facts);
        row
    }

    fn checks(group: &[Row]) -> Vec<&'static str> {
        let found = suspects(group);
        found.iter().map(|suspect| suspect.check).collect()
    }

    #[test]
    fn finds_dates_that_cannot_belong_together() {
        let first = [("born", "1950-05-12", ""), ("born", "1954", "")];
        let close = with("isfdb", AUTHOR, &[("born", "1951", "")]);
        let group = [with("wikidata", AUTHOR, &first), close.clone()];
        assert!(checks(&group).is_empty());
        let other = [("born", "1932", ""), ("died", "1920", "")];
        let ancient = [("born", "0412", ""), ("died", "0323", "")];
        assert!(checks(&[with("goodreads", AUTHOR, &ancient)]).is_empty());
        let group = [close, with("goodreads", AUTHOR, &other)];
        assert_eq!(checks(&group), ["birth_dates", "died_before_born"]);
        assert_eq!(
            suspects(&group)[0].detail,
            "1951 isfdb:42 | 1932 goodreads:42"
        );
    }

    #[test]
    fn finds_awards_and_titles_of_another_book() {
        let facts = [
            ("first_published", "1987", ""),
            ("award", "Lantern Prize", "won 1986 Novel"),
            ("original_title", "Orchards", ""),
            ("series", "Orchards", "55"),
            ("series_position", "1", "55"),
        ];
        assert!(checks(&[with("goodreads", BOOK, &facts)]).is_empty());
        let mut facts = facts;
        facts[1].2 = "won 1975 Novel";
        facts[4].1 = "3";
        let found = checks(&[with("goodreads", BOOK, &facts)]);
        assert_eq!(
            found,
            ["award_before_publication", "original_title_is_series"]
        );
    }

    #[test]
    fn finds_broken_and_cut_names() {
        let lost = with("isfdb", AUTHOR, &[("name", "Mira Hollow\u{fffd}y", "")]);
        assert_eq!(checks(&[lost]), ["broken_text"]);
        let cut = [("influence", "Ida W", "8"), ("influence", "Ida Wren", "8")];
        assert_eq!(checks(&[with("goodreads", AUTHOR, &cut)]), ["broken_text"]);
        let whole = [("influence", "Ida W", "8"), ("influence", "Ida Wren", "9")];
        assert!(checks(&[with("goodreads", AUTHOR, &whole)]).is_empty());
    }

    #[test]
    fn finds_records_shared_by_targets_of_their_kind() {
        let records = crate::crawl::open_records(":memory:");
        let insert = "INSERT INTO records (site, kind, id, url, target, facts, fetched)
                      VALUES ('isfdb', 'author', ?1, '', ?2, '[]', 0)";
        for (id, target) in [("5", "author:3"), ("5", "author:9"), ("5", "book:7")] {
            records.execute(insert, [id, target]).unwrap();
        }
        records.execute(insert, ["6", "author:3"]).unwrap();
        let mut report = Report::new(Vec::new());
        shared(&records, |suspect| report.add(suspect)).unwrap();
        let lines = String::from_utf8(report.output).unwrap();
        let first = concat!(
            r#"{"kind":"author","id":3,"check":"shared_record","#,
            r#""detail":"isfdb:5 also on 9"}"#
        );
        assert_eq!(lines.lines().next(), Some(first));
        assert_eq!(lines.lines().count(), 2);
    }
}
