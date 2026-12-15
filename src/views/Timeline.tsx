// Day timeline: one wide activity column. Sessions show their label (project ·
// description) in the project color; a thin rail on the left shows exactly which
// ranges are labeled. Click a session or drag a range to see what you did and label it.
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, type Label, type Project, type Session, type Summary } from "../lib/api";
import { useProjectTone } from "../lib/colors";
import { SummaryPanel } from "../components/SummaryPanel";
import { LabelEditor, type LabelTarget } from "../components/LabelEditor";
import { AddActivity } from "../components/AddActivity";
import { HOUR_MS, MINUTE_MS, everyWhileVisible, fmtClock, fmtDuration, isToday, nextDay } from "../lib/format";

/** Hour height in the full 24-hour view. */
const FULL_HOUR_PX = 48;
/** Work-hours view: 08:00–19:00, stretched to fit the window (but never tighter than this). */
const WORK_FROM_H = 8;
const WORK_TO_H = 19;
const MIN_WORK_HOUR_PX = 30;
/** Zoom steps (multiplies the hour height). 1 = the normal view. */
const ZOOM_STEPS = [1, 1.5, 2, 3, 4, 6];
/** Dragging on the timeline moves in 15-minute steps, 5 when zoomed in 2x or more. */
const SNAP_MS = 15 * MINUTE_MS;
const FINE_SNAP_MS = 5 * MINUTE_MS;
const COMPACT_KEY = "kairos.workHoursOnly";
const ZOOM_KEY = "kairos.timelineZoom";
const REFRESH_MS = 10_000;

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
  // Session gap from Settings: a session that ended less than this ago may continue.
  const [gapMs, setGapMs] = useState(5 * MINUTE_MS);
  useEffect(() => {
    api.trackingOptions().then((o) => setGapMs(o.session_gap_min * MINUTE_MS));
  }, []);
  const scrollRef = useRef<HTMLDivElement>(null);
  const headRef = useRef<HTMLDivElement>(null);

  // Work-hours view (default) or the full day. Remembered across restarts.
  const [workHours, setWorkHours] = useState(() => localStorage.getItem(COMPACT_KEY) !== "0");
  const toggleWorkHours = () => {
    localStorage.setItem(COMPACT_KEY, workHours ? "0" : "1");
    setWorkHours(!workHours);
  };
  const viewStart = workHours ? dayStart + WORK_FROM_H * HOUR_MS : dayStart;
  const viewEnd = workHours ? dayStart + WORK_TO_H * HOUR_MS : dayEnd;
  const firstHour = workHours ? WORK_FROM_H : 0;
  const hourCount = workHours ? WORK_TO_H - WORK_FROM_H : 24;

  // In the work-hours view the hours stretch to fill the visible height.
  const [fitHourPx, setFitHourPx] = useState(MIN_WORK_HOUR_PX);
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const measure = () => {
      const available = el.clientHeight - (headRef.current?.offsetHeight ?? 0) - 12;
      if (available > 0) setFitHourPx(Math.max(MIN_WORK_HOUR_PX, available / (WORK_TO_H - WORK_FROM_H)));
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  // Zoom: index into ZOOM_STEPS. Remembered across restarts.
  const [zoomIdx, setZoomIdx] = useState(() => {
    const i = ZOOM_STEPS.indexOf(Number(localStorage.getItem(ZOOM_KEY)));
    return i >= 0 ? i : 0;
  });
  const zoom = ZOOM_STEPS[zoomIdx];
  const hourPx = (workHours ? fitHourPx : FULL_HOUR_PX) * zoom;
  const snapMs = zoom >= 2 ? FINE_SNAP_MS : SNAP_MS;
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
    return today ? everyWhileVisible(load, REFRESH_MS) : undefined;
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
  // there is no layout and scrolling does nothing, so retry when it gets a real size.
  // (Full-day view only: the work-hours view fits the window.)
  const scrolledDay = useRef<number | null>(null);
  useEffect(() => {
    scrolledDay.current = null;
    if (workHours && scrollRef.current) scrollRef.current.scrollTop = 0;
  }, [workHours]);
  useLayoutEffect(() => {
    const tryScroll = () => {
      const el = scrollRef.current;
      // Wait for this day's data, otherwise we'd scroll to 8:00 before the sessions arrive.
      if (!el || workHours || loadedDay !== dayStart || scrolledDay.current === dayStart || el.scrollHeight <= el.clientHeight)
        return;
      const first = sessions[0]?.start_ms;
      const anchor = first !== undefined ? first : dayStart + 8 * HOUR_MS;
      el.scrollTop = Math.max(0, ((anchor - dayStart) / HOUR_MS - 1) * hourPx);
      scrolledDay.current = dayStart;
    };
    tryScroll();
    // Fires when the hidden window is shown (its size goes from 0 to real).
    const observer = new ResizeObserver(tryScroll);
    if (scrollRef.current) observer.observe(scrollRef.current);
    return () => observer.disconnect();
  }, [dayStart, sessions, loadedDay, workHours, hourPx]);

  // Zooming keeps the selected session/range (or else the middle of the view) in place.
  const zoomAnchor = useRef<number | null>(null);
  const contentTop = () => (headRef.current?.offsetHeight ?? 0) + (workHours ? 10 : 0);
  const changeZoom = (delta: number) => {
    const el = scrollRef.current;
    const idx = Math.min(ZOOM_STEPS.length - 1, Math.max(0, zoomIdx + delta));
    if (!el || idx === zoomIdx) return;
    zoomAnchor.current =
      selection && selection.kind !== "add"
        ? (selection.from + selection.to) / 2
        : viewStart + ((el.scrollTop + el.clientHeight / 2 - contentTop()) / hourPx) * HOUR_MS;
    localStorage.setItem(ZOOM_KEY, String(ZOOM_STEPS[idx]));
    setZoomIdx(idx);
  };
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el || zoomAnchor.current === null) return;
    el.scrollTop = ((zoomAnchor.current - viewStart) / HOUR_MS) * hourPx + contentTop() - el.clientHeight / 2;
    zoomAnchor.current = null;
  }, [hourPx]);

  const yToMs = (clientY: number) => {
    const rect = canvasRef.current!.getBoundingClientRect();
    const ms = viewStart + ((clientY - rect.top) / hourPx) * HOUR_MS;
    const snapped = dayStart + Math.round((ms - dayStart) / snapMs) * snapMs;
    return Math.min(viewEnd, Math.max(viewStart, snapped));
  };
  const msToY = (ms: number) => ((ms - viewStart) / HOUR_MS) * hourPx;
  /** Position of [from, to) clipped to the visible hours; null when entirely outside. */
  const place = (from: number, to: number, minHeight: number) => {
    const a = Math.max(from, viewStart);
    const b = Math.min(to, viewEnd);
    if (b <= a && !(from >= viewStart && from < viewEnd)) return null;
    const top = msToY(a);
    return { top, height: Math.max(minHeight, msToY(b) - top) };
  };

  // Activity outside the visible hours (work-hours view), so it is not missed.
  const outsideMs = workHours
    ? sessions.reduce((sum, s) => sum + (s.end_ms - s.start_ms) - overlap(s.start_ms, s.end_ms, viewStart, viewEnd), 0)
    : 0;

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
      setSelection(current.to - current.from >= snapMs ? { kind: "range", ...current } : null);
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
  };

  const projectById = new Map(projects.map((p) => [p.id, p]));
  const tone = useProjectTone();
  const colorOf = (l: Label) => tone(projectById.get(l.project_id ?? "")?.color);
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
        <div className="timeline-head" ref={headRef}>
          <span>Activity</span>
          {workHours && outsideMs >= MINUTE_MS && (
            <span className="outside" title="Switch off 8–19 to see the whole day">
              +{fmtDuration(outsideMs)} outside 08–19
            </span>
          )}
          <div className="head-actions">
            <div className="zoom" title="Zoom the timeline">
              <button className="small" onClick={() => changeZoom(-1)} disabled={zoomIdx === 0} aria-label="Zoom out">
                −
              </button>
              <button className="small" onClick={() => changeZoom(1)} disabled={zoomIdx === ZOOM_STEPS.length - 1} aria-label="Zoom in">
                +
              </button>
            </div>
            <button
              className={`small toggle ${workHours ? "on" : ""}`}
              onClick={toggleWorkHours}
              title={workHours ? "Showing 08:00–19:00. Click to show the whole day" : "Show only 08:00–19:00"}
            >
              8–19
            </button>
            <button className="small" onClick={() => setSelection({ kind: "add" })}>
              + Add activity
            </button>
          </div>
        </div>
        <div className="timeline" style={{ height: hourCount * hourPx, marginTop: workHours ? 10 : 0 }}>
          <div className="gutter">
            {Array.from({ length: hourCount + (workHours ? 1 : 0) }, (_, i) => {
              const h = firstHour + i;
              return (
                <div key={h} className="hour-label" style={{ top: i * hourPx }}>
                  {h > 0 && h < 24 ? `${String(h).padStart(2, "0")}:00` : ""}
                </div>
              );
            })}
          </div>
          <div className="canvas" ref={canvasRef} onMouseDown={onMouseDown}>
            {Array.from({ length: hourCount + (workHours ? 1 : 0) }, (_, i) => (
              <div key={i} className="hour-line" style={{ top: i * hourPx }} />
            ))}
            {/* Half-hour lines once there is room for them. */}
            {hourPx >= 96 &&
              Array.from({ length: hourCount }, (_, i) => (
                <div key={`half-${i}`} className="hour-line half" style={{ top: (i + 0.5) * hourPx }} />
              ))}

            {/* Label rail: exactly which ranges are labeled. */}
            {labels.map((l) => {
              const pos = place(l.start_ms, l.end_ms, 3);
              return (
                pos && (
                  <div
                    key={`rail-${l.id}`}
                    className="rail"
                    style={{ ...pos, background: colorOf(l) }}
                    title={`${labelText(l)} · ${fmtClock(l.start_ms)} – ${l.open ? "ongoing" : fmtClock(l.end_ms)}`}
                  />
                )
              );
            })}

            {highlight && (
              <div className="range" style={{ top: msToY(highlight.from), height: msToY(highlight.to) - msToY(highlight.from) }}>
                <span>
                  {fmtClock(highlight.from)} – {fmtClock(highlight.to)}
                </span>
              </div>
            )}

            {standalone.map((l) => {
              const pos = place(l.start_ms, l.end_ms, 18);
              if (!pos) return null;
              const { top, height } = pos;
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
              const pos = place(s.start_ms, s.end_ms, 4);
              if (!pos) return null;
              const { top, height } = pos;
              const selected = selection?.kind === "session" && selection.from === s.start_ms;
              const label = dominantLabel(s, labels);
              const title = label ? labelText(label) : s.summary.headline || "Activity";
              const sub = label ? `${s.summary.headline} · ${fmtDuration(s.summary.active_ms)}` : fmtDuration(s.summary.active_ms);
              const open = today && now - s.end_ms < gapMs;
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

            {today && now >= viewStart && now < viewEnd && <div className="now-line" style={{ top: msToY(now) }} />}
          </div>
        </div>
      </div>

      {panel}
    </div>
  );
}
