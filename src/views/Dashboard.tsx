// Dashboard: what happened in a period (CLAUDE.md §6). No analysis, just the facts.
// Charts follow the data-viz rules: thin marks, 2px gaps between stacked segments,
// 4px rounded data ends, recessive grid, hover tooltips, names next to every color.
import { useEffect, useMemo, useReducer, useState } from "react";
import { api, type Dashboard as Data, type DayStat, type Project } from "../lib/api";
import { useProjectTone } from "../lib/colors";
import { SummaryTree } from "../components/SummaryPanel";
import {
  MINUTE_MS,
  coverage,
  dayBounds,
  fmtDate,
  fmtDuration,
  fmtShortDay,
  fromDateInput,
  isToday,
  startOfDay,
  toDateInput,
  everyWhileVisible,
} from "../lib/format";

type Preset = "today" | "7d" | "30d" | "custom";
const PRESETS: { id: Preset; label: string }[] = [
  { id: "today", label: "Today" },
  { id: "7d", label: "Last 7 days" },
  { id: "30d", label: "Last 30 days" },
  { id: "custom", label: "Custom" },
];

function daysAgo(n: number): Date {
  const d = startOfDay(new Date());
  d.setDate(d.getDate() - n);
  return d;
}

/** `onOpenDay`: show that day in the Timeline (local midnight in ms). */
export function Dashboard({ onOpenDay }: { onOpenDay: (dayStartMs: number) => void }) {
  const [preset, setPreset] = useState<Preset>("7d");
  const [customFrom, setCustomFrom] = useState(toDateInput(daysAgo(6)));
  const [customTo, setCustomTo] = useState(toDateInput(new Date()));
  const [loaded, setLoaded] = useState<{ first: Date; last: Date; data: Data } | null>(null);
  const [projects, setProjects] = useState<Project[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [attempt, retry] = useReducer((n: number) => n + 1, 0);

  // Re-computed after midnight too (the 30 s refresh re-renders).
  const today = toDateInput(new Date());
  const [first, last] = useMemo((): [Date, Date] => {
    if (preset === "today") return [daysAgo(0), daysAgo(0)];
    if (preset === "7d") return [daysAgo(6), daysAgo(0)];
    if (preset === "30d") return [daysAgo(29), daysAgo(0)];
    const a = fromDateInput(customFrom);
    const b = fromDateInput(customTo);
    return a <= b ? [a, b] : [b, a];
  }, [preset, customFrom, customTo, today]);

  useEffect(() => {
    let alive = true;
    const load = async () => {
      try {
        const [d, p] = await Promise.all([api.dashboard(dayBounds(first, last)), api.projects()]);
        if (!alive) return;
        setLoaded({ first, last, data: d });
        setProjects(p);
        setError(null);
      } catch (e) {
        if (alive) setError(String(e));
      }
    };
    load();
    // Keep it live while the period includes today.
    const stop = isToday(last) ? everyWhileVisible(load, 30_000) : undefined;
    return () => {
      alive = false;
      stop?.();
    };
  }, [first, last, attempt]);
  // Numbers are shown only under the period they belong to.
  const data = loaded?.first === first && loaded.last === last ? loaded.data : null;

  const tone = useProjectTone();
  const byId = new Map(projects.map((p) => [p.id, p]));
  const nameOf = (id: string) => byId.get(id)?.name ?? "Deleted project";
  const colorOf = (id: string) => tone(byId.get(id)?.color);

  const covered = data && coverage(data);

  return (
    <div className="dashboard">
      <div className="period-bar">
        <div className="tabs">
          {PRESETS.map((p) => (
            <button key={p.id} className={preset === p.id ? "on" : ""} onClick={() => setPreset(p.id)}>
              {p.label}
            </button>
          ))}
        </div>
        {preset === "custom" && (
          <div className="custom-range">
            <input className="input" type="date" value={customFrom} max={toDateInput(new Date())} onChange={(e) => e.target.value && setCustomFrom(e.target.value)} />
            <span>–</span>
            <input className="input" type="date" value={customTo} max={toDateInput(new Date())} onChange={(e) => e.target.value && setCustomTo(e.target.value)} />
          </div>
        )}
        <span className="period-label">
          {first.getTime() === last.getTime() ? fmtDate(first.getTime()) : `${fmtDate(first.getTime())} – ${fmtDate(last.getTime())}`}
        </span>
      </div>

      {error && (
        <p className="error" role="alert">
          {data ? "Could not refresh these numbers" : "Could not load this period"}: {error}{" "}
          <button className="link" onClick={retry}>
            Retry
          </button>
        </p>
      )}

      {data && covered && (
        <>
          <div className="tiles">
            <Tile label="Active time" value={fmtDuration(data.active_ms)} note="tracked on your computers" />
            <Tile
              label="Labeled active"
              value={fmtDuration(covered.labeledMs)}
              note={covered.percent === null ? "no active time" : `${covered.percent}% of active time`}
            />
            <Tile label="Unlabeled" value={fmtDuration(data.unlabeled_ms)} note="active time without a label" />
          </div>

          {data.days.length > 1 && (
            <section className="card">
              <h2>Time per day</h2>
              <DayChart
                days={data.days}
                order={data.projects.map((p) => p.project_id)}
                nameOf={nameOf}
                colorOf={colorOf}
                onOpenDay={onOpenDay}
              />
            </section>
          )}

          <div className="dash-columns">
            <section className="card">
              <h2>Projects</h2>
              {data.labeled_ms > 0 && (
                <p className="hint card-note">
                  {fmtDuration(data.labeled_ms)} in total
                  {data.manual_ms > 0 && <>, of which {fmtDuration(data.manual_ms)} added by hand</>}
                </p>
              )}
              {data.projects.length === 0 ? (
                <p className="hint">No labels in this period.</p>
              ) : (
                <div className="project-bars">
                  {data.projects.map((p) => (
                    <div key={p.project_id} className="pbar">
                      <span className="swatch" style={{ background: colorOf(p.project_id) }} />
                      <span className="pbar-name">{nameOf(p.project_id)}</span>
                      <span className="pbar-value">{fmtDuration(p.ms)}</span>
                      <span className="pbar-share">{Math.round((p.ms / data.labeled_ms) * 100)}%</span>
                      <span className="pbar-track">
                        <span style={{ width: `${(p.ms / data.projects[0].ms) * 100}%`, background: colorOf(p.project_id) }} />
                      </span>
                    </div>
                  ))}
                </div>
              )}
            </section>

            <section className="card">
              <h2>Apps, sites and VS Code projects</h2>
              {data.summary.apps.length === 0 ? <p className="hint">No activity in this period.</p> : <SummaryTree summary={data.summary} />}
            </section>
          </div>
        </>
      )}
    </div>
  );
}

function Tile({ label, value, note }: { label: string; value: string; note: string }) {
  return (
    <div className="tile">
      <div className="tile-label">{label}</div>
      <div className="tile-value">{value}</div>
      <div className="tile-note">{note}</div>
    </div>
  );
}

/** Round gridline step: at most ~4 lines up to the tallest day. */
function gridStep(maxMs: number): number {
  const steps = [15, 30, 60, 120, 180, 240, 360, 480].map((m) => m * MINUTE_MS);
  return steps.find((s) => maxMs / s <= 4) ?? steps[steps.length - 1];
}

function DayChart({
  days,
  order,
  nameOf,
  colorOf,
  onOpenDay,
}: {
  days: DayStat[];
  /** Project ids, largest first: stacked bottom-up in this order on every day. */
  order: string[];
  nameOf: (id: string) => string;
  colorOf: (id: string) => string;
  onOpenDay: (dayStartMs: number) => void;
}) {
  const [hover, setHover] = useState<number | null>(null);
  const totalOf = (d: DayStat) => d.projects.reduce((s, p) => s + p.ms, 0) + d.unlabeled_ms;
  const max = Math.max(MINUTE_MS, ...days.map(totalOf));
  const step = gridStep(max);
  const top = Math.ceil(max / step) * step;
  const ticks = Array.from({ length: Math.round(top / step) + 1 }, (_, i) => i * step);
  const labelEvery = days.length <= 14 ? 1 : Math.ceil(days.length / 7);
  const present = order.filter((id) => days.some((d) => d.projects.some((p) => p.project_id === id)));
  const hasUnlabeled = days.some((d) => d.unlabeled_ms > 0);

  return (
    <div className="daychart">
      <div className="daychart-plot">
        <div className="daychart-grid">
          {ticks.map((t) => (
            <div key={t} className="gridline" style={{ bottom: `${(t / top) * 100}%` }}>
              <span>{t === 0 ? "0" : fmtDuration(t)}</span>
            </div>
          ))}
        </div>
        <div className="daychart-bars">
          {days.map((d, i) => {
            const segments = [
              ...order
                .map((id) => ({ id, ms: d.projects.find((p) => p.project_id === id)?.ms ?? 0 }))
                .filter((s) => s.ms > 0)
                .map((s) => ({ key: s.id, ms: s.ms, color: colorOf(s.id) })),
              ...(d.unlabeled_ms > 0 ? [{ key: "unlabeled", ms: d.unlabeled_ms, color: "var(--unlabeled)" }] : []),
            ];
            return (
              <div
                key={d.start_ms}
                className={`daycol ${hover === i ? "hover" : ""}`}
                onMouseEnter={() => setHover(i)}
                onMouseLeave={() => setHover(null)}
                onClick={() => onOpenDay(d.start_ms)}
              >
                <div className="stack" style={{ height: `${(totalOf(d) / top) * 100}%` }}>
                  {segments.map((s) => (
                    <span key={s.key} style={{ flexGrow: s.ms, background: s.color }} />
                  ))}
                </div>
                <div className="daylabel">{i % labelEvery === 0 ? (days.length <= 14 ? fmtShortDay(d.start_ms) : fmtDate(d.start_ms)) : ""}</div>
                {hover === i && (
                  <div className={`tooltip ${i < 2 ? "from-left" : i > days.length - 3 ? "from-right" : ""}`}>
                    <div className="tooltip-title">
                      {fmtShortDay(d.start_ms)} · {fmtDuration(totalOf(d))}
                    </div>
                    {d.projects.map((p) => (
                      <div key={p.project_id} className="tooltip-row">
                        <span className="swatch" style={{ background: colorOf(p.project_id) }} />
                        <span>{nameOf(p.project_id)}</span>
                        <span>{fmtDuration(p.ms)}</span>
                      </div>
                    ))}
                    {d.unlabeled_ms > 0 && (
                      <div className="tooltip-row">
                        <span className="swatch" style={{ background: "var(--unlabeled)" }} />
                        <span>Unlabeled</span>
                        <span>{fmtDuration(d.unlabeled_ms)}</span>
                      </div>
                    )}
                    {totalOf(d) === 0 && <div className="tooltip-row muted">No activity</div>}
                    <div className="tooltip-hint">Click to open this day</div>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </div>
      {(present.length > 0 || hasUnlabeled) && (
        <div className="legend">
          {present.map((id) => (
            <span key={id}>
              <span className="swatch" style={{ background: colorOf(id) }} />
              {nameOf(id)}
            </span>
          ))}
          {hasUnlabeled && (
            <span>
              <span className="swatch" style={{ background: "var(--unlabeled)" }} />
              Unlabeled
            </span>
          )}
        </div>
      )}
    </div>
  );
}
