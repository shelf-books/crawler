// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, first_text, last_segment, select, text};
use scraper::Html;

pub struct Sfadb;

impl Site for Sfadb {
    fn name(&self) -> &'static str {
        "sfadb"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let ids = target.link_ids("sfadb");
        ids.map(|id| format!("https://www.sfadb.com/{id}"))
            .collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let mut author = Entity::new(Kind::Author, &last_segment(url), url);
        for block in select(document.root_element(), "div.entryblock2") {
            let Some(award) = first_text(block, "div.titleleft a") else {
                continue;
            };
            let mut year = String::new();
            for cell in select(block, "div.dateleftindent, div.titlemid") {
                let line = text(cell);
                if cell
                    .value()
                    .classes()
                    .any(|class| class == "dateleftindent")
                {
                    year = line.trim_end_matches([':', ' ']).into();
                    continue;
                }
                let result = match line.contains("winner") {
                    true => "won",
                    false => "nominated",
                };
                let category = line.split(" — ").next().unwrap_or_default();
                let value = match first_text(cell, "b") {
                    Some(work) => format!("{award}: {work}"),
                    None => format!("{award}: {category}"),
                };
                author.add(AWARD, &value, &format!("{result} {year}"));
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
    fn reads_awards_per_work() {
        let body = r#"<div class="entryblock2"><div class="titleleft">
            <a href="Lantern_Prizes">Lantern Prizes</a> &#0151; <i>juried</i></div>
            <div class="dateleftindent"><a href="Lantern_Prizes_1988">1988</a>: </div>
            <div class="titlemid"><b>The Glass Orchard</b> (Tidewick)
            &#0151; novel &#0151;
            <span class="win">winner</span></div>
            <div class="dateleftindent"><a>1980</a>: </div>
            <div class="titlemid"> best new writer &#0151; nomination</div></div>"#;
        let page = Sfadb.parse("https://www.sfadb.com/Mira_Holloway", body);
        let author = &page.entities[0];
        assert_eq!(author.id, "Mira_Holloway");
        assert!(author.has("award", "Lantern Prizes: The Glass Orchard", "won 1988"));
        assert!(author.has("award", "Lantern Prizes: best new writer", "nominated 1980"));
    }
}
