// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::dump::Line;
use facts::{Kind, Reader};
use std::io;
use std::path::Path;

pub fn read_parts(directory: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    for number in 0.. {
        let path = directory.join(format!("facts.bin.{number:03}"));
        if !path.exists() {
            break;
        }
        bytes.extend(std::fs::read(path)?);
    }
    Ok(bytes)
}

pub fn lookup(output: &Path, query: &str) -> io::Result<Vec<String>> {
    let bytes = read_parts(&output.join("current"))?;
    let reader = Reader::open(bytes)?;
    let parts: Vec<&str> = query.split(':').collect();
    let targets = match parts[..] {
        [site, kind, id] => Kind::parse(kind)
            .map(|kind| reader.find(site, kind, id))
            .unwrap_or_default(),
        [kind, id] => Kind::parse(kind).zip(id.parse().ok()).into_iter().collect(),
        _ => Vec::new(),
    };
    let rows = targets
        .into_iter()
        .flat_map(|(kind, id)| reader.target(kind, id));
    let lines = rows.map(|row| serde_json::to_string(&Line::from(&row)));
    lines.map(|line| line.map_err(io::Error::other)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dump::{tests::row, write};
    use facts::{Fact, Row};
    use std::time::Instant;

    fn word(seed: u64) -> String {
        const SYLLABLES: [&str; 16] = [
            "ka", "lo", "mi", "ren", "tas", "vel", "or", "un", "sha", "dri", "pel", "no",
            "bra", "ith", "qua", "zo",
        ];
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let length = 2 + state % 3;
        let syllables = (0..length).map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            SYLLABLES[(state % 16) as usize]
        });
        syllables.collect()
    }

    fn generated(targets: u32) -> impl Iterator<Item = Row> {
        const SITES: [&str; 4] = ["fantlab", "goodreads", "isfdb", "wikidata"];
        const FIELDS: [&str; 8] = [
            "title", "author", "date", "genre", "series", "award", "pages", "isbn",
        ];
        (1..=targets).flat_map(|target| {
            let sites = 1 + target % 4;
            SITES[..sites as usize].iter().map(move |site| {
                let seed = u64::from(target);
                let id = (seed * 7919 % 9_000_000).to_string();
                let mut row = row(site, Kind::Book, &id, (Kind::Book, target));
                row.url = format!("https://{site}.example/work/{id}");
                for (number, field) in FIELDS.iter().enumerate() {
                    let value = format!("{} {}", word(seed), word(seed + number as u64));
                    let popular = word(number as u64 * 31 + seed % 50);
                    let value = if number % 3 == 0 { popular } else { value };
                    row.facts.push(Fact {
                        field: field.to_string(),
                        value,
                        detail: if number == 4 {
                            "3".into()
                        } else {
                            String::new()
                        },
                        sites: 0,
                    });
                }
                row
            })
        })
    }

    #[test]
    #[ignore]
    fn benchmark() {
        let targets = 1_000_000;
        let output = std::env::temp_dir().join("crawler-benchmark");
        let _ = std::fs::remove_dir_all(&output);
        let started = Instant::now();
        let directory = write(
            &output,
            "crawl-bench",
            "r1",
            generated(targets),
            256 << 20,
            |_, _| {},
            |_| Ok(()),
        )
        .unwrap();
        println!("build {:?}", started.elapsed());
        for entry in std::fs::read_dir(&directory).unwrap() {
            let entry = entry.unwrap();
            println!(
                "{:?} {}",
                entry.file_name(),
                entry.metadata().unwrap().len()
            );
        }
        let bytes = read_parts(&directory).unwrap();
        let started = Instant::now();
        let reader = Reader::open(bytes.as_slice()).unwrap();
        println!("open {:?}", started.elapsed());
        let started = Instant::now();
        let lookups = 100_000u32;
        let found: usize = (0..lookups)
            .map(|number| reader.target(Kind::Book, number * 7 % targets + 1).len())
            .sum();
        println!("target lookup {:?}", started.elapsed() / lookups);
        let started = Instant::now();
        let found_refs: usize = (0..lookups)
            .map(|number| {
                let id =
                    (u64::from(number * 7 % targets + 1) * 7919 % 9_000_000).to_string();
                reader.find("fantlab", Kind::Book, &id).len()
            })
            .sum();
        println!("ref lookup {:?}", started.elapsed() / lookups);
        assert!(found > 0 && found_refs > 0);
    }
}
