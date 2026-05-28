import type {
  AgentRunView,
  AuthorizationLevel,
  LiveRunView,
  PlanCardView,
  PermissionReview,
  RunActivityPayload,
  RunActivityStatus,
  RunTimelineItem,
  RuntimeEvent,
  RunDecisionTrace,
  SessionMessage,
  TaskPlan,
  UserActivityView,
} from "../../../types";
import {
  engineCallCommand,
  engineCallId,
  engineCallName,
  engineCallTarget,
  engineResultCommand,
  engineResultError,
  engineResultExitCode,
  engineResultOutput,
  engineResultPath,
  engineResultStatus,
} from "../../../runtimeEventV2";
import {
  eventEndsRun,
  terminalRunActivityStatus,
  isTerminalRuntimeEvent,
} from "../domain/runtime-event";
import type { RuntimeProjectionState } from "../domain/run-state";
import type { RunTraceView } from "../domain/run-trace";
import {
  selectRunTraceView,
  selectRunTraceViews,
  type RunTraceViewEntry,
} from "./run-trace-selectors";
import { latestRunActivityEvents } from "./run-event-selectors";
import {
  bindPlanCardsToUserMessages,
  selectPlanCardViews,
  selectRunPlanViewState,
  type RunPlanViewState,
} from "./plan-card-selectors";
import {
  deriveAgentRunView,
  deriveDebugTimeline,
  deriveLiveRunView,
  derivePermissionReview,
  deriveUserActivityView,
} from "./run-view-selectors";
import {
  selectRunSummaryViewState,
  type RunSummaryViewState,
} from "./run-summary-selectors";

export interface RuntimeProjectionViewInput {
  messages: SessionMessage[];
  plan?: TaskPlan;
  plans?: TaskPlan[];
  fallbackSessionId?: string;
  authorizationLevel?: AuthorizationLevel;
  pendingPermission?: RuntimeEvent;
  liveRuns?: Record<string, LiveRunView>;
  activeRunId?: string;
  runActive?: boolean;
}

export interface RuntimeProjectionView {
  pendingPermission?: RuntimeEvent;
  permissionReview?: PermissionReview;
  agentRunView: AgentRunView;
  debugTimeline: RunTimelineItem[];
  userActivityView: UserActivityView;
  liveRunView: LiveRunView;
  planCards: PlanCardView[];
  planCardsByUserIndex: Map<number, PlanCardView[]>;
  runPlanViewState: RunPlanViewState;
  runSummaryViewState: RunSummaryViewState;
  runTraceView: RunTraceView;
  runTraceViews: RunTraceViewEntry[];
  runTranscriptView: RunTranscriptView;
  diagnostics?: RuntimeRunDiagnostics;
}

export type RuntimeDiagnosticStatus =
  | "idle"
  | "running"
  | "blocked"
  | "failed"
  | "cancelled"
  | "succeeded";

export type RunTranscriptStatus =
  | "idle"
  | "running"
  | "awaiting_approval"
  | "blocked"
  | "completed"
  | "failed"
  | "cancelled";

export interface RunTranscriptView {
  runId: string;
  status: RunTranscriptStatus;
  trace: RunTraceView;
  planCards: PlanCardView[];
  progressPlanCard?: PlanCardView;
  actionablePlanCard?: PlanCardView;
  hasPublicProgress: boolean;
  hasFinalAnswer: boolean;
}

export interface RuntimeDiagnosticEvidence {
  eventId: string;
  type: string;
  title: string;
  detail: string;
  stage?: string;
  status?: string;
  timestamp?: string;
}

export interface RuntimeDiagnosticTool {
  id: string;
  name: string;
  status: RunActivityStatus | "running";
  target?: string;
  command?: string;
  error?: string;
  durationMs?: number;
  timestamp?: string;
}

export interface RuntimeDiagnosticPermission {
  requestId?: string;
  status: "pending" | "allowed" | "denied" | "resolved";
  action: string;
  risk?: string;
  policy?: string;
  reason?: string;
  affected?: string;
  timestamp?: string;
}

export interface RuntimeStageDuration {
  stage: string;
  durationMs: number;
  status?: string;
  eventId: string;
}

export interface DecisionTraceView {
  goal: string;
  nextAction: string;
  requiredCapabilities: string[];
  forbiddenCapabilities: string[];
  risk: string[];
  exposedToolCount: number;
  hiddenToolCount: number;
  modelUsed: boolean;
  modelFallbackReason?: string;
  actionRequired: boolean;
  dependsOnPriorContext: boolean;
  externalResearchRequired: boolean;
  capabilityGap: boolean;
  skillDraftRequired: boolean;
  toolDraftRequired: boolean;
  clarificationRequired: boolean;
  clarificationKind?: string;
  planningRequired: boolean;
  planningVisibility?: string;
  complexity?: string;
  riskLevel?: string;
  discoveryFirst: boolean;
  assumptions: string[];
  discoveryTargets: string[];
  requirementInputPacketSchemaVersion?: number;
  requirementInputPacketSize?: number;
  truncatedFields: string[];
  dataTrustSummary: string[];
  completionGate: string;
  detail: string;
}

