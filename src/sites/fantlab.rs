use super::{Entity, Kind, Page, Site, Target, last_segment};
use serde_json::Value;

pub struct Fantlab;

impl Site for Fantlab {
    fn name(&self) -> &'static str {
        "fantlab"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let (prefix, path) = match target.kind {
            Kind::Book => ("fantlab-work", "work"),
            _ => ("fantlab-author", "autor"),
        };
        let ids = target.link_ids(prefix);
        ids.map(|id| format!("https://api.fantlab.ru/{path}/{id}/extended"))
            .collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let Ok(json) = serde_json::from_str::<Value>(body) else {
            return Page::default();
        };
        let id = last_segment(url.trim_end_matches("/extended"));
        let entities = match url.contains("/work/") {
            true => work(&id, &json),
            false => vec![author(&id, &json)],
        };
        Page {
            entities,
            links: Vec::new(),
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

fn work(id: &str, json: &Value) -> Vec<Entity> {
    let mut book = Entity::new(Kind::Book, id, &format!("https://fantlab.ru/work{id}"));
    book.add("title", &string(&json["work_name"]), "ru");
    book.add("original_title", &string(&json["work_name_orig"]), "");
    book.add("published", &string(&json["work_year"]), "");
    book.add("form", &string(&json["work_type"]), "");
    book.add("rating", &string(&json["rating"]["rating"]), "");
    book.add("ratings_count", &string(&json["rating"]["voters"]), "");
    for group in items(&json["classificatory"], "genre_group") {
        genres(group, &mut book);
    }
    for (key, detail) in [("win", "won"), ("nom", "nominated")] {
        for award in items(&json["awards"], key) {
            let english = string(&award["award_name"]);
            let russian = string(&award["award_rusname"]);
            let name = if english.is_empty() { russian } else { english };
            let year = string(&award["contest_year"]);
            book.add("award", &name, &format!("{detail} {year}"));
        }
    }
    let mut entities = Vec::new();
    for saga in items(json, "work_root_saga") {
        let saga_id = string(&saga["work_id"]);
        let saga_url = format!("https://fantlab.ru/work{saga_id}");
        let mut series = Entity::new(Kind::Series, &saga_id, &saga_url);
        series.add("title", &string(&saga["work_name"]), "ru");
        book.add("series", &string(&saga["work_name"]), &saga_id);
        entities.push(series);
    }
    entities.insert(0, book);
    entities
}

fn genres(parent: &Value, book: &mut Entity) {
    for genre in items(parent, "genre") {
        if genre["percent"].as_f64().unwrap_or(0.0) >= 0.5 {
            book.add("genre", &string(&genre["label"]), "");
        }
        genres(genre, book);
    }
}

fn author(id: &str, json: &Value) -> Entity {
    let url = format!("https://fantlab.ru/autor{id}");
    let mut author = Entity::new(Kind::Author, id, &url);
    author.add("name", &string(&json["name"]), "ru");
    author.add("original_name", &string(&json["name_orig"]), "");
    author.add("born", &string(&json["birthday"]), "");
    author.add("died", &string(&json["deathday"]), "");
    author.add("country", &string(&json["country_name"]), "");
    author
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_work_awards_genres_and_series() {
        let body = r#"{"work_name": "Стеклянный сад",
            "work_name_orig": "The Glass Orchard",
            "work_year": 1987, "rating": {"rating": "8.1", "voters": 120},
            "classificatory": {"genre_group": [{"genre": [{"label": "Фэнтези",
                "percent": 0.9, "genre": [{"label": "Редкое", "percent": 0.1}]}]}]},
            "awards": {"win": [{"award_name": "Lantern Prize", "contest_year": 1988}]},
            "work_root_saga": [{"work_id": 77, "work_name": "Сады"}]}"#;
        let page = Fantlab.parse("https://api.fantlab.ru/work/12/extended", body);
        let book = &page.entities[0];
        assert_eq!(book.id, "12");
        assert!(book.has("original_title", "The Glass Orchard", ""));
        assert!(book.has("ratings_count", "120", ""));
        assert!(book.has("genre", "Фэнтези", ""));
        assert!(!book.has("genre", "Редкое", ""));
        assert!(book.has("award", "Lantern Prize", "won 1988"));
        assert!(book.has("series", "Сады", "77"));
        assert_eq!(page.entities[1].kind, Kind::Series);
    }
}
