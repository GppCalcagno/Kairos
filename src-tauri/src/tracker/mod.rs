//! Background tracker: at an adaptive interval it looks at the foreground
//! window and extends the current activity event, or starts a new one.
//!
//! Battery: the interval is the user's choice (2/5/10 s) while working, at
//! least 4 s on battery, and 10 s when away or locked. The open event is kept
//! in memory and written to the database every 30 s (and at every change).
//!
//! The decision logic (`TrackerCore::step`, `next_interval_s`) is pure apart
//! from the DB and is unit-tested. OS access lives in `mac.rs` / `windows.rs`
//! behind the same function names.

#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(target_os = "macos")]
pub use mac as platform;

#[cfg(windows)]
pub mod windows;
#[cfg(windows)]
pub use windows as platform;

use crate::context::{context_for, is_browser, is_lock_screen, is_passive, normalize_app};
use crate::db::{self, Db, NewEvent};
use rusqlite::Connection;
use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Intervals the user can choose in Settings (seconds). 2 is the default.
pub const INTERVAL_CHOICES_S: [u64; 3] = [2, 5, 10];
pub const DEFAULT_INTERVAL_S: u64 = 2;
/// On battery, never check more often than this.
const BATTERY_MIN_INTERVAL_S: u64 = 4;
/// Away (no input for a minute), screen locked or no window: check this often.
const AWAY_INTERVAL_S: u64 = 10;
const AWAY_AFTER_IDLE_S: u64 = 60;
/// No keyboard/mouse input for this long → the user is away. Chosen in Settings (minutes).
pub const DEFAULT_IDLE_LIMIT_MIN: u64 = 5;
pub const IDLE_CHOICES_MIN: [u64; 4] = [2, 5, 10, 15];
/// Same, during calls and videos (see `context::is_passive`).
pub const PASSIVE_IDLE_LIMIT_S: u64 = 90 * 60;
/// "No foreground window" shorter than this is treated as an app switch, not a stop.
pub const NO_WINDOW_GRACE_MS: i64 = 10_000;
/// The open event is written to the database at least this often.
pub const FLUSH_MS: i64 = 30_000;
/// A browser URL is re-read when the tab title changes, or at least this often.
const URL_REFRESH: Duration = Duration::from_secs(60);
/// How often the power source (battery / mains) is checked.
const POWER_CHECK: Duration = Duration::from_secs(30);

/// Polls further apart than this mean the computer was asleep (or the process
/// was frozen): the open event is closed at the last poll. Depends on the
/// interval that was just waited.
pub fn gap_limit_ms(interval_s: u64) -> i64 {
    (interval_s as i64 * 2 + 10) * 1000
}

/// One look at the computer.
#[derive(Debug, Clone)]
pub enum Observation {
    Locked,
    NoWindow,
    Window {
        app: String,
        title: String,
        url: Option<String>,
        idle_s: u64,
    },
}

/// How long to wait before the next look.
pub fn next_interval_s(chosen_s: u64, on_battery: bool, obs: &Observation) -> u64 {
    let away = match obs {
        Observation::Locked => true,
        // Usually a blip while switching app: keep the normal pace so the new app is seen quickly.
        Observation::NoWindow => false,
        Observation::Window { app, idle_s, .. } => is_lock_screen(app) || *idle_s >= AWAY_AFTER_IDLE_S,
    };
    if away {
        chosen_s.max(AWAY_INTERVAL_S)
    } else if on_battery {
        chosen_s.max(BATTERY_MIN_INTERVAL_S)
    } else {
        chosen_s
    }
}

/// What the UI shows in the status bar.
#[derive(Debug, Clone, Serialize, Default)]
pub struct Status {
    /// "starting" | "active" | "idle" | "locked" | "no_window"
    pub state: String,
    pub app: Option<String>,
    pub context: Option<String>,
    pub title: Option<String>,
    pub since_ms: Option<i64>,
    pub idle_s: u64,
    /// Seconds until the next look (after the adaptive rules).
    pub interval_s: u64,
    pub on_battery: bool,
}

