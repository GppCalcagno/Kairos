// Day timeline: one wide activity column. Sessions show their label (project ·
// description) in the project color; a thin rail on the left shows exactly which
// ranges are labeled. Click a session or drag a range to see what you did and label it.
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, type Label, type Project, type Session, type Summary } from "../lib/api";
import { SummaryPanel } from "../components/SummaryPanel";
import { LabelEditor, type LabelTarget } from "../components/LabelEditor";
import { AddActivity } from "../components/AddActivity";
import { HOUR_MS, MINUTE_MS, fmtClock, fmtDuration, isToday, nextDay } from "../lib/format";

const HOUR_PX = 56;
const SNAP_MS = 5 * MINUTE_MS;
const REFRESH_MS = 10_000;
/** Same as SESSION_GAP_MS in summary.rs: a session that ended less than this ago may continue. */
const SESSION_GAP_MS = 5 * MINUTE_MS;

type Selection =
  | { kind: "session"; from: number; to: number; open: boolean }
  | { kind: "range"; from: number; to: number }
  | { kind: "add" }
  | null;

const overlap = (aFrom: number, aTo: number, bFrom: number, bTo: number) =>
  Math.max(0, Math.min(aTo, bTo) - Math.max(aFrom, bFrom));

/** The label covering most of a session, if it covers at least half of it. */
function dominantLabel(s: Session, labels: Label[]): Label | undefined {
  let best: Label | undefined;
  let bestMs = 0;
  for (const l of labels) {
    const ms = overlap(s.start_ms, s.end_ms, l.start_ms, l.end_ms);
    if (ms > bestMs) [best, bestMs] = [l, ms];
  }
  return bestMs * 2 >= s.end_ms - s.start_ms ? best : undefined;
}

