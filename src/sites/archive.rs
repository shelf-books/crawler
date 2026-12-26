// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, last_segment, linked};
use serde_json::Value;

pub struct Archive;

impl Site for Archive {
    fn name(&self) -> &'static str {
        "archive"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        if target.kind != Kind::Book {
            return Vec::new();
        }
        let ids = target.link_ids("archive");
        ids.map(|id| format!("https://archive.org/metadata/{id}"))
            .collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let Ok(json) = serde_json::from_str::<Value>(body) else {
            return Page::default();
        };
        let metadata = &json["metadata"];
        if metadata["mediatype"] != "texts" {
            return Page::default();
        }
        let id = last_segment(url);
        let address = format!("https://archive.org/details/{id}");
        let mut book = Entity::new(Kind::Book, &id, &address);
        for (field, key) in [
            (TITLE, "title"),
            (AUTHOR, "creator"),
            (PUBLISHED, "date"),
            (PUBLISHER, "publisher"),
            (LANGUAGE, "language"),
            (SUBJECT, "subject"),
        ] {
            for value in linked::names(&metadata[key]) {
                book.add(field, &value, "");
            }
        }
        for isbn in linked::names(&metadata["isbn"]) {
            linked::add_isbn(&mut book, &isbn);
        }
        Page {
            entities: vec![book],
            links: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_text_metadata() {
        let body = r#"{"metadata": {"identifier": "glassorchard00holl",
            "mediatype": "texts",
            "title": "The Glass Orchard", "creator": "Holloway, Mira", "date": "1987",
            "language": "eng", "isbn": ["0000000000", "9780000000017"],
            "subject": ["Orchards", "Fiction"]}}"#;
        let page = Archive.parse("https://archive.org/metadata/glassorchard00holl", body);
        let book = &page.entities[0];
        assert_eq!(book.url, "https://archive.org/details/glassorchard00holl");
        assert!(book.has("author", "Holloway, Mira", ""));
        assert!(book.has(ISBN13, "9780000000017", ""));
        assert!(book.has("subject", "Fiction", ""));
        let movie = r#"{"metadata": {"mediatype": "movies", "title": "Orchard"}}"#;
        assert!(
            Archive
                .parse("https://archive.org/metadata/x", movie)
                .entities
                .is_empty()
        );
    }
}
