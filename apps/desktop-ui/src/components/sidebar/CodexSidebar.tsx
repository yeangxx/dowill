import type React from "react";
import { memo, useState } from "react";
import {
  ChevronRight,
  Folder,
  FolderOpen,
  MessageSquarePlus,
  PanelLeft,
  Plus,
  Settings,
  Trash2,
  X,
} from "lucide-react";
import { t } from "../../i18n";
import type { DesktopAppState, SessionSummary } from "../../types";
import type { ProjectRegistryEntry } from "../../projectRegistry";
import {
  normalizeProjectPath,
  cleanDisplayPath,
  sessionTitle,
  shortPath,
} from "../../utils";

export function CodexSidebar({
  app,
  projects,
  sessionsByPath,
  activeProjectPath,
  activeSessionId,
  sidebarExpanded,
  sidebarWidth,
  onToggleProject,
  onNewSessionForProject,
  onResume,
  onDeleteSession,
  onRemoveProject,
  onOpenFolderPicker,
  onSettings,
  onResizeStart,
  busy,
  draftTask,
}: {
  app?: DesktopAppState;
  projects: ProjectRegistryEntry[];
  sessionsByPath: Record<string, SessionSummary[]>;
  activeProjectPath: string;
  activeSessionId?: string;
  sidebarExpanded: Record<string, boolean>;
  sidebarWidth: number;
  onToggleProject: (path: string) => void;
  onNewSessionForProject: (projectPath: string) => void;
  onResume: (id: string) => void;
  onDeleteSession: (id: string) => void;
  onRemoveProject: (path: string) => void;
  onOpenFolderPicker: () => void;
  onSettings: () => void;
  onResizeStart: (e: React.MouseEvent) => void;
  busy: boolean;
  draftTask: boolean;
}) {
  // Resolve the active project to a clean display path from the registry.
  // The incoming activeProjectPath may be a raw backend path with a UNC prefix
  // or a previously-selected path. We normalise for comparison and return
  // the display path from the registry so the UI always shows a clean path.
  const registryKeys = new Map(
    projects.map((p) => [normalizeProjectPath(p.path), p.path]),
  );
  const backendRaw = app?.project_path ?? "";
  const backendKey = backendRaw ? normalizeProjectPath(backendRaw) : "";
  const incomingKey = activeProjectPath
    ? normalizeProjectPath(activeProjectPath)
    : "";
  // Prefer registry display path, then cleaned backend path.
  const activeProject =
    (registryKeys.get(incomingKey) ??
      registryKeys.get(backendKey) ??
      (backendKey ? cleanDisplayPath(backendRaw) : "")) ||
    projects[0]?.path ||
    "";
  // Build the project list from the registry only.
  // If the backend project is not already registered, add it (cleaned).
  const allProjectPaths =
    backendKey && !registryKeys.has(backendKey)
      ? [cleanDisplayPath(backendRaw), ...projects.map((p) => p.path)]
      : projects.map((p) => p.path);
  // Build a lookup from normalized key → sessions so that even if the
  // registry display path and sessionsByPath key were stored at different
  // times, the correct sessions are found.
  const sessionsByNormKey = new Map<string, SessionSummary[]>();
  for (const [key, sessions] of Object.entries(sessionsByPath)) {
    sessionsByNormKey.set(normalizeProjectPath(key), sessions);
  }
  const projectGroups = allProjectPaths.map((path) => {
    const norm = normalizeProjectPath(path);
    const sessions = (sessionsByNormKey.get(norm) ?? [])
      .map((session) => ({
        ...session,
        project_path: session.project_path || path,
      }))
      .sort((a, b) => b.updated_at.localeCompare(a.updated_at));
    return { path, sessions };
  });

  return (
    <aside
      className="app-sidebar"
      style={{ width: sidebarWidth }}
      aria-label="DoWill navigation"
    >
      <div className="sidebar-resize-handle" onMouseDown={onResizeStart} />

      <div className="brand-row">
        <span className="brand-mark" aria-hidden="true">
          <PanelLeft size={15} />
        </span>
        <strong>DoWill</strong>
        <span className="muted">{app?.app_version ?? "0.1.0"}</span>
        <span className="sr-only">DoWill {app?.app_version ?? "0.1.0"}</span>
      </div>

      <button
        type="button"
        className={draftTask ? "new-task active" : "new-task"}
        onClick={() => onNewSessionForProject(activeProject)}
        disabled={busy || !activeProject}
      >
        <MessageSquarePlus size={16} aria-hidden="true" />
        <span>+ {t("newTask")}</span>
      </button>

      <div className="sidebar-section-title">
        <FolderOpen size={13} aria-hidden="true" />
        <span>{t("projects")}</span>
      </div>

      <div className="sidebar-project-tree" aria-label={t("projects")}>
        {projectGroups.length === 0 ? (
          <div className="sidebar-empty">{t("openProject")}</div>
        ) : (
          projectGroups.map((project) => (
            <ProjectGroup
              key={project.path}
              projectPath={project.path}
              sessions={project.sessions}
              activeProjectPath={activeProject}
              activeSessionId={activeSessionId}
              expanded={sidebarExpanded[project.path] ?? true}
              busy={busy}
              draftTask={draftTask && activeProject === project.path}
              onToggleProject={onToggleProject}
              onNewSessionForProject={onNewSessionForProject}
              onResume={onResume}
              onDeleteSession={onDeleteSession}
              onRemoveProject={onRemoveProject}
            />
          ))
        )}
      </div>

      <div className="sidebar-footer">
        <button type="button" className="nav-item" onClick={onOpenFolderPicker}>
          <FolderOpen size={15} aria-hidden="true" />
          <span>{t("openProject")}</span>
        </button>
        <button type="button" className="nav-item" onClick={onSettings}>
          <Settings size={15} aria-hidden="true" />
          <span>{t("settings")}</span>
        </button>
      </div>
    </aside>
  );
}

