import { t } from "./i18n";
import { formatError } from "./views";
import type {
  AuthorizationLevel,
  Checkpoint,
  DesktopAppState,
  ErrorDiagnostic,
  ErrorEnvelope,
  FileEntry,
  GitStatus,
  InspectorTab,
  PendingAttachment,
  RuntimeEvent,
  SessionMessage,
  SessionSnapshot,
  SessionSummary,
  TaskPlan,
  ThemeMode,
} from "./types";

const themeStorageKey = "opend.theme";

export interface GlobalPermissionInboxItem {
  requestId: string;
  sessionId?: string;
  event: RuntimeEvent;
}

export interface SessionWorkspaceState {
  messages: SessionMessage[];
  checkpoints: Checkpoint[];
  timeline: RuntimeEvent[];
  errorDiagnostic?: ErrorDiagnostic;
  plan?: TaskPlan;
  pendingPermission?: RuntimeEvent;
  composerDraft: string;
  pendingAttachments: PendingAttachment[];
  streamingText: string;
  runActive: boolean;
  currentDirectory: string;
  currentFile: string;
  fileContent: string;
  fileHash: string;
  diffText: string;
  error: string;
  activeInspectorTab: InspectorTab;
  files: FileEntry[];
  gitStatus?: GitStatus;
}

export interface WorkbenchState {
  app?: DesktopAppState;
  sessions: SessionSummary[];
  selectedSessionId?: string;
  selectedProjectPath: string;
  sessionWorkspaces: Record<string, SessionWorkspaceState>;
  globalPendingPermissions: GlobalPermissionInboxItem[];
  theme: ThemeMode;
  busy: boolean;
}

export type WorkbenchAction =
  | {
      type: "bootstrap";
      app: DesktopAppState;
      snapshot?: SessionSnapshot;
      sessions: SessionSummary[];
      files: FileEntry[];
    }
  | { type: "set_app"; app: DesktopAppState }
  | { type: "set_sessions"; sessions: SessionSummary[] }
  | {
      type: "set_selected_session";
      sessionId?: string;
      projectPath?: string;
    }
  | {
      type: "set_files";
      sessionId?: string;
      files: FileEntry[];
      currentDirectory: string;
    }
  | { type: "set_snapshot"; snapshot: SessionSnapshot }
  | {
      type: "set_error_diagnostic";
      sessionId?: string;
      errorDiagnostic?: ErrorDiagnostic;
    }
  | {
      type: "set_file";
      sessionId?: string;
      path: string;
      content: string;
      hash: string;
    }
  | { type: "clear_review_state"; sessionId?: string }
  | { type: "set_diff"; sessionId?: string; diffText: string }
  | { type: "set_inspector_tab"; sessionId?: string; tab: InspectorTab }
  | { type: "set_theme"; theme: ThemeMode }
  | { type: "set_busy"; busy: boolean }
  | { type: "clear_error"; sessionId?: string }
  | { type: "set_error"; sessionId?: string; error: unknown }
  | { type: "runtime_event"; event: RuntimeEvent }
  | { type: "clear_permission"; sessionId?: string }
  | { type: "set_git_status"; sessionId?: string; gitStatus: GitStatus }
  | {
      type: "set_runtime_state";
      app: DesktopAppState;
      snapshot?: SessionSnapshot;
    }
  | { type: "set_composer"; sessionId?: string; value: string }
  | {
      type: "set_pending_attachments";
      sessionId?: string;
      attachments: PendingAttachment[];
    }
  | { type: "append_streaming_text"; sessionId?: string; text: string }
  | { type: "set_run_active"; sessionId?: string; active: boolean }
  | { type: "clear_transient_run_state"; sessionId?: string }
  | { type: "local_run_submitted"; sessionId: string; message: string };

export function createInitialState(theme = getInitialTheme()): WorkbenchState {
  return {
    sessions: [],
    selectedProjectPath: "",
    sessionWorkspaces: {},
    globalPendingPermissions: [],
    theme,
    busy: false,
  };
}

export function createEmptyWorkspace(): SessionWorkspaceState {
  return {
    messages: [],
    checkpoints: [],
    timeline: [],
    composerDraft: "",
    pendingAttachments: [],
    streamingText: "",
    runActive: false,
    currentDirectory: ".",
    currentFile: "",
    fileContent: "",
    fileHash: "",
    diffText: "",
    error: "",
    activeInspectorTab: "plan",
    files: [],
  };
}

function workspaceFor(
  state: WorkbenchState,
  sessionId?: string,
): SessionWorkspaceState | undefined {
  if (!sessionId) return undefined;
  return state.sessionWorkspaces[sessionId];
}

