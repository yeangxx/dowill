import type React from "react";
import { useState } from "react";
import { t } from "../../../i18n";
import { api as defaultApi } from "../../../ipc";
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
            {metadata.map((item, index) => {
              const artifactUri = artifactRefUri(item);
              const key = `${item.kind}:${item.value}:${index}`;
              const className = `run-trace-chip run-trace-chip-${item.kind}`;
              return artifactUri ? (
                <ArtifactTraceLink
                  key={key}
                  className={className}
                  uri={artifactUri}
                  value={item.value}
                />
              ) : (
                <span
                  key={key}
                  className={className}
                >
                  {item.value}
                </span>
              );
            })}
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

function ArtifactTraceLink({
  className,
  uri,
  value,
}: {
  className: string;
  uri: string;
  value: string;
}) {
  const [state, setState] = useState<{
    status: "idle" | "loading" | "loaded" | "failed";
    text: string;
  }>({ status: "idle", text: "" });

  async function load(event: React.MouseEvent<HTMLAnchorElement>) {
    event.preventDefault();
    if (state.status === "loading") {
      return;
    }
    setState({ status: "loading", text: "" });
    try {
      const read = await defaultApi.readArtifact(
        uri,
        sessionIdFromArtifactUri(uri),
        0,
        1024 * 1024,
      );
      const text = decodeArtifactChunk(read.bytes_base64);
      setState({
        status: "loaded",
        text: read.eof ? text : `${text}\n... truncated ...`,
      });
    } catch {
      setState({ status: "failed", text: t("artifactLoadFailed") });
    }
  }

  return (
    <div className="run-trace-artifact-preview">
      <a
        className={className}
        href={uri}
        title={uri}
        aria-busy={state.status === "loading"}
        onClick={(event) => void load(event)}
      >
        {state.status === "loading" ? t("loading") : value}
      </a>
      {state.status === "loaded" || state.status === "failed" ? (
        <pre className="artifact-ref-preview">{state.text}</pre>
      ) : null}
    </div>
  );
}

function artifactRefUri(item: {
  kind: "engine" | "action" | "effect" | "artifact" | "diagnostic";
  value: string;
}): string | undefined {
  if (item.kind !== "artifact") {
    return undefined;
  }
  const marker = "artifact_ref:";
  return item.value.startsWith(marker)
    ? item.value.slice(marker.length).trim()
    : undefined;
}

function sessionIdFromArtifactUri(uri: string) {
  const rest = uri.replace(/^opend-artifact:\/\/session\//, "");
  const [sessionId] = rest.split("/");
  return sessionId || undefined;
}

function decodeArtifactChunk(base64: string) {
  const binary = atob(base64);
  const bytes = Uint8Array.from(binary, (char) => char.charCodeAt(0));
  return new TextDecoder().decode(bytes);
}

function formatDuration(durationMs?: number) {
  return durationMs === undefined ? "" : `${durationMs} ms`;
}
