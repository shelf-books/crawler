// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::linked::{add_isbn, meta, objects, of_type, string};
use super::{Entity, Kind, Page, Site, Target, definitions, first_text, select, text};
use scraper::{ElementRef, Html};

pub struct Lubimyczytac;

const ROOT: &str = "https://lubimyczytac.pl";

impl Site for Lubimyczytac {
    fn name(&self) -> &'static str {
        "lubimyczytac"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let books = target.link_ids("lubimyczytac-book");
        let books = books.map(|id| format!("{ROOT}/ksiazka/{id}"));
        let authors = target.link_ids("lubimyczytac-author");
        let authors = authors.map(|id| format!("{ROOT}/autor/{id}"));
        books.chain(authors).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        let found = objects(&document);
        if url.contains("/autor/") {
            let mut entity = Entity::new(Kind::Author, &id(url, "/autor/"), url);
            let person = of_type(&found, &["Person"]).cloned().unwrap_or_default();
            entity.add(NAME, &string(&person["name"]), "pl");
            entity.add(OCCUPATION, &string(&person["jobTitle"]), "");
            author(&mut entity, root);
            return Page {
                entities: vec![entity],
                links: Vec::new(),
            };
        }
        let mut entity = Entity::new(Kind::Book, &id(url, "/ksiazka/"), url);
        let book = of_type(&found, &["Book"]).cloned().unwrap_or_default();
        entity.add(TITLE, &string(&book["name"]), "pl");
        entity.add(COVER, &string(&book["image"]), "");
        entity.add(
            RATINGS_COUNT,
            &string(&book["aggregateRating"]["ratingCount"]),
            "",
        );
        for rating in meta(root, "books:rating:value") {
            entity.add(RATING, &rating, "10");
        }
        let mut links = Vec::new();
        for person in super::linked::list(&book["author"]) {
            let address = string(&person["url"]);
            entity.add(AUTHOR, &string(&person), &id(&address, "/autor/"));
            let path = address.split_once("/autor/").map_or("", |(_, path)| path);
            links.push(format!("lubimyczytac-author:{path}"));
        }
        for publisher in select(root, ".book__txt a[href*='/wydawnictwo/']") {
            entity.add(PUBLISHER, &text(publisher), "");
        }
        details(&mut entity, root);
        Page {
            entities: vec![entity],
            links,
        }
    }
}

fn id(url: &str, marker: &str) -> String {
    let rest = url.split_once(marker).map_or("", |(_, rest)| rest);
    rest.split(['/', '#', '?'])
        .next()
        .unwrap_or_default()
        .into()
}

fn details(entity: &mut Entity, root: ElementRef) {
    for (term, value) in definitions(root, "#book-details") {
        match term.as_str() {
            "Tytuł oryginału" => entity.add(ORIGINAL_TITLE, &value, ""),
            "Data wydania" => entity.add(PUBLISHED, &date(&value), ""),
            "Liczba stron" => entity.add(PAGES, &number(&value), ""),
            "Kategoria" => entity.add(GENRE, &value, ""),
            "Format" => entity.add(FORMAT, &value, ""),
            "Tłumacz" => entity.add(TRANSLATOR, &value, ""),
            "Język" if value == "polski" => entity.add(LANGUAGE, "pl", ""),
            "ISBN" => add_isbn(entity, &value),
            _ => {}
        }
    }
}

fn author(entity: &mut Entity, root: ElementRef) {
    for (field, css) in [(BORN, ".author-info__born"), (DIED, ".author-info__dead")] {
        let line = first_text(root, css).unwrap_or_default();
        let day = line.split_once(':').map_or("", |(_, day)| day);
        entity.add(field, &day_first(day), "");
    }
    for photo in select(root, "img.author-info__photo-image") {
        entity.add(IMAGE, photo.value().attr("src").unwrap_or_default(), "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_book_details() {
        let body = r#"<script type="application/ld+json">{"@type": "Book",
            "name": "Szklany sad", "aggregateRating": {"ratingValue": "7,2",
            "ratingCount": 57}, "author": {"@type": "Person", "name": "Mira Holloway",
            "url": "https://lubimyczytac.pl/autor/42/mira-holloway"}}</script>
            <meta property="books:rating:value" content="7.19">
            <div id="book-details"><dl>
            <dt> Tytuł oryginału:</dt><dd>The Glass Orchard</dd>
            <dt> Data wydania:</dt><dd> 1985-01-01 </dd><dt> Język:</dt><dd> polski </dd>
            <dt> ISBN:</dt><dd> 83-00-00000-0 </dd></dl></div>"#;
        let page = Lubimyczytac.parse(&format!("{ROOT}/ksiazka/77/szklany-sad"), body);
        let book = &page.entities[0];
        assert_eq!(book.id, "77");
        assert!(book.has("title", "Szklany sad", "pl"));
        assert!(book.has("rating", "7.19", "10"));
        assert!(book.has("ratings_count", "57", ""));
        assert!(book.has("author", "Mira Holloway", "42"));
        assert!(book.has("original_title", "The Glass Orchard", ""));
        assert!(book.has("published", "1985-01-01", ""));
        assert!(book.has("language", "pl", ""));
        assert!(book.has("isbn10", "8300000000", ""));
        assert_eq!(page.links, ["lubimyczytac-author:42/mira-holloway"]);
    }

    #[test]
    fn reads_author_life() {
        let body = r#"<script type="application/ld+json">{"@type": "Person",
            "name": "Mira Holloway", "jobTitle": "Pisarka"}</script>
            <span class="author-info__born"><span>Urodzona:</span> 17.10.1936</span>
            <span class="author-info__dead"><span>Zmarła:</span> 24.03.2017</span>"#;
        let page = Lubimyczytac.parse(&format!("{ROOT}/autor/42/mira-holloway"), body);
        let author = &page.entities[0];
        assert_eq!(author.id, "42");
        assert!(author.has("occupation", "Pisarka", ""));
        assert!(author.has("born", "1936-10-17", ""));
        assert!(author.has("died", "2017-03-24", ""));
    }
}
