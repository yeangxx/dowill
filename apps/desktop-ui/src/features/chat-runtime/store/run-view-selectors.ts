import { t } from "../../../i18n";
import {
  engineCallCommand,
  engineCallId,
  engineCallName,
  engineCallTarget,
  engineResultCommand,
  engineResultError,
  engineResultExitCode,
  engineResultArtifactRefs,
  engineResultOutput,
  engineResultPath,
  engineResultStatus,
  normalizeRuntimeEvents,
} from "../../../runtimeEventV2";
import {
  terminalRunActivityStatus,
} from "../domain/runtime-event";
import {
  currentRunTerminalEvent,
  isPostTerminalRunStartEvidence,
  isRunTerminalEvent,
  latestRunActivityEvents,
} from "./run-event-selectors";
import type {
  AgentRunView,
  LiveRunActivity,
  LiveRunView,
  PermissionReview,
  RunApprovalItem,
  RunActivityPayload,
  RunActivityVisibility,
  RunFinalConclusion,
  RunOperationItem,
  RunOperationItemKind,
  RunPresentationItemStatus,
  RunPresentationModel,
  RunSummaryBar,
  RunPhaseSummary,
  RunTimelineItem,
  RuntimeEvent,
  SessionMessage,
  TaskPlan,
  UserActivityCurrent,
  UserActivityItem,
  UserActivityStatus,
  UserActivityView,
  VerificationStatus,
  VerificationSummary,
} from "../../../types";

export { latestRunActivityEvents } from "./run-event-selectors";

interface RunViewInput {
  timeline: RuntimeEvent[];
  messages: { role: string; content: string; timestamp?: string }[];
  plan?: TaskPlan;
  pendingPermission?: RuntimeEvent;
}

const terminalEventTypes = new Set([
  "run_started",
  "agent_status",
  "run_activity",
  "engine_call_started",
  "engine_call_delta",
  "engine_call_finished",
  "permission_request",
  "permission_resolved",
  "checkpoint_created",
  "context_compacted",
  "usage_updated",
  "error",
  "cancelled",
  "interrupted",
  "done",
  "task_run_completed",
  "task_run_failed",
  "task_run_cancelled",
]);

const verificationPatterns = [
  /\bcargo\s+(test|check)\b/i,
  /\bnpm\s+run\s+(test|build)\b/i,
  /\bpnpm\s+(test|build)\b/i,
  /\byarn\s+(test|build)\b/i,
  /\btauri(\.cmd)?\s+build\b/i,
];

export function deriveAgentPhase(
  events: RuntimeEvent[],
  pendingPermission?: RuntimeEvent,
): RunPhaseSummary {
  events = normalizeRuntimeEvents(events);
  if (pendingPermission) {
    return {
      label: t("agentWaitingPermission"),
      detail: permissionSummary(pendingPermission),
    };
  }

  const nativeActivities = nativeLiveActivities(events);
  const activity =
    primaryOpenLiveActivity(nativeActivities) ??
    primaryOpenLiveActivity(fallbackLiveActivities(events).filter(isOperationalLiveActivity));
  if (activity?.title.trim()) {
    return {
      label: activity.title,
      detail: liveActivityText(activity),
    };
  }

  const meaningful = events.filter(
    (e) => e.type !== "text_delta" && e.type !== "usage_updated" && e.type !== "engine_call_delta"
  );
  const last = meaningful.at(-1);
  if (!last) return { label: t("agentWorking"), detail: "" };

  const summary = phaseSummary(last);
  const empty = t("empty");
  if (summary === empty) return { label: t("agentWorking"), detail: "" };
  return { label: summary, detail: summary };
}

function phaseSummary(event: RuntimeEvent): string {
  const payload = event.payload;
  const cmd = commandTextFromEvent(event);
  if (cmd) return humanizeToolName(cmd);
  return firstText(
    valueAt(payload, "context.summary"),
    valueAt(payload, "summary"),
    valueAt(payload, "input"),
    valueAt(payload, "error"),
    messageContent(valueAt(payload, "message")),
    t("agentWorking"),
  );
}

export function mergeAssistantTurns(messages: SessionMessage[]): SessionMessage[] {
  const result: SessionMessage[] = [];
  let i = 0;
  while (i < messages.length) {
    const msg = messages[i];
    if (msg.role === "assistant") {
      const parts: string[] = [];
      let timestamp = msg.timestamp;
      let toolCalls = msg.tool_calls;
      let toolCallId = msg.engine_call_id;
      while (i < messages.length && messages[i].role === "assistant") {
        const content = messages[i].content.trim();
        if (content) parts.push(content);
        i++;
      }
      if (parts.length > 0) {
        result.push({
          role: "assistant",
          content: parts.join("\n\n"),
          timestamp,
          tool_calls: toolCalls,
          engine_call_id: toolCallId,
        });
      }
    } else {
      result.push(msg);
      i++;
    }
  }
  return result;
}

export function deriveAgentRunView(input: RunViewInput): AgentRunView {
  const normalizedEvents = normalizeRuntimeEvents(input.timeline)
    .filter((event) => event.type !== "text_delta");
  const events = latestRunActivityEvents(normalizedEvents);
  const timeline = deriveDebugTimeline(events);
  const verification = deriveVerificationSummary(timeline);
  const lastEvent = events.at(-1);
  const terminalEvent = currentRunTerminalEvent(normalizedEvents);
  const finalText = finalAssistantText(input.messages, events);

  if (terminalEvent) {
    const status = agentStatusFromTerminalEvent(terminalEvent);
    if (status) {
      return runView(status, taskTitle(input, events), terminalEvent, events.length, verification, finalText);
    }
  }

  if (input.pendingPermission) {
    const phase = deriveAgentPhase(events, input.pendingPermission);
    return {
      status: "blocked",
      title: taskTitle(input, events),
      summary: permissionSummary(input.pendingPermission),
      last_event: input.pendingPermission,
      event_count: events.length,
      updated_at: input.pendingPermission.timestamp,
      phase,
      verification,
    };
  }

  if (!lastEvent && input.messages.length === 0 && !input.plan) {
    return {
      status: "idle",
      title: t("idle"),
      summary: t("noMessages"),
      event_count: 0,
      phase: { label: t("idle"), detail: t("noMessages") },
      verification,
    };
  }

  if (lastEvent?.type === "error" || lastEvent?.type === "interrupted") {
    return runView("failed", taskTitle(input, events), lastEvent, events.length, verification, finalText);
  }
  if (lastEvent?.type === "cancelled") {
    return runView("cancelled", taskTitle(input, events), lastEvent, events.length, verification, finalText);
  }
  const terminalActivityStatus = terminalRunActivityStatus(lastEvent);
  if (terminalActivityStatus === "failed") {
    return runView("failed", taskTitle(input, events), lastEvent!, events.length, verification, finalText);
  }
  if (terminalActivityStatus === "cancelled") {
    return runView("cancelled", taskTitle(input, events), lastEvent!, events.length, verification, finalText);
  }
  if (terminalActivityStatus === "blocked") {
    return runView("blocked", taskTitle(input, events), lastEvent!, events.length, verification, finalText);
  }
  if (terminalActivityStatus === "succeeded") {
    return runView("complete", taskTitle(input, events), lastEvent!, events.length, verification, finalText);
  }
  const hasDoneEvent = events.some((event) => event.type === "done");
  if (lastEvent && (lastEvent.type === "done" || (lastEvent.type === "usage_updated" && hasDoneEvent))) {
    return runView("complete", taskTitle(input, events), lastEvent, events.length, verification, finalText);
  }
  if (input.plan?.steps.some((step) => step.status === "running")) {
    const phase = deriveAgentPhase(events, input.pendingPermission);
    return {
      status: "planning",
      title: taskTitle(input, events),
      summary: input.plan.goal,
      last_event: lastEvent,
      event_count: events.length,
      updated_at: lastEvent?.timestamp,
      final_text: finalText,
      phase,
      verification,
    };
  }
  if (lastEvent) {
    const phase = deriveAgentPhase(events, input.pendingPermission);
    return {
      status: "running",
      title: taskTitle(input, events),
      summary: eventSummary(lastEvent),
      last_event: lastEvent,
      event_count: events.length,
      updated_at: lastEvent?.timestamp,
      final_text: finalText,
      phase,
      verification,
    };
  }
  return {
    status: "idle",
    title: t("idle"),
    summary: input.plan?.goal ?? t("noMessages"),
    event_count: events.length,
    final_text: finalText,
    phase: { label: t("idle"), detail: input.plan?.goal ?? t("noMessages") },
    verification,
  };
}

export function deriveRunTimeline(events: RuntimeEvent[]): RunTimelineItem[] {
  return deriveDebugTimeline(events);
}

export function deriveDebugTimeline(events: RuntimeEvent[]): RunTimelineItem[] {
  events = normalizeRuntimeEvents(events);
  // Build engine_call_id to action name map so finished engine calls can resolve the action name.
  const toolCallNames = new Map<string, string>();
  for (const e of events) {
    if (e.type === "engine_call_started") {
      const id = engineCallId(e);
      const name = engineCallName(e);
      if (id && name) toolCallNames.set(id, name);
    }
  }
  return events
    .filter((event) => event.type !== "text_delta" && event.type !== "engine_call_delta")
    .filter((event) => terminalEventTypes.has(event.type) || isCommandLike(event.payload))
    .map((event, index) => {
      const command = commandTextFromEvent(event);
      const exitCode = engineResultExitCode(event) ??
        numberValue(event.payload, ["exit_code", "exitCode", "code", "result.exit_code"]);
      const status = statusText(event, exitCode);
      return {
        id: event.id ?? `${event.sequence ?? index}-${event.type}-${event.timestamp ?? ""}`,
        type: event.type,
        kind: eventKind(event, command),
        title: itemTitle(event, command, toolCallNames),
        detail: timelineItemDetail(event),
        timestamp: event.timestamp,
        status,
        command,
        cwd: stringPath(event.payload, ["cwd", "working_directory", "workingDirectory"]),
        exit_code: exitCode,
        duration_ms: numberValue(event.payload, ["duration_ms", "durationMs", "elapsed_ms"]),
        artifact_refs: engineResultArtifactRefs(event) as unknown as RunTimelineItem["artifact_refs"],
        payload: event.payload,
      };
    });
}

export function deriveUserActivityTimeline(events: RuntimeEvent[]): UserActivityItem[] {
  return deriveUserActivityView(events).milestones;
}

