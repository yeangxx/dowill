import type { FlowContract, FlowPlan } from "./contracts";
import type { DecisionResult, RequestAnalysisResult, RequestContext } from "../types/schemas";

export class ExistingCapabilityFlow implements FlowContract {
  readonly kind = "existing_capability" as const;

  buildPlan(
    analysis: RequestAnalysisResult,
    _decision: DecisionResult,
    _context: RequestContext,
  ): FlowPlan {
    return {
      title: "Existing Capability Flow",
      objective: "Reuse already available tools and capabilities before considering any new tool.",
      steps: [
        {
          id: "capability.match",
          label: "Select matching capability",
          description: `Use matched capabilities: ${analysis.capabilitySufficiency.matchedCapabilities.join(", ") || "best available capability"}.`,
          requiredCapabilityIds: analysis.capabilitySufficiency.matchedCapabilities,
        },
        {
          id: "capability.invoke",
          label: "Invoke capability",
          description: "Read, search, extract, run, or summarize through the existing capability boundary.",
          requiredCapabilityIds: analysis.capabilitySufficiency.matchedCapabilities,
        },
        {
          id: "capability.handoff",
          label: "Return result",
          description: "Hand the capability result back to the main agent response or next execution step.",
          requiredCapabilityIds: [],
        },
      ],
      handoff: "Invoke the matched existing capability and continue without creating a tool.",
    };
  }
}

