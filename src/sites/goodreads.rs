// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, first_text, language_code, last_segment};
use super::{select, text};
use facts::{Edition, isbn13};
use scraper::{ElementRef, Html};
use serde_json::Value;

pub struct Goodreads;

const ROOT: &str = "https://www.goodreads.com";

const ROLES: [(&str, &str); 4] = [
    ("author", AUTHOR),
    ("translator", TRANSLATOR),
    ("illustrator", ILLUSTRATOR),
    ("editor", EDITOR),
];

impl Site for Goodreads {
    fn name(&self) -> &'static str {
        "goodreads"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let books = target.link_ids("goodreads-book");
        let books = books.map(|id| format!("{ROOT}/book/show/{id}"));
        let authors = target.link_ids("goodreads-author");
        let authors = authors.map(|id| format!("{ROOT}/author/show/{id}"));
        let known = ["goodreads-book", "wikidata"];
        let unknown = known
            .iter()
            .all(|prefix| target.link_ids(prefix).next().is_none());
        let isbn = target.link_ids("isbn").next().filter(|_| unknown);
        let isbn = isbn.map(|isbn| format!("{ROOT}/book/isbn/{isbn}"));
        books.chain(authors).chain(isbn).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        if url.contains("/author/") {
            let document = Html::parse_document(body);
            return Page {
                entities: vec![author(url, document.root_element())],
                links: Vec::new(),
            };
        }
        let entities = book(&state(body));
        let authors = entities.iter().filter(|entity| entity.kind == Kind::Author);
        let links = authors.map(|author| format!("goodreads-author:{}", author.id));
        let books = entities.iter().filter(|entity| entity.kind == Kind::Book);
        let works = books
            .flat_map(|book| &book.facts)
            .filter(|fact| fact.field == WORK);
        let works = works.map(|work| format!("goodreads-work:{}", work.value));
        Page {
            links: links.chain(works).collect(),
            entities,
        }
    }
}

fn time(value: &Value) -> String {
    value.as_i64().map(millis_date).unwrap_or_default()
}

fn state(body: &str) -> Value {
    let read = |json: &str| serde_json::from_str::<Value>(json).unwrap_or_default();
    if body.starts_with('{') {
        return read(body)["pageProps"]["apolloState"].take();
    }
    let document = Html::parse_document(body);
    let script = first_text(document.root_element(), "script#__NEXT_DATA__");
    read(&script.unwrap_or_default())["props"]["pageProps"]["apolloState"].take()
}

fn book(state: &Value) -> Vec<Entity> {
    let Some(entries) = state.as_object() else {
        return Vec::new();
    };
    let work = entries.iter().find(|(key, _)| key.starts_with("Work:"));
    let work = work.map_or(&Value::Null, |entry| entry.1);
    let books = entries.iter().filter(|(key, entry)| {
        key.starts_with("Book:") && entry.get("titleComplete").is_some()
    });
    books
        .flat_map(|(_, entry)| edition(entry, work, state))
        .collect()
}

fn edition(entry: &Value, work: &Value, state: &Value) -> Vec<Entity> {
    let id = value_text(&entry["legacyId"]);
    let mut book = Entity::new(Kind::Book, &id, &value_text(&entry["webUrl"]));
    let details = &entry["details"];
    let language = language_code(&value_text(&details["language"]["name"]));
    book.add(TITLE, &value_text(&entry["titleComplete"]), language);
    book.add(LANGUAGE, language, "");
    book.add(PUBLISHED, &time(&details["publicationTime"]), "");
    book.add(PUBLISHER, &value_text(&details["publisher"]), "");
    book.add(PAGES, &value_text(&details["numPages"]), "");
    book.add(FORMAT, &value_text(&details["format"]), "");
    book.add(ISBN13, &value_text(&details["isbn13"]), "");
    book.add(ISBN10, &value_text(&details["isbn"]), "");
    book.add(COVER, &value_text(&entry["imageUrl"]), "");
    for genre in items(entry, "bookGenres") {
        let genre = &genre["genre"];
        book.add(
            GENRE,
            &value_text(&genre["name"]),
            &last_segment(&value_text(&genre["webUrl"])),
        );
    }
    let isbn = [&details["isbn13"], &details["isbn"]].map(value_text);
    let edition = Edition {
        id: isbn
            .iter()
            .find_map(|isbn| isbn13(isbn))
            .unwrap_or_else(|| id.clone()),
        language: language.into(),
        published: time(&details["publicationTime"]),
        publisher: value_text(&details["publisher"]),
        format: value_text(&details["format"]),
        pages: value_text(&details["numPages"]),
        title: value_text(&entry["titleComplete"]),
    };
    book.add(EDITION, &edition.id, &edition.detail());
    add_work(&mut book, work);
    let mut entities = contributors(&mut book, entry, state);
    entities.extend(series(&mut book, entry, state));
    entities.insert(0, book);
    entities
}

