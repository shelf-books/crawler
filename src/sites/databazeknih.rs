// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Kind, Page, Site, Target, first_text, last_segment, linked, select, text};
use scraper::Html;

pub struct Databazeknih;

const ROOT: &str = "https://www.databazeknih.cz";

impl Site for Databazeknih {
    fn name(&self) -> &'static str {
        "databazeknih"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let (prefix, path) = match target.kind {
            Kind::Book => ("databazeknih-work", "knihy/dilo"),
            _ => ("databazeknih-author", "autori/autor"),
        };
        let ids = target.link_ids(prefix);
        ids.map(|id| format!("{ROOT}/{path}-{id}")).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        let kind = match url.contains("/autori/") {
            true => Kind::Author,
            false => Kind::Book,
        };
        let mut entity = linked::entity(kind, url, &document, "cs");
        entity.id = last_segment(url)
            .rsplit('-')
            .next()
            .unwrap_or_default()
            .into();
        if let Some(series) =
            first_text(root, ".book_detail_serie_info a[href*='/serie/']")
        {
            let number = first_text(root, ".book_detail_serie_info span.odright_pet");
            let number = number.unwrap_or_default();
            entity.add(
                SERIES,
                &series,
                number.split('.').next().unwrap_or_default(),
            );
        }
        for genre in select(root, "a[href^='/zanry/']") {
            entity.add(GENRE, &text(genre), "");
        }
        for tag in select(root, "a[href^='/stitky/']") {
            entity.add(TAG, &text(tag), "");
        }
        Page {
            entities: vec![entity],
            links: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_book_data_series_and_genres() {
        let body = r#"<script type="application/ld+json">{"@type": "Book",
            "name": "Skleněný sad",
            "author": [{"@type": "Person", "name": "Mira Holloway"}],
            "aggregateRating": {"ratingValue": "4.2", "ratingCount": "31"}}</script>
            <div class="book_detail_serie_info">
            <a class="odright_pet" href="/serie/sady-7">
            Sady</a><span class="odright_pet odleft_pet">2. díl</span></div>
            <a href="/zanry/fantasy-3">Fantasy</a>
            <a href="/stitky/zahrady-9">zahrady</a>"#;
        let page = Databazeknih.parse(&format!("{ROOT}/knihy/dilo-77"), body);
        let book = &page.entities[0];
        assert_eq!(book.id, "77");
        assert!(book.has("title", "Skleněný sad", "cs"));
        assert!(book.has("ratings_count", "31", ""));
        assert!(book.has("series", "Sady", "2"));
        assert!(book.has("genre", "Fantasy", ""));
        assert!(book.has("tag", "zahrady", ""));
    }

    #[test]
    fn reads_people() {
        let body = r#"<script type="application/ld+json">{"@type": "Person",
            "name": "Mira Holloway", "birthDate": "1950-05-12",
            "birthPlace": {"@type": "Place", "name": "Tidewick"}}</script>"#;
        let page = Databazeknih.parse(&format!("{ROOT}/autori/mira-holloway-12"), body);
        let author = &page.entities[0];
        assert_eq!((author.kind, author.id.as_str()), (Kind::Author, "12"));
        assert!(author.has("birthplace", "Tidewick", ""));
    }
}
