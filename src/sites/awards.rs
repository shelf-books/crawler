use super::{Entity, Kind, Page, Site, Target, clean, first_text, select, text, year_in};
use scraper::{ElementRef, Html};

pub struct Awards;

#[derive(Debug, Default, PartialEq)]
struct Entry {
    title: String,
    author: String,
    result: String,
    year: String,
    category: String,
}

struct List {
    award: &'static str,
    url: &'static str,
    pages: (i64, i64),
    language: &'static str,
    kind: Kind,
    read: fn(ElementRef) -> Vec<Entry>,
}

const fn sfadb(award: &'static str, url: &'static str) -> List {
    List {
        award,
        url,
        pages: (0, 0),
        language: "en",
        kind: Kind::Book,
        read: nominees,
    }
}

const fn dagger(award: &'static str, url: &'static str, last: i64) -> List {
    List {
        award,
        url,
        pages: (1, last),
        language: "en",
        kind: Kind::Book,
        read: daggers,
    }
}

const NATIONAL: &str =
    "https://www.nationalbook.org/awards-prizes/national-book-awards-{n}/?cat=fiction";
const SFADB: &str = "https://www.sfadb.com/";
const CWA: &str =
    "https://thecwa.co.uk/past-winners/page/{n}/?past_winners_awards%5B0%5D=";

const LISTS: [List; 30] = [
    sfadb("Hugo Award", "Hugo_Awards_All_Nominees"),
    sfadb("Nebula Award", "Nebula_Awards_All_Nominees"),
    sfadb("Locus Award", "Locus_Awards_All_Nominees"),
    sfadb("World Fantasy Award", "World_Fantasy_Awards_All_Nominees"),
    sfadb(
        "Arthur C. Clarke Award",
        "Arthur_C_Clarke_Award_All_Nominees",
    ),
    sfadb("Bram Stoker Award", "Bram_Stoker_Awards_All_Nominees"),
    sfadb("Philip K. Dick Award", "Philip_K_Dick_Award_All_Nominees"),
    sfadb(
        "British Science Fiction",
        "British_SF_Association_Awards_All_Nominees",
    ),
    sfadb("BSFA Award", "British_SF_Association_Awards_All_Nominees"),
    sfadb("Mythopoeic", "Mythopoeic_Awards_All_Nominees"),
    sfadb(
        "Shirley Jackson Award",
        "Shirley_Jackson_Awards_All_Nominees",
    ),
    sfadb(
        "Theodore Sturgeon",
        "Theodore_Sturgeon_Memorial_Award_All_Nominees",
    ),
    sfadb("Prometheus Award", "Prometheus_Awards_All_Nominees"),
    sfadb("Sidewise Award", "Sidewise_Awards_All_Nominees"),
    sfadb(
        "British Fantasy Award",
        "British_Fantasy_Awards_All_Nominees",
    ),
    sfadb("Ditmar Award", "Ditmar_Awards_All_Nominees"),
    sfadb("Aurealis Award", "Aurealis_Awards_All_Nominees"),
    List {
        award: "National Book Award",
        url: NATIONAL,
        pages: (1987, 0),
        language: "en",
        kind: Kind::Book,
        read: national_book,
    },
    List {
        award: "National Book Critics Circle Award",
        url: "https://www.bookcritics.org/past-awards/{n}/",
        pages: (1985, 0),
        language: "en",
        kind: Kind::Book,
        read: critics_circle,
    },
    List {
        award: "Carnegie Medal",
        url: "https://carnegies.co.uk/archive/writing-winners/",
        pages: (0, 0),
        language: "en",
        kind: Kind::Book,
        read: carnegie,
    },
    List {
        award: "Carnegie Medal",
        url: "https://carnegies.co.uk/archive/illustration-winners/",
        pages: (0, 0),
        language: "en",
        kind: Kind::Book,
        read: carnegie,
    },
    dagger("Gold Dagger", "gold", 16),
    dagger("Steel Dagger", "ian-fleming-steel", 8),
    dagger("International Dagger", "international", 8),
    dagger("Historical Dagger", "historical", 8),
    dagger("New Blood Dagger", "john-creasey", 8),
    List {
        award: "Deutscher Buchpreis",
        url: "https://www.deutscher-buchpreis.de/archiv/jahr/{n}/",
        pages: (2005, 0),
        language: "de",
        kind: Kind::Book,
        read: buchpreis,
    },
    List {
        award: "Nobel Prize in Literature",
        url: "https://www.nobelprize.org/prizes/lists/all-nobel-prizes-in-literature/",
        pages: (0, 0),
        language: "",
        kind: Kind::Author,
        read: nobel,
    },
    List {
        award: "",
        url: "https://www.bbc.co.uk/arts/bigread/top100.shtml",
        pages: (0, 0),
        language: "en",
        kind: Kind::Book,
        read: big_read,
    },
    List {
        award: "",
        url: "https://www.bbc.co.uk/arts/bigread/top100_2.shtml",
        pages: (0, 0),
        language: "en",
        kind: Kind::Book,
        read: big_read,
    },
];

