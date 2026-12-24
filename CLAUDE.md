# Kairos

A personal automatic time tracker inspired by Toggl Track (desktop), but **more automatic**: it records which app, website and VS Code project you are using, groups activity into **sessions** and shows what you did in each time slot. The user can **label** sessions or ranges with `Project · description`; adding an activity by hand (time away from the computer) is possible but secondary. Runs on **macOS and Windows** (portable build too) and syncs data to **Google Drive**.

*Kairos* (Greek): the right moment, time as lived rather than measured.

**Main goal: accurate, complete tracking.** The app collects data and shows what happened. **Real analysis happens outside the app**, on the data synced to Drive (via the `/life-recap` skill, which reads the weekly `recap-*.json` files).

> Status: **steps 1–4 and 6 (sync) implemented; installed and running daily on the user's Mac** (`/Applications/Kairos.app`) (tracker, timeline + session summary, labels + projects + manual activities, dashboard); tracker still being validated. Windows: the CI portable build runs on the user's work PC (2026-12-14, first check OK); the detailed Windows checklist (§12) is still open.

---

## 0. How to work on this project (for Claude)

- **Language: everything in the repo is in English**: code, comments, UI text, docs (this file included), commit messages. **Talk to the user in Italian** in chat.
- **The user does not read the code.** Internal complexity is fine when it improves reliability, accuracy or performance.
- **But avoid over-engineering**: no abstractions, layers or dependencies that don't solve a real problem.
- **Explain every technical choice and trade-off to the user** in chat, in plain words.
- **Automated tests** on critical parts: sync merge, sessions and summaries, domain/workspace extraction, tracker state machine.
- **No automatic categorization**: the app shows what you did; the project is always assigned by the user.
- **Activity first, labels second**: the UI gives most space to recorded activity. Labels are metadata on top of sessions; manual activities are a secondary feature (no timer).
- **Recorded activity is never lost**:
  - `activity_events` is **always** saved and synced, even if the user never creates an entry;
  - no automatic cleanup or expiry;
  - creating, editing or deleting an entry **never touches** the underlying activity.
  - Entries are an **optional** layer on top of raw data.
- The user installs tools with **Homebrew**. Rust is installed via `rustup`.

## Usage flow

1. The app tracks in the background; nothing to do.
2. Whenever they want, the user opens the Timeline, clicks a session (or drags over a range), reads its summary (§4) and adds a **label: project (+ optional description)**. Labeling a session that is still going on creates an *open* label that follows the session until it ends; a newer label starting later takes over from it, and it never grows past the start of the next label ("End now" stops it by hand). It follows the activity of the computer that created it, and only that computer stores its end (another one sees that activity with a sync delay and would cut it early).
3. Away from the computer (meeting, call): **"+ Add activity"** with from/to, project, description.
4. Unlabeled sessions stay saved and show up as **"unlabeled"**, with the full app / site / VS Code project breakdown.

---

## 1. Scope

1. **Automatic tracking**: active app, window title, browser URL, VS Code project. Pauses when idle, when the screen is locked, or when the computer sleeps.
2. **Sessions with a readable summary**: each timeline block shows **what you did** in that slot: apps, sites and VS Code projects, grouped so it doesn't get fragmented (see §4).
3. **Labels**: exactly **one project** (required) + optional description, on a whole session or on any dragged range. **One label per moment**: labels never overlap (enforced in `labels.rs`); a session can be split into consecutive labels, and a new label on a partly labeled session only covers the free part. Stored in `time_entries` (`source`: `session` | `range` | `manual`). **Manual activities** via "+ Add activity" (no timer).
4. **Projects**: just a **name and a color** (no category, no description). Created and edited **only in the Projects tab** ("+" to add; rename, recolor, archive = hidden from the picker with labels kept, delete only if no label uses it). When labeling, projects can only be chosen.
5. **Dashboard** for a period chosen by the user (see §6).
6. **Sync** via Google Drive across computers (see §5).

Out of scope: automatic categorization, analysis/insights inside the app, import/export (see §7), Toggl import, billing, teams, mobile app.

---

## 2. Tech stack

