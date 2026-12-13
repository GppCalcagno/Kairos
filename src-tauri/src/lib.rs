mod context;
mod db;
mod summary;
mod tracker;

use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

struct AppState {
    db: db::Db,
    status: Arc<Mutex<tracker::Status>>,
    data_dir: PathBuf,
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

#[tauri::command]
fn get_events(state: State<AppState>, from_ms: i64, to_ms: i64) -> Result<Vec<db::EventRow>, String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    db::events_between(&conn, from_ms, to_ms).map_err(|e| e.to_string())
}

/// Sessions of a time range (normally one day), each with its summary.
#[tauri::command]
fn get_sessions(state: State<AppState>, from_ms: i64, to_ms: i64) -> Result<Vec<summary::Session>, String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let events = db::events_between(&conn, from_ms, to_ms).map_err(|e| e.to_string())?;
    Ok(summary::sessions(&events, from_ms, to_ms))
}

/// Summary of any time range: a whole day, or a range selected on the timeline.
#[tauri::command]
fn get_summary(state: State<AppState>, from_ms: i64, to_ms: i64) -> Result<summary::Summary, String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let events = db::events_between(&conn, from_ms, to_ms).map_err(|e| e.to_string())?;
    Ok(summary::summarize(&events, from_ms, to_ms))
}

#[tauri::command]
fn list_projects(state: State<AppState>) -> Result<Vec<db::Project>, String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    db::list_projects(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
fn create_project(state: State<AppState>, name: String, category: Option<String>) -> Result<db::Project, String> {
    if name.trim().is_empty() {
        return Err("The project needs a name.".into());
    }
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    db::create_project(&conn, &name, category.as_deref()).map_err(|e| e.to_string())
}

/// A label as the UI sees it: open labels get their current end and `open: true`.
#[derive(Serialize)]
struct LabelView {
    id: String,
    project_id: Option<String>,
    description: Option<String>,
    start_ms: i64,
    end_ms: i64,
    open: bool,
    source: String,
}

#[tauri::command]
fn get_labels(state: State<AppState>, from_ms: i64, to_ms: i64) -> Result<Vec<LabelView>, String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let now = db::now_ms();
    // Open labels follow their session: store the end once the session is over.
    let mut open_ends = std::collections::HashMap::new();
    for l in db::open_labels(&conn).map_err(|e| e.to_string())? {
        let events = db::events_between(&conn, l.start_ms, now + 1).map_err(|e| e.to_string())?;
        let sessions = summary::sessions(&events, l.start_ms, now + 1);
        let (end, closed) = summary::open_label_end(l.start_ms, &sessions, now);
        if closed {
            db::set_label_end(&conn, &l.id, end).map_err(|e| e.to_string())?;
        } else {
            open_ends.insert(l.id, end);
        }
    }
    let labels = db::labels_between(&conn, from_ms, to_ms).map_err(|e| e.to_string())?;
    Ok(labels
        .into_iter()
        .map(|l| {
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
        })
        .collect())
}

#[tauri::command]
fn save_label(state: State<AppState>, label: db::LabelInput) -> Result<String, String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let device = db::device_id(&conn).map_err(|e| e.to_string())?;
    db::save_label(&conn, &label, &device)
}

#[tauri::command]
fn delete_label(state: State<AppState>, id: String) -> Result<(), String> {
    let conn = state.db.lock().unwrap_or_else(|e| e.into_inner());
    db::delete_label(&conn, &id).map_err(|e| e.to_string())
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

fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Must be first: a second copy of the app would track everything twice.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main_window(app)))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = data_dir(app.handle());
            std::fs::create_dir_all(&dir)?;
            let conn = db::open(&dir.join("kairos.db"))?;

            // Start at login by default in release builds (can be turned off later in Settings).
            if !cfg!(debug_assertions) && db::get_setting(&conn, "autostart_initialized")?.is_none() {
                let _ = app.autolaunch().enable();
                db::set_setting(&conn, "autostart_initialized", "1")?;
            }

            let db: db::Db = Arc::new(Mutex::new(conn));
            let status = Arc::new(Mutex::new(tracker::Status {
                state: "starting".into(),
                ..Default::default()
            }));
            tracker::spawn(db.clone(), status.clone());
            app.manage(AppState { db, status, data_dir: dir });

            // Menu bar / system tray icon: the app keeps tracking when the window is closed.
            let open = MenuItem::with_id(app, "open", "Open Kairos", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit (stops tracking)", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;
            // macOS: monochrome "template" icon, tinted by the system like native menu bar icons.
            // Windows: the colored app icon (a black icon would vanish on a dark taskbar).
            #[cfg(target_os = "macos")]
            let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-template.png"))?;
            #[cfg(not(target_os = "macos"))]
            let tray_icon = app.default_window_icon().expect("no icon").clone();
            TrayIconBuilder::new()
                // Template rendering on macOS; a plain icon elsewhere.
                .icon_templated(tray_icon)
                .tooltip("Kairos")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => show_main_window(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window only hides it; "Quit" in the tray menu quits.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            get_events,
            get_sessions,
            get_summary,
            list_projects,
            create_project,
            get_labels,
            save_label,
            delete_label,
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
            let _ = (app, event);
        });
}
