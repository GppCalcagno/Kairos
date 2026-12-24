// Day timeline: totals of the day on top, then one wide activity column. A session
// shows what you did, and below it the label (project · description) in the project
// color; a thin rail on the left shows exactly which ranges are labeled. Click a
// session, open it with Enter, or drag a range to see what you did and label it.
import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, type Dashboard, type DayReply, type Label, type Session, type Summary } from "../lib/api";
import { useProjectTone } from "../lib/colors";
import { SummaryPanel } from "../components/SummaryPanel";
import { LabelEditor, freeGaps, type LabelTarget } from "../components/LabelEditor";
import { AddActivity } from "../components/AddActivity";
import { RangeFields } from "../components/RangeFields";
import { HOUR_MS, MINUTE_MS, coverage, everyWhileVisible, fmtClock, fmtDuration, isToday, nextDay } from "../lib/format";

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

/** Active / labeled / unlabeled time of the day, always visible whatever is selected. */
function CoverageStrip({ totals }: { totals: Dashboard }) {
  const { labeledMs, percent } = coverage(totals);
  const byHand = totals.manual_ms > 0 && <span className="strip-note">{fmtDuration(totals.manual_ms)} added by hand</span>;
  if (percent === null) {
    return (
      <>
        <span className="strip-note">No activity recorded on this day.</span>
        {byHand}
      </>
    );
  }
  return (
    <>
      <span className="figure">
        <strong>{fmtDuration(totals.active_ms)}</strong> active
      </span>
      <span className="figure">
        <strong>{fmtDuration(labeledMs)}</strong> labeled
      </span>
      <span className="figure">
        <strong>{fmtDuration(totals.unlabeled_ms)}</strong> unlabeled
      </span>
      {byHand}
      <span className="strip-cover">
        <span className="strip-bar">
          <span style={{ width: `${percent}%` }} />
        </span>
        <strong>{percent}% covered</strong>
      </span>
    </>
  );
}

type Props = {
  day: Date;
  /** "+ Add activity" is open (its button is in the toolbar above). */
  adding: boolean;
  setAdding: (adding: boolean) => void;
};

/**
 * One day. The parent gives it a `key` per day, so everything here (data, selection,
 * requests on their way) belongs to `day` and disappears with it.
 * memo: the app shell re-renders every few seconds (status).
 */
