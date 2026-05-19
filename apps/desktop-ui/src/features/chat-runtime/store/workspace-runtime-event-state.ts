import type {
  AgentRunStatus,
  AuthorizationLevel,
  ErrorDiagnostic,
  ErrorEnvelope,
  LiveRunView,
  RunActivityPayload,
  RuntimeEvent,
  SessionMessage,
  TaskPlan,
} from "../../../types";
import {
  agentStatusKeepsRunActive,
  eventEndsRun,
  eventStartsToolPhase,
  isRunActivityEvent,
  runtimeEventRunId,
} from "../domain/runtime-event";
import { buildRuntimeProjection } from "./build-runtime-projection";
import {
  appendLiveRunDraft,
  upsertLiveRunFromEvent,
} from "./live-run-state";
import {
  selectPendingPermission,
  selectRuntimeProjectionView,
} from "./projection-selectors";
import { hasTerminalRunEvent } from "./run-event-selectors";
import {
  isBackendRunLifecycleEvent,
  mergeTimelineEvents,
} from "./snapshot-event-selectors";

export interface RuntimeWorkspaceEventState {
  timeline: RuntimeEvent[];
  pendingPermission?: RuntimeEvent;
  streamingText: string;
  liveRuns: Record<string, LiveRunView>;
  activeRunId?: string;
  pendingAssistantDraft: string;
  runActive: boolean;
  submittedMessage?: SessionMessage;
  error: string;
  errorDiagnostic?: ErrorDiagnostic;
}

export interface RuntimePermissionInboxItem {
  requestId: string;
  sessionId?: string;
  event: RuntimeEvent;
}

export interface ApplyRuntimeEventOptions {
  authorizationLevel?: AuthorizationLevel;
  formatError: (error: unknown) => string;
  runtimeInterruptedMessage: string;
  runtimeErrorMessage: string;
}

export interface SessionRunStatusInput {
  timeline: RuntimeEvent[];
  messages: SessionMessage[];
  plan?: TaskPlan;
  pendingPermission?: RuntimeEvent;
  activeRunId?: string;
  runActive: boolean;
  authorizationLevel?: AuthorizationLevel;
}

export interface WorkspaceRunActivityInput {
  timeline: RuntimeEvent[];
  activeRunId?: string;
  backendActiveRunId?: string;
  backendRunMatchesSession?: boolean;
  runActive: boolean;
  pendingPermission?: RuntimeEvent;
}

export interface WorkspaceRunActivityState {
  workspaceRunTerminated: boolean;
  backendRunInCurrentSession: boolean;
  workspaceRunActive: boolean;
  pendingPermissionActive: boolean;
  sessionHasActiveRun: boolean;
  currentRunInProgress: boolean;
}

export function selectPendingPermissionForEvents(
  events: RuntimeEvent[],
  authorizationLevel?: AuthorizationLevel,
): RuntimeEvent | undefined {
  return selectPendingPermission(
    buildRuntimeProjection(events),
    authorizationLevel,
  );
}

export function selectSessionRunStatus(
  input: SessionRunStatusInput,
): AgentRunStatus {
  const projection = buildRuntimeProjection(input.timeline);
  const terminated = hasTerminalRunEvent(input.timeline, input.activeRunId);
  const pendingPermission = terminated
    ? undefined
    : selectPendingPermission(projection, input.authorizationLevel);
  if (pendingPermission) {
    return "blocked";
  }
  const view = selectRuntimeProjectionView(projection, {
    messages: input.messages,
    plan: input.plan,
    pendingPermission,
  }).agentRunView;
  if (terminated) {
    return view.status;
  }
  if (input.runActive) {
    return "running";
  }
  return view.status;
}

export function selectWorkspaceRunActivityState(
  input: WorkspaceRunActivityInput,
): WorkspaceRunActivityState {
  const workspaceRunTerminated = hasTerminalRunEvent(
    input.timeline,
    input.activeRunId ?? input.backendActiveRunId,
  );
  const backendRunInCurrentSession =
    Boolean(input.backendRunMatchesSession) &&
    !hasTerminalRunEvent(
      input.timeline,
      input.backendActiveRunId ?? input.activeRunId,
    );
  const workspaceRunActive = input.runActive && !workspaceRunTerminated;
  const pendingPermissionActive =
    !workspaceRunTerminated && Boolean(input.pendingPermission);
  const sessionHasActiveRun =
    backendRunInCurrentSession ||
    workspaceRunActive ||
    pendingPermissionActive;
  const currentRunInProgress =
    backendRunInCurrentSession ||
    workspaceRunActive ||
    pendingPermissionActive;
  return {
    workspaceRunTerminated,
    backendRunInCurrentSession,
    workspaceRunActive,
    pendingPermissionActive,
    sessionHasActiveRun,
    currentRunInProgress,
  };
}

export function selectActiveRuntimeRunId(
  events: RuntimeEvent[],
  currentActiveRunId?: string,
): string | undefined {
  const latestRunId = latestRuntimeRunId(events);
  if (latestRunId && !hasTerminalRunEvent(events, latestRunId)) {
    return latestRunId;
  }
  if (currentActiveRunId && !hasTerminalRunEvent(events, currentActiveRunId)) {
    return currentActiveRunId;
  }
  return undefined;
}

export function updateRuntimePermissionInboxForEvent<T extends RuntimePermissionInboxItem>(
  inbox: T[],
  event: RuntimeEvent,
  sessionId: string,
): T[] {
  if (eventEndsRun(event)) {
    return inbox.filter((item) => item.sessionId !== sessionId);
  }
  return upsertRuntimePermissionInbox(inbox, event);
}

export function applyRuntimeEventToWorkspaceState<T extends RuntimeWorkspaceEventState>(
  state: T,
  event: RuntimeEvent,
  options: ApplyRuntimeEventOptions,
): T {
  const timelineBase = isBackendRunLifecycleEvent(event)
    ? state.timeline.filter(
        (item) =>
          !(
            item.type === "agent_status" &&
            (item.payload as { source?: string }).source === "frontend"
          ),
      )
    : state.timeline;
  const next: T = {
    ...state,
    timeline: mergeTimelineEvents([...timelineBase, event]),
  };
  const runId = runtimeEventRunId(event);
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
    if (options.authorizationLevel === "full") {
      // Full authorization never displays pending permission.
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
    next.error = options.formatError(
      payload.envelope ??
        payload.error ??
        payload.message ??
        options.runtimeInterruptedMessage,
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
    next.error = options.formatError(
      payload.envelope ?? payload.error ?? options.runtimeErrorMessage,
    );
  }
  return next;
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

function permissionRequestId(event: RuntimeEvent): string | undefined {
  if (event.type === "permission_request") {
    return (event.payload as { id?: string }).id;
  }
  if (event.type === "permission_resolved") {
    return (event.payload as { request_id?: string }).request_id;
  }
  return undefined;
}

function upsertRuntimePermissionInbox<T extends RuntimePermissionInboxItem>(
  inbox: T[],
  event: RuntimeEvent,
): T[] {
  const requestId = permissionRequestId(event);
  if (!requestId) return inbox;
  const next = inbox.filter((item) => item.requestId !== requestId);
  if (event.type === "permission_request") {
    next.push({
      requestId,
      sessionId: event.session_id,
      event,
    } as T);
  }
  return next;
}
