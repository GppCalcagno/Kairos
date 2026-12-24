mod context;
mod dashboard;
mod db;
mod labels;
mod recap;
mod summary;
mod sync;
mod tracker;

use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, RunEvent, State};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

struct AppState {
    db: db::Db,
    status: Arc<Mutex<tracker::Status>>,
    data_dir: PathBuf,
    sync: sync::Sync,
    tracker: tracker::Tracker,
}

#[derive(Serialize)]
struct StatusReply {
    tracker: tracker::Status,
    data_dir: String,
    screen_recording: bool,
    dev_build: bool,
}

#[tauri::command]
fn get_status(state: State<AppState>) -> StatusReply {
    StatusReply {
        tracker: state.status.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        data_dir: state.data_dir.display().to_string(),
        screen_recording: tracker::platform::screen_recording_granted(),
        dev_build: cfg!(debug_assertions),
    }
}

#[tauri::command(async)]
fn get_events(state: State<AppState>, from_ms: i64, to_ms: i64) -> Result<Vec<db::EventRow>, String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    db::events_between(&conn, from_ms, to_ms).map_err(|e| e.to_string())
}

/// Everything the Timeline shows for one day.
#[derive(Serialize)]
struct DayReply {
    /// Active / unlabeled time and the summary of the whole day (same rules as the Dashboard).
    totals: dashboard::Dashboard,
    sessions: Vec<summary::Session>,
    labels: Vec<labels::LabelView>,
    projects: Vec<db::Project>,
    /// A session that ended less than this ago may still continue.
    session_gap_ms: i64,
}

/// One day, read once: sessions, labels and totals always agree with each other.
#[tauri::command(async)]
fn get_day(state: State<AppState>, from_ms: i64, to_ms: i64) -> Result<DayReply, String> {
    // Read, then let go of the database before computing: the tracker needs it.
    let (events, labels, projects, session_gap_ms) = {
        let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
        (
            db::events_between(&conn, from_ms, to_ms).map_err(|e| e.to_string())?,
            labels::list(&conn, from_ms, to_ms, db::now_ms())?,
            db::list_projects(&conn).map_err(|e| e.to_string())?,
            db::session_gap_ms(&conn),
        )
    };
    Ok(DayReply {
        totals: dashboard::build(&events, &labels, &[from_ms, to_ms]),
        sessions: summary::sessions(&events, from_ms, to_ms, session_gap_ms),
        labels,
        projects,
        session_gap_ms,
    })
}

/// Summary of a range selected on the timeline.
#[tauri::command(async)]
fn get_summary(state: State<AppState>, from_ms: i64, to_ms: i64) -> Result<summary::Summary, String> {
    let events = {
        let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
        db::events_between(&conn, from_ms, to_ms).map_err(|e| e.to_string())?
    };
    Ok(summary::summarize(&events, from_ms, to_ms))
}

// ---------- Projects ----------

#[tauri::command]
fn list_projects(state: State<AppState>) -> Result<Vec<db::Project>, String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    db::list_projects(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
fn project_colors() -> Vec<&'static str> {
    db::PROJECT_COLORS.to_vec()
}

#[tauri::command]
fn create_project(state: State<AppState>, name: String) -> Result<db::Project, String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let result = db::create_project(&conn, &name);
    result.inspect(|_| state.sync.changed())
}

#[tauri::command]
fn update_project(state: State<AppState>, id: String, name: String, color: String) -> Result<(), String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let result = db::update_project(&conn, &id, &name, &color);
    result.inspect(|_| state.sync.changed())
}

#[tauri::command]
fn set_project_archived(state: State<AppState>, id: String, archived: bool) -> Result<(), String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let result = db::set_project_archived(&conn, &id, archived).map_err(|e| e.to_string());
    result.inspect(|_| state.sync.changed())
}

#[tauri::command]
fn delete_project(state: State<AppState>, id: String) -> Result<(), String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let result = db::delete_project(&conn, &id);
    result.inspect(|_| state.sync.changed())
}

// ---------- Labels ----------

