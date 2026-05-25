import { t } from "./i18n";
import type { PlanCardView } from "./types";

export function planStatusLabel(status: PlanCardView["status"]) {
  switch (status) {
    case "draft":
      return t("planStatusDraft");
    case "awaiting_approval":
      return t("planStatusAwaitingApproval");
    case "approved":
      return t("planStatusApproved");
    case "running":
      return t("planStatusRunning");
    case "done":
      return t("planStatusDone");
    case "blocked":
      return t("planStatusBlocked");
    case "rejected":
      return t("planStatusRejected");
    case "cancelled":
      return t("planStatusCancelled");
    case "superseded":
      return t("planStatusSuperseded");
    case "failed":
      return t("planStatusFailed");
    default:
      return t("planning");
  }
}

export function planStepMeta(step: PlanCardView["steps"][number]) {
  return [
    step.kind ? planStepKindLabel(step.kind) : undefined,
    step.risk ? planStepRiskLabel(step.risk) : undefined,
    step.checkpoint_policy ? planCheckpointPolicyLabel(step.checkpoint_policy) : undefined,
    step.status ? planStepStatusLabel(step.status) : undefined,
  ]
    .filter(Boolean)
    .join(" / ");
}

export function planStepKindLabel(
  kind: NonNullable<PlanCardView["steps"][number]["kind"]>,
) {
  switch (kind) {
    case "clarify":
      return t("planStepKindClarify");
    case "inspect":
      return t("planStepKindInspect");
    case "plan":
      return t("planStepKindPlan");
    case "modify":
      return t("planStepKindModify");
    case "command":
      return t("planStepKindCommand");
    case "verify":
      return t("planStepKindVerify");
    case "report":
      return t("planStepKindReport");
    case "other":
      return t("planStepKindOther");
  }
}

export function planStepRiskLabel(
  risk: NonNullable<PlanCardView["steps"][number]["risk"]>,
) {
  switch (risk) {
    case "low":
      return t("planStepRiskLow");
    case "medium":
      return t("planStepRiskMedium");
    case "high":
      return t("planStepRiskHigh");
    case "unknown":
      return t("planStepRiskUnknown");
  }
}

export function planCheckpointPolicyLabel(
  policy: NonNullable<PlanCardView["steps"][number]["checkpoint_policy"]>,
) {
  switch (policy) {
    case "inherit":
      return t("planStepCheckpointInherit");
    case "required_before":
      return t("planStepCheckpointRequiredBefore");
    case "optional":
      return t("planStepCheckpointOptional");
    case "not_needed":
      return t("planStepCheckpointNotNeeded");
  }
}

export function planStepStatusLabel(status: PlanCardView["steps"][number]["status"]) {
  switch (status) {
    case "pending":
      return t("planStepStatusPending");
    case "running":
      return t("planStepStatusRunning");
    case "done":
      return t("planStepStatusDone");
    case "blocked":
      return t("planStepStatusBlocked");
    case "skipped":
      return t("planStepStatusSkipped");
    case "superseded":
      return t("planStepStatusSuperseded");
    case "cancelled":
      return t("planStepStatusCancelled");
    case "failed":
      return t("planStepStatusFailed");
  }
}

export function planToolGroupLabel(group: string) {
  switch (group) {
    case "file_read":
      return t("planToolGroupFileRead");
    case "search":
      return t("planToolGroupSearch");
    case "file_write":
      return t("planToolGroupFileWrite");
    case "command":
      return t("planToolGroupCommand");
    case "git":
      return t("planToolGroupGit");
    case "plugin":
      return t("planToolGroupPlugin");
    default:
      return group;
  }
}
