// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, last_segment};
use facts::{Edition, isbn13};
use serde_json::Value;

pub struct Fantlab;

const SITE: &str = "https://fantlab.ru";

const SERIES_TYPES: [&str; 2] = ["cycle", "epic"];

const LANGUAGES: [(&str, &str); 17] = [
    ("ae", "ar"),
    ("by", "be"),
    ("cn", "zh"),
    ("cz", "cs"),
    ("dk", "da"),
    ("ee", "et"),
    ("ge", "ka"),
    ("gr", "el"),
    ("il", "he"),
    ("ir", "fa"),
    ("jp", "ja"),
    ("kz", "kk"),
    ("md", "ro"),
    ("rs", "sr"),
    ("se", "sv"),
    ("ua", "uk"),
    ("vn", "vi"),
];

const GROUPS: [(u64, &str); 6] = [
    (1, GENRE),
    (2, TAG),
    (3, SETTING),
    (4, PERIOD),
    (5, AUDIENCE),
    (6, TAG),
];

impl Site for Fantlab {
    fn name(&self) -> &'static str {
        "fantlab"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let works = target.link_ids("fantlab-work").map(|id| ("work", id));
        let authors = target.link_ids("fantlab-author").map(|id| ("autor", id));
        let pages = works.chain(authors);
        let pages = pages
            .map(|(path, id)| format!("https://api.fantlab.ru/{path}/{id}/extended"));
        pages.collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let Ok(json) = serde_json::from_str::<Value>(body) else {
            return Page::default();
        };
        let id = last_segment(url.trim_end_matches("/extended"));
        if !url.contains("/work/") {
            return Page {
                entities: vec![author(&id, &json)],
                links: Vec::new(),
            };
        }
        let authors = items(&json, "authors").filter(|author| author["type"] == "autor");
        let links =
            authors.map(|author| format!("fantlab-author:{}", value_text(&author["id"])));
        Page {
            entities: work(&id, &json),
            links: links.collect(),
        }
    }
}

fn markup(text: &str) -> String {
    let mut plain = String::new();
    let mut inside = false;
    for character in text.chars() {
        match character {
            '[' => inside = true,
            ']' => inside = false,
            _ if !inside => plain.push(character),
            _ => {}
        }
    }
    plain
}

fn image(path: &Value) -> String {
    let path = value_text(path);
    if path.is_empty() {
        return path;
    }
    format!("{SITE}{path}")
}

fn language(code: &Value) -> String {
    let code = value_text(code);
    let known = LANGUAGES.iter().find(|(country, _)| *country == code);
    match known {
        Some((_, language)) => language.to_string(),
        None if code == "xx" => String::new(),
        None => code,
    }
}

fn work(id: &str, json: &Value) -> Vec<Entity> {
    let form = value_text(&json["work_type_name"]);
    let kind = match SERIES_TYPES.contains(&form.as_str()) {
        true => Kind::Series,
        false => Kind::Book,
    };
    let mut book = Entity::new(kind, id, &format!("{SITE}/work{id}"));
    let language = language(&json["lang_code"]);
    book.add(TITLE, &value_text(&json["work_name"]), "ru");
    book.add(
        ORIGINAL_TITLE,
        &value_text(&json["work_name_orig"]),
        &language,
    );
    book.add(ORIGINAL_LANGUAGE, &language, "");
    for alternative in items(json, "work_name_alts") {
        book.add(ALT_TITLE, &value_text(alternative), "");
    }
    book.add(FIRST_PUBLISHED, &value_text(&json["work_year"]), "");
    book.add(FORM, &form, "");
    book.add(RATING, &value_text(&json["rating"]["rating"]), "10");
    book.add(RATINGS_COUNT, &value_text(&json["rating"]["voters"]), "");
    book.add(REVIEWS_COUNT, &value_text(&json["val_responsecount"]), "");
    book.add(
        EDITIONS_COUNT,
        &value_text(&json["editions_info"]["all"]),
        "",
    );
    book.add(COVER, &image(&json["image"]), "");
    for author in items(json, "authors") {
        book.add(
            AUTHOR,
            &value_text(&author["name"]),
            &value_text(&author["id"]),
        );
    }
    for group in items(&json["classificatory"], "genre_group") {
        let number = group["genre_group_id"].as_u64().unwrap_or(1);
        let Some((_, field)) = GROUPS.iter().find(|(known, _)| *known == number) else {
            continue;
        };
        genres(group, field, &mut book);
    }
    awards(json, &mut book);
    translations(json, &mut book);
    editions(json, &mut book);
    let mut entities = vec![];
    for saga in items(json, "work_root_saga") {
        let saga_id = value_text(&saga["work_id"]);
        let mut series =
            Entity::new(Kind::Series, &saga_id, &format!("{SITE}/work{saga_id}"));
        series.add(TITLE, &value_text(&saga["work_name"]), "ru");
        book.add(SERIES, &value_text(&saga["work_name"]), &saga_id);
        entities.push(series);
    }
    entities.insert(0, book);
    entities
}

