// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::sites::fields::*;
use crate::sites::{Entity, Kind, Page, Target};
use std::collections::HashMap;

const TITLES: [&str; 4] = [TITLE, ALT_TITLE, ORIGINAL_TITLE, WIKIPEDIA];
const NAMES: [&str; 5] = [NAME, ALT_NAME, ORIGINAL_NAME, LEGAL_NAME, WIKIPEDIA];
const SAME_TITLE: f64 = 0.8;
const SAME_WORD: f64 = 0.5;
const BIRTH_SLACK: u32 = 1;
const LONE_BIRTH_SLACK: u32 = 5;
const BRACKETS: [char; 2] = ['(', '['];
const NEXT_WORK: [char; 2] = [';', '/'];
const SUBTITLES: [&str; 3] = [": ", ". ", " - "];
const JOINED: [&str; 3] = ["and", "und", "with"];

pub fn fits(target: &Target, page: &Page) -> bool {
    let Some(subject) = page.entities.first() else {
        return true;
    };
    match (target.kind, subject.kind) {
        (Kind::Author, Kind::Author) => same_person(target, subject),
        (Kind::Author, _) => false,
        (Kind::Book, Kind::Book) => same_book(target, subject),
        (Kind::Book, Kind::Author) => {
            any_match(&authors(target), subject, &NAMES, credit)
        }
        _ => true,
    }
}

fn same_book(target: &Target, book: &Entity) -> bool {
    let titles = known(target);
    let credited = any_match(&authors(target), book, &[AUTHOR], credit);
    any_match(&titles, book, &TITLES, title)
        && (credited || transliterated(book) && any_match(&titles, book, &TITLES, exact))
}

fn transliterated(book: &Entity) -> bool {
    !values(book, &[AUTHOR]).any(|name| name.contains(|c: char| c.is_ascii_alphabetic()))
}

fn exact(left: &str, right: &str) -> bool {
    normal(left) == normal(right)
}

fn same_person(target: &Target, author: &Entity) -> bool {
    let names = known(target);
    any_match(&names, author, &NAMES, person) && born_agrees(target, author)
}

fn authors(target: &Target) -> Vec<&str> {
    let others = target.authors.iter().map(String::as_str);
    [target.author.as_str()].into_iter().chain(others).collect()
}

fn known(target: &Target) -> Vec<&str> {
    let names = target.names.iter().map(String::as_str);
    [target.name.as_str()].into_iter().chain(names).collect()
}

fn any_match(
    known: &[&str],
    entity: &Entity,
    fields: &[&str],
    same: fn(&str, &str) -> bool,
) -> bool {
    let known: Vec<&&str> = known.iter().filter(|name| !name.is_empty()).collect();
    let shown: Vec<&str> = values(entity, fields).collect();
    if known.is_empty() || shown.is_empty() {
        return true;
    }
    shown
        .iter()
        .any(|shown| known.iter().any(|name| same(name, shown)))
}

fn values<'a>(entity: &'a Entity, fields: &[&str]) -> impl Iterator<Item = &'a str> {
    let wanted = entity
        .facts
        .iter()
        .filter(|fact| fields.contains(&&*fact.field));
    wanted.map(|fact| fact.value.as_str())
}

fn born_agrees(target: &Target, author: &Entity) -> bool {
    let slack = match target.link_ids("wikidata").count() {
        1 => LONE_BIRTH_SLACK,
        _ => BIRTH_SLACK,
    };
    let years: Vec<u32> = values(author, &[BORN]).filter_map(year).collect();
    let close = |year: &u32| year.abs_diff(target.born) <= slack;
    target.born == 0 || years.is_empty() || years.iter().any(close)
}

fn year(date: &str) -> Option<u32> {
    let digits = date.get(..4)?;
    digits
        .chars()
        .all(|digit| digit.is_ascii_digit())
        .then(|| digits.parse().ok())?
}

fn latin(text: &str) -> String {
    deunicode::deunicode(text).to_lowercase()
}

fn title(left: &str, right: &str) -> bool {
    let (left, right) = (title_parts(left), title_parts(right));
    let within = |whole: &[String], parts: &[String]| {
        parts.iter().any(|part| same_title(&whole[0], part))
    };
    within(&left, &right) || within(&right, &left)
}

fn title_parts(text: &str) -> Vec<String> {
    let latin = latin(text);
    let plain = latin.split(BRACKETS).next().unwrap_or_default();
    let main = plain.split(NEXT_WORK).next().unwrap_or_default();
    let mut parts = vec![main];
    for subtitle in SUBTITLES {
        parts.extend(main.split(subtitle));
    }
    parts.into_iter().map(normal).collect()
}

