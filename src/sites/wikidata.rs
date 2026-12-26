// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use super::fields::*;
use super::{Entity, Fact, Kind, Page, Site, Target, language_code, last_segment};
use super::{select, text};
use facts::{Edition, isbn13};
use scraper::{ElementRef, Html};

pub struct Wikidata;

const ROOT: &str = "https://www.wikidata.org/wiki";

const LINKS: [(&str, &str); 41] = [
    ("P2969", "goodreads-book"),
    ("P2963", "goodreads-author"),
    ("P8383", "goodreads-work"),
    ("P6947", "goodreads-series"),
    ("P1274", "isfdb-title"),
    ("P1233", "isfdb-author"),
    ("P1235", "isfdb-series"),
    ("P7439", "fantlab-work"),
    ("P7433", "fantlab-author"),
    ("P648", "openlibrary"),
    ("P1085", "librarything-work"),
    ("P7400", "librarything-author"),
    ("P214", "viaf"),
    ("P213", "isni"),
    ("P244", "loc"),
    ("P227", "gnd"),
    ("P268", "bnf"),
    ("P5331", "oclc-work"),
    ("P243", "oclc"),
    ("P269", "idref"),
    ("P906", "selibr"),
    ("P950", "bne"),
    ("P1006", "nta"),
    ("P1015", "bibsys"),
    ("P396", "sbn"),
    ("P409", "nla"),
    ("P349", "ndl"),
    ("P691", "nkc"),
    ("P7293", "nlp"),
    ("P1005", "ptbnp"),
    ("P3348", "nlg"),
    ("P8189", "j9u"),
    ("P10832", "worldcat-entity"),
    ("P1144", "lccn"),
    ("P675", "google-books"),
    ("P5749", "asin"),
    ("P1938", "gutenberg-author"),
    ("P2034", "gutenberg-ebook"),
    ("P1417", "britannica"),
    ("P646", "freebase"),
    ("P2671", "google-kg"),
];

const FIELDS: [(&str, &str); 47] = [
    ("P1476", TITLE),
    ("P1680", SUBTITLE),
    ("P1559", ORIGINAL_NAME),
    ("P1449", ALT_NAME),
    ("P742", PSEUDONYM),
    ("P1477", LEGAL_NAME),
    ("P50", AUTHOR),
    ("P655", TRANSLATOR),
    ("P110", ILLUSTRATOR),
    ("P98", EDITOR),
    ("P123", PUBLISHER),
    ("P1104", PAGES),
    ("P212", ISBN13),
    ("P957", ISBN10),
    ("P437", FORMAT),
    ("P7937", FORM),
    ("P136", GENRE),
    ("P921", SUBJECT),
    ("P179", SERIES),
    ("P155", FOLLOWS),
    ("P156", FOLLOWED_BY),
    ("P144", BASED_ON),
    ("P629", WORK),
    ("P407", LANGUAGE),
    ("P1412", LANGUAGE),
    ("P364", ORIGINAL_LANGUAGE),
    ("P495", COUNTRY),
    ("P840", SETTING),
    ("P2408", PERIOD),
    ("P674", CHARACTER),
    ("P2360", AUDIENCE),
    ("P569", BORN),
    ("P570", DIED),
    ("P19", BIRTHPLACE),
    ("P20", DEATHPLACE),
    ("P27", NATIONALITY),
    ("P21", GENDER),
    ("P106", OCCUPATION),
    ("P737", INFLUENCE),
    ("P800", NOTABLE_WORK),
    ("P856", WEBSITE),
    ("P527", PART),
    ("P2635", WORKS_COUNT),
    ("P577", FIRST_PUBLISHED),
    ("P18", COVER),
    ("P166", AWARD),
    ("P1411", AWARD),
];

const SERIES_CLASSES: [&str; 4] = ["Q277759", "Q1667921", "Q7725310", "Q13593966"];

const ROLES: [(&str, &str); 3] = [
    ("P50", "wikidata-author"),
    ("P179", "wikidata-series"),
    ("P747", "wikidata-edition"),
];

const EDITIONS: usize = 10;

struct Snak {
    property: String,
    value: String,
    item: String,
    language: String,
}

struct Statement {
    main: Snak,
    qualifiers: Vec<Snak>,
}

impl Statement {
    fn qualifier(&self, property: &str) -> String {
        let found = self
            .qualifiers
            .iter()
            .find(|snak| snak.property == property);
        found.map(|snak| snak.value.clone()).unwrap_or_default()
    }
}

