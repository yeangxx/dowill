import { t } from "../../../i18n";
import type {
  AgentRunView,
  PlanActionRef,
  PlanCardView,
  PlanClarificationResponseItem,
  RuntimeEvent,
  SessionMessage,
  TaskPlan,
} from "../../../types";
import { runtimeEventRunId } from "../domain/runtime-event";
import type { RunTraceViewEntry } from "./run-trace-selectors";

const pendingRunId = "__pending__";

export interface RunPlanViewState {
  runStatus: AgentRunView["status"];
  planStatus?: PlanCardView["status"];
  currentStepId?: string;
  terminalReason?: AgentRunView["status"];
  progressPanelVisible: boolean;
  progressPlanCard?: PlanCardView;
  actionablePlanCard?: PlanCardView;
}

export function selectPlanCardViews(
  events: RuntimeEvent[],
  snapshotPlan: TaskPlan | undefined,
  fallbackSessionId: string | undefined,
  snapshotPlans: TaskPlan[] = [],
): PlanCardView[] {
  const cards = new Map<string, PlanCardView & { order: number }>();
  const stepOverlays = new Map<
    string,
    Pick<PlanCardView["steps"][number], "status" | "evidence">
  >();
  const stepEvidence = new Map<string, string[]>();
  const runStarts = new Map<
    string,
    { startedAt?: string; turnOrdinal: number; input?: string }
  >();
  let order = 0;
  let runStartOrdinal = 0;

  for (const event of events) {
    if (event.type !== "run_started") continue;
    const payload = event.payload as Record<string, unknown>;
    const runId = event.run_id ?? stringValue(payload.run_id);
    if (!runId || runStarts.has(runId)) continue;
    runStarts.set(runId, {
      startedAt: event.timestamp,
      turnOrdinal: runStartOrdinal++,
      input: stringValue(payload.input),
    });
  }

  function upsertPlan(plan: TaskPlan, event?: RuntimeEvent) {
    const sessionId = plan.session_id ?? event?.session_id ?? fallbackSessionId;
    const runId = plan.run_id;
    const planId = plan.id;
    const revision = plan.revision;
    const key = runId ?? planId ?? `legacy-plan-${order}`;
    const previous = cards.get(key);
    const runStart = runId ? runStarts.get(runId) : undefined;
    const createdAt = previous?.createdAt ?? event?.timestamp ?? plan.updated_at;
    const updatedAt = plan.updated_at ?? event?.timestamp ?? previous?.updatedAt;
    const planClarificationAlreadySubmitted = clarificationMatchesSubmitted(
      plan.clarification,
      previous?.submittedClarification,
    );
    const clarification = plan.clarification && !planClarificationAlreadySubmitted
      ? plan.clarification
      : previous?.submittedClarification
        ? undefined
        : previous?.clarification;
    const submittedClarification = clarification
      ? undefined
      : previous?.submittedClarification;
    const preserveTerminalProjection =
      previous &&
      planCardStatusIsTerminal(previous.status) &&
      !timestampIsAfter(updatedAt, previous.updatedAt);
    const baseSteps = preserveTerminalProjection
      ? previous.steps
      : plan.steps?.length
        ? plan.steps
        : previous?.steps ?? [];
    const hasLiveStepOverlay = hasStepOverlay(planId, revision, baseSteps);
    const steps = mergeStepOverlays(planId, revision, baseSteps);
    const statusFallback =
      preserveTerminalProjection || planClarificationAlreadySubmitted
        ? previous?.status
        : plan.status ?? previous?.status;
    const status = projectPlanStatusFromSteps(
      steps,
      statusFallback,
      hasLiveStepOverlay,
    );
    cards.set(key, {
      key,
      order: previous?.order ?? order++,
      sessionId,
      runId,
      planId,
      revision,
      createdAt,
      runStartedAt: previous?.runStartedAt ?? runStart?.startedAt,
      turnOrdinal: previous?.turnOrdinal ?? runStart?.turnOrdinal,
      goal: plan.goal || previous?.goal || "",
      summary: plan.summary ?? previous?.summary,
      status,
      approvalRequired: Boolean(plan.approval_required ?? previous?.approvalRequired),
      clarification,
      submittedClarification,
      steps,
      updatedAt,
      actionable: false,
      actionRef: stablePlanActionRef({
        sessionId,
        runId,
        planId,
        revision,
        clarificationId: clarification?.id,
      }),
      staleReason: undefined,
    });
  }

  function mergeStepOverlays(
    planId: string | undefined,
    revision: number | undefined,
    steps: PlanCardView["steps"],
  ) {
    return steps.map((step) => {
      const stepId = step.step_id ?? `step-${step.id}`;
      const overlay =
        planId && revision != null
          ? stepOverlays.get(planStepOverlayKey(planId, revision, stepId))
          : undefined;
      const evidence = planId
        ? stepEvidence.get(planStepEvidenceKey(planId, stepId))
        : undefined;
      return overlay || evidence
        ? {
            ...step,
            status: overlay?.status ?? step.status,
            evidence: mergeEvidence(overlay?.evidence ?? step.evidence, evidence),
          }
        : step;
    });
  }

  function hasStepOverlay(
    planId: string | undefined,
    revision: number | undefined,
    steps: PlanCardView["steps"],
  ) {
    return Boolean(
      planId &&
        revision != null &&
        steps.some((step) =>
          stepOverlays.has(
            planStepOverlayKey(planId, revision, step.step_id ?? `step-${step.id}`),
          ),
        ),
    );
  }

  function updatePlanIdentity(
    event: RuntimeEvent,
    input: {
      runId?: string;
      planId?: string;
      revision?: number;
      status?: PlanCardView["status"];
      approvalRequired?: boolean;
      clarification?: PlanCardView["clarification"];
      clearClarification?: boolean;
      submittedClarification?: PlanCardView["submittedClarification"];
      clearSubmittedClarification?: boolean;
    },
  ) {
    const key = input.runId ?? input.planId;
    if (!key) return;
    const previous = cards.get(key);
    if (!previous) return;
    const clarification = input.clearClarification
      ? undefined
      : input.clarification ?? previous.clarification;
    const submittedClarification = input.submittedClarification
      ? {
          ...input.submittedClarification,
          clarification:
            input.submittedClarification.clarification ?? previous.clarification,
        }
      : input.clearSubmittedClarification
        ? undefined
        : previous.submittedClarification;
    const runId = previous.runId ?? input.runId;
    const runStart = runId ? runStarts.get(runId) : undefined;
    cards.set(key, {
      ...previous,
      sessionId: previous.sessionId ?? event.session_id ?? fallbackSessionId,
      runId,
      planId: previous.planId ?? input.planId,
      revision: previous.revision ?? input.revision,
      runStartedAt: previous.runStartedAt ?? runStart?.startedAt,
      turnOrdinal: previous.turnOrdinal ?? runStart?.turnOrdinal,
      status: input.status ?? previous.status,
      approvalRequired: input.approvalRequired ?? previous.approvalRequired,
      clarification,
      submittedClarification,
      updatedAt: event.timestamp ?? previous.updatedAt,
      actionRef: stablePlanActionRef({
        sessionId: previous.sessionId ?? event.session_id ?? fallbackSessionId,
        runId: previous.runId ?? input.runId,
        planId: previous.planId ?? input.planId,
        revision: previous.revision ?? input.revision,
        clarificationId: clarification?.id,
      }),
    });
  }

  function applyPlanStepEvent(event: RuntimeEvent) {
    const payload = event.payload as Record<string, unknown>;
    const planId = stringValue(payload.plan_id);
    const revision = numberValue(payload.plan_revision);
    const stepId = stringValue(payload.step_id);
    const status = planStepStatusValue(payload.status);
    if (!planId || revision == null || !stepId || !status) return;
    const overlay = {
      status,
      evidence: stringArrayValue(payload.evidence),
    };
    stepOverlays.set(planStepOverlayKey(planId, revision, stepId), overlay);
    for (const [key, previous] of cards) {
      if (previous.planId !== planId || previous.revision !== revision) continue;
      const steps = previous.steps.map((step) => {
        const currentStepId = step.step_id ?? `step-${step.id}`;
        return currentStepId === stepId
          ? {
              ...step,
              status,
              evidence: overlay.evidence ?? step.evidence,
            }
          : step;
      });
      cards.set(key, {
        ...previous,
        steps,
        status: projectPlanStatusFromSteps(steps, previous.status, true),
        approvalRequired: false,
        updatedAt: event.timestamp ?? previous.updatedAt,
      });
    }
  }

  function applyEvidencePacketEvent(event: RuntimeEvent) {
    const payload = event.payload as Record<string, unknown>;
    const result = objectValue(payload.result);
    const diagnostics = objectValue(result?.diagnostics);
    const packet = objectValue(diagnostics?.evidence_packet);
    const planId = stringValue(packet?.plan_id);
    const stepId = stringValue(packet?.step_id);
    const evidenceId = stringValue(packet?.id);
    applyStepEvidence(
      planId,
      stepId,
      evidenceId ? [evidenceId] : undefined,
      event,
    );
  }

  function applyRunActivityEvidenceEvent(event: RuntimeEvent) {
    const payload = event.payload as Record<string, unknown>;
    const diagnostics = objectValue(payload.diagnostics);
    applyStepEvidence(
      stringValue(diagnostics?.plan_id),
      stringValue(diagnostics?.step_id),
      stringArrayValue(diagnostics?.evidence_refs),
      event,
    );
  }

  function applyStepEvidence(
    planId: string | undefined,
    stepId: string | undefined,
    evidenceIds: string[] | undefined,
    event: RuntimeEvent,
  ) {
    if (!planId || !stepId || !evidenceIds?.length) return;
    const key = planStepEvidenceKey(planId, stepId);
    const mergedEvidence = mergeEvidence(stepEvidence.get(key), evidenceIds);
    if (!mergedEvidence) return;
    stepEvidence.set(key, mergedEvidence);
    for (const [cardKey, previous] of cards) {
      if (previous.planId !== planId) continue;
      const steps = previous.steps.map((step) => {
        const currentStepId = step.step_id ?? `step-${step.id}`;
        return currentStepId === stepId
          ? {
              ...step,
              evidence: mergeEvidence(step.evidence, evidenceIds),
            }
          : step;
      });
      cards.set(cardKey, {
        ...previous,
        steps,
        updatedAt: event.timestamp ?? previous.updatedAt,
      });
    }
  }

  function convergeRunPlanSteps(
    runId: string | undefined,
    status: Extract<PlanCardView["status"], "done" | "failed" | "cancelled">,
    event: RuntimeEvent,
  ) {
    if (!runId) return;
    for (const [key, previous] of cards) {
      if (previous.runId !== runId) continue;
      const steps = previous.steps.map((step) => {
        if (!["pending", "running"].includes(step.status)) return step;
        const nextStatus =
          status === "done"
            ? "done"
            : status === "failed" && step.status === "running"
              ? "failed"
              : status === "cancelled" && step.status === "running"
                ? "cancelled"
                : "skipped";
        return {
          ...step,
          status: nextStatus as PlanCardView["steps"][number]["status"],
          evidence: step.evidence?.length
            ? step.evidence
            : [
                status === "done"
                  ? "task_run_completed"
                  : status === "failed"
                    ? "task_run_failed"
                    : "task_run_cancelled",
              ],
        };
      });
      cards.set(key, {
        ...previous,
        steps,
        status,
        approvalRequired: false,
        updatedAt: event.timestamp ?? previous.updatedAt,
      });
    }
  }

  for (const event of events) {
    const plan = planFromRuntimeEvent(event);
    if (plan) {
      upsertPlan(plan, event);
      continue;
    }
    const payload = event.payload as Record<string, unknown>;
    if (
      event.type === "plan_step_started" ||
      event.type === "plan_step_completed" ||
      event.type === "plan_step_failed"
    ) {
      applyPlanStepEvent(event);
    } else if (event.type === "run_activity") {
      applyRunActivityEvidenceEvent(event);
    } else if (event.type === "engine_call_finished") {
      applyEvidencePacketEvent(event);
    } else if (event.type === "plan_approval_requested") {
      updatePlanIdentity(event, {
        runId: stringValue(payload.run_id),
        planId: stringValue(payload.plan_id),
        revision: numberValue(payload.plan_revision),
        status: "awaiting_approval",
        approvalRequired: true,
      });
    } else if (event.type === "plan_clarification_requested") {
      updatePlanIdentity(event, {
        runId: stringValue(payload.run_id),
        planId: stringValue(payload.plan_id),
        revision: numberValue(payload.plan_revision),
        status: "blocked",
        approvalRequired: false,
        clarification: objectValue(payload.clarification) as PlanCardView["clarification"],
        clearSubmittedClarification: true,
      });
    } else if (event.type === "plan_clarification_received") {
      updatePlanIdentity(event, {
        runId: stringValue(payload.run_id),
        planId: stringValue(payload.plan_id),
        revision: numberValue(payload.plan_revision),
        status: "running",
        approvalRequired: false,
        clearClarification: true,
        submittedClarification: {
          clarificationId: stringValue(payload.clarification_id),
          response: stringValue(payload.response),
          responses: planClarificationResponseItemsValue(payload.responses),
        },
      });
    } else if (event.type === "plan_approved" || event.type === "plan_rejected") {
      const approval = objectValue(payload.approval);
      updatePlanIdentity(event, {
        runId: stringValue(approval?.run_id),
        planId: stringValue(approval?.plan_id),
        revision: numberValue(approval?.plan_revision),
        status: event.type === "plan_approved" ? "approved" : "rejected",
        approvalRequired: false,
      });
    } else if (
      event.type === "task_run_completed" ||
      event.type === "task_run_failed" ||
      event.type === "task_run_cancelled"
    ) {
      const status =
        event.type === "task_run_completed"
          ? "done"
          : event.type === "task_run_cancelled"
            ? "cancelled"
            : "failed";
      updatePlanIdentity(event, {
        runId: stringValue(payload.run_id),
        status,
        approvalRequired: false,
        clearClarification: true,
      });
      convergeRunPlanSteps(stringValue(payload.run_id), status, event);
    } else if (event.type === "cancelled") {
      const runId = runtimeEventRunId(event);
      updatePlanIdentity(event, {
        runId,
        status: "cancelled",
        approvalRequired: false,
        clearClarification: true,
      });
      convergeRunPlanSteps(runId, "cancelled", event);
    }
  }

  for (const plan of snapshotPlans) {
    upsertPlan(plan);
  }

  if (snapshotPlan) {
    upsertPlan(snapshotPlan);
  }

  const ordered = [...cards.values()].sort(comparePlanCards);
  const latestActionableKey = [...ordered]
    .reverse()
    .find((card) => planCardCanTakeAction(card))
    ?.key;
  return ordered.map(({ order: _order, ...card }) => {
    const missingIdentity =
      !card.sessionId || !card.runId || !card.planId || card.revision == null;
    const superseded =
      Boolean(latestActionableKey) &&
      card.key !== latestActionableKey &&
      planCardCanTakeAction(card);
    const staleReason = missingIdentity
      ? t("planIdentityIncomplete")
      : superseded
        ? t("planSuperseded")
        : card.staleReason;
    const actionRef = missingIdentity ? undefined : card.actionRef;
    return {
      ...card,
      staleReason,
      actionRef,
      actionable:
        !missingIdentity &&
        !superseded &&
        Boolean(latestActionableKey) &&
        card.key === latestActionableKey,
    };
  });
}

