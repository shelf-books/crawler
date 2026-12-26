// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, clean, language_code};
use super::{query_id, select, year_in};
use facts::{Edition, isbn13};
use scraper::{ElementRef, Html};

pub struct Isfdb;

const ROOT: &str = "https://www.isfdb.org/cgi-bin";

pub struct Field<'a> {
    pub label: String,
    pub value: String,
    elements: Vec<ElementRef<'a>>,
}

impl Site for Isfdb {
    fn name(&self) -> &'static str {
        "isfdb"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let titles = target.link_ids("isfdb-title").map(|id| ("title", id));
        let authors = target.link_ids("isfdb-author").map(|id| ("ea", id));
        let pages = titles.chain(authors);
        pages
            .map(|(script, id)| format!("{ROOT}/{script}.cgi?{id}"))
            .collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        if url.contains("/ea.cgi") {
            return Page {
                entities: vec![author(url, &document)],
                links: Vec::new(),
            };
        }
        let entities = title(url, &document);
        let authors = entities[0].facts.iter().filter(|fact| fact.field == AUTHOR);
        let links = authors.map(|fact| format!("isfdb-author:{}", fact.detail));
        Page {
            links: links.collect(),
            entities,
        }
    }
}

fn ends_field(element: ElementRef) -> bool {
    ["b", "br", "li"].contains(&element.value().name())
        || element
            .value()
            .classes()
            .any(|class| class == "notes" || class == "recordID")
}

pub fn fields(document: &Html) -> Vec<Field<'_>> {
    let boxes = select(document.root_element(), "div.ContentBox");
    let Some(content) = boxes.first() else {
        return Vec::new();
    };
    let mut fields = Vec::new();
    for label in select(*content, "b") {
        let mut value = String::new();
        let mut elements = Vec::new();
        for node in label.next_siblings() {
            let Some(element) = ElementRef::wrap(node) else {
                value.push_str(node.value().as_text().map_or("", |text| text));
                continue;
            };
            if ends_field(element) {
                break;
            }
            value.push_str(&visible(element));
            elements.push(element);
        }
        let label = visible(label).trim_end_matches(':').to_string();
        fields.push(Field {
            label,
            value: clean(&value),
            elements,
        });
    }
    fields
}

const TOOLTIP: [&str; 2] = ["mouseover", "tooltiptext"];

fn tooltip(element: ElementRef) -> bool {
    let classes = element.value().classes();
    classes.into_iter().any(|class| TOOLTIP.contains(&class))
}

pub fn visible(element: ElementRef) -> String {
    let shown = element.descendants().filter(|node| {
        let mut around = node.ancestors().filter_map(ElementRef::wrap);
        !around.any(tooltip)
    });
    let texts = shown.filter_map(|node| node.value().as_text().map(|text| &**text));
    clean(&texts.collect::<String>())
}

fn romanized(element: ElementRef) -> Vec<String> {
    let tips = select(element, ".tooltiptext").into_iter();
    let lines = tips.flat_map(|tip| tip.text().map(clean).collect::<Vec<_>>());
    lines.filter(|line| !line.is_empty()).collect()
}

fn first_text(element: ElementRef, css: &str) -> Option<String> {
    select(element, css).first().map(|found| visible(*found))
}

fn linked_id(element: ElementRef) -> String {
    let link = select(element, "a").into_iter().chain([element]);
    let href = link.filter_map(|link| link.value().attr("href")).next();
    href.map(query_id).unwrap_or_default()
}

fn title(url: &str, document: &Html) -> Vec<Entity> {
    let mut book = Entity::new(Kind::Book, &query_id(url), url);
    let mut entities = Vec::new();
    for field in fields(document) {
        let value = field.value.as_str();
        match field.label.as_str() {
            "Title" => book.add(TITLE, value, ""),
            "Date" => book.add(FIRST_PUBLISHED, &date(value), ""),
            "Type" => book.add(FORM, &value.to_lowercase(), ""),
            "Language" => book.add(LANGUAGE, language_code(value), ""),
            "Length" => book.add(FORM, &value.to_lowercase(), ""),
            "User Rating" => rating(value, &mut book),
            "Variant Title of" => {
                for link in &field.elements {
                    book.add(WORK, &visible(*link), &linked_id(*link));
                }
            }
            "Webpages" => webpages(&field, &mut book),
            "Author" | "Authors" | "Editor" | "Editors" => {
                let role = if field.label.starts_with("Editor") {
                    EDITOR
                } else {
                    AUTHOR
                };
                for link in field
                    .elements
                    .iter()
                    .filter(|link| !linked_id(**link).is_empty())
                {
                    book.add(role, &visible(*link), &linked_id(*link));
                }
            }
            "Series" => {
                let id = field.elements.first().map(|link| linked_id(*link));
                let id = id.unwrap_or_default();
                let url = format!("{ROOT}/pe.cgi?{id}");
                let mut series = Entity::new(Kind::Series, &id, &url);
                series.add(TITLE, value, "");
                entities.push(series);
                book.add(SERIES, value, &id);
            }
            "Series Number" => {
                let id = book.facts.iter().find(|fact| fact.field == SERIES);
                let id = id.map(|fact| fact.detail.clone()).unwrap_or_default();
                book.add(SERIES_POSITION, value, &id);
            }
            "Current Tags" => tags(value, &mut book),
            _ => {}
        }
    }
    translations(document, &mut book);
    awards(document, &mut book);
    publications(document, &mut book);
    entities.insert(0, book);
    entities
}

