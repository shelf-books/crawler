// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use crate::sites::fields::LINK;
use crate::sites::{Entity, Kind};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

pub const URL: &str = "https://dl.shlf.bid/edits/edits.jsonl";

#[derive(Deserialize)]
struct Edit {
    kind: String,
    id: u32,
    field: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    old: String,
}

pub type Detached = HashMap<(Kind, u32), HashSet<String>>;

fn kind(name: &str) -> Option<Kind> {
    match name {
        "work" => Some(Kind::Book),
        "author" => Some(Kind::Author),
        "series" => Some(Kind::Series),
        _ => None,
    }
}

pub fn detached(lines: &str) -> Detached {
    let mut found = Detached::new();
    let edits = lines
        .lines()
        .filter_map(|line| serde_json::from_str::<Edit>(line).ok());
    let removals = edits.filter(|edit| edit.field == LINK && edit.value.is_empty());
    for edit in removals.filter(|edit| !edit.old.is_empty()) {
        let Some(kind) = kind(&edit.kind) else {
            continue;
        };
        found.entry((kind, edit.id)).or_default().insert(edit.old);
    }
    found
}

pub fn removed(detached: &HashSet<String>, site: &str, entity: &Entity) -> bool {
    detached.contains(&entity.url) || detached.contains(&format!("{site}:{}", entity.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_removed_links_of_works_and_authors() {
        let lines = [
            r#"{"kind":"author","id":7,"field":"link","old":"wikidata:Q900002"}"#,
            r#"{"kind":"work","id":3,"field":"link","old":"https://isfdb.example/4242"}"#,
            r#"{"kind":"work","id":3,"field":"link","value":"https://example.org/new"}"#,
            r#"{"kind":"work","id":3,"field":"award","old":"Lantern Prize","value":""}"#,
            "not json",
        ];
        let found = detached(&lines.join("\n"));
        assert_eq!(found.len(), 2);
        let author = &found[&(Kind::Author, 7)];
        let person =
            Entity::new(Kind::Author, "Q900002", "https://wikidata.example/Q900002");
        assert!(removed(author, "wikidata", &person));
        assert!(!removed(author, "isfdb", &person));
        let book = Entity::new(Kind::Book, "4242", "https://isfdb.example/4242");
        assert!(removed(&found[&(Kind::Book, 3)], "isfdb", &book));
    }
}
