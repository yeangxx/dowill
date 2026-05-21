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
    ...traceStepMetadata(step),
    formatDuration(step.durationMs),
  ].filter(Boolean);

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

function traceStepMetadata(step: RunTraceStep) {
  return [
    step.engine ? `Engine: ${step.engine}` : "",
    step.action ? `Action: ${step.action}` : "",
    step.effects?.length ? `Effects: ${step.effects.slice(0, 3).join(", ")}` : "",
    step.artifacts?.length ? `Artifacts: ${step.artifacts.slice(0, 3).join(", ")}` : "",
    step.diagnostics?.length ? `Diagnostics: ${step.diagnostics.slice(0, 3).join(", ")}` : "",
  ];
}

function formatDuration(durationMs?: number) {
  return durationMs === undefined ? "" : `${durationMs} ms`;
}
