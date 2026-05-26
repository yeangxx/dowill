import { getCurrentLocale, t } from "../../../i18n";
import type {
  AuthorizationLevel,
  RuntimeEvent,
  RunActivityPayload,
  SessionMessage,
} from "../../../types";
import {
  isTerminalRuntimeEvent,
} from "../domain/runtime-event";
import type { RuntimeProjectionState } from "../domain/run-state";
import type {
  RunTraceAction,
  RunTraceStep,
  RunTraceStepKind,
  RunTraceStepStatus,
  RunTraceSummary,
  RunTraceView,
} from "../domain/run-trace";
import { latestRunTerminalEvent } from "./run-event-selectors";
import {
  runTraceKindFromActivity,
  runTraceStatusFromActivity,
} from "../domain/run-trace";

export interface RunTraceViewInput {
  authorizationLevel?: AuthorizationLevel;
  activeRunId?: string;
  runActive?: boolean;
}

export interface RunTraceViewEntry {
  runId: string;
  input: string;
  firstSequence: number;
  startedAt?: string;
  lastEventAt?: string;
  terminalAt?: string;
  finalText: string;
  trace: RunTraceView;
}

export interface RunTraceMessageViewStateInput {
  messages: SessionMessage[];
  runTraceView: RunTraceView;
  runTraceViews: RunTraceViewEntry[];
  runInProgress: boolean;
  hasAnswerStreamingText?: boolean;
}

export interface RunTraceMessageViewState {
  traceBindings: Map<number, RunTraceViewEntry>;
  currentRunTraceBound: boolean;
  currentRunTraceEntry?: RunTraceViewEntry;
  showLiveRunCard: boolean;
  showStandaloneRunningProgress: boolean;
  showSeparateStreamingAnswer: boolean;
}

interface ToolTraceMetadata {
  engine?: string;
  action?: string;
  summary?: string;
  effects: string[];
  artifacts: string[];
  diagnostics: string[];
  eventIds: string[];
  durationMs?: number;
}

export function selectRunTraceView(
  state: RuntimeProjectionState,
  input: RunTraceViewInput = {},
): RunTraceView {
  const groups = groupedRunEvents(state.orderedEvents);
  const group = input.activeRunId
    ? groups.find((item) => item.runId === input.activeRunId)
    : groups.at(-1);
  if (group) {
    return buildRunTraceView(group.events, {
      ...input,
      activeRunId: group.runId,
    });
  }
  const events = latestRunEvents(state.orderedEvents, input.activeRunId);
  return buildRunTraceView(events, input);
}

export function selectRunTraceViews(
  state: RuntimeProjectionState,
  input: RunTraceViewInput = {},
): RunTraceViewEntry[] {
  return groupedRunEvents(state.orderedEvents)
    .map((group) => {
      const trace = buildRunTraceView(group.events, {
        authorizationLevel: input.authorizationLevel,
        activeRunId: group.runId,
        runActive: Boolean(input.runActive && input.activeRunId === group.runId),
      });
      return {
        runId: group.runId,
        input: group.input,
        firstSequence: group.firstSequence,
        startedAt: group.startedAt,
        lastEventAt: lastEventTimestamp(group.events),
        terminalAt: terminalEventTimestamp(group.events),
        finalText: finalTextFromEvents(group.events),
        trace,
      };
    })
    .filter(({ trace }) => trace.retained || trace.active);
}

export function selectRunTraceMessageViewState({
  messages,
  runTraceView,
  runTraceViews,
  runInProgress,
  hasAnswerStreamingText = false,
}: RunTraceMessageViewStateInput): RunTraceMessageViewState {
  const liveRunHasReviewableProgress =
    runTraceView.steps.length > 0 ||
    runTraceView.permissions.length > 0 ||
    Boolean(runTraceView.finalStep) ||
    runTraceView.summary.status === "failed" ||
    runTraceView.summary.status === "cancelled" ||
    runTraceView.summary.status === "blocked";
  const shouldRetainLiveRunCard =
    runTraceView.retained && liveRunHasReviewableProgress;
  const showLiveRunCard =
    (runTraceView.active ||
      shouldRetainLiveRunCard ||
      runTraceView.summary.status === "failed" ||
      runTraceView.summary.status === "cancelled" ||
      runInProgress) &&
    (
      runTraceView.retained ||
      runTraceView.steps.length > 0 ||
      runTraceView.permissions.length > 0 ||
      runInProgress
    );
  const traceBindings = bindRunTracesToAssistantMessages(messages, runTraceViews);
  const currentRunTraceBound = traceBindingsContainsRun(
    traceBindings,
    runTraceView.runId,
  );
  const currentRunTraceEntry = runTraceViews.find(
    (trace) => trace.runId === runTraceView.runId,
  );
  const showStandaloneRunningProgress =
    showLiveRunCard &&
    !currentRunTraceBound &&
    canRenderRunTraceAsStandalone(
      messages,
      currentRunTraceEntry,
      runTraceView,
      runInProgress,
    );
  return {
    traceBindings,
    currentRunTraceBound,
    currentRunTraceEntry,
    showLiveRunCard,
    showStandaloneRunningProgress,
    showSeparateStreamingAnswer:
      Boolean(hasAnswerStreamingText) && !showLiveRunCard,
  };
}

function buildRunTraceView(
  events: RuntimeEvent[],
  input: RunTraceViewInput = {},
): RunTraceView {
  const runId = traceRunId(events, input.activeRunId);
  const active = Boolean(input.runActive) && !hasTerminalEvent(events);
  const steps: RunTraceStep[] = [];
  const stepIndex = new Map<string, number>();
  const debugEvents: RuntimeEvent[] = [];
  const permissionRequests = new Map<string, RuntimeEvent>();
  const toolMetadata = new Map<string, ToolTraceMetadata>();
  const generatedNarrationIds = new Set<string>();
  let pendingModelNarration = false;

  for (const event of events) {
    if (event.type !== "text_delta") {
      debugEvents.push(event);
    }
    if (event.type === "agent_status") {
      const thinking = thinkingStepFromAgentStatus(event);
      if (thinking) {
        upsertStep(steps, stepIndex, thinking);
        pendingModelNarration = true;
      }
      continue;
    }
    if (event.type === "permission_request") {
      const requestId = permissionEventId(event);
      if (requestId) {
        permissionRequests.set(requestId, event);
      }
      const permissionStep = permissionStepFromRequest(event, input.authorizationLevel);
      if (permissionStep) {
        upsertStep(steps, stepIndex, permissionStep);
      }
      continue;
    }
    if (event.type === "permission_resolved") {
      const requestId = permissionEventId(event);
      if (!requestId) {
        continue;
      }
      const request = permissionRequests.get(requestId);
      const resolved = permissionStepFromResolution(event, request, input.authorizationLevel);
      if (resolved) {
        upsertStep(steps, stepIndex, resolved);
      }
      continue;
    }
    if (isEngineCallEvent(event)) {
      const toolCallId = engineCallEventId(event);
      if (toolCallId) {
        const metadata = mergeToolTraceMetadata(
          toolMetadata.get(toolCallId),
          toolTraceMetadataFromEvent(event),
        );
        toolMetadata.set(toolCallId, metadata);
        mergeToolMetadataIntoExistingStep(steps, toolCallId, metadata);
      }
      continue;
    }
    if (event.type === "run_activity") {
      const step = stepFromRunActivity(event, toolMetadata);
      if (step && shouldShowActivityStep(step)) {
        const narration = activityNarrationStepFromRunActivity(
          event,
          step,
          active,
          pendingModelNarration,
          generatedNarrationIds,
        );
        if (narration) {
          upsertStep(steps, stepIndex, narration);
        }
        upsertStep(steps, stepIndex, step);
      }
      pendingModelNarration = false;
      continue;
    }
    const planStep = stepFromPlanControlEvent(event);
    if (planStep) {
      settlePlanControlStep(steps, stepIndex, event, runId);
      upsertStep(steps, stepIndex, planStep);
      continue;
    }
    const terminal = terminalStepFromEvent(event);
    if (terminal) {
      upsertStep(steps, stepIndex, terminal);
    }
  }

  const legacyFinal = legacyAssistantFinalStep(events, active);
  if (legacyFinal) {
    upsertStep(steps, stepIndex, legacyFinal);
  }

  const hasOpenUserActivity = steps.some(
    (step) =>
      step.kind !== "thinking" &&
      step.kind !== "permission" &&
      step.kind !== "final" &&
      step.kind !== "error" &&
      (step.status === "running" || step.status === "queued" || step.status === "blocked"),
  );
  const hasRunningThinkingStep = steps.some(
    (step) => step.kind === "thinking" && step.status === "running",
  );
  if (active && !hasOpenUserActivity && !hasRunningThinkingStep) {
    upsertStep(steps, stepIndex, thinkingStep(events, input.activeRunId));
  }
  settleCompletedThinkingSteps(steps, active);

  const permissions = input.authorizationLevel === "full"
    ? []
    : steps.filter((step) => step.kind === "permission");
  const finalStepCandidate = [...steps].reverse().find(
    (step) => step.kind === "final" || step.kind === "error",
  );
  const finalStep = finalStepCandidate && !isSupersededBlockedFinalStep(finalStepCandidate, events)
    ? finalStepCandidate
    : undefined;
  const mainSteps = steps.filter(
    (step) => step.kind !== "permission" && step.kind !== "final" && step.kind !== "error",
  );

  return {
    runId,
    summary: traceSummary({ steps: mainSteps, permissions, finalStep, active }),
    steps: mainSteps,
    permissions,
    finalStep,
    debugEvents,
    active,
    retained: Boolean(finalStep || steps.length > 0),
  };
}

