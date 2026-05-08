import { useMemo, useState } from "react";
import { ChevronDown, ChevronUp, ListChecks } from "lucide-react";
import { t } from "../../i18n";
import type { RunTimelineItem } from "../../types";
import { Button } from "../ui";

export function StatusIndicator({
  timelineItems,
  className = "",
  pending = false,
}: {
  timelineItems: RunTimelineItem[];
  className?: string;
  pending?: boolean;
}) {
  const [expanded, setExpanded] = useState(false);
  const executionItems = useMemo(
    () => timelineItems.filter(isExecutionRecordItem),
    [timelineItems],
  );
  const summary = useMemo(
    () => summarizeExecutionItems(executionItems, pending),
    [executionItems, pending],
  );

  if (executionItems.length === 0 && !pending) return null;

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
            {executionItems.length || 1} {t("events")}
          </span>
          {expanded ? (
            <ChevronUp size={14} aria-hidden="true" />
          ) : (
            <ChevronDown size={14} aria-hidden="true" />
          )}
        </Button>
        {expanded && (
          <div className="status-details">
            {executionItems.length === 0 ? (
              <div className="status-empty">{t("agentWorking")}</div>
            ) : (
              <div className="status-timeline">
                {executionItems
                  .slice()
                  .reverse()
                  .map((item) => (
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
                        <span
                          className={`status-timeline-badge ${item.status}`}
                        >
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

function isExecutionRecordItem(item: RunTimelineItem) {
  if (item.type === "tool_call_start") return false;
  if (item.type === "run_started") return true;
  if (item.kind === "model") return true;
  if (item.kind === "runtime" && !item.status) return false;
  return ["tool", "file", "permission", "verification", "runtime"].includes(
    item.kind,
  );
}

function summarizeExecutionItems(items: RunTimelineItem[], pending: boolean) {
  const files = items.filter((item) => item.kind === "file").length;
  const tools = items.filter((item) => item.kind === "tool").length;
  const verification = items.filter(
    (item) => item.kind === "verification",
  ).length;
  const permission = items.filter((item) => item.kind === "permission").length;
  const parts = [
    tools > 0 ? `${tools} ${t("actions")}` : "",
    files > 0 ? `${files} ${t("files")}` : "",
    verification > 0 ? `${verification} ${t("verification")}` : "",
    permission > 0 ? `${permission} ${t("permission")}` : "",
  ].filter(Boolean);
  const latest = items.at(-1);
  return {
    title: t("activityTimeline"),
    detail: latest
      ? [latest.title, latest.detail].filter(Boolean).join(" - ")
      : parts.join(" - ") || (pending ? t("agentWorking") : t("empty")),
  };
}
