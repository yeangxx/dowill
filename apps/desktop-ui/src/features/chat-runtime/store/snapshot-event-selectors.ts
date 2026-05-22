import type { RuntimeEvent } from "../../../types";
import { shouldRetainRuntimeEvent } from "../../../runtimeEventV2";
import {
  eventEndsRun,
  runtimeEventRunId,
} from "../domain/runtime-event";

export function mergeLocalRunEvents(
  existing: RuntimeEvent[],
  snapshotEvents: RuntimeEvent[],
  runActive = false,
): RuntimeEvent[] {
  const localEvents = existing.filter(
    (event) => shouldKeepLocalRunEvent(event, snapshotEvents, runActive),
  );
  return mergeTimelineEvents([...snapshotEvents, ...localEvents]);
}

function shouldKeepLocalRunEvent(
  event: RuntimeEvent,
  snapshotEvents: RuntimeEvent[],
  runActive: boolean,
) {
  if (
    snapshotEvents.some(
      (snapshotEvent) => eventIdentity(snapshotEvent) === eventIdentity(event),
    )
  ) {
    return false;
  }
  const isFrontendSubmitted =
    event.type === "agent_status" &&
    (event.payload as { source?: string }).source === "frontend";
  if (isFrontendSubmitted) {
    return runActive && !snapshotHasBackendRunEventAfter(event, snapshotEvents);
  }
  if (shouldRetainCompletedRunTraceEvent(event, snapshotEvents)) {
    return true;
  }
  return !snapshotHasTerminalEventAfter(event, snapshotEvents);
}

function shouldRetainCompletedRunTraceEvent(
  event: RuntimeEvent,
  snapshotEvents: RuntimeEvent[],
) {
  if (!isRetainableRunTraceEvent(event)) {
    return false;
  }
  const eventRunId = runtimeEventRunId(event);
  return snapshotEvents.some((snapshotEvent) => {
    if (!eventEndsRun(snapshotEvent) || !eventHappenedAfter(snapshotEvent, event)) {
      return false;
    }
    const snapshotRunId = runtimeEventRunId(snapshotEvent);
    return !eventRunId || !snapshotRunId || eventRunId === snapshotRunId;
  });
}

function isRetainableRunTraceEvent(event: RuntimeEvent) {
  if (eventEndsRun(event)) {
    return false;
  }
  return [
    "run_started",
    "agent_status",
    "run_activity",
    "engine_call_started",
    "engine_call_finished",
    "permission_request",
    "permission_resolved",
    "checkpoint_created",
    "context_compacted",
  ].includes(event.type);
}

function snapshotHasBackendRunEventAfter(
  event: RuntimeEvent,
  snapshotEvents: RuntimeEvent[],
) {
  return snapshotEvents.some(
    (snapshotEvent) =>
      eventsBelongToSameRun(event, snapshotEvent) &&
      isBackendRunLifecycleEvent(snapshotEvent) &&
      eventHappenedAfter(snapshotEvent, event),
  );
}

function snapshotHasTerminalEventAfter(
  event: RuntimeEvent,
  snapshotEvents: RuntimeEvent[],
) {
  return snapshotEvents.some(
    (snapshotEvent) =>
      eventsBelongToSameRun(event, snapshotEvent) &&
      eventEndsRun(snapshotEvent) && eventHappenedAfter(snapshotEvent, event),
  );
}

function eventsBelongToSameRun(left: RuntimeEvent, right: RuntimeEvent) {
  const leftRunId = runtimeEventRunId(left);
  const rightRunId = runtimeEventRunId(right);
  if (!leftRunId || !rightRunId) {
    return true;
  }
  return leftRunId === rightRunId;
}

function eventHappenedAfter(candidate: RuntimeEvent, reference: RuntimeEvent) {
  const candidateTime = eventTime(candidate);
  const referenceTime = eventTime(reference);
  if (candidateTime !== undefined && referenceTime !== undefined) {
    return candidateTime >= referenceTime;
  }
  if (
    typeof candidate.sequence === "number" &&
    typeof reference.sequence === "number"
  ) {
    return candidate.sequence >= reference.sequence;
  }
  return true;
}

function eventTime(event: RuntimeEvent) {
  if (!event.timestamp) return undefined;
  const parsed = Date.parse(event.timestamp);
  return Number.isFinite(parsed) ? parsed : undefined;
}

export function isBackendRunLifecycleEvent(event: RuntimeEvent): boolean {
  if (
    event.type === "run_started" ||
    event.type === "done" ||
    event.type === "error" ||
    event.type === "interrupted" ||
    event.type === "cancelled"
  ) {
    return true;
  }
  return (
    event.type === "agent_status" &&
    (event.payload as { source?: string }).source !== "frontend"
  );
}

export function mergeTimelineEvents(events: RuntimeEvent[]): RuntimeEvent[] {
  const seen = new Set<string>();
  const merged: Array<{ event: RuntimeEvent; index: number }> = [];
  events.forEach((event, index) => {
    if (!shouldRetainRuntimeEvent(event)) return;
    const key = eventIdentity(event);
    if (seen.has(key)) return;
    seen.add(key);
    merged.push({ event, index });
  });
  return merged
    .sort((left, right) => compareRuntimeEvents(left, right))
    .map(({ event }) => event);
}

function compareRuntimeEvents(
  left: { event: RuntimeEvent; index: number },
  right: { event: RuntimeEvent; index: number },
) {
  const leftTime = eventTime(left.event);
  const rightTime = eventTime(right.event);
  if (leftTime !== undefined && rightTime !== undefined && leftTime !== rightTime) {
    return leftTime - rightTime;
  }
  if (leftTime !== undefined && rightTime === undefined) return -1;
  if (leftTime === undefined && rightTime !== undefined) return 1;
  return left.index - right.index;
}

function eventIdentity(event: RuntimeEvent): string {
  if (event.id) return `id:${event.id}`;
  const runId =
    event.run_id ??
    (event.payload as { run_id?: string }).run_id ??
    (event.payload as { runId?: string }).runId ??
    "no-run";
  return [
    event.session_id ?? "no-session",
    runId,
    event.sequence ?? "no-seq",
    event.type,
    (event.payload as { source?: string }).source ?? "",
    (event.payload as { stage?: string }).stage ?? "",
  ].join(":");
}
