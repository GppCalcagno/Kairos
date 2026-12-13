//! SQLite storage. One connection shared behind a mutex: the tracker and the
//! UI commands are the only users, and every operation is a few milliseconds.

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub type Db = Arc<Mutex<Connection>>;

/// Schema changes, in order. Never edit an old entry: append a new one.
/// `PRAGMA user_version` stores how many have been applied.
const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE activity_events (
  id           TEXT PRIMARY KEY,
  device_id    TEXT NOT NULL,
  start_ms     INTEGER NOT NULL,
  end_ms       INTEGER NOT NULL,
  app          TEXT NOT NULL,
  title        TEXT,
  url          TEXT,
  context_kind TEXT,
  context      TEXT
);
CREATE INDEX idx_activity_start ON activity_events(start_ms);

CREATE TABLE projects (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, category TEXT, color TEXT,
  archived INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL, deleted INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE time_entries (
  id TEXT PRIMARY KEY, project_id TEXT REFERENCES projects(id),
  description TEXT, start_ms INTEGER NOT NULL, end_ms INTEGER,
  source TEXT, device_id TEXT,
  updated_at INTEGER NOT NULL, deleted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_entries_start ON time_entries(start_ms);

CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT, updated_at INTEGER NOT NULL);
"#];

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    migrate(&conn)?;
    Ok(conn)
}

fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let applied: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(applied as usize) {
        conn.execute_batch(&format!("BEGIN; {sql} PRAGMA user_version = {}; COMMIT;", i + 1))?;
    }
    Ok(())
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn get_setting(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
        .optional()
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO settings(key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, now_ms()],
    )?;
    Ok(())
}

/// Stable id of this computer, created on first run.
pub fn device_id(conn: &Connection) -> rusqlite::Result<String> {
    if let Some(id) = get_setting(conn, "device_id")? {
        return Ok(id);
    }
    let id = uuid::Uuid::new_v4().to_string();
    set_setting(conn, "device_id", &id)?;
    Ok(id)
}

pub struct NewEvent<'a> {
    pub device_id: &'a str,
    pub start_ms: i64,
    pub app: &'a str,
    pub title: &'a str,
    pub url: Option<&'a str>,
    pub context_kind: Option<&'a str>,
    pub context: Option<&'a str>,
}

pub fn insert_event(conn: &Connection, e: &NewEvent) -> rusqlite::Result<String> {
    let id = uuid::Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO activity_events
           (id, device_id, start_ms, end_ms, app, title, url, context_kind, context)
         VALUES (?1, ?2, ?3, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![id, e.device_id, e.start_ms, e.app, e.title, e.url, e.context_kind, e.context],
    )?;
    Ok(id)
}

/// Moves the end of an event. Never before its start.
pub fn set_event_end(conn: &Connection, id: &str, end_ms: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE activity_events SET end_ms = MAX(start_ms, ?2) WHERE id = ?1",
        params![id, end_ms],
    )?;
    Ok(())
}

#[derive(Debug, Serialize, Clone)]
pub struct EventRow {
    pub id: String,
    pub device_id: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub app: String,
    pub title: Option<String>,
    pub url: Option<String>,
    pub context_kind: Option<String>,
    pub context: Option<String>,
}

/// Events overlapping [from_ms, to_ms), oldest first.
pub fn events_between(conn: &Connection, from_ms: i64, to_ms: i64) -> rusqlite::Result<Vec<EventRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, device_id, start_ms, end_ms, app, title, url, context_kind, context
         FROM activity_events WHERE start_ms < ?2 AND end_ms >= ?1 ORDER BY start_ms",
    )?;
    let rows = stmt.query_map(params![from_ms, to_ms], |r| {
        Ok(EventRow {
            id: r.get(0)?,
            device_id: r.get(1)?,
            start_ms: r.get(2)?,
            end_ms: r.get(3)?,
            app: r.get(4)?,
            title: r.get(5)?,
            url: r.get(6)?,
            context_kind: r.get(7)?,
            context: r.get(8)?,
        })
    })?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        c
    }

    #[test]
    fn migrations_are_idempotent() {
        let c = mem();
        migrate(&c).unwrap();
        let v: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(v as usize, MIGRATIONS.len());
    }

    #[test]
    fn device_id_is_stable() {
        let c = mem();
        assert_eq!(device_id(&c).unwrap(), device_id(&c).unwrap());
    }

    #[test]
    fn insert_extend_and_query() {
        let c = mem();
        let id = insert_event(
            &c,
            &NewEvent {
                device_id: "d",
                start_ms: 1000,
                app: "Chrome",
                title: "Reddit",
                url: Some("https://reddit.com"),
                context_kind: Some("site"),
                context: Some("reddit.com"),
            },
        )
        .unwrap();
        set_event_end(&c, &id, 5000).unwrap();
        set_event_end(&c, &id, 500).unwrap(); // before start → clamped to start
        let rows = events_between(&c, 0, 10_000).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].end_ms, 1000);
        assert!(events_between(&c, 2000, 3000).unwrap().is_empty());
    }
}
