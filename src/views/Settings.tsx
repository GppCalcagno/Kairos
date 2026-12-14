// App settings: start at login, sync, and advanced options (tracking interval,
// data folder, raw events).
import { useEffect, useState } from "react";
import { api, type AutostartReply, type SyncStatus, type TrackerStatus } from "../lib/api";
import { everyWhileVisible, fmtClock, fmtDate, fmtDay, isToday, nextDay, prevDay, startOfDay } from "../lib/format";
import { RawEvents } from "./RawEvents";

const INTERVALS: { s: number; label: string; note: string }[] = [
  { s: 2, label: "2 s", note: "Most precise. App switches are noticed within 2 seconds. Default." },
  { s: 5, label: "5 s", note: "Balanced. A switch can be noticed up to 5 seconds late; visits shorter than that may be merged into the previous app." },
  { s: 10, label: "10 s", note: "Lightest on battery. Switches can be up to 10 seconds late and very short visits are missed." },
];

function when(ms: number): string {
  return isToday(new Date(ms)) ? `today ${fmtClock(ms)}` : `${fmtDate(ms)} ${fmtClock(ms)}`;
}

export function Settings({ dataDir, tracker }: { dataDir: string | undefined; tracker: TrackerStatus | undefined }) {
  const [autostart, setAutostart] = useState<AutostartReply | null>(null);
  const [error, setError] = useState<string | null>(null);

  const [sync, setSync] = useState<SyncStatus | null>(null);
  const [interval, setIntervalChoice] = useState<number | null>(null);
  const [rawDay, setRawDay] = useState(() => startOfDay(new Date()));

  useEffect(() => {
    api.getAutostart().then(setAutostart);
    api.getTrackingInterval().then(setIntervalChoice);
    const load = () => api.syncStatus().then(setSync);
    load();
    return everyWhileVisible(load, 1500);
  }, []);

  const chooseInterval = async (s: number) => {
    await api.setTrackingInterval(s);
    setIntervalChoice(s);
  };
  const chosen = INTERVALS.find((i) => i.s === interval);

  const toggle = async () => {
    if (!autostart) return;
    try {
      setError(null);
      await api.setAutostart(!autostart.enabled);
    } catch (e) {
      setError(String(e));
    }
    setAutostart(await api.getAutostart());
  };

  return (
    <div className="projects-view">
      <section className="projects-card settings">
        <h2>General</h2>
        <div className="setting-row">
          <div>
            <div className="setting-title">Start Kairos when you log in</div>
            <div className="hint">
              Kairos starts quietly in the menu bar (tray on Windows) and tracks from the moment you turn on the
              computer.
              {autostart && !autostart.available && " Available in the installed app, not in development mode."}
            </div>
          </div>
          <button
            className={`switch ${autostart?.enabled ? "on" : ""}`}
            role="switch"
            aria-checked={!!autostart?.enabled}
            disabled={!autostart?.available}
            onClick={toggle}
          >
            <span />
          </button>
        </div>
        {error && <p className="error">{error}</p>}

        <h2>Sync</h2>
        {sync && !sync.configured && (
          <p className="hint">Sync with Google Drive isn't set up in this build.</p>
        )}
        {sync && sync.configured && !sync.connected && (
          <div className="setting-row">
            <div>
              <div className="setting-title">Google Drive</div>
              <div className="hint">
                Keep your computers in sync through your own Google Drive. Kairos only sees the files it creates, in a
                "{sync.folder}" folder.
                {sync.signing_in && " Finish signing in in your browser…"}
              </div>
            </div>
            <button className="primary" disabled={sync.signing_in} onClick={() => api.syncConnect()}>
              {sync.signing_in ? "Waiting…" : "Connect"}
            </button>
          </div>
        )}
        {sync && sync.connected && (
          <>
            <div className="setting-row">
              <div>
                <div className="setting-title">Connected{sync.email ? ` as ${sync.email}` : ""}</div>
                <div className="hint">
                  {sync.syncing
                    ? "Syncing…"
                    : sync.last_sync_ms
                      ? `Last sync ${when(sync.last_sync_ms)} · every 5 minutes · folder "${sync.folder}"`
                      : "Not synced yet"}
                </div>
              </div>
              <div className="form-actions">
                <button disabled={sync.syncing} onClick={() => api.syncNow()}>
                  Sync now
                </button>
                <button onClick={() => api.syncDisconnect()}>Disconnect</button>
              </div>
            </div>
            {sync.devices.length > 0 && (
              <div className="devices">
                {sync.devices.map((d) => (
                  <div key={d.device_id} className="device">
                    <span>💻 {d.name}</span>
                    <span className="hint">
                      {d.device_id === sync.this_device ? "this computer" : `last sync ${when(d.last_seen_ms)}`}
                    </span>
                  </div>
                ))}
              </div>
            )}
          </>
        )}
        {sync?.last_error && <p className="error">{sync.last_error}</p>}

        <details className="advanced">
          <summary>Advanced settings</summary>

          <div className="setting-block">
            <div className="setting-title">Tracking interval</div>
            <div className="hint">
              How often Kairos checks which app and website are in front. Shorter is more precise, longer uses less
              battery.
            </div>
            <div className="tabs interval-tabs">
              {INTERVALS.map((i) => (
                <button key={i.s} className={interval === i.s ? "on" : ""} onClick={() => chooseInterval(i.s)}>
                  {i.label}
                </button>
              ))}
            </div>
            {chosen && <p className="hint">{chosen.note}</p>}
            <p className="hint">
              Kairos also adapts by itself: on battery it checks at most every 4 seconds; when you've been away for a
              minute or the screen is locked, every 10 seconds. Activity is saved to disk every 30 seconds and at every
              app switch.
              {tracker && tracker.interval_s > 0 && (
                <>
                  {" "}
                  <strong>
                    Right now: every {tracker.interval_s} s{tracker.on_battery ? " (on battery)" : ""}.
                  </strong>
                </>
              )}
            </p>
          </div>

          <div className="setting-block">
            <div className="setting-title">Data folder</div>
            <div className="hint mono">{dataDir ?? "…"}</div>
          </div>

          <div className="setting-block">
            <div className="setting-title">Raw events</div>
            <div className="hint">Exactly what the tracker saved, to check that it records the right things.</div>
            <div className="raw-nav">
              <button onClick={() => setRawDay(prevDay(rawDay))} aria-label="Previous day">
                ‹
              </button>
              <button onClick={() => setRawDay(nextDay(rawDay))} disabled={isToday(rawDay)} aria-label="Next day">
                ›
              </button>
              <span>{isToday(rawDay) ? `Today, ${fmtDay(rawDay)}` : fmtDay(rawDay)}</span>
            </div>
            <RawEvents day={rawDay} />
          </div>
        </details>
      </section>
    </div>
  );
}