export function selectRunPlanViewState(
  planCards: PlanCardView[],
  runStatus: AgentRunView["status"],
  runInProgress: boolean,
  currentRunId?: string,
): RunPlanViewState {
  const actionablePlanCard = selectActionablePlanCard(planCards);
  const progressPlanCard = selectProgressPlanCard(
    planCards,
    currentRunId,
    runInProgress,
  );
  const terminalReason = agentRunStatusIsTerminal(runStatus) ? runStatus : undefined;
  return {
    runStatus,
    planStatus: progressPlanCard?.status,
    currentStepId: progressPlanCard?.steps.find((step) => step.status === "running")?.step_id,
    terminalReason,
    progressPanelVisible:
      Boolean(progressPlanCard) &&
      planCardCanShowFloatingProgress(progressPlanCard, runStatus, runInProgress),
    progressPlanCard,
    actionablePlanCard,
  };
}

export function selectActionablePlanCard(
  planCards: PlanCardView[],
): PlanCardView | undefined {
  if (planCards.length === 0) return undefined;
  return [...planCards].reverse().find(
    (card) => card.actionable && planCardCanTakeAction(card),
  );
}

export function selectProgressPlanCard(
  planCards: PlanCardView[],
  currentRunId?: string,
  runInProgress = false,
): PlanCardView | undefined {
  const candidates = [...planCards]
    .reverse()
    .filter((card) => planStatusKeepsProgressVisible(card.status));
  if (currentRunId) {
    if (currentRunId === pendingRunId) {
      return runInProgress ? undefined : candidates[0];
    }
    const currentRunPlan = candidates.find((card) => card.runId === currentRunId);
    if (runInProgress) return currentRunPlan;
    return currentRunPlan ?? candidates[0];
  }
  if (runInProgress) return undefined;
  return candidates[0];
}

