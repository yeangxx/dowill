import { SIGNAL_RULES } from "../taxonomy/intents";
import { mergeCapabilities } from "../taxonomy/capabilities";
import type {
  ActionKind,
  ArtifactKind,
  ArtifactTarget,
  CapabilityDescriptor,
  CapabilityGap,
  CapabilitySufficiency,
  EvidenceSignal,
  FlowKind,
  IntentKind,
  RecommendedFlowCandidate,
  RequestAnalysisResult,
  RequestContext,
  RiskFlag,
  TaskCandidate,
  ToolCreationSuitability,
  UserExpectation,
} from "../types/schemas";
import { requestAnalysisResultSchema, requestContextSchema } from "../types/schemas";

interface ScoreMap {
  code_edit: number;
  existing_capability: number;
  discussion: number;
  clarification: number;
  information_lookup: number;
  artifact_read: number;
  command_execution: number;
  planning_design: number;
  review: number;
  dynamic_tool_creation: number;
  unknown: number;
}

const CODE_FILE_PATTERN =
  /(?:^|\s|[`'"])([\w./\\-]+\.(?:rs|ts|tsx|js|jsx|py|java|go|cs|cpp|c|h|hpp|json|toml|yaml|yml|css|scss|html|md))(?:\b|[`'"])/gi;
const URL_PATTERN = /\bhttps?:\/\/[^\s`"'<>]+/gi;
const DOCUMENT_PATTERN =
  /(?:^|\s|[`'"])([\w./\\-]+\.(?:pdf|docx|xlsx|csv|txt|md))(?:\b|[`'"])/gi;
const COMMAND_PATTERN = /(?:npm|pnpm|yarn|cargo|go test|pytest|powershell|git)\s+[^\n。；;]+/gi;

export class RequestAnalyzer {
  analyze(userRequest: string, contextInput: Partial<RequestContext> = {}): RequestAnalysisResult {
    const context = requestContextSchema.parse(contextInput);
    const normalizedUserRequest = normalizeRequest(userRequest);
    const evidenceSignals = this.collectSignals(normalizedUserRequest, context);
    const artifactTargets = detectArtifactTargets(normalizedUserRequest, evidenceSignals, context);
    const actionTargets = detectActionTargets(evidenceSignals, artifactTargets);
    const riskFlags = detectRiskFlags(evidenceSignals);
    const scores = scoreIntents(evidenceSignals, artifactTargets, context);
    const userExpectation = deriveUserExpectation(evidenceSignals, scores);
    const capabilitySufficiency = deriveCapabilitySufficiency(
      scores,
      artifactTargets,
      actionTargets.map((target) => target.action),
      context,
      evidenceSignals,
    );
    const capabilityGap = deriveCapabilityGap(
      evidenceSignals,
      capabilitySufficiency,
      scores.dynamic_tool_creation,
    );
    const ambiguityScore = deriveAmbiguityScore(
      evidenceSignals,
      artifactTargets,
      actionTargets,
      context,
      riskFlags,
    );
    const executionReadiness = deriveExecutionReadiness(
      ambiguityScore,
      artifactTargets,
      actionTargets,
      riskFlags,
      context,
      scores,
    );
    const reuseLikelihood = deriveReuseLikelihood(capabilitySufficiency, scores);
    const toolCreationSuitability = deriveToolCreationSuitability(
      evidenceSignals,
      capabilityGap,
      capabilitySufficiency,
      scores,
      riskFlags,
    );
    const primaryIntent = pickPrimaryIntent(scores, executionReadiness);
    const secondaryIntents = pickSecondaryIntents(scores, primaryIntent);
    const taskCandidates = buildTaskCandidates(scores, evidenceSignals);
    const recommendedFlowCandidates = buildRecommendedFlowCandidates(
      scores,
      executionReadiness,
      capabilitySufficiency,
      toolCreationSuitability,
      ambiguityScore,
    );
    const clarificationNeeded =
      executionReadiness.status === "needs_clarification" ||
      executionReadiness.status === "blocked";
    const confidence = deriveOverallConfidence(
      scores,
      ambiguityScore,
      evidenceSignals,
      capabilitySufficiency,
    );

    return requestAnalysisResultSchema.parse({
      normalizedUserRequest,
      primaryIntent,
      secondaryIntents,
      taskCandidates,
      executionReadiness,
      artifactTargets,
      actionTargets,
      userExpectation,
      ambiguityScore,
      capabilitySufficiency,
      capabilityGap,
      reuseLikelihood,
      toolCreationSuitability,
      riskFlags,
      clarificationNeeded,
      recommendedFlowCandidates,
      confidence,
      evidenceSignals,
      reasoningSummary: [
        `primary_intent=${primaryIntent}`,
        `readiness=${executionReadiness.status}:${executionReadiness.score.toFixed(2)}`,
        `capability=${capabilitySufficiency.status}:${capabilitySufficiency.score.toFixed(2)}`,
        `ambiguity=${ambiguityScore.toFixed(2)}`,
        `tool_creation=${toolCreationSuitability.score.toFixed(2)}`,
      ],
    });
  }

  private collectSignals(request: string, context: RequestContext): EvidenceSignal[] {
    const signals: EvidenceSignal[] = [];

    for (const rule of SIGNAL_RULES) {
      const evidence: string[] = [];
      for (const pattern of rule.patterns) {
        pattern.lastIndex = 0;
        const match = pattern.exec(request);
        if (match?.[0]) {
          evidence.push(match[0].trim());
        }
      }
      if (evidence.length > 0) {
        signals.push({
          id: rule.id,
          source: rule.source,
          label: rule.label,
          strength: clamp01(Math.min(1, evidence.length / Math.max(1, rule.patterns.length)) + 0.45),
          polarity: "positive",
          weight: rule.weight,
          contribution: rule.weight,
          evidence,
        });
      }
    }

    const addContext = (id: string, label: string, strength: number, evidence: string[]): void => {
      signals.push({
        id,
        source: "context",
        label,
        strength,
        polarity: "positive",
        weight: strength * 0.24,
        contribution: strength * 0.24,
        evidence,
      });
    };

    if (context.projectOpen) {
      addContext("context.project.open", "workspace project is open", 0.82, [
        context.projectPath ?? "project_open",
      ]);
    }
    if (context.activeFilePath) {
      addContext("context.active.file", "active file can be used as target", 0.72, [
        context.activeFilePath,
      ]);
    }
    if (context.hasSelection) {
      addContext("context.selection", "active selection can be used as target", 0.68, [
        context.selectionLanguage ?? "selection",
      ]);
    }
    if (context.recentExecutionFailures.length > 0) {
      addContext("context.recent.failure", "recent failure gives executable context", 0.62, [
        context.recentExecutionFailures[0],
      ]);
    }

    return signals;
  }
}

function normalizeRequest(input: string): string {
  return input.replace(/\r\n/g, "\n").replace(/[ \t]+/g, " ").trim();
}

function detectArtifactTargets(
  request: string,
  signals: EvidenceSignal[],
  context: RequestContext,
): ArtifactTarget[] {
  const targets: ArtifactTarget[] = [];
  const seen = new Set<string>();
  const add = (
    kind: ArtifactKind,
    reference: string,
    confidence: number,
    operation?: ActionKind,
  ): void => {
    const key = `${kind}:${reference}`;
    if (seen.has(key)) {
      return;
    }
    seen.add(key);
    targets.push({
      kind,
      reference,
      operation,
      confidence,
      evidenceSignalIds: signals.map((signal) => signal.id),
    });
  };

  for (const match of request.matchAll(CODE_FILE_PATTERN)) {
    add("code", match[1], 0.86, "edit");
  }
  for (const match of request.matchAll(URL_PATTERN)) {
    add("webpage", match[0], 0.9, "read");
  }
  for (const match of request.matchAll(DOCUMENT_PATTERN)) {
    add("document", match[1], 0.82, "read");
  }
  for (const match of request.matchAll(COMMAND_PATTERN)) {
    add("command", match[0], 0.72, "run");
  }

  if (context.activeFilePath) {
    add("file", context.activeFilePath, 0.76, context.hasSelection ? "edit" : undefined);
  }
  if (context.hasSelection) {
    add("selection", context.selectionLanguage ?? "current selection", 0.8, "edit");
  }
  if (context.projectOpen) {
    add("project", context.projectPath ?? "current project", 0.62);
  }

  if (/\b(function|method|class|module|component)\b/i.test(request) || /(函数|方法|类|模块|组件)/.test(request)) {
    add("function", "referenced symbol", 0.58, "edit");
  }
  if (/(数据|表格|csv|jsonl|日志|格式)/i.test(request)) {
    add("data", "referenced data", 0.58, "extract");
  }

  return targets;
}

function detectActionTargets(
  signals: EvidenceSignal[],
  artifactTargets: ArtifactTarget[],
): { action: ActionKind; object?: string; confidence: number; evidenceSignalIds: string[] }[] {
  const actions = new Map<ActionKind, number>();
  const evidenceByAction = new Map<ActionKind, string[]>();

  for (const signal of signals) {
    const rule = SIGNAL_RULES.find((item) => item.id === signal.id);
    if (!rule?.action) {
      continue;
    }
    actions.set(rule.action, Math.max(actions.get(rule.action) ?? 0, signal.strength));
    evidenceByAction.set(rule.action, [
      ...(evidenceByAction.get(rule.action) ?? []),
      signal.id,
    ]);
  }

  for (const target of artifactTargets) {
    if (target.operation) {
      actions.set(target.operation, Math.max(actions.get(target.operation) ?? 0, target.confidence));
      evidenceByAction.set(target.operation, [
        ...(evidenceByAction.get(target.operation) ?? []),
        ...target.evidenceSignalIds,
      ]);
    }
  }

  return Array.from(actions.entries()).map(([action, confidence]) => ({
    action,
    object: artifactTargets[0]?.reference,
    confidence: clamp01(confidence),
    evidenceSignalIds: unique(evidenceByAction.get(action) ?? []),
  }));
}

function detectRiskFlags(signals: EvidenceSignal[]): RiskFlag[] {
  const riskFlags: RiskFlag[] = [];
  if (signals.some((signal) => signal.id === "risk.destructive")) {
    riskFlags.push({
      kind: "destructive_write",
      severity: "high",
      reason: "Request appears to include destructive or irreversible changes.",
      requiresConfirmation: true,
    });
  }
  if (signals.some((signal) => signal.id === "risk.secret")) {
    riskFlags.push({
      kind: "secret_exposure",
      severity: "medium",
      reason: "Request mentions credentials or secrets and must preserve redaction.",
      requiresConfirmation: false,
    });
  }
  return riskFlags;
}

function scoreIntents(
  signals: EvidenceSignal[],
  artifactTargets: ArtifactTarget[],
  context: RequestContext,
): ScoreMap {
  const scores: ScoreMap = {
    code_edit: 0,
    existing_capability: 0,
    discussion: 0,
    clarification: 0,
    information_lookup: 0,
    artifact_read: 0,
    command_execution: 0,
    planning_design: 0,
    review: 0,
    dynamic_tool_creation: 0,
    unknown: 0.12,
  };

  for (const signal of signals) {
    const rule = SIGNAL_RULES.find((item) => item.id === signal.id);
    if (rule?.intent) {
      scores[rule.intent] = clamp01(scores[rule.intent] + signal.strength * signal.weight);
    }
    if (rule?.flow === "code_edit") {
      scores.code_edit = clamp01(scores.code_edit + 0.06);
    }
    if (rule?.flow === "existing_capability") {
      scores.existing_capability = clamp01(scores.existing_capability + 0.06);
      scores.artifact_read = clamp01(scores.artifact_read + 0.08);
    }
    if (rule?.flow === "discussion") {
      scores.planning_design = clamp01(scores.planning_design + 0.08);
    }
  }

  if (signals.some((signal) => signal.id === "preference.no.execution")) {
    scores.discussion = clamp01(scores.discussion + 0.3);
    scores.planning_design = clamp01(scores.planning_design + 0.18);
    scores.code_edit = clamp01(scores.code_edit - 0.32);
  }

  if (artifactTargets.some((target) => target.kind === "code" || target.kind === "selection")) {
    scores.code_edit = clamp01(scores.code_edit + 0.24);
  }
  if (artifactTargets.some((target) => ["webpage", "document", "data"].includes(target.kind))) {
    scores.existing_capability = clamp01(scores.existing_capability + 0.22);
    scores.artifact_read = clamp01(scores.artifact_read + 0.16);
  }
  if (artifactTargets.some((target) => target.kind === "command")) {
    scores.command_execution = clamp01(scores.command_execution + 0.22);
    scores.existing_capability = clamp01(scores.existing_capability + 0.12);
  }
  if (context.projectOpen) {
    scores.code_edit = clamp01(scores.code_edit + 0.11);
  }
  if (context.activeFilePath || context.hasSelection) {
    scores.code_edit = clamp01(scores.code_edit + 0.13);
  }

  if (signals.some((signal) => signal.id === "ambiguity.vague.object")) {
    scores.clarification = clamp01(scores.clarification + 0.42);
  }
  if (signals.some((signal) => signal.id === "risk.destructive")) {
    scores.clarification = clamp01(scores.clarification + 0.5);
  }

  return scores;
}

function deriveUserExpectation(signals: EvidenceSignal[], scores: ScoreMap): UserExpectation {
  const directSignal = signals.find((signal) => signal.id === "preference.direct.execution");
  const discussSignal = signals.find((signal) => signal.id === "intent.discussion.explicit");
  const noExecutionSignal = signals.find((signal) => signal.id === "preference.no.execution");
  if (noExecutionSignal && !directSignal) {
    return {
      mode: "discuss_first",
      confidence: clamp01(0.62 + noExecutionSignal.strength * 0.3),
      evidenceSignalIds: [noExecutionSignal.id, discussSignal?.id].filter(Boolean) as string[],
    };
  }
  if (directSignal && scores.code_edit >= scores.discussion) {
    return {
      mode: "direct_execution",
      confidence: clamp01(0.58 + directSignal.strength * 0.32),
      evidenceSignalIds: [directSignal.id],
    };
  }
  if (discussSignal && scores.code_edit < 0.55) {
    return {
      mode: "discuss_first",
      confidence: clamp01(0.55 + discussSignal.strength * 0.32),
      evidenceSignalIds: [discussSignal.id],
    };
  }
  if (scores.code_edit > 0.45 || scores.existing_capability > 0.45) {
    return {
      mode: "best_effort_execution",
      confidence: Math.max(scores.code_edit, scores.existing_capability),
      evidenceSignalIds: signals.map((signal) => signal.id),
    };
  }
  return { mode: "unknown", confidence: 0.32, evidenceSignalIds: [] };
}

function deriveCapabilitySufficiency(
  scores: ScoreMap,
  artifactTargets: ArtifactTarget[],
  actions: ActionKind[],
  context: RequestContext,
  signals: EvidenceSignal[],
): CapabilitySufficiency {
  const capabilities = mergeCapabilities([
    ...context.availableCapabilities,
    ...context.existingTools,
  ]);
  const required = inferRequiredCapabilities(scores, artifactTargets, actions);
  const matched = required.filter((requirement) =>
    capabilities.some((capability) => capabilityMatches(capability, requirement, artifactTargets, actions)),
  );
  const missing = required.filter((requirement) => !matched.includes(requirement));
  const explicitInsufficient = signals.some(
    (signal) => signal.id === "capability.explicit.insufficient",
  );
  if (explicitInsufficient && scores.dynamic_tool_creation > 0.22) {
    const missingCapabilities = unique([...missing, "specialized_parser_or_adapter"]);
    return {
      status: "insufficient",
      score: 0,
      requiredCapabilities: unique([...required, "specialized_parser_or_adapter"]),
      matchedCapabilities: matched,
      missingCapabilities,
      reasons: [
        "The request explicitly states current capabilities are insufficient for the specialized task.",
      ],
    };
  }
  const score = required.length === 0 ? 0.5 : matched.length / required.length;

  return {
    status:
      required.length === 0
        ? "unknown"
        : missing.length === 0
          ? "sufficient"
          : matched.length > 0
            ? "partial"
            : "insufficient",
    score: clamp01(score),
    requiredCapabilities: required,
    matchedCapabilities: matched,
    missingCapabilities: missing,
    reasons:
      missing.length === 0
        ? ["Existing capability set satisfies inferred task requirements."]
        : [`Missing capability coverage for: ${missing.join(", ")}.`],
  };
}

function inferRequiredCapabilities(
  scores: ScoreMap,
  artifactTargets: ArtifactTarget[],
  actions: ActionKind[],
): string[] {
  const required = new Set<string>();
  if (scores.code_edit > 0.32 || actions.some((action) => ["edit", "fix", "refactor", "create"].includes(action))) {
    required.add("code_edit");
  }
  if (artifactTargets.some((target) => target.kind === "webpage")) {
    required.add("web");
  }
  if (artifactTargets.some((target) => target.kind === "document")) {
    required.add("document");
  }
  if (artifactTargets.some((target) => target.kind === "data")) {
    required.add("data");
  }
  if (actions.some((action) => ["run", "test"].includes(action))) {
    required.add("shell");
  }
  if (scores.dynamic_tool_creation > 0.34) {
    required.add("tool_creation");
  }
  if (required.size === 0 && scores.existing_capability > 0.3) {
    required.add("file_system");
  }
  return Array.from(required);
}

function capabilityMatches(
  capability: CapabilityDescriptor,
  requirement: string,
  artifactTargets: ArtifactTarget[],
  actions: ActionKind[],
): boolean {
  if (capability.kind === requirement) {
    return true;
  }
  if (capability.tags.includes(requirement)) {
    return true;
  }
  return (
    artifactTargets.some((target) => capability.inputKinds.includes(target.kind)) &&
    actions.some((action) => capability.actions.includes(action))
  );
}

function deriveCapabilityGap(
  signals: EvidenceSignal[],
  sufficiency: CapabilitySufficiency,
  toolCreationScore: number,
): CapabilityGap {
  const specialized = signals.find((signal) => signal.id === "toolability.repeatable.specialized");
  const explicitTool = signals.find((signal) => signal.id === "intent.tool.creation");
  const hasMissingCapability = sufficiency.status === "insufficient" || sufficiency.status === "partial";
  const exists = hasMissingCapability && (toolCreationScore > 0.28 || Boolean(specialized));
  const gapType = specialized ? "parser" : explicitTool ? "adapter" : exists ? "unknown" : "none";

  return {
    exists,
    gapType,
    description: exists
      ? "The request appears to need a capability not covered by the current reusable capability set."
      : undefined,
    missingCapability: sufficiency.missingCapabilities[0],
    repeatabilityScore: clamp01((specialized?.strength ?? 0) * 0.7 + (explicitTool?.strength ?? 0) * 0.35),
    evidenceSignalIds: [specialized?.id, explicitTool?.id].filter(Boolean) as string[],
  };
}

function deriveAmbiguityScore(
  signals: EvidenceSignal[],
  artifactTargets: ArtifactTarget[],
  actionTargets: { action: ActionKind }[],
  context: RequestContext,
  riskFlags: RiskFlag[],
): number {
  let score = 0.15;
  if (signals.some((signal) => signal.id === "ambiguity.vague.object")) {
    score += 0.48;
  }
  if (artifactTargets.length === 0 && !context.activeFilePath && !context.projectOpen) {
    score += 0.22;
  }
  if (actionTargets.length === 0) {
    score += 0.18;
  }
  if (riskFlags.some((risk) => risk.severity === "high")) {
    score += 0.22;
  }
  if (context.projectOpen || context.activeFilePath || context.hasSelection) {
    score -= 0.18;
  }
  return clamp01(score);
}

function deriveExecutionReadiness(
  ambiguityScore: number,
  artifactTargets: ArtifactTarget[],
  actionTargets: { action: ActionKind }[],
  riskFlags: RiskFlag[],
  context: RequestContext,
  scores: ScoreMap,
): RequestAnalysisResult["executionReadiness"] {
  const blockers: string[] = [];
  const missingInputs: string[] = [];
  const highRisk = riskFlags.some((risk) => risk.severity === "high" && risk.requiresConfirmation);

  if (highRisk) {
    blockers.push("High-risk operation requires confirmation before execution.");
  }
  if (scores.code_edit > 0.38 && !context.projectOpen && artifactTargets.length === 0) {
    missingInputs.push("No open project, active file, or explicit file target for code edit.");
  }
  if (artifactTargets.length === 0 && actionTargets.length === 0) {
    missingInputs.push("No concrete operation target was identified.");
  }

  let score =
    0.4 +
    Math.max(scores.code_edit, scores.existing_capability, scores.command_execution) * 0.45 -
    ambiguityScore * 0.35;
  if (context.projectOpen || context.activeFilePath || context.hasSelection) {
    score += 0.16;
  }
  if (highRisk) {
    score -= 0.4;
  }
  score = clamp01(score);

  const status =
    blockers.length > 0
      ? "blocked"
      : missingInputs.length > 0 && ambiguityScore > 0.68
        ? "needs_clarification"
        : score >= 0.72
          ? "ready"
          : score >= 0.48
            ? "best_effort"
            : "needs_clarification";

  return {
    status,
    score,
    missingInputs,
    blockers,
    bestEffortPossible: status === "ready" || status === "best_effort",
  };
}

function deriveReuseLikelihood(sufficiency: CapabilitySufficiency, scores: ScoreMap): number {
  return clamp01(
    sufficiency.score * 0.6 +
      Math.max(scores.existing_capability, scores.artifact_read, scores.command_execution) * 0.4,
  );
}

function deriveToolCreationSuitability(
  signals: EvidenceSignal[],
  gap: CapabilityGap,
  sufficiency: CapabilitySufficiency,
  scores: ScoreMap,
  riskFlags: RiskFlag[],
): ToolCreationSuitability {
  const reasons: string[] = [];
  const rejectionReasons: string[] = [];
  const repeatable = signals.some((signal) => signal.id === "toolability.repeatable.specialized");
  const explicit = signals.some((signal) => signal.id === "intent.tool.creation");
  let score = scores.dynamic_tool_creation * 0.4 + gap.repeatabilityScore * 0.4;

  if (gap.exists) {
    score += 0.16;
    reasons.push("A capability gap is present after checking existing capability coverage.");
  } else {
    rejectionReasons.push("No explicit capability gap was confirmed.");
  }
  if (repeatable) {
    score += 0.18;
    reasons.push("The request describes repeatable or specialized processing.");
  }
  if (explicit) {
    score += 0.12;
    reasons.push("The user explicitly mentioned creating a tool or reusable capability.");
  }
  if (sufficiency.status === "sufficient") {
    score -= 0.35;
    rejectionReasons.push("Existing capabilities appear sufficient.");
  }
  if (scores.code_edit > 0.58) {
    score -= 0.28;
    rejectionReasons.push("Direct code edit is a stronger primary path.");
  }
  if (riskFlags.some((risk) => risk.severity === "high")) {
    score -= 0.22;
    rejectionReasons.push("High-risk operation should not auto-create tools.");
  }

  score = clamp01(score);
  return {
    score,
    expectedReusability: score >= 0.72 ? "high" : score >= 0.5 ? "medium" : score >= 0.3 ? "low" : "none",
    expectedLifetime: score >= 0.72 ? "project" : score >= 0.5 ? "session" : score >= 0.3 ? "one_time" : "none",
    reasons,
    rejectionReasons,
  };
}

function pickPrimaryIntent(scores: ScoreMap, readiness: RequestAnalysisResult["executionReadiness"]): IntentKind {
  if (readiness.status === "blocked" && scores.clarification > 0.4) {
    return "clarification";
  }
  const ranked = Object.entries(scores)
    .filter(([intent]) => intent !== "unknown" && intent !== "clarification")
    .sort((a, b) => b[1] - a[1]);
  const [intent, score] = ranked[0] ?? ["unknown", 0];
  return score > 0.22 ? (intent as IntentKind) : "unknown";
}

function pickSecondaryIntents(scores: ScoreMap, primary: IntentKind): IntentKind[] {
  return Object.entries(scores)
    .filter(([intent, score]) => intent !== primary && intent !== "unknown" && score >= 0.2)
    .sort((a, b) => b[1] - a[1])
    .slice(0, 4)
    .map(([intent]) => intent as IntentKind);
}

function buildTaskCandidates(scores: ScoreMap, signals: EvidenceSignal[]): TaskCandidate[] {
  const candidateMap: Array<[IntentKind, FlowKind, number, string]> = [
    ["code_edit", "code_edit", scores.code_edit, "Executable code or file mutation path."],
    [
      "existing_capability",
      "existing_capability",
      Math.max(scores.existing_capability, scores.artifact_read, scores.command_execution),
      "Reuse existing tools or capabilities.",
    ],
    ["discussion", "discussion", Math.max(scores.discussion, scores.planning_design), "Explicit discussion path."],
    ["dynamic_tool_creation", "dynamic_tool_creation", scores.dynamic_tool_creation, "Reusable capability creation path."],
    ["clarification", "clarification", scores.clarification, "Clarification path for ambiguity or risk."],
  ];

  return candidateMap
    .filter(([, , confidence]) => confidence >= 0.18)
    .sort((a, b) => b[2] - a[2])
    .map(([intent, flow, confidence, rationale]) => ({
      intent,
      flow,
      confidence: clamp01(confidence),
      rationale,
      evidenceSignalIds: signals.map((signal) => signal.id),
    }));
}

function buildRecommendedFlowCandidates(
  scores: ScoreMap,
  readiness: RequestAnalysisResult["executionReadiness"],
  sufficiency: CapabilitySufficiency,
  toolCreation: ToolCreationSuitability,
  ambiguityScore: number,
): RecommendedFlowCandidate[] {
  const candidates: RecommendedFlowCandidate[] = [
    {
      flow: "code_edit",
      score: clamp01(scores.code_edit + (readiness.bestEffortPossible ? 0.14 : -0.18)),
      reasons: ["Code edit is preferred when executable mutation signals are present."],
      blockers: readiness.blockers,
    },
    {
      flow: "existing_capability",
      score: clamp01(
        Math.max(scores.existing_capability, scores.artifact_read, scores.command_execution) +
          sufficiency.score * 0.18,
      ),
      reasons: ["Existing capabilities are preferred for read/search/extract/run tasks."],
      blockers: sufficiency.status === "insufficient" ? sufficiency.reasons : [],
    },
    {
      flow: "discussion",
      score: clamp01(Math.max(scores.discussion, scores.planning_design)),
      reasons: ["Discussion is appropriate when explicitly requested."],
      blockers: [],
    },
    {
      flow: "clarification",
      score: clamp01(scores.clarification + ambiguityScore * 0.54),
      reasons: ["Clarification is used only for critical ambiguity, blockers, or high risk."],
      blockers: [],
    },
    {
      flow: "dynamic_tool_creation",
      score: toolCreation.score,
      reasons: toolCreation.reasons,
      blockers: toolCreation.rejectionReasons,
    },
  ];

  return candidates.sort((a, b) => b.score - a.score);
}

function deriveOverallConfidence(
  scores: ScoreMap,
  ambiguityScore: number,
  signals: EvidenceSignal[],
  sufficiency: CapabilitySufficiency,
): number {
  const topScore = Math.max(...Object.values(scores));
  const signalStrength =
    signals.length === 0
      ? 0.18
      : signals.reduce((sum, signal) => sum + signal.strength, 0) / signals.length;
  return clamp01(topScore * 0.52 + signalStrength * 0.3 + sufficiency.score * 0.18 - ambiguityScore * 0.2);
}

function unique(values: string[]): string[] {
  return Array.from(new Set(values));
}

function clamp01(value: number): number {
  if (Number.isNaN(value)) {
    return 0;
  }
  return Math.max(0, Math.min(1, value));
}
