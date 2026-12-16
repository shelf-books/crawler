use super::{Entity, Kind, Page, Site, Target};
use serde_json::Value;

pub struct Bookbrainz;

const API: &str = "https://api.bookbrainz.org/1";

impl Site for Bookbrainz {
    fn name(&self) -> &'static str {
        "bookbrainz"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let (prefix, path) = match target.kind {
            Kind::Author => ("bookbrainz-author", "author"),
            _ => ("bookbrainz-work", "work"),
        };
        let own = target
            .link_ids(prefix)
            .map(|id| format!("{API}/{path}/{id}"));
        let series = target.link_ids("bookbrainz-series");
        let series = series.map(|id| format!("{API}/series/{id}"));
        own.chain(series).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let Ok(json) = serde_json::from_str::<Value>(body) else {
            return Page::default();
        };
        let id = url.rsplit('/').next().unwrap_or_default();
        let kind = match json["entityType"].as_str() {
            Some("Work") => Kind::Book,
            Some("Series") => Kind::Series,
            _ => Kind::Author,
        };
        let path = match kind {
            Kind::Book => "work",
            Kind::Author => "author",
            Kind::Series => "series",
        };
        let address = format!("https://bookbrainz.org/{path}/{id}");
        let mut entity = Entity::new(kind, id, &address);
        let alias = &json["defaultAlias"];
        let field = if kind == Kind::Author {
            "name"
        } else {
            "title"
        };
        let language = alias["language"].as_str().unwrap_or_default();
        entity.add(field, alias["name"].as_str().unwrap_or_default(), language);
        entity.add(
            "sort_name",
            alias["sortName"].as_str().unwrap_or_default(),
            "",
        );
        let languages = json["languages"].as_array().into_iter().flatten();
        for language in languages.filter_map(Value::as_str) {
            entity.add("language", language, "");
        }
        for (field, key) in [
            ("form", "workType"),
            ("type", "authorType"),
            ("gender", "gender"),
            ("birthplace", "beginArea"),
            ("deathplace", "endArea"),
        ] {
            entity.add(field, json[key].as_str().unwrap_or_default(), "");
        }
        for (field, key) in [("born", "beginDate"), ("died", "endDate")] {
            let date = json[key].as_str().unwrap_or_default();
            entity.add(field, date.trim_start_matches(['+', '0']), "");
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
    fn reads_works_and_authors() {
        let work = r#"{"bbid": "25a7-e3c6", "entityType": "Work", "languages": ["eng"],
            "defaultAlias": {"language": "eng", "name": "The Glass Orchard",
            "sortName": "Glass Orchard, The"}, "workType": "Novel"}"#;
        let page = Bookbrainz.parse(&format!("{API}/work/25a7-e3c6"), work);
        let book = &page.entities[0];
        assert_eq!(
            (book.kind, book.url.as_str()),
            (Kind::Book, "https://bookbrainz.org/work/25a7-e3c6")
        );
        assert!(book.has("title", "The Glass Orchard", "eng"));
        assert!(book.has("form", "Novel", ""));
        let author = r#"{"entityType": "Author", "authorType": "Person",
            "defaultAlias": {"language": "mul", "name": "Mira Holloway"},
            "beginDate": "+001950-05-12", "beginArea": "Tidewick"}"#;
        let page = Bookbrainz.parse(&format!("{API}/author/22d9-ee1e"), author);
        let person = &page.entities[0];
        assert!(person.has("name", "Mira Holloway", "mul"));
        assert!(person.has("born", "1950-05-12", ""));
        assert!(person.has("birthplace", "Tidewick", ""));
    }
}
