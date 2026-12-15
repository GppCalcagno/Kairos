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
"#,
// 2: move project colors to the validated palette (nearest hue).
r#"
UPDATE projects SET color = CASE upper(color)
  WHEN '#3B82F6' THEN '#257de0' WHEN '#10B981' THEN '#00b894' WHEN '#A855F7' THEN '#6a4ce2'
  WHEN '#EF4444' THEN '#ec4647' WHEN '#EAB308' THEN '#f2a600' WHEN '#06B6D4' THEN '#00b894'
  WHEN '#EC4899' THEN '#ee7fac' WHEN '#84CC16' THEN '#008a17' WHEN '#6366F1' THEN '#6a4ce2'
  WHEN '#F97316' THEN '#f47230' ELSE color END;
"#,
// 3: find the events of recent days without scanning all history (queries ask
// for events ending after a moment; see INDEXED BY below).
r#"
CREATE INDEX idx_activity_end ON activity_events(end_ms);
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

#[derive(Debug, Serialize, serde::Deserialize, Clone, PartialEq)]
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
         FROM activity_events INDEXED BY idx_activity_end
         WHERE start_ms < ?2 AND end_ms >= ?1 ORDER BY start_ms",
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
// A project is just a name and a color (the `category` column is unused).

/// Colors given to new projects in turn, also offered in the Projects tab.
/// Validated categorical palette (light-theme steps; the UI swaps in the dark steps
/// in dark mode). The order keeps neighbours distinguishable with color blindness.
pub const PROJECT_COLORS: &[&str] = &[
    "#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac", "#008a17", "#6a4ce2", "#ec4647",
];

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub color: String,
    /// Archived projects are hidden from the picker but keep their labels.
    pub archived: bool,
    /// How many labels use it (a used project can't be deleted, only archived).
    pub labels: i64,
}

/// All projects (archived included), by name.
pub fn list_projects(conn: &Connection) -> rusqlite::Result<Vec<Project>> {
    let mut stmt = conn.prepare(
        "SELECT p.id, p.name, p.color, p.archived,
                (SELECT COUNT(*) FROM time_entries t WHERE t.project_id = p.id AND t.deleted = 0)
         FROM projects p WHERE p.deleted = 0 ORDER BY p.name COLLATE NOCASE",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Project {
            id: r.get(0)?,
            name: r.get(1)?,
            color: r.get(2)?,
            archived: r.get::<_, i64>(3)? != 0,
            labels: r.get(4)?,
        })
    })?;
    rows.collect()
}

/// Id of the project with this name (case-insensitive), if any.
fn project_id_by_name(conn: &Connection, name: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT id FROM projects WHERE deleted = 0 AND name = ?1 COLLATE NOCASE",
        [name.trim()],
        |r| r.get(0),
    )
    .optional()
}

/// Creates a project, or returns the existing one with the same name
/// (case-insensitive), brought back from the archive if it was archived.
pub fn create_project(conn: &Connection, name: &str) -> Result<Project, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("The project needs a name.".into());
    }
    if let Some(id) = project_id_by_name(conn, name).map_err(|e| e.to_string())? {
        set_project_archived(conn, &id, false).map_err(|e| e.to_string())?;
        let found = list_projects(conn).map_err(|e| e.to_string())?.into_iter().find(|p| p.id == id);
        return found.ok_or_else(|| "Project not found.".into());
    }
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let color = PROJECT_COLORS[count as usize % PROJECT_COLORS.len()].to_string();
    let p = Project { id: uuid::Uuid::new_v4().to_string(), name: name.to_string(), color, archived: false, labels: 0 };
    conn.execute(
        "INSERT INTO projects (id, name, color, updated_at) VALUES (?1, ?2, ?3, ?4)",
        params![p.id, p.name, p.color, now_ms()],
    )
    .map_err(|e| e.to_string())?;
    Ok(p)
}

