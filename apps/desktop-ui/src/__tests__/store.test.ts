import { describe, expect, it, vi, beforeEach } from "vitest";
import {
  applyRuntimeEvent,
  createEmptyWorkspace,
  createInitialState,
  getInitialTheme,
  persistTheme,
  workbenchReducer,
} from "../store";
import { getInitialLocale, persistLocale, t } from "../i18n";
import type { DesktopAppState, RuntimeEvent, TaskPlan } from "../types";

describe("workbench state", () => {
  beforeEach(() => {
    localStorage.clear();
    document.documentElement.dataset.theme = "";
  });

  it("appends runtime events and tracks permission resolution", () => {
    const request: RuntimeEvent = {
      type: "permission_request",
      payload: { id: "perm-1", action: "write", risk: "write" },
    };
    const resolved: RuntimeEvent = {
      type: "permission_resolved",
      payload: { request_id: "perm-1" },
    };
    const blocked = applyRuntimeEvent(createEmptyWorkspace(), request);
    expect(blocked.pendingPermission).toEqual(request);
    expect(blocked.activeInspectorTab).toBe("plan");

    const cleared = applyRuntimeEvent(blocked, resolved);
    expect(cleared.pendingPermission).toBeUndefined();
    expect(cleared.timeline).toHaveLength(2);
  });

  it("keeps the run active for recoverable progress narration but stops on recoverable interruption", () => {
    const base = applyRuntimeEvent(createEmptyWorkspace(), {
      type: "run_started",
      session_id: "session-1",
      payload: { input: "inspect project" },
    });
    const narrated = applyRuntimeEvent(base, {
      type: "agent_status",
      session_id: "session-1",
      payload: {
        phase: "progress_narration",
        summary: "I will inspect files before editing.",
        recoverable: true,
        source: "runtime",
      },
    });
    const interrupted = applyRuntimeEvent(narrated, {
      type: "agent_status",
      session_id: "session-1",
      payload: {
        phase: "recoverable_interrupted",
        summary: "Model timeout, progress can be resumed.",
        recoverable: true,
        source: "model_timeout",
      },
    });

    expect(base.runActive).toBe(true);
    expect(narrated.runActive).toBe(true);
    expect(interrupted.runActive).toBe(false);
  });

  it("marks realtime tool activity as an active run even when run_started is delayed", () => {
    const active = applyRuntimeEvent(createEmptyWorkspace(), {
      type: "engine_call_started",
      session_id: "session-1",
      payload: {
        engine_call: {
          id: "read-1",
          name: "read_file",
          arguments: { path: "src/App.tsx" },
        },
      },
    });

    expect(active.runActive).toBe(true);
  });

  it("does not reactivate a completed run when the terminal run activity arrives after done", () => {
    const started = applyRuntimeEvent(createEmptyWorkspace(), {
      type: "run_started",
      run_id: "run-1",
      session_id: "session-1",
      payload: { input: "hello" },
    });
    const done = applyRuntimeEvent(started, {
      type: "done",
      run_id: "run-1",
      session_id: "session-1",
      payload: { message: { content: "final answer" } },
    });
    const activity = applyRuntimeEvent(done, {
      type: "run_activity",
      run_id: "run-1",
      session_id: "session-1",
      payload: {
        activity_id: "run:run-1:final",
        kind: "final_response",
        status: "succeeded",
        title: "Final response ready",
        visibility: "summary",
      },
    });

    expect(done.runActive).toBe(false);
    expect(activity.runActive).toBe(false);
    expect(activity.liveRuns["run-1"]?.active).toBe(false);
    expect(activity.liveRuns["run-1"]?.terminalStatus).toBe("succeeded");
  });

  it("keeps the run active when a non-terminal tool activity succeeds", () => {
    const started = applyRuntimeEvent(createEmptyWorkspace(), {
      type: "run_started",
      run_id: "run-1",
      session_id: "session-1",
      payload: { input: "inspect files" },
    });
    const readSucceeded = applyRuntimeEvent(started, {
      type: "run_activity",
      run_id: "run-1",
      session_id: "session-1",
      payload: {
        activity_id: "tool:read-1",
        kind: "file_read",
        status: "succeeded",
        title: "Read file",
        target: "src/main.ts",
        visibility: "user",
      },
    });

    expect(readSucceeded.runActive).toBe(true);
    expect(readSucceeded.liveRuns["run-1"]?.active).toBe(true);
    expect(readSucceeded.liveRuns["run-1"]?.terminalStatus).toBeUndefined();
  });

  it("localizes backend run activity text before storing user-visible progress", () => {
    persistLocale("zh-CN");
    const state = applyRuntimeEvent(createEmptyWorkspace(), {
      type: "run_activity",
      run_id: "run-1",
      session_id: "session-1",
      payload: {
        activity_id: "run:run-1:request",
        kind: "request",
        status: "running",
        title: "Request submitted",
        detail: "Runtime accepted the task",
        visibility: "user",
      },
    });

    const activity = state.liveRuns["run-1"]?.activities[0];
    expect(activity?.title).toBe(t("activityRequestAccepted"));
    expect(activity?.detail).toBe(t("activityRequestAccepted"));
    expect(activity?.title).not.toBe("Request submitted");
    expect(state.liveRuns["run-1"]?.summary).toBe(t("activityRequestAccepted"));
  });

  it("uses Chinese as the default locale when no locale is saved", () => {
    expect(getInitialLocale()).toBe("zh-CN");
    expect(t("runTraceThinking")).toBe("正在思考");
  });

  it("drops stale permission prompts after a terminal event", () => {
    const request: RuntimeEvent = {
      type: "permission_request",
      session_id: "session-1",
      payload: { id: "perm-1", action: "write", risk: "write" },
    };
    const blocked = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const afterRequest = workbenchReducer(blocked, {
      type: "runtime_event",
      event: request,
    });
    const stopped = workbenchReducer(afterRequest, {
      type: "runtime_event",
      event: {
        type: "cancelled",
        session_id: "session-1",
        payload: { message: "Stopped" },
      },
    });
    const state = workbenchReducer(createInitialState("light"), {
      type: "set_snapshot",
      snapshot: {
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [
          request,
          {
            type: "cancelled",
            session_id: "session-1",
            payload: { message: "Stopped" },
          },
        ],
      },
    });

    expect(stopped.sessionWorkspaces["session-1"]?.pendingPermission).toBeUndefined();
    expect(state.sessionWorkspaces["session-1"]?.pendingPermission).toBeUndefined();
  });

  it("ignores no-op engine call delta runtime events without changing state", () => {
    const state = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const next = workbenchReducer(state, {
      type: "runtime_event",
      event: {
        type: "engine_call_delta",
        session_id: "session-1",
        payload: {
          index: 0,
          id: "pending",
          arguments_delta: "",
        },
      },
    });

    expect(next).toBe(state);
    expect(next.sessionWorkspaces["session-1"]?.timeline ?? []).toHaveLength(0);
  });

  it("stores inspector tab state for a project before a session exists", () => {
    const app: DesktopAppState = {
      app_name: "OpenD",
      app_version: "0.1.0",
      app_identifier: "dev.opend",
      project_path: "F:/workspace/testspace/test2",
      model: "gpt-test",
      permission_mode: "ask",
      authorization_level: "auto",
      logs_dir: "logs",
      crash_dir: "crashes",
    };
    const loaded = workbenchReducer(createInitialState("light"), {
      type: "set_app",
      app,
    });
    const switched = workbenchReducer(loaded, {
      type: "set_inspector_tab",
      tab: "files",
    });

    expect(switched.sessionWorkspaces.__project__?.activeInspectorTab).toBe(
      "files",
    );
  });

  it("stores visible runtime errors but keeps user cancellation out of the error banner", () => {
    const failed = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const afterError = workbenchReducer(failed, {
      type: "runtime_event",
      event: {
        type: "error",
        session_id: "session-1",
        payload: { envelope: { code: "tool_failed", message: "Tool failed" } },
      },
    });
    expect(afterError.sessionWorkspaces["session-1"]?.error).toBe(
      "tool_failed: Tool failed",
    );

    const cancelled = workbenchReducer(afterError, {
      type: "runtime_event",
      event: {
        type: "cancelled",
        session_id: "session-1",
        payload: { message: "Stopped" },
      },
    });
    expect(cancelled.sessionWorkspaces["session-1"]?.error).toBe("");
    expect(
      cancelled.sessionWorkspaces["session-1"]?.errorDiagnostic,
    ).toBeUndefined();
    expect(
      cancelled.sessionWorkspaces["session-1"]?.pendingPermission,
    ).toBeUndefined();

    const interrupted = workbenchReducer(cancelled, {
      type: "runtime_event",
      event: {
        type: "interrupted",
        session_id: "session-1",
        payload: { envelope: { code: "model", message: "stream failed" } },
      },
    });
    expect(interrupted.sessionWorkspaces["session-1"]?.error).toBe(
      "model: stream failed",
    );
  });

  it("clears streamed narration when the run enters tool execution", () => {
    const initial = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const streaming = workbenchReducer(initial, {
      type: "append_streaming_text",
      sessionId: "session-1",
      text: "I will inspect the project first.",
    });
    const toolStarted = workbenchReducer(streaming, {
      type: "runtime_event",
      event: {
        type: "engine_call_started",
        session_id: "session-1",
        payload: {
          engine_call: {
            id: "read-1",
            name: "read_file",
            arguments: { path: "src/App.tsx" },
          },
        },
      },
    });

    expect(streaming.sessionWorkspaces["session-1"]?.streamingText).toContain(
      "inspect the project",
    );
    expect(toolStarted.sessionWorkspaces["session-1"]?.streamingText).toBe("");
    expect(toolStarted.sessionWorkspaces["session-1"]?.runActive).toBe(true);
  });

  it("keeps streamed answer text visible when a run is cancelled", () => {
    const initial = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const streaming = workbenchReducer(initial, {
      type: "append_streaming_text",
      sessionId: "session-1",
      text: "Partial answer before stop.",
    });
    const cancelled = workbenchReducer(streaming, {
      type: "runtime_event",
      event: {
        type: "cancelled",
        session_id: "session-1",
        payload: { message: "Stopped" },
      },
    });
    const cleared = workbenchReducer(cancelled, {
      type: "clear_transient_run_state",
      sessionId: "session-1",
      preserveStreamingText: true,
    });

    expect(cancelled.sessionWorkspaces["session-1"]?.streamingText).toBe(
      "Partial answer before stop.",
    );
    expect(cancelled.sessionWorkspaces["session-1"]?.runActive).toBe(false);
    expect(cleared.sessionWorkspaces["session-1"]?.streamingText).toBe(
      "Partial answer before stop.",
    );
    expect(cleared.sessionWorkspaces["session-1"]?.pendingAssistantDraft).toBe("");
  });

  it("clears stale run identity when clearing transient state for stop", () => {
    const initial = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const running = workbenchReducer(initial, {
      type: "runtime_event",
      event: {
        type: "run_started",
        run_id: "run-old",
        session_id: "session-1",
        payload: { input: "old task" },
      },
    });
    const streaming = workbenchReducer(running, {
      type: "append_streaming_text",
      sessionId: "session-1",
      runId: "run-old",
      text: "old progress",
    });
    const permission = workbenchReducer(streaming, {
      type: "runtime_event",
      event: {
        type: "permission_request",
        run_id: "run-old",
        session_id: "session-1",
        payload: { id: "perm-old", action: "write", risk: "write" },
      },
    });

    const cleared = workbenchReducer(permission, {
      type: "clear_transient_run_state",
      sessionId: "session-1",
      preserveStreamingText: true,
      clearRunIdentity: true,
    });

    const workspace = cleared.sessionWorkspaces["session-1"];
    expect(workspace?.streamingText).toBe("old progress");
    expect(workspace?.pendingPermission).toBeUndefined();
    expect(workspace?.activeRunId).toBeUndefined();
    expect(workspace?.liveRuns).toEqual({});
    expect(workspace?.runActive).toBe(false);
  });

  it("commits preserved streamed text before starting the next local run", () => {
    const initial = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const streaming = workbenchReducer(initial, {
      type: "append_streaming_text",
      sessionId: "session-1",
      text: "Partial interrupted answer.",
    });
    const interrupted = workbenchReducer(streaming, {
      type: "runtime_event",
      event: {
        type: "interrupted",
        session_id: "session-1",
        payload: { message: "interrupted" },
      },
    });
    const cleared = workbenchReducer(interrupted, {
      type: "clear_transient_run_state",
      sessionId: "session-1",
      commitStreamingText: true,
    });
    const submitted = workbenchReducer(cleared, {
      type: "local_run_submitted",
      sessionId: "session-1",
      message: "next question",
    });
    const refreshed = workbenchReducer(submitted, {
      type: "set_snapshot",
      snapshot: {
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "next question",
            timestamp: "2026-05-01T00:00:03Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [],
      },
    });

    expect(submitted.sessionWorkspaces["session-1"]?.streamingText).toBe("");
    expect(
      submitted.sessionWorkspaces["session-1"]?.messages.map((message) => message.content),
    ).toEqual(["Partial interrupted answer.", "next question"]);
    expect(
      refreshed.sessionWorkspaces["session-1"]?.messages.map((message) => message.content),
    ).toEqual(["Partial interrupted answer.", "next question"]);
  });

  it("does not commit streamed tool-call drafts before starting the next local run", () => {
    const initial = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const streaming = workbenchReducer(initial, {
      type: "append_streaming_text",
      sessionId: "session-1",
      text: 'I will inspect files. [{"name":"read_file","arguments":{"path":"README.md"}}]',
    });
    const interrupted = workbenchReducer(streaming, {
      type: "runtime_event",
      event: {
        type: "interrupted",
        session_id: "session-1",
        payload: { message: "interrupted" },
      },
    });
    const cleared = workbenchReducer(interrupted, {
      type: "clear_transient_run_state",
      sessionId: "session-1",
      commitStreamingText: true,
    });
    const submitted = workbenchReducer(cleared, {
      type: "local_run_submitted",
      sessionId: "session-1",
      message: "next question",
    });
    const refreshed = workbenchReducer(submitted, {
      type: "set_snapshot",
      snapshot: {
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "next question",
            timestamp: "2026-05-01T00:00:03Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [],
      },
    });

    expect(
      submitted.sessionWorkspaces["session-1"]?.messages.map((message) => message.content),
    ).toEqual(["next question"]);
    expect(
      refreshed.sessionWorkspaces["session-1"]?.messages.map((message) => message.content),
    ).toEqual(["next question"]);
  });

  it("commits streamed progress narration before starting the next local run", () => {
    const initial = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const streaming = workbenchReducer(initial, {
      type: "append_streaming_text",
      sessionId: "session-1",
      text: "I will inspect the project files first.",
    });
    const interrupted = workbenchReducer(streaming, {
      type: "runtime_event",
      event: {
        type: "interrupted",
        session_id: "session-1",
        payload: { message: "interrupted" },
      },
    });
    const submitted = workbenchReducer(interrupted, {
      type: "local_run_submitted",
      sessionId: "session-1",
      message: "next question",
    });

    expect(
      submitted.sessionWorkspaces["session-1"]?.messages.map((message) => message.content),
    ).toEqual(["I will inspect the project files first.", "next question"]);
  });

  it("does not let stale cancellation clear a newly submitted local run", () => {
    const initial = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const oldStarted = workbenchReducer(initial, {
      type: "runtime_event",
      event: {
        type: "run_started",
        run_id: "run-old",
        session_id: "session-1",
        payload: { input: "old plan" },
      },
    });
    const locallyStopped = workbenchReducer(oldStarted, {
      type: "clear_transient_run_state",
      sessionId: "session-1",
      clearRunIdentity: true,
    });
    const submitted = workbenchReducer(locallyStopped, {
      type: "local_run_submitted",
      sessionId: "session-1",
      message: "你好啊",
    });
    const staleCancelled = workbenchReducer(submitted, {
      type: "runtime_event",
      event: {
        type: "cancelled",
        run_id: "run-old",
        session_id: "session-1",
        payload: { run_id: "run-old", message: "user stopped generation" },
      },
    });

    const workspace = staleCancelled.sessionWorkspaces["session-1"];
    expect(workspace?.submittedMessage?.content).toBe("你好啊");
    expect(workspace?.runActive).toBe(true);
    expect(
      workspace?.timeline.some(
        (event) =>
          event.type === "agent_status" &&
          (event.payload as { source?: string }).source === "frontend",
      ),
    ).toBe(true);
  });

  it("retains completed run trace activity when the final snapshot only contains terminal events", () => {
    const initial = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const started = workbenchReducer(initial, {
      type: "runtime_event",
      event: {
        id: "event-started",
        type: "run_started",
        run_id: "run-1",
        session_id: "session-1",
        sequence: 1,
        timestamp: "2026-05-01T00:00:01Z",
        payload: { input: "inspect README" },
      },
    });
    const read = workbenchReducer(started, {
      type: "runtime_event",
      event: {
        id: "event-read",
        type: "run_activity",
        run_id: "run-1",
        session_id: "session-1",
        sequence: 2,
        timestamp: "2026-05-01T00:00:02Z",
        payload: {
          activity_id: "tool:read-1",
          kind: "file_read",
          status: "succeeded",
          title: "Read file",
          target: "README.md",
          visibility: "user",
          engine_call_id: "read-1",
        },
      },
    });
    const refreshed = workbenchReducer(read, {
      type: "set_snapshot",
      snapshot: {
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "inspect README",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "final answer",
            timestamp: "2026-05-01T00:00:04Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            id: "event-done",
            type: "done",
            run_id: "run-1",
            session_id: "session-1",
            sequence: 3,
            timestamp: "2026-05-01T00:00:03Z",
            payload: { message: { content: "final answer" } },
          },
          {
            id: "event-final",
            type: "run_activity",
            run_id: "run-1",
            session_id: "session-1",
            sequence: 4,
            timestamp: "2026-05-01T00:00:04Z",
            payload: {
              activity_id: "run:run-1:final",
              kind: "final_response",
              status: "succeeded",
              title: "Final response ready",
              visibility: "summary",
            },
          },
        ],
      },
    });

    const timeline = refreshed.sessionWorkspaces["session-1"]?.timeline ?? [];
    expect(
      timeline.some(
        (event) =>
          event.type === "run_activity" &&
          (event.payload as { activity_id?: string }).activity_id === "tool:read-1",
      ),
    ).toBe(true);
    expect(
      timeline.some(
        (event) =>
          event.type === "run_activity" &&
          (event.payload as { activity_id?: string }).activity_id === "run:run-1:final",
      ),
    ).toBe(true);
  });

  it("does not drop old local run traces when a later run snapshot arrives", () => {
    const initial = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const oldStarted = workbenchReducer(initial, {
      type: "runtime_event",
      event: {
        id: "run-1-start",
        type: "run_started",
        run_id: "run-1",
        session_id: "session-1",
        sequence: 1,
        timestamp: "2026-05-01T00:00:00Z",
        payload: { input: "1111" },
      },
    });
    const oldCompleted = workbenchReducer(oldStarted, {
      type: "runtime_event",
      event: {
        id: "run-1-completed",
        type: "assistant_message_completed",
        run_id: "run-1",
        session_id: "session-1",
        sequence: 2,
        timestamp: "2026-05-01T00:00:02Z",
        payload: { message: { content: "answer 1111" } },
      },
    });
    const refreshed = workbenchReducer(oldCompleted, {
      type: "set_snapshot",
      snapshot: {
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "1111",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "answer 1111",
            timestamp: "2026-05-01T00:00:02Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "what products does OpenAI have?",
            timestamp: "2026-05-01T00:01:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "OpenAI products",
            timestamp: "2026-05-01T00:01:04Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            id: "run-2-start",
            type: "run_started",
            run_id: "run-2",
            session_id: "session-1",
            sequence: 1,
            timestamp: "2026-05-01T00:01:00Z",
            payload: { input: "what products does OpenAI have?" },
          },
          {
            id: "run-2-done",
            type: "done",
            run_id: "run-2",
            session_id: "session-1",
            sequence: 2,
            timestamp: "2026-05-01T00:01:04Z",
            payload: { message: { content: "OpenAI products" } },
          },
        ],
      },
    });

    const timeline = refreshed.sessionWorkspaces["session-1"]?.timeline ?? [];
    expect(timeline.some((event) => event.id === "run-1-start")).toBe(true);
    expect(timeline.some((event) => event.id === "run-1-completed")).toBe(true);
    expect(timeline.some((event) => event.id === "run-2-done")).toBe(true);
  });

  it("keeps full historical runtime events instead of trimming old run traces", () => {
    const events: RuntimeEvent[] = [];
    for (let run = 1; run <= 180; run += 1) {
      const timestampPrefix = `2026-05-01T${String(Math.floor(run / 60)).padStart(2, "0")}:${String(run % 60).padStart(2, "0")}`;
      events.push(
        {
          id: `run-${run}-start`,
          type: "run_started",
          run_id: `run-${run}`,
          session_id: "session-1",
          sequence: 1,
          timestamp: `${timestampPrefix}:00Z`,
          payload: { input: `question ${run}` },
        },
        {
          id: `run-${run}-done`,
          type: "done",
          run_id: `run-${run}`,
          session_id: "session-1",
          sequence: 2,
          timestamp: `${timestampPrefix}:01Z`,
          payload: { message: { content: `answer ${run}` } },
        },
        {
          id: `run-${run}-final`,
          type: "run_activity",
          run_id: `run-${run}`,
          session_id: "session-1",
          sequence: 3,
          timestamp: `${timestampPrefix}:02Z`,
          payload: {
            activity_id: `run:run-${run}:final`,
            kind: "final_response",
            status: "succeeded",
            title: "Final response ready",
            visibility: "summary",
          },
        },
      );
    }

    const state = workbenchReducer(createInitialState("light"), {
      type: "set_snapshot",
      snapshot: {
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "question 1",
            timestamp: "2026-05-01T00:01:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "answer 1",
            timestamp: "2026-05-01T00:01:01Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "question 180",
            timestamp: "2026-05-01T03:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "answer 180",
            timestamp: "2026-05-01T03:00:01Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events,
      },
    });

    const timeline = state.sessionWorkspaces["session-1"]?.timeline ?? [];
    expect(timeline).toHaveLength(events.length);
    expect(timeline.some((event) => event.id === "run-1-start")).toBe(true);
    expect(timeline.some((event) => event.id === "run-180-final")).toBe(true);
  });

  it("stores snapshot plan history alongside the current plan", () => {
    const firstPlan: TaskPlan = {
      id: "plan-1",
      run_id: "run-1",
      goal: "Inspect project",
      status: "done",
      revision: 1,
      updated_at: "2026-05-01T00:00:01Z",
      steps: [{ id: 1, step_id: "inspect", title: "Inspect", status: "done" }],
    };
    const secondPlan: TaskPlan = {
      id: "plan-2",
      run_id: "run-2",
      goal: "Apply change",
      status: "running",
      revision: 1,
      updated_at: "2026-05-01T00:01:01Z",
      steps: [
        { id: 1, step_id: "apply", title: "Apply", status: "running" },
      ],
    };

    const withHistory = workbenchReducer(createInitialState("light"), {
      type: "set_snapshot",
      snapshot: {
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
        plan: secondPlan,
        plans: [firstPlan, secondPlan],
      },
    });
    const legacy = workbenchReducer(createInitialState("light"), {
      type: "set_snapshot",
      snapshot: {
        session_id: "session-legacy",
        messages: [],
        checkpoints: [],
        events: [],
        plan: firstPlan,
      },
    });

    expect(withHistory.sessionWorkspaces["session-1"]?.plan?.id).toBe("plan-2");
    expect(
      withHistory.sessionWorkspaces["session-1"]?.plans.map((plan) => plan.id),
    ).toEqual(["plan-1", "plan-2"]);
    expect(
      legacy.sessionWorkspaces["session-legacy"]?.plans.map((plan) => plan.id),
    ).toEqual(["plan-1"]);
  });

  it("does not restore stale permission prompts when authorization_level is full", () => {
    const request: RuntimeEvent = {
      type: "permission_request",
      session_id: "session-1",
      payload: { id: "perm-1", action: "write", risk: "write" },
    };
    // Simulate bootstrap with full authorization and an unresolved permission in history.
    const state = workbenchReducer(createInitialState("light"), {
      type: "bootstrap",
      app: {
        app_name: "OpenD",
        app_version: "0.1.0",
        app_identifier: "com.opend",
        project_path: "/tmp/project",
        permission_mode: "ask",
        authorization_level: "full",
        model: "test",
        logs_dir: "/tmp/logs",
        crash_dir: "/tmp/crash",
      } as any,
      snapshot: {
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [request],
      },
      sessions: [],
      files: [],
    });
    expect(state.sessionWorkspaces["session-1"]?.pendingPermission).toBeUndefined();
  });

  it("does not keep showing new permission prompts after switching authorization_level to full", () => {
    const app = {
      app_name: "OpenD",
      app_version: "0.1.0",
      app_identifier: "com.opend",
      project_path: "/tmp/project",
      permission_mode: "ask",
      authorization_level: "auto",
      model: "test",
      logs_dir: "/tmp/logs",
      crash_dir: "/tmp/crash",
    } as any;
    const request: RuntimeEvent = {
      type: "permission_request",
      session_id: "session-1",
      payload: { id: "perm-2", action: "write", risk: "write" },
    };

    const base = workbenchReducer(createInitialState("light"), {
      type: "bootstrap",
      app,
      snapshot: {
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
      },
      sessions: [],
      files: [],
    });
    const full = workbenchReducer(base, {
      type: "apply_authorization_level",
      app,
      authorizationLevel: "full",
    });
    const next = workbenchReducer(full, {
      type: "runtime_event",
      event: request,
    });

    expect(next.sessionWorkspaces["session-1"]?.pendingPermission).toBeUndefined();
  });

  it("restores stale permission prompts when authorization_level is not full", () => {
    const request: RuntimeEvent = {
      type: "permission_request",
      session_id: "session-1",
      payload: { id: "perm-1", action: "write", risk: "write" },
    };
    const state = workbenchReducer(createInitialState("light"), {
      type: "bootstrap",
      app: {
        app_name: "OpenD",
        app_version: "0.1.0",
        app_identifier: "com.opend",
        project_path: "/tmp/project",
        permission_mode: "ask",
        authorization_level: "auto",
        model: "test",
        logs_dir: "/tmp/logs",
        crash_dir: "/tmp/crash",
      } as any,
      snapshot: {
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [request],
      },
      sessions: [],
      files: [],
    });
    expect(state.sessionWorkspaces["session-1"]?.pendingPermission).toEqual(
      request,
    );
  });

  it("does not restore plan-scoped permission prompts from snapshots", () => {
    const request: RuntimeEvent = {
      type: "permission_request",
      session_id: "session-1",
      payload: {
        id: "perm-plan",
        mode: "plan",
        action: "write",
        risk: "write",
      },
    };

    const state = workbenchReducer(createInitialState("light"), {
      type: "bootstrap",
      app: {
        app_name: "OpenD",
        app_version: "0.1.0",
        app_identifier: "com.opend",
        project_path: "/tmp/project",
        permission_mode: "ask",
        authorization_level: "auto",
        model: "test",
        logs_dir: "/tmp/logs",
        crash_dir: "/tmp/crash",
      } as any,
      snapshot: {
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [request],
      },
      sessions: [],
      files: [],
    });

    expect(state.sessionWorkspaces["session-1"]?.pendingPermission).toBeUndefined();
  });

  it("does not let app refresh override the user-selected session", () => {
    const app = {
      app_name: "OpenD",
      app_version: "0.1.0",
      app_identifier: "dev.opend",
      project_path: "/tmp/project-a",
      current_session_id: "session-1",
      active_run: false,
      model: "test",
      permission_mode: "ask",
      authorization_level: "auto",
      logs_dir: "/tmp/logs",
      crash_dir: "/tmp/crash",
    } as DesktopAppState;
    const selected = workbenchReducer(
      workbenchReducer(createInitialState("light"), {
        type: "bootstrap",
        app,
        snapshot: {
          session_id: "session-1",
          messages: [],
          checkpoints: [],
          events: [],
        },
        sessions: [],
        files: [],
      }),
      {
        type: "set_selected_session",
        sessionId: "session-2",
        projectPath: "/tmp/project-b",
      },
    );

    const afterAppRefresh = workbenchReducer(selected, {
      type: "set_app",
      app: {
        ...app,
        current_session_id: "session-1",
      },
    });
    const afterRuntimeRefresh = workbenchReducer(afterAppRefresh, {
      type: "set_runtime_state",
      app: {
        ...app,
        current_session_id: "session-1",
      },
      snapshot: {
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
      },
    });

    expect(afterAppRefresh.selectedSessionId).toBe("session-2");
    expect(afterRuntimeRefresh.selectedSessionId).toBe("session-2");
  });

  it("keeps optimistic submitted status until backend lifecycle events arrive", () => {
    const initial = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const submitted = workbenchReducer(initial, {
      type: "local_run_submitted",
      sessionId: "session-1",
      message: "implement workflow change",
    });

    expect(submitted.sessionWorkspaces["session-1"]?.runActive).toBe(true);
    expect(submitted.sessionWorkspaces["session-1"]?.timeline.at(-1)?.type).toBe(
      "agent_status",
    );

    const emptySnapshot = workbenchReducer(submitted, {
      type: "set_snapshot",
      snapshot: {
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
      },
    });

    expect(emptySnapshot.sessionWorkspaces["session-1"]?.timeline).toHaveLength(1);
    expect(emptySnapshot.sessionWorkspaces["session-1"]?.timeline[0].type).toBe(
      "agent_status",
    );

    const backendQueued = workbenchReducer(emptySnapshot, {
      type: "runtime_event",
      event: {
        id: "event-queued",
        type: "agent_status",
        session_id: "session-1",
        payload: {
          phase: "queued",
          summary: "Request queued",
          source: "runtime",
          recoverable: false,
          stage: "queued",
          run_id: "run-1",
        },
      },
    });

    expect(backendQueued.sessionWorkspaces["session-1"]?.timeline).toHaveLength(1);
    expect(
      backendQueued.sessionWorkspaces["session-1"]?.timeline[0].payload.source,
    ).toBe("runtime");
    expect(backendQueued.sessionWorkspaces["session-1"]?.runActive).toBe(true);

    const realRun = workbenchReducer(backendQueued, {
      type: "set_snapshot",
      snapshot: {
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [
          {
            id: "event-queued",
            type: "agent_status",
            session_id: "session-1",
            payload: {
              phase: "queued",
              summary: "Request queued",
              source: "runtime",
              recoverable: false,
              stage: "queued",
              run_id: "run-1",
            },
          },
          {
            id: "event-started",
            type: "run_started",
            session_id: "session-1",
            sequence: 4,
            payload: { input: "implement workflow change" },
          },
        ],
      },
    });

    expect(realRun.sessionWorkspaces["session-1"]?.timeline).toHaveLength(2);
    expect(realRun.sessionWorkspaces["session-1"]?.timeline[0].type).toBe(
      "agent_status",
    );
    expect(realRun.sessionWorkspaces["session-1"]?.timeline[1].type).toBe(
      "run_started",
    );
  });

  it("starts a local submitted run without inheriting stale run progress", () => {
    const initial = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const oldRun = workbenchReducer(initial, {
      type: "runtime_event",
      event: {
        type: "run_started",
        run_id: "run-old",
        session_id: "session-1",
        payload: { input: "previous plan" },
      },
    });
    const oldDraft = workbenchReducer(oldRun, {
      type: "append_streaming_text",
      sessionId: "session-1",
      runId: "run-old",
      text: "old progress",
    });
    const oldPermission = workbenchReducer(oldDraft, {
      type: "runtime_event",
      event: {
        type: "permission_request",
        run_id: "run-old",
        session_id: "session-1",
        payload: { id: "perm-old", action: "write", risk: "write" },
      },
    });

    const submitted = workbenchReducer(oldPermission, {
      type: "local_run_submitted",
      sessionId: "session-1",
      message: "hello",
    });

    const workspace = submitted.sessionWorkspaces["session-1"];
    expect(workspace?.pendingPermission).toBeUndefined();
    expect(workspace?.activeRunId).toBeUndefined();
    expect(workspace?.liveRuns).toEqual({});
    expect(workspace?.timeline.at(-1)).toMatchObject({
      type: "agent_status",
      run_id: "__pending__",
      payload: {
        source: "frontend",
        run_id: "__pending__",
      },
    });
  });

  it("keeps optimistic submitted status after stale terminal snapshot events", () => {
    const initial = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const submitted = workbenchReducer(initial, {
      type: "local_run_submitted",
      sessionId: "session-1",
      message: "read the latest URL",
    });
    const refreshed = workbenchReducer(submitted, {
      type: "set_snapshot",
      snapshot: {
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "hello",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "Hello",
            timestamp: "2026-05-01T00:00:01Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            type: "run_started",
            session_id: "session-1",
            sequence: 1,
            timestamp: "2026-05-01T00:00:00Z",
            payload: { input: "hello" },
          },
          {
            type: "done",
            session_id: "session-1",
            sequence: 2,
            timestamp: "2026-05-01T00:00:01Z",
            payload: { message: { content: "Hello" } },
          },
        ],
      },
    });

    const timeline = refreshed.sessionWorkspaces["session-1"]?.timeline ?? [];
    expect(refreshed.sessionWorkspaces["session-1"]?.runActive).toBe(true);
    expect(timeline.at(-1)?.type).toBe("agent_status");
    expect(timeline.at(-1)?.payload).toMatchObject({
      phase: "submitted",
      source: "frontend",
    });
  });

  it("keeps a locally submitted repeated user message until the snapshot includes the new turn", () => {
    const initial = workbenchReducer(createInitialState("light"), {
      type: "bootstrap",
      app: {
        app_name: "OpenD",
        app_version: "0.1.0",
        app_identifier: "dev.opend",
        project_path: "/tmp/project",
        current_session_id: "session-1",
        active_run: false,
        model: "test",
        permission_mode: "ask",
        authorization_level: "auto",
        logs_dir: "/tmp/logs",
        crash_dir: "/tmp/crash",
      } as DesktopAppState,
      snapshot: {
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "Do you know OpenAI?",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "Yes",
            timestamp: "2026-05-01T00:00:01Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [],
      },
      sessions: [],
      files: [],
    });

    const submitted = workbenchReducer(initial, {
      type: "local_run_submitted",
      sessionId: "session-1",
      message: "Do you know OpenAI?",
    });
    const refreshed = workbenchReducer(submitted, {
      type: "set_snapshot",
      snapshot: {
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "Do you know OpenAI?",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "Yes",
            timestamp: "2026-05-01T00:00:01Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [],
      },
    });

    const workspace = refreshed.sessionWorkspaces["session-1"];
    expect(
      workspace?.messages.filter(
        (message) =>
          message.role === "user" &&
          message.content.trim() === "Do you know OpenAI?",
      ),
    ).toHaveLength(2);
    expect(workspace?.submittedMessage?.content).toBe("Do you know OpenAI?");
  });

  it("drops optimistic submitted status after a newer terminal snapshot event", () => {
    const initial = workbenchReducer(createInitialState("light"), {
      type: "set_selected_session",
      sessionId: "session-1",
    });
    const submitted = workbenchReducer(initial, {
      type: "local_run_submitted",
      sessionId: "session-1",
      message: "finish current task",
    });
    const completed = workbenchReducer(submitted, {
      type: "set_snapshot",
      snapshot: {
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [
          {
            type: "done",
            session_id: "session-1",
            sequence: 99,
            timestamp: "2999-01-01T00:00:00Z",
            payload: { message: { content: "done" } },
          },
        ],
      },
    });

    const timeline = completed.sessionWorkspaces["session-1"]?.timeline ?? [];
    expect(timeline.some((event) =>
      event.type === "agent_status" &&
      (event.payload as { source?: string }).source === "frontend"
    )).toBe(false);
  });

  it("uses localStorage theme overrides and persists toggles", () => {
    localStorage.setItem("opend.theme", "dark");
    expect(getInitialTheme()).toBe("dark");

    persistTheme("light");
    expect(localStorage.getItem("opend.theme")).toBe("light");
    expect(document.documentElement.dataset.theme).toBe("light");
  });

  it("falls back to matchMedia when no theme override exists", () => {
    vi.stubGlobal("matchMedia", vi.fn().mockReturnValue({ matches: false }));
    expect(getInitialTheme()).toBe("light");

    vi.stubGlobal("matchMedia", vi.fn().mockReturnValue({ matches: true }));
    expect(getInitialTheme()).toBe("dark");
    vi.unstubAllGlobals();
  });
});