export interface RuntimeRunDiagnostics {
  traceId?: string;
  runId?: string;
  sessionId?: string;
  status: RuntimeDiagnosticStatus;
  finalStatus?: string;
  verificationStatus?: string;
  failureStage?: string;
  errorCode?: string;
  errorMessage?: string;
  errorSource?: string;
  failureKind?: string;
  noEventMs?: number;
  cancelLatencyMs?: number;
  circuitBreaker?: string;
  recoveryAction?: string;
  evidenceRefs: string[];
  unmetCriteria: string[];
  recoverable: boolean;
  lastFailure?: RuntimeDiagnosticEvidence;
  lastTool?: RuntimeDiagnosticTool;
  lastPermission?: RuntimeDiagnosticPermission;
  decisionTrace?: DecisionTraceView;
  stageDurations: RuntimeStageDuration[];
  recentEvidence: RuntimeDiagnosticEvidence[];
}

export function selectRuntimeProjectionView(
  state: RuntimeProjectionState,
  input: RuntimeProjectionViewInput,
): RuntimeProjectionView {
  const pendingPermission = Object.hasOwn(input, "pendingPermission")
    ? input.pendingPermission
    : selectPendingPermission(
        state,
        input.authorizationLevel,
      );
  const events = state.orderedEvents;
  const debugTimeline = deriveDebugTimeline(events);
  const userActivityView = deriveUserActivityView(events);
  const runInProgress = input.runActive ?? state.draft.streaming;
  const liveRunView = deriveLiveRunView({
    events,
    messages: input.messages,
    liveRuns: input.liveRuns,
    activeRunId: input.activeRunId ?? state.draft.activeRunId,
    runActive: runInProgress,
  });
  const agentRunView = deriveAgentRunView({
    messages: input.messages,
    timeline: events,
    plan: input.plan,
    pendingPermission,
  });
  const runTraceView = selectRunTraceView(state, {
    authorizationLevel: input.authorizationLevel,
    activeRunId: input.activeRunId ?? state.draft.activeRunId,
    runActive: runInProgress,
  });
  const runTraceViews = selectRunTraceViews(state, {
    authorizationLevel: input.authorizationLevel,
    activeRunId: input.activeRunId ?? state.draft.activeRunId,
    runActive: runInProgress,
  });
  const planCards = selectPlanCardViews(
    events,
    input.plan,
    input.fallbackSessionId,
    input.plans,
  );
  const runPlanViewState = selectRunPlanViewState(
    planCards,
    agentRunView.status,
    runInProgress,
    runTraceView.runId,
  );
  const runSummaryViewState = selectRunSummaryViewState(
    agentRunView,
    input.plan,
  );
  const planCardsByUserIndex = bindPlanCardsToUserMessages(
    input.messages,
    planCards,
    runTraceViews,
  );
  const runTranscriptView = selectRunTranscriptView({
    runTraceView,
    planCards,
    runPlanViewState,
    runInProgress,
  });

  return {
    pendingPermission,
    permissionReview: derivePermissionReview(pendingPermission),
    agentRunView,
    debugTimeline,
    userActivityView,
    liveRunView,
    planCards,
    planCardsByUserIndex,
    runPlanViewState,
    runSummaryViewState,
    runTraceView,
    runTraceViews,
    runTranscriptView,
    diagnostics: selectRunDiagnostics(state, {
      pendingPermission,
      liveRunView,
    }),
  };
}

export function selectRunTranscriptView({
  runTraceView,
  planCards,
  runPlanViewState,
  runInProgress,
}: {
  runTraceView: RunTraceView;
  planCards: PlanCardView[];
  runPlanViewState: RunPlanViewState;
  runInProgress: boolean;
}): RunTranscriptView {
  return {
    runId: runTraceView.runId,
    status: runTranscriptStatus(runTraceView, runPlanViewState, runInProgress),
    trace: runTraceView,
    planCards,
    progressPlanCard: runPlanViewState.progressPlanCard,
    actionablePlanCard: runPlanViewState.actionablePlanCard,
    hasPublicProgress:
      runTraceView.steps.length > 0 ||
      runTraceView.permissions.length > 0 ||
      runTraceView.active,
    hasFinalAnswer: runTraceView.finalStep?.kind === "final",
  };
}

function runTranscriptStatus(
  runTraceView: RunTraceView,
  runPlanViewState: RunPlanViewState,
  runInProgress: boolean,
): RunTranscriptStatus {
  const actionableStatus = runPlanViewState.actionablePlanCard?.status;
  if (actionableStatus === "awaiting_approval") {
    return "awaiting_approval";
  }
  if (runTraceView.summary.status === "blocked" || actionableStatus === "blocked") {
    return "blocked";
  }
  if (runTraceView.summary.status === "failed") {
    return "failed";
  }
  if (runTraceView.summary.status === "cancelled") {
    return "cancelled";
  }
  if (runInProgress || runTraceView.active) {
    return "running";
  }
  if (runTraceView.finalStep || runTraceView.summary.status === "done") {
    return "completed";
  }
  return "idle";
}

