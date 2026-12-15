// Editable project list: name, color, archive, delete (only when unused).
import { useCallback, useEffect, useState } from "react";
import { api, type Project } from "../lib/api";
import { useProjectTone } from "../lib/colors";

export function Projects() {
  const [projects, setProjects] = useState<Project[]>([]);
  const [colors, setColors] = useState<string[]>([]);
  const [newName, setNewName] = useState("");
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => api.projects().then(setProjects), []);
  useEffect(() => {
    load();
    api.projectColors().then(setColors);
  }, [load]);

  /** Runs an action, shows its error (if any), reloads the list. */
  const run = async (action: () => Promise<unknown>) => {
    try {
      setError(null);
      await action();
    } catch (err) {
      setError(String(err));
    }
    load();
  };

  const active = projects.filter((p) => !p.archived);
  const archived = projects.filter((p) => p.archived);

  return (
    <div className="projects-view">
      <section className="projects-card">
        <form
          className="new-project-row"
          onSubmit={(e) => {
            e.preventDefault();
            if (!newName.trim()) return;
            run(async () => {
              await api.createProject(newName);
              setNewName("");
            });
          }}
        >
          <input className="input" placeholder="New project name" value={newName} onChange={(e) => setNewName(e.target.value)} />
          <button type="submit" className="primary add-btn" disabled={!newName.trim()} title="Add project" aria-label="Add project">
            +
          </button>
        </form>
        {error && <p className="error">{error}</p>}

        <h2>Projects ({active.length})</h2>
        {active.length === 0 && <p className="hint">No projects yet. Add one above, then pick it when you label a session.</p>}
        {active.map((p) => (
          <ProjectRow key={p.id} project={p} colors={colors} run={run} />
        ))}

        {archived.length > 0 && (
          <>
            <h2>Archived ({archived.length})</h2>
            <p className="hint">Hidden when labeling; their labels stay as they are.</p>
            {archived.map((p) => (
              <ProjectRow key={p.id} project={p} colors={colors} run={run} />
            ))}
          </>
        )}
      </section>
    </div>
  );
}

function ProjectRow({
  project: p,
  colors,
  run,
}: {
  project: Project;
  colors: string[];
  run: (action: () => Promise<unknown>) => void;
}) {
  const [name, setName] = useState(p.name);
  const [picking, setPicking] = useState(false);
  const tone = useProjectTone();
  useEffect(() => setName(p.name), [p.name]);

  const saveName = () => {
    if (name.trim() && name.trim() !== p.name)
      run(() =>
        api.updateProject(p.id, name, p.color).catch((e) => {
          setName(p.name); // refused (e.g. name taken): show the real name again
          throw e;
        }),
      );
    else setName(p.name);
  };

  return (
    <div className={`project-row ${p.archived ? "archived" : ""}`}>
      <div className="color-cell">
        <button className="swatch-btn" style={{ background: tone(p.color) }} onClick={() => setPicking(!picking)} title="Change color" />
        {picking && (
          <div className="palette" onMouseLeave={() => setPicking(false)}>
            {colors.map((c) => (
              <button
                key={c}
                className={`swatch-btn ${c.toLowerCase() === p.color.toLowerCase() ? "on" : ""}`}
                style={{ background: tone(c) }}
                onClick={() => {
                  setPicking(false);
                  run(() => api.updateProject(p.id, p.name, c));
                }}
              />
            ))}
          </div>
        )}
      </div>
      <input
        className="input name-input"
        value={name}
        onChange={(e) => setName(e.target.value)}
        onBlur={saveName}
        onKeyDown={(e) => {
          if (e.key === "Enter") (e.target as HTMLInputElement).blur();
          if (e.key === "Escape") setName(p.name);
        }}
      />
      <span className="usage">{p.labels === 1 ? "1 label" : `${p.labels} labels`}</span>
      <button className="link" onClick={() => run(() => api.setProjectArchived(p.id, !p.archived))}>
        {p.archived ? "Unarchive" : "Archive"}
      </button>
      <button
        className="link danger"
        disabled={p.labels > 0}
        title={p.labels > 0 ? "Used by labels: archive it instead" : "Delete project"}
        onClick={() => run(() => api.deleteProject(p.id))}
      >
        Delete
      </button>
    </div>
  );
}