#[tauri::command]
fn create_label(state: State<AppState>, label: labels::NewLabel) -> Result<String, String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let device = db::device_id(&conn).map_err(|e| e.to_string())?;
    let result = labels::create(&conn, &label, &device, db::now_ms());
    result.inspect(|_| state.sync.changed())
}

#[tauri::command]
fn update_label(state: State<AppState>, id: String, project_id: String, description: Option<String>) -> Result<(), String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let result = labels::update_text(&conn, &id, &project_id, description.as_deref());
    result.inspect(|_| state.sync.changed())
}

#[tauri::command]
fn end_label_now(state: State<AppState>, id: String) -> Result<(), String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let result = labels::end_now(&conn, &id, db::now_ms());
    result.inspect(|_| state.sync.changed())
}

#[tauri::command]
fn delete_label(state: State<AppState>, id: String) -> Result<(), String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let result = db::delete_label(&conn, &id).map_err(|e| e.to_string());
    result.inspect(|_| state.sync.changed())
}

/// Dashboard for a period. `bounds`: local midnights, N days → N+1 values.
#[tauri::command(async)]
fn get_dashboard(state: State<AppState>, bounds: Vec<i64>) -> Result<dashboard::Dashboard, String> {
    if bounds.len() < 2 || bounds.windows(2).any(|w| w[1] <= w[0]) {
        return Err("Invalid period.".into());
    }
    let (from, to) = (bounds[0], bounds[bounds.len() - 1]);
    // Read, then let go of the database before computing: the tracker needs it.
    let (events, labels) = {
        let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
        (db::events_between(&conn, from, to).map_err(|e| e.to_string())?, labels::list(&conn, from, to, db::now_ms())?)
    };
    Ok(dashboard::build(&events, &labels, &bounds))
}

// ---------- Tracking interval ----------

#[derive(Serialize)]
struct TrackingOptions {
    interval_s: u64,
    idle_limit_min: u64,
    session_gap_min: u64,
}

#[tauri::command]
fn get_tracking_options(state: State<AppState>) -> TrackingOptions {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    TrackingOptions {
        interval_s: state.tracker.interval_s(),
        idle_limit_min: state.tracker.idle_limit_min(),
        session_gap_min: (db::session_gap_ms(&conn) / 60_000) as u64,
    }
}

#[tauri::command]
fn set_idle_limit(state: State<AppState>, minutes: u64) -> Result<(), String> {
    state.tracker.set_idle_limit_min(minutes)
}

/// Sessions are computed on the fly, so a new gap also regroups past days.
#[tauri::command]
fn set_session_gap(state: State<AppState>, minutes: u64) -> Result<(), String> {
    if !summary::SESSION_GAP_CHOICES_MIN.contains(&minutes) {
        return Err(format!("Session gap must be one of {:?} minutes.", summary::SESSION_GAP_CHOICES_MIN));
    }
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    db::set_setting(&conn, "session_gap_min", &minutes.to_string()).map_err(|e| e.to_string())
}

#[tauri::command]
fn set_tracking_interval(state: State<AppState>, seconds: u64) -> Result<(), String> {
    state.tracker.set_interval_s(seconds)
}

/// Ends a pause started from the tray menu.
#[tauri::command]
fn resume_tracking(state: State<AppState>) -> Result<(), String> {
    state.tracker.set_paused_until(None)
}

#[tauri::command]
fn open_data_folder(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_path(state.data_dir.display().to_string(), None::<&str>).map_err(|e| e.to_string())
}

// ---------- Google Drive sync ----------

#[tauri::command]
fn get_sync_status(state: State<AppState>) -> sync::SyncStatus {
    state.sync.status()
}

#[tauri::command]
fn sync_connect(app: AppHandle, state: State<AppState>) {
    use tauri_plugin_opener::OpenerExt;
    state.sync.connect(move |url| app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string()));
}

#[tauri::command]
fn sync_now(state: State<AppState>) {
    state.sync.sync_now();
}