export function selectPendingPermission(
  state: RuntimeProjectionState,
  authorizationLevel?: AuthorizationLevel,
): RuntimeEvent | undefined {
  if (authorizationLevel === "full") {
    return undefined;
  }

  const events = latestRunActivityEvents(state.orderedEvents);
  const resolvedIds = new Set<string>();
  for (const event of events) {
    if (event.type !== "permission_resolved") {
      continue;
    }
    const id = permissionEventId(event);
    if (id) {
      resolvedIds.add(id);
    }
  }

  let latestRunEnded = false;
  for (let index = events.length - 1; index >= 0; index -= 1) {
    const event = events[index];
    if (isProjectionTerminalEvent(event)) {
      latestRunEnded = true;
      continue;
    }
    if (event.type !== "permission_request" || latestRunEnded) {
      continue;
    }
    const mode = stringAt(event.payload, "mode");
    if (mode === "auto" || mode === "plan") {
      continue;
    }
    const id = permissionEventId(event);
    if (!id || !resolvedIds.has(id)) {
      return event;
    }
  }

  return undefined;
}

export function selectRunDiagnostics(
  state: RuntimeProjectionState,
  input: {
    pendingPermission?: RuntimeEvent;
    liveRunView?: LiveRunView;
  } = {},
): RuntimeRunDiagnostics | undefined {
  const events = latestRunActivityEvents(state.orderedEvents)
    .filter((event) => event.type !== "text_delta");
  if (events.length === 0 && !input.pendingPermission) {
    return undefined;
  }

  const terminal = [...events].reverse().find(isProjectionTerminalEvent);
  const failedEvent = [...events].reverse().find(isFailureEvidence);
  const failureForRunStatus = terminalSucceeded(terminal) ? undefined : failedEvent;
  const protocolDiagnostics = latestProtocolDiagnostics(events);
  const finalResultDiagnostics = latestFinalResultDiagnostics(events);
  const errorInfo = extractErrorInfo(failureForRunStatus ?? terminal);
  const runId = [...events].reverse().map(eventRunId).find(Boolean);
  const sessionId = [...events].reverse().map((event) => event.session_id).find(Boolean);
  const traceId =
    firstNonEmptyString(
      errorInfo.traceId,
      runId,
      sessionId,
      state.draft.activeRunId,
    ) ?? undefined;
  const status = diagnosticStatus({
    terminal,
    failedEvent: failureForRunStatus,
    pendingPermission: input.pendingPermission,
    liveRunView: input.liveRunView,
    events,
  });
  const fallbackFailureKind = latestRuntimeFailureKind(events, failureForRunStatus ?? terminal);

  return {
    traceId,
    runId,
    sessionId,
    status,
    finalStatus: finalResultDiagnostics.finalStatus,
    verificationStatus: finalResultDiagnostics.verificationStatus,
    failureStage: protocolDiagnostics.stage ?? failureStage(failureForRunStatus ?? terminal),
    errorCode: errorInfo.code ?? fallbackErrorCode(failureForRunStatus ?? terminal),
    errorMessage: errorInfo.message,
    errorSource: errorInfo.source,
    failureKind: protocolDiagnostics.failureKind ?? fallbackFailureKind,
    noEventMs: protocolDiagnostics.noEventMs,
    cancelLatencyMs: protocolDiagnostics.cancelLatencyMs,
    circuitBreaker: protocolDiagnostics.circuitBreaker,
    recoveryAction: protocolDiagnostics.recoveryAction,
    evidenceRefs: protocolDiagnostics.evidenceRefs.length > 0
      ? protocolDiagnostics.evidenceRefs
      : finalResultDiagnostics.evidenceRefs,
    unmetCriteria: finalResultDiagnostics.unmetCriteria,
    recoverable: protocolDiagnostics.recoverable ?? isRecoverable(events, failureForRunStatus ?? terminal),
    lastFailure: failedEvent ? evidenceFromEvent(failedEvent) : undefined,
    lastTool: selectLastTool(events),
    lastPermission: selectLastPermission(events, input.pendingPermission),
    decisionTrace: protocolDiagnostics.decisionTrace,
    stageDurations: selectStageDurations(events),
    recentEvidence: events
      .filter(isDiagnosticEvidenceEvent)
      .slice()
      .reverse()
      .slice(0, 6)
      .map(evidenceFromEvent),
  };
}

function latestProtocolDiagnostics(events: RuntimeEvent[]): {
  stage?: string;
  recoverable?: boolean;
  failureKind?: string;
  noEventMs?: number;
  cancelLatencyMs?: number;
  circuitBreaker?: string;
  recoveryAction?: string;
  evidenceRefs: string[];
  decisionTrace?: DecisionTraceView;
} {
  for (const event of [...events].reverse()) {
    if (event.type !== "run_activity") continue;
    const diagnostics = objectAt(event.payload, "diagnostics");
    if (!diagnostics) continue;
    return {
      stage: firstNonEmptyString(
        stringAt(diagnostics, "stage"),
        stringAt(event.payload, "kind"),
      ),
      recoverable: booleanAt(diagnostics, "recoverable"),
      failureKind: stringAt(diagnostics, "failure_kind"),
      noEventMs: numberAt(diagnostics, "no_event_ms"),
      cancelLatencyMs: numberAt(diagnostics, "cancel_latency_ms"),
      circuitBreaker: stringAt(diagnostics, "circuit_breaker"),
      recoveryAction: stringAt(diagnostics, "recovery_action"),
      evidenceRefs: stringArrayAt(diagnostics, "evidence_refs"),
      decisionTrace: decisionTraceView(objectAt(diagnostics, "decision_trace")),
    };
  }
  return { evidenceRefs: [] };
}

