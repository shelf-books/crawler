mod fantlab;
pub mod fields;
mod goodreads;
mod isfdb;
mod wikidata;

use scraper::{ElementRef, Selector};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Book,
    Author,
    Series,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Book, Kind::Author, Kind::Series];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Book => "book",
            Kind::Author => "author",
            Kind::Series => "series",
        }
    }

    pub fn parse(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub kind: Kind,
    pub id: u32,
    pub name: String,
    pub author: String,
    pub language: String,
    pub links: Vec<String>,
}

impl Target {
    pub fn link_ids<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = &'a str> {
        self.links
            .iter()
            .filter_map(move |link| link.strip_prefix(prefix)?.strip_prefix(':'))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub field: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    pub kind: Kind,
    pub id: String,
    pub url: String,
    pub facts: Vec<Fact>,
}

impl Entity {
    pub fn new(kind: Kind, id: &str, url: &str) -> Entity {
        Entity {
            kind,
            id: id.into(),
            url: url.into(),
            facts: Vec::new(),
        }
    }

    pub fn add(&mut self, field: &str, value: &str, detail: &str) {
        let fact = Fact {
            field: field.into(),
            value: clean(value),
            detail: clean(detail),
        };
        let empty = fact.field.is_empty() || fact.value.is_empty();
        if !empty && !self.facts.contains(&fact) {
            self.facts.push(fact);
        }
    }

    #[cfg(test)]
    pub fn has(&self, field: &str, value: &str, detail: &str) -> bool {
        self.facts.iter().any(|fact| {
            fact.field == field && fact.value == value && fact.detail == detail
        })
    }
}

#[derive(Debug, Default)]
pub struct Page {
    pub entities: Vec<Entity>,
    pub links: Vec<String>,
}

pub trait Site: Send + Sync {
    fn name(&self) -> &'static str;
    fn urls(&self, target: &Target) -> Vec<String>;
    fn parse(&self, url: &str, body: &str) -> Page;
}

pub fn all() -> Vec<Box<dyn Site>> {
    vec![
        Box::new(wikidata::Wikidata),
        Box::new(goodreads::Goodreads),
        Box::new(isfdb::Isfdb),
        Box::new(fantlab::Fantlab),
    ]
}

const LANGUAGES: [(&str, &str); 22] = [
    ("English", "en"),
    ("German", "de"),
    ("French", "fr"),
    ("Spanish", "es"),
    ("Italian", "it"),
    ("Portuguese", "pt"),
    ("Russian", "ru"),
    ("Japanese", "ja"),
    ("Chinese", "zh"),
    ("Dutch", "nl"),
    ("Swedish", "sv"),
    ("Polish", "pl"),
    ("Czech", "cs"),
    ("Hungarian", "hu"),
    ("Finnish", "fi"),
    ("Danish", "da"),
    ("Norwegian", "no"),
    ("Korean", "ko"),
    ("Turkish", "tr"),
    ("Greek", "el"),
    ("Hebrew", "he"),
    ("Ukrainian", "uk"),
];

pub fn language_code(name: &str) -> &'static str {
    let found = LANGUAGES
        .iter()
        .find(|(english, _)| *english == name.trim());
    found.map_or("", |(_, code)| code)
}

pub fn is_language(code: &str) -> bool {
    LANGUAGES.iter().any(|(_, known)| *known == code)
}

pub fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn text(element: ElementRef) -> String {
    clean(&element.text().collect::<String>())
}

pub fn select<'a>(element: ElementRef<'a>, css: &str) -> Vec<ElementRef<'a>> {
    let selector = Selector::parse(css).expect("valid selector");
    element.select(&selector).collect()
}

pub fn first_text(element: ElementRef, css: &str) -> Option<String> {
    select(element, css).first().map(|found| text(*found))
}

pub fn year_in(text: &str) -> String {
    let mut parts = text.split(|character: char| !character.is_ascii_digit());
    parts
        .find(|part| part.len() == 4)
        .unwrap_or_default()
        .into()
}

pub fn query_id(url: &str) -> String {
    url.rsplit_once('?').map_or("", |(_, id)| id).into()
}

pub fn last_segment(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let segment = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    let digits = segment
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>();
    if digits.is_empty() {
        segment.into()
    } else {
        digits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_link_ids_and_url_parts() {
        let target = Target {
            kind: Kind::Book,
            id: 1,
            name: "The Glass Orchard".into(),
            author: "Mira Holloway".into(),
            language: "en".into(),
            links: vec!["wikidata:Q900001".into(), "isfdb-title:4242".into()],
        };
        assert_eq!(target.link_ids("wikidata").collect::<Vec<_>>(), ["Q900001"]);
        assert_eq!(target.link_ids("isfdb").count(), 0);
        assert_eq!(
            last_segment("https://example.org/book/show/77.The_Glass"),
            "77"
        );
        assert_eq!(query_id("https://example.org/title.cgi?4242"), "4242");
        assert_eq!(year_in("born 12 May 1950"), "1950");
    }

    #[test]
    fn skips_empty_and_repeated_facts() {
        let mut entity = Entity::new(Kind::Author, "9", "https://example.org/9");
        entity.add("born", "  1950 ", "");
        entity.add("born", "1950", "");
        entity.add("died", "", "");
        assert_eq!(entity.facts.len(), 1);
    }
}