export function deriveUserActivityView(events: RuntimeEvent[]): UserActivityView {
  events = normalizeRuntimeEvents(events);
  const activityEvents = latestRunActivityEvents(events);
  const state = createRunEvidenceState(events.length);
  let fallbackStatus: UserActivityCurrent | undefined;

  activityEvents.forEach((event, index) => {
    const sequence = event.sequence ?? index;
    if (event.type === "text_delta" || event.type === "usage_updated" || event.type === "engine_call_delta") {
      return;
    }

    if (event.type === "run_started") {
      state.runStarted = true;
      fallbackStatus = currentFromEvent(event, t("activityRequestStarted"), t("agentWorking"), "running", sequence);
      return;
    }

    if (event.type === "agent_status") {
      fallbackStatus = currentFromEvent(
        event,
        userAgentStatusTitleFromEvent(event),
        userAgentStatusDetailFromEvent(event),
        "running",
        sequence,
      );
      return;
    }

    if (event.type === "engine_call_started") {
      const tool = toolCallEvidence(event, sequence);
      if (tool) {
        state.openTools.set(tool.id, tool);
        state.toolCount += 1;
        const operation = operationFromToolStart(tool, event);
        if (operation) {
          state.operations.push(operation);
        }
      }
      return;
    }

    if (event.type === "engine_call_finished") {
      const result = toolResultEvidence(event, sequence, state.openTools);
      if (result.completedTool) {
        state.openTools.delete(result.completedTool.id);
      }
      if (result.displayTool) {
        const operation = operationFromToolResult(result.displayTool, event, result.status);
        if (operation) state.operations.push(operation);
      }
      recordCompletedToolCategory(state, result.category);
      if (result.category === "command") {
        state.commandCount += 1;
      }
      if (result.category === "verification") {
        state.commandCount += 1;
        state.verificationCount += 1;
        state.latestVerification = userActivityFromEvent(
          event,
          "verification",
          verificationTitle(result.status),
          t("verification"),
          result.status,
          state.verificationCount,
        );
      }
      if (result.category === "edit" && result.status === "passed" && result.changedPath) {
        state.changedFiles.add(result.changedPath);
      }
      return;
    }

    if (event.type === "checkpoint_created") {
      state.checkpointCreated = event;
      return;
    }

    if (event.type === "permission_request") {
      const id = permissionRequestId(event) ?? `permission-${sequence}`;
      state.pendingPermissions.set(id, event);
      state.permissionRequests.set(id, event);
      state.permissionCount += 1;
      state.operations.push({
          ...userActivityFromEvent(
            event,
            "permission",
            t("activityWaitingPermission"),
            permissionRequestOperationDetail(event),
            "blocked",
            state.permissionCount,
          ),
        id: permissionOperationId(id),
      });
      return;
    }

    if (event.type === "permission_resolved") {
      const id = permissionResolvedId(event);
      if (id) state.pendingPermissions.delete(id);
      if (id) {
        const request = state.permissionRequests.get(id);
        state.operations.push({
          ...userActivityFromEvent(
            event,
            "permission",
            permissionResolvedTitle(event),
            permissionResolvedOperationDetail(event, request),
            permissionResolvedStatus(event),
          ),
          id: permissionOperationId(id),
        });
      }
      return;
    }

    if (terminalRunActivityStatus(event) !== undefined) {
      state.terminal = userActivityFromTerminalRunActivity(event);
      return;
    }

    if (isRunTerminalEvent(event)) {
      state.terminal = userActivityFromTerminal(event);
    }
  });

  const milestones = buildUserActivityMilestones(state);
  const operations = buildUserActivityOperations(state);
  const current = deriveUserActivityCurrent(state, fallbackStatus);
  return {
    current,
    milestones,
    operations,
    operationSummary: buildUserOperationSummary(state),
    metrics: {
      inspectedCount: state.inspectedCount,
      projectInspectCount: state.projectInspectCount,
      fileReadCount: state.fileReadCount,
      codeSearchCount: state.codeSearchCount,
      webSearchCount: state.webSearchCount,
      webPageCount: state.webPageCount,
      toolCount: state.toolCount,
      commandCount: state.commandCount,
      operationCount: state.toolCount,
      changedFileCount: state.changedFiles.size,
      verificationCount: state.verificationCount,
      permissionCount: state.permissionCount,
    },
    status: current.status,
    terminal: state.terminal,
    debugCount: state.debugCount,
  };
}

export function deriveRunningAssistantText(
  events: RuntimeEvent[],
  activityView = deriveUserActivityView(events),
): string {
  const activityEvents = latestRunActivityEvents(events);
  if (activityEvents.some((event) => isRunTerminalEvent(event))) return "";

  const narrationEvent = latestProgressNarrationEvent(activityEvents);
  if (narrationEvent) return safeAssistantNarration(eventSummary(narrationEvent));

  const current = activityView.current;
  if (current.status !== "running" && current.status !== "blocked") return "";
  if (current.title === t("agentReady")) return "";

  const detail =
    safeAssistantNarration(current.detail) ||
    safeAssistantNarration(activityMetricDetail(activityView));
  return [current.title, detail].filter(Boolean).join(" - ");
}

export function deriveLiveRunView({
  events,
  messages,
  liveRuns = {},
  activeRunId,
  runActive = false,
}: {
  events: RuntimeEvent[];
  messages: SessionMessage[];
  liveRuns?: Record<string, LiveRunView>;
  activeRunId?: string;
  runActive?: boolean;
}): LiveRunView {
  const runId = activeRunId ?? latestRunId(events) ?? Object.keys(liveRuns).at(-1);
  const hasRealRunId = Boolean(runId && runId !== "__pending__");
  const latestEvents = latestRunActivityEvents(events);
  const runEvents = hasRealRunId
    ? latestEvents.filter((event) => {
      const scopedRunId = eventRunId(event);
      return !scopedRunId || scopedRunId === runId;
    })
    : latestEvents;
  const stored = runId ? liveRuns[runId] : undefined;
  const nativeActivities = nativeLiveActivities(runEvents, runId);
  const storedActivities = stored?.activities ?? [];
  const mergedNativeActivities = mergeLiveActivities(storedActivities, nativeActivities);
  const hasNativeActivity = mergedNativeActivities.length > 0 || Boolean(stored?.hasNativeActivity);
  const fallbackActivities = fallbackLiveActivities(runEvents, runId);
  const activities = hasNativeActivity
    ? mergeLiveActivities(mergedNativeActivities, fallbackActivities)
    : fallbackActivities;
  const eventTerminalStatus = liveTerminalStatus(runEvents);
  const hasOpenActivity = hasOpenLiveActivity(activities);
  const hasFreshActivity = runEvents.some(isPostTerminalRunStartEvidence);
  const terminalStatus = hasOpenActivity
    ? undefined
    : eventTerminalStatus ?? (hasFreshActivity ? undefined : stored?.terminalStatus);
  const active = (runActive || hasOpenLiveActivity(activities)) && terminalStatus === undefined;
  const assistantDraft = active
    ? stored?.assistantDraft || safeAssistantNarration(eventSummary(latestProgressNarrationEvent(runEvents)))
    : "";
  const debugEvents = runEvents.filter((event) => event.type !== "text_delta");
  const finalText = finalAssistantText(messages, runEvents) || stored?.finalText || "";
  const presentation = deriveRunPresentationModel({
    activities,
    events: runEvents,
    finalText,
    terminalStatus,
    active,
    assistantDraft,
  });
  return {
    runId,
    sessionId: runEvents.find((event) => event.session_id)?.session_id ?? stored?.sessionId,
    active,
    terminalStatus,
    assistantDraft,
    finalText,
    summary: liveRunSummary(activities, terminalStatus, active, assistantDraft),
    activities,
    debugEvents,
    hasNativeActivity,
    presentation,
  };
}

export function deriveRunPresentationModel({
  activities,
  events,
  finalText,
  terminalStatus,
  active,
  assistantDraft = "",
}: {
  activities: LiveRunActivity[];
  events: RuntimeEvent[];
  finalText?: string;
  terminalStatus?: LiveRunView["terminalStatus"];
  active?: boolean;
  assistantDraft?: string;
}): RunPresentationModel {
  const operationItems = activities
    .filter((activity) => activity.visibility !== "debug")
    .filter(isPresentationOperation)
    .map(operationItemFromActivity)
    .filter((item): item is RunOperationItem => item !== undefined)
    .map((item) => closePresentationItem(item, terminalStatus));
  const approvalItems = activities
    .filter((activity) => activity.visibility !== "debug")
    .filter((activity) => activity.kind === "permission")
    .map(approvalItemFromActivity)
    .filter((item): item is RunApprovalItem => item !== undefined)
    .map((item) => closePresentationItem(item, terminalStatus));
  const finalConclusion = finalConclusionFromRun(
    terminalStatus,
    events,
    finalText,
    activities,
  );
  const summaryBar = buildSummaryBar({
    operationItems,
    approvalItems,
    finalConclusion,
    terminalStatus,
    active,
    assistantDraft,
  });
  return {
    summaryBar,
    operationItems,
    approvalItems,
    finalConclusion,
    retained: Boolean(finalConclusion),
  };
}

function isPresentationOperation(activity: LiveRunActivity): boolean {
  return (
    activity.kind === "project_scan" ||
    activity.kind === "file_read" ||
    activity.kind === "code_search" ||
    activity.kind === "web_search" ||
    activity.kind === "web_read" ||
    activity.kind === "file_edit" ||
    activity.kind === "command" ||
    activity.kind === "verification"
  );
}

function operationItemFromActivity(
  activity: LiveRunActivity,
): RunOperationItem | undefined {
  const target = presentationTarget(activity);
  if (!target) return undefined;
  return {
    id: activity.id,
    kind: operationKind(activity.kind),
    title: activity.title,
    target,
    detail: presentationDetail(activity, target),
    status: presentationStatus(activity.status),
    timestamp: activity.timestamp,
    evidence: {
      toolCallId: activity.toolCallId,
      eventId: activity.id,
    },
  };
}

function approvalItemFromActivity(
  activity: LiveRunActivity,
): RunApprovalItem | undefined {
  const target = presentationTarget(activity);
  if (!target) return undefined;
  return {
    id: activity.id,
    title: activity.title,
    target,
    detail: presentationDetail(activity, target),
    status: presentationStatus(activity.status),
    timestamp: activity.timestamp,
    evidence: {
      toolCallId: activity.toolCallId,
      eventId: activity.id,
    },
  };
}

