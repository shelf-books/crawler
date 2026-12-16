use crate::dump::{Fact, Line, MAGIC, Row, VERSION};
use crate::sites::Kind;
use std::io;
use std::path::Path;

pub const TARGET_ROW: usize = 16;
pub const REF_ROW: usize = 12;

pub fn kind_number(kind: Kind) -> u64 {
    Kind::ALL
        .iter()
        .position(|known| *known == kind)
        .unwrap_or(0) as u64
}

pub fn key(kind: Kind, id: u32) -> u64 {
    kind_number(kind) << 32 | u64::from(id)
}

pub fn ref_hash(site: &str, kind: Kind, id: &str) -> u64 {
    let text = [site, kind.name(), id].join("\0");
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

pub fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

pub fn put_text(out: &mut Vec<u8>, text: &str) {
    put_varint(out, text.len() as u64);
    out.extend_from_slice(text.as_bytes());
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"))
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"))
}

fn lower_bound(rows: &[u8], width: usize, wanted: u64) -> usize {
    let (mut low, mut high) = (0, rows.len() / width);
    while low < high {
        let middle = (low + high) / 2;
        if u64_at(rows, middle * width) < wanted {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

fn target_of(key: u64) -> Option<(Kind, u32)> {
    Some((*Kind::ALL.get((key >> 32) as usize)?, key as u32))
}

struct Cursor<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl Cursor<'_> {
    fn varint(&mut self) -> Option<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = *self.bytes.get(self.position)?;
            self.position += 1;
            value |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Some(value);
            }
        }
        None
    }

    fn text(&mut self) -> Option<String> {
        let length = self.varint()? as usize;
        let end = self.position.checked_add(length)?;
        let bytes = self.bytes.get(self.position..end)?;
        self.position = end;
        String::from_utf8(bytes.to_vec()).ok()
    }
}

pub struct Reader<'a> {
    names: Vec<String>,
    blocks: &'a [u8],
    block_starts: &'a [u8],
    targets: &'a [u8],
    refs: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn open(bytes: &'a [u8]) -> io::Result<Reader<'a>> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "not facts.bin 1");
        if bytes.len() < 12 || &bytes[..4] != MAGIC || u32_at(bytes, 4) != VERSION {
            return Err(invalid());
        }
        let count = u32_at(bytes, 8) as usize;
        let section = |wanted: &str| {
            let found = (0..count).find_map(|number| {
                let entry = bytes.get(12 + number * 40..12 + number * 40 + 40)?;
                let name = entry[..24].split(|byte| *byte == 0).next()?;
                if name != wanted.as_bytes() {
                    return None;
                }
                let offset = u64_at(entry, 24) as usize;
                bytes.get(offset..offset.checked_add(u64_at(entry, 32) as usize)?)
            });
            found.ok_or_else(invalid)
        };
        let mut cursor = Cursor {
            bytes: section("names")?,
            position: 0,
        };
        let count = cursor.varint().ok_or_else(invalid)?;
        let names = (0..count).map(|_| cursor.text()).collect::<Option<_>>();
        Ok(Reader {
            names: names.ok_or_else(invalid)?,
            blocks: section("blocks")?,
            block_starts: section("block_starts")?,
            targets: section("targets")?,
            refs: section("refs")?,
        })
    }

    pub fn target(&self, kind: Kind, id: u32) -> Vec<Row> {
        let wanted = key(kind, id);
        let row = lower_bound(self.targets, TARGET_ROW, wanted);
        let at = row * TARGET_ROW;
        if at >= self.targets.len() || u64_at(self.targets, at) != wanted {
            return Vec::new();
        }
        self.record(row).unwrap_or_default()
    }

    pub fn find(&self, site: &str, kind: Kind, id: &str) -> Vec<(Kind, u32)> {
        let hash = ref_hash(site, kind, id);
        let first = lower_bound(self.refs, REF_ROW, hash);
        let rows = (first..self.refs.len() / REF_ROW)
            .take_while(|row| u64_at(self.refs, row * REF_ROW) == hash)
            .map(|row| u32_at(self.refs, row * REF_ROW + 8) as usize);
        let matching = rows.filter(|row| {
            let entities = self.record(*row).unwrap_or_default();
            let mut entities = entities.iter();
            entities.any(|entity| {
                entity.site == site && entity.kind == kind && entity.id == id
            })
        });
        let keys = matching.map(|row| u64_at(self.targets, row * TARGET_ROW));
        keys.filter_map(target_of).collect()
    }

    fn record(&self, row: usize) -> Option<Vec<Row>> {
        let at = row * TARGET_ROW;
        let target = target_of(u64_at(self.targets, at))?;
        let block = u32_at(self.targets, at + 8) as usize;
        let start = u64_at(self.block_starts, block * 8) as usize;
        let end = u64_at(self.block_starts, block * 8 + 8) as usize;
        let bytes = zstd::decode_all(self.blocks.get(start..end)?).ok()?;
        let mut cursor = Cursor {
            bytes: &bytes,
            position: u32_at(self.targets, at + 12) as usize,
        };
        let count = cursor.varint()?;
        (0..count)
            .map(|_| self.entity(&mut cursor, target))
            .collect()
    }

    fn name(&self, cursor: &mut Cursor) -> Option<String> {
        self.names.get(cursor.varint()? as usize).cloned()
    }

    fn entity(&self, cursor: &mut Cursor, target: (Kind, u32)) -> Option<Row> {
        let site = self.name(cursor)?;
        let kind = *Kind::ALL.get(cursor.varint()? as usize)?;
        let id = cursor.text()?;
        let url = cursor.text()?;
        let fetched = cursor.varint()? as i64;
        let count = cursor.varint()?;
        let facts = (0..count).map(|_| {
            Some(Fact {
                field: self.name(cursor)?,
                value: cursor.text()?,
                detail: cursor.text()?,
                sites: cursor.varint()?,
            })
        });
        Some(Row {
            site,
            kind,
            id,
            url,
            target,
            fetched,
            facts: facts.collect::<Option<_>>()?,
        })
    }
}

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
    let latest = std::fs::read_to_string(output.join("latest"))?;
    let bytes = read_parts(&output.join(latest.trim()))?;
    let reader = Reader::open(&bytes)?;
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
    use std::time::Instant;

    #[test]
    fn round_trips_varints() {
        let mut bytes = Vec::new();
        for value in [0, 127, 128, 300, u64::MAX] {
            put_varint(&mut bytes, value);
        }
        let mut cursor = Cursor {
            bytes: &bytes,
            position: 0,
        };
        let read: Vec<_> = (0..5).map(|_| cursor.varint().unwrap()).collect();
        assert_eq!(read, [0, 127, 128, 300, u64::MAX]);
        assert_eq!(cursor.varint(), None);
    }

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
        let directory =
            write(&output, "crawl-bench", "r1", generated(targets), 256 << 20).unwrap();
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
        let reader = Reader::open(&bytes).unwrap();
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
