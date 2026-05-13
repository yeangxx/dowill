import type { RuntimeEvent } from "../../../types";
import { eventKey, isTerminalRuntimeEvent } from "../domain/runtime-event";
import {
  createEmptyRuntimeProjection,
  type RuntimeProjectionState,
} from "../domain/run-state";

export function reduceRuntimeEvent(
  state: RuntimeProjectionState = createEmptyRuntimeProjection(),
  event: RuntimeEvent,
): RuntimeProjectionState {
  const existing = new Set(state.orderedEvents.map(eventKey));
  const orderedEvents = existing.has(eventKey(event))
    ? state.orderedEvents
    : [...state.orderedEvents, event].sort((a, b) => {
        const seqA = a.sequence ?? 0;
        const seqB = b.sequence ?? 0;
        return seqA - seqB;
      });

  const next: RuntimeProjectionState = {
    ...state,
    orderedEvents,
    draft: {
      ...state.draft,
      activeRunId: eventRunId(event) ?? state.draft.activeRunId,
    },
  };

  if (event.type === "text_delta") {
    return {
      ...next,
      draft: {
        ...next.draft,
        streaming: true,
        assistantDraft:
          next.draft.assistantDraft + String(event.payload.text ?? ""),
      },
    };
  }

  if (event.type === "assistant_message_completed" || isTerminalRuntimeEvent(event)) {
    return {
      ...next,
      draft: {
        ...next.draft,
        streaming: false,
        assistantDraft: "",
      },
    };
  }

  return next;
}

function eventRunId(event: RuntimeEvent): string | undefined {
  const payload = event.payload as { run_id?: unknown; runId?: unknown };
  const value = event.run_id ?? payload.run_id ?? payload.runId;
  return typeof value === "string" && value.trim() ? value : undefined;
}
