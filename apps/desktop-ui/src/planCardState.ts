import type { PlanCardView } from "./types";

export function planCardCanApprove(
  planCard: PlanCardView | undefined,
): planCard is PlanCardView & { actionRef: NonNullable<PlanCardView["actionRef"]> } {
  const canStartPlan = Boolean(
    planCard &&
      ((planCard.approvalRequired && planCard.status === "awaiting_approval") ||
        planCard.status === "approved"),
  );
  return Boolean(
    planCard?.actionable &&
      canStartPlan &&
      planCard.actionRef?.sessionId &&
      planCard.actionRef?.runId &&
      planCard.actionRef.planId &&
      planCard.actionRef.revision != null,
  );
}

export function planCardCanSubmitClarification(
  planCard: PlanCardView | undefined,
): planCard is PlanCardView & { actionRef: NonNullable<PlanCardView["actionRef"]> } {
  return Boolean(
    planCard?.actionable &&
      !planCardStatusIsTerminal(planCard.status) &&
      planCard.clarification?.id &&
      planCard.actionRef?.sessionId &&
      planCard.actionRef?.runId &&
      planCard.actionRef.planId &&
      planCard.actionRef.revision != null &&
      (!planCard.actionRef.clarificationId ||
        planCard.actionRef.clarificationId === planCard.clarification.id),
  );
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
