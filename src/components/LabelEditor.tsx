// Labels (project + description) for a session, a selected range, or a manual activity.
import { useEffect, useState } from "react";
import { api, type Label, type LabelSource, type Project } from "../lib/api";
import { fmtClock } from "../lib/format";

export type LabelTarget = {
  from: number;
  to: number;
  /** The session is still going on: the label will follow it until it ends. */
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

export function LabelEditor({ target, labels, projects, onChanged }: Props) {
  // null = show the list; "new" = new label for the target; Label = editing it.
  const [editing, setEditing] = useState<Label | "new" | null>(labels.length ? null : "new");
  useEffect(() => setEditing(labels.length ? null : "new"), [target.from, target.to, labels.length]);

  const byId = new Map(projects.map((p) => [p.id, p]));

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
            onSave={async (project_id, description) => {
              await api.saveLabel({ ...l, end_ms: l.open ? null : l.end_ms, project_id, description });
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

      {editing === "new" ? (
        <LabelForm
          projects={projects}
          hint={target.open ? "This session is still going on: the label will follow it until it ends." : undefined}
          onCancel={labels.length ? () => setEditing(null) : undefined}
          onSave={async (project_id, description) => {
            await api.saveLabel({
              project_id,
              description,
              start_ms: target.from,
              end_ms: target.open ? null : target.to,
              source: target.source,
            });
            setEditing(null);
            onChanged();
          }}
        />
      ) : (
        editing === null && (
          <button className="link" onClick={() => setEditing("new")}>
            + Add another label
          </button>
        )
      )}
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
  onSave: (projectId: string | null, description: string | null) => Promise<void>;
  onCancel?: () => void;
};

export function LabelForm({ initial, projects, hint, children, submitLabel, onSave, onCancel }: FormProps) {
  const [projectId, setProjectId] = useState<string | null>(initial?.project_id ?? null);
  const [description, setDescription] = useState(initial?.description ?? "");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await onSave(projectId, description.trim() || null);
    } catch (err) {
      setError(String(err));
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
        placeholder="What were you doing? (optional)"
        value={description}
        onChange={(e) => setDescription(e.target.value)}
        autoFocus={!initial}
      />
      {hint && <p className="hint">{hint}</p>}
      {error && <p className="error">{error}</p>}
      <div className="form-actions">
        {onCancel && (
          <button type="button" onClick={onCancel}>
            Cancel
          </button>
        )}
        <button type="submit" className="primary" disabled={busy || (!projectId && !description.trim())}>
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
  const [category, setCategory] = useState("");
  const [created, setCreated] = useState<Project[]>([]);
  const all = [...projects, ...created.filter((c) => !projects.some((p) => p.id === c.id))];
  const current = all.find((p) => p.id === value);

  if (creating) {
    return (
      <div className="new-project">
        <input className="input" placeholder="Project name" value={name} onChange={(e) => setName(e.target.value)} autoFocus />
        <input
          className="input"
          placeholder="Category, e.g. Work (optional)"
          value={category}
          onChange={(e) => setCategory(e.target.value)}
        />
        <div className="form-actions">
          <button type="button" onClick={() => setCreating(false)}>
            Back
          </button>
          <button
            type="button"
            className="primary"
            disabled={!name.trim()}
            onClick={async () => {
              const p = await api.createProject(name, category.trim() || null);
              setCreated((c) => [...c, p]);
              onChange(p.id);
              setCreating(false);
              setName("");
              setCategory("");
            }}
          >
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
        <option value="">No project</option>
        {all.map((p) => (
          <option key={p.id} value={p.id}>
            {p.category ? `${p.name} (${p.category})` : p.name}
          </option>
        ))}
        <option value={NEW}>+ New project…</option>
      </select>
    </div>
  );
}