fn rating(value: &str, book: &mut Entity) {
    let Some((average, votes)) = value.split_once(" (") else {
        return;
    };
    book.add(RATING, &number(average), "10");
    book.add(RATINGS_COUNT, &number(votes), "");
}

fn webpages(field: &Field, entity: &mut Entity) {
    for link in &field.elements {
        let href = link.value().attr("href").unwrap_or_default();
        entity.add(WEBSITE, href, "");
    }
}

fn publications(document: &Html, book: &mut Entity) {
    let tables = select(document.root_element(), "table.publications");
    let Some(table) = tables.first() else { return };
    let headers: Vec<String> = select(*table, "th").into_iter().map(visible).collect();
    let column = |name: &str| headers.iter().position(|header| header.starts_with(name));
    let rows = select(*table, "tr");
    let rows: Vec<_> = rows
        .into_iter()
        .filter(|row| !select(*row, "td").is_empty())
        .collect();
    book.add(EDITIONS_COUNT, &rows.len().to_string(), "");
    let language = book.facts.iter().find(|fact| fact.field == LANGUAGE);
    let language = language.map(|fact| fact.value.clone()).unwrap_or_default();
    for row in rows {
        let cells: Vec<String> = select(row, "td").into_iter().map(visible).collect();
        let cell = |name: &str| column(name).and_then(|index| cells.get(index).cloned());
        let cell = |name: &str| cell(name).unwrap_or_default();
        let (field, digits) = isbn(&cell("ISBN"));
        book.add(field, &digits, "");
        let publisher = cell("Publisher");
        let publisher = publisher.split(" / ").next().unwrap_or_default();
        book.add(PUBLISHER, publisher, "");
        book.add(FORMAT, &cell("Format"), "");
        let edition = Edition {
            id: isbn13(&digits).unwrap_or_else(|| linked_id(row)),
            language: language.clone(),
            published: date(&cell("Date")),
            publisher: publisher.into(),
            format: cell("Format"),
            pages: cell("Pages"),
            title: cell("Title"),
        };
        book.add(EDITION, &edition.id, &edition.detail());
    }
    book.facts
        .retain(|fact| fact.field != EDITIONS_COUNT || fact.value != "0");
}

fn tags(value: &str, book: &mut Entity) {
    for tag in value.split("),") {
        let Some((name, count)) = tag.rsplit_once(" (") else {
            continue;
        };
        let count: u32 = count.trim_end_matches(')').trim().parse().unwrap_or(0);
        if count >= 2 {
            book.add(TAG, name, &count.to_string());
        }
    }
}

fn translations(document: &Html, book: &mut Entity) {
    for table in select(document.root_element(), "table.variantscolumn") {
        if !select(table, "th")
            .iter()
            .any(|header| visible(*header) == "Language")
        {
            continue;
        }
        for row in select(table, "tr") {
            let cells = select(row, "td");
            let [year, language, title] = cells.as_slice() else {
                continue;
            };
            let code = language_code(&visible(*language));
            let name = first_text(*title, "a").unwrap_or_else(|| visible(*title));
            let year = year_in(&visible(*year));
            book.add(TRANSLATION, &name, &format!("{code} {year}"));
        }
    }
}

fn awards(document: &Html, book: &mut Entity) {
    let boxes = select(document.root_element(), "div.ContentBox");
    let found = boxes
        .into_iter()
        .find(|content| first_text(*content, "h3").as_deref() == Some("Awards"));
    let Some(awards) = found else { return };
    for row in select(awards, "tr") {
        let cells = select(row, "td");
        let [place, award, rest @ ..] = cells.as_slice() else {
            continue;
        };
        let place = first_text(*place, "a").unwrap_or_default();
        let award = first_text(*award, "a").unwrap_or_default();
        let Some((year, name)) = award.split_once(' ') else {
            continue;
        };
        let won = place == "Win" || place == "1";
        let category = rest.first().map(|cell| visible(*cell)).unwrap_or_default();
        book.add(
            AWARD,
            name,
            &super::fields::award(won, &year_in(year), &category),
        );
    }
}

