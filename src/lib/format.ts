export const MINUTE_MS = 60 * 1000;
export const HOUR_MS = 60 * MINUTE_MS;
export const DAY_MS = 24 * HOUR_MS;

/** Local midnight of the given date. */
export function startOfDay(d: Date): Date {
  const x = new Date(d);
  x.setHours(0, 0, 0, 0);
  return x;
}

/** Next local midnight (DST-safe, unlike adding 24 h). */
export function nextDay(d: Date): Date {
  const x = startOfDay(d);
  x.setDate(x.getDate() + 1);
  return x;
}

export function prevDay(d: Date): Date {
  const x = startOfDay(d);
  x.setDate(x.getDate() - 1);
  return x;
}

export function isToday(d: Date): boolean {
  return startOfDay(d).getTime() === startOfDay(new Date()).getTime();
}

/** "2h 08m", "45m", "30s". */
export function fmtDuration(ms: number): string {
  const s = Math.round(ms / 1000);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  if (h > 0) return `${h}h ${String(m).padStart(2, "0")}m`;
  if (m > 0) return `${m}m`;
  return `${s}s`;
}

/** "14:02". */
export function fmtClock(ms: number): string {
  return new Date(ms).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
}

/** "14:02:31". */
export function fmtClockSeconds(ms: number): string {
  return new Date(ms).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

/** "Sunday 13 December". */
export function fmtDay(d: Date): string {
  return d.toLocaleDateString("en-GB", { weekday: "long", day: "numeric", month: "long" });
}

/** "Mon 14". */
export function fmtShortDay(ms: number): string {
  return new Date(ms).toLocaleDateString("en-GB", { weekday: "short", day: "numeric" });
}

/** "14 Dec". */
export function fmtDate(ms: number): string {
  return new Date(ms).toLocaleDateString("en-GB", { day: "numeric", month: "short" });
}

/** "2026-12-14" (for <input type="date">), local time. */
export function toDateInput(d: Date): string {
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

/** Local midnight of a "2026-12-14" date input. */
export function fromDateInput(v: string): Date {
  const [y, m, d] = v.split("-").map(Number);
  return new Date(y, m - 1, d);
}

/** "14:30" on `day` → ms. */
export function timeOnDay(day: Date, hhmm: string): number {
  const [h, m] = hhmm.split(":").map(Number);
  return new Date(day).setHours(h, m, 0, 0);
}

/** How much of the tracked time has a label. Percent is null without tracked time. */
export function coverage(t: { active_ms: number; unlabeled_ms: number }): { labeledMs: number; percent: number | null } {
  const labeledMs = t.active_ms - t.unlabeled_ms;
  return { labeledMs, percent: t.active_ms > 0 ? Math.round((labeledMs / t.active_ms) * 100) : null };
}

/** Local midnights from `first` to the day after `last` (N days → N+1 bounds). */
export function dayBounds(first: Date, last: Date): number[] {
  const out: number[] = [];
  let d = startOfDay(first);
  const end = nextDay(last).getTime();
  while (d.getTime() <= end) {
    out.push(d.getTime());
    d = nextDay(d);
  }
  return out;
}

/** Run `fn` every `ms`, but not while the window is hidden (saves battery). */
export function everyWhileVisible(fn: () => void, ms: number): () => void {
  const t = setInterval(() => {
    if (!document.hidden) fn();
  }, ms);
  const onShow = () => {
    if (!document.hidden) fn();
  };
  document.addEventListener("visibilitychange", onShow);
  return () => {
    clearInterval(t);
    document.removeEventListener("visibilitychange", onShow);
  };
}
