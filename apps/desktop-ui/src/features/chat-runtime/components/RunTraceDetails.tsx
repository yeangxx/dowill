import { getCurrentLocale, t } from "../../../i18n";
import type {
  RunTraceStep,
  RunTraceView,
} from "../domain/run-trace";
import {
  RunTracePermissionActions,
  type RunTracePermissionActionHandler,
} from "./RunTracePermissionActions";
import { RunTraceGroup, RunTraceRow } from "./RunTraceRow";

export interface RunTraceDetailsProps {
  trace: RunTraceView;
  progressStreamingText?: string;
  onPermissionAction?: RunTracePermissionActionHandler;
  compact?: boolean;
}

export function RunTraceDetails({
  trace,
  progressStreamingText = "",
  onPermissionAction,
  compact = false,
}: RunTraceDetailsProps) {
  return (
    <div
      className="running-presentation-list run-trace-list"
      data-density={compact ? "compact" : "full"}
      aria-label={t("activityTimeline")}
    >
      {compact ? (
        <CompactTraceDetails
          trace={trace}
          progressStreamingText={progressStreamingText}
          onPermissionAction={onPermissionAction}
        />
      ) : (
        <>
          {progressStreamingText.trim() ? (
            <RunTraceGroup label={t("runTraceThinking")}>
              <div className="run-progress-streaming">
                {progressStreamingText}
              </div>
            </RunTraceGroup>
          ) : null}
          {trace.steps.some((step) => step.kind === "decision") ? (
            <RunTraceGroup label={getCurrentLocale() === "zh-CN" ? "需求分析" : "Requirement"}>
              {trace.steps
                .filter((step) => step.kind === "decision")
                .map((step) => (
                  <RunTraceRow
                    key={step.id}
                    step={step}
                    onPermissionAction={onPermissionAction}
                  />
                ))}
            </RunTraceGroup>
          ) : null}
          {trace.steps.some((step) => step.kind !== "decision") ? (
            <RunTraceGroup label={t("actions")}>
              {trace.steps
                .filter((step) => step.kind !== "decision")
                .map((step) => (
                  <RunTraceRow
                    key={step.id}
                    step={step}
                    onPermissionAction={onPermissionAction}
                  />
                ))}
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
        </>
      )}
    </div>
  );
}

function CompactTraceDetails({
  trace,
  progressStreamingText,
  onPermissionAction,
}: {
  trace: RunTraceView;
  progressStreamingText: string;
  onPermissionAction?: RunTracePermissionActionHandler;
}) {
  const items = compactTraceItems(trace, progressStreamingText);

  return (
    <>
      {items.length > 0 ? (
        <div className="codex-trace-lines">
          {items.map((item) => (
            item.kind === "thought" ? (
              <CompactThoughtLine key={item.id} text={item.text} />
            ) : (
              <CompactTraceLine
                key={item.step.id}
                step={item.step}
                onPermissionAction={onPermissionAction}
              />
            )
          ))}
        </div>
      ) : null}
    </>
  );
}

type CompactTraceItem =
  | { kind: "thought"; id: string; text: string }
  | { kind: "step"; step: RunTraceStep };

function compactTraceItems(
  trace: RunTraceView,
  progressStreamingText: string,
): CompactTraceItem[] {
  const items: CompactTraceItem[] = [];
  const seenThoughts = new Set<string>();
  const hasTraceThoughts = trace.steps.some((step) => step.kind === "thinking");
  if (!hasTraceThoughts) {
    pushThoughtItem(items, seenThoughts, "progress-streaming", progressStreamingText);
  }
  trace.steps.forEach((step) => {
    if (step.kind === "thinking") {
      pushThoughtItem(items, seenThoughts, step.id, step.title);
      return;
    }
    items.push({ kind: "step", step });
  });
  if (hasTraceThoughts) {
    pushThoughtItem(items, seenThoughts, "progress-streaming", progressStreamingText);
  }
  trace.permissions.forEach((step) => items.push({ kind: "step", step }));
  if (trace.finalStep && shouldShowCompactFinalStep(trace.finalStep)) {
    items.push({ kind: "step", step: trace.finalStep });
  }
  return items;
}

function shouldShowCompactFinalStep(step: RunTraceStep) {
  return step.status !== "done";
}

function pushThoughtItem(
  items: CompactTraceItem[],
  seenThoughts: Set<string>,
  id: string,
  text: string,
) {
  const normalized = normalizeTraceThought(text);
  if (!normalized || seenThoughts.has(normalized)) {
    return;
  }
  seenThoughts.add(normalized);
  items.push({ kind: "thought", id, text: normalized });
}

function CompactThoughtLine({ text }: { text: string }) {
  return (
    <div className="codex-trace-thought">
      <div className="run-progress-streaming">{text}</div>
    </div>
  );
}

function CompactTraceLine({
  step,
  onPermissionAction,
}: {
  step: RunTraceStep;
  onPermissionAction?: RunTracePermissionActionHandler;
}) {
  const showPermissionActions = Boolean(
    step.canAct && step.permissionRequestId && onPermissionAction,
  );
  const detail = [step.target, step.detail, formatDuration(step.durationMs)]
    .filter(Boolean)
    .join(" - ");

  return (
    <div className={`codex-trace-line ${step.status}`}>
      <div className="codex-trace-line-copy">
        <strong>{step.title}</strong>
        {detail ? <span>{detail}</span> : null}
      </div>
      {showPermissionActions ? (
        <RunTracePermissionActions
          step={step}
          onPermissionAction={onPermissionAction}
        />
      ) : null}
    </div>
  );
}

function formatDuration(durationMs?: number) {
  return durationMs === undefined ? "" : `${durationMs} ms`;
}

function normalizeTraceThought(value: string) {
  const normalized = value.trim();
  return normalized && normalized !== t("runTraceThinking")
    ? normalized
    : "";
}