#[tauri::command(async)]
fn sync_disconnect(state: State<AppState>) -> Result<(), String> {
    state.sync.disconnect()
}

#[tauri::command]
fn request_screen_recording() -> bool {
    tracker::platform::request_screen_recording()
}

/// Where the database lives:
/// - `portable.txt` next to the executable → `data/` next to the executable;
/// - otherwise the OS app-data folder, with a "-dev" suffix for development
///   builds so testing never touches real data.
fn data_dir(app: &AppHandle) -> PathBuf {
    if let Some(exe_dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from))
        && exe_dir.join("portable.txt").exists()
    {
        return exe_dir.join("data");
    }
    let base = app.path().app_data_dir().expect("no app data dir");
    if cfg!(debug_assertions) {
        let name = format!("{}-dev", base.file_name().unwrap_or_default().to_string_lossy());
        base.with_file_name(name)
    } else {
        base
    }
}

/// Shows the window, creating it if needed. The window (and its WebView, which
/// takes most of the app's memory) only exists while it is open: closing it
/// destroys it, and tracking goes on in the background.
fn show_main_window(app: &AppHandle) {
    let window = match app.get_webview_window("main") {
        Some(w) => w,
        None => {
            let Some(config) = app.config().app.windows.first() else { return };
            match tauri::WebviewWindowBuilder::from_config(app, config).and_then(|b| b.build()) {
                Ok(w) => w,
                Err(e) => {
                    eprintln!("cannot open the window: {e}");
                    return;
                }
            }
        }
    };
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

/// Tray menu: pauses tracking until a moment, or resumes it (None).
fn pause_until(app: &AppHandle, until_ms: Option<i64>) {
    if let Err(e) = app.state::<AppState>().tracker.set_paused_until(until_ms) {
        eprintln!("cannot store the pause: {e}");
    }
}

/// Passed by the login item: start without showing the window.
const HIDDEN_ARG: &str = "--hidden";

#[derive(Serialize)]
struct AutostartReply {
    /// False in development builds (the login item would point to the dev binary).
    available: bool,
    enabled: bool,
}

#[tauri::command]
fn get_autostart(app: AppHandle) -> AutostartReply {
    AutostartReply {
        available: !cfg!(debug_assertions),
        enabled: app.autolaunch().is_enabled().unwrap_or(false),
    }
}

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    if cfg!(debug_assertions) {
        return Err("Start at login is only available in the installed app.".into());
    }
    let launcher = app.autolaunch();
    if enabled { launcher.enable() } else { launcher.disable() }.map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut builder = tauri::Builder::default();
    // Must be first: a second copy of the app would track everything twice.
    // Development builds skip it, so they can run next to the installed app
    // (they have their own data folder and Drive folder).
    if !cfg!(debug_assertions) {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main_window(app)));
    }
    builder
        // Started at login with HIDDEN_ARG: tracking starts silently in the menu bar / tray.
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec![HIDDEN_ARG])))
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = data_dir(app.handle());
            std::fs::create_dir_all(&dir)?;
            let conn = db::open(&dir.join("kairos.db"))?;

            // Start at login by default in release builds (can be turned off in Settings).
            if !cfg!(debug_assertions) && db::get_setting(&conn, "autostart_initialized")?.is_none() {
                let _ = app.autolaunch().enable();
                db::set_setting(&conn, "autostart_initialized", "1")?;
            }

            let db: db::Db = Arc::new(Mutex::new(conn));
            let status = Arc::new(Mutex::new(tracker::Status {
                state: "starting".into(),
                ..Default::default()
            }));
            // Menu bar / system tray icon: the app keeps tracking when the window is closed.
            let open = MenuItem::with_id(app, "open", "Open Kairos", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit (stops tracking)", true, None::<&str>)?;
            let pause = Submenu::with_items(
                app,
                "Pause tracking",
                true,
                &[
                    &MenuItem::with_id(app, "pause_15", "For 15 minutes", true, None::<&str>)?,
                    &MenuItem::with_id(app, "pause_60", "For 1 hour", true, None::<&str>)?,
                    &MenuItem::with_id(app, "pause_tomorrow", "Until tomorrow", true, None::<&str>)?,
                ],
            )?;
            let resume = MenuItem::with_id(app, "resume", "Resume tracking", false, None::<&str>)?;
            let line = PredefinedMenuItem::separator(app)?;
            let menu = Menu::with_items(app, &[&open, &line, &pause, &resume, &line, &quit])?;
            // macOS: monochrome "template" icon, tinted by the system like native menu bar icons.
            // Windows: the colored app icon (a black icon would vanish on a dark taskbar).
            #[cfg(target_os = "macos")]
            let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-template.png"))?;
            #[cfg(not(target_os = "macos"))]
            let tray_icon = app.default_window_icon().expect("no icon").clone();
            let tray = TrayIconBuilder::new()
                // Template rendering on macOS; a plain icon elsewhere.
                .icon_templated(tray_icon)
                .tooltip("Kairos")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => show_main_window(app),
                    "pause_15" => pause_until(app, Some(db::now_ms() + 15 * 60_000)),
                    "pause_60" => pause_until(app, Some(db::now_ms() + 60 * 60_000)),
                    "pause_tomorrow" => pause_until(app, Some(tracker::next_midnight(&chrono::Local, db::now_ms()))),
                    "resume" => pause_until(app, None),
                    "quit" => {
                        // Save the open activity event before quitting.
                        app.state::<AppState>().tracker.flush();
                        app.exit(0)
                    }
                    _ => {}
                })
                .build(app)?;

            // The window is usually closed: a pause or a problem must show in the tray too.
            let on_change = move |s: &tracker::Status| {
                let until = s.paused_until_ms.and_then(chrono::DateTime::from_timestamp_millis);
                let until = until.map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string());
                let _ = resume.set_enabled(until.is_some());
                let _ = resume.set_text(match &until {
                    Some(t) => format!("Resume tracking (paused until {t})"),
                    None => "Resume tracking".into(),
                });
                let _ = tray.set_tooltip(Some(match (&s.error, &until) {
                    (Some(_), _) => "Kairos: recording interrupted, open Kairos for details".into(),
                    (None, Some(t)) => format!("Kairos: paused until {t}"),
                    (None, None) => "Kairos".into(),
                }));
                #[cfg(target_os = "macos")]
                let _ = tray.set_title(s.error.as_ref().map(|_| "!"));
            };
            let tracker = tracker::spawn(db.clone(), status.clone(), on_change);
            let sync = sync::spawn(db.clone());
            app.manage(AppState { db, status, data_dir: dir, sync, tracker });

            // The window is not created at startup (tauri.conf.json "create": false):
            // open it unless we were started by the login item.
            if !std::env::args().any(|a| a == HIDDEN_ARG) {
                show_main_window(app.handle());
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            get_autostart,
            set_autostart,
            get_events,
            get_day,
            get_summary,
            list_projects,
            project_colors,
            create_project,
            update_project,
            set_project_archived,
            delete_project,
            create_label,
            update_label,
            end_label_now,
            delete_label,
            get_dashboard,
            get_sync_status,
            get_tracking_options,
            set_idle_limit,
            set_session_gap,
            set_tracking_interval,
            resume_tracking,
            open_data_folder,
            sync_connect,
            sync_now,
            sync_disconnect,
            request_screen_recording
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // macOS: clicking the Dock icon reopens the hidden window.
            #[cfg(target_os = "macos")]
            if let RunEvent::Reopen { .. } = event {
                show_main_window(app);
            }
            // Closing the last window must not quit: Kairos keeps tracking in the
            // menu bar / tray. (`code` is set when quitting on purpose, e.g. tray "Quit".)
            if let RunEvent::ExitRequested { code: None, api, .. } = &event {
                api.prevent_exit();
            }
            // Quitting by any route (Cmd+Q, logout, shutdown): save the open event.
            if let RunEvent::Exit = event
                && let Some(state) = app.try_state::<AppState>()
            {
                state.tracker.flush();
            }
        });
}
