import type React from "react";
import {
  ChevronRight,
  Folder,
  FolderOpen,
  MessageSquarePlus,
  PanelLeft,
  Plus,
  Settings,
} from "lucide-react";
import { t } from "../../i18n";
import type { DesktopAppState, SessionSummary } from "../../types";
import type { ProjectRegistryEntry } from "../../projectRegistry";
import { sessionTitle, shortPath } from "../../utils";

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
  onOpenFolderPicker: () => void;
  onSettings: () => void;
  onResizeStart: (e: React.MouseEvent) => void;
  busy: boolean;
  draftTask: boolean;
}) {
  const activeProject =
    activeProjectPath || app?.project_path || projects[0]?.path || "";
  const projectPaths = [
    ...projects.map((project) => project.path),
    ...Object.keys(sessionsByPath),
    ...(app?.project_path ? [app.project_path] : []),
    ...(activeProject ? [activeProject] : []),
  ].filter(Boolean);
  const projectGroups = Array.from(new Set(projectPaths)).map((path) => ({
    path,
    sessions: (sessionsByPath[path] ?? [])
      .map((session) => ({
        ...session,
        project_path: session.project_path || path,
      }))
      .sort((a, b) => b.updated_at.localeCompare(a.updated_at)),
  }));

  return (
    <aside
      className="app-sidebar"
      style={{ width: sidebarWidth }}
      aria-label="OpenD navigation"
    >
      <div className="sidebar-resize-handle" onMouseDown={onResizeStart} />

      <div className="brand-row">
        <span className="brand-mark" aria-hidden="true">
          <PanelLeft size={15} />
        </span>
        <strong>OpenD</strong>
        <span className="muted">{app?.app_version ?? "0.1.0"}</span>
        <span className="sr-only">OpenD {app?.app_version ?? "0.1.0"}</span>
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

function ProjectGroup({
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
}) {
  const active = activeProjectPath === projectPath;
  const projectName = shortPath(projectPath);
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
        <button
          type="button"
          className="sidebar-new-chat-btn"
          aria-label={`${t("newTask")} ${projectName}`}
          onClick={() => onNewSessionForProject(projectPath)}
          disabled={busy}
        >
          <Plus size={13} aria-hidden="true" />
        </button>
      </div>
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
            <button
              key={session.id}
              type="button"
              className={`sidebar-session-item ${
                activeSessionId === session.id ? "active" : ""
              }`}
              onClick={() => onResume(session.id)}
              disabled={busy}
            >
              <span className="session-label">{sessionTitle(session)}</span>
              <span className="session-meta">
                {shortPath(session.project_path)} task ·{" "}
                {session.message_count} msg · {session.total_tokens} tok
              </span>
            </button>
          ))
        )}
      </div>
    </section>
  );
}