struct OpenEvent {
    id: String,
    app: String,
    context: Option<String>,
    start_ms: i64,
    /// Last time it was seen (in memory).
    last_ms: i64,
    /// End currently stored in the database.
    saved_ms: i64,
    /// A call or video (longer idle limit, see `is_passive`).
    passive: bool,
    /// Last keyboard/mouse input, as of the last poll.
    last_input_ms: i64,
}

pub struct TrackerCore {
    open: Option<OpenEvent>,
    /// See `gap_limit_ms`; set by the loop before each step.
    pub gap_limit_ms: i64,
    /// Idle limit for normal apps (calls and videos use `PASSIVE_IDLE_LIMIT_S`).
    pub idle_limit_s: u64,
}

impl Default for TrackerCore {
    fn default() -> Self {
        TrackerCore {
            open: None,
            gap_limit_ms: gap_limit_ms(DEFAULT_INTERVAL_S),
            idle_limit_s: DEFAULT_IDLE_LIMIT_MIN * 60,
        }
    }
}

impl TrackerCore {
    /// Closes the open event at `end` (default: when it was last seen).
    fn close(&mut self, conn: &Connection, end: Option<i64>) -> rusqlite::Result<()> {
        if let Some(o) = self.open.take() {
            let end = end.unwrap_or(o.last_ms);
            if end != o.saved_ms {
                db::set_event_end(conn, &o.id, end)?;
            }
        }
        Ok(())
    }

    /// The screen got locked: if there had already been a minute without input
    /// (auto-lock, display sleep), the user left at the last input, so the event
    /// ends there; otherwise (locked by hand) at the last poll. Calls and videos
    /// end at the last poll.
    fn close_for_lock(&mut self, conn: &Connection) -> rusqlite::Result<()> {
        let end = self.open.as_ref().map(|o| {
            let away = o.last_ms - o.last_input_ms >= AWAY_AFTER_IDLE_S as i64 * 1000;
            if away && !o.passive { o.last_input_ms.min(o.last_ms) } else { o.last_ms }
        });
        self.close(conn, end)
    }

    /// Writes the open event's end to the database (before quitting, or in tests).
    pub fn flush(&mut self, conn: &Connection) -> rusqlite::Result<()> {
        if let Some(o) = &mut self.open
            && o.saved_ms != o.last_ms
        {
            db::set_event_end(conn, &o.id, o.last_ms)?;
            o.saved_ms = o.last_ms;
        }
        Ok(())
    }

    pub fn step(&mut self, conn: &Connection, device_id: &str, now: i64, obs: Observation) -> rusqlite::Result<Status> {
        // Computer was asleep (or we were frozen): end the event at the last poll.
        if self.open.as_ref().is_some_and(|o| now - o.last_ms > self.gap_limit_ms) {
            self.close(conn, None)?;
        }

        let (app, title, url, idle_s) = match obs {
            Observation::Window { app, .. } if is_lock_screen(&app) => {
                self.close_for_lock(conn)?;
                return Ok(status("locked", 0));
            }
            Observation::Locked => {
                self.close_for_lock(conn)?;
                return Ok(status("locked", 0));
            }
            Observation::NoWindow => {
                // While switching app the OS briefly reports no window: keep the
                // event open (not extended). If it lasts, close it at the last poll.
                if self.open.as_ref().is_some_and(|o| now - o.last_ms > NO_WINDOW_GRACE_MS) {
                    self.close(conn, None)?;
                }
                return Ok(status("no_window", 0));
            }
            Observation::Window { app, title, url, idle_s } => (app, title, url, idle_s),
        };

        let passive = is_passive(&app, url.as_deref());
        let limit = |passive: bool| if passive { PASSIVE_IDLE_LIMIT_S } else { self.idle_limit_s } as i64 * 1000;
        let idle_ms = idle_s as i64 * 1000;
        let last_input = now - idle_ms;
        if idle_ms > limit(passive) {
            let end = self.open.as_ref().map(|o| {
                if idle_ms <= limit(o.passive) {
                    // The open event was still within its own limit (e.g. a call that
                    // ended, then another app came to the front): it ends at the last poll.
                    o.last_ms
                } else {
                    // Away: the event really ended at the last input. Never before the
                    // limit allows: the user was within it at the last poll (this also
                    // guards against a bogus idle value from the OS).
                    last_input.max(o.last_ms - limit(o.passive)).min(o.last_ms)
                }
            });
            self.close(conn, end)?;
            return Ok(status("idle", idle_s));
        }

        let ctx = context_for(&app, &title, url.as_deref());
        let ctx_value = ctx.as_ref().map(|c| c.value().to_string());

        match &mut self.open {
            Some(o) if o.app == app && o.context == ctx_value => {
                o.last_ms = now;
                o.last_input_ms = last_input;
                if now - o.saved_ms >= FLUSH_MS {
                    db::set_event_end(conn, &o.id, now)?;
                    o.saved_ms = now;
                }
            }
            _ => {
                self.close(conn, Some(now))?;
                let id = db::insert_event(
                    conn,
                    &NewEvent {
                        device_id,
                        start_ms: now,
                        app: &app,
                        title: &title,
                        url: url.as_deref(),
                        context_kind: ctx.as_ref().map(|c| c.kind()),
                        context: ctx_value.as_deref(),
                    },
                )?;
                self.open = Some(OpenEvent {
                    id,
                    app: app.clone(),
                    context: ctx_value.clone(),
                    start_ms: now,
                    last_ms: now,
                    saved_ms: now,
                    passive,
                    last_input_ms: last_input,
                });
            }
        }

        let o = self.open.as_ref().expect("just set");
        Ok(Status {
            state: "active".into(),
            app: Some(app),
            context: ctx_value,
            title: Some(title),
            since_ms: Some(o.start_ms),
            idle_s,
            ..Default::default()
        })
    }
}