const ProjectGroup = memo(function ProjectGroup2({
  projectPath,
  sessions,
  activeProjectPath,
  activeSessionId,
  expanded,
  busy,
  draftTask,
  onToggleProject,
  onNewSessionForProject,
  onResume,
  onDeleteSession,
  onRemoveProject,
}: {
  projectPath: string;
  sessions: SessionSummary[];
  activeProjectPath: string;
  activeSessionId?: string;
  expanded: boolean;
  busy: boolean;
  draftTask: boolean;
  onToggleProject: (path: string) => void;
  onNewSessionForProject: (projectPath: string) => void;
  onResume: (id: string) => void;
  onDeleteSession: (id: string) => void;
  onRemoveProject: (path: string) => void;
}) {
  const [confirmRemoveProject, setConfirmRemoveProject] = useState(false);
  const [deletingSessionId, setDeletingSessionId] = useState<string | null>(
    null,
  );
  const active = activeProjectPath === projectPath;
  const projectName = shortPath(projectPath);

  function handleRemoveProject() {
    if (confirmRemoveProject) {
      onRemoveProject(projectPath);
      setConfirmRemoveProject(false);
    } else {
      setConfirmRemoveProject(true);
    }
  }

  return (
    <section className="sidebar-project-group">
      <div className={`sidebar-project-header ${active ? "active" : ""}`}>
        <button
          type="button"
          className="sidebar-project-toggle"
          onClick={() => onToggleProject(projectPath)}
          disabled={busy}
          aria-expanded={expanded}
        >
          <ChevronRight
            className={`chevron ${expanded ? "open" : ""}`}
            size={14}
            aria-hidden="true"
          />
          <span className="project-name">
            <Folder size={14} aria-hidden="true" />
            <span>{projectName}</span>
            {active ? (
              <span className="project-active-dot" aria-hidden="true" />
            ) : null}
          </span>
          <span className="project-count">{sessions.length}</span>
        </button>
        <div className="sidebar-project-actions">
          <button
            type="button"
            className="sidebar-new-chat-btn"
            aria-label={`${t("newTask")} ${projectName}`}
            onClick={() => onNewSessionForProject(projectPath)}
            disabled={busy}
          >
            <Plus size={13} aria-hidden="true" />
          </button>
          {confirmRemoveProject ? (
            <button
              type="button"
              className="sidebar-action-btn danger"
              aria-label={t("confirmRemoveProject")}
              onClick={handleRemoveProject}
              disabled={busy}
            >
              <X size={13} aria-hidden="true" />
            </button>
          ) : (
            <button
              type="button"
              className="sidebar-action-btn"
              aria-label={t("removeProject")}
              onClick={() => setConfirmRemoveProject(true)}
              disabled={busy}
            >
              <Trash2 size={13} aria-hidden="true" />
            </button>
          )}
        </div>
      </div>
      <div className={`sidebar-session-list-wrapper ${expanded ? "open" : ""}`}>
        <div
          className={`sidebar-session-list ${expanded ? "open" : "collapsed"}`}
        >
          {draftTask ? (
            <div className="sidebar-draft-task">
              <MessageSquarePlus size={13} aria-hidden="true" />
              <span>{t("newTask")}</span>
            </div>
          ) : null}
          {sessions.length === 0 && !draftTask ? (
            <div className="sidebar-empty">{t("empty")}</div>
          ) : (
            sessions.map((session) => (
              <div
                key={session.id}
                className={`sidebar-session-row ${
                  activeSessionId === session.id ? "active" : ""
                }`}
              >
                <button
                  type="button"
                  className="sidebar-session-item"
                  onClick={() => onResume(session.id)}
                  disabled={busy}
                >
                  <span className="session-label">{sessionTitle(session)}</span>
                  <span className="session-meta">
                    {shortPath(session.project_path)} task ·{" "}
                    {session.message_count} msg · {session.total_tokens} tok
                  </span>
                </button>
                {deletingSessionId === session.id ? (
                  <div className="sidebar-delete-confirm">
                    <button
                      type="button"
                      className="sidebar-action-btn danger"
                      onClick={() => {
                        onDeleteSession(session.id);
                        setDeletingSessionId(null);
                      }}
                      disabled={busy}
                    >
                      <Trash2 size={12} aria-hidden="true" />
                    </button>
                    <button
                      type="button"
                      className="sidebar-action-btn"
                      onClick={() => setDeletingSessionId(null)}
                    >
                      <X size={12} aria-hidden="true" />
                    </button>
                  </div>
                ) : (
                  <button
                    type="button"
                    className="sidebar-session-delete"
                    aria-label={t("deleteSession")}
                    onClick={(e) => {
                      e.stopPropagation();
                      setDeletingSessionId(session.id);
                    }}
                    disabled={busy}
                  >
                    <Trash2 size={12} aria-hidden="true" />
                  </button>
                )}
              </div>
            ))
          )}
        </div>
      </div>
    </section>
  );
});
