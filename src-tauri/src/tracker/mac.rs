//! macOS access: foreground window, browser URL (AppleScript), screen lock,
//! Screen Recording permission (needed to read window titles).

use super::RawWindow;
use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::string::CFString;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> core_foundation::base::CFTypeRef;
    fn IOPSGetProvidingPowerSourceType(snapshot: core_foundation::base::CFTypeRef) -> core_foundation::string::CFStringRef;
}

/// True when the Mac runs on battery (not plugged in).
pub fn on_battery() -> bool {
    unsafe {
        let snapshot = IOPSCopyPowerSourcesInfo();
        if snapshot.is_null() {
            return false;
        }
        let kind = IOPSGetProvidingPowerSourceType(snapshot);
        let battery = !kind.is_null() && CFString::wrap_under_get_rule(kind) == "Battery Power";
        core_foundation::base::CFRelease(snapshot);
        battery
    }
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
}

/// Seconds since the last keyboard/mouse input (any app).
pub fn idle_seconds() -> u64 {
    const HID_SYSTEM_STATE: i32 = 1;
    const ANY_INPUT: u32 = !0;
    let s = unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, ANY_INPUT) };
    if s.is_finite() && s > 0.0 { s as u64 } else { 0 }
}

pub fn active_window() -> Option<RawWindow> {
    // The window library uses Objective-C objects that are released only by an
    // autorelease pool: without one, a background thread polling all day leaks memory.
    objc::rc::autoreleasepool(|| active_win_pos_rs::get_active_window().ok()).map(Into::into)
}

pub fn is_screen_locked() -> bool {
    unsafe {
        let d = CGSessionCopyCurrentDictionary();
        if d.is_null() {
            return false;
        }
        let dict: CFDictionary<CFString, CFType> = CFDictionary::wrap_under_create_rule(d);
        let flag = |key: &'static str| {
            dict.find(CFString::from_static_string(key)).and_then(|v| v.downcast::<CFBoolean>()).map(bool::from)
        };
        // Locked, or another user has the screen (fast user switching).
        flag("CGSSessionScreenIsLocked").unwrap_or(false) || flag("kCGSSessionOnConsoleKey") == Some(false)
    }
}

pub fn screen_recording_granted() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() }
}

/// Shows the system prompt (only the first time; afterwards the user must
/// enable it in System Settings → Privacy & Security → Screen Recording).
pub fn request_screen_recording() -> bool {
    unsafe { CGRequestScreenCaptureAccess() }
}

/// URL of the active tab. The first call per browser triggers macOS's
/// "allow to control <browser>" prompt (Automation permission).
pub fn browser_url(app: &str) -> Option<String> {
    let (bundle_name, expr) = match app {
        "Safari" => ("Safari", "URL of front document"),
        "Chrome" => ("Google Chrome", "URL of active tab of front window"),
        "Edge" => ("Microsoft Edge", "URL of active tab of front window"),
        "Brave" => ("Brave Browser", "URL of active tab of front window"),
        "Arc" => ("Arc", "URL of active tab of front window"),
        _ => return None, // Firefox has no AppleScript support
    };
    // "is running" check: `tell application` would relaunch a browser that was just quit.
    let script = format!(
        r#"if application "{bundle_name}" is running then tell application "{bundle_name}" to get {expr}"#
    );
    let out = run_with_timeout(
        Command::new("osascript").arg("-e").arg(script),
        // Long enough to let the user answer the permission prompt the first time.
        Duration::from_secs(30),
    )?;
    let url = out.trim().to_string();
    if url.is_empty() || url == "missing value" { None } else { Some(url) }
}

fn run_with_timeout(cmd: &mut Command, timeout: Duration) -> Option<String> {
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Read the output while it runs: a long URL could otherwise fill the pipe
    // and block the child until the timeout.
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut stdout, &mut s).ok().map(|_| s)
    });
    let start = Instant::now();
    loop {
        match child.try_wait().ok()? {
            Some(status) if status.success() => return reader.join().ok().flatten(),
            Some(_) => return None,
            None if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}
