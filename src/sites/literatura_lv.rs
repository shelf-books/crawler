// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, first_text, select, text};
use scraper::Html;

pub struct LiteraturaLv;

const ROOT: &str = "https://www.literatura.lv/lv/";

impl Site for LiteraturaLv {
    fn name(&self) -> &'static str {
        "literatura-lv"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let ids = target.link_ids("literatura-lv");
        let people =
            ids.filter(|id| id.starts_with("personas/") || id.starts_with("person/"));
        people.map(|id| format!("{ROOT}{id}")).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        let id = url.strip_prefix(ROOT).unwrap_or(url);
        let mut person = Entity::new(Kind::Author, id, url);
        let name = first_text(root, "h1.person-article-title").unwrap_or_default();
        person.add(NAME, &name, "lv");
        for section in select(root, "section") {
            let heading = first_text(section, "h2").unwrap_or_default();
            let (date_field, place_field) = match heading.as_str() {
                "Dzimšanas laiks/vieta" => (BORN, BIRTHPLACE),
                "Miršanas laiks/vieta" => (DIED, DEATHPLACE),
                _ => continue,
            };
            let Some(paragraph) = select(section, "p").into_iter().next() else {
                continue;
            };
            person.add(
                date_field,
                &first_text(paragraph, "strong").unwrap_or_default(),
                "",
            );
            let lines: Vec<String> = paragraph.text().map(super::clean).collect();
            let place = lines.iter().filter(|line| !line.is_empty()).nth(1);
            person.add(place_field, place.map_or("", String::as_str), "lv");
        }
        for role in select(root, "li.article-tag a") {
            let role = text(role);
            let name = role
                .rsplit_once(" (")
                .map_or(role.as_str(), |(name, _)| name);
            person.add(OCCUPATION, name, "lv");
        }
        Page {
            entities: vec![person],
            links: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_life_and_roles() {
        let body = r#"<h1 class="person-article-title">Mira Holloway</h1>
            <li class="article-tag"><a href="/darbi#x">Tulkotājs (9)</a></li>
            <section><header><h2>Dzimšanas laiks/vieta</h2></header>
            <div><p><strong>12.05.1950</strong> <br>Tidewick <br>Dzimusi mājās.</p></div>
            </section><section><h2>Miršanas laiks/vieta</h2>
            <p><strong>03.03.2001</strong> <br>Lornport <br></p></section>"#;
        let page = LiteraturaLv.parse(&format!("{ROOT}personas/holloway"), body);
        let person = &page.entities[0];
        assert_eq!(person.id, "personas/holloway");
        assert!(person.has("name", "Mira Holloway", "lv"));
        assert!(person.has("born", "12.05.1950", ""));
        assert!(person.has("birthplace", "Tidewick", "lv"));
        assert!(person.has("deathplace", "Lornport", "lv"));
        assert!(person.has("occupation", "Tulkotājs", "lv"));
    }
}
