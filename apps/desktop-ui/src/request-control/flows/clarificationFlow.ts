import type { FlowContract, FlowPlan } from "./contracts";
import type { DecisionResult, RequestAnalysisResult, RequestContext } from "../types/schemas";

export class ClarificationFlow implements FlowContract {
  readonly kind = "clarification" as const;

  buildPlan(
    analysis: RequestAnalysisResult,
    _decision: DecisionResult,
    _context: RequestContext,
  ): FlowPlan {
    const blockers = [
      ...analysis.executionReadiness.blockers,
      ...analysis.executionReadiness.missingInputs,
    ];
    return {
      title: "Clarification Flow",
      objective: "Ask only for the missing information required to execute reliably.",
      steps: [
        {
          id: "clarification.blocker",
          label: "Name the blocker",
          description: blockers[0] ?? "The request lacks a reliable execution target.",
          requiredCapabilityIds: [],
        },
        {
          id: "clarification.question",
          label: "Ask focused question",
          description: "Ask the minimum question needed to unblock execution; avoid broad consulting.",
          requiredCapabilityIds: [],
        },
      ],
      handoff: "Ask a narrow clarification question, then resume execution-first routing.",
    };
  }
}

