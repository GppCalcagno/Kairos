//! Sessions and readable summaries (CLAUDE.md §4).
//!
//! - A **session** is a run of activity events with gaps shorter than `SESSION_GAP_MS`.
//! - A **summary** of any time range is hierarchical: apps, and under browsers /
//!   editors their sites / workspaces. Anti-fragmentation: at most `MAX_ITEMS` per
//!   level, small items folded into "other".
//!
//! Pure functions over `EventRow`s: no DB, no OS. Fully unit-tested.

use crate::db::EventRow;
use serde::Serialize;
use std::collections::HashMap;

/// A pause longer than the session gap starts a new session. The user picks it
/// in Settings (minutes); this is the default.
pub const DEFAULT_SESSION_GAP_MIN: u64 = 5;
pub const SESSION_GAP_CHOICES_MIN: [u64; 4] = [2, 5, 10, 15];
/// At most this many items per level; the rest goes into "other".
const MAX_ITEMS: usize = 5;
/// An item is shown on its own only if it lasts at least this long…
const MIN_ITEM_MS: i64 = 2 * 60 * 1000;
/// …(or 10% of a short range, so a 4-minute session still shows its parts)…
const MIN_ITEM_SHARE_SHORT: f64 = 0.10;
/// …and at least this share of the range.
const MIN_ITEM_SHARE: f64 = 0.03;

