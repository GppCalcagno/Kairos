// Right-hand panel: "what did I do in this time slot" (CLAUDE.md §4).
import type { ReactNode, Ref } from "react";
import type { Summary, SummaryItem } from "../lib/api";
import { fmtClock, fmtDuration } from "../lib/format";

type Props = {
  /** "Whole day", "Selected session"… */
  label: string;
  /** null = not known (still loading, or a form that has no summary). */
  summary: Summary | null;
  /** Shown instead of the first–last activity: the editable range of a selection. */
  range?: ReactNode;
  /** "Unlabeled", "Partly labeled"… */
  badge?: string;
  onClose: () => void;
  /** The whole-day panel can only be closed in small windows, where it covers the timeline. */
  closeOnlyWhenNarrow?: boolean;
  /** Extra note under the numbers. */
  note?: ReactNode;
  /** Label editor / add-activity form: stays in view at the bottom while the rest scrolls. */
  children?: ReactNode;
  ref?: Ref<HTMLElement>;
};

export function SummaryPanel({ label, summary, range, badge, onClose, closeOnlyWhenNarrow, note, children, ref }: Props) {
  return (
    // tabIndex -1: receives the focus when opened with the keyboard.
    <aside className="panel" aria-label={label} ref={ref} tabIndex={-1}>
      <div className="panel-head">
        <div className="eyebrow">
          {label}
          <button className={`close ${closeOnlyWhenNarrow ? "only-narrow" : ""}`} tabIndex={0} onClick={onClose} aria-label="Close">
            ✕
          </button>
        </div>
        {range ??
          (summary && summary.first_ms !== null && summary.last_ms !== null && (
            <h3>
              {fmtClock(summary.first_ms)} – {fmtClock(summary.last_ms)}
            </h3>
          ))}
        {summary && (
          <div className="meta">
            <strong>{fmtDuration(summary.active_ms)}</strong> active
            {summary.switches > 0 && <> · {summary.switches} app switches</>}
            {badge && <span className="tag">{badge}</span>}
          </div>
        )}
        {summary?.headline && !range && (
          <p className="headline">
            Mostly <span>{summary.headline}</span>
          </p>
        )}
        {note}
      </div>

      {summary && (
        <div>
          <div className="section-title">What you did</div>
          {summary.apps.length > 0 ? <SummaryTree summary={summary} /> : <p className="empty">No activity recorded here.</p>}
        </div>
      )}

      {children && <div className="panel-foot">{children}</div>}
    </aside>
  );
}

/** Apps, and under browsers/editors their sites/workspaces, with proportional bars. */
export function SummaryTree({ summary }: { summary: Summary }) {
  return (
    <ul className="tree">
      {summary.apps.map((app) => (
        <li key={app.name}>
          <Row item={app} total={summary.active_ms} strong />
          {app.children.length > 0 && (
            <ul>
              {app.children.map((c) => (
                <li key={c.name}>
                  <Row item={c} total={summary.active_ms} />
                </li>
              ))}
            </ul>
          )}
        </li>
      ))}
    </ul>
  );
}

function Row({ item, total, strong }: { item: SummaryItem; total: number; strong?: boolean }) {
  const share = total > 0 ? item.ms / total : 0;
  const muted = item.name === "other" || item.name === "other apps";
  return (
    <div className={`row ${strong ? "strong" : ""} ${muted ? "muted" : ""}`}>
      <span className="name">{item.name}</span>
      <span className="dur">{fmtDuration(item.ms)}</span>
      <span className="bar">
        <span style={{ width: `${Math.max(2, share * 100)}%` }} />
      </span>
    </div>
  );
}
