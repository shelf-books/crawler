use super::fields::*;
use super::linked::{add_isbn, objects, of_type, string};
use super::{Entity, Kind, Page, Site, Target, last_segment, select};
use scraper::Html;
use serde_json::Value;

pub struct Hardcover;

const ROOT: &str = "https://hardcover.app";

impl Site for Hardcover {
    fn name(&self) -> &'static str {
        "hardcover"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let authors = target.link_ids("hardcover-author");
        let mut urls: Vec<String> =
            authors.map(|id| format!("{ROOT}/authors/{id}")).collect();
        let key = format!("#{}|{}", target.name, target.author);
        match target.kind {
            Kind::Book if target.language == "en" => {
                urls.push(format!("{ROOT}/books/{}{key}", slug(&target.name)))
            }
            Kind::Author => {
                urls.push(format!("{ROOT}/authors/{}{key}", slug(&target.name)))
            }
            _ => {}
        }
        urls
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let (address, key) = url.split_once('#').unwrap_or((url, ""));
        let (name, author) = key.split_once('|').unwrap_or((key, ""));
        let document = Html::parse_document(body);
        let state = select(document.root_element(), "[data-page]")
            .first()
            .map(|found| {
                let page = found.value().attr("data-page").unwrap_or_default();
                serde_json::from_str::<Value>(page).unwrap_or_default()
            });
        let props = state
            .map(|state| state["props"].clone())
            .unwrap_or_default();
        let id = last_segment(address);
        if url.contains("/authors/") {
            let person = &props["author"];
            if !same(&string(&person["name"]), name) {
                return Page::default();
            }
            return Page {
                entities: vec![person_entity(&id, address, person)],
                links: Vec::new(),
            };
        }
        let book = &props["book"];
        let authors = book["contributions"].as_array().into_iter().flatten();
        let mut names = authors.map(|contribution| string(&contribution["author"]));
        let wrote = author.is_empty() || names.any(|shown| same_family(&shown, author));
        if !same(&string(&book["title"]), name) || !wrote {
            return Page::default();
        }
        let mut entity = book_entity(&id, address, book);
        if let Some(found) = of_type(&objects(&document), &["Book"]) {
            add_isbn(&mut entity, &string(&found["isbn"]));
        }
        let people = entity.facts.iter().filter(|fact| fact.field == AUTHOR);
        let links = people.map(|fact| format!("hardcover-author:{}", fact.detail));
        Page {
            links: links.collect(),
            entities: vec![entity],
        }
    }
}

