// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, first_text, last_segment, select, text};
use scraper::Html;

pub struct Runeberg;

impl Site for Runeberg {
    fn name(&self) -> &'static str {
        "runeberg"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let ids = target.link_ids("runeberg-author");
        ids.map(|id| format!("https://runeberg.org/authors/{id}.html"))
            .collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        let id = last_segment(url).trim_end_matches(".html").to_string();
        let mut author = Entity::new(Kind::Author, &id, url);
        author.add(NAME, &first_text(root, "big b").unwrap_or_default(), "");
        let heading = select(root, "body > b").into_iter().next();
        let Some(heading) = heading else {
            return Page::default();
        };
        let line = text(heading);
        if let Some((_, life)) = line.split_once('(') {
            let (born, died) = life
                .trim_end_matches(')')
                .split_once('–')
                .unwrap_or((life, ""));
            author.add(BORN, born.trim(), "");
            author.add(DIED, died.trim(), "");
        }
        let rest = heading
            .next_sibling()
            .and_then(|node| node.value().as_text().map(|found| found.to_string()))
            .unwrap_or_default();
        let parts: Vec<&str> = rest.trim().trim_matches([',', '.']).split(',').collect();
        if let Some((country, occupations)) = parts.split_last() {
            author.add(COUNTRY, country.trim(), "");
            for occupation in occupations {
                author.add(OCCUPATION, occupation.trim(), "");
            }
        }
        Page {
            entities: vec![author],
            links: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_life_occupations_and_country() {
        let body = "<html><body><big><b>Mira Holloway</b></big>\
            <b>Holloway, Mira (1901&ndash;1977)</b>, writer, translator, Sweden.\
            <hr><p>Project Runeberg has published the following works</p></body></html>";
        let page = Runeberg.parse("https://runeberg.org/authors/hollomir.html", body);
        let author = &page.entities[0];
        assert_eq!(author.id, "hollomir");
        assert!(author.has("name", "Mira Holloway", ""));
        assert!(author.has("born", "1901", ""));
        assert!(author.has("died", "1977", ""));
        assert!(author.has("occupation", "translator", ""));
        assert!(author.has("country", "Sweden", ""));
    }
}
