// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, first_text, query_id, select, text};
use scraper::Html;

pub struct Noosfere;

const ROOT: &str = "https://www.noosfere.org/livres";

const MONTHS: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];

impl Site for Noosfere {
    fn name(&self) -> &'static str {
        "noosfere"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let (prefix, page) = match target.kind {
            Kind::Author => ("noosfere-author", "auteur.asp?NumAuteur"),
            _ => ("noosfere-book", "EditionsLivre.asp?numitem"),
        };
        let own = target
            .link_ids(prefix)
            .map(|id| format!("{ROOT}/{page}={id}"));
        let series = target.link_ids("noosfere-series");
        let series = series.map(|id| format!("{ROOT}/serie.asp?numserie={id}"));
        own.chain(series).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        let id = query_id(url);
        let id = id.rsplit('=').next().unwrap_or_default();
        let lower = url.to_lowercase();
        let kind = match () {
            _ if lower.contains("auteur.asp") => Kind::Author,
            _ if lower.contains("serie.asp") => Kind::Series,
            _ => Kind::Book,
        };
        let mut entity = Entity::new(kind, id, url);
        let heading = first_text(root, "span.TitreNiourf").unwrap_or_default();
        match kind {
            Kind::Author => author(&mut entity, root, &heading),
            _ => entity.add(TITLE, &heading, "fr"),
        }
        if kind == Kind::Book {
            book(&mut entity, root);
        }
        if kind != Kind::Author {
            for author in select(root, "span.AuteurNiourf a[href*='auteur.asp']") {
                entity.add(AUTHOR, &text(author), "");
            }
        }
        Page {
            entities: vec![entity],
            links: Vec::new(),
        }
    }
}

fn author(entity: &mut Entity, root: scraper::ElementRef, heading: &str) {
    entity.add(NAME, heading, "");
    let details = first_text(root, "div.ficheNiourf").unwrap_or_default();
    for (field, marker) in [(BORN, "Naissance :"), (DIED, "Décès :")] {
        let Some((_, rest)) = details.split_once(marker) else {
            continue;
        };
        let sentence = rest.split(['.', '\n']).next().unwrap_or_default();
        let (place, day) = sentence.rsplit_once(", ").unwrap_or(("", sentence));
        entity.add(field, &french_date(day), "");
        let place_field = if field == BORN {
            BIRTHPLACE
        } else {
            DEATHPLACE
        };
        entity.add(place_field, place, "");
    }
    for country in select(root, "a[href*='auteurpays.asp']") {
        entity.add(COUNTRY, &text(country), "");
    }
}

fn book(entity: &mut Entity, root: scraper::ElementRef) {
    let original = first_text(root, "span.ficheNiourf i").unwrap_or_default();
    if let Some((title, year)) = original.rsplit_once(", ") {
        entity.add(ORIGINAL_TITLE, title, "");
        entity.add(FIRST_PUBLISHED, year, "");
    }
    for series in select(root, "a[href^='serie.asp']") {
        let href = series.value().attr("href").unwrap_or_default();
        entity.add(
            SERIES,
            &text(series),
            href.rsplit('=').next().unwrap_or_default(),
        );
    }
    for tag in select(root, "a.undertag") {
        entity.add(TAG, &text(tag), "");
    }
}

fn french_date(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let [day, month, year] = words.as_slice() else {
        return text.trim().into();
    };
    let Some(month) = MONTHS.iter().position(|name| name == month) else {
        return text.trim().into();
    };
    let day = day.trim_end_matches("er");
    format!("{year}-{:02}-{:0>2}", month + 1, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_author_life() {
        let body = "<span class='TitreNiourf'>Mira HOLLOWAY</span>\
            <a href='./auteurpays.asp?numpays=1'>Canada</a>\
            <div class='ficheNiourf'>Naissance : Tidewick, Canada, 1er mai 1950.<br>\
            Décès : Lornport, 3 mars 2001.</div>";
        let page = Noosfere.parse(&format!("{ROOT}/auteur.asp?NumAuteur=42"), body);
        let author = &page.entities[0];
        assert_eq!((author.kind, author.id.as_str()), (Kind::Author, "42"));
        assert!(author.has("born", "1950-05-01", ""));
        assert!(author.has("birthplace", "Tidewick, Canada", ""));
        assert!(author.has("died", "2001-03-03", ""));
        assert!(author.has("country", "Canada", ""));
    }

    #[test]
    fn reads_book_titles_and_series() {
        let body = "<span class='TitreNiourf'>Le Verger de verre</span>\
            <span class='ficheNiourf'><i>The Glass Orchard, 1987</i></span>\
            <a href='serie.asp?numserie=9'>Les Vergers</a>\
            <span class='AuteurNiourf'>\
            <a href='auteur.asp?numauteur=42'>Mira HOLLOWAY</a>\
            </span><a class='undertag'>Fantasy</a>";
        let page = Noosfere.parse(&format!("{ROOT}/EditionsLivre.asp?numitem=7"), body);
        let book = &page.entities[0];
        assert!(book.has("title", "Le Verger de verre", "fr"));
        assert!(book.has("original_title", "The Glass Orchard", ""));
        assert!(book.has("first_published", "1987", ""));
        assert!(book.has("series", "Les Vergers", "9"));
        assert!(book.has("author", "Mira HOLLOWAY", ""));
    }
}