impl Site for Wikidata {
    fn name(&self) -> &'static str {
        "wikidata"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let role = match target.kind {
            Kind::Author => "#author",
            _ => "",
        };
        let own = target
            .link_ids("wikidata")
            .map(|item| format!("{ROOT}/{item}{role}"));
        let roles = ROLES.iter().flat_map(|(_, prefix)| {
            let role = prefix.trim_start_matches("wikidata-");
            let items = target
                .link_ids(prefix)
                .map(move |item| format!("{ROOT}/{item}#{role}"));
            let limit = if role == "edition" {
                EDITIONS
            } else {
                usize::MAX
            };
            items.take(limit)
        });
        let urls = own.chain(roles);
        urls.filter(|url| url[ROOT.len() + 1..].starts_with('Q'))
            .collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let (address, role) = url.split_once('#').unwrap_or((url, ""));
        let document = Html::parse_document(body);
        let root = document.root_element();
        let mut entity = Entity::new(Kind::Book, &last_segment(address), address);
        let statements = statements(root);
        entity.kind = kind(&statements, role);
        terms(root, &mut entity);
        for link in select(root, ".wikibase-sitelinkview-page a[hreflang]") {
            let language = link.value().attr("hreflang").unwrap_or_default();
            if super::is_language(language) {
                entity.add(WIKIPEDIA, &text(link), language);
            }
        }
        let edition = statements
            .iter()
            .any(|statement| statement.main.property == "P629");
        let editions = statements
            .iter()
            .filter(|statement| statement.main.property == "P747");
        entity.add(EDITIONS_COUNT, &editions.count().to_string(), "");
        let mut links = Vec::new();
        for statement in &statements {
            add(&mut entity, statement, edition);
            links.extend(link(statement));
        }
        entity
            .facts
            .retain(|fact| fact.field != EDITIONS_COUNT || fact.value != "0");
        drop_retro_twins(&mut entity.facts);
        for link in links.iter().filter(|link| !link.starts_with("wikidata-")) {
            entity.add(LINK, link, "");
        }
        if role == "edition" {
            entity.facts = edition_facts(&entity);
        }
        Page {
            entities: vec![entity],
            links,
        }
    }
}

fn drop_retro_twins(facts: &mut Vec<Fact>) {
    let awards = facts.iter().filter(|fact| fact.field == AWARD);
    let retro: Vec<(String, String)> = awards
        .filter_map(|fact| {
            Some((
                fact.value.strip_prefix("Retro ")?.into(),
                fact.detail.clone(),
            ))
        })
        .collect();
    facts.retain(|fact| {
        let twin = (fact.value.clone(), fact.detail.clone());
        fact.field != AWARD || !retro.contains(&twin)
    });
}

fn edition_facts(entity: &Entity) -> Vec<Fact> {
    let first = |field: &str| {
        let found = entity.facts.iter().find(|fact| fact.field == field);
        found.map(|fact| fact.value.clone()).unwrap_or_default()
    };
    let isbn = [ISBN13, ISBN10]
        .iter()
        .find_map(|field| isbn13(&first(field)));
    let edition = Edition {
        id: isbn.unwrap_or_else(|| entity.id.clone()),
        language: language_code(&first(LANGUAGE)).into(),
        published: first(PUBLISHED),
        publisher: first(PUBLISHER),
        format: first(FORMAT),
        pages: first(PAGES),
        title: first(TITLE),
    };
    let mut edition_only = Entity::new(Kind::Book, &entity.id, &entity.url);
    edition_only.add(EDITION, &edition.id, &edition.detail());
    let kept = [ISBN13, ISBN10, LINK];
    let kept = entity
        .facts
        .iter()
        .filter(|fact| kept.contains(&fact.field.as_str()));
    edition_only.facts.extend(kept.cloned());
    edition_only.facts
}

fn kind(statements: &[Statement], role: &str) -> Kind {
    let classes = statements
        .iter()
        .filter(|statement| statement.main.property == "P31");
    let classes: Vec<&str> = classes
        .map(|statement| statement.main.item.as_str())
        .collect();
    if classes.contains(&"Q5") {
        return Kind::Author;
    }
    if classes.iter().any(|class| SERIES_CLASSES.contains(class)) {
        return Kind::Series;
    }
    let written = statements
        .iter()
        .any(|statement| statement.main.property == "P50");
    match role {
        "author" if !written => Kind::Author,
        "series" => Kind::Series,
        _ => Kind::Book,
    }
}