function upsertStep(
  steps: RunTraceStep[],
  stepIndex: Map<string, number>,
  step: RunTraceStep,
) {
  const index = stepIndex.get(step.id);
  if (index === undefined) {
    stepIndex.set(step.id, steps.length);
    steps.push(step);
    return;
  }
  const previous = steps[index];
  steps[index] = {
    ...previous,
    ...step,
    target: mergedStepTarget(previous, step),
    detail: mergedStepDetail(previous, step),
    eventIds: uniqueStrings([...previous.eventIds, ...step.eventIds]),
    actions: step.actions.length > 0 ? step.actions : previous.actions,
    canAct: mergedStepCanAct(previous, step),
    engine: step.engine ?? previous.engine,
    action: step.action ?? previous.action,
    effects: mergeTraceStrings(previous.effects, step.effects),
    artifacts: mergeTraceStrings(previous.artifacts, step.artifacts),
    diagnostics: mergeTraceStrings(previous.diagnostics, step.diagnostics),
  };
}

function mergedStepDetail(previous: RunTraceStep, step: RunTraceStep): string {
  if (previous.kind === "permission" && step.kind === "permission") {
    if (step.status === "blocked" || previous.status !== "blocked") {
      return firstNonEmptyString(previous.detail, step.detail, "")!;
    }
  }
  return firstNonEmptyString(step.detail, previous.detail, "")!;
}

function mergedStepTarget(previous: RunTraceStep, step: RunTraceStep): string {
  if (previous.kind === "permission" && step.kind === "permission") {
    return firstNonEmptyString(previous.target, step.target, "")!;
  }
  return step.target;
}

function mergedStepCanAct(previous: RunTraceStep, step: RunTraceStep): boolean {
  if (previous.kind === "permission" && step.kind === "permission" && step.status === "blocked") {
    return previous.canAct || step.canAct;
  }
  return step.canAct;
}

function stepFromRunActivity(
  event: RuntimeEvent,
  toolMetadata: Map<string, ToolTraceMetadata>,
): RunTraceStep | undefined {
  const payload = event.payload as Partial<RunActivityPayload>;
  const kind = runTraceKindForActivity(payload);
  if (!payload.activity_id || !kind || payload.visibility === "debug") {
    return undefined;
  }
  const metadata = payload.engine_call_id
    ? toolMetadata.get(payload.engine_call_id)
    : undefined;
  return {
    id: payload.activity_id,
    runId: eventRunId(event),
    kind,
    status: runTraceStatusFromActivity(payload.status),
    title: kind === "final"
      ? finalRunActivityTitle(payload)
      : titleForStep(kind, payload.title, payload.status, payload.kind),
    target: normalizeText(payload.target),
    detail: runActivityDetail(payload, metadata?.summary),
    timestamp: event.timestamp,
    durationMs: payload.duration_ms,
    eventIds: evidenceIds(event, [
      ...(payload.evidence_event_ids ?? []),
      ...(metadata?.eventIds ?? []),
    ]),
    toolCallId: payload.engine_call_id,
    engine: metadata?.engine,
    action: firstNonEmptyString(metadata?.action, payload.kind),
    effects: mergeTraceStrings(metadata?.effects),
    artifacts: mergeTraceStrings(metadata?.artifacts),
    diagnostics: mergeTraceStrings(
      metadata?.diagnostics,
      diagnosticsForActivity(payload),
    ),
    permissionRequestId: payload.permission_request_id,
    canAct: false,
    actions: actionsForStep(kind, payload.permission_request_id),
    debugPayload: event.payload,
  };
}

function isEngineCallEvent(event: RuntimeEvent): boolean {
  return event.type === "engine_call_started" || event.type === "engine_call_finished";
}

function engineCallEventId(event: RuntimeEvent): string | undefined {
  return firstNonEmptyString(
    stringAt(event.payload, "engine_call_id"),
    stringAt(event.payload, "engine_call.id"),
    stringAt(event.payload, "engine_call.call_id"),
  );
}

function toolTraceMetadataFromEvent(event: RuntimeEvent): ToolTraceMetadata {
  return {
    engine: firstNonEmptyString(
      stringAt(event.payload, "engine_call.engine_id"),
      stringAt(event.payload, "engine_call.engine"),
      stringAt(event.payload, "result.diagnostics.engine"),
      stringAt(event.payload, "result.diagnostics.trace.engine_id"),
    ),
    action: firstNonEmptyString(
      stringAt(event.payload, "engine_call.name"),
      stringAt(event.payload, "result.action_name"),
      stringAt(event.payload, "action"),
    ),
    summary: firstNonEmptyString(
      stringAt(event.payload, "result.summary"),
      stringAt(event.payload, "result.error.message"),
    ),
    effects: effectSummaries(event),
    artifacts: artifactSummaries(event),
    diagnostics: diagnosticsForEngineEvent(event),
    eventIds: event.id ? [event.id] : [],
    durationMs:
      numberAt(event.payload, "result.diagnostics.trace.duration_ms") ??
      numberAt(event.payload, "result.duration_ms"),
  };
}

function mergeToolTraceMetadata(
  previous: ToolTraceMetadata | undefined,
  next: ToolTraceMetadata,
): ToolTraceMetadata {
  return {
    engine: next.engine ?? previous?.engine,
    action: next.action ?? previous?.action,
    summary: next.summary ?? previous?.summary,
    effects: mergeTraceStrings(previous?.effects, next.effects) ?? [],
    artifacts: mergeTraceStrings(previous?.artifacts, next.artifacts) ?? [],
    diagnostics: mergeTraceStrings(previous?.diagnostics, next.diagnostics) ?? [],
    eventIds: uniqueStrings([...(previous?.eventIds ?? []), ...next.eventIds]),
    durationMs: next.durationMs ?? previous?.durationMs,
  };
}

function mergeToolMetadataIntoExistingStep(
  steps: RunTraceStep[],
  toolCallId: string,
  metadata: ToolTraceMetadata,
) {
  const index = steps.findIndex((step) => step.toolCallId === toolCallId);
  if (index < 0) {
    return;
  }
  const previous = steps[index];
  steps[index] = {
    ...previous,
    detail: firstNonEmptyString(previous.detail, metadata.summary, "")!,
    eventIds: uniqueStrings([...previous.eventIds, ...metadata.eventIds]),
    engine: previous.engine ?? metadata.engine,
    action: previous.action ?? metadata.action,
    effects: mergeTraceStrings(previous.effects, metadata.effects),
    artifacts: mergeTraceStrings(previous.artifacts, metadata.artifacts),
    diagnostics: mergeTraceStrings(previous.diagnostics, metadata.diagnostics),
    durationMs: previous.durationMs ?? metadata.durationMs,
  };
}

