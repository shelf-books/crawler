// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, first_text, language_code, last_segment};
use super::{select, text};
use facts::{Edition, isbn13};
use scraper::{ElementRef, Html};

pub struct GoodreadsEditions;

impl Site for GoodreadsEditions {
    fn name(&self) -> &'static str {
        "goodreads-editions"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let works = target.link_ids("goodreads-work");
        let address =
            |id| format!("https://www.goodreads.com/work/editions/{id}?per_page=100");
        works.map(address).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let address = url.split('?').next().unwrap_or(url);
        let mut work = Entity::new(Kind::Book, &last_segment(address), address);
        let mut links = Vec::new();
        for item in select(document.root_element(), "div.elementList") {
            let Some((book, edition)) = edition(item) else {
                continue;
            };
            if links.is_empty() {
                links.push(format!("goodreads-book:{book}"));
            }
            if let Some(isbn) = isbn13(&edition.id) {
                work.add(ISBN13, &isbn, "");
            }
            work.add(EDITION, &edition.id, &edition.detail());
        }
        Page {
            entities: vec![work],
            links,
        }
    }
}

fn edition(item: ElementRef) -> Option<(String, Edition)> {
    let title = select(item, "a.bookTitle").into_iter().next()?;
    let book = last_segment(title.value().attr("href").unwrap_or_default());
    let mut edition = Edition {
        id: book.clone(),
        title: text(title),
        ..Edition::default()
    };
    for row in select(item, "div.dataRow") {
        let Some(label) = first_text(row, ".dataTitle") else {
            plain_row(&text(row), &mut edition);
            continue;
        };
        let value = first_text(row, ".dataValue").unwrap_or_default();
        match label.trim_end_matches(':') {
            "ISBN" => {
                let isbn = value.split_whitespace().next().and_then(isbn13);
                edition.id = isbn.unwrap_or(edition.id);
            }
            "Edition language" => edition.language = language_code(&value).into(),
            _ => {}
        }
    }
    Some((book, edition))
}

fn plain_row(line: &str, edition: &mut Edition) {
    if let Some(published) = line.strip_prefix("Published ") {
        let (when, publisher) = published.split_once(" by ").unwrap_or((published, ""));
        edition.published = date(when);
        edition.publisher = publisher.trim().into();
        return;
    }
    let Some(pages) = line.strip_suffix(" pages") else {
        return;
    };
    let (format, pages) = pages.rsplit_once(", ").unwrap_or(("", pages));
    edition.format = format.into();
    edition.pages = number(pages);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_edition_of_a_work() {
        let html = r#"
            <div class="elementList"><div class="editionData">
              <div class="dataRow"><a class="bookTitle" href="/book/show/77-the-glass">
                The Glass Orchard (Hardcover)</a></div>
              <div class="dataRow">Published March 3rd 1987
                by Northmark House</div>
              <div class="dataRow">Hardcover, 1,204 pages</div>
              <div class="moreDetails">
                <div class="dataRow"><div class="dataTitle">ISBN:</div>
                  <div class="dataValue">9780306406157
                  <span class="greyText">(ISBN10: 0306406152)</span></div></div>
                <div class="dataRow"><div class="dataTitle">Edition language:</div>
                  <div class="dataValue">English</div></div>
              </div></div></div>
            <div class="elementList"><div class="editionData">
              <div class="dataRow"><a class="bookTitle" href="/book/show/78-der-garten">
                Der gläserne Garten</a></div>
              <div class="dataRow">Kindle Edition, 300 pages</div>
              <div class="dataRow"><div class="dataTitle">Edition language:</div>
                <div class="dataValue">German</div></div>
            </div></div>"#;
        let url = "https://www.goodreads.com/work/editions/31?per_page=100";
        let page = GoodreadsEditions.parse(url, html);
        let work = &page.entities[0];
        assert_eq!(work.id, "31");
        let detail =
            "en|1987-03-03|Northmark House|Hardcover|1204|The Glass Orchard (Hardcover)";
        assert!(work.has("edition", "9780306406157", detail));
        assert!(work.has(
            "edition",
            "78",
            "de|||Kindle Edition|300|Der gläserne Garten"
        ));
        assert!(work.has("isbn13", "9780306406157", ""));
        assert_eq!(page.links, ["goodreads-book:77"]);
    }
}
