// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, definitions, first_text, select, text};
use scraper::{ElementRef, Html};

pub struct Bedetheque;

const ROOT: &str = "https://www.bedetheque.com";

impl Site for Bedetheque {
    fn name(&self) -> &'static str {
        "bedetheque"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let authors = target.link_ids("bedetheque-author");
        let authors = authors.map(|id| format!("{ROOT}/auteur-{id}-BD-.html"));
        let series = target.link_ids("bedetheque-series");
        let series = series.map(|id| format!("{ROOT}/serie-{id}-BD-.html"));
        authors.chain(series).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        let kind = match url.contains("/auteur-") {
            true => Kind::Author,
            false => Kind::Series,
        };
        let mut entity = Entity::new(kind, &id(url), url);
        let links = match kind {
            Kind::Author => author(&mut entity, root),
            _ => series(&mut entity, root),
        };
        Page {
            entities: vec![entity],
            links,
        }
    }
}

fn id(url: &str) -> String {
    let name = url.rsplit('/').next().unwrap_or_default();
    name.split('-').nth(1).unwrap_or_default().into()
}

fn author(entity: &mut Entity, root: ElementRef) -> Vec<String> {
    entity.add(NAME, &first_text(root, "h1").unwrap_or_default(), "");
    let facts = definitions(root, ".bdt-auh-facts");
    let value = |term: &str| {
        let found = facts.iter().find(|(known, _)| known == term);
        found.map_or("", |(_, value)| value.as_str())
    };
    let legal = format!("{} {}", value("Prénom"), value("Nom"));
    entity.add(LEGAL_NAME, &legal, "");
    for (field, term) in [(BORN, "Naissance"), (DIED, "Décès")] {
        let (day, country) = value(term).split_once('·').unwrap_or((value(term), ""));
        entity.add(field, &day_first(day.trim_start_matches("le ")), "");
        entity.add(COUNTRY, country, "");
    }
    entity.add(WEBSITE, value("Site"), "");
    for role in select(root, ".bdt-auh-roles .bdt-tag") {
        entity.add(OCCUPATION, &text(role), "");
    }
    for photo in select(root, "a.colorbox[href*='/Photos/']") {
        entity.add(IMAGE, photo.value().attr("href").unwrap_or_default(), "");
    }
    let mut links = Vec::new();
    for link in select(root, "a[href*='/serie-']") {
        let series = id(link.value().attr("href").unwrap_or_default());
        entity.add(SERIES, &text(link), &series);
        links.push(format!("bedetheque-series:{series}"));
    }
    links.sort();
    links.dedup();
    links
}

fn series(entity: &mut Entity, root: ElementRef) -> Vec<String> {
    entity.add(TITLE, &first_text(root, "h1 a").unwrap_or_default(), "fr");
    for genre in select(root, "a.bdt-sh-genre") {
        entity.add(GENRE, &text(genre), "");
    }
    for tag in select(root, ".bdt-sh-meta a.bdt-tag:not(.bdt-tag--ajout)") {
        entity.add(TAG, &text(tag), "");
    }
    let years = first_text(root, ".bdt-ah-by").unwrap_or_default();
    entity.add(FIRST_PUBLISHED, &super::year_in(&years), "");
    for item in select(root, ".bdt-ah-pastilles li") {
        let title = item.value().attr("title").unwrap_or_default();
        match title {
            "Nombre de tomes de la série" => {
                entity.add(WORKS_COUNT, &number(&text(item)), "")
            }
            "Origine de la série" => entity.add(FORM, &text(item), ""),
            _ => {}
        }
    }
    let mut links = Vec::new();
    for (field, role) in [(AUTHOR, "author"), (ILLUSTRATOR, "illustrator")] {
        for name in select(root, &format!("a[href*='/auteur-'] [itemprop={role}]")) {
            let Some(person) = name.parent().and_then(ElementRef::wrap) else {
                continue;
            };
            let person_id = id(person.value().attr("href").unwrap_or_default());
            entity.add(field, &text(name), &person_id);
            links.push(format!("bedetheque-author:{person_id}"));
        }
    }
    for album in select(root, ".bdt-sh-visuel a.bdt-img[title][href*='/BD-']") {
        let href = album.value().attr("href").unwrap_or_default();
        let album_id = href.trim_end_matches(".html").rsplit('-').next();
        let title = album.value().attr("title").unwrap_or_default();
        entity.add(PART, title, album_id.unwrap_or_default());
    }
    links.sort();
    links.dedup();
    links
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_author_sheet() {
        let body = "<h1>Holo</h1><div class='bdt-auh-roles'>\
            <span class='bdt-tag'>Dessinateur</span></div><div class='bdt-auh-facts'>\
            <dl class='bdt-sheet'><dt>Nom</dt><dd>Holloway</dd>\
            <dt>Prénom</dt><dd>Mira</dd>\
            </dl><dl class='bdt-sheet'><dt>Naissance</dt>\
            <dd>le 07/03/1959 · <span>CANADA</span></dd></dl></div>\
            <a href='https://www.bedetheque.com/serie-77-BD-Vergers.html'>\
            Les Vergers</a>";
        let page = Bedetheque.parse(&format!("{ROOT}/auteur-42-BD-.html"), body);
        let author = &page.entities[0];
        assert_eq!((author.kind, author.id.as_str()), (Kind::Author, "42"));
        assert!(author.has("legal_name", "Mira Holloway", ""));
        assert!(author.has("born", "1959-03-07", ""));
        assert!(author.has("country", "CANADA", ""));
        assert!(author.has("occupation", "Dessinateur", ""));
        assert!(author.has("series", "Les Vergers", "77"));
        assert_eq!(page.links, ["bedetheque-series:77"]);
    }

    #[test]
    fn reads_series_header_and_people() {
        let body = "<h1><span>Série :</span><a href='#'>Les Vergers</a></h1>\
            <div class='bdt-ah-by'><a class='bdt-sh-genre'>Aventure</a> · 1981-1999</div>\
            <ul class='bdt-ah-pastilles'>\
            <li title='Nombre de tomes de la série'>12 tomes</li>\
            </ul><div class='bdt-sh-visuel'><a class='bdt-img' title='Vergers -1- Verre' \
            href='https://www.bedetheque.com/BD-Vergers-Tome-1-Verre-509.html'></a></div>\
            <a href='https://www.bedetheque.com/auteur-42-BD-Holo.html'>\
            <span itemprop='author'>Holo</span></a>";
        let page = Bedetheque.parse(&format!("{ROOT}/serie-77-BD-.html"), body);
        let series = &page.entities[0];
        assert!(series.has("title", "Les Vergers", "fr"));
        assert!(series.has("genre", "Aventure", ""));
        assert!(series.has("first_published", "1981", ""));
        assert!(series.has("works_count", "12", ""));
        assert!(series.has("part", "Vergers -1- Verre", "509"));
        assert!(series.has("author", "Holo", "42"));
        assert_eq!(page.links, ["bedetheque-author:42"]);
    }
}