function buildSummaryBar({
  operationItems,
  approvalItems,
  finalConclusion,
  terminalStatus,
  active,
  assistantDraft,
}: {
  operationItems: RunOperationItem[];
  approvalItems: RunApprovalItem[];
  finalConclusion?: RunFinalConclusion;
  terminalStatus?: LiveRunView["terminalStatus"];
  active?: boolean;
  assistantDraft?: string;
}): RunSummaryBar {
  const failed = terminalStatus === "succeeded"
    ? undefined
    : [...operationItems, ...approvalItems]
        .slice()
        .reverse()
        .find((item) => item.status === "failed" || item.status === "blocked");
  const running = terminalStatus ? undefined : operationItems
    .slice()
    .reverse()
    .find((item) => item.status === "running");
  const recent = operationItems
    .slice()
    .reverse()
    .find((item) => item.status === "done") ?? operationItems.at(-1);
  const primary = failed ?? running ?? recent;
  const countedOperations = terminalStatus
    ? operationItems
    : operationItems.filter((item) => item.status !== "running");
  const count = countedOperations.length;
  if (primary) {
    return {
      title: primary.title,
      detail: primary.target || primary.detail,
      status: primary.status,
      count,
    };
  }
  if (finalConclusion) {
    return {
      title: conclusionSummaryTitle(finalConclusion.type),
      detail: finalConclusion.type === "success" ? "" : finalConclusion.text,
      status: conclusionStatus(finalConclusion.type),
      count,
    };
  }
  return {
    title: active ? t("agentWorking") : terminalStatus ? t("runComplete") : t("agentReady"),
    detail: assistantDraft?.trim() ?? "",
    status: active ? "running" : "done",
    count,
  };
}

function finalConclusionFromRun(
  terminalStatus: LiveRunView["terminalStatus"] | undefined,
  events: RuntimeEvent[],
  finalText: string | undefined,
  activities: LiveRunActivity[],
): RunFinalConclusion | undefined {
  if (!terminalStatus) return undefined;
  const terminalEvent = [...events].reverse().find(isRunTerminalEvent);
  const sourceEventId = terminalEvent?.id ?? terminalEvent?.type;
  if (terminalStatus === "succeeded") {
    return {
      type: "success",
      text: userSafeConclusion(finalText) || t("runComplete"),
      sourceEventId,
    };
  }
  if (terminalStatus === "cancelled") {
    return {
      type: "cancelled",
      text: terminalEvent ? eventSummary(terminalEvent) : t("agentStopped"),
      sourceEventId,
    };
  }
  const blocked = terminalStatus === "blocked";
  return {
    type: blocked ? "blocked" : "failed",
    text:
      terminalEvent && eventSummary(terminalEvent) !== terminalEvent.type
        ? eventSummary(terminalEvent)
        : activities
            .slice()
            .reverse()
            .find((activity) => activity.status === "failed" || activity.status === "blocked")
            ?.title ?? t("agentNeedsAttention"),
    sourceEventId,
  };
}

function operationKind(kind: LiveRunActivity["kind"]): RunOperationItemKind {
  if (kind === "project_scan") return "project_scan";
  if (kind === "file_read") return "read_file";
  if (kind === "code_search") return "search_files";
  if (kind === "web_search") return "web_search";
  if (kind === "web_read") return "web_read";
  if (kind === "file_edit") return "edit_file";
  if (kind === "command") return "run_command";
  if (kind === "verification") return "verification";
  return "tool";
}

function presentationStatus(status: LiveRunActivity["status"]): RunPresentationItemStatus {
  if (status === "failed" || status === "cancelled") return "failed";
  if (status === "blocked") return "blocked";
  if (status === "succeeded") return "done";
  return "running";
}

function conclusionStatus(type: RunFinalConclusion["type"]): RunPresentationItemStatus {
  if (type === "failed" || type === "cancelled") return "failed";
  if (type === "blocked") return "blocked";
  return "done";
}

function conclusionSummaryTitle(type: RunFinalConclusion["type"]) {
  if (type === "success") return t("runComplete");
  if (type === "cancelled") return t("agentStopped");
  if (type === "blocked") return t("blocked");
  return t("agentNeedsAttention");
}

function closePresentationItem<T extends RunOperationItem | RunApprovalItem>(
  item: T,
  terminalStatus: LiveRunView["terminalStatus"] | undefined,
): T {
  if (!terminalStatus || (item.status !== "running" && item.status !== "blocked")) {
    return item;
  }
  if (terminalStatus === "succeeded") {
    return { ...item, status: "done" };
  }
  if (terminalStatus === "blocked") {
    return { ...item, status: "blocked" };
  }
  return { ...item, status: "failed" };
}

function presentationTarget(activity: LiveRunActivity): string {
  return userSafeDetail(activity.target) ||
    userSafeDetail(activity.detail) ||
    fallbackTargetForActivity(activity);
}

function presentationDetail(activity: LiveRunActivity, target: string): string {
  const detail = userSafeDetail(activity.detail);
  if (detail && detail !== target) return detail;
  if (activity.durationMs !== undefined) return `${activity.durationMs} ms`;
  return "";
}

function fallbackTargetForActivity(activity: LiveRunActivity): string {
  if (activity.kind === "project_scan") return ".";
  return "";
}

function userSafeConclusion(value?: string) {
  const text = value?.trim() ?? "";
  if (!text) return "";
  if (text.length > 180) return `${text.slice(0, 177).trimEnd()}...`;
  return text;
}

function nativeLiveActivities(events: RuntimeEvent[], fallbackRunId?: string): LiveRunActivity[] {
  const byId = new Map<string, LiveRunActivity>();
  for (const event of events) {
    if (event.type !== "run_activity") continue;
    const payload = event.payload as Partial<RunActivityPayload>;
    if (!payload.activity_id || !payload.kind || !payload.status) continue;
    byId.set(payload.activity_id, {
      id: payload.activity_id,
      runId: eventRunId(event) ?? fallbackRunId ?? "",
      kind: payload.kind,
      status: payload.status,
      title: localizedRunActivityTitle(payload),
      detail: userSafeDetail(String(payload.detail ?? "")),
      target: userSafeDetail(String(payload.target ?? "")),
      visibility: payload.visibility ?? "user",
      timestamp: event.timestamp,
      toolCallId: payload.engine_call_id,
      permissionRequestId: payload.permission_request_id,
      durationMs: payload.duration_ms,
    });
  }
  return [...byId.values()].filter((activity) => activity.visibility !== "debug");
}

function mergeLiveActivities(
  storedActivities: LiveRunActivity[],
  nativeActivities: LiveRunActivity[],
) {
  if (storedActivities.length === 0) return nativeActivities;
  if (nativeActivities.length === 0) return storedActivities;
  const merged = storedActivities.slice();
  for (const activity of nativeActivities) {
    const index = merged.findIndex((item) => item.id === activity.id);
    if (index >= 0) {
      merged[index] = activity;
    } else {
      merged.push(activity);
    }
  }
  return merged;
}

function fallbackLiveActivities(events: RuntimeEvent[], runId?: string): LiveRunActivity[] {
  const operations: LiveRunActivity[] = deriveUserActivityView(events).operations.map((item) => ({
    id: item.id,
    runId: runId ?? "",
    kind: liveKindFromUserActivity(item.kind),
    status: liveStatusFromUserActivity(item.status),
    title: item.title,
    detail: item.detail,
    target: item.detail,
    visibility: item.kind === "permission" ? "summary" as RunActivityVisibility : "user" as RunActivityVisibility,
    timestamp: item.timestamp,
  }));
  if (operations.length > 0) return operations;
  return operations;
}

function localizedRunActivityTitle(payload: Partial<RunActivityPayload>) {
  const status = payload.status;
  switch (payload.kind) {
    case "request":
      return status === "succeeded" ? t("activityRequestAccepted") : t("agentSubmitted");
    case "project_scan":
      return status === "running" ? t("activityInspectingProject") : t("activityInspectedProject");
    case "file_read":
      return status === "running" ? t("activityReadingFiles") : t("activityReadFiles");
    case "code_search":
      return status === "running" ? t("activitySearchingCode") : t("activitySearchedCode");
    case "web_search":
      return status === "failed" ? `${t("activitySearchedWeb")} ${t("failed")}` : status === "running" ? t("activitySearchingWeb") : t("activitySearchedWeb");
    case "web_read":
      return status === "failed" ? `${t("activityReadWebPage")} ${t("failed")}` : status === "running" ? t("activityReadingWebPage") : t("activityReadWebPage");
    case "file_edit":
      return status === "failed" ? t("activityFileEditFailed") : status === "running" ? t("activityEditingFiles") : t("activityEditedFiles");
    case "command":
      return status === "failed" ? t("activityCommandFailed") : status === "running" ? t("activityRunningCommand") : t("activityCommandCompleted");
    case "verification":
      return status === "failed" ? t("failedVerification") : status === "running" ? t("activityVerifying") : t("passedVerification");
    case "permission":
      return status === "blocked" ? t("activityWaitingPermission") : status === "failed" ? t("activityPermissionDenied") : t("activityPermissionApproved");
    case "final_response":
      return t("activityFinalResponseReady");
    case "error":
      if (status === "blocked") return t("runtimeInterruptedRecoverable");
      return status === "cancelled" ? t("agentStopped") : t("agentNeedsAttention");
    default:
      return payload.title || t("agentWorking");
  }
}

function liveKindFromUserActivity(kind: UserActivityItem["kind"]): LiveRunActivity["kind"] {
  if (kind === "inspect") return "project_scan";
  if (kind === "read") return "file_read";
  if (kind === "search") return "code_search";
  if (kind === "web") return "web_search";
  if (kind === "file") return "file_edit";
  if (kind === "command") return "command";
  if (kind === "verification") return "verification";
  if (kind === "permission") return "permission";
  if (kind === "failed") return "error";
  return "thinking";
}

function liveStatusFromUserActivity(status: UserActivityItem["status"]): LiveRunActivity["status"] {
  if (status === "running") return "running";
  if (status === "failed") return "failed";
  if (status === "blocked") return "blocked";
  if (status === "cancelled") return "cancelled";
  return "succeeded";
}

function liveTerminalStatus(events: RuntimeEvent[]): LiveRunView["terminalStatus"] {
  const terminalIndex = findLastIndex(events, isRunTerminalEvent);
  if (terminalIndex < 0) return undefined;
  if (events.slice(terminalIndex + 1).some(isPostTerminalRunStartEvidence)) {
    return undefined;
  }
  const terminal = events[terminalIndex];
  if (!terminal) return undefined;
  if (terminal.type === "done") return "succeeded";
  if (terminal.type === "cancelled") return "cancelled";
  const terminalActivity = terminalRunActivityStatus(terminal);
  if (terminalActivity) return terminalActivity;
  return "failed";
}