/// Tab title without a leading unread counter like "(3) ", so a ticking counter
/// (chats, mail) doesn't re-read the URL on every poll.
fn title_key(title: &str) -> &str {
    if let Some((n, rest)) = title.strip_prefix('(').and_then(|t| t.split_once(") "))
        && !n.is_empty()
        && n.chars().all(|c| c.is_ascii_digit() || c == '+')
    {
        return rest;
    }
    title
}

fn status(state: &str, idle_s: u64) -> Status {
    Status { state: state.into(), idle_s, ..Default::default() }
}

/// Reads the OS. Caches the browser URL because reading it is the most
/// expensive call (an AppleScript on macOS, a UI Automation query on Windows).
struct Observer {
    url_cache: Option<(String, String, Option<String>, Instant)>,
}

impl Observer {
    fn observe(&mut self) -> Observation {
        if platform::is_screen_locked() {
            return Observation::Locked;
        }
        let Some(w) = platform::active_window() else {
            return Observation::NoWindow;
        };
        let app = normalize_app(&w.app_name, &w.process_path);
        let url = if is_browser(&app) {
            match &self.url_cache {
                Some((a, t, u, at)) if *a == app && t == title_key(&w.title) && at.elapsed() < URL_REFRESH => u.clone(),
                _ => {
                    let u = platform::browser_url(&app).map(|u| crate::context::strip_query(&u));
                    self.url_cache = Some((app.clone(), title_key(&w.title).to_string(), u.clone(), Instant::now()));
                    u
                }
            }
        } else {
            None
        };
        let idle_s = platform::idle_seconds();
        Observation::Window { app, title: w.title, url, idle_s }
    }
}

/// Raw window data from the OS, before normalization.
pub struct RawWindow {
    pub app_name: String,
    pub title: String,
    pub process_path: std::path::PathBuf,
}

