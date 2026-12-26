// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, first_text, last_segment, select, text};
use scraper::Html;

pub struct Sfe;

impl Site for Sfe {
    fn name(&self) -> &'static str {
        "sfe"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let ids = target.link_ids("sfe");
        ids.map(|id| format!("https://sf-encyclopedia.com/entry/{id}"))
            .collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        let mut entry = Entity::new(Kind::Author, &last_segment(url), url);
        entry.add(
            NAME,
            &first_text(root, "h1.entryTitle").unwrap_or_default(),
            "",
        );
        let tags = first_text(root, "p.tagLine").unwrap_or_default();
        if let Some((_, tagged)) = tags.split_once("Tagged:") {
            for tag in tagged.trim_end_matches('.').split(',') {
                entry.add(TAG, tag.trim(), "");
            }
        }
        let paragraphs = select(root, "article p").into_iter().map(text);
        let lead = paragraphs.into_iter().find(|line| line.starts_with('('));
        if let Some((life, rest)) =
            lead.as_deref().and_then(|line| line[1..].split_once(')'))
        {
            let (born, died) = life.split_once('-').unwrap_or((life, ""));
            entry.add(BORN, born, "");
            entry.add(DIED, died, "");
            let words: Vec<&str> = rest.split_whitespace().collect();
            let roles = ["author", "writer", "editor", "poet", "illustrator"];
            if let Some(position) = words.iter().position(|word| roles.contains(word)) {
                entry.add(NATIONALITY, &words[..position].join(" "), "");
            }
            entry.add(BIRTHPLACE, &after(rest, "born in "), "");
        }
        Page {
            entities: vec![entry],
            links: Vec::new(),
        }
    }
}

fn after(text: &str, marker: &str) -> String {
    let Some((_, rest)) = text.split_once(marker) else {
        return String::new();
    };
    let end = rest.find([';', '.', '(']).unwrap_or(rest.len());
    let value = rest[..end].split(", and ").next().unwrap_or_default();
    value.trim_end_matches(", and").trim().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_life_and_birthplace() {
        let body = "<article><h1 class='entryTitle'>Holloway, Mira</h1>\
            <p class='tagLine'>Entry updated 1 May 2026. Tagged: Author.</p>\
            <p>(1950-2001) Canadian author born in Tidewick, Lorn, and educated at home; \
            she wrote much.</p></article>";
        let page = Sfe.parse("https://sf-encyclopedia.com/entry/holloway_mira", body);
        let entry = &page.entities[0];
        assert!(entry.has("name", "Holloway, Mira", ""));
        assert!(entry.has("tag", "Author", ""));
        assert!(entry.has("born", "1950", ""));
        assert!(entry.has("died", "2001", ""));
        assert!(entry.has("nationality", "Canadian", ""));
        assert!(entry.has("birthplace", "Tidewick, Lorn", ""));
    }
}
