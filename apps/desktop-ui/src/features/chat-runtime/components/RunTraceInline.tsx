import { t } from "../../../i18n";
import type {
  RunTraceStep,
  RunTraceStepKind,
  RunTraceStepStatus,
  RunTraceView,
} from "../domain/run-trace";
import { RunTraceDetails } from "./RunTraceDetails";

export interface RunTraceInlineProps {
  trace: RunTraceView;
  progressStreamingText?: string;
  onPermissionAction?: (
    requestId: string,
    allow: boolean,
    alwaysAllowSession: boolean,
  ) => void;
}

export function RunTraceInline({
  trace,
  progressStreamingText = "",
  onPermissionAction,
}: RunTraceInlineProps) {
  const hasRows =
    trace.steps.length > 0 ||
    trace.permissions.length > 0 ||
    Boolean(trace.finalStep);
  const hasDetails = hasRows || progressStreamingText.trim().length > 0;
  const open =
    trace.summary.status === "failed" ||
    trace.summary.status === "blocked" ||
    trace.summary.status === "cancelled";
  const summaryDetail = uniqueSummaryParts([
    trace.summary.detail,
    countText(trace.summary.count),
  ]).join(" - ");
  const stages = traceStages(trace, progressStreamingText).filter(
    (stage) => stage.status !== "idle",
  );

  return (
    <div
      className={`running-progress-inline running-progress-status-${trace.summary.status} ${trace.active ? "is-active" : ""}`}
    >
      {hasDetails ? (
        <details
          className="run-live-summary run-live-main-summary run-trace-summary"
          {...(open ? { open: true } : {})}
        >
          <summary className="running-progress-main">
            <span className="running-progress-copy">
              <span className="running-progress-title">{summaryTitle(trace)}</span>
              {summaryDetail ? (
                <span className="running-progress-detail">
                  {summaryDetail}
                </span>
              ) : null}
            </span>
            <span className="run-trace-stage-strip" aria-label={t("activityTimeline")}>
              {stages.map((stage) => (
                <span
                  key={stage.key}
                  className={`run-trace-stage run-trace-stage-${stage.status}`}
                >
                  {stage.label}
                </span>
              ))}
            </span>
          </summary>
          <RunTraceDetails
            trace={trace}
            progressStreamingText={progressStreamingText}
            onPermissionAction={onPermissionAction}
          />
        </details>
      ) : (
        <div className="running-progress-main running-progress-main-streaming">
          <span className="running-progress-copy">
            <span className="running-progress-title">{summaryTitle(trace)}</span>
          </span>
        </div>
      )}
    </div>
  );
}

type TraceStageKey =
  | "thinking"
  | "reading"
  | "editing"
  | "running"
  | "verifying"
  | "permission"
  | "complete";

function traceStages(trace: RunTraceView, progressStreamingText: string) {
  const steps = [
    ...trace.steps,
    ...trace.permissions,
    ...(trace.finalStep ? [trace.finalStep] : []),
  ];
  return stageDefinitions().map((stage) => ({
    ...stage,
    status: stageStatus(stage.key, stage.kinds, steps, trace, progressStreamingText),
  }));
}

function stageDefinitions(): Array<{
  key: TraceStageKey;
  label: string;
  kinds: RunTraceStepKind[];
}> {
  return [
    { key: "thinking", label: t("runTraceThinking"), kinds: ["thinking", "plan", "worker"] },
    { key: "reading", label: t("runTraceRead"), kinds: ["read", "search", "web"] },
    { key: "editing", label: t("runTraceEdit"), kinds: ["edit", "write", "checkpoint"] },
    { key: "running", label: t("runTraceCommand"), kinds: ["command"] },
    { key: "verifying", label: t("runTraceVerify"), kinds: ["verify"] },
    { key: "permission", label: t("runTracePermission"), kinds: ["permission"] },
    { key: "complete", label: t("complete"), kinds: ["final"] },
  ];
}

function stageStatus(
  key: TraceStageKey,
  kinds: RunTraceStepKind[],
  steps: RunTraceStep[],
  trace: RunTraceView,
  progressStreamingText: string,
): RunTraceStepStatus | "idle" {
  if (key === "thinking" && trace.active && progressStreamingText.trim()) {
    return "running";
  }
  if (key === "complete" && !trace.active && trace.summary.status === "done") {
    return "done";
  }
  const matches = steps.filter((step) => kinds.includes(step.kind));
  if (matches.some((step) => step.status === "failed")) return "failed";
  if (matches.some((step) => step.status === "blocked")) return "blocked";
  if (matches.some((step) => step.status === "running")) return "running";
  if (matches.some((step) => step.status === "queued")) return "queued";
  if (matches.some((step) => step.status === "done")) return "done";
  if (matches.some((step) => step.status === "cancelled")) return "cancelled";
  return "idle";
}

function summaryTitle(trace: RunTraceView) {
  if (trace.summary.status === "failed") {
    return `${t("agentNeedsAttention")} - ${trace.summary.title}`;
  }
  if (trace.summary.status === "cancelled") {
    return `${t("agentStopped")} - ${trace.summary.title}`;
  }
  if (trace.summary.status === "blocked") {
    if (trace.permissions.some((step) => step.status === "blocked")) {
      return `${t("agentWaitingPermission")} - ${trace.summary.title}`;
    }
    return trace.summary.title || t("blocked");
  }
  if (trace.active) {
    return `${t("agentWorking")} - ${trace.summary.title}`;
  }
  return trace.summary.title || t("runComplete");
}

function countText(count: number) {
  return count > 0 ? `${count} ${t("actions")}` : "";
}

function uniqueSummaryParts(parts: Array<string | undefined>) {
  const seen = new Set<string>();
  return parts.filter((part): part is string => {
    const normalized = part?.trim();
    if (!normalized || seen.has(normalized)) return false;
    seen.add(normalized);
    return true;
  });
}
