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
