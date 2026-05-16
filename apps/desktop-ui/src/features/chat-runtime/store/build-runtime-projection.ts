import type { RuntimeEvent } from "../../../types";
import { normalizeRuntimeEvent } from "../../../runtimeEventV2";
import {
  createEmptyRuntimeProjection,
  type RuntimeProjectionState,
} from "../domain/run-state";
import { reduceRuntimeEvent } from "./runtime-event-reducer";

export function buildRuntimeProjection(
  events: RuntimeEvent[],
): RuntimeProjectionState {
  return events.reduce(
    (state, event) => reduceRuntimeEvent(state, normalizeRuntimeEvent(event)),
    createEmptyRuntimeProjection(),
  );
}