function runActivityDetail(
  payload: Partial<RunActivityPayload>,
  fallbackSummary?: string,
): string {
  return [
    firstNonEmptyString(normalizeText(payload.detail), fallbackSummary),
    evidenceSummaryForActivity(payload),
  ].filter(Boolean).join(" - ");
}

function evidenceSummaryForActivity(payload: Partial<RunActivityPayload>): string {
  const refs = activityEvidenceRefs(payload);
  const count = activityEvidenceCount(payload, refs.length);
  if (refs.length > 0) {
    const visible = refs.slice(0, 3).join(", ");
    const suffix = refs.length > 3 ? ` +${refs.length - 3}` : "";
    return `${t("evidence")}: ${visible}${suffix}`;
  }
  return count > 0 ? `${t("evidence")}: ${count}` : "";
}

function diagnosticsForActivity(payload: Partial<RunActivityPayload>): string[] {
  const diagnostics = payload.diagnostics;
  if (!diagnostics) {
    return [];
  }
  const parts = [
    labeledValue("stage", diagnostics.stage),
    labeledValue("status", diagnostics.status),
    labeledValue("failure", diagnostics.failure_kind),
    labeledNumber("evidence", diagnostics.evidence_count),
    labeledNumber("files", diagnostics.file_change_count),
    labeledNumber("tests", diagnostics.test_result_count),
    labeledNumber("blockers", diagnostics.blocker_count),
    labeledNumber("continuations", diagnostics.continuations_left),
    ...(diagnostics.reasons ?? []).map((reason) => labeledValue("reason", reason)),
  ].filter((part): part is string => Boolean(part));
  return uniqueStrings(parts);
}

function diagnosticsForEngineEvent(event: RuntimeEvent): string[] {
  const diagnostics = objectAt(event.payload, "result.diagnostics");
  const trace = objectAt(event.payload, "result.diagnostics.trace");
  const parts = [
    labeledValue("engine", stringAt(diagnostics, "engine")),
    labeledValue("status", stringAt(trace, "status")),
    labeledValue("failure", stringAt(trace, "failure_kind")),
    ...dataDiagnostics(valueAt(event.payload, "result.data")),
    labeledNumber("duration", numberAt(trace, "duration_ms"), "ms"),
    labeledNumber("artifacts", numberAt(trace, "artifact_count")),
    labeledNumber("bytes", numberAt(trace, "artifact_size_bytes")),
    booleanAt(trace, "observation_truncated") === true ? "observation_truncated" : undefined,
  ].filter((part): part is string => Boolean(part));
  return uniqueStrings(parts);
}

function dataDiagnostics(value: unknown, depth = 0): string[] {
  if (depth > 3) {
    return [];
  }
  if (Array.isArray(value)) {
    return value.flatMap((item) => dataDiagnostics(item, depth + 1));
  }
  const item = objectValue(value);
  if (!item) {
    return [];
  }
  const parts = [
    labeledValue("provider", stringAt(item, "provider")),
    labeledValue("query", stringAt(item, "query")),
    labeledValue("source", firstNonEmptyString(
      stringAt(item, "source_url"),
      stringAt(item, "url"),
      stringAt(item, "source.url"),
    )),
    labeledValue("source_state", stringAt(item, "source_state")),
    labeledValue("trust", firstNonEmptyString(
      stringAt(item, "trust"),
      stringAt(item, "source_trust"),
      stringAt(item, "source.trust"),
    )),
    labeledValue("retrieved_at", stringAt(item, "retrieved_at")),
    labeledValue("fetched_at", stringAt(item, "fetched_at")),
    labeledValue("published_at", stringAt(item, "published_at")),
    labeledValue("error_kind", stringAt(item, "error_kind")),
    labeledValue("confidence", scalarDiagnosticValue(valueAt(item, "confidence"))),
    labeledValue("quality", scalarDiagnosticValue(valueAt(item, "quality"))),
    arrayCountDiagnostic("signals", valueAt(item, "signals")),
    arrayCountDiagnostic("failures", valueAt(item, "failures")),
    arrayCountDiagnostic("injection_warnings", valueAt(item, "injection_warnings")),
    arrayCountDiagnostic("warnings", valueAt(item, "warnings")),
    arrayCountDiagnostic("citations", valueAt(item, "citations")),
    arrayCountDiagnostic("source_refs", valueAt(item, "source_refs")),
    signalDiagnostic(valueAt(item, "signals"), "freshness_unverified"),
    signalDiagnostic(valueAt(item, "signals"), "requires_freshness_disclosure"),
    signalDiagnostic(valueAt(item, "signals"), "requires_open_before_citation"),
    booleanAt(item, "freshness_unverified") === true ? "freshness_unverified" : undefined,
    booleanAt(item, "requires_freshness_disclosure") === true
      ? "requires_freshness_disclosure"
      : undefined,
    booleanAt(item, "requires_open_before_citation") === true
      ? "requires_open_before_citation"
      : undefined,
    booleanAt(item, "needs_verification") === true ? "needs_verification" : undefined,
  ].filter((part): part is string => Boolean(part));
  const nested = Object.entries(item).flatMap(([, nestedValue]) =>
    typeof nestedValue === "object" && nestedValue !== null
      ? dataDiagnostics(nestedValue, depth + 1)
      : [],
  );
  return uniqueStrings([...parts, ...nested]);
}

function scalarDiagnosticValue(value: unknown): string | undefined {
  if (typeof value === "string") {
    return value.trim() || undefined;
  }
  if (typeof value === "number" && Number.isFinite(value)) {
    return String(value);
  }
  return undefined;
}

function arrayCountDiagnostic(label: string, value: unknown): string | undefined {
  return Array.isArray(value) && value.length > 0
    ? `${label}=${value.length}`
    : undefined;
}

function signalDiagnostic(value: unknown, signal: string): string | undefined {
  return Array.isArray(value) && value.some((item) => item === signal)
    ? signal
    : undefined;
}

function effectSummaries(event: RuntimeEvent): string[] {
  return arrayAt(event.payload, "result.effects")
    .map(effectSummary)
    .filter((effect): effect is string => Boolean(effect));
}

function effectSummary(effect: unknown): string | undefined {
  const item = objectValue(effect);
  if (!item) return undefined;
  const kind = stringAt(item, "kind");
  if (!kind) return undefined;
  const target = firstNonEmptyString(
    stringAt(item, "command"),
    stringAt(item, "path"),
    stringAt(item, "change.path"),
  );
  const exitCode = numberAt(item, "exit_code");
  const suffix = firstNonEmptyString(
    target,
    exitCode !== undefined ? `exit ${exitCode}` : undefined,
  );
  return suffix ? `${kind}: ${suffix}` : kind;
}

function artifactSummaries(event: RuntimeEvent): string[] {
  const artifactSummaries = arrayAt(event.payload, "result.artifacts")
    .map(artifactSummary)
    .filter((artifact): artifact is string => Boolean(artifact));
  const artifactRefSummaries = arrayAt(event.payload, "result.artifact_refs")
    .map((reference) => artifactRefSummary(reference))
    .filter((artifact): artifact is string => Boolean(artifact));
  const dataArtifactRefSummaries = artifactRefsFromData(valueAt(event.payload, "result.data"))
    .map((reference) => artifactRefSummary(reference))
    .filter((artifact): artifact is string => Boolean(artifact));
  return uniqueStrings([
    ...artifactSummaries,
    ...artifactRefSummaries,
    ...dataArtifactRefSummaries,
  ]);
}

function artifactSummary(artifact: unknown): string | undefined {
  const item = objectValue(artifact);
  if (!item) return undefined;
  const kind = stringAt(item, "kind");
  if (!kind) return undefined;
  const output = objectAt(item, "output");
  const target = firstNonEmptyString(
    stringAt(item, "change.path"),
    stringAt(item, "path"),
    stringAt(item, "label"),
    stringAt(item, "ref.id"),
    stringAt(item, "artifact_ref.id"),
    stringAt(item, "uri"),
    stringAt(item, "reference.uri"),
    numberAt(output, "exit_code") !== undefined ? `exit ${numberAt(output, "exit_code")}` : undefined,
  );
  return target ? `${kind}: ${target}` : kind;
}

