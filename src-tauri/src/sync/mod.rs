//! Sync across computers through the user's own Google Drive (CLAUDE.md §5).
//!
//! One background thread. It syncs: at start, after connecting, on "Sync now",
//! one minute after a local change (labels, projects), right after the computer
//! wakes up, and otherwise every 15 minutes (30 on battery). A sync downloads
//! the files other computers changed and merges them, then uploads only what
//! changed: this computer's state (projects + labels), its days of activity and
//! the weekly recaps for the `/life-recap` skill. Each computer only writes its
//! own files, so there are no conflicting writes on Drive (one exception, once:
//! `remove_addresses`).

pub mod google;
pub mod merge;

use crate::db::{self, Db};
use crate::recap;
use base64::Engine;
use sha2::{Digest, Sha256};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::io::{Read, Write};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
    /// If the sign-in can't be removed Kairos stays connected and says so: it
    /// would connect again by itself at the next start.
    pub fn disconnect(&self) -> google::R<()> {
        google::delete_refresh_token()
            .map_err(|e| format!("Still connected: the Google sign-in could not be removed from this computer ({e})."))?;
        {
            // From here on nothing is uploaded, not even by a sync already running.
            let mut s = lock(&self.status);
            s.connected = false;
            s.email = None;
            s.last_error = None;
        }
        db::set_setting(&lock(&self.db), "sync_email", "")
            .map_err(|e| format!("Disconnected, but the account name is still stored on this computer ({e})."))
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
            let mut token: Option<(String, i64)> = None;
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
                        run_once(&db, &device_id, &mut token, now, &|| lock(&status).connected)
                    }))
                    .unwrap_or_else(|_| Err("Unexpected error during sync.".into()));
                    let mut s = lock(&status);
                    s.syncing = false;
                    match result {
                        // Disconnected while syncing: how it ended doesn't matter.
                        _ if !s.connected => token = None,
                        Ok((devices, warning)) => {
                            s.last_sync_ms = Some(now);
                            s.last_error = warning;
                            s.devices = devices;
                        }
                        Err(e) => {
                            token = None; // e.g. a 401: get a fresh token next time
                            if e == google::SIGNED_OUT {
                                let _ = google::delete_refresh_token(); // useless by now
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

const DISCONNECTED: &str = "Disconnected during the sync.";

/// Short fingerprint of a file's content, to skip uploading it again unchanged.
fn fingerprint(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(Sha256::digest(bytes))
}

/// Unix ms of a Drive `modifiedTime` (RFC 3339).
fn drive_time_ms(t: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(t).ok().map(|t| t.timestamp_millis())
}

fn gunzip(bytes: &[u8]) -> google::R<Vec<u8>> {
    let mut out = Vec::new();
    GzDecoder::new(bytes).read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Older versions of Kairos also uploaded web addresses. Takes them out of every
/// activity file in the folder, whichever computer wrote it: one that is no
/// longer used would never clean its own. The file is replaced, not updated,
/// because Drive keeps the older versions of an updated file for weeks. The new
/// copy is made first: a sync interrupted here leaves a duplicate, never a hole.
fn remove_addresses(
    drive: &google::Drive,
    folder: &str,
    files: &[google::DriveFile],
    still_connected: &dyn Fn() -> bool,
) -> google::R<()> {
    for f in files.iter().filter(|f| f.name.starts_with("activity-")) {
        let json = gunzip(&drive.download(&f.id)?).unwrap_or_default();
        // Unreadable files are left alone: the sync reports them.
        let Some(clean) = serde_json::from_slice::<merge::ActivityFile>(&json)
            .ok()
            .filter(|a| a.format_version <= merge::FORMAT_VERSION)
            .and_then(merge::without_addresses)
        else {
            continue;
        };
        if !still_connected() {
            return Err(DISCONNECTED.into());
        }
        let content = gzip(&serde_json::to_vec(&clean).map_err(|e| e.to_string())?)?;
        // Same date as the original: it tells when that computer last synced.
        drive.create(folder, &f.name, "application/gzip", &content, Some(&f.modified_time))?;
        drive.delete(&f.id)?;
    }
    Ok(())
}

/// One full sync. Returns the known devices, and a warning about files of other
/// computers that could not be read (they are skipped, the rest goes on).
fn run_once(
    db: &Db,
    me: &str,
    token: &mut Option<(String, i64)>,
    started: i64,
    still_connected: &dyn Fn() -> bool,
) -> google::R<(Vec<DeviceInfo>, Option<String>)> {
    // Access token (renewed when expired).
    if token.as_ref().is_none_or(|(_, until)| db::now_ms() >= *until) {
        let refresh = google::load_refresh_token().ok_or(google::SIGNED_OUT)?;
        *token = Some(google::access_token(&refresh)?);
    }
    let drive = google::Drive::new(&token.as_ref().expect("just set").0);
    let folder = drive.folder(FOLDER)?;
    let mut files = drive.files_in(&folder)?;

    // Once on each computer, so also after the last one has been updated.
    let addresses_removed = db::get_setting(&lock(db), "sync_addresses_removed").map_err(|e| e.to_string())?;
    if addresses_removed.is_none() {
        remove_addresses(&drive, &folder, &files, still_connected)?;
        files = drive.files_in(&folder)?;
        db::set_setting(&lock(db), "sync_addresses_removed", "1").map_err(|e| e.to_string())?;
    }

    #[allow(clippy::type_complexity)]
    let (mut seen, since, mut devices, uploaded): (HashMap<String, String>, i64, Vec<DeviceInfo>, HashMap<String, String>) = {
        let conn = lock(db);
        fn json_setting<T: serde::de::DeserializeOwned>(conn: &rusqlite::Connection, k: &str) -> Option<T> {
            db::get_setting(conn, k).ok().flatten().and_then(|v| serde_json::from_str(&v).ok())
        }
        (
            json_setting(&conn, "sync_seen").unwrap_or_default(),
            db::get_setting(&conn, "sync_activity_since").ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(0),
            json_setting(&conn, "sync_devices").unwrap_or_default(),
            // Fingerprints of the state and recap files as last uploaded.
            json_setting(&conn, "sync_uploaded").unwrap_or_default(),
        )
    };

    // This computer's files are missing (new Drive folder, or another Google
    // account): upload all of its activity again, not only the recent days.
    let since = if files.iter().any(|f| f.name == merge::state_file_name(me)) { since } else { 0 };
    // Days whose events ended up to the longest idle limit before the last sync
    // may have been shortened since (back-dated to the last input): send them again.
    let since = (since - crate::tracker::PASSIVE_IDLE_LIMIT_S as i64 * 1000).max(0);

    // 1. Download what other computers changed, state first (projects before labels).
    let mut theirs: Vec<&google::DriveFile> = files
        .iter()
        .filter(|f| f.name.starts_with("state-") || f.name.starts_with("activity-")) // recaps are only for the skill
        .filter(|f| !f.name.contains(me) && seen.get(&f.id) != Some(&f.modified_time))
        .collect();
    theirs.sort_by_key(|f| !f.name.starts_with("state-"));
    let mut unreadable: Vec<&str> = Vec::new();
    for f in theirs {
        let bytes = drive.download(&f.id)?;
        // A file we can't read (damaged, or from a newer Kairos) is skipped, not
        // marked as seen, and must not stop the rest of the sync.
        let read = if f.name.starts_with("state-") {
            serde_json::from_slice::<merge::StateFile>(&bytes)
                .ok()
                .filter(|s| s.format_version <= merge::FORMAT_VERSION)
                .map(|state| -> google::R<()> {
                    merge::import_state(&lock(db), &state).map_err(|e| e.to_string())?;
                    devices.retain(|d| d.device_id != state.device_id);
                    devices.push(DeviceInfo { device_id: state.device_id, name: state.device_name, last_seen_ms: state.written_at });
                    Ok(())
                })
        } else {
            gunzip(&bytes)
                .ok()
                .and_then(|json| serde_json::from_slice::<merge::ActivityFile>(&json).ok())
                .filter(|a| a.format_version <= merge::FORMAT_VERSION)
                .map(|file| merge::import_activity(&lock(db), &file, me).map(|_| ()).map_err(|e| e.to_string()))
        };
        match read {
            Some(result) => {
                result?;
                seen.insert(f.id.clone(), f.modified_time.clone());
            }
            None => unreadable.push(&f.name),
        }
    }
    // Another computer's last sync = the newest of its files on Drive.
    for d in devices.iter_mut().filter(|d| d.device_id != me) {
        let newest = files.iter().filter(|f| f.name.contains(&d.device_id)).filter_map(|f| drive_time_ms(&f.modified_time)).max();
        if let Some(ms) = newest {
            d.last_seen_ms = d.last_seen_ms.max(ms);
        }
    }

    // 2. Upload this computer's state and the days of activity that changed.
    let existing: HashMap<&str, &str> = files.iter().map(|f| (f.name.as_str(), f.id.as_str())).collect();
    let upload = |name: &str, mime: &str, content: &[u8]| -> google::R<()> {
        if !still_connected() {
            return Err(DISCONNECTED.into());
        }
        match existing.get(name) {
            Some(id) => drive.update(id, mime, content),
            None => drive.create(&folder, name, mime, content, None),
        }
    };
    // Uploads only if `basis` (the content minus timestamps) changed since the last upload.
    let mut kept: HashMap<String, String> = HashMap::new();
    let mut upload_if_changed = |name: &str, mime: &str, basis: &[u8], content: &[u8]| -> google::R<()> {
        let print = fingerprint(basis);
        if uploaded.get(name) != Some(&print) || !existing.contains_key(name) {
            upload(name, mime, content)?;
        }
        kept.insert(name.to_string(), print);
        Ok(())
    };
    let name = device_name();
    let (state, days) = {
        let conn = lock(db);
        (
            merge::export_state(&conn, me, &name, started).map_err(|e| e.to_string())?,
            merge::changed_activity_days(&conn, me, since).map_err(|e| e.to_string())?,
        )
    };
    let basis = serde_json::to_vec(&(&state.device_name, &state.projects, &state.labels)).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec(&state).map_err(|e| e.to_string())?;
    upload_if_changed(&merge::state_file_name(me), "application/json", &basis, &json)?;
    for day in &days {
        let file = merge::export_activity_day(&lock(db), me, day).map_err(|e| e.to_string())?;
        let json = serde_json::to_vec(&file).map_err(|e| e.to_string())?;
        upload_if_changed(&merge::activity_file_name(me, day), "application/gzip", &json, &gzip(&json)?)?;
    }

    devices.retain(|d| d.device_id != me);
    devices.push(DeviceInfo { device_id: me.to_string(), name: name.clone(), last_seen_ms: started });
    devices.sort_by(|a, b| a.name.cmp(&b.name));

    // Weekly recaps: this week, last week, and any week whose labels or activity changed.
    let names: HashMap<String, String> = devices.iter().map(|d| (d.device_id.clone(), d.name.clone())).collect();
    let mut weeks: BTreeSet<chrono::NaiveDate> = BTreeSet::new();
    let this_week = recap::monday_of(&chrono::Local, started);
    weeks.insert(this_week);
    weeks.insert(this_week - chrono::Days::new(7));
    for day in &days {
        let midday = merge::utc_day_start(day).unwrap_or(0) + 12 * 60 * 60 * 1000;
        weeks.insert(recap::monday_of(&chrono::Local, midday));
    }
    for start in db::labels_changed_since(&lock(db), since).map_err(|e| e.to_string())? {
        weeks.insert(recap::monday_of(&chrono::Local, start));
    }
    for monday in weeks.into_iter().filter(|m| *m <= this_week) {
        let mut r = recap::for_week(db, monday, &names, &name, started)?;
        let file_name = recap::file_name(me, &r.week);
        if r.active_min == 0 && r.labeled_min == 0 && !existing.contains_key(file_name.as_str()) {
            continue; // nothing to tell (an existing file is still updated, e.g. labels deleted)
        }
        let written_at = std::mem::take(&mut r.written_at);
        let basis = serde_json::to_vec(&r).map_err(|e| e.to_string())?;
        r.written_at = written_at;
        let json = serde_json::to_vec_pretty(&r).map_err(|e| e.to_string())?;
        upload_if_changed(&file_name, "application/json", &basis, &json)?;
    }

    // 3. Remember what we've seen and up to when our activity is uploaded.
    let conn = lock(db);
    let save = |k: &str, v: String| db::set_setting(&conn, k, &v).map_err(|e| e.to_string());
    save("sync_seen", serde_json::to_string(&seen).map_err(|e| e.to_string())?)?;
    save("sync_activity_since", started.to_string())?;
    save("sync_last_ms", started.to_string())?;
    save("sync_devices", serde_json::to_string(&devices).map_err(|e| e.to_string())?)?;
    save("sync_uploaded", serde_json::to_string(&kept).map_err(|e| e.to_string())?)?;
    let warning = (!unreadable.is_empty())
        .then(|| format!("Skipped files Kairos can't read (newer version or damaged): {}", unreadable.join(", ")));
    Ok((devices, warning))
}