fn author(url: &str, document: &Html) -> Entity {
    let mut author = Entity::new(Kind::Author, &query_id(url), url);
    for field in fields(document) {
        let value = field.value.as_str();
        match field.label.as_str() {
            "Author" => author.add(NAME, value, ""),
            "Legal Name" => author.add(LEGAL_NAME, value, ""),
            "Birthplace" => author.add(BIRTHPLACE, value, ""),
            "Birthdate" => author.add(BORN, &date(value), ""),
            "Date of Death" => author.add(DIED, &date(value), ""),
            "Language" => author.add(LANGUAGE, language_code(value), ""),
            "Webpages" => webpages(&field, &mut author),
            "Author Tags" => tags(value, &mut author),
            "Used These Alternate Names" | "Alternate Names" => {
                for element in &field.elements {
                    let id = linked_id(*element);
                    author.add(PSEUDONYM, &visible(*element), &id);
                    for name in romanized(*element) {
                        author.add(PSEUDONYM, &name, &id);
                    }
                }
            }
            _ => {}
        }
    }
    author
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_title_page() {
        let html = r#"<div class="ContentBox"><ul>
            <li><b>Title:</b> The Glass Orchard
              <span class="recordID"><b>Title Record # </b>4242</span>
            <li><b>Author:</b> <a href="https://www.isfdb.org/cgi-bin/ea.cgi?901">Mira
              Holloway</a>
            <li><b>Date:</b> 1987-03-00
            <li><b>Type:</b> NOVEL
            <li><b>Series:</b> <a href="pe.cgi?55">Orchards</a>
            <li><b>Series Number:</b> 1
            <li><b>User Rating:</b> 8.17 (6 votes)
            <li><b>Current Tags:</b> fantasy (5), dull (1)
            </ul></div>
            <div class="ContentBox"><h3>Awards</h3><table><tr>
            <td><a href="/x">Win</a></td><td><a href="/x">1988 Lantern Prize</a></td>
            <td>Best Novel</td></tr></table></div>
            <table class="publications"><tr><th>Title</th><th>Date</th>
            <th>Publisher/Pub. Series</th><th>ISBN/Catalog ID</th><th>Pages</th>
            <th>Format</th></tr>
            <tr><td><a href="pl.cgi?606">The Glass Orchard</a></td><td>1987-03-00</td>
            <td>Northmark House / Lanterns</td>
            <td>978-0-306-40615-7</td><td>412</td><td>tp</td></tr>
            <tr><td><a href="pl.cgi?607">The Glass Orchard</a></td><td>1990-00-00</td>
            <td>Lantern Books</td><td>#LB-12</td><td></td><td>pb</td></tr></table>"#;
        let page = Isfdb.parse("https://www.isfdb.org/cgi-bin/title.cgi?4242", html);
        let book = &page.entities[0];
        assert_eq!(book.id, "4242");
        assert!(book.has("title", "The Glass Orchard", ""));
        assert!(book.has("author", "Mira Holloway", "901"));
        assert!(book.has("form", "novel", ""));
        assert!(book.has("series", "Orchards", "55"));
        assert!(book.has("series_position", "1", "55"));
        assert!(book.has("first_published", "1987-03", ""));
        assert!(book.has("rating", "8.17", "10"));
        assert!(book.has("ratings_count", "6", ""));
        assert!(book.has("isbn13", "9780306406157", ""));
        assert!(book.has("publisher", "Northmark House", ""));
        assert!(book.has("editions_count", "2", ""));
        let detail = "|1987-03|Northmark House|tp|412|The Glass Orchard";
        assert!(book.has("edition", "9780306406157", detail));
        assert!(book.has(
            "edition",
            "607",
            "|1990|Lantern Books|pb||The Glass Orchard"
        ));
        assert_eq!(page.links, ["isfdb-author:901"]);
        assert!(book.has("tag", "fantasy", "5"));
        assert!(!book.has("tag", "dull", "1"));
        assert!(book.has("award", "Lantern Prize", "won 1988 Best Novel"));
        assert_eq!(page.entities[1].id, "55");
    }

    #[test]
    fn reads_author_page() {
        let html = r#"<div class="ContentBox"><ul>
            <li><b>Author:</b> Mira Holloway
            <li><b>Birthdate:</b> 12 May 1950
            <li><b>Used These Alternate Names:</b>
              <a href="https://www.isfdb.org/cgi-bin/ea.cgi?902">M. H. Lowe</a>,
              <div class="tooltip"><a href="https://www.isfdb.org/cgi-bin/ea.cgi?903"
              >Мира Холлоуэй</a><sup class="mouseover">?</sup><span
              class="tooltiptext">Mira Kholloui<br>Mira Holloway</span></div>
            </ul></div>"#;
        let page = Isfdb.parse("https://www.isfdb.org/cgi-bin/ea.cgi?901", html);
        let author = &page.entities[0];
        assert!(author.has("born", "1950-05-12", ""));
        assert!(author.has("pseudonym", "M. H. Lowe", "902"));
        assert!(author.has("pseudonym", "Мира Холлоуэй", "903"));
        assert!(author.has("pseudonym", "Mira Kholloui", "903"));
        assert!(author.has("pseudonym", "Mira Holloway", "903"));
        assert!(!author.facts.iter().any(|fact| fact.value.contains('?')));
    }
}
