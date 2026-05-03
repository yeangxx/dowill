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
  LogEntry,
  ModelDiagnosticReport,
  RuntimeEvent,
  SessionMessage,
  SessionSnapshot,
  SessionSummary,
  TaskPlan,
  ThemeMode,
} from "./types";

const themeStorageKey = "opend.theme";

export interface WorkbenchState {
  app?: DesktopAppState;
  sessions: SessionSummary[];
  files: FileEntry[];
  messages: SessionMessage[];
  checkpoints: Checkpoint[];
  timeline: RuntimeEvent[];
  logs: LogEntry[];
  modelDiagnostics?: ModelDiagnosticReport;
  errorDiagnostic?: ErrorDiagnostic;
  plan?: TaskPlan;
  pendingPermission?: RuntimeEvent;
  currentDirectory: string;
  currentFile: string;
  fileContent: string;
  fileHash: string;
  diffText: string;
  selectedLogPath: string;
  logContent: string;
  error: string;
  activeInspectorTab: InspectorTab;
  theme: ThemeMode;
  busy: boolean;
  gitStatus?: GitStatus;
}

export type WorkbenchAction =
  | {
      type: "bootstrap";
      app: DesktopAppState;
      snapshot: SessionSnapshot;
      sessions: SessionSummary[];
      files: FileEntry[];
      logs: LogEntry[];
      modelDiagnostics?: ModelDiagnosticReport;
    }
  | { type: "set_app"; app: DesktopAppState }
  | { type: "set_sessions"; sessions: SessionSummary[] }
  | { type: "set_files"; files: FileEntry[]; currentDirectory: string }
  | { type: "set_snapshot"; snapshot: SessionSnapshot }
  | { type: "set_logs"; logs: LogEntry[] }
  | { type: "set_model_diagnostics"; modelDiagnostics?: ModelDiagnosticReport }
  | { type: "set_error_diagnostic"; errorDiagnostic?: ErrorDiagnostic }
  | { type: "set_file"; path: string; content: string; hash: string }
  | { type: "clear_review_state" }
  | { type: "set_diff"; diffText: string }
  | { type: "set_log_content"; path: string; content: string }
  | { type: "set_inspector_tab"; tab: InspectorTab }
  | { type: "set_theme"; theme: ThemeMode }
  | { type: "set_busy"; busy: boolean }
  | { type: "clear_error" }
  | { type: "set_error"; error: unknown }
  | { type: "runtime_event"; event: RuntimeEvent }
  | { type: "clear_permission" }
  | { type: "set_git_status"; gitStatus: GitStatus }
  | {
      type: "set_runtime_state";
      app: DesktopAppState;
      snapshot: SessionSnapshot;
    };

export function createInitialState(theme = getInitialTheme()): WorkbenchState {
  return {
    sessions: [],
    files: [],
    messages: [],
    checkpoints: [],
    timeline: [],
    logs: [],
    currentDirectory: ".",
    currentFile: "",
    fileContent: "",
    fileHash: "",
    diffText: "",
    selectedLogPath: "",
    logContent: "",
    error: "",
    activeInspectorTab: "plan",
    theme,
    busy: false,
  };
}

/**
 * Scans a timeline of runtime events and returns the most recent
 * `permission_request` that has no matching `permission_resolved` —
 * i.e., a permission that is still pending user input.
 *
 * Used to restore `pendingPermission` after a snapshot load or app reload.
 *
 * Returns `undefined` when `authorizationLevel` is `"full"` because
 * full authorization auto-approves everything — no stale dialog should
 * ever be surfaced from history.
 */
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

export function workbenchReducer(
  state: WorkbenchState,
  action: WorkbenchAction,
): WorkbenchState {
  switch (action.type) {
    case "bootstrap":
      return {
        ...state,
        app: action.app,
        sessions: action.sessions,
        files: action.files,
        logs: action.logs,
        modelDiagnostics: action.modelDiagnostics,
        messages: action.snapshot.messages,
        checkpoints: action.snapshot.checkpoints,
        timeline: action.snapshot.events,
        plan: action.snapshot.plan,
        pendingPermission: findUnresolvedPermission(
          action.snapshot.events,
          action.app.authorization_level,
        ),
        error: "",
        errorDiagnostic: undefined,
      };
    case "set_app":
      return { ...state, app: action.app };
    case "set_sessions":
      return { ...state, sessions: action.sessions };
    case "set_files":
      return {
        ...state,
        files: action.files,
        currentDirectory: action.currentDirectory,
      };
    case "set_snapshot":
      return {
        ...state,
        messages: action.snapshot.messages,
        checkpoints: action.snapshot.checkpoints,
        timeline: action.snapshot.events,
        plan: action.snapshot.plan,
        pendingPermission: findUnresolvedPermission(
          action.snapshot.events,
          state.app?.authorization_level,
        ),
      };
    case "set_logs":
      return { ...state, logs: action.logs };
    case "set_model_diagnostics":
      return { ...state, modelDiagnostics: action.modelDiagnostics };
    case "set_error_diagnostic":
      return { ...state, errorDiagnostic: action.errorDiagnostic };
    case "set_file":
      return {
        ...state,
        currentFile: action.path,
        fileContent: action.content,
        fileHash: action.hash,
        diffText: "",
      };
    case "clear_review_state":
      return {
        ...state,
        currentDirectory: ".",
        currentFile: "",
        fileContent: "",
        fileHash: "",
        diffText: "",
        selectedLogPath: "",
        logContent: "",
        activeInspectorTab: "plan",
      };
    case "set_diff":
      return { ...state, diffText: action.diffText };
    case "set_log_content":
      return {
        ...state,
        selectedLogPath: action.path,
        logContent: action.content,
      };
    case "set_inspector_tab":
      return { ...state, activeInspectorTab: action.tab };
    case "set_theme":
      return { ...state, theme: action.theme };
    case "set_busy":
      return { ...state, busy: action.busy };
    case "clear_error":
      return { ...state, error: "", errorDiagnostic: undefined };
    case "set_error":
      return {
        ...state,
        error: formatError(action.error),
        errorDiagnostic: undefined,
      };
    case "runtime_event":
      return applyRuntimeEvent(state, action.event);
    case "clear_permission":
      return { ...state, pendingPermission: undefined };
    case "set_git_status":
      return { ...state, gitStatus: action.gitStatus };
    case "set_runtime_state":
      return {
        ...state,
        app: action.app,
        messages: action.snapshot.messages,
        checkpoints: action.snapshot.checkpoints,
        timeline: action.snapshot.events,
        plan: action.snapshot.plan,
        pendingPermission: findUnresolvedPermission(
          action.snapshot.events,
          action.app.authorization_level,
        ),
      };
    default:
      return state;
  }
}

export function applyRuntimeEvent(
  state: WorkbenchState,
  event: RuntimeEvent,
): WorkbenchState {
  const next: WorkbenchState = {
    ...state,
    timeline: [...state.timeline, event].slice(-200),
  };
  if (event.type === "permission_request") {
    // Suppress the dialog when we *know* the mode auto-resolves server-side
    // (Auto or Plan mode) or when full authorization is active.
    // An absent mode field (test events, legacy payloads) defaults to Ask
    // behaviour for backward compatibility.
    const mode = (event.payload as { mode?: string }).mode;
    const authLevel = state.app?.authorization_level;
    if (authLevel === "full") {
      // Full authorization: never show the dialog.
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
  }
  if (event.type === "done") {
    next.pendingPermission = undefined;
  }
  if (event.type === "error") {
    next.pendingPermission = undefined;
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