function hasOpenLiveActivity(activities: LiveRunActivity[]) {
  return activities.some((activity) =>
    isOperationalLiveActivity(activity) &&
    (activity.status === "running" || activity.status === "blocked" || activity.status === "queued")
  );
}

function findLastIndex<T>(items: T[], predicate: (item: T) => boolean): number {
  for (let index = items.length - 1; index >= 0; index -= 1) {
    if (predicate(items[index])) return index;
  }
  return -1;
}

function liveRunSummary(
  activities: LiveRunActivity[],
  terminalStatus: LiveRunView["terminalStatus"],
  active: boolean,
  assistantDraft = "",
) {
  const visible = activities.filter((activity) => activity.visibility !== "debug");
  const completedCount = visible.filter((activity) => activity.status === "succeeded").length;
  const count = completedCount > 0 ? completedCount : visible.length;
  const countLabel = count > 0 ? `${count} ${t("actions")}` : "";
  if (terminalStatus === "failed") {
    return [...visible].reverse().find((activity) => activity.status === "failed")?.title ?? t("agentNeedsAttention");
  }
  if (terminalStatus === "blocked") {
    return [...visible].reverse().find((activity) => activity.status === "blocked")?.title ?? t("runtimeInterruptedRecoverable");
  }
  if (terminalStatus === "cancelled") return t("agentStopped");
  if (terminalStatus === "succeeded") {
    const completed = visible.filter((activity) =>
      isOperationalLiveActivity(activity) && activity.status === "succeeded"
    ).length;
    return completed > 0 ? `${t("runComplete")} - ${completed} ${t("actions")}` : t("runComplete");
  }
  const operationalVisible = visible.filter(isOperationalLiveActivity);
  const current = primaryLiveActivity(operationalVisible);
  if (current) {
    return [
      [current.title, current.target || current.detail].filter(Boolean).join(" - "),
      countLabel,
    ].filter(Boolean).join(" - ");
  }
  const latest = [...operationalVisible].reverse().find((activity) => activity.status === "succeeded");
  if (latest) {
    return [
      [latest.title, latest.target || latest.detail].filter(Boolean).join(" - "),
      countLabel,
    ].filter(Boolean).join(" - ");
  }
  return active ? (assistantDraft.trim() || t("agentWorking")) : "";
}

function primaryLiveActivity(
  activities: LiveRunActivity[],
): LiveRunActivity | undefined {
  const visible = activities.filter((activity) => activity.visibility !== "debug");
  const newestFirst = visible.slice().reverse();
  const blocking = newestFirst.find((activity) =>
    activity.status === "failed" ||
    activity.status === "cancelled" ||
    activity.status === "blocked"
  );
  if (blocking) return blocking;

  const operational = newestFirst.filter(isOperationalLiveActivity);
  return operational.find((activity) =>
    activity.status === "running" || activity.status === "queued"
  ) ?? operational[0] ?? newestFirst.find((activity) =>
    activity.status === "running" || activity.status === "queued"
  ) ?? newestFirst[0];
}

function primaryOpenLiveActivity(
  activities: LiveRunActivity[],
): LiveRunActivity | undefined {
  const open = activities.filter((activity) =>
    activity.status === "running" ||
    activity.status === "queued" ||
    activity.status === "blocked" ||
    activity.status === "failed" ||
    activity.status === "cancelled"
  );
  return primaryLiveActivity(open);
}

function isOperationalLiveActivity(activity: LiveRunActivity) {
  return activity.kind !== "request" &&
    activity.kind !== "thinking" &&
    activity.kind !== "final_response";
}

function liveActivityText(activity: LiveRunActivity) {
  return activity.target.trim() || activity.detail.trim();
}

function latestRunId(events: RuntimeEvent[]) {
  return [...events].reverse().map(eventRunId).find(Boolean);
}

function eventRunId(event: RuntimeEvent) {
  const payload = event.payload as { run_id?: string; runId?: string };
  return event.run_id ?? payload.run_id ?? payload.runId;
}

export function deriveVerificationSummary(items: RunTimelineItem[]): VerificationSummary {
  const commands = items.filter((item) => item.command && verificationPatterns.some((pattern) => pattern.test(item.command!)));
  const failed = commands.filter((item) => typeof item.exit_code === "number" && item.exit_code !== 0).length;
  const passed = commands.filter((item) => item.exit_code === 0).length;
  let status: VerificationStatus = "unknown";
  let message = t("noVerification");
  if (commands.length > 0 && failed > 0) {
    status = "failed";
    message = t("failedVerification");
  } else if (commands.length > 0 && passed === commands.length) {
    status = "passed";
    message = t("passedVerification");
  } else if (commands.length > 0) {
    message = t("unknownVerification");
  }
  return { status, total: commands.length, passed, failed, commands, message };
}

export function derivePermissionReview(event: RuntimeEvent | undefined): PermissionReview | undefined {
  if (!event) return undefined;
  const payload = event.payload;
  const humanized = humanizePermissionAction(payload);
  const planStep = permissionPlanStepReview(valueAt(payload, "context.task_run_step"));
  return {
    request_id: firstString(payload, ["id", "request_id", "requestId"]),
    action: humanized.title,
    risk: firstText(valueAt(payload, "risk"), t("riskUnknown")),
    reason: firstText(valueAt(payload, "reason"), valueAt(payload, "context.reason"), ""),
    affected: humanized.detail || firstText(valueAt(payload, "context.summary"), valueAt(payload, "path"), ""),
    dangerous: Boolean(valueAt(payload, "dangerous")),
    toolName: firstOptionalText(
      valueAt(payload, "context.tool_name"),
      valueAt(payload, "tool_name"),
      valueAt(payload, "action.call.name"),
    ),
    engine: firstOptionalText(
      valueAt(payload, "context.engine_id"),
      valueAt(payload, "context.engine"),
      valueAt(payload, "context.owner"),
      valueAt(payload, "context.tool.engine_id"),
    ),
    capabilities: stringList(
      valueAt(payload, "context.capability_tags"),
      valueAt(payload, "context.tool.capability_tags"),
      valueAt(payload, "capability_tags"),
    ),
    sideEffects: stringList(
      valueAt(payload, "context.side_effects"),
      valueAt(payload, "context.tool.side_effects"),
      valueAt(payload, "side_effects"),
    ),
    planStep,
    payload,
  };
}

function permissionPlanStepReview(value: unknown): PermissionReview["planStep"] {
  if (typeof value !== "object" || value === null) return undefined;
  const step = value as Record<string, unknown>;
  const review = {
    planId: firstOptionalText(step.plan_id),
    stepId: firstOptionalText(step.step_id),
    title: firstOptionalText(step.title),
    kind: firstOptionalText(step.kind),
    risk: firstOptionalText(step.risk),
    targetRefs: stringList(step.target_refs),
    expectedEffects: stringList(step.expected_effects),
    doneWhen: stringList(step.done_when),
    allowedToolGroups: stringList(step.allowed_tool_groups),
    allowedCapabilityTags: stringList(step.allowed_capability_tags),
  };
  return review.planId ||
      review.stepId ||
      review.title ||
      review.kind ||
      review.risk ||
      review.targetRefs.length ||
      review.expectedEffects.length ||
      review.doneWhen.length ||
      review.allowedToolGroups.length ||
      review.allowedCapabilityTags.length
    ? review
    : undefined;
}

/** Convert a structured Action payload to a human-readable title + detail pair. */
function humanizePermissionAction(payload: Record<string, unknown>): { title: string; detail: string } {
  const act = valueAt(payload, "action");
  if (!act || typeof act !== "object") {
    return { title: t("permission"), detail: "" };
  }
  const action = act as Record<string, unknown>;
  const kind = String(action.kind ?? "");
  switch (kind) {
    case "read": {
      return { title: t("permissionActionRead"), detail: trimPath(String(action.target ?? "")) };
    }
    case "write":
    case "file_write": {
      return { title: t("permissionActionWrite"), detail: trimPath(String(action.path ?? "")) };
    }
    case "patch": {
      return { title: t("permissionActionPatch"), detail: trimPath(String(action.path ?? "")) };
    }
    case "shell": {
      return humanizeCommandText(String(action.command ?? ""));
    }
    case "command": {
      const cmdArr = action.command;
      const cmd = Array.isArray(cmdArr) ? (cmdArr as string[]).join(" ") : String(cmdArr ?? "");
      return humanizeCommandText(cmd);
    }
    case "plugin": {
      return { title: t("permissionActionPlugin"), detail: String(action.name ?? "") };
    }
    case "tool_call": {
      const call = action.call as Record<string, unknown> | undefined;
      return { title: t("permissionActionPlugin"), detail: String(call?.name ?? "") };
    }
    default:
      return { title: t("permission"), detail: "" };
  }
}

function trimPath(path: string): string {
  if (!path) return "";
  const parts = path.replace(/\\/g, "/").split("/").filter(Boolean);
  if (parts.length <= 2) return parts.join("/") || path;
  return "\u2026/" + parts.slice(-2).join("/");
}

/**
 * Convert a raw tool name or shell command to a human-readable label.
 * Shell commands (contain spaces) are returned as-is.
 */
function humanizeToolName(name: string): string {
  if (name.includes(" ")) return name; // already a shell command phrase
  const n = normalizeToolName(name);
  if (/^(read_file|read_files|get_file|view_file|cat)$/.test(n)) return t("toolReadFile");
  if (/^(write_file|create_file|save_file|write_to_file|overwrite_file)$/.test(n)) return t("toolWriteFile");
  if (/^(str_replace_in_file|str_replace|replace_in_file|patch_file|edit_file|apply_diff|apply_patch|insert_content|multi_replace|multi_replace_string_in_file)$/.test(n)) return t("toolEditFile");
  if (/^(search_files|symbol_search|grep_search|file_search|find_files|search_in_file|search_file|semantic_search|ripgrep|rg)$/.test(n)) return t("toolSearchFiles");
  if (/^(list_dir|list_directory|list_files|read_directory|read_directory_tree|project_graph)$/.test(n)) return t("toolListDirectory");
  if (/^(run_command|run_terminal_command|execute_command|bash|shell|run_in_terminal)$/.test(n)) return t("toolRunCommand");
  if (/^(search_research|search_provider_status|search_extract_structured|web_research|web_provider_status|web_search|search_web|search_internet|brave_search|search_query|web_search_query|browser_search|openai_search)$/.test(n)) return t("toolWebSearch");
  if (/^(search_open_source|search_browser_open_source|search_crawl_site|web_open_page|web_open_page_browser|web_source_open|web_extract_links|web_explore|web_extract_api_spec|fetch_url|fetch_webpage|read_url|read_webpage|get_url|open_url|open_page|browser_open)$/.test(n)) return t("toolFetchUrl");
  if (/^(get_memory|read_memory|memory_read)$/.test(n)) return t("toolGetMemory");
  if (/^(write_memory|update_memory|save_memory|memory_write|create_memory)$/.test(n)) return t("toolWriteMemory");
  // Unknown tool: snake_case to space-separated words so it's at least readable
  return name.replace(/_/g, " ");
}

