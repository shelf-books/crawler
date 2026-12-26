// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::linked::{self, add_isbn};
use super::{Entity, Kind, Page, Site, Target, first_text, language_code, last_segment};
use super::{select, text};
use scraper::{ElementRef, Html};

pub struct Storygraph;

const ROOT: &str = "https://app.thestorygraph.com";

impl Site for Storygraph {
    fn name(&self) -> &'static str {
        "storygraph"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let (prefix, path) = match target.kind {
            Kind::Book => ("storygraph-book", "books"),
            _ => ("storygraph-author", "authors"),
        };
        let ids = target.link_ids(prefix);
        ids.map(|id| format!("{ROOT}/{path}/{id}")).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        let kind = match url.contains("/authors/") {
            true => Kind::Author,
            false => Kind::Book,
        };
        let mut entity = linked::entity(kind, url, &document, "");
        entity.id = segment(url);
        let details = select(root, "p.text-sm.font-light").into_iter().map(text);
        let line = details.into_iter().find(|line| line.contains("pages"));
        let line = line.unwrap_or_default();
        if let Some((pages, _)) = line.split_once(" pages") {
            entity.add(PAGES, pages.rsplit(' ').next().unwrap_or(pages), "");
        }
        if let Some((_, rest)) = line.split_once("first pub ") {
            entity.add(FIRST_PUBLISHED, &super::year_in(rest), "");
        }
        for tag in select(root, ".book-page-tag-section span") {
            let class = tag.value().attr("class").unwrap_or_default();
            let field = if class.contains("pink") { TAG } else { GENRE };
            entity.add(field, &text(tag), "");
        }
        let editions = first_text(root, "a.browse-editions-link").unwrap_or_default();
        entity.add(EDITIONS_COUNT, &number(&editions), "");
        edition(&mut entity, root);
        Page {
            links: header(&mut entity, root),
            entities: vec![entity],
        }
    }
}

fn header(entity: &mut Entity, root: ElementRef) -> Vec<String> {
    let heading = select(root, ".book-title-author-and-series")
        .into_iter()
        .next();
    let Some(heading) = heading else {
        return Vec::new();
    };
    entity.add(TITLE, &first_text(heading, "h3").unwrap_or_default(), "");
    let series = select(heading, "a[href^='/series/']");
    if let [name, position, ..] = series.as_slice() {
        let series_id = last_segment(name.value().attr("href").unwrap_or_default());
        entity.add(SERIES, &text(*name), &series_id);
        let position = text(*position);
        entity.add(
            SERIES_POSITION,
            position.trim_start_matches('#'),
            &series_id,
        );
    }
    let mut links = Vec::new();
    for author in select(heading, "a[href^='/authors/']") {
        let author_id = segment(author.value().attr("href").unwrap_or_default());
        entity.add(AUTHOR, &text(author), &author_id);
        links.push(format!("storygraph-author:{author_id}"));
    }
    links
}

fn segment(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    path.rsplit('/').next().unwrap_or_default().into()
}

fn edition(entity: &mut Entity, root: ElementRef) {
    for line in select(root, ".edition-info p").into_iter().map(text) {
        let (term, value) = line.split_once(": ").unwrap_or_default();
        match term {
            "ISBN/UID" => add_isbn(entity, value),
            "Format" => entity.add(FORMAT, value, ""),
            "Language" => entity.add(LANGUAGE, language_code(value), ""),
            "Publisher" => entity.add(PUBLISHER, value, ""),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_pages_year_and_tags() {
        let body = r#"<p class="text-sm font-light text-darkestGrey">
            <span>234 pages</span><span> • paperback • first pub 1987</span></p>
            <div class="book-page-tag-section"><span class="text-teal-700">fantasy</span>
            <span class="text-pink-500">reflective</span></div>
            <div class="book-title-author-and-series"><p><a href="/series/9">Orchards</a>
            <a href="/series/9">#2</a></p><h3>The Glass Orchard</h3>
            <a href="/authors/34-cd">Mira Holloway</a></div>
            <a class="browse-editions-link">12 editions</a><div class="edition-info">
            <p><span>ISBN/UID:</span> 9780000000017</p>
            <p><span>Language:</span> English</p>
            </div>"#;
        let page = Storygraph.parse(&format!("{ROOT}/books/12-ab"), body);
        let book = &page.entities[0];
        assert_eq!(book.id, "12-ab");
        assert!(book.has("pages", "234", ""));
        assert!(book.has("first_published", "1987", ""));
        assert!(book.has("genre", "fantasy", ""));
        assert!(book.has("tag", "reflective", ""));
        assert!(book.has("title", "The Glass Orchard", ""));
        assert!(book.has("series_position", "2", "9"));
        assert!(book.has("author", "Mira Holloway", "34-cd"));
        assert!(book.has("editions_count", "12", ""));
        assert!(book.has("isbn13", "9780000000017", ""));
        assert!(book.has("language", "en", ""));
        assert_eq!(page.links, ["storygraph-author:34-cd"]);
    }
}
