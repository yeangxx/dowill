import { Check } from "lucide-react";
import { t } from "../../i18n";
import type { AgentRunView, TaskPlan } from "../../types";

export function TaskProgress({
  runView,
  verification,
  plan,
}: {
  runView: AgentRunView;
  verification: AgentRunView["verification"];
  plan?: TaskPlan;
}) {
  const stages = [
    {
      label: t("planning"),
      state: plan
        ? "done"
        : runView.status === "planning"
          ? "active"
          : "pending",
    },
    { label: t("implementation"), state: implementationStage(runView.status) },
    { label: t("testing"), state: verificationStage(verification?.status) },
    {
      label: t("done"),
      state: runView.status === "complete" ? "done" : "pending",
    },
  ];
  return (
    <div className="progress-rail">
      {stages.map((stage, i) => (
        <div
          key={stage.label}
          className={`progress-step ${stage.state}`}
        >
          <span className="progress-dot" aria-hidden="true">
            {stage.state === "done" ? <Check size={11} /> : null}
          </span>
          <strong>{stage.label}</strong>
          <small>{stage.state === "pending" ? t("pending") : stage.state}</small>
          {i < stages.length - 1 ? <span className="progress-connector" /> : null}
        </div>
      ))}
    </div>
  );
}

function implementationStage(status: string) {
  if (status === "complete") return "done";
  if (["running", "blocked", "failed", "cancelled"].includes(status))
    return "active";
  return "pending";
}

function verificationStage(status?: string) {
  if (status === "passed") return "done";
  if (status === "failed") return "active";
  return "pending";
}
