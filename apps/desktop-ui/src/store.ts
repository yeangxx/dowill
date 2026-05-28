import { t } from "./i18n";
import { appendLiveRunDraft } from "./features/chat-runtime/store/live-run-state";
import { mergeLocalRunEvents } from "./features/chat-runtime/store/snapshot-event-selectors";
import {
  mergeSnapshotMessages,
  snapshotHasMaterializedLocalMessage,
  upsertLocalPartialAssistantMessage,
  upsertSubmittedUserMessage,
} from "./features/chat-runtime/store/message-selectors";
import {
  applyRuntimeEventToWorkspaceState,
  selectActiveRuntimeRunId,
  selectPendingPermissionForEvents,
  updateRuntimePermissionInboxForEvent,
  type RuntimePermissionInboxItem,
} from "./features/chat-runtime/store/workspace-runtime-event-state";
import { shouldRetainRuntimeEvent } from "./runtimeEventV2";
import { formatError } from "./views";
import type {
  AuthorizationLevel,
  Checkpoint,
  DesktopAppState,
  ErrorDiagnostic,
  FileEntry,
  GitStatus,
  InspectorTab,
  LiveRunView,
  PendingAttachment,
  RuntimeEvent,
  SessionMessage,
  SessionSnapshot,
  SessionSummary,
  TaskPlan,
  ThemeMode,
} from "./types";

const themeStorageKey = "opend.theme";
const projectWorkspaceId = "__project__";

export type GlobalPermissionInboxItem = RuntimePermissionInboxItem;

export interface SessionWorkspaceState {
  messages: SessionMessage[];
  checkpoints: Checkpoint[];
  timeline: RuntimeEvent[];
  errorDiagnostic?: ErrorDiagnostic;
  plan?: TaskPlan;
  plans: TaskPlan[];
  pendingPermission?: RuntimeEvent;
  composerDraft: string;
  pendingAttachments: PendingAttachment[];
  streamingText: string;
  liveRuns: Record<string, LiveRunView>;
  activeRunId?: string;
  pendingAssistantDraft: string;
  runActive: boolean;
  submittedMessage?: SessionMessage;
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
  | { type: "set_app"; app?: DesktopAppState }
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
  | {
      type: "apply_authorization_level";
      app: DesktopAppState;
      authorizationLevel: AuthorizationLevel;
    }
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
  | { type: "append_streaming_text"; sessionId?: string; runId?: string; text: string }
  | { type: "set_run_active"; sessionId?: string; active: boolean }
  | {
      type: "clear_transient_run_state";
      sessionId?: string;
      preserveStreamingText?: boolean;
      commitStreamingText?: boolean;
      clearRunIdentity?: boolean;
    }
  | { type: "local_run_submitted"; sessionId: string; message: string };

const pendingRunId = "__pending__";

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
    liveRuns: {},
    activeRunId: undefined,
    pendingAssistantDraft: "",
    runActive: false,
    plans: [],
    submittedMessage: undefined,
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
  return (
    sessionId ??
    state.selectedSessionId ??
    state.app?.current_session_id ??
    (state.app?.project_path ? projectWorkspaceId : undefined)
  );
}

function findUnresolvedPermission(
  events: RuntimeEvent[],
  authorizationLevel?: AuthorizationLevel,
): RuntimeEvent | undefined {
  return selectPendingPermissionForEvents(events, authorizationLevel);
}

function reconcilePermissionState(
  state: WorkbenchState,
  app: DesktopAppState,
): WorkbenchState {
  const authorizationLevel = app.authorization_level ?? "auto";
  const nextGlobalPendingPermissions =
    authorizationLevel === "full"
      ? []
      : state.globalPendingPermissions;
  const nextSessionWorkspaces = Object.fromEntries(
    Object.entries(state.sessionWorkspaces).map(([sessionId, workspace]) => [
      sessionId,
      {
        ...workspace,
        pendingPermission:
          authorizationLevel === "full"
            ? undefined
            : findUnresolvedPermission(workspace.timeline, authorizationLevel),
      },
    ]),
  );
  return {
    ...state,
    app,
    selectedSessionId: state.selectedSessionId ?? app.current_session_id,
    globalPendingPermissions: nextGlobalPendingPermissions,
    sessionWorkspaces: nextSessionWorkspaces,
  };
}

