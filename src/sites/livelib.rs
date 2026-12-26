// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, first_text, last_segment, select, text};
use scraper::Html;

pub struct Livelib;

impl Site for Livelib {
    fn name(&self) -> &'static str {
        "livelib"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let ids = target.link_ids("livelib-author");
        ids.map(|id| format!("https://www.livelib.ru/author/{id}"))
            .collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        let mut author = Entity::new(Kind::Author, &last_segment(url), url);
        let title = first_text(root, "h1.author-bio__title").unwrap_or_default();
        author.add(NAME, title.split(" — ").next().unwrap_or_default(), "ru");
        for item in select(root, "li.author-bio__item") {
            let label = first_text(item, ".author-bio__prop").unwrap_or_default();
            let values = select(item, ".author-bio__value").into_iter().map(text);
            let values: Vec<String> = values.collect();
            let field = match label.trim_end_matches(':') {
                "Родился" | "Родилась" => BORN,
                "Умер" | "Умерла" => DIED,
                "Жанры" => GENRE,
                "Страна" => COUNTRY,
                "Язык" | "Языки" => LANGUAGE,
                "Псевдонимы" => PSEUDONYM,
                _ => continue,
            };
            for value in values {
                let (date, place) = value.split_once(" г. ,").unwrap_or((&value, ""));
                author.add(field, date.trim_end_matches(" г."), "ru");
                let place_field = if field == BORN {
                    BIRTHPLACE
                } else {
                    DEATHPLACE
                };
                if !place.is_empty() {
                    author.add(place_field, place, "ru");
                }
            }
        }
        Page {
            entities: vec![author],
            links: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_biography_list() {
        let body = r#"<h1 class="author-bio__title">Мира Холлоуэй — о писателе</h1>
            <ul><li class="author-bio__item">
            <span class="author-bio__prop">Родилась:</span>
            <span class="author-bio__value"> 12 мая 1950 г. , Тайдвик, Канада </span></li>
            <li class="author-bio__item"><span class="author-bio__prop">Жанры:</span>
            <a class="author-bio__value">Фэнтези</a>,
            <a class="author-bio__value">Сказки</a>
            </li></ul>"#;
        let page = Livelib.parse("https://www.livelib.ru/author/42-mira", body);
        let author = &page.entities[0];
        assert_eq!(author.id, "42");
        assert!(author.has("name", "Мира Холлоуэй", "ru"));
        assert!(author.has("born", "12 мая 1950", "ru"));
        assert!(author.has("birthplace", "Тайдвик, Канада", "ru"));
        assert!(author.has("genre", "Сказки", "ru"));
    }
}
