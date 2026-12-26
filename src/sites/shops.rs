// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::linked::{list, objects, string};
use super::{Entity, Kind, Page, Site, Target, select};
use facts::isbn13;
use scraper::{ElementRef, Html};
use serde_json::Value;

pub struct Shop(pub &'static facts::shops::Shop);

struct Offer {
    price: String,
    currency: String,
    availability: String,
}

impl Site for Shop {
    fn name(&self) -> &'static str {
        self.0.site
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        if target.kind != Kind::Book || !self.0.sells(&target.language) {
            return Vec::new();
        }
        let isbn = target.link_ids("isbn").find_map(isbn13);
        let url = isbn.and_then(|isbn| Some(format!("{}#{isbn}", self.0.link(&isbn)?)));
        url.into_iter().collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let (address, isbn) = url.split_once('#').unwrap_or((url, ""));
        let named = isbn.get(3..12).is_some_and(|core| body.contains(core));
        if !named {
            return Page::default();
        }
        let document = Html::parse_document(body);
        let Some(offer) = offer(&document) else {
            return Page::default();
        };
        let mut book = Entity::new(Kind::Book, isbn, address);
        book.add(ISBN13, isbn, "");
        book.add(PRICE, &offer.price, &offer.currency);
        book.add(AVAILABILITY, &offer.availability, "");
        book.add(BUY, address, self.0.label);
        Page {
            entities: vec![book],
            links: Vec::new(),
        }
    }
}

fn amount(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|character| character.is_ascii_digit() || ",.".contains(*character))
        .collect();
    let decimal = match (kept.rfind(','), kept.rfind('.')) {
        (Some(comma), Some(point)) if comma > point => {
            kept.replace('.', "").replace(',', ".")
        }
        (Some(_), None) => kept.replace(',', "."),
        _ => kept.replace(',', ""),
    };
    let parsed = decimal.parse::<f64>().ok().filter(|price| *price > 0.0);
    parsed.map_or_else(String::new, |price| format!("{price:.2}"))
}

fn linked_offer(objects: &[Value]) -> Option<Offer> {
    let offers = objects.iter().flat_map(|object| list(&object["offers"]));
    offers.into_iter().find_map(|offer| {
        let price = [&offer["price"], &offer["lowPrice"]].map(string);
        let price = price
            .iter()
            .map(|price| amount(price))
            .find(|price| !price.is_empty())?;
        let availability = string(&offer["availability"]);
        Some(Offer {
            price,
            currency: string(&offer["priceCurrency"]),
            availability: availability.rsplit('/').next().unwrap_or_default().into(),
        })
    })
}

fn attribute(root: ElementRef, css: &str) -> String {
    let found = select(root, css).into_iter().next();
    let value = found.map(|element| {
        let content = element.value().attr("content").map(String::from);
        content.unwrap_or_else(|| super::text(element))
    });
    value.unwrap_or_default()
}

fn marked_offer(root: ElementRef) -> Option<Offer> {
    let pairs = [
        ("[itemprop=price]", "[itemprop=priceCurrency]"),
        (
            "meta[property='product:price:amount']",
            "meta[property='product:price:currency']",
        ),
        (
            "meta[property='og:price:amount']",
            "meta[property='og:price:currency']",
        ),
    ];
    pairs.iter().find_map(|(price, currency)| {
        let price = amount(&attribute(root, price));
        let found = !price.is_empty();
        found.then(|| Offer {
            price,
            currency: attribute(root, currency),
            availability: attribute(root, "[itemprop=availability]")
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .into(),
        })
    })
}

fn offer(document: &Html) -> Option<Offer> {
    linked_offer(&objects(document)).or_else(|| marked_offer(document.root_element()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shop(site: &str) -> Shop {
        let found = facts::shops::SHOPS.iter().find(|shop| shop.site == site);
        Shop(found.unwrap())
    }

    fn target(language: &str, links: &[&str]) -> Target {
        Target {
            kind: Kind::Book,
            id: 1,
            name: "The Glass Orchard".into(),
            names: Vec::new(),
            author: "Mira Holloway".into(),
            authors: Vec::new(),
            born: 0,
            language: language.into(),
            links: links.iter().map(|link| link.to_string()).collect(),
        }
    }

    #[test]
    fn asks_only_shops_of_the_target_language() {
        let thalia = shop("shop-thalia");
        let german = target("de", &["isbn:9780306406157", "isbn:9780000000002"]);
        let url = "https://www.thalia.de/suche?sq=9780306406157#9780306406157";
        assert_eq!(thalia.urls(&german), [url]);
        assert!(
            thalia
                .urls(&target("en", &["isbn:9780306406157"]))
                .is_empty()
        );
        assert!(thalia.urls(&target("de", &[])).is_empty());
    }

    #[test]
    fn reads_prices_of_the_wanted_isbn_only() {
        let linked = r#"<script type="application/ld+json">{"@type": "Book",
            "isbn": "9780306406157", "offers": {"@type": "Offer", "price": "22,00",
            "priceCurrency": "EUR", "availability": "https://schema.org/InStock"}}
            </script>"#;
        let url = "https://www.thalia.de/suche?sq=9780306406157#9780306406157";
        let page = shop("shop-thalia").parse(url, linked);
        let book = &page.entities[0];
        assert!(book.has("price", "22.00", "EUR"));
        assert!(book.has("availability", "InStock", ""));
        assert!(book.has(
            "buy",
            "https://www.thalia.de/suche?sq=9780306406157",
            "Thalia"
        ));

        let marked = r#"<p>ISBN 0306406152</p><span itemprop="price" content="1.299,50">
            </span><meta itemprop="priceCurrency" content="SEK">"#;
        let url = "https://www.bokus.com/bok/9780306406157#9780306406157";
        let page = shop("shop-bokus").parse(url, marked);
        assert!(page.entities[0].has("price", "1299.50", "SEK"));

        let other = linked.replace("9780306406157", "9780000000002");
        assert!(shop("shop-thalia").parse(url, &other).entities.is_empty());
        let free = "<p>9780306406157</p>";
        assert!(shop("shop-thalia").parse(url, free).entities.is_empty());
    }
}