fn same_title(left: &str, right: &str) -> bool {
    let digits =
        |text: &str| -> String { text.chars().filter(char::is_ascii_digit).collect() };
    if left.is_empty() || digits(left) != digits(right) {
        return false;
    }
    left == right || similarity(left, right) >= SAME_TITLE
}

fn person(left: &str, right: &str) -> bool {
    let alone = |left: &[String], right: &[String]| {
        let joined = |word: &String| JOINED.contains(&word.as_str());
        let extra = left.len().abs_diff(right.len());
        extra == 0 || extra == 1 && !left.iter().chain(right).any(joined)
    };
    let others = spellings(right);
    let mut names = spellings(left).into_iter();
    names.any(|name| {
        let mut others = others.iter();
        others.any(|other| alone(&name, other) && same_name(&name, other))
    })
}

fn credit(left: &str, right: &str) -> bool {
    same_name(&words(left), &words(right))
}

fn spellings(text: &str) -> Vec<Vec<String>> {
    let parts = text.split(['(', ')']);
    parts.chain([text]).map(words).collect()
}

fn same_name(left: &[String], right: &[String]) -> bool {
    let (short, mut long) = match left.len() <= right.len() {
        true => (left, right.to_vec()),
        false => (right, left.to_vec()),
    };
    if short.is_empty() || short.len() < long.len().min(2) {
        return false;
    }
    short.iter().all(|word| {
        let found = long.iter().position(|other| same_word(word, other));
        found.map(|place| long.remove(place)).is_some()
    })
}

fn words(text: &str) -> Vec<String> {
    let latin = latin(text).replace('&', " and ");
    let words = latin.split(|character: char| !character.is_alphanumeric());
    let words = words.filter(|word| !word.is_empty());
    let mut words: Vec<String> = words.map(String::from).collect();
    words.sort_by_key(|word| std::cmp::Reverse(word.len()));
    words
}

fn same_word(left: &str, right: &str) -> bool {
    let initial = |short: &str, long: &str| short.len() == 1 && long.starts_with(short);
    left == right
        || initial(left, right)
        || initial(right, left)
        || similarity(left, right) >= SAME_WORD
}

