import type { RuntimeEvent } from "../../../types";
import {
  eventEndsRun,
  isBlockedFinalResponseRunActivity,
  runtimeEventPreservesStreamingText,
  runtimeEventRunId,
  isTerminalRuntimeEvent,
  terminalRunActivityStatus,
} from "../domain/runtime-event";

export function isRunTerminalEvent(event: RuntimeEvent) {
  return eventEndsRun(event);
}

export function isBackendRuntimeEvent(event: RuntimeEvent) {
  if (
    event.type === "run_started" ||
    event.type === "done" ||
    event.type === "error" ||
    event.type === "interrupted" ||
    event.type === "cancelled" ||
    isTerminalRuntimeEvent(event) ||
    isBlockedFinalResponseRunActivity(event)
  ) {
    return true;
  }
  return (
    event.type === "agent_status" &&
    (event.payload as { source?: string }).source !== "frontend"
  );
}

export function isBackendRuntimeEventForActiveRun(
  event: RuntimeEvent,
  activeRunId?: string,
) {
  if (!isBackendRuntimeEvent(event)) return false;
  const targetRunId = activeRunId?.trim();
  if (!targetRunId) return !eventEndsRun(event);
  return runtimeEventRunId(event) === targetRunId;
}

export interface RuntimeEventCompletionState {
  blockedPlanApproval: boolean;
  terminalRunEvent: boolean;
  clearsActiveRun: boolean;
  preserveStreamingText: boolean;
}

export function selectRuntimeEventCompletionState(
  event: RuntimeEvent,
): RuntimeEventCompletionState {
  const blockedPlanApproval = isBlockedFinalResponseRunActivity(event);
  const terminalRunEvent = eventEndsRun(event);
  return {
    blockedPlanApproval,
    terminalRunEvent,
    clearsActiveRun: blockedPlanApproval || terminalRunEvent,
    preserveStreamingText: runtimeEventPreservesStreamingText(event),
  };
}

export function currentRunTerminalEvent(
  events: RuntimeEvent[],
): RuntimeEvent | undefined {
  let boundaryIndex = -1;
  for (let index = 0; index < events.length; index += 1) {
    if (isRunActivityBoundary(events[index])) {
      boundaryIndex = index;
    }
  }
  for (let index = events.length - 1; index > boundaryIndex; index -= 1) {
    if (isRunTerminalEvent(events[index])) {
      return events[index];
    }
  }
  return undefined;
}

export function latestRunTerminalEvent(
  events: RuntimeEvent[],
  options: {
    ignore?: (event: RuntimeEvent, laterEvents: RuntimeEvent[]) => boolean;
  } = {},
): RuntimeEvent | undefined {
  for (let index = events.length - 1; index >= 0; index -= 1) {
    const event = events[index];
    if (!isRunTerminalEvent(event)) {
      continue;
    }
    if (options.ignore?.(event, events.slice(index + 1))) {
      continue;
    }
    return event;
  }
  return undefined;
}

export function latestRunActivityEvents(events: RuntimeEvent[]) {
  if (events.length === 0) return events;
  let lastBoundaryIndex = -1;
  let lastTerminalIndex = -1;
  for (let index = events.length - 1; index >= 0; index -= 1) {
    if (lastBoundaryIndex < 0 && isRunActivityBoundary(events[index])) {
      lastBoundaryIndex = index;
    }
    if (lastTerminalIndex < 0 && isRunTerminalEvent(events[index])) {
      lastTerminalIndex = index;
    }
    if (lastBoundaryIndex >= 0 && lastTerminalIndex >= 0) {
      break;
    }
  }
  if (
    lastTerminalIndex > lastBoundaryIndex &&
    lastTerminalIndex < events.length - 1 &&
    events.slice(lastTerminalIndex + 1).some(isPostTerminalRunStartEvidence)
  ) {
    return events.slice(lastTerminalIndex + 1);
  }
  if (lastBoundaryIndex >= 0) {
    return events.slice(lastBoundaryIndex);
  }
  return events;
}

export function hasTerminalRunEvent(
  events: RuntimeEvent[],
  runId: string | undefined,
) {
  const targetRunId = runId?.trim();
  if (targetRunId) {
    let inTargetRun = false;
    for (const event of events) {
      const eventRunId = runtimeEventRunId(event);
      if (isRunActivityBoundary(event) && eventRunId && eventRunId !== targetRunId) {
        inTargetRun = false;
      }
      if (eventRunId === targetRunId) {
        inTargetRun = true;
      }
      if (
        inTargetRun &&
        isRunTerminalEvent(event) &&
        (!eventRunId || eventRunId === targetRunId)
      ) {
        return true;
      }
    }
    return false;
  }
  let boundaryIndex = -1;
  for (let index = 0; index < events.length; index += 1) {
    if (isRunActivityBoundary(events[index])) {
      boundaryIndex = index;
    }
  }
  return events
    .slice(boundaryIndex + 1)
    .some((event) => isRunTerminalEvent(event));
}

function isRunActivityBoundary(event: RuntimeEvent) {
  if (event.type === "run_started") return true;
  const payload = event.payload as { phase?: unknown };
  return event.type === "agent_status" && payload.phase === "submitted";
}

export function isPostTerminalRunStartEvidence(event: RuntimeEvent) {
  return (
    event.type === "run_started" ||
    (event.type === "run_activity" &&
      terminalRunActivityStatus(event) === undefined) ||
    event.type === "engine_call_started" ||
    event.type === "permission_request" ||
    event.type === "agent_status"
  );
}
