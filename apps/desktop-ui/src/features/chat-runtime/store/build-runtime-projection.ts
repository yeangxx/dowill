import type { RuntimeEvent } from "../../../types";
import { normalizeRuntimeEvents } from "../../../runtimeEventV2";
import {
  createEmptyRuntimeProjection,
  type RuntimeProjectionState,
} from "../domain/run-state";
import { reduceRuntimeEvent } from "./runtime-event-reducer";

export interface RuntimeProjectionMetrics {
  call_count: number;
  total_input_event_count: number;
  total_projected_event_count: number;
  last_input_event_count: number;
  last_projected_event_count: number;
  last_duration_ms: number;
  max_duration_ms: number;
}

const runtimeProjectionMetrics: RuntimeProjectionMetrics = {
  call_count: 0,
  total_input_event_count: 0,
  total_projected_event_count: 0,
  last_input_event_count: 0,
  last_projected_event_count: 0,
  last_duration_ms: 0,
  max_duration_ms: 0,
};

export function buildRuntimeProjection(
  events: RuntimeEvent[],
): RuntimeProjectionState {
  const startedAt = nowMs();
  const state = normalizeRuntimeEvents(events).reduce(
    (state, event) => reduceRuntimeEvent(state, event),
    createEmptyRuntimeProjection(),
  );
  recordRuntimeProjectionMetrics(
    events.length,
    state.orderedEvents.length,
    nowMs() - startedAt,
  );
  return state;
}

export function getRuntimeProjectionMetrics(): RuntimeProjectionMetrics {
  return { ...runtimeProjectionMetrics };
}

export function resetRuntimeProjectionMetrics() {
  runtimeProjectionMetrics.call_count = 0;
  runtimeProjectionMetrics.total_input_event_count = 0;
  runtimeProjectionMetrics.total_projected_event_count = 0;
  runtimeProjectionMetrics.last_input_event_count = 0;
  runtimeProjectionMetrics.last_projected_event_count = 0;
  runtimeProjectionMetrics.last_duration_ms = 0;
  runtimeProjectionMetrics.max_duration_ms = 0;
}

function recordRuntimeProjectionMetrics(
  inputEventCount: number,
  projectedEventCount: number,
  durationMs: number,
) {
  runtimeProjectionMetrics.call_count += 1;
  runtimeProjectionMetrics.total_input_event_count += inputEventCount;
  runtimeProjectionMetrics.total_projected_event_count += projectedEventCount;
  runtimeProjectionMetrics.last_input_event_count = inputEventCount;
  runtimeProjectionMetrics.last_projected_event_count = projectedEventCount;
  runtimeProjectionMetrics.last_duration_ms = Math.max(0, durationMs);
  runtimeProjectionMetrics.max_duration_ms = Math.max(
    runtimeProjectionMetrics.max_duration_ms,
    runtimeProjectionMetrics.last_duration_ms,
  );
}

function nowMs() {
  const performanceNow = globalThis.performance?.now;
  return typeof performanceNow === "function"
    ? performanceNow.call(globalThis.performance)
    : Date.now();
}
