import type React from "react";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
} from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { api as defaultApi, type ApiClient } from "./ipc";
import { getInitialLocale, persistLocale, setDocumentLocale, t } from "./i18n";
import {
  createEmptyWorkspace,
  createInitialState,
  getSystemTheme,
  hasStoredThemePreference,
  persistTheme,
  workbenchReducer,
} from "./store";
import {
  latestRunActivityEvents,
  mergeAssistantTurns,
} from "./runView";
import {
  engineResultHasFileChange,
  normalizeRuntimeEvent,
} from "./runtimeEventV2";
import {
  buildRuntimeProjection,
  isTerminalRuntimeEvent as isDomainTerminalRuntimeEvent,
  selectPendingPermission,
  selectPermissionReview,
  selectRuntimeProjectionView,
} from "./features/chat-runtime";
import { formatError } from "./views";
import type {
  AgentRunStatus,
  AuthorizationLevel,
  DesktopAppState,
  BuiltInToolSettingsInput,
  BuiltInToolSettingsSnapshot,
  CapabilityInspection,
  CapabilityLibrary,
  DynamicToolSettingsSnapshot,
  DynamicToolSettingsInput,
  FileEntry,
  FileReviewState,
  InspectorTab,
  PendingAttachment,
  ProviderSettingsInput,
  ProviderSettingsTestResult,
  ProviderSettingsSnapshot,
  ModelSettingsScope,
  LocaleMode,
  PlanActionRef,
  PlanCardView,
  PlanClarificationResponseItem,
  PermissionMode,
  RunMode,
  RuntimeEvent,
  SessionMessage,
  SessionSnapshot,
  SessionSummary,
  TaskPlan,
  ThemeMode,
} from "./types";
import { isConversationMessage } from "./components/chat/ChatMessage";
import type { SettingsSaveInput } from "./components/settings/SettingsDialog";
import {
  loadProjectRegistry,
  normalizeProjectPath,
  cleanDisplayPath,
  persistProjectRegistry,
  type ProjectRegistryEntry,
} from "./projectRegistry";
import {
  defaultListenRuntimeEvent,
  type ListenRuntimeEvent,
} from "./runtimeEvents";
import { planCardCanSubmitClarification } from "./planCardState";
import { findSessionById, sessionTitle } from "./utils";

const BUILT_IN_TOOL_FALLBACKS: Omit<
  BuiltInToolSettingsSnapshot["tools"][number],
  "enabled"
>[] = [
  {
    name: "read_file",
    description: "Read a UTF-8 file, optionally by line range.",
    permission_level: "read",
  },
  {
    name: "list_directory",
    description: "List directory entries.",
    permission_level: "read",
  },
  {
    name: "find_files",
    description: "Find files using a glob-like pattern.",
    permission_level: "read",
  },
  {
    name: "search_files",
    description: "Search file contents using a regular expression.",
    permission_level: "read",
  },
  {
    name: "show_diff",
    description: "Show a unified diff for a file and replacement text or file.",
    permission_level: "read",
  },
  {
    name: "preview_mutation",
    description: "Preview a file mutation and return diff plus hashes without writing.",
    permission_level: "write",
  },
  {
    name: "apply_mutation",
    description: "Apply a file mutation with hash validation and return diff plus hashes.",
    permission_level: "write",
  },
  {
    name: "write_file",
    description: "Write a UTF-8 file and record file hashes and diff.",
    permission_level: "write",
  },
  {
    name: "edit_file",
    description: "Replace exact text in a file and record file hashes.",
    permission_level: "write",
  },
  {
    name: "apply_patch",
    description: "Apply a unified diff patch with hunk context checks and record file hashes.",
    permission_level: "write",
  },
  {
    name: "read_document",
    description:
      "Read documents through format routing, parser fallback, cache, and unified Markdown plus structured JSON output.",
    permission_level: "read",
  },
  {
    name: "run_command",
    description: "Run a non-interactive command with timeout, cwd boundary, and captured output.",
    permission_level: "execute",
  },
];

function fallbackBuiltinToolSettings(
  scope: ModelSettingsScope,
  providerSettings?: ProviderSettingsSnapshot,
): BuiltInToolSettingsSnapshot {
  return {
    scope,
    config_path: providerSettings?.config_path ?? "",
    global_config_path: providerSettings?.global_config_path ?? "",
    project_config_path: providerSettings?.project_config_path,
    tools: BUILT_IN_TOOL_FALLBACKS.map((tool) => ({ ...tool, enabled: true })),
  };
}

function fallbackDynamicToolSettings(
  scope: ModelSettingsScope,
  providerSettings?: ProviderSettingsSnapshot,
): DynamicToolSettingsSnapshot {
  return {
    scope,
    config_path: providerSettings?.config_path ?? "",
    global_config_path: providerSettings?.global_config_path ?? "",
    project_config_path: providerSettings?.project_config_path,
    settings: {
      enableDynamicToolCreation: false,
      generatedToolsRootPath: "",
      generatedToolsLoadMode: "manual",
      allowTemporaryTools: true,
      allowPersistentTools: false,
      temporaryToolTTLHours: 24,
      cleanupTemporaryToolsOnExit: true,
      requireValidationBeforeLoad: true,
    },
  };
}

function fallbackProviderSettings(
  scope: ModelSettingsScope,
  app?: DesktopAppState,
  providerSettings?: ProviderSettingsSnapshot,
): ProviderSettingsSnapshot {
  return {
    scope,
    config_path: providerSettings?.config_path ?? "",
    global_config_path: providerSettings?.global_config_path ?? "",
    project_config_path: providerSettings?.project_config_path,
    active_provider: providerSettings?.active_provider ?? app?.model,
    active_model: providerSettings?.active_model ?? app?.model,
    context: {
      max_file_size: providerSettings?.context?.max_file_size ?? 1_000_000,
    },
    providers: providerSettings?.providers ?? [],
  };
}

function primeSettingsDraft(
  scope: ModelSettingsScope,
  app: DesktopAppState | undefined,
  providerSettings?: ProviderSettingsSnapshot,
): {
  providers: ProviderSettingsSnapshot;
  builtins: BuiltInToolSettingsSnapshot;
  dynamicTools: DynamicToolSettingsSnapshot;
} {
  const providers = fallbackProviderSettings(scope, app, providerSettings);
  return {
    providers,
    builtins: fallbackBuiltinToolSettings(scope, providerSettings ?? providers),
    dynamicTools: fallbackDynamicToolSettings(scope, providerSettings ?? providers),
  };
}

function runtimeEventTargetsCurrentSession(
  event: RuntimeEvent,
  currentSessionId?: string,
): boolean {
  const sid = event.session_id?.trim();
  if (!sid) {
    return true;
  }
  if (!currentSessionId) {
    return true;
  }
  return sid === currentSessionId;
}

function emptyWorkspace() {
  return createEmptyWorkspace();
}

function groupSessionsByProject(
  sessions: SessionSummary[],
): Record<string, SessionSummary[]> {
  const grouped: Record<string, SessionSummary[]> = {};
  for (const session of sessions) {
    const projectPath = cleanDisplayPath(session.project_path || "");
    if (!projectPath) {
      continue;
    }
    grouped[projectPath] ??= [];
    grouped[projectPath].push(session);
  }
  for (const list of Object.values(grouped)) {
    list.sort((a, b) => b.updated_at.localeCompare(a.updated_at));
  }
  return grouped;
}

function mergeSessionsByProject(
  current: Record<string, SessionSummary[]>,
  sessions: SessionSummary[],
): Record<string, SessionSummary[]> {
  const grouped = groupSessionsByProject(sessions);
  const refreshedIds = new Set(sessions.map((session) => session.id));
  const next: Record<string, SessionSummary[]> = {};

  for (const [path, list] of Object.entries(current)) {
    const displayPath = cleanDisplayPath(path);
    next[displayPath] = list.filter((session) => !refreshedIds.has(session.id));
  }

  for (const [path, list] of Object.entries(grouped)) {
    const displayPath = cleanDisplayPath(path);
    next[displayPath] = list;
  }

  return next;
}

function sessionRunStatus(workspace: ReturnType<typeof emptyWorkspace>): AgentRunStatus {
  const projection = buildRuntimeProjection(workspace.timeline);
  const terminated = hasTerminalRunEvent(workspace.timeline, workspace.activeRunId);
  const pendingPermission = terminated ? undefined : selectPendingPermission(projection);
  if (pendingPermission) {
    return "blocked";
  }
  const view = selectRuntimeProjectionView(projection, {
    messages: workspace.messages,
    plan: workspace.plan,
    pendingPermission,
  }).agentRunView;
  if (terminated) {
    return view.status;
  }
  if (workspace.runActive) {
    return "running";
  }
  return view.status;
}

