//! Dashboard numbers for a period (CLAUDE.md §6): what happened, no analysis.
//! Pure function over activity events and labels; fully unit-tested.

use crate::db::EventRow;
use crate::labels::LabelView;
use crate::summary::{self, clip_spans, overlap_total, total, union, Summary};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct ProjectTime {
    pub project_id: String,
    pub ms: i64,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct DayStat {
    pub start_ms: i64,
    pub end_ms: i64,
    /// Tracked computer time.
    pub active_ms: i64,
    /// Tracked time with no label on it.
    pub unlabeled_ms: i64,
    /// Labeled time per project (manual activities included), largest first.
    pub projects: Vec<ProjectTime>,
}

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Dashboard {
    pub from_ms: i64,
    pub to_ms: i64,
    pub active_ms: i64,
    /// All labeled time, manual activities included.
    pub labeled_ms: i64,
    pub unlabeled_ms: i64,
    pub projects: Vec<ProjectTime>,
    pub days: Vec<DayStat>,
    /// Apps / sites / workspaces over the whole period.
    pub summary: Summary,
}

fn overlap(a0: i64, a1: i64, b0: i64, b1: i64) -> i64 {
    (a1.min(b1) - a0.max(b0)).max(0)
}

fn by_project(map: HashMap<&str, i64>) -> Vec<ProjectTime> {
    let mut v: Vec<ProjectTime> = map
        .into_iter()
        .filter(|(_, ms)| *ms > 0)
        .map(|(id, ms)| ProjectTime { project_id: id.to_string(), ms })
        .collect();
    v.sort_by(|a, b| b.ms.cmp(&a.ms).then_with(|| a.project_id.cmp(&b.project_id)));
    v
}

/// `bounds` are the local midnights from the first day to the day after the
/// last (computed by the UI, which knows the time zone): N days → N+1 bounds.
pub fn build(events: &[EventRow], labels: &[LabelView], bounds: &[i64]) -> Dashboard {
    let from = bounds.first().copied().unwrap_or(0);
    let to = bounds.last().copied().unwrap_or(0);

    // Time covered by any computer, and by any label: each moment counts once.
    let active = union(events.iter().map(|e| (e.start_ms, e.end_ms)).collect());
    let labeled = union(labels.iter().map(|l| (l.start_ms, l.end_ms)).collect());

    let days: Vec<DayStat> = bounds
        .windows(2)
        .map(|w| {
            let (d0, d1) = (w[0], w[1]);
            let day_active = clip_spans(&active, d0, d1);
            let active_ms = total(&day_active);
            let labeled_active = overlap_total(&day_active, &clip_spans(&labeled, d0, d1));
            let mut projects: HashMap<&str, i64> = HashMap::new();
            for l in labels {
                if let Some(p) = l.project_id.as_deref() {
                    *projects.entry(p).or_default() += overlap(l.start_ms, l.end_ms, d0, d1);
                }
            }
            DayStat {
                start_ms: d0,
                end_ms: d1,
                active_ms,
                unlabeled_ms: (active_ms - labeled_active).max(0),
                projects: by_project(projects),
            }
        })
        .collect();

    let mut totals: HashMap<&str, i64> = HashMap::new();
    for l in labels {
        if let Some(p) = l.project_id.as_deref() {
            *totals.entry(p).or_default() += overlap(l.start_ms, l.end_ms, from, to);
        }
    }
    let projects = by_project(totals);

    Dashboard {
        from_ms: from,
        to_ms: to,
        active_ms: days.iter().map(|d| d.active_ms).sum(),
        labeled_ms: projects.iter().map(|p| p.ms).sum(),
        unlabeled_ms: days.iter().map(|d| d.unlabeled_ms).sum(),
        projects,
        days,
        summary: summary::summarize(events, from, to),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: i64 = 60 * 60 * 1000;
    const DAY: i64 = 24 * H;

    fn ev(from_h: i64, to_h: i64) -> EventRow {
        EventRow {
            id: format!("{from_h}"),
            device_id: "d".into(),
            start_ms: from_h * H,
            end_ms: to_h * H,
            app: "VS Code".into(),
            title: None,
            url: None,
            context_kind: Some("workspace".into()),
            context: Some("robopack".into()),
        }
    }

    fn label(project: &str, from_h: i64, to_h: i64) -> LabelView {
        LabelView {
            id: format!("{project}{from_h}"),
            project_id: Some(project.into()),
            description: None,
            start_ms: from_h * H,
            end_ms: to_h * H,
            open: false,
            source: "range".into(),
        }
    }

    #[test]
    fn per_day_and_totals() {
        // Day 1: 09–13 active, 09–11 Work. Day 2: 10–12 active, 10–12 Prod, plus a manual 14–15 Work.
        let events = vec![ev(9, 13), ev(DAY / H + 10, DAY / H + 12)];
        let labels = vec![
            label("work", 9, 11),
            label("prod", DAY / H + 10, DAY / H + 12),
            label("work", DAY / H + 14, DAY / H + 15),
        ];
        let d = build(&events, &labels, &[0, DAY, 2 * DAY]);
        assert_eq!(d.days.len(), 2);
        assert_eq!((d.days[0].active_ms, d.days[0].unlabeled_ms), (4 * H, 2 * H));
        assert_eq!(d.days[0].projects, vec![ProjectTime { project_id: "work".into(), ms: 2 * H }]);
        assert_eq!((d.days[1].active_ms, d.days[1].unlabeled_ms), (2 * H, 0));
        assert_eq!(d.days[1].projects.len(), 2);
        assert_eq!(d.active_ms, 6 * H);
        assert_eq!(d.labeled_ms, 5 * H); // manual hour included
        assert_eq!(d.unlabeled_ms, 2 * H);
        assert_eq!(d.projects[0], ProjectTime { project_id: "work".into(), ms: 3 * H });
        assert_eq!(d.summary.active_ms, 6 * H);
    }

    #[test]
    fn activity_across_midnight_is_split() {
        let events = vec![ev(23, 25)];
        let d = build(&events, &[label("work", 23, 25)], &[0, DAY, 2 * DAY]);
        assert_eq!(d.days[0].active_ms, H);
        assert_eq!(d.days[1].active_ms, H);
        assert_eq!(d.days[1].projects[0].ms, H);
        assert_eq!(d.unlabeled_ms, 0);
    }

    #[test]
    fn empty_period() {
        let d = build(&[], &[], &[0, DAY]);
        assert_eq!((d.active_ms, d.labeled_ms, d.unlabeled_ms), (0, 0, 0));
        assert!(d.projects.is_empty());
        assert_eq!(d.days.len(), 1);
    }

    #[test]
    fn two_computers_at_once_count_once() {
        // 10–11 on the Mac with a label, and a call on the PC at the same time.
        let mut pc = ev(10, 11);
        pc.device_id = "pc".into();
        pc.id = "pc".into();
        let d = build(&[ev(10, 11), pc], &[label("work", 10, 11)], &[0, DAY]);
        assert_eq!((d.active_ms, d.labeled_ms, d.unlabeled_ms), (H, H, 0));
    }
}
