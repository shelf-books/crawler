use super::{Entity, Kind, Page, Site, Target, first_text, language_code, last_segment};
use super::{select, text};
use scraper::{ElementRef, Html};
use serde_json::Value;

pub struct Goodreads;

const ROOT: &str = "https://www.goodreads.com";

impl Site for Goodreads {
    fn name(&self) -> &'static str {
        "goodreads"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let (prefix, path) = match target.kind {
            Kind::Book => ("goodreads-book", "book"),
            _ => ("goodreads-author", "author"),
        };
        let ids = target.link_ids(prefix);
        ids.map(|id| format!("{ROOT}/{path}/show/{id}")).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let entities = match url.contains("/author/") {
            true => vec![author(url, document.root_element())],
            false => book(document.root_element()),
        };
        Page {
            entities,
            links: Vec::new(),
        }
    }
}

fn items<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value[key].as_array().into_iter().flatten()
}

fn string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

fn date(value: &Value) -> String {
    let Some(millis) = value.as_i64() else {
        return String::new();
    };
    crate::dump::date(millis.div_euclid(1000))
}

fn book(root: ElementRef) -> Vec<Entity> {
    let script = first_text(root, "script#__NEXT_DATA__").unwrap_or_default();
    let Ok(data) = serde_json::from_str::<Value>(&script) else {
        return Vec::new();
    };
    let state = &data["props"]["pageProps"]["apolloState"];
    let Some(entries) = state.as_object() else {
        return Vec::new();
    };
    let work = entries
        .iter()
        .find(|(key, _)| key.starts_with("Work:"))
        .map(|entry| entry.1);
    let mut entities = Vec::new();
    for (key, entry) in entries {
        if key.starts_with("Book:") && entry.get("titleComplete").is_some() {
            entities.extend(edition(entry, work.unwrap_or(&Value::Null), state));
        }
    }
    entities
}

fn edition(entry: &Value, work: &Value, state: &Value) -> Vec<Entity> {
    let id = string(&entry["legacyId"]);
    let url = string(&entry["webUrl"]);
    let mut book = Entity::new(Kind::Book, &id, &url);
    let details = &entry["details"];
    book.add("title", &string(&entry["titleComplete"]), "");
    book.add("work", &string(&work["legacyId"]), "");
    book.add(
        "original_title",
        &string(&work["details"]["originalTitle"]),
        "",
    );
    book.add(
        "first_published",
        &date(&work["details"]["publicationTime"]),
        "",
    );
    book.add("published", &date(&details["publicationTime"]), "");
    book.add("publisher", &string(&details["publisher"]), "");
    book.add("pages", &string(&details["numPages"]), "");
    book.add("format", &string(&details["format"]), "");
    book.add("isbn13", &string(&details["isbn13"]), "");
    book.add("isbn10", &string(&details["isbn"]), "");
    book.add(
        "language",
        language_code(&string(&details["language"]["name"])),
        "",
    );
    book.add("rating", &string(&work["stats"]["averageRating"]), "");
    book.add("ratings_count", &string(&work["stats"]["ratingsCount"]), "");
    book.add(
        "reviews_count",
        &string(&work["stats"]["textReviewsCount"]),
        "",
    );
    for genre in items(entry, "bookGenres") {
        book.add("genre", &string(&genre["genre"]["name"]), "");
    }
    for award in items(&work["details"], "awardsWon") {
        let result = if award["designation"] == "WINNER" {
            "won"
        } else {
            "nominated"
        };
        let year = date(&award["awardedAt"]);
        let year = year.get(..4).unwrap_or_default();
        book.add(
            "award",
            &string(&award["name"]),
            &format!("{result} {year}"),
        );
    }
    for place in items(&work["details"], "places") {
        book.add("setting", &string(&place["name"]), "");
    }
    for character in items(&work["details"], "characters") {
        book.add("character", &string(&character["name"]), "");
    }
    let mut entities = Vec::new();
    for contributor in contributors(entry, state) {
        let reference = string(&contributor["legacyId"]);
        book.add("author", &string(&contributor["name"]), &reference);
        let mut author =
            Entity::new(Kind::Author, &reference, &string(&contributor["webUrl"]));
        author.add("name", &string(&contributor["name"]), "");
        entities.push(author);
    }
    for entry in items(entry, "bookSeries") {
        let reference = entry["series"]["__ref"].as_str().unwrap_or_default();
        let found = &state[reference];
        let url = string(&found["webUrl"]);
        let series_id = last_segment(&url);
        let position = string(&entry["userPosition"]);
        book.add(
            "series",
            &string(&found["title"]),
            &format!("{series_id} #{position}"),
        );
        let mut series = Entity::new(Kind::Series, &series_id, &url);
        series.add("title", &string(&found["title"]), "");
        entities.push(series);
    }
    entities.insert(0, book);
    entities
}