fn add_work(book: &mut Entity, work: &Value) {
    let details = &work["details"];
    let stats = &work["stats"];
    book.add(WORK, &value_text(&work["legacyId"]), "");
    book.add(ORIGINAL_TITLE, &value_text(&details["originalTitle"]), "");
    book.add(FIRST_PUBLISHED, &time(&details["publicationTime"]), "");
    book.add(RATING, &value_text(&stats["averageRating"]), "5");
    book.add(RATINGS_COUNT, &value_text(&stats["ratingsCount"]), "");
    book.add(REVIEWS_COUNT, &value_text(&stats["textReviewsCount"]), "");
    for found in items(details, "awardsWon") {
        let year = time(&found["awardedAt"]);
        let year = year.get(..4).unwrap_or_default();
        let won = found["designation"] == "WINNER";
        let detail = award(won, year, &value_text(&found["category"]));
        book.add(AWARD, &value_text(&found["name"]), &detail);
    }
    for place in items(details, "places") {
        let id = last_segment(&value_text(&place["webUrl"]));
        book.add(SETTING, &value_text(&place["name"]), &id);
    }
    for character in items(details, "characters") {
        let id = last_segment(&value_text(&character["webUrl"]));
        book.add(CHARACTER, &value_text(&character["name"]), &id);
    }
}

fn contributors(book: &mut Entity, entry: &Value, state: &Value) -> Vec<Entity> {
    let primary = [&entry["primaryContributorEdge"]].into_iter();
    let edges = primary.chain(items(entry, "secondaryContributorEdges"));
    let mut entities = Vec::new();
    for edge in edges {
        let role = edge["role"].as_str().unwrap_or("Author").to_lowercase();
        let Some((_, field)) = ROLES.iter().find(|(known, _)| *known == role) else {
            continue;
        };
        let contributor = &state[edge["node"]["__ref"].as_str().unwrap_or_default()];
        let url = value_text(&contributor["webUrl"]);
        let id = last_segment(&url);
        book.add(field, &value_text(&contributor["name"]), &id);
        if *field != AUTHOR || id.is_empty() {
            continue;
        }
        let mut author = Entity::new(Kind::Author, &id, &url);
        author.add(NAME, &value_text(&contributor["name"]), "");
        author.add(IMAGE, &value_text(&contributor["profileImageUrl"]), "");
        author.add(
            WORKS_COUNT,
            &value_text(&contributor["works"]["totalCount"]),
            "",
        );
        let followers = &contributor["followers"]["totalCount"];
        author.add(FOLLOWERS_COUNT, &value_text(followers), "");
        entities.push(author);
    }
    entities
}

fn series(book: &mut Entity, entry: &Value, state: &Value) -> Vec<Entity> {
    let mut entities = Vec::new();
    for entry in items(entry, "bookSeries") {
        let found = &state[entry["series"]["__ref"].as_str().unwrap_or_default()];
        let url = value_text(&found["webUrl"]);
        let id = last_segment(&url);
        book.add(SERIES, &value_text(&found["title"]), &id);
        book.add(SERIES_POSITION, &value_text(&entry["userPosition"]), &id);
        let mut series = Entity::new(Kind::Series, &id, &url);
        series.add(TITLE, &value_text(&found["title"]), "");
        entities.push(series);
    }
    entities
}

fn author(url: &str, root: ElementRef) -> Entity {
    let mut author = Entity::new(Kind::Author, &last_segment(url), url);
    let name = first_text(root, "h1 [itemprop=name]").or_else(|| first_text(root, "h1"));
    author.add(NAME, &name.unwrap_or_default(), "");
    let image = select(root, "[itemprop=image]").into_iter().next();
    let image = image.and_then(|found| found.attr("content").or(found.attr("src")));
    author.add(IMAGE, image.unwrap_or_default(), "");
    for (field, css) in [
        (RATING, "[itemprop=ratingValue]"),
        (RATINGS_COUNT, "[itemprop=ratingCount]"),
        (REVIEWS_COUNT, "[itemprop=reviewCount]"),
    ] {
        let scale = if field == RATING { "5" } else { "" };
        author.add(
            field,
            &number(&first_text(root, css).unwrap_or_default()),
            scale,
        );
    }
    let works = select(root, "a[href^='/author/list/']")
        .into_iter()
        .map(text);
    let works = works
        .map(|shown| number(&shown))
        .find(|count| !count.is_empty());
    author.add(WORKS_COUNT, &works.unwrap_or_default(), "");
    for title in select(root, "div.dataTitle") {
        data(&mut author, title);
    }
    author
}

