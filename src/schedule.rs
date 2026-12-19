use crate::fetch::now;
use crate::sites::{Kind, Target};
use rusqlite::{Connection, params};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::OwnedMutexGuard;
use tokio::time::Instant;

const RERUN_AFTER: i64 = 90 * 86400;
const RERUN_INCOMPLETE_AFTER: i64 = 30 * 86400;
const RETRY_PARTIAL: i64 = 86400;
const MAX_WAIT: Duration = Duration::from_secs(60);
const CLAIM_BATCH: usize = 64;
const MAX_BACKOFF: Duration = Duration::from_secs(600);
const BREAK_AFTER: u32 = 6;
const BREAK_FOR: Duration = Duration::from_secs(3600);

const SCHEMA: &str = "
PRAGMA journal_mode = WAL;
PRAGMA busy_timeout = 10000;
PRAGMA synchronous = NORMAL;
CREATE TABLE IF NOT EXISTS queue (
    kind TEXT NOT NULL, id INTEGER NOT NULL, priority INTEGER NOT NULL,
    target TEXT NOT NULL, done INTEGER, claimed INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (kind, id));
CREATE INDEX IF NOT EXISTS queue_order ON queue (claimed, done, priority);
CREATE TABLE IF NOT EXISTS state (key TEXT PRIMARY KEY, value TEXT NOT NULL);
UPDATE queue SET claimed = 0 WHERE claimed = 1;
";

pub struct Queue {
    connection: Mutex<Connection>,
    claimed: Mutex<VecDeque<Target>>,
}

impl Queue {
    pub fn open(path: &str) -> Queue {
        let connection = Connection::open(path).expect("open database");
        connection.execute_batch(SCHEMA).expect("queue schema");
        let missing = "ALTER TABLE queue ADD COLUMN missing INTEGER NOT NULL DEFAULT 0";
        let _ = connection.execute(missing, []);
        Queue {
            connection: Mutex::new(connection),
            claimed: Mutex::default(),
        }
    }

    pub fn seed(
        &self,
        fill: impl FnOnce(&mut dyn FnMut(&Target, i64)) -> std::io::Result<()>,
    ) -> Result<usize, Box<dyn std::error::Error + Send + Sync>> {
        let mut connection = self.connection.lock().unwrap();
        let transaction = connection.transaction()?;
        let mut changed = 0;
        let mut failure = None;
        let mut seeded = Vec::new();
        {
            let mut insert = transaction.prepare(
                "INSERT INTO queue (kind, id, priority, target) VALUES (?, ?, ?, ?)
                 ON CONFLICT (kind, id) DO UPDATE SET priority = excluded.priority,
                    target = excluded.target,
                    done = CASE WHEN target = excluded.target THEN done END
                 WHERE target != excluded.target OR priority != excluded.priority",
            )?;
            fill(&mut |target, priority| {
                seeded.push(facts::key(target.kind, target.id));
                let json = serde_json::to_string(target).expect("target json");
                let values = params![target.kind.name(), target.id, priority, json];
                match insert.execute(values) {
                    Ok(count) => changed += count,
                    Err(error) => failure = Some(error),
                }
            })?;
        }
        if let Some(error) = failure {
            return Err(error.into());
        }
        seeded.sort_unstable();
        remove_unseeded(&transaction, &seeded)?;
        transaction.commit()?;
        Ok(changed)
    }

    pub fn claim(&self) -> Option<Target> {
        let mut claimed = self.claimed.lock().unwrap();
        if claimed.is_empty() {
            claimed.extend(self.claim_batch().unwrap_or_default());
        }
        claimed.pop_front()
    }