impl Site for Awards {
    fn name(&self) -> &'static str {
        "awards"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let awards = target
            .link_ids("award")
            .chain(target.link_ids("nomination"));
        let awards: Vec<&str> = awards.collect();
        let known = target.link_ids("wikidata").next().is_some();
        let wanted = LISTS.iter().filter(|list| {
            let language = list.language.is_empty() || list.language == target.language;
            let award = match list.award {
                "" => known,
                award => awards.iter().any(|found| found.contains(award)),
            };
            list.kind == target.kind && language && award
        });
        let key = format!("#{}|{}", target.name, target.author);
        let pages = wanted.flat_map(|list| addresses(list).into_iter());
        let mut urls: Vec<String> = pages.map(|page| page + &key).collect();
        urls.dedup();
        urls
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let (address, key) = url.split_once('#').unwrap_or((url, ""));
        let (name, author) = key.split_once('|').unwrap_or((key, ""));
        let Some(list) = LISTS.iter().find(|list| matches(list, address)) else {
            return Page::default();
        };
        let document = Html::parse_document(body);
        let entries = (list.read)(document.root_element());
        let found = entries.into_iter().filter(|entry| {
            let (shown, by) = match list.kind {
                Kind::Author => (&entry.author, ""),
                _ => (&entry.title, author),
            };
            same(shown, name) && wrote(&entry.author, by)
        });
        let mut entities: Vec<Entity> = Vec::new();
        for entry in found {
            let next = entity(list, address, entry);
            match entities.iter_mut().find(|known| known.id == next.id) {
                Some(known) => next
                    .facts
                    .into_iter()
                    .for_each(|fact| known.add(&fact.field, &fact.value, &fact.detail)),
                None => entities.push(next),
            }
        }
        Page {
            entities,
            links: Vec::new(),
        }
    }
}

fn addresses(list: &List) -> Vec<String> {
    let url = match list.url {
        url if url.starts_with("http") => url.to_string(),
        url if url.ends_with("_All_Nominees") => format!("{SFADB}{url}"),
        url => format!("{CWA}{url}"),
    };
    let (first, last) = list.pages;
    if first == 0 {
        return vec![url];
    }
    let last = if last == 0 { current_year() } else { last };
    let numbers = first..=last;
    numbers
        .map(|number| url.replace("{n}", &number.to_string()))
        .collect()
}

fn matches(list: &List, address: &str) -> bool {
    addresses(list).iter().any(|page| page == address)
}

fn current_year() -> i64 {
    1970 + crate::fetch::now() / 31_556_952
}

fn normal(text: &str) -> String {
    let kept = text.chars().filter(|character| character.is_alphanumeric());
    kept.flat_map(char::to_lowercase).collect()
}

fn same(shown: &str, name: &str) -> bool {
    !name.is_empty() && normal(shown) == normal(name)
}

fn wrote(shown: &str, author: &str) -> bool {
    let family = author.split_whitespace().last().unwrap_or_default();
    normal(shown).contains(&normal(family))
}

fn entity(list: &List, address: &str, entry: Entry) -> Entity {
    let award = match list.award {
        "" => "BBC Big Read",
        award => award,
    };
    let id = match list.kind {
        Kind::Author => &entry.author,
        _ => &entry.title,
    };
    let mut entity = Entity::new(list.kind, id, address);
    entity.add("title", &entry.title, "");
    entity.add("author", &entry.author, "");
    let detail = clean(&format!("{} {}", entry.result, entry.year));
    entity.add("award", award, &detail);
    entity.add("award_category", &entry.category, award);
    entity
}

fn result(status: &str) -> &'static str {
    let status = status.to_lowercase();
    if status.contains("win") {
        return "won";
    }
    if ["short", "finalist", "honor"]
        .iter()
        .any(|word| status.contains(word))
    {
        return "shortlisted";
    }
    if status.contains("long") {
        return "longlisted";
    }
    "nominated"
}

