import { t } from "../../../i18n";
import type {
  LiveRunView,
  RunActivityKind,
  RunActivityPayload,
  RunActivityStatus,
  RuntimeEvent,
} from "../../../types";
import { terminalRunActivityStatus } from "../domain/runtime-event";

const liveRunDebugEventLimit = 500;

export function appendLiveRunDraft(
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

export function upsertLiveRunFromEvent(
  liveRuns: Record<string, LiveRunView>,
  event: RuntimeEvent,
  runId: string,
) {
  const existing = liveRuns[runId] ?? emptyLiveRun(runId, event.session_id);
  let next: LiveRunView = {
    ...existing,
    runId,
    sessionId: event.session_id ?? existing.sessionId,
    debugEvents: mergeLiveRunDebugEvents([...existing.debugEvents, event]).slice(
      -liveRunDebugEventLimit,
    ),
  };
  if (event.type === "run_started") {
    next = { ...next, active: true };
  }
  if (event.type === "run_activity") {
    const activity = liveActivityFromEvent(event, runId);
    if (activity) {
      const terminalStatus = terminalRunActivityStatus(event);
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

function messageContentFromPayload(payload: RuntimeEvent["payload"]) {
  const message = (payload as { message?: { content?: unknown } }).message;
  return typeof message?.content === "string" ? message.content : "";
}

function mergeLiveRunDebugEvents(events: RuntimeEvent[]): RuntimeEvent[] {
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

function eventTime(event: RuntimeEvent) {
  if (!event.timestamp) return undefined;
  const parsed = Date.parse(event.timestamp);
  return Number.isFinite(parsed) ? parsed : undefined;
}
