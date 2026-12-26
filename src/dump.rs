// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::crawl::recheck;
use crate::fetch::{now, open_database};
use crate::sites::Kind;
use crate::suspects::{self, Report, Suspect, suspects};
use crate::verify::{CHANGED, CONFLICT, MODIFIED, derived, expected, verify};
use facts::{Builder, Counts, VERSION};
pub use facts::{Fact, Row};
use rusqlite::Connection;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

pub const PART_BYTES: u64 = 256 << 20;

#[derive(Serialize)]
pub struct Line<'a> {
    site: &'a str,
    kind: Kind,
    id: &'a str,
    url: &'a str,
    target: String,
    fetched: i64,
    facts: &'a [Fact],
}

impl<'a> From<&'a Row> for Line<'a> {
    fn from(row: &'a Row) -> Line<'a> {
        Line {
            site: &row.site,
            kind: row.kind,
            id: &row.id,
            url: &row.url,
            target: format!("{}:{}", row.target.0.name(), row.target.1),
            fetched: row.fetched,
            facts: &row.facts,
        }
    }
}

#[derive(Serialize, Debug)]
pub struct Listed {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Serialize, Debug)]
pub struct Whole {
    pub size: u64,
    pub sha256: String,
    pub parts: Vec<String>,
}

#[derive(Serialize, Debug)]
pub struct Manifest {
    pub format: u32,
    pub release: String,
    pub created: i64,
    pub catalogue: String,
    pub counts: Counts,
    pub facts_bin: Whole,
    pub files: Vec<Listed>,
    pub suspects: BTreeMap<&'static str, u64>,
    pub sites: BTreeMap<String, SiteStats>,
    pub completeness: BTreeMap<String, Completeness>,
}

pub fn date(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524
        - day_of_era / 146_096)
        / 365;
    let day_of_year =
        day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[derive(Serialize, Debug, Default)]
pub struct SiteStats {
    pub entities: u64,
    pub facts: u64,
    pub confirmed: u64,
    pub conflicts: u64,
    pub oldest: i64,
    pub newest: i64,
}

#[derive(Serialize, Debug, Default)]
pub struct Completeness {
    pub targets: u64,
    pub complete: u64,
    pub fields: BTreeMap<String, f64>,
}

#[derive(Default)]
struct Tally {
    sites: BTreeMap<String, SiteStats>,
    targets: BTreeMap<&'static str, (u64, u64, BTreeMap<&'static str, u64>)>,
}

impl Tally {
    fn add(&mut self, group: &[Row], missing: &[&str]) {
        for row in group {
            let stats = self.sites.entry(row.site.clone()).or_default();
            let counted = row.facts.iter().filter(|fact| fact.sites > 0);
            stats.entities += 1;
            stats.facts += counted.clone().count() as u64;
            stats.confirmed += counted.filter(|fact| fact.sites > 1).count() as u64;
            let conflicts = row.facts.iter().filter(|fact| fact.field == CONFLICT);
            stats.conflicts += conflicts.count() as u64;
            stats.oldest = match stats.oldest {
                0 => row.fetched,
                oldest => oldest.min(row.fetched),
            };
            stats.newest = stats.newest.max(row.fetched);
        }
        let kind = group[0].target.0;
        let (targets, complete, fields) = self.targets.entry(kind.name()).or_default();
        *targets += 1;
        *complete += u64::from(missing.is_empty());
        for field in expected(kind) {
            *fields.entry(field).or_default() += u64::from(!missing.contains(field));
        }
    }

    fn completeness(&self) -> BTreeMap<String, Completeness> {
        let percent =
            |count: u64, total: u64| (count * 1000 / total.max(1)) as f64 / 10.0;
        let kinds = self
            .targets
            .iter()
            .map(|(kind, (targets, complete, fields))| {
                let fields = fields
                    .iter()
                    .map(|(field, count)| (field.to_string(), percent(*count, *targets)));
                let completeness = Completeness {
                    targets: *targets,
                    complete: *complete,
                    fields: fields.collect(),
                };
                (kind.to_string(), completeness)
            });
        kinds.collect()
    }
}

fn checksum(path: &Path) -> io::Result<Listed> {
    let mut file = File::open(path)?;
    file.sync_all()?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    let mut size = 0;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
    let sha256 = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into();
    Ok(Listed { name, size, sha256 })
}

