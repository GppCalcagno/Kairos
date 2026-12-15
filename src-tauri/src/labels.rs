//! Label rules (CLAUDE.md §1, §8):
//! - every label has exactly one project (description optional);
//! - **one label per moment**: labels never overlap;
//! - an *open* label (created on a session still going on) follows that session
//!   until it ends; a newer label starting later takes over from it.

use crate::db::{self, Label};
use crate::summary;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A label as the UI sees it: open labels get their current end and `open: true`.
#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct LabelView {
    pub id: String,
    pub project_id: Option<String>,
    pub description: Option<String>,
    pub start_ms: i64,
    pub end_ms: i64,
    pub open: bool,
    pub source: String,
}

#[derive(Debug, Deserialize)]
pub struct NewLabel {
    pub project_id: String,
    pub description: Option<String>,
    pub start_ms: i64,
    /// None = follow the ongoing session until it ends.
    pub end_ms: Option<i64>,
    pub source: String,
}

type R<T> = Result<T, String>;

fn err(e: rusqlite::Error) -> String {
    e.to_string()
}

fn clean(description: Option<&str>) -> Option<String> {
    description.map(str::trim).filter(|d| !d.is_empty()).map(str::to_string)
}

/// Closes open labels whose session is over (storing their end); returns the
/// current end of those still open.
pub fn resolve_open(conn: &Connection, now: i64) -> R<HashMap<String, i64>> {
    let mut open_ends = HashMap::new();
    let gap = db::session_gap_ms(conn);
    for l in db::open_labels(conn).map_err(err)? {
        let events = db::events_between(conn, l.start_ms, now + 1).map_err(err)?;
        let sessions = summary::sessions(&events, l.start_ms, now + 1, gap);
        let (end, closed) = summary::open_label_end(l.start_ms, &sessions, now, gap);
        if closed {
            db::set_label_end(conn, &l.id, end).map_err(err)?;
        } else {
            open_ends.insert(l.id, end);
        }
    }
    Ok(open_ends)
}

fn view(l: Label, open_ends: &HashMap<String, i64>) -> LabelView {
    let open_end = open_ends.get(&l.id).copied();
    LabelView {
        end_ms: l.end_ms.or(open_end).unwrap_or(l.start_ms),
        open: open_end.is_some(),
        id: l.id,
        project_id: l.project_id,
        description: l.description,
        start_ms: l.start_ms,
        source: l.source,
    }
}

pub fn list(conn: &Connection, from_ms: i64, to_ms: i64, now: i64) -> R<Vec<LabelView>> {
    let open_ends = resolve_open(conn, now)?;
    Ok(db::labels_between(conn, from_ms, to_ms)
        .map_err(err)?
        .into_iter()
        .map(|l| view(l, &open_ends))
        .filter(|l| l.end_ms > l.start_ms)
        .collect())
}

pub fn create(conn: &Connection, input: &NewLabel, device_id: &str, now: i64) -> R<String> {
    if input.project_id.trim().is_empty() {
        return Err("Choose a project for the label.".into());
    }
    let end = input.end_ms.unwrap_or(now);
    if end <= input.start_ms {
        return Err("The end must be after the start.".into());
    }

    let mut open_ends = resolve_open(conn, now)?;
    // A newer label takes over from an open label that started earlier:
    // the open one stops where the new one begins (or at its last activity).
    for l in db::open_labels(conn).map_err(err)? {
        if l.start_ms < input.start_ms {
            let current_end = open_ends.remove(&l.id).unwrap_or(l.start_ms);
            db::set_label_end(conn, &l.id, current_end.min(input.start_ms)).map_err(err)?;
        }
    }

    // One label per moment.
    let clash = db::labels_between(conn, input.start_ms, end)
        .map_err(err)?
        .into_iter()
        .map(|l| view(l, &open_ends))
        .any(|l| l.start_ms < end && l.end_ms > input.start_ms);
    if clash {
        return Err("Part of this time already has a label: a moment can have only one label.".into());
    }

    let label = Label {
        id: uuid::Uuid::new_v4().to_string(),
        project_id: Some(input.project_id.clone()),
        description: clean(input.description.as_deref()),
        start_ms: input.start_ms,
        end_ms: input.end_ms,
        source: input.source.clone(),
    };
    db::insert_label(conn, &label, device_id).map_err(err)?;
    Ok(label.id)
}