function humanizeCommandText(cmd: string): { title: string; detail: string } {
  const c = cmd.trim();
  // Package installation
  if (/^npm\s+(i|install)\b/.test(c)) {
    const pkgs = c.replace(/^npm\s+(?:i|install)\s+/, "").replace(/\s*--\S+/g, "").trim();
    return { title: t("permissionCmdInstallDeps"), detail: pkgs };
  }
  if (/^(yarn|pnpm)\s+add\b/.test(c)) {
    const pkgs = c.replace(/^(?:yarn|pnpm)\s+add\s+/, "").replace(/\s*--\S+/g, "").trim();
    return { title: t("permissionCmdInstallDeps"), detail: pkgs };
  }
  // Script execution
  if (/^npm\s+run\b/.test(c)) {
    return { title: t("permissionCmdRunScript"), detail: c.replace(/^npm\s+run\s+/, "").split(/\s/)[0] };
  }
  if (/^(yarn|pnpm)\s+run\b/.test(c)) {
    return { title: t("permissionCmdRunScript"), detail: c.replace(/^(?:yarn|pnpm)\s+run\s+/, "").split(/\s/)[0] };
  }
  // Build/test shorthands
  if (/^(npm|yarn|pnpm)\s+build\b/.test(c)) return { title: t("permissionCmdBuild"), detail: "" };
  if (/^(npm|yarn|pnpm)\s+test\b/.test(c)) return { title: t("permissionCmdTest"), detail: "" };
  // Git
  if (/^git\s+commit\b/.test(c)) {
    const msg = c.match(/-m\s+["']?([^"']+)["']?/)?.[1] ?? "";
    return { title: t("permissionCmdGitCommit"), detail: msg.slice(0, 60) };
  }
  if (/^git\s+push\b/.test(c)) return { title: t("permissionCmdGitPush"), detail: "" };
  if (/^git\b/.test(c)) return { title: t("permissionCmdGitOp"), detail: c.split(/\s/)[1] ?? "" };
  // Cargo
  if (/^cargo\s+build\b/.test(c)) return { title: t("permissionCmdBuild"), detail: "Rust" };
  if (/^cargo\s+test\b/.test(c)) return { title: t("permissionCmdTest"), detail: "Rust" };
  if (/^cargo\s+run\b/.test(c)) return { title: t("permissionCmdRunScript"), detail: "cargo run" };
  if (/^cargo\b/.test(c)) return { title: t("permissionCmdBuild"), detail: `cargo ${c.split(/\s/)[1] ?? ""}` };
  // File deletion
  if (/^rm\s+.*-[rRfF]*r/.test(c) || /^rm\s+-[rRfF]*r/.test(c)) {
    const target = c.replace(/^rm\s+(?:-\S+\s+)+/, "").trim();
    return { title: t("permissionCmdDeleteDir"), detail: trimPath(target) };
  }
  if (/^rm\b/.test(c)) {
    return { title: t("permissionCmdDeleteFile"), detail: trimPath(c.replace(/^rm\s+(?:-\S+\s+)?/, "").trim()) };
  }
  if (/^(rmdir|rd)\b/.test(c)) {
    return { title: t("permissionCmdDeleteDir"), detail: trimPath(c.replace(/^(?:rmdir|rd)\s+(?:\/[sS]\s+)?/, "").trim()) };
  }
  // mkdir / mv / cp
  if (/^mkdir\b/.test(c)) {
    return { title: t("permissionCmdMkdir"), detail: trimPath(c.replace(/^mkdir\s+(?:-p\s+)?/, "").trim()) };
  }
  // Python / Node
  if (/^python[23]?\b/.test(c)) {
    return { title: t("permissionCmdRunProgram"), detail: trimPath(c.split(/\s/)[1] ?? "") };
  }
  if (/^node\b/.test(c)) {
    return { title: t("permissionCmdRunProgram"), detail: trimPath(c.split(/\s/)[1] ?? "") };
  }
  // Shell mode - explicitly dangerous
  if (c.includes("|") || c.includes("&&") || c.includes(";")) {
    return { title: t("permissionActionShell"), detail: c.length > 60 ? c.slice(0, 60) + "\u2026" : c };
  }
  // Default
  return { title: t("permissionCmdExecute"), detail: c.length > 60 ? c.slice(0, 60) + "\u2026" : c };
}

type EvidenceCategory =
  | "project"
  | "read"
  | "search"
  | "web_search"
  | "web_page"
  | "edit"
  | "verification"
  | "command"
  | "tool";

interface ToolEvidence {
  id: string;
  name: string;
  command?: string;
  target?: string;
  category: EvidenceCategory;
  sequence: number;
  timestamp?: string;
}

interface RunEvidenceState {
  runStarted: boolean;
  openTools: Map<string, ToolEvidence>;
  pendingPermissions: Map<string, RuntimeEvent>;
  permissionRequests: Map<string, RuntimeEvent>;
  inspectedCount: number;
  projectInspectCount: number;
  fileReadCount: number;
  codeSearchCount: number;
  webSearchCount: number;
  webPageCount: number;
  toolCount: number;
  commandCount: number;
  changedFiles: Set<string>;
  verificationCount: number;
  permissionCount: number;
  latestVerification?: UserActivityItem;
  checkpointCreated?: RuntimeEvent;
  terminal?: UserActivityItem;
  operations: UserActivityItem[];
  debugCount: number;
}

function createRunEvidenceState(debugCount: number): RunEvidenceState {
  return {
    runStarted: false,
    openTools: new Map(),
    pendingPermissions: new Map(),
    permissionRequests: new Map(),
    inspectedCount: 0,
    projectInspectCount: 0,
    fileReadCount: 0,
    codeSearchCount: 0,
    webSearchCount: 0,
    webPageCount: 0,
    toolCount: 0,
    commandCount: 0,
    changedFiles: new Set(),
    verificationCount: 0,
    permissionCount: 0,
    operations: [],
    debugCount,
  };
}

function buildUserActivityOperations(state: RunEvidenceState): UserActivityItem[] {
  const latestById = new Map<string, UserActivityItem>();
  for (const item of state.operations) {
    latestById.set(operationIdentity(item), item);
  }
  const items = [...latestById.values()];
  if (state.terminal) items.push(state.terminal);
  return items;
}

function operationIdentity(item: UserActivityItem) {
  return item.id;
}

function recordCompletedToolCategory(state: RunEvidenceState, category: EvidenceCategory) {
  if (category === "project") {
    state.projectInspectCount += 1;
    state.inspectedCount += 1;
  } else if (category === "read") {
    state.fileReadCount += 1;
    state.inspectedCount += 1;
  } else if (category === "search") {
    state.codeSearchCount += 1;
    state.inspectedCount += 1;
  } else if (category === "web_search") {
    state.webSearchCount += 1;
  } else if (category === "web_page") {
    state.webPageCount += 1;
  }
}

function pushMetricMilestone(
  milestones: UserActivityItem[],
  id: string,
  kind: UserActivityItem["kind"],
  title: string,
  count: number,
) {
  if (count <= 0) return;
  milestones.push({
    id,
    type: "activity_metric",
    kind,
    title,
    detail: `${count} ${t("actions")}`,
    status: "done",
    count,
  });
}

function buildUserActivityMilestones(state: RunEvidenceState): UserActivityItem[] {
  const milestones: UserActivityItem[] = [];
  pushMetricMilestone(
    milestones,
    "activity-project-inspected",
    "inspect",
    t("activityInspectedProject"),
    state.projectInspectCount,
  );
  pushMetricMilestone(
    milestones,
    "activity-files-read",
    "read",
    t("activityReadFiles"),
    state.fileReadCount,
  );
  pushMetricMilestone(
    milestones,
    "activity-code-searched",
    "search",
    t("activitySearchedCode"),
    state.codeSearchCount,
  );
  pushMetricMilestone(
    milestones,
    "activity-web-searched",
    "web",
    t("activitySearchedWeb"),
    state.webSearchCount,
  );
  pushMetricMilestone(
    milestones,
    "activity-web-pages-read",
    "web",
    t("activityReadWebPage"),
    state.webPageCount,
  );
  if (state.commandCount > 0) {
    milestones.push({
      id: "activity-commands-run",
      type: "activity_metric",
      kind: "command",
      title: t("activityCommandsRun"),
      detail: `${state.commandCount} ${t("actions")}`,
      status: "done",
      count: state.commandCount,
    });
  }
  if (state.changedFiles.size > 0) {
    milestones.push({
      id: "activity-files-changed",
      type: "file_change",
      kind: "file",
      title: t("activityFilesChanged"),
      detail: `${state.changedFiles.size} ${t("files")}`,
      status: "done",
      count: state.changedFiles.size,
    });
  }
  if (state.latestVerification) {
    milestones.push(state.latestVerification);
  }
  if (state.pendingPermissions.size > 0) {
    const permission = lastValue(state.pendingPermissions);
    milestones.push(userActivityFromEvent(
      permission,
      "permission",
      t("activityWaitingPermission"),
      userSafeDetail(permissionSummary(permission)),
      "blocked",
      state.pendingPermissions.size,
    ));
  }
  if (state.checkpointCreated) {
    milestones.push(userActivityFromEvent(
      state.checkpointCreated,
      "file",
      t("activityCheckpointCreated"),
      "",
      "done",
    ));
  }
  if (state.terminal) {
    milestones.push(state.terminal);
  }
  return milestones.slice(-6);
}

