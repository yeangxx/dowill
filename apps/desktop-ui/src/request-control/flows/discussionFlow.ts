import type { FlowContract, FlowPlan } from "./contracts";
import type { DecisionResult, RequestAnalysisResult, RequestContext } from "../types/schemas";

export class DiscussionFlow implements FlowContract {
  readonly kind = "discussion" as const;

  buildPlan(
    analysis: RequestAnalysisResult,
    _decision: DecisionResult,
    _context: RequestContext,
  ): FlowPlan {
    return {
      title: "Discussion Flow",
      objective: "Discuss, compare, design, or review only because the request explicitly asks for it.",
      steps: [
        {
          id: "discussion.scope",
          label: "Frame the decision",
          description: "State assumptions, constraints, and tradeoffs grounded in current context.",
          requiredCapabilityIds: [],
        },
        {
          id: "discussion.options",
          label: "Compare options",
          description: "Provide concise alternatives and a recommended direction.",
          requiredCapabilityIds: [],
        },
        {
          id: "discussion.next",
          label: "Prepare execution handoff",
          description: "Make the next executable step clear if the user approves implementation.",
          requiredCapabilityIds: [],
        },
      ],
      handoff: `Discuss because user expectation is ${analysis.userExpectation.mode}.`,
    };
  }
}