fn genres(parent: &Value, field: &str, book: &mut Entity) {
    for genre in items(parent, "genre") {
        if genre["percent"].as_f64().unwrap_or(0.0) >= 0.5 {
            book.add(
                field,
                &value_text(&genre["label"]),
                &value_text(&genre["votes"]),
            );
        }
        genres(genre, field, book);
    }
}

fn awards(json: &Value, book: &mut Entity) {
    for (key, won) in [("win", true), ("nom", false)] {
        for found in items(&json["awards"], key) {
            let english = value_text(&found["award_name"]);
            let name = match english.is_empty() {
                true => value_text(&found["award_rusname"]),
                false => english,
            };
            let year = value_text(&found["contest_year"]);
            let category = value_text(&found["nomination_name"]);
            book.add(AWARD, &name, &award(won, &year, &category));
        }
    }
}

fn translations(json: &Value, book: &mut Entity) {
    for group in items(json, "translations") {
        let code = language(&group["lang_code"]);
        for translation in items(group, "translations") {
            let year = value_text(&translation["year"]);
            for title in items(translation, "titles") {
                book.add(
                    TRANSLATION,
                    &value_text(&title["title"]),
                    &format!("{code} {year}"),
                );
            }
            for translator in items(translation, "translators") {
                book.add(
                    TRANSLATOR,
                    &value_text(&translator["name"]),
                    &value_text(&translator["id"]),
                );
            }
        }
    }
}

fn editions(json: &Value, book: &mut Entity) {
    let blocks = json["editions_blocks"]
        .as_object()
        .into_iter()
        .flat_map(|map| map.values());
    for edition in blocks.flat_map(|block| items(block, "list")) {
        let numbers = value_text(&edition["isbn"]);
        for number in numbers.split(',') {
            let (field, digits) = isbn(number);
            book.add(field, &digits, "");
        }
        let publisher = markup(&value_text(&edition["publisher"]));
        book.add(PUBLISHER, &publisher, "");
        let first = numbers.split(',').find_map(isbn13);
        let found = Edition {
            id: first.unwrap_or_else(|| value_text(&edition["edition_id"])),
            language: language(&edition["lang_code"]),
            published: value_text(&edition["year"]),
            publisher,
            format: String::new(),
            pages: value_text(&edition["pages"]),
            title: value_text(&edition["name"]),
        };
        book.add(EDITION, &found.id, &found.detail());
    }
}

