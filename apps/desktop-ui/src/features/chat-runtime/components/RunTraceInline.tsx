import { t } from "../../../i18n";
import type { RunTraceView } from "../domain/run-trace";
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
