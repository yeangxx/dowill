import type React from "react";
import { t } from "../../../i18n";
import type {
  RunTraceStep,
  RunTraceStepStatus,
} from "../domain/run-trace";
import {
  RunTracePermissionActions,
  type RunTracePermissionActionHandler,
} from "./RunTracePermissionActions";

export function RunTraceGroup({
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

export function RunTraceRow({
  step,
  onPermissionAction,
}: {
  step: RunTraceStep;
  onPermissionAction?: RunTracePermissionActionHandler;
}) {
  const statusClass = step.status === "done" ? "done" : step.status;
  const showStatusBadge = step.kind !== "thinking";
  const showPermissionActions = Boolean(
    step.canAct && step.permissionRequestId && onPermissionAction,
  );
  const detailParts = [
    step.target,
    step.detail,
    formatDuration(step.durationMs),
  ].filter(Boolean);
  const metadata = traceStepMetadata(step);

  return (
    <div className={`running-operation-row ${statusClass}`}>
      <span
        className="running-operation-dot"
        data-kind={step.kind}
        aria-hidden="true"
      />
      <span className="running-operation-text">
        <strong>{step.title}</strong>
        {detailParts.length > 0 ? (
          <small title={traceStepEvidenceLabel(step)}>
            {detailParts.join(" - ")}
          </small>
        ) : null}
        {metadata.length > 0 ? (
          <span className="run-trace-chip-row" aria-label={t("executionDetails")}>
            {metadata.map((item, index) => (
              <span
                key={`${item.kind}:${item.value}:${index}`}
                className={`run-trace-chip run-trace-chip-${item.kind}`}
              >
                {item.value}
              </span>
            ))}
          </span>
        ) : null}
      </span>
      {showPermissionActions ? (
        <RunTracePermissionActions
          step={step}
          onPermissionAction={onPermissionAction}
        />
      ) : showStatusBadge ? (
        <span className={`running-operation-badge ${statusClass}`}>
          {traceStatusLabel(step.status)}
        </span>
      ) : null}
    </div>
  );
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

function traceStepMetadata(step: RunTraceStep): Array<{
  kind: "engine" | "action" | "effect" | "artifact" | "diagnostic";
  value: string;
}> {
  return [
    step.engine ? [{ kind: "engine" as const, value: step.engine }] : [],
    step.action ? [{ kind: "action" as const, value: step.action }] : [],
    ...(step.effects ?? []).slice(0, 3).map((value) => ({ kind: "effect" as const, value })),
    ...(step.artifacts ?? []).slice(0, 3).map((value) => ({ kind: "artifact" as const, value })),
    ...(step.diagnostics ?? []).slice(0, 3).map((value) => ({ kind: "diagnostic" as const, value })),
  ].flat();
}

function formatDuration(durationMs?: number) {
  return durationMs === undefined ? "" : `${durationMs} ms`;
}
