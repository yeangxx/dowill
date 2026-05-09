import { DEFAULT_SYSTEM_POLICY, mergeSystemPolicy, type SystemPolicy } from "../policies/systemPolicy";
import { ToolCreationDecisionPolicy } from "../policies/toolCreationDecisionPolicy";
import type {
  DecisionResult,
  FlowKind,
  RequestAnalysisResult,
  RequestContext,
} from "../types/schemas";
import { decisionResultSchema, requestContextSchema } from "../types/schemas";

type FlowScores = Record<FlowKind, number>;

export class DecisionEngine {
  constructor(
    private readonly toolPolicy = new ToolCreationDecisionPolicy(),
    private readonly defaultPolicy: SystemPolicy = DEFAULT_SYSTEM_POLICY,
  ) {}

  decide(
    analysis: RequestAnalysisResult,
    contextInput: Partial<RequestContext> = {},
    policyInput: Partial<SystemPolicy> = {},
  ): DecisionResult {
    const context = requestContextSchema.parse(contextInput);
    const policy = mergeSystemPolicy({ ...this.defaultPolicy, ...policyInput });
    const toolDecision = this.toolPolicy.evaluate(analysis, context, policy);
    const scores = this.scoreFlows(analysis, context, policy, toolDecision.shouldCreateTool);
    const vetoes = this.collectVetoes(analysis, context, toolDecision);
    const selectedFlow = this.selectFlow(scores, vetoes, analysis);
    const selectedReasons = this.selectedReasons(selectedFlow, analysis, toolDecision);
    const rejectedAlternatives = this.rejectedAlternatives(selectedFlow, scores, vetoes);

    return decisionResultSchema.parse({
      selectedFlow,
      shouldExecuteDirectly: selectedFlow === "code_edit" && analysis.executionReadiness.bestEffortPossible,
      shouldReuseExistingCapability: selectedFlow === "existing_capability",
      requiresClarification: selectedFlow === "clarification",
      shouldCreateTool: selectedFlow === "dynamic_tool_creation",
      confidence: clamp01(scores[selectedFlow] * 0.72 + analysis.confidence * 0.28),
      toolCreationDecision: toolDecision,
      audit: {
        selectedReasons,
        rejectedAlternatives,
        vetoes,
        scores,
        fallbackReasons:
          selectedFlow === "clarification"
            ? [
                ...analysis.executionReadiness.missingInputs,
                ...analysis.executionReadiness.blockers,
              ]
            : [],
      },
    });
  }

  private scoreFlows(
    analysis: RequestAnalysisResult,
    context: RequestContext,
    policy: SystemPolicy,
    canCreateTool: boolean,
  ): FlowScores {
    const candidateScore = (flow: FlowKind): number =>
      analysis.recommendedFlowCandidates.find((candidate) => candidate.flow === flow)?.score ?? 0;

    const codeEditBase = candidateScore("code_edit");
    const existingBase = candidateScore("existing_capability");
    const discussionBase = candidateScore("discussion");
    const clarificationBase = candidateScore("clarification");
    const toolBase = candidateScore("dynamic_tool_creation");

    const scores: FlowScores = {
      code_edit: codeEditBase,
      existing_capability: existingBase,
      discussion: discussionBase,
      clarification: clarificationBase,
      dynamic_tool_creation: canCreateTool ? toolBase : toolBase * 0.35,
    };

    if (policy.executionFirst && analysis.executionReadiness.bestEffortPossible) {
      scores.code_edit += 0.14;
      scores.existing_capability += 0.1;
    }
    if (policy.preferCodeEdit) {
      scores.code_edit += 0.12;
    }
    if (policy.preferExistingCapabilities) {
      scores.existing_capability += 0.08;
    }
    if (
      policy.discussionRequiresExplicitSignal &&
      analysis.userExpectation.mode !== "discuss_first" &&
      analysis.primaryIntent !== "discussion" &&
      analysis.primaryIntent !== "planning_design"
    ) {
      scores.discussion *= 0.42;
    }
    if (analysis.executionReadiness.status === "blocked") {
      scores.clarification += 0.45;
    }
    if (
      analysis.executionReadiness.status === "needs_clarification" &&
      analysis.ambiguityScore >= policy.clarificationThreshold
    ) {
      scores.clarification += 0.28;
    }
    if (analysis.capabilitySufficiency.status === "sufficient") {
      scores.dynamic_tool_creation *= 0.22;
    }
    if (analysis.reuseLikelihood >= 0.7) {
      scores.existing_capability += 0.12;
      scores.dynamic_tool_creation *= 0.38;
    }
    if (analysis.capabilityGap.exists && canCreateTool) {
      scores.dynamic_tool_creation += 0.2;
    }
    if (context.backendPreview) {
      if (
        context.backendPreview.primaryGoal === "extend" &&
        context.backendPreview.capabilityGap
      ) {
        scores.existing_capability += context.backendPreview.needsWebResearch ? 0.32 : 0.22;
        scores.discussion *= 0.35;
      }
      scores.dynamic_tool_creation = context.backendPreview.dynamicToolEligible
        ? scores.dynamic_tool_creation
        : 0;
      if (context.backendPreview.primaryGoal === "modify") {
        scores.code_edit += 0.18;
      }
      if (
        context.backendPreview.primaryGoal === "understand" ||
        context.backendPreview.primaryGoal === "answer"
      ) {
        scores.discussion += 0.1;
      }
    }

    return {
      code_edit: clamp01(scores.code_edit),
      existing_capability: clamp01(scores.existing_capability),
      discussion: clamp01(scores.discussion),
      clarification: clamp01(scores.clarification),
      dynamic_tool_creation: clamp01(scores.dynamic_tool_creation),
    };
  }

