// App shell: header with live tracker status, day navigation, tabs.
import { useEffect, useState } from "react";
import { api, type StatusReply, type TrackerState } from "./lib/api";
import { fmtClock, fmtDay, fmtDuration, isToday, nextDay, prevDay, startOfDay } from "./lib/format";
import { Timeline } from "./views/Timeline";
import { RawEvents } from "./views/RawEvents";
import { Projects } from "./views/Projects";
import { Dashboard } from "./views/Dashboard";
import { Settings } from "./views/Settings";
import "./styles.css";

const STATE_LABEL: Record<TrackerState, string> = {
  starting: "Starting…",
  active: "Tracking",
  idle: "Paused: away",
  locked: "Paused: screen locked",
  no_window: "No active window",
};

type Tab = "timeline" | "dashboard" | "projects" | "settings" | "raw";

export default function App() {
  const [status, setStatus] = useState<StatusReply | null>(null);
  const [day, setDay] = useState(() => startOfDay(new Date()));
  const [tab, setTab] = useState<Tab>("timeline");

  useEffect(() => {
    const load = () => api.status().then(setStatus).catch(() => {});
    load();
    const t = setInterval(load, 3000);
    return () => clearInterval(t);
  }, []);

  const t = status?.tracker;
  const detail =
    t?.state === "active"
      ? [t.app, t.context].filter(Boolean).join(" · ") + (t.since_ms ? ` · since ${fmtClock(t.since_ms)}` : "")
      : t?.state === "idle"
        ? `no input for ${fmtDuration(t.idle_s * 1000)}`
        : "";

  return (
    <div className="app">
      <header className="topbar">
        <div className="brand">
          <img src="/owl.png" alt="" />
          <span>Kairos</span>
          {status?.dev_build && <span className="badge">DEV</span>}
        </div>
        <nav className="tabs">
          <button className={tab === "timeline" ? "on" : ""} onClick={() => setTab("timeline")}>
            Timeline
          </button>
          <button className={tab === "dashboard" ? "on" : ""} onClick={() => setTab("dashboard")}>
            Dashboard
          </button>
          <button className={tab === "projects" ? "on" : ""} onClick={() => setTab("projects")}>
            Projects
          </button>
          <button className={tab === "settings" ? "on" : ""} onClick={() => setTab("settings")}>
            Settings
          </button>
          <button className={tab === "raw" ? "on" : ""} onClick={() => setTab("raw")}>
            Raw events
          </button>
        </nav>
        <div className="status" title={t?.title ?? ""}>
          <span className={`dot ${t?.state ?? "starting"}`} />
          <span className="status-label">{t ? STATE_LABEL[t.state] : "…"}</span>
          {detail && <span className="status-detail">{detail}</span>}
        </div>
      </header>

      {status && !status.screen_recording && (
        <div className="warning">
          <p>
            <strong>Screen Recording permission is missing.</strong> Without it macOS hides window titles, so VS Code
            projects can't be recognized.
          </p>
          <button onClick={() => api.requestScreenRecording()}>Grant permission</button>
          <p className="hint">
            If no prompt appears: System Settings → Privacy &amp; Security → Screen &amp; System Audio Recording →
            enable Kairos (in development: VS Code or your terminal), then restart the app.
          </p>
        </div>
      )}

      {(tab === "timeline" || tab === "raw") && (
        <div className="toolbar">
        <button onClick={() => setDay(prevDay(day))} aria-label="Previous day">
          ‹
        </button>
        <button onClick={() => setDay(nextDay(day))} disabled={isToday(day)} aria-label="Next day">
          ›
        </button>
        <h1>{isToday(day) ? `Today, ${fmtDay(day)}` : fmtDay(day)}</h1>
        {!isToday(day) && <button onClick={() => setDay(startOfDay(new Date()))}>Today</button>}
      </div>
      )}

      <main className={`content ${tab === "timeline" || tab === "raw" ? "" : "padded"}`}>
        {tab === "timeline" && <Timeline day={day} />}
        {tab === "dashboard" && (
          <Dashboard
            onOpenDay={(ms) => {
              setDay(startOfDay(new Date(ms)));
              setTab("timeline");
            }}
          />
        )}
        {tab === "projects" && <Projects />}
        {tab === "settings" && <Settings dataDir={status?.data_dir} />}
        {tab === "raw" && <RawEvents day={day} />}
      </main>
    </div>
  );
}
