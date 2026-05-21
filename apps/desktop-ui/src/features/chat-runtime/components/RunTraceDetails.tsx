import { useLayoutEffect, useMemo, useRef } from "react";
import { t } from "../../../i18n";
import { StreamingText } from "../../../components/chat/StreamingText";
import type {
  RunTraceStep,
  RunTraceView,
} from "../domain/run-trace";
import type { RunTracePermissionActionHandler } from "./RunTracePermissionActions";
import { RunTraceGroup, RunTraceRow } from "./RunTraceRow";

export interface RunTraceDetailsProps {
  trace: RunTraceView;
  progressStreamingText?: string;
  onPermissionAction?: RunTracePermissionActionHandler;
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
