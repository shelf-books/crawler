// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::{
    ISBN_ROW, Kind, MAGIC, REF_ROW, Row, TARGET_ROW, VERSION, isbn13, key, put_text,
    put_varint, ref_hash,
};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{self, Cursor, Seek, SeekFrom, Write};

const SECTIONS: [&str; 7] = [
    "blocks",
    "meta",
    "names",
    "block_starts",
    "targets",
    "refs",
    "isbns",
];
const HEADER: u64 = 512;
const BLOCK_BYTES: usize = 64 << 10;
const LEVEL: i32 = 9;
const ISBN_FIELDS: [&str; 3] = ["isbn13", "isbn10", "edition"];

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Counts {
    pub targets: u64,
    pub entities: u64,
    pub facts: u64,
    pub isbns: u64,
    pub shared_isbns: u64,
}

pub struct Builder<W: Write + Seek> {
    file: W,
    written: u64,
    block: Vec<u8>,
    block_starts: Vec<u64>,
    targets: Vec<(u64, u32, u32)>,
    refs: Vec<(u64, u32)>,
    isbns: Vec<(u64, u32)>,
    names: Vec<String>,
    numbers: HashMap<String, u64>,
    counts: Counts,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_string())
}

fn isbns_of(group: &[Row]) -> Vec<u64> {
    let books = group
        .iter()
        .filter(|row| row.kind == Kind::Book && row.target.0 == Kind::Book);
    let facts = books.flat_map(|row| &row.facts);
    let facts = facts.filter(|fact| ISBN_FIELDS.contains(&fact.field.as_str()));
    let mut found: Vec<u64> = facts
        .filter_map(|fact| isbn13(&fact.value)?.parse().ok())
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

impl<W: Write + Seek> Builder<W> {
    pub fn new(mut file: W) -> io::Result<Builder<W>> {
        file.write_all(&[0; HEADER as usize])?;
        Ok(Builder {
            file,
            written: 0,
            block: Vec::new(),
            block_starts: Vec::new(),
            targets: Vec::new(),
            refs: Vec::new(),
            isbns: Vec::new(),
            names: Vec::new(),
            numbers: HashMap::new(),
            counts: Counts::default(),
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

    pub fn add(&mut self, group: &[Row]) -> io::Result<()> {
        let Some(first) = group.first() else {
            return Ok(());
        };
        let target = key(first.target.0, first.target.1);
        if group.iter().any(|row| row.target != first.target) {
            return Err(invalid("rows of one group belong to several targets"));
        }
        if self.targets.last().is_some_and(|last| last.0 >= target) {
            return Err(invalid("rows are not sorted by target"));
        }
        if self.block.len() >= BLOCK_BYTES {
            self.close_block()?;
        }
        let row_number = self.targets.len() as u32;
        let block = self.block_starts.len() as u32;
        self.targets.push((target, block, self.block.len() as u32));
        put_varint(&mut self.block, group.len() as u64);
        for row in group {
            self.entity(row);
            let hash = ref_hash(&row.site, row.kind, &row.id);
            self.refs.push((hash, row_number));
        }
        let isbns = isbns_of(group);
        self.counts.isbns += isbns.len() as u64;
        self.isbns
            .extend(isbns.into_iter().map(|isbn| (isbn, row_number)));
        self.counts.targets += 1;
        self.counts.entities += group.len() as u64;
        Ok(())
    }

    fn entity(&mut self, row: &Row) {
        let site = self.name(&row.site);
        put_varint(&mut self.block, site);
        put_varint(&mut self.block, row.kind.number());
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

    fn sections(&mut self, meta: &str) -> [Vec<u8>; 6] {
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
        self.isbns.sort_unstable();
        let shared = self.isbns.windows(2).filter(|pair| pair[0].0 == pair[1].0);
        self.counts.shared_isbns = shared.count() as u64;
        let rows = |rows: &[(u64, u32)]| -> Vec<u8> {
            let bytes = rows.iter().flat_map(|(hash, row)| {
                hash.to_le_bytes().into_iter().chain(row.to_le_bytes())
            });
            bytes.collect()
        };
        let sections = [
            meta.as_bytes().to_vec(),
            names,
            block_starts.collect(),
            targets.collect(),
            rows(&self.refs),
            rows(&self.isbns),
        ];
        debug_assert_eq!(sections[3].len(), self.targets.len() * TARGET_ROW);
        debug_assert_eq!(sections[4].len(), self.refs.len() * REF_ROW);
        debug_assert_eq!(sections[5].len(), self.isbns.len() * ISBN_ROW);
        sections
    }

    pub fn finish(mut self, meta: &str) -> io::Result<(W, Counts)> {
        self.close_block()?;
        self.block_starts.push(self.written);
        let sections = self.sections(meta);
        let mut table = vec![(HEADER, self.written)];
        let mut offset = HEADER + self.written;
        for content in &sections {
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
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header)?;
        self.file.flush()?;
        Ok((self.file, self.counts))
    }
}

pub fn write(rows: &[Row]) -> Vec<u8> {
    let mut sorted: Vec<&Row> = rows.iter().collect();
    sorted.sort_by_key(|row| key(row.target.0, row.target.1));
    let mut builder = Builder::new(Cursor::new(Vec::new())).expect("memory");
    for group in sorted.chunk_by(|left, right| left.target == right.target) {
        let group: Vec<Row> = group.iter().map(|row| (*row).clone()).collect();
        builder.add(&group).expect("grouped and sorted rows");
    }
    let (file, _) = builder.finish("format=1\n").expect("memory");
    file.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fact, Reader};

    fn row(site: &str, kind: Kind, id: &str, target: (Kind, u32)) -> Row {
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

    fn fact(field: &str, value: &str) -> Fact {
        Fact {
            field: field.into(),
            value: value.into(),
            detail: String::new(),
            sites: 1,
        }
    }

    #[test]
    fn writes_bytes_the_reader_reads() {
        let mut book = row("isfdb", Kind::Book, "4242", (Kind::Book, 7));
        book.facts.push(fact("isbn10", "0-306-40615-2"));
        let mut other = row("goodreads", Kind::Book, "77", (Kind::Book, 9));
        other.facts.push(fact("edition", "9780306406157"));
        let mut author = row("isfdb", Kind::Author, "901", (Kind::Author, 3));
        author.facts.push(fact("isbn13", "9780000000002"));
        let bytes = write(&[other, author, book.clone()]);
        let reader = Reader::open(bytes.as_slice()).unwrap();
        assert_eq!(reader.target(Kind::Book, 7), [book]);
        assert_eq!(
            reader.find("isfdb", Kind::Author, "901"),
            [(Kind::Author, 3)]
        );
        let found = reader.isbn("0306406152");
        assert_eq!(found, [(Kind::Book, 7), (Kind::Book, 9)]);
        assert!(reader.isbn("9780000000002").is_empty());
    }

    #[test]
    fn refuses_unsorted_or_mixed_groups() {
        let mut builder = Builder::new(Cursor::new(Vec::new())).unwrap();
        let later = row("isfdb", Kind::Book, "1", (Kind::Author, 1));
        let earlier = row("isfdb", Kind::Book, "2", (Kind::Book, 1));
        builder.add(std::slice::from_ref(&later)).unwrap();
        assert!(builder.add(std::slice::from_ref(&earlier)).is_err());
        assert!(builder.add(&[earlier, later]).is_err());
    }
}
