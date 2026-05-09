import { useMemo, useState } from "react";
import { ChevronDown, ChevronUp, ListChecks } from "lucide-react";
import { t } from "../../i18n";
import type { UserActivityItem, UserActivityView } from "../../types";
import { Button } from "../ui";

export function StatusIndicator({
  activityView,
  className = "",
  pending = false,
}: {
  activityView: UserActivityView;
  className?: string;
  pending?: boolean;
}) {
  const [expanded, setExpanded] = useState(false);
  const summary = useMemo(
    () => summarizeActivityView(activityView, pending),
    [activityView, pending],
  );
  const activityItems = activityView.milestones;
  const operationItems = activityView.operations.length > 0
    ? activityView.operations
    : activityItems;

  if (operationItems.length === 0 && activityItems.length === 0 && !pending) return null;

  return (
    <div
      className={`status-indicator open${className ? ` ${className}` : ""}`}
    >
      <div className="status-indicator-inner">
        <Button
          type="button"
          variant="ghost"
          align="between"
          fullWidth
          className="status-indicator-bar"
          onClick={() => setExpanded((prev) => !prev)}
          aria-expanded={expanded}
        >
          <ListChecks
            size={14}
            className="status-record-icon"
            aria-hidden="true"
          />
          <span className="status-text">
            <span className="status-record-title">{summary.title}</span>
            <span className="status-record-detail">{summary.detail}</span>
          </span>
          <span className="status-meta">
            {activityView.metrics.operationCount || operationItems.length || 1} {t("actions")}
          </span>
          {expanded ? (
            <ChevronUp size={14} aria-hidden="true" />
          ) : (
            <ChevronDown size={14} aria-hidden="true" />
          )}
        </Button>
        {expanded && (
          <div className="status-details">
            {operationItems.length === 0 ? (
              <div className="status-empty">{t("agentWorking")}</div>
            ) : (
              <div className="status-timeline">
                {operationItems
                  .slice()
                  .reverse()
                  .map((item, index) => (
                    <div
                      key={`${item.id}-${index}`}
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
                        <span
                          className={`status-timeline-badge ${item.status}`}
                        >
                          {statusLabel(item.status)}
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

function statusLabel(status: UserActivityItem["status"]) {
  if (status === "running") return t("running");
  if (status === "passed") return t("passedVerification");
  if (status === "failed") return t("failed");
  if (status === "blocked") return t("blocked");
  if (status === "done") return t("done");
  if (status === "cancelled") return t("agentStopped");
  return "";
}

function summarizeActivityView(view: UserActivityView, pending: boolean) {
  const detail = [
    [view.current.title, view.current.detail].filter(Boolean).join(" - "),
    view.operationSummary,
  ].filter(Boolean).join(" · ");
  return {
    title: t("taskProgress"),
    detail: detail || (pending ? t("agentWorking") : t("empty")),
  };
}