function buildUserOperationSummary(state: RunEvidenceState) {
  return [
    state.projectInspectCount > 0 ? `${t("activityInspectedProject")} ${state.projectInspectCount} ${t("actions")}` : "",
    state.fileReadCount > 0 ? `${t("activityReadFiles")} ${state.fileReadCount} ${t("actions")}` : "",
    state.codeSearchCount > 0 ? `${t("activitySearchedCode")} ${state.codeSearchCount} ${t("actions")}` : "",
    state.webSearchCount > 0 ? `${t("activitySearchedWeb")} ${state.webSearchCount} ${t("actions")}` : "",
    state.webPageCount > 0 ? `${t("activityReadWebPage")} ${state.webPageCount} ${t("actions")}` : "",
    state.commandCount > 0 ? `${t("activityCommandsRun")} ${state.commandCount} ${t("actions")}` : "",
    state.changedFiles.size > 0 ? `${t("activityFilesChanged")} ${state.changedFiles.size} ${t("files")}` : "",
    state.verificationCount > 0 ? `${state.verificationCount} ${t("verification")}` : "",
  ].filter(Boolean).join(" - ");
}

function deriveUserActivityCurrent(
  state: RunEvidenceState,
  fallbackStatus: UserActivityCurrent | undefined,
): UserActivityCurrent {
  if (state.terminal) {
    return {
      title: state.terminal.title,
      detail: state.terminal.detail,
      status: state.terminal.status ?? "done",
      evidenceType: state.terminal.type,
    };
  }

  if (state.pendingPermissions.size > 0) {
    const permission = lastValue(state.pendingPermissions);
    return currentFromEvent(
      permission,
      t("activityWaitingPermission"),
      userSafeDetail(permissionSummary(permission)),
      "blocked",
      permission.sequence,
    );
  }

  const openVerification = latestOpenTool(state, "verification");
  if (openVerification) {
    return currentFromTool(
      openVerification,
      t("activityVerifying"),
      state.verificationCount > 0 ? `${state.verificationCount} ${t("verification")}` : "",
      "running",
    );
  }

  const openEdit = latestOpenTool(state, "edit");
  if (openEdit) {
    return currentFromTool(openEdit, t("activityEditingFiles"), "", "running");
  }

  const openCommand = latestOpenTool(state, "command");
  if (openCommand) {
    return currentFromTool(openCommand, t("activityRunningCommand"), currentMetricDetail(state), "running");
  }

  const openWebSearch = latestOpenTool(state, "web_search");
  if (openWebSearch) {
    return currentFromTool(openWebSearch, t("activitySearchingWeb"), currentMetricDetail(state), "running");
  }

  const openWebPage = latestOpenTool(state, "web_page");
  if (openWebPage) {
    return currentFromTool(openWebPage, t("activityReadingWebPage"), currentMetricDetail(state), "running");
  }

  const openSearch = latestOpenTool(state, "search");
  if (openSearch) {
    return currentFromTool(openSearch, t("activitySearchingCode"), currentMetricDetail(state), "running");
  }

  const openRead = latestOpenTool(state, "read");
  if (openRead) {
    return currentFromTool(openRead, t("activityReadingFiles"), currentMetricDetail(state), "running");
  }

  const openInspect = latestOpenTool(state, "project");
  if (openInspect) {
    return currentFromTool(
      openInspect,
      t("activityInspectingProject"),
      currentMetricDetail(state),
      "running",
    );
  }

  if (fallbackStatus) {
    return {
      ...fallbackStatus,
      detail: fallbackStatus.detail || currentMetricDetail(state),
    };
  }

  if (state.runStarted) {
    return {
      title: t("agentWorking"),
      detail: currentMetricDetail(state),
      status: "running",
      evidenceType: "run_started",
    };
  }

  return {
    title: t("agentReady"),
    detail: "",
    status: "done",
  };
}

function currentMetricDetail(state: RunEvidenceState) {
  return [
    state.projectInspectCount > 0 ? `${t("activityInspectedProject")} ${state.projectInspectCount} ${t("actions")}` : "",
    state.fileReadCount > 0 ? `${t("activityReadFiles")} ${state.fileReadCount} ${t("actions")}` : "",
    state.codeSearchCount > 0 ? `${t("activitySearchedCode")} ${state.codeSearchCount} ${t("actions")}` : "",
    state.webSearchCount > 0 ? `${t("activitySearchedWeb")} ${state.webSearchCount} ${t("actions")}` : "",
    state.webPageCount > 0 ? `${t("activityReadWebPage")} ${state.webPageCount} ${t("actions")}` : "",
    state.commandCount > 0 ? `${state.commandCount} ${t("actions")}` : "",
    state.changedFiles.size > 0 ? `${state.changedFiles.size} ${t("files")}` : "",
    state.verificationCount > 0 ? `${state.verificationCount} ${t("verification")}` : "",
  ].filter(Boolean).join(" - ");
}

function activityMetricDetail(view: UserActivityView) {
  return [
    view.metrics.projectInspectCount > 0 ? `${t("activityInspectedProject")} ${view.metrics.projectInspectCount} ${t("actions")}` : "",
    view.metrics.fileReadCount > 0 ? `${t("activityReadFiles")} ${view.metrics.fileReadCount} ${t("actions")}` : "",
    view.metrics.codeSearchCount > 0 ? `${t("activitySearchedCode")} ${view.metrics.codeSearchCount} ${t("actions")}` : "",
    view.metrics.webSearchCount > 0 ? `${t("activitySearchedWeb")} ${view.metrics.webSearchCount} ${t("actions")}` : "",
    view.metrics.webPageCount > 0 ? `${t("activityReadWebPage")} ${view.metrics.webPageCount} ${t("actions")}` : "",
    view.metrics.commandCount > 0 ? `${view.metrics.commandCount} ${t("actions")}` : "",
    view.metrics.changedFileCount > 0 ? `${view.metrics.changedFileCount} ${t("files")}` : "",
    view.metrics.verificationCount > 0 ? `${view.metrics.verificationCount} ${t("verification")}` : "",
  ].filter(Boolean).join(" - ");
}

function latestProgressNarrationEvent(events: RuntimeEvent[]) {
  return [...events]
    .reverse()
    .find((event) => {
      if (event.type !== "agent_status") return "";
      const phase = firstString(event.payload, ["phase"]);
      return phase === "progress_narration";
    });
}

function safeAssistantNarration(text: string) {
  const trimmed = text.trim();
  if (!trimmed || trimmed === t("empty")) return "";
  if (/engine_call_id|stdout|stderr|payload|run id|sequence/i.test(trimmed)) {
    return "";
  }
  if (trimmed === "agent_status") return "";
  return trimmed.length > 1200 ? `${trimmed.slice(0, 1200)}\u2026` : trimmed;
}

function agentStatusFromTerminalEvent(
  event: RuntimeEvent,
): AgentRunView["status"] | undefined {
  if (event.type === "done" || event.type === "task_run_completed") {
    return "complete";
  }
  if (event.type === "cancelled" || event.type === "task_run_cancelled") {
    return "cancelled";
  }
  if (
    event.type === "error" ||
    event.type === "interrupted" ||
    event.type === "task_run_failed"
  ) {
    return "failed";
  }
  const status = terminalRunActivityStatus(event);
  if (status === "succeeded") return "complete";
  if (status === "cancelled") return "cancelled";
  if (status === "blocked") return "blocked";
  if (status === "failed") return "failed";
  return undefined;
}

function currentFromEvent(
  event: RuntimeEvent,
  title: string,
  detail: string,
  status: UserActivityStatus,
  sequence?: number,
): UserActivityCurrent {
  return {
    title,
    detail,
    status,
    evidenceType: event.type,
    evidenceSequence: sequence ?? event.sequence,
  };
}

function currentFromTool(
  tool: ToolEvidence,
  title: string,
  detail: string,
  status: UserActivityStatus,
): UserActivityCurrent {
  return {
    title,
    detail,
    status,
    evidenceType: "engine_call_started",
    evidenceSequence: tool.sequence,
  };
}

function userActivityFromEvent(
  event: RuntimeEvent,
  kind: UserActivityItem["kind"],
  title: string,
  detail: string,
  status?: UserActivityStatus,
  count?: number,
): UserActivityItem {
  return {
    id: event.id ?? `${event.sequence ?? title}-${event.type}`,
    type: event.type,
    kind,
    title,
    detail,
    timestamp: event.timestamp,
    status,
    count,
  };
}

function userActivityFromTerminal(event: RuntimeEvent): UserActivityItem {
  if (event.type === "done" || event.type === "task_run_completed") {
    return userActivityFromEvent(event, "complete", t("agentComplete"), "", "done");
  }
  if (event.type === "cancelled" || event.type === "task_run_cancelled") {
    return userActivityFromEvent(event, "failed", t("agentStopped"), "", "cancelled");
  }
  return userActivityFromEvent(event, "failed", t("agentNeedsAttention"), userSafeDetail(eventSummary(event)), "failed");
}

function userActivityFromTerminalRunActivity(event: RuntimeEvent): UserActivityItem {
  const status = terminalRunActivityStatus(event);
  if (status === "succeeded") {
    return userActivityFromEvent(event, "complete", t("agentComplete"), "", "done");
  }
  if (status === "cancelled") {
    return userActivityFromEvent(event, "failed", t("agentStopped"), "", "cancelled");
  }
  if (status === "blocked") {
    return userActivityFromEvent(
      event,
      "failed",
      t("runtimeInterruptedRecoverable"),
      userSafeDetail(eventSummary(event)),
      "blocked",
    );
  }
  return userActivityFromEvent(
    event,
    "failed",
    t("agentNeedsAttention"),
    userSafeDetail(eventSummary(event)),
    "failed",
  );
}

function activityKindForCategory(category: EvidenceCategory): UserActivityItem["kind"] {
  if (category === "project") return "inspect";
  if (category === "read") return "read";
  if (category === "search") return "search";
  if (category === "web_search" || category === "web_page") return "web";
  if (category === "edit") return "file";
  if (category === "verification") return "verification";
  if (category === "command") return "command";
  return "tool";
}

function runningTitleForCategory(category: EvidenceCategory) {
  if (category === "project") return t("activityInspectingProject");
  if (category === "read") return t("activityReadingFiles");
  if (category === "search") return t("activitySearchingCode");
  if (category === "web_search") return t("activitySearchingWeb");
  if (category === "web_page") return t("activityReadingWebPage");
  if (category === "edit") return t("activityEditingFiles");
  if (category === "verification") return t("activityVerifying");
  if (category === "command") return t("activityRunningCommand");
  return t("activityUsingTool");
}

function completedTitleForCategory(category: EvidenceCategory, status: UserActivityStatus) {
  if (category === "project") return t("activityInspectedProject");
  if (category === "read") return t("activityReadFiles");
  if (category === "search") return t("activitySearchedCode");
  if (category === "web_search") return t("activitySearchedWeb");
  if (category === "web_page") return t("activityReadWebPage");
  if (category === "edit") return t("activityEditedFiles");
  if (category === "verification") return verificationTitle(status);
  if (category === "command") {
    return status === "failed" ? t("activityCommandFailed") : t("activityCommandCompleted");
  }
  return status === "failed" ? t("agentNeedsAttention") : t("activityToolCompleted");
}