function decisionTraceView(
  trace: Record<string, unknown> | undefined,
): DecisionTraceView | undefined {
  if (!trace) {
    return undefined;
  }
  const goal = [
    stringAt(trace, "work_kind"),
    stringAt(trace, "primary_goal"),
    stringAt(trace, "target_kind"),
  ].filter(Boolean).join(" / ");
  const nextAction = stringAt(trace, "next_action") ?? "";
  const requiredCapabilities = stringArrayAt(trace, "required_capability_tags");
  const forbiddenCapabilities = stringArrayAt(trace, "forbidden_capability_tags");
  const exposedToolCount = numberAt(trace, "exposed_tool_count") ?? 0;
  const hiddenToolCount = numberAt(trace, "hidden_tool_count") ?? 0;
  const modelFallbackReason = stringAt(trace, "model_fallback_reason");
  const completionGate = stringAt(trace, "completion_gate") ?? "";
  const actionRequired = booleanAt(trace, "action_required") ?? false;
  const dependsOnPriorContext = booleanAt(trace, "depends_on_prior_context") ?? false;
  const externalResearchRequired = booleanAt(trace, "external_research_required") ?? false;
  const capabilityGap = booleanAt(trace, "capability_gap") ?? false;
  const skillDraftRequired = booleanAt(trace, "skill_draft_required") ?? false;
  const toolDraftRequired = booleanAt(trace, "tool_draft_required") ?? false;
  const clarificationRequired = booleanAt(trace, "clarification_required") ?? false;
  const clarificationKind = stringAt(trace, "clarification_kind");
  const planningRequired = booleanAt(trace, "planning_required") ?? false;
  const planningVisibility = stringAt(trace, "planning_visibility");
  const complexity = stringAt(trace, "complexity");
  const riskLevel = stringAt(trace, "risk_level");
  const discoveryFirst = booleanAt(trace, "discovery_first") ?? false;
  const assumptions = stringArrayAt(trace, "assumptions");
  const discoveryTargets = stringArrayAt(trace, "discovery_targets");
  const requirementInputPacketSchemaVersion = numberAt(
    trace,
    "requirement_input_packet_schema_version",
  );
  const requirementInputPacketSize = numberAt(trace, "requirement_input_packet_size");
  const truncatedFields = stringArrayAt(trace, "truncated_fields");
  const dataTrustSummary = stringArrayAt(trace, "data_trust_summary");
  const detail = [
    nextAction ? `next=${nextAction}` : undefined,
    requiredCapabilities.length > 0
      ? `required=${requiredCapabilities.join(", ")}`
      : undefined,
    actionRequired ? "action=true" : undefined,
    dependsOnPriorContext ? "prior=true" : undefined,
    externalResearchRequired ? "web=true" : undefined,
    capabilityGap ? "gap=true" : undefined,
    skillDraftRequired || toolDraftRequired ? "draft=true" : undefined,
    clarificationRequired ? `clarification=${clarificationKind || "required"}` : undefined,
    planningVisibility ? `planning=${planningVisibility}` : undefined,
    complexity ? `complexity=${complexity}` : undefined,
    riskLevel ? `risk=${riskLevel}` : undefined,
    discoveryFirst ? "discovery_first=true" : undefined,
    requirementInputPacketSchemaVersion
      ? `input_schema=${requirementInputPacketSchemaVersion}`
      : undefined,
    requirementInputPacketSize ? `input_packet=${requirementInputPacketSize}b` : undefined,
    truncatedFields.length > 0 ? `truncated=${truncatedFields.join(", ")}` : undefined,
    dataTrustSummary.length > 0 ? `trust=${dataTrustSummary.join(", ")}` : undefined,
    `tools=${exposedToolCount}/${hiddenToolCount}`,
    modelFallbackReason ? `fallback=${modelFallbackReason}` : undefined,
    completionGate ? `gate=${completionGate}` : undefined,
  ].filter(Boolean).join(" - ");
  return {
    goal,
    nextAction,
    requiredCapabilities,
    forbiddenCapabilities,
    risk: stringArrayAt(trace, "risk"),
    exposedToolCount,
    hiddenToolCount,
    modelUsed: booleanAt(trace, "model_used") ?? false,
    modelFallbackReason,
    actionRequired,
    dependsOnPriorContext,
    externalResearchRequired,
    capabilityGap,
    skillDraftRequired,
    toolDraftRequired,
    clarificationRequired,
    clarificationKind,
    planningRequired,
    planningVisibility,
    complexity,
    riskLevel,
    discoveryFirst,
    assumptions,
    discoveryTargets,
    requirementInputPacketSchemaVersion,
    requirementInputPacketSize,
    truncatedFields,
    dataTrustSummary,
    completionGate,
    detail,
  };
}

function latestFinalResultDiagnostics(events: RuntimeEvent[]): {
  finalStatus?: string;
  verificationStatus?: string;
  evidenceRefs: string[];
  unmetCriteria: string[];
} {
  for (const event of [...events].reverse()) {
    if (event.type !== "done") continue;
    const finalResult = objectAt(event.payload, "final_result");
    if (!finalResult) continue;
    return {
      finalStatus: stringAt(finalResult, "status"),
      verificationStatus: stringAt(finalResult, "verification.status"),
      evidenceRefs: stringArrayAt(finalResult, "evidence_packet_ids"),
      unmetCriteria: stringArrayAt(finalResult, "verification.unmet_criteria"),
    };
  }
  return { evidenceRefs: [], unmetCriteria: [] };
}

