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

// ---------- Projects ----------

/// Colors given to new projects in turn (distinct from each other in light and dark).
const PROJECT_COLORS: &[&str] = &[
    "#3B82F6", "#10B981", "#A855F7", "#EF4444", "#EAB308", "#06B6D4", "#EC4899", "#84CC16", "#6366F1",
    "#F97316",
];

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub category: Option<String>,
    pub color: String,
}

pub fn list_projects(conn: &Connection) -> rusqlite::Result<Vec<Project>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, category, color FROM projects
         WHERE deleted = 0 AND archived = 0 ORDER BY name COLLATE NOCASE",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Project { id: r.get(0)?, name: r.get(1)?, category: r.get(2)?, color: r.get(3)? })
    })?;
    rows.collect()
}

/// Creates a project, or returns the existing one with the same name (case-insensitive).
pub fn create_project(conn: &Connection, name: &str, category: Option<&str>) -> rusqlite::Result<Project> {
    let name = name.trim();
    let category = category.map(str::trim).filter(|c| !c.is_empty());
    if let Some(p) = list_projects(conn)?.into_iter().find(|p| p.name.eq_ignore_ascii_case(name)) {
        return Ok(p);
    }
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0))?;
    let color = PROJECT_COLORS[count as usize % PROJECT_COLORS.len()].to_string();
    let p = Project { id: uuid::Uuid::new_v4().to_string(), name: name.to_string(), category: category.map(str::to_string), color };
    conn.execute(
        "INSERT INTO projects (id, name, category, color, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![p.id, p.name, p.category, p.color, now_ms()],
    )?;
    Ok(p)
}

// ---------- Labels (table `time_entries`) ----------
// A label is a time range with a project and/or description. It is a layer on top
// of activity and never touches `activity_events`. `end_ms = NULL` means "follows
// the ongoing session until it ends" (resolved in `summary::open_label_end`).

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Label {
    pub id: String,
    pub project_id: Option<String>,
    pub description: Option<String>,
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    /// 'session' | 'range' | 'manual'
    pub source: String,
}

#[derive(Debug, serde::Deserialize)]
pub struct LabelInput {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub description: Option<String>,
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    pub source: String,
}

fn label_from_row(r: &rusqlite::Row) -> rusqlite::Result<Label> {
    Ok(Label {
        id: r.get(0)?,
        project_id: r.get(1)?,
        description: r.get(2)?,
        start_ms: r.get(3)?,
        end_ms: r.get(4)?,
        source: r.get(5)?,
    })
}

const LABEL_COLUMNS: &str = "id, project_id, description, start_ms, end_ms, source";

/// Labels overlapping [from, to), oldest first. Open labels (end NULL) are included.
pub fn labels_between(conn: &Connection, from_ms: i64, to_ms: i64) -> rusqlite::Result<Vec<Label>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {LABEL_COLUMNS} FROM time_entries
         WHERE deleted = 0 AND start_ms < ?2 AND (end_ms IS NULL OR end_ms > ?1) ORDER BY start_ms"
    ))?;
    let rows = stmt.query_map(params![from_ms, to_ms], label_from_row)?;
    rows.collect()
}

pub fn open_labels(conn: &Connection) -> rusqlite::Result<Vec<Label>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {LABEL_COLUMNS} FROM time_entries WHERE deleted = 0 AND end_ms IS NULL"
    ))?;
    let rows = stmt.query_map([], label_from_row)?;
    rows.collect()
}

pub fn set_label_end(conn: &Connection, id: &str, end_ms: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE time_entries SET end_ms = MAX(start_ms, ?2), updated_at = ?3 WHERE id = ?1",
        params![id, end_ms, now_ms()],
    )?;
    Ok(())
}

/// Creates (no id) or updates a label. Returns its id.
pub fn save_label(conn: &Connection, input: &LabelInput, device_id: &str) -> Result<String, String> {
    let description = input.description.as_deref().map(str::trim).filter(|d| !d.is_empty());
    if input.project_id.is_none() && description.is_none() {
        return Err("A label needs a project or a description.".into());
    }
    if input.end_ms.is_some_and(|e| e <= input.start_ms) {
        return Err("The end must be after the start.".into());
    }
    let now = now_ms();
    let id = match &input.id {
        Some(id) => {
            conn.execute(
                "UPDATE time_entries SET project_id = ?2, description = ?3, start_ms = ?4, end_ms = ?5, updated_at = ?6
                 WHERE id = ?1",
                params![id, input.project_id, description, input.start_ms, input.end_ms, now],
            )
            .map_err(|e| e.to_string())?;
            id.clone()
        }
        None => {
            let id = uuid::Uuid::new_v4().to_string();
            conn.execute(
                "INSERT INTO time_entries (id, project_id, description, start_ms, end_ms, source, device_id, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![id, input.project_id, description, input.start_ms, input.end_ms, input.source, device_id, now],
            )
            .map_err(|e| e.to_string())?;
            id
        }
    };
    Ok(id)
}

/// Soft delete (tombstone), so the deletion can be synced.
pub fn delete_label(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE time_entries SET deleted = 1, updated_at = ?2 WHERE id = ?1",
        params![id, now_ms()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_are_unique_by_name_and_get_colors() {
        let c = mem();
        let a = create_project(&c, " robopack ", Some("Work")).unwrap();
        let b = create_project(&c, "Robopack", None).unwrap();
        assert_eq!(a, b);
        let p = create_project(&c, "peppos.dev", Some("")).unwrap();
        assert_ne!(a.color, p.color);
        assert_eq!(p.category, None);
        let names: Vec<String> = list_projects(&c).unwrap().into_iter().map(|p| p.name).collect();
        assert_eq!(names, vec!["peppos.dev", "robopack"]);
    }

    #[test]
    fn labels_crud_and_validation() {
        let c = mem();
        let input = |id: Option<String>, end: Option<i64>, desc: &str| LabelInput {
            id,
            project_id: None,
            description: Some(desc.into()),
            start_ms: 1000,
            end_ms: end,
            source: "range".into(),
        };
        assert!(save_label(&c, &input(None, Some(2000), "  "), "d").is_err()); // nothing to save
        assert!(save_label(&c, &input(None, Some(500), "x"), "d").is_err()); // end before start
        let id = save_label(&c, &input(None, Some(5000), "PLC refactor"), "d").unwrap();
        assert_eq!(labels_between(&c, 0, 10_000).unwrap()[0].description.as_deref(), Some("PLC refactor"));
        save_label(&c, &input(Some(id.clone()), None, "PLC refactor v2"), "d").unwrap();
        assert_eq!(open_labels(&c).unwrap().len(), 1);
        assert_eq!(labels_between(&c, 900_000, 1_000_000).unwrap().len(), 1); // open: reaches forward
        set_label_end(&c, &id, 9000).unwrap();
        assert!(open_labels(&c).unwrap().is_empty());
        delete_label(&c, &id).unwrap();
        assert!(labels_between(&c, 0, 10_000).unwrap().is_empty());
        // The tombstone is still there (for sync).
        let n: i64 = c.query_row("SELECT COUNT(*) FROM time_entries", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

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