function artifactRefSummary(reference: unknown): string | undefined {
  const item = objectValue(reference);
  if (!item) return typeof reference === "string" && reference.trim()
    ? `artifact_ref: ${reference.trim()}`
    : undefined;
  const target = firstNonEmptyString(
    stringAt(item, "uri"),
    stringAt(item, "id"),
    stringAt(item, "sha256"),
  );
  return target ? `artifact_ref: ${target}` : undefined;
}

function artifactRefsFromData(value: unknown, depth = 0): unknown[] {
  if (depth > 6) {
    return [];
  }
  if (Array.isArray(value)) {
    return value.flatMap((item) => artifactRefsFromData(item, depth + 1));
  }
  const item = objectValue(value);
  if (!item) {
    return [];
  }
  return Object.entries(item).flatMap(([key, nested]) => {
    if (key === "artifact_ref" || key === "content_ref" || key === "diff_ref") {
      return [nested];
    }
    return typeof nested === "object" && nested !== null
      ? artifactRefsFromData(nested, depth + 1)
      : [];
  });
}

function activityEvidenceRefs(payload: Partial<RunActivityPayload>): string[] {
  const refs = payload.diagnostics?.evidence_refs;
  return Array.isArray(refs)
    ? refs.filter((ref): ref is string => typeof ref === "string" && ref.trim().length > 0)
    : [];
}

function activityEvidenceCount(
  payload: Partial<RunActivityPayload>,
  fallback: number,
): number {
  const count = payload.diagnostics?.evidence_count;
  return typeof count === "number" && Number.isFinite(count) ? count : fallback;
}

function runTraceKindForActivity(
  payload: Partial<RunActivityPayload>,
): RunTraceStepKind | undefined {
  if (isOrchestrationWorkerActivity(payload)) {
    return "worker";
  }
  return runTraceKindFromActivity(payload.kind);
}

function isOrchestrationWorkerActivity(
  payload: Partial<RunActivityPayload>,
): boolean {
  const activityId = normalizeText(payload.activity_id);
  return (
    payload.kind === "thinking" &&
    payload.diagnostics?.stage === "orchestration" &&
    activityId.split(":").includes("worker")
  );
}

function thinkingStepFromAgentStatus(event: RuntimeEvent): RunTraceStep | undefined {
  if (stringAt(event.payload, "phase") !== "progress_narration") {
    return undefined;
  }
  const detail = publicStatusSummary(event);
  if (!detail) {
    return undefined;
  }
  const runId = eventRunId(event);
  return {
    id: `run:${runId}:narration:${event.id ?? event.sequence ?? event.timestamp ?? "latest"}`,
    runId,
    kind: "thinking",
    status: "running",
    title: detail,
    target: "",
    detail: "",
    timestamp: event.timestamp,
    eventIds: event.id ? [event.id] : [],
    canAct: false,
    actions: [],
    debugPayload: event.payload,
  };
}

function activityNarrationStepFromRunActivity(
  event: RuntimeEvent,
  step: RunTraceStep,
  active: boolean,
  hasPendingModelNarration: boolean,
  generatedNarrationIds: Set<string>,
): RunTraceStep | undefined {
  if (!active || hasPendingModelNarration || !shouldNarrateActivityStep(step)) {
    return undefined;
  }
  const id = `narration:${step.id}`;
  if (step.status !== "running" && step.status !== "queued") {
    return undefined;
  }
  if (generatedNarrationIds.has(id)) {
    return undefined;
  }
  generatedNarrationIds.add(id);
  return {
    id,
    runId: step.runId,
    kind: "thinking",
    status: "running",
    title: runningActivityNarration(
      step.kind,
      trimNarrationTarget(step.target),
      getCurrentLocale() === "zh-CN",
    ),
    target: "",
    detail: "",
    timestamp: step.timestamp,
    eventIds: event.id ? [event.id] : [],
    canAct: false,
    actions: [],
    debugPayload: event.payload,
  };
}

function shouldNarrateActivityStep(step: RunTraceStep): boolean {
  if (!step.target.trim()) {
    return false;
  }
  return (
    step.kind === "read" ||
    step.kind === "search" ||
    step.kind === "web" ||
    step.kind === "edit" ||
    step.kind === "write" ||
    step.kind === "command" ||
    step.kind === "verify"
  );
}

function runningActivityNarration(
  kind: RunTraceStepKind,
  target: string,
  zh: boolean,
): string {
  if (zh) {
    switch (kind) {
      case "read":
        return `我正在查�?${target}，接下来会根据内容继续定位相关实现。`;
      case "search":
        return `我正在搜�?${target}，接下来会根据匹配结果继续分析。`;
      case "web":
        return `我正在读取网络信�?${target}，接下来会提取和任务相关的结论。`;
      case "edit":
      case "write":
        return `我正在修�?${target}，接下来会检查改动并做必要验证。`;
      case "command":
        return `我正在运�?${target}，接下来会根据输出判断下一步处理。`;
      case "verify":
        return `我正在验�?${target}，接下来会根据结果决定是否继续调整。`;
      default:
        return `我正在处�?${target}，接下来会继续推进任务。`;
    }
  }
  switch (kind) {
    case "read":
      return `I am inspecting ${target}, then I will use the result to locate the relevant implementation.`;
    case "search":
      return `I am searching ${target}, then I will analyze the matching results.`;
    case "web":
      return `I am reading web context for ${target}, then I will extract the task-relevant findings.`;
    case "edit":
    case "write":
      return `I am updating ${target}, then I will review the change and verify it if needed.`;
    case "command":
      return `I am running ${target}, then I will use the output to decide the next step.`;
    case "verify":
      return `I am verifying ${target}, then I will decide whether more changes are needed.`;
    default:
      return `I am working on ${target}, then I will continue with the next step.`;
  }
}

function trimNarrationTarget(target: string): string {
  const trimmed = target.trim().replace(/\s+/g, " ");
  return trimmed.length > 120 ? `${trimmed.slice(0, 117)}...` : trimmed;
}

function settleCompletedThinkingSteps(steps: RunTraceStep[], active: boolean) {
  const thinkingSteps = steps.filter((step) => step.kind === "thinking");
  const hasLaterWork = steps.some((step) => step.kind !== "thinking");
  if (active && !hasLaterWork) {
    const latestThinking = thinkingSteps.at(-1);
    for (const step of thinkingSteps) {
      if (step !== latestThinking && step.status === "running") {
        step.status = "done";
      }
    }
    return;
  }
  for (const step of thinkingSteps) {
    if (step.status === "running") {
      step.status = "done";
    }
  }
}

function shouldShowActivityStep(step: RunTraceStep): boolean {
  if (step.kind === "thinking" || step.kind === "final" || step.kind === "error") {
    return true;
  }
  if (step.kind === "plan") {
    return true;
  }
  if (step.kind === "permission") {
    return step.status === "blocked" || step.status === "failed" || step.status === "done";
  }
  return Boolean(step.target.trim());
}

function stepFromPlanControlEvent(event: RuntimeEvent): RunTraceStep | undefined {
  if (
    event.type !== "task_plan_created" &&
    event.type !== "plan_approval_requested" &&
    event.type !== "plan_approved" &&
    event.type !== "plan_rejected" &&
    event.type !== "plan_clarification_requested" &&
    event.type !== "plan_clarification_received" &&
    event.type !== "replan_requested" &&
    event.type !== "task_run_status_changed"
  ) {
    return undefined;
  }
  const runId = eventRunId(event);
  const id = planControlStepId(event, runId);
  const status = planControlStepStatus(event);
  const title = planControlStepTitle(event);
  if (!title || !id || !status) {
    return undefined;
  }
  return {
    id,
    runId,
    kind: "plan",
    status,
    title,
    target: planControlStepTarget(event),
    detail: planControlStepDetail(event),
    timestamp: event.timestamp,
    eventIds: event.id ? [event.id] : [],
    canAct: false,
    actions: [],
    debugPayload: event.payload,
  };
}