pub const OTHER: &str = "other";
pub const OTHER_APPS: &str = "other apps";

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Item {
    pub name: String,
    /// "site" | "workspace" for children; None for apps and "other".
    pub kind: Option<String>,
    pub ms: i64,
    pub children: Vec<Item>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Summary {
    pub start_ms: i64,
    pub end_ms: i64,
    /// First and last tracked moment inside the range (None when empty).
    pub first_ms: Option<i64>,
    pub last_ms: Option<i64>,
    /// Time actually tracked inside the range (gaps excluded).
    pub active_ms: i64,
    /// e.g. "VS Code (robopack) · github.com". Empty when there is no activity.
    pub headline: String,
    /// How many times the foreground app changed.
    pub switches: u32,
    pub apps: Vec<Item>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Session {
    pub start_ms: i64,
    pub end_ms: i64,
    pub summary: Summary,
}

/// Events clipped to [from, to); events with no overlap are dropped.
fn clip(events: &[EventRow], from: i64, to: i64) -> Vec<EventRow> {
    let mut out: Vec<EventRow> = events
        .iter()
        .filter_map(|e| {
            let s = e.start_ms.max(from);
            let t = e.end_ms.min(to);
            (t > s).then(|| EventRow { start_ms: s, end_ms: t, ..e.clone() })
        })
        .collect();
    out.sort_by_key(|e| e.start_ms);
    out
}

// ---------- Time spans ----------
// Two computers can be active at the same moment (a video on one, work on the
// other): "active time" is the time covered by any of them, counted once.

/// Sorted, non-overlapping spans covering the same time as `spans`.
pub fn union(mut spans: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    spans.retain(|(a, b)| b > a);
    spans.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::with_capacity(spans.len());
    for (a, b) in spans {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The part of `union` spans inside [from, to).
pub fn clip_spans(spans: &[(i64, i64)], from: i64, to: i64) -> Vec<(i64, i64)> {
    // Union spans are sorted by both start and end: find the slice by binary search.
    let first = spans.partition_point(|s| s.1 <= from);
    let last = spans.partition_point(|s| s.0 < to);
    spans[first..last.max(first)].iter().map(|&(a, b)| (a.max(from), b.min(to))).filter(|(a, b)| b > a).collect()
}

pub fn total(spans: &[(i64, i64)]) -> i64 {
    spans.iter().map(|(a, b)| b - a).sum()
}

/// Time covered by both (two `union` results).
pub fn overlap_total(a: &[(i64, i64)], b: &[(i64, i64)]) -> i64 {
    let (mut i, mut j, mut sum) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        sum += (a[i].1.min(b[j].1) - a[i].0.max(b[j].0)).max(0);
        if a[i].1 < b[j].1 { i += 1 } else { j += 1 }
    }
    sum
}

/// Groups activity in [from, to) into sessions, each with its summary.
pub fn sessions(events: &[EventRow], from: i64, to: i64, gap_ms: i64) -> Vec<Session> {
    let events = clip(events, from, to);
    let mut groups: Vec<Vec<EventRow>> = Vec::new();
    let mut last_end = i64::MIN;
    for e in events {
        if groups.is_empty() || e.start_ms - last_end > gap_ms {
            groups.push(Vec::new());
        }
        last_end = last_end.max(e.end_ms);
        groups.last_mut().expect("just pushed").push(e);
    }
    groups
        .into_iter()
        .map(|g| {
            let start = g.first().map(|e| e.start_ms).unwrap_or(from);
            let end = g.iter().map(|e| e.end_ms).max().unwrap_or(to);
            Session { start_ms: start, end_ms: end, summary: summarize(&g, start, end) }
        })
        .collect()
}

/// Hierarchical summary of whatever happened in [from, to).
pub fn summarize(events: &[EventRow], from: i64, to: i64) -> Summary {
    let events = clip(events, from, to);
    let active_ms = total(&union(events.iter().map(|e| (e.start_ms, e.end_ms)).collect()));

    // app → (total ms, context → ms, context kind)
    type AppAcc<'a> = (i64, HashMap<&'a str, i64>, Option<&'a str>);
    let mut apps: HashMap<&str, AppAcc> = HashMap::new();
    for e in &events {
        let ms = e.end_ms - e.start_ms;
        let entry = apps.entry(e.app.as_str()).or_default();
        entry.0 += ms;
        if let Some(c) = e.context.as_deref() {
            *entry.1.entry(c).or_default() += ms;
            entry.2 = e.context_kind.as_deref();
        }
    }

    let items: Vec<Item> = apps
        .into_iter()
        .map(|(app, (ms, contexts, kind))| {
            let mut children: Vec<Item> = contexts
                .into_iter()
                .map(|(c, ms)| Item {
                    name: c.to_string(),
                    kind: kind.map(str::to_string),
                    ms,
                    children: vec![],
                })
                .collect();
            // Time in this app with no recognizable context (e.g. a "new tab").
            let unattributed = ms - children.iter().map(|c| c.ms).sum::<i64>();
            if unattributed > 0 && !children.is_empty() {
                children.push(other(OTHER, unattributed));
            }
            let mut children = fold(children, active_ms, OTHER);
            // Children that are only "other" say nothing.
            if children.iter().all(|c| c.name == OTHER) {
                children.clear();
            }
            children.retain(|c| c.ms > 0);
            Item { name: app.to_string(), kind: None, ms, children }
        })
        .collect();
    let apps = fold(items, active_ms, OTHER_APPS);

    let switches = events
        .windows(2)
        .filter(|w| w[0].app != w[1].app)
        .count() as u32;

    Summary {
        start_ms: from,
        end_ms: to,
        first_ms: events.first().map(|e| e.start_ms),
        last_ms: events.iter().map(|e| e.end_ms).max(),
        active_ms,
        headline: headline(&apps, active_ms),
        switches,
        apps,
    }
}

fn other(name: &str, ms: i64) -> Item {
    Item { name: name.to_string(), kind: None, ms, children: vec![] }
}

/// Sorts by time and folds small or excess items into `other_name` (always last).
fn fold(mut items: Vec<Item>, total_ms: i64, other_name: &str) -> Vec<Item> {
    items.sort_by(|a, b| b.ms.cmp(&a.ms).then_with(|| a.name.cmp(&b.name)));
    let min_ms = (MIN_ITEM_MS as f64)
        .min(total_ms as f64 * MIN_ITEM_SHARE_SHORT)
        .max(total_ms as f64 * MIN_ITEM_SHARE);
    let mut kept = Vec::new();
    let mut other_ms = 0;
    for it in items {
        let is_other = it.name == other_name;
        if !is_other && kept.len() < MAX_ITEMS && it.ms as f64 >= min_ms {
            kept.push(it);
        } else {
            other_ms += it.ms;
        }
    }
    if other_ms > 0 {
        kept.push(other(other_name, other_ms));
    }
    kept
}

/// "VS Code (robopack) · github.com": the one or two things that took most of the time.
fn headline(apps: &[Item], active_ms: i64) -> String {
    let mut parts: Vec<(String, i64)> = Vec::new();
    for app in apps.iter().filter(|a| a.name != OTHER_APPS) {
        let named: Vec<&Item> = app.children.iter().filter(|c| c.name != OTHER).collect();
        if named.is_empty() {
            parts.push((app.name.clone(), app.ms));
        }
        for c in named {
            let label = match c.kind.as_deref() {
                Some("workspace") => format!("{} ({})", app.name, c.name),
                _ => c.name.clone(),
            };
            parts.push((label, c.ms));
        }
    }
    parts.sort_by_key(|p| std::cmp::Reverse(p.1));
    parts
        .into_iter()
        .enumerate()
        .filter(|(i, (_, ms))| *i == 0 || *ms as f64 >= active_ms as f64 * 0.15)
        .take(2)
        .map(|(_, (label, _))| label)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// End of an open label (one created on a session that was still going on).
/// `spans` is the activity of the computer that created it, from the label
/// start on, sorted by start. The label follows the session that begins at (or
/// within a gap of) its start. Returns the end and whether the session is over,
/// i.e. the end can be stored for good.
pub fn open_label_end(label_start: i64, spans: &[(i64, i64)], now: i64, gap_ms: i64) -> (i64, bool) {
    let mut end = label_start;
    for &(start, stop) in spans {
        if start.max(label_start) - end > gap_ms {
            break; // a later session
        }
        end = end.max(stop);
    }
    (end, now - end > gap_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60 * 1000;

    fn ev(start_min: i64, end_min: i64, app: &str, ctx: Option<(&str, &str)>) -> EventRow {
        EventRow {
            id: format!("{start_min}-{app}"),
            device_id: "d".into(),
            start_ms: start_min * MIN,
            end_ms: end_min * MIN,
            app: app.into(),
            title: None,
            url: None,
            context_kind: ctx.map(|c| c.0.to_string()),
            context: ctx.map(|c| c.1.to_string()),
        }
    }
    fn ws(n: &str) -> Option<(&str, &str)> {
        Some(("workspace", n))
    }
    fn site(n: &str) -> Option<(&str, &str)> {
        Some(("site", n))
    }

    /// The default session gap (5 minutes).
    const GAP: i64 = DEFAULT_SESSION_GAP_MIN as i64 * MIN;

    #[test]
    fn sessions_split_on_long_gaps_only() {
        let evs = vec![
            ev(0, 10, "VS Code", ws("robopack")),
            ev(13, 20, "Chrome", site("github.com")), // 3-minute gap: same session
            ev(30, 40, "Telegram", None),             // 10-minute gap: new session
        ];
        let s = sessions(&evs, 0, 24 * 60 * MIN, GAP);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].start_ms, s[0].end_ms), (0, 20 * MIN));
        assert_eq!(s[0].summary.active_ms, 17 * MIN);
        assert_eq!((s[1].start_ms, s[1].end_ms), (30 * MIN, 40 * MIN));
        // With a 15-minute gap the 10-minute pause no longer splits the session.
        assert_eq!(sessions(&evs, 0, 24 * 60 * MIN, 15 * MIN).len(), 1);
    }

    #[test]
    fn sessions_are_clipped_to_the_day() {
        let evs = vec![ev(-30, 30, "VS Code", ws("robopack"))];
        let s = sessions(&evs, 0, 24 * 60 * MIN, GAP);
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].start_ms, s[0].end_ms), (0, 30 * MIN));
        assert_eq!(s[0].summary.active_ms, 30 * MIN);
    }

    #[test]
    fn hierarchical_summary_like_the_spec() {
        let evs = vec![
            ev(0, 52, "VS Code", ws("robopack")),
            ev(52, 65, "VS Code", ws("tg_tracker")),
            ev(65, 83, "Chrome", site("github.com")),
            ev(83, 98, "Chrome", site("siemens.com")),
            ev(98, 99, "Chrome", site("reddit.com")), // 1 min → other
            ev(99, 100, "Chrome", None),              // new tab → other
            ev(100, 114, "Telegram", None),
            ev(114, 115, "Finder", None), // 1 min → other apps
        ];
        let s = summarize(&evs, 0, 24 * 60 * MIN);
        assert_eq!(s.active_ms, 115 * MIN);
        assert_eq!((s.first_ms, s.last_ms), (Some(0), Some(115 * MIN)));
        let names: Vec<&str> = s.apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["VS Code", "Chrome", "Telegram", OTHER_APPS]);
        let vs = &s.apps[0];
        assert_eq!(vs.ms, 65 * MIN);
        assert_eq!(vs.children[0].name, "robopack");
        assert_eq!(vs.children[0].kind.as_deref(), Some("workspace"));
        assert_eq!(vs.children[1].name, "tg_tracker");
        let chrome: Vec<(&str, i64)> = s.apps[1].children.iter().map(|c| (c.name.as_str(), c.ms / MIN)).collect();
        assert_eq!(chrome, vec![("github.com", 18), ("siemens.com", 15), (OTHER, 2)]);
        assert!(s.apps[2].children.is_empty());
        assert_eq!(s.apps[3].ms, MIN);
        assert_eq!(s.headline, "VS Code (robopack) · github.com");
        assert_eq!(s.switches, 3); // VS Code → Chrome → Telegram → Finder
    }

    #[test]
    fn at_most_five_items_per_level() {
        let evs: Vec<EventRow> = (0..8)
            .map(|i| ev(i * 10, i * 10 + 10, &format!("App{i}"), None))
            .collect();
        let s = summarize(&evs, 0, 80 * MIN);
        assert_eq!(s.apps.len(), 6);
        assert_eq!(s.apps[5].name, OTHER_APPS);
        assert_eq!(s.apps[5].ms, 30 * MIN);
    }

    #[test]
    fn short_sessions_still_show_their_parts() {
        // 4 minutes total: 1-minute items are 25% each, so they stay visible.
        let evs = vec![
            ev(0, 2, "VS Code", ws("robopack")),
            ev(2, 3, "Chrome", site("github.com")),
            ev(3, 4, "Telegram", None),
        ];
        let s = summarize(&evs, 0, 4 * MIN);
        let names: Vec<&str> = s.apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["VS Code", "Chrome", "Telegram"]);
    }

    #[test]
    fn only_other_children_are_dropped() {
        let evs = vec![
            ev(0, 30, "Chrome", None),
            ev(30, 31, "Chrome", site("a.com")),
        ];
        let s = summarize(&evs, 0, 31 * MIN);
        assert!(s.apps[0].children.is_empty());
        assert_eq!(s.headline, "Chrome");
    }

    #[test]
    fn open_label_follows_its_session() {
        let evs = vec![ev(0, 30, "VS Code", ws("robopack")), ev(32, 50, "Chrome", site("github.com"))];
        // Still working at minute 51: the label reaches the last activity, not closed yet.
        let spans = |evs: &[EventRow]| evs.iter().map(|e| (e.start_ms, e.end_ms)).collect::<Vec<_>>();
        let s = spans(&evs);
        assert_eq!(open_label_end(0, &s, 51 * MIN, GAP), (50 * MIN, false));
        // At minute 60 the session is over (10 min without activity): close it at 50.
        assert_eq!(open_label_end(0, &s, 60 * MIN, GAP), (50 * MIN, true));
        // A later session does not extend the label.
        let evs2 = [evs.clone(), vec![ev(70, 80, "Telegram", None)]].concat();
        assert_eq!(open_label_end(0, &spans(&evs2), 81 * MIN, GAP), (50 * MIN, true));
        // Activity that began before the label start still counts from the start.
        assert_eq!(open_label_end(10 * MIN, &spans(&evs), 51 * MIN, GAP), (50 * MIN, false));
        // No activity at all after the start.
        assert_eq!(open_label_end(100 * MIN, &[], 101 * MIN, GAP), (100 * MIN, false));
        assert_eq!(open_label_end(100 * MIN, &[], 120 * MIN, GAP), (100 * MIN, true));
    }

    #[test]
    fn empty_range() {
        let s = summarize(&[], 0, 60 * MIN);
        assert_eq!(s.active_ms, 0);
        assert_eq!((s.first_ms, s.last_ms), (None, None));
        assert!(s.apps.is_empty());
        assert_eq!(s.headline, "");
        assert!(sessions(&[], 0, 60 * MIN, GAP).is_empty());
    }

    #[test]
    fn spans_union_clip_and_overlap() {
        let u = union(vec![(5, 8), (0, 3), (2, 4), (10, 12), (7, 9)]);
        assert_eq!(u, vec![(0, 4), (5, 9), (10, 12)]);
        assert_eq!(total(&u), 10);
        assert_eq!(clip_spans(&u, 3, 11), vec![(3, 4), (5, 9), (10, 11)]);
        assert_eq!(clip_spans(&u, 20, 30), vec![]);
        assert_eq!(overlap_total(&u, &[(1, 6), (11, 20)]), 3 + 1 + 1);
    }

    #[test]
    fn two_computers_at_once_count_once() {
        let mut pc = ev(0, 60, "Chrome", site("youtube.com"));
        pc.device_id = "pc".into();
        let s = summarize(&[ev(0, 60, "VS Code", ws("robopack")), pc], 0, 60 * MIN);
        assert_eq!(s.active_ms, 60 * MIN);
    }
}