fn slug(title: &str) -> String {
    let kept = title.to_lowercase().replace(['\'', '’'], "");
    let words = kept.split(|character: char| !character.is_ascii_alphanumeric());
    words
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn normal(text: &str) -> String {
    let kept = text.chars().filter(|character| character.is_alphanumeric());
    kept.flat_map(char::to_lowercase).collect()
}

fn same(shown: &str, name: &str) -> bool {
    name.is_empty() || normal(shown) == normal(name)
}

fn same_family(shown: &str, author: &str) -> bool {
    let family = author.split_whitespace().last().unwrap_or_default();
    normal(shown).contains(&normal(family))
}

fn book_entity(id: &str, url: &str, book: &Value) -> Entity {
    let mut entity = Entity::new(Kind::Book, id, url);
    entity.add(TITLE, &string(&book["title"]), "");
    entity.add(FIRST_PUBLISHED, &date(&string(&book["releaseDate"])), "");
    entity.add(PAGES, &string(&book["pages"]), "");
    let rating = string(&book["rating"]).parse::<f64>();
    let rating = rating
        .map(|value| format!("{value:.2}"))
        .unwrap_or_default();
    entity.add(RATING, &rating, "5");
    entity.add(RATINGS_COUNT, &string(&book["ratingsCount"]), "");
    entity.add(REVIEWS_COUNT, &string(&book["reviewsCount"]), "");
    entity.add(EDITIONS_COUNT, &string(&book["editionsCount"]), "");
    entity.add(COVER, &string(&book["image"]["url"]), "");
    for contribution in book["contributions"].as_array().into_iter().flatten() {
        let field = match string(&contribution["contribution"]).as_str() {
            "Translator" => TRANSLATOR,
            "Illustrator" => ILLUSTRATOR,
            "Editor" => EDITOR,
            _ => AUTHOR,
        };
        let person = &contribution["author"];
        entity.add(field, &string(&person["name"]), &string(&person["slug"]));
    }
    let series = &book["featuredSeries"];
    let series_id = string(&series["series"]["slug"]);
    entity.add(SERIES, &string(&series["series"]), &series_id);
    entity.add(SERIES_POSITION, &string(&series["details"]), &series_id);
    add_tags(&mut entity, &book["genres"]);
    entity
}

fn add_tags(entity: &mut Entity, tags: &Value) {
    for tag in tags.as_array().into_iter().flatten() {
        let field = match string(&tag["category"]).as_str() {
            "Genre" => GENRE,
            _ => TAG,
        };
        entity.add(field, &string(&tag["tag"]), &string(&tag["count"]));
    }
}

fn person_entity(id: &str, url: &str, person: &Value) -> Entity {
    let mut entity = Entity::new(Kind::Author, id, url);
    entity.add(NAME, &string(&person["name"]), "");
    entity.add(LEGAL_NAME, &string(&person["namePersonal"]), "");
    entity.add(BORN, &string(&person["bornYear"]), "");
    entity.add(DIED, &string(&person["deathYear"]), "");
    entity.add(IMAGE, &string(&person["image"]["url"]), "");
    entity.add(WORKS_COUNT, &string(&person["booksCount"]), "");
    for link in person["links"].as_array().into_iter().flatten() {
        let url = string(&link["url"]);
        match url.split_once(".wikipedia.org/wiki/") {
            Some((start, title)) => {
                let language = start.rsplit('/').next().unwrap_or_default();
                entity.add(WIKIPEDIA, &title.replace('_', " "), language);
            }
            None => entity.add(WEBSITE, &url, ""),
        }
    }
    add_tags(&mut entity, &person["topGenres"]);
    entity
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(props: &str) -> String {
        let escaped = props.replace('"', "&quot;");
        format!("<div id='app' data-page=\"{{&quot;props&quot;: {escaped}}}\"></div>")
    }

    #[test]
    fn guesses_slugs_and_keeps_only_the_target() {
        assert_eq!(
            slug("The Gardener's Glass: Orchard"),
            "the-gardeners-glass-orchard"
        );
        let body = page(
            r#"{"book": {"title": "The Glass Orchard", "releaseDate": "1987-03-01",
            "rating": "4.1234", "ratingsCount": 90, "pages": 412,
            "contributions": [{"author": {"name": "Mira Holloway",
            "slug": "mira-holloway"},
            "contribution": null}],
            "featuredSeries": {"details": "1", "series": {"name": "Orchards",
            "slug": "orchards"}}, "genres": [{"tag": "Fantasy", "category": "Genre",
            "count": 12}, {"tag": "dark", "category": "Mood", "count": 3}]}}"#,
        );
        let url =
            format!("{ROOT}/books/the-glass-orchard#The Glass Orchard|Mira Holloway");
        let found = Hardcover.parse(&url, &body);
        let book = &found.entities[0];
        assert_eq!(book.id, "the-glass-orchard");
        assert!(book.has("first_published", "1987-03-01", ""));
        assert!(book.has("rating", "4.12", "5"));
        assert!(book.has("author", "Mira Holloway", "mira-holloway"));
        assert!(book.has("series_position", "1", "orchards"));
        assert!(book.has("genre", "Fantasy", "12"));
        assert!(book.has("tag", "dark", "3"));
        assert_eq!(found.links, ["hardcover-author:mira-holloway"]);
        let other =
            format!("{ROOT}/books/the-glass-orchard#The Glass Orchard|Lena Brook");
        assert!(Hardcover.parse(&other, &body).entities.is_empty());
    }

    #[test]
    fn reads_authors() {
        let body = page(
            r#"{"author": {"name": "Mira Holloway", "bornYear": 1950, "booksCount": 7,
            "links": [{"url": "http://en.wikipedia.org/wiki/Mira_Holloway"}]}}"#,
        );
        let found = Hardcover.parse(&format!("{ROOT}/authors/mira-holloway"), &body);
        let author = &found.entities[0];
        assert!(author.has("born", "1950", ""));
        assert!(author.has("works_count", "7", ""));
        assert!(author.has("wikipedia", "Mira Holloway", "en"));
    }
}