function latestRuntimeFailureKind(
  events: RuntimeEvent[],
  failure?: RuntimeEvent,
): string | undefined {
  const traceFailureKind = latestEngineTraceFailureKind(events);
  if (traceFailureKind) {
    return traceFailureKind;
  }

  const seen = new Set<string>();
  for (const event of [failure, ...[...events].reverse()]) {
    if (!event) continue;
    const key = event.id ?? `${event.type}:${event.sequence ?? ""}`;
    if (seen.has(key)) continue;
    seen.add(key);
    const classified = classifyDiagnosticFailureKind(event);
    if (classified) {
      return classified;
    }
  }
  return undefined;
}

function latestEngineTraceFailureKind(events: RuntimeEvent[]): string | undefined {
  for (const event of [...events].reverse()) {
    const failureKind = firstNonEmptyString(
      stringAt(event.payload, "result.diagnostics.trace.failure_kind"),
      stringAt(event.payload, "result.diagnostics.failure_kind"),
    );
    if (failureKind) {
      return normalizeFailureKind(failureKind);
    }
  }
  return undefined;
}

function classifyDiagnosticFailureKind(event: RuntimeEvent): string | undefined {
  const text = diagnosticClassificationText(event);
  const decision = firstNonEmptyString(
    stringAt(event.payload, "decision"),
    stringAt(event.payload, "record.decision"),
  )?.toLowerCase();

  if (
    event.type === "permission_resolved" &&
    (decision === "deny" || decision === "denied" || decision === "reject" || decision === "rejected")
  ) {
    return "permission_denied";
  }
  if (text.includes("permission_denied") || text.includes("permission denied")) {
    return "permission_denied";
  }
  if (
    text.includes("hash_mismatch") ||
    text.includes("hash conflict") ||
    text.includes("hash_conflict") ||
    text.includes("hash mismatch") ||
    text.includes("hash check failed")
  ) {
    return "hash_conflict";
  }
  if (
    hasEnabledDiagnosticFlag(text, /\btimed[-_ ]out\b(?:\s*[=:]\s*([a-z0-9_-]+))?/) ||
    hasEnabledDiagnosticFlag(text, /\btime[-_ ]out\b(?:\s*[=:]\s*([a-z0-9_-]+))?/) ||
    hasEnabledDiagnosticFlag(text, /\btimeout\b(?:\s*[=:]\s*([a-z0-9_-]+))?/)
  ) {
    return "timeout";
  }
  if (isSearchRelatedDiagnostic(text) && hasFreshnessUnverifiedSignal(text)) {
    return "search_freshness_unverified";
  }
  if (hasEnabledDiagnosticFlag(text, /\bcandidate[-_ ]only\b(?:\s*[=:]\s*([a-z0-9_-]+))?/)) {
    return "search_candidate_only";
  }
  if (isSearchRelatedDiagnostic(text) && hasEnabledDiagnosticFlag(text, /\bstale\b(?:\s*[=:]\s*([a-z0-9_-]+))?/)) {
    return "search_stale";
  }
  return undefined;
}

function diagnosticClassificationText(event: RuntimeEvent): string {
  return [
    event.type,
    stringAt(event.payload, "kind"),
    stringAt(event.payload, "title"),
    stringAt(event.payload, "detail"),
    stringAt(event.payload, "status"),
    stringAt(event.payload, "diagnostics.failure_kind"),
    stringAt(event.payload, "diagnostics.trace.failure_kind"),
    stringAt(event.payload, "result.diagnostics.trace.failure_kind"),
    stringAt(event.payload, "result.summary"),
    stringAt(event.payload, "error"),
    stringAt(event.payload, "message.content"),
    engineResultError(event),
    engineResultOutput(event),
    engineCallName(event),
    engineCallTarget(event),
    engineCallCommand(event),
  ]
    .filter(Boolean)
    .join(" ")
    .toLowerCase();
}

function normalizeFailureKind(value: string): string {
  return value.trim().toLowerCase().replace(/[\s-]+/g, "_");
}

function hasEnabledDiagnosticFlag(text: string, pattern: RegExp): boolean {
  const match = text.match(pattern);
  if (!match) return false;
  const value = match[1]?.toLowerCase();
  return value === undefined || !["0", "false", "no", "none"].includes(value);
}

function hasFreshnessUnverifiedSignal(text: string): boolean {
  return (
    text.includes("freshness_unverified") ||
    text.includes("freshness unverified") ||
    text.includes("requires_freshness_disclosure") ||
    /\bfreshness\s*[=:]\s*unverified\b/.test(text)
  );
}

function isSearchRelatedDiagnostic(text: string): boolean {
  return /\b(web[-_ ]?search|code[-_ ]?search|search|source|citation|candidate)\b/.test(text);
}

export function selectLatestRunEvents(
  state: RuntimeProjectionState,
): RuntimeEvent[] {
  return latestRunActivityEvents(state.orderedEvents);
}

export function selectPermissionReview(
  event: RuntimeEvent | undefined,
): PermissionReview | undefined {
  return derivePermissionReview(event);
}

