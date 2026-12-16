use crate::fetch::now;
use crate::reader::{
    REF_ROW, TARGET_ROW, key, kind_number, put_text, put_varint, ref_hash,
};
use crate::sites::Kind;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const PART_BYTES: u64 = 256 << 20;
pub const MAGIC: &[u8; 4] = b"SHCF";
pub const VERSION: u32 = 1;
const SECTIONS: [&str; 6] =
    ["blocks", "meta", "names", "block_starts", "targets", "refs"];
const HEADER: u64 = 256;
const BLOCK_BYTES: usize = 64 << 10;
const LEVEL: i32 = 9;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Fact {
    pub field: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(default)]
    pub sites: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub site: String,
    pub kind: Kind,
    pub id: String,
    pub url: String,
    pub target: (Kind, u32),
    pub fetched: i64,
    pub facts: Vec<Fact>,
}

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

#[derive(Serialize, Debug, Default)]
pub struct Counts {
    pub targets: u64,
    pub entities: u64,
    pub facts: u64,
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

struct Jsonl {
    directory: PathBuf,
    part_bytes: u64,
    encoder: Option<zstd::Encoder<'static, Counter>>,
    names: Vec<String>,
}

impl Jsonl {
    fn write(&mut self, line: &[u8]) -> io::Result<()> {
        let limit = self.part_bytes - self.part_bytes / 16;
        let full = self
            .encoder
            .as_ref()
            .is_some_and(|encoder| encoder.get_ref().written >= limit);
        if full {
            self.close()?;
        }
        if self.encoder.is_none() {
            let name = format!("facts-{:03}.jsonl.zst", self.names.len());
            let file = BufWriter::new(File::create(self.directory.join(&name))?);
            let counter = Counter { file, written: 0 };
            self.encoder = Some(zstd::Encoder::new(counter, LEVEL)?);
            self.names.push(name);
        }
        let encoder = self.encoder.as_mut().expect("encoder");
        encoder.write_all(line)?;
        encoder.write_all(b"\n")
    }

    fn close(&mut self) -> io::Result<()> {
        let Some(encoder) = self.encoder.take() else {
            return Ok(());
        };
        encoder.finish()?.file.flush()
    }
}

struct Builder {
    file: BufWriter<File>,
    written: u64,
    block: Vec<u8>,
    block_starts: Vec<u64>,
    targets: Vec<(u64, u32, u32)>,
    refs: Vec<(u64, u32)>,
    names: Vec<String>,
    numbers: HashMap<String, u64>,
    counts: Counts,
    jsonl: Jsonl,
}

fn folded(text: &str) -> String {
    text.trim().to_lowercase()
}

fn confirm(group: &mut [Row]) {
    let mut agreeing: HashMap<(Kind, String, String), HashSet<String>> = HashMap::new();
    for row in group.iter() {
        for fact in &row.facts {
            let key = (row.kind, fact.field.clone(), folded(&fact.value));
            agreeing.entry(key).or_default().insert(row.site.clone());
        }
    }
    for row in group.iter_mut() {
        for fact in &mut row.facts {
            let key = (row.kind, fact.field.clone(), folded(&fact.value));
            fact.sites = agreeing[&key].len() as u64;
        }
    }
}

impl Builder {
    fn new(directory: &Path, part_bytes: u64) -> io::Result<Builder> {
        let mut file = BufWriter::new(File::create(directory.join("facts.bin"))?);
        file.write_all(&[0; HEADER as usize])?;
        Ok(Builder {
            file,
            written: 0,
            block: Vec::new(),
            block_starts: Vec::new(),
            targets: Vec::new(),
            refs: Vec::new(),
            names: Vec::new(),
            numbers: HashMap::new(),
            counts: Counts::default(),
            jsonl: Jsonl {
                directory: directory.into(),
                part_bytes,
                encoder: None,
                names: Vec::new(),
            },
        })
    }

    fn name(&mut self, text: &str) -> u64 {
        if let Some(number) = self.numbers.get(text) {
            return *number;
        }
        let number = self.names.len() as u64;
        self.names.push(text.into());
        self.numbers.insert(text.into(), number);
        number
    }