function ensureWorkspace(
  state: WorkbenchState,
  sessionId?: string,
): SessionWorkspaceState {
  if (!sessionId) {
    return createEmptyWorkspace();
  }
  return state.sessionWorkspaces[sessionId] ?? createEmptyWorkspace();
}

function assignWorkspace(
  state: WorkbenchState,
  sessionId: string | undefined,
  workspace: SessionWorkspaceState,
): WorkbenchState {
  if (!sessionId) {
    return state;
  }
  return {
    ...state,
    sessionWorkspaces: {
      ...state.sessionWorkspaces,
      [sessionId]: workspace,
    },
  };
}

function normalizeSessionId(
  state: WorkbenchState,
  sessionId?: string,
): string | undefined {
  return sessionId ?? state.selectedSessionId ?? state.app?.current_session_id;
}

function findUnresolvedPermission(
  events: RuntimeEvent[],
  authorizationLevel?: AuthorizationLevel,
): RuntimeEvent | undefined {
  if (authorizationLevel === "full") {
    return undefined;
  }
  const resolvedIds = new Set<string>(
    events
      .filter((e) => e.type === "permission_resolved")
      .map((e) => (e.payload as { request_id?: string }).request_id)
      .filter((id): id is string => typeof id === "string"),
  );
  let latestRunEnded = false;
  for (let i = events.length - 1; i >= 0; i--) {
    const e = events[i];
    if (isTerminalEvent(e)) {
      latestRunEnded = true;
      continue;
    }
    if (e.type === "permission_request") {
      if (latestRunEnded) {
        continue;
      }
      const id = (e.payload as { id?: string }).id;
      if (id && !resolvedIds.has(id)) {
        return e;
      }
    }
  }
  return undefined;
}

function isTerminalEvent(event: RuntimeEvent): boolean {
  return ["cancelled", "done", "error", "interrupted"].includes(event.type);
}

function permissionRequestId(event: RuntimeEvent): string | undefined {
  if (event.type === "permission_request") {
    return (event.payload as { id?: string }).id;
  }
  if (event.type === "permission_resolved") {
    return (event.payload as { request_id?: string }).request_id;
  }
  return undefined;
}

function upsertGlobalPermission(
  inbox: GlobalPermissionInboxItem[],
  event: RuntimeEvent,
): GlobalPermissionInboxItem[] {
  const requestId = permissionRequestId(event);
  if (!requestId) return inbox;
  const next = inbox.filter((item) => item.requestId !== requestId);
  if (event.type === "permission_request") {
    next.push({
      requestId,
      sessionId: event.session_id,
      event,
    });
  }
  return next;
}

function workspaceFromSnapshot(
  existing: SessionWorkspaceState,
  snapshot: SessionSnapshot,
  authorizationLevel?: AuthorizationLevel,
): SessionWorkspaceState {
  const timeline = mergeLocalRunEvents(existing.timeline, snapshot.events);
  return {
    ...existing,
    messages: snapshot.messages,
    checkpoints: snapshot.checkpoints,
    timeline,
    plan: snapshot.plan,
    pendingPermission: findUnresolvedPermission(
      timeline,
      authorizationLevel,
    ),
    error: "",
    errorDiagnostic: undefined,
  };
}

function mergeLocalRunEvents(
  existing: RuntimeEvent[],
  snapshotEvents: RuntimeEvent[],
): RuntimeEvent[] {
  const hasBackendRunEvent = snapshotEvents.some(isBackendRunLifecycleEvent);
  const localEvents = existing.filter(
    (event) =>
      event.type === "agent_status" &&
      (event.payload as { source?: string }).source === "frontend" &&
      !hasBackendRunEvent,
  );
  return mergeTimelineEvents([...localEvents, ...snapshotEvents]).slice(-200);
}

function isBackendRunLifecycleEvent(event: RuntimeEvent): boolean {
  if (
    event.type === "run_started" ||
    event.type === "done" ||
    event.type === "error" ||
    event.type === "interrupted" ||
    event.type === "cancelled"
  ) {
    return true;
  }
  return (
    event.type === "agent_status" &&
    (event.payload as { source?: string }).source !== "frontend"
  );
}

function mergeTimelineEvents(events: RuntimeEvent[]): RuntimeEvent[] {
  const seen = new Set<string>();
  const merged: RuntimeEvent[] = [];
  for (const event of events) {
    const key = eventIdentity(event);
    if (seen.has(key)) continue;
    seen.add(key);
    merged.push(event);
  }
  return merged;
}

function eventIdentity(event: RuntimeEvent): string {
  if (event.id) return `id:${event.id}`;
  const runId =
    (event.payload as { run_id?: string }).run_id ??
    (event.payload as { runId?: string }).runId ??
    "no-run";
  return [
    event.session_id ?? "no-session",
    runId,
    event.sequence ?? "no-seq",
    event.type,
    (event.payload as { source?: string }).source ?? "",
    (event.payload as { stage?: string }).stage ?? "",
  ].join(":");
}