function diagnosticStatus({
  terminal,
  failedEvent,
  pendingPermission,
  liveRunView,
  events,
}: {
  terminal?: RuntimeEvent;
  failedEvent?: RuntimeEvent;
  pendingPermission?: RuntimeEvent;
  liveRunView?: LiveRunView;
  events: RuntimeEvent[];
}): RuntimeDiagnosticStatus {
  if (pendingPermission) {
    return "blocked";
  }
  if (failedEvent) {
    if (failedEvent.type === "cancelled") {
      return "cancelled";
    }
    const payload = failedEvent.payload as Partial<RunActivityPayload>;
    if (failedEvent.type === "run_activity" && payload.status === "blocked") {
      return "blocked";
    }
    return "failed";
  }
  if (terminal?.type === "done") {
    const finalResultStatus = doneFinalResultTerminalStatus(terminal);
    if (finalResultStatus) {
      return finalResultStatus;
    }
    return "succeeded";
  }
  if (terminal?.type === "cancelled") {
    return "cancelled";
  }
  const terminalActivityStatus = terminalRunActivityStatus(terminal);
  if (terminalActivityStatus) {
    if (terminalActivityStatus === "succeeded") return "succeeded";
    if (terminalActivityStatus === "cancelled") return "cancelled";
    if (terminalActivityStatus === "blocked") return "blocked";
    if (terminalActivityStatus === "failed") return "failed";
  }
  if (liveRunView?.active || events.length > 0) {
    return "running";
  }
  return "idle";
}

function selectLastTool(events: RuntimeEvent[]): RuntimeDiagnosticTool | undefined {
  const tools = new Map<string, RuntimeDiagnosticTool>();
  let latest: RuntimeDiagnosticTool | undefined;
  for (const event of events) {
    if (!isToolEvent(event)) {
      continue;
    }
    const id = toolEventId(event) ?? event.id ?? `tool-${event.sequence ?? tools.size}`;
    const previous = tools.get(id);
    const payload = event.payload;
    const command = firstNonEmptyString(
      engineCallCommand(event),
      engineResultCommand(event),
      stringAt(payload, "command"),
      previous?.command,
    );
    const next: RuntimeDiagnosticTool = {
      id,
      name:
        firstNonEmptyString(
          engineCallName(event),
          previous?.name,
        ) ?? "tool",
      status: toolEventStatus(event),
      target:
        firstNonEmptyString(
          engineCallTarget(event),
          engineResultPath(event),
          stringAt(payload, "target"),
          command,
          previous?.target,
        ) ?? undefined,
      command: command ?? undefined,
      error:
        firstNonEmptyString(
          engineResultError(event),
          stringAt(payload, "error"),
          previous?.error,
        ) ?? undefined,
      durationMs:
        numberAt(payload, "duration_ms") ??
        numberAt(payload, "durationMs") ??
        numberAt(payload, "result.diagnostics.trace.duration_ms") ??
        numberAt(payload, "result.duration_ms") ??
        previous?.durationMs,
      timestamp: event.timestamp ?? previous?.timestamp,
    };
    tools.set(id, next);
    latest = next;
  }
  return latest;
}

function selectLastPermission(
  events: RuntimeEvent[],
  pendingPermission?: RuntimeEvent,
): RuntimeDiagnosticPermission | undefined {
  const permissions = new Map<string, RuntimeDiagnosticPermission>();
  let latest: RuntimeDiagnosticPermission | undefined;
  for (const event of events) {
    if (event.type !== "permission_request" && event.type !== "permission_resolved") {
      continue;
    }
    const id = permissionEventId(event) ?? event.id ?? `permission-${event.sequence ?? permissions.size}`;
    const previous = permissions.get(id);
    if (event.type === "permission_request") {
      const review = derivePermissionReview(event);
      latest = {
        requestId: id,
        status: "pending",
        action: review?.action ?? "permission",
        risk: review?.risk,
        policy: permissionPolicy(event),
        reason: review?.reason,
        affected: review?.affected,
        timestamp: event.timestamp,
      };
    } else {
      const decision = firstNonEmptyString(
        stringAt(event.payload, "decision"),
        stringAt(event.payload, "record.decision"),
      )?.toLowerCase();
      latest = {
        requestId: id,
        status:
          decision === "allow"
            ? "allowed"
            : decision === "deny"
              ? "denied"
              : "resolved",
        action: previous?.action ?? "permission",
        risk: previous?.risk,
        policy: permissionPolicy(event) ?? previous?.policy,
        reason:
          firstNonEmptyString(
            stringAt(event.payload, "reason"),
            stringAt(event.payload, "record.reason"),
            previous?.reason,
          ) ?? undefined,
        affected: previous?.affected,
        timestamp: event.timestamp ?? previous?.timestamp,
      };
    }
    permissions.set(id, latest);
  }

  if (pendingPermission) {
    const id = permissionEventId(pendingPermission);
    return (id ? permissions.get(id) : undefined) ?? selectLastPermission([pendingPermission]);
  }

  return latest;
}

function selectStageDurations(events: RuntimeEvent[]): RuntimeStageDuration[] {
  return events.flatMap((event) => {
    const durationMs =
      numberAt(event.payload, "duration_ms") ??
      numberAt(event.payload, "durationMs") ??
      numberAt(event.payload, "elapsed_ms") ??
      numberAt(event.payload, "elapsedMs");
    if (durationMs === undefined) {
      return [];
    }
    return [{
      stage: stageForEvent(event),
      durationMs,
      status: eventStatus(event),
      eventId: event.id ?? `${event.type}:${event.sequence ?? ""}`,
    }];
  });
}

