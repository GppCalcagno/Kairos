//! Sync across computers through the user's own Google Drive (CLAUDE.md §5).
//!
//! One background thread. It syncs: at start, after connecting, on "Sync now",
//! one minute after a local change (labels, projects), right after the computer
//! wakes up, and otherwise every 15 minutes (30 on battery). A sync downloads
//! the files other computers changed and merges them, then uploads this
//! computer's state and only the days of activity that changed. Each computer
//! only ever writes its own files, so there are no conflicting writes on Drive.

pub mod google;
pub mod merge;

use crate::db::{self, Db};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Regular sync interval (wall-clock, so time asleep counts: after a long sleep
/// the next tick syncs at once).
const INTERVAL_MS: i64 = 15 * 60 * 1000;
const INTERVAL_ON_BATTERY_MS: i64 = 30 * 60 * 1000;
/// After a local change, wait this long (more changes may follow) before syncing.
const AFTER_CHANGE_MS: i64 = 60 * 1000;
/// The thread wakes up this often to check whether a sync is due (no network).
const TICK: Duration = Duration::from_secs(60);
/// Development builds sync to a separate folder, never touching real data.
const FOLDER: &str = if cfg!(debug_assertions) { "Kairos-dev" } else { "Kairos" };

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct DeviceInfo {
    pub device_id: String,
    pub name: String,
    /// When that computer last uploaded its state.
    pub last_seen_ms: i64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct SyncStatus {
    /// This build has a Google OAuth client compiled in.
    pub configured: bool,
    pub connected: bool,
    pub email: Option<String>,
    pub syncing: bool,
    /// Signing in is in progress (browser open).
    pub signing_in: bool,
    pub last_sync_ms: Option<i64>,
    pub last_error: Option<String>,
    pub this_device: String,
    pub devices: Vec<DeviceInfo>,
    pub folder: String,
}

/// Opens a URL in the user's browser.
type OpenUrl = Box<dyn Fn(&str) -> google::R<()> + Send>;

enum Msg {
    SyncNow,
    /// Something changed locally (label, project): sync soon.
    Changed,
    Connect(OpenUrl),
}

/// Handle kept in the Tauri state.
#[derive(Clone)]
pub struct Sync {
    status: Arc<Mutex<SyncStatus>>,
    tx: Sender<Msg>,
    db: Db,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A readable name for this computer, shown in Settings on every device.
/// macOS: the name set in System Settings ("Giuseppe's MacBook"), not the
/// network host name ("giuseppe---mc1.home"). Elsewhere: the host name.
pub fn device_name() -> String {
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("scutil").args(["--get", "ComputerName"]).output() {
        let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() && !name.is_empty() {
            return name;
        }
    }
    let host = gethostname::gethostname().to_string_lossy().to_string();
    host.split('.').next().unwrap_or(&host).to_string()
}

impl Sync {
    pub fn status(&self) -> SyncStatus {
        lock(&self.status).clone()
    }

    pub fn sync_now(&self) {
        let _ = self.tx.send(Msg::SyncNow);
    }

    /// Call after a local change that other computers should get soon.
    pub fn changed(&self) {
        let _ = self.tx.send(Msg::Changed);
    }

    /// Starts the Google sign-in; `open_url` opens the browser.
    pub fn connect(&self, open_url: impl Fn(&str) -> google::R<()> + Send + 'static) {
        lock(&self.status).signing_in = true;
        let _ = self.tx.send(Msg::Connect(Box::new(open_url)));
    }

    /// Forgets the Google account. Data in Drive and on this computer stays.
    pub fn disconnect(&self) {
        google::delete_refresh_token();
        let conn = lock(&self.db);
        let _ = db::set_setting(&conn, "sync_email", "");
        let mut s = lock(&self.status);
        s.connected = false;
        s.email = None;
        s.last_error = None;
    }
}

pub fn spawn(db: Db) -> Sync {
    let (tx, rx) = channel::<Msg>();
    let (device_id, email, last_sync, devices) = {
        let conn = lock(&db);
        (
            db::device_id(&conn).unwrap_or_default(),
            db::get_setting(&conn, "sync_email").ok().flatten().filter(|e| !e.is_empty()),
            db::get_setting(&conn, "sync_last_ms").ok().flatten().and_then(|v| v.parse().ok()),
            db::get_setting(&conn, "sync_devices")
                .ok()
                .flatten()
                .and_then(|v| serde_json::from_str(&v).ok())
                .unwrap_or_default(),
        )
    };
    let status = Arc::new(Mutex::new(SyncStatus {
        configured: google::client().is_some(),
        connected: google::client().is_some() && google::load_refresh_token().is_some(),
        email,
        last_sync_ms: last_sync,
        this_device: device_id.clone(),
        devices,
        folder: FOLDER.to_string(),
        ..Default::default()
    }));
    let handle = Sync { status: status.clone(), tx, db: db.clone() };

    std::thread::Builder::new()
        .name("sync".into())
        .spawn(move || {
            let mut token: Option<(String, Instant)> = None;
            let mut msg: Option<Msg> = None;
            let mut sync_due = true; // sync once at start
            let mut change_at: Option<i64> = None;
            let mut last_attempt: i64 = 0;
            loop {
                match msg.take() {
                    Some(Msg::Connect(open_url)) => {
                        let result = google::sign_in(|u| open_url(u));
                        let mut s = lock(&status);
                        s.signing_in = false;
                        match result {
                            Ok(signed) => match google::save_refresh_token(&signed.refresh_token) {
                                Ok(()) => {
                                    s.connected = true;
                                    s.email = signed.email.clone();
                                    s.last_error = None;
                                    token = None;
                                    sync_due = true;
                                    let conn = lock(&db);
                                    let _ = db::set_setting(&conn, "sync_email", signed.email.as_deref().unwrap_or(""));
                                }
                                Err(e) => s.last_error = Some(format!("Could not save the Google sign-in: {e}")),
                            },
                            Err(e) => s.last_error = Some(e),
                        }
                    }
                    Some(Msg::SyncNow) => sync_due = true,
                    Some(Msg::Changed) => {
                        change_at.get_or_insert(db::now_ms() + AFTER_CHANGE_MS);
                    }
                    None => {}
                }

                let now = db::now_ms();
                let interval = if crate::tracker::platform::on_battery() { INTERVAL_ON_BATTERY_MS } else { INTERVAL_MS };
                if now - last_attempt >= interval || change_at.is_some_and(|t| now >= t) {
                    sync_due = true;
                }

                if sync_due && lock(&status).connected {
                    sync_due = false;
                    change_at = None;
                    last_attempt = now;
                    lock(&status).syncing = true;
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run_once(&db, &device_id, &mut token, now)
                    }))
                    .unwrap_or_else(|_| Err("Unexpected error during sync.".into()));
                    let mut s = lock(&status);
                    s.syncing = false;
                    match result {
                        Ok(devices) => {
                            s.last_sync_ms = Some(now);
                            s.last_error = None;
                            s.devices = devices;
                        }
                        Err(e) => {
                            if e == google::SIGNED_OUT {
                                google::delete_refresh_token();
                                s.connected = false;
                            }
                            s.last_error = Some(e);
                        }
                    }
                }

                msg = match rx.recv_timeout(TICK) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
            }
        })
        .expect("cannot start sync thread");
    handle
}

