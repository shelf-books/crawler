use crate::sites::fields::*;
use crate::sites::{Entity, Kind, Page, Target};
use std::collections::HashMap;

const TITLES: [&str; 4] = [TITLE, ALT_TITLE, ORIGINAL_TITLE, WIKIPEDIA];
const NAMES: [&str; 5] = [NAME, ALT_NAME, ORIGINAL_NAME, LEGAL_NAME, WIKIPEDIA];
const SAME_TITLE: f64 = 0.8;
const SAME_WORD: f64 = 0.5;
const SUBTITLE: [char; 5] = [':', ';', '(', '[', '/'];

pub fn fits(target: &Target, page: &Page) -> bool {
    let Some(subject) = page.entities.first() else {
        return true;
    };
    match (target.kind, subject.kind) {
        (Kind::Author, Kind::Author) => same_person(target, subject),
        (Kind::Author, _) => false,
        (Kind::Book, Kind::Book) => same_book(target, subject),
        (Kind::Book, Kind::Author) => {
            any_match(&[&target.author], subject, &NAMES, person)
        }
        _ => true,
    }
}

fn same_book(target: &Target, book: &Entity) -> bool {
    let titles = known(target);
    any_match(&titles, book, &TITLES, title)
        && any_match(&[&target.author], book, &[AUTHOR], person)
}

fn same_person(target: &Target, author: &Entity) -> bool {
    let names = known(target);
    any_match(&names, author, &NAMES, person) && born_agrees(target.born, author)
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

fn born_agrees(born: u32, author: &Entity) -> bool {
    let years: Vec<u32> = values(author, &[BORN]).filter_map(year).collect();
    born == 0 || years.is_empty() || years.iter().any(|year| year.abs_diff(born) <= 1)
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
    let main = |text: &str| {
        let latin = latin(text);
        normal(latin.split(SUBTITLE).next().unwrap_or_default())
    };
    let (left, right) = (main(left), main(right));
    let digits = |text: &str| {
        text.chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
    };
    if left.is_empty() || digits(&left) != digits(&right) {
        return false;
    }
    left == right || similarity(&left, &right) >= SAME_TITLE
}

fn person(left: &str, right: &str) -> bool {
    let words = |text: &str| -> Vec<String> {
        let latin = latin(text);
        let words = latin.split(|character: char| !character.is_alphanumeric());
        words
            .filter(|word| !word.is_empty())
            .map(String::from)
            .collect()
    };
    let (left, right) = (words(left), words(right));
    let (short, long) = match left.len() <= right.len() {
        true => (left, right),
        false => (right, left),
    };
    if short.is_empty() || short.len() < long.len().min(2) {
        return false;
    }
    short
        .iter()
        .all(|word| long.iter().any(|other| same_word(word, other)))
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
}