| Area | Choice | Why |
|---|---|---|
| Desktop app | **Tauri 2** | One codebase for Mac and Windows. About 10 MB (vs about 150 MB for Electron) and low RAM, which matters for something running all day. Builds a portable `.exe` on Windows. |
| **Core (Rust)** | tracker, database, sync, summaries | All background work lives in the native process, which stays alive while the app sits in the tray, whereas the WebView may be suspended. A single process writes to the DB, so no concurrency issues. |
| UI | **React + TypeScript + Vite** | A pure "view": calls Rust commands (`invoke`) and renders results. |
| Local database | **SQLite** via `rusqlite` (WAL) | One file, no server, robust to sudden shutdowns, summaries are SQL queries. |
| Active window | `active-win-pos-rs` | App, title and process path on Mac and Windows. |
| Browser URL (Mac) | AppleScript via `osascript` | Safari, Chrome, Arc, Brave and Edge expose the active tab URL. |
| Browser URL (Windows) | `uiautomation` crate | Reads the address bar (first "Edit" control) of Chrome, Edge, Brave, Firefox. No extension needed. |
| Domain from URL | `psl` crate (Public Suffix List) | `old.reddit.com` / `www.reddit.com` → `reddit.com`, `support.industry.siemens.com` → `siemens.com`. |
| Idle | `platform::idle_seconds()`: `CGEventSourceSecondsSinceLastEventType` (Mac), `GetLastInputInfo` with wrapping tick math (Windows) | Seconds since last input. The `user-idle` crate was dropped (2026-12-15): it double-released IOKit objects on Mac and could return ~49 days on Windows. |
| Screen lock and sleep | checked on every poll (see §9) | Otherwise time with a locked screen would be counted. |
| Battery and RAM | adaptive polling, batched DB writes, smart sync (uploads only what changed), UI polling paused while the window is hidden (`everyWhileVisible`); the **window only exists while open** (closing destroys it and its WebView) | Measured 2026-12-15: ~0.03% of one core in the background; ~280 MB RAM with the window alive, of which ~160 MB in WebKit processes freed when it is closed. |
| Tray and autostart | Tauri tray, `tauri-plugin-autostart`, `tauri-plugin-single-instance` | A second instance would track everything twice (installed builds only: development builds skip the plugin so they can run next to the installed app). Start at login is on by default in installed builds (toggle in Settings); the login item passes `--hidden`, so Kairos starts silently in the menu bar / tray. The window is not created at startup (`"create": false` in `tauri.conf.json`): `show_main_window` creates it at normal launches and from the tray/Dock, and closing it destroys it (`RunEvent::ExitRequested` with no code is prevented, so the app keeps running). |
| Google token | `keyring` | macOS Keychain / Windows Credential Manager. |
| Charts | plain HTML/CSS (no chart library) | Only bars and lists are needed; CSS keeps them light and fully styled. Follow the data-viz rules: validated palette, thin marks, 2px gaps in stacks, 4px rounded ends, recessive grid, hover tooltips, a name next to every color. |
| Tests | `cargo test` (core), `npm test` (UI: `vitest` + Testing Library, fake backend) | |

**Why not Electron:** its only advantage was having everything in TypeScript, i.e. readable. Since the code isn't read, Tauri wins on size, RAM and native API access.

