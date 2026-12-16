use super::{Entity, Kind, Page, Site, Target, first_text, last_segment, select, text};
use scraper::Html;

pub struct GoodreadsSeries;

impl Site for GoodreadsSeries {
    fn name(&self) -> &'static str {
        "goodreads-series"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let ids = target.link_ids("goodreads-series");
        ids.map(|id| format!("https://www.goodreads.com/series/{id}"))
            .collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        let mut series = Entity::new(Kind::Series, &last_segment(url), url);
        series.add("title", &first_text(root, "h1").unwrap_or_default(), "");
        let counts = first_text(root, ".responsiveSeriesHeader__subtitle");
        for count in counts.unwrap_or_default().split('•') {
            let count = count.trim();
            if let Some(primary) = count.strip_suffix(" primary works") {
                series.add("primary_works", primary, "");
            }
            if let Some(total) = count.strip_suffix(" total works") {
                series.add("works", total, "");
            }
        }
        for item in select(root, ".listWithDividers__item") {
            let position = first_text(item, "h3").unwrap_or_default();
            let position = position.trim_start_matches("Book ");
            let Some(link) = select(item, "a[itemprop='url']").into_iter().next() else {
                continue;
            };
            let href = link.value().attr("href").unwrap_or_default();
            series.add("part", &text(link), position);
            series.add("part_id", &last_segment(href), position);
            let author = first_text(item, "[itemprop='author'] [itemprop='name']");
            series.add("author", &author.unwrap_or_default(), "");
        }
        Page {
            entities: vec![series],
            links: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_parts_and_counts() {
        let body = r#"<h1>The Orchards Series</h1>
            <div class="responsiveSeriesHeader__subtitle">
            2 primary works • 3 total works</div>
            <div class="listWithDividers__item"><h3>Book 1</h3>
            <a itemprop="url" href="/book/show/77-the-glass-orchard">
            <span itemprop="name">The Glass Orchard</span></a>
            <span itemprop="author">
            <span itemprop="name"><a>Mira Holloway</a></span></span>
            </div>"#;
        let page =
            GoodreadsSeries.parse("https://www.goodreads.com/series/55-orchards", body);
        let series = &page.entities[0];
        assert_eq!((series.kind, series.id.as_str()), (Kind::Series, "55"));
        assert!(series.has("title", "The Orchards Series", ""));
        assert!(series.has("primary_works", "2", ""));
        assert!(series.has("works", "3", ""));
        assert!(series.has("part", "The Glass Orchard", "1"));
        assert!(series.has("part_id", "77", "1"));
        assert!(series.has("author", "Mira Holloway", ""));
    }
}