fn author(id: &str, json: &Value) -> Entity {
    let mut author = Entity::new(Kind::Author, id, &format!("{SITE}/autor{id}"));
    author.add(NAME, &value_text(&json["name"]), "ru");
    author.add(ORIGINAL_NAME, &value_text(&json["name_orig"]), "");
    author.add(BORN, &value_text(&json["birthday"]), "");
    author.add(DIED, &value_text(&json["deathday"]), "");
    author.add(NATIONALITY, &value_text(&json["country_name"]), "ru");
    let gender = match json["sex"].as_str() {
        Some("m") => "male",
        Some("f") | Some("w") => "female",
        _ => "",
    };
    author.add(GENDER, gender, "");
    author.add(IMAGE, &image(&json["image"]), "");
    author.add(WORKS_COUNT, &value_text(&json["stat"]["workcount"]), "");
    author.add(
        EDITIONS_COUNT,
        &value_text(&json["stat"]["editioncount"]),
        "",
    );
    for pseudonym in items(json, "name_pseudonyms") {
        let name = pseudonym.get("name").unwrap_or(pseudonym);
        author.add(PSEUDONYM, &value_text(name), "");
    }
    for site in items(json, "sites") {
        author.add(WEBSITE, &value_text(&site["site"]), "");
    }
    author
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_work() {
        let body = r#"{"work_name": "Стеклянный сад", "lang_code": "en",
            "work_name_orig": "The Glass Orchard", "work_type_name": "novel",
            "work_year": 1987, "rating": {"rating": "8.1", "voters": 120},
            "val_responsecount": 9, "editions_info": {"all": 4},
            "image": "/images/editions/big/5",
            "authors": [{"id": 31, "name": "Мира Холлоуэй", "type": "autor"}],
            "classificatory": {"genre_group": [{"genre_group_id": 1, "genre": [
                {"label": "Фэнтези", "percent": 0.9, "votes": 40,
                 "genre": [{"label": "Редкое", "percent": 0.1}]}]},
                {"genre_group_id": 3, "genre": [{"label": "Город", "percent": 1,
                 "votes": 7}]}]},
            "awards": {"win": [{"award_name": "Lantern Prize", "contest_year": 1988,
                "nomination_name": "Novel"}]},
            "translations": [{"lang_code": "ru", "translations": [{"year": 1995,
                "titles": [{"title": "Стеклянный сад"}],
                "translators": [{"id": 61, "name": "Ола Бренн"}]}]}],
            "editions_blocks": {"10": {"list": [{"isbn": "5-237-00000-2",
                "publisher": "[pub=33]Северный дом[/pub]", "edition_id": 189,
                "lang_code": "ru", "year": 1996, "pages": 640, "name": "Сад"},
                {"isbn": "", "edition_id": 190, "year": 1999}]}},
            "work_root_saga": [{"work_id": 77, "work_name": "Сады"}]}"#;
        let page = Fantlab.parse("https://api.fantlab.ru/work/12/extended", body);
        let book = &page.entities[0];
        assert_eq!(book.id, "12");
        assert!(book.has("original_title", "The Glass Orchard", "en"));
        assert!(book.has("original_language", "en", ""));
        assert!(book.has("rating", "8.1", "10"));
        assert!(book.has("ratings_count", "120", ""));
        assert!(book.has("editions_count", "4", ""));
        assert!(book.has("genre", "Фэнтези", "40"));
        assert!(!book.has("genre", "Редкое", ""));
        assert!(book.has("setting", "Город", "7"));
        assert!(book.has("award", "Lantern Prize", "won 1988 Novel"));
        assert!(book.has("translation", "Стеклянный сад", "ru 1995"));
        assert!(book.has("translator", "Ола Бренн", "61"));
        assert!(book.has("isbn10", "5237000002", ""));
        assert!(book.has("publisher", "Северный дом", ""));
        assert!(book.has("edition", "9785237000009", "ru|1996|Северный дом||640|Сад"));
        assert!(book.has("edition", "190", "|1999"));
        assert!(book.has("series", "Сады", "77"));
        assert!(book.has("cover", "https://fantlab.ru/images/editions/big/5", ""));
        assert_eq!(page.entities[1].kind, Kind::Series);
        assert_eq!(page.links, ["fantlab-author:31"]);
    }

    #[test]
    fn files_cycles_as_series_and_country_codes_as_languages() {
        let body = r#"{"work_name": "Сады", "work_type_name": "cycle", "lang_code": "ee",
            "awards": {"win": [{"award_name": "Lantern Prize", "contest_year": 1990}]},
            "translations": [{"lang_code": "il", "translations": [{"year": 2001,
                "titles": [{"title": "Gardens"}]}]}]}"#;
        let page = Fantlab.parse("https://api.fantlab.ru/work/77/extended", body);
        let cycle = &page.entities[0];
        assert_eq!(cycle.kind, Kind::Series);
        assert!(cycle.has("original_language", "et", ""));
        assert!(cycle.has("translation", "Gardens", "he 2001"));
    }

    #[test]
    fn reads_author() {
        let body = r#"{"name": "Мира Холлоуэй", "name_orig": "Mira Holloway",
            "birthday": "1950-05-12", "deathday": null, "sex": "f",
            "country_name": "Нортмарк", "stat": {"workcount": "23"},
            "sites": [{"site": "https://example.org"}]}"#;
        let page = Fantlab.parse("https://api.fantlab.ru/autor/31/extended", body);
        let author = &page.entities[0];
        assert!(author.has("born", "1950-05-12", ""));
        assert!(author.has("gender", "female", ""));
        assert!(author.has("works_count", "23", ""));
        assert!(author.has("website", "https://example.org", ""));
        assert!(!author.facts.iter().any(|fact| fact.field == "died"));
    }
}
