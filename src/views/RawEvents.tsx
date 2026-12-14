// Raw activity events of a day: for checking that the tracker records the right things.
import { useEffect, useState } from "react";
import { api, type EventRow } from "../lib/api";
import { everyWhileVisible, fmtClockSeconds, fmtDuration, isToday, nextDay } from "../lib/format";

export function RawEvents({ day }: { day: Date }) {
  const [events, setEvents] = useState<EventRow[]>([]);
  const from = day.getTime();
  const to = nextDay(day).getTime();

  useEffect(() => {
    let alive = true;
    const load = () => api.events(from, to).then((e) => alive && setEvents(e));
    load();
    const stop = isToday(day) ? everyWhileVisible(load, 5000) : undefined;
    return () => {
      alive = false;
      stop?.();
    };
  }, [from, to, day]);

  return (
    <div className="raw-view">
      <section>
        <h2>{events.length} events</h2>
        <table className="events">
          <thead>
            <tr>
              <th>Start</th>
              <th>End</th>
              <th>Duration</th>
              <th>App</th>
              <th>Context</th>
              <th>Title / URL</th>
            </tr>
          </thead>
          <tbody>
            {[...events].reverse().map((e) => (
              <tr key={e.id}>
                <td>{fmtClockSeconds(e.start_ms)}</td>
                <td>{fmtClockSeconds(e.end_ms)}</td>
                <td className="num">{fmtDuration(e.end_ms - e.start_ms)}</td>
                <td>{e.app}</td>
                <td>{e.context ?? ""}</td>
                <td className="raw">
                  {e.title}
                  {e.url && <div className="url">{e.url}</div>}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    </div>
  );
}
