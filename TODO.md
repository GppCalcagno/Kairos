# Kairos — improvement backlog

Ticked items are implemented on `main` (2026-12-24) but not released yet; the others are proposals. Start with data integrity. Keep raw activity independent of labels, never assign projects automatically, and use synthetic data and the development Drive folder for tests.

## P0 — Make recorded time trustworthy

- [x] **Never show the wrong day.** In [Timeline](src/views/Timeline.tsx), keep the requested day and the last successful result together. Clear the previous day's selection and data immediately on navigation. Ignore superseded requests, including rapid A → B → A navigation. On failure show `Could not load this day` and `Retry`. Only a refresh of the same day may retain results, marked as stale.
  - **Verify:** fail the previous-day request, then retry. Neither the panel, blocks, outside-hours indicator nor label editor should show the original day. Test out-of-order responses as well.
- [x] **Keep failed writes recoverable.** In the [tracker](src-tauri/src/tracker/mod.rs), retain the event ID and intended end until SQLite confirms the write. Retry the same end, not the retry time. Preserve idle backdating. Report failed final flushes rather than discarding the result.
  - **Verify:** simulate a failed close during an app switch and during idle, then restore writes. Assert one row per event, correct boundaries and no invented time. Document what remains at risk if the process exits while storage is unavailable.
  - **At risk:** what is still unsaved when the process ends while the database can't be written. It is only in memory.
- [x] **Distinguish tracking from successful recording.** Pass the last successful poll, last confirmed save and any persistent write error through [the status API](src/lib/api.ts) to [the header](src/App.tsx) and tray. Show `Recording interrupted` with a recovery action. Keep idle, lock and sync failures distinct. Never log titles or URLs.
  - **Verify:** a sustained write failure cannot leave a healthy badge visible. Recovery clears the warning only after a confirmed save. Normal inactivity produces no warning.
  - **Left out:** the time of the last successful poll. Reading the window can't hang (30 s limit), and a failing poll now shows the same warning.

## P1 — Privacy and user control

- [ ] **Offer reduced-detail sync.** Before connecting, explain what leaves the device. In [activity export](src-tauri/src/sync/merge.rs), omit title and URL from the outgoing copy in reduced mode; keep timestamps, app, domain and workspace for summaries. Disclose that workspace names, project names and descriptions can still be sensitive. Preserve the source database.
  - **Decision before shipping:** choose the default for existing connections and whether to offer a separate rewrite of previously uploaded days. Changing future exports does not erase earlier copies, Drive revisions or imported details on other devices. Imports currently update only event ends.
  - **Verify:** inspect a decompressed synthetic upload, compare summaries on two devices and confirm the original local fields remain intact. Update the [privacy notice](docs/privacy.html) and [guide](docs/guide.html).
- [x] **Confirm disconnection.** Return keychain and settings failures through [Google integration](src-tauri/src/sync/google.rs), [sync state](src-tauri/src/sync/mod.rs) and [the command](src-tauri/src/lib.rs). Stop scheduling uploads, coordinate with in-flight sync and reflect partial failures in Settings. Distinguish local disconnect from revoking Google access.
  - **Verify:** test successful removal, already absent credentials, unavailable keychain and restart. Never claim successful removal after a failed operation.
- [x] **Add an explicit pause.** Offer `15 minutes`, `1 hour`, `Until tomorrow` and `Resume` from the tray. Close the current event, show the resume time, and respect the deadline after sleep or restart. No retrospective deletion or automatic manual entry.
  - **Verify:** no event spans a paused interval; resume starts a new event. Check local midnight across daylight-saving changes.
- [ ] **Review desktop defaults before release.** Define a local-content policy in [Tauri settings](src-tauri/tauri.conf.json) and keep only the required [window permissions](src-tauri/capabilities/default.json). Review dependency updates and signing separately for each platform.
  - **Done:** the unused opener permission is gone. **Left:** the content policy, to be set when a Windows build can be tested right away.
  - **Verify:** packaged macOS and Windows builds load styles and icons, open the sign-in browser, complete sync and reopen from the tray.

## P1 — Make the Timeline easier to read and operate

![Proposed Timeline with a selected, unlabeled hour](assets/timeline-concept.png)