export const Timeline = memo(function Timeline({ day, adding, setAdding }: Props) {
  const dayStart = day.getTime();
  const dayEnd = nextDay(day).getTime();
  const today = isToday(day);

  const [data, setData] = useState<DayReply | null>(null);
  /** The last load failed: without `data` there is nothing to show, otherwise it is old. */
  const [failed, setFailed] = useState(false);
  /** When `data` was read. */
  const [now, setNow] = useState(Date.now());
  const sessions = data?.sessions ?? [];
  const labels = data?.labels ?? [];
  const projects = data?.projects ?? [];

  const [selection, setSelection] = useState<Selection>(null);
  const [rangeSummary, setRangeSummary] = useState<Summary | "failed" | null>(null);
  const [drag, setDrag] = useState<{ from: number; to: number } | null>(null);
  /** Small windows: the whole-day panel is open over the timeline. */
  const [dayPanel, setDayPanel] = useState(false);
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
      const available = el.clientHeight - (headRef.current?.offsetHeight ?? 0) - 20; // margin + half of the last hour label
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

  const lastRequest = useRef(0);
  const load = useCallback(async () => {
    const request = ++lastRequest.current;
    try {
      const reply = await api.day(dayStart, dayEnd);
      if (request !== lastRequest.current) return; // a newer request is on its way
      setData(reply);
      setNow(Date.now());
      setFailed(false);
    } catch {
      if (request === lastRequest.current) setFailed(true);
    }
  }, [dayStart, dayEnd]);

  // Day data, refreshed while looking at today.
  useEffect(() => {
    load();
    return today ? everyWhileVisible(load, REFRESH_MS) : undefined;
  }, [load, today]);

  // The selected range: a session's current extent, or the dragged range.
  const isLive = (s: Session) => today && !!data && now - s.end_ms < data.session_gap_ms;
  const selSession = selection?.kind === "session" ? sessions.find((s) => s.start_ms === selection.from) : undefined;
  const selRange = selection?.kind === "range" ? selection : selSession ? { from: selSession.start_ms, to: selSession.end_ms } : null;
  const selKey = adding ? "add" : selRange ? `${selection?.kind}:${selRange.from}` : "";

  // Summary of a dragged range (a session already has its own); late answers are ignored.
  const [rangeFrom, rangeTo] = selection?.kind === "range" ? [selection.from, selection.to] : [];
  useEffect(() => setRangeSummary(null), [rangeFrom, rangeTo]);
  useEffect(() => {
    if (rangeFrom === undefined || rangeTo === undefined) return;
    let alive = true;
    api
      .summary(rangeFrom, rangeTo)
      .then((s) => alive && setRangeSummary(s))
      .catch(() => alive && setRangeSummary((old) => old ?? "failed"));
    return () => {
      alive = false;
    };
  }, [rangeFrom, rangeTo, data]);

  // Selecting and closing. Opened with the keyboard, the panel takes the focus;
  // closing it gives the focus back to where it was.
  const panelRef = useRef<HTMLElement>(null);
  const focusBack = useRef<Element | null>(null);
  const byKeyboard = useRef(false);
  const select = (s: Selection) => {
    focusBack.current = document.activeElement;
    setAdding(false);
    setSelection(s);
  };
  const close = () => {
    setAdding(false);
    setSelection(null);
    setDayPanel(false);
    if (focusBack.current instanceof HTMLElement && focusBack.current.isConnected)
      focusBack.current.focus({ preventScroll: true });
    focusBack.current = null;
  };
  useEffect(() => {
    if (adding) focusBack.current = document.activeElement;
    if (adding || byKeyboard.current) panelRef.current?.focus({ preventScroll: true });
    byKeyboard.current = false;
  }, [selKey, adding]);
  const panelOpen = adding || !!selRange || dayPanel;
  useEffect(() => {
    if (!panelOpen) return;
    const onKey = (e: KeyboardEvent) => {
      const typing = e.target instanceof Element && e.target.closest("input, select, textarea");
      if (e.key === "Escape" && !typing) close();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });
  /** Makes a block work like a button from the keyboard. */
  const asButton = (label: string, selected: boolean, target: Selection) => ({
    role: "button",
    tabIndex: 0,
    "aria-label": label,
    "aria-pressed": selected,
    onKeyDown: (e: React.KeyboardEvent) => {
      if (e.key !== "Enter" && e.key !== " ") return;
      e.preventDefault();
      byKeyboard.current = true;
      select(target);
    },
  });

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
      if (!el || workHours || !data || scrolledDay.current === dayStart || el.scrollHeight <= el.clientHeight) return;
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
  }, [dayStart, data, workHours, hourPx]);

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
  const startDrag = (e: React.MouseEvent, onClick: () => void = close) => {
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
      if (current.to - current.from >= snapMs) select({ kind: "range", ...current });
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

  // Panel content.
  let panel: React.ReactNode = null;
  if (data && adding) {
    panel = (
      <SummaryPanel label="Add activity" summary={null} onClose={close} ref={panelRef}>
        <AddActivity
          day={day}
          projects={projects}
          onCancel={close}
          onDone={() => {
            close();
            load();
          }}
        />
      </SummaryPanel>
    );
  } else if (data && selection && selRange) {
    const target: LabelTarget = {
      from: selRange.from,
      to: selRange.to,
      open: !!selSession && isLive(selSession),
      source: selection.kind === "session" ? "session" : "range",
    };
    const selLabels = labels.filter((l) => overlap(selRange.from, selRange.to, l.start_ms, l.end_ms) > 0);
    const summary = selSession ? selSession.summary : rangeSummary;
    panel = (
      <SummaryPanel
        label={selection.kind === "session" ? "Selected session" : "Selected range"}
        summary={summary === "failed" ? null : summary}
        range={
          <RangeFields day={day} from={selRange.from} to={selRange.to} onChange={(from, to) => setSelection({ kind: "range", from, to })} />
        }
        badge={!selLabels.length ? "Unlabeled" : freeGaps(selRange.from, selRange.to, selLabels).length ? "Partly labeled" : "Labeled"}
        note={
          summary === "failed" && (
            <p className="error">
              Could not load this range.{" "}
              <button className="link" onClick={load}>
                Retry
              </button>
            </p>
          )
        }
        onClose={close}
        ref={panelRef}
      >
        <LabelEditor key={selKey} target={target} labels={selLabels} projects={projects} onChanged={load} />
      </SummaryPanel>
    );
  } else if (data) {
    panel = (
      <SummaryPanel
        label="Whole day"
        summary={data.totals.summary}
        onClose={close}
        closeOnlyWhenNarrow
        note={<p className="hint">Click a session or drag on the timeline to see what you did and label it.</p>}
        ref={panelRef}
      />
    );
  }

  const highlight = drag ?? (selection?.kind === "range" ? selection : null);

  return (
    <div className="day-view">
      <div className="strip">
        {data && <CoverageStrip totals={data.totals} />}
        {failed && (
          <span className="error" role="alert">
            {data ? `Could not refresh: this is from ${fmtClock(now)}.` : "Could not load this day."}{" "}
            <button className="small" onClick={load}>
              Retry
            </button>
          </span>
        )}
        {!data && !failed && <span className="strip-note">Loading…</span>}
      </div>
      <div className={`timeline-layout ${panelOpen ? "panel-open" : ""}`}>
        <div className="timeline-scroll" ref={scrollRef}>
          <div className="timeline-head" ref={headRef}>
            <span>Activity</span>
            {workHours && outsideMs >= MINUTE_MS && (
              <span className="outside" title="Switch off 8–19 to see the whole day">
                +{fmtDuration(outsideMs)} outside 08–19
              </span>
            )}
            <div className="head-actions">
              <button className="small only-narrow" onClick={() => setDayPanel(true)}>
                Day summary
              </button>
              <div className="joined zoom" title="Zoom the timeline">
                <button className="small" onClick={() => changeZoom(-1)} disabled={zoomIdx === 0} aria-label="Zoom out">
                  −
                </button>
                <span>{zoom}×</span>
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
            </div>
          </div>
          <div className="timeline" style={{ height: msToY(viewEnd), marginTop: workHours ? 10 : 0 }}>
            <div className="gutter">
              {hours.map(({ h, ms }) => (
                <div key={h} className="hour-label" style={{ top: msToY(ms) }}>
                  {/* No label right under the clock of the "now" line. */}
                  {h > 0 && !(today && Math.abs(msToY(ms) - msToY(now)) < 16) ? `${String(h).padStart(2, "0")}:00` : ""}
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
                const target: Selection = { kind: "range", from: l.start_ms, to: l.end_ms };
                const selected = selection?.kind === "range" && selection.from === l.start_ms && selection.to === l.end_ms;
                const times = `${fmtClock(l.start_ms)} – ${fmtClock(l.end_ms)}`;
                return (
                  <div
                    key={`manual-${l.id}`}
                    className={`block manual ${selected ? "selected" : ""}`}
                    style={{ ...pos, ["--c" as string]: colorOf(l) }}
                    onMouseDown={(e) => startDrag(e, () => select(target))}
                    {...asButton(`${labelText(l)}, ${times}, added by hand`, selected, target)}
                  >
                    <div className="block-row">
                      <span className="block-title">{labelText(l)}</span>
                      <span className="block-meta">
                        {l.source === "manual" && "added by hand · "}
                        {times} / {fmtDuration(l.end_ms - l.start_ms)}
                      </span>
                    </div>
                  </div>
                );
              })}

              {sessions.map((s) => {
                const pos = place(s.start_ms, s.end_ms, 4);
                if (!pos) return null;
                const { top, height } = pos;
                const selected = selection?.kind === "session" && selection.from === s.start_ms;
                const label = dominantLabel(s, labels);
                const live = isLive(s);
                const title = s.summary.headline || "Activity";
                const labeled = label
                  ? labelText(label)
                  : labels.some((l) => overlap(s.start_ms, s.end_ms, l.start_ms, l.end_ms) > 0)
                    ? "Partly labeled"
                    : "Unlabeled";
                const times = `${fmtClock(s.start_ms)} – ${live ? "now" : fmtClock(s.end_ms)}`;
                const labelLine = (
                  <span className="block-label">
                    {label && <span className="swatch" style={{ background: colorOf(label) }} />}
                    <span>{labeled}</span>
                  </span>
                );
                const target: Selection = { kind: "session", from: s.start_ms };
                return (
                  <div
                    key={s.start_ms}
                    className={`block session ${label ? "labeled" : "unlabeled"} ${selected ? "selected" : ""}`}
                    style={{ top, height, ...(label ? { ["--c" as string]: colorOf(label) } : {}) }}
                    title={`${times} · ${title} · ${labeled}`}
                    onMouseDown={(e) => startDrag(e, () => (selected ? close() : select(target)))}
                    {...asButton(`${title}, ${times}, ${labeled}`, selected, target)}
                  >
                    {/* Two lines when there is room, one line for short blocks, nothing for tiny ones. */}
                    {height >= 20 && (
                      <div className="block-row">
                        <span className="block-title">{title}</span>
                        {height < 40 && labelLine}
                        <span className="block-meta">
                          {times} / {fmtDuration(s.summary.active_ms)}
                        </span>
                      </div>
                    )}
                    {height >= 40 && (
                      <div className="block-row">
                        {labelLine}
                        {live && <span className="tag live">Live</span>}
                      </div>
                    )}
                  </div>
                );
              })}

              {today && now >= viewStart && now < viewEnd && (
                <div className="now-line" style={{ top: msToY(now) }}>
                  <span>{fmtClock(now)}</span>
                </div>
              )}
            </div>
          </div>
        </div>

        {panel}
      </div>
    </div>
  );
});
