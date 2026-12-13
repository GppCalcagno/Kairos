//! What goes into the sync files, and how files from other computers are merged
//! into the local database (CLAUDE.md §5). No network here: fully unit-tested.
//!
//! - `state-<device>.json`: all projects and labels this computer knows
//!   (deleted ones included as tombstones). Merged record by record: the most
//!   recent `updated_at` wins (last-write-wins).
//! - `activity-<device>-<YYYY-MM-DD>.json.gz`: one UTC day of that computer's
//!   activity. Events are never edited elsewhere, so merging is "insert, or keep
//!   the longest end" (the last event of the day may still have been growing).

use crate::db::EventRow;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

pub const FORMAT_VERSION: u32 = 1;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct ProjectRec {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub archived: bool,
    pub deleted: bool,
    pub updated_at: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct LabelRec {
    pub id: String,
    pub project_id: Option<String>,
    pub description: Option<String>,
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    pub source: Option<String>,
    pub device_id: Option<String>,
    pub deleted: bool,
    pub updated_at: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct StateFile {
    pub format_version: u32,
    pub device_id: String,
    pub device_name: String,
    pub written_at: i64,
    pub projects: Vec<ProjectRec>,
    pub labels: Vec<LabelRec>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct ActivityFile {
    pub format_version: u32,
    pub device_id: String,
    /// UTC day, "YYYY-MM-DD".
    pub day: String,
    pub events: Vec<EventRow>,
}

// ---------- Names and days ----------

pub fn state_file_name(device_id: &str) -> String {
    format!("state-{device_id}.json")
}

pub fn activity_file_name(device_id: &str, day: &str) -> String {
    format!("activity-{device_id}-{day}.json.gz")
}

/// "YYYY-MM-DD" (UTC) of a Unix-ms instant. Days are only used to split files.
pub fn utc_day(ms: i64) -> String {
    // Days → civil date (Howard Hinnant's algorithm).
    let z = ms.div_euclid(DAY_MS) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

/// Start of a UTC day in Unix ms ("YYYY-MM-DD" → ms).
pub fn utc_day_start(day: &str) -> Option<i64> {
    let mut it = day.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (it.next()??, it.next()??, it.next()??);
    // Civil date → days (inverse of the above).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * DAY_MS)
}

// ---------- Export (this computer → files) ----------

pub fn export_state(conn: &Connection, device_id: &str, device_name: &str, now: i64) -> rusqlite::Result<StateFile> {
    let projects = conn
        .prepare("SELECT id, name, color, archived, deleted, updated_at FROM projects")?
        .query_map([], |r| {
            Ok(ProjectRec {
                id: r.get(0)?,
                name: r.get(1)?,
                color: r.get(2)?,
                archived: r.get::<_, i64>(3)? != 0,
                deleted: r.get::<_, i64>(4)? != 0,
                updated_at: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let labels = conn
        .prepare(
            "SELECT id, project_id, description, start_ms, end_ms, source, device_id, deleted, updated_at
             FROM time_entries",
        )?
        .query_map([], |r| {
            Ok(LabelRec {
                id: r.get(0)?,
                project_id: r.get(1)?,
                description: r.get(2)?,
                start_ms: r.get(3)?,
                end_ms: r.get(4)?,
                source: r.get(5)?,
                device_id: r.get(6)?,
                deleted: r.get::<_, i64>(7)? != 0,
                updated_at: r.get(8)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(StateFile {
        format_version: FORMAT_VERSION,
        device_id: device_id.to_string(),
        device_name: device_name.to_string(),
        written_at: now,
        projects,
        labels,
    })
}

/// UTC days in which this computer's activity changed since `since_ms`.
pub fn changed_activity_days(conn: &Connection, device_id: &str, since_ms: i64) -> rusqlite::Result<Vec<String>> {
    let mut days: Vec<String> = conn
        .prepare("SELECT start_ms FROM activity_events WHERE device_id = ?1 AND end_ms >= ?2")?
        .query_map(params![device_id, since_ms], |r| r.get::<_, i64>(0))?
        .map(|r| r.map(utc_day))
        .collect::<rusqlite::Result<_>>()?;
    days.sort();
    days.dedup();
    Ok(days)
}

/// One UTC day of this computer's activity (events starting in that day).
pub fn export_activity_day(conn: &Connection, device_id: &str, day: &str) -> rusqlite::Result<ActivityFile> {
    let from = utc_day_start(day).unwrap_or(0);
    let events = conn
        .prepare(
            "SELECT id, device_id, start_ms, end_ms, app, title, url, context_kind, context
             FROM activity_events WHERE device_id = ?1 AND start_ms >= ?2 AND start_ms < ?3 ORDER BY start_ms",
        )?
        .query_map(params![device_id, from, from + DAY_MS], |r| {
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
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ActivityFile { format_version: FORMAT_VERSION, device_id: device_id.to_string(), day: day.to_string(), events })
}

// ---------- Import (files from other computers → this database) ----------

/// Last-write-wins merge. Returns how many records changed locally.
pub fn import_state(conn: &Connection, state: &StateFile) -> rusqlite::Result<usize> {
    let tx = conn.unchecked_transaction()?;
    let mut changed = 0;
    // Projects first: labels point to them.
    for p in &state.projects {
        changed += tx.execute(
            "INSERT INTO projects (id, name, color, archived, deleted, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, color = excluded.color,
               archived = excluded.archived, deleted = excluded.deleted, updated_at = excluded.updated_at
             WHERE excluded.updated_at > projects.updated_at",
            params![p.id, p.name, p.color, p.archived as i64, p.deleted as i64, p.updated_at],
        )?;
    }
    for l in &state.labels {
        let result = tx.execute(
            "INSERT INTO time_entries (id, project_id, description, start_ms, end_ms, source, device_id, deleted, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET project_id = excluded.project_id, description = excluded.description,
               start_ms = excluded.start_ms, end_ms = excluded.end_ms, deleted = excluded.deleted,
               updated_at = excluded.updated_at
             WHERE excluded.updated_at > time_entries.updated_at",
            params![l.id, l.project_id, l.description, l.start_ms, l.end_ms, l.source, l.device_id, l.deleted as i64, l.updated_at],
        );
        match result {
            Ok(n) => changed += n,
            // A label whose project we don't have (shouldn't happen): skip it, it comes back next sync.
            Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::ConstraintViolation => {}
            Err(e) => return Err(e),
        }
    }
    tx.commit()?;
    Ok(changed)
}

/// Inserts missing events and extends events that grew. Never touches this
/// computer's own events. Returns how many rows changed.
pub fn import_activity(conn: &Connection, file: &ActivityFile, own_device_id: &str) -> rusqlite::Result<usize> {
    if file.device_id == own_device_id {
        return Ok(0);
    }
    let tx = conn.unchecked_transaction()?;
    let mut changed = 0;
    for e in &file.events {
        changed += tx.execute(
            "INSERT INTO activity_events (id, device_id, start_ms, end_ms, app, title, url, context_kind, context)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET end_ms = excluded.end_ms WHERE excluded.end_ms > activity_events.end_ms",
            params![e.id, e.device_id, e.start_ms, e.end_ms, e.app, e.title, e.url, e.context_kind, e.context],
        )?;
    }
    tx.commit()?;
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    fn fresh() -> Connection {
        let path = std::env::temp_dir().join(format!("kairos-merge-{}.db", uuid::Uuid::new_v4()));
        db::open(&path).unwrap()
    }

    fn project(c: &Connection, id: &str, name: &str, updated_at: i64) {
        c.execute(
            "INSERT INTO projects (id, name, color, updated_at) VALUES (?1, ?2, '#257de0', ?3)",
            params![id, name, updated_at],
        )
        .unwrap();
    }

    fn event(c: &Connection, device: &str, start: i64, end: i64) -> String {
        let id = db::insert_event(
            c,
            &db::NewEvent { device_id: device, start_ms: start, app: "VS Code", title: "", url: None, context_kind: None, context: None },
        )
        .unwrap();
        db::set_event_end(c, &id, end).unwrap();
        id
    }

    #[test]
    fn utc_days_round_trip() {
        assert_eq!(utc_day(0), "1970-01-01");
        assert_eq!(utc_day(1_797_120_000_000), "2026-12-13"); // 2026-12-13T00:00:00Z
        assert_eq!(utc_day(1_797_120_000_000 - 1), "2026-12-12");
        assert_eq!(utc_day(-1), "1969-12-31");
        for day in ["2024-02-29", "2026-12-13", "2000-01-01", "2100-03-01"] {
            assert_eq!(utc_day(utc_day_start(day).unwrap()), day);
        }
        assert_eq!(utc_day_start("nonsense"), None);
    }

    #[test]
    fn state_merge_is_last_write_wins_and_idempotent() {
        let mac = fresh();
        let win = fresh();
        project(&mac, "p1", "Work", 100);
        project(&win, "p1", "Work (old)", 50);
        project(&win, "p2", "Thesis", 70);
        mac.execute(
            "INSERT INTO time_entries (id, project_id, start_ms, end_ms, source, updated_at) VALUES ('l1', 'p1', 0, 10, 'range', 100)",
            [],
        )
        .unwrap();

        // Windows receives the Mac state: newer project name wins, new label arrives.
        let from_mac = export_state(&mac, "mac", "MacBook", 1000).unwrap();
        assert_eq!(import_state(&win, &from_mac).unwrap(), 2);
        let names: Vec<String> = db::list_projects(&win).unwrap().into_iter().map(|p| p.name).collect();
        assert_eq!(names, vec!["Thesis", "Work"]);
        assert_eq!(db::labels_between(&win, 0, 100).unwrap().len(), 1);
        // Importing the same file again changes nothing.
        assert_eq!(import_state(&win, &from_mac).unwrap(), 0);

        // An older version never overwrites a newer one.
        let mut stale = from_mac.clone();
        stale.projects[0].name = "Stale".into();
        stale.projects[0].updated_at = 1;
        import_state(&win, &stale).unwrap();
        assert!(db::list_projects(&win).unwrap().iter().any(|p| p.name == "Work"));

        // Deletions travel as tombstones.
        db::delete_label(&mac, "l1").unwrap();
        import_state(&win, &export_state(&mac, "mac", "MacBook", 2000).unwrap()).unwrap();
        assert!(db::labels_between(&win, 0, 100).unwrap().is_empty());
    }

    #[test]
    fn activity_files_round_trip_and_grow() {
        let mac = fresh();
        let win = fresh();
        let day_start = utc_day_start("2026-12-13").unwrap();
        let id = event(&mac, "mac", day_start + 1000, day_start + 5000);
        event(&mac, "mac", day_start + DAY_MS + 10, day_start + DAY_MS + 20); // next day
        event(&mac, "other", day_start + 2000, day_start + 3000); // not mine: not exported

        assert_eq!(changed_activity_days(&mac, "mac", 0).unwrap(), vec!["2026-12-13", "2026-12-14"]);
        assert_eq!(changed_activity_days(&mac, "mac", day_start + DAY_MS).unwrap(), vec!["2026-12-14"]);

        let file = export_activity_day(&mac, "mac", "2026-12-13").unwrap();
        assert_eq!(file.events.len(), 1);
        assert_eq!(import_activity(&win, &file, "win").unwrap(), 1);
        assert_eq!(import_activity(&win, &file, "win").unwrap(), 0); // idempotent

        // The event kept growing on the Mac: the longer end wins.
        db::set_event_end(&mac, &id, day_start + 9000).unwrap();
        let file = export_activity_day(&mac, "mac", "2026-12-13").unwrap();
        assert_eq!(import_activity(&win, &file, "win").unwrap(), 1);
        assert_eq!(db::events_between(&win, 0, i64::MAX).unwrap()[0].end_ms, day_start + 9000);

        // A computer never imports its own activity back.
        assert_eq!(import_activity(&mac, &file, "mac").unwrap(), 0);
    }
}
