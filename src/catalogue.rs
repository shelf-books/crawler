use crate::sites::{Kind, Target};
use catalogue::database::Database;
use catalogue::model::{AuthorRow, Details, EditionRow, Person, Records, read_card};
use catalogue::text::Cursor;
use serde::Deserialize;
use std::path::Path;

const RELEASE_EVERY: usize = 10_000;
const ISBN_LINKS: usize = 3;

#[derive(Deserialize)]
struct Index {
    release: String,
}

pub fn release(directory: &Path) -> std::io::Result<String> {
    let index = std::fs::read(directory.join("books.json"))?;
    let index: Index = serde_json::from_slice(&index)?;
    Ok(index.release)
}

fn identifiers(details: &[u8]) -> Vec<String> {
    let details = Details::unpacked(details);
    let mut cursor = Cursor(&details.extras);
    cursor.pairs();
    let texts = cursor.texts().into_iter();
    let ids = texts.filter(|identifier| identifier.contains(':'));
    let isbns = details.isbns.iter().take(ISBN_LINKS);
    let isbns = isbns.map(|key| format!("isbn:{}", catalogue::catalog::isbn13(*key)));
    ids.chain(isbns).collect()
}

fn languages(database: &Database) -> Vec<String> {
    let meta = String::from_utf8_lossy(database.bytes("meta"));
    let line = meta
        .lines()
        .find_map(|line| line.strip_prefix("languages="));
    line.unwrap_or_default()
        .split(',')
        .map(String::from)
        .collect()
}

fn ranks(keys: &[(u8, f32)]) -> Vec<u32> {
    let mut order: Vec<u32> = (0..keys.len() as u32).collect();
    order.sort_by(|&left, &right| {
        let (left, right) = (keys[left as usize], keys[right as usize]);
        left.0.cmp(&right.0).then(right.1.total_cmp(&left.1))
    });
    let mut ranks = vec![0; keys.len()];
    let mut rank = 0;
    for (place, &row) in order.iter().enumerate() {
        let previous = place.checked_sub(1).map(|place| order[place] as usize);
        let language = keys[row as usize].0;
        rank = match previous.is_some_and(|previous| keys[previous].0 == language) {
            true => rank + 1,
            false => 0,
        };
        ranks[row as usize] = rank;
    }
    ranks
}

#[derive(Clone, Copy)]
struct Best {
    id: u32,
    rank: u32,
    row: u32,
    credit: u32,
}

fn best_by_id(mut candidates: Vec<Best>) -> Vec<Best> {
    candidates.sort_unstable_by_key(|best| (best.id, best.rank, best.row));
    candidates.dedup_by_key(|best| best.id);
    candidates.sort_unstable_by_key(|best| best.row);
    candidates
}

fn release_now(database: &Database, count: usize) {
    if count.is_multiple_of(RELEASE_EVERY) {
        database.release_memory();
    }
}

pub fn each_target(
    path: &Path,
    mut visit: impl FnMut(&Target, i64),
) -> std::io::Result<()> {
    let (_, database) = Database::map_release(path)?;
    let languages = languages(&database);
    let rows: &[EditionRow] = database.column("editions");
    let authors: &[AuthorRow] = database.column("authors");
    let credit_authors: &[u32] = database.column("credit_authors");
    let credit_names = database.lists::<u8>("credit_starts", "credits");
    let cards = database.bytes("cards");

    let keys = rows.iter().enumerate().map(|(row, edition)| {
        release_now(&database, row);
        (edition.language, edition.popularity)
    });
    let ranks = ranks(&keys.collect::<Vec<_>>());
    let mut books = Vec::with_capacity(rows.len());
    let mut people = Vec::new();
    for (row, edition) in rows.iter().enumerate() {
        release_now(&database, row);
        let (rank, row) = (ranks[row], row as u32);
        books.push(Best {
            id: edition.work,
            rank,
            row,
            credit: 0,
        });
        for credit in read_card(cards, edition.card).credits {
            let id = authors[credit_authors[credit as usize] as usize].number;
            people.push(Best {
                id,
                rank,
                row,
                credit,
            });
        }
    }
    drop(ranks);

    let credit_name = |credit: u32| {
        let mut cursor = Cursor(credit_names.get(credit as usize));
        cursor.numbers();
        cursor.text()
    };
    let language = |row: u32| {
        let code = languages.get(rows[row as usize].language as usize);
        code.cloned().unwrap_or_default()
    };
    let details = Records::new(&database, "details");
    let mut details = details.reader();
    for (count, best) in best_by_id(books).into_iter().enumerate() {
        release_now(&database, count);
        let card = read_card(cards, rows[best.row as usize].card);
        let first = card.credits.first();
        let book = Target {
            kind: Kind::Book,
            id: best.id,
            name: card.title,
            author: first.map(|&credit| credit_name(credit)).unwrap_or_default(),
            language: language(best.row),
            links: identifiers(&details(best.row as usize)),
        };
        visit(&book, i64::from(best.rank));
    }
    let records = Records::new(&database, "people");
    let mut records = records.reader();
    for (count, best) in best_by_id(people).into_iter().enumerate() {
        release_now(&database, count);
        let person =
            Person::decode(&records(credit_authors[best.credit as usize] as usize));
        let author = Target {
            kind: Kind::Author,
            id: best.id,
            name: credit_name(best.credit),
            author: String::new(),
            language: language(best.row),
            links: person.map(|person| person.identifiers).unwrap_or_default(),
        };
        visit(&author, i64::from(best.rank));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_release_name() {
        let directory =
            std::env::temp_dir().join(format!("release-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let index = r#"{"format": 3, "release": "r7", "parts": []}"#;
        std::fs::write(directory.join("books.json"), index).unwrap();
        assert_eq!(release(&directory).unwrap(), "r7");
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn links_the_isbns_of_an_edition() {
        let key = catalogue::catalog::isbn_key("9780306406157").unwrap();
        let details = Details {
            isbns: vec![key],
            ..Details::default()
        };
        let links = identifiers(&details.encode(&[]));
        assert_eq!(links, ["isbn:9780306406157"]);
        assert!(identifiers(&[]).is_empty());
    }

    #[test]
    fn ranks_by_popularity_within_each_language() {
        let keys = [(1, 0.5), (0, 0.1), (1, 0.9), (0, 0.7)];
        assert_eq!(ranks(&keys), [1, 1, 0, 0]);
    }

    #[test]
    fn keeps_the_best_ranked_row_of_each_id() {
        let best = |id, rank, row| Best {
            id,
            rank,
            row,
            credit: 0,
        };
        let found = best_by_id(vec![best(7, 3, 0), best(5, 0, 1), best(7, 1, 2)]);
        let found: Vec<(u32, u32)> =
            found.iter().map(|best| (best.id, best.row)).collect();
        assert_eq!(found, [(5, 1), (7, 2)]);
    }
}