  private collectVetoes(
    analysis: RequestAnalysisResult,
    context: RequestContext,
    toolDecision: { shouldCreateTool: boolean; rejectionReasons: string[] },
  ): DecisionResult["audit"]["vetoes"] {
    const vetoes: DecisionResult["audit"]["vetoes"] = [];

    if (analysis.executionReadiness.status === "blocked") {
      vetoes.push({ flow: "code_edit", reason: "Execution is blocked by risk or missing confirmation." });
      vetoes.push({ flow: "existing_capability", reason: "Execution is blocked by risk or missing confirmation." });
    }

    if (
      analysis.executionReadiness.status === "needs_clarification" &&
      analysis.ambiguityScore >= 0.72 &&
      !analysis.executionReadiness.bestEffortPossible
    ) {
      vetoes.push({ flow: "code_edit", reason: "Critical ambiguity prevents reliable code edit." });
    }

    if (!toolDecision.shouldCreateTool) {
      vetoes.push({
        flow: "dynamic_tool_creation",
        reason: toolDecision.rejectionReasons[0] ?? "Tool creation threshold was not met.",
      });
    }

    if (context.backendPreview && !context.backendPreview.dynamicToolEligible) {
      vetoes.push({
        flow: "dynamic_tool_creation",
        reason: context.backendPreview.allowDynamicTool
          ? "Backend runtime preview did not find an eligible dynamic tool path."
          : "Backend task contract disallows dynamic tool creation for this request.",
      });
    }

    if (
      context.backendPreview?.primaryGoal === "extend" &&
      context.backendPreview.capabilityGap
    ) {
      vetoes.push({
        flow: "discussion",
        reason: context.backendPreview.dynamicToolConfigDisabled
          ? "Backend detected a capability gap, but dynamic creation is disabled; use research/draft cold path."
          : "Backend detected a capability gap; do not replace execution with a generic proposal.",
      });
    }

    if (
      analysis.userExpectation.mode !== "discuss_first" &&
      analysis.userExpectation.mode !== "compare_options" &&
      analysis.primaryIntent !== "discussion" &&
      analysis.primaryIntent !== "planning_design"
    ) {
      vetoes.push({
        flow: "discussion",
        reason: "Discussion was not explicitly requested and must not preempt execution.",
      });
    }

    return vetoes;
  }

  private selectFlow(
    scores: FlowScores,
    vetoes: DecisionResult["audit"]["vetoes"],
    analysis: RequestAnalysisResult,
  ): FlowKind {
    const vetoed = new Set(vetoes.map((veto) => veto.flow));

    if (
      analysis.executionReadiness.status === "blocked" ||
      (analysis.executionReadiness.status === "needs_clarification" &&
        analysis.ambiguityScore >= 0.72 &&
        scores.clarification >= scores.code_edit)
    ) {
      return "clarification";
    }

    const ordered: FlowKind[] = [
      "code_edit",
      "existing_capability",
      "dynamic_tool_creation",
      "discussion",
      "clarification",
    ];

    return ordered
      .filter((flow) => !vetoed.has(flow))
      .sort((a, b) => scores[b] - scores[a])[0] ?? "clarification";
  }

  private selectedReasons(
    selectedFlow: FlowKind,
    analysis: RequestAnalysisResult,
    toolDecision: { creationJustification: string[] },
  ): string[] {
    if (selectedFlow === "code_edit") {
      return [
        "Code edit is the product's primary path and has sufficient executable signal.",
        `Execution readiness is ${analysis.executionReadiness.status}.`,
      ];
    }
    if (selectedFlow === "existing_capability") {
      return [
        "Existing capabilities can satisfy the request without creating a new tool.",
        `Reuse likelihood is ${analysis.reuseLikelihood.toFixed(2)}.`,
      ];
    }
    if (selectedFlow === "dynamic_tool_creation") {
      return [
        "Direct code edit and existing capability reuse were not sufficient.",
        ...toolDecision.creationJustification,
      ];
    }
    if (selectedFlow === "discussion") {
      return ["The user explicitly requested discussion, design, review, or comparison."];
    }
    return [
      "Clarification is required before reliable execution.",
      ...analysis.executionReadiness.missingInputs,
      ...analysis.executionReadiness.blockers,
    ];
  }

  private rejectedAlternatives(
    selectedFlow: FlowKind,
    scores: FlowScores,
    vetoes: DecisionResult["audit"]["vetoes"],
  ): DecisionResult["audit"]["rejectedAlternatives"] {
    const flows: FlowKind[] = [
      "code_edit",
      "existing_capability",
      "discussion",
      "clarification",
      "dynamic_tool_creation",
    ];
    return flows
      .filter((flow) => flow !== selectedFlow)
      .map((flow) => ({
        flow,
        reasons: [
          `score=${scores[flow].toFixed(2)}`,
          ...vetoes.filter((veto) => veto.flow === flow).map((veto) => veto.reason),
        ],
      }));
  }
}

function clamp01(value: number): number {
  if (Number.isNaN(value)) {
    return 0;
  }
  return Math.max(0, Math.min(1, value));
}
