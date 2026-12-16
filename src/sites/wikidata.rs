use super::{Entity, Kind, Page, Site, Target, first_text, select, text};
use scraper::{ElementRef, Html};

pub struct Wikidata;

const LINKS: [(&str, &str); 7] = [
    ("P2969", "goodreads-book"),
    ("P2963", "goodreads-author"),
    ("P1274", "isfdb-title"),
    ("P1233", "isfdb-author"),
    ("P7439", "fantlab-work"),
    ("P7433", "fantlab-author"),
    ("P8383", "goodreads-work"),
];

const FIELDS: [(&str, &str); 22] = [
    ("P1476", "title"),
    ("P1680", "subtitle"),
    ("P50", "author"),
    ("P577", "published"),
    ("P1104", "pages"),
    ("P212", "isbn13"),
    ("P957", "isbn10"),
    ("P136", "genre"),
    ("P921", "subject"),
    ("P179", "series"),
    ("P155", "follows"),
    ("P156", "followed_by"),
    ("P166", "award"),
    ("P407", "language"),
    ("P840", "setting"),
    ("P569", "born"),
    ("P570", "died"),
    ("P19", "birthplace"),
    ("P20", "deathplace"),
    ("P27", "citizenship"),
    ("P742", "pseudonym"),
    ("P1559", "native_name"),
];

impl Site for Wikidata {
    fn name(&self) -> &'static str {
        "wikidata"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let items = target.link_ids("wikidata");
        let items = items.filter(|item| item.starts_with('Q'));
        items
            .map(|item| format!("https://www.wikidata.org/wiki/{item}"))
            .collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        let mut entity = Entity::new(Kind::Book, &super::last_segment(url), url);
        let mut links = Vec::new();
        entity.add(
            "label",
            &first_text(root, ".wikibase-title-label").unwrap_or_default(),
            "",
        );
        let description = first_text(root, ".wikibase-descriptionview-text");
        let description = description.filter(|text| text != "–").unwrap_or_default();
        entity.add("description", &description, "en");
        for group in select(root, "div.wikibase-statementgroupview[id]") {
            let property = group.value().id().unwrap_or_default();
            if property == "P31" && values(group).iter().any(|(_, item)| item == "Q5") {
                entity.kind = Kind::Author;
            }
            if let Some((_, prefix)) = LINKS.iter().find(|(known, _)| *known == property)
            {
                let found = values(group)
                    .into_iter()
                    .map(|(id, _)| format!("{prefix}:{id}"));
                links.extend(found);
            }
            let Some((_, field)) = FIELDS.iter().find(|(known, _)| *known == property)
            else {
                continue;
            };
            for (value, item) in values(group) {
                entity.add(field, &value, &item);
            }
        }
        for link in &links {
            entity.add("link", link, "");
        }
        Page {
            entities: vec![entity],
            links,
        }
    }
}

fn values(group: ElementRef) -> Vec<(String, String)> {
    let css = ".wikibase-statementview-mainsnak .wikibase-snakview-value";
    select(group, css)
        .into_iter()
        .map(|value| {
            let href = select(value, "a[href^='/wiki/Q']")
                .first()
                .and_then(|link| {
                    link.value()
                        .attr("href")
                        .map(|href| href.trim_start_matches("/wiki/"))
                });
            let shown = text(value);
            let shown = shown
                .trim_end_matches("Gregorian")
                .trim_end_matches("Julian");
            (shown.to_string(), href.unwrap_or_default().to_string())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: &str = "wikibase-statementview-mainsnak";
    const VALUE: &str = "wikibase-snakview-value";

    fn group(property: &str, inner: &str) -> String {
        format!(
            r#"<div class="wikibase-statementgroupview" id="{property}">
            <div class="{MAIN}"><div class="{VALUE}">{inner}</div></div>
            <div class="wikibase-statementview-qualifiers">
            <div class="{VALUE}">ignored</div></div></div>"#
        )
    }

    fn page() -> String {
        let groups = [
            group("P50", r#"<a href="/wiki/Q900002">Mira Holloway</a>"#),
            group("P577", "3 March 1987<sup>Gregorian</sup>"),
            group("P2969", r#"<a class="wb-external-id" href="/x">5150</a>"#),
        ];
        format!(
            r#"<span class="wikibase-title-label">The Glass Orchard</span>
            <span class="wikibase-descriptionview-text">novel by Mira Holloway</span>
            {}"#,
            groups.concat()
        )
    }

    #[test]
    fn reads_statements_and_links() {
        let page = Wikidata.parse("https://www.wikidata.org/wiki/Q900001", &page());
        let book = &page.entities[0];
        assert_eq!((book.kind, book.id.as_str()), (Kind::Book, "Q900001"));
        assert!(book.has("author", "Mira Holloway", "Q900002"));
        assert!(book.has("published", "3 March 1987", ""));
        assert!(book.has("description", "novel by Mira Holloway", "en"));
        assert!(!book.facts.iter().any(|fact| fact.value == "ignored"));
        assert_eq!(page.links, ["goodreads-book:5150"]);
    }
}
