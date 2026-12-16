use super::{Entity, Kind, Page, Site, Target, clean, first_text, language_code};
use super::{query_id, select, text, year_in};
use scraper::{ElementRef, Html};

pub struct Isfdb;

const ROOT: &str = "https://www.isfdb.org/cgi-bin";

struct Field<'a> {
    label: String,
    value: String,
    elements: Vec<ElementRef<'a>>,
}

impl Site for Isfdb {
    fn name(&self) -> &'static str {
        "isfdb"
    }

    fn urls(&self, target: &Target) -> Vec<String> {
        let (prefix, script) = match target.kind {
            Kind::Book => ("isfdb-title", "title"),
            _ => ("isfdb-author", "ea"),
        };
        let ids = target.link_ids(prefix);
        ids.map(|id| format!("{ROOT}/{script}.cgi?{id}")).collect()
    }

    fn parse(&self, url: &str, body: &str) -> Page {
        let document = Html::parse_document(body);
        let entities = match url.contains("/ea.cgi") {
            true => vec![author(url, &document)],
            false => title(url, &document),
        };
        Page {
            entities,
            links: Vec::new(),
        }
    }
}

fn ends_field(element: ElementRef) -> bool {
    ["b", "br", "li"].contains(&element.value().name())
        || element.value().classes().any(|class| class == "notes")
}

fn fields(document: &Html) -> Vec<Field<'_>> {
    let boxes = select(document.root_element(), "div.ContentBox");
    let Some(content) = boxes.first() else {
        return Vec::new();
    };
    let mut fields = Vec::new();
    for label in select(*content, "b") {
        let mut value = String::new();
        let mut elements = Vec::new();
        for node in label.next_siblings() {
            let Some(element) = ElementRef::wrap(node) else {
                value.push_str(node.value().as_text().map_or("", |text| text));
                continue;
            };
            if ends_field(element) {
                break;
            }
            value.extend(element.text());
            elements.push(element);
        }
        let label = text(label).trim_end_matches(':').to_string();
        fields.push(Field {
            label,
            value: clean(&value),
            elements,
        });
    }
    fields
}

fn linked_id(element: ElementRef) -> String {
    let link = select(element, "a").into_iter().chain([element]);
    let href = link.filter_map(|link| link.value().attr("href")).next();
    href.map(query_id).unwrap_or_default()
}

fn title(url: &str, document: &Html) -> Vec<Entity> {
    let mut book = Entity::new(Kind::Book, &query_id(url), url);
    let mut entities = Vec::new();
    for field in fields(document) {
        let value = field.value.as_str();
        match field.label.as_str() {
            "Title" => book.add("title", value, ""),
            "Date" => book.add("first_published", value, ""),
            "Type" => book.add("form", &value.to_lowercase(), ""),
            "Language" => book.add("language", language_code(value), ""),
            "Length" => book.add("length", value, ""),
            "Author" | "Authors" => {
                for link in &field.elements {
                    book.add("author", &text(*link), &linked_id(*link));
                }
            }
            "Series" => {
                let id = field.elements.first().map(|link| linked_id(*link));
                let id = id.unwrap_or_default();
                let url = format!("{ROOT}/pe.cgi?{id}");
                let mut series = Entity::new(Kind::Series, &id, &url);
                series.add("title", value, "");
                entities.push(series);
                book.add("series", value, &id);
            }
            "Series Number" => book.add("series_position", value, ""),
            "Current Tags" => tags(value, &mut book),
            _ => {}
        }
    }
    translations(document, &mut book);
    awards(document, &mut book);
    entities.insert(0, book);
    entities
}

fn tags(value: &str, book: &mut Entity) {
    for tag in value.split("),") {
        let Some((name, count)) = tag.rsplit_once(" (") else {
            continue;
        };
        let count: u32 = count.trim_end_matches(')').trim().parse().unwrap_or(0);
        if count >= 2 {
            book.add("tag", name, &count.to_string());
        }
    }
}