fn contributors<'a>(entry: &Value, state: &'a Value) -> Vec<&'a Value> {
    let primary = [&entry["primaryContributorEdge"]].into_iter();
    let edges = primary.chain(items(entry, "secondaryContributorEdges"));
    let edges = edges.filter(|edge| {
        let role = edge["role"].as_str().unwrap_or("Author");
        role.eq_ignore_ascii_case("author")
    });
    let references = edges.filter_map(|edge| edge["node"]["__ref"].as_str());
    references.map(|reference| &state[reference]).collect()
}

fn author(url: &str, root: ElementRef) -> Entity {
    let mut author = Entity::new(Kind::Author, &last_segment(url), url);
    author.add("name", &first_text(root, "h1").unwrap_or_default(), "");
    for script in select(root, r#"script[type="application/ld+json"]"#) {
        let data: Value = serde_json::from_str(&text(script)).unwrap_or_default();
        if data["@type"] != "Person" {
            continue;
        }
        author.add("born", &string(&data["birthDate"]), "");
        author.add("died", &string(&data["deathDate"]), "");
        let place = &data["birthPlace"];
        let place = if place.is_string() {
            place
        } else {
            &place["name"]
        };
        author.add("birthplace", &string(place), "");
    }
    for title in select(root, "div.dataTitle") {
        let Some(item) = title.next_siblings().find_map(ElementRef::wrap) else {
            continue;
        };
        let field = match text(title).as_str() {
            "Genre" => "genre",
            "Influences" => "influence",
            "Website" => "website",
            _ => continue,
        };
        for link in select(item, "a") {
            let name = text(link);
            if !name
                .trim_matches(['.', '…', ' '])
                .eq_ignore_ascii_case("more")
            {
                author.add(field, &name, link.value().attr("href").unwrap_or_default());
            }
        }
    }
    author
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
                    "awardedAt": 573264000000}],
                "places": [{"name": "Port Elva"}]},
                "stats": {"averageRating": 4.1, "ratingsCount": 2001}},
            "Series:s1": {"title": "Orchards", "webUrl": "https://example.org/s/88-x"},
            "Contributor:c1": {"legacyId": 5, "name": "Mira Holloway",
                "webUrl": "https://example.org/author/show/5"},
            "Book:b1": {"legacyId": 77, "webUrl": "https://example.org/book/show/77",
                "titleComplete": "The Glass Orchard (Orchards, #1)",
                "details": {"numPages": 320, "isbn13": "9780000000001",
                    "language": {"name": "English"}},
                "primaryContributorEdge": {"node": {"__ref": "Contributor:c1"},
                    "role": "Author"},
                "bookGenres": [{"genre": {"name": "Fantasy"}}],
                "bookSeries": [{"userPosition": "1", "series": {"__ref": "Series:s1"}}]}
        }}}}"#;
        let html = format!(r#"<script id="__NEXT_DATA__">{state}</script>"#);
        let page = Goodreads.parse("https://www.goodreads.com/book/show/77", &html);
        let book = &page.entities[0];
        assert_eq!(book.id, "77");
        assert!(book.has("pages", "320", ""));
        assert!(book.has("first_published", "1987-03-03", ""));
        assert!(book.has("award", "Lantern Prize", "won 1988"));
        assert!(book.has("series", "Orchards", "88 #1"));
        assert!(book.has("author", "Mira Holloway", "5"));
        assert!(book.has("language", "en", ""));
        let kinds: Vec<Kind> = page.entities.iter().map(|entity| entity.kind).collect();
        assert_eq!(kinds, [Kind::Book, Kind::Author, Kind::Series]);
    }

    #[test]
    fn reads_author_page() {
        let html = r#"<h1>Mira Holloway</h1><script type="application/ld+json">
            {"@type": "Person", "birthDate": "1950-05-12",
             "birthPlace": {"name": "Port Elva"}}</script>
            <div class="dataTitle">Genre</div><div class="dataItem">
            <a href="/genres/fantasy">Fantasy</a> <a href="/x">...more</a></div>"#;
        let author = &Goodreads.parse("https://www.goodreads.com/author/show/5", html);
        let author = &author.entities[0];
        assert!(author.has("born", "1950-05-12", ""));
        assert!(author.has("birthplace", "Port Elva", ""));
        assert!(author.has("genre", "Fantasy", "/genres/fantasy"));
        assert_eq!(author.facts.len(), 4);
    }
}