    fn claim_batch(&self) -> rusqlite::Result<Vec<Target>> {
        let mut connection = self.connection.lock().unwrap();
        let transaction = connection.transaction()?;
        let mut rows: Vec<(String, i64, String)> = Vec::new();
        let due = [now() - RERUN_AFTER, now() - RERUN_INCOMPLETE_AFTER];
        let rerun = "done < CASE WHEN missing > 0 THEN ?2 ELSE ?1 END
                     ORDER BY missing DESC, done";
        for (sql, due) in [
            ("done IS NULL AND ?1 = ?2 ORDER BY priority", [0, 0]),
            (rerun, due),
        ] {
            let wanted = CLAIM_BATCH - rows.len();
            let sql = format!(
                "SELECT kind, id, target FROM queue
                 WHERE claimed = 0 AND {sql} LIMIT {wanted}"
            );
            let mut select = transaction.prepare_cached(&sql)?;
            let found = select
                .query_map(due, |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
            rows.extend(found.collect::<rusqlite::Result<Vec<_>>>()?);
        }
        {
            let mut update = transaction.prepare_cached(
                "UPDATE queue SET claimed = 1 WHERE kind = ? AND id = ?",
            )?;
            for (kind, id, _) in &rows {
                update.execute(params![kind, id])?;
            }
        }
        transaction.commit()?;
        let targets = rows
            .iter()
            .filter_map(|(_, _, json)| serde_json::from_str(json).ok());
        Ok(targets.collect())
    }

    pub fn release(&self, target: &Target) {
        let connection = self.connection.lock().unwrap();
        let update = "UPDATE queue SET claimed = 0 WHERE kind = ? AND id = ?";
        let _ = connection.execute(update, params![target.kind.name(), target.id]);
    }

    pub fn finish(&self, target: &Target, complete: bool) {
        let done = match complete {
            true => now(),
            false => now() - RERUN_AFTER + RETRY_PARTIAL,
        };
        let connection = self.connection.lock().unwrap();
        let update = connection.prepare_cached(
            "UPDATE queue SET claimed = 0, done = ? WHERE kind = ? AND id = ?",
        );
        let _ = update.and_then(|mut update| {
            update.execute(params![done, target.kind.name(), target.id])
        });
    }

    pub fn waiting(&self) -> i64 {
        let connection = self.connection.lock().unwrap();
        let sql = "SELECT count(*) FROM queue WHERE claimed = 0 AND done IS NULL";
        connection
            .query_row(sql, [], |row| row.get(0))
            .unwrap_or_default()
    }

    pub fn state(&self, key: &str) -> String {
        let connection = self.connection.lock().unwrap();
        let value =
            connection.query_row("SELECT value FROM state WHERE key = ?", [key], |row| {
                row.get(0)
            });
        value.unwrap_or_default()
    }

    pub fn set_state(&self, key: &str, value: &str) {
        let _ = self.connection.lock().unwrap().execute(
            "INSERT OR REPLACE INTO state VALUES (?, ?)",
            params![key, value],
        );
    }
}

fn remove_unseeded(queue: &Connection, seeded: &[u64]) -> rusqlite::Result<()> {
    let mut select = queue.prepare("SELECT kind, id FROM queue")?;
    let rows = select.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let mut gone: Vec<(String, u32)> = Vec::new();
    for row in rows {
        let (name, id): (String, u32) = row?;
        let key = Kind::parse(&name).map(|kind| facts::key(kind, id));
        if key.is_some_and(|key| seeded.binary_search(&key).is_err()) {
            gone.push((name, id));
        }
    }
    let mut delete = queue.prepare("DELETE FROM queue WHERE kind = ? AND id = ?")?;
    for (kind, id) in gone {
        delete.execute(params![kind, id])?;
    }
    Ok(())
}

pub enum Outcome {
    Done,
    Slowed(Option<Duration>),
    Failed,
}

#[derive(Default)]
struct HostState {
    next: Option<Instant>,
    spacing: Duration,
    failures: u32,
    closed_until: Option<Instant>,
    served: u64,
}

#[derive(Default)]
struct Host {
    turn: Arc<tokio::sync::Mutex<()>>,
    waiting: AtomicUsize,
    state: Mutex<HostState>,
}

#[derive(Default)]
pub struct Hosts(Mutex<HashMap<String, Arc<Host>>>);

pub struct Turn {
    host: Arc<Host>,
    pub delay: Duration,
    started: Instant,
    _turn: OwnedMutexGuard<()>,
}

impl Hosts {
    pub async fn turn(&self, name: &str, delay: Duration) -> Option<Turn> {
        let host = self
            .0
            .lock()
            .unwrap()
            .entry(name.into())
            .or_default()
            .clone();
        if host.closed() {
            return None;
        }
        let waiting = host.waiting.fetch_add(1, Ordering::Relaxed) as u32;
        if host.wait(waiting) >= MAX_WAIT {
            host.waiting.fetch_sub(1, Ordering::Relaxed);
            return None;
        }
        let turn = host.turn.clone().lock_owned().await;
        host.waiting.fetch_sub(1, Ordering::Relaxed);
        if host.closed() {
            return None;
        }
        let next = host.state.lock().unwrap().next;
        if let Some(next) = next {
            tokio::time::sleep_until(next).await;
        }
        Some(Turn {
            host,
            delay,
            started: Instant::now(),
            _turn: turn,
        })
    }

