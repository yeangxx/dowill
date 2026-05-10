import type { RuntimeEvent } from "../../../types";

export type RuntimeEventRecord = RuntimeEvent;

export function eventKey(event: RuntimeEventRecord): string {
  return [
    event.session_id ?? "session",
    event.run_id ?? "run",
    event.sequence ?? "seq",
    event.id ?? event.timestamp ?? event.type,
  ].join(":");
}

export function isTerminalRuntimeEvent(event: RuntimeEventRecord): boolean {
  return ["done", "cancelled", "interrupted", "error"].includes(event.type);
}