/// Changes project/description; the time range stays the same.
pub fn update_text(conn: &Connection, id: &str, project_id: &str, description: Option<&str>) -> R<()> {
    if project_id.trim().is_empty() {
        return Err("Choose a project for the label.".into());
    }
    db::update_label_text(conn, id, project_id, clean(description).as_deref()).map_err(err)
}

/// Stops an open label now (at the session's last activity), so the rest of
/// the session can get a different label.
pub fn end_now(conn: &Connection, id: &str, now: i64) -> R<()> {
    let open_ends = resolve_open(conn, now)?;
    if let Some(end) = open_ends.get(id) {
        db::set_label_end(conn, id, *end).map_err(err)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60 * 1000;

    /// Temporary DB with one project, "Work" (id "work").
    fn setup() -> Connection {
        let path = std::env::temp_dir().join(format!("kairos-labels-{}.db", uuid::Uuid::new_v4()));
        let c = db::open(&path).unwrap();
        c.execute("INSERT INTO projects (id, name, color, updated_at) VALUES ('work', 'Work', '#000', 0)", [])
            .unwrap();
        c
    }

    /// One continuous activity event from `from` to `to` minutes.
    fn activity(c: &Connection, from: i64, to: i64) {
        let id = db::insert_event(
            c,
            &db::NewEvent {
                device_id: "d",
                start_ms: from * MIN,
                app: "VS Code",
                title: "",
                url: None,
                context_kind: None,
                context: None,
            },
        )
        .unwrap();
        db::set_event_end(c, &id, to * MIN).unwrap();
    }

    fn new(from: i64, to: Option<i64>) -> NewLabel {
        NewLabel {
            project_id: "work".into(),
            description: Some(" robopack ".into()),
            start_ms: from * MIN,
            end_ms: to.map(|t| t * MIN),
            source: "range".into(),
        }
    }

    fn ranges(c: &Connection, now_min: i64) -> Vec<(i64, i64, bool)> {
        list(c, 0, 24 * 60 * MIN, now_min * MIN)
            .unwrap()
            .into_iter()
            .map(|l| (l.start_ms / MIN, l.end_ms / MIN, l.open))
            .collect()
    }

    #[test]
    fn one_label_per_moment() {
        let c = setup();
        create(&c, &new(600, Some(720)), "d", 1000 * MIN).unwrap(); // 10:00–12:00
        assert!(create(&c, &new(660, Some(780)), "d", 1000 * MIN).is_err()); // 11–13 overlaps
        assert!(create(&c, &new(540, Some(601)), "d", 1000 * MIN).is_err()); // 9–10:01 overlaps
        create(&c, &new(720, Some(780)), "d", 1000 * MIN).unwrap(); // 12–13 touches: fine
        assert_eq!(ranges(&c, 1000), vec![(600, 720, false), (720, 780, false)]);
        assert_eq!(list(&c, 0, i64::MAX, 0).unwrap()[0].description.as_deref(), Some("robopack"));
    }

    #[test]
    fn project_is_required_and_times_must_make_sense() {
        let c = setup();
        let mut l = new(0, Some(10));
        l.project_id = " ".into();
        assert!(create(&c, &l, "d", MIN).is_err());
        assert!(create(&c, &new(10, Some(5)), "d", 20 * MIN).is_err());
        assert!(update_text(&c, "x", "", None).is_err());
    }

    #[test]
    fn open_label_follows_session_and_newer_label_takes_over() {
        let c = setup();
        activity(&c, 0, 30);
        create(&c, &new(0, None), "d", 30 * MIN).unwrap();
        assert_eq!(ranges(&c, 30), vec![(0, 30, true)]);
        // Working on something else since minute 20: label 20–30.
        create(&c, &new(20, Some(30)), "d", 30 * MIN).unwrap();
        assert_eq!(ranges(&c, 30), vec![(0, 20, false), (20, 30, false)]);
    }

    #[test]
    fn open_label_can_be_ended_now() {
        let c = setup();
        activity(&c, 0, 30);
        create(&c, &new(0, None), "d", 30 * MIN).unwrap();
        let id = list(&c, 0, i64::MAX, 30 * MIN).unwrap()[0].id.clone();
        end_now(&c, &id, 30 * MIN).unwrap();
        // More activity later in the same session no longer extends it.
        activity(&c, 30, 40);
        assert_eq!(ranges(&c, 40), vec![(0, 30, false)]);
        create(&c, &new(30, Some(40)), "d", 40 * MIN).unwrap();
    }
}