function operationFromToolStart(tool: ToolEvidence, event: RuntimeEvent): UserActivityItem | undefined {
  const detail = operationDetail(tool);
  return {
    ...userActivityFromEvent(
      event,
      activityKindForCategory(tool.category),
      runningTitleForCategory(tool.category),
      detail,
      "running",
    ),
    id: toolOperationId(tool.id),
  };
}

function operationFromToolResult(
  tool: ToolEvidence,
  event: RuntimeEvent,
  status: UserActivityStatus,
): UserActivityItem | undefined {
  const detail = operationDetail(tool);
  return {
    ...userActivityFromEvent(
      event,
      activityKindForCategory(tool.category),
      completedTitleForCategory(tool.category, status),
      detail,
      tool.category === "verification" || tool.category === "command"
        ? status
        : status === "failed" ? "failed" : "done",
    ),
    id: toolOperationId(tool.id),
  };
}

function operationDetail(tool: ToolEvidence) {
  return userSafeDetail(tool.target ?? "") || userSafeDetail(tool.command ?? "");
}

function toolOperationId(toolCallId: string) {
  return `tool:${toolCallId}`;
}

function permissionOperationId(requestId: string) {
  return `permission:${requestId}`;
}

function permissionResolvedTitle(event: RuntimeEvent) {
  return permissionDecision(event) === "deny"
    ? t("activityPermissionDenied")
    : t("activityPermissionApproved");
}

function permissionResolvedStatus(event: RuntimeEvent): UserActivityStatus {
  return permissionDecision(event) === "deny" ? "failed" : "done";
}

function permissionResolvedDetail(event: RuntimeEvent) {
  const decision = permissionDecision(event);
  const reason = firstString(event.payload, [
    "record.reason",
    "reason",
  ]);
  return reason ?? (decision === "deny" ? t("activityPermissionDenied") : t("activityPermissionApproved"));
}

function permissionResolvedOperationDetail(
  event: RuntimeEvent,
  request?: RuntimeEvent,
) {
  const review = derivePermissionReview(request);
  return userSafeDetail(request ? permissionActionTarget(request) : "") ||
    userSafeDetail(review?.affected ?? "") ||
    userSafeDetail(review?.reason ?? "") ||
    userSafeDetail(permissionResolvedDetail(event));
}

function permissionRequestOperationDetail(event: RuntimeEvent) {
  return userSafeDetail(permissionActionTarget(event)) ||
    userSafeDetail(permissionSummary(event));
}

function permissionActionTarget(event: RuntimeEvent) {
  const action = valueAt(event.payload, "action");
  if (typeof action !== "object" || action === null) return "";
  const record = action as Record<string, unknown>;
  const command = record.command;
  if (Array.isArray(command)) {
    return command.filter((part): part is string => typeof part === "string").join(" ");
  }
  if (typeof command === "string") return command;
  return firstText(
    record.path,
    record.target,
    valueAt(record, "call.name"),
    "",
  );
}

function permissionDecision(event: RuntimeEvent) {
  return firstString(event.payload, [
    "decision",
    "record.decision",
  ])?.toLowerCase();
}

function toolCallEvidence(event: RuntimeEvent, sequence: number): ToolEvidence | undefined {
  const id = engineCallId(event);
  const name = engineCallName(event);
  if (!id || !name) return undefined;
  const command = commandTextFromEvent(event);
  const target = targetTextFromEvent(event, command);
  return {
    id,
    name,
    command,
    target,
    category: toolCategory(name, command),
    sequence,
    timestamp: event.timestamp,
  };
}

function toolResultEvidence(
  event: RuntimeEvent,
  sequence: number,
  openTools: Map<string, ToolEvidence>,
) {
  const callId = engineCallId(event);
  const completedTool = callId ? openTools.get(callId) : undefined;
  const command = commandTextFromEvent(event) ?? completedTool?.command;
  const name = completedTool?.name ?? "";
  const category = completedTool?.category ?? toolCategory(name, command);
  const exitCode = engineResultExitCode(event);
  const resultStatus = engineResultStatus(event);
  const status: UserActivityStatus = resultStatus && resultStatus !== "ok"
    ? "failed"
    : typeof exitCode === "number"
      ? exitCode === 0 ? "passed" : "failed"
      : "passed";
  const displayTool = completedTool ?? (command || name ? {
    id: callId ?? `tool-result-${sequence}`,
    name: name || "run_command",
    command,
    target: targetTextFromEvent(event, command),
    category,
    sequence,
    timestamp: event.timestamp,
  } : undefined);
  return {
    completedTool,
    displayTool,
    category,
    status,
    changedPath: fileChangePath(event),
    sequence,
  };
}

function toolCategory(name: string, command?: string): EvidenceCategory {
  const normalized = normalizeToolName(name);
  if (command && verificationPatterns.some((pattern) => pattern.test(command))) {
    return "verification";
  }
  if (/^(search_research|search_provider_status|search_extract_structured|web_research|web_provider_status|web_search|search_web|search_internet|brave_search|search_query|web_search_query|browser_search|openai_search)$/.test(normalized)) {
    return "web_search";
  }
  if (/^(search_open_source|search_browser_open_source|search_crawl_site|web_open_page|web_open_page_browser|web_source_open|web_extract_links|web_explore|web_extract_api_spec|fetch_url|fetch_webpage|read_url|read_webpage|get_url|open_url|open_page|browser_open)$/.test(normalized)) {
    return "web_page";
  }
  if (/^(search_files|symbol_search|grep_search|file_search|search_in_file|search_file|semantic_search|ripgrep|rg)$/.test(normalized)) {
    return "search";
  }
  if (/^(read_file|read_files|get_file|view_file|cat|show_diff|read_document)$/.test(normalized)) {
    return "read";
  }
  if (/^(list_dir|list_directory|list_files|read_directory|read_directory_tree|find_files|project_graph|project_tree|scan_project|quick_scan_project_map)$/.test(normalized)) {
    return "project";
  }
  if (/^(write_file|create_file|save_file|write_to_file|overwrite_file|str_replace_in_file|str_replace|replace_in_file|patch_file|edit_file|apply_diff|apply_patch|insert_content|multi_replace|multi_replace_string_in_file|apply_mutation|preview_mutation)$/.test(normalized)) {
    return "edit";
  }
  if (/^(run_command|run_terminal_command|execute_command|bash|shell|run_in_terminal)$/.test(normalized)) {
    return command && verificationPatterns.some((pattern) => pattern.test(command)) ? "verification" : "command";
  }
  return "tool";
}

function normalizeToolName(name: string) {
  return name.trim().toLowerCase().replace(/[\s.-]+/g, "_");
}

function latestOpenTool(state: RunEvidenceState, category: EvidenceCategory) {
  return [...state.openTools.values()]
    .filter((tool) => tool.category === category)
    .sort((a, b) => a.sequence - b.sequence)
    .at(-1);
}

function fileChangePath(event: RuntimeEvent) {
  return engineResultPath(event);
}

function permissionRequestId(event: RuntimeEvent) {
  return firstString(event.payload, ["id", "request_id", "requestId"]);
}

function permissionResolvedId(event: RuntimeEvent) {
  return firstString(event.payload, ["request_id", "requestId", "id"]);
}

function lastValue<T>(map: Map<string, T>) {
  return [...map.values()].at(-1)!;
}

function userActivity(
  item: RunTimelineItem,
  kind: UserActivityItem["kind"],
  title: string,
  detail: string,
  status?: UserActivityStatus,
  count?: number,
): UserActivityItem {
  return {
    id: item.id,
    type: item.type,
    kind,
    title,
    detail,
    timestamp: item.timestamp,
    status,
    count,
  };
}

function userToolActivityTitle(item: RunTimelineItem) {
  const command = item.command ?? "";
  const toolName = firstString(item.payload, [
    "engine_call.name",
  ]);
  const category = toolCategory(
    toolName || toolNameFromTimelineTitle(item.title) || (command ? "run_command" : item.title),
    command,
  );
  return runningTitleForCategory(category);
}

function toolNameFromTimelineTitle(title: string) {
  if (title === t("toolReadFile")) return "read_file";
  if (title === t("toolListDirectory")) return "list_directory";
  if (title === t("toolSearchFiles")) return "search_files";
  if (title === t("toolWebSearch")) return "web_search";
  if (title === t("toolFetchUrl")) return "fetch_url";
  if (title === t("toolWriteFile")) return "write_file";
  if (title === t("toolEditFile")) return "edit_file";
  if (title === t("toolRunCommand")) return "run_command";
  return "";
}

function userAgentStatusTitle(item: RunTimelineItem) {
  const phase = firstString(item.payload, ["phase"]);
  const stage = firstString(item.payload, ["stage"]);
  if (phase === "submitted") return t("agentSubmitted");
  if (phase === "queued" || stage === "queued") return t("activityQueued");
  if (stage === "staging_attachments") return t("activityPreparingInputs");
  if (stage === "building_model_provider") return t("activityInitializingModel");
  if (stage === "loading_tools") return t("activityLoadingTools");
  if (stage === "spawning_runtime") return t("activityStartingRuntime");
  if (stage === "model_streaming") return t("activityDraftingResponse");
  if (phase === "progress_narration") return t("activityPlanningWork");
  if (phase === "recoverable_interrupted") return t("runtimeInterruptedRecoverable");
  return t("agentWorking");
}

function userAgentStatusTitleFromEvent(event: RuntimeEvent) {
  const phase = firstString(event.payload, ["phase"]);
  const stage = firstString(event.payload, ["stage"]);
  if (phase === "submitted") return t("agentSubmitted");
  if (phase === "queued" || stage === "queued") return t("activityQueued");
  if (stage === "staging_attachments") return t("activityPreparingInputs");
  if (stage === "building_model_provider") return t("activityInitializingModel");
  if (stage === "loading_tools") return t("activityLoadingTools");
  if (stage === "spawning_runtime") return t("activityStartingRuntime");
  if (stage === "model_streaming") return t("activityDraftingResponse");
  if (phase === "progress_narration") return t("activityPlanningWork");
  if (phase === "recoverable_interrupted") return t("runtimeInterruptedRecoverable");
  return t("agentWorking");
}