    fn close_block(&mut self) -> io::Result<()> {
        if self.block.is_empty() {
            return Ok(());
        }
        let compressed = zstd::bulk::compress(&self.block, LEVEL)?;
        self.file.write_all(&compressed)?;
        self.block_starts.push(self.written);
        self.written += compressed.len() as u64;
        self.block.clear();
        Ok(())
    }

    fn add(&mut self, group: &mut [Row]) -> io::Result<()> {
        let target = key(group[0].target.0, group[0].target.1);
        if self.targets.last().is_some_and(|last| last.0 >= target) {
            let message = "rows are not sorted by target";
            return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
        }
        confirm(group);
        if self.block.len() >= BLOCK_BYTES {
            self.close_block()?;
        }
        let row_number = self.targets.len() as u32;
        let block = self.block_starts.len() as u32;
        self.targets.push((target, block, self.block.len() as u32));
        put_varint(&mut self.block, group.len() as u64);
        for row in group.iter() {
            self.entity(row);
            self.refs
                .push((ref_hash(&row.site, row.kind, &row.id), row_number));
            let line = serde_json::to_vec(&Line::from(row)).map_err(io::Error::other)?;
            self.jsonl.write(&line)?;
        }
        self.counts.targets += 1;
        self.counts.entities += group.len() as u64;
        Ok(())
    }

    fn entity(&mut self, row: &Row) {
        let site = self.name(&row.site);
        put_varint(&mut self.block, site);
        put_varint(&mut self.block, kind_number(row.kind));
        put_text(&mut self.block, &row.id);
        put_text(&mut self.block, &row.url);
        put_varint(&mut self.block, row.fetched.max(0) as u64);
        put_varint(&mut self.block, row.facts.len() as u64);
        for fact in &row.facts {
            let field = self.name(&fact.field);
            put_varint(&mut self.block, field);
            put_text(&mut self.block, &fact.value);
            put_text(&mut self.block, &fact.detail);
            put_varint(&mut self.block, fact.sites);
        }
        self.counts.facts += row.facts.len() as u64;
    }