impl From<active_win_pos_rs::ActiveWindow> for RawWindow {
    fn from(w: active_win_pos_rs::ActiveWindow) -> Self {
        RawWindow { app_name: w.app_name, title: w.title, process_path: w.process_path }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Handle kept in the app state.
#[derive(Clone)]
pub struct Tracker {
    core: Arc<Mutex<TrackerCore>>,
    chosen_s: Arc<AtomicU64>,
    idle_min: Arc<AtomicU64>,
    /// Wakes the tracker thread, so a new interval applies at once.
    wake: Sender<()>,
    db: Db,
}

impl Tracker {
    pub fn interval_s(&self) -> u64 {
        self.chosen_s.load(Ordering::Relaxed)
    }

    pub fn set_interval_s(&self, seconds: u64) -> Result<(), String> {
        if !INTERVAL_CHOICES_S.contains(&seconds) {
            return Err(format!("Interval must be one of {INTERVAL_CHOICES_S:?} seconds."));
        }
        db::set_setting(&lock(&self.db), "tracking_interval_s", &seconds.to_string()).map_err(|e| e.to_string())?;
        self.chosen_s.store(seconds, Ordering::Relaxed);
        let _ = self.wake.send(());
        Ok(())
    }

    pub fn idle_limit_min(&self) -> u64 {
        self.idle_min.load(Ordering::Relaxed)
    }

    pub fn set_idle_limit_min(&self, minutes: u64) -> Result<(), String> {
        if !IDLE_CHOICES_MIN.contains(&minutes) {
            return Err(format!("Idle limit must be one of {IDLE_CHOICES_MIN:?} minutes."));
        }
        db::set_setting(&lock(&self.db), "idle_limit_min", &minutes.to_string()).map_err(|e| e.to_string())?;
        self.idle_min.store(minutes, Ordering::Relaxed);
        Ok(())
    }

    /// Saves the open event now (called when the app quits).
    pub fn flush(&self) {
        let conn = lock(&self.db);
        let _ = lock(&self.core).flush(&conn);
    }
}

/// Starts the tracker thread. It runs until the app exits.
pub fn spawn(db: Db, status: Arc<Mutex<Status>>) -> Tracker {
    let (device_id, chosen, idle_min) = {
        let conn = lock(&db);
        let chosen = db::get_setting(&conn, "tracking_interval_s")
            .ok()
            .flatten()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|s| INTERVAL_CHOICES_S.contains(s))
            .unwrap_or(DEFAULT_INTERVAL_S);
        let idle_min = db::minutes_setting(&conn, "idle_limit_min", &IDLE_CHOICES_MIN, DEFAULT_IDLE_LIMIT_MIN);
        (db::device_id(&conn).expect("cannot read device id"), chosen, idle_min)
    };
    let (wake, woken) = channel::<()>();
    let tracker = Tracker {
        core: Arc::new(Mutex::new(TrackerCore::default())),
        chosen_s: Arc::new(AtomicU64::new(chosen)),
        idle_min: Arc::new(AtomicU64::new(idle_min)),
        wake,
        db: db.clone(),
    };
    let t = tracker.clone();
    std::thread::Builder::new()
        .name("tracker".into())
        .spawn(move || {
            let mut observer = Observer { url_cache: None };
            let mut waited_s = t.interval_s();
            let mut on_battery = platform::on_battery();
            let mut power_checked = Instant::now();
            loop {
                if power_checked.elapsed() >= POWER_CHECK {
                    on_battery = platform::on_battery();
                    power_checked = Instant::now();
                }
                let chosen = t.interval_s();
                // A bug in one poll must never stop tracking for the rest of the day.
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    // A slow look (e.g. a browser slow to give its URL) is not sleep.
                    let looked = Instant::now();
                    let obs = observer.observe();
                    let look_ms = looked.elapsed().as_millis() as i64;
                    let next = next_interval_s(chosen, on_battery, &obs);
                    let conn = lock(&t.db);
                    let mut core = lock(&t.core);
                    core.gap_limit_ms = gap_limit_ms(waited_s) + look_ms;
                    core.idle_limit_s = t.idle_limit_min() * 60;
                    core.step(&conn, &device_id, db::now_ms(), obs).map(|s| (s, next))
                }));
                waited_s = match result {
                    Ok(Ok((mut s, next))) => {
                        s.interval_s = next;
                        s.on_battery = on_battery;
                        *lock(&status) = s;
                        next
                    }
                    Ok(Err(e)) => {
                        eprintln!("tracker: database error: {e}");
                        chosen
                    }
                    Err(_) => {
                        eprintln!("tracker: poll panicked, continuing");
                        chosen
                    }
                };
                // Wait, unless a new interval was chosen (then look again at once).
                let _ = woken.recv_timeout(Duration::from_secs(waited_s));
            }
        })
        .expect("cannot start tracker thread");
    tracker
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Connection, TrackerCore) {
        let path = std::env::temp_dir().join(format!("tgt-test-{}.db", uuid::Uuid::new_v4()));
        (db::open(&path).unwrap(), TrackerCore::default())
    }

    fn win(app: &str, title: &str, url: Option<&str>, idle_s: u64) -> Observation {
        Observation::Window {
            app: app.into(),
            title: title.into(),
            url: url.map(Into::into),
            idle_s,
        }
    }

    /// Events in the database, after saving the open one (it's written every 30 s).
    fn events(c: &Connection, t: &mut TrackerCore) -> Vec<db::EventRow> {
        t.flush(c).unwrap();
        db::events_between(c, 0, i64::MAX).unwrap()
    }

    #[test]
    fn same_app_and_context_extends_one_event() {
        let (c, mut t) = setup();
        for i in 0..5 {
            let title = format!("file{i}.rs — robopack — Visual Studio Code");
            t.step(&c, "d", 1000 + i * 2000, win("VS Code", &title, None, 0)).unwrap();
        }
        let ev = events(&c, &mut t);
        assert_eq!(ev.len(), 1);
        assert_eq!((ev[0].start_ms, ev[0].end_ms), (1000, 9000));
        assert_eq!(ev[0].context.as_deref(), Some("robopack"));
    }

    #[test]
    fn switching_site_starts_new_event_without_gaps() {
        let (c, mut t) = setup();
        t.step(&c, "d", 0, win("Chrome", "A", Some("https://reddit.com/a"), 0)).unwrap();
        t.step(&c, "d", 2000, win("Chrome", "B", Some("https://old.reddit.com/b"), 0)).unwrap();
        t.step(&c, "d", 4000, win("Chrome", "C", Some("https://github.com"), 0)).unwrap();
        let ev = events(&c, &mut t);
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].context.as_deref(), Some("reddit.com"));
        assert_eq!(ev[0].end_ms, 4000);
        assert_eq!(ev[1].start_ms, 4000);
    }

    /// Polls every 2 s like the real loop, from `from` to `to` (inclusive),
    /// with the last keyboard/mouse input at `last_input_ms`. Returns the last status.
    fn poll_range(
        t: &mut TrackerCore,
        c: &Connection,
        from: i64,
        to: i64,
        last_input_ms: i64,
        app: &str,
        url: Option<&str>,
    ) -> Status {
        let mut s = Status::default();
        let mut now = from;
        while now <= to {
            let idle_s = ((now - last_input_ms).max(0) / 1000) as u64;
            s = t.step(c, "d", now, win(app, "x", url, idle_s)).unwrap();
            now += 2000;
        }
        s
    }

    #[test]
    fn idle_backdates_the_end_to_last_input() {
        let (c, mut t) = setup();
        // Last input at 10 s, then nothing. Under the limit the event keeps growing…
        let s = poll_range(&mut t, &c, 0, 310_000, 10_000, "Telegram", None);
        assert_eq!(s.state, "active");
        // …once past 5 minutes, the end goes back to the last input.
        let s = poll_range(&mut t, &c, 312_000, 320_000, 10_000, "Telegram", None);
        assert_eq!(s.state, "idle");
        assert_eq!(events(&c, &mut t)[0].end_ms, 10_000);
        // Back at the keyboard: a new event.
        poll_range(&mut t, &c, 322_000, 330_000, 322_000, "Telegram", None);
        assert_eq!(events(&c, &mut t).len(), 2);
    }

    #[test]
    fn idle_limit_follows_the_setting() {
        let (c, mut t) = setup();
        t.idle_limit_s = 2 * 60;
        // 2.5 minutes without input: away with a 2-minute limit…
        let s = poll_range(&mut t, &c, 0, 150_000, 0, "Telegram", None);
        assert_eq!(s.state, "idle");
        // …but not with the default 5 minutes.
        let (c, mut t) = setup();
        let s = poll_range(&mut t, &c, 0, 150_000, 0, "Telegram", None);
        assert_eq!(s.state, "active");
    }

    #[test]
    fn calls_are_not_cut_by_idle() {
        let (c, mut t) = setup();
        let meet = Some("https://meet.google.com/abc");
        // 30 minutes without input during a call: still active.
        let s = poll_range(&mut t, &c, 0, 1_800_000, 0, "Chrome", meet);
        assert_eq!(s.state, "active");
        assert_eq!(events(&c, &mut t).len(), 1);
        assert_eq!(events(&c, &mut t)[0].end_ms, 1_800_000);
    }

    #[test]
    fn a_call_is_kept_when_another_app_comes_to_the_front() {
        let (c, mut t) = setup();
        let meet = Some("https://meet.google.com/abc");
        // 30 minutes in a call without input, then an alert brings Finder to the front.
        poll_range(&mut t, &c, 0, 1_800_000, 0, "Chrome", meet);
        let s = poll_range(&mut t, &c, 1_802_000, 1_802_000, 0, "Finder", None);
        assert_eq!(s.state, "idle");
        let ev = events(&c, &mut t);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].end_ms, 1_800_000); // not cut back to the last input
    }

    #[test]
    fn auto_lock_after_a_minute_away_ends_at_the_last_input() {
        let (c, mut t) = setup();
        // Last input at 10 s, the screen locks by itself at 2 minutes.
        poll_range(&mut t, &c, 0, 120_000, 10_000, "Telegram", None);
        t.step(&c, "d", 122_000, Observation::Locked).unwrap();
        assert_eq!(events(&c, &mut t)[0].end_ms, 10_000);
        // Locked by hand while working: ends at the last poll.
        let (c, mut t) = setup();
        poll_range(&mut t, &c, 0, 120_000, 118_000, "Telegram", None);
        t.step(&c, "d", 122_000, Observation::Locked).unwrap();
        assert_eq!(events(&c, &mut t)[0].end_ms, 120_000);
    }

    #[test]
    fn a_bogus_idle_value_cannot_wipe_the_event() {
        let (c, mut t) = setup();
        poll_range(&mut t, &c, 0, 3_600_000, 3_600_000, "VS Code", None);
        // The OS suddenly reports 49 days of idle.
        t.step(&c, "d", 3_602_000, win("VS Code", "x", None, 4_000_000)).unwrap();
        // At most the idle limit (5 min) is taken back from the last poll.
        assert_eq!(events(&c, &mut t)[0].end_ms, 3_600_000 - 300_000);
    }

    #[test]
    fn unread_counters_do_not_change_the_title_key() {
        assert_eq!(title_key("(3) WhatsApp"), "WhatsApp");
        assert_eq!(title_key("(99+) Inbox"), "Inbox");
        assert_eq!(title_key("(draft) notes"), "(draft) notes");
        assert_eq!(title_key("WhatsApp"), "WhatsApp");
    }

    #[test]
    fn lock_closes_event() {
        let (c, mut t) = setup();
        t.step(&c, "d", 0, win("Safari", "x", Some("https://a.com"), 0)).unwrap();
        t.step(&c, "d", 2000, win("Safari", "x", Some("https://a.com"), 0)).unwrap();
        assert_eq!(t.step(&c, "d", 4000, Observation::Locked).unwrap().state, "locked");
        t.step(&c, "d", 60_000, win("Safari", "x", Some("https://a.com"), 0)).unwrap();
        let ev = events(&c, &mut t);
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].end_ms, 2000);
        assert_eq!(ev[1].start_ms, 60_000);
    }

    #[test]
    fn short_no_window_during_app_switch_leaves_no_hole() {
        let (c, mut t) = setup();
        t.step(&c, "d", 0, win("VS Code", "a — robopack", None, 0)).unwrap();
        t.step(&c, "d", 2000, Observation::NoWindow).unwrap();
        t.step(&c, "d", 4000, Observation::NoWindow).unwrap();
        t.step(&c, "d", 6000, win("WhatsApp", "WhatsApp", None, 0)).unwrap();
        let ev = events(&c, &mut t);
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].end_ms, 6000);
        assert_eq!(ev[1].start_ms, 6000);
    }

    #[test]
    fn long_no_window_closes_event_at_last_poll() {
        let (c, mut t) = setup();
        t.step(&c, "d", 0, win("Finder", "Downloads", None, 0)).unwrap();
        let mut now = 2000;
        while now <= 20_000 {
            t.step(&c, "d", now, Observation::NoWindow).unwrap();
            now += 2000;
        }
        t.step(&c, "d", 22_000, win("Finder", "Downloads", None, 0)).unwrap();
        let ev = events(&c, &mut t);
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].end_ms, 0);
        assert_eq!(ev[1].start_ms, 22_000);
    }

    #[test]
    fn lock_screen_app_counts_as_locked() {
        let (c, mut t) = setup();
        t.step(&c, "d", 0, win("VS Code", "a — robopack", None, 0)).unwrap();
        let s = t.step(&c, "d", 2000, win("loginwindow", "", None, 0)).unwrap();
        assert_eq!(s.state, "locked");
        let ev = events(&c, &mut t);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].app, "VS Code");
    }

    #[test]
    fn open_event_is_written_every_30_seconds_and_on_change() {
        let (c, mut t) = setup();
        let raw = |c: &Connection| db::events_between(c, 0, i64::MAX).unwrap();
        t.gap_limit_ms = gap_limit_ms(10); // 10-second interval: 20 s between polls is normal
        t.step(&c, "d", 0, win("Telegram", "Chat", None, 0)).unwrap();
        t.step(&c, "d", 10_000, win("Telegram", "Chat", None, 0)).unwrap();
        assert_eq!(raw(&c)[0].end_ms, 0); // still only in memory
        t.step(&c, "d", 30_000, win("Telegram", "Chat", None, 0)).unwrap();
        assert_eq!(raw(&c)[0].end_ms, 30_000); // 30 s → saved
        t.step(&c, "d", 34_000, win("Telegram", "Chat", None, 0)).unwrap();
        t.step(&c, "d", 36_000, win("Chrome", "x", Some("https://a.com"), 0)).unwrap();
        assert_eq!(raw(&c)[0].end_ms, 36_000); // app change → saved at once
    }

    #[test]
    fn adaptive_interval() {
        let w = |idle| win("VS Code", "a — robopack", None, idle);
        assert_eq!(next_interval_s(2, false, &w(0)), 2);
        assert_eq!(next_interval_s(2, true, &w(0)), 4); // battery
        assert_eq!(next_interval_s(5, true, &w(0)), 5);
        assert_eq!(next_interval_s(2, false, &w(61)), 10); // away for a minute
        assert_eq!(next_interval_s(10, false, &w(0)), 10);
        assert_eq!(next_interval_s(2, false, &Observation::Locked), 10);
        assert_eq!(next_interval_s(2, false, &Observation::NoWindow), 2); // app-switch blip
        assert_eq!(next_interval_s(2, false, &win("loginwindow", "", None, 0)), 10);
    }

    #[test]
    fn longer_intervals_are_not_mistaken_for_sleep() {
        let (c, mut t) = setup();
        t.gap_limit_ms = gap_limit_ms(10);
        t.step(&c, "d", 0, win("Telegram", "Chat", None, 0)).unwrap();
        t.step(&c, "d", 10_500, win("Telegram", "Chat", None, 0)).unwrap();
        assert_eq!(events(&c, &mut t).len(), 1);
        assert_eq!(events(&c, &mut t)[0].end_ms, 10_500);
    }

    #[test]
    fn sleep_gap_closes_event_at_last_poll() {
        let (c, mut t) = setup();
        t.step(&c, "d", 0, win("Safari", "x", Some("https://a.com"), 0)).unwrap();
        t.step(&c, "d", 2000, win("Safari", "x", Some("https://a.com"), 0)).unwrap();
        // laptop lid closed for an hour
        t.step(&c, "d", 3_602_000, win("Safari", "x", Some("https://a.com"), 0)).unwrap();
        let ev = events(&c, &mut t);
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].end_ms, 2000);
        assert_eq!(ev[1].start_ms, 3_602_000);
    }
}
