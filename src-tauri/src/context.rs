//! Turns raw window data (app name, title, URL) into clean, stable values:
//! a normalized app name and a "context" (website domain or VS Code workspace).
//! Pure functions only: no OS calls, fully unit-tested.

use std::path::Path;

/// What the user was doing inside an app, at a level that is useful for summaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Context {
    /// Website, e.g. "reddit.com".
    Site(String),
    /// VS Code / Cursor workspace, e.g. "robopack".
    Workspace(String),
}

impl Context {
    pub fn kind(&self) -> &'static str {
        match self {
            Context::Site(_) => "site",
            Context::Workspace(_) => "workspace",
        }
    }
    pub fn value(&self) -> &str {
        match self {
            Context::Site(v) | Context::Workspace(v) => v,
        }
    }
}

/// Same program, same name on macOS and Windows.
/// `app_name` is what the OS reports ("Code", "Google Chrome", "chrome.exe"…),
/// `process_path` is used as a fallback when the name is empty.
pub fn normalize_app(app_name: &str, process_path: &Path) -> String {
    // Some apps put invisible characters in their name (WhatsApp starts with U+200E):
    // without this, "‎WhatsApp" and "WhatsApp" would be two different apps.
    let mut name: String = app_name
        .chars()
        .filter(|c| !c.is_control() && !is_invisible(*c))
        .collect::<String>()
        .trim()
        .to_string();
    if name.is_empty() {
        name = process_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
    }
    if name.to_lowercase().ends_with(".exe") {
        name.truncate(name.len() - 4);
    }
    let known = match name.to_lowercase().as_str() {
        "code" | "visual studio code" | "code - insiders" | "visual studio code - insiders" => {
            "VS Code"
        }
        "cursor" => "Cursor",
        "google chrome" | "chrome" => "Chrome",
        "microsoft edge" | "msedge" => "Edge",
        "brave browser" | "brave" => "Brave",
        "firefox" | "mozilla firefox" => "Firefox",
        "safari" => "Safari",
        "arc" => "Arc",
        "kairos" => "Kairos", // dev builds run the raw binary, named in lowercase
        "zoom.us" | "zoom" | "zoom workplace" => "Zoom",
        "microsoft teams" | "ms-teams" | "teams" => "Teams",
        _ => return name,
    };
    known.to_string()
}

/// Zero-width and text-direction marks.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// The OS lock screen showing as the foreground app, a moment before the
/// "locked" flag is set (macOS: loginwindow, Windows: LockApp).
pub fn is_lock_screen(app: &str) -> bool {
    matches!(app, "loginwindow" | "LockApp" | "ScreenSaverEngine")
}

pub fn is_browser(app: &str) -> bool {
    matches!(app, "Chrome" | "Edge" | "Brave" | "Firefox" | "Safari" | "Arc")
}

pub fn is_editor(app: &str) -> bool {
    matches!(app, "VS Code" | "Cursor")
}

/// Sites where the subdomain is a different product (Gmail vs Meet vs Docs),
/// so we keep it instead of collapsing to the registrable domain.
const KEEP_SUBDOMAIN: &[&str] = &["google.com", "microsoft.com"];

/// Host of a URL, without "www.". Accepts URLs without scheme
/// (Chrome's address bar on Windows shows "github.com/foo").
pub fn host_from_url(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.contains(char::is_whitespace) {
        return None; // typed search text, not a URL
    }
    let with_scheme = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    let parsed = url::Url::parse(&with_scheme).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None; // chrome://, about:, file:// …
    }
    let host = parsed.host_str()?.to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    if host.is_empty() { None } else { Some(host) }
}

/// "old.reddit.com" → "reddit.com", "support.industry.siemens.com" → "siemens.com",
/// "meet.google.com" stays "meet.google.com", "localhost" stays "localhost".
pub fn domain_from_url(raw: &str) -> Option<String> {
    let host = host_from_url(raw)?;
    if host.parse::<std::net::IpAddr>().is_ok() || !host.contains('.') {
        return Some(host);
    }
    let registrable = psl::domain_str(&host).unwrap_or(&host).to_string();
    if KEEP_SUBDOMAIN.contains(&registrable.as_str()) {
        Some(host)
    } else {
        Some(registrable)
    }
}