export function bindPlanCardsToUserMessages(
  messages: SessionMessage[],
  planCards: PlanCardView[],
  traces: RunTraceViewEntry[],
): Map<number, PlanCardView[]> {
  const bindings = new Map<number, PlanCardView[]>();
  const tracesByRunId = new Map(traces.map((trace) => [trace.runId, trace]));
  for (const planCard of planCards) {
    const index = findUserMessageIndexForPlanCard(
      messages,
      planCard,
      planCard.runId ? tracesByRunId.get(planCard.runId) : undefined,
    );
    if (index < 0) continue;
    const cards = bindings.get(index) ?? [];
    cards.push(planCard);
    bindings.set(index, cards);
  }
  return bindings;
}

function findUserMessageIndexForPlanCard(
  messages: SessionMessage[],
  planCard: PlanCardView,
  trace: RunTraceViewEntry | undefined,
): number {
  const normalizedInput = normalizeTraceInput(trace?.input ?? "");
  const anchorTime = parseTime(
    planCard.runStartedAt ??
      trace?.startedAt ??
      planCard.createdAt ??
      planCard.updatedAt,
  );
  let bestIndex = -1;
  let bestDistance = Number.POSITIVE_INFINITY;
  for (let index = 0; index < messages.length; index += 1) {
    const message = messages[index];
    if (message.role !== "user") continue;
    if (normalizedInput && normalizeTraceInput(message.content) !== normalizedInput) {
      continue;
    }
    const messageTime = parseTime(message.timestamp);
    if (anchorTime !== undefined) {
      if (messageTime === undefined) continue;
      if (messageTime > anchorTime + 30_000) continue;
      const distance = Math.abs(anchorTime - messageTime);
      if (distance < bestDistance) {
        bestDistance = distance;
        bestIndex = index;
      }
      continue;
    }
    bestIndex = index;
  }
  if (bestIndex >= 0) return bestIndex;
  if (normalizedInput || anchorTime !== undefined) return -1;
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    if (messages[index].role === "user") return index;
  }
  return -1;
}

