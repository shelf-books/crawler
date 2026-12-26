// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::isfdb::{fields, visible};
use super::{Entity, Kind, Page, Site, Target, query_id, select, year_in};
use scraper::Html;

pub struct IsfdbSeries;

impl Site for IsfdbSeries {
    fn name(&self) -> &'static str {
        "isfdb-series"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let ids = target.link_ids("isfdb-series");
        ids.map(|id| format!("https://www.isfdb.org/cgi-bin/pe.cgi?{id}"))
            .collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let boxes = select(document.root_element(), "div.ContentBox");
        let Some((_, lists)) = boxes.split_first() else {
            return Page::default();
        };
        let mut series = Entity::new(Kind::Series, &query_id(url), url);
        for field in fields(&document) {
            match field.label.as_str() {
                "Series" => series.add(TITLE, &field.value, ""),
                "Sub-series of" => series.add(SERIES, &field.value, ""),
                "Series Tags" => series.add(TAG, &field.value, ""),
                _ => {}
            }
        }
        for list in lists {
            for item in select(*list, "li") {
                let line = visible(item);
                let Some(link) = select(item, "a[href*='title.cgi']").into_iter().next()
                else {
                    continue;
                };
                let position = line.split_whitespace().next().unwrap_or_default();
                let position = match position
                    .chars()
                    .all(|character| "0123456789.".contains(character))
                {
                    true => position,
                    false => "",
                };
                let id = query_id(link.value().attr("href").unwrap_or_default());
                series.add(PART, &visible(link), &id);
                series.add(SERIES_POSITION, position, &id);
                series.add(FIRST_PUBLISHED, &year_in(&line), &id);
            }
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
    fn reads_series_and_parts() {
        let body = r#"<div class="ContentBox"><ul><li><b>Series:</b>
            <div class="tooltip">Сады<sup class="mouseover">?</sup><span
            class="tooltiptext">Sady</span></div>
            <span class="recordID"><b>Series Record # </b>55</span>
            <li><b>Sub-series of:</b> <a href="pe.cgi?3">Gardens</a></ul></div>
            <div class="ContentBox"><ul>
            <li> 1 <a href="https://www.isfdb.org/cgi-bin/title.cgi?4242">
            The Glass Orchard</a> (1987) by <a href="ea.cgi?9">Mira Holloway</a>
            <li> <a href="title.cgi?4243">Orchard Tales</a> (1990)</ul></div>"#;
        let page = IsfdbSeries.parse("https://www.isfdb.org/cgi-bin/pe.cgi?55", body);
        let series = &page.entities[0];
        assert_eq!((series.kind, series.id.as_str()), (Kind::Series, "55"));
        assert!(series.has("title", "Сады", ""));
        assert!(series.has("series", "Gardens", ""));
        assert!(series.has("part", "The Glass Orchard", "4242"));
        assert!(series.has("series_position", "1", "4242"));
        assert!(series.has("first_published", "1987", "4242"));
        assert!(series.has("part", "Orchard Tales", "4243"));
    }
}