fn cut<'a>(text: &'a str, markers: &[&str]) -> &'a str {
    let first = |rest: &'a str, marker: &&str| rest.split(*marker).next().unwrap_or(rest);
    markers.iter().fold(text, first)
}

fn entries(
    title: &str,
    author: &str,
    status: &str,
    year: &str,
    category: &str,
) -> Vec<Entry> {
    let title = clean(title);
    let title = cut(&title, &[" (", " ["]).trim_matches([' ', ',', '"', '“', '”', '(']);
    if title.is_empty() {
        return Vec::new();
    }
    let author = clean(author);
    let author = author.strip_prefix("by ").unwrap_or(&author);
    let author = cut(
        author,
        &[" (", " [", ", translated", " translated by", ", edited"],
    );
    let authors = author.split(" & ").flat_map(|part| part.split(" and "));
    let authors = authors.map(|name| name.trim_matches([' ', ',', ';', ':']));
    authors
        .filter(|name| !name.is_empty())
        .map(|name| Entry {
            title: title.into(),
            author: name.into(),
            result: status.into(),
            year: year.into(),
            category: clean(category),
        })
        .collect()
}

fn inverted(name: &str) -> String {
    match name.split(", ").collect::<Vec<_>>().as_slice() {
        [last, given] => format!("{given} {last}"),
        [last, given, suffix] => format!("{given} {last} {suffix}"),
        _ => name.into(),
    }
}

fn nominees(root: ElementRef) -> Vec<Entry> {
    let mut found = Vec::new();
    for block in select(root, ".nomineeblock") {
        let Some(name) = first_text(block, ".nominee a[href]") else {
            continue;
        };
        let author = inverted(&name);
        let mut year = String::new();
        for item in select(block, ".dateleftindent, .titlemid") {
            let line = text(item);
            let Some(title) = first_text(item, "b") else {
                year = year_in(&line);
                continue;
            };
            let parts: Vec<&str> = line.split('—').map(str::trim).collect();
            let category = if parts.len() > 2 { parts[1] } else { "" };
            let status = result(parts.last().unwrap_or(&""));
            found.extend(entries(&title, &author, status, &year, category));
        }
    }
    found
}

fn national_book(root: ElementRef) -> Vec<Entry> {
    let year = year_in(&first_text(root, "title").unwrap_or_default());
    let category = first_text(root, ".category-winner.is-active").unwrap_or_default();
    let groups = [
        (".winner-book-item", "h1", "h2", "won"),
        (".finalist-books figure", "h1", "h2", "shortlisted"),
        (".long-list figure", "figcaption", ".author", "longlisted"),
    ];
    let mut found = Vec::new();
    for (item, title, author, status) in groups {
        for book in select(root, item) {
            let title = first_text(book, title).unwrap_or_default();
            let author = first_text(book, author).unwrap_or_default();
            found.extend(entries(&title, &author, status, &year, &category));
        }
    }
    found
}

fn critics_circle(root: ElementRef) -> Vec<Entry> {
    let year = year_in(&first_text(root, "title").unwrap_or_default());
    let mut heading = String::new();
    let mut found = Vec::new();
    for item in select(root, ".entry-content h3, .entry-content li") {
        if item.value().name() == "h3" {
            heading = text(item);
            continue;
        }
        let status = item.value().attr("class").unwrap_or(&heading);
        let category = heading
            .trim_end_matches(" Winner")
            .trim_end_matches(" Finalists");
        let title = select(item, "em").into_iter().map(text).collect::<String>();
        let line = text(item);
        let author = line.split(',').next().unwrap_or_default();
        found.extend(entries(&title, author, result(status), &year, category));
    }
    found
}

fn lines(root: ElementRef, css: &str) -> Vec<(String, String, String)> {
    let mut found = Vec::new();
    for block in select(root, css) {
        for piece in block.inner_html().split("<br>") {
            let fragment = Html::parse_fragment(piece);
            let line = text(fragment.root_element());
            let bold = select(fragment.root_element(), "strong, b")
                .into_iter()
                .map(text);
            let title = bold.collect::<Vec<_>>().join(" ");
            let split = line.split_once(&title).filter(|_| !title.is_empty());
            let Some((before, after)) = split else {
                continue;
            };
            found.push((before.into(), title, after.into()));
        }
    }
    found
}

