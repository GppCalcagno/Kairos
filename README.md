# [![Kairos — Your day, remembered. Automatic time tracking for macOS and Windows.](docs/assets/banner.svg)](https://gppcalcagno.github.io/Kairos/) <!-- omit from toc -->

![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB?style=flat&logo=tauri&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-core-000000?style=flat&logo=rust&logoColor=white)
![React](https://img.shields.io/badge/React-TypeScript-3178C6?style=flat&logo=react&logoColor=white)
![SQLite](https://img.shields.io/badge/SQLite-local-003B57?style=flat&logo=sqlite&logoColor=white)
![Platforms](https://img.shields.io/badge/macOS_|_Windows-desktop-555555?style=flat&logo=apple&logoColor=white)
![Claude Code](https://img.shields.io/badge/Built_with-Claude_Code-D97757?style=flat&logo=claude&logoColor=white)
![License](https://img.shields.io/badge/License-MIT-yellow?style=flat)

For years I tracked my time with [Toggl Track](https://toggl.com/track/). The part I used most was the desktop app's *timeline*: it quietly records which app or website is in front of you, so at the end of the day you can see what you actually did and turn it into time entries.

The problem: I still had to start and stop timers, and the timeline was a side feature. I wanted the opposite. **The computer should track everything on its own, all day; I only add a project and a short description when I feel like it**, and once a week I look at where the time went.

**Kairos** does exactly that: it runs in the menu bar, records the apps, websites and VS Code projects you use, groups them into sessions, and lets you label a session in two clicks.

*Kairos* (καιρός) is the Greek word for the right moment: time as you live it, not as the clock counts it.

> 🌐 **Website, download and guide: [gppcalcagno.github.io/Kairos](https://gppcalcagno.github.io/Kairos/)**

---

## Table of Contents <!-- omit from toc -->

- [📋 Description](#-description)
  - [Why This Application?](#why-this-application)
  - [What It Does](#what-it-does)
- [🏗️ Architecture Overview](#️-architecture-overview)
- [📂 Repo Structure](#-repo-structure)
- [🚀 Installation and Usage](#-installation-and-usage)
- [🛠️ Build from Source](#️-build-from-source)
- [🗺️ Roadmap](#️-roadmap)
- [📝 Notes and Known Limitations](#-notes-and-known-limitations)
- [🤝 Contributing](#-contributing)
- [📄 License](#-license)

---

## 📋 Description

**Kairos** is a desktop app for macOS and Windows that tracks your computer time automatically and shows it on a day timeline, so you can label it with a project and look at the totals for any period.

### Why This Application?

- **Automatic first**: no timers to start or stop. Tracking begins when you log in and pauses by itself when you're away, lock the screen or close the lid.
- **Readable, not noisy**: activity is grouped into sessions, and each session tells you what you did: *VS Code (website) · github.com · Slack*, never a wall of window titles.
- **Labels when you want them**: one project and an optional description per time slot. Unlabeled time is kept anyway, nothing is ever lost.
- **Private**: everything stays in a SQLite file on your computer. No account, no server, no telemetry.
- **Light**: about 8 MB, written in Rust, running all day in the menu bar without you noticing.

### What It Does

1. **Tracks**: every 2 seconds it reads the app in front of you, the website for browsers (Chrome, Safari, Edge, Brave, Arc) and the open project for VS Code / Cursor.
2. **Pauses**: after 5 minutes without input (90 during calls and videos), with the screen locked, or while the computer sleeps.
3. **Groups**: consecutive activity becomes a *session* on the timeline, with a summary of apps, sites and projects, small things folded into "other".
4. **Labels**: click a session, or drag over any range, and give it a project and a description. A label on a session that's still going on follows it until you stop.
5. **Shows**: a dashboard for today, the last 7 or 30 days, or any range: active, labeled and unlabeled time, time per day and per project, top apps and sites.

---

## 🏗️ Architecture Overview

<table align="center">
  <tr>
    <td align="center" width="150">🖥️<br><b>Your computer</b><br><sub>app, window title, URL</sub></td>
    <td align="center">➜</td>
    <td align="center" width="150">🦀<br><b>Rust tracker</b><br><sub>every 2 s, idle / lock / sleep aware</sub></td>
    <td align="center">➜</td>
    <td align="center" width="150">🗄️<br><b>SQLite</b><br><sub>local, never deleted</sub></td>
    <td align="center">➜</td>
    <td align="center" width="150">⚛️<br><b>React UI</b><br><sub>timeline, labels, dashboard</sub></td>
  </tr>
</table>

Kairos is a [Tauri 2](https://tauri.app/) app:

1. **Rust core** (`src-tauri/`): the tracker thread, the database, sessions, summaries, label rules and dashboard numbers. All background work lives here, so tracking keeps going while the window is closed.
2. **OS access**: [`active-win-pos-rs`](https://crates.io/crates/active-win-pos-rs) for the foreground window, AppleScript (macOS) or [UI Automation](https://crates.io/crates/uiautomation) (Windows) for the browser URL, [`user-idle`](https://crates.io/crates/user-idle) for idle time.
3. **SQLite** via [`rusqlite`](https://crates.io/crates/rusqlite): raw activity events, projects and labels. Activity is never modified or deleted by labels.
4. **React + TypeScript UI** (`src/`): a pure view calling the Rust commands.

---

## 📂 Repo Structure

```text
Kairos/
├── src/                      # React UI: timeline, dashboard, projects, settings
├── src-tauri/
│   ├── src/
│   │   ├── tracker/          # polling loop + macOS / Windows window, URL, lock access
│   │   ├── context.rs        # app names, website domains, VS Code workspaces
│   │   ├── summary.rs        # sessions and "what did I do" summaries
│   │   ├── labels.rs         # label rules (one label per moment, open labels)
│   │   ├── dashboard.rs      # numbers for a period
│   │   └── db.rs             # SQLite schema, migrations, queries
│   ├── icons/                # app and menu bar icons
│   └── tauri.conf.json
├── assets/                   # icon sources (SVG)
├── docs/                     # website (GitHub Pages)
├── .github/workflows/        # CI: tests on macOS + Windows, Windows builds, releases
└── CLAUDE.md                 # design notes and decisions
```

---

## 🚀 Installation and Usage

Download, permissions, first steps and troubleshooting are on the website:

👉 **[Download Kairos](https://gppcalcagno.github.io/Kairos/#download)** · **[Read the guide](https://gppcalcagno.github.io/Kairos/guide.html)**

---

## 🛠️ Build from Source

Requirements: [Rust](https://rustup.rs/), [Node.js](https://nodejs.org/) LTS, and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your OS.

```bash
git clone https://github.com/GppCalcagno/Kairos.git
cd Kairos
npm install
npm run tauri dev        # run in development (separate "-dev" data folder)
npm run tauri build      # build the app for your OS
cd src-tauri && cargo test
```

On macOS in development, grant *Screen Recording* and *Automation* to the terminal or editor you launch it from.

To build, sign and install your own copy on a Mac, run `./scripts/mac-install.sh`: it creates a local self-signed certificate (once), so macOS keeps the permissions across updates. For Google Drive sync, put your own OAuth client in a git-ignored `.env.google` (`KAIROS_GOOGLE_CLIENT_ID=…`, `KAIROS_GOOGLE_CLIENT_SECRET=…`).

---

## 🗺️ Roadmap

- [x] Automatic tracking: apps, websites, VS Code projects, idle / lock / sleep
- [x] Timeline with sessions and summaries
- [x] Labels (project + description) and manual activities
- [x] Dashboard for any period
- [x] Start at login, quietly in the menu bar
- [x] Sync between computers through your own Google Drive
- [ ] Notification when you're back from a long break

---

## 📝 Notes and Known Limitations

- **Early version.** Tested daily on macOS; the Windows build compiles and passes the tests but is still being tried on real machines.
- **Unsigned builds.** macOS asks you to confirm the first launch (right click → Open); Windows shows SmartScreen ("More info" → "Run anyway").
- **macOS permissions.** Without *Screen Recording* macOS hides window titles, so VS Code projects can't be recognized; *Automation* is needed per browser to read the URL.
- **Firefox on macOS** doesn't expose its URL: you'll see the app, not the website.

---

## 🤝 Contributing

Kairos is a personal project, built with [Claude Code](https://claude.com/claude-code). Issues and ideas are welcome: open an [issue](https://github.com/GppCalcagno/Kairos/issues).

---

## 📄 License

[MIT](LICENSE) © Giuseppe Calcagno