/// VS Code / Cursor window title → workspace (folder) name.
/// Default title format: "[●] file — workspace — Visual Studio Code"
/// (" - " on Windows). Remote: "file — proj [SSH: host] — Visual Studio Code".
/// Returns None when the title has no workspace part (no folder open).
pub fn workspace_from_title(title: &str) -> Option<String> {
    let mut t = title.trim().trim_start_matches('●').trim().to_string();
    let sep = if t.contains(" — ") { " — " } else { " - " };
    for suffix in [
        "Visual Studio Code - Insiders",
        "Visual Studio Code",
        "Cursor",
        "VSCodium",
    ] {
        let full = format!("{sep}{suffix}");
        if t.ends_with(&full) {
            t.truncate(t.len() - full.len());
            break;
        }
    }
    let parts: Vec<&str> = t
        .split(sep)
        .map(str::trim)
        .filter(|p| !p.is_empty() && *p != "[Extension Development Host]")
        .collect();
    if parts.len() < 2 {
        return None;
    }
    let mut ws = parts[parts.len() - 1].to_string();
    // Drop remote / workspace markers: "proj [SSH: piComputer]", "proj (Workspace)".
    if let Some(i) = ws.find(" [") {
        ws.truncate(i);
    }
    if let Some(stripped) = ws.strip_suffix(" (Workspace)") {
        ws = stripped.to_string();
    }
    let ws = ws.trim().to_string();
    if ws.is_empty() { None } else { Some(ws) }
}

/// Context for the current window, if the app has one.
pub fn context_for(app: &str, title: &str, url: Option<&str>) -> Option<Context> {
    if is_editor(app) {
        return workspace_from_title(title).map(Context::Workspace);
    }
    if is_browser(app) {
        return url.and_then(domain_from_url).map(Context::Site);
    }
    None
}

/// The URL without its query string and fragment (from the first `?` or `#`):
/// less data stored and synced, and no search terms or tokens. Sites are told
/// apart by the host alone, so nothing else changes.
pub fn strip_query(url: &str) -> String {
    url.split(['?', '#']).next().unwrap_or(url).to_string()
}