fn terms(root: ElementRef, entity: &mut Entity) {
    let (label, alias) = match entity.kind {
        Kind::Author => (NAME, ALT_NAME),
        _ => (TITLE, ALT_TITLE),
    };
    for language in select(root, "tr.wikibase-entitytermsforlanguageview") {
        let code = select(language, "[lang]")
            .first()
            .and_then(|found| found.attr("lang"));
        let code = code.unwrap_or_default();
        for found in select(language, ".wikibase-labelview:not(.wb-empty) span") {
            entity.add(label, &text(found), code);
        }
        for found in select(language, ".wikibase-descriptionview:not(.wb-empty) span") {
            entity.add(DESCRIPTION, &text(found), code);
        }
        for found in select(language, ".wikibase-aliasesview-list-item") {
            entity.add(alias, &text(found), code);
        }
    }
}

fn link(statement: &Statement) -> Option<String> {
    let snak = &statement.main;
    let role = ROLES
        .iter()
        .find(|(property, _)| *property == snak.property);
    if let Some((_, prefix)) = role.filter(|_| !snak.item.is_empty()) {
        return Some(format!("{prefix}:{}", snak.item));
    }
    let mut known = LINKS.iter().chain(&super::IDS);
    let (_, prefix) = known.find(|(known, _)| *known == snak.property)?;
    (!snak.value.is_empty()).then(|| format!("{prefix}:{}", snak.value))
}

fn add(entity: &mut Entity, statement: &Statement, edition: bool) {
    let snak = &statement.main;
    let detail = if snak.language.is_empty() {
        &snak.item
    } else {
        &snak.language
    };
    match snak.property.as_str() {
        "P577" if edition => entity.add(PUBLISHED, &date(&snak.value), ""),
        "P577" => entity.add(FIRST_PUBLISHED, &date(&snak.value), ""),
        "P569" | "P570" => entity.add(field(&snak.property), &date(&snak.value), ""),
        "P2635" if entity.kind != Kind::Series => {}
        "P1104" | "P2635" => entity.add(field(&snak.property), &number(&snak.value), ""),
        "P21" => entity.add(GENDER, &snak.value.to_lowercase(), ""),
        "P212" | "P957" => {
            let (field, digits) = isbn(&snak.value);
            entity.add(field, &digits, "");
        }
        "P18" => entity.add(image_field(entity.kind), &commons(&snak.value), ""),
        "P166" | "P1411" => {
            let year = date(&statement.qualifier("P585"));
            let year = year.get(..4).unwrap_or_default();
            let category = statement.qualifier("P805");
            let detail = award(snak.property == "P166", year, &category);
            entity.add(AWARD, &snak.value, &detail);
        }
        "P179" => {
            entity.add(SERIES, &snak.value, &snak.item);
            let position = statement.qualifier("P1545");
            entity.add(SERIES_POSITION, &position, &snak.item);
        }
        property => entity.add(field(property), &snak.value, detail),
    }
}

fn field(property: &str) -> &'static str {
    let found = FIELDS.iter().find(|(known, _)| *known == property);
    found.map_or("", |(_, field)| field)
}

fn image_field(kind: Kind) -> &'static str {
    match kind {
        Kind::Author => IMAGE,
        _ => COVER,
    }
}

fn commons(file: &str) -> String {
    let file = file.replace(' ', "_");
    format!("https://commons.wikimedia.org/wiki/Special:FilePath/{file}")
}

fn statements(root: ElementRef) -> Vec<Statement> {
    let mut found = Vec::new();
    for group in select(root, "div.wikibase-statementgroupview[id]") {
        let property = group.value().id().unwrap_or_default();
        let wanted = ["P31", "P747"].contains(&property) || !field(property).is_empty();
        if !wanted && !LINKS.iter().any(|(link, _)| *link == property) {
            continue;
        }
        for view in select(group, ".wikibase-statementview") {
            if view.value().classes().any(|class| class == "wb-deprecated") {
                continue;
            }
            let main = select(
                view,
                ".wikibase-statementview-mainsnak .wikibase-snakview-value",
            );
            let Some(main) = main.first() else { continue };
            found.push(Statement {
                main: snak(property, *main),
                qualifiers: qualifiers(view),
            });
        }
    }
    found
}

fn qualifiers(view: ElementRef) -> Vec<Snak> {
    let mut found = Vec::new();
    let lists = select(
        view,
        ".wikibase-statementview-qualifiers .wikibase-snaklistview",
    );
    for list in lists {
        let property = select(list, "a[title^='Property:']");
        let Some(property) = property.first().and_then(|link| link.attr("title")) else {
            continue;
        };
        let property = property.trim_start_matches("Property:");
        for value in select(list, ".wikibase-snakview-value") {
            found.push(snak(property, value));
        }
    }
    found
}

