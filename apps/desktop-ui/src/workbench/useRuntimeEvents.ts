import { useCallback } from "react";
import type { Dispatch, MutableRefObject, SetStateAction } from "react";
import type { WorkbenchAction, WorkbenchState } from "../store";
import type { RuntimeEvent } from "../types";

export function useRuntimeEvents({
  dispatch,
  setStreamingText,
  setSubmittingMessage,
  setRunActive,
  refreshRuntimeState,
  refreshSnapshot,
  refreshFiles,
  explainErrorFromEvent,
  stateRef,
}: {
  dispatch: Dispatch<WorkbenchAction>;
  setStreamingText: Dispatch<SetStateAction<string>>;
  setSubmittingMessage: Dispatch<SetStateAction<boolean>>;
  setRunActive: Dispatch<SetStateAction<boolean>>;
  refreshRuntimeState: () => Promise<void>;
  refreshSnapshot: () => Promise<void>;
  refreshFiles: (path?: string) => Promise<void>;
  explainErrorFromEvent: (event: RuntimeEvent) => Promise<void>;
  stateRef: MutableRefObject<WorkbenchState>;
}) {
  return useCallback(
    async (event: RuntimeEvent) => {
      // text_delta events are handled entirely by local streamingText state.
      // Dispatching them to the reducer creates a new state.timeline array on
      // every token (~20/s), causing the entire component tree to re-render.
      if (event.type === "text_delta") {
        const payload = event.payload as { text?: string };
        if (payload.text) setStreamingText((prev) => prev + payload.text);
        return;
      }
      dispatch({ type: "runtime_event", event });
      if (event.type === "run_started") {
        setSubmittingMessage(false);
        setRunActive(true);
        await refreshRuntimeState();
      }
      if (event.type === "permission_request") {
        setSubmittingMessage(false);
      }
      if (
        [
          "assistant_message_completed",
          "tool_result",
          "usage_updated",
          "checkpoint_created",
          "file_change",
        ].includes(event.type)
      ) {
        await refreshSnapshot();
      }
      if (event.type === "file_change") {
        await refreshFiles(stateRef.current.currentDirectory);
      }
      if (["error", "interrupted", "cancelled", "done"].includes(event.type)) {
        setRunActive(false);
        setStreamingText("");
        if (["error", "interrupted"].includes(event.type)) {
          await explainErrorFromEvent(event);
        }
        await refreshRuntimeState();
      }
    },
    [
      dispatch,
      explainErrorFromEvent,
      refreshFiles,
      refreshRuntimeState,
      refreshSnapshot,
      setRunActive,
      setStreamingText,
      setSubmittingMessage,
      stateRef,
    ],
  );
}