function userAgentStatusDetail(item: RunTimelineItem) {
  const phase = firstString(item.payload, ["phase"]);
  const stage = firstString(item.payload, ["stage"]);
  if (
    phase === "submitted" ||
    phase === "queued" ||
    stage === "queued" ||
    stage === "staging_attachments" ||
    stage === "building_model_provider" ||
    stage === "loading_tools" ||
    stage === "spawning_runtime" ||
    stage === "model_streaming" ||
    stage === "frontend_reconcile" ||
    phase === "progress_narration"
  ) {
    return "";
  }
  return userSafeDetail(item.detail);
}

function userAgentStatusDetailFromEvent(event: RuntimeEvent) {
  const phase = firstString(event.payload, ["phase"]);
  const stage = firstString(event.payload, ["stage"]);
  if (
    phase === "submitted" ||
    phase === "queued" ||
    stage === "queued" ||
    stage === "staging_attachments" ||
    stage === "building_model_provider" ||
    stage === "loading_tools" ||
    stage === "spawning_runtime" ||
    stage === "model_streaming" ||
    stage === "frontend_reconcile" ||
    phase === "progress_narration"
  ) {
    return "";
  }
  return userSafeDetail(itemDetail(event));
}

function activityStatusFromTimeline(item: RunTimelineItem): UserActivityStatus {
  if (item.status === "passed") return "passed";
  if (item.status === "failed") return "failed";
  if (item.status === "cancelled") return "cancelled";
  return "running";
}

function verificationTitle(status: UserActivityStatus) {
  if (status === "passed") return t("passedVerification");
  if (status === "failed") return t("failedVerification");
  if (status === "cancelled") return t("agentStopped");
  return t("activityVerifying");
}

function userSafeDetail(detail: string) {
  if (!detail || detail === t("empty")) return "";
  const trimmed = detail.trim();
  if (!trimmed) return "";
  if (trimmed.length > 120) return "";
  if (/[\r\n]/.test(trimmed)) return "";
  return trimmed;
}

export function safeSummary(value: unknown): string {
  return firstText(value, messageContent(value), valueToJson(value), t("empty"));
}

function runView(
  status: AgentRunView["status"],
  title: string,
  event: RuntimeEvent | undefined,
  eventCount: number,
  verification: VerificationSummary,
  finalText?: string,
): AgentRunView {
  const summary = status === "complete" ? t("runComplete") : eventSummary(event);
  return {
    status,
    title,
    summary,
    last_event: event,
    event_count: eventCount,
    updated_at: event?.timestamp,
    final_text: finalText,
    phase: { label: title, detail: "" },
    verification,
  };
}

function finalAssistantText(messages: { role: string; content: string }[], events: RuntimeEvent[]) {
  const doneEvent = [...events].reverse().find((event) => event.type === "done" || event.type === "assistant_message_completed");
  const fromEvent = doneEvent?.type === "done"
    ? firstText(messageContent(valueAt(doneEvent.payload, "message")), "")
    : eventSummary(doneEvent);
  if (fromEvent && fromEvent !== doneEvent?.type && fromEvent !== t("empty")) return fromEvent;
  return [...messages].reverse().find((message) => message.role === "assistant" && message.content)?.content;
}

function eventSummary(event: RuntimeEvent | undefined) {
  if (!event) return t("empty");
  const payload = event.payload;
  return firstText(
    valueAt(payload, "summary"),
    messageContent(valueAt(payload, "message")),
    valueAt(payload, "error"),
    valueAt(payload, "input"),
    itemDetail(event),
    event.type,
  );
}

function permissionSummary(event: RuntimeEvent) {
  const review = derivePermissionReview(event);
  return firstText(review?.affected, review?.reason, review?.action, t("permission"));
}

function eventKind(event: RuntimeEvent, command?: string): RunTimelineItem["kind"] {
  if (command || event.type.startsWith("engine_call")) return verificationPatterns.some((pattern) => pattern.test(command ?? "")) ? "verification" : "tool";
  if (event.type.includes("permission")) return "permission";
  if (event.type.includes("file") || event.type.includes("checkpoint")) return "file";
  if (event.type.includes("usage") || event.type.includes("assistant") || event.type === "done" || event.type === "agent_status") return "model";
  return "runtime";
}

function itemTitle(event: RuntimeEvent, command?: string, toolCallNames?: Map<string, string>) {
  if (command) return humanizeToolName(command);
  if (event.type === "agent_status") return agentStatusTitle(event);
  if (event.type === "run_started") return t("running");
  if (event.type === "done") return t("runComplete");
  if (event.type === "usage_updated") return t("tokensUsed");
  if (event.type === "permission_request") return t("permission");
  if (event.type === "engine_call_started") {
    const name = engineCallName(event);
    if (name) return humanizeToolName(name);
  }
  if (event.type === "engine_call_finished") {
    const callId = engineCallId(event);
    const name = callId ? toolCallNames?.get(callId) : undefined;
    return name ? humanizeToolName(name) : t("agentWorking");
  }
  return t("agentWorking");
}

function itemDetail(event: RuntimeEvent) {
  const payload = event.payload;
  if (event.type === "engine_call_finished") {
    return firstText(
      engineResultError(event),
      engineResultOutput(event),
      valueAt(payload, "summary"),
      event.type,
    );
  }
  return firstText(
    valueAt(payload, "context.summary"),
    valueAt(payload, "summary"),
    valueAt(payload, "result.output"),
    valueAt(payload, "output"),
    valueAt(payload, "stdout"),
    valueAt(payload, "stderr"),
    valueAt(payload, "error"),
    messageContent(valueAt(payload, "message")),
    event.type,
  );
}

function timelineItemDetail(event: RuntimeEvent) {
  if (event.type === "done") return t("agentComplete");
  if (event.type === "agent_status") return itemDetail(event);
  if (event.type === "usage_updated") {
    const totalTokens = numberValue(event.payload, [
      "usage.total_tokens",
      "usage.totalTokens",
      "total_tokens",
      "totalTokens",
    ]);
    return totalTokens ? `${totalTokens} ${t("tokensUsed")}` : t("tokensUsed");
  }
  return itemDetail(event);
}

function agentStatusTitle(event: RuntimeEvent) {
  const phase = firstString(event.payload, ["phase"]);
  if (phase === "recoverable_interrupted") return t("runtimeInterruptedRecoverable");
  if (phase === "progress_narration") return t("agentPreparing");
  if (phase === "submitted") return t("agentSubmitted");
  return t("agentWorking");
}

function commandText(payload: Record<string, unknown>) {
  return firstString(payload, [
    "command",
    "cmd",
    "engine_call.arguments.command",
    "result.command",
  ]);
}

function targetText(payload: Record<string, unknown>, command?: string) {
  return firstString(payload, [
    "path",
    "target",
    "query",
    "url",
    "engine_call.arguments.path",
    "engine_call.arguments.target",
    "engine_call.arguments.query",
    "engine_call.arguments.url",
    "result.path",
    "result.file",
    "result.url",
  ]) ?? command;
}

function commandTextFromEvent(event: RuntimeEvent) {
  return engineCallCommand(event) ??
    engineResultCommand(event) ??
    commandText(event.payload);
}

function targetTextFromEvent(event: RuntimeEvent, command?: string) {
  return engineCallTarget(event) ??
    engineResultPath(event) ??
    targetText(event.payload, command);
}

function isCommandLike(payload: Record<string, unknown>) {
  return Boolean(commandText(payload) || valueAt(payload, "stdout") || valueAt(payload, "stderr") || valueAt(payload, "result.output"));
}

function statusText(event: RuntimeEvent, exitCode?: number) {
  if (event.type === "error" || event.type === "interrupted") return "failed";
  if (event.type === "cancelled") return "cancelled";
  if (typeof exitCode === "number") return exitCode === 0 ? "passed" : "failed";
  return undefined;
}

function messageContent(value: unknown) {
  if (typeof value === "object" && value !== null && "content" in value) {
    return (value as { content?: unknown }).content;
  }
  return value;
}

function firstString(payload: Record<string, unknown>, paths: string[]) {
  for (const path of paths) {
    const value = valueAt(payload, path);
    if (typeof value === "string" && value.trim()) return value;
  }
  return undefined;
}

function stringPath(payload: Record<string, unknown>, paths: string[]) {
  return firstString(payload, paths);
}

function numberValue(payload: Record<string, unknown>, paths: string[]) {
  for (const path of paths) {
    const value = valueAt(payload, path);
    if (typeof value === "number") return value;
  }
  return undefined;
}

/**
 * Stable title for the run: the user's original request text.
 * Uses run_started input, then first user message, then fallback label.
 * Must not change as tool calls execute.
 */
function taskTitle(input: RunViewInput, events = input.timeline): string {
  const runStarted = [...events].reverse().find((e) => e.type === "run_started");
  if (runStarted) {
    const text = String(valueAt(runStarted.payload, "input") ?? "").trim();
    if (text) return text.length > 60 ? text.slice(0, 60) + "\u2026" : text;
  }
  const latestUser = [...input.messages].reverse().find((m) => m.role === "user");
  if (latestUser?.content) {
    const text = latestUser.content.trim();
    return text.length > 60 ? text.slice(0, 60) + "\u2026" : text;
  }
  return t("agentWorking");
}

function valueAt(source: unknown, path: string) {
  return path.split(".").reduce<unknown>((value, key) => {
    if (typeof value === "object" && value !== null && key in value) {
      return (value as Record<string, unknown>)[key];
    }
    return undefined;
  }, source);
}

function firstText(...values: unknown[]) {
  for (const value of values) {
    if (typeof value === "string" && value.trim().length > 0) return value;
  }
  for (const value of values) {
    if (typeof value === "number" || typeof value === "boolean") return String(value);
  }
  return t("empty");
}

function firstOptionalText(...values: unknown[]) {
  for (const value of values) {
    if (typeof value === "string" && value.trim().length > 0) return value.trim();
  }
  for (const value of values) {
    if (typeof value === "number" || typeof value === "boolean") return String(value);
  }
  return undefined;
}

function stringList(...values: unknown[]) {
  const items: string[] = [];
  for (const value of values) {
    if (Array.isArray(value)) {
      for (const item of value) {
        const text = firstOptionalText(item);
        if (text && !items.includes(text)) items.push(text);
      }
      continue;
    }
    const text = firstOptionalText(value);
    if (text && !items.includes(text)) items.push(text);
  }
  return items;
}

function valueToJson(value: unknown) {
  if (typeof value !== "object" || value === null) return undefined;
  try {
    return JSON.stringify(value);
  } catch {
    return undefined;
  }
}
