import type { SystemPolicy } from "./systemPolicy";
import type {
  RequestAnalysisResult,
  RequestContext,
  ToolCreationDecision,
} from "../types/schemas";
import { toolCreationDecisionSchema } from "../types/schemas";

export class ToolCreationDecisionPolicy {
  evaluate(
    analysis: RequestAnalysisResult,
    context: RequestContext,
    policy: SystemPolicy,
  ): ToolCreationDecision {
    const creationJustification: string[] = [];
    const rejectionReasons: string[] = [];
    const existingAlternatives = [
      ...analysis.capabilitySufficiency.matchedCapabilities,
      ...context.existingTools.map((tool) => tool.name),
    ].filter(Boolean);

    if (!policy.dynamicToolCreation.enabled || !context.dynamicToolCreation.enabled) {
      rejectionReasons.push("Dynamic tool creation is disabled by system or context policy.");
    }

    if (context.backendPreview) {
      if (!context.backendPreview.allowDynamicTool) {
        rejectionReasons.push("Backend task contract disallows dynamic tool creation.");
      } else if (!context.backendPreview.dynamicToolEligible) {
        rejectionReasons.push("Backend runtime preview did not mark dynamic tools eligible.");
      }
    }

    if (!analysis.capabilityGap.exists) {
      rejectionReasons.push("No explicit capability gap is present.");
    } else {
      creationJustification.push(
        analysis.capabilityGap.description ??
          "A capability gap remains after current capability analysis.",
      );
    }

    if (analysis.taskCandidates.some((candidate) => candidate.flow === "code_edit" && candidate.confidence >= 0.55)) {
      rejectionReasons.push("Code edit is viable and must take priority over tool creation.");
    }

    if (analysis.reuseLikelihood >= 0.62 && analysis.capabilitySufficiency.status !== "insufficient") {
      rejectionReasons.push("Existing capabilities are likely sufficient or partially reusable.");
    }

    if (analysis.toolCreationSuitability.score >= policy.dynamicToolCreation.threshold) {
      creationJustification.push("Tool creation suitability passed the configured threshold.");
    } else {
      rejectionReasons.push("Tool creation suitability did not pass the configured threshold.");
    }

    if (analysis.toolCreationSuitability.expectedReusability === "none") {
      rejectionReasons.push("The task does not look reusable enough to justify a tool.");
    }

    if (analysis.riskFlags.some((risk) => risk.severity === "high")) {
      rejectionReasons.push("High-risk requests cannot auto-enter tool creation.");
    }

    const riskAssessment = assessRisk(analysis);
    if (!riskAllowed(riskAssessment.level, policy.dynamicToolCreation.maxRisk)) {
      rejectionReasons.push(`Tool creation risk ${riskAssessment.level} exceeds policy limit.`);
    }

    const triggerThresholdPassed =
      analysis.toolCreationSuitability.score >= policy.dynamicToolCreation.threshold &&
      analysis.capabilityGap.exists &&
      riskAllowed(riskAssessment.level, policy.dynamicToolCreation.maxRisk);

    const shouldCreateTool =
      triggerThresholdPassed &&
      rejectionReasons.length === 0 &&
      analysis.capabilitySufficiency.status === "insufficient";

    return toolCreationDecisionSchema.parse({
      shouldCreateTool,
      capabilityGapType: analysis.capabilityGap.gapType,
      creationJustification,
      expectedReusability: analysis.toolCreationSuitability.expectedReusability,
      expectedLifetime: analysis.toolCreationSuitability.expectedLifetime,
      existingAlternatives,
      triggerThresholdPassed,
      riskAssessment,
      rejectionReasons,
      score: analysis.toolCreationSuitability.score,
    });
  }
}

function assessRisk(
  analysis: RequestAnalysisResult,
): ToolCreationDecision["riskAssessment"] {
  if (analysis.riskFlags.some((risk) => risk.severity === "high")) {
    return {
      level: "high",
      reasons: analysis.riskFlags.map((risk) => risk.reason),
      mitigations: ["Require explicit user confirmation and validation before registration."],
    };
  }
  if (
    analysis.riskFlags.some((risk) => risk.severity === "medium") ||
    analysis.toolCreationSuitability.expectedLifetime === "long_lived" ||
    analysis.toolCreationSuitability.expectedLifetime === "project"
  ) {
    return {
      level: "medium",
      reasons: ["Tool may persist beyond the current request or touch sensitive inputs."],
      mitigations: ["Require manifest validation and prefer temporary registration first."],
    };
  }
  return {
    level: "low",
    reasons: ["Tool scope appears narrow and validation-gated."],
    mitigations: ["Run generated tool validation before invocation."],
  };
}

function riskAllowed(
  current: "low" | "medium" | "high",
  max: "low" | "medium" | "high",
): boolean {
  const order = { low: 0, medium: 1, high: 2 };
  return order[current] <= order[max];
}
