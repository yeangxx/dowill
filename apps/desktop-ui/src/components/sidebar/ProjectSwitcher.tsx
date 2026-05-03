import { useEffect, useState } from "react";
import { X } from "lucide-react";
import { t } from "../../i18n";
import type { SessionSummary } from "../../types";
import type { ProjectRegistryEntry } from "../../projectRegistry";
import { normalizeProjectPath, shortPath } from "../../utils";

export function ProjectSwitcher({
  open,
  currentPath,
  projects,
  sessionsByPath,
  selectedProjectPath,
  busy,
  onClose,
  onOpen,
  onSelectProject,
}: {
  open: boolean;
  currentPath?: string;
  projects: ProjectRegistryEntry[];
  sessionsByPath: Record<string, SessionSummary[]>;
  selectedProjectPath: string;
  busy: boolean;
  onClose: () => void;
  onOpen: (path: string) => Promise<void>;
  onSelectProject: (path: string) => void;
}) {
  const [path, setPath] = useState(selectedProjectPath || currentPath || "");
  useEffect(() => {
    if (open) setPath(selectedProjectPath || currentPath || "");
  }, [currentPath, open, selectedProjectPath]);
  const sessionsByNormKey = new Map<string, SessionSummary[]>();
  for (const [key, sessions] of Object.entries(sessionsByPath)) {
    sessionsByNormKey.set(normalizeProjectPath(key), sessions);
  }
  function getSessionCount(projectPath: string): number {
    const norm = normalizeProjectPath(projectPath);
    return sessionsByNormKey.get(norm)?.length ?? 0;
  }
  if (!open) return null;
  async function submit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    await onOpen(path);
  }
  return (
    <div
      className="project-switcher"
      role="dialog"
      aria-label={t("openProject")}
    >
      <form onSubmit={submit}>
        <div className="project-switcher-header">
          <strong>{t("addProject")}</strong>
          <button
            type="button"
            className="icon-command"
            onClick={onClose}
            aria-label={t("close")}
          >
            <X size={15} aria-hidden="true" />
          </button>
        </div>
        <label className="field">
          <span>{t("projectPath")}</span>
          <input
            value={path}
            onChange={(event) => setPath(event.target.value)}
            placeholder={currentPath ?? t("projectPath")}
          />
        </label>
        <button
          type="submit"
          className="command"
          disabled={busy || path.trim().length === 0}
        >
          {t("addProject")}
        </button>
      </form>
      <div className="recent-projects">
        <div className="section-title">{t("recentProjects")}</div>
        {projects.map((project) => (
          <button
            key={project.path}
            type="button"
            className={
              normalizeProjectPath(selectedProjectPath) ===
              normalizeProjectPath(project.path)
                ? "item selected"
                : "item"
            }
            disabled={busy}
            onClick={() => {
              onSelectProject(project.path);
              onClose();
            }}
          >
            <span className="item-title">{shortPath(project.path)}</span>
            <span className="item-meta">{project.path}</span>
            <span className="item-meta">
              {getSessionCount(project.path)} {t("sessions")}
            </span>
          </button>
        ))}
      </div>
    </div>
  );
}
