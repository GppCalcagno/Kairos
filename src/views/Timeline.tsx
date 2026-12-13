// Day calendar: session blocks on a vertical timeline + summary panel.
// Click a session to see its summary; drag on the timeline to summarize any range.
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, type Session, type Summary } from "../lib/api";
import { SummaryPanel } from "../components/SummaryPanel";
import { HOUR_MS, MINUTE_MS, fmtClock, fmtDuration, isToday, nextDay } from "../lib/format";

const HOUR_PX = 56;
const SNAP_MS = 5 * MINUTE_MS;
const REFRESH_MS = 10_000;

type Selection =
  | { kind: "session"; from: number; to: number }
  | { kind: "range"; from: number; to: number }
  | null;

export function Timeline({ day }: { day: Date }) {
  const dayStart = day.getTime();
  const dayEnd = nextDay(day).getTime();
  const today = isToday(day);

  const [sessions, setSessions] = useState<Session[]>([]);
  const [daySummary, setDaySummary] = useState<Summary | null>(null);
  const [selection, setSelection] = useState<Selection>(null);
  const [selSummary, setSelSummary] = useState<Summary | null>(null);
  const [drag, setDrag] = useState<{ from: number; to: number } | null>(null);
  const [now, setNow] = useState(Date.now());
  const scrollRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLDivElement>(null);

  // Day data, refreshed while looking at today.
  useEffect(() => {
    let alive = true;
    const load = async () => {
      const [s, sum] = await Promise.all([api.sessions(dayStart, dayEnd), api.summary(dayStart, dayEnd)]);
      if (!alive) return;
      setSessions(s);
      setDaySummary(sum);
      setNow(Date.now());
    };
    load();
    const t = today ? setInterval(load, REFRESH_MS) : undefined;
    return () => {
      alive = false;
      if (t) clearInterval(t);
    };
  }, [dayStart, dayEnd, today]);

  // New day: drop the selection.
  useEffect(() => setSelection(null), [dayStart]);

  // Summary of the selected session or range (kept fresh like the day).
  useEffect(() => {
    if (!selection) {
      setSelSummary(null);
      return;
    }
    api.summary(selection.from, selection.to).then(setSelSummary);
  }, [selection, sessions]);

  // Scroll to the first activity (or 8:00) once per day. While the window is hidden
  // (app in the menu bar) there is no layout and scrolling does nothing, so it is
  // retried on each refresh and when the window becomes visible.
  const scrolledDay = useRef<number | null>(null);
  useLayoutEffect(() => {
    const tryScroll = () => {
      const el = scrollRef.current;
      if (!el || scrolledDay.current === dayStart || el.scrollHeight <= el.clientHeight) return;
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
  }, [dayStart, sessions]);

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

  const panelLabel = !selection ? (today ? "Today" : "Whole day") : selection.kind === "session" ? "Session" : "Selection";
  const highlight = drag ?? (selection?.kind === "range" ? selection : null);

  return (
    <div className="timeline-layout">
      <div className="timeline-scroll" ref={scrollRef}>
        <div className="timeline-head">
          <span />
          <span>Activity</span>
          <span>Entries</span>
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

            {highlight && (
              <div className="range" style={{ top: msToY(highlight.from), height: msToY(highlight.to) - msToY(highlight.from) }}>
                <span>
                  {fmtClock(highlight.from)} – {fmtClock(highlight.to)}
                </span>
              </div>
            )}

            {sessions.map((s) => {
              const top = msToY(s.start_ms);
              const height = Math.max(4, msToY(s.end_ms) - top);
              const selected = selection?.kind === "session" && selection.from === s.start_ms;
              return (
                <div
                  key={s.start_ms}
                  className={`session ${selected ? "selected" : ""}`}
                  style={{ top, height }}
                  title={`${fmtClock(s.start_ms)} – ${fmtClock(s.end_ms)} · ${s.summary.headline}`}
                  onMouseDown={(e) => {
                    e.stopPropagation();
                    setSelection(selected ? null : { kind: "session", from: s.start_ms, to: s.end_ms });
                  }}
                >
                  {height >= 30 && (
                    <>
                      <span className="session-title">{s.summary.headline || "Activity"}</span>
                      <span className="session-meta">{fmtDuration(s.summary.active_ms)}</span>
                    </>
                  )}
                </div>
              );
            })}

            {today && now >= dayStart && now < dayEnd && <div className="now-line" style={{ top: msToY(now) }} />}
          </div>
        </div>
      </div>

      <SummaryPanel
        label={panelLabel}
        summary={selection ? selSummary : daySummary}
        wholeRange={!selection}
        onClear={selection ? () => setSelection(null) : undefined}
      />
    </div>
  );
}
