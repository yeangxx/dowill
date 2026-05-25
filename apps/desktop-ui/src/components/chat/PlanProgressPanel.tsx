import { ChevronLeft, ChevronRight } from "lucide-react";
import { t } from "../../i18n";
import { planCardCanApprove } from "../../planCardState";
import {
  planStatusLabel,
  planStepStatusLabel,
} from "../../planCardPresentation";
import type { PlanActionRef, PlanCardView } from "../../types";
import { Button, IconButton } from "../ui";

export function PlanProgressPanel({
  planCard,
  collapsed,
  onToggleCollapsed,
  busy,
  runInProgress,
  onApprovePlan,
}: {
  planCard: PlanCardView;
  collapsed: boolean;
  onToggleCollapsed: () => void;
  busy: boolean;
  runInProgress: boolean;
  onApprovePlan?: (planRef: PlanActionRef) => void;
}) {
  const canApprove = planCardCanApprove(planCard);
  const approveActionRef = canApprove ? planCard.actionRef : undefined;
  if (collapsed) {
    return (
      <aside
        className="plan-progress-panel plan-progress-panel-collapsed"
        aria-label={t("taskProgress")}
      >
        <IconButton
          type="button"
          size="sm"
          className="plan-progress-toggle"
          aria-label={t("expandPlanProgress")}
          title={t("expandPlanProgress")}
          onClick={onToggleCollapsed}
        >
          <ChevronRight size={14} aria-hidden="true" />
        </IconButton>
        {planCard.steps.length > 0 ? (
          <ol className="plan-progress-rail">
            {planCard.steps.map((step, index) => (
              <li key={step.step_id ?? step.id}>
                <IconButton
                  type="button"
                  size="sm"
                  className={`plan-progress-rail-step ${step.status}`}
                  aria-label={`${index + 1}. ${step.title} (${planStepStatusLabel(step.status)})`}
                  title={`${index + 1}. ${step.title} (${planStepStatusLabel(step.status)})`}
                  onClick={onToggleCollapsed}
                >
                  <span className="plan-progress-rail-dot" aria-hidden="true" />
                </IconButton>
              </li>
            ))}
          </ol>
        ) : null}
      </aside>
    );
  }

  return (
    <aside className="plan-progress-panel" aria-label={t("taskProgress")}>
      <div className="plan-progress-header">
        <strong>{t("taskProgress")}</strong>
        <div className="plan-progress-header-actions">
          {planCard.status ? <span>{planStatusLabel(planCard.status)}</span> : null}
          <IconButton
            type="button"
            size="sm"
            className="plan-progress-toggle"
            aria-label={t("collapsePlanProgress")}
            title={t("collapsePlanProgress")}
            onClick={onToggleCollapsed}
          >
            <ChevronLeft size={14} aria-hidden="true" />
          </IconButton>
        </div>
      </div>
      <div className="plan-progress-goal">
        <span>{t("planGoal")}</span>
        <strong>{planCard.goal}</strong>
        {planCard.summary ? <small>{planCard.summary}</small> : null}
      </div>
      {planCard.steps.length > 0 ? (
        <ol className="plan-progress-steps">
          {planCard.steps.map((step) => (
            <li
              key={step.step_id ?? step.id}
              className={`plan-progress-step ${step.status}`}
            >
              <span className="plan-progress-step-dot" aria-hidden="true" />
              <span>{step.title}</span>
            </li>
          ))}
        </ol>
      ) : null}
      {approveActionRef ? (
        <div className="inline-plan-actions">
          <Button
            type="button"
            variant="primary"
            disabled={busy || runInProgress}
            onClick={() => onApprovePlan?.(approveActionRef)}
          >
            {t("approvePlan")}
          </Button>
        </div>
      ) : null}
      {planCard.staleReason ? (
        <p className="plan-progress-stale">{planCard.staleReason}</p>
      ) : null}
    </aside>
  );
}
