// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

mod archive;
mod awards;
mod babelio;
mod bedetheque;
mod bookbrainz;
mod databazeknih;
mod douban;
mod fancyclopedia;
mod fantlab;
pub mod fields;
mod goodreads;
mod goodreads_editions;
mod goodreads_series;
mod hardcover;
mod isfdb;
mod isfdb_series;
mod linked;
mod literatura_lv;
mod livelib;
mod lubimyczytac;
mod moly;
mod noosfere;
mod runeberg;
mod senscritique;
mod sfadb;
mod sfe;
mod shops;
mod storygraph;
mod wikidata;

use scraper::{ElementRef, Selector};
use serde::{Deserialize, Serialize};

pub use facts::Kind;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub kind: Kind,
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub names: Vec<String>,
    pub author: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub born: u32,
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
    let shops = facts::shops::SHOPS.iter();
    let shops = shops.map(|shop| Box::new(shops::Shop(shop)) as Box<dyn Site>);
    let sites: Vec<Box<dyn Site>> = vec![
        Box::new(wikidata::Wikidata),
        Box::new(goodreads::Goodreads),
        Box::new(isfdb::Isfdb),
        Box::new(fantlab::Fantlab),
        Box::new(goodreads_series::GoodreadsSeries),
        Box::new(goodreads_editions::GoodreadsEditions),
        Box::new(isfdb_series::IsfdbSeries),
        Box::new(sfadb::Sfadb),
        Box::new(sfe::Sfe),
        Box::new(awards::Awards),
        Box::new(bookbrainz::Bookbrainz),
        Box::new(archive::Archive),
        Box::new(runeberg::Runeberg),
        Box::new(babelio::Babelio),
        Box::new(senscritique::Senscritique),
        Box::new(noosfere::Noosfere),
        Box::new(storygraph::Storygraph),
        Box::new(livelib::Livelib),
        Box::new(databazeknih::Databazeknih),
        Box::new(literatura_lv::LiteraturaLv),
        Box::new(douban::Douban),
        Box::new(bedetheque::Bedetheque),
        Box::new(moly::Moly),
        Box::new(fancyclopedia::Fancyclopedia),
        Box::new(hardcover::Hardcover),
        Box::new(lubimyczytac::Lubimyczytac),
    ];
    sites.into_iter().chain(shops).collect()
}

pub const IDS: [(&str, &str); 29] = [
    ("P166", "award"),
    ("P1411", "nomination"),
    ("P8504", "sfadb"),
    ("P5357", "sfe"),
    ("P7823", "bookbrainz-work"),
    ("P2607", "bookbrainz-author"),
    ("P12048", "bookbrainz-series"),
    ("P724", "archive"),
    ("P3154", "runeberg-author"),
    ("P3631", "babelio-book"),
    ("P3630", "babelio-author"),
    ("P10100", "senscritique-work"),
    ("P14412", "senscritique-person"),
    ("P5571", "noosfere-book"),
    ("P5570", "noosfere-author"),
    ("P5792", "noosfere-series"),
    ("P14959", "storygraph-book"),
    ("P12430", "storygraph-author"),
    ("P7836", "livelib-author"),
    ("P10386", "databazeknih-work"),
    ("P10387", "databazeknih-author"),
    ("P11695", "literatura-lv"),
    ("P10319", "douban-work"),
    ("P5491", "bedetheque-author"),
    ("P8619", "bedetheque-series"),
    ("P7207", "moly-book"),
    ("P11739", "moly-author"),
    ("P9307", "fancyclopedia"),
    ("P14395", "lubimyczytac-book"),
];

pub const LANGUAGES: [(&str, &str); 22] = [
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

pub fn definitions(element: ElementRef, css: &str) -> Vec<(String, String)> {
    let terms = select(element, &format!("{css} dt"));
    let pairs = terms.into_iter().filter_map(|term| {
        let value = term.next_siblings().find_map(ElementRef::wrap)?;
        Some((
            text(term).trim_end_matches(':').trim().to_string(),
            text(value),
        ))
    });
    pairs.collect()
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
            names: Vec::new(),
            author: "Mira Holloway".into(),
            authors: Vec::new(),
            born: 0,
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