fn snak(property: &str, value: ElementRef) -> Snak {
    let item = select(value, "a[href^='/wiki/Q']")
        .first()
        .and_then(|link| link.attr("href"));
    let item = item.unwrap_or_default().trim_start_matches("/wiki/");
    let monolingual = select(value, ".wb-monolingualtext-value[lang]");
    let file = select(value, "a[href*='/wiki/File:']");
    let file = file
        .first()
        .and_then(|link| link.attr("href")?.split_once("File:"));
    let (shown, language) = match (monolingual.first(), file) {
        (Some(found), _) => (text(*found), found.attr("lang").unwrap_or_default()),
        (None, Some((_, name))) => (name.to_string(), ""),
        (None, None) => (text(value), ""),
    };
    let shown = shown
        .trim_end_matches("Gregorian")
        .trim_end_matches("Julian")
        .trim();
    let unnamed = !item.is_empty() && shown == item;
    Snak {
        property: property.into(),
        value: if unnamed { "" } else { shown }.into(),
        item: item.into(),
        language: language.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: &str = "wikibase-statementview-mainsnak";
    const VALUE: &str = "wikibase-snakview-value";

    fn qualifier(property: &str, value: &str) -> String {
        format!(
            r#"<div class="wikibase-snaklistview">
            <a title="Property:{property}" href="/wiki/Property:{property}">x</a>
            <div class="{VALUE}">{value}</div></div>"#
        )
    }

    fn group(property: &str, inner: &str, qualifiers: &str) -> String {
        format!(
            r#"<div class="wikibase-statementgroupview" id="{property}">
            <div class="wikibase-statementview wb-normal">
            <div class="{MAIN}"><div class="{VALUE}">{inner}</div></div>
            <div class="wikibase-statementview-qualifiers">{qualifiers}</div>
            </div></div>"#
        )
    }

    fn page() -> String {
        let groups = [
            group("P31", r#"<a href="/wiki/Q7725634">literary work</a>"#, ""),
            group("P50", r#"<a href="/wiki/Q900002">Mira Holloway</a>"#, ""),
            group("P577", "3 March 1987<sup>Gregorian</sup>", ""),
            group("P1104", "320", ""),
            group("P18", r#"<a href="/wiki/File:Glass_Orchard.jpg">x</a>"#, ""),
            group(
                "P1476",
                r#"<span class="wb-monolingualtext-value" lang="en">Glass</span>
                <span>(English)</span>"#,
                "",
            ),
            group(
                "P179",
                r#"<a href="/wiki/Q900003">Orchards</a>"#,
                &qualifier("P1545", "2"),
            ),
            group(
                "P166",
                r#"<a href="/wiki/Q900004">Lantern Prize</a>"#,
                &qualifier("P585", "1988"),
            ),
            group("P166", r#"<a href="/wiki/Q900006">Q900006</a>"#, ""),
            group(
                "P2969",
                r#"<a class="wb-external-id" href="/x">5150</a>"#,
                "",
            ),
        ];
        format!(
            r#"<table><tr class="wikibase-entitytermsforlanguageview">
            <td><div class="wikibase-labelview" lang="en"><span>The Glass Orchard</span>
            </div></td><td><div class="wikibase-descriptionview"><span>novel</span></div>
            <div class="wikibase-labelview wb-empty"><span>No label</span></div></td>
            <td><ul lang="en"><li class="wikibase-aliasesview-list-item">Orchard</li>
            </ul></td></tr></table>
            <span class="wikibase-sitelinkview-page" lang="de">
            <a hreflang="de" href="/x">Der gläserne Garten</a></span>
            {}"#,
            groups.concat()
        )
    }

    #[test]
    fn reads_statements_qualifiers_and_links() {
        let page = Wikidata.parse("https://www.wikidata.org/wiki/Q900001", &page());
        let book = &page.entities[0];
        assert_eq!((book.kind, book.id.as_str()), (Kind::Book, "Q900001"));
        assert!(book.has("author", "Mira Holloway", "Q900002"));
        assert!(book.has("first_published", "1987-03-03", ""));
        assert!(book.has("pages", "320", ""));
        let cover =
            "https://commons.wikimedia.org/wiki/Special:FilePath/Glass_Orchard.jpg";
        assert!(book.has("cover", cover, ""));
        assert!(!book.facts.iter().any(|fact| fact.value == "No label"));
        assert!(book.has("title", "Glass", "en"));
        assert!(book.has("alt_title", "Orchard", "en"));
        assert!(book.has("description", "novel", "en"));
        assert!(book.has("wikipedia", "Der gläserne Garten", "de"));
        assert!(book.has("series", "Orchards", "Q900003"));
        assert!(book.has("series_position", "2", "Q900003"));
        assert!(book.has("award", "Lantern Prize", "won 1988"));
        assert!(!book.facts.iter().any(|fact| fact.value == "Q900006"));
        assert_eq!(
            page.links,
            [
                "wikidata-author:Q900002",
                "wikidata-series:Q900003",
                "award:Lantern Prize",
                "goodreads-book:5150"
            ]
        );
        assert!(book.has("link", "goodreads-book:5150", ""));
        assert!(
            !book
                .facts
                .iter()
                .any(|fact| fact.value.starts_with("wikidata"))
        );
    }

    #[test]
    fn takes_the_kind_from_the_link_that_led_to_an_unclassified_item() {
        let html = group("P31", r#"<a href="/wiki/Q900009">trilogy</a>"#, "")
            + &group("P50", r#"<a href="/wiki/Q900002">Mira Holloway</a>"#, "");
        let url = format!("{ROOT}/Q900003#series");
        let page = Wikidata.parse(&url, &html);
        assert_eq!(page.entities[0].kind, Kind::Series);
        assert_eq!(page.entities[0].url, format!("{ROOT}/Q900003"));
        let book = Wikidata.parse(&format!("{ROOT}/Q900005#author"), &html);
        assert_eq!(book.entities[0].kind, Kind::Book);
        let html = group("P31", r#"<a href="/wiki/Q900009">shared name</a>"#, "");
        let pseudonym = Wikidata.parse(&format!("{ROOT}/Q900005#author"), &html);
        assert_eq!(pseudonym.entities[0].kind, Kind::Author);
        let plain = Wikidata.parse(&format!("{ROOT}/Q900001"), &html);
        assert_eq!(plain.entities[0].kind, Kind::Book);
    }

    #[test]
    fn keeps_only_edition_facts_of_edition_items() {
        let html = group(
            "P629",
            r#"<a href="/wiki/Q900001">The Glass Orchard</a>"#,
            "",
        ) + &group("P212", "978-0-306-40615-7", "")
            + &group("P407", r#"<a href="/wiki/Q1860">English</a>"#, "")
            + &group("P577", "1990", "")
            + &group("P123", r#"<a href="/wiki/Q900007">Northmark House</a>"#, "")
            + &group("P136", r#"<a href="/wiki/Q900008">fantasy</a>"#, "");
        let page = Wikidata.parse(&format!("{ROOT}/Q900006#edition"), &html);
        let edition = &page.entities[0];
        assert!(edition.has("edition", "9780306406157", "en|1990|Northmark House"));
        assert!(edition.has("isbn13", "9780306406157", ""));
        assert!(!edition.facts.iter().any(|fact| fact.field == "genre"));
        let target = Target {
            kind: Kind::Book,
            id: 1,
            name: String::new(),
            names: Vec::new(),
            author: String::new(),
            authors: Vec::new(),
            born: 0,
            language: "en".into(),
            links: (0..12)
                .map(|number| format!("wikidata-edition:Q{number}"))
                .collect(),
        };
        assert_eq!(Wikidata.urls(&target).len(), EDITIONS);
    }

    #[test]
    fn keeps_only_the_retro_award_when_both_are_stated() {
        let award = |name: &str| {
            let link = format!(r#"<a href="/wiki/Q900004">{name}</a>"#);
            group("P166", &link, &qualifier("P585", "1996"))
        };
        let html = award("Lantern Prize for Best Novella")
            + &award("Retro Lantern Prize for Best Novella")
            + &group("P1411", r#"<a href="/wiki/Q900005">Lantern Prize</a>"#, "");
        let page = Wikidata.parse(&format!("{ROOT}/Q900001"), &html);
        let book = &page.entities[0];
        let awards: Vec<&str> = book
            .facts
            .iter()
            .filter(|fact| fact.field == "award")
            .map(|fact| fact.value.as_str())
            .collect();
        assert_eq!(
            awards,
            ["Retro Lantern Prize for Best Novella", "Lantern Prize"]
        );
    }

    #[test]
    fn detects_authors() {
        let html = group("P31", r#"<a href="/wiki/Q5">human</a>"#, "")
            + &group("P569", "12 May 1950", "")
            + &group("P21", r#"<a href="/wiki/Q6581072">female</a>"#, "");
        let page = Wikidata.parse("https://www.wikidata.org/wiki/Q900002", &html);
        let author = &page.entities[0];
        assert_eq!(author.kind, Kind::Author);
        assert!(author.has("born", "1950-05-12", ""));
        assert!(author.has("gender", "female", ""));
    }
}
