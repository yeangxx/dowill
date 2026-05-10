import type React from "react";
import { memo, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  ChevronRight,
  Folder,
  FolderOpen,
  MessageSquarePlus,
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
import { Button, IconButton } from "../ui";

export function CodexSidebar({
  app,
  projects,
  hiddenProjectKeys,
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
  hiddenProjectKeys: ReadonlySet<string>;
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
  const visibleProjects = projects.filter(
    (project) => !hiddenProjectKeys.has(normalizeProjectPath(project.path)),
  );
  const registryKeys = new Map(
    visibleProjects.map((p) => [normalizeProjectPath(p.path), p.path]),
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
    visibleProjects[0]?.path ||
    "";
  // Include the backend project as an implicit current group unless the user
  // explicitly removed it from the sidebar in this window.
  const allProjectPaths =
    backendKey &&
    !registryKeys.has(backendKey) &&
    !hiddenProjectKeys.has(backendKey)
      ? [cleanDisplayPath(backendRaw), ...visibleProjects.map((p) => p.path)]
      : visibleProjects.map((p) => p.path);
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
        <Button
          type="button"
          variant="ghost"
          align="start"
          fullWidth
          className="nav-item"
          onClick={onOpenFolderPicker}
        >
          <FolderOpen size={15} aria-hidden="true" />
          <span>{t("openProject")}</span>
        </Button>
        <Button
          type="button"
          variant="ghost"
          align="start"
          fullWidth
          className="nav-item"
          onClick={onSettings}
        >
          <Settings size={15} aria-hidden="true" />
          <span>{t("settings")}</span>
        </Button>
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
        <Button
          type="button"
          variant="ghost"
          align="between"
          fullWidth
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
        </Button>
        <div className="sidebar-project-actions">
          <IconButton
            type="button"
            size="sm"
            className="sidebar-new-chat-btn"
            aria-label={`${t("newTask")} ${projectName}`}
            onClick={() => onNewSessionForProject(projectPath)}
            disabled={busy}
          >
            <Plus size={13} aria-hidden="true" />
          </IconButton>
          {confirmRemoveProject ? (
            <IconButton
              type="button"
              size="sm"
              variant="danger"
              className="sidebar-action-btn danger"
              aria-label={t("confirmRemoveProject")}
              onClick={handleRemoveProject}
              disabled={busy}
            >
              <X size={13} aria-hidden="true" />
            </IconButton>
          ) : (
            <IconButton
              type="button"
              size="sm"
              className="sidebar-action-btn"
              aria-label={t("removeProject")}
              onClick={() => setConfirmRemoveProject(true)}
              disabled={busy}
            >
              <Trash2 size={13} aria-hidden="true" />
            </IconButton>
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
            sessions.map((session) => {
              const runStatus = sessionRunStatuses[session.id];
              return (
              <div
                key={session.id}
                className={`sidebar-session-row ${
                  activeSessionId === session.id ? "active" : ""
                }`}
              >
                <Button
                  type="button"
                  variant="ghost"
                  align="start"
                  fullWidth
                  className="sidebar-session-item"
                  onClick={() => onResume(session.id)}
                  disabled={busy}
                >
                  <SessionActivityIndicator status={runStatus} />
                  <span className="session-label-row">
                    <span className="session-label">{sessionTitle(session)}</span>
                    <SessionBlockedStatus status={runStatus} />
                  </span>
                </Button>
                {deletingSessionId === session.id ? (
                  <div className="sidebar-delete-confirm">
                    <IconButton
                      type="button"
                      size="sm"
                      variant="danger"
                      className="sidebar-action-btn danger"
                      onClick={() => {
                        onDeleteSession(session.id);
                        setDeletingSessionId(null);
                      }}
                      disabled={busy}
                    >
                      <Trash2 size={12} aria-hidden="true" />
                    </IconButton>
                    <IconButton
                      type="button"
                      size="sm"
                      className="sidebar-action-btn"
                      onClick={() => setDeletingSessionId(null)}
                    >
                      <X size={12} aria-hidden="true" />
                    </IconButton>
                  </div>
                ) : (
                  <IconButton
                    type="button"
                    size="sm"
                    className="sidebar-session-delete"
                    aria-label={t("deleteSession")}
                    onClick={(e) => {
                      e.stopPropagation();
                      setDeletingSessionId(session.id);
                    }}
                    disabled={busy}
                  >
                    <Trash2 size={12} aria-hidden="true" />
                  </IconButton>
                )}
                <SessionPermissionFlyout
                  items={backgroundPermissionsBySession[session.id] ?? []}
                  onRespond={onRespondPermission}
                  onResume={onResume}
                />
              </div>
              );
            })
          )}
        </div>
      </div>
    </section>
  );
});

function SessionActivityIndicator({ status }: { status?: AgentRunStatus }) {
  if (status !== "running" && status !== "planning") return null;
  const label = t("running");
  return (
    <span
      className="session-activity-indicator"
      role="status"
      aria-label={label}
      title={label}
    >
      {Array.from({ length: 6 }, (_, index) => (
        <span
          key={index}
          className="session-activity-dot"
          aria-hidden="true"
          style={{ "--dot-index": index } as React.CSSProperties}
        />
      ))}
    </span>
  );
}

function SessionBlockedStatus({ status }: { status?: AgentRunStatus }) {
  if (status !== "blocked") return null;
  const label = t("blocked");
  return (
    <span className="session-run-status blocked" title={label}>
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
          <Button
            type="button"
            variant="ghost"
            align="start"
            fullWidth
            className="permission-card-main"
            onClick={() => item.sessionId && onResume(item.sessionId)}
          >
            <span className="permission-card-kicker">{t("agentWaitingPermission")}</span>
            <strong>{item.review?.action || item.sessionTitle}</strong>
            <small>{item.review?.affected || shortPath(item.projectPath)}</small>
          </Button>
          <div className="permission-card-actions">
            <Button
              type="button"
              variant="secondary"
              size="sm"
              className="permission-card-btn"
              onClick={() => item.sessionId && onResume(item.sessionId)}
            >
              {t("session")}
            </Button>
            <Button
              type="button"
              variant="danger"
              size="sm"
              className="permission-card-btn"
              onClick={() => onRespond(item.requestId, false, false)}
            >
              {t("deny")}
            </Button>
            <Button
              type="button"
              variant="primary"
              size="sm"
              className="permission-card-btn primary"
              onClick={() => onRespond(item.requestId, true, false)}
            >
              {t("allow")}
            </Button>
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