export function workbenchReducer(
  state: WorkbenchState,
  action: WorkbenchAction,
): WorkbenchState {
  switch (action.type) {
    case "bootstrap": {
      let next: WorkbenchState = {
        ...state,
        app: action.app,
        sessions: action.sessions,
        selectedSessionId:
          action.snapshot?.session_id ?? action.app.current_session_id,
        selectedProjectPath:
          state.selectedProjectPath || action.app.project_path || "",
      };
      if (action.snapshot?.session_id) {
        next = assignWorkspace(
          next,
          action.snapshot.session_id,
          workspaceFromSnapshot(
            ensureWorkspace(next, action.snapshot.session_id),
            action.snapshot,
            action.app.authorization_level,
          ),
        );
      }
      const selectedSessionId = normalizeSessionId(next);
      if (selectedSessionId) {
        next = assignWorkspace(next, selectedSessionId, {
          ...ensureWorkspace(next, selectedSessionId),
          files: action.files,
        });
      }
      return next;
    }
    case "set_app":
      return {
        ...state,
        app: action.app,
        selectedSessionId:
          state.selectedSessionId ?? action.app.current_session_id,
      };
    case "set_sessions":
      return { ...state, sessions: action.sessions };
    case "set_selected_session":
      return {
        ...state,
        selectedSessionId: action.sessionId,
        selectedProjectPath:
          action.projectPath ?? state.selectedProjectPath ?? "",
      };
    case "set_files": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        files: action.files,
        currentDirectory: action.currentDirectory,
      });
    }
    case "set_snapshot": {
      const sessionId = action.snapshot.session_id;
      if (!sessionId) {
        return state;
      }
      const next = assignWorkspace(state, sessionId, workspaceFromSnapshot(
        ensureWorkspace(state, sessionId),
        action.snapshot,
        state.app?.authorization_level,
      ));
      return {
        ...next,
        globalPendingPermissions: action.snapshot.events.reduce(
          (inbox, event) => upsertGlobalPermission(inbox, event),
          next.globalPendingPermissions.filter(
            (item) => item.sessionId !== sessionId,
          ),
        ),
      };
    }
    case "set_error_diagnostic": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        errorDiagnostic: action.errorDiagnostic,
      });
    }
    case "set_file": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        currentFile: action.path,
        fileContent: action.content,
        fileHash: action.hash,
        diffText: "",
      });
    }
    case "clear_review_state": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        currentDirectory: ".",
        currentFile: "",
        fileContent: "",
        fileHash: "",
        diffText: "",
        activeInspectorTab: "plan",
      });
    }
    case "set_diff": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        diffText: action.diffText,
      });
    }
    case "set_inspector_tab": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        activeInspectorTab: action.tab,
      });
    }
    case "set_theme":
      return { ...state, theme: action.theme };
    case "set_busy":
      return { ...state, busy: action.busy };
    case "clear_error": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        error: "",
        errorDiagnostic: undefined,
      });
    }
    case "set_error": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        error: formatError(action.error),
        errorDiagnostic: undefined,
      });
    }
    case "runtime_event": {
      const sessionId = normalizeSessionId(state, action.event.session_id);
      if (!sessionId) {
        return state;
      }
      const next = applyRuntimeEvent(
        ensureWorkspace(state, sessionId),
        action.event,
        state.app?.authorization_level,
      );
      return {
        ...assignWorkspace(state, sessionId, next),
        globalPendingPermissions: upsertGlobalPermission(
          state.globalPendingPermissions,
          action.event,
        ),
      };
    }
    case "clear_permission": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return {
        ...assignWorkspace(state, sessionId, {
          ...ensureWorkspace(state, sessionId),
          pendingPermission: undefined,
        }),
        globalPendingPermissions: state.globalPendingPermissions.filter(
          (item) => item.sessionId !== sessionId,
        ),
      };
    }
    case "set_git_status": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        gitStatus: action.gitStatus,
      });
    }
    case "set_runtime_state": {
      let next: WorkbenchState = {
        ...state,
        app: action.app,
        selectedSessionId:
          state.selectedSessionId ?? action.app.current_session_id,
      };
      if (action.snapshot?.session_id) {
        next = assignWorkspace(
          next,
          action.snapshot.session_id,
          workspaceFromSnapshot(
            ensureWorkspace(next, action.snapshot.session_id),
            action.snapshot,
            action.app.authorization_level,
          ),
        );
      }
      return next;
    }
    case "set_composer": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        composerDraft: action.value,
      });
    }
    case "set_pending_attachments": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        pendingAttachments: action.attachments,
      });
    }
    case "append_streaming_text": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        streamingText:
          ensureWorkspace(state, sessionId).streamingText + action.text,
      });
    }
    case "set_run_active": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        runActive: action.active,
      });
    }
    case "clear_transient_run_state": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        streamingText: "",
        runActive: false,
      });
    }
    case "local_run_submitted": {
      const submitted = localAgentStatusEvent(action.sessionId, action.message);
      return assignWorkspace(state, action.sessionId, {
        ...ensureWorkspace(state, action.sessionId),
        timeline: [
          ...ensureWorkspace(state, action.sessionId).timeline.filter(
            (event) =>
              !(
                event.type === "agent_status" &&
                (event.payload as { source?: string }).source === "frontend"
              ),
          ),
          submitted,
        ].slice(-200),
        streamingText: "",
        runActive: true,
        error: "",
        errorDiagnostic: undefined,
      });
    }
    default:
      return state;
  }
}