const FORMER_STATES: [&str; 12] = [
    "Empire",
    "Mandatory",
    "Soviet",
    "USSR",
    "Kingdom of",
    "Austria-Hungary",
    "Czechoslovakia",
    "Yugoslavia",
    "Prussia",
    "Colony",
    "British India",
    "East Germany",
];

fn historic(place: &str) -> &str {
    let Some((before, _)) = place.rsplit_once(", ") else {
        return place;
    };
    let former = before.rsplit(", ").next().unwrap_or_default();
    match FORMER_STATES.iter().any(|state| former.contains(state)) {
        true => before,
        false => place,
    }
}

fn data(author: &mut Entity, title: ElementRef) {
    let Some(item) = title.next_siblings().find_map(ElementRef::wrap) else {
        return;
    };
    let label = text(title);
    if label == "Born" {
        let place = title.next_sibling().and_then(|node| node.value().as_text());
        let place = place.map_or("", |place| place.trim().trim_start_matches("in "));
        author.add(BIRTHPLACE, historic(place), "");
    }
    let field = match label.as_str() {
        "Born" => return author.add(BORN, &date(&text(item)), ""),
        "Died" => return author.add(DIED, &date(&text(item)), ""),
        "Genre" => GENRE,
        "Influences" => INFLUENCE,
        "Website" => WEBSITE,
        _ => return,
    };
    for link in select(item, "a[href]") {
        let href = link.attr("href").unwrap_or_default();
        let detail = match field {
            WEBSITE => "",
            _ => &last_segment(href),
        };
        let shown = match (field, link.attr("title")) {
            (WEBSITE, _) => href.into(),
            (_, Some(title)) => title.into(),
            _ => text(link),
        };
        if !shown
            .trim_matches(['.', '…', ' '])
            .eq_ignore_ascii_case("more")
        {
            author.add(field, &shown, detail);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_book_page_state() {
        let state = r#"{"props": {"pageProps": {"apolloState": {
            "Work:kca1": {"legacyId": 31, "details": {
                "originalTitle": "The Glass Orchard",
                "publicationTime": 541728000000,
                "awardsWon": [{"name": "Lantern Prize", "designation": "WINNER",
                    "awardedAt": 573264000000, "category": "Novel"}],
                "places": [{"name": "Port Elva", "webUrl": "/places/9"}],
                "characters": [{"name": "Tamsin Reed",
                    "webUrl": "https://example.org/characters/4-tamsin"}]},
                "stats": {"averageRating": 4.1, "ratingsCount": 2001,
                    "textReviewsCount": 140}},
            "Series:s1": {"title": "Orchards", "webUrl": "https://example.org/s/88-x"},
            "Contributor:c1": {"name": "Mira Holloway",
                "webUrl": "https://example.org/author/show/5.Mira",
                "works": {"totalCount": 12}},
            "Contributor:c2": {"name": "Ola Brenn",
                "webUrl": "https://example.org/author/show/6.Ola"},
            "Book:b1": {"legacyId": 77, "webUrl": "https://example.org/book/show/77",
                "titleComplete": "The Glass Orchard (Orchards, #1)",
                "imageUrl": "https://example.org/cover/77.jpg",
                "details": {"numPages": 320, "isbn13": "9780000000002",
                    "language": {"name": "English"}, "publicationTime": 1029394800000},
                "primaryContributorEdge": {"node": {"__ref": "Contributor:c1"},
                    "role": "Author"},
                "secondaryContributorEdges": [{"node": {"__ref": "Contributor:c2"},
                    "role": "Translator"}],
                "bookGenres": [{"genre": {"name": "Fantasy",
                    "webUrl": "https://example.org/genres/fantasy"}}],
                "bookSeries": [{"userPosition": "1", "series": {"__ref": "Series:s1"}}]}
        }}}}"#;
        let html = format!(r#"<script id="__NEXT_DATA__">{state}</script>"#);
        let page = Goodreads.parse("https://www.goodreads.com/book/show/77", &html);
        let data = state.strip_prefix(r#"{"props": "#).unwrap();
        let data = data.strip_suffix('}').unwrap();
        let read = Goodreads.parse("https://www.goodreads.com/book/show/77", data);
        assert_eq!(read.entities, page.entities);
        let book = &page.entities[0];
        assert_eq!(book.id, "77");
        assert!(book.has("title", "The Glass Orchard (Orchards, #1)", "en"));
        assert!(book.has("pages", "320", ""));
        assert!(book.has("first_published", "1987-03-03", ""));
        assert!(book.has("published", "2002-08-15", ""));
        assert!(book.has("award", "Lantern Prize", "won 1988 Novel"));
        assert!(book.has("series", "Orchards", "88"));
        assert!(book.has("series_position", "1", "88"));
        assert!(book.has("author", "Mira Holloway", "5"));
        assert!(book.has("translator", "Ola Brenn", "6"));
        assert!(book.has("rating", "4.1", "5"));
        assert!(book.has("reviews_count", "140", ""));
        assert!(book.has("character", "Tamsin Reed", "4"));
        assert!(book.has("genre", "Fantasy", "fantasy"));
        assert!(book.has("cover", "https://example.org/cover/77.jpg", ""));
        let kinds: Vec<Kind> = page.entities.iter().map(|entity| entity.kind).collect();
        assert_eq!(kinds, [Kind::Book, Kind::Author, Kind::Series]);
        assert!(page.entities[1].has("works_count", "12", ""));
        assert_eq!(page.links, ["goodreads-author:5", "goodreads-work:31"]);
        let detail = "en|2002-08-15|||320|The Glass Orchard (Orchards, #1)";
        assert!(book.has("edition", "9780000000002", detail));
    }

    #[test]
    fn looks_up_targets_without_other_ids_by_isbn() {
        let mut target = Target {
            kind: Kind::Book,
            id: 1,
            name: "The Glass Orchard".into(),
            names: Vec::new(),
            author: "Mira Holloway".into(),
            authors: Vec::new(),
            born: 0,
            language: "en".into(),
            links: vec!["isbn:9780306406157".into()],
        };
        let isbn = format!("{ROOT}/book/isbn/9780306406157");
        assert_eq!(Goodreads.urls(&target), [isbn]);
        target.links.push("wikidata:Q900001".into());
        assert!(Goodreads.urls(&target).is_empty());
    }

    #[test]
    fn reads_author_page() {
        let html = r#"<h1><span itemprop="name">Mira Holloway</span></h1>
            <img itemprop="image" src="https://example.org/a/5.jpg">
            <div class="dataTitle">Born</div>
            in Port Elva, Northmark
            <div class="dataItem" itemprop="birthDate">May 12, 1950</div>
            <div class="dataTitle">Genre</div><div class="dataItem">
            <a href="/genres/fantasy">Fantasy</a> <a href="/x">...more</a></div>
            <div class="dataTitle">Influences</div><div class="dataItem">
            <span id="freeTextContainer1"><a title="Ida Wren"
            href="https://www.goodreads.com/author/show/8.Ida_Wren">Ida W</a></span>
            <span id="freeText1" style="display:none"><a title="Ida Wren"
            href="https://www.goodreads.com/author/show/8.Ida_Wren">Ida Wren</a>,
            <a title="Ola Brenn" href="https://www.goodreads.com/author/show/6.Ola">Ola
            Brenn</a></span></div>
            <span itemprop="ratingValue">4.38</span>
            <span itemprop="ratingCount">1,204</span>
            <a href="/author/list/5.Mira">23 distinct works</a>"#;
        let page = Goodreads.parse("https://www.goodreads.com/author/show/5", html);
        let author = &page.entities[0];
        assert!(author.has("name", "Mira Holloway", ""));
        assert!(author.has("born", "1950-05-12", ""));
        assert!(author.has("birthplace", "Port Elva, Northmark", ""));
        assert_eq!(
            historic("Port Elva, Northmark Empire, Northmark Republic"),
            "Port Elva, Northmark Empire"
        );
        assert_eq!(
            historic("Oak Bay, Elvia, Northmark"),
            "Oak Bay, Elvia, Northmark"
        );
        assert!(author.has("genre", "Fantasy", "fantasy"));
        assert!(author.has("influence", "Ida Wren", "8"));
        assert!(author.has("influence", "Ola Brenn", "6"));
        assert!(!author.has("influence", "Ida W", "8"));
        assert!(author.has("rating", "4.38", "5"));
        assert!(author.has("ratings_count", "1204", ""));
        assert!(author.has("works_count", "23", ""));
        assert!(author.has("image", "https://example.org/a/5.jpg", ""));
    }
}
