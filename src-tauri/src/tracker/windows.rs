//! Windows access: foreground window, browser URL (UI Automation), screen lock.
//! No special permissions are needed on Windows.

use super::RawWindow;
use uiautomation::patterns::UIValuePattern;
use uiautomation::types::{ControlType, Handle, TreeScope, UIProperty};
use uiautomation::variants::Variant;
use uiautomation::UIAutomation;
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, OpenInputDesktop, SwitchDesktop, DESKTOP_SWITCHDESKTOP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

pub fn active_window() -> Option<RawWindow> {
    active_win_pos_rs::get_active_window().ok().map(Into::into)
}

/// The lock screen runs on a separate "secure desktop": while it is shown,
/// our process cannot open or switch to the input desktop.
pub fn is_screen_locked() -> bool {
    unsafe {
        let desk = OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP);
        if desk.is_null() {
            return true;
        }
        let ok = SwitchDesktop(desk);
        CloseDesktop(desk);
        ok == 0
    }
}

/// Seconds since the last keyboard/mouse input (any app).
pub fn idle_seconds() -> u64 {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return 0;
    }
    // Tick counts wrap every 49.7 days; an input stamped just after we read the
    // clock gives a "negative" value, treated as no idle time.
    let ms = unsafe { GetTickCount() }.wrapping_sub(info.dwTime);
    if ms > u32::MAX / 2 { 0 } else { (ms / 1000) as u64 }
}

/// True when the PC runs on battery (AC line offline).
pub fn on_battery() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    unsafe { GetSystemPowerStatus(&mut status) != 0 && status.ACLineStatus == 0 }
}

pub fn screen_recording_granted() -> bool {
    true
}

pub fn request_screen_recording() -> bool {
    true
}

thread_local! {
    // One COM/UI Automation instance per thread, created on first use.
    static UIA: Option<UIAutomation> = UIAutomation::new().ok();
}

/// Reads the address bar of the foreground browser window: it is the first
/// "Edit" control in the window (Chrome, Edge, Brave, Firefox). Language-independent.
/// The value often has no scheme ("github.com/foo"); `context.rs` handles that.
pub fn browser_url(_app: &str) -> Option<String> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    UIA.with(|uia| {
        let uia = uia.as_ref()?;
        let root = uia.element_from_handle(Handle::from(hwnd as isize)).ok()?;
        let condition = uia
            .create_property_condition(
                UIProperty::ControlType,
                Variant::from(ControlType::Edit as i32),
                None,
            )
            .ok()?;
        let edit = root.find_first(TreeScope::Descendants, &condition).ok()?;
        let value: UIValuePattern = edit.get_pattern().ok()?;
        let url = value.get_value().ok()?;
        if url.trim().is_empty() { None } else { Some(url) }
    })
}
