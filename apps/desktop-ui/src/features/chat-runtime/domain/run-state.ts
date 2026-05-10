import type { RuntimeEvent } from "../../../types";

export interface RuntimeDraftState {
  activeRunId?: string;
  assistantDraft: string;
  streaming: boolean;
}

export interface RuntimeProjectionState {
  orderedEvents: RuntimeEvent[];
  draft: RuntimeDraftState;
}

export function createEmptyRuntimeProjection(): RuntimeProjectionState {
  return {
    orderedEvents: [],
    draft: {
      activeRunId: undefined,
      assistantDraft: "",
      streaming: false,
    },
  };
}
