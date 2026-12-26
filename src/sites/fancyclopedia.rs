// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, first_text, select, text};
use scraper::Html;

pub struct Fancyclopedia;

const ROOT: &str = "https://fancyclopedia.org";

impl Site for Fancyclopedia {
    fn name(&self) -> &'static str {
        "fancyclopedia"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let ids = target.link_ids("fancyclopedia");
        ids.map(|id| format!("{ROOT}/index.php?title={id}"))
            .collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        let id = url.split_once("title=").map_or("", |(_, id)| id);
        let hidden = select(root, "#mw-hidden-catlinks a").into_iter().map(text);
        let person = hidden.into_iter().any(|category| category == "Person");
        let kind = if person { Kind::Author } else { Kind::Book };
        let mut entity = Entity::new(kind, id, url);
        let heading = first_text(root, "h1").unwrap_or_default();
        entity.add(if person { NAME } else { TITLE }, &heading, "en");
        let lead = first_text(root, ".mw-parser-output > p").unwrap_or_default();
        let life = lead.strip_prefix('(').and_then(|rest| rest.split_once(')'));
        if let Some((life, _)) = life.filter(|_| person) {
            let (born, died) = life.split_once(['–', '-']).unwrap_or((life, ""));
            entity.add(BORN, &date(born.trim_start_matches("ca.")), "");
            entity.add(DIED, &date(died), "");
        }
        for image in select(root, ".mw-parser-output figure img")
            .into_iter()
            .take(1)
        {
            let source = image.value().attr("src").unwrap_or_default();
            entity.add(IMAGE, &format!("{ROOT}{source}"), "");
        }
        for category in select(root, "#mw-normal-catlinks li a") {
            entity.add(TAG, &text(category), "");
        }
        Page {
            entities: vec![entity],
            links: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_people() {
        let body = "<h1>Mira Holloway</h1><div class='mw-parser-output'>\
            <p>(ca. 1950 – April 6, 2001)</p>\
            <figure><img src='/images/a/m.jpg'></figure></div>\
            <div id='mw-normal-catlinks'><ul><li><a>Pro</a></li></ul></div>\
            <div id='mw-hidden-catlinks'><ul><li><a>Person</a></li></ul></div>";
        let page =
            Fancyclopedia.parse(&format!("{ROOT}/index.php?title=Mira_Holloway"), body);
        let person = &page.entities[0];
        assert_eq!(
            (person.kind, person.id.as_str()),
            (Kind::Author, "Mira_Holloway")
        );
        assert!(person.has("born", "1950", ""));
        assert!(person.has("died", "2001-04-06", ""));
        assert!(person.has("image", "https://fancyclopedia.org/images/a/m.jpg", ""));
        assert!(person.has("tag", "Pro", ""));
    }
}
