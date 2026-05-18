import { t } from "./i18n";
import { streamingTextLooksLikeFinalAnswer } from "./streamingText";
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
  LiveRunView,
  PendingAttachment,
  RunActivityKind,
  RunActivityPayload,
  RunActivityStatus,
  RuntimeEvent,
  SessionMessage,
  SessionSnapshot,
  SessionSummary,
  TaskPlan,
  ThemeMode,
} from "./types";

const themeStorageKey = "opend.theme";
const projectWorkspaceId = "__project__";
const liveRunDebugEventLimit = 500;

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
  return eventEndsRun(event);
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
  const latestRunId = latestRuntimeRunId(timeline);
  const activeRunId = latestRunId && !runHasTerminalEvent(timeline, latestRunId)
    ? latestRunId
    : existing.activeRunId && !runHasTerminalEvent(timeline, existing.activeRunId)
      ? existing.activeRunId
      : undefined;
  return {
    ...existing,
    messages: mergeSnapshotMessages(existing.messages, snapshot.messages),
    checkpoints: snapshot.checkpoints,
    timeline,
    activeRunId,
    plan: snapshot.plan,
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

function mergeLocalRunEvents(
  existing: RuntimeEvent[],
  snapshotEvents: RuntimeEvent[],
  runActive = false,
): RuntimeEvent[] {
  const localEvents = existing.filter(
    (event) => shouldKeepLocalRunEvent(event, snapshotEvents, runActive),
  );
  return mergeTimelineEvents([...snapshotEvents, ...localEvents]);
}

function shouldKeepLocalRunEvent(
  event: RuntimeEvent,
  snapshotEvents: RuntimeEvent[],
  runActive: boolean,
) {
  if (
    snapshotEvents.some(
      (snapshotEvent) => eventIdentity(snapshotEvent) === eventIdentity(event),
    )
  ) {
    return false;
  }
  const isFrontendSubmitted =
    event.type === "agent_status" &&
    (event.payload as { source?: string }).source === "frontend";
  if (isFrontendSubmitted) {
    return runActive && !snapshotHasBackendRunEventAfter(event, snapshotEvents);
  }
  if (shouldRetainCompletedRunTraceEvent(event, snapshotEvents)) {
    return true;
  }
  return !snapshotHasTerminalEventAfter(event, snapshotEvents);
}

function shouldRetainCompletedRunTraceEvent(
  event: RuntimeEvent,
  snapshotEvents: RuntimeEvent[],
) {
  if (!isRetainableRunTraceEvent(event)) {
    return false;
  }
  const eventRunId = runtimeEventRunId(event);
  return snapshotEvents.some((snapshotEvent) => {
    if (!isTerminalEvent(snapshotEvent) || !eventHappenedAfter(snapshotEvent, event)) {
      return false;
    }
    const snapshotRunId = runtimeEventRunId(snapshotEvent);
    return !eventRunId || !snapshotRunId || eventRunId === snapshotRunId;
  });
}

function isRetainableRunTraceEvent(event: RuntimeEvent) {
  if (eventEndsRun(event)) {
    return false;
  }
  return [
    "run_started",
    "agent_status",
    "run_activity",
    "engine_call_started",
    "engine_call_finished",
    "permission_request",
    "permission_resolved",
    "checkpoint_created",
    "context_compacted",
  ].includes(event.type);
}

function snapshotHasBackendRunEventAfter(
  event: RuntimeEvent,
  snapshotEvents: RuntimeEvent[],
) {
  return snapshotEvents.some(
    (snapshotEvent) =>
      eventsBelongToSameRun(event, snapshotEvent) &&
      isBackendRunLifecycleEvent(snapshotEvent) &&
      eventHappenedAfter(snapshotEvent, event),
  );
}

function snapshotHasTerminalEventAfter(
  event: RuntimeEvent,
  snapshotEvents: RuntimeEvent[],
) {
  return snapshotEvents.some(
    (snapshotEvent) =>
      eventsBelongToSameRun(event, snapshotEvent) &&
      isTerminalEvent(snapshotEvent) && eventHappenedAfter(snapshotEvent, event),
  );
}

function eventsBelongToSameRun(left: RuntimeEvent, right: RuntimeEvent) {
  const leftRunId = runtimeEventRunId(left);
  const rightRunId = runtimeEventRunId(right);
  if (!leftRunId || !rightRunId) {
    return true;
  }
  return leftRunId === rightRunId;
}

function eventHappenedAfter(candidate: RuntimeEvent, reference: RuntimeEvent) {
  const candidateTime = eventTime(candidate);
  const referenceTime = eventTime(reference);
  if (candidateTime !== undefined && referenceTime !== undefined) {
    return candidateTime >= referenceTime;
  }
  if (
    typeof candidate.sequence === "number" &&
    typeof reference.sequence === "number"
  ) {
    return candidate.sequence >= reference.sequence;
  }
  return true;
}

function eventTime(event: RuntimeEvent) {
  if (!event.timestamp) return undefined;
  const parsed = Date.parse(event.timestamp);
  return Number.isFinite(parsed) ? parsed : undefined;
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
  const merged: Array<{ event: RuntimeEvent; index: number }> = [];
  events.forEach((event, index) => {
    const key = eventIdentity(event);
    if (seen.has(key)) return;
    seen.add(key);
    merged.push({ event, index });
  });
  return merged
    .sort((left, right) => compareRuntimeEvents(left, right))
    .map(({ event }) => event);
}

function compareRuntimeEvents(
  left: { event: RuntimeEvent; index: number },
  right: { event: RuntimeEvent; index: number },
) {
  const leftTime = eventTime(left.event);
  const rightTime = eventTime(right.event);
  if (leftTime !== undefined && rightTime !== undefined && leftTime !== rightTime) {
    return leftTime - rightTime;
  }
  if (leftTime !== undefined && rightTime === undefined) return -1;
  if (leftTime === undefined && rightTime !== undefined) return 1;
  return left.index - right.index;
}

function eventIdentity(event: RuntimeEvent): string {
  if (event.id) return `id:${event.id}`;
  const runId =
    event.run_id ??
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
      const globalPendingPermissions = eventEndsRun(action.event)
        ? state.globalPendingPermissions.filter((item) => item.sessionId !== sessionId)
        : upsertGlobalPermission(
            state.globalPendingPermissions,
            action.event,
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

function appendLiveRunDraft(
  liveRuns: Record<string, LiveRunView>,
  runId: string,
  text: string,
) {
  const existing = liveRuns[runId] ?? emptyLiveRun(runId);
  return {
    ...liveRuns,
    [runId]: {
      ...existing,
      active: true,
      assistantDraft: existing.assistantDraft + text,
    },
  };
}

function upsertLiveRunFromEvent(
  liveRuns: Record<string, LiveRunView>,
  event: RuntimeEvent,
  runId: string,
) {
  const existing = liveRuns[runId] ?? emptyLiveRun(runId, event.session_id);
  let next: LiveRunView = {
    ...existing,
    runId,
    sessionId: event.session_id ?? existing.sessionId,
    debugEvents: mergeTimelineEvents([...existing.debugEvents, event]).slice(-liveRunDebugEventLimit),
  };
  if (event.type === "run_started") {
    next = { ...next, active: true };
  }
  if (event.type === "run_activity") {
    const activity = liveActivityFromEvent(event, runId);
    if (activity) {
      const terminalStatus = runActivityTerminalStatus(activity);
      const resumesAfterTerminal = !terminalStatus && isOperationalActivity(activity);
      const nextActivities = upsertLiveActivity(next.activities, activity);
      next = {
        ...next,
        active: terminalStatus
          ? false
          : resumesAfterTerminal &&
              (activity.status === "running" ||
                activity.status === "queued" ||
                activity.status === "blocked")
            ? true
            : next.active,
        terminalStatus: terminalStatus ?? (resumesAfterTerminal ? undefined : next.terminalStatus),
        hasNativeActivity: true,
        activities: nextActivities,
        summary: summarizeStoredLiveRun({
          ...next,
          terminalStatus: terminalStatus ?? (resumesAfterTerminal ? undefined : next.terminalStatus),
          activities: nextActivities,
        }),
      };
    }
  }
  if (event.type === "done" || event.type === "task_run_completed") {
    next = {
      ...next,
      active: false,
      terminalStatus: "succeeded",
      finalText: messageContentFromPayload(event.payload),
    };
  }
  if (event.type === "cancelled" || event.type === "task_run_cancelled") {
    next = { ...next, active: false, terminalStatus: "cancelled" };
  }
  if (event.type === "error" || event.type === "interrupted" || event.type === "task_run_failed") {
    next = { ...next, active: false, terminalStatus: "failed" };
  }
  return { ...liveRuns, [runId]: next };
}

function emptyLiveRun(runId: string, sessionId?: string): LiveRunView {
  return {
    runId,
    sessionId,
    active: true,
    assistantDraft: "",
    finalText: "",
    summary: "",
    activities: [],
    debugEvents: [],
    hasNativeActivity: false,
  };
}

function liveActivityFromEvent(event: RuntimeEvent, runId: string) {
  const payload = event.payload as Partial<RunActivityPayload>;
  if (!payload.activity_id || !payload.kind || !payload.status) return undefined;
  const rawTitle = String(payload.title ?? "");
  const rawDetail = String(payload.detail ?? "");
  return {
    id: payload.activity_id,
    runId,
    kind: payload.kind,
    status: payload.status,
    title: localizedRunActivityTitle(payload.kind, payload.status, rawTitle),
    detail: localizedRunActivityDetail(payload.kind, payload.status, rawDetail),
    target: String(payload.target ?? ""),
    visibility: payload.visibility ?? "user",
    timestamp: event.timestamp,
    toolCallId: payload.engine_call_id,
    permissionRequestId: payload.permission_request_id,
    durationMs: payload.duration_ms,
  };
}

function isOperationalActivity(activity: LiveRunView["activities"][number]) {
  return !["request", "thinking", "final_response"].includes(activity.kind);
}

function activitySummaryText(
  activity: LiveRunView["activities"][number],
  operationalCount: number,
) {
  const parts = [activity.title];
  if (activity.status === "failed" || activity.status === "blocked") {
    const detail = truncateActivityDetail(activity.detail || activity.target);
    if (detail && detail !== activity.title) parts.push(detail);
  } else if (operationalCount > 0) {
    parts.push(`${operationalCount} ${t("actions")}`);
  }
  return parts.filter(Boolean).join(" - ");
}

function truncateActivityDetail(detail: string) {
  const normalized = detail.trim();
  if (normalized.length <= 120) return normalized;
  return `${normalized.slice(0, 117)}...`;
}

function localizedRunActivityTitle(
  kind: RunActivityKind,
  status: RunActivityStatus,
  fallback: string,
) {
  if (status === "queued") return t("activityQueued");
  if (status === "blocked") {
    if (kind === "error") return t("runtimeInterruptedRecoverable");
    return t("activityWaitingPermission");
  }
  if (status === "cancelled") return t("agentStopped");
  if (status === "failed") {
    if (kind === "file_edit") return t("activityFileEditFailed");
    if (kind === "web_search") return `${t("activitySearchedWeb")} ${t("failed")}`;
    if (kind === "web_read") return `${t("activityReadWebPage")} ${t("failed")}`;
    if (kind === "command") return t("activityCommandFailed");
    if (kind === "verification") return t("failedVerification");
    if (kind === "permission") return t("activityPermissionDenied");
    if (kind === "error") return t("failed");
    return knownBackendActivityText(fallback) || t("failed");
  }
  if (status === "succeeded") {
    switch (kind) {
      case "request":
        return t("activityRequestAccepted");
      case "thinking":
        return t("activityToolCompleted");
      case "project_scan":
        return t("activityInspectedProject");
      case "file_read":
        return t("activityReadFiles");
      case "code_search":
        return t("activitySearchedCode");
      case "web_search":
        return t("activitySearchedWeb");
      case "web_read":
        return t("activityReadWebPage");
      case "file_edit":
        return t("activityEditedFiles");
      case "command":
        return t("activityCommandCompleted");
      case "verification":
        return t("passedVerification");
      case "permission":
        return t("activityPermissionApproved");
      case "checkpoint":
        return t("activityCheckpointCreated");
      case "final_response":
        return t("activityFinalResponseReady");
      case "error":
        return t("failed");
      default:
        return knownBackendActivityText(fallback) || t("activityToolCompleted");
    }
  }
  switch (kind) {
    case "request":
      return t("activityRequestAccepted");
    case "thinking":
      return t("activityPlanningWork");
    case "project_scan":
      return t("activityInspectingProject");
    case "file_read":
      return t("activityReadingFiles");
    case "code_search":
      return t("activitySearchingCode");
    case "web_search":
      return t("activitySearchingWeb");
    case "web_read":
      return t("activityReadingWebPage");
    case "file_edit":
      return t("activityEditingFiles");
    case "command":
      return t("activityRunningCommand");
    case "verification":
      return t("activityVerifying");
    case "permission":
      return t("activityWaitingPermission");
    case "checkpoint":
      return t("activityCheckpointCreated");
    case "final_response":
      return t("activityDraftingResponse");
    case "error":
      return t("failed");
    default:
      return knownBackendActivityText(fallback) || t("activityUsingTool");
  }
}

function localizedRunActivityDetail(
  kind: RunActivityKind,
  status: RunActivityStatus,
  detail: string,
) {
  const normalized = detail.trim();
  if (!normalized) return "";
  const known = knownBackendActivityText(normalized);
  if (known) return known;
  if (/^tool failed; see execution details\.?$/i.test(normalized)) {
    return t("executionDetails");
  }
  if (/^exit code\s+0$/i.test(normalized)) {
    return kind === "verification"
      ? t("passedVerification")
      : t("activityCommandCompleted");
  }
  if (/^exit code\s+-?\d+$/i.test(normalized)) {
    return kind === "verification"
      ? t("failedVerification")
      : t("activityCommandFailed");
  }
  if (status === "succeeded" && /^completed$/i.test(normalized)) {
    return t("done");
  }
  return normalized;
}

function knownBackendActivityText(value: string) {
  const normalized = value.trim().toLowerCase();
  const keyByText: Record<string, string> = {
    "request submitted": "agentSubmitted",
    "request accepted": "activityRequestAccepted",
    "runtime accepted the task": "activityRequestAccepted",
    "preparing inputs": "activityPreparingInputs",
    "connecting model": "activityInitializingModel",
    "preparing tools": "activityLoadingTools",
    "starting runtime": "activityStartingRuntime",
    "drafting response": "activityDraftingResponse",
    "planning work": "activityPlanningWork",
    "inspecting project": "activityInspectingProject",
    "inspected project": "activityInspectedProject",
    "reading file": "activityReadingFiles",
    "read file": "activityReadFiles",
    "searching code": "activitySearchingCode",
    "searched code": "activitySearchedCode",
    "searching web": "activitySearchingWeb",
    "searched web": "activitySearchedWeb",
    "reading web page": "activityReadingWebPage",
    "read web page": "activityReadWebPage",
    "editing file": "activityEditingFiles",
    "edited file": "activityEditedFiles",
    "running command": "activityRunningCommand",
    "command completed": "activityCommandCompleted",
    "command failed": "activityCommandFailed",
    "verifying result": "activityVerifying",
    "final response ready": "activityFinalResponseReady",
    "checkpoint created": "activityCheckpointCreated",
    "waiting for approval": "activityWaitingPermission",
    "approval granted": "activityPermissionApproved",
    "approval denied": "activityPermissionDenied",
  };
  const key = keyByText[normalized];
  return key ? t(key as Parameters<typeof t>[0]) : "";
}

function upsertLiveActivity(
  activities: LiveRunView["activities"],
  activity: LiveRunView["activities"][number],
) {
  const index = activities.findIndex((item) => item.id === activity.id);
  if (index < 0) return [...activities, activity];
  const next = activities.slice();
  next[index] = activity;
  return next;
}

function summarizeStoredLiveRun(run: LiveRunView) {
  const visible = run.activities.filter((item) => item.visibility !== "debug");
  const operationalCount = visible.filter(isOperationalActivity).length;
  if (run.terminalStatus === "succeeded") {
    return operationalCount > 0
      ? `${t("runComplete")} - ${operationalCount} ${t("actions")}`
      : t("runComplete");
  }
  if (run.terminalStatus === "cancelled") return t("agentStopped");
  const failed = [...visible].reverse().find((item) => item.status === "failed");
  if (failed) return activitySummaryText(failed, operationalCount);
  const runningOperational = [...visible]
    .reverse()
    .find(
      (item) =>
        isOperationalActivity(item) &&
        (item.status === "running" || item.status === "blocked" || item.status === "queued"),
    );
  if (runningOperational) return activitySummaryText(runningOperational, operationalCount);
  const running = [...visible]
    .reverse()
    .find(
      (item) =>
        operationalCount === 0 &&
        (item.status === "running" || item.status === "blocked" || item.status === "queued"),
    );
  if (running) return activitySummaryText(running, operationalCount);
  return operationalCount > 0 ? `${operationalCount} ${t("actions")}` : "";
}

function runActivityTerminalStatus(
  activity: LiveRunView["activities"][number],
): LiveRunView["terminalStatus"] | undefined {
  if (activity.kind !== "final_response" && activity.kind !== "error") {
    return undefined;
  }
  if (activity.status === "succeeded") return "succeeded";
  if (activity.status === "failed") return "failed";
  if (activity.status === "blocked") return "blocked";
  if (activity.status === "cancelled") return "cancelled";
  return undefined;
}

function latestRuntimeRunId(events: RuntimeEvent[]): string | undefined {
  for (let index = events.length - 1; index >= 0; index -= 1) {
    const runId = runtimeEventRunId(events[index]);
    if (runId) {
      return runId;
    }
  }
  return undefined;
}

function runHasTerminalEvent(events: RuntimeEvent[], runId: string): boolean {
  return events.some((event) => runtimeEventRunId(event) === runId && eventEndsRun(event));
}

function runtimeEventRunId(event: RuntimeEvent) {
  const payload = event.payload as { run_id?: string; runId?: string };
  return event.run_id ?? payload.run_id ?? payload.runId;
}

function messageContentFromPayload(payload: RuntimeEvent["payload"]) {
  const message = (payload as { message?: { content?: unknown } }).message;
  return typeof message?.content === "string" ? message.content : "";
}

const localPartialAssistantToolCallId = "__opend_local_partial_assistant__";

function localPartialAssistantMessage(text: string): SessionMessage | undefined {
  const content = text.trim();
  if (!content || !streamingTextLooksLikeFinalAnswer(content)) return undefined;
  return {
    role: "assistant",
    content,
    timestamp: new Date().toISOString(),
    tool_calls: 0,
    engine_call_id: localPartialAssistantToolCallId,
  };
}

function upsertLocalPartialAssistantMessage(
  messages: SessionMessage[],
  text: string,
): SessionMessage[] {
  const message = localPartialAssistantMessage(text);
  if (!message) return messages;
  if (messages.some((item) => messagesAreEquivalent(item, message))) {
    return messages;
  }
  return [...messages, message];
}

function mergeSnapshotMessages(
  existing: SessionMessage[],
  snapshot: SessionMessage[],
): SessionMessage[] {
  const merged = [...snapshot];
  existing.forEach((message, index) => {
    if (!isLocalRetainedMessage(message)) {
      return;
    }
    if (!snapshotHasMaterializedLocalMessage(existing, snapshot, message, index)) {
      const nextSnapshotMessage = existing
        .slice(index + 1)
        .find((item) =>
          snapshot.some((snapshotMessage) =>
            messagesAreEquivalent(snapshotMessage, item),
          ),
        );
      const insertIndex = nextSnapshotMessage
        ? merged.findIndex((item) =>
            messagesAreEquivalent(item, nextSnapshotMessage),
          )
        : -1;
      if (insertIndex >= 0) {
        merged.splice(insertIndex, 0, message);
      } else {
        merged.push(message);
      }
    }
  });
  return merged;
}

function isLocalPartialAssistantMessage(message: SessionMessage) {
  return message.engine_call_id === localPartialAssistantToolCallId;
}

function isLocalSubmittedUserMessage(message: SessionMessage) {
  return (
    message.role === "user" &&
    message.timestamp.startsWith("local-submitted-message-")
  );
}

function isLocalRetainedMessage(message: SessionMessage) {
  return isLocalPartialAssistantMessage(message) || isLocalSubmittedUserMessage(message);
}

function snapshotHasMaterializedLocalMessage(
  existing: SessionMessage[],
  snapshot: SessionMessage[],
  message: SessionMessage,
  messageIndex = existing.indexOf(message),
) {
  if (snapshot.some((item) => messagesAreSameTurn(item, message))) {
    return true;
  }
  const existingBeforeCount = existing
    .slice(0, Math.max(0, messageIndex))
    .filter((item) => messagesAreEquivalent(item, message)).length;
  const snapshotCount = snapshot
    .filter((item) => messagesAreEquivalent(item, message)).length;
  return snapshotCount > existingBeforeCount;
}

function messagesAreEquivalent(left: SessionMessage, right: SessionMessage) {
  return (
    left.role === right.role &&
    left.content.trim() === right.content.trim()
  );
}

function messagesAreSameTurn(left: SessionMessage, right: SessionMessage) {
  return (
    left.role === right.role &&
    left.timestamp === right.timestamp &&
    left.content.trim() === right.content.trim() &&
    (left.engine_call_id ?? "") === (right.engine_call_id ?? "")
  );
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
    timeline: mergeTimelineEvents([...timelineBase, event]),
  };
  const runId = event.run_id ?? runtimeEventRunId(event);
  if (runId) {
    next.activeRunId = runId;
    if (next.pendingAssistantDraft) {
      next.liveRuns = appendLiveRunDraft(
        next.liveRuns,
        runId,
        next.pendingAssistantDraft,
      );
      next.pendingAssistantDraft = "";
    }
    next.liveRuns = upsertLiveRunFromEvent(next.liveRuns, event, runId);
  }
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
    next.pendingAssistantDraft = "";
    next.runActive = false;
    next.submittedMessage = undefined;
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
    next.pendingAssistantDraft = "";
    next.runActive = false;
    next.submittedMessage = undefined;
  }
  if (
    event.type === "task_run_completed" ||
    event.type === "task_run_cancelled" ||
    event.type === "task_run_failed"
  ) {
    next.pendingPermission = undefined;
    next.pendingAssistantDraft = "";
    next.runActive = false;
    next.submittedMessage = undefined;
    if (event.type === "task_run_completed") {
      next.streamingText = "";
    }
  }
  if (
    event.type === "agent_status" &&
    (event.payload as { source?: string }).source !== "frontend"
  ) {
    next.runActive = agentStatusKeepsRunActive(event.payload);
  }
  if (eventStartsToolPhase(event)) {
    next.streamingText = "";
  }
  if (isRunActivityEvent(event) && !eventEndsRun(event)) {
    next.runActive = true;
  }
  if (event.type === "run_activity" && eventEndsRun(event)) {
    const payload = event.payload as Partial<RunActivityPayload>;
    next.pendingPermission = undefined;
    next.runActive = false;
    next.submittedMessage = undefined;
    if (payload.kind === "error" && payload.status === "blocked") {
      next.error = "";
      next.errorDiagnostic = undefined;
    }
  }
  if (event.type === "run_started") {
    next.runActive = true;
  }
  if (event.type === "done") {
    next.pendingPermission = undefined;
    next.streamingText = "";
    next.pendingAssistantDraft = "";
    next.runActive = false;
    next.submittedMessage = undefined;
  }
  if (event.type === "error") {
    next.pendingPermission = undefined;
    next.pendingAssistantDraft = "";
    next.runActive = false;
    next.submittedMessage = undefined;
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

function eventEndsRun(event: RuntimeEvent) {
  if (
    event.type === "done" ||
    event.type === "error" ||
    event.type === "interrupted" ||
    event.type === "cancelled" ||
    event.type === "task_run_completed" ||
    event.type === "task_run_cancelled" ||
    event.type === "task_run_failed"
  ) {
    return true;
  }
  if (event.type !== "run_activity") return false;
  const payload = event.payload as Partial<RunActivityPayload>;
  return (payload.kind === "final_response" || payload.kind === "error") &&
    (payload.status === "succeeded" || payload.status === "failed" || payload.status === "blocked" || payload.status === "cancelled");
}

function agentStatusKeepsRunActive(payload: RuntimeEvent["payload"]) {
  const phase = String((payload as { phase?: unknown }).phase ?? "");
  return phase !== "recoverable_interrupted";
}

function isRunActivityEvent(event: RuntimeEvent) {
  return [
    "assistant_message_completed",
    "run_activity",
    "engine_call_started",
    "engine_call_delta",
    "engine_call_finished",
    "permission_request",
    "permission_resolved",
    "checkpoint_created",
    "context_compacted",
  ].includes(event.type);
}

function eventStartsToolPhase(event: RuntimeEvent) {
  if (
    event.type === "engine_call_started" ||
    event.type === "engine_call_delta"
  ) {
    return true;
  }
  if (event.type !== "assistant_message_completed") {
    return false;
  }
  const message = (event.payload as { message?: { tool_calls?: unknown } }).message;
  return Array.isArray(message?.tool_calls) && message.tool_calls.length > 0;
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

function upsertSubmittedUserMessage(
  messages: SessionMessage[],
  submitted: SessionMessage | undefined,
): SessionMessage[] {
  if (!submitted) return messages;
  if (messages.some((message) => messagesAreSameTurn(message, submitted))) {
    return messages;
  }
  return [...messages, submitted];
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
