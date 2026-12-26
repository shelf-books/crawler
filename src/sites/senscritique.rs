// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::{Kind, Page, Site, Target, linked};

pub struct Senscritique;

const ROOT: &str = "https://www.senscritique.com";

impl Site for Senscritique {
    fn name(&self) -> &'static str {
        "senscritique"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let (prefix, path) = match target.kind {
            Kind::Book => ("senscritique-work", "livre/-"),
            _ => ("senscritique-person", "contact/wd"),
        };
        let ids = target.link_ids(prefix);
        ids.map(|id| format!("{ROOT}/{path}/{id}")).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let kind = match url.contains("/contact/") {
            true => Kind::Author,
            false => Kind::Book,
        };
        linked::page(kind, url, body, "fr")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_people_and_books() {
        let person = r#"<script type="application/ld+json">{"@type": "Person",
            "name": "Mira Holloway", "birthDate": "1950-05-12T00:00:00.000Z"}</script>"#;
        let page = Senscritique.parse(&format!("{ROOT}/contact/wd/42"), person);
        assert!(page.entities[0].has("born", "1950-05-12", ""));
        let book = r#"<script type="application/ld+json">{"@type": "Book",
            "name": "Le Verger de verre", "aggregateRating": {"ratingValue": 7.1,
            "ratingCount": 40}}</script>"#;
        let page = Senscritique.parse(&format!("{ROOT}/livre/-/77"), book);
        let book = &page.entities[0];
        assert_eq!((book.kind, book.id.as_str()), (Kind::Book, "77"));
        assert!(book.has("title", "Le Verger de verre", "fr"));
        assert!(book.has("rating", "7.1", ""));
    }
}