fn similarity(left: &str, right: &str) -> f64 {
    let pairs = |text: &str| {
        let characters: Vec<char> = text.chars().collect();
        let mut counts: HashMap<(char, char), usize> = HashMap::new();
        for pair in characters.windows(2) {
            *counts.entry((pair[0], pair[1])).or_default() += 1;
        }
        counts
    };
    let (left, right) = (pairs(left), pairs(right));
    let total: usize = left.values().chain(right.values()).sum();
    let shared: usize = left
        .iter()
        .map(|(pair, count)| right.get(pair).map_or(0, |other| *count.min(other)))
        .sum();
    match total {
        0 => 0.0,
        _ => (2 * shared) as f64 / total as f64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(kind: Kind, name: &str, names: &[&str], author: &str, born: u32) -> Target {
        Target {
            kind,
            id: 1,
            name: name.into(),
            names: names.iter().map(|name| name.to_string()).collect(),
            author: author.into(),
            authors: Vec::new(),
            born,
            language: "en".into(),
            links: Vec::new(),
        }
    }

    fn page(kind: Kind, facts: &[(&str, &str)]) -> Page {
        let mut entity = Entity::new(kind, "9", "https://example.org/9");
        for (field, value) in facts {
            entity.add(field, value, "");
        }
        Page {
            entities: vec![entity],
            links: Vec::new(),
        }
    }

    #[test]
    fn keeps_the_book_under_another_script_and_drops_its_predecessor() {
        let sequel = target(
            Kind::Book,
            "Пророк Стекла ; Дети Стекла",
            &["The Glass Prophet", "Пророк Стекла"],
            "Mira Holloway",
            0,
        );
        let first = [
            ("title", "The Glass"),
            ("alt_title", "Стекло"),
            ("author", "Mira Holloway"),
        ];
        assert!(!fits(&sequel, &page(Kind::Book, &first)));
        let right = [("title", "Пророк стекла"), ("author", "Мира Холлоуэй")];
        assert!(fits(&sequel, &page(Kind::Book, &right)));
        let edition = [("title", "The Glass Prophet: Deluxe Edition")];
        assert!(fits(&sequel, &page(Kind::Book, &edition)));
        let numbered = [("title", "The Glass Prophet 2")];
        assert!(!fits(&sequel, &page(Kind::Book, &numbered)));
        let other_author = [("title", "The Glass Prophet"), ("author", "Ola Brenn")];
        assert!(!fits(&sequel, &page(Kind::Book, &other_author)));
    }

    #[test]
    fn needs_the_same_person_by_name_birth_year_and_kind() {
        let author = target(Kind::Author, "Mira J. Holloway", &[], "", 1950);
        let same = [("name", "Мира Холлоуэй"), ("born", "1950-05-12")];
        assert!(fits(&author, &page(Kind::Author, &same)));
        let initials = [("name", "M. J. Holloway")];
        assert!(fits(&author, &page(Kind::Author, &initials)));
        let relative = [("name", "Tobias Holloway"), ("alt_name", "Holloway")];
        assert!(!fits(&author, &page(Kind::Author, &relative)));
        let namesake = [("name", "Mira Holloway"), ("born", "1932")];
        assert!(!fits(&author, &page(Kind::Author, &namesake)));
        let book = [("title", "Mira Holloway")];
        assert!(!fits(&author, &page(Kind::Book, &book)));
        assert!(fits(&author, &page(Kind::Author, &[("born", "1951")])));
    }

    #[test]
    fn drops_co_authors_reached_through_a_merged_author_record() {
        let author = target(
            Kind::Author,
            "Mārtiņš Holovejs",
            &["Martin Holloway"],
            "",
            1947,
        );
        let own = [("name", "Martin Holloway"), ("born", "1947-09-21")];
        assert!(fits(&author, &page(Kind::Author, &own)));
        let co_author = [("name", "Ola Brenn"), ("legal_name", "Brenn, Ola Margit")];
        assert!(!fits(&author, &page(Kind::Author, &co_author)));
        let translated = [("name", "Мартин Холлоуэй"), ("original_name", "Ola Brenn")];
        assert!(fits(&author, &page(Kind::Author, &translated)));
    }

    #[test]
    fn accepts_the_author_under_any_credited_spelling() {
        let mut book = target(Kind::Book, "Glass", &[], "Mārtiņš Holovejs", 0);
        let shown = [("title", "Glass (novel)"), ("author", "Edda Quill")];
        assert!(!fits(&book, &page(Kind::Book, &shown)));
        book.authors = vec!["Martin Holloway".into(), "Edda Quill".into()];
        assert!(fits(&book, &page(Kind::Book, &shown)));
        assert!(fits(&book, &page(Kind::Author, &[("name", "Edda Quill")])));
        let titled = [("title", "Glass"), ("author", "Prof. Dr. Edda Maria Quill")];
        assert!(fits(&book, &page(Kind::Book, &titled)));
    }

    #[test]
    fn needs_the_exact_title_when_the_author_is_transliterated() {
        let book = target(Kind::Book, "The Salt Road", &[], "Cormac McCreath", 0);
        let shown = |title| [("original_title", title), ("author", "Кормак Маккриф")];
        assert!(fits(&book, &page(Kind::Book, &shown("The Salt Road"))));
        assert!(!fits(&book, &page(Kind::Book, &shown("The Salt Roads"))));
        let latin = [("title", "The Salt Road"), ("author", "Ola Brenn")];
        assert!(!fits(&book, &page(Kind::Book, &latin)));
    }

    #[test]
    fn finds_a_title_behind_its_series_but_not_a_sibling() {
        let book = target(Kind::Book, "The Salt Road", &[], "", 0);
        for title in [
            "Diary of a Lamplighter: The Salt Road",
            "The Salt Road. Case 1",
        ] {
            assert!(fits(&book, &page(Kind::Book, &[("title", title)])));
        }
        let book = target(Kind::Book, "Lamplighter Diary: The Salt Road", &[], "", 0);
        let sibling = [("title", "Lamplighter Diary: The Tin Boat")];
        assert!(!fits(&book, &page(Kind::Book, &sibling)));
    }

    #[test]
    fn allows_a_wider_birth_year_only_for_a_single_link() {
        let mut author = target(Kind::Author, "Mira Holloway", &[], "", 1950);
        author.links = vec!["wikidata:Q900001".into()];
        let near = page(Kind::Author, &[("name", "Mira Holloway"), ("born", "1954")]);
        assert!(fits(&author, &near));
        author.links.push("wikidata:Q900002".into());
        assert!(!fits(&author, &near));
    }

    #[test]
    fn ignores_relatives_and_co_authors_inside_a_combined_name() {
        let names = [
            "M. Holloway",
            "Mira Holloway and Ola Brenn",
            "Holloway Mira Brenn Ola",
        ];
        let author = target(Kind::Author, "Mira Holloway", &names, "", 0);
        for other in ["Ola Brenn", "Tobias Holloway"] {
            assert!(!fits(&author, &page(Kind::Author, &[("name", other)])));
        }
        let both = [("name", "穆拉 (Holloway Mira)")];
        assert!(fits(&author, &page(Kind::Author, &both)));
    }
}
