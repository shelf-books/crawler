// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

pub const TITLE: &str = "title";
pub const ALT_TITLE: &str = "alt_title";
pub const ORIGINAL_TITLE: &str = "original_title";
pub const SUBTITLE: &str = "subtitle";
pub const TRANSLATION: &str = "translation";
pub const LANGUAGE: &str = "language";
pub const ORIGINAL_LANGUAGE: &str = "original_language";
pub const DESCRIPTION: &str = "description";
pub const AUTHOR: &str = "author";
pub const TRANSLATOR: &str = "translator";
pub const ILLUSTRATOR: &str = "illustrator";
pub const EDITOR: &str = "editor";
pub const FIRST_PUBLISHED: &str = "first_published";
pub const PUBLISHED: &str = "published";
pub const EDITIONS_COUNT: &str = "editions_count";
pub const PAGES: &str = "pages";
pub const ISBN13: &str = "isbn13";
pub const ISBN10: &str = "isbn10";
pub const PUBLISHER: &str = "publisher";
pub const FORMAT: &str = "format";
pub const FORM: &str = "form";
pub const GENRE: &str = "genre";
pub const TAG: &str = "tag";
pub const SUBJECT: &str = "subject";
pub const SERIES: &str = "series";
pub const SERIES_POSITION: &str = "series_position";
pub const FOLLOWS: &str = "follows";
pub const FOLLOWED_BY: &str = "followed_by";
pub const BASED_ON: &str = "based_on";
pub const WORK: &str = "work";
pub const AWARD: &str = "award";
pub const RATING: &str = "rating";
pub const RATINGS_COUNT: &str = "ratings_count";
pub const REVIEWS_COUNT: &str = "reviews_count";
pub const CHARACTER: &str = "character";
pub const SETTING: &str = "setting";
pub const PERIOD: &str = "period";
pub const AUDIENCE: &str = "audience";
pub const COUNTRY: &str = "country";
pub const COVER: &str = "cover";
pub const NAME: &str = "name";
pub const ALT_NAME: &str = "alt_name";
pub const ORIGINAL_NAME: &str = "original_name";
pub const LEGAL_NAME: &str = "legal_name";
pub const PSEUDONYM: &str = "pseudonym";
pub const BORN: &str = "born";
pub const DIED: &str = "died";
pub const BIRTHPLACE: &str = "birthplace";
pub const DEATHPLACE: &str = "deathplace";
pub const NATIONALITY: &str = "nationality";
pub const GENDER: &str = "gender";
pub const OCCUPATION: &str = "occupation";
pub const INFLUENCE: &str = "influence";
pub const NOTABLE_WORK: &str = "notable_work";
pub const WEBSITE: &str = "website";
pub const IMAGE: &str = "image";
pub const WORKS_COUNT: &str = "works_count";
pub const FOLLOWERS_COUNT: &str = "followers_count";
pub const PART: &str = "part";
pub const WIKIPEDIA: &str = "wikipedia";
pub const LINK: &str = "link";
pub const EDITION: &str = "edition";
pub const PRICE: &str = "price";
pub const AVAILABILITY: &str = "availability";
pub const BUY: &str = "buy";

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

pub fn date(text: &str) -> String {
    let text = text.trim();
    let iso = text.split(['T', ' ']).next().unwrap_or_default();
    let parts: Vec<&str> = iso.split('-').collect();
    let numeric = parts
        .iter()
        .all(|part| part.chars().all(|c| c.is_ascii_digit()));
    if numeric && parts[0].len() == 4 {
        let kept = parts
            .into_iter()
            .take_while(|part| !part.trim_matches('0').is_empty());
        return kept.collect::<Vec<_>>().join("-");
    }
    let words = text.split([' ', ',']).filter(|word| !word.is_empty());
    let (mut year, mut month, mut day) = (None, None, None);
    for word in words {
        let lower = word.to_lowercase();
        let digits = word.trim_end_matches(['.', 's', 't', 'h', 'n', 'd', 'r']);
        let month_index = MONTHS.iter().position(|name| name.starts_with(&lower));
        if let Some(index) = month_index.filter(|_| lower.len() >= 3) {
            month = Some(index + 1);
        } else if digits.len() == 4 && digits.parse::<u32>().is_ok() {
            year = Some(digits.to_string());
        } else if let Ok(number) = digits.parse::<u32>() {
            day = Some(number);
        }
    }
    let Some(year) = year else { return text.into() };
    match (month, day) {
        (Some(month), Some(day)) => format!("{year}-{month:02}-{day:02}"),
        (Some(month), None) => format!("{year}-{month:02}"),
        _ => year,
    }
}

pub fn day_first(text: &str) -> String {
    let mut parts: Vec<&str> = text.trim().split(['/', '.']).collect();
    parts.reverse();
    date(&parts.join("-"))
}

pub fn millis_date(milliseconds: i64) -> String {
    crate::dump::date(milliseconds.div_euclid(1000))
}

pub fn number(text: &str) -> String {
    let digits = text.split_whitespace().next().unwrap_or_default();
    let digits = digits.trim_start_matches('+').replace([',', '\u{a0}'], "");
    match digits.parse::<f64>() {
        Ok(_) => digits,
        Err(_) => String::new(),
    }
}

pub fn isbn(text: &str) -> (&'static str, String) {
    let digits: String = text
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == 'X' || *c == 'x')
        .collect();
    match digits.len() {
        13 => (ISBN13, digits),
        10 => (ISBN10, digits.to_uppercase()),
        _ => (ISBN13, String::new()),
    }
}

pub fn award(won: bool, year: &str, category: &str) -> String {
    let result = if won { "won" } else { "nominated" };
    let year = if year == "0000" { "" } else { year };
    format!("{result} {year} {category}")
}

pub fn value_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

pub fn items<'a>(
    value: &'a serde_json::Value,
    key: &str,
) -> impl Iterator<Item = &'a serde_json::Value> {
    value[key].as_array().into_iter().flatten()
}

pub fn normal(text: &str) -> String {
    let kept = text.chars().filter(|character| character.is_alphanumeric());
    kept.flat_map(char::to_lowercase).collect()
}

pub fn wrote(shown: &str, author: &str) -> bool {
    let family = author.split_whitespace().last().unwrap_or_default();
    normal(shown).contains(&normal(family))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_dates_numbers_and_isbns() {
        assert_eq!(date("January 03, 1892"), "1892-01-03");
        assert_eq!(date("12 May 1950"), "1950-05-12");
        assert_eq!(date("1987-03-00"), "1987-03");
        assert_eq!(date("1952-10-05"), "1952-10-05");
        assert_eq!(date("September 1937"), "1937-09");
        assert_eq!(date("1937"), "1937");
        assert_eq!(date("unknown"), "unknown");
        assert_eq!(day_first("07/03/1959"), "1959-03-07");
        assert_eq!(day_first("17.10.1936"), "1936-10-17");
        assert_eq!(number("13,042,134"), "13042134");
        assert_eq!(number("+310"), "310");
        assert_eq!(number("n/a"), "");
        assert_eq!(isbn("5-237-00675-2"), (ISBN10, "5237006752".into()));
        assert_eq!(award(true, "1988", "Novel"), "won 1988 Novel");
        assert_eq!(award(false, "0000", "Novel"), "nominated  Novel");
    }
}
