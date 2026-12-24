// App settings: start at login, sync, and advanced options (tracking interval,
// data folder, raw events).
import { useEffect, useState } from "react";
import { api, type AutostartReply, type SyncStatus, type TrackerStatus, type TrackingOptions } from "../lib/api";
import { everyWhileVisible, fmtClock, fmtDate, fmtDay, isToday, nextDay, prevDay, startOfDay } from "../lib/format";
import { RawEvents } from "./RawEvents";

const INTERVALS: { s: number; label: string; note: string }[] = [
  { s: 2, label: "2 s", note: "Most precise. App switches are noticed within 2 seconds. Default." },
  { s: 5, label: "5 s", note: "Balanced. A switch can be noticed up to 5 seconds late; visits shorter than that may be merged into the previous app." },
  { s: 10, label: "10 s", note: "Lightest on battery. Switches can be up to 10 seconds late and very short visits are missed." },
];

const IDLE_CHOICES_MIN = [2, 5, 10, 15];
const GAP_CHOICES_MIN = [2, 5, 10, 15];

function when(ms: number): string {
  return isToday(new Date(ms)) ? `today ${fmtClock(ms)}` : `${fmtDate(ms)} ${fmtClock(ms)}`;
}

export function Settings({ dataDir, tracker }: { dataDir: string | undefined; tracker: TrackerStatus | undefined }) {
  const [autostart, setAutostart] = useState<AutostartReply | null>(null);
  const [error, setError] = useState<string | null>(null);

  const [sync, setSync] = useState<SyncStatus | null>(null);
  const [disconnectError, setDisconnectError] = useState<string | null>(null);
  const disconnect = async () => {
    setDisconnectError(null);
    await api.syncDisconnect().catch((e) => setDisconnectError(String(e)));
    setSync(await api.syncStatus());
  };
  const [options, setOptions] = useState<TrackingOptions | null>(null);
  const [optionsError, setOptionsError] = useState<string | null>(null);
  // Raw events are only loaded while "Advanced settings" is open.
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const interval = options?.interval_s;
  const [rawDay, setRawDay] = useState(() => startOfDay(new Date()));

  useEffect(() => {
    api.getAutostart().then(setAutostart);
    api.trackingOptions().then(setOptions);
    const load = () => api.syncStatus().then(setSync);
    load();
    return everyWhileVisible(load, 1500);
  }, []);

  // Each choice is saved, then read back so the buttons show what is really in use.
  const choose = async (save: Promise<void>) => {
    setOptionsError(null);
    try {
      await save;
    } catch (e) {
      setOptionsError(String(e));
    }
    setOptions(await api.trackingOptions());
  };
  const chooseInterval = (s: number) => choose(api.setTrackingInterval(s));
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
                      ? `Last sync ${when(sync.last_sync_ms)} · every 15 minutes (30 on battery) · folder "${sync.folder}"`
                      : "Not synced yet"}
                </div>
              </div>
              <div className="form-actions">
                <button disabled={sync.syncing} onClick={() => api.syncNow()}>
                  Sync now
                </button>
                <button onClick={disconnect}>Disconnect</button>
              </div>
            </div>
            <p className="hint">
              Disconnect stops syncing and forgets the sign-in on this computer. Files already on Drive stay there; to
              also revoke Kairos' access to your Google account, go to myaccount.google.com/permissions.
            </p>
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
        {disconnectError && <p className="error">{disconnectError}</p>}
        {sync?.last_error && <p className="error">{sync.last_error}</p>}

        <details className="advanced" onToggle={(e) => setAdvancedOpen(e.currentTarget.open)}>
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
            <div className="setting-title">Away after</div>
            <div className="hint">
              With no keyboard or mouse input for this long, Kairos stops counting and ends the activity at your last
              input. During calls (Zoom, Meet, Teams) and videos (YouTube…) the limit is 90 minutes. Applies from now on.
            </div>
            <div className="tabs interval-tabs">
              {IDLE_CHOICES_MIN.map((m) => (
                <button
                  key={m}
                  className={options?.idle_limit_min === m ? "on" : ""}
                  onClick={() => choose(api.setIdleLimit(m))}
                >
                  {m} min
                </button>
              ))}
            </div>
          </div>

          <div className="setting-block">
            <div className="setting-title">Session gap</div>
            <div className="hint">
              A pause longer than this starts a new session in the timeline. Shorter gives more, smaller sessions; longer
              joins them across short breaks. Sessions are not stored, so past days are regrouped too.
            </div>
            <div className="tabs interval-tabs">
              {GAP_CHOICES_MIN.map((m) => (
                <button
                  key={m}
                  className={options?.session_gap_min === m ? "on" : ""}
                  onClick={() => choose(api.setSessionGap(m))}
                >
                  {m} min
                </button>
              ))}
            </div>
          </div>

          {optionsError && <p className="error">{optionsError}</p>}

          <div className="setting-block">
            <div className="setting-title">Data folder</div>
            <div className="hint mono">{dataDir ?? "…"}</div>
            <div>
              <button onClick={() => api.openDataFolder()}>Open folder</button>
            </div>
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
            {advancedOpen && <RawEvents key={rawDay.getTime()} day={rawDay} />}
          </div>
        </details>
      </section>
    </div>
  );
}
