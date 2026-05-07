import type React from "react";
import { memo, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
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
import type {
  AgentRunStatus,
  DesktopAppState,
  GlobalPermissionNotice,
  SessionSummary,
} from "../../types";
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
  sessionRunStatuses,
  globalPendingPermissions,
  sidebarExpanded,
  sidebarWidth,
  onToggleProject,
  onNewSessionForProject,
  onResume,
  onRespondPermission,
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
  sessionRunStatuses: Record<string, AgentRunStatus>;
  globalPendingPermissions: GlobalPermissionNotice[];
  sidebarExpanded: Record<string, boolean>;
  sidebarWidth: number;
  onToggleProject: (path: string) => void;
  onNewSessionForProject: (projectPath: string) => void;
  onResume: (id: string) => void;
  onRespondPermission: (
    requestId: string,
    allow: boolean,
    alwaysAllowSession: boolean,
  ) => void;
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
  const backgroundPermissionsBySession = globalPendingPermissions.reduce<
    Record<string, GlobalPermissionNotice[]>
  >((acc, item) => {
    if (!item.sessionId || item.sessionId === activeSessionId) {
      return acc;
    }
    acc[item.sessionId] ??= [];
    acc[item.sessionId].push(item);
    return acc;
  }, {});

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
              sessionRunStatuses={sessionRunStatuses}
              backgroundPermissionsBySession={backgroundPermissionsBySession}
              expanded={sidebarExpanded[project.path] ?? true}
              busy={busy}
              draftTask={draftTask && activeProject === project.path}
              onToggleProject={onToggleProject}
              onNewSessionForProject={onNewSessionForProject}
              onResume={onResume}
              onRespondPermission={onRespondPermission}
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
  sessionRunStatuses,
  backgroundPermissionsBySession,
  expanded,
  busy,
  draftTask,
  onToggleProject,
  onNewSessionForProject,
  onResume,
  onRespondPermission,
  onDeleteSession,
  onRemoveProject,
}: {
  projectPath: string;
  sessions: SessionSummary[];
  activeProjectPath: string;
  activeSessionId?: string;
  sessionRunStatuses: Record<string, AgentRunStatus>;
  backgroundPermissionsBySession: Record<string, GlobalPermissionNotice[]>;
  expanded: boolean;
  busy: boolean;
  draftTask: boolean;
  onToggleProject: (path: string) => void;
  onNewSessionForProject: (projectPath: string) => void;
  onResume: (id: string) => void;
  onRespondPermission: (
    requestId: string,
    allow: boolean,
    alwaysAllowSession: boolean,
  ) => void;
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
                  <span className="session-label-row">
                    <span className="session-label">{sessionTitle(session)}</span>
                    <SessionStatus status={sessionRunStatuses[session.id]} />
                  </span>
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
                <SessionPermissionFlyout
                  items={backgroundPermissionsBySession[session.id] ?? []}
                  onRespond={onRespondPermission}
                  onResume={onResume}
                />
              </div>
            ))
          )}
        </div>
      </div>
    </section>
  );
});

function SessionStatus({ status }: { status?: AgentRunStatus }) {
  if (!status || status === "idle" || status === "complete") return null;
  const label =
    status === "blocked"
      ? t("blocked")
      : status === "running" || status === "planning"
        ? t("running")
        : status;
  return (
    <span className={`session-run-status ${status}`} title={label}>
      {label}
    </span>
  );
}

function SessionPermissionFlyout({
  items,
  onRespond,
  onResume,
}: {
  items: GlobalPermissionNotice[];
  onRespond: (
    requestId: string,
    allow: boolean,
    alwaysAllowSession: boolean,
  ) => void;
  onResume: (id: string) => void;
}) {
  const anchorRef = useRef<HTMLSpanElement | null>(null);
  const [style, setStyle] = useState<React.CSSProperties>();
  useLayoutEffect(() => {
    if (typeof window === "undefined") return undefined;
    const update = () => {
      const anchor = anchorRef.current;
      if (!anchor) return;
      const rect = anchor.getBoundingClientRect();
      setStyle({
        left: rect.right + 8,
        top: Math.min(Math.max(rect.top, 8), window.innerHeight - 156),
      });
    };
    update();
    window.addEventListener("resize", update);
    window.addEventListener("scroll", update, true);
    return () => {
      window.removeEventListener("resize", update);
      window.removeEventListener("scroll", update, true);
    };
  }, [items.length]);

  if (items.length === 0) return null;
  const flyout = (
    <div
      className="sidebar-session-permission-flyout sidebar-permission-inbox"
      aria-label={t("permission")}
      style={style}
    >
      {items.map((item) => (
        <div key={item.requestId} className="sidebar-permission-card">
          <button
            type="button"
            className="permission-card-main"
            onClick={() => item.sessionId && onResume(item.sessionId)}
          >
            <span>{t("agentWaitingPermission")}</span>
            <strong>{item.sessionTitle}</strong>
            <small>{item.review?.affected || shortPath(item.projectPath)}</small>
          </button>
          <div className="permission-card-actions">
            <button
              type="button"
              className="permission-card-btn"
              onClick={() => onRespond(item.requestId, false, false)}
            >
              {t("deny")}
            </button>
            <button
              type="button"
              className="permission-card-btn primary"
              onClick={() => onRespond(item.requestId, true, false)}
            >
              {t("allow")}
            </button>
          </div>
        </div>
      ))}
    </div>
  );
  return (
    <>
      <span className="sidebar-session-permission-anchor" ref={anchorRef} />
      {typeof document === "undefined"
        ? flyout
        : createPortal(flyout, document.body)}
    </>
  );
}
