import { useState, useMemo } from "react";
import { ChevronDown, ChevronUp, Loader2 } from "lucide-react";
import { t } from "../../i18n";
import type { AgentRunView, RunTimelineItem } from "../../types";

export function StatusIndicator({
  runView,
  timelineItems,
}: {
  runView: AgentRunView;
  timelineItems: RunTimelineItem[];
}) {
  const [expanded, setExpanded] = useState(false);

  const status = useMemo(
    () => deriveStatus(runView, timelineItems),
    [runView, timelineItems],
  );

  const recentItems = timelineItems.slice(-8).reverse();

  return (
    <div
      className={`status-indicator${status.show ? " open" : ""}`}
      aria-hidden={!status.show}
    >
      <div className="status-indicator-inner">
        <button
          type="button"
          className="status-indicator-bar"
          onClick={() => setExpanded((prev) => !prev)}
          aria-expanded={expanded}
        >
          <Loader2 size={14} className="status-spinner" aria-hidden="true" />
          <span className="status-text">
            <span className="status-shimmer">{status.label}</span>
          </span>
          <span className="status-meta">
            {timelineItems.length} {t("events")}
          </span>
          {expanded ? (
            <ChevronUp size={14} aria-hidden="true" />
          ) : (
            <ChevronDown size={14} aria-hidden="true" />
          )}
        </button>
        {expanded && (
          <div className="status-details">
            {recentItems.length === 0 ? (
              <div className="status-empty">{t("empty")}</div>
            ) : (
              <div className="status-timeline">
                {recentItems.map((item) => (
                  <div
                    key={item.id}
                    className={`status-timeline-row ${item.status ?? ""}`}
                  >
                    <span
                      className="status-timeline-dot"
                      data-kind={item.kind}
                      aria-hidden="true"
                    />
                    <div className="status-timeline-content">
                      <span className="status-timeline-title">
                        {item.title}
                      </span>
                      {item.detail && (
                        <span className="status-timeline-detail">
                          {item.detail}
                        </span>
                      )}
                    </div>
                    {item.status && (
                      <span className={`status-timeline-badge ${item.status}`}>
                        {item.status}
                      </span>
                    )}
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

function deriveStatus(
  runView: AgentRunView,
  timelineItems: RunTimelineItem[],
): { show: boolean; label: string } {
  const status = runView.status;

  if (status === "idle" || status === "complete" || status === "cancelled") {
    return { show: false, label: "" };
  }

  if (status === "blocked") {
    return { show: true, label: t("statusPermission") };
  }

  if (status === "failed") {
    return { show: true, label: t("statusError") };
  }

  if (status === "planning") {
    return { show: true, label: t("statusPlanning") };
  }

  // running — derive from the most recent meaningful event
  const last = timelineItems.at(-1);
  if (last) {
    if (last.kind === "tool" && last.title) {
      return {
        show: true,
        label: t("statusToolCall").replace("{{tool}}", last.title),
      };
    }
    if (last.kind === "file" && last.title) {
      return {
        show: true,
        label: t("statusFileChange").replace("{{file}}", last.title),
      };
    }
    if (last.kind === "permission") {
      return { show: true, label: t("statusPermission") };
    }
  }

  // Fallback to phase label or generic working message
  if (runView.phase?.label) {
    return { show: true, label: runView.phase.label };
  }

  return { show: true, label: t("agentWorking") };
}