function extractErrorInfo(event?: RuntimeEvent): {
  code?: string;
  message?: string;
  source?: string;
  traceId?: string;
} {
  if (!event) {
    return {};
  }
  const envelope = objectAt(event.payload, "envelope");
  return {
    code: firstNonEmptyString(
      typeof envelope?.code === "string" ? envelope.code : undefined,
      stringAt(event.payload, "error_code"),
      stringAt(event.payload, "errorCode"),
      stringAt(event.payload, "code"),
    ) ?? undefined,
    message: firstNonEmptyString(
      typeof envelope?.message === "string" ? envelope.message : undefined,
      stringAt(event.payload, "error"),
      stringAt(event.payload, "message.content"),
      stringAt(event.payload, "message"),
      stringAt(event.payload, "summary"),
      stringAt(event.payload, "detail"),
      stringAt(event.payload, "title"),
    ) ?? undefined,
    source: firstNonEmptyString(
      typeof envelope?.source === "string" ? envelope.source : undefined,
      stringAt(event.payload, "source"),
    ) ?? undefined,
    traceId: firstNonEmptyString(
      stringAt(event.payload, "trace_id"),
      stringAt(event.payload, "traceId"),
      stringAt(event.payload, "run_id"),
      event.run_id,
    ) ?? undefined,
  };
}

function fallbackErrorCode(event?: RuntimeEvent): string | undefined {
  if (!event || !isFailureEvidence(event)) {
    return undefined;
  }
  if (event.type === "interrupted") return "runtime_interrupted";
  if (event.type === "cancelled") return "runtime_cancelled";
  if (event.type === "run_activity") {
    const payload = event.payload as Partial<RunActivityPayload>;
    return payload.status === "blocked" ? "runtime_blocked" : "runtime_error";
  }
  return "runtime_error";
}

function failureStage(event?: RuntimeEvent): string | undefined {
  if (!event || !isFailureEvidence(event)) {
    return undefined;
  }
  return stageForEvent(event);
}

function isRecoverable(events: RuntimeEvent[], failure?: RuntimeEvent): boolean {
  const failureRecoverable = booleanAt(failure?.payload, "recoverable");
  if (failureRecoverable !== undefined) {
    return failureRecoverable;
  }
  return events.some((event) => {
    if (event.type !== "agent_status") return false;
    return (
      stringAt(event.payload, "phase") === "recoverable_interrupted" ||
      booleanAt(event.payload, "recoverable") === true
    );
  });
}

function isFailureEvidence(event: RuntimeEvent | undefined): event is RuntimeEvent {
  if (!event) return false;
  if (
    event.type === "error" ||
    event.type === "interrupted" ||
    event.type === "cancelled" ||
    event.type === "task_run_failed" ||
    event.type === "task_run_cancelled"
  ) {
    return true;
  }
  const status = terminalRunActivityStatus(event);
  return status === "failed" || status === "blocked" || status === "cancelled";
}

function isProjectionTerminalEvent(event: RuntimeEvent): boolean {
  return eventEndsRun(event);
}

function terminalSucceeded(event: RuntimeEvent | undefined): boolean {
  if (!event) {
    return false;
  }
  if (event.type === "done") {
    return doneFinalResultTerminalStatus(event) === undefined;
  }
  if (event.type === "task_run_completed") {
    return true;
  }
  return terminalRunActivityStatus(event) === "succeeded";
}

function doneFinalResultTerminalStatus(
  event: RuntimeEvent | undefined,
): RuntimeDiagnosticStatus | undefined {
  if (!event || event.type !== "done") {
    return undefined;
  }
  const finalResult = objectAt(event.payload, "final_result");
  if (!finalResult) {
    return undefined;
  }
  const finalStatus = stringAt(finalResult, "status");
  if (finalStatus === "blocked") {
    return "blocked";
  }
  if (finalStatus === "cancelled") {
    return "cancelled";
  }
  if (
    finalStatus === "failed" ||
    stringAt(finalResult, "verification.status") === "failed" ||
    stringArrayAt(finalResult, "verification.unmet_criteria").length > 0
  ) {
    return "failed";
  }
  return undefined;
}

function isDiagnosticEvidenceEvent(event: RuntimeEvent): boolean {
  return (
    event.type === "agent_status" ||
    event.type === "run_activity" ||
    event.type === "engine_call_started" ||
    event.type === "engine_call_finished" ||
    event.type === "permission_request" ||
    event.type === "permission_resolved" ||
    isProjectionTerminalEvent(event)
  );
}

function evidenceFromEvent(event: RuntimeEvent): RuntimeDiagnosticEvidence {
  return {
    eventId: event.id ?? `${event.type}:${event.sequence ?? ""}`,
    type: event.type,
    title: evidenceTitle(event),
    detail: evidenceDetail(event),
    stage: stageForEvent(event),
    status: eventStatus(event),
    timestamp: event.timestamp,
  };
}

function evidenceTitle(event: RuntimeEvent): string {
  return firstNonEmptyString(
    stringAt(event.payload, "title"),
    stringAt(event.payload, "summary"),
    engineCallName(event),
    stringAt(event.payload, "result.summary"),
    stringAt(event.payload, "reason"),
    event.type,
  )!;
}

