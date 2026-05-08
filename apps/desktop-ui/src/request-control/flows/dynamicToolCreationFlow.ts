import type { FlowContract, FlowPlan } from "./contracts";
import type { DecisionResult, RequestAnalysisResult, RequestContext } from "../types/schemas";

export class DynamicToolCreationFlow implements FlowContract {
  readonly kind = "dynamic_tool_creation" as const;

  buildPlan(
    analysis: RequestAnalysisResult,
    decision: DecisionResult,
    _context: RequestContext,
  ): FlowPlan {
    return {
      title: "Dynamic Tool Creation Flow",
      objective: "Create a constrained tool only after code edit and existing capability reuse are rejected.",
      steps: [
        {
          id: "tool.gap.confirm",
          label: "Confirm capability gap",
          description: analysis.capabilityGap.description ?? "Confirm the missing capability and target domain.",
          requiredCapabilityIds: [],
        },
        {
          id: "tool.reuse.check",
          label: "Check reuse alternatives",
          description: `Reject tool creation if alternatives work: ${decision.toolCreationDecision.existingAlternatives.join(", ") || "none"}.`,
          requiredCapabilityIds: [],
        },
        {
          id: "tool.necessity",
          label: "Assess tool necessity",
          description: decision.toolCreationDecision.creationJustification.join(" ") || "Confirm creation is more reasonable than one-off execution.",
          requiredCapabilityIds: [],
        },
        {
          id: "tool.scope",
          label: "Define tool scope",
          description: "Constrain input schema, output schema, permissions, lifetime, and failure behavior.",
          requiredCapabilityIds: ["dynamic.tool_factory"],
        },
        {
          id: "tool.manifest",
          label: "Generate manifest and schema",
          description: "Create a validated manifest, command adapter, input schema, and result contract.",
          requiredCapabilityIds: ["dynamic.tool_factory"],
        },
        {
          id: "tool.validate",
          label: "Validate generated tool",
          description: "Run static validation and a narrow fixture before registration.",
          requiredCapabilityIds: ["dynamic.tool_factory"],
        },
        {
          id: "tool.register",
          label: "Register tool",
          description: "Register only after validation passes and policy allows the expected lifetime.",
          requiredCapabilityIds: ["dynamic.tool_factory"],
        },
        {
          id: "tool.invoke",
          label: "Invoke and hand off result",
          description: "Invoke the tool, capture structured output, and return to the main request flow.",
          requiredCapabilityIds: ["dynamic.tool_factory"],
        },
      ],
      handoff: "Generate, validate, register, invoke, and hand off the result through the dynamic tool boundary.",
    };
  }
}

