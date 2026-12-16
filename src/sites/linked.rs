use super::fields::*;
use super::{Entity, Kind, Page, last_segment, select};
use scraper::{ElementRef, Html};
use serde_json::Value;

pub fn objects(document: &Html) -> Vec<Value> {
    let root = document.root_element();
    let scripts = select(root, "script[type='application/ld+json']");
    let parsed = scripts.into_iter().filter_map(|script| {
        serde_json::from_str::<Value>(&script.text().collect::<String>()).ok()
    });
    parsed
        .flat_map(|value| match &value["@graph"] {
            Value::Array(items) => items.clone(),
            _ => list(&value),
        })
        .collect()
}

const WORKS: [&str; 4] = ["Book", "BookSeries", "CreativeWork", "CreativeWorkSeries"];

pub fn entity(kind: Kind, url: &str, document: &Html, language: &str) -> Entity {
    let found = objects(document);
    let mut entity = Entity::new(kind, &last_segment(url), url);
    if kind == Kind::Author {
        if let Some(person) = of_type(&found, &["Person"]) {
            add_person(&mut entity, person, language);
        }
        return entity;
    }
    if let Some(work) = of_type(&found, &WORKS) {
        add_book(&mut entity, work, language);
    }
    add_open_graph(&mut entity, document.root_element());
    entity
}

pub fn page(kind: Kind, url: &str, body: &str, language: &str) -> Page {
    let document = Html::parse_document(body);
    Page {
        entities: vec![entity(kind, url, &document, language)],
        links: Vec::new(),
    }
}

pub fn of_type<'a>(objects: &'a [Value], types: &[&str]) -> Option<&'a Value> {
    objects.iter().find(|object| {
        list(&object["@type"])
            .iter()
            .any(|kind| types.contains(&kind.as_str().unwrap_or_default()))
    })
}

pub fn list(value: &Value) -> Vec<Value> {
    match value {
        Value::Array(items) => items.clone(),
        Value::Null => Vec::new(),
        single => vec![single.clone()],
    }
}

pub fn string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Object(_) => string(&value["name"]),
        _ => String::new(),
    }
}

pub fn names(value: &Value) -> Vec<String> {
    list(value).iter().map(string).collect()
}

pub fn date(value: &Value) -> String {
    let text = string(value);
    let (day, time) = text.split_once('T').unwrap_or((&text, ""));
    match time.is_empty() || time.starts_with("00:00") {
        true => day.into(),
        false => String::new(),
    }
}

pub fn add_book(entity: &mut Entity, object: &Value, language: &str) {
    entity.add(TITLE, &string(&object["name"]), language);
    for author in names(&object["author"]) {
        entity.add(AUTHOR, &author, "");
    }
    entity.add(PUBLISHED, &date(&object["datePublished"]), "");
    entity.add(PAGES, &number(&string(&object["numberOfPages"])), "");
    add_isbn(entity, &string(&object["isbn"]));
    entity.add(PUBLISHER, &string(&object["publisher"]), "");
    entity.add(FORMAT, &string(&object["bookFormat"]), "");
    entity.add(LANGUAGE, &string(&object["inLanguage"]), "");
    for (field, key) in [(GENRE, "genre"), (AWARD, "award"), (SERIES, "isPartOf")] {
        for value in names(&object[key]) {
            entity.add(field, &value, "");
        }
    }
    add_rating(entity, &object["aggregateRating"]);
}

pub fn add_isbn(entity: &mut Entity, text: &str) {
    let (field, digits) = isbn(text);
    entity.add(field, &digits, "");
}

pub fn add_rating(entity: &mut Entity, rating: &Value) {
    entity.add(RATING, &string(&rating["ratingValue"]), "");
    let count = match &rating["ratingCount"] {
        Value::Null => &rating["reviewCount"],
        count => count,
    };
    entity.add(RATINGS_COUNT, &string(count), "");
}

pub fn add_person(entity: &mut Entity, object: &Value, language: &str) {
    entity.add(NAME, &string(&object["name"]), language);
    for name in names(&object["alternateName"]) {
        entity.add(ALT_NAME, &name, "");
    }
    entity.add(BORN, &date(&object["birthDate"]), "");
    entity.add(DIED, &date(&object["deathDate"]), "");
    entity.add(BIRTHPLACE, &string(&object["birthPlace"]), "");
    entity.add(DEATHPLACE, &string(&object["deathPlace"]), "");
    for country in names(&object["nationality"]) {
        entity.add(NATIONALITY, &country, "");
    }
}

pub fn meta(root: ElementRef, property: &str) -> Vec<String> {
    let css = format!("meta[property='{property}'], meta[name='{property}']");
    let found = select(root, &css).into_iter();
    found
        .filter_map(|meta| meta.value().attr("content").map(super::clean))
        .collect()
}

pub fn add_open_graph(entity: &mut Entity, root: ElementRef) {
    for isbn in meta(root, "books:isbn")
        .into_iter()
        .chain(meta(root, "book:isbn"))
    {
        add_isbn(entity, &isbn);
    }
    for date in meta(root, "book:release_date") {
        entity.add(PUBLISHED, &date, "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_books_and_people_from_graphs() {
        let body = r#"<script type="application/ld+json">{"@graph": [
            {"@type": "Book", "name": "The Glass Orchard",
             "author": [{"@type": "Person", "name": "Mira Holloway"}],
             "numberOfPages": 412, "datePublished": "1987-03-03",
             "aggregateRating": {"ratingValue": 4.1, "reviewCount": 9}},
            {"@type": ["Person"], "name": "Mira Holloway",
             "birthDate": "1950-05-12T00:00:00Z", "deathDate": "2001-01-01T23:00:00Z"}]}
            </script><meta property="books:isbn" content="9780000000017">"#;
        let document = Html::parse_document(body);
        let found = objects(&document);
        let mut book = Entity::new(Kind::Book, "1", "https://example.org/1");
        add_book(&mut book, of_type(&found, &["Book"]).unwrap(), "en");
        add_open_graph(&mut book, document.root_element());
        assert!(book.has("title", "The Glass Orchard", "en"));
        assert!(book.has("author", "Mira Holloway", ""));
        assert!(book.has("pages", "412", ""));
        assert!(book.has("ratings_count", "9", ""));
        assert!(book.has(ISBN13, "9780000000017", ""));
        let mut person = Entity::new(Kind::Author, "2", "https://example.org/2");
        add_person(&mut person, of_type(&found, &["Person"]).unwrap(), "");
        assert!(person.has("born", "1950-05-12", ""));
        assert!(!person.facts.iter().any(|fact| fact.field == "died"));
    }
}
