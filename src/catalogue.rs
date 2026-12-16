use crate::sites::{Kind, Target};
use catalogue::database::Database;
use catalogue::model::{Catalogue, Details};
use catalogue::text::Cursor;
use reqwest::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

type Error = Box<dyn std::error::Error + Send + Sync>;

#[derive(Deserialize, Default, Debug, PartialEq)]
pub struct Index {
    pub release: String,
    #[serde(default)]
    pub sha256: String,
    pub parts: Vec<String>,
    #[serde(default)]
    pub part_sha256: Vec<String>,
}

#[derive(Deserialize)]
struct Manifest {
    month: String,
}

pub fn listed_parts(listing: &str) -> Vec<String> {
    let mut parts: Vec<String> = listing
        .split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .filter(|name| {
            let number = name.strip_prefix("books.bin.").unwrap_or_default();
            !number.is_empty()
                && number.chars().all(|character| character.is_ascii_digit())
        })
        .map(String::from)
        .collect();
    parts.sort();
    parts.dedup();
    parts
}

fn hex(digest: impl AsRef<[u8]>) -> String {
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

async fn index(client: &Client, base: &str) -> Result<Index, Error> {
    let response = client.get(format!("{base}books.json")).send().await?;
    if response.status().is_success() {
        return Ok(response.json().await?);
    }
    let listing = client
        .get(base)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let manifest = client.get(format!("{base}manifest.json")).send().await?;
    let manifest: Manifest = manifest.error_for_status()?.json().await?;
    let parts = listed_parts(&listing);
    Ok(Index {
        release: manifest.month,
        parts,
        ..Index::default()
    })
}

pub async fn refresh(
    client: &Client,
    base: &str,
    directory: &Path,
    known: &str,
) -> Result<Option<(String, PathBuf)>, Error> {
    let base = format!("{}/", base.trim_end_matches('/'));
    let index = index(client, &base).await?;
    let path = directory.join("books.bin");
    if index.release == known && path.exists() || index.parts.is_empty() {
        return Ok(None);
    }
    std::fs::create_dir_all(directory)?;
    let partial = directory.join("books.bin.download");
    let mut output = std::io::BufWriter::new(std::fs::File::create(&partial)?);
    let mut whole = Sha256::new();
    for (number, part) in index.parts.iter().enumerate() {
        eprintln!("catalogue {}: {part}", index.release);
        let mut response = client.get(format!("{base}{part}")).send().await?;
        response = response.error_for_status()?;
        let mut digest = Sha256::new();
        while let Some(chunk) = response.chunk().await? {
            digest.update(&chunk);
            whole.update(&chunk);
            output.write_all(&chunk)?;
        }
        let listed = index.part_sha256.get(number);
        if listed.is_some_and(|listed| *listed != hex(digest.finalize())) {
            return Err(format!("{part}: wrong checksum").into());
        }
    }
    output
        .into_inner()
        .map_err(|error| error.into_error())?
        .sync_all()?;
    if !index.sha256.is_empty() && index.sha256 != hex(whole.finalize()) {
        return Err("books.bin: wrong checksum".into());
    }
    std::fs::rename(&partial, &path)?;
    Ok(Some((index.release, path)))
}

fn identifiers(details: &[u8]) -> Vec<String> {
    let extras = Details::unpacked(details).extras;
    let mut cursor = Cursor(&extras);
    cursor.pairs();
    cursor
        .texts()
        .into_iter()
        .filter(|identifier| identifier.contains(':'))
        .collect()
}

pub fn targets(path: &Path) -> std::io::Result<Vec<(Target, i64)>> {
    let database = Database::map(path)?;
    let catalogue = Catalogue::read(&database);
    let mut by_language: HashMap<u8, Vec<usize>> = HashMap::new();
    for (index, edition) in catalogue.editions.iter().enumerate() {
        by_language.entry(edition.language).or_default().push(index);
    }
    let mut books: HashMap<u32, (Target, i64)> = HashMap::new();
    let mut authors: HashMap<u32, (Target, i64)> = HashMap::new();
    for (language, mut indexes) in by_language {
        let popularity = |index: &usize| -catalogue.editions[*index].popularity;
        indexes.sort_by(|left, right| popularity(left).total_cmp(&popularity(right)));
        let code = catalogue
            .languages
            .get(language as usize)
            .cloned()
            .unwrap_or_default();
        for (rank, index) in indexes.into_iter().enumerate() {
            let edition = &catalogue.editions[index];
            let rank = rank as i64;
            let first = edition.credits.first();
            let book = Target {
                kind: Kind::Book,
                id: edition.work,
                name: edition.title.clone(),
                author: first.map(|credit| credit.name.clone()).unwrap_or_default(),
                language: code.clone(),
                links: identifiers(&edition.details),
            };
            keep_best(&mut books, edition.work, book, rank);
            for credit in &edition.credits {
                let person = catalogue.authors.get(&credit.author);
                let person = person.and_then(|author| author.person.as_ref());
                let author = Target {
                    kind: Kind::Author,
                    id: credit.author,
                    name: credit.name.clone(),
                    author: String::new(),
                    language: code.clone(),
                    links: person
                        .map(|person| person.identifiers.clone())
                        .unwrap_or_default(),
                };
                keep_best(&mut authors, credit.author, author, rank);
            }
        }
    }
    Ok(books.into_values().chain(authors.into_values()).collect())
}

fn keep_best(
    targets: &mut HashMap<u32, (Target, i64)>,
    id: u32,
    target: Target,
    rank: i64,
) {
    let entry = targets.entry(id).or_insert((target.clone(), rank));
    if rank < entry.1 {
        *entry = (target, rank);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_parts_in_directory_listing() {
        let listing = r#"<a href="books.json">books.json</a>
            <a href="books.bin.001">books.bin.001</a><a href="books.bin.000">x</a>
            <a href="books.bin.download">x</a><a href="en-core-1.bin">x</a>"#;
        assert_eq!(listed_parts(listing), ["books.bin.000", "books.bin.001"]);
    }

    #[test]
    fn reads_index_with_optional_checksums() {
        let index: Index =
            serde_json::from_str(r#"{"release": "r1", "parts": ["books.bin.000"]}"#)
                .unwrap();
        assert_eq!(index.release, "r1");
        assert!(index.part_sha256.is_empty());
    }
}