    pub fn busy(&self, name: &str) -> bool {
        let hosts = self.0.lock().unwrap();
        let Some(host) = hosts.get(name) else {
            return false;
        };
        let waiting = host.waiting.load(Ordering::Relaxed) as u32;
        host.wait(waiting) >= MAX_WAIT
    }

    pub fn served(&self) -> Vec<(String, u64, usize)> {
        let hosts = self.0.lock().unwrap();
        let mut served: Vec<(String, u64, usize)> = hosts
            .iter()
            .map(|(name, host)| {
                let count = std::mem::take(&mut host.state.lock().unwrap().served);
                (name.clone(), count, host.waiting.load(Ordering::Relaxed))
            })
            .filter(|(_, count, waiting)| *count > 0 || *waiting > 0)
            .collect();
        served.sort_by_key(|(_, count, _)| std::cmp::Reverse(*count));
        served
    }
}

impl Host {
    fn wait(&self, waiting: u32) -> Duration {
        let state = self.state.lock().unwrap();
        let next = state.next.unwrap_or_else(Instant::now);
        let running = self.turn.try_lock().is_err() as u32;
        next.saturating_duration_since(Instant::now())
            + state.spacing * (waiting + running)
    }

    fn closed(&self) -> bool {
        let closed_until = self.state.lock().unwrap().closed_until;
        closed_until.is_some_and(|until| Instant::now() < until)
    }
}

impl Turn {
    pub fn done(self, outcome: Outcome) {
        let mut state = self.host.state.lock().unwrap();
        state.served += 1;
        let mut wait = Duration::ZERO;
        let succeeded = matches!(outcome, Outcome::Done);
        match outcome {
            Outcome::Done => state.failures = state.failures.saturating_sub(1),
            Outcome::Slowed(retry_after) => {
                state.failures += 1;
                wait = retry_after.unwrap_or_default().min(MAX_BACKOFF);
            }
            Outcome::Failed => state.failures += 1,
        }
        let now = Instant::now();
        if state.failures >= BREAK_AFTER {
            state.failures = BREAK_AFTER - 2;
            state.closed_until = Some(now + BREAK_FOR);
        }
        let backoff = self.delay * 2u32.pow(state.failures.min(10));
        let spacing = backoff.min(MAX_BACKOFF).max(wait);
        state.spacing = spacing;
        let base = if succeeded { self.started } else { now };
        state.next = Some(base + spacing);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: u32, name: &str) -> Target {
        Target {
            kind: Kind::Book,
            id,
            name: name.into(),
            names: Vec::new(),
            author: "Mira Holloway".into(),
            authors: Vec::new(),
            born: 0,
            language: "en".into(),
            links: Vec::new(),
        }
    }

    fn seed(queue: &Queue, targets: &[(Target, i64)]) -> usize {
        let filled = queue.seed(|insert| {
            targets
                .iter()
                .for_each(|(target, priority)| insert(target, *priority));
            Ok(())
        });
        filled.unwrap()
    }

