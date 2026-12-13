// App settings. For now: start at login, and where the data lives.
import { useEffect, useState } from "react";
import { api, type AutostartReply, type SyncStatus } from "../lib/api";
import { fmtClock, fmtDate, isToday } from "../lib/format";

function when(ms: number): string {
  return isToday(new Date(ms)) ? `today ${fmtClock(ms)}` : `${fmtDate(ms)} ${fmtClock(ms)}`;
}

export function Settings({ dataDir }: { dataDir: string | undefined }) {
  const [autostart, setAutostart] = useState<AutostartReply | null>(null);
  const [error, setError] = useState<string | null>(null);

  const [sync, setSync] = useState<SyncStatus | null>(null);

  useEffect(() => {
    api.getAutostart().then(setAutostart);
    const load = () => api.syncStatus().then(setSync);
    load();
    const t = setInterval(load, 1500);
    return () => clearInterval(t);
  }, []);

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
              {sync.signing_in ? "Waiting…" : "Connect Google Drive"}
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

        <h2>Data</h2>
        <div className="setting-row">
          <div>
            <div className="setting-title">Data folder</div>
            <div className="hint mono">{dataDir ?? "…"}</div>
          </div>
        </div>
      </section>
    </div>
  );
}
