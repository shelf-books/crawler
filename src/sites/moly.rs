// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, first_text, last_segment, select, text};
use scraper::{ElementRef, Html};

pub struct Moly;

const ROOT: &str = "https://moly.hu";

const MONTHS: [&str; 12] = [
    "január",
    "február",
    "március",
    "április",
    "május",
    "június",
    "július",
    "augusztus",
    "szeptember",
    "október",
    "november",
    "december",
];

impl Site for Moly {
    fn name(&self) -> &'static str {
        "moly"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let books = target.link_ids("moly-book");
        let books = books.map(|id| format!("{ROOT}/konyvek/{id}"));
        let authors = target.link_ids("moly-author");
        let authors = authors.map(|id| format!("{ROOT}/alkotok/{id}"));
        books.chain(authors).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        if url.contains("/alkotok/") {
            let mut entity = Entity::new(Kind::Author, &last_segment(url), url);
            author(&mut entity, root);
            return Page {
                entities: vec![entity],
                links: Vec::new(),
            };
        }
        let mut entity = Entity::new(Kind::Book, &last_segment(url), url);
        let links = book(&mut entity, root);
        Page {
            entities: vec![entity],
            links,
        }
    }
}

fn book(entity: &mut Entity, root: ElementRef) -> Vec<String> {
    let heading = first_text(root, "h1 .item").unwrap_or_default();
    let heading = heading.replace('\u{200b}', "");
    let series = first_text(root, "h1 .item a").unwrap_or_default();
    entity.add(TITLE, heading.trim_end_matches(&series), "hu");
    let series = series.trim_matches(['(', ')']).trim_end_matches('.');
    let (name, position) = series.rsplit_once(' ').unwrap_or((series, ""));
    let series_id = select(root, "h1 .item a")
        .first()
        .map(|link| href_id(*link));
    let series_id = series_id.unwrap_or_default();
    entity.add(SERIES, name, &series_id);
    entity.add(SERIES_POSITION, &number(position), &series_id);
    let rating = first_text(root, "h1 .like_count").unwrap_or_default();
    entity.add(RATING, &number(rating.trim_end_matches('%')), "100");
    let votes = first_text(root, "h1 .statistic_link").unwrap_or_default();
    entity.add(RATINGS_COUNT, &number(&votes), "");
    for tag in select(root, "#book_tags a.tag") {
        let genre = tag.value().classes().any(|class| class == "genre");
        entity.add(if genre { GENRE } else { TAG }, &text(tag), "");
    }
    for row in select(root, "table.book_data tr") {
        let value = first_text(row, "td").unwrap_or_default();
        match first_text(row, "th").unwrap_or_default().as_str() {
            "Eredeti mű" => original(entity, row),
            "Eredeti megjelenés éve" => entity.add(FIRST_PUBLISHED, &value, ""),
            _ => {}
        }
    }
    let counts = select(root, "h3 strong").into_iter().map(text);
    let editions = counts.into_iter().find(|count| count.ends_with("kiadás"));
    entity.add(EDITIONS_COUNT, &number(&editions.unwrap_or_default()), "");
    editions_facts(entity, root);
    let mut links = Vec::new();
    for author in select(root, ".authors a[href^='/alkotok/']") {
        let author_id = href_id(author);
        entity.add(AUTHOR, &text(author), &author_id);
        links.push(format!("moly-author:{author_id}"));
    }
    links
}

fn original(entity: &mut Entity, row: ElementRef) {
    let title = first_text(row, "td a").unwrap_or_default();
    let title = title
        .split_once(": ")
        .map_or(title.as_str(), |(_, title)| title);
    entity.add(ORIGINAL_TITLE, title, "");
}

fn editions_facts(entity: &mut Entity, root: ElementRef) {
    for edition in select(root, "#editions .flex_content") {
        for publisher in select(edition, "a[href^='/kiadok/']") {
            entity.add(PUBLISHER, &text(publisher), "");
        }
        let line = text(edition);
        if let Some((_, rest)) = line.split_once("ISBN: ") {
            let (field, digits) =
                isbn(rest.split_whitespace().next().unwrap_or_default());
            entity.add(field, &digits, "");
        }
        if !line.contains("Fordította") {
            continue;
        }
        for translator in select(edition, "a[href^='/alkotok/']") {
            entity.add(TRANSLATOR, &text(translator), &href_id(translator));
        }
    }
}