function localAgentStatusEvent(sessionId: string, message: string): RuntimeEvent {
  return {
    id: `local-submitted-${sessionId}-${Date.now()}`,
    type: "agent_status",
    session_id: sessionId,
    sequence: 0,
    timestamp: new Date().toISOString(),
    payload: {
      phase: "submitted",
      summary: message || t("agentWorking"),
      recoverable: false,
      source: "frontend",
    },
  };
}

export function applyRuntimeEvent(
  state: SessionWorkspaceState,
  event: RuntimeEvent,
  authorizationLevel?: AuthorizationLevel,
): SessionWorkspaceState {
  const timelineBase = isBackendRunLifecycleEvent(event)
    ? state.timeline.filter(
        (item) =>
          !(
            item.type === "agent_status" &&
            (item.payload as { source?: string }).source === "frontend"
          ),
      )
    : state.timeline;
  const next: SessionWorkspaceState = {
    ...state,
    timeline: mergeTimelineEvents([...timelineBase, event]).slice(-200),
  };
  if (event.type === "permission_request") {
    const mode = (event.payload as { mode?: string }).mode;
    if (authorizationLevel === "full") {
      // full auth never displays pending permission
    } else if (mode !== "auto" && mode !== "plan") {
      next.pendingPermission = event;
    }
  }
  if (event.type === "permission_resolved") {
    const payload = event.payload as { request_id?: string };
    const pending = state.pendingPermission?.payload as
      | { id?: string }
      | undefined;
    if (payload.request_id && payload.request_id === pending?.id) {
      next.pendingPermission = undefined;
    }
  }
  if (event.type === "interrupted") {
    next.pendingPermission = undefined;
    const payload = event.payload as {
      error?: string;
      message?: string;
      envelope?: ErrorEnvelope;
    };
    next.error = formatError(
      payload.envelope ??
        payload.error ??
        payload.message ??
        t("runtimeInterrupted"),
    );
  }
  if (event.type === "cancelled") {
    next.error = "";
    next.errorDiagnostic = undefined;
    next.pendingPermission = undefined;
    next.streamingText = "";
    next.runActive = false;
  }
  if (
    event.type === "agent_status" &&
    (event.payload as { source?: string }).source !== "frontend"
  ) {
    next.runActive =
      (event.payload as { recoverable?: boolean }).recoverable !== true;
  }
  if (event.type === "run_started") {
    next.runActive = true;
  }
  if (event.type === "done") {
    next.pendingPermission = undefined;
    next.streamingText = "";
    next.runActive = false;
  }
  if (event.type === "error") {
    next.pendingPermission = undefined;
    next.streamingText = "";
    next.runActive = false;
    const payload = event.payload as {
      error?: string;
      envelope?: ErrorEnvelope;
    };
    next.error = formatError(
      payload.envelope ?? payload.error ?? t("runtimeError"),
    );
  }
  return next;
}

export function getInitialTheme(): ThemeMode {
  const stored =
    typeof localStorage !== "undefined"
      ? localStorage.getItem(themeStorageKey)
      : undefined;
  if (stored === "light" || stored === "dark") {
    return stored;
  }
  return getSystemTheme();
}

export function persistTheme(theme: ThemeMode) {
  localStorage.setItem(themeStorageKey, theme);
  document.documentElement.dataset.theme = theme;
}

export function hasStoredThemePreference(): boolean {
  if (typeof localStorage === "undefined") {
    return false;
  }
  const stored = localStorage.getItem(themeStorageKey);
  return stored === "light" || stored === "dark";
}

export function getSystemTheme(): ThemeMode {
  if (
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function"
  ) {
    return window.matchMedia("(prefers-color-scheme: dark)").matches
      ? "dark"
      : "light";
  }
  return "dark";
}
