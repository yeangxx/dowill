import { useLayoutEffect, useMemo, useRef } from "react";
import type React from "react";
import { t } from "../../../i18n";
import { StreamingText } from "../../../components/chat/StreamingText";
import { Button } from "../../../components/ui";
import type {
  RunTraceStep,
  RunTraceStepStatus,
  RunTraceView,
} from "../domain/run-trace";

export interface RunTraceDetailsProps {
  trace: RunTraceView;
  progressStreamingText?: string;
  onPermissionAction?: (
    requestId: string,
    allow: boolean,
    alwaysAllowSession: boolean,
  ) => void;
}

function traceStatusLabel(status: RunTraceStepStatus) {
  if (status === "running") return t("running");
  if (status === "queued") return t("activityQueued");
  if (status === "done") return t("done");
  if (status === "blocked") return t("blocked");
  if (status === "cancelled") return t("agentStopped");
  return t("failed");
}

function traceStepEvidenceLabel(step: RunTraceStep) {
  return step.eventIds.length > 0 ? step.eventIds.join(", ") : step.id;
}

export function RunTraceDetails({
  trace,
  progressStreamingText = "",
  onPermissionAction,
}: RunTraceDetailsProps) {
  const listRef = useRef<HTMLDivElement | null>(null);
  const stickToBottomRef = useRef(true);
  const tailKey = useMemo(
    () => traceTailKey(trace, progressStreamingText),
    [trace, progressStreamingText],
  );

  useLayoutEffect(() => {
    const list = listRef.current;
    if (!list || !trace.active || !stickToBottomRef.current) {
      return;
    }
    scrollTraceToBottom(list);
  }, [tailKey, trace.active]);

  return (
    <div
      className="running-presentation-list run-trace-list"
      aria-label={t("activityTimeline")}
      ref={listRef}
      onScroll={(event) => {
        stickToBottomRef.current = isNearScrollBottom(event.currentTarget);
      }}
    >
      {trace.steps.length > 0 ? (
        <RunTraceGroup label={t("actions")}>
          {trace.steps.map((step) => (
            <RunTraceRow
              key={step.id}
              step={step}
              onPermissionAction={onPermissionAction}
            />
          ))}
        </RunTraceGroup>
      ) : null}
      {progressStreamingText.trim() ? (
        <RunTraceGroup label={t("runTraceThinking")}>
          <div className="run-progress-streaming">
            <StreamingText text={progressStreamingText} />
          </div>
        </RunTraceGroup>
      ) : null}
      {trace.permissions.length > 0 ? (
        <RunTraceGroup label={t("permission")}>
          {trace.permissions.map((step) => (
            <RunTraceRow
              key={step.id}
              step={step}
              onPermissionAction={onPermissionAction}
            />
          ))}
        </RunTraceGroup>
      ) : null}
      {trace.finalStep ? (
        <RunTraceGroup label={t("finalResult")}>
          <RunTraceRow step={trace.finalStep} />
        </RunTraceGroup>
      ) : null}
    </div>
  );
}

function traceTailKey(trace: RunTraceView, progressStreamingText: string) {
  const rows = [...trace.steps, ...trace.permissions];
  if (trace.finalStep) {
    rows.push(trace.finalStep);
  }
  const tail = rows.at(-1);
  return [
    rows.length,
    tail?.id,
    tail?.status,
    tail?.title,
    tail?.target,
    tail?.detail,
    progressStreamingText,
  ].join("|");
}

function isNearScrollBottom(element: HTMLElement) {
  return element.scrollHeight - element.scrollTop - element.clientHeight < 48;
}

function scrollTraceToBottom(element: HTMLElement) {
  const behavior: ScrollBehavior = prefersReducedMotion() ? "auto" : "smooth";
  if (typeof element.scrollTo === "function") {
    element.scrollTo({ top: element.scrollHeight, behavior });
    return;
  }
  element.scrollTop = element.scrollHeight;
}

function prefersReducedMotion() {
  return typeof window !== "undefined" &&
    window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
}

function RunTraceGroup({
  label,
  children,
}: {
  label: string;
  children: React.ReactNode;
}) {
  return (
    <section className="running-presentation-group">
      <div className="running-presentation-group-label">{label}</div>
      <div className="running-operation-list">{children}</div>
    </section>
  );
}

function RunTraceRow({
  step,
  onPermissionAction,
}: {
  step: RunTraceStep;
  onPermissionAction?: RunTraceDetailsProps["onPermissionAction"];
}) {
  const statusClass = step.status === "done" ? "done" : step.status;
  const permissionActionTarget = step.target || step.title;
  const showStatusBadge = step.kind !== "thinking";
  return (
    <div className={`running-operation-row ${statusClass}`}>
      <span
        className="running-operation-dot"
        data-kind={step.kind}
        aria-hidden="true"
      />
      <span className="running-operation-text">
        <strong>{step.title}</strong>
        {step.target || step.detail || step.durationMs !== undefined ? (
          <small title={traceStepEvidenceLabel(step)}>
            {[step.target, step.detail, formatDuration(step.durationMs)]
              .filter(Boolean)
              .join(" - ")}
          </small>
        ) : null}
      </span>
      {step.canAct && step.permissionRequestId && onPermissionAction ? (
        <span className="run-trace-actions">
          <Button
            type="button"
            size="sm"
            variant="secondary"
            aria-label={`${t("runTraceApproveStep")} ${permissionActionTarget}`}
            onClick={() => onPermissionAction(step.permissionRequestId!, true, false)}
          >
            {t("allow")}
          </Button>
          <Button
            type="button"
            size="sm"
            variant="secondary"
            aria-label={`${t("runTraceApproveStepForSession")} ${permissionActionTarget}`}
            onClick={() => onPermissionAction(step.permissionRequestId!, true, true)}
          >
            {t("sessionAllow")}
          </Button>
          <Button
            type="button"
            size="sm"
            variant="danger"
            aria-label={`${t("runTraceRejectStep")} ${permissionActionTarget}`}
            onClick={() => onPermissionAction(step.permissionRequestId!, false, false)}
          >
            {t("deny")}
          </Button>
        </span>
      ) : showStatusBadge ? (
        <span className={`running-operation-badge ${statusClass}`}>
          {traceStatusLabel(step.status)}
        </span>
      ) : null}
    </div>
  );
}

function formatDuration(durationMs?: number) {
  return durationMs === undefined ? "" : `${durationMs} ms`;
}