function selectPlanCardViews(
  events: RuntimeEvent[],
  snapshotPlan: TaskPlan | undefined,
  fallbackSessionId: string | undefined,
): PlanCardView[] {
  const cards = new Map<string, PlanCardView & { order: number }>();
  const stepOverlays = new Map<
    string,
    Pick<PlanCardView["steps"][number], "status" | "evidence">
  >();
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
    const steps = mergeStepOverlays(
      planId,
      revision,
      baseSteps,
    );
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
      return overlay
        ? {
            ...step,
            status: overlay.status,
            evidence: overlay.evidence ?? step.evidence,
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

  if (snapshotPlan) {
    upsertPlan(snapshotPlan);
  }

  const ordered = [...cards.values()].sort(comparePlanCards);
  const latestActionableKey = [...ordered]
    .reverse()
    .find(
      (card) =>
        !planCardStatusIsTerminal(card.status) &&
        (card.status === "awaiting_approval" || card.clarification),
    )
    ?.key;
  return ordered.map(({ order: _order, ...card }) => {
    const missingIdentity =
      !card.sessionId || !card.runId || !card.planId || card.revision == null;
    const superseded =
      Boolean(latestActionableKey) &&
      card.key !== latestActionableKey &&
      !planCardStatusIsTerminal(card.status) &&
      (card.status === "awaiting_approval" || Boolean(card.clarification));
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

function planActionRefsMatch(
  left: PlanActionRef | undefined,
  right: PlanActionRef | undefined,
) {
  return Boolean(
    left &&
      right &&
      left.sessionId === right.sessionId &&
      left.runId === right.runId &&
      left.planId === right.planId &&
      left.revision === right.revision &&
      (!left.clarificationId ||
        !right.clarificationId ||
        left.clarificationId === right.clarificationId),
  );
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

export function visibleConversationMessages(
  messages: SessionMessage[],
  submittedMessage: SessionMessage | undefined,
  timeline: RuntimeEvent[],
  runInProgress: boolean,
) {
  const conversation = messages.filter(isConversationMessage);
  if (
    submittedMessage &&
    !conversation.some(
      (message) =>
        message.role === "user" &&
        message.timestamp === submittedMessage.timestamp &&
        message.content.trim() === submittedMessage.content.trim(),
    )
  ) {
    conversation.push(submittedMessage);
  }
  const fallback = runInProgress ? userMessageFromRunTimeline(timeline) : undefined;
  if (
    fallback &&
    !fallbackMatchesCurrentUserEcho(fallback, submittedMessage, conversation.at(-1)) &&
    !conversation.some(
      (message) =>
        message.role === "user" &&
        message.timestamp === fallback.timestamp &&
        message.content.trim() === fallback.content.trim(),
    ) &&
    messageIsNotOlderThan(fallback, conversation.at(-1))
  ) {
    conversation.push(fallback);
  }
  if (conversation.length > 0 || !runInProgress) {
    return conversation;
  }
  return fallback ? [fallback] : conversation;
}

function fallbackMatchesCurrentUserEcho(
  fallback: SessionMessage,
  submittedMessage: SessionMessage | undefined,
  lastMessage: SessionMessage | undefined,
) {
  if (submittedMessage && messagesHaveSameRoleAndContent(fallback, submittedMessage)) {
    return true;
  }
  return (
    !!lastMessage &&
    lastMessage.role === "user" &&
    messagesHaveSameRoleAndContent(fallback, lastMessage) &&
    messagesAreSameInFlightEcho(fallback, lastMessage)
  );
}

function messagesHaveSameRoleAndContent(left: SessionMessage, right: SessionMessage) {
  return left.role === right.role && left.content.trim() === right.content.trim();
}

function messagesAreSameInFlightEcho(fallback: SessionMessage, message: SessionMessage) {
  if (message.timestamp.startsWith("local-submitted-message-")) {
    return true;
  }
  const fallbackTime = messageTimestampMs(fallback.timestamp);
  const messageTime = messageTimestampMs(message.timestamp);
  if (fallbackTime === undefined || messageTime === undefined) return false;
  return Math.abs(fallbackTime - messageTime) <= 5_000;
}

function userMessageFromRunTimeline(
  timeline: RuntimeEvent[],
): SessionMessage | undefined {
  for (const event of [...latestRunActivityEvents(timeline)].reverse()) {
    const payload = event.payload as {
      input?: unknown;
      summary?: unknown;
      source?: unknown;
    };
    let content = "";
    if (event.type === "run_started") {
      content = payloadText(payload.input);
    } else if (event.type === "agent_status" && payload.source === "frontend") {
      content = payloadText(payload.summary);
    }
    if (content && content !== t("agentWorking")) {
      return {
        role: "user",
        content,
        timestamp: event.timestamp ?? `runtime-input-${event.sequence ?? 0}`,
        tool_calls: 0,
      };
    }
  }
  return undefined;
}

function messageIsNotOlderThan(
  candidate: SessionMessage,
  reference: SessionMessage | undefined,
) {
  if (!reference) return true;
  const candidateTime = messageTimestampMs(candidate.timestamp);
  const referenceTime = messageTimestampMs(reference.timestamp);
  if (candidateTime === undefined || referenceTime === undefined) return true;
  return candidateTime >= referenceTime;
}

function messageTimestampMs(timestamp: string | undefined) {
  if (!timestamp) return undefined;
  const parsed = Date.parse(timestamp);
  return Number.isFinite(parsed) ? parsed : undefined;
}

function payloadText(value: unknown) {
  return typeof value === "string" ? value.trim() : "";
}

function eventRequestId(event: RuntimeEvent): string | undefined {
  if (event.type === "permission_request") {
    return (event.payload as { id?: string }).id;
  }
  if (event.type === "permission_resolved") {
    return (event.payload as { request_id?: string }).request_id;
  }
  return event.id;
}

function isBackendRuntimeEvent(event: RuntimeEvent) {
  if (
    event.type === "run_started" ||
    event.type === "done" ||
    event.type === "error" ||
    event.type === "interrupted" ||
    event.type === "cancelled" ||
    isTaskRunTerminalEvent(event) ||
    isBlockedFinalResponseRunActivity(event)
  ) {
    return true;
  }
  return (
    event.type === "agent_status" &&
    (event.payload as { source?: string }).source !== "frontend"
  );
}

function isBackendRuntimeEventForActiveRun(
  event: RuntimeEvent,
  app: DesktopAppState,
) {
  if (!isBackendRuntimeEvent(event)) return false;
  const activeRunId = app.active_run_id?.trim();
  if (!activeRunId) return !isTerminalRunLifecycleEvent(event);
  return runtimeEventRunId(event) === activeRunId;
}

function runtimeEventRunId(event: RuntimeEvent) {
  const payload = event.payload as { run_id?: unknown; runId?: unknown };
  const topLevel = (event as RuntimeEvent & { run_id?: unknown }).run_id;
  const value = topLevel ?? payload.run_id ?? payload.runId;
  return typeof value === "string" ? value : undefined;
}

function isTerminalRuntimeEvent(event: RuntimeEvent) {
  return isDomainTerminalRuntimeEvent(event);
}

function isTaskRunTerminalEvent(event: RuntimeEvent) {
  return (
    event.type === "task_run_completed" ||
    event.type === "task_run_failed" ||
    event.type === "task_run_cancelled"
  );
}

function isTerminalRunLifecycleEvent(event: RuntimeEvent) {
  if (isTerminalRuntimeEvent(event) || isTaskRunTerminalEvent(event)) {
    return true;
  }
  if (event.type !== "run_activity") return false;
  const payload = event.payload as {
    kind?: string;
    status?: string;
  };
  return (
    (payload.kind === "final_response" || payload.kind === "error") &&
    (payload.status === "succeeded" ||
      payload.status === "failed" ||
      payload.status === "blocked" ||
      payload.status === "cancelled")
  );
}

function terminalEventPreservesStreamingText(event: RuntimeEvent) {
  return (
    event.type === "cancelled" ||
    event.type === "task_run_cancelled" ||
    event.type === "interrupted" ||
    event.type === "error" ||
    event.type === "task_run_failed"
  );
}

function hasTerminalRunEvent(events: RuntimeEvent[], runId: string | undefined) {
  const targetRunId = runId?.trim();
  if (targetRunId) {
    let inTargetRun = false;
    for (const event of events) {
      const eventRunId = runtimeEventRunId(event);
      if (eventStartsRunBoundary(event) && eventRunId && eventRunId !== targetRunId) {
        inTargetRun = false;
      }
      if (eventRunId === targetRunId) {
        inTargetRun = true;
      }
      if (
        inTargetRun &&
        isTerminalRunLifecycleEvent(event) &&
        (!eventRunId || eventRunId === targetRunId)
      ) {
        return true;
      }
    }
    return false;
  }
  let boundaryIndex = -1;
  for (let index = 0; index < events.length; index += 1) {
    if (eventStartsRunBoundary(events[index])) {
      boundaryIndex = index;
    }
  }
  return events
    .slice(boundaryIndex + 1)
    .some((event) => isTerminalRunLifecycleEvent(event));
}

function eventStartsRunBoundary(event: RuntimeEvent) {
  return (
    event.type === "run_started" ||
    (event.type === "agent_status" &&
      (event.payload as { phase?: string }).phase === "submitted")
  );
}

function isBlockedFinalResponseRunActivity(event: RuntimeEvent) {
  if (event.type !== "run_activity") return false;
  const payload = event.payload as {
    kind?: string;
    status?: string;
  };
  return payload.kind === "final_response" && payload.status === "blocked";
}

function isLocalSubmittedOnlyStatus(event: RuntimeEvent) {
  return (
    event.type === "agent_status" &&
    (event.payload as { source?: string }).source === "frontend"
  );
}

function backendConfirmationEvent(
  sessionId: string,
  app: DesktopAppState,
): RuntimeEvent {
  const runId = app.active_run_id ?? `active-${sessionId}`;
  return {
    id: `runtime-confirmed-${sessionId}-${runId}`,
    type: "agent_status",
    session_id: sessionId,
    sequence: 0,
    timestamp: new Date().toISOString(),
    payload: {
      phase: app.active_run_phase ?? "preparing",
      summary: t("agentBackendConfirmed"),
      recoverable: false,
      source: "runtime",
      stage: "frontend_reconcile",
      run_id: runId,
      session_id: sessionId,
    },
  };
}

function appRunMatchesSession(
  app: DesktopAppState,
  sessionId: string | null | undefined,
) {
  if (!sessionId || !app.active_run) return false;
  const activeSessionId = app.active_run_session_id ?? app.current_session_id;
  return activeSessionId === sessionId;
}

/** Prevents sidebar/bootstrap from wedging indefinitely on a stuck IPC listing. */
const PROJECT_SESSION_REFRESH_TIMEOUT_MS = 12_000;
const BOOTSTRAP_TIMEOUT_MS = 12_000;
const SNAPSHOT_TIMEOUT_MS = 12_000;
const PROJECT_WORKSPACE_ID = "__project__";
const PROVIDER_SETTINGS_TIMEOUT_MS = 8_000;
const GIT_STATUS_TIMEOUT_MS = 8_000;
const ACTION_TIMEOUT_MS = 20_000;
const RUN_CONFIRMATION_RECONCILE_MS = 1_500;
const STOP_CURRENT_SESSION_KEY = "__current__";

interface SnapshotRefreshOptions {
  reportError?: boolean;
  messagePrefix?: string;
}

interface SnapshotRefreshQueue {
  inFlight?: Promise<SessionSnapshot | undefined>;
  trailing: boolean;
  nextOptions?: SnapshotRefreshOptions;
}

interface RuntimeRefreshQueue {
  inFlight?: Promise<void>;
  trailing: boolean;
}

async function withTimeout<T>(promise: Promise<T>, ms: number): Promise<T> {
  let id: number | undefined;
  try {
    return await Promise.race([
      promise,
      new Promise<never>((_, reject) => {
        id = window.setTimeout(
          () =>
            reject(
              new Error(`request timed out after ${ms}ms`),
            ),
          ms,
        );
      }),
    ]);
  } finally {
    if (id !== undefined) {
      window.clearTimeout(id);
    }
  }
}

function effectiveProviderSettings(
  projectSettings?: ProviderSettingsSnapshot,
  globalSettings?: ProviderSettingsSnapshot,
): ProviderSettingsSnapshot | undefined {
  if (!projectSettings) {
    return globalSettings;
  }
  if (!globalSettings) {
    return projectSettings;
  }
  const globalProviders = globalSettings.providers ?? [];
  const projectProviders = projectSettings.providers ?? [];
  const projectProviderNames = new Set(
    projectProviders.map((provider) => provider.name),
  );
  const providers = [
    ...projectProviders,
    ...globalProviders.filter(
      (provider) => !projectProviderNames.has(provider.name),
    ),
  ];
  const activeProvider =
    projectSettings.active_provider ?? globalSettings.active_provider;
  const activeModel = projectSettings.active_model ?? globalSettings.active_model;
  return {
    ...globalSettings,
    ...projectSettings,
    active_provider: activeProvider,
    active_model: activeModel,
    context: {
      ...globalSettings.context,
      ...projectSettings.context,
    },
    providers,
  };
}

interface WorkbenchControllerOptions {
  api?: ApiClient;
  listenRuntimeEvent?: ListenRuntimeEvent;
}

export function useWorkbenchController({
  api = defaultApi,
  listenRuntimeEvent = defaultListenRuntimeEvent,
}: WorkbenchControllerOptions = {}) {
  const [state, dispatch] = useReducer(workbenchReducer, undefined, () =>
    createInitialState(),
  );
  const [fileDraft, setFileDraft] = useState("");
  const [modelDraft, setModelDraft] = useState("");
  const [runModeDraft, setRunModeDraft] = useState<RunMode>("auto");
  const [permissionDraft, setPermissionDraft] = useState<PermissionMode>("ask");
  const [authorizationDraft, setAuthorizationDraft] =
    useState<AuthorizationLevel>("auto");
  const [locale, setLocale] = useState<LocaleMode>(() => getInitialLocale());
  const [draftTask, setDraftTask] = useState(false);
  const [projectSwitcherOpen, setProjectSwitcherOpen] = useState(false);
  const [settingsPageOpen, setSettingsPageOpen] = useState(false);
  const [modelSettingsScope, setModelSettingsScope] =
    useState<ModelSettingsScope>("global");
  const [modelSettings, setModelSettings] =
    useState<ProviderSettingsSnapshot>();
  const [builtinToolSettings, setBuiltinToolSettings] =
    useState<BuiltInToolSettingsSnapshot>();
  const [dynamicToolSettings, setDynamicToolSettings] =
    useState<DynamicToolSettingsSnapshot>();
  const [capabilityLibrary, setCapabilityLibrary] =
    useState<CapabilityLibrary>();
  const [runCapabilitySummary, setRunCapabilitySummary] =
    useState<Awaited<ReturnType<ApiClient["getRunCapabilitySummary"]>>>();
  const [runtimeSurface, setRuntimeSurface] =
    useState<Awaited<ReturnType<ApiClient["getRuntimeSurface"]>>>();
  const [workbenchModelSettings, setWorkbenchModelSettings] =
    useState<ProviderSettingsSnapshot>();
  const [modelSettingsResult, setModelSettingsResult] = useState("");
  const [modelSettingsError, setModelSettingsError] = useState("");
  const [modelSettingsTestResult, setModelSettingsTestResult] =
    useState<ProviderSettingsTestResult>();
  const [submittingMessage, setSubmittingMessage] = useState(false);
  const [projectRegistry, setProjectRegistry] = useState<
    ProjectRegistryEntry[]
  >(() => loadProjectRegistry());
  const [selectedProjectPath, setSelectedProjectPath] = useState("");
  const [hiddenProjectKeys, setHiddenProjectKeys] = useState<Set<string>>(
    () => new Set(),
  );
  const [projectSessionsByPath, setProjectSessionsByPath] = useState<
    Record<string, SessionSummary[]>
  >({});
  const [sidebarExpanded, setSidebarExpanded] = useState<
    Record<string, boolean>
  >({});
  const [sidebarWidth, setSidebarWidth] = useState(260);
  const sidebarDragRef = useRef<{
    startX: number;
    startWidth: number;
    _nextWidth?: number;
  } | null>(null);
  const activatedProjectPathRef = useRef("");
  const stateRef = useRef(state);
  const pendingLegacyEventsRef = useRef<RuntimeEvent[]>([]);
  const runConfirmationTimersRef = useRef<Record<string, number>>({});
  const stoppingSessionsRef = useRef<Set<string>>(new Set());
  const stopGenerationPromisesRef = useRef<Record<string, Promise<void>>>({});
  const snapshotRefreshesRef = useRef<Record<string, SnapshotRefreshQueue>>({});
  const runtimeRefreshesRef = useRef<Record<string, RuntimeRefreshQueue>>({});
  const composerRef = useRef<HTMLTextAreaElement>(null);
  const chatScrollRef = useRef<HTMLDivElement>(null);
  const chatStickToBottomRef = useRef(true);
  const selectedSessionId =
    state.selectedSessionId ?? state.app?.current_session_id;
  const activeWorkspaceId =
    selectedSessionId ?? (state.app?.project_path ? PROJECT_WORKSPACE_ID : undefined);
  const currentWorkspace =
    (activeWorkspaceId && state.sessionWorkspaces[activeWorkspaceId]) ||
    emptyWorkspace();
  const composerValue = currentWorkspace.composerDraft;
  const pendingAttachments = currentWorkspace.pendingAttachments;
  const streamingText = currentWorkspace.streamingText;
  const workspaceRunTerminated = hasTerminalRunEvent(
    currentWorkspace.timeline,
    currentWorkspace.activeRunId ?? state.app?.active_run_id,
  );
  const backendRunInCurrentSession = state.app
    ? appRunMatchesSession(
        state.app,
        selectedSessionId ?? state.app.current_session_id,
      ) &&
      !hasTerminalRunEvent(
        currentWorkspace.timeline,
        state.app.active_run_id ?? currentWorkspace.activeRunId,
      )
    : false;
  const workspaceRunActive = currentWorkspace.runActive && !workspaceRunTerminated;
  const pendingPermissionActive =
    !workspaceRunTerminated && Boolean(currentWorkspace.pendingPermission);
  const sessionHasActiveRun =
    backendRunInCurrentSession ||
    workspaceRunActive ||
    pendingPermissionActive;
  const interactionBusy =
    state.busy || submittingMessage || sessionHasActiveRun;
  const currentRunInProgress =
    backendRunInCurrentSession ||
    workspaceRunActive ||
    pendingPermissionActive;
  const runtimeProjection = useMemo(
    () => buildRuntimeProjection(currentWorkspace.timeline),
    [currentWorkspace.timeline],
  );
  const runtimeProjectionView = useMemo(
    () =>
      selectRuntimeProjectionView(runtimeProjection, {
        messages: currentWorkspace.messages,
        plan: currentWorkspace.plan,
        authorizationLevel: state.app?.authorization_level ?? authorizationDraft,
        pendingPermission: workspaceRunTerminated
          ? undefined
          : currentWorkspace.pendingPermission,
        liveRuns: currentWorkspace.liveRuns,
        activeRunId: currentWorkspace.activeRunId,
        runActive: currentRunInProgress,
      }),
    [
      runtimeProjection,
      currentWorkspace.messages,
      currentWorkspace.plan,
      currentWorkspace.pendingPermission,
      workspaceRunTerminated,
      currentWorkspace.liveRuns,
      currentWorkspace.activeRunId,
      currentRunInProgress,
      state.app?.authorization_level,
      authorizationDraft,
      locale,
    ],
  );
  const emptyRuntimeProjectionView = useMemo(
    () => selectRuntimeProjectionView(buildRuntimeProjection([]), { messages: [] }),
    [locale],
  );
  const visibleMessages = useMemo(() => {
    if (draftTask) return [];
    const conversation = visibleConversationMessages(
      currentWorkspace.messages,
      currentWorkspace.submittedMessage,
      currentWorkspace.timeline,
      currentRunInProgress,
    );
    if (currentRunInProgress) {
      let lastUserIdx = -1;
      for (let i = conversation.length - 1; i >= 0; i--) {
        if (conversation[i].role === "user") {
          lastUserIdx = i;
          break;
        }
      }
      if (lastUserIdx >= 0) {
        const baseMessages = conversation.slice(0, lastUserIdx + 1);
        const inRunAssistantMessages = conversation
          .slice(lastUserIdx + 1)
          .filter(
            (message) =>
              message.role === "assistant" &&
              message.content.trim().length > 0,
        );
        return mergeAssistantTurns([...baseMessages, ...inRunAssistantMessages]);
      }
      return mergeAssistantTurns(conversation);
    }
    return mergeAssistantTurns(conversation);
  }, [
    draftTask,
    currentWorkspace.messages,
    currentWorkspace.submittedMessage,
    currentWorkspace.timeline,
    currentRunInProgress,
  ]);
  const visibleRunView = draftTask
    ? emptyRuntimeProjectionView.agentRunView
    : runtimeProjectionView.agentRunView;
  const visiblePlan = draftTask ? undefined : currentWorkspace.plan;
  const visiblePlanCards = useMemo(
    () =>
      draftTask
        ? []
        : selectPlanCardViews(
            currentWorkspace.timeline,
            currentWorkspace.plan,
            selectedSessionId ?? state.app?.current_session_id,
          ),
    [
      draftTask,
      currentWorkspace.timeline,
      currentWorkspace.plan,
      selectedSessionId,
      state.app?.current_session_id,
    ],
  );
  const activeClarificationPlanCard = useMemo(
    () => visiblePlanCards.find(planCardCanSubmitClarification),
    [visiblePlanCards],
  );
  const visibleTimelineItems = draftTask
    ? []
    : runtimeProjectionView.debugTimeline;
  const visibleUserActivityView = draftTask
    ? emptyRuntimeProjectionView.userActivityView
    : runtimeProjectionView.userActivityView;
  const visibleLiveRunView = draftTask
    ? emptyRuntimeProjectionView.liveRunView
    : runtimeProjectionView.liveRunView;
  const visibleRunTraceView = draftTask
    ? emptyRuntimeProjectionView.runTraceView
    : runtimeProjectionView.runTraceView;
  const visibleRunTraceViews = draftTask
    ? emptyRuntimeProjectionView.runTraceViews
    : runtimeProjectionView.runTraceViews;
  const visiblePendingPermission = draftTask
    ? undefined
    : runtimeProjectionView.pendingPermission;
  const visibleRuntimeDiagnostics = draftTask
    ? undefined
    : runtimeProjectionView.diagnostics;
  const activeProjectPath =
    selectedSessionId
      ? findSessionById(projectSessionsByPath, selectedSessionId)?.project_path ??
        state.app?.project_path ??
        ""
      : state.app?.project_path ?? "";
  const fileReview = useMemo<FileReviewState>(
    () => ({
      path: currentWorkspace.currentFile,
      draft: fileDraft,
      hash: currentWorkspace.fileHash,
      diff: currentWorkspace.diffText,
      dirty:
        currentWorkspace.currentFile.length > 0 &&
        fileDraft !== currentWorkspace.fileContent,
      saving: state.busy,
      error: currentWorkspace.error.toLowerCase().includes("hash")
        ? currentWorkspace.error
        : "",
    }),
    [
      fileDraft,
      currentWorkspace.currentFile,
      currentWorkspace.diffText,
      currentWorkspace.fileContent,
      currentWorkspace.fileHash,
      state.busy,
      currentWorkspace.error,
    ],
  );
  const sessionRunStatuses = useMemo(() => {
    const statuses: Record<string, AgentRunStatus> = {};
    for (const [sessionId, workspace] of Object.entries(state.sessionWorkspaces)) {
      const status = sessionRunStatus(workspace);
      if (["running", "planning", "blocked"].includes(status)) {
        statuses[sessionId] = status;
      }
    }
    return statuses;
  }, [state.sessionWorkspaces, locale]);
  const globalPendingPermissions = useMemo(
    () =>
      state.globalPendingPermissions.map((item) => {
        const projection = buildRuntimeProjection([item.event]);
        const session =
          (item.sessionId &&
            (findSessionById(projectSessionsByPath, item.sessionId) ??
              state.sessions.find((candidate) => candidate.id === item.sessionId))) ||
          undefined;
        return {
          requestId: item.requestId,
          sessionId: item.sessionId,
          sessionTitle: session ? sessionTitle(session) : t("session"),
          projectPath: session?.project_path ?? "",
          review: selectPermissionReview(
            selectPendingPermission(
              projection,
              state.app?.authorization_level ?? authorizationDraft,
            ) ?? item.event,
          ),
        };
      }),
    [
      state.globalPendingPermissions,
      projectSessionsByPath,
      state.sessions,
      state.app?.authorization_level,
      authorizationDraft,
      locale,
    ],
  );

  const setCurrentComposerValue = useCallback(
    (value: string) => {
      dispatch({ type: "set_composer", sessionId: selectedSessionId, value });
    },
    [selectedSessionId],
  );

  const setCurrentPendingAttachments = useCallback(
    (attachments: PendingAttachment[]) => {
      dispatch({
        type: "set_pending_attachments",
        sessionId: selectedSessionId,
        attachments,
      });
    },
    [selectedSessionId],
  );

  useEffect(() => {
    stateRef.current = state;
  }, [state]);

  useEffect(() => {
    const currentSessionId =
      state.selectedSessionId ?? state.app?.current_session_id;
    if (!currentSessionId || pendingLegacyEventsRef.current.length === 0) {
      return;
    }
    const queued = pendingLegacyEventsRef.current;
    pendingLegacyEventsRef.current = [];
    for (const event of queued) {
      void handleRuntimeEvent({
        ...event,
        session_id: currentSessionId,
      });
    }
  }, [state.selectedSessionId, state.app?.current_session_id]);

  const hydrateWorkbenchModelProviders = useCallback(async (sessionId?: string | null) => {
    const scopedSessionId = sessionId === null ? undefined : (sessionId ?? selectedSessionId);
    let globalSettings: ProviderSettingsSnapshot | undefined;
    try {
      globalSettings = await withTimeout(
        api.getProviderSettings("global", scopedSessionId),
        PROVIDER_SETTINGS_TIMEOUT_MS,
      );
    } catch {
      // No project loaded or project-scope config unavailable — fall through.
    }
    try {
      const projectSettings = await withTimeout(
        api.getProviderSettings("project", scopedSessionId),
        PROVIDER_SETTINGS_TIMEOUT_MS,
      );
      const effective = effectiveProviderSettings(projectSettings, globalSettings);
      setWorkbenchModelSettings(effective);
      setModelDraft(effective?.active_model ?? "");
      return;
    } catch {
      setWorkbenchModelSettings(globalSettings);
      setModelDraft(globalSettings?.active_model ?? "");
    }
  }, [api, selectedSessionId]);

  const hydrateRuntimeSurface = useCallback(async (sessionId?: string | null) => {
    const scopedSessionId = sessionId === null ? undefined : (sessionId ?? selectedSessionId);
    try {
      const surface = await withTimeout(
        api.getRuntimeSurface(scopedSessionId),
        PROVIDER_SETTINGS_TIMEOUT_MS,
      );
      setRuntimeSurface(surface);
      setRunCapabilitySummary(surface.capability_summary);
      return surface;
    } catch {
      setRuntimeSurface(undefined);
      return undefined;
    }
  }, [api, selectedSessionId]);

  async function hydrateWorkbenchRunConfig(sessionId = selectedSessionId) {
    const app = await withTimeout(api.getAppState(sessionId), BOOTSTRAP_TIMEOUT_MS);
    dispatch({ type: "set_app", app });
    syncActiveRunFromApp(sessionId, app);
    setRunModeDraft(app.run_mode ?? "auto");
    setPermissionDraft(app.permission_mode);
    setAuthorizationDraft(app.authorization_level);
    setModelDraft(app.model);
    await Promise.all([
      hydrateWorkbenchModelProviders(sessionId),
      hydrateRuntimeSurface(sessionId),
    ]);
    return app;
  }

  function syncActiveRunFromApp(
    sessionId: string | null | undefined,
    app: DesktopAppState,
    snapshot?: SessionSnapshot,
  ) {
    if (!sessionId) {
      return;
    }
    if (!appRunMatchesSession(app, sessionId)) {
      dispatch({ type: "set_run_active", sessionId, active: false });
      return;
    }
    dispatch({ type: "set_run_active", sessionId, active: true });
    const workspace = stateRef.current.sessionWorkspaces[sessionId];
    const hasBackendEvent =
      snapshot?.events.some((event) =>
        isBackendRuntimeEventForActiveRun(event, app),
      ) ||
      workspace?.timeline.some((event) =>
        isBackendRuntimeEventForActiveRun(event, app),
      );
    if (!hasBackendEvent) {
      dispatch({
        type: "runtime_event",
        event: backendConfirmationEvent(sessionId, app),
      });
    }
  }

  useEffect(() => {
    setDocumentLocale(locale);
  }, [locale]);
  useEffect(() => {
    document.documentElement.dataset.theme = state.theme;
    void syncNativeWindowTheme(state.theme);
  }, [state.theme]);
  useEffect(() => {
    if (
      hasStoredThemePreference() ||
      typeof window === "undefined" ||
      typeof window.matchMedia !== "function"
    ) {
      return;
    }
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const updateFromSystemTheme = () => {
      if (hasStoredThemePreference()) return;
      dispatch({ type: "set_theme", theme: getSystemTheme() });
    };
    updateFromSystemTheme();
    media.addEventListener("change", updateFromSystemTheme);
    return () => media.removeEventListener("change", updateFromSystemTheme);
  }, []);
  useEffect(() => {
    persistProjectRegistry(projectRegistry);
  }, [projectRegistry]);

  useEffect(() => {
    let unlisten: UnlistenFn | undefined;
    let disposed = false;

    void (async () => {
      dispatch({ type: "set_busy", busy: true });
      dispatch({ type: "clear_error" });

      void listenRuntimeEvent((event) => {
        handleRuntimeEvent(event.payload);
      })
        .then((nextUnlisten) => {
          if (disposed) {
            nextUnlisten();
          } else {
            unlisten = nextUnlisten;
          }
        })
        .catch(async (error) => {
          if (disposed) return;
          dispatch({ type: "set_error", error });
          await explainError(error);
        });

      try {
        const app = await withTimeout(api.getAppState(), BOOTSTRAP_TIMEOUT_MS);
        if (disposed) return;
        activatedProjectPathRef.current = app.project_path;
        dispatch({ type: "set_app", app });
        selectProject(app.project_path);
        setModelDraft(app.model);
        setRunModeDraft(app.run_mode ?? "auto");
        setPermissionDraft(app.permission_mode);
        setAuthorizationDraft(app.authorization_level);
        dispatch({ type: "set_busy", busy: false });

        const sessionsPromise = withTimeout(
          api.listSessions(),
          BOOTSTRAP_TIMEOUT_MS,
        )
          .then((sessions) => {
            if (disposed) return sessions;
            dispatch({ type: "set_sessions", sessions });
            selectProject(app.project_path, sessions);
            void refreshKnownProjectSessions(
              app.project_path,
              sessions,
              projectRegistry,
            ).catch(() => {});
            return sessions;
          })
          .catch(async (error) => {
            if (!disposed) {
              dispatch({ type: "set_error", error });
              await explainError(error);
            }
            return [] as SessionSummary[];
          });

        const filesPromise = withTimeout(
          api.listFiles(".", app.current_session_id),
          BOOTSTRAP_TIMEOUT_MS,
        )
          .then((files) => {
            if (!disposed) {
              dispatch({
                type: "set_files",
                sessionId: app.current_session_id,
                files,
                currentDirectory: ".",
              });
            }
            return files;
          })
          .catch(async (error) => {
            if (!disposed) {
              dispatch({ type: "set_error", error });
              await explainError(error);
            }
            return [] as FileEntry[];
          });

        const snapshotPromise = refreshSnapshot(
          app.current_session_id,
          {
          reportError: true,
          messagePrefix: t("snapshotRefreshTimeout"),
          },
        );

        await Promise.allSettled([sessionsPromise, filesPromise, snapshotPromise]);
        if (app.current_session_id && !app.active_run) {
          dispatch({ type: "clear_permission", sessionId: app.current_session_id });
        }
        if (app.current_session_id) {
          await hydrateWorkbenchRunConfig(app.current_session_id);
        } else {
          await Promise.all([
            hydrateWorkbenchModelProviders(null),
            hydrateRuntimeSurface(null),
          ]);
        }
        await refreshGitStatus();
      } catch (error) {
        dispatch({ type: "set_error", error });
        await explainError(error);
        const message = error instanceof Error ? error.message : String(error);
        if (message.toLowerCase().includes("hash")) {
          dispatch({
            type: "set_error",
            error: new Error(`${t("externalChange")} ${message}`),
          });
        }
      } finally {
        dispatch({ type: "set_busy", busy: false });
      }
    })();

    return () => {
      disposed = true;
      unlisten?.();
      Object.values(runConfirmationTimersRef.current).forEach((id) =>
        window.clearTimeout(id),
      );
      runConfirmationTimersRef.current = {};
    };
  }, []);

  useEffect(() => {
    setFileDraft(currentWorkspace.fileContent);
  }, [currentWorkspace.currentFile, currentWorkspace.fileContent]);

  const handleChatScroll = useCallback(
    (event: React.UIEvent<HTMLDivElement>) => {
      chatStickToBottomRef.current = isNearScrollBottom(event.currentTarget);
    },
    [],
  );

  useLayoutEffect(() => {
    const el = chatScrollRef.current;
    if (!el) return;
    if (!chatStickToBottomRef.current) return;
    el.scrollTop = el.scrollHeight;
  }, [
    visibleMessages,
    streamingText,
    visibleRunTraceView.active,
    visibleRunTraceView.summary.title,
    visibleRunTraceView.summary.detail,
  ]);

  async function handleRuntimeEvent(event: RuntimeEvent) {
    event = normalizeRuntimeEvent(event);
    const currentSessionId =
      stateRef.current.selectedSessionId ?? stateRef.current.app?.current_session_id;
    const eventSessionId = event.session_id?.trim();
    if (!eventSessionId && !currentSessionId) {
      const requestId = eventRequestId(event);
      if (requestId) {
        pendingLegacyEventsRef.current = pendingLegacyEventsRef.current.filter(
          (queued) => eventRequestId(queued) !== requestId,
        );
      }
      pendingLegacyEventsRef.current.push(event);
      return;
    }
    const targetSessionId = eventSessionId || currentSessionId;
    const blockedPlanApproval = isBlockedFinalResponseRunActivity(event);
    const terminalRunEvent = isTerminalRunLifecycleEvent(event);
    if (
      targetSessionId &&
      (event.type === "agent_status" ||
        event.type === "run_started" ||
        terminalRunEvent ||
        blockedPlanApproval)
    ) {
      clearRunConfirmationTimer(targetSessionId);
    }
    invalidateSnapshot(targetSessionId);
    // text_delta events are handled entirely by local streamingText state.
    // Dispatching them to the reducer creates a new state.timeline array on
    // every token (~20/s), causing the entire component tree to re-render.
    if (event.type === "text_delta") {
      const payload = event.payload as { text?: string };
      if (payload.text) {
        dispatch({
          type: "append_streaming_text",
          sessionId: targetSessionId,
          runId: runtimeEventRunId(event),
          text: payload.text,
        });
      }
      return;
    }
    dispatch({
      type: "runtime_event",
      event: eventSessionId ? event : { ...event, session_id: targetSessionId },
    });
    if (blockedPlanApproval || terminalRunEvent) {
      const app = stateRef.current.app;
      if (app && appRunMatchesSession(app, targetSessionId)) {
        dispatch({
          type: "set_app",
          app: {
            ...app,
            active_run: false,
            active_run_session_id: undefined,
            active_run_id: undefined,
            active_run_phase: undefined,
          },
        });
      }
    }
    if (event.type === "run_started") {
      stoppingSessionsRef.current.delete(targetSessionId ?? STOP_CURRENT_SESSION_KEY);
      setSubmittingMessage(false);
      dispatch({ type: "set_run_active", sessionId: targetSessionId, active: true });
      await refreshRuntimeState(targetSessionId);
    }
    if (event.type === "permission_request") {
      setSubmittingMessage(false);
    }
    if (event.type === "engine_call_finished" && engineResultHasFileChange(event)) {
      const workspace =
        (targetSessionId &&
          stateRef.current.sessionWorkspaces[targetSessionId]) ||
        emptyWorkspace();
      await refreshFiles(workspace.currentDirectory, targetSessionId);
    }
    if (terminalRunEvent || blockedPlanApproval) {
      dispatch({
        type: "clear_transient_run_state",
        sessionId: targetSessionId,
        preserveStreamingText: terminalEventPreservesStreamingText(event),
      });
      if (["error", "interrupted"].includes(event.type)) {
        await explainErrorFromEvent(event);
      }
      await refreshRuntimeState(targetSessionId);
    }
  }

  async function runAction(action: () => Promise<unknown>) {
    dispatch({ type: "set_busy", busy: true });
    dispatch({ type: "clear_error" });
    try {
      await withTimeout(action(), ACTION_TIMEOUT_MS);
    } catch (error) {
      dispatch({ type: "set_error", error });
      await explainError(error);
      const message = error instanceof Error ? error.message : String(error);
      if (message.toLowerCase().includes("hash")) {
        dispatch({
          type: "set_error",
          error: new Error(`${t("externalChange")} ${message}`),
        });
      }
    } finally {
      dispatch({ type: "set_busy", busy: false });
    }
  }

  async function explainError(error: unknown) {
    try {
      const text = error instanceof Error ? error.message : String(error);
      dispatch({
        type: "set_error_diagnostic",
        errorDiagnostic: await api.explainError(text),
      });
    } catch {
      dispatch({ type: "set_error_diagnostic", errorDiagnostic: undefined });
    }
  }

  async function explainErrorFromEvent(event: RuntimeEvent) {
    const payload = event.payload as { message?: string; error?: string };
    await explainError(payload.error ?? payload.message ?? event.type);
  }

  function isActiveRunError(error: unknown) {
    const message = error instanceof Error ? error.message : String(error);
    const lower = message.toLowerCase();
    return (
      lower.includes("active run") ||
      lower.includes("already has an active") ||
      lower.includes("already in progress")
    );
  }

  function isStalePlanError(error: unknown) {
    const message = error instanceof Error ? error.message : String(error);
    const lower = message.toLowerCase();
    return (
      lower.includes("stale task plan") ||
      lower.includes("plan_id is required") ||
      lower.includes("revision is required") ||
      lower.includes("missing a stable plan")
    );
  }

  const snapshotRequestSeq = useRef<Record<string, number>>({});

  function invalidateSnapshot(sessionId: string | undefined) {
    if (!sessionId) return;
    snapshotRequestSeq.current[sessionId] =
      (snapshotRequestSeq.current[sessionId] ?? 0) + 1;
    const queue = snapshotRefreshesRef.current[sessionId];
    if (queue?.inFlight) {
      queue.trailing = true;
    }
  }

  async function refreshSnapshot(
    sessionId = selectedSessionId,
    options?: SnapshotRefreshOptions,
  ): Promise<SessionSnapshot | undefined> {
    if (!sessionId) {
      return undefined;
    }
    const existing = snapshotRefreshesRef.current[sessionId];
    if (existing?.inFlight) {
      existing.trailing = true;
      existing.nextOptions = mergeSnapshotRefreshOptions(
        existing.nextOptions,
        options,
      );
      return existing.inFlight;
    }
    const queue: SnapshotRefreshQueue = {
      trailing: false,
      nextOptions: options,
    };
    snapshotRefreshesRef.current[sessionId] = queue;
    const promise = runSnapshotRefreshQueue(sessionId, queue)
      .finally(() => {
        if (snapshotRefreshesRef.current[sessionId] === queue) {
          delete snapshotRefreshesRef.current[sessionId];
        }
      });
    queue.inFlight = promise;
    return promise;
  }

  async function runSnapshotRefreshQueue(
    sessionId: string,
    queue: SnapshotRefreshQueue,
  ): Promise<SessionSnapshot | undefined> {
    let snapshot: SessionSnapshot | undefined;
    do {
      const options = queue.nextOptions;
      queue.nextOptions = undefined;
      queue.trailing = false;
      snapshot = await refreshSnapshotOnce(sessionId, options);
    } while (queue.trailing);
    return snapshot;
  }

  async function refreshSnapshotOnce(
    sessionId: string,
    options?: SnapshotRefreshOptions,
  ): Promise<SessionSnapshot | undefined> {
    const requestId = (snapshotRequestSeq.current[sessionId] ?? 0) + 1;
    snapshotRequestSeq.current[sessionId] = requestId;
    try {
      const snapshot = await withTimeout(
        api.getSessionSnapshot(sessionId),
        SNAPSHOT_TIMEOUT_MS,
      );
      if (snapshotRequestSeq.current[sessionId] !== requestId) {
        return snapshot;
      }
      const normalizedSnapshot = {
        ...snapshot,
        session_id: sessionId,
      };
      dispatch({
        type: "set_snapshot",
        snapshot: normalizedSnapshot,
      });
      return normalizedSnapshot;
    } catch (error) {
      if (options?.reportError) {
        const message = error instanceof Error ? error.message : String(error);
        const display = options.messagePrefix
          ? new Error(`${options.messagePrefix}: ${message}`)
          : error;
        dispatch({ type: "set_error", error: display });
        await explainError(display);
      }
      return undefined;
    }
  }

  function mergeSnapshotRefreshOptions(
    current?: SnapshotRefreshOptions,
    next?: SnapshotRefreshOptions,
  ): SnapshotRefreshOptions | undefined {
    if (!next) return current;
    return {
      reportError: Boolean(current?.reportError || next.reportError),
      messagePrefix: next.messagePrefix ?? current?.messagePrefix,
    };
  }

  async function refreshRuntimeState(sessionId = selectedSessionId) {
    const key = sessionId ?? STOP_CURRENT_SESSION_KEY;
    const existing = runtimeRefreshesRef.current[key];
    if (existing?.inFlight) {
      existing.trailing = true;
      return existing.inFlight;
    }
    const queue: RuntimeRefreshQueue = { trailing: false };
    runtimeRefreshesRef.current[key] = queue;
    const promise = runRuntimeRefreshQueue(sessionId, queue)
      .finally(() => {
        if (runtimeRefreshesRef.current[key] === queue) {
          delete runtimeRefreshesRef.current[key];
        }
      });
    queue.inFlight = promise;
    return promise;
  }

  async function runRuntimeRefreshQueue(
    sessionId: string | undefined,
    queue: RuntimeRefreshQueue,
  ) {
    do {
      queue.trailing = false;
      await refreshRuntimeStateOnce(sessionId);
    } while (queue.trailing);
  }

  async function refreshRuntimeStateOnce(sessionId = selectedSessionId) {
    const app = await api.getAppState(sessionId);
    dispatch({ type: "set_app", app });
    if (!sessionId || sessionId === selectedSessionId) {
      setRunModeDraft(app.run_mode ?? "auto");
      setPermissionDraft(app.permission_mode);
      setAuthorizationDraft(app.authorization_level);
      setModelDraft(app.model);
    }
    const snapshot = await refreshSnapshot(sessionId);
    syncActiveRunFromApp(sessionId, app, snapshot);
    if (sessionId && app.current_session_id === sessionId && !app.active_run) {
      dispatch({ type: "set_run_active", sessionId, active: false });
      dispatch({ type: "clear_permission", sessionId });
    }
  }

  async function waitForStopBarrier(sessionId?: string) {
    const keys = new Set<string>([STOP_CURRENT_SESSION_KEY]);
    if (sessionId) {
      keys.add(sessionId);
    }
    const pending = [...keys]
      .map((key) => stopGenerationPromisesRef.current[key])
      .filter((promise): promise is Promise<void> => Boolean(promise));
    if (pending.length === 0) return;
    await Promise.all(pending);
  }

  async function refreshFiles(
    path = currentWorkspace.currentDirectory,
    sessionId = selectedSessionId,
  ) {
    dispatch({
      type: "set_files",
      sessionId,
      files: await api.listFiles(path, sessionId),
      currentDirectory: path,
    });
  }

  /** Register a project in the sidebar + select it.
   *  Only call this when the USER explicitly opens or interacts with a project
   *  (folder picker, resume session, send message, agent action). */
  function rememberProject(
    path: string,
    sessions?: SessionSummary[],
    select = false,
  ) {
    if (!path) return;
    const displayPath = cleanDisplayPath(path);
    const norm = normalizeProjectPath(path);
    const entry = { path: displayPath, updatedAt: new Date().toISOString() };
    setHiddenProjectKeys((current) => {
      if (!current.has(norm)) return current;
      const next = new Set(current);
      next.delete(norm);
      return next;
    });
    setProjectRegistry((current) => {
      const exists = current.some(
        (item) => normalizeProjectPath(item.path) === norm,
      );
      if (exists) {
        return current.map((item) =>
          normalizeProjectPath(item.path) === norm ? entry : item,
        );
      }
      return [entry, ...current].slice(0, 12);
    });
    if (sessions) {
      setProjectSessionsByPath((current) => {
        const next = mergeSessionsByProject(current, sessions);
        next[displayPath] ??= current[displayPath] ?? [];
        return next;
      });
    }
    if (select) {
      setSelectedProjectPath(displayPath);
    }
  }

  /** Select the active project and load its sessions WITHOUT registering it
   *  in the sidebar project list.  Used at bootstrap and when the backend
   *  project changes implicitly — the sidebar should only show projects the
   *  user deliberately opened. */
  function selectProject(path: string, sessions?: SessionSummary[]) {
    if (!path) return;
    const displayPath = cleanDisplayPath(path);
    setSelectedProjectPath(displayPath);
    if (sessions) {
      setProjectSessionsByPath((current) => {
        const next = mergeSessionsByProject(current, sessions);
        next[displayPath] ??= current[displayPath] ?? [];
        return next;
      });
    }
  }

  async function refreshKnownProjectSessions(
    activePath: string,
    activeSessions: SessionSummary[],
    knownProjects = projectRegistry,
  ) {
    // Deduplicate by normalized key — the same directory may appear with
    // different representations (UNC prefix, case, trailing slash).
    const activeGrouped = groupSessionsByProject(activeSessions);
    const seen = new Set<string>();
    const uniquePaths: string[] = [];
    const allRaw = [...knownProjects.map((p) => p.path), activePath].filter(
      Boolean,
    );
    for (const raw of allRaw) {
      const key = normalizeProjectPath(raw);
      if (!seen.has(key)) {
        seen.add(key);
        uniquePaths.push(cleanDisplayPath(raw));
      }
    }

    const entries = await Promise.all(
      uniquePaths.map(async (path) => {
        if (normalizeProjectPath(path) === normalizeProjectPath(activePath)) {
          return [path, activeGrouped[path] ?? []] as const;
        }
        try {
          const list = await withTimeout(
            api.listProjectSessions(path),
            PROJECT_SESSION_REFRESH_TIMEOUT_MS,
          );
          return [path, list] as const;
        } catch {
          return [path, [] as SessionSummary[]] as const;
        }
      }),
    );
    // Replace entirely — stale keys from previous sessions are pruned.
    const next: Record<string, SessionSummary[]> = {};
    for (const entry of entries) {
      if (entry) {
        next[entry[0]] = entry[1];
      }
    }
    setProjectSessionsByPath(next);
  }

  async function activateProjectIfNeeded(projectPath?: string) {
    const targetPath =
      projectPath || selectedProjectPath || stateRef.current.app?.project_path;
    if (
      !targetPath ||
      normalizeProjectPath(targetPath) ===
        normalizeProjectPath(activatedProjectPathRef.current)
    )
      return false;
    const app = await api.openProject(targetPath);
    activatedProjectPathRef.current = app.project_path || targetPath;
    return true;
  }

  function shouldActivateSelectedProjectForDraft() {
    return draftTask || !stateRef.current.app?.current_session_id;
  }

  async function resumeSession(id: string) {
    if (state.busy) return;
    setSettingsPageOpen(false);
    const session =
      findSessionById(projectSessionsByPath, id) ??
      state.sessions.find((item) => item.id === id);
    await runAction(async () => {
      await activateProjectIfNeeded(session?.project_path);
      await api.resumeSession(id);
      const app = await api.getAppState(id);
      dispatch({ type: "set_app", app });
      const selectedSession =
        findSessionById(projectSessionsByPath, id) ??
        session;
      dispatch({
        type: "set_selected_session",
        sessionId: id,
        projectPath:
          selectedSession?.project_path ??
          session?.project_path ??
          app.project_path,
      });
      rememberProject(
        selectedSession?.project_path ??
          session?.project_path ??
          app.project_path,
        undefined,
        true,
      );
      setModelDraft(app.model);
      setRunModeDraft(app.run_mode ?? "auto");
      setPermissionDraft(app.permission_mode);
      setAuthorizationDraft(app.authorization_level);
      setDraftTask(false);
      const snapshot = await refreshSnapshot(id, {
        reportError: true,
        messagePrefix: t("snapshotRefreshTimeout"),
      });
      syncActiveRunFromApp(id, app, snapshot);
      void refreshFiles(".", id).catch(() => {});
      void refreshGitStatus(id).catch(() => {});
      void hydrateWorkbenchModelProviders(id).catch(() => {});
      void hydrateRuntimeSurface(id).catch(() => {});
      void withTimeout(api.listSessions(), BOOTSTRAP_TIMEOUT_MS)
        .then((sessions) => {
          dispatch({ type: "set_sessions", sessions });
          setProjectSessionsByPath((current) =>
            mergeSessionsByProject(current, sessions),
          );
          void refreshKnownProjectSessions(app.project_path, sessions, projectRegistry).catch(() => {});
        })
        .catch(() => {});
    });
  }

  async function deleteSession(id: string) {
    if (state.busy) return;
    await runAction(async () => {
      await api.deleteSession(id);
      const sessions = await api.listSessions();
      dispatch({ type: "set_sessions", sessions });
      setProjectSessionsByPath((current) => {
        const grouped = groupSessionsByProject(sessions);
        const next: Record<string, SessionSummary[]> = {};
        for (const path of Object.keys(current)) {
          next[path] = grouped[path] ?? [];
        }
        for (const [path, list] of Object.entries(grouped)) {
          next[path] = list;
        }
        return next;
      });
      if (stateRef.current.app?.current_session_id === id) {
        const app = await api.getAppState();
        dispatch({ type: "set_app", app });
      }
    });
  }

  function removeProject(path: string) {
    const norm = normalizeProjectPath(path);
    setHiddenProjectKeys((current) => {
      if (current.has(norm)) return current;
      const next = new Set(current);
      next.add(norm);
      return next;
    });
    setProjectRegistry((current) =>
      current.filter((item) => normalizeProjectPath(item.path) !== norm),
    );
    setProjectSessionsByPath((current) => {
      const next: Record<string, SessionSummary[]> = {};
      for (const [key, sessions] of Object.entries(current)) {
        if (normalizeProjectPath(key) !== norm) {
          next[key] = sessions;
        }
      }
      return next;
    });
    if (normalizeProjectPath(selectedProjectPath) === norm) {
      setSelectedProjectPath("");
    }
  }

  async function openFile(file: FileEntry) {
    setSettingsPageOpen(false);
    await runAction(async () => {
      if (file.directory) {
        await refreshFiles(file.path, selectedSessionId);
        return;
      }
      const content = await api.readFile(file.path, selectedSessionId);
      dispatch({
        type: "set_file",
        sessionId: selectedSessionId,
        path: content.path,
        content: content.content,
        hash: content.hash,
      });
      dispatch({
        type: "set_inspector_tab",
        sessionId: selectedSessionId,
        tab: "changes",
      });
    });
  }

  async function previewDiff() {
    if (!currentWorkspace.currentFile) return;
    await runAction(async () => {
      const result = await api.previewMutation({
        path: currentWorkspace.currentFile,
        mutation: { kind: "write", content: fileDraft },
        expected_hash: currentWorkspace.fileHash || undefined,
        context_lines: 3,
      }, selectedSessionId);
      dispatch({
        type: "set_diff",
        sessionId: selectedSessionId,
        diffText: result.diff,
      });
      dispatch({
        type: "set_inspector_tab",
        sessionId: selectedSessionId,
        tab: "changes",
      });
    });
  }

  async function saveFile() {
    if (!currentWorkspace.currentFile) return;
    await runAction(async () => {
      const result = await api.applyMutation({
        path: currentWorkspace.currentFile,
        mutation: { kind: "write", content: fileDraft },
        expected_hash: currentWorkspace.fileHash || undefined,
        context_lines: 3,
      }, selectedSessionId);
      dispatch({
        type: "set_diff",
        sessionId: selectedSessionId,
        diffText: result.preview.diff,
      });
      const content = await api.readFile(
        currentWorkspace.currentFile,
        selectedSessionId,
      );
      dispatch({
        type: "set_file",
        sessionId: selectedSessionId,
        path: content.path,
        content: content.content,
        hash: content.hash,
      });
      await refreshSnapshot(selectedSessionId);
    });
  }

  async function saveSettings() {
    await savePermissionMode(permissionDraft);
  }

  async function saveRunMode(mode: RunMode) {
    setRunModeDraft(mode);
    await runAction(async () => {
      const app = await api.updateSettings(
        undefined,
        undefined,
        selectedSessionId,
        mode,
      );
      dispatch({ type: "set_app", app });
      setRunModeDraft(app.run_mode ?? "auto");
      setPermissionDraft(app.permission_mode);
      setAuthorizationDraft(app.authorization_level);
    });
  }

  async function savePermissionMode(mode: PermissionMode) {
    setPermissionDraft(mode);
    await runAction(async () => {
      const app = await api.updateSettings(mode, undefined, selectedSessionId);
      dispatch({ type: "set_app", app });
      setRunModeDraft(app.run_mode ?? "auto");
      setPermissionDraft(app.permission_mode);
      setAuthorizationDraft(app.authorization_level);
    });
  }

  async function saveAuthorizationLevel(level: AuthorizationLevel) {
    const sessionId = selectedSessionId;
    const currentState = stateRef.current;
    const workspace = sessionId
      ? currentState.sessionWorkspaces[sessionId] ?? emptyWorkspace()
      : emptyWorkspace();
    const sessionPendingRequestIds = sessionId
      ? currentState.globalPendingPermissions
          .filter((item) => item.sessionId === sessionId)
          .map((item) => item.requestId)
      : [];
    const timelinePendingRequestIds = workspace.timeline
      .filter((event) => event.type === "permission_request")
      .map((event) => eventRequestId(event))
      .filter((id): id is string => Boolean(id));
    const pendingRequestIds = Array.from(
      new Set([
        ...sessionPendingRequestIds,
        ...timelinePendingRequestIds,
        ((workspace.pendingPermission?.payload as { id?: string } | undefined)?.id ?? ""),
      ].filter(Boolean)),
    );
    setAuthorizationDraft(level);
    if (state.app) {
      dispatch({
        type: "apply_authorization_level",
        app: state.app,
        authorizationLevel: level,
      });
    }
    await runAction(async () => {
      const app = await api.updateSettings(undefined, level, sessionId);
      dispatch({ type: "set_app", app });
      setRunModeDraft(app.run_mode ?? "auto");
      setPermissionDraft(app.permission_mode);
      setAuthorizationDraft(app.authorization_level);
      if (level === "full" && pendingRequestIds.length > 0) {
        await Promise.all(
          pendingRequestIds.map((requestId) =>
            api.respondPermission(requestId, true, false).catch(() => undefined)
          ),
        );
        await refreshRuntimeState(sessionId);
      }
    });
  }

  async function openSettingsPage() {
    setSettingsPageOpen(true);
    const primed = primeSettingsDraft(
      modelSettingsScope,
      state.app,
      modelSettings ?? workbenchModelSettings,
    );
    setModelSettings(primed.providers);
    setBuiltinToolSettings(primed.builtins);
    setDynamicToolSettings(primed.dynamicTools);
    void loadModelSettings(modelSettingsScope);
    void loadCapabilityLibrary(selectedSessionId);
  }

  function clearRunConfirmationTimer(sessionId: string | undefined) {
    if (!sessionId) return;
    const timer = runConfirmationTimersRef.current[sessionId];
    if (timer !== undefined) {
      window.clearTimeout(timer);
      delete runConfirmationTimersRef.current[sessionId];
    }
  }

  function scheduleRunConfirmationReconcile(sessionId: string) {
    clearRunConfirmationTimer(sessionId);
    runConfirmationTimersRef.current[sessionId] = window.setTimeout(() => {
      delete runConfirmationTimersRef.current[sessionId];
      void reconcileSubmittedRun(sessionId);
    }, RUN_CONFIRMATION_RECONCILE_MS);
  }

  async function reconcileSubmittedRun(sessionId: string) {
    const workspace = stateRef.current.sessionWorkspaces[sessionId];
    if (!workspace?.timeline.some(isLocalSubmittedOnlyStatus)) {
      return;
    }
    try {
      const [app, snapshot] = await Promise.all([
        api.getAppState(sessionId),
        refreshSnapshot(sessionId),
      ]);
      dispatch({ type: "set_app", app });
      if (
        app.active_run &&
        app.active_run_session_id === sessionId &&
        !snapshot?.events.some(isBackendRuntimeEvent)
      ) {
        dispatch({
          type: "runtime_event",
          event: backendConfirmationEvent(sessionId, app),
        });
      }
    } catch (error) {
      dispatch({ type: "set_error", sessionId, error });
      await explainError(error);
    }
  }

  function closeSettingsDialog() {
    setSettingsPageOpen(false);
    setModelSettingsResult("");
    setModelSettingsError("");
    setModelSettingsTestResult(undefined);
  }

  async function loadModelSettings(scope: ModelSettingsScope) {
    const primed = primeSettingsDraft(
      scope,
      state.app,
      modelSettings ?? workbenchModelSettings,
    );
    setModelSettings(primed.providers);
    setBuiltinToolSettings(primed.builtins);
    setDynamicToolSettings(primed.dynamicTools);
    setModelSettingsScope(scope);
    setModelSettingsResult("");
    setModelSettingsError("");
    setModelSettingsTestResult(undefined);
    try {
      const providers = await api.getProviderSettings(scope, selectedSessionId);
      setModelSettings(providers);
      setBuiltinToolSettings(fallbackBuiltinToolSettings(scope, providers));
      setDynamicToolSettings(fallbackDynamicToolSettings(scope, providers));
      setModelSettingsScope(scope);
      setModelSettingsResult("");
      setModelSettingsError("");
      setModelSettingsTestResult(undefined);
      void loadBuiltinToolSettings(scope, providers);
      void loadDynamicToolSettings(scope, providers);
      void loadCapabilityLibrary(selectedSessionId);
    } catch (error) {
      dispatch({ type: "set_error", error });
      await explainError(error);
    }
  }

  async function loadBuiltinToolSettings(
    scope: ModelSettingsScope,
    providerSettings?: ProviderSettingsSnapshot,
  ) {
    const fallback = fallbackBuiltinToolSettings(scope, providerSettings);
    setBuiltinToolSettings(fallback);
    try {
      const tools = await api.getBuiltinToolSettings(
        scope,
        selectedSessionId,
      );
      setBuiltinToolSettings(tools);
    } catch {
      setBuiltinToolSettings(fallback);
    }
  }

  async function loadDynamicToolSettings(
    scope: ModelSettingsScope,
    providerSettings?: ProviderSettingsSnapshot,
  ) {
    const fallback = fallbackDynamicToolSettings(scope, providerSettings);
    setDynamicToolSettings(fallback);
    try {
      const tools = await api.getDynamicToolSettings(scope, selectedSessionId);
      setDynamicToolSettings(tools);
    } catch {
      setDynamicToolSettings(fallback);
    }
  }

  async function loadCapabilityLibrary(sessionId = selectedSessionId) {
    try {
      const [library, summary, surface] = await Promise.all([
        api.listCapabilities(sessionId),
        api.getRunCapabilitySummary(sessionId),
        api.getRuntimeSurface(sessionId).catch(() => undefined),
      ]);
      setCapabilityLibrary(library);
      setRuntimeSurface(surface);
      setRunCapabilitySummary(surface?.capability_summary ?? summary);
      return library;
    } catch (error) {
      setCapabilityLibrary({
        enabled: false,
        runtime_mode: "observe",
        capabilities: [],
        diagnostics: [
          {
            severity: "warning",
            message: formatError(error),
          },
        ],
        evaluation: {
          total: 0,
          active_candidates: 0,
          drafts: 0,
          verified: 0,
          trusted: 0,
          blocked: 0,
          deprecated: 0,
          warning_count: 1,
          error_count: 0,
        },
      });
      return undefined;
    }
  }

  async function refreshCapabilityLibrary() {
    await loadCapabilityLibrary(selectedSessionId);
  }

  async function validateCapabilities() {
    const validation = await api.validateCapabilities(selectedSessionId);
    setCapabilityLibrary((current) =>
      current
        ? {
            ...current,
            diagnostics: validation.diagnostics,
            evaluation: validation.evaluation,
          }
        : {
            enabled: false,
            runtime_mode: "observe",
            capabilities: [],
            diagnostics: validation.diagnostics,
            evaluation: validation.evaluation,
            root: validation.root,
          },
    );
    return validation;
  }

  async function promoteCapability(id: string, trusted = false) {
    const result = await api.promoteCapability(
      id,
      true,
      trusted,
      selectedSessionId,
    );
    setCapabilityLibrary(result.library);
    void api
      .getRunCapabilitySummary(selectedSessionId)
      .then(setRunCapabilitySummary)
      .catch(() => {});
    void hydrateRuntimeSurface(selectedSessionId).catch(() => {});
    return result;
  }

  async function blockCapability(id: string) {
    const result = await api.blockCapability(id, selectedSessionId);
    setCapabilityLibrary(result.library);
    void api
      .getRunCapabilitySummary(selectedSessionId)
      .then(setRunCapabilitySummary)
      .catch(() => {});
    void hydrateRuntimeSurface(selectedSessionId).catch(() => {});
    return result;
  }

  async function deleteCapabilityDraft(id: string) {
    const library = await api.deleteCapabilityDraft(id, selectedSessionId);
    setCapabilityLibrary(library);
    void api
      .getRunCapabilitySummary(selectedSessionId)
      .then(setRunCapabilitySummary)
      .catch(() => {});
    void hydrateRuntimeSurface(selectedSessionId).catch(() => {});
    return library;
  }

  async function saveModelSettings(input: ProviderSettingsInput) {
    await runAction(async () => {
      setModelSettingsError("");
      const scopedInput = { ...input, session_id: selectedSessionId };
      const app = await api.saveProviderSettings(scopedInput);
      dispatch({ type: "set_app", app });
      setModelDraft(app.model);
      setModelSettings(await api.getProviderSettings(input.scope, selectedSessionId));
      setModelSettingsResult(t("saveState"));
      setModelSettingsTestResult(undefined);
      await hydrateWorkbenchModelProviders(selectedSessionId);
      await hydrateRuntimeSurface(selectedSessionId);
    });
  }

  async function saveSettingsDialog(input: SettingsSaveInput) {
    dispatch({ type: "set_busy", busy: true });
    dispatch({ type: "clear_error" });
    setModelSettingsResult(t("savingState"));
    setModelSettingsError("");
    setModelSettingsTestResult(undefined);
    try {
      if (input.dynamicTools) {
        await api.validateGeneratedToolsRoot(
          input.dynamicTools.settings,
          selectedSessionId,
        );
      }
      let app = await api.saveProviderSettings({
        ...input.provider,
        built_in_tools: input.builtinTools?.tools,
        session_id: selectedSessionId,
      });
      if (input.dynamicTools) {
        app = await api.saveDynamicToolSettings({
          ...input.dynamicTools,
          session_id: selectedSessionId,
        });
      }
      dispatch({ type: "set_app", app });
      setModelDraft(app.model);
      const providers = await api.getProviderSettings(
        input.provider.scope,
        selectedSessionId,
      );
      setModelSettings(providers);
      setBuiltinToolSettings(
        input.builtinTools
          ? {
              ...fallbackBuiltinToolSettings(input.provider.scope, providers),
              tools: input.builtinTools.tools.map((tool) => {
                const fallback = BUILT_IN_TOOL_FALLBACKS.find(
                  (candidate) => candidate.name === tool.name,
                );
                return {
                  name: tool.name,
                  description: fallback?.description ?? tool.name,
                  permission_level: fallback?.permission_level ?? "read",
                  enabled: tool.enabled,
                };
              }),
            }
          : fallbackBuiltinToolSettings(input.provider.scope, providers),
      );
      setDynamicToolSettings(
        input.dynamicTools
          ? await api.getDynamicToolSettings(
              input.provider.scope,
              selectedSessionId,
            )
          : fallbackDynamicToolSettings(input.provider.scope, providers),
      );
      setModelSettingsResult(t("saveState"));
      void loadBuiltinToolSettings(input.provider.scope, providers);
      void loadDynamicToolSettings(input.provider.scope, providers);
      void loadCapabilityLibrary(selectedSessionId);
      await hydrateWorkbenchModelProviders(selectedSessionId);
      await hydrateRuntimeSurface(selectedSessionId);
    } catch (error) {
      const message = formatError(error);
      setModelSettingsResult("");
      setModelSettingsError(message);
      dispatch({ type: "set_error", error });
      await explainError(error);
      if (message.toLowerCase().includes("hash")) {
        dispatch({
          type: "set_error",
          error: new Error(`${t("externalChange")} ${message}`),
        });
      }
    } finally {
      dispatch({ type: "set_busy", busy: false });
    }
  }

  async function validateDynamicToolSettings(input: DynamicToolSettingsInput) {
    await api.validateGeneratedToolsRoot(input.settings, selectedSessionId);
  }

  async function testModelSettings(input: ProviderSettingsInput) {
    await runAction(async () => {
      setModelSettingsError("");
      const result = await api.testProviderSettings({
        ...input,
        session_id: selectedSessionId,
      });
      setModelSettingsResult(result.message);
      setModelSettingsTestResult(result);
    });
  }

  async function sendMessage(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const message = composerValue.trim();
    if (
      (!message && pendingAttachments.length === 0) ||
      submittingMessage ||
      sessionHasActiveRun ||
      activeClarificationPlanCard
    ) {
      return;
    }
    let targetSessionId = selectedSessionId ?? stateRef.current.app?.current_session_id;
    setSubmittingMessage(true);
    try {
      await waitForStopBarrier(targetSessionId);
      chatStickToBottomRef.current = true;
      dispatch({ type: "set_composer", sessionId: selectedSessionId, value: "" });
      dispatch({
        type: "clear_transient_run_state",
        sessionId: selectedSessionId,
        commitStreamingText: true,
      });
      dispatch({ type: "clear_error" });
      const switched = shouldActivateSelectedProjectForDraft()
        ? await activateProjectIfNeeded(selectedProjectPath)
        : false;
      if (draftTask || !targetSessionId) {
        targetSessionId = await api.newSession();
        dispatch({
          type: "set_selected_session",
          sessionId: targetSessionId,
          projectPath:
            selectedProjectPath || stateRef.current.app?.project_path || "",
        });
        dispatch({ type: "set_composer", sessionId: targetSessionId, value: "" });
      }
      setDraftTask(false);
      dispatch({ type: "local_run_submitted", sessionId: targetSessionId, message });
      scheduleRunConfirmationReconcile(targetSessionId);
      const attachments = pendingAttachments.map((attachment) => ({
        path: attachment.path,
      }));
      if (attachments.length > 0) {
        await api.sendMessage(message, attachments, targetSessionId);
      } else {
        await api.sendMessage(message, [], targetSessionId);
      }
      dispatch({
        type: "set_pending_attachments",
        sessionId: targetSessionId,
        attachments: [],
      });
      const app = await api.getAppState(targetSessionId);
      dispatch({ type: "set_app", app });
      const selectedSession =
        findSessionById(projectSessionsByPath, targetSessionId ?? "");
      dispatch({
        type: "set_selected_session",
        sessionId: targetSessionId,
        projectPath:
          selectedSession?.project_path ??
          app.project_path,
      });
      rememberProject(
        selectedSession?.project_path ?? app.project_path,
        undefined,
        true,
      );
      setModelDraft(app.model);
      setRunModeDraft(app.run_mode ?? "auto");
      setPermissionDraft(app.permission_mode);
      setAuthorizationDraft(app.authorization_level);
      void hydrateWorkbenchModelProviders(targetSessionId).catch(() => {});
      void hydrateRuntimeSurface(targetSessionId).catch(() => {});
      void refreshSnapshot(targetSessionId).catch(() => {});
      void withTimeout(api.listSessions(), BOOTSTRAP_TIMEOUT_MS)
        .then((sessions) => {
          dispatch({ type: "set_sessions", sessions });
          setProjectSessionsByPath((current) =>
            mergeSessionsByProject(current, sessions),
          );
          void refreshKnownProjectSessions(
            app.project_path,
            sessions,
            projectRegistry,
          ).catch(() => {});
        })
        .catch(() => {});
    } catch (error) {
      clearRunConfirmationTimer(targetSessionId);
      if (isActiveRunError(error)) {
        dispatch({
          type: "set_composer",
          sessionId: selectedSessionId,
          value: message,
        });
        await refreshSnapshot(selectedSessionId, { reportError: true });
        await refreshRuntimeState(selectedSessionId);
        return;
      }
      dispatch({ type: "set_error", error });
      await explainError(error);
    } finally {
      setSubmittingMessage(false);
    }
  }

  async function chooseAttachments() {
    const dialogModule = await import("@tauri-apps/plugin-dialog");
    const selected = await dialogModule.open({
      multiple: true,
      directory: false,
    });
    const paths = Array.isArray(selected)
      ? selected
      : typeof selected === "string"
        ? [selected]
        : [];
    addPendingAttachments(paths.map((path) => attachmentFromPath(path)));
  }

  function addPendingAttachments(attachments: PendingAttachment[]) {
    const next = [...pendingAttachments];
    for (const attachment of attachments) {
      if (
        !attachment.path ||
        next.some((item) => item.path === attachment.path)
      ) {
        continue;
      }
      next.push(attachment);
    }
    setCurrentPendingAttachments(next.slice(0, 10));
  }

  function removePendingAttachment(path: string) {
    setCurrentPendingAttachments(
      pendingAttachments.filter((attachment) => attachment.path !== path),
    );
  }

  function handleDroppedAttachments(files: FileList) {
    addPendingAttachments(
      Array.from(files).map((file) => {
        const path = (file as File & { path?: string }).path ?? file.name;
        return {
          path,
          name: file.name,
          size: file.size,
          mime_type: file.type || undefined,
        };
      }),
    );
  }

  async function sendAgentAction(message: string) {
    if (submittingMessage || sessionHasActiveRun || activeClarificationPlanCard) return;
    let targetSessionId = selectedSessionId ?? stateRef.current.app?.current_session_id;
    setSubmittingMessage(true);
    try {
      await waitForStopBarrier(targetSessionId);
      chatStickToBottomRef.current = true;
      dispatch({ type: "clear_error" });
      const switched = shouldActivateSelectedProjectForDraft()
        ? await activateProjectIfNeeded(selectedProjectPath)
        : false;
      if (draftTask || !targetSessionId) {
        targetSessionId = await api.newSession();
        dispatch({
          type: "set_selected_session",
          sessionId: targetSessionId,
          projectPath:
            selectedProjectPath || stateRef.current.app?.project_path || "",
        });
      }
      await api.sendMessage(message, [], targetSessionId);
      // Drop draftTask immediately so permission dialogs are visible right away.
      setDraftTask(false);
      const app = await api.getAppState(targetSessionId);
      dispatch({ type: "set_app", app });
      const selectedSession =
        findSessionById(projectSessionsByPath, targetSessionId ?? "");
      dispatch({
        type: "set_selected_session",
        sessionId: targetSessionId,
        projectPath:
          selectedSession?.project_path ??
          app.project_path,
      });
      rememberProject(
        selectedSession?.project_path ?? app.project_path,
        undefined,
        true,
      );
      setModelDraft(app.model);
      setRunModeDraft(app.run_mode ?? "auto");
      setPermissionDraft(app.permission_mode);
      setAuthorizationDraft(app.authorization_level);
      void hydrateWorkbenchModelProviders(targetSessionId).catch(() => {});
      void hydrateRuntimeSurface(targetSessionId).catch(() => {});
      await refreshSnapshot(targetSessionId, {
        reportError: true,
        messagePrefix: t("snapshotRefreshTimeout"),
      });
      void withTimeout(api.listSessions(), BOOTSTRAP_TIMEOUT_MS)
        .then((sessions) => {
          dispatch({ type: "set_sessions", sessions });
          setProjectSessionsByPath((current) =>
            mergeSessionsByProject(current, sessions),
          );
          void refreshKnownProjectSessions(
            app.project_path,
            sessions,
            projectRegistry,
          ).catch(() => {});
        })
        .catch(() => {});
    } catch (error) {
      if (isActiveRunError(error)) {
        await refreshSnapshot(selectedSessionId, { reportError: true });
        await refreshRuntimeState(selectedSessionId);
        return;
      }
      dispatch({ type: "set_error", error });
      await explainError(error);
    } finally {
      setSubmittingMessage(false);
    }
  }

  async function stopGeneration() {
    const snapshot = stateRef.current;
    const app = snapshot.app;
    const currentSessionId =
      selectedSessionId ?? snapshot.selectedSessionId ?? app?.current_session_id;
    const stopKey = currentSessionId ?? STOP_CURRENT_SESSION_KEY;
    if (stoppingSessionsRef.current.has(stopKey)) {
      return;
    }
    stoppingSessionsRef.current.add(stopKey);
    const workspace =
      (currentSessionId && snapshot.sessionWorkspaces[currentSessionId]) ||
      emptyWorkspace();
    const currentRunProjection = buildRuntimeProjection(workspace.timeline);
    const currentRunView = selectRuntimeProjectionView(currentRunProjection, {
      messages: workspace.messages,
      plan: workspace.plan,
      authorizationLevel: snapshot.app?.authorization_level,
      liveRuns: workspace.liveRuns,
      activeRunId: workspace.activeRunId,
      runActive: workspace.runActive,
    }).agentRunView;
    const currentRunId =
      app?.active_run_id ??
      workspace.activeRunId ??
      (currentRunView.last_event ? runtimeEventRunId(currentRunView.last_event) : undefined) ??
      workspace.plan?.run_id;
    const shouldMarkCancelled =
      Boolean(app?.active_run) ||
      ["running", "planning", "blocked"].includes(currentRunView.status);
    dispatch({
      type: "clear_transient_run_state",
      sessionId: currentSessionId,
      preserveStreamingText: true,
      clearRunIdentity: true,
    });
    dispatch({ type: "set_run_active", sessionId: currentSessionId, active: false });
    dispatch({ type: "clear_permission", sessionId: currentSessionId });
    setSubmittingMessage(false);
    if (app?.active_run) {
      const appRunSessionId = app.active_run_session_id ?? app.current_session_id;
      if (!currentSessionId || appRunSessionId === currentSessionId) {
        dispatch({
          type: "set_app",
          app: {
            ...app,
            active_run: false,
            active_run_session_id: undefined,
            active_run_id: undefined,
            active_run_phase: undefined,
          },
        });
      }
    }
    if (shouldMarkCancelled) {
      dispatch({
        type: "runtime_event",
        event: {
          type: "cancelled",
          ...(currentRunId ? { run_id: currentRunId } : {}),
          timestamp: new Date().toISOString(),
          ...(currentSessionId ? { session_id: currentSessionId } : {}),
          payload: {
            message: t("runtimeCancelled"),
            ...(currentRunId ? { run_id: currentRunId } : {}),
          },
        },
      });
    }
    invalidateSnapshot(currentSessionId);
    const stopPromise = api.stopGeneration(currentSessionId)
      .then(async () => {
        invalidateSnapshot(currentSessionId);
        await refreshRuntimeState(currentSessionId);
      })
      .catch(() => {})
      .finally(() => {
        stoppingSessionsRef.current.delete(stopKey);
        delete stopGenerationPromisesRef.current[stopKey];
      });
    stopGenerationPromisesRef.current[stopKey] = stopPromise;
  }

  async function respondPermission(
    allow: boolean,
    alwaysAllowSession: boolean,
    requestId?: string,
  ) {
    const payload = visiblePendingPermission?.payload as { id?: string } | undefined;
    const targetRequestId = requestId ?? payload?.id;
    if (!targetRequestId) return;
    // Use a direct call — runAction is inappropriate here because:
    // 1. It dispatches set_busy/clear_error which interfere with the dialog state.
    // 2. The IPC call is sub-millisecond; busy state is meaningless noise.
    // 3. On failure, the dialog stays open and we show the error without wiping
    //    existing run context.
    try {
      await api.respondPermission(targetRequestId, allow, alwaysAllowSession);
      const targetSessionId =
        stateRef.current.globalPendingPermissions.find(
          (item) => item.requestId === targetRequestId,
        )?.sessionId ?? selectedSessionId;
      dispatch({ type: "clear_permission", sessionId: targetSessionId });
    } catch (error) {
      dispatch({ type: "set_error", sessionId: selectedSessionId, error });
    }
  }

  async function approvePlan(planRef?: PlanActionRef) {
    const sessionId = planRef?.sessionId;
    if (!sessionId || !planRef?.planId || planRef.revision == null || !planRef.runId) {
      const targetSessionId = sessionId ?? selectedSessionId;
      dispatch({
        type: "set_error",
        sessionId: targetSessionId,
        error: new Error("Plan is missing a stable run id, plan id, or revision. Refreshing session state."),
      });
      if (targetSessionId) {
        await refreshSnapshot(targetSessionId, { reportError: true });
        await refreshRuntimeState(targetSessionId);
      }
      return;
    }
    if (submittingMessage || sessionHasActiveRun) return;
    dispatch({ type: "set_busy", busy: true });
    dispatch({ type: "clear_error" });
    setSubmittingMessage(true);
    scheduleRunConfirmationReconcile(sessionId);
    try {
      const result = await api.submitTaskRunAction(sessionId, planRef.runId, {
        type: "approve_plan",
        plan_id: planRef.planId,
        revision: planRef.revision,
      });
      const approved = result.plan;
      const approvedSessionId = result.session_id ?? approved?.session_id ?? sessionId;
      chatStickToBottomRef.current = true;
      dispatch({ type: "clear_error" });
      const approvedPlanId = approved?.id ?? planRef.planId;
      const approvedRevision = approved?.revision ?? planRef.revision;
      if (!approvedPlanId || approvedRevision == null) {
        throw new Error("Approved plan is missing a stable plan id or revision.");
      }
      const app = await api.getAppState(approvedSessionId);
      dispatch({ type: "set_app", app });
      setRunModeDraft(app.run_mode ?? "auto");
      setPermissionDraft(app.permission_mode);
      setAuthorizationDraft(app.authorization_level);
      void refreshSnapshot(approvedSessionId).catch(() => {});
      void hydrateWorkbenchModelProviders(approvedSessionId).catch(() => {});
      void hydrateRuntimeSurface(approvedSessionId).catch(() => {});
    } catch (error) {
      clearRunConfirmationTimer(sessionId);
      if (isActiveRunError(error)) {
        await refreshSnapshot(sessionId, { reportError: true });
        await refreshRuntimeState(sessionId);
        return;
      }
      if (isStalePlanError(error)) {
        await refreshSnapshot(sessionId, { reportError: true });
        await refreshRuntimeState(sessionId);
      }
      dispatch({ type: "set_error", error });
      await explainError(error);
    } finally {
      setSubmittingMessage(false);
      dispatch({ type: "set_busy", busy: false });
    }
  }

  async function sendPlanClarification(
    planRef: PlanActionRef | undefined,
    response: string,
    responses: PlanClarificationResponseItem[] = [],
    options: { allowEmpty?: boolean } = {},
  ) {
    const message = response.trim();
    const sessionId = planRef?.sessionId;
    const submittingActiveClarification = planActionRefsMatch(
      activeClarificationPlanCard?.actionRef,
      planRef,
    );
    if (
      (!message && responses.length === 0 && !options.allowEmpty) ||
      !sessionId ||
      submittingMessage ||
      (sessionHasActiveRun && !submittingActiveClarification)
    ) {
      return;
    }
    const planId = planRef?.planId;
    const revision = planRef?.revision;
    const clarificationId = planRef?.clarificationId;
    if (!planRef?.runId || !planId || revision == null || !clarificationId) {
      dispatch({
        type: "set_error",
        sessionId,
        error: new Error("Clarification is missing a stable run id, plan id, revision, or clarification id."),
      });
      await refreshSnapshot(sessionId, { reportError: true });
      await refreshRuntimeState(sessionId);
      return;
    }
    chatStickToBottomRef.current = true;
    dispatch({ type: "set_busy", busy: true });
    dispatch({ type: "clear_error" });
    setSubmittingMessage(true);
    try {
      scheduleRunConfirmationReconcile(sessionId);
      await api.submitTaskRunAction(sessionId, planRef.runId, {
        type: "submit_clarification",
        plan_id: planId,
        revision,
        clarification_id: clarificationId,
        response: message,
        responses,
      });
      const app = await api.getAppState(sessionId);
      dispatch({ type: "set_app", app });
      setRunModeDraft(app.run_mode ?? "auto");
      setPermissionDraft(app.permission_mode);
      setAuthorizationDraft(app.authorization_level);
      void refreshSnapshot(sessionId).catch(() => {});
      void hydrateWorkbenchModelProviders(sessionId).catch(() => {});
      void hydrateRuntimeSurface(sessionId).catch(() => {});
    } catch (error) {
      clearRunConfirmationTimer(sessionId);
      if (isActiveRunError(error)) {
        await refreshSnapshot(sessionId, { reportError: true });
        await refreshRuntimeState(sessionId);
        return;
      }
      if (isStalePlanError(error)) {
        await refreshSnapshot(sessionId, { reportError: true });
        await refreshRuntimeState(sessionId);
      }
      dispatch({ type: "set_error", sessionId, error });
      await explainError(error);
    } finally {
      setSubmittingMessage(false);
      dispatch({ type: "set_busy", busy: false });
    }
  }

  async function restoreCheckpoint(id: string) {
    await runAction(async () => {
      await api.revertCheckpoint(id, selectedSessionId);
      await refreshSnapshot(selectedSessionId);
    });
  }

  async function refreshGitStatus(sessionId = selectedSessionId) {
    try {
      const status = await withTimeout(
        api.gitStatus(sessionId),
        GIT_STATUS_TIMEOUT_MS,
      );
      dispatch({ type: "set_git_status", sessionId, gitStatus: status });
    } catch {
      dispatch({
        type: "set_git_status",
        sessionId,
        gitStatus: {
          branch: "",
          ahead: 0,
          behind: 0,
          staged: [],
          unstaged: [],
          untracked: [],
          is_repo: false,
        },
      });
    }
  }

  async function gitAdd(path: string) {
    await runAction(async () => {
      await api.gitAdd(path, selectedSessionId);
      await refreshGitStatus(selectedSessionId);
    });
  }

  async function gitUnstage(path: string) {
    await runAction(async () => {
      await api.gitRestore(path, true, selectedSessionId);
      await refreshGitStatus(selectedSessionId);
    });
  }

  async function gitRestore(path: string, staged: boolean) {
    await runAction(async () => {
      await api.gitRestore(path, staged, selectedSessionId);
      await refreshGitStatus(selectedSessionId);
    });
  }

  async function gitCommit(message: string) {
    await runAction(async () => {
      await api.gitCommit(message, selectedSessionId);
      await refreshGitStatus(selectedSessionId);
    });
  }

  async function gitDiff(path: string, staged: boolean) {
    return api.gitDiff(path, staged, selectedSessionId);
  }

  function switchTheme(nextTheme?: ThemeMode) {
    const theme = nextTheme ?? (state.theme === "light" ? "dark" : "light");
    persistTheme(theme);
    dispatch({ type: "set_theme", theme });
  }

  function switchLocale(nextLocale?: LocaleMode) {
    const resolvedLocale = nextLocale ?? (locale === "zh-CN" ? "en-US" : "zh-CN");
    persistLocale(resolvedLocale);
    setLocale(resolvedLocale);
  }

  async function switchActiveModel(provider: string, model: string) {
    await runAction(async () => {
      const app = await api.setActiveModel(provider, model, selectedSessionId);
      dispatch({ type: "set_app", app });
      setModelDraft(app.model);
      setRunModeDraft(app.run_mode ?? "auto");
      setPermissionDraft(app.permission_mode);
      setAuthorizationDraft(app.authorization_level);
      await hydrateWorkbenchModelProviders(selectedSessionId);
      await hydrateRuntimeSurface(selectedSessionId);
    });
  }

  async function addProject(path: string) {
    const trimmed = path.trim();
    if (!trimmed || state.busy) return;
    await runAction(async () => {
      let sessions: SessionSummary[] = [];
      try {
        sessions = await withTimeout(
          api.listProjectSessions(trimmed),
          PROJECT_SESSION_REFRESH_TIMEOUT_MS,
        );
      } catch {
        sessions = [];
      }
      const projectPath = sessions[0]?.project_path ?? trimmed;
      rememberProject(projectPath, sessions, true);
      setDraftTask(false);
      setProjectSwitcherOpen(false);
    });
  }

  const toggleSidebarProject = useCallback((path: string) => {
    setSidebarExpanded((prev) => ({ ...prev, [path]: !(prev[path] ?? true) }));
  }, []);

  const sidebarElRef = useRef<HTMLElement | null>(null);
  const handleSidebarDragStart = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      const startWidth = sidebarWidth;
      sidebarDragRef.current = { startX: e.clientX, startWidth };
      document.body.style.userSelect = "none";
      document.body.style.cursor = "col-resize";
      const sidebarEl = (e.currentTarget as HTMLElement).closest<HTMLElement>(
        ".app-sidebar",
      );
      if (sidebarEl) sidebarElRef.current = sidebarEl;
      const handleMove = (moveEvent: MouseEvent) => {
        if (!sidebarDragRef.current) return;
        const delta = moveEvent.clientX - sidebarDragRef.current.startX;
        const nextWidth = Math.max(
          200,
          Math.min(420, sidebarDragRef.current.startWidth + delta),
        );
        if (sidebarElRef.current)
          sidebarElRef.current.style.width = `${nextWidth}px`;
        sidebarDragRef.current._nextWidth = nextWidth;
      };
      const handleUp = () => {
        const nextWidth = sidebarDragRef.current?._nextWidth;
        sidebarDragRef.current = null;
        sidebarElRef.current = null;
        document.body.style.userSelect = "";
        document.body.style.cursor = "";
        document.removeEventListener("mousemove", handleMove);
        document.removeEventListener("mouseup", handleUp);
        if (nextWidth != null) setSidebarWidth(nextWidth);
      };
      document.addEventListener("mousemove", handleMove);
      document.addEventListener("mouseup", handleUp);
    },
    [sidebarWidth],
  );

  async function openFolderPicker() {
    if (state.busy) return;
    try {
      const dialogModule = await import("@tauri-apps/plugin-dialog");
      const selected = await dialogModule.open({
        directory: true,
        multiple: false,
        title: t("openProject"),
      });
      if (selected && typeof selected === "string") {
        await addProject(selected);
      }
    } catch {
      setProjectSwitcherOpen(true);
    }
  }

  async function newSessionForProject(projectPath: string) {
    if (state.busy) return;
    setSettingsPageOpen(false);
    setCurrentComposerValue("");
    dispatch({
      type: "clear_transient_run_state",
      sessionId: selectedSessionId,
    });
    setDraftTask(false);
    await runAction(async () => {
      await activateProjectIfNeeded(projectPath);
      const sessionId = await api.newSession();
      const app = await api.getAppState(sessionId);
      const resolvedProjectPath = app.project_path || projectPath;
      dispatch({ type: "set_app", app });
      dispatch({
        type: "set_selected_session",
        sessionId,
        projectPath: resolvedProjectPath,
      });
      dispatch({ type: "set_inspector_tab", sessionId, tab: "plan" });
      rememberProject(resolvedProjectPath, undefined, true);
      setModelDraft(app.model);
      setRunModeDraft(app.run_mode ?? "auto");
      setPermissionDraft(app.permission_mode);
      setAuthorizationDraft(app.authorization_level);
      const snapshot = await refreshSnapshot(sessionId, {
        reportError: true,
        messagePrefix: t("snapshotRefreshTimeout"),
      });
      syncActiveRunFromApp(sessionId, app, snapshot);
      void refreshFiles(".", sessionId).catch(() => {});
      void refreshGitStatus(sessionId).catch(() => {});
      void hydrateWorkbenchModelProviders(sessionId).catch(() => {});
      void hydrateRuntimeSurface(sessionId).catch(() => {});
      void withTimeout(api.listSessions(), BOOTSTRAP_TIMEOUT_MS)
        .then((sessions) => {
          dispatch({ type: "set_sessions", sessions });
          setProjectSessionsByPath((current) =>
            mergeSessionsByProject(current, sessions),
          );
          void refreshKnownProjectSessions(app.project_path, sessions, projectRegistry).catch(() => {});
        })
        .catch(() => {});
    });
    setTimeout(() => composerRef.current?.focus(), 0);
  }

  function setInspectorTab(tab: InspectorTab) {
    setSettingsPageOpen(false);
    dispatch({
      type: "set_inspector_tab",
      sessionId: selectedSessionId ?? stateRef.current.app?.current_session_id,
      tab,
    });
  }

  const changeItems = visibleTimelineItems.filter((item) => item.kind === "file");
  const activeProjectSessions =
    projectSessionsByPath[activeProjectPath]?.length ?? state.sessions.length;
  const showChat = currentWorkspace.activeInspectorTab === "plan";

  return {
    state,
    currentWorkspace,
    selectedSessionId,
    composerValue,
    setComposerValue: setCurrentComposerValue,
    modelDraft,
    setModelDraft,
    runModeDraft,
    saveRunMode,
    permissionDraft,
    setPermissionDraft,
    authorizationDraft,
    saveAuthorizationLevel,
    locale,
    draftTask,
    projectSwitcherOpen,
    closeProjectSwitcher: () => setProjectSwitcherOpen(false),
    settingsPageOpen,
    modelSettings,
    builtinToolSettings,
    dynamicToolSettings,
    capabilityLibrary,
    runCapabilitySummary,
    runtimeSurface,
    workbenchModelSettings,
    modelSettingsScope,
    modelSettingsResult,
    modelSettingsError,
    modelSettingsTestResult,
    projectRegistry,
    selectedProjectPath,
    setSelectedProjectPath,
    hiddenProjectKeys,
    projectSessionsByPath,
    sessionRunStatuses,
    globalPendingPermissions,
    sidebarExpanded,
    streamingText,
    sidebarWidth,
    composerRef,
    chatScrollRef,
    handleChatScroll,
    visibleMessages,
    visibleRunView,
    visiblePlan,
    visiblePlanCards,
    visibleTimelineItems,
    visibleUserActivityView,
    visibleLiveRunView,
    visibleRunTraceView,
    visibleRunTraceViews,
    runtimeProjection,
    visibleRuntimeDiagnostics,
    currentRunInProgress,
    visiblePendingPermission,
    activeProjectPath,
    fileReview,
    currentInspectorTab: currentWorkspace.activeInspectorTab,
    currentFiles: currentWorkspace.files,
    currentFile: currentWorkspace.currentFile,
    currentDirectory: currentWorkspace.currentDirectory,
    currentCheckpoints: currentWorkspace.checkpoints,
    currentGitStatus: currentWorkspace.gitStatus,
    currentError: currentWorkspace.error,
    currentErrorDiagnostic: currentWorkspace.errorDiagnostic,
    timelineItems: visibleTimelineItems,
    changeItems,
    activeProjectSessions,
    showChat,
    interactionBusy,
    hasActiveRun: sessionHasActiveRun,
    setFileDraft,
    toggleSidebarProject,
    newSessionForProject,
    resumeSession,
    deleteSession,
    removeProject,
    openFolderPicker,
    handleSidebarDragStart,
    openFile,
    previewDiff,
    saveFile,
    saveSettings,
    savePermissionMode,
    openSettingsPage,
    closeSettingsDialog,
    loadModelSettings,
    saveModelSettings,
    saveSettingsDialog,
    validateDynamicToolSettings,
    refreshCapabilityLibrary,
    validateCapabilities,
    promoteCapability,
    blockCapability,
    deleteCapabilityDraft,
    testModelSettings,
    sendMessage,
    sendAgentAction,
    chooseAttachments,
    pendingAttachments,
    removePendingAttachment,
    handleDroppedAttachments,
    stopGeneration,
    respondPermission,
    approvePlan,
    sendPlanClarification,
    restoreCheckpoint,
    refreshGitStatus,
    gitAdd,
    gitUnstage,
    gitRestore,
    gitCommit,
    gitDiff,
    switchTheme,
    switchLocale,
    switchActiveModel,
    addProject,
    setInspectorTab,
  };
}

function attachmentFromPath(path: string): PendingAttachment {
  const normalized = path.replaceAll("\\", "/");
  const name = normalized.split("/").filter(Boolean).at(-1) ?? path;
  return { path, name };
}

async function syncNativeWindowTheme(theme: ThemeMode) {
  try {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().setTheme(theme);
  } catch {
    // Browser tests and unsupported shells do not expose Tauri window APIs.
  }
}

function isNearScrollBottom(el: HTMLElement, threshold = 160) {
  return el.scrollHeight - el.scrollTop - el.clientHeight < threshold;
}
