import { t } from "../../../i18n";
import type { AgentRunView, TaskPlan } from "../../../types";

export interface RunSummaryViewState {
  detail: string;
  title: string;
  eyebrow: string;
  statusLabel: string;
}

export function selectRunSummaryViewState(
  runView: AgentRunView,
  plan?: TaskPlan,
): RunSummaryViewState {
  return {
    detail: runOverviewDetail(runView, plan),
    title: runSummaryTitle(runView, plan),
    eyebrow: runSummaryEyebrow(runView),
    statusLabel: runSummaryStatusLabel(runView),
  };
}

function runOverviewDetail(runView: AgentRunView, plan?: TaskPlan) {
  if (plan?.goal) return plan.goal;
  switch (runView.status) {
    case "failed":
      return t("agentNeedsAttention");
    case "cancelled":
      return t("agentStopped");
    case "complete":
      return t("agentComplete");
    default:
      return t("noMessages");
  }
}

function runSummaryTitle(
  runView: AgentRunView,
  plan: TaskPlan | undefined,
) {
  if (runView.status === "complete") return runView.title || t("agentComplete");
  if (runView.status === "failed") return runView.title || t("agentNeedsAttention");
  if (runView.status === "cancelled") return runView.title || t("agentStopped");
  if (plan?.goal) return plan.goal;
  return runView.title || t("agentWorking");
}

function runSummaryEyebrow(runView: AgentRunView) {
  switch (runView.status) {
    case "complete":
      return t("agentComplete");
    case "failed":
      return t("agentNeedsAttention");
    case "cancelled":
      return t("agentStopped");
    case "blocked":
      return t("activityWaitingPermission");
    case "planning":
    case "running":
      return t("agentWorking");
    default:
      return t("agentReady");
  }
}

function runSummaryStatusLabel(runView: AgentRunView) {
  switch (runView.status) {
    case "complete":
      return t("done");
    case "failed":
      return t("failed");
    case "cancelled":
      return t("agentStopped");
    case "blocked":
      return t("blocked");
    case "planning":
    case "running":
      return t("running");
    default:
      return t("idle");
  }
}
