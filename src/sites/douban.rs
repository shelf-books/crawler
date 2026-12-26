// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Kind, Page, Site, Target, first_text, last_segment, select, text};
use scraper::{ElementRef, Html};

pub struct Douban;

impl Site for Douban {
    fn name(&self) -> &'static str {
        "douban"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        if target.kind != Kind::Book {
            return Vec::new();
        }
        let ids = target.link_ids("douban-work");
        ids.map(|id| format!("https://book.douban.com/works/{id}/"))
            .collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let root = document.root_element();
        let editions = select(root, "div.bkdesc");
        if editions.is_empty() {
            return Page::default();
        }
        let mut work = Entity::new(Kind::Book, &last_segment(url), url);
        let heading = first_text(root, "h1").unwrap_or_default();
        let (title, _) = heading.rsplit_once(" 全部版本").unwrap_or((&heading, ""));
        work.add(TITLE, title, "zh");
        work.add(EDITIONS_COUNT, &editions.len().to_string(), "");
        for edition in editions {
            let title = first_text(edition, "a.pl2").unwrap_or_default();
            work.add(TRANSLATION, &title, "zh");
            work.add(TRANSLATOR, &labelled(edition, "译者:"), "zh");
            work.add(PUBLISHER, &labelled(edition, "出版社:"), "zh");
        }
        Page {
            entities: vec![work],
            links: Vec::new(),
        }
    }
}

fn labelled(edition: ElementRef, label: &str) -> String {
    let found = select(edition, "span.pl")
        .into_iter()
        .find(|span| text(*span) == label);
    let next = found.and_then(|span| span.next_sibling());
    let value =
        next.and_then(|node| node.value().as_text().map(|found| found.to_string()));
    super::clean(&value.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_editions_and_translators() {
        let body = r#"<h1>玻璃果园 全部版本(2)</h1>
            <div class="bkdesc"><a class="pl2" href="/subject/1/"> 玻璃果园 </a><br/>
            <div><span class="pl"> 译者: </span> 林夏<br/>
            <span class="pl"> 出版社: </span> 河畔出版社<br/></div></div>
            <div class="bkdesc"><a class="pl2" href="/subject/2/"> 玻璃果园（新版） </a></div>"#;
        let page = Douban.parse("https://book.douban.com/works/77/", body);
        let work = &page.entities[0];
        assert_eq!(work.id, "77");
        assert!(work.has("title", "玻璃果园", "zh"));
        assert!(work.has("editions_count", "2", ""));
        assert!(work.has("translator", "林夏", "zh"));
        assert!(work.has("publisher", "河畔出版社", "zh"));
        assert!(work.has("translation", "玻璃果园（新版）", "zh"));
    }
}