fn gzip(bytes: &[u8]) -> google::R<Vec<u8>> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(bytes).map_err(|e| e.to_string())?;
    enc.finish().map_err(|e| e.to_string())
}

fn gunzip(bytes: &[u8]) -> google::R<Vec<u8>> {
    let mut out = Vec::new();
    GzDecoder::new(bytes).read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// One full sync. Returns the known devices.
fn run_once(db: &Db, me: &str, token: &mut Option<(String, Instant)>, started: i64) -> google::R<Vec<DeviceInfo>> {
    // Access token (renewed when expired).
    if token.as_ref().is_none_or(|(_, until)| Instant::now() >= *until) {
        let refresh = google::load_refresh_token().ok_or(google::SIGNED_OUT)?;
        *token = Some(google::access_token(&refresh)?);
    }
    let drive = google::Drive::new(&token.as_ref().expect("just set").0);
    let folder = drive.folder(FOLDER)?;
    let files = drive.files_in(&folder)?;

    let (mut seen, since, mut devices): (HashMap<String, String>, i64, Vec<DeviceInfo>) = {
        let conn = lock(db);
        (
            db::get_setting(&conn, "sync_seen").ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default(),
            db::get_setting(&conn, "sync_activity_since").ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(0),
            db::get_setting(&conn, "sync_devices").ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default(),
        )
    };

    // 1. Download what other computers changed, state first (projects before labels).
    let mut theirs: Vec<&google::DriveFile> = files
        .iter()
        .filter(|f| !f.name.contains(me) && seen.get(&f.id) != Some(&f.modified_time))
        .collect();
    theirs.sort_by_key(|f| !f.name.starts_with("state-"));
    for f in theirs {
        let bytes = drive.download(&f.id)?;
        if f.name.starts_with("state-") {
            let state: merge::StateFile = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", f.name))?;
            merge::import_state(&lock(db), &state).map_err(|e| e.to_string())?;
            devices.retain(|d| d.device_id != state.device_id);
            devices.push(DeviceInfo { device_id: state.device_id, name: state.device_name, last_seen_ms: state.written_at });
        } else if f.name.starts_with("activity-") {
            let file: merge::ActivityFile =
                serde_json::from_slice(&gunzip(&bytes)?).map_err(|e| format!("{}: {e}", f.name))?;
            merge::import_activity(&lock(db), &file, me).map_err(|e| e.to_string())?;
        }
        seen.insert(f.id.clone(), f.modified_time.clone());
    }

    // 2. Upload this computer's state and the days of activity that changed.
    let existing: HashMap<&str, &str> = files.iter().map(|f| (f.name.as_str(), f.id.as_str())).collect();
    let upload = |name: &str, mime: &str, content: &[u8]| -> google::R<()> {
        match existing.get(name) {
            Some(id) => drive.update(id, mime, content),
            None => drive.create(&folder, name, mime, content),
        }
    };
    let name = device_name();
    let (state, days) = {
        let conn = lock(db);
        (
            merge::export_state(&conn, me, &name, started).map_err(|e| e.to_string())?,
            merge::changed_activity_days(&conn, me, since).map_err(|e| e.to_string())?,
        )
    };
    upload(&merge::state_file_name(me), "application/json", &serde_json::to_vec(&state).map_err(|e| e.to_string())?)?;
    for day in &days {
        let file = merge::export_activity_day(&lock(db), me, day).map_err(|e| e.to_string())?;
        let json = serde_json::to_vec(&file).map_err(|e| e.to_string())?;
        upload(&merge::activity_file_name(me, day), "application/gzip", &gzip(&json)?)?;
    }

    devices.retain(|d| d.device_id != me);
    devices.push(DeviceInfo { device_id: me.to_string(), name, last_seen_ms: started });
    devices.sort_by(|a, b| a.name.cmp(&b.name));

    // 3. Remember what we've seen and up to when our activity is uploaded.
    let conn = lock(db);
    let save = |k: &str, v: String| db::set_setting(&conn, k, &v).map_err(|e| e.to_string());
    save("sync_seen", serde_json::to_string(&seen).map_err(|e| e.to_string())?)?;
    save("sync_activity_since", started.to_string())?;
    save("sync_last_ms", started.to_string())?;
    save("sync_devices", serde_json::to_string(&devices).map_err(|e| e.to_string())?)?;
    Ok(devices)
}
