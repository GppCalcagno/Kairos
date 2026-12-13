// App settings. For now: start at login, and where the data lives.
import { useEffect, useState } from "react";
import { api, type AutostartReply } from "../lib/api";

export function Settings({ dataDir }: { dataDir: string | undefined }) {
  const [autostart, setAutostart] = useState<AutostartReply | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    api.getAutostart().then(setAutostart);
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