fn translations(document: &Html, book: &mut Entity) {
    for table in select(document.root_element(), "table.variantscolumn") {
        if !select(table, "th")
            .iter()
            .any(|header| text(*header) == "Language")
        {
            continue;
        }
        for row in select(table, "tr") {
            let cells = select(row, "td");
            let [year, language, title] = cells.as_slice() else {
                continue;
            };
            let code = language_code(&text(*language));
            let name = first_text(*title, "a").unwrap_or_else(|| text(*title));
            let year = year_in(&text(*year));
            book.add("translated_title", &name, &format!("{code} {year}"));
        }
    }
}

fn awards(document: &Html, book: &mut Entity) {
    let boxes = select(document.root_element(), "div.ContentBox");
    let found = boxes
        .into_iter()
        .find(|content| first_text(*content, "h3").as_deref() == Some("Awards"));
    let Some(awards) = found else { return };
    for row in select(awards, "tr") {
        let cells = select(row, "td");
        let [place, award, ..] = cells.as_slice() else {
            continue;
        };
        let place = first_text(*place, "a").unwrap_or_default();
        let award = first_text(*award, "a").unwrap_or_default();
        let Some((year, name)) = award.split_once(' ') else {
            continue;
        };
        let result = if place == "Win" || place == "1" {
            "won"
        } else {
            "nominated"
        };
        book.add("award", name, &format!("{result} {}", year_in(year)));
    }
}

fn author(url: &str, document: &Html) -> Entity {
    let mut author = Entity::new(Kind::Author, &query_id(url), url);
    for field in fields(document) {
        let value = field.value.as_str();
        match field.label.as_str() {
            "Author" => author.add("name", value, ""),
            "Legal Name" => author.add("legal_name", value, ""),
            "Birthplace" => author.add("birthplace", value, ""),
            "Birthdate" => author.add("born", value, ""),
            "Date of Death" => author.add("died", value, ""),
            "Language" => author.add("language", language_code(value), ""),
            "Webpages" => {
                for link in &field.elements {
                    author.add("link", link.value().attr("href").unwrap_or_default(), "");
                }
            }
            "Used These Alternate Names" => {
                for element in &field.elements {
                    author.add("pseudonym", &text(*element), &linked_id(*element));
                }
            }
            _ => {}
        }
    }
    author
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_title_page() {
        let html = r#"<div class="ContentBox"><ul>
            <li><b>Title:</b> The Glass Orchard
            <li><b>Author:</b> <a href="https://www.isfdb.org/cgi-bin/ea.cgi?901">Mira
              Holloway</a>
            <li><b>Date:</b> 1987-03-00
            <li><b>Type:</b> NOVEL
            <li><b>Series:</b> <a href="pe.cgi?55">Orchards</a>
            <li><b>Series Number:</b> 1
            <li><b>Current Tags:</b> fantasy (5), dull (1)
            </ul></div>
            <div class="ContentBox"><h3>Awards</h3><table><tr>
            <td><a href="/x">Win</a></td><td><a href="/x">1988 Lantern Prize</a></td>
            </tr></table></div>"#;
        let page = Isfdb.parse("https://www.isfdb.org/cgi-bin/title.cgi?4242", html);
        let book = &page.entities[0];
        assert_eq!(book.id, "4242");
        assert!(book.has("author", "Mira Holloway", "901"));
        assert!(book.has("form", "novel", ""));
        assert!(book.has("series", "Orchards", "55"));
        assert!(book.has("series_position", "1", ""));
        assert!(book.has("tag", "fantasy", "5"));
        assert!(!book.has("tag", "dull", "1"));
        assert!(book.has("award", "Lantern Prize", "won 1988"));
        assert_eq!(page.entities[1].id, "55");
    }

    #[test]
    fn reads_author_page() {
        let html = r#"<div class="ContentBox"><ul>
            <li><b>Author:</b> Mira Holloway
            <li><b>Birthdate:</b> 12 May 1950
            <li><b>Used These Alternate Names:</b>
              <a href="https://www.isfdb.org/cgi-bin/ea.cgi?902">M. H. Lowe</a>
            </ul></div>"#;
        let page = Isfdb.parse("https://www.isfdb.org/cgi-bin/ea.cgi?901", html);
        let author = &page.entities[0];
        assert!(author.has("born", "12 May 1950", ""));
        assert!(author.has("pseudonym", "M. H. Lowe", "902"));
    }
}
