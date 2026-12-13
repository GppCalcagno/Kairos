// Labels for a session or a selected range. One label per moment: a new label can
// only cover the free (unlabeled) part of the target. Every label has one project.
import { useEffect, useState } from "react";
import { api, type Label, type LabelSource, type Project } from "../lib/api";
import { MINUTE_MS, fmtClock } from "../lib/format";

export type LabelTarget = {
  from: number;
  to: number;
  /** The session is still going on: a label reaching its end will follow it. */
  open: boolean;
  source: LabelSource;
};

type Props = {
  target: LabelTarget;
  /** Labels overlapping the target. */
  labels: Label[];
  projects: Project[];
  onChanged: () => void;
};

/** Unlabeled parts of [from, to), at least one minute long. */
export function freeGaps(from: number, to: number, labels: Label[]): { from: number; to: number }[] {
  const taken = labels
    .map((l) => [Math.max(l.start_ms, from), Math.min(l.end_ms, to)] as const)
    .filter(([s, e]) => e > s)
    .sort((a, b) => a[0] - b[0]);
  const gaps = [];
  let cursor = from;
  for (const [s, e] of taken) {
    if (s > cursor) gaps.push({ from: cursor, to: s });
    cursor = Math.max(cursor, e);
  }
  if (cursor < to) gaps.push({ from: cursor, to });
  return gaps.filter((g) => g.to - g.from >= MINUTE_MS);
}

export function LabelEditor({ target, labels, projects, onChanged }: Props) {
  const gaps = freeGaps(target.from, target.to, labels);
  // The new label goes in the largest free part.
  const gap = gaps.reduce<(typeof gaps)[number] | null>((best, g) => (!best || g.to - g.from > best.to - best.from ? g : best), null);
  const followsSession = !!gap && target.open && gap.to === target.to;

  // null = list; "new" = new label; Label = editing it.
  const [editing, setEditing] = useState<Label | "new" | null>(labels.length ? null : "new");
  useEffect(() => setEditing(labels.length ? null : "new"), [target.from, target.to, labels.length]);

  const byId = new Map(projects.map((p) => [p.id, p]));
  const partial = !!gap && (gap.from !== target.from || gap.to !== target.to);

  return (
    <div className="labels">
      <div className="section-title">Label</div>
      {labels.map((l) =>
        editing !== null && editing !== "new" && editing.id === l.id ? (
          <LabelForm
            key={l.id}
            initial={l}
            projects={projects}
            onCancel={() => setEditing(null)}
            onSave={async (projectId, description) => {
              await api.updateLabel(l.id, projectId, description);
              setEditing(null);
              onChanged();
            }}
          />
        ) : (
          <div key={l.id} className="label-item">
            <span className="swatch" style={{ background: byId.get(l.project_id ?? "")?.color ?? "var(--faint)" }} />
            <div className="label-text">
              <div className="label-main">
                {[byId.get(l.project_id ?? "")?.name, l.description].filter(Boolean).join(" · ")}
              </div>
              <div className="label-sub">
                {fmtClock(l.start_ms)} – {l.open ? "ongoing" : fmtClock(l.end_ms)}
                {l.source === "manual" && " · manual"}
              </div>
            </div>
            {l.open && (
              <button
                className="link"
                title="Stop this label here, so the rest of the session can get another one"
                onClick={async () => {
                  await api.endLabelNow(l.id);
                  onChanged();
                }}
              >
                End now
              </button>
            )}
            <button className="link" onClick={() => setEditing(l)}>
              Edit
            </button>
            <button
              className="link danger"
              onClick={async () => {
                await api.deleteLabel(l.id);
                onChanged();
              }}
            >
              Remove
            </button>
          </div>
        ),
      )}

      {gap && editing === "new" && (
        <LabelForm
          projects={projects}
          hint={
            followsSession
              ? `From ${fmtClock(gap.from)}, following this session until it ends.`
              : partial
                ? `Only the free part: ${fmtClock(gap.from)} – ${fmtClock(gap.to)}.`
                : undefined
          }
          onCancel={labels.length ? () => setEditing(null) : undefined}
          onSave={async (projectId, description) => {
            await api.createLabel({
              project_id: projectId,
              description,
              start_ms: gap.from,
              end_ms: followsSession ? null : gap.to,
              source: target.source,
            });
            setEditing(null);
            onChanged();
          }}
        />
      )}
      {gap && editing === null && (
        <button className="link" onClick={() => setEditing("new")}>
          + Label the free part ({fmtClock(gap.from)} – {followsSession ? "now" : fmtClock(gap.to)})
        </button>
      )}
      {!gap && editing === null && labels.length > 0 && <p className="hint">This time is fully labeled.</p>}
    </div>
  );
}

