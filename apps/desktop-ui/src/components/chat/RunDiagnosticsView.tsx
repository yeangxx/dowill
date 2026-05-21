import { Fragment } from "react";
import type { RuntimeRunDiagnostics } from "../../features/chat-runtime";

export function RunDiagnosticsView({
  diagnostics,
}: {
  diagnostics?: RuntimeRunDiagnostics;
}) {
  if (!diagnostics) return null;

  const rows = [
    ["Trace", diagnostics.traceId],
    ["Status", diagnostics.status],
    ["Final status", diagnostics.finalStatus],
    ["Verification", diagnostics.verificationStatus],
    ["Evidence", diagnostics.evidenceRefs.join(", ")],
    ["Unmet criteria", diagnostics.unmetCriteria.join(", ")],
    ["Failure stage", diagnostics.failureStage],
    ["Error code", diagnostics.errorCode],
    ["Error source", diagnostics.errorSource],
    ["Message", diagnostics.errorMessage],
    ["Failure kind", diagnostics.failureKind],
    ["Circuit breaker", diagnostics.circuitBreaker],
    ["Recovery", diagnostics.recoveryAction],
    ["Cancel latency", formatMs(diagnostics.cancelLatencyMs)],
    ["No event", formatMs(diagnostics.noEventMs)],
    ["Recoverable", diagnostics.recoverable ? "true" : "false"],
    ["Last tool", runtimeToolDetail(diagnostics.lastTool)],
    ["Permission", runtimePermissionDetail(diagnostics.lastPermission)],
    ["Stage time", runtimeStageDurationDetail(diagnostics)],
  ].filter(([, value]) => value);

  if (rows.length === 0 && diagnostics.recentEvidence.length === 0) {
    return null;
  }

  return (
    <div className="runtime-diagnostics">
      {rows.length > 0 ? (
        <dl className="runtime-diagnostic-grid">
          {rows.map(([label, value]) => (
            <Fragment key={label}>
              <dt>{label}</dt>
              <dd>{value}</dd>
            </Fragment>
          ))}
        </dl>
      ) : null}
      {diagnostics.recentEvidence.length > 0 ? (
        <div className="runtime-diagnostic-evidence">
          {diagnostics.recentEvidence.slice(0, 4).map((item) => (
            <div key={item.eventId} className="debug-timeline-row">
              <strong>{item.title}</strong>
              <small>
                {[item.type, item.stage, item.status, item.detail]
                  .filter(Boolean)
                  .join(" - ")}
              </small>
            </div>
          ))}
        </div>
      ) : null}
    </div>
  );
}

function formatMs(value?: number): string | undefined {
  return value === undefined ? undefined : `${value} ms`;
}

function runtimeToolDetail(
  tool: RuntimeRunDiagnostics["lastTool"],
): string | undefined {
  if (!tool) return undefined;
  return [
    tool.name,
    tool.status,
    tool.target,
    tool.error,
    tool.durationMs !== undefined ? `${tool.durationMs} ms` : "",
  ]
    .filter(Boolean)
    .join(" - ");
}

function runtimePermissionDetail(
  permission: RuntimeRunDiagnostics["lastPermission"],
): string | undefined {
  if (!permission) return undefined;
  return [
    permission.status,
    permission.action,
    permission.risk,
    permission.policy,
    permission.reason,
    permission.affected,
  ]
    .filter(Boolean)
    .join(" - ");
}

function runtimeStageDurationDetail(
  diagnostics: RuntimeRunDiagnostics,
): string | undefined {
  const latest = diagnostics.stageDurations.at(-1);
  if (!latest) return undefined;
  return [latest.stage, `${latest.durationMs} ms`, latest.status]
    .filter(Boolean)
    .join(" - ");
}