fn author(entity: &mut Entity, root: ElementRef) {
    let heading = first_text(root, "h1").unwrap_or_default();
    let nationality = first_text(root, "h1 a.label").unwrap_or_default();
    entity.add(NAME, heading.trim_end_matches(&nationality), "hu");
    entity.add(NATIONALITY, &nationality, "");
    let life = first_text(root, "p.date").unwrap_or_default();
    let (birth, death) = life.split_once(" – ").unwrap_or((&life, ""));
    for (part, field, place) in [(birth, BORN, BIRTHPLACE), (death, DIED, DEATHPLACE)] {
        let (day, rest) = part.split_once('(').unwrap_or((part, ""));
        entity.add(field, &hungarian_date(day), "");
        entity.add(place, rest.trim_end_matches(')'), "");
    }
    for row in select(root, "table tr") {
        let value = first_text(row, "td").unwrap_or_default();
        match first_text(row, "th").unwrap_or_default().as_str() {
            "Teljes név" => entity.add(LEGAL_NAME, &value, ""),
            "Katalógusnév" => entity.add(ALT_NAME, &value, ""),
            "Nem" => entity.add(GENDER, gender(&value), ""),
            "Honlap" => entity.add(WEBSITE, &value, ""),
            _ => {}
        }
    }
    for counter in select(root, "h3") {
        if first_text(counter, "a").as_deref() == Some("Könyvei") {
            entity.add(
                WORKS_COUNT,
                &first_text(counter, ".counter").unwrap_or_default(),
                "",
            );
        }
    }
    for series in select(root, "p a[href^='/sorozatok/']") {
        entity.add(SERIES, &text(series), &href_id(series));
    }
}

fn gender(value: &str) -> &str {
    match value {
        "férfi" => "male",
        "nő" => "female",
        other => other,
    }
}

fn href_id(link: ElementRef) -> String {
    last_segment(link.value().attr("href").unwrap_or_default())
}

fn hungarian_date(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let year = words.first().map_or("", |year| year.trim_end_matches('.'));
    let month = words
        .get(1)
        .and_then(|name| MONTHS.iter().position(|month| month == name));
    let day = words.get(2).map_or("", |day| day.trim_end_matches('.'));
    match (month, day.parse::<u32>()) {
        (Some(month), Ok(day)) => format!("{year}-{:02}-{day:02}", month + 1),
        (Some(month), _) => format!("{year}-{:02}", month + 1),
        _ => year.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_book_heading_tags_and_editions() {
        let body = "<div class='authors'>\
            <a href='/alkotok/mira-holloway'>Mira Holloway</a>\
            </div><h1><span class='item'>Az üvegkert <a href='/sorozatok/kertek'>\
            (Kertek 2.)</a></span><span class='like_count'>87%</span>\
            <a class='statistic_link'>203 csillagozás</a></h1>\
            <div id='book_tags'><a class='tag genre'>regény</a>\
            <a class='tag'>kert</a></div>\
            <table class='book_data'><tr><th>Eredeti mű</th><td>\
            <a>Mira Holloway: The Glass Orchard</a></td></tr><tr>\
            <th>Eredeti megjelenés éve</th><td>1987</td></tr></table>\
            <h3><strong>2 kiadás</strong></h3>\
            <div id='editions'><div class='flex_content'>\
            <a href='/kiadok/lanta'>Lanta</a> 260 oldal · ISBN: 9630000000 · \
            Fordította: <a href='/alkotok/kiss-anna'>Kiss Anna</a></div></div>";
        let page = Moly.parse(&format!("{ROOT}/konyvek/77"), body);
        let book = &page.entities[0];
        assert!(book.has("title", "Az üvegkert", "hu"));
        assert!(book.has("series", "Kertek", "kertek"));
        assert!(book.has("series_position", "2", "kertek"));
        assert!(book.has("rating", "87", "100"));
        assert!(book.has("ratings_count", "203", ""));
        assert!(book.has("genre", "regény", ""));
        assert!(book.has("original_title", "The Glass Orchard", ""));
        assert!(book.has("first_published", "1987", ""));
        assert!(book.has("editions_count", "2", ""));
        assert!(book.has("isbn10", "9630000000", ""));
        assert!(book.has("translator", "Kiss Anna", "kiss-anna"));
        assert!(book.has("author", "Mira Holloway", "mira-holloway"));
        assert_eq!(page.links, ["moly-author:mira-holloway"]);
    }

    #[test]
    fn reads_author_life() {
        let body = "<h1>Mira Holloway <a class='label'>kanadai</a></h1>\
            <p class='date'>1950. május  2. (Tidewick, Kanada) – 2001. március  6. \
            (Lornport, Kanada)</p><table><tr><th>Nem</th><td>nő</td></tr></table>\
            <h3><a>Könyvei</a> <span class='counter'>12</span></h3>";
        let page = Moly.parse(&format!("{ROOT}/alkotok/mira-holloway"), body);
        let author = &page.entities[0];
        assert!(author.has("name", "Mira Holloway", "hu"));
        assert!(author.has("nationality", "kanadai", ""));
        assert!(author.has("born", "1950-05-02", ""));
        assert!(author.has("birthplace", "Tidewick, Kanada", ""));
        assert!(author.has("died", "2001-03-06", ""));
        assert!(author.has("gender", "female", ""));
        assert!(author.has("works_count", "12", ""));
    }
}