function planStatusKeepsProgressVisible(status: PlanCardView["status"] | undefined) {
  return (
    status === "awaiting_approval" ||
    status === "blocked" ||
    status === "approved" ||
    status === "running"
  );
}

export function planCardCanShowFloatingProgress(
  planCard: PlanCardView | undefined,
  runStatus: AgentRunView["status"],
  runInProgress: boolean,
) {
  if (!planCard) return false;
  if (planCard.status !== "running") return true;
  return (
    runInProgress ||
    runStatus === "running" ||
    runStatus === "planning" ||
    runStatus === "blocked"
  );
}

function agentRunStatusIsTerminal(status: AgentRunView["status"]) {
  return status === "complete" || status === "failed" || status === "cancelled";
}

function planCardCanTakeAction(planCard: PlanCardView) {
  if (
    planCard.status === "awaiting_approval" ||
    planCard.status === "approved" ||
    Boolean(planCard.clarification)
  ) {
    return !planCardStatusIsTerminal(planCard.status);
  }
  return (
    planCard.status === "failed" &&
    planCard.steps.some((step) => step.status === "failed" && Boolean(step.step_id))
  );
}

function parseTime(value: string | undefined): number | undefined {
  if (!value) return undefined;
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? parsed : undefined;
}

function normalizeTraceInput(value: string): string {
  return value.trim().replace(/\s+/g, " ");
}