function planControlStepId(event: RuntimeEvent, runId: string): string {
  if (event.type === "task_plan_created") {
    return `run:${runId}:plan-created:${planIdentity(event)}`;
  }
  if (event.type === "plan_approval_requested") {
    return planApprovalRequestStepId(runId, planIdentity(event));
  }
  if (event.type === "task_run_status_changed") {
    return `run:${runId}:status:${stringAt(event.payload, "status") ?? "unknown"}`;
  }
  return `run:${runId}:${event.type}:${planIdentity(event)}`;
}

function settlePlanControlStep(
  steps: RunTraceStep[],
  stepIndex: Map<string, number>,
  event: RuntimeEvent,
  runId: string,
) {
  if (event.type !== "plan_approved" && event.type !== "plan_rejected") {
    return;
  }
  const id = planApprovalRequestStepId(runId, planIdentity(event));
  const index = stepIndex.get(id);
  if (index === undefined) {
    return;
  }
  const previous = steps[index];
  steps[index] = {
    ...previous,
    status: event.type === "plan_approved" ? "done" : "failed",
    timestamp: event.timestamp ?? previous.timestamp,
    eventIds: uniqueStrings([
      ...previous.eventIds,
      ...(event.id ? [event.id] : []),
    ]),
    canAct: false,
    actions: [],
  };
}

function planApprovalRequestStepId(runId: string, planIdentity: string): string {
  return `run:${runId}:plan_approval_requested:${planIdentity}`;
}

function planControlStepStatus(event: RuntimeEvent): RunTraceStepStatus | undefined {
  if (event.type === "plan_approval_requested" || event.type === "plan_clarification_requested") {
    return "blocked";
  }
  if (event.type === "plan_rejected") {
    return "failed";
  }
  if (event.type === "task_run_status_changed") {
    const status = stringAt(event.payload, "status");
    if (status === "ready_to_execute" || status === "planning") {
      return "done";
    }
    return undefined;
  }
  return "done";
}

function planControlStepTitle(event: RuntimeEvent): string | undefined {
  if (event.type === "task_plan_created") return t("activityPlanCreated");
  if (event.type === "plan_approval_requested") return t("activityPlanAwaitingApproval");
  if (event.type === "plan_approved") return t("activityPlanApproved");
  if (event.type === "plan_rejected") return t("activityPlanRejected");
  if (event.type === "plan_clarification_requested") return t("activityPlanNeedsClarification");
  if (event.type === "plan_clarification_received") return t("activityPlanClarificationSubmitted");
  if (event.type === "replan_requested") return t("activityPlanReplanRequested");
  if (event.type === "task_run_status_changed") {
    const status = stringAt(event.payload, "status");
    if (status === "ready_to_execute") return t("activityPlanResuming");
    if (status === "planning") return t("activityPlanningWork");
  }
  return undefined;
}

function planControlStepTarget(event: RuntimeEvent): string {
  return firstNonEmptyString(
    stringAt(event.payload, "plan.goal"),
    stringAt(event.payload, "clarification.question"),
    stringAt(event.payload, "response"),
    stringAt(event.payload, "reason"),
    stringAt(event.payload, "plan_id"),
    stringAt(event.payload, "approval.plan_id"),
    "",
  )!;
}

function planControlStepDetail(event: RuntimeEvent): string {
  return firstNonEmptyString(
    stringAt(event.payload, "plan.summary"),
    stringAt(event.payload, "reason"),
    stringAt(event.payload, "approval.note"),
    stringAt(event.payload, "status"),
    "",
  )!;
}

function planIdentity(event: RuntimeEvent): string {
  return firstNonEmptyString(
    stringAt(event.payload, "plan.id"),
    stringAt(event.payload, "plan_id"),
    stringAt(event.payload, "approval.plan_id"),
    String(event.sequence ?? event.id ?? event.timestamp ?? "latest"),
  )!;
}

function permissionStepFromRequest(
  event: RuntimeEvent,
  authorizationLevel?: AuthorizationLevel,
): RunTraceStep | undefined {
  if (authorizationLevel === "full") {
    return undefined;
  }
  const mode = stringAt(event.payload, "mode");
  if (mode === "auto" || mode === "plan") {
    return undefined;
  }
  const requestId = permissionEventId(event);
  if (!requestId) {
    return undefined;
  }
  return {
    id: `permission:${requestId}`,
    runId: eventRunId(event),
    kind: "permission",
    status: "blocked",
    title: t("activityWaitingPermission"),
    target: permissionTarget(event),
    detail: permissionRequestDetail(event),
    timestamp: event.timestamp,
    eventIds: event.id ? [event.id] : [],
    permissionRequestId: requestId,
    canAct: true,
    actions: actionsForStep("permission", requestId),
    debugPayload: event.payload,
  };
}

function permissionStepFromResolution(
  event: RuntimeEvent,
  request: RuntimeEvent | undefined,
  authorizationLevel?: AuthorizationLevel,
): RunTraceStep | undefined {
  if (authorizationLevel === "full" || !request) {
    return undefined;
  }
  const requestId = permissionEventId(event);
  if (!requestId) {
    return undefined;
  }
  const decision = firstNonEmptyString(
    stringAt(event.payload, "decision"),
    stringAt(event.payload, "record.decision"),
  )?.toLowerCase();
  return {
    id: `permission:${requestId}`,
    runId: eventRunId(event),
    kind: "permission",
    status: decision === "deny" ? "failed" : "done",
    title: decision === "deny" ? t("activityPermissionDenied") : t("activityPermissionApproved"),
    target: permissionTarget(request),
    detail:
      firstNonEmptyString(
        stringAt(event.payload, "record.reason"),
        stringAt(event.payload, "reason"),
        stringAt(request.payload, "reason"),
        permissionRequestDetail(request),
        "",
      ) ?? "",
    timestamp: event.timestamp,
    eventIds: event.id ? [event.id] : [],
    permissionRequestId: requestId,
    canAct: false,
    actions: [],
    debugPayload: event.payload,
  };
}

function terminalStepFromEvent(event: RuntimeEvent): RunTraceStep | undefined {
  if (!isTerminalRuntimeEvent(event)) {
    return undefined;
  }
  const status = terminalStatus(event);
  const kind: RunTraceStepKind = status === "done" ? "final" : "error";
  return {
    id: `run:${eventRunId(event)}:terminal`,
    runId: eventRunId(event),
    kind,
    status,
    title: kind === "final" ? t("runComplete") : terminalTitle(event),
    target: "",
    detail: terminalDetail(event),
    timestamp: event.timestamp,
    eventIds: event.id ? [event.id] : [],
    canAct: false,
    actions: [],
    debugPayload: event.payload,
  };
}

function legacyAssistantFinalStep(
  events: RuntimeEvent[],
  active: boolean,
): RunTraceStep | undefined {
  if (active || hasTerminalEvent(events)) {
    return undefined;
  }
  const completedIndex = findLastIndex(
    events,
    (event) => event.type === "assistant_message_completed",
  );
  if (completedIndex < 0) {
    return undefined;
  }
  const completed = events[completedIndex];
  if (assistantCompletionHasToolCalls(completed)) {
    return undefined;
  }
  if (events.slice(completedIndex + 1).some(isPostAssistantWorkEvidence)) {
    return undefined;
  }
  return {
    id: `run:${eventRunId(completed)}:assistant-message-completed`,
    runId: eventRunId(completed),
    kind: "final",
    status: "done",
    title: t("runComplete"),
    target: "",
    detail: "",
    timestamp: completed.timestamp,
    eventIds: completed.id ? [completed.id] : [],
    canAct: false,
    actions: [],
    debugPayload: completed.payload,
  };
}

function assistantCompletionHasToolCalls(event: RuntimeEvent): boolean {
  const toolCalls = valueAt(event.payload, "message.tool_calls");
  return Array.isArray(toolCalls) && toolCalls.length > 0;
}

function isPostAssistantWorkEvidence(event: RuntimeEvent): boolean {
  return (
    event.type === "agent_status" ||
    event.type === "text_delta" ||
    event.type === "run_activity" ||
    event.type === "engine_call_started" ||
    event.type === "engine_call_delta" ||
    event.type === "engine_call_finished" ||
    event.type === "permission_request" ||
    event.type === "permission_resolved" ||
    event.type === "checkpoint_created" ||
    event.type === "context_compacted"
  );
}