/// "Passive" activity: calls and videos, where no keyboard/mouse input is normal.
/// For these the idle limit is much longer, so meetings are not cut.
pub fn is_passive(app: &str, url: Option<&str>) -> bool {
    if matches!(app, "Zoom" | "Teams" | "FaceTime" | "Webex") {
        return true;
    }
    let Some(host) = url.and_then(host_from_url) else {
        return false;
    };
    const PASSIVE_HOSTS: &[&str] = &[
        "meet.google.com",
        "teams.microsoft.com",
        "teams.live.com",
        "zoom.us",
        "youtube.com",
        "netflix.com",
        "twitch.tv",
        "vimeo.com",
        "primevideo.com",
        "disneyplus.com",
    ];
    PASSIVE_HOSTS
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn app(name: &str) -> String {
        normalize_app(name, &PathBuf::new())
    }

    #[test]
    fn app_names_are_the_same_on_mac_and_windows() {
        assert_eq!(app("Code"), "VS Code");
        assert_eq!(app("Visual Studio Code"), "VS Code");
        assert_eq!(app("Google Chrome"), "Chrome");
        assert_eq!(app("chrome.exe"), "Chrome");
        assert_eq!(app("msedge"), "Edge");
        assert_eq!(app("Microsoft Edge"), "Edge");
        assert_eq!(app("Telegram"), "Telegram");
        assert_eq!(app("\u{200E}WhatsApp"), "WhatsApp");
        assert_eq!(app("LockApp.exe"), "LockApp");
        assert!(is_lock_screen(&app("loginwindow")));
        assert_eq!(app("Notepad.exe"), "Notepad");
        assert_eq!(
            normalize_app("", &PathBuf::from("/Apps/Spotify.exe")),
            "Spotify"
        );
    }

    #[test]
    fn domains_are_grouped() {
        assert_eq!(domain_from_url("https://old.reddit.com/r/rust").unwrap(), "reddit.com");
        assert_eq!(domain_from_url("https://www.reddit.com/").unwrap(), "reddit.com");
        assert_eq!(
            domain_from_url("https://support.industry.siemens.com/cs/").unwrap(),
            "siemens.com"
        );
        assert_eq!(domain_from_url("https://news.bbc.co.uk/x").unwrap(), "bbc.co.uk");
        assert_eq!(domain_from_url("github.com/foo/bar").unwrap(), "github.com");
        assert_eq!(domain_from_url("https://meet.google.com/abc").unwrap(), "meet.google.com");
        assert_eq!(domain_from_url("https://www.google.com/search?q=x").unwrap(), "google.com");
        assert_eq!(domain_from_url("http://localhost:1420/").unwrap(), "localhost");
        assert_eq!(domain_from_url("http://192.168.1.10:8080").unwrap(), "192.168.1.10");
        assert_eq!(domain_from_url("chrome://newtab/"), None);
        assert_eq!(domain_from_url("how to cook pasta"), None);
        assert_eq!(domain_from_url(""), None);
    }

    #[test]
    fn vscode_workspace_from_title() {
        let ws = |t| workspace_from_title(t);
        assert_eq!(ws("main.rs — robopack — Visual Studio Code").unwrap(), "robopack");
        assert_eq!(ws("● main.rs — robopack — Visual Studio Code").unwrap(), "robopack");
        assert_eq!(ws("main.rs - robopack - Visual Studio Code").unwrap(), "robopack");
        assert_eq!(
            ws("app.py — Renpho2Garmin [SSH: piComputer] — Visual Studio Code").unwrap(),
            "Renpho2Garmin"
        );
        assert_eq!(ws("index.ts — peppos.dev — Cursor").unwrap(), "peppos.dev");
        assert_eq!(ws("a.ts — mono (Workspace) — Visual Studio Code").unwrap(), "mono");
        assert_eq!(
            ws("CLAUDE.md — tg_tracker — Visual Studio Code - Insiders").unwrap(),
            "tg_tracker"
        );
        // No folder open: only the file name, no workspace.
        assert_eq!(ws("Untitled-1 — Visual Studio Code"), None);
        assert_eq!(ws("Visual Studio Code"), None);
        assert_eq!(ws(""), None);
    }

    #[test]
    fn context_depends_on_app() {
        assert_eq!(
            context_for("Chrome", "Reddit", Some("https://www.reddit.com/")),
            Some(Context::Site("reddit.com".into()))
        );
        assert_eq!(
            context_for("VS Code", "a.rs — robopack — Visual Studio Code", None),
            Some(Context::Workspace("robopack".into()))
        );
        assert_eq!(context_for("Telegram", "Chat", None), None);
        assert_eq!(context_for("Firefox", "Some page", None), None);
    }

    #[test]
    fn passive_activities() {
        assert!(is_passive("Zoom", None));
        assert!(is_passive("Chrome", Some("https://meet.google.com/abc-def")));
        assert!(is_passive("Chrome", Some("https://www.youtube.com/watch?v=1")));
        assert!(is_passive("Safari", Some("https://m.youtube.com/watch?v=1")));
        assert!(!is_passive("Chrome", Some("https://github.com")));
        assert!(!is_passive("VS Code", None));
    }

    #[test]
    fn urls_lose_query_and_fragment() {
        assert_eq!(strip_query("https://www.google.com/search?q=secret&hl=it"), "https://www.google.com/search");
        assert_eq!(strip_query("https://docs.google.com/document/d/abc/edit#heading=h.1"), "https://docs.google.com/document/d/abc/edit");
        assert_eq!(strip_query("https://github.com/GppCalcagno/Kairos"), "https://github.com/GppCalcagno/Kairos");
    }
}