function stablePlanActionRef(input: {
  sessionId?: string;
  runId?: string;
  planId?: string;
  revision?: number;
  clarificationId?: string;
}): PlanActionRef | undefined {
  if (!input.sessionId || !input.runId || !input.planId || input.revision == null) {
    return undefined;
  }
  return {
    sessionId: input.sessionId,
    runId: input.runId,
    planId: input.planId,
    revision: input.revision,
    clarificationId: input.clarificationId,
  };
}

function planFromRuntimeEvent(event: RuntimeEvent): TaskPlan | undefined {
  if (event.type !== "task_plan_created" && event.type !== "task_plan_updated") {
    return undefined;
  }
  const plan = objectValue((event.payload as Record<string, unknown>).plan) as
    | TaskPlan
    | undefined;
  if (!plan) return undefined;
  return {
    ...plan,
    session_id: plan.session_id ?? event.session_id,
    updated_at: plan.updated_at ?? event.timestamp,
    steps: Array.isArray(plan.steps) ? plan.steps : [],
  };
}

function planStepOverlayKey(planId: string, revision: number, stepId: string) {
  return `${planId}:${revision}:${stepId}`;
}

function planStepEvidenceKey(planId: string, stepId: string) {
  return `${planId}:${stepId}`;
}

function mergeEvidence(
  ...sources: Array<string[] | undefined>
): string[] | undefined {
  const values = sources
    .flatMap((source) => source ?? [])
    .filter((item) => item.trim().length > 0);
  const unique = [...new Set(values)];
  return unique.length > 0 ? unique : undefined;
}

