use crate::fetch::now;
use crate::sites::Kind;
use flate2::Compression;
use flate2::write::GzEncoder;
use rusqlite::Connection;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

pub const PART_BYTES: u64 = 256 << 20;
const SLACK: u64 = 1 << 20;

#[derive(Serialize, Debug)]
pub struct Listed {
    pub name: String,
    pub kind: Kind,
    pub records: u64,
    pub size: u64,
    pub sha256: String,
}

#[derive(Serialize, Debug)]
pub struct Manifest {
    pub format: u32,
    pub created: i64,
    pub catalogue: String,
    pub files: Vec<Listed>,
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

struct Counter {
    file: BufWriter<File>,
    written: u64,
}

impl Write for Counter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.file.write(bytes)?;
        self.written += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

struct Part {
    path: PathBuf,
    kind: Kind,
    records: u64,
    encoder: GzEncoder<Counter>,
}

fn start(directory: &Path, kind: Kind, number: usize) -> io::Result<Part> {
    let path = directory.join(format!("{}-{number:03}.jsonl.gz", kind.name()));
    let file = BufWriter::new(File::create(&path)?);
    let encoder = GzEncoder::new(Counter { file, written: 0 }, Compression::default());
    Ok(Part {
        path,
        kind,
        records: 0,
        encoder,
    })
}

fn finish(part: Part) -> io::Result<Listed> {
    let counter = part.encoder.finish()?;
    counter
        .file
        .into_inner()
        .map_err(|error| error.into_error())?
        .sync_all()?;
    let bytes = std::fs::read(&part.path)?;
    let name = part
        .path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into();
    let sha256 = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let size = bytes.len() as u64;
    Ok(Listed {
        name,
        kind: part.kind,
        records: part.records,
        size,
        sha256,
    })
}

pub fn write(
    output: &Path,
    name: &str,
    catalogue: &str,
    rows: impl Iterator<Item = (Kind, String)>,
    part_bytes: u64,
) -> io::Result<PathBuf> {
    let temporary = output.join(format!(".{name}.tmp"));
    let _ = std::fs::remove_dir_all(&temporary);
    std::fs::create_dir_all(&temporary)?;
    let mut files = Vec::new();
    let mut current: Option<Part> = None;
    let mut numbers = std::collections::HashMap::new();
    for (kind, line) in rows {
        let full = current.as_ref().is_some_and(|part| {
            part.kind != kind || part.encoder.get_ref().written + SLACK >= part_bytes
        });
        if full {
            files.push(finish(current.take().expect("part"))?);
        }
        if current.is_none() {
            let number = numbers.entry(kind).or_insert(0);
            current = Some(start(&temporary, kind, *number)?);
            *number += 1;
        }
        let part = current.as_mut().expect("part");
        part.encoder.write_all(line.as_bytes())?;
        part.encoder.write_all(b"\n")?;
        part.records += 1;
    }
    if let Some(part) = current {
        files.push(finish(part)?);
    }
    let manifest = Manifest {
        format: 1,
        created: now(),
        catalogue: catalogue.into(),
        files,
    };
    let json = serde_json::to_vec_pretty(&manifest).map_err(io::Error::other)?;
    std::fs::write(temporary.join("manifest.json"), json)?;
    let target = output.join(name);
    let old = output.join(format!(".{name}.old"));
    if target.exists() {
        std::fs::rename(&target, &old)?;
    }
    std::fs::rename(&temporary, &target)?;
    let _ = std::fs::remove_dir_all(&old);
    let latest = output.join(".latest.tmp");
    std::fs::write(&latest, format!("{name}\n"))?;
    std::fs::rename(&latest, output.join("latest"))?;
    Ok(target)
}

pub fn run(database: &str, output: &Path, catalogue: &str) -> io::Result<PathBuf> {
    let connection = Connection::open(database).map_err(io::Error::other)?;
    let mut statement = connection
        .prepare(
            "SELECT kind, json_object('site', site, 'id', id, 'url', url,
                'target', target, 'fetched', fetched, 'facts', json(facts))
             FROM records ORDER BY kind, site, id",
        )
        .map_err(io::Error::other)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(io::Error::other)?;
    let rows = rows.filter_map(Result::ok);
    let rows = rows.filter_map(|(kind, line)| Some((Kind::parse(&kind)?, line)));
    std::fs::create_dir_all(output)?;
    let name = format!("crawl-{}", date(now()));
    write(output, &name, catalogue, rows, PART_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_dates() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(951_782_400), "2000-02-29");
        assert_eq!(date(1_798_675_200), "2026-12-31");
    }

    #[test]
    fn writes_split_parts_and_manifest() {
        let output =
            std::env::temp_dir().join(format!("crawler-dump-{}", std::process::id()));
        let line = |number: u32| {
            let noise: String = Sha256::digest(number.to_le_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            format!(r#"{{"id":"{number}","noise":"{noise}"}}"#)
        };
        let books = (0..4000).map(|number| (Kind::Book, line(number)));
        let rows = books.chain([(Kind::Author, line(1))]);
        let directory =
            write(&output, "crawl-2000-01-01", "r1", rows, SLACK + 4096).unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(
            &std::fs::read(directory.join("manifest.json")).unwrap(),
        )
        .unwrap();
        let files = manifest["files"].as_array().unwrap();
        assert!(files.len() > 2);
        assert_eq!(files.last().unwrap()["name"], "author-000.jsonl.gz");
        let records: u64 = files
            .iter()
            .map(|file| file["records"].as_u64().unwrap())
            .sum();
        assert_eq!(records, 4001);
        for file in files {
            let bytes =
                std::fs::read(directory.join(file["name"].as_str().unwrap())).unwrap();
            assert_eq!(bytes.len() as u64, file["size"].as_u64().unwrap());
        }
        let latest = std::fs::read_to_string(output.join("latest")).unwrap();
        assert_eq!(latest.trim(), "crawl-2000-01-01");
        std::fs::remove_dir_all(output).unwrap();
    }
}