fn carnegie(root: ElementRef) -> Vec<Entry> {
    let found = lines(root, "p").into_iter().flat_map(|(before, title, _)| {
        let year = year_in(&before);
        let author = before.trim_start_matches(|character: char| {
            character.is_ascii_digit() || character == ' '
        });
        entries(&title, author, "won", &year, "")
    });
    found.collect()
}

fn big_read(root: ElementRef) -> Vec<Entry> {
    let found = lines(root, "div.whiteText").into_iter();
    let found = found.flat_map(|(before, title, after)| {
        let rank = before.trim().trim_end_matches('.').to_string();
        entries(&title, &after, "listed", "2003", &rank)
    });
    found.collect()
}

fn daggers(root: ElementRef) -> Vec<Entry> {
    let mut found = Vec::new();
    for article in select(root, "article") {
        let title = first_text(article, "h2");
        let details = select(article, "p").pop();
        let (Some(title), Some(details)) = (title, details) else {
            continue;
        };
        let parts: Vec<String> = details.text().map(clean).collect();
        let parts: Vec<&String> = parts.iter().filter(|part| !part.is_empty()).collect();
        let [author, category, outcome, ..] = parts.as_slice() else {
            continue;
        };
        let (year, status) = outcome.split_once(" | ").unwrap_or((outcome, ""));
        found.extend(entries(
            &title,
            author,
            result(status),
            &year_in(year),
            category,
        ));
    }
    found
}

fn buchpreis(root: ElementRef) -> Vec<Entry> {
    let year = year_in(&first_text(root, "h1").unwrap_or_default());
    let books: Vec<(String, String, String)> = select(root, "section[id^='book-']")
        .into_iter()
        .map(|book| {
            let id = format!("#{}", book.value().id().unwrap_or_default());
            let title = first_text(book, "h3").unwrap_or_default();
            let author =
                first_text(book, "a[href*='/archiv/autor/']").unwrap_or_default();
            (id, title, author)
        })
        .collect();
    let mut found = Vec::new();
    if let Some(winner) = first_text(root, ".row--intro__content h2") {
        let author = books
            .iter()
            .find(|book| book.1 == winner)
            .map(|book| book.2.as_str());
        found.extend(entries(
            &winner,
            author.unwrap_or_default(),
            "won",
            &year,
            "",
        ));
    }
    for (list, status) in [("#shortlist", "shortlisted"), ("#longlist", "longlisted")] {
        for link in select(root, &format!("{list} a[href^='#book-']")) {
            let href = link.value().attr("href").unwrap_or_default();
            let Some((_, title, author)) = books.iter().find(|book| book.0 == href)
            else {
                continue;
            };
            found.extend(entries(title, author, status, &year, ""));
        }
    }
    found
}