export function Timeline({ day }: { day: Date }) {
  const dayStart = day.getTime();
  const dayEnd = nextDay(day).getTime();
  const today = isToday(day);

  const [sessions, setSessions] = useState<Session[]>([]);
  const [daySummary, setDaySummary] = useState<Summary | null>(null);
  const [labels, setLabels] = useState<Label[]>([]);
  const [projects, setProjects] = useState<Project[]>([]);
  const [selection, setSelection] = useState<Selection>(null);
  const [selSummary, setSelSummary] = useState<Summary | null>(null);
  const [drag, setDrag] = useState<{ from: number; to: number } | null>(null);
  const [now, setNow] = useState(Date.now());
  const [loadedDay, setLoadedDay] = useState<number | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLDivElement>(null);

  const load = useCallback(async () => {
    const [s, sum, l, p] = await Promise.all([
      api.sessions(dayStart, dayEnd),
      api.summary(dayStart, dayEnd),
      api.labels(dayStart, dayEnd),
      api.projects(),
    ]);
    setSessions(s);
    setDaySummary(sum);
    setLabels(l);
    setProjects(p);
    setNow(Date.now());
    setLoadedDay(dayStart);
  }, [dayStart, dayEnd]);

  // Day data, refreshed while looking at today.
  useEffect(() => {
    load();
    const t = today ? setInterval(load, REFRESH_MS) : undefined;
    return () => {
      if (t) clearInterval(t);
    };
  }, [load, today]);

  useEffect(() => setSelection(null), [dayStart]);

  // Summary of the selected session or range.
  useEffect(() => {
    if (!selection || selection.kind === "add") {
      setSelSummary(null);
      return;
    }
    api.summary(selection.from, selection.to).then(setSelSummary);
  }, [selection, sessions]);

  // Scroll to the first activity (or 8:00) once per day. While the window is hidden
  // there is no layout and scrolling does nothing, so retry on refresh and on focus.
  const scrolledDay = useRef<number | null>(null);
  useLayoutEffect(() => {
    const tryScroll = () => {
      const el = scrollRef.current;
      // Wait for this day's data, otherwise we'd scroll to 8:00 before the sessions arrive.
      if (!el || loadedDay !== dayStart || scrolledDay.current === dayStart || el.scrollHeight <= el.clientHeight) return;
      const first = sessions[0]?.start_ms;
      const anchor = first !== undefined ? first : dayStart + 8 * HOUR_MS;
      el.scrollTop = Math.max(0, ((anchor - dayStart) / HOUR_MS - 1) * HOUR_PX);
      scrolledDay.current = dayStart;
    };
    tryScroll();
    document.addEventListener("visibilitychange", tryScroll);
    window.addEventListener("focus", tryScroll);
    return () => {
      document.removeEventListener("visibilitychange", tryScroll);
      window.removeEventListener("focus", tryScroll);
    };
  }, [dayStart, sessions, loadedDay]);

  const yToMs = (clientY: number) => {
    const rect = canvasRef.current!.getBoundingClientRect();
    const ms = dayStart + ((clientY - rect.top) / HOUR_PX) * HOUR_MS;
    const snapped = dayStart + Math.round((ms - dayStart) / SNAP_MS) * SNAP_MS;
    return Math.min(dayEnd, Math.max(dayStart, snapped));
  };
  const msToY = (ms: number) => ((ms - dayStart) / HOUR_MS) * HOUR_PX;

  // Drag to select a range.
  const onMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0) return;
    const start = yToMs(e.clientY);
    let current = { from: start, to: start };
    setDrag(current);
    const move = (ev: MouseEvent) => {
      const t = yToMs(ev.clientY);
      current = { from: Math.min(start, t), to: Math.max(start, t) };
      setDrag(current);
    };
    const up = () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
      setDrag(null);
      // A plain click (no real drag) clears the selection.
      setSelection(current.to - current.from >= SNAP_MS ? { kind: "range", ...current } : null);
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
  };

  const projectById = new Map(projects.map((p) => [p.id, p]));
  const colorOf = (l: Label) => projectById.get(l.project_id ?? "")?.color ?? "var(--faint)";
  const labelText = (l: Label) => [projectById.get(l.project_id ?? "")?.name, l.description].filter(Boolean).join(" · ");

  // Manual activities (and labels on ranges without activity) are drawn as their own blocks.
  const standalone = labels.filter((l) => !sessions.some((s) => overlap(s.start_ms, s.end_ms, l.start_ms, l.end_ms) > 0));

  const labeledMs = labels.reduce((sum, l) => sum + overlap(dayStart, dayEnd, l.start_ms, l.end_ms), 0);

  // Panel content.
  let panel: React.ReactNode;
  if (selection?.kind === "add") {
    panel = (
      <SummaryPanel label="Manual activity" summary={null} onClear={() => setSelection(null)}>
        <AddActivity
          day={day}
          projects={projects}
          onCancel={() => setSelection(null)}
          onDone={() => {
            setSelection(null);
            load();
          }}
        />
      </SummaryPanel>
    );
  } else if (selection) {
    const target: LabelTarget = {
      from: selection.from,
      to: selection.to,
      open: selection.kind === "session" && selection.open,
      source: selection.kind === "session" ? "session" : "range",
    };
    panel = (
      <SummaryPanel
        label={selection.kind === "session" ? "Session" : "Selection"}
        summary={selSummary}
        onClear={() => setSelection(null)}
      >
        <LabelEditor
          target={target}
          labels={labels.filter((l) => overlap(selection.from, selection.to, l.start_ms, l.end_ms) > 0)}
          projects={projects}
          onChanged={load}
        />
      </SummaryPanel>
    );
  } else {
    panel = (
      <SummaryPanel label={today ? "Today" : "Whole day"} summary={daySummary} wholeRange labeledMs={labeledMs}>
        <p className="hint">Click a session or drag on the timeline to see what you did and label it.</p>
      </SummaryPanel>
    );
  }

  const highlight = drag ?? (selection?.kind === "range" ? selection : null);

  return (
    <div className="timeline-layout">
      <div className="timeline-scroll" ref={scrollRef}>
        <div className="timeline-head">
          <span>Activity</span>
          <button className="small" onClick={() => setSelection({ kind: "add" })}>
            + Add activity
          </button>
        </div>
        <div className="timeline" style={{ height: 24 * HOUR_PX }}>
          <div className="gutter">
            {Array.from({ length: 24 }, (_, h) => (
              <div key={h} className="hour-label" style={{ top: h * HOUR_PX }}>
                {h > 0 ? `${String(h).padStart(2, "0")}:00` : ""}
              </div>
            ))}
          </div>
          <div className="canvas" ref={canvasRef} onMouseDown={onMouseDown}>
            {Array.from({ length: 24 }, (_, h) => (
              <div key={h} className="hour-line" style={{ top: h * HOUR_PX }} />
            ))}

            {/* Label rail: exactly which ranges are labeled. */}
            {labels.map((l) => (
              <div
                key={`rail-${l.id}`}
                className="rail"
                style={{ top: msToY(l.start_ms), height: Math.max(3, msToY(l.end_ms) - msToY(l.start_ms)), background: colorOf(l) }}
                title={`${labelText(l)} · ${fmtClock(l.start_ms)} – ${l.open ? "ongoing" : fmtClock(l.end_ms)}`}
              />
            ))}

            {highlight && (
              <div className="range" style={{ top: msToY(highlight.from), height: msToY(highlight.to) - msToY(highlight.from) }}>
                <span>
                  {fmtClock(highlight.from)} – {fmtClock(highlight.to)}
                </span>
              </div>
            )}

            {standalone.map((l) => {
              const top = msToY(l.start_ms);
              const height = Math.max(18, msToY(l.end_ms) - top);
              return (
                <div
                  key={`manual-${l.id}`}
                  className="block manual"
                  style={{ top, height, ["--c" as string]: colorOf(l) }}
                  onMouseDown={(e) => {
                    e.stopPropagation();
                    setSelection({ kind: "range", from: l.start_ms, to: l.end_ms });
                  }}
                >
                  <span className="block-title">
                    {labelText(l)} <span className="block-meta">· {fmtDuration(l.end_ms - l.start_ms)}</span>
                  </span>
                </div>
              );
            })}

            {sessions.map((s) => {
              const top = msToY(s.start_ms);
              const height = Math.max(4, msToY(s.end_ms) - top);
              const selected = selection?.kind === "session" && selection.from === s.start_ms;
              const label = dominantLabel(s, labels);
              const title = label ? labelText(label) : s.summary.headline || "Activity";
              const sub = label ? `${s.summary.headline} · ${fmtDuration(s.summary.active_ms)}` : fmtDuration(s.summary.active_ms);
              const open = today && now - s.end_ms < SESSION_GAP_MS;
              return (
                <div
                  key={s.start_ms}
                  className={`block session ${label ? "labeled" : "unlabeled"} ${selected ? "selected" : ""}`}
                  style={{ top, height, ...(label ? { ["--c" as string]: colorOf(label) } : {}) }}
                  title={`${fmtClock(s.start_ms)} – ${fmtClock(s.end_ms)} · ${s.summary.headline}`}
                  onMouseDown={(e) => {
                    e.stopPropagation();
                    setSelection(selected ? null : { kind: "session", from: s.start_ms, to: s.end_ms, open });
                  }}
                >
                  {/* Two lines when there is room, one line for short blocks, nothing for tiny ones. */}
                  {height >= 44 ? (
                    <>
                      <span className="block-title">{title}</span>
                      <span className="block-meta">{sub}</span>
                    </>
                  ) : height >= 20 ? (
                    <span className="block-title">
                      {title} <span className="block-meta">· {fmtDuration(s.summary.active_ms)}</span>
                    </span>
                  ) : null}
                </div>
              );
            })}

            {today && now >= dayStart && now < dayEnd && <div className="now-line" style={{ top: msToY(now) }} />}
          </div>
        </div>
      </div>

      {panel}
    </div>
  );
}
