use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, last_segment};
use serde_json::Value;

pub struct Fantlab;

const SITE: &str = "https://fantlab.ru";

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
            authors.map(|author| format!("fantlab-author:{}", string(&author["id"])));
        Page {
            entities: work(&id, &json),
            links: links.collect(),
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
    let path = string(path);
    if path.is_empty() {
        return path;
    }
    format!("{SITE}{path}")
}

fn work(id: &str, json: &Value) -> Vec<Entity> {
    let mut book = Entity::new(Kind::Book, id, &format!("{SITE}/work{id}"));
    let language = string(&json["lang_code"]);
    book.add(TITLE, &string(&json["work_name"]), "ru");
    book.add(ORIGINAL_TITLE, &string(&json["work_name_orig"]), &language);
    book.add(ORIGINAL_LANGUAGE, &language, "");
    for alternative in items(json, "work_name_alts") {
        book.add(ALT_TITLE, &string(alternative), "");
    }
    book.add(FIRST_PUBLISHED, &string(&json["work_year"]), "");
    book.add(FORM, &string(&json["work_type_name"]), "");
    book.add(RATING, &string(&json["rating"]["rating"]), "10");
    book.add(RATINGS_COUNT, &string(&json["rating"]["voters"]), "");
    book.add(REVIEWS_COUNT, &string(&json["val_responsecount"]), "");
    book.add(EDITIONS_COUNT, &string(&json["editions_info"]["all"]), "");
    book.add(COVER, &image(&json["image"]), "");
    for author in items(json, "authors") {
        book.add(AUTHOR, &string(&author["name"]), &string(&author["id"]));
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
        let saga_id = string(&saga["work_id"]);
        let mut series =
            Entity::new(Kind::Series, &saga_id, &format!("{SITE}/work{saga_id}"));
        series.add(TITLE, &string(&saga["work_name"]), "ru");
        book.add(SERIES, &string(&saga["work_name"]), &saga_id);
        entities.push(series);
    }
    entities.insert(0, book);
    entities
}

fn genres(parent: &Value, field: &str, book: &mut Entity) {
    for genre in items(parent, "genre") {
        if genre["percent"].as_f64().unwrap_or(0.0) >= 0.5 {
            book.add(field, &string(&genre["label"]), &string(&genre["votes"]));
        }
        genres(genre, field, book);
    }
}

fn awards(json: &Value, book: &mut Entity) {
    for (key, won) in [("win", true), ("nom", false)] {
        for found in items(&json["awards"], key) {
            let english = string(&found["award_name"]);
            let name = match english.is_empty() {
                true => string(&found["award_rusname"]),
                false => english,
            };
            let year = string(&found["contest_year"]);
            let category = string(&found["nomination_name"]);
            book.add(AWARD, &name, &award(won, &year, &category));
        }
    }
}

fn translations(json: &Value, book: &mut Entity) {
    for language in items(json, "translations") {
        let code = string(&language["lang_code"]);
        for translation in items(language, "translations") {
            let year = string(&translation["year"]);
            for title in items(translation, "titles") {
                book.add(
                    TRANSLATION,
                    &string(&title["title"]),
                    &format!("{code} {year}"),
                );
            }
            for translator in items(translation, "translators") {
                book.add(
                    TRANSLATOR,
                    &string(&translator["name"]),
                    &string(&translator["id"]),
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
        for number in string(&edition["isbn"]).split(',') {
            let (field, digits) = isbn(number);
            book.add(field, &digits, "");
        }
        book.add(PUBLISHER, &markup(&string(&edition["publisher"])), "");
    }
}

fn author(id: &str, json: &Value) -> Entity {
    let mut author = Entity::new(Kind::Author, id, &format!("{SITE}/autor{id}"));
    author.add(NAME, &string(&json["name"]), "ru");
    author.add(ORIGINAL_NAME, &string(&json["name_orig"]), "");
    author.add(BORN, &string(&json["birthday"]), "");
    author.add(DIED, &string(&json["deathday"]), "");
    author.add(NATIONALITY, &string(&json["country_name"]), "ru");
    let gender = match json["sex"].as_str() {
        Some("m") => "male",
        Some("f") | Some("w") => "female",
        _ => "",
    };
    author.add(GENDER, gender, "");
    author.add(IMAGE, &image(&json["image"]), "");
    author.add(WORKS_COUNT, &string(&json["stat"]["workcount"]), "");
    author.add(EDITIONS_COUNT, &string(&json["stat"]["editioncount"]), "");
    for pseudonym in items(json, "name_pseudonyms") {
        let name = pseudonym.get("name").unwrap_or(pseudonym);
        author.add(PSEUDONYM, &string(name), "");
    }
    for site in items(json, "sites") {
        author.add(WEBSITE, &string(&site["site"]), "");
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
                "publisher": "[pub=33]Северный дом[/pub]"}]}},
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
        assert!(book.has("series", "Сады", "77"));
        assert!(book.has("cover", "https://fantlab.ru/images/editions/big/5", ""));
        assert_eq!(page.entities[1].kind, Kind::Series);
        assert_eq!(page.links, ["fantlab-author:31"]);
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
