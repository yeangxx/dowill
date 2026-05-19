import type { RuntimeEvent } from "../../../types";

export type RuntimeEventRecord = RuntimeEvent;

export function eventKey(event: RuntimeEventRecord): string {
  const runId =
    event.run_id ??
    (typeof event.payload.run_id === "string" ? event.payload.run_id : undefined) ??
    (typeof event.payload.runId === "string" ? event.payload.runId : undefined);
  return [
    event.session_id ?? "session",
    runId ?? "run",
    event.sequence ?? "seq",
    event.id ?? event.timestamp ?? event.type,
  ].join(":");
}

export function isTerminalRuntimeEvent(event: RuntimeEventRecord): boolean {
  return [
    "done",
    "cancelled",
    "interrupted",
    "error",
    "task_run_completed",
    "task_run_failed",
    "task_run_cancelled",
  ].includes(event.type);
}

export function runtimeEventRunId(event: RuntimeEventRecord): string | undefined {
  const payload = event.payload as { run_id?: unknown; runId?: unknown };
  const topLevel = (event as RuntimeEventRecord & { run_id?: unknown }).run_id;
  const value = topLevel ?? payload.run_id ?? payload.runId;
  return typeof value === "string" ? value : undefined;
}

export type TerminalRunActivityStatus =
  | "succeeded"
  | "failed"
  | "blocked"
  | "cancelled";

export function terminalRunActivityStatus(
  event: RuntimeEventRecord | undefined,
): TerminalRunActivityStatus | undefined {
  if (!event || event.type !== "run_activity") return undefined;
  const payload = event.payload as {
    kind?: string;
    status?: string;
  };
  if (payload.kind !== "final_response" && payload.kind !== "error") {
    return undefined;
  }
  if (
    payload.status === "succeeded" ||
    payload.status === "failed" ||
    payload.status === "blocked" ||
    payload.status === "cancelled"
  ) {
    return payload.status;
  }
  return undefined;
}

export function isTerminalRunActivity(event: RuntimeEventRecord): boolean {
  return terminalRunActivityStatus(event) !== undefined;
}

export function isBlockedFinalResponseRunActivity(event: RuntimeEventRecord): boolean {
  if (event.type !== "run_activity") return false;
  const payload = event.payload as {
    kind?: string;
    status?: string;
  };
  return payload.kind === "final_response" && payload.status === "blocked";
}

export function eventEndsRun(event: RuntimeEventRecord): boolean {
  return isTerminalRuntimeEvent(event) || isTerminalRunActivity(event);
}

export function runtimeEventPreservesStreamingText(event: RuntimeEventRecord): boolean {
  return (
    event.type === "cancelled" ||
    event.type === "task_run_cancelled" ||
    event.type === "interrupted" ||
    event.type === "error" ||
    event.type === "task_run_failed"
  );
}

export function agentStatusKeepsRunActive(
  payload: RuntimeEventRecord["payload"],
) {
  const phase = String((payload as { phase?: unknown }).phase ?? "");
  return phase !== "recoverable_interrupted";
}

export function isRunActivityEvent(event: RuntimeEventRecord) {
  return [
    "assistant_message_completed",
    "run_activity",
    "engine_call_started",
    "engine_call_delta",
    "engine_call_finished",
    "permission_request",
    "permission_resolved",
    "checkpoint_created",
    "context_compacted",
  ].includes(event.type);
}

export function eventStartsToolPhase(event: RuntimeEventRecord) {
  if (
    event.type === "engine_call_started" ||
    event.type === "engine_call_delta"
  ) {
    return true;
  }
  if (event.type !== "assistant_message_completed") {
    return false;
  }
  const message = (event.payload as { message?: { tool_calls?: unknown } }).message;
  return Array.isArray(message?.tool_calls) && message.tool_calls.length > 0;
}