function thinkingStep(events: RuntimeEvent[], activeRunId?: string): RunTraceStep {
  const last = events.at(-1);
  const runId = activeRunId ?? (last ? eventRunId(last) : "__pending__");
  return {
    id: `run:${runId}:thinking`,
    runId,
    kind: "thinking",
    status: "running",
    title: t("runTraceThinking"),
    target: "",
    detail: "",
    timestamp: last?.timestamp,
    eventIds: last?.id ? [last.id] : [],
    canAct: false,
    actions: [],
  };
}

function traceSummary(input: {
  steps: RunTraceStep[];
  permissions: RunTraceStep[];
  finalStep?: RunTraceStep;
  active: boolean;
}): RunTraceSummary {
  const blockedPermission = [...input.permissions].reverse().find(
    (step) => step.status === "blocked",
  );
  if (blockedPermission && !input.finalStep) {
    return {
      title: t("agentWaitingPermission"),
      detail: blockedPermission.target,
      status: "blocked",
      count: visibleStepCount(input.steps),
    };
  }
  const blockedStep = [...input.steps].reverse().find(
    (step) => step.status === "blocked",
  );
  if (blockedStep && !input.finalStep && !input.active) {
    return {
      title: blockedStep.title,
      detail: stepSummaryDetail(blockedStep),
      status: "blocked",
      count: visibleStepCount(input.steps),
    };
  }
  const running = [...input.steps].reverse().find(
    (step) => step.status === "running" || step.status === "queued",
  );
  if (running && !input.finalStep) {
    return {
      title: running.title,
      detail: stepSummaryDetail(running),
      status: running.status,
      count: visibleStepCount(input.steps),
    };
  }
  if (input.active) {
    return {
      title: t("runTraceThinking"),
      detail: "",
      status: "running",
      count: visibleStepCount(input.steps),
    };
  }
  if (input.finalStep) {
    const completed = input.steps.filter((step) => step.status === "done").length;
    return {
      title: input.finalStep.title,
      detail: completed > 0 ? `${completed} ${t("actions")}` : input.finalStep.detail,
      status: input.finalStep.status,
      count: completed,
    };
  }
  const failed = [...input.steps, ...input.permissions]
    .reverse()
    .find((step) => step.status === "failed" || step.status === "cancelled");
  if (failed) {
    return {
      title: failed.status === "cancelled" ? t("agentStopped") : t("agentNeedsAttention"),
      detail: stepSummaryDetail(failed),
      status: failed.status,
      count: visibleStepCount(input.steps),
    };
  }
  return {
    title: t("agentWorking"),
    detail: "",
    status: "running",
    count: visibleStepCount(input.steps),
  };
}

function visibleStepCount(steps: RunTraceStep[]): number {
  return steps.filter((step) => step.kind !== "thinking").length;
}

function titleForStep(
  kind: RunTraceStepKind,
  fallback?: string,
  activityStatus?: RunActivityPayload["status"],
  activityKind?: RunActivityPayload["kind"],
): string {
  const fallbackText = normalizeText(fallback);
  switch (kind) {
    case "thinking":
      return t("runTraceThinking");
    case "worker":
      return fallbackText || t("runTraceThinking");
    case "plan":
      return t("plan");
    case "read":
      if (activityKind === "project_scan") {
        return activityStatus === "succeeded" ? t("activityInspectedProject") : t("activityInspectingProject");
      }
      return activityStatus === "succeeded" ? t("activityReadFiles") : t("activityReadingFiles");
    case "search":
      return activityStatus === "succeeded" ? t("activitySearchedCode") : t("activitySearchingCode");
    case "web":
      return webTitle(fallbackText, activityStatus, activityKind);
    case "edit":
    case "write":
      if (activityStatus === "failed") return t("activityFileEditFailed");
      return activityStatus === "succeeded" ? t("activityEditedFiles") : t("activityEditingFiles");
    case "command":
      if (activityStatus === "failed") return t("activityCommandFailed");
      return activityStatus === "succeeded" ? t("activityCommandCompleted") : t("activityRunningCommand");
    case "verify":
      return activityStatus === "failed"
        ? t("failedVerification")
        : activityStatus === "succeeded"
          ? t("passedVerification")
          : t("activityVerifying");
    case "permission":
      if (activityStatus === "succeeded") return t("activityPermissionApproved");
      if (activityStatus === "failed") return t("activityPermissionDenied");
      return t("activityWaitingPermission");
    case "checkpoint":
      return t("activityCheckpointCreated");
    case "final":
      return activityStatus === "blocked" ? t("blocked") : t("activityFinalResponseReady");
    case "error":
      return t("runtimeError");
  }
}

function finalRunActivityTitle(payload: Partial<RunActivityPayload>): string {
  if (payload.status !== "blocked") {
    return t("activityFinalResponseReady");
  }
  const detail = normalizeText(payload.detail);
  if (detail === "plan_awaiting_approval") {
    return t("activityPlanAwaitingApproval");
  }
  if (detail === "web_research_provider_blocker") {
    return t("webResearchUnavailable");
  }
  return t("blocked");
}

function webTitle(
  fallbackText: string,
  activityStatus?: RunActivityPayload["status"],
  activityKind?: RunActivityPayload["kind"],
): string {
  const lowered = fallbackText.toLowerCase();
  if (activityKind === "web_read" || lowered.includes("page") || lowered.includes("url")) {
    return activityStatus === "succeeded" ? t("activityReadWebPage") : t("activityReadingWebPage");
  }
  return activityStatus === "succeeded" ? t("activitySearchedWeb") : t("activitySearchingWeb");
}

function actionsForStep(
  kind: RunTraceStepKind,
  permissionRequestId?: string,
): RunTraceAction[] {
  if (kind !== "permission" || !permissionRequestId) {
    return [];
  }
  return [
    { kind: "allow_once", label: t("allow") },
    { kind: "allow_session", label: t("sessionAllow") },
    { kind: "deny", label: t("deny") },
  ];
}

function permissionTarget(event: RuntimeEvent): string {
  const action = objectAt(event.payload, "action");
  if (action) {
    const command = valueAt(action, "command");
    if (Array.isArray(command)) {
      return command.filter((part): part is string => typeof part === "string").join(" ");
    }
    return firstNonEmptyString(
      typeof command === "string" ? command : undefined,
      stringAt(action, "path"),
      stringAt(action, "target"),
      stringAt(action, "name"),
      stringAt(action, "call.name"),
      stringAt(event.payload, "context.tool_name"),
      stringAt(action, "kind"),
      "",
    )!;
  }
  return firstNonEmptyString(
    stringAt(event.payload, "context.tool_name"),
    stringAt(event.payload, "context.summary"),
    stringAt(event.payload, "reason"),
    "",
  )!;
}

function permissionRequestDetail(event: RuntimeEvent): string {
  const target = permissionTarget(event);
  return firstDistinctNonEmptyString(
    target,
    stringAt(event.payload, "reason"),
    stringAt(event.payload, "context.reason"),
    stringAt(event.payload, "context.task_run_step.title"),
    stringAt(event.payload, "context.summary"),
    permissionRiskDetail(event),
    "",
  )!;
}

function permissionRiskDetail(event: RuntimeEvent): string | undefined {
  const risk = stringAt(event.payload, "risk");
  return risk ? `${t("risk")}: ${risk}` : undefined;
}

function latestRunEvents(events: RuntimeEvent[], activeRunId?: string): RuntimeEvent[] {
  if (activeRunId) {
    return events.filter((event) => {
      const runId = eventRunId(event);
      return runId === "__pending__" || runId === activeRunId;
    });
  }
  let start = 0;
  for (let index = events.length - 1; index >= 0; index -= 1) {
    if (events[index].type === "run_started") {
      start = index;
      break;
    }
  }
  return events.slice(start);
}