function evidenceDetail(event: RuntimeEvent): string {
  return firstNonEmptyString(
    stringAt(event.payload, "detail"),
    protocolDiagnosticsSummary(event),
    engineTraceSummary(event),
    stringAt(event.payload, "target"),
    stringAt(event.payload, "error"),
    stringAt(event.payload, "message.content"),
    engineResultError(event),
    engineResultOutput(event),
    stringAt(event.payload, "result.summary"),
    engineCallTarget(event),
    engineCallCommand(event),
    stringAt(event.payload, "decision"),
    "",
  )!;
}

function stageForEvent(event: RuntimeEvent): string {
  if (event.type === "run_activity") {
    return firstNonEmptyString(
      stringAt(event.payload, "diagnostics.stage"),
      stringAt(event.payload, "kind"),
      stringAt(event.payload, "title"),
      event.type,
    )!;
  }
  if (event.type === "agent_status") {
    return firstNonEmptyString(
      stringAt(event.payload, "stage"),
      stringAt(event.payload, "phase"),
      event.type,
    )!;
  }
  return event.type;
}

function eventStatus(event: RuntimeEvent): string | undefined {
  return firstNonEmptyString(
    stringAt(event.payload, "diagnostics.status"),
    stringAt(event.payload, "status"),
    stringAt(event.payload, "phase"),
    event.type === "engine_call_finished" ? toolEventStatus(event) : undefined,
  );
}

function protocolDiagnosticsSummary(event: RuntimeEvent): string | undefined {
  const diagnostics = objectAt(event.payload, "diagnostics");
  if (!diagnostics) return undefined;
  const parts = [
    stringAt(diagnostics, "status"),
    stringAt(diagnostics, "final_outcome"),
    stringAt(diagnostics, "continuations_left"),
  ].filter(Boolean);
  return parts.length > 0 ? parts.join(" ") : undefined;
}

function engineTraceSummary(event: RuntimeEvent): string | undefined {
  const durationMs = numberAt(event.payload, "result.diagnostics.trace.duration_ms");
  const artifactCount = numberAt(event.payload, "result.diagnostics.trace.artifact_count");
  const artifactSizeBytes = numberAt(event.payload, "result.diagnostics.trace.artifact_size_bytes");
  const parts = [
    durationMs !== undefined ? `${durationMs} ms` : undefined,
    artifactCount !== undefined ? `${artifactCount} artifacts` : undefined,
    artifactSizeBytes !== undefined ? `${artifactSizeBytes} bytes` : undefined,
  ].filter(Boolean);
  return parts.length > 0 ? parts.join(", ") : undefined;
}

function isToolEvent(event: RuntimeEvent): boolean {
  return (
    event.type === "engine_call_started" ||
    event.type === "engine_call_finished"
  );
}

function toolEventStatus(event: RuntimeEvent): RunActivityStatus | "running" {
  if (event.type !== "engine_call_finished") {
    return "running";
  }
  const status = engineResultStatus(event);
  const exitCode = engineResultExitCode(event);
  const error = firstNonEmptyString(
    stringAt(event.payload, "error"),
    engineResultError(event),
  );
  if (status === "error" || status === "blocked" || status === "cancelled" || error || (exitCode !== undefined && exitCode !== 0)) {
    return "failed";
  }
  return "succeeded";
}

function toolEventId(event: RuntimeEvent): string | undefined {
  return engineCallId(event);
}

function permissionEventId(event: RuntimeEvent): string | undefined {
  return firstNonEmptyString(
    stringAt(event.payload, "id"),
    stringAt(event.payload, "request_id"),
    stringAt(event.payload, "requestId"),
    stringAt(event.payload, "permission_request_id"),
  );
}

function permissionPolicy(event: RuntimeEvent): string | undefined {
  return firstNonEmptyString(
    stringAt(event.payload, "policy"),
    stringAt(event.payload, "mode"),
    stringAt(event.payload, "risk"),
    stringAt(event.payload, "record.policy"),
    stringAt(event.payload, "record.mode"),
  ) ?? undefined;
}

function eventRunId(event: RuntimeEvent): string | undefined {
  return firstNonEmptyString(
    event.run_id,
    stringAt(event.payload, "run_id"),
    stringAt(event.payload, "runId"),
  ) ?? undefined;
}

function stringAt(source: unknown, path: string): string | undefined {
  const value = valueAt(source, path);
  return typeof value === "string" && value.trim() ? value : undefined;
}

function numberAt(source: unknown, path: string): number | undefined {
  const value = valueAt(source, path);
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

function booleanAt(source: unknown, path: string): boolean | undefined {
  const value = valueAt(source, path);
  return typeof value === "boolean" ? value : undefined;
}

function objectAt(source: unknown, path: string): Record<string, unknown> | undefined {
  const value = valueAt(source, path);
  return typeof value === "object" && value !== null
    ? value as Record<string, unknown>
    : undefined;
}

function stringArrayAt(source: unknown, path: string): string[] {
  const value = valueAt(source, path);
  return Array.isArray(value)
    ? value.filter((item): item is string => typeof item === "string" && item.trim().length > 0)
    : [];
}

function valueAt(source: unknown, path: string): unknown {
  return path.split(".").reduce<unknown>((value, key) => {
    if (typeof value === "object" && value !== null && key in value) {
      return (value as Record<string, unknown>)[key];
    }
    return undefined;
  }, source);
}

function firstNonEmptyString(...values: Array<string | undefined>): string | undefined {
  for (const value of values) {
    const trimmed = value?.trim();
    if (trimmed) {
      return trimmed;
    }
  }
  return undefined;
}