fn split(whole: &Path, part_bytes: u64) -> io::Result<Vec<Listed>> {
    let mut input = BufReader::new(File::open(whole)?);
    let mut parts = Vec::new();
    loop {
        let path = PathBuf::from(format!("{}.{:03}", whole.display(), parts.len()));
        let mut output = BufWriter::new(File::create(&path)?);
        let copied = io::copy(&mut (&mut input).take(part_bytes), &mut output)?;
        output.flush()?;
        if copied == 0 && !parts.is_empty() {
            std::fs::remove_file(&path)?;
            break;
        }
        parts.push(checksum(&path)?);
        if copied < part_bytes {
            break;
        }
    }
    Ok(parts)
}

pub fn write(
    output: &Path,
    name: &str,
    catalogue: &str,
    rows: impl Iterator<Item = Row>,
    part_bytes: u64,
    mut checked: impl FnMut((Kind, u32), usize),
    shared: impl FnOnce(&mut dyn FnMut(&Suspect) -> io::Result<()>) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let temporary = output.join(format!(".{name}.tmp"));
    let _ = std::fs::remove_dir_all(&temporary);
    std::fs::create_dir_all(&temporary)?;
    let file = BufWriter::new(File::create(temporary.join("facts.bin"))?);
    let mut builder = Builder::new(file)?;
    let mut tally = Tally::default();
    let suspects_path = temporary.join(suspects::FILE);
    let mut report = Report::new(BufWriter::new(File::create(&suspects_path)?));
    let mut add = |group: &mut Vec<Row>| {
        let missing = verify(group);
        checked(group[0].target, missing.len());
        tally.add(group, &missing);
        suspects(group)
            .iter()
            .try_for_each(|suspect| report.add(suspect))?;
        let added = builder.add(group);
        group.clear();
        added
    };
    let mut group: Vec<Row> = Vec::new();
    for row in rows {
        if group
            .first()
            .is_some_and(|first| first.target != row.target)
        {
            add(&mut group)?;
        }
        group.push(row);
    }
    if !group.is_empty() {
        add(&mut group)?;
    }
    shared(&mut |suspect| report.add(suspect))?;
    let suspects = report.finish()?;
    let created = now();
    let meta = format!("format={VERSION}\nrelease={name}\ncatalogue={catalogue}\n");
    let (_, counts) = builder.finish(&(meta + &format!("created={created}\n")))?;
    let whole_path = temporary.join("facts.bin");
    let whole = checksum(&whole_path)?;
    let parts = split(&whole_path, part_bytes)?;
    std::fs::remove_file(&whole_path)?;
    let mut files = parts;
    let parts = files.iter().map(|part| part.name.clone()).collect();
    files.push(checksum(&suspects_path)?);
    let manifest = Manifest {
        format: VERSION,
        release: name.into(),
        created,
        catalogue: catalogue.into(),
        counts,
        facts_bin: Whole {
            size: whole.size,
            sha256: whole.sha256,
            parts,
        },
        files,
        suspects,
        completeness: tally.completeness(),
        sites: tally.sites,
    };
    let json = serde_json::to_vec_pretty(&manifest).map_err(io::Error::other)?;
    std::fs::write(temporary.join("manifest.json"), json)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let folder = format!(".dump-{}", stamp.map_or(0, |stamp| stamp.as_nanos()));
    let target = output.join(&folder);
    std::fs::rename(&temporary, &target)?;
    let current = output.join("current");
    let previous = std::fs::read_link(&current).ok();
    let link = output.join(".current.tmp");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&folder, &link)?;
    std::fs::rename(&link, &current)?;
    for entry in std::fs::read_dir(output)?.flatten() {
        let name = entry.file_name();
        let keep = name == folder.as_str() || previous.as_deref() == Some(name.as_ref());
        if name.to_string_lossy().starts_with(".dump-") && !keep {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    Ok(target)
}

fn parse_target(target: &str) -> Option<(Kind, u32)> {
    let (kind, id) = target.split_once(':')?;
    Some((Kind::parse(kind)?, id.parse().ok()?))
}

fn read_row(row: &rusqlite::Row) -> rusqlite::Result<Option<Row>> {
    let kind: String = row.get(1)?;
    let target: String = row.get(4)?;
    let facts: String = row.get(6)?;
    let changed: i64 = row.get(7)?;
    let modified: String = row.get(8)?;
    let mut facts: Vec<Fact> = serde_json::from_str(&facts).unwrap_or_default();
    if changed > 0 {
        facts.push(derived(CHANGED, &date(changed), ""));
    }
    if !modified.is_empty() {
        facts.push(derived(MODIFIED, &modified, ""));
    }
    let found = Kind::parse(&kind).zip(parse_target(&target));
    Ok(found.map(|(kind, target)| Row {
        site: row.get(0).unwrap_or_default(),
        kind,
        id: row.get(2).unwrap_or_default(),
        url: row.get(3).unwrap_or_default(),
        target,
        fetched: row.get(5).unwrap_or_default(),
        facts,
    }))
}

fn save_missing(connection: &mut Connection, missing: &[((Kind, u32), usize)]) {
    let saved = connection.transaction().and_then(|transaction| {
        {
            let sql = "UPDATE queue SET missing = ? WHERE kind = ? AND id = ?";
            let mut update = transaction.prepare_cached(sql)?;
            for ((kind, id), count) in missing {
                update.execute(rusqlite::params![*count as i64, kind.name(), id])?;
            }
        }
        transaction.commit()
    });
    if let Err(error) = saved {
        eprintln!("saving missing fields failed: {error}");
    }
}

pub fn run(database: &str, output: &Path, catalogue: &str) -> io::Result<PathBuf> {
    let connection = Connection::open(database).map_err(io::Error::other)?;
    let mut writer = open_database(database).map_err(io::Error::other)?;
    writer
        .busy_timeout(std::time::Duration::from_secs(30))
        .map_err(io::Error::other)?;
    let misplaced = recheck(&mut writer).map_err(io::Error::other)?;
    eprintln!("dump: {misplaced} records of other targets removed");
    let mut statement = connection
        .prepare(
            "SELECT site, kind, id, url, target, fetched, facts, changed, modified
             FROM records
             ORDER BY CASE substr(target, 1, instr(target, ':') - 1)
                WHEN 'book' THEN 0 WHEN 'author' THEN 1 ELSE 2 END,
                CAST(substr(target, instr(target, ':') + 1) AS INTEGER), site, kind, id",
        )
        .map_err(io::Error::other)?;
    let rows = statement
        .query_map([], read_row)
        .map_err(io::Error::other)?;
    let rows = rows.filter_map(Result::ok).flatten();
    std::fs::create_dir_all(output)?;
    let name = format!("crawl-{}", date(now()));
    let mut missing = Vec::new();
    let written = write(
        output,
        &name,
        catalogue,
        rows,
        PART_BYTES,
        |target, count| {
            missing.push((target, count));
            if missing.len() >= 10_000 {
                save_missing(&mut writer, &missing);
                missing.clear();
            }
        },
        |visit| suspects::shared(&connection, visit),
    );
    save_missing(&mut writer, &missing);
    written
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::reader::read_parts;
    use facts::Reader;

    pub fn row(site: &str, kind: Kind, id: &str, target: (Kind, u32)) -> Row {
        Row {
            site: site.into(),
            kind,
            id: id.into(),
            url: format!("https://{site}.example/{id}"),
            target,
            fetched: 1_797_437_760,
            facts: Vec::new(),
        }
    }

    fn fact(field: &str, value: &str, detail: &str) -> Fact {
        Fact {
            field: field.into(),
            value: value.into(),
            detail: detail.into(),
            sites: 0,
        }
    }

    #[test]
    fn formats_dates() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(951_782_400), "2000-02-29");
        assert_eq!(date(1_798_675_200), "2026-12-31");
    }

    fn noise(number: u32) -> String {
        let digest = Sha256::digest(number.to_le_bytes());
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn fixtures() -> Vec<Row> {
        let mut isfdb = row("isfdb", Kind::Book, "4242", (Kind::Book, 7));
        isfdb.facts.push(fact("series", "Orchards", "55"));
        isfdb.facts.push(fact("date", "1988", ""));
        let mut wikidata = row("wikidata", Kind::Book, "Q99", (Kind::Book, 7));
        wikidata.facts.push(fact("date", "1988", ""));
        isfdb.facts.push(fact("first_published", "1988", ""));
        isfdb
            .facts
            .push(fact("award", "Lantern Prize", "won 1970 Novel"));
        let mut author = row("isfdb", Kind::Author, "77", (Kind::Book, 7));
        author.facts.push(fact("date", "1988", "born"));
        let mut rows = vec![isfdb, wikidata, author];
        for number in 8..3000 {
            let mut filler = row(
                "goodreads",
                Kind::Book,
                &noise(number),
                (Kind::Book, number),
            );
            filler
                .facts
                .push(fact("title", &noise(number + 10_000), ""));
            rows.push(filler);
        }
        let mut shared = row("isfdb", Kind::Author, "77", (Kind::Author, 3));
        shared.facts.push(fact("name", "Mira Holloway", ""));
        rows.push(shared);
        rows
    }

    #[test]
    fn writes_parts_and_reads_back() {
        let output =
            std::env::temp_dir().join(format!("crawler-dump-{}", std::process::id()));
        let directory = write(
            &output,
            "crawl-2000-01-01",
            "r1",
            fixtures().into_iter(),
            64 << 10,
            |_, _| {},
            |_| Ok(()),
        )
        .unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(
            &std::fs::read(directory.join("manifest.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["counts"]["targets"], 2994);
        assert_eq!(manifest["counts"]["entities"], 2996);
        assert_eq!(manifest["sites"]["isfdb"]["entities"], 3);
        assert_eq!(manifest["sites"]["isfdb"]["confirmed"], 1);
        assert_eq!(manifest["completeness"]["book"]["targets"], 2993);
        assert_eq!(manifest["completeness"]["author"]["fields"]["name"], 100.0);
        assert_eq!(manifest["suspects"]["award_before_publication"], 1);
        let suspects = std::fs::read_to_string(directory.join(suspects::FILE)).unwrap();
        assert_eq!(suspects.lines().count(), 1);
        let parts = manifest["facts_bin"]["parts"].as_array().unwrap();
        assert!(parts.len() > 1);
        for file in manifest["files"].as_array().unwrap() {
            let bytes =
                std::fs::read(directory.join(file["name"].as_str().unwrap())).unwrap();
            assert_eq!(bytes.len() as u64, file["size"].as_u64().unwrap());
        }

        let bytes = read_parts(&directory).unwrap();
        assert_eq!(
            bytes.len() as u64,
            manifest["facts_bin"]["size"].as_u64().unwrap()
        );
        let reader = Reader::open(bytes.as_slice()).unwrap();
        let found = reader.target(Kind::Book, 7);
        assert_eq!(found.len(), 3);
        assert_eq!(
            found[0].facts[0],
            Fact {
                sites: 1,
                ..fact("series", "Orchards", "55")
            }
        );
        assert_eq!(found[0].facts[1].sites, 2);
        assert_eq!(found[2].facts[0].sites, 1);
        assert_eq!(reader.target(Kind::Book, 2999)[0].id, noise(2999));
        assert!(reader.target(Kind::Book, 3000).is_empty());
        assert!(reader.target(Kind::Series, 7).is_empty());

        let books = reader.find("isfdb", Kind::Book, "4242");
        assert_eq!(books, [(Kind::Book, 7)]);
        let authors = reader.find("isfdb", Kind::Author, "77");
        assert_eq!(authors, [(Kind::Book, 7), (Kind::Author, 3)]);
        assert!(reader.find("isfdb", Kind::Book, "77").is_empty());

        let lines = crate::reader::lookup(&output, "isfdb:author:77").unwrap();
        assert_eq!(lines.len(), 4);
        let current = std::fs::canonicalize(output.join("current")).unwrap();
        assert_eq!(current, std::fs::canonicalize(&directory).unwrap());
        std::fs::remove_dir_all(output).unwrap();
    }

    #[test]
    fn keeps_only_the_current_and_the_previous_dump() {
        let output =
            std::env::temp_dir().join(format!("crawler-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&output);
        let mut written = Vec::new();
        for _ in 0..3 {
            let rows = fixtures().into_iter();
            written.push(
                write(
                    &output,
                    "crawl",
                    "r1",
                    rows,
                    PART_BYTES,
                    |_, _| {},
                    |_| Ok(()),
                )
                .unwrap(),
            );
        }
        let mut dumps: Vec<_> = std::fs::read_dir(&output)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.to_string_lossy().contains(".dump-"))
            .collect();
        dumps.sort();
        assert_eq!(dumps, written[1..]);
        let current = std::fs::canonicalize(output.join("current")).unwrap();
        assert_eq!(current, std::fs::canonicalize(&written[2]).unwrap());
        std::fs::remove_dir_all(output).unwrap();
    }

    #[test]
    fn refuses_unsorted_rows() {
        let output =
            std::env::temp_dir().join(format!("crawler-unsorted-{}", std::process::id()));
        let rows = [
            row("isfdb", Kind::Book, "1", (Kind::Author, 1)),
            row("isfdb", Kind::Book, "2", (Kind::Book, 1)),
        ];
        assert!(
            write(
                &output,
                "crawl",
                "r1",
                rows.into_iter(),
                PART_BYTES,
                |_, _| {},
                |_| Ok(())
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(output);
    }
}