function bindRunTracesToAssistantMessages(
  messages: SessionMessage[],
  traces: RunTraceViewEntry[],
): Map<number, RunTraceViewEntry> {
  const bindings = new Map<number, RunTraceViewEntry>();
  const usedAssistantIndexes = new Set<number>();
  const orderedTraces = [...traces].sort(compareRunTraceEntries);

  for (const trace of orderedTraces) {
    const directIndex = findAssistantMessageIndexForTrace(
      messages,
      trace,
      usedAssistantIndexes,
    );
    if (directIndex >= 0) {
      bindings.set(directIndex, trace);
      usedAssistantIndexes.add(directIndex);
      continue;
    }

    const assistantIndex = findAssistantMessageIndexAfterUser(
      messages,
      trace,
      usedAssistantIndexes,
    );
    if (assistantIndex >= 0) {
      bindings.set(assistantIndex, trace);
      usedAssistantIndexes.add(assistantIndex);
    }
  }

  return bindings;
}

function traceBindingsContainsRun(
  bindings: Map<number, RunTraceViewEntry>,
  runId: string,
): boolean {
  for (const trace of bindings.values()) {
    if (trace.runId === runId) {
      return true;
    }
  }
  return false;
}

function canRenderRunTraceAsStandalone(
  messages: SessionMessage[],
  traceEntry: RunTraceViewEntry | undefined,
  trace: RunTraceView,
  runInProgress: boolean,
): boolean {
  if (trace.active || runInProgress) {
    return true;
  }
  if (messages.length === 0) {
    return trace.retained;
  }

  const latestUserIndex = findLatestUserMessageIndex(messages);
  if (latestUserIndex < 0 || hasAssistantMessageAfter(messages, latestUserIndex)) {
    return false;
  }
  if (!traceEntry) {
    return false;
  }
  return traceEntryMatchesUserTurn(traceEntry, messages[latestUserIndex]);
}

function traceEntryMatchesUserTurn(
  trace: RunTraceViewEntry,
  userMessage: SessionMessage,
): boolean {
  const normalizedInput = normalizeTraceInput(trace.input);
  if (normalizedInput) {
    return normalizeTraceInput(userMessage.content) === normalizedInput;
  }

  const userTime = parseTime(userMessage.timestamp);
  const traceStart = parseTime(trace.startedAt ?? trace.lastEventAt);
  if (userTime === undefined || traceStart === undefined) {
    return false;
  }
  return traceStart >= userTime - 30_000;
}

function findLatestUserMessageIndex(messages: SessionMessage[]): number {
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    if (messages[index].role === "user") {
      return index;
    }
  }
  return -1;
}

function hasAssistantMessageAfter(
  messages: SessionMessage[],
  userIndex: number,
): boolean {
  for (let index = userIndex + 1; index < messages.length; index += 1) {
    if (messages[index].role === "assistant") {
      return true;
    }
  }
  return false;
}

function findAssistantMessageIndexAfterUser(
  messages: SessionMessage[],
  trace: RunTraceViewEntry,
  usedAssistantIndexes: Set<number>,
): number {
  const normalizedInput = normalizeTraceInput(trace.input);
  let fallbackAssistantIndex = -1;
  for (let index = 0; index < messages.length; index += 1) {
    const message = messages[index];
    if (message.role !== "user") {
      continue;
    }
    const inputMatches =
      normalizedInput &&
      normalizeTraceInput(message.content) === normalizedInput;
    const nextUserIndex = findNextUserMessageIndex(messages, index + 1);
    const assistantIndex = findAssistantMessageIndex(
      messages,
      index + 1,
      nextUserIndex,
      usedAssistantIndexes,
    );
    if (assistantIndex < 0) {
      continue;
    }
    if (!assistantMessageCanOwnTrace(messages[assistantIndex], trace)) {
      continue;
    }
    if (inputMatches) {
      return assistantIndex;
    }
    if (fallbackAssistantIndex < 0) {
      fallbackAssistantIndex = assistantIndex;
    }
  }
  return normalizedInput ? -1 : fallbackAssistantIndex;
}

function findNextUserMessageIndex(
  messages: SessionMessage[],
  start: number,
): number {
  for (let index = start; index < messages.length; index += 1) {
    if (messages[index].role === "user") {
      return index;
    }
  }
  return messages.length;
}

function findAssistantMessageIndex(
  messages: SessionMessage[],
  start: number,
  end: number,
  usedAssistantIndexes: Set<number>,
): number {
  for (let index = end - 1; index >= start; index -= 1) {
    if (messages[index].role === "assistant" && !usedAssistantIndexes.has(index)) {
      return index;
    }
  }
  return -1;
}

function findAssistantMessageIndexForTrace(
  messages: SessionMessage[],
  trace: RunTraceViewEntry,
  usedAssistantIndexes: Set<number>,
): number {
  const finalText = normalizeTraceInput(trace.finalText);
  if (finalText) {
    for (let index = 0; index < messages.length; index += 1) {
      const message = messages[index];
      if (
        message.role === "assistant" &&
        !usedAssistantIndexes.has(index) &&
        normalizeTraceInput(message.content) === finalText
      ) {
        return index;
      }
    }
  }

  const terminalTime = parseTime(trace.terminalAt ?? trace.lastEventAt);
  if (terminalTime === undefined) {
    return -1;
  }
  let bestIndex = -1;
  let bestDistance = Number.POSITIVE_INFINITY;
  for (let index = 0; index < messages.length; index += 1) {
    const message = messages[index];
    if (message.role !== "assistant" || usedAssistantIndexes.has(index)) {
      continue;
    }
    const messageTime = parseTime(message.timestamp);
    if (messageTime === undefined) {
      continue;
    }
    const distance = Math.abs(messageTime - terminalTime);
    if (distance < bestDistance) {
      bestDistance = distance;
      bestIndex = index;
    }
  }
  return bestDistance <= 30_000 ? bestIndex : -1;
}

function assistantMessageCanOwnTrace(
  assistantMessage: SessionMessage,
  trace: RunTraceViewEntry,
): boolean {
  const traceStart = parseTime(trace.startedAt);
  const assistantTime = parseTime(assistantMessage.timestamp);
  if (traceStart === undefined || assistantTime === undefined) {
    return true;
  }
  return traceStart <= assistantTime + 30_000;
}

function compareRunTraceEntries(
  left: RunTraceViewEntry,
  right: RunTraceViewEntry,
): number {
  const leftTime = parseTime(left.startedAt ?? left.lastEventAt);
  const rightTime = parseTime(right.startedAt ?? right.lastEventAt);
  if (leftTime !== undefined && rightTime !== undefined && leftTime !== rightTime) {
    return leftTime - rightTime;
  }
  if (leftTime !== undefined && rightTime === undefined) return -1;
  if (leftTime === undefined && rightTime !== undefined) return 1;
  return left.firstSequence - right.firstSequence;
}

interface RunEventGroup {
  runId: string;
  input: string;
  firstSequence: number;
  startedAt?: string;
  events: RuntimeEvent[];
}

function groupedRunEvents(events: RuntimeEvent[]): RunEventGroup[] {
  const groups: RunEventGroup[] = [];
  const byRunId = new Map<string, RunEventGroup>();
  let currentGroup: RunEventGroup | undefined;
  let legacyGroupCount = 0;

  for (const event of events) {
    const runId = explicitEventRunId(event);
    const shouldAdoptLegacyPrelude =
      Boolean(runId) &&
      currentGroup !== undefined &&
      canAdoptPreludeGroup(currentGroup) &&
      !hasTerminalEvent(currentGroup.events) &&
      !byRunId.has(runId!);
    const groupId = runId
      ? (shouldAdoptLegacyPrelude ? adoptLegacyRunGroup(currentGroup!, runId, byRunId) : runId)
      : (
          event.type === "run_started" || !currentGroup
            ? `__legacy:${legacyGroupCount += 1}`
            : currentGroup.runId
        );
    let group = byRunId.get(groupId);
    if (!group) {
      group = {
        runId: groupId,
        input: "",
        firstSequence: event.sequence ?? Number.MAX_SAFE_INTEGER,
        startedAt: event.timestamp,
        events: [],
      };
      groups.push(group);
      byRunId.set(groupId, group);
    }
    currentGroup = group;
    group.events.push(event);
    group.firstSequence = Math.min(
      group.firstSequence,
      event.sequence ?? Number.MAX_SAFE_INTEGER,
    );
    if (event.type === "run_started") {
      group.input = firstNonEmptyString(group.input, stringAt(event.payload, "input"), "") ?? "";
      group.startedAt = group.startedAt ?? event.timestamp;
    } else if (
      event.type === "agent_status" &&
      stringAt(event.payload, "source") === "frontend"
    ) {
      group.input = firstNonEmptyString(group.input, stringAt(event.payload, "summary"), "") ?? "";
    }
  }

  return groups;
}

