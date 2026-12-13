// Manual activity done away from the computer (meeting, call…). Secondary feature.
import { useState } from "react";
import { api, type Project } from "../lib/api";
import { LabelForm } from "./LabelEditor";

type Props = {
  day: Date;
  projects: Project[];
  onDone: () => void;
  onCancel: () => void;
};

/** "14:30" on `day` → ms. */
function timeOnDay(day: Date, hhmm: string): number {
  const [h, m] = hhmm.split(":").map(Number);
  const d = new Date(day);
  d.setHours(h, m, 0, 0);
  return d.getTime();
}

export function AddActivity({ day, projects, onDone, onCancel }: Props) {
  const [start, setStart] = useState("09:00");
  const [end, setEnd] = useState("10:00");

  return (
    <div className="labels">
      <div className="section-title">Add activity</div>
      <p className="hint">For time away from the computer: meetings, calls, workshops.</p>
      <LabelForm
        projects={projects}
        submitLabel="Add activity"
        onCancel={onCancel}
        onSave={async (projectId, description) => {
          const from = timeOnDay(day, start);
          const to = timeOnDay(day, end);
          if (to <= from) throw new Error("The end must be after the start.");
          await api.createLabel({ project_id: projectId, description, start_ms: from, end_ms: to, source: "manual" });
          onDone();
        }}
      >
        <div className="time-row">
          <label>
            From
            <input className="input" type="time" value={start} onChange={(e) => setStart(e.target.value)} required />
          </label>
          <label>
            To
            <input className="input" type="time" value={end} onChange={(e) => setEnd(e.target.value)} required />
          </label>
        </div>
      </LabelForm>
    </div>
  );
}
