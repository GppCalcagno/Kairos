// Step 1 screen: verify that the tracker records the right things.
// Live status, missing-permission warning, totals and raw events of a day.
import { Fragment, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import "./styles.css";

type TrackerStatus = {
  state: "starting" | "active" | "idle" | "locked" | "no_window";
  app: string | null;
  context: string | null;
  title: string | null;
  since_ms: number | null;
  idle_s: number;
};
type StatusReply = {
  tracker: TrackerStatus;
  data_dir: string;
  screen_recording: boolean;
  dev_build: boolean;
};
type EventRow = {
  id: string;
  start_ms: number;
  end_ms: number;
  app: string;
  title: string | null;
  url: string | null;
  context_kind: "site" | "workspace" | null;
  context: string | null;
};

const STATE_LABEL: Record<TrackerStatus["state"], string> = {
  starting: "Starting…",
  active: "Tracking",
  idle: "Paused: away",
  locked: "Paused: screen locked",
  no_window: "No active window",
};

const DAY_MS = 24 * 60 * 60 * 1000;

function startOfDay(d: Date) {
  const x = new Date(d);
  x.setHours(0, 0, 0, 0);
  return x;
}
function fmtDuration(ms: number) {
  const s = Math.round(ms / 1000);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  return h > 0 ? `${h}h ${String(m).padStart(2, "0")}m` : m > 0 ? `${m}m ${String(sec).padStart(2, "0")}s` : `${sec}s`;
}
function fmtTime(ms: number) {
  return new Date(ms).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

export default function App() {
  const [status, setStatus] = useState<StatusReply | null>(null);
  const [day, setDay] = useState(() => startOfDay(new Date()));
  const [events, setEvents] = useState<EventRow[]>([]);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const load = async () => {
      try {
        setStatus(await invoke<StatusReply>("get_status"));
        const from = day.getTime();
        setEvents(await invoke<EventRow[]>("get_events", { fromMs: from, toMs: from + DAY_MS }));
        setError(null);
      } catch (e) {
        setError(String(e));
      }
    };
    load();
    const t = setInterval(load, 3000);
    return () => clearInterval(t);
  }, [day]);

  // Totals per app and per app·context, clipped to the selected day.
  const totals = useMemo(() => {
    const from = day.getTime();
    const to = from + DAY_MS;
    const byApp = new Map<string, { ms: number; contexts: Map<string, number> }>();
    let total = 0;
    for (const e of events) {
      const ms = Math.max(0, Math.min(e.end_ms, to) - Math.max(e.start_ms, from));
      total += ms;
      const a = byApp.get(e.app) ?? { ms: 0, contexts: new Map() };
      a.ms += ms;
      const key = e.context ?? "—";
      a.contexts.set(key, (a.contexts.get(key) ?? 0) + ms);
      byApp.set(e.app, a);
    }
    const apps = [...byApp.entries()]
      .map(([app, v]) => ({ app, ms: v.ms, contexts: [...v.contexts.entries()].sort((x, y) => y[1] - x[1]) }))
      .sort((x, y) => y.ms - x.ms);
    return { total, apps };
  }, [events, day]);

  const t = status?.tracker;
  const isToday = day.getTime() === startOfDay(new Date()).getTime();

  return (
    <main>
      <header className="status">
        <span className={`dot ${t?.state ?? "starting"}`} />
        <div className="status-text">
          <strong>{t ? STATE_LABEL[t.state] : "…"}</strong>
          {t?.state === "active" && (
            <span>
              {t.app}
              {t.context ? ` · ${t.context}` : ""}
              {t.since_ms ? ` · since ${fmtTime(t.since_ms)}` : ""}
            </span>
          )}
          {t?.state === "idle" && <span>no input for {fmtDuration(t.idle_s * 1000)}</span>}
        </div>
        {status?.dev_build && <span className="badge">DEV</span>}
      </header>

      {status && !status.screen_recording && (
        <div className="warning">
          <p>
            <strong>Screen Recording permission is missing.</strong> Without it macOS hides window titles, so
            VS Code projects can't be recognized.
          </p>
          <button onClick={() => invoke("request_screen_recording")}>Grant permission</button>
          <p className="hint">
            If no prompt appears: System Settings → Privacy &amp; Security → Screen &amp; System Audio Recording →
            enable Kairos (in development: VS Code or your terminal), then restart the app.
          </p>
        </div>
      )}
      {error && <div className="warning">Error: {error}</div>}

      <nav className="day">
        <button onClick={() => setDay(new Date(day.getTime() - DAY_MS))}>‹</button>
        <span>{day.toLocaleDateString("en-GB", { weekday: "long", day: "numeric", month: "long" })}</span>
        <button disabled={isToday} onClick={() => setDay(new Date(day.getTime() + DAY_MS))}>›</button>
        <span className="total">Active time: {fmtDuration(totals.total)}</span>
      </nav>

      <section>
        <h2>Day summary</h2>
        <table>
          <tbody>
            {totals.apps.map((a) => (
              <Fragment key={a.app}>
                <tr className="app-row">
                  <td>{a.app}</td>
                  <td className="num">{fmtDuration(a.ms)}</td>
                </tr>
                {a.contexts
                  .filter(([c]) => c !== "—")
                  .map(([c, ms]) => (
                    <tr key={a.app + c} className="ctx-row">
                      <td>└ {c}</td>
                      <td className="num">{fmtDuration(ms)}</td>
                    </tr>
                  ))}
              </Fragment>
            ))}
          </tbody>
        </table>
      </section>

      <section>
        <h2>Recorded events ({events.length})</h2>
        <table className="events">
          <thead>
            <tr>
              <th>Start</th>
              <th>End</th>
              <th>Duration</th>
              <th>App</th>
              <th>Context</th>
              <th>Title / URL</th>
            </tr>
          </thead>
          <tbody>
            {[...events].reverse().map((e) => (
              <tr key={e.id}>
                <td>{fmtTime(e.start_ms)}</td>
                <td>{fmtTime(e.end_ms)}</td>
                <td className="num">{fmtDuration(e.end_ms - e.start_ms)}</td>
                <td>{e.app}</td>
                <td>{e.context ?? ""}</td>
                <td className="raw">
                  {e.title}
                  {e.url && <div className="url">{e.url}</div>}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>

      <footer>Data folder: {status?.data_dir}</footer>
    </main>
  );
}
