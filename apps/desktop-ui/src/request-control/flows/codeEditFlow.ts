import type { FlowContract, FlowPlan } from "./contracts";
import type { DecisionResult, RequestAnalysisResult, RequestContext } from "../types/schemas";

export class CodeEditFlow implements FlowContract {
  readonly kind = "code_edit" as const;

  buildPlan(
    analysis: RequestAnalysisResult,
    _decision: DecisionResult,
    context: RequestContext,
  ): FlowPlan {
    const targets = analysis.artifactTargets.map((target) => target.reference).slice(0, 3);
    return {
      title: "Code Edit Flow",
      objective: "Execute the requested code, file, bug-fix, or implementation task.",
      steps: [
        {
          id: "code-edit.context",
          label: "Collect implementation context",
          description: "Read the smallest relevant files, current selection, recent failures, and local tests.",
          requiredCapabilityIds: ["workspace.file_read"],
        },
        {
          id: "code-edit.apply",
          label: "Apply focused edits",
          description: "Modify files through the project mutation path while preserving unrelated changes.",
          requiredCapabilityIds: ["workspace.code_edit"],
        },
        {
          id: "code-edit.verify",
          label: "Verify the change",
          description: "Run narrow tests or checks that match the touched ownership area.",
          requiredCapabilityIds: ["workspace.command"],
        },
      ],
      handoff:
        targets.length > 0
          ? `Start execution against ${targets.join(", ")}.`
          : context.projectPath
            ? `Start execution in ${context.projectPath}.`
            : "Start execution with best-effort repository discovery.",
    };
  }
}

