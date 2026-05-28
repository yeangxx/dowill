import { t } from "../../../i18n";
import type {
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
  const summaryDetail = uniqueSummaryParts([
    processedText(trace),
    trace.summary.status === "blocked" || trace.summary.status === "failed"
      ? trace.summary.detail
      : undefined,
  ]).join(" - ");

  return (
    <div
      className={`running-progress-inline codex-run-transcript running-progress-status-${trace.summary.status} ${trace.active ? "is-active" : ""}`}
    >
      <div className="running-progress-main codex-run-status">
        <span className="running-progress-copy">
          <span className="running-progress-title">{summaryTitle(trace)}</span>
          {summaryDetail ? (
            <span className="running-progress-detail">
              {summaryDetail}
            </span>
          ) : null}
        </span>
      </div>
      {hasDetails && shouldShowDetails(trace) ? (
        <div className="codex-run-body">
          <RunTraceDetails
            trace={trace}
            progressStreamingText={progressStreamingText}
            onPermissionAction={onPermissionAction}
            compact
          />
        </div>
      ) : null}
    </div>
  );
}

function shouldShowDetails(trace: RunTraceView) {
  return trace.active ||
    hasMeaningfulProgressRows(trace) ||
    trace.permissions.length > 0 ||
    trace.summary.status === "failed" ||
    trace.summary.status === "blocked" ||
    trace.summary.status === "cancelled" ||
    Boolean(trace.finalStep?.detail);
}

function hasMeaningfulProgressRows(trace: RunTraceView) {
  return trace.steps.some(
    (step) => step.kind !== "thinking" || step.title !== t("runTraceThinking"),
  );
}

function summaryTitle(trace: RunTraceView) {
  if (trace.summary.status === "failed") {
    return t("agentNeedsAttention");
  }
  if (trace.summary.status === "cancelled") {
    return t("agentStopped");
  }
  if (trace.summary.status === "blocked") {
    if (trace.permissions.some((step) => step.status === "blocked")) {
      return t("runTracePermissionNeeded");
    }
    return trace.summary.title || t("blocked");
  }
  if (trace.active) {
    return t("runTraceThinking");
  }
  return t("runTraceProcessed");
}

function processedText(trace: RunTraceView) {
  const steps = trace.steps.filter((step) => step.kind !== "thinking");
  const completed = steps.filter((step) => step.status === "done");
  const commands = completed.filter((step) => step.kind === "command").length;
  if (commands > 0 && commands === completed.length) {
    return formatCount(t("runTraceRanCommands"), commands);
  }
  if (completed.length > 0 && !trace.active) {
    return formatCount(t("runTraceProcessedItems"), completed.length);
  }
  if (trace.active && steps.length > 0) {
    return formatCount(t("runTraceProcessingItems"), steps.length);
  }
  return "";
}

function formatCount(template: string, count: number) {
  return template.replace("{{count}}", String(count));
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