fn nobel(root: ElementRef) -> Vec<Entry> {
    let mut found = Vec::new();
    for card in select(root, ".card-prize") {
        let year = year_in(&first_text(card, "h3").unwrap_or_default());
        for laureate in select(card, ".card-prize--laureates--links a") {
            found.push(Entry {
                author: text(laureate),
                result: "won".into(),
                year: year.clone(),
                ..Entry::default()
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(kind: Kind, name: &str, author: &str, links: &[&str]) -> Target {
        Target {
            kind,
            id: 1,
            name: name.into(),
            author: author.into(),
            language: "en".into(),
            links: links.iter().map(|link| link.to_string()).collect(),
        }
    }

    fn parse(list: &str, key: &str, body: &str) -> Vec<Entity> {
        Awards.parse(&format!("{list}#{key}"), body).entities
    }

    #[test]
    fn plans_pages_only_for_known_awards() {
        let book = target(
            Kind::Book,
            "The Glass Orchard",
            "Mira Holloway",
            &["wikidata:Q900001", "award:Nebula Award for Best Novel"],
        );
        let urls = Awards.urls(&book);
        let nebula =
            format!("{SFADB}Nebula_Awards_All_Nominees#The Glass Orchard|Mira Holloway");
        assert!(urls.contains(&nebula));
        assert!(urls.iter().any(|url| url.contains("bigread")));
        assert!(!urls.iter().any(|url| url.contains("Hugo")));
        let unknown = target(Kind::Book, "The Glass Orchard", "Mira Holloway", &[]);
        assert!(Awards.urls(&unknown).is_empty());
    }

    #[test]
    fn keeps_only_the_target_entry() {
        let body = r#"<div class="nomineeblock"><div class="nominee">
            <a href="Mira_Holloway">Holloway, Mira</a></div>
            <div class="dateleftindent"><a>1988</a>: </div>
            <div class="titlemid"> <b>The Glass Orchard</b> &#0151; novel &#0151;
            <span class="win">winner</span></div>
            <div class="titlemid"> <b>Other Gardens</b> &#0151; novel &#0151;
            nomination</div></div>"#;
        let list = format!("{SFADB}Nebula_Awards_All_Nominees");
        let found = parse(&list, "The Glass Orchard|Mira Holloway", body);
        assert_eq!(found.len(), 1);
        assert!(found[0].has("award", "Nebula Award", "won 1988"));
        assert!(found[0].has("award_category", "novel", "Nebula Award"));
        assert!(parse(&list, "The Glass Orchard|Tom Reed", body).is_empty());
    }

    #[test]
    fn reads_laureates_for_authors() {
        let body = r#"<div class="card-prize">
            <h3><a>Nobel Prize in Literature 1990</a></h3>
            <div class="card-prize--laureates--links"><a>Mira Holloway</a></div></div>"#;
        let list = LISTS
            .iter()
            .find(|list| list.kind == Kind::Author)
            .unwrap()
            .url;
        let found = parse(list, "Mira Holloway|", body);
        assert_eq!(
            (found[0].kind, found[0].id.as_str()),
            (Kind::Author, "Mira Holloway")
        );
        assert!(found[0].has("award", "Nobel Prize in Literature", "won 1990"));
    }

    #[test]
    fn reads_the_other_layouts() {
        let root = |body: &str| Html::parse_document(body);
        let page = root(
            r#"<title>National Book Awards 1990</title>
            <div class="winner-book-item"><h1>The Glass Orchard</h1><h2>Mira Holloway</h2>
            </div>"#,
        );
        let found = national_book(page.root_element());
        assert_eq!(
            (found[0].result.as_str(), found[0].year.as_str()),
            ("won", "1990")
        );
        let page = root(
            "<p>2008 Mira Holloway, <strong><em>The Glass</em></strong> \
            <strong><em>Orchard</em></strong>, Tidewick<br>\
            2007 Tom Reed, <b>Lorn</b></p>",
        );
        let found = carnegie(page.root_element());
        assert_eq!(
            (found[0].title.as_str(), found[0].author.as_str()),
            ("The Glass Orchard", "Mira Holloway")
        );
        let page = root(
            "<article><h2>The Glass Orchard</h2><p> Mira Holloway<br>\
            Gold Dagger<br>1990 | Shortlisted<br>Tidewick<br></p></article>",
        );
        let found = daggers(page.root_element());
        assert_eq!(
            (found[0].result.as_str(), found[0].year.as_str()),
            ("shortlisted", "1990")
        );
        let page = root(
            r#"<div class="whiteText">7. <strong>The Glass Orchard</strong>,
            Mira Holloway<br>8. <b>Lorn</b>, Tom Reed and Ada Vale</div>"#,
        );
        let found = big_read(page.root_element());
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].category, "7");
        let page = root(
            r##"<h1>1990</h1><article class="row--intro__content">
            <h2>Der Glasgarten</h2></article><section id="shortlist">
            <a href="#book-4">x</a></section><section id="book-4"><h3>Der Glasgarten</h3>
            <a href="/archiv/autor/1-holloway/">Mira Holloway</a></section>"##,
        );
        let found = buchpreis(page.root_element());
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].result, "shortlisted");
        let list = LISTS.iter().find(|list| list.language == "de").unwrap();
        let address = list.url.replace("{n}", "2010");
        let found = parse(&address, "Der Glasgarten|Mira Holloway", &page.html());
        assert_eq!(found.len(), 1);
        assert!(found[0].has("award", "Deutscher Buchpreis", "shortlisted 1990"));
        let page = root(
            r#"<title>1990 - National Book Critics Circle</title>
            <div class="entry-content"><h3>Fiction Finalists</h3>
            <ul><li>Mira Holloway, <em>The Glass Orchard</em> (Tidewick)</li></ul>
            </div>"#,
        );
        let found = critics_circle(page.root_element());
        assert_eq!(
            (found[0].category.as_str(), found[0].result.as_str()),
            ("Fiction", "shortlisted")
        );
    }
}