function canAdoptPreludeGroup(group: RunEventGroup): boolean {
  return (
    group.runId.startsWith("__legacy:") ||
    !group.events.some((event) => event.type === "run_started")
  );
}

function adoptLegacyRunGroup(
  group: RunEventGroup,
  runId: string,
  byRunId: Map<string, RunEventGroup>,
): string {
  byRunId.delete(group.runId);
  group.runId = runId;
  byRunId.set(runId, group);
  return runId;
}

function hasTerminalEvent(events: RuntimeEvent[]): boolean {
  return latestRunTerminalEvent(events, {
    ignore: isSupersededBlockedFinalActivity,
  }) !== undefined;
}

function findLastIndex<T>(items: T[], predicate: (item: T) => boolean): number {
  for (let index = items.length - 1; index >= 0; index -= 1) {
    if (predicate(items[index])) return index;
  }
  return -1;
}

function lastEventTimestamp(events: RuntimeEvent[]): string | undefined {
  return [...events].reverse().find((event) => event.timestamp)?.timestamp;
}

function terminalEventTimestamp(events: RuntimeEvent[]): string | undefined {
  return latestRunTerminalEvent(events)?.timestamp;
}

function finalTextFromEvents(events: RuntimeEvent[]): string {
  for (const event of [...events].reverse()) {
    if (event.type !== "done" && event.type !== "assistant_message_completed") {
      continue;
    }
    const content = stringAt(event.payload, "message.content");
    if (content) {
      return content;
    }
  }
  return "";
}

function isSupersededBlockedFinalStep(step: RunTraceStep, events: RuntimeEvent[]): boolean {
  if (step.kind !== "final" || step.status !== "blocked") {
    return false;
  }
  const sourceIndex = events.findIndex((event) =>
    event.id ? step.eventIds.includes(event.id) : false,
  );
  if (sourceIndex < 0) {
    return false;
  }
  return isSupersededBlockedFinalActivity(
    events[sourceIndex],
    events.slice(sourceIndex + 1),
  );
}

function isSupersededBlockedFinalActivity(
  event: RuntimeEvent,
  laterEvents: RuntimeEvent[],
): boolean {
  return isBlockedFinalRunActivity(event) && laterEvents.some(isPostBlockedFinalContinuation);
}

function isBlockedFinalRunActivity(event: RuntimeEvent): boolean {
  if (event.type !== "run_activity") {
    return false;
  }
  const payload = event.payload as Partial<RunActivityPayload>;
  return payload.kind === "final_response" && payload.status === "blocked";
}

function isPostBlockedFinalContinuation(event: RuntimeEvent): boolean {
  if (
    event.type === "plan_approved" ||
    event.type === "plan_clarification_received" ||
    event.type === "engine_call_started" ||
    event.type === "engine_call_delta" ||
    event.type === "engine_call_finished" ||
    event.type === "text_delta" ||
    event.type === "agent_status" ||
    event.type === "checkpoint_created"
  ) {
    return true;
  }
  if (event.type === "task_run_status_changed") {
    const status = stringAt(event.payload, "status");
    return status === "ready_to_execute" || status === "executing" || status === "verifying";
  }
  if (event.type === "run_activity") {
    const payload = event.payload as Partial<RunActivityPayload>;
    return payload.kind !== "final_response" && payload.kind !== "error";
  }
  return false;
}

function terminalStatus(event: RuntimeEvent): RunTraceStepStatus {
  if (event.type === "done" || event.type === "task_run_completed") return "done";
  if (event.type === "cancelled" || event.type === "task_run_cancelled") return "cancelled";
  if (event.type === "interrupted") return "failed";
  return "failed";
}

function terminalTitle(event: RuntimeEvent): string {
  if (event.type === "cancelled" || event.type === "task_run_cancelled") return t("agentStopped");
  if (event.type === "interrupted") return t("runtimeInterrupted");
  return t("failed");
}

function terminalDetail(event: RuntimeEvent): string {
  if (event.type === "done" || event.type === "task_run_completed") {
    return "";
  }
  return firstNonEmptyString(
    stringAt(event.payload, "message.content"),
    stringAt(event.payload, "message"),
    stringAt(event.payload, "error"),
    stringAt(event.payload, "envelope.message"),
    "",
  )!;
}

function stepSummaryDetail(step: RunTraceStep): string {
  return firstNonEmptyString(step.target, step.detail, "")!;
}

function evidenceIds(event: RuntimeEvent, payloadIds?: string[]): string[] {
  return uniqueStrings([
    event.id,
    ...(Array.isArray(payloadIds) ? payloadIds : []),
  ].filter((id): id is string => typeof id === "string" && id.trim().length > 0));
}

function traceRunId(events: RuntimeEvent[], activeRunId?: string): string {
  return firstNonEmptyString(
    activeRunId,
    ...events.map(explicitEventRunId),
    "__pending__",
  )!;
}

function explicitEventRunId(event: RuntimeEvent): string | undefined {
  return firstNonEmptyString(
    event.run_id,
    stringAt(event.payload, "run_id"),
    stringAt(event.payload, "runId"),
  );
}

function eventRunId(event: RuntimeEvent): string {
  return firstNonEmptyString(
    event.run_id,
    stringAt(event.payload, "run_id"),
    stringAt(event.payload, "runId"),
    "__pending__",
  )!;
}

function permissionEventId(event: RuntimeEvent): string | undefined {
  return firstNonEmptyString(
    stringAt(event.payload, "id"),
    stringAt(event.payload, "request_id"),
    stringAt(event.payload, "requestId"),
    stringAt(event.payload, "permission_request_id"),
  );
}

function normalizeText(value: unknown): string {
  return typeof value === "string" ? value.trim() : "";
}

function normalizeTraceInput(value: string): string {
  return value.trim().replace(/\s+/g, " ");
}

function parseTime(value: string | undefined): number | undefined {
  if (!value) return undefined;
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? parsed : undefined;
}

function publicStatusSummary(event: RuntimeEvent): string {
  const detail = firstNonEmptyString(
    stringAt(event.payload, "summary"),
    stringAt(event.payload, "detail"),
    stringAt(event.payload, "details.summary"),
    "",
  )!;
  if (!detail || detail === "agent_status") {
    return "";
  }
  if (/engine_call_id|stdout|stderr|payload|run id|sequence|reasoning_content/i.test(detail)) {
    return "";
  }
  return detail.length > 600 ? `${detail.slice(0, 600)}...` : detail;
}

function uniqueStrings(values: string[]): string[] {
  return [...new Set(values)];
}

function objectAt(source: unknown, path: string): Record<string, unknown> | undefined {
  const value = valueAt(source, path);
  return typeof value === "object" && value !== null
    ? value as Record<string, unknown>
    : undefined;
}

function objectValue(value: unknown): Record<string, unknown> | undefined {
  return typeof value === "object" && value !== null
    ? value as Record<string, unknown>
    : undefined;
}

function arrayAt(source: unknown, path: string): unknown[] {
  const value = valueAt(source, path);
  return Array.isArray(value) ? value : [];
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

function labeledValue(label: string, value: string | undefined): string | undefined {
  return value ? `${label}=${value}` : undefined;
}

function labeledNumber(
  label: string,
  value: number | undefined,
  suffix = "",
): string | undefined {
  return value === undefined ? undefined : `${label}=${value}${suffix}`;
}

function mergeTraceStrings(
  ...values: Array<string[] | undefined>
): string[] | undefined {
  const merged = uniqueStrings(
    values.flatMap((items) => items ?? [])
      .filter((item) => item.trim().length > 0),
  );
  return merged.length > 0 ? merged : undefined;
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

function firstDistinctNonEmptyString(
  duplicate: string | undefined,
  ...values: Array<string | undefined>
): string | undefined {
  const normalizedDuplicate = duplicate?.trim();
  for (const value of values) {
    const trimmed = value?.trim();
    if (trimmed && trimmed !== normalizedDuplicate) {
      return trimmed;
    }
  }
  return undefined;
}
