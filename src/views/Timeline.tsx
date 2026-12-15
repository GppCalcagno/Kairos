// Day timeline: one wide activity column. Sessions show their label (project ·
// description) in the project color; a thin rail on the left shows exactly which
// ranges are labeled. Click a session or drag a range to see what you did and label it.
import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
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
  // A session is remembered by its start: its end keeps moving while it goes on.
  | { kind: "session"; from: number }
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

// memo: the app shell re-renders every few seconds (status); the timeline only
// needs to when its day changes.
export const Timeline = memo(function Timeline({ day }: { day: Date }) {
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
  // Real local hours: on the two DST change days a day is 23 or 25 hours long.
  const hourAt = (h: number) => new Date(day).setHours(h, 0, 0, 0);
  const viewStart = workHours ? hourAt(WORK_FROM_H) : dayStart;
  const viewEnd = workHours ? hourAt(WORK_TO_H) : dayEnd;
  const hours: { h: number; ms: number }[] = [];
  for (let h = workHours ? WORK_FROM_H : 0; h <= (workHours ? WORK_TO_H : 23); h++) {
    const ms = hourAt(h);
    if (!hours.length || ms > hours[hours.length - 1].ms) hours.push({ h, ms }); // skips a missing hour
  }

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

  const shownDay = useRef(dayStart);
  shownDay.current = dayStart;
  const load = useCallback(async () => {
    try {
      const [s, sum, l, p] = await Promise.all([
        api.sessions(dayStart, dayEnd),
        api.summary(dayStart, dayEnd),
        api.labels(dayStart, dayEnd),
        api.projects(),
      ]);
      if (shownDay.current !== dayStart) return; // moved to another day meanwhile
      setSessions(s);
      setDaySummary(sum);
      setLabels(l);
      setProjects(p);
      setNow(Date.now());
      setLoadedDay(dayStart);
    } catch {
      // Keep what is shown; the next refresh tries again.
    }
  }, [dayStart, dayEnd]);

  // Day data, refreshed while looking at today.
  useEffect(() => {
    load();
    return today ? everyWhileVisible(load, REFRESH_MS) : undefined;
  }, [load, today]);

  useEffect(() => setSelection(null), [dayStart]);

  // The selected range: a session's current extent, or the dragged range.
  const selSession = selection?.kind === "session" ? sessions.find((s) => s.start_ms === selection.from) : undefined;
  const selRange = selection?.kind === "range" ? selection : selSession ? { from: selSession.start_ms, to: selSession.end_ms } : null;
  const selOpen = !!selSession && today && now - selSession.end_ms < gapMs;

  // Summary of the selected session or range (cleared when the selection changes,
  // refreshed when a session grows; late answers are ignored).
  const selKey = selection?.kind === "add" ? "add" : selRange ? `${selection?.kind}:${selRange.from}` : "";
  const [selFrom, selTo] = [selRange?.from, selRange?.to];
  useEffect(() => setSelSummary(null), [selKey]);
  useEffect(() => {
    if (selFrom === undefined || selTo === undefined) return;
    let alive = true;
    api
      .summary(selFrom, selTo)
      .then((s) => alive && setSelSummary(s))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [selFrom, selTo]);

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
    zoomAnchor.current = selRange
        ? (selRange.from + selRange.to) / 2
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

  // Drag to select a range. It can start anywhere, also on a block: a plain click
  // (no real drag) runs `onClick` instead (select that block, or clear).
  const startDrag = (e: React.MouseEvent, onClick: () => void = () => setSelection(null)) => {
    if (e.button !== 0) return;
    e.stopPropagation();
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
      if (current.to - current.from >= snapMs) setSelection({ kind: "range", ...current });
      else onClick();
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
  } else if (selection && selRange) {
    const target: LabelTarget = {
      from: selRange.from,
      to: selRange.to,
      open: selOpen,
      source: selection.kind === "session" ? "session" : "range",
    };
    panel = (
      <SummaryPanel
        label={selection.kind === "session" ? "Session" : "Selection"}
        summary={selSummary}
        onClear={() => setSelection(null)}
      >
        <LabelEditor
          key={selKey}
          target={target}
          labels={labels.filter((l) => overlap(selRange.from, selRange.to, l.start_ms, l.end_ms) > 0)}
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
        <div className="timeline" style={{ height: msToY(viewEnd), marginTop: workHours ? 10 : 0 }}>
          <div className="gutter">
            {hours.map(({ h, ms }) => (
              <div key={h} className="hour-label" style={{ top: msToY(ms) }}>
                {h > 0 ? `${String(h).padStart(2, "0")}:00` : ""}
              </div>
            ))}
          </div>
          <div className="canvas" ref={canvasRef} onMouseDown={(e) => startDrag(e)}>
            {hours.map(({ h, ms }) => (
              <div key={h} className="hour-line" style={{ top: msToY(ms) }} />
            ))}
            {/* Half-hour lines once there is room for them. */}
            {hourPx >= 96 &&
              hours
                .filter(({ ms }) => ms + 30 * MINUTE_MS < viewEnd)
                .map(({ h, ms }) => (
                  <div key={`half-${h}`} className="hour-line half" style={{ top: msToY(ms + 30 * MINUTE_MS) }} />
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
                  onMouseDown={(e) => startDrag(e, () => setSelection({ kind: "range", from: l.start_ms, to: l.end_ms }))}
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
              return (
                <div
                  key={s.start_ms}
                  className={`block session ${label ? "labeled" : "unlabeled"} ${selected ? "selected" : ""}`}
                  style={{ top, height, ...(label ? { ["--c" as string]: colorOf(label) } : {}) }}
                  title={`${fmtClock(s.start_ms)} – ${fmtClock(s.end_ms)} · ${s.summary.headline}`}
                  onMouseDown={(e) => startDrag(e, () => setSelection(selected ? null : { kind: "session", from: s.start_ms }))}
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
});