**Reference:** [ActivityWatch](https://github.com/ActivityWatch/activitywatch) (open source) for tracking techniques. Not a dependency.

---

## 3. Architecture

```
┌──────────────────────────── Tauri app ──────────────────────────────┐
│  RUST CORE (always running, in tray)                                │
│  ┌──────────────┐  ┌──────────────┐  ┌──────────────┐               │
│  │ Tracker      │  │ Summaries    │  │ Drive sync   │               │
│  │ every 2s:    │  │ sessions and │  │ every 15 min │               │
│  │ app, title,  │  │ dashboard    │  │ + on changes │               │
│  │ URL, idle,   │  └──────┬───────┘  └──────┬───────┘               │
│  │ lock/sleep   │         │                 │                       │
│  └──────┬───────┘         ▼                 │                       │
│         └───────────► SQLite ◄──────────────┘                       │
│                         ▲                                           │
│                         │ commands (invoke)                         │
│  UI (React WebView): Calendar · List · Dashboard · Settings         │
└─────────────────────────┼───────────────────────────────────────────┘
                          ▼
     Google Drive → "Kairos/" folder (see §5)
```

**Tracker flow** (`src-tauri/src/tracker/mod.rs`):
1. At an **adaptive interval** read the foreground window and compute its **context**: site domain for browsers, workspace name for VS Code / Cursor (see §4). Interval: the user's choice **2 / 5 / 10 s** (Settings → Advanced, default 2; a new choice applies at once: the loop waits on a channel that `set_interval_s` wakes); on battery at least 4 s; away (no input ≥ 60 s), locked or no window: 10 s (`tracker::next_interval_s`, tested). The sleep-detection gap scales with the interval (`gap_limit_ms`). The browser URL is re-read only when the tab title changes (or every 60 s), and stored **without query string and fragment** (`context::strip_query`, decided 2026-12-15): less data, no search terms or tokens; sites only need the host.
2. If app and context are unchanged, **extend** the current event (*heartbeat*) in memory; otherwise start a new one, contiguous with the previous. The open event is **written to SQLite every 30 s** and at every change/pause/quit (`flush` on tray Quit and `RunEvent::Exit`). A few hundred rows per day.
3. **Automatic pause** when:
   - idle for more than the **idle limit** (Settings → Advanced "Away after": 2 / 5 / 10 / 15 min, default 5, setting `idle_limit_min`): the event end is **back-dated** to the last input;
   - screen locked (also when the lock screen app — `loginwindow` / `LockApp` — is in front, or another macOS user has the screen): ends at the last poll, or at the **last input** if there had already been ≥ 60 s without input (auto-lock / display sleep while away; calls and videos excluded);
   - computer asleep: two polls more than 15 s apart → the event ends at the last poll.
   - **paused by the user** from the tray (15 minutes / 1 hour / until tomorrow = next local midnight; setting `paused_until_ms`, wall clock, so it also holds after a restart or sleep): the window is not even read. "Resume" is in the tray and in the header.
4. **"No foreground window"** for less than 10 s (happens while switching apps) does not interrupt the event.
5. **Idle exceptions**: with Zoom/Meet/Teams in front, or a video site (YouTube…), the idle limit is 90 minutes, so calls aren't cut. The limit of the **open** event counts: if a call ends and another app comes to the front with no input, the call ends at the last poll, not at the last input. A back-dated end never goes further back than the open event's limit (guards against bogus idle values). Time spent reading the window/URL is added to the sleep-gap limit, so a slow browser is not taken for sleep.
6. **Coming back from a long pause** (> 15 min), a notification asks whether to record that time as an entry (e.g. meeting). Ignored → nothing happens. *(step 7)*
7. **Failed writes** (disk full, I/O error): an event leaves memory only after SQLite confirmed it; until then it is written again at every poll with its exact start and end (`TrackerCore::save`, tested). Meanwhile `Status.error` is set: the header says "Recording interrupted", the tray tooltip changes (plus a "!" in the Mac menu bar). At risk: what is still unsaved when the process ends.
8. **Sessions** are computed on the fly, never stored: events separated by less than the **session gap** (Settings → Advanced: 2 / 5 / 10 / 15 min, default 5, setting `session_gap_min`, read via `db::session_gap_ms`). Changing it regroups past days too.

---

## 4. What did I do in this time slot (session summary)

The key feature. Clicking a session, or selecting a time range in the calendar, shows a **hierarchical** summary: apps first, and under "container" apps the detail:

```
14:02 – 16:10 · 2h 08m active

VS Code                 1h 05m
  └ robopack               52m
  └ tg_tracker             13m
Chrome                    41m
  └ github.com             18m
  └ siemens.com            15m
  └ other                   8m
Telegram                  14m
other apps                 8m

[ Create entry ]
```

**Anti-fragmentation rules:**
- **Browsers**: detail by **registrable domain** (`reddit.com`), never by URL or page. Exception: `google.com` and `microsoft.com` keep the subdomain (`meet.google.com` ≠ `docs.google.com`).
- **VS Code / Cursor**: detail by **workspace**, from the title. On macOS the title is `file — workspace` (no app name); on Windows `file - workspace - Visual Studio Code`. Remote sessions (`[SSH: piComputer]`) keep only the workspace name.
- At most **5 items per level**. Items under 2 minutes or under 3% of the range go into **"other"** (for short ranges the 2-minute floor drops to 10% of the range, so a 4-minute session still shows its parts). Constants at the top of `summary.rs`.
- Other apps (Telegram, Finder…) have no detail: name only.
- **Readable names**: `Code` → `VS Code`, `chrome.exe` → `Chrome`, invisible characters stripped (`‎WhatsApp` → `WhatsApp`): same program, same name on Mac and Windows.

**Extra info, only when useful and not fragmented:**
- a one-line summary on top, e.g. *"Mostly: VS Code (robopack) · github.com"*;
- number of app switches in the session (one number: focused vs scattered work);
- an indicator showing whether the session is already (partly) covered by an entry.

The same summary, with the same rules, is used in the dashboard for a whole period.

---

## 5. Sync across devices

### Choice: Google Drive API, visible folder, files per device — implemented (`src-tauri/src/sync/`)

Scope **`drive.file`** (+ `openid email` to show the account): the app only accesses **files it created**; non-sensitive scope. One **visible** folder in "My Drive" (`Kairos`, or `Kairos-dev` for development builds), flat:

```
My Drive/Kairos/
├── state-<deviceId>.json                    # all projects + labels this computer knows (tombstones included)
├── activity-<deviceId>-<YYYY-MM-DD>.json.gz # one UTC day of that computer's activity (titles yes, URLs no)
└── recap-<deviceId>-<YYYY>-W<nn>.json       # weekly recap for /life-recap (recap.rs), all computers' data
```

**Schedule** (`sync/mod.rs`): at start, after connecting, on "Sync now", 1 minute after a local change (label/project commands call `sync.changed()`), and otherwise every **15 min (30 on battery)** measured on the wall clock, so it also syncs right after the computer wakes. The thread ticks every 60 s without network.

**Algorithm:**
1. List the folder; download only files of **other** devices whose `modifiedTime` changed since last seen (`sync_seen` setting), state files first.
2. Merge (`sync/merge.rs`, tested): projects and labels by `id`, **last-write-wins** on `updated_at` (SQL upsert `WHERE excluded.updated_at > …`); activity events inserted, or their end set to the owner's (it grows while in use and **shrinks** when idle is back-dated; only the owner changes its events). A device never imports its own activity. Activity days are re-sent from `sync_activity_since` minus 90 min (the longest idle limit), so back-dated ends reach the others; all days are re-sent when this computer's `state-` file is missing (new folder or Google account). A file of another computer that can't be read (damaged, newer `format_version`) is skipped with a warning, not marked as seen. The access-token expiry is wall-clock ms (`Instant` stops while a Mac sleeps); any failed sync drops the token.
3. Upload this device's `state-<me>.json` **only if projects/labels changed**, and the activity days changed since the last sync (`sync_activity_since`).
4. Write the **weekly recaps** (this week, last week, and weeks whose labels or own activity changed), again only if their content changed. State and recaps are skipped by comparing a SHA-256 of the content without timestamps with the one stored in `sync_uploaded`.
5. Store `sync_last_ms` and the known devices (`sync_devices`, shown in Settings). Another computer's "last sync" = the newest `modifiedTime` of its files.

**Disconnect** removes the token from the keychain; if that fails Kairos stays connected and says so. A sync already running stops before its next upload.

**Weekly recap** (`recap.rs`, tested): what the `/life-recap` skill reads. Monday–Sunday in local time, same numbers as the Dashboard (`dashboard::build`), names instead of ids, minutes instead of ms: totals (active / labeled / unlabeled), time per project, per computer, per day (with that day's labels: time, project, description, manual), and the app → site / VS Code project breakdown. **No window titles or URLs.** Every computer writes its own copy with the data of all computers (after sync they have the same data): for a week, read the most recently modified one. Weeks with no activity and no labels get no file.

**URLs are not uploaded** (user's choice, 2026-12-24; window titles still are): `export_activity_day` leaves them out, and they stay in the database of the computer that recorded them. Older versions did upload them, so each computer once (setting `sync_addresses_removed`) takes them out of **every** `activity-` file in the folder, also those of a computer no longer in use (`sync::remove_addresses`): new copy with the same date, then permanent delete of the original, because Drive keeps the old versions of an updated file for weeks. A computer still running an older version keeps uploading them until it is updated.

Each device writes only its own files (except for that clean-up): no write conflicts. Offline-first. Deletions travel as tombstones. Known limits: a project created with the same name on two computers before syncing appears twice (archive one); labels made on two computers for the same moment can overlap.

**Google login (desktop OAuth, `sync/google.rs`):**
- Loopback redirect on `127.0.0.1:<random port>` + **PKCE** + `state`; browser opened with `tauri-plugin-opener`. Refresh token in the OS keychain via `keyring` v3 (service `dev.peppos.kairos` / `-dev`).
- **OAuth client id/secret are not in the repo**: compiled in from `KAIROS_GOOGLE_CLIENT_ID` / `KAIROS_GOOGLE_CLIENT_SECRET` (env vars, or the git-ignored `.env.google` at the repo root, read by `build.rs`). CI gets them from the repo **secrets** of the same names. Without them the app builds and Settings says sync isn't set up.
- Google Cloud project: Drive API enabled, OAuth client type **Desktop app**, consent screen **External, In production** (in "Testing" refresh tokens expire after 7 days).
- HTTP with `ureq` (blocking, rustls), gzip with `flate2`.

### Alternatives considered

| Option | Pros | Cons | Verdict |
|---|---|---|---|
| **A. Drive API, files per device** | Free, no server, works with the portable build, data readable outside the app | Not real time (≤ 5 min delay), one-time OAuth setup | ✅ **Chosen** |
| B. Synced folder (Drive Desktop, iCloud, Syncthing) | No OAuth, same file format as A | Needs the sync client on every computer, so no portable use on other PCs | Fallback |
| C. Server on the Raspberry Pi (PocketBase) + Tailscale | Instant sync, web dashboard from the phone | Pi must stay on and reachable, backups are on the user | Only if a web dashboard is wanted |
| D. Managed cloud DB (Supabase, Turso) | Robust sync | Another account, third-party data, more offline code | Not justified |
| E. Google Sheets as DB | Human-readable | Slow, API limits, fragile schema | ❌ |
| F. CRDT / local-first frameworks | Automatic merge | Over-engineering for a single user | ❌ |

---

## 6. Dashboard (in the app)

Shows **what happened** in the chosen period, with no analysis or advice.

**Period selector:** Today · Last 7 days · Last 30 days · Custom (from/to). Rolling periods ending today. Day boundaries are local midnights computed by the UI and passed to `get_dashboard` (`dashboard.rs`, tested).

**Content:**
- **Active time = time covered by any computer, counted once** (`summary::union`): a video on the PC during work on the Mac is one hour, not two. Same for session and summary totals; per-computer splits (recap `devices`) are not merged.
- Three tiles: **active time**, **labeled time** (manual activities included, with % of active time covered) and **unlabeled time**. The same three numbers of one day are in the strip above the Timeline. Manual time is **not** shown apart (user's choice, 2026-12-24);
- **Time per project**, from labels;
- **Time per day** (periods of 2+ days): bars stacked by project (largest at the bottom), unlabeled time in neutral gray on top, legend below, tooltip with the breakdown on hover;
- **Apps, sites and VS Code projects**: the hierarchical summary of §4 over the whole period;
- device filter (all, Mac, Windows): **after sync** (step 6), when there is more than one device.

Real analysis (trends, comparisons, conclusions) happens **outside the app**, on the Drive data, later via `/life-recap`.

---

## 7. Import / Export — dropped

Removed from the plan by the user on 2026-12-15 (full zip export/import, CSV export, automatic local backup). Never implemented. Data outside the app = the Drive sync files (§5). Don't propose it again unless the user asks.

---

## 8. Data model (SQLite)

`id` = client-generated **UUID**. Times in **UTC Unix milliseconds**; time zone only in the UI. Synced records have `updated_at` and `deleted` (tombstone); **never `DELETE`**. Schema changes are appended to `MIGRATIONS` in `db.rs` (tracked with `PRAGMA user_version`).

```sql
CREATE TABLE activity_events (
  id           TEXT PRIMARY KEY,
  device_id    TEXT NOT NULL,
  start_ms     INTEGER NOT NULL,
  end_ms       INTEGER NOT NULL,
  app          TEXT NOT NULL,     -- normalized name: "VS Code", "Chrome"
  title        TEXT,              -- raw title (debug)
  url          TEXT,              -- URL without ?query and #fragment (older rows may have them); never synced,
                                  -- so NULL for other computers' events (older rows may have it)
  context_kind TEXT,              -- NULL | 'site' | 'workspace'
  context      TEXT               -- "reddit.com" | "robopack"
);

CREATE TABLE projects (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, category TEXT /* unused */, color TEXT,
  archived INTEGER DEFAULT 0, updated_at INTEGER NOT NULL, deleted INTEGER DEFAULT 0
);

-- Labels (UI name). A labeled time range on top of activity.
CREATE TABLE time_entries (
  id TEXT PRIMARY KEY, project_id TEXT REFERENCES projects(id),
  description TEXT, start_ms INTEGER NOT NULL,
  end_ms INTEGER,         -- NULL = open label: follows the ongoing session until it ends
                          -- (resolved and stored by get_labels via summary::open_label_end)
  source TEXT,            -- 'session' | 'range' | 'manual'
  device_id TEXT, updated_at INTEGER NOT NULL, deleted INTEGER DEFAULT 0
);

CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT, updated_at INTEGER NOT NULL);
```

**Retention:** `activity_events` is independent of `time_entries`: no foreign key, no cascade. Never deleted automatically. A few hundred rows per day per computer, a few tens of MB per year: no need to prune.

**Why `context` is computed and stored right away:** domain and workspace are extracted once, at tracking time, so summaries and dashboard are plain `GROUP BY app, context`, fast over months of data. Raw title and URL stay stored so context can be recomputed if extraction rules improve.

---

## 9. Platform implementation

### macOS
- **Permissions**:
  - "Screen Recording": without it window titles (hence VS Code workspaces) are empty;
  - "Automation" per browser, to read URLs (`NSAppleEventsUsageDescription` in `src-tauri/Info.plist`).
  - The UI shows a warning with a "Grant permission" button when Screen Recording is missing.
- **Lock**: every poll checks `CGSessionCopyCurrentDictionary` → `CGSSessionScreenIsLocked`.
- **Sleep** (same on Windows): two polls more than 15 s apart.
- **Memory**: window reading is wrapped in an Objective-C autorelease pool, otherwise polling all day leaks memory.
- **Firefox**: no AppleScript URL on Mac, so no context (title is still stored).
- **Signing**: without an Apple Developer account (99 €/year), open with right click → Open. ⚠️ Unsigned builds may **lose permissions on every update** → use a self-signed certificate (see §12).
- **Portable**: the `.app` is self-contained; ship as `.zip` or `.dmg`.
- **Menu bar icon**: monochrome template (`src-tauri/icons/tray-template.png`), tinted by macOS.

### Windows
- Titles and URLs (UI Automation) readable without special permissions.
- **Lock**: `OpenInputDesktop` / `SwitchDesktop` fail while the lock screen is shown.
- **WebView2**: preinstalled on Windows 10 and 11.
- **Portable**: standalone `Kairos.exe` + `portable.txt` in a zip (built by CI). **SmartScreen** without signing: "More info" → "Run anyway".
- Tray icon: the colored app icon (owl).

### Where data lives
- If `portable.txt` sits next to the executable → `./data/` next to it.
- Otherwise the OS app-data folder: `~/Library/Application Support/dev.peppos.kairos` (Mac), `%APPDATA%\dev.peppos.kairos` (Windows). Development builds use the same path with a `-dev` suffix.
- DB file: `kairos.db`. The Google token always stays in the OS keyring.

### Build
GitHub Actions with `tauri-apps/tauri-action`, matrix `macos-latest` + `windows-latest`. Each `v*` tag produces `.dmg`/`.app` and the Windows installer + portable zip.

### Branding
- **Project colors**: the validated 8-color categorical palette in `db.rs` `PROJECT_COLORS` (light steps stored in the DB); `src/lib/colors.ts` shows each with its own dark step in dark mode. Validated with the dataviz skill's `validate_palette.js` on the Kairos surfaces (`#ffffff` light, `#1f1c19` dark): all checks pass; light-mode contrast is below 3:1 for some hues, so a name is always shown next to a color. Migration 2 moved old project colors to the nearest palette hue.
- Name **Kairos**. Mascot/icon: a sober **pixel-art orange owl** on a 24×24 grid, the same drawing in the app icon, `public/owl.png`, the website and the banner, in flat colors (it quietly watches what you do). Not cartoonish: no gradients, blush or effects.
- **Style**: professional and precise like Linear/Raycast, but **light, airy and not too serious**. **Follows the system appearance** (light/dark via `prefers-color-scheme`). Light theme: warm neutrals (`#FAFAF9` background, white panels, `#1C1917` text), one **orange** accent (`#F97316`, `--accent`: marks, dots, bars) with a darker `--action` (`#C2410C`) for text, outlines and buttons, so all text reaches 4.5:1 in both themes; amber (`#F59E0B`) for paused states. Rounded corners (12px), thin borders, very soft shadows. Tokens in `src/styles.css`.
- Icon sources in `assets/` (`icon.svg`, `tray.svg`). Regenerate with `npx tauri icon assets/icon.svg` (then delete `src-tauri/icons/android` and `ios`); the tray icon is the 64×64 output of `npx tauri icon assets/tray.svg -o <temp folder>`, copied to `src-tauri/icons/tray-template.png` (black owl with transparent eyes, macOS template, with a deliberate transparent margin so it is not oversized in the menu bar). Pixel shapes are drawn as one `<path>` per color to avoid anti-aliasing seams.

---

## 10. Folder structure

```
tg_tracker/                  # repo folder (name chosen by the user)
├── CLAUDE.md
├── assets/                  # icon sources (SVG)
├── docs/                    # website on GitHub Pages (index.html landing, guide.html install & usage, assets/)
├── README.md                # GitHub README (install & usage live on the website)
├── src/                     # React UI: App.tsx (shell), views/ (Timeline, RawEvents), components/ (SummaryPanel, LabelEditor, RangeFields…), lib/ (api, format), App.test.tsx
├── src-tauri/
│   ├── Info.plist           # macOS permission texts
│   ├── icons/               # generated app icons + tray-template.png
│   └── src/
│       ├── lib.rs           # setup, tray, commands exposed to the UI
│       ├── tracker/         # mod.rs (loop + tested state machine), mac.rs, windows.rs
│       ├── context.rs       # app name normalization, domain, VS Code workspace
│       ├── db.rs            # schema, migrations, raw queries (events, projects, labels)
│       ├── labels.rs        # label rules: one per moment, project required, open labels (tested)
│       ├── summary.rs       # sessions + hierarchical summary (§4), tested
│       ├── dashboard.rs     # per-day / per-project numbers for a period (§6), tested
│       ├── recap.rs         # weekly recap file for /life-recap (§5), tested
│       └── sync/            # drive.rs (API + OAuth), merge.rs                       [step 6]
└── .github/workflows/build.yml
```

---

## 11. Roadmap

1. **Reliable tracker**: foreground window, URL, context (domain and workspace), idle, lock and sleep saved to SQLite. *Tracking first: everything else depends on the quality of this data.* ← **in validation**
2. **Timeline and session summary**: Calendar view with the hierarchical summary of §4. ← **done** (click a session, or drag on the timeline in 15-minute steps to summarize any range; the panel shows the whole day when nothing is selected; a session shows the activity first and its label below; Enter opens it, Esc closes it, and its start/end can be typed instead of dragged; below 850 px the panel covers the timeline; each day is a separate `Timeline` instance (`key`), so data of another day can never show up; an "8–19" toggle, on by default and remembered, fits work hours to the window, with a note when there is activity outside them)
3. **Labels and projects**: label sessions/ranges (one label per moment, project required), open labels following an ongoing session, Projects tab (the only place to create/edit projects), manual activities. Raw events tab kept to inspect what is saved. ← **done**
4. **Dashboard** with period selector. ← **done**
5. ~~Import/export~~: dropped (see §7).
6. **Google Drive sync**. ← **implemented**, to be tested with the user's Google Cloud OAuth client
7. **Polish**: notification when back from idle. *(Done: Settings tab with start at login, tracking interval, idle limit and session gap.)*
   - **Timeline zoom** ← **done**: "−"/"+" buttons in the timeline header (1× to 6×, remembered). Zooming keeps the selected session/range (or the middle of the view) in place; from 2× the drag snaps to 5 minutes and dashed half-hour lines appear.

---

## 12. Development workflow (Mac + Windows)

**Principle:** develop on the **Mac**; CI on GitHub **always** builds and tests for Windows too; Windows-specific parts are tested on a real Windows machine.

### Setup
- **Public GitHub repo** `GppCalcagno/Kairos` (public so GitHub Pages works on the free plan): CI, website, releases. Website: https://gppcalcagno.github.io/Kairos/ served from `/docs` on `main`.
- **Mac**: Xcode Command Line Tools, Rust (`rustup`), Node LTS, npm.
- **Windows** (physical PC or VM): Rust (MSVC toolchain), Visual Studio Build Tools with "Desktop development with C++", Node LTS, npm, Git. Machine options:
  - a physical Windows PC, best;
  - a VM on the Mac (Parallels or UTM with Windows 11 ARM): fine for development, but browser URLs and screen lock must still be checked on a real PC before daily use.
- Claude Code on **both** machines, same repo and same CLAUDE.md. On Windows: `git pull`, test, fix Windows-specific issues there.
- Run in development: `npm run tauri dev`. Rust tests: `cd src-tauri && cargo test`. UI tests: `npm test`.
- UI tabs: Timeline · Dashboard · Projects · Settings. **Raw events** live in Settings → *Advanced settings* (collapsible), with the tracking interval and the data folder.

### CI (GitHub Actions) — free plan, minutes are scarce
- The user has the **free GitHub plan**: Actions minutes are limited, macOS minutes cost ~10x and Windows ~2x. **Never push on your own: push only when the user says so.** Until then work locally: commit as often as useful, run `cargo test` locally.
- Push to `main`: `npm test`, `cargo test` + `cargo clippy` on **macOS and Windows**. Docs/icon/website-only changes (`**.md`, `assets/**`, `docs/**`) don't trigger CI (add `[skip ci]` to a commit message to skip it on purpose); a newer push cancels an older running one. Manual run: `gh workflow run build`.
- **Manual run** (GitHub → Actions → build → "Run workflow", or `gh workflow run build`): job `windows-app` builds the **Windows app to download** from the run's *Artifacts* (`kairos-windows`: NSIS installer `Kairos_x.y.z_x64-setup.exe` + `kairos-portable-windows.zip`), kept 30 days. Tests don't run on manual runs.
- `v*` tag: `tauri-action` builds the macOS and Windows apps into a draft release; the Windows portable zip is uploaded as an artifact. Tags only for real releases.
- **No** local cross-compilation to Windows: experimental and fragile with Tauri. That's what CI is for.

### Code organization
- OS-specific code lives **only** in `tracker/mac.rs` and `tracker/windows.rs`, behind `#[cfg(...)]`, with the same function names (`active_window`, `browser_url`, `is_screen_locked`, `screen_recording_granted`, `request_screen_recording`).
- Everything else (context, sessions, summaries, sync) is OS-independent and tested with **real sample data** (titles and URLs collected from Mac and Windows).

### Data during development
- Development builds use a **separate data folder** (`…-dev`) and will use a **separate Drive folder** (`Kairos-dev/`), so tests never touch real data.

### macOS permissions during development
- With `npm run tauri dev` launched from the VS Code terminal, macOS attributes permissions to **VS Code** (verified): grant "Screen Recording" and "Automation" to VS Code. Restart the app after granting.
- **Daily use = the installed app**, built and installed with **`./scripts/mac-install.sh`** (run it again for every update). It signs `Kairos.app` with a local self-signed certificate **"Kairos Local Signing"** kept in a dedicated keychain `kairos-signing.keychain-db` (random password in `~/.config/kairos-signing/`, so no login-password prompts), then copies it to `/Applications` and opens it. A stable signature keeps the Screen Recording / Automation permissions across updates. Signed builds use the hardened runtime, so `src-tauri/Entitlements.plist` grants `com.apple.security.automation.apple-events` (needed to read browser URLs).
- The installed app (`dev.peppos.kairos`, Drive folder `Kairos`) and `npm run tauri dev` (`…-dev`, `Kairos-dev`) have separate data, keychain entries and Drive folders; running both tracks twice into separate databases. The user's data was copied from the dev DB to the installed one on 2026-12-14 (sync state reset).

### Validating each step
- Step 1 (tracker) needs a **manual checklist per OS**, completed on Mac **and** Windows before step 2 is considered done:
  - [x] regular app (Mac)
  - [x] Chrome with URL (Mac)
  - [x] Safari (Mac) / [ ] Edge (Windows)
  - [x] VS Code workspace (Mac) / [ ] remote over SSH
  - [ ] idle (5+ min without input)
  - [x] screen lock / lid closed (Mac)
  - [ ] sleep
  - [ ] Meet call
  - [ ] everything on Windows
- **Field test**: one week of real use **alongside Toggl** on both computers, then compare daily totals. Under 5% difference → tracking is reliable. **Started 2026-12-15**; the user also uses it to check the open items above (idle, sleep, Meet, SSH, Windows).

### Later (outside this project)
- Connect the **`/life-recap`** skill to the Drive `Kairos/` folder: for the week, read the newest `recap-*-<YYYY>-W<nn>.json` (format: §5 "Weekly recap").
