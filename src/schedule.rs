use crate::fetch::now;
use crate::sites::Target;
use rusqlite::{Connection, OptionalExtension, params};
use std::sync::Mutex;

const RERUN_AFTER: i64 = 90 * 86400;

const SCHEMA: &str = "
PRAGMA journal_mode = WAL;
PRAGMA busy_timeout = 10000;
CREATE TABLE IF NOT EXISTS queue (
    kind TEXT NOT NULL, id INTEGER NOT NULL, priority INTEGER NOT NULL,
    target TEXT NOT NULL, done INTEGER, claimed INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (kind, id));
CREATE INDEX IF NOT EXISTS queue_order ON queue (claimed, done, priority);
CREATE TABLE IF NOT EXISTS state (key TEXT PRIMARY KEY, value TEXT NOT NULL);
UPDATE queue SET claimed = 0 WHERE claimed = 1;
";

pub struct Queue(Mutex<Connection>);

impl Queue {
    pub fn open(path: &str) -> Queue {
        let connection = Connection::open(path).expect("open database");
        connection.execute_batch(SCHEMA).expect("queue schema");
        Queue(Mutex::new(connection))
    }

    pub fn seed(&self, targets: &[(Target, i64)]) -> rusqlite::Result<usize> {
        let mut connection = self.0.lock().unwrap();
        let transaction = connection.transaction()?;
        let mut changed = 0;
        {
            let mut insert = transaction.prepare(
                "INSERT INTO queue (kind, id, priority, target) VALUES (?, ?, ?, ?)
                 ON CONFLICT (kind, id) DO UPDATE SET priority = excluded.priority,
                    target = excluded.target,
                    done = CASE WHEN target = excluded.target THEN done END
                 WHERE target != excluded.target OR priority != excluded.priority",
            )?;
            for (target, priority) in targets {
                let json = serde_json::to_string(target).expect("target json");
                let kind = target.kind.name();
                changed += insert.execute(params![kind, target.id, priority, json])?;
            }
        }
        transaction.commit()?;
        Ok(changed)
    }

    pub fn claim(&self) -> Option<Target> {
        let connection = self.0.lock().unwrap();
        let due = now() - RERUN_AFTER;
        let pick = |sql: &str, values: Vec<i64>| {
            let values = rusqlite::params_from_iter(values);
            connection
                .query_row(sql, values, |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .optional()
                .ok()
                .flatten()
        };
        let found: Option<(String, i64, String)> = pick(
            "SELECT kind, id, target FROM queue WHERE claimed = 0 AND done IS NULL
             ORDER BY priority LIMIT 1",
            vec![],
        )
        .or_else(|| {
            pick(
                "SELECT kind, id, target FROM queue WHERE claimed = 0 AND done < ?
                 ORDER BY done LIMIT 1",
                vec![due],
            )
        });
        let (kind, id, target) = found?;
        connection
            .execute(
                "UPDATE queue SET claimed = 1 WHERE kind = ? AND id = ?",
                params![kind, id],
            )
            .ok()?;
        serde_json::from_str(&target).ok()
    }

    pub fn finish(&self, target: &Target) {
        let _ = self.0.lock().unwrap().execute(
            "UPDATE queue SET claimed = 0, done = ? WHERE kind = ? AND id = ?",
            params![now(), target.kind.name(), target.id],
        );
    }

    pub fn state(&self, key: &str) -> String {
        let connection = self.0.lock().unwrap();
        let value =
            connection.query_row("SELECT value FROM state WHERE key = ?", [key], |row| {
                row.get(0)
            });
        value.unwrap_or_default()
    }

    pub fn set_state(&self, key: &str, value: &str) {
        let _ = self.0.lock().unwrap().execute(
            "INSERT OR REPLACE INTO state VALUES (?, ?)",
            params![key, value],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sites::Kind;

    fn target(id: u32, name: &str) -> Target {
        Target {
            kind: Kind::Book,
            id,
            name: name.into(),
            author: "Mira Holloway".into(),
            language: "en".into(),
            links: Vec::new(),
        }
    }

    #[test]
    fn claims_by_priority_and_reruns_changed_targets() {
        let queue = Queue::open(":memory:");
        let targets = [(target(1, "Second"), 5), (target(2, "First"), 1)];
        assert_eq!(queue.seed(&targets).unwrap(), 2);
        let first = queue.claim().unwrap();
        assert_eq!(first.name, "First");
        queue.finish(&first);
        assert_eq!(queue.claim().unwrap().name, "Second");
        assert!(queue.claim().is_none());

        assert_eq!(queue.seed(&targets).unwrap(), 0);
        queue.seed(&[(target(2, "First, revised"), 1)]).unwrap();
        assert_eq!(queue.claim().unwrap().name, "First, revised");
    }

    #[test]
    fn keeps_state() {
        let queue = Queue::open(":memory:");
        assert_eq!(queue.state("release"), "");
        queue.set_state("release", "r2");
        assert_eq!(queue.state("release"), "r2");
    }
}