type FormProps = {
  initial?: Label;
  projects: Project[];
  hint?: string;
  /** Extra fields shown above project/description (e.g. times for a manual activity). */
  children?: React.ReactNode;
  submitLabel?: string;
  onSave: (projectId: string, description: string | null) => Promise<void>;
  onCancel?: () => void;
};

export function LabelForm({ initial, projects, hint, children, submitLabel, onSave, onCancel }: FormProps) {
  const [projectId, setProjectId] = useState<string | null>(initial?.project_id ?? null);
  const [description, setDescription] = useState(initial?.description ?? "");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!projectId) return;
    setBusy(true);
    setError(null);
    try {
      await onSave(projectId, description.trim() || null);
    } catch (err) {
      setError(String(err).replace(/^Error: /, ""));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form className="label-form" onSubmit={submit}>
      {children}
      <ProjectPicker projects={projects} value={projectId} onChange={setProjectId} />
      <input
        className="input"
        placeholder="Description (optional)"
        value={description}
        onChange={(e) => setDescription(e.target.value)}
      />
      {hint && <p className="hint">{hint}</p>}
      {error && <p className="error">{error}</p>}
      <div className="form-actions">
        {onCancel && (
          <button type="button" onClick={onCancel}>
            Cancel
          </button>
        )}
        <button type="submit" className="primary" disabled={busy || !projectId}>
          {submitLabel ?? "Save label"}
        </button>
      </div>
    </form>
  );
}

const NEW = "__new__";

function ProjectPicker({
  projects,
  value,
  onChange,
}: {
  projects: Project[];
  value: string | null;
  onChange: (id: string | null) => void;
}) {
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [created, setCreated] = useState<Project[]>([]);
  const all = [...projects, ...created.filter((c) => !projects.some((p) => p.id === c.id))];
  // Archived projects are hidden, except the one already chosen (editing an old label).
  const options = all.filter((p) => !p.archived || p.id === value);
  const current = all.find((p) => p.id === value);

  if (creating) {
    const create = async () => {
      try {
        const p = await api.createProject(name);
        setCreated((c) => [...c, p]);
        onChange(p.id);
        setCreating(false);
        setName("");
        setError(null);
      } catch (err) {
        setError(String(err));
      }
    };
    return (
      <div className="new-project">
        <input
          className="input"
          placeholder="New project name"
          value={name}
          onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              if (name.trim()) create();
            }
          }}
          autoFocus
        />
        {error && <p className="error">{error}</p>}
        <div className="form-actions">
          <button type="button" onClick={() => setCreating(false)}>
            Back
          </button>
          <button type="button" className="primary" disabled={!name.trim()} onClick={create}>
            Create project
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="project-picker">
      <span className="swatch" style={{ background: current?.color ?? "var(--line)" }} />
      <select
        className="input"
        value={value ?? ""}
        onChange={(e) => {
          if (e.target.value === NEW) setCreating(true);
          else onChange(e.target.value || null);
        }}
      >
        <option value="" disabled>
          Choose a project…
        </option>
        {options.map((p) => (
          <option key={p.id} value={p.id}>
            {p.name}
          </option>
        ))}
        <option value={NEW}>+ New project…</option>
      </select>
    </div>
  );
}
