// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

pub mod shops;
mod write;

use serde::{Deserialize, Serialize};
use std::io;
use std::ops::{Deref, Range};

pub use write::{Builder, Counts, write};

pub const MAGIC: &[u8; 4] = b"SHCF";
pub const VERSION: u32 = 1;
pub const TARGET_ROW: usize = 16;
pub const REF_ROW: usize = 12;
pub const ISBN_ROW: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Book,
    Author,
    Series,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Book, Kind::Author, Kind::Series];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Book => "book",
            Kind::Author => "author",
            Kind::Series => "series",
        }
    }

    pub fn parse(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.name() == name)
    }

    pub fn number(self) -> u64 {
        self as u64
    }
}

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

pub fn key(kind: Kind, id: u32) -> u64 {
    kind.number() << 32 | u64::from(id)
}

pub fn ref_hash(site: &str, kind: Kind, id: &str) -> u64 {
    let text = [site, kind.name(), id].join("\0");
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Edition {
    pub id: String,
    pub language: String,
    pub published: String,
    pub publisher: String,
    pub format: String,
    pub pages: String,
    pub title: String,
}

impl Edition {
    pub fn detail(&self) -> String {
        let parts = [
            &self.language,
            &self.published,
            &self.publisher,
            &self.format,
            &self.pages,
            &self.title,
        ];
        let parts = parts.map(|part| part.replace('|', "/"));
        parts.join("|").trim_end_matches('|').to_string()
    }

    pub fn parse(value: &str, detail: &str) -> Edition {
        let mut parts = detail.splitn(6, '|').map(String::from);
        let mut next = || parts.next().unwrap_or_default();
        Edition {
            id: value.into(),
            language: next(),
            published: next(),
            publisher: next(),
            format: next(),
            pages: next(),
            title: next(),
        }
    }
}

fn digits(text: &str) -> Option<Vec<u32>> {
    text.chars()
        .map(|character| character.to_digit(10))
        .collect()
}

fn is_isbn10(text: &str) -> bool {
    let (body, last) = text.split_at(9);
    let check = match last {
        "X" | "x" => Some(10),
        _ => last.parse().ok(),
    };
    let (Some(body), Some(check)) = (digits(body), check) else {
        return false;
    };
    let weights = (2..=10).rev();
    let sum: u32 = body
        .iter()
        .zip(weights)
        .map(|(digit, weight)| digit * weight)
        .sum();
    (sum + check).is_multiple_of(11)
}

fn check_digit(twelve: &str) -> Option<u32> {
    let weights = [1, 3].into_iter().cycle();
    let sum: u32 = digits(twelve)?
        .iter()
        .zip(weights)
        .map(|(digit, weight)| digit * weight)
        .sum();
    Some((10 - sum % 10) % 10)
}

pub fn isbn13(text: &str) -> Option<String> {
    let kept: String = text.chars().filter(char::is_ascii_alphanumeric).collect();
    let twelve = match kept.len() {
        10 if is_isbn10(&kept) => format!("978{}", &kept[..9]),
        13 => kept[..12].to_string(),
        _ => return None,
    };
    let isbn = format!("{twelve}{}", check_digit(&twelve)?);
    (kept.len() == 10 || isbn == kept).then_some(isbn)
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
        let middle = low.midpoint(high);
        match u64_at(rows, middle * width) < wanted {
            true => low = middle + 1,
            false => high = middle,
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

pub struct Reader<B> {
    bytes: B,
    names: Vec<String>,
    meta: Range<usize>,
    blocks: Range<usize>,
    block_starts: Range<usize>,
    targets: Range<usize>,
    refs: Range<usize>,
    isbns: Option<Range<usize>>,
}

impl<B: Deref<Target = [u8]>> Reader<B> {
    pub fn open(bytes: B) -> io::Result<Reader<B>> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "not facts.bin 1");
        if bytes.len() < 12 || &bytes[..4] != MAGIC || u32_at(&bytes, 4) != VERSION {
            return Err(invalid());
        }
        let count = u32_at(&bytes, 8) as usize;
        let section = |wanted: &str| {
            let found = (0..count).find_map(|number| {
                let entry = bytes.get(12 + number * 40..12 + number * 40 + 40)?;
                let name = entry[..24].split(|byte| *byte == 0).next()?;
                if name != wanted.as_bytes() {
                    return None;
                }
                let offset = u64_at(entry, 24) as usize;
                let end = offset.checked_add(u64_at(entry, 32) as usize)?;
                bytes.get(offset..end)?;
                Some(offset..end)
            });
            found.ok_or_else(invalid)
        };
        let mut cursor = Cursor {
            bytes: &bytes[section("names")?],
            position: 0,
        };
        let count = cursor.varint().ok_or_else(invalid)?;
        let names = (0..count).map(|_| cursor.text()).collect::<Option<_>>();
        Ok(Reader {
            names: names.ok_or_else(invalid)?,
            meta: section("meta")?,
            blocks: section("blocks")?,
            block_starts: section("block_starts")?,
            targets: section("targets")?,
            refs: section("refs")?,
            isbns: section("isbns").ok(),
            bytes,
        })
    }

    pub fn meta(&self, key: &str) -> Option<&str> {
        let meta = std::str::from_utf8(&self.bytes[self.meta.clone()]).ok()?;
        meta.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
    }

    fn targets(&self) -> &[u8] {
        &self.bytes[self.targets.clone()]
    }

    fn refs(&self) -> &[u8] {
        &self.bytes[self.refs.clone()]
    }

    pub fn target(&self, kind: Kind, id: u32) -> Vec<Row> {
        let wanted = key(kind, id);
        let targets = self.targets();
        let row = lower_bound(targets, TARGET_ROW, wanted);
        let at = row * TARGET_ROW;
        if at >= targets.len() || u64_at(targets, at) != wanted {
            return Vec::new();
        }
        self.record(row).unwrap_or_default()
    }

    pub fn find(&self, site: &str, kind: Kind, id: &str) -> Vec<(Kind, u32)> {
        let hash = ref_hash(site, kind, id);
        let refs = self.refs();
        let first = lower_bound(refs, REF_ROW, hash);
        let rows = (first..refs.len() / REF_ROW)
            .take_while(|row| u64_at(refs, row * REF_ROW) == hash)
            .map(|row| u32_at(refs, row * REF_ROW + 8) as usize);
        let matching = rows.filter(|row| {
            let entities = self.record(*row).unwrap_or_default();
            let mut entities = entities.iter();
            entities.any(|entity| {
                entity.site == site && entity.kind == kind && entity.id == id
            })
        });
        let keys = matching.map(|row| u64_at(self.targets(), row * TARGET_ROW));
        keys.filter_map(target_of).collect()
    }

    pub fn isbn(&self, isbn: &str) -> Vec<(Kind, u32)> {
        let (Some(isbns), Some(isbn)) = (&self.isbns, isbn13(isbn)) else {
            return Vec::new();
        };
        let wanted: u64 = isbn.parse().unwrap_or_default();
        let rows = &self.bytes[isbns.clone()];
        let first = lower_bound(rows, ISBN_ROW, wanted);
        let found = (first..rows.len() / ISBN_ROW)
            .take_while(|row| u64_at(rows, row * ISBN_ROW) == wanted)
            .map(|row| u32_at(rows, row * ISBN_ROW + 8) as usize);
        let keys = found.map(|row| u64_at(self.targets(), row * TARGET_ROW));
        keys.filter_map(target_of).collect()
    }

    fn record(&self, row: usize) -> Option<Vec<Row>> {
        let (targets, at) = (self.targets(), row * TARGET_ROW);
        let target = target_of(u64_at(targets, at))?;
        let block = u32_at(targets, at + 8) as usize;
        let starts = &self.bytes[self.block_starts.clone()];
        let start = u64_at(starts, block * 8) as usize;
        let end = u64_at(starts, block * 8 + 8) as usize;
        let blocks = &self.bytes[self.blocks.clone()];
        let bytes = zstd::decode_all(blocks.get(start..end)?).ok()?;
        let position = u32_at(targets, at + 12) as usize;
        let mut cursor = Cursor {
            bytes: &bytes,
            position,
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
        let facts = facts.collect::<Option<_>>()?;
        Some(Row {
            site,
            kind,
            id,
            url,
            target,
            fetched,
            facts,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn normalizes_isbns() {
        assert_eq!(isbn13("0-306-40615-2").as_deref(), Some("9780306406157"));
        assert_eq!(
            isbn13("978-0-306-40615-7").as_deref(),
            Some("9780306406157")
        );
        assert_eq!(isbn13("080442957X").as_deref(), Some("9780804429573"));
        assert_eq!(isbn13("0-306-40615-3"), None);
        assert_eq!(isbn13("9780306406158"), None);
        assert_eq!(isbn13("12345"), None);
    }

    #[test]
    fn round_trips_editions() {
        let edition = Edition {
            id: "9780306406157".into(),
            language: "en".into(),
            published: "1987-03".into(),
            publisher: "Northmark | House".into(),
            title: "The Glass Orchard".into(),
            ..Edition::default()
        };
        let detail = edition.detail();
        assert_eq!(detail, "en|1987-03|Northmark / House|||The Glass Orchard");
        let read = Edition::parse(&edition.id, &detail);
        assert_eq!(read.publisher, "Northmark / House");
        assert_eq!(read.title, edition.title);
        assert_eq!(Edition::parse("77", "de").published, "");
    }

    #[test]
    fn refuses_other_files() {
        assert!(Reader::open(b"SHWB\x01\0\0\0\0\0\0\0".as_slice()).is_err());
    }
}
