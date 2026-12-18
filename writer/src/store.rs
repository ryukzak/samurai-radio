//! SQLite event store (`$RADIO_HOME/writer.db`). Dedupe by event id; `seen_at` is when we
//! first saw it. Filter verdict and score are stored at insert time for the T2 writer.

use crate::event::{Event, Kind, Source};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

pub struct Store {
    conn: Connection,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct InsertStats {
    pub new: usize,
    pub duplicate: usize,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (
  id           TEXT PRIMARY KEY,
  source       TEXT NOT NULL,
  kind         TEXT NOT NULL,
  repo         TEXT,
  actor        TEXT,
  title        TEXT NOT NULL,
  url          TEXT NOT NULL,
  ts           TEXT NOT NULL,
  labels       TEXT NOT NULL,
  summary      TEXT,
  seen_at      TEXT NOT NULL,
  drop_reason  TEXT,
  score        REAL,
  score_reason TEXT
);
CREATE INDEX IF NOT EXISTS events_ts ON events(ts);
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
";

/// Stored row: the event plus what we decided about it.
#[derive(Debug, Clone)]
pub struct Row {
    pub event: Event,
    pub seen_at: DateTime<Utc>,
    pub drop_reason: Option<String>,
    pub score: Option<f64>,
    pub score_reason: Option<String>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let conn = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Store { conn })
    }

    /// Insert if the id is new. Returns true when inserted (false = duplicate, row untouched).
    pub fn insert(
        &self,
        ev: &Event,
        seen_at: DateTime<Utc>,
        drop_reason: Option<&str>,
        score: Option<(f64, &str)>,
    ) -> Result<bool> {
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO events
             (id, source, kind, repo, actor, title, url, ts, labels, summary, seen_at, drop_reason, score, score_reason)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            params![
                ev.id,
                ev.source.as_str(),
                ev.kind.as_str(),
                ev.repo,
                ev.actor,
                ev.title,
                ev.url,
                ev.ts.to_rfc3339(),
                serde_json::to_string(&ev.labels)?,
                ev.summary,
                seen_at.to_rfc3339(),
                drop_reason,
                score.map(|s| s.0),
                score.map(|s| s.1),
            ],
        )?;
        Ok(n == 1)
    }

    pub fn count(&self) -> Result<usize> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM events", [], |r| r.get::<_, i64>(0))?
            as usize)
    }

    /// Events with `ts >= since`, newest first.
    pub fn since(&self, since: DateTime<Utc>) -> Result<Vec<Row>> {
        let mut st = self.conn.prepare(
            "SELECT id, source, kind, repo, actor, title, url, ts, labels, summary, seen_at, drop_reason, score, score_reason
             FROM events WHERE ts >= ?1 ORDER BY ts DESC, id",
        )?;
        let rows = st.query_map([since.to_rfc3339()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, Option<String>>(9)?,
                r.get::<_, String>(10)?,
                r.get::<_, Option<String>>(11)?,
                r.get::<_, Option<f64>>(12)?,
                r.get::<_, Option<String>>(13)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (
                id,
                source,
                kind,
                repo,
                actor,
                title,
                url,
                ts,
                labels,
                summary,
                seen_at,
                drop_reason,
                score,
                score_reason,
            ) = row?;
            let parse = |s: &str| DateTime::parse_from_rfc3339(s).map(|d| d.with_timezone(&Utc));
            out.push(Row {
                event: Event {
                    id,
                    source: Source::parse(&source).context("bad source in db")?,
                    kind: Kind::parse(&kind).context("bad kind in db")?,
                    repo,
                    actor,
                    title,
                    url,
                    ts: parse(&ts)?,
                    labels: serde_json::from_str(&labels)?,
                    summary,
                },
                seen_at: parse(&seen_at)?,
                drop_reason,
                score,
                score_reason,
            });
        }
        Ok(out)
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}