pub fn update_project(conn: &Connection, id: &str, name: &str, color: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("The project needs a name.".into());
    }
    if project_id_by_name(conn, name).map_err(|e| e.to_string())?.is_some_and(|other| other != id) {
        return Err(format!("A project called \"{name}\" already exists."));
    }
    conn.execute(
        "UPDATE projects SET name = ?2, color = ?3, updated_at = ?4 WHERE id = ?1",
        params![id, name, color, now_ms()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn set_project_archived(conn: &Connection, id: &str, archived: bool) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE projects SET archived = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, archived as i64, now_ms()],
    )?;
    Ok(())
}

/// Soft delete, only for projects no label uses (otherwise: archive).
pub fn delete_project(conn: &Connection, id: &str) -> Result<(), String> {
    let used: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM time_entries WHERE project_id = ?1 AND deleted = 0",
            [id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if used > 0 {
        return Err("This project is used by labels: archive it instead.".into());
    }
    conn.execute(
        "UPDATE projects SET deleted = 1, updated_at = ?2 WHERE id = ?1",
        params![id, now_ms()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ---------- Labels (table `time_entries`) ----------
// Raw storage only; the rules (one label per moment, open labels) live in `labels.rs`.

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Label {
    pub id: String,
    pub project_id: Option<String>,
    pub description: Option<String>,
    pub start_ms: i64,
    /// None = open label, following the ongoing session.
    pub end_ms: Option<i64>,
    /// 'session' | 'range' | 'manual'
    pub source: String,
    /// Computer that created it (only that one closes it when open).
    pub device_id: Option<String>,
}

fn label_from_row(r: &rusqlite::Row) -> rusqlite::Result<Label> {
    Ok(Label {
        id: r.get(0)?,
        project_id: r.get(1)?,
        description: r.get(2)?,
        start_ms: r.get(3)?,
        end_ms: r.get(4)?,
        source: r.get(5)?,
        device_id: r.get(6)?,
    })
}

const LABEL_COLUMNS: &str = "id, project_id, description, start_ms, end_ms, source, device_id";

/// Labels overlapping [from, to), oldest first. Open labels (end NULL) are included.
pub fn labels_between(conn: &Connection, from_ms: i64, to_ms: i64) -> rusqlite::Result<Vec<Label>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {LABEL_COLUMNS} FROM time_entries
         WHERE deleted = 0 AND start_ms < ?2 AND (end_ms IS NULL OR end_ms > ?1) ORDER BY start_ms"
    ))?;
    let rows = stmt.query_map(params![from_ms, to_ms], label_from_row)?;
    rows.collect()
}

/// A setting in minutes, if it is one of `choices`; otherwise `default`.
pub fn minutes_setting(conn: &Connection, key: &str, choices: &[u64], default: u64) -> u64 {
    get_setting(conn, key)
        .ok()
        .flatten()
        .and_then(|v| v.parse().ok())
        .filter(|m| choices.contains(m))
        .unwrap_or(default)
}

/// The session gap chosen in Settings, in ms.
pub fn session_gap_ms(conn: &Connection) -> i64 {
    use crate::summary::{DEFAULT_SESSION_GAP_MIN, SESSION_GAP_CHOICES_MIN};
    minutes_setting(conn, "session_gap_min", &SESSION_GAP_CHOICES_MIN, DEFAULT_SESSION_GAP_MIN) as i64 * 60_000
}

/// Start times of the labels created, edited or deleted since `since_ms`.
pub fn labels_changed_since(conn: &Connection, since_ms: i64) -> rusqlite::Result<Vec<i64>> {
    conn.prepare("SELECT start_ms FROM time_entries WHERE updated_at >= ?1")?
        .query_map([since_ms], |r| r.get(0))?
        .collect()
}

/// One computer's activity as (start, end) spans ending after `from_ms`, by start.
pub fn activity_spans(conn: &Connection, device_id: &str, from_ms: i64) -> rusqlite::Result<Vec<(i64, i64)>> {
    conn.prepare(
        "SELECT start_ms, end_ms FROM activity_events INDEXED BY idx_activity_end
         WHERE device_id = ?1 AND end_ms > ?2 ORDER BY start_ms",
    )?
    .query_map(params![device_id, from_ms], |r| Ok((r.get(0)?, r.get(1)?)))?
    .collect()
}

/// Start of the first label after `after_ms` (other than `except_id`).
pub fn next_label_start(conn: &Connection, after_ms: i64, except_id: &str) -> rusqlite::Result<Option<i64>> {
    conn.query_row(
        "SELECT MIN(start_ms) FROM time_entries WHERE deleted = 0 AND start_ms > ?1 AND id <> ?2",
        params![after_ms, except_id],
        |r| r.get(0),
    )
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

pub fn insert_label(conn: &Connection, l: &Label, device_id: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO time_entries (id, project_id, description, start_ms, end_ms, source, device_id, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![l.id, l.project_id, l.description, l.start_ms, l.end_ms, l.source, device_id, now_ms()],
    )?;
    Ok(())
}

/// Changes what a label says (project, description); its time range stays.
pub fn update_label_text(conn: &Connection, id: &str, project_id: &str, description: Option<&str>) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE time_entries SET project_id = ?2, description = ?3, updated_at = ?4 WHERE id = ?1",
        params![id, project_id, description, now_ms()],
    )?;
    Ok(())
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
    fn projects_crud() {
        let c = mem();
        let a = create_project(&c, " Work ").unwrap();
        assert_eq!(create_project(&c, "work").unwrap(), a); // same name → same project
        assert!(create_project(&c, "  ").is_err());
        let b = create_project(&c, "Production").unwrap();
        assert_ne!(a.color, b.color);
        assert!(update_project(&c, &b.id, "WORK", "#000000").is_err()); // name taken
        update_project(&c, &b.id, "Side projects", "#000000").unwrap();
        set_project_archived(&c, &a.id, true).unwrap();
        let all = list_projects(&c).unwrap();
        assert_eq!(all.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["Side projects", "Work"]);
        assert!(all[1].archived);
        assert_eq!(all[0].color, "#000000");
        // A used project can't be deleted.
        let l = Label { id: "l".into(), project_id: Some(a.id.clone()), description: None, start_ms: 0, end_ms: Some(1), source: "range".into(), device_id: None };
        insert_label(&c, &l, "d").unwrap();
        assert_eq!(list_projects(&c).unwrap()[1].labels, 1);
        assert!(delete_project(&c, &a.id).is_err());
        delete_project(&c, &b.id).unwrap();
        assert_eq!(list_projects(&c).unwrap().len(), 1);
    }

    #[test]
    fn labels_storage() {
        let c = mem();
        let p = create_project(&c, "Work").unwrap().id;
        let q = create_project(&c, "Production").unwrap().id;
        let l = Label { id: "x".into(), project_id: Some(p), description: Some("PLC".into()), start_ms: 1000, end_ms: None, source: "session".into(), device_id: None };
        insert_label(&c, &l, "d").unwrap();
        assert_eq!(open_labels(&c).unwrap().len(), 1);
        assert_eq!(labels_between(&c, 900_000, 1_000_000).unwrap().len(), 1); // open: reaches forward
        set_label_end(&c, "x", 9000).unwrap();
        assert!(open_labels(&c).unwrap().is_empty());
        update_label_text(&c, "x", &q, None).unwrap();
        assert_eq!(labels_between(&c, 0, 10_000).unwrap()[0].project_id.as_deref(), Some(q.as_str()));
        delete_label(&c, "x").unwrap();
        assert!(labels_between(&c, 0, 10_000).unwrap().is_empty());
        let n: i64 = c.query_row("SELECT COUNT(*) FROM time_entries", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1); // tombstone kept for sync
    }

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        c
    }

    #[test]
    fn old_project_colors_move_to_the_new_palette() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(MIGRATIONS[0]).unwrap();
        c.pragma_update(None, "user_version", 1).unwrap();
        c.execute("INSERT INTO projects (id, name, color, updated_at) VALUES ('a', 'A', '#3B82F6', 0), ('b', 'B', '#123456', 0)", [])
            .unwrap();
        migrate(&c).unwrap();
        let colors: Vec<String> = c
            .prepare("SELECT color FROM projects ORDER BY id").unwrap()
            .query_map([], |r| r.get(0)).unwrap()
            .collect::<Result<_, _>>().unwrap();
        assert_eq!(colors, vec!["#257de0", "#123456"]); // unknown colors untouched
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
