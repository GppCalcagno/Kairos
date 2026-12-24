// Start and end of the selected range, editable: the keyboard way to do what
// dragging on the timeline does.
import { useState } from "react";
import { fmtClock, nextDay, timeOnDay } from "../lib/format";

type Props = { day: Date; from: number; to: number; onChange: (from: number, to: number) => void };

export function RangeFields({ day, from, to, onChange }: Props) {
  // Only what was typed: the rest keeps following the (possibly growing) session.
  const [typed, setTyped] = useState<{ from?: string; to?: string }>({});

  // Applied when leaving the two fields or with Enter, not at every key: both can be
  // changed first. An impossible range goes back to the current one.
  const apply = () => {
    const changed = (value: string | undefined, current: number) => !!value && value !== fmtClock(current);
    const a = changed(typed.from, from) ? timeOnDay(day, typed.from!) : from;
    let b = changed(typed.to, to) ? timeOnDay(day, typed.to!) : to;
    if (typed.to === "00:00") b = nextDay(day).getTime(); // midnight = the end of the day
    setTyped({});
    if (b > a && (a !== from || b !== to)) onChange(a, b);
  };

  return (
    <div
      className="range-fields"
      onBlur={(e) => !e.currentTarget.contains(e.relatedTarget) && apply()}
      onKeyDown={(e) => e.key === "Enter" && apply()}
    >
      <input
        type="time"
        aria-label="From"
        value={typed.from ?? fmtClock(from)}
        onChange={(e) => setTyped({ ...typed, from: e.target.value })}
      />
      –
      <input
        type="time"
        aria-label="To"
        value={typed.to ?? fmtClock(to)}
        onChange={(e) => setTyped({ ...typed, to: e.target.value })}
      />
    </div>
  );
}
