//! Weekly recap file for analysis outside the app (the `/life-recap` skill reads
//! it from Drive, CLAUDE.md §5). Same numbers as the Dashboard for one
//! Monday–Sunday week in local time, with names instead of ids and minutes
//! instead of milliseconds. No window titles or URLs.

use crate::dashboard;
use crate::db::{self, EventRow};
use crate::labels::{self, LabelView};
use crate::summary::Item;
use chrono::{Datelike, Days, Local, NaiveDate, TimeZone};
use serde::Serialize;
use std::collections::HashMap;

pub const FORMAT_VERSION: u32 = 1;

#[derive(Debug, Serialize, PartialEq)]
pub struct NameMin {
    pub name: String,
    pub min: i64,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct RecapApp {
    pub name: String,
    pub min: i64,
    /// Sites (browsers) or VS Code projects.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub detail: Vec<NameMin>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct RecapLabel {
    /// Local "HH:MM".
    pub from: String,
    pub to: String,
    pub project: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Added by hand (time away from the computer).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub manual: bool,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct RecapDay {
    pub date: String,
    pub weekday: String,
    pub active_min: i64,
    pub unlabeled_min: i64,
    pub projects: Vec<NameMin>,
    pub labels: Vec<RecapLabel>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Recap {
    pub format_version: u32,
    /// ISO week, e.g. "2026-W51".
    pub week: String,
    /// Monday and Sunday, "YYYY-MM-DD".
    pub from: String,
    pub to: String,
    /// Computer that wrote this file, and when (local time).
    pub written_by: String,
    pub written_at: String,
    /// Computer time tracked this week.
    pub active_min: i64,
    /// Labeled time, manual activities included.
    pub labeled_min: i64,
    pub unlabeled_min: i64,
    pub projects: Vec<NameMin>,
    /// Tracked time per computer.
    pub devices: Vec<NameMin>,
    pub days: Vec<RecapDay>,
    pub apps: Vec<RecapApp>,
}

fn min(ms: i64) -> i64 {
    (ms + 30_000) / 60_000
}

pub fn file_name(device_id: &str, week: &str) -> String {
    format!("recap-{device_id}-{week}.json")
}

/// ISO week id, e.g. "2026-W51".
pub fn week_id(monday: NaiveDate) -> String {
    let w = monday.iso_week();
    format!("{}-W{:02}", w.year(), w.week())
}

/// Monday of the local week containing `ms`.
pub fn monday_of<Tz: TimeZone>(tz: &Tz, ms: i64) -> NaiveDate {
    let day = tz.timestamp_millis_opt(ms).earliest().map(|t| t.date_naive()).unwrap_or_default();
    day - Days::new(day.weekday().num_days_from_monday() as u64)
}

/// Local midnight of `day` in Unix ms (01:00 when midnight doesn't exist because of DST).
pub fn midnight<Tz: TimeZone>(tz: &Tz, day: NaiveDate) -> i64 {
    let at = |h| day.and_hms_opt(h, 0, 0).and_then(|t| tz.from_local_datetime(&t).earliest());
    at(0).or_else(|| at(1)).map(|t| t.timestamp_millis()).unwrap_or(0)
}

/// The 8 local midnights from Monday to the next Monday.
pub fn week_bounds<Tz: TimeZone>(tz: &Tz, monday: NaiveDate) -> Vec<i64> {
    (0..=7).map(|i| midnight(tz, monday + Days::new(i))).collect()
}

fn names(ids: &[dashboard::ProjectTime], projects: &HashMap<String, String>) -> Vec<NameMin> {
    ids.iter()
        .map(|p| NameMin { name: projects.get(&p.project_id).cloned().unwrap_or_else(|| "?".into()), min: min(p.ms) })
        .filter(|p| p.min > 0)
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn build<Tz: TimeZone>(
    tz: &Tz,
    monday: NaiveDate,
    events: &[EventRow],
    labels: &[LabelView],
    projects: &HashMap<String, String>,
    devices: &HashMap<String, String>,
    written_by: &str,
    now_ms: i64,
) -> Recap
where
    Tz::Offset: std::fmt::Display,
{
    let bounds = week_bounds(tz, monday);
    let (from, to) = (bounds[0], bounds[7]);
    let dash = dashboard::build(events, labels, &bounds);
    let clock = |ms: i64| tz.timestamp_millis_opt(ms).earliest().map(|t| t.format("%H:%M").to_string()).unwrap_or_default();

    let days = dash
        .days
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let date = monday + Days::new(i as u64);
            let mut day_labels: Vec<&LabelView> =
                labels.iter().filter(|l| l.start_ms >= d.start_ms && l.start_ms < d.end_ms).collect();
            day_labels.sort_by_key(|l| l.start_ms);
            RecapDay {
                date: date.to_string(),
                weekday: date.format("%a").to_string(),
                active_min: min(d.active_ms),
                unlabeled_min: min(d.unlabeled_ms),
                projects: names(&d.projects, projects),
                labels: day_labels
                    .into_iter()
                    .map(|l| RecapLabel {
                        from: clock(l.start_ms),
                        to: clock(l.end_ms),
                        project: l.project_id.as_ref().and_then(|p| projects.get(p)).cloned().unwrap_or_else(|| "?".into()),
                        description: l.description.clone().filter(|s| !s.trim().is_empty()),
                        manual: l.source == "manual",
                    })
                    .collect(),
            }
        })
        .collect();

    let mut per_device: HashMap<&str, i64> = HashMap::new();
    for e in events {
        *per_device.entry(&e.device_id).or_default() += (e.end_ms.min(to) - e.start_ms.max(from)).max(0);
    }
    let mut device_list: Vec<NameMin> = per_device
        .into_iter()
        .map(|(id, ms)| NameMin { name: devices.get(id).cloned().unwrap_or_else(|| id.to_string()), min: min(ms) })
        .filter(|d| d.min > 0)
        .collect();
    device_list.sort_by(|a, b| b.min.cmp(&a.min).then_with(|| a.name.cmp(&b.name)));

    let app = |i: &Item| RecapApp {
        name: i.name.clone(),
        min: min(i.ms),
        detail: i.children.iter().map(|c| NameMin { name: c.name.clone(), min: min(c.ms) }).collect(),
    };

    Recap {
        format_version: FORMAT_VERSION,
        week: week_id(monday),
        from: monday.to_string(),
        to: (monday + Days::new(6)).to_string(),
        written_by: written_by.to_string(),
        written_at: tz.timestamp_millis_opt(now_ms).earliest().map(|t| t.to_rfc3339()).unwrap_or_default(),
        active_min: min(dash.active_ms),
        labeled_min: min(dash.labeled_ms),
        unlabeled_min: min(dash.unlabeled_ms),
        projects: names(&dash.projects, projects),
        devices: device_list,
        days,
        apps: dash.summary.apps.iter().map(app).collect(),
    }
}

/// The recap of one local week, from the database (held only while reading).
pub fn for_week(
    db: &db::Db,
    monday: NaiveDate,
    devices: &HashMap<String, String>,
    written_by: &str,
    now_ms: i64,
) -> Result<Recap, String> {
    let bounds = week_bounds(&Local, monday);
    let (from, to) = (bounds[0], bounds[7]);
    let (events, labels, projects) = {
        let conn = db.lock().unwrap_or_else(|e| e.into_inner());
        let projects: HashMap<String, String> =
            db::list_projects(&conn).map_err(|e| e.to_string())?.into_iter().map(|p| (p.id, p.name)).collect();
        (db::events_between(&conn, from, to).map_err(|e| e.to_string())?, labels::list(&conn, from, to, now_ms)?, projects)
    };
    Ok(build(&Local, monday, &events, &labels, &projects, devices, written_by, now_ms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    const H: i64 = 60 * 60 * 1000;

    fn ev(device: &str, from: i64, to: i64, app: &str, context: Option<&str>) -> EventRow {
        EventRow {
            id: format!("{device}{from}"),
            device_id: device.into(),
            start_ms: from,
            end_ms: to,
            app: app.into(),
            title: Some("secret title".into()),
            url: Some("https://example.com/?token=secret".into()),
            context_kind: context.map(|_| "workspace".into()),
            context: context.map(Into::into),
        }
    }

    #[test]
    fn week_id_and_bounds() {
        let tz = FixedOffset::east_opt(3600).unwrap();
        // Wednesday 2026-12-16 10:00 UTC → week starting Monday 2026-12-14.
        let wed = NaiveDate::from_ymd_opt(2026, 12, 16).unwrap().and_hms_opt(10, 0, 0).unwrap().and_utc().timestamp_millis();
        let monday = monday_of(&tz, wed);
        assert_eq!(monday.to_string(), "2026-12-14");
        assert_eq!(week_id(monday), "2026-W51");
        let b = week_bounds(&tz, monday);
        assert_eq!(b.len(), 8);
        assert_eq!(b[1] - b[0], 24 * H);
        // Local midnight = 23:00 UTC of the day before.
        let utc_midnight = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap().and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp_millis();
        assert_eq!(b[0], utc_midnight - H);
    }

    #[test]
    fn recap_has_names_minutes_and_no_titles() {
        let tz = FixedOffset::east_opt(3600).unwrap();
        let monday = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let day0 = week_bounds(&tz, monday)[0];
        // Monday 09:00–11:00 local on the Mac, 14:00–15:00 on the PC.
        let events = vec![
            ev("mac", day0 + 9 * H, day0 + 11 * H, "VS Code", Some("kairos")),
            ev("pc", day0 + 14 * H, day0 + 15 * H, "Edge", None),
        ];
        let labels = vec![
            LabelView {
                id: "l1".into(),
                project_id: Some("p1".into()),
                description: Some("zoom".into()),
                start_ms: day0 + 9 * H,
                end_ms: day0 + 10 * H,
                open: false,
                source: "session".into(),
            },
            LabelView {
                id: "l2".into(),
                project_id: Some("p1".into()),
                description: None,
                start_ms: day0 + 17 * H,
                end_ms: day0 + 18 * H,
                open: false,
                source: "manual".into(),
            },
        ];
        let projects = HashMap::from([("p1".to_string(), "Kairos".to_string())]);
        let devices = HashMap::from([("mac".to_string(), "MacBook".to_string())]);
        let r = build(&tz, monday, &events, &labels, &projects, &devices, "MacBook", day0 + 20 * H);

        assert_eq!(r.week, "2026-W51");
        assert_eq!((r.from.as_str(), r.to.as_str()), ("2026-12-14", "2026-12-20"));
        assert_eq!((r.active_min, r.labeled_min, r.unlabeled_min), (180, 120, 120));
        assert_eq!(r.projects, vec![NameMin { name: "Kairos".into(), min: 120 }]);
        // Unknown device ids are shown as they are.
        assert_eq!(r.devices[0], NameMin { name: "MacBook".into(), min: 120 });
        assert_eq!(r.devices[1].name, "pc");
        assert_eq!(r.days.len(), 7);
        assert_eq!((r.days[0].weekday.as_str(), r.days[0].active_min), ("Mon", 180));
        assert_eq!(r.days[0].labels[0].from, "09:00");
        assert_eq!(r.days[0].labels[0].description.as_deref(), Some("zoom"));
        assert!(r.days[0].labels[1].manual);
        assert_eq!(r.apps[0].name, "VS Code");
        assert_eq!(r.apps[0].detail[0].name, "kairos");

        let json = serde_json::to_string(&r).unwrap();
        assert!(!json.contains("secret"));
    }
}
