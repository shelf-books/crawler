// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::{Kind, Page, Site, Target, linked};

pub struct Babelio;

const ROOT: &str = "https://www.babelio.com";

impl Site for Babelio {
    fn name(&self) -> &'static str {
        "babelio"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let (prefix, path) = match target.kind {
            Kind::Book => ("babelio-book", "livres"),
            _ => ("babelio-author", "auteur"),
        };
        let ids = target.link_ids(prefix);
        ids.map(|id| format!("{ROOT}/{path}/wd/{id}")).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let kind = match url.contains("/auteur/") {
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
    fn reads_book_data() {
        let body = r#"<script type="application/ld+json">{"@graph": [{"@type": "Book",
            "name": "Le Verger de verre", "genre": ["Fantastique"], "numberOfPages": 412,
            "datePublished": "1987-08-01"}]}</script>"#;
        let page = Babelio.parse(&format!("{ROOT}/livres/wd/77"), body);
        let book = &page.entities[0];
        assert_eq!(book.id, "77");
        assert!(book.has("genre", "Fantastique", ""));
        assert!(book.has("pages", "412", ""));
        assert!(book.has("published", "1987-08-01", ""));
    }
}