function planStepStatusValue(
  value: unknown,
): PlanCardView["steps"][number]["status"] | undefined {
  return value === "pending" ||
    value === "running" ||
    value === "done" ||
    value === "blocked" ||
    value === "skipped" ||
    value === "superseded" ||
    value === "cancelled" ||
    value === "failed"
    ? value
    : undefined;
}

function stringArrayValue(value: unknown): string[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const strings = value.filter((item): item is string => typeof item === "string");
  return strings.length > 0 ? strings : undefined;
}

function projectPlanStatusFromSteps(
  steps: PlanCardView["steps"],
  fallback: PlanCardView["status"],
  useStepProjection = false,
): PlanCardView["status"] {
  if (!useStepProjection) return fallback;
  if (steps.some((step) => step.status === "failed")) return "failed";
  if (steps.some((step) => step.status === "cancelled")) return "cancelled";
  if (steps.some((step) => step.status === "blocked")) return "blocked";
  if (steps.some((step) => step.status === "superseded")) return "superseded";
  if (steps.some((step) => step.status === "running")) return "running";
  if (
    steps.length > 0 &&
    steps.every((step) => step.status === "done" || step.status === "skipped")
  ) {
    return "done";
  }
  if (steps.some((step) => step.status === "done") && fallback !== "done") return "running";
  return fallback;
}

function planCardStatusIsTerminal(status: PlanCardView["status"] | undefined) {
  return (
    status === "done" ||
    status === "failed" ||
    status === "cancelled" ||
    status === "rejected" ||
    status === "superseded"
  );
}

function timestampIsAfter(candidate: string | undefined, reference: string | undefined) {
  const candidateTime = timestampMs(candidate);
  const referenceTime = timestampMs(reference);
  if (candidateTime === undefined || referenceTime === undefined) return true;
  return candidateTime > referenceTime;
}

function timestampMs(value: string | undefined) {
  if (!value) return undefined;
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? parsed : undefined;
}

function comparePlanCards(
  left: PlanCardView & { order: number },
  right: PlanCardView & { order: number },
) {
  if (
    left.turnOrdinal !== undefined &&
    right.turnOrdinal !== undefined &&
    left.turnOrdinal !== right.turnOrdinal
  ) {
    return left.turnOrdinal - right.turnOrdinal;
  }
  const leftTime = Date.parse(left.createdAt ?? left.runStartedAt ?? left.updatedAt ?? "");
  const rightTime = Date.parse(right.createdAt ?? right.runStartedAt ?? right.updatedAt ?? "");
  if (Number.isFinite(leftTime) && Number.isFinite(rightTime) && leftTime !== rightTime) {
    return leftTime - rightTime;
  }
  return left.order - right.order;
}

function objectValue(value: unknown): Record<string, unknown> | undefined {
  return typeof value === "object" && value !== null
    ? (value as Record<string, unknown>)
    : undefined;
}

function stringValue(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() ? value : undefined;
}

function numberValue(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

function planClarificationResponseItemsValue(
  value: unknown,
): PlanClarificationResponseItem[] {
  if (!Array.isArray(value)) return [];
  return value
    .map((item) => {
      const object = objectValue(item);
      const itemId = stringValue(object?.item_id);
      const responseText = stringValue(object?.response_text);
      return itemId && responseText
        ? {
            item_id: itemId,
            response_text: responseText,
          }
        : undefined;
    })
    .filter(Boolean) as PlanClarificationResponseItem[];
}

function clarificationMatchesSubmitted(
  clarification: PlanCardView["clarification"],
  submitted: PlanCardView["submittedClarification"],
) {
  return Boolean(
    clarification?.id &&
      submitted?.clarificationId &&
      clarification.id === submitted.clarificationId,
  );
}
