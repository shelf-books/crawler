use super::{Kind, Page, Site, Target, linked, select, text};
use scraper::Html;

pub struct Storygraph;

const ROOT: &str = "https://app.thestorygraph.com";

impl Site for Storygraph {
    fn name(&self) -> &'static str {
        "storygraph"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let (prefix, path) = match target.kind {
            Kind::Book => ("storygraph-book", "books"),
            _ => ("storygraph-author", "authors"),
        };
        let ids = target.link_ids(prefix);
        ids.map(|id| format!("{ROOT}/{path}/{id}")).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        let kind = match url.contains("/authors/") {
            true => Kind::Author,
            false => Kind::Book,
        };
        let mut entity = linked::entity(kind, url, &document, "");
        let details = select(root, "p.text-sm.font-light").into_iter().map(text);
        let line = details.into_iter().find(|line| line.contains("pages"));
        let line = line.unwrap_or_default();
        if let Some((pages, _)) = line.split_once(" pages") {
            entity.add("pages", pages.rsplit(' ').next().unwrap_or(pages), "");
        }
        if let Some((_, rest)) = line.split_once("first pub ") {
            entity.add("published", &super::year_in(rest), "");
        }
        for tag in select(root, ".book-page-tag-section span") {
            let class = tag.value().attr("class").unwrap_or_default();
            let field = if class.contains("pink") {
                "mood"
            } else {
                "genre"
            };
            entity.add(field, &text(tag), "");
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
    fn reads_pages_year_and_tags() {
        let body = r#"<p class="text-sm font-light text-darkestGrey">
            <span>234 pages</span><span> • paperback • first pub 1987</span></p>
            <div class="book-page-tag-section"><span class="text-teal-700">fantasy</span>
            <span class="text-pink-500">reflective</span></div>"#;
        let page = Storygraph.parse(&format!("{ROOT}/books/ab-12"), body);
        let book = &page.entities[0];
        assert_eq!(book.id, "ab-12");
        assert!(book.has("pages", "234", ""));
        assert!(book.has("published", "1987", ""));
        assert!(book.has("genre", "fantasy", ""));
        assert!(book.has("mood", "reflective", ""));
    }
}