    #[test]
    fn claims_by_priority_and_reruns_changed_targets() {
        let queue = Queue::open(":memory:");
        let targets = [(target(1, "Second"), 5), (target(2, "First"), 1)];
        assert_eq!(seed(&queue, &targets), 2);
        let first = queue.claim().unwrap();
        assert_eq!(first.name, "First");
        queue.finish(&first, true);
        assert_eq!(queue.claim().unwrap().name, "Second");
        assert!(queue.claim().is_none());

        assert_eq!(seed(&queue, &targets), 0);
        seed(&queue, &[(target(2, "First, revised"), 1)]);
        assert_eq!(queue.claim().unwrap().name, "First, revised");
        let count = "SELECT count(*) FROM queue";
        let connection = queue.connection.lock().unwrap();
        let left: i64 = connection.query_row(count, [], |row| row.get(0)).unwrap();
        assert_eq!(left, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn reports_a_host_busy_when_its_wait_is_long() {
        let hosts = Arc::new(Hosts::default());
        let slow = Duration::from_secs(30);
        let fast = Duration::from_secs(1);
        hosts
            .turn("slow.example.org", slow)
            .await
            .unwrap()
            .done(Outcome::Done);
        hosts
            .turn("fast.example.org", fast)
            .await
            .unwrap()
            .done(Outcome::Done);
        let first = hosts.turn("slow.example.org", slow).await;
        assert!(!hosts.busy("slow.example.org"));
        let waiter = {
            let hosts = hosts.clone();
            tokio::spawn(
                async move { hosts.turn("slow.example.org", slow).await.is_some() },
            )
        };
        tokio::task::yield_now().await;
        assert!(hosts.busy("slow.example.org"));
        assert!(!hosts.busy("fast.example.org"));
        assert!(!hosts.busy("new.example.org"));
        drop(first);
        assert!(waiter.await.unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn spaces_requests_from_their_start() {
        let hosts = Hosts::default();
        let delay = Duration::from_secs(1);
        let start = Instant::now();
        let turn = hosts.turn("example.org", delay).await.unwrap();
        tokio::time::sleep(Duration::from_millis(800)).await;
        turn.done(Outcome::Done);
        hosts.turn("example.org", delay).await.unwrap();
        assert_eq!(start.elapsed(), delay);
    }

    #[tokio::test(start_paused = true)]
    async fn slow_hosts_do_not_hold_up_fast_ones() {
        let hosts = Arc::new(Hosts::default());
        for (name, delay) in [("slow.example", 10), ("fast.example", 1)] {
            for _ in 0..20 {
                let hosts = hosts.clone();
                tokio::spawn(async move {
                    loop {
                        let delay = Duration::from_secs(delay);
                        let turn = hosts.turn(name, delay).await.unwrap();
                        turn.done(Outcome::Done);
                    }
                });
            }
        }
        tokio::time::sleep(Duration::from_millis(30_500)).await;
        let served: HashMap<String, u64> = hosts
            .served()
            .into_iter()
            .map(|(name, count, _)| (name, count))
            .collect();
        assert_eq!(served["fast.example"], 31);
        assert_eq!(served["slow.example"], 4);
    }

    #[tokio::test(start_paused = true)]
    async fn backs_off_and_stops_visiting_blocking_hosts() {
        let hosts = Hosts::default();
        let second = Duration::from_secs(1);
        let started = Instant::now();
        let turn = hosts.turn("busy.example", second).await.unwrap();
        turn.done(Outcome::Slowed(Some(Duration::from_secs(120))));
        assert!(hosts.turn("busy.example", second).await.is_none());
        tokio::time::sleep(Duration::from_secs(70)).await;
        let turn = hosts.turn("busy.example", second).await.unwrap();
        assert!(started.elapsed() >= Duration::from_secs(120));
        turn.done(Outcome::Done);

        for _ in 0..BREAK_AFTER {
            let turn = hosts.turn("blocking.example", second).await.unwrap();
            turn.done(Outcome::Failed);
        }
        assert!(hosts.turn("blocking.example", second).await.is_none());
        tokio::time::sleep(BREAK_FOR).await;
        assert!(hosts.turn("blocking.example", second).await.is_some());
    }

    #[test]
    fn reruns_incomplete_targets_sooner_and_first() {
        let queue = Queue::open(":memory:");
        let targets = [
            (target(1, "Whole"), 1),
            (target(2, "Gaps"), 2),
            (target(3, "Few"), 3),
        ];
        seed(&queue, &targets);
        let connection = queue.connection.lock().unwrap();
        let done = now() - RERUN_INCOMPLETE_AFTER - 60;
        let update = "UPDATE queue SET done = ?, missing = id - 1";
        connection.execute(update, [done]).unwrap();
        drop(connection);
        assert_eq!(queue.claim().unwrap().name, "Few");
        assert_eq!(queue.claim().unwrap().name, "Gaps");
        assert!(queue.claim().is_none());
    }

    #[test]
    fn keeps_state() {
        let queue = Queue::open(":memory:");
        assert_eq!(queue.state("release"), "");
        queue.set_state("release", "r2");
        assert_eq!(queue.state("release"), "r2");
    }
}