function workspaceFromSnapshot(
  existing: SessionWorkspaceState,
  snapshot: SessionSnapshot,
  authorizationLevel?: AuthorizationLevel,
): SessionWorkspaceState {
  const timeline = mergeLocalRunEvents(
    existing.timeline,
    snapshot.events,
    existing.runActive,
  );
  const activeRunId = selectActiveRuntimeRunId(timeline, existing.activeRunId);
  return {
    ...existing,
    messages: mergeSnapshotMessages(existing.messages, snapshot.messages),
    checkpoints: snapshot.checkpoints,
    timeline,
    activeRunId,
    plan: snapshot.plan,
    plans: snapshot.plans ?? (snapshot.plan ? [snapshot.plan] : []),
    pendingPermission: findUnresolvedPermission(
      timeline,
      authorizationLevel,
    ),
    submittedMessage: existing.submittedMessage &&
      snapshotHasMaterializedLocalMessage(
        existing.messages,
        snapshot.messages,
        existing.submittedMessage,
      )
      ? undefined
      : existing.submittedMessage,
    error: "",
    errorDiagnostic: undefined,
  };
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
      if (!action.app) {
        return state;
      }
      return reconcilePermissionState(state, action.app);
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
      const sessionId =
        action.snapshot.session_id ??
        state.selectedSessionId ??
        state.app?.current_session_id;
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
          (inbox, event) =>
            updateRuntimePermissionInboxForEvent(inbox, event, sessionId),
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
      if (!shouldRetainRuntimeEvent(action.event)) {
        return state;
      }
      const sessionId = normalizeSessionId(state, action.event.session_id);
      if (!sessionId) {
        return state;
      }
      const next = applyRuntimeEvent(
        ensureWorkspace(state, sessionId),
        action.event,
        state.app?.authorization_level,
      );
      const globalPendingPermissions = updateRuntimePermissionInboxForEvent(
        state.globalPendingPermissions,
        action.event,
        sessionId,
      );
      return {
        ...assignWorkspace(state, sessionId, next),
        globalPendingPermissions,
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
    case "apply_authorization_level": {
      return reconcilePermissionState(state, {
        ...action.app,
        authorization_level: action.authorizationLevel,
      });
    }
    case "set_git_status": {
      const sessionId = normalizeSessionId(state, action.sessionId);
      return assignWorkspace(state, sessionId, {
        ...ensureWorkspace(state, sessionId),
        gitStatus: action.gitStatus,
      });
    }
    case "set_runtime_state": {
      let next = reconcilePermissionState(state, action.app);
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
      const workspace = ensureWorkspace(state, sessionId);
      const runId = action.runId ?? workspace.activeRunId ?? pendingRunId;
      return assignWorkspace(state, sessionId, {
        ...workspace,
        streamingText:
          workspace.streamingText + action.text,
        liveRuns: appendLiveRunDraft(workspace.liveRuns, runId, action.text),
        activeRunId: runId === pendingRunId ? workspace.activeRunId : runId,
        pendingAssistantDraft:
          runId === pendingRunId
            ? workspace.pendingAssistantDraft + action.text
            : workspace.pendingAssistantDraft,
        runActive: true,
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
      const workspace = ensureWorkspace(state, sessionId);
      return assignWorkspace(state, sessionId, {
        ...workspace,
        messages: action.commitStreamingText
          ? upsertLocalPartialAssistantMessage(
              workspace.messages,
              workspace.streamingText,
            )
          : workspace.messages,
        streamingText: action.preserveStreamingText ? workspace.streamingText : "",
        pendingAssistantDraft: "",
        runActive: false,
        submittedMessage: undefined,
        pendingPermission: action.clearRunIdentity ? undefined : workspace.pendingPermission,
        activeRunId: action.clearRunIdentity ? undefined : workspace.activeRunId,
        liveRuns: action.clearRunIdentity ? {} : workspace.liveRuns,
        plan: workspace.plan,
      });
    }
    case "local_run_submitted": {
      const submitted = localAgentStatusEvent(action.sessionId, action.message);
      const submittedMessage = localSubmittedMessage(action.message);
      const workspace = ensureWorkspace(state, action.sessionId);
      const messages = upsertSubmittedUserMessage(
        upsertLocalPartialAssistantMessage(
          workspace.messages,
          workspace.streamingText,
        ),
        submittedMessage,
      );
      return assignWorkspace(state, action.sessionId, {
        ...workspace,
        messages,
        timeline: [
          ...workspace.timeline.filter(
            (event) =>
              !(
                event.type === "agent_status" &&
                (event.payload as { source?: string }).source === "frontend"
              ),
          ),
          submitted,
        ],
        streamingText: "",
        pendingAssistantDraft: "",
        pendingPermission: undefined,
        activeRunId: undefined,
        liveRuns: {},
        runActive: true,
        submittedMessage,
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
    run_id: pendingRunId,
    session_id: sessionId,
    sequence: 0,
    timestamp: new Date().toISOString(),
    payload: {
      phase: "submitted",
      summary: message || t("agentWorking"),
      run_id: pendingRunId,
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
  const next = applyRuntimeEventToWorkspaceState(state, event, {
    authorizationLevel,
    formatError,
    runtimeInterruptedMessage: t("runtimeInterrupted"),
    runtimeErrorMessage: t("runtimeError"),
  });
  return event.type === "done"
    ? upsertFinalAssistantMessage(next, event)
    : next;
}

function upsertFinalAssistantMessage(
  state: SessionWorkspaceState,
  event: RuntimeEvent,
): SessionWorkspaceState {
  const content = finalAssistantContent(event);
  if (!content) return state;
  if (
    state.messages.some(
      (message) =>
        message.role === "assistant" &&
        message.content.trim() === content,
    )
  ) {
    return state;
  }
  const messages = upsertLocalPartialAssistantMessage(state.messages, content);
  return {
    ...state,
    messages,
  };
}

function finalAssistantContent(event: RuntimeEvent): string {
  const message = (event.payload as { message?: { content?: unknown } }).message;
  return typeof message?.content === "string" ? message.content.trim() : "";
}

function localSubmittedMessage(message: string): SessionMessage | undefined {
  const trimmed = message.trim();
  if (!trimmed) return undefined;
  return {
    role: "user",
    content: trimmed,
    timestamp: `local-submitted-message-${Date.now()}`,
    tool_calls: 0,
  };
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
