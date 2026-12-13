// Right-hand panel: "what did I do in this time slot" (CLAUDE.md §4).
import type { Summary, SummaryItem } from "../lib/api";
import { fmtClock, fmtDuration } from "../lib/format";

type Props = {
  /** "Today", "Session", "Selection"… */
  label: string;
  summary: Summary | null;
  /** True for a whole day: show the first–last activity instead of 00:00–00:00. */
  wholeRange?: boolean;
  onClear?: () => void;
};

const spanFrom = (s: Summary, whole?: boolean) => (whole && s.first_ms !== null ? s.first_ms : s.start_ms);
const spanTo = (s: Summary, whole?: boolean) => (whole && s.last_ms !== null ? s.last_ms : s.end_ms);

export function SummaryPanel({ label, summary, wholeRange, onClear }: Props) {
  return (
    <aside className="panel">
      <div className="panel-head">
        <div className="eyebrow">
          {label}
          {onClear && (
            <button className="link" onClick={onClear} title="Back to the whole day">
              Clear
            </button>
          )}
        </div>
        {summary && (
          <>
            <h3>
              {/* Whole day → first to last activity; selection → the selected range. */}
              {fmtClock(spanFrom(summary, wholeRange))} – {fmtClock(spanTo(summary, wholeRange))}
            </h3>
            <div className="meta">
              <strong>{fmtDuration(summary.active_ms)}</strong> active
              {summary.switches > 0 && <> · {summary.switches} app switches</>}
            </div>
            {summary.headline && (
              <p className="headline">
                Mostly <span>{summary.headline}</span>
              </p>
            )}
          </>
        )}
      </div>

      {summary && summary.apps.length > 0 ? (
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
      ) : (
        <p className="empty">No activity recorded here.</p>
      )}

      <button className="primary" disabled title="Time entries come in the next step">
        Create entry
      </button>
    </aside>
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
