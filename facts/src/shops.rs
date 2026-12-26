// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::isbn13;

pub struct Shop {
    pub site: &'static str,
    pub label: &'static str,
    pub country: &'static str,
    pub languages: &'static [&'static str],
    pub url: &'static str,
}

const fn shop(
    site: &'static str,
    label: &'static str,
    country: &'static str,
    languages: &'static [&'static str],
    url: &'static str,
) -> Shop {
    Shop {
        site,
        label,
        country,
        languages,
        url,
    }
}

pub const SHOPS: [Shop; 26] = [
    shop(
        "shop-amazon-us",
        "Amazon",
        "US",
        &["en"],
        "https://www.amazon.com/dp/{isbn10}",
    ),
    shop(
        "shop-barnesandnoble",
        "Barnes & Noble",
        "US",
        &["en"],
        "https://www.barnesandnoble.com/w/?ean={isbn}",
    ),
    shop(
        "shop-bookshop-us",
        "Bookshop.org",
        "US",
        &["en"],
        "https://bookshop.org/book/{isbn}",
    ),
    shop(
        "shop-amazon-uk",
        "Amazon",
        "GB",
        &["en"],
        "https://www.amazon.co.uk/dp/{isbn10}",
    ),
    shop(
        "shop-waterstones",
        "Waterstones",
        "GB",
        &["en"],
        "https://www.waterstones.com/books/search/term/{isbn}",
    ),
    shop(
        "shop-bookshop-uk",
        "Bookshop.org",
        "GB",
        &["en"],
        "https://uk.bookshop.org/book/{isbn}",
    ),
    shop(
        "shop-thalia",
        "Thalia",
        "DE",
        &["de"],
        "https://www.thalia.de/suche?sq={isbn}",
    ),
    shop(
        "shop-hugendubel",
        "Hugendubel",
        "DE",
        &["de"],
        "https://www.hugendubel.de/de/search?q={isbn}",
    ),
    shop(
        "shop-amazon-de",
        "Amazon",
        "DE",
        &["de"],
        "https://www.amazon.de/dp/{isbn10}",
    ),
    shop(
        "shop-fnac",
        "Fnac",
        "FR",
        &["fr"],
        "https://www.fnac.com/SearchResult/ResultList.aspx?Search={isbn}",
    ),
    shop(
        "shop-decitre",
        "Decitre",
        "FR",
        &["fr"],
        "https://www.decitre.fr/livres/{isbn}.html",
    ),
    shop(
        "shop-amazon-fr",
        "Amazon",
        "FR",
        &["fr"],
        "https://www.amazon.fr/dp/{isbn10}",
    ),
    shop(
        "shop-casadellibro",
        "Casa del Libro",
        "ES",
        &["es", "ca"],
        "https://www.casadellibro.com/busqueda-generica?busqueda={isbn}",
    ),
    shop(
        "shop-amazon-es",
        "Amazon",
        "ES",
        &["es", "ca"],
        "https://www.amazon.es/dp/{isbn10}",
    ),
    shop(
        "shop-ibs",
        "IBS",
        "IT",
        &["it"],
        "https://www.ibs.it/search/?ts=as&query={isbn}",
    ),
    shop(
        "shop-amazon-it",
        "Amazon",
        "IT",
        &["it"],
        "https://www.amazon.it/dp/{isbn10}",
    ),
    shop(
        "shop-bol",
        "bol.com",
        "NL",
        &["nl"],
        "https://www.bol.com/nl/nl/s/?searchtext={isbn}",
    ),
    shop(
        "shop-amazon-nl",
        "Amazon",
        "NL",
        &["nl"],
        "https://www.amazon.nl/dp/{isbn10}",
    ),
    shop(
        "shop-adlibris",
        "Adlibris",
        "SE",
        &["sv"],
        "https://www.adlibris.com/se/sok?q={isbn}",
    ),
    shop(
        "shop-bokus",
        "Bokus",
        "SE",
        &["sv"],
        "https://www.bokus.com/bok/{isbn}",
    ),
    shop(
        "shop-amazon-se",
        "Amazon",
        "SE",
        &["sv"],
        "https://www.amazon.se/dp/{isbn10}",
    ),
    shop(
        "shop-empik",
        "Empik",
        "PL",
        &["pl"],
        "https://www.empik.com/szukaj/produkt?q={isbn}",
    ),
    shop(
        "shop-amazon-pl",
        "Amazon",
        "PL",
        &["pl"],
        "https://www.amazon.pl/dp/{isbn10}",
    ),
    shop(
        "shop-amazon-jp",
        "Amazon",
        "JP",
        &["ja"],
        "https://www.amazon.co.jp/dp/{isbn10}",
    ),
    shop(
        "shop-litres",
        "Литрес",
        "RU",
        &["ru"],
        "https://www.litres.ru/search/?q={isbn}",
    ),
    shop(
        "shop-abebooks",
        "AbeBooks",
        "",
        &[],
        "https://www.abebooks.com/servlet/SearchResults?isbn={isbn}",
    ),
];

fn isbn10(isbn: &str) -> Option<String> {
    let body = isbn.strip_prefix("978")?.get(..9)?;
    let weights = (2..=10).rev();
    let digits = body.chars().filter_map(|character| character.to_digit(10));
    let sum: u32 = digits
        .zip(weights)
        .map(|(digit, weight)| digit * weight)
        .sum();
    let check = match (11 - sum % 11) % 11 {
        10 => 'X',
        digit => char::from_digit(digit, 10)?,
    };
    Some(format!("{body}{check}"))
}

impl Shop {
    pub fn sells(&self, language: &str) -> bool {
        self.languages.is_empty() || self.languages.contains(&language)
    }

    pub fn link(&self, isbn: &str) -> Option<String> {
        let isbn = isbn13(isbn)?;
        if !self.url.contains("{isbn10}") {
            return Some(self.url.replace("{isbn}", &isbn));
        }
        Some(self.url.replace("{isbn10}", &isbn10(&isbn)?))
    }
}

pub fn links(isbn: &str, language: &str) -> Vec<(&'static Shop, String)> {
    let selling = SHOPS.iter().filter(|shop| shop.sells(language));
    selling
        .filter_map(|shop| Some((shop, shop.link(isbn)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_links_from_isbns() {
        let found = links("0-306-40615-2", "de");
        let names: Vec<&str> = found.iter().map(|(shop, _)| shop.label).collect();
        assert_eq!(names, ["Thalia", "Hugendubel", "Amazon", "AbeBooks"]);
        assert_eq!(found[0].1, "https://www.thalia.de/suche?sq=9780306406157");
        assert_eq!(found[2].1, "https://www.amazon.de/dp/0306406152");
        let late = links("979-10-90636-07-1", "de");
        assert_eq!(late.len(), 3);
        assert!(late.iter().all(|(shop, _)| shop.label != "Amazon"));
        assert!(links("not an isbn", "de").is_empty());
        assert_eq!(isbn10("9780804429573").as_deref(), Some("080442957X"));
    }
}