    fn finish(mut self, meta: String) -> io::Result<(Counts, Vec<String>)> {
        self.close_block()?;
        self.jsonl.close()?;
        self.block_starts.push(self.written);
        let mut names = Vec::new();
        put_varint(&mut names, self.names.len() as u64);
        for name in &self.names {
            put_text(&mut names, name);
        }
        let block_starts = self
            .block_starts
            .iter()
            .flat_map(|start| start.to_le_bytes());
        let targets = self.targets.iter().flat_map(|(target, block, offset)| {
            let target = target.to_le_bytes().into_iter();
            target
                .chain(block.to_le_bytes())
                .chain(offset.to_le_bytes())
        });
        self.refs.sort_unstable();
        let refs = self.refs.iter().flat_map(|(hash, row)| {
            hash.to_le_bytes().into_iter().chain(row.to_le_bytes())
        });
        let contents: [Vec<u8>; 5] = [
            meta.into_bytes(),
            names,
            block_starts.collect(),
            targets.collect(),
            refs.collect(),
        ];
        debug_assert_eq!(contents[3].len(), self.targets.len() * TARGET_ROW);
        debug_assert_eq!(contents[4].len(), self.refs.len() * REF_ROW);
        let mut table = vec![(HEADER, self.written)];
        let mut offset = HEADER + self.written;
        for content in &contents {
            let padding = offset.next_multiple_of(8) - offset;
            self.file.write_all(&vec![0; padding as usize])?;
            offset += padding;
            self.file.write_all(content)?;
            table.push((offset, content.len() as u64));
            offset += content.len() as u64;
        }
        let mut header = MAGIC.to_vec();
        header.extend(VERSION.to_le_bytes());
        header.extend((SECTIONS.len() as u32).to_le_bytes());
        for (name, (offset, length)) in SECTIONS.iter().zip(table) {
            let mut padded = [0u8; 24];
            padded[..name.len()].copy_from_slice(name.as_bytes());
            header.extend(padded);
            header.extend(offset.to_le_bytes());
            header.extend(length.to_le_bytes());
        }
        let mut file = self.file.into_inner().map_err(|error| error.into_error())?;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&header)?;
        Ok((self.counts, self.jsonl.names))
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
) -> io::Result<PathBuf> {
    let temporary = output.join(format!(".{name}.tmp"));
    let _ = std::fs::remove_dir_all(&temporary);
    std::fs::create_dir_all(&temporary)?;
    let mut builder = Builder::new(&temporary, part_bytes)?;
    let mut group: Vec<Row> = Vec::new();
    for row in rows {
        if group
            .first()
            .is_some_and(|first| first.target != row.target)
        {
            builder.add(&mut group)?;
            group.clear();
        }
        group.push(row);
    }
    if !group.is_empty() {
        builder.add(&mut group)?;
    }
    let created = now();
    let meta = format!("format={VERSION}\nrelease={name}\ncatalogue={catalogue}\n");
    let (counts, jsonl) = builder.finish(meta + &format!("created={created}\n"))?;
    let whole_path = temporary.join("facts.bin");
    let whole = checksum(&whole_path)?;
    let parts = split(&whole_path, part_bytes)?;
    std::fs::remove_file(&whole_path)?;
    let mut files = parts;
    let parts = files.iter().map(|part| part.name.clone()).collect();
    for name in jsonl {
        files.push(checksum(&temporary.join(name))?);
    }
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

pub fn run(database: &str, output: &Path, catalogue: &str) -> io::Result<PathBuf> {
    let connection = Connection::open(database).map_err(io::Error::other)?;
    let mut statement = connection
        .prepare(
            "SELECT site, kind, id, url, target, fetched, facts FROM records
             ORDER BY CASE substr(target, 1, instr(target, ':') - 1)
                WHEN 'book' THEN 0 WHEN 'author' THEN 1 ELSE 2 END,
                CAST(substr(target, instr(target, ':') + 1) AS INTEGER), site, kind, id",
        )
        .map_err(io::Error::other)?;
    let rows = statement
        .query_map([], |row| {
            let kind: String = row.get(1)?;
            let target: String = row.get(4)?;
            let facts: String = row.get(6)?;
            Ok(Kind::parse(&kind)
                .zip(parse_target(&target))
                .map(|(kind, target)| Row {
                    site: row.get(0).unwrap_or_default(),
                    kind,
                    id: row.get(2).unwrap_or_default(),
                    url: row.get(3).unwrap_or_default(),
                    target,
                    fetched: row.get(5).unwrap_or_default(),
                    facts: serde_json::from_str(&facts).unwrap_or_default(),
                }))
        })
        .map_err(io::Error::other)?;
    let rows = rows.filter_map(Result::ok).flatten();
    std::fs::create_dir_all(output)?;
    let name = format!("crawl-{}", date(now()));
    write(output, &name, catalogue, rows, PART_BYTES)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::reader::{Reader, read_parts};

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
        )
        .unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(
            &std::fs::read(directory.join("manifest.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["counts"]["targets"], 2994);
        assert_eq!(manifest["counts"]["entities"], 2996);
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
        let reader = Reader::open(&bytes).unwrap();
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

        let jsonl = std::fs::File::open(directory.join("facts-000.jsonl.zst")).unwrap();
        let text = String::from_utf8(zstd::decode_all(jsonl).unwrap()).unwrap();
        let first: serde_json::Value =
            serde_json::from_str(text.lines().next().unwrap()).unwrap();
        assert_eq!(first["target"], "book:7");
        assert_eq!(first["facts"][1]["sites"], 2);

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
            written.push(write(&output, "crawl", "r1", rows, PART_BYTES).unwrap());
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
        assert!(write(&output, "crawl", "r1", rows.into_iter(), PART_BYTES).is_err());
        let _ = std::fs::remove_dir_all(output);
    }
}