**Reading the example:** 4 hours active = 2 h 15 min labeled + 1 h 45 min unlabeled. The selected hour is still unlabeled; the project in the editor is a draft, not an automatic assignment. The live session is separate. Example data only.

- [x] **Show daily coverage once.** In [Timeline](src/views/Timeline.tsx), add a compact day strip using the same active-time union and label intersection as [Dashboard](src-tauri/src/dashboard.rs). Keep the strip fixed to the day while the inspector follows the selection. Show an empty state instead of a percentage for zero activity.
- [x] **Make selection unmistakable.** Put the activity headline first, project name and color second. Use an outline for selection, a time marker for live activity and a dashed edge plus text for manual activities. In [the inspector](src/components/SummaryPanel.tsx), show range, active duration and app breakdown above [the editor](src/components/LabelEditor.tsx). Keep the save action reachable while scrolling.
- [x] **Adapt to small windows.** In [styles](src/styles.css), start with a side panel above 850 px and a dismissible overlay below it. Let the toolbar wrap before it clips. Restore focus on dismissal and remember zoom and working-hours mode.
  - **Verify:** at 640 × 400, 850 × 600 and 1000 × 700, all toolbar actions and save controls remain reachable without horizontal scrolling. Include long names and activity outside working hours.
- [x] **Improve contrast and keyboard access.** Keep the bright orange brand; use a separate action color such as `#C2410C` with white text in light mode. Provide focus indicators, keyboard-selectable sessions, Enter to open, Escape to dismiss and editable start/end fields as an alternative to dragging.
  - **Verify:** normal text reaches 4.5:1 in both themes. Complete a label using only the keyboard. Shortcuts must not intercept typing.
- [x] **Separate coverage from project totals.** In [Dashboard](src/views/Dashboard.tsx), show `Active`, `Labeled active` and `Unlabeled`. Compute labeled active as active minus unlabeled. Show manual duration separately and retain existing project totals and recap semantics. Do not infer manual time by subtraction: manual ranges can overlap tracked activity.
  - **Verify:** 6 h active, 4 h covered and 1 h manual outside activity display as 6 h / 4 h / 2 h, 67% coverage and 5 h of project time. Also test overlapping devices and a manual-only day.

## P2 — Optimize measured bottlenecks

- [x] **Read each day once.** In [Rust commands](src-tauri/src/lib.rs), fetch events, labels and session settings for one consistent day result. Release the database lock before computing sessions and the summary from the same events. Reuse a selected session's summary; query separately for custom ranges. Refresh projects after local edits and remote merges.
  - **Verify:** count event reads per normal refresh before and after. Compare the returned sessions, coverage and summary with existing results, including overnight activity.
- [x] **Benchmark longer histories.** Generate synthetic one-, three- and five-year datasets. Measure median and 95th-percentile day changes and 30-day/year dashboards on both platforms. If needed, omit unused raw fields from [summary queries](src-tauri/src/db.rs) and process sorted intervals once instead of scanning every label for every day.
  - **Targets, not current measurements:** p95 under 150 ms per day change, 300 ms per 30-day dashboard and 1 s per year. Preserve exact totals and check tracker responsiveness during reads.
  - **Measured 2026-12-24** on the Mac, unoptimized build, 5 years at 400 events a day, p95: day 127 ms, 30 days 167 ms, year 938 ms. Within the targets, so nothing was optimized. Repeat with `cargo test history_speed -- --ignored --nocapture`; Windows still to be measured.
- [ ] **Measure Drive listing overhead.** Record file count, request count and elapsed time without recording contents. Consider incremental change listing only if full listings dominate. Keep a full reconciliation path for account changes and expired cursors.

## Release checks

- [x] Add focused frontend tests for navigation failures, stale replies, coverage and keyboard operation. Run them with `npm test`.
- [ ] Run `npm run build`, then `cargo test` and `cargo clippy` from `src-tauri`. Recheck sleep, idle, lock, browser context and tracking recovery on real Windows and macOS machines.
- [ ] Exercise offline edits, reconnect, simultaneous labels on two devices and account changes with test accounts. Flag conflicting labels for user review rather than silently choosing a project.
- [ ] Update the user guide only as features ship. For the next release: pause from the tray, daily totals, typing the range, keyboard use, "Labeled active" in the dashboard, disconnect. Keep the mockup labeled as a proposal until it matches the released app.
