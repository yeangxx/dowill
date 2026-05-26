import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();

vi.mock("@tauri-apps/api/core", () => ({
  invoke,
}));

describe("ipc api", () => {
  beforeEach(() => {
    invoke.mockReset();
    Object.defineProperty(window, "__TAURI_INTERNALS__", {
      configurable: true,
      value: { invoke: vi.fn() },
    });
  });

  it("requests all session events when loading full history", async () => {
    invoke.mockResolvedValueOnce({
      session_id: "session-1",
      messages: [],
      checkpoints: [],
      events: [],
    });
    const { api } = await import("../ipc");

    await api.getSessionHistory("session-1", undefined, true);

    expect(invoke).toHaveBeenCalledWith("get_session_history", {
      sessionId: "session-1",
      eventTail: undefined,
      includeAllEvents: true,
    });
  });

  it("requests manual session event compaction through the backend command", async () => {
    invoke
      .mockResolvedValueOnce({
        path: "sessions/session-1/events.jsonl",
        original_event_count: 12_003,
        retained_event_count: 3,
        pruned_noop_event_count: 12_000,
        invalid_line_count: 0,
        original_log_bytes: 1_200_000,
        retained_log_bytes: 512,
        dry_run: true,
      })
      .mockResolvedValueOnce({
        path: "sessions/session-1/events.jsonl",
        backup_path: "sessions/session-1/events.noop-20260521.bak",
        original_event_count: 12_003,
        retained_event_count: 3,
        pruned_noop_event_count: 12_000,
        invalid_line_count: 0,
        original_log_bytes: 1_200_000,
        retained_log_bytes: 512,
        dry_run: false,
      });
    const { api } = await import("../ipc");

    await api.compactSessionEvents("session-1");
    await api.compactSessionEvents("session-1", { apply: true });

    expect(invoke).toHaveBeenNthCalledWith(1, "compact_session_events", {
      input: {
        session_id: "session-1",
        dry_run: true,
        apply: undefined,
      },
    });
    expect(invoke).toHaveBeenNthCalledWith(2, "compact_session_events", {
      input: {
        session_id: "session-1",
        dry_run: false,
        apply: true,
      },
    });
  });

  it("uses Tauri direct command argument names for plan approval", async () => {
    invoke.mockResolvedValueOnce({
      session_id: "session-1",
      id: "plan-2",
      run_id: "run-2",
      revision: 1,
      goal: "second plan",
      updated_at: "2026-05-01T00:00:00Z",
      steps: [],
    });
    const { api } = await import("../ipc");

    await api.approveTaskPlan("session-1", "plan-2", 1);

    expect(invoke).toHaveBeenCalledWith("approve_task_plan", {
      sessionId: "session-1",
      planId: "plan-2",
      revision: 1,
    });
  });

  it("submits typed task run actions through one IPC command", async () => {
    invoke.mockResolvedValueOnce({
      session_id: "session-1",
      run_id: "run-2",
    });
    const { api } = await import("../ipc");

    await api.submitTaskRunAction("session-1", "run-2", {
      type: "approve_plan",
      plan_id: "plan-2",
      revision: 1,
    });

    expect(invoke).toHaveBeenCalledWith("submit_task_run_action", {
      input: {
        session_id: "session-1",
        run_id: "run-2",
        action: {
          type: "approve_plan",
          plan_id: "plan-2",
          revision: 1,
        },
      },
    });
  });

  it("submits cancel task run actions through the unified IPC command", async () => {
    invoke.mockResolvedValueOnce({
      session_id: "session-1",
      run_id: "run-2",
    });
    const { api } = await import("../ipc");

    await api.submitTaskRunAction("session-1", "run-2", {
      type: "cancel_run",
      plan_id: "plan-2",
      revision: 1,
      reason: "stop",
    });

    expect(invoke).toHaveBeenCalledWith("submit_task_run_action", {
      input: {
        session_id: "session-1",
        run_id: "run-2",
        action: {
          type: "cancel_run",
          plan_id: "plan-2",
          revision: 1,
          reason: "stop",
        },
      },
    });
  });

  it("submits option selection and failed-step retry actions through the unified IPC command", async () => {
    invoke
      .mockResolvedValueOnce({
        session_id: "session-1",
        run_id: "run-2",
      })
      .mockResolvedValueOnce({
        session_id: "session-1",
        run_id: "run-2",
      });
    const { api } = await import("../ipc");

    await api.submitTaskRunAction("session-1", "run-2", {
      type: "select_option",
      plan_id: "plan-2",
      revision: 3,
      clarification_id: "clarification-1",
      item_id: "scope",
      option_label: "Focused",
    });
    await api.submitTaskRunAction("session-1", "run-2", {
      type: "retry_failed_step",
      plan_id: "plan-2",
      revision: 3,
      step_id: "step-2",
      reason: "retry after fixing setup",
    });

    expect(invoke).toHaveBeenNthCalledWith(1, "submit_task_run_action", {
      input: {
        session_id: "session-1",
        run_id: "run-2",
        action: {
          type: "select_option",
          plan_id: "plan-2",
          revision: 3,
          clarification_id: "clarification-1",
          item_id: "scope",
          option_label: "Focused",
        },
      },
    });
    expect(invoke).toHaveBeenNthCalledWith(2, "submit_task_run_action", {
      input: {
        session_id: "session-1",
        run_id: "run-2",
        action: {
          type: "retry_failed_step",
          plan_id: "plan-2",
          revision: 3,
          step_id: "step-2",
          reason: "retry after fixing setup",
        },
      },
    });
  });

  it("uses Tauri direct command argument names for plan reads and stop", async () => {
    invoke.mockResolvedValueOnce(undefined).mockResolvedValueOnce(undefined);
    const { api } = await import("../ipc");

    await api.getTaskPlan("session-1");
    await api.stopGeneration("session-1");

    expect(invoke).toHaveBeenNthCalledWith(1, "get_task_plan", {
      sessionId: "session-1",
    });
    expect(invoke).toHaveBeenNthCalledWith(2, "stop_generation", {
      sessionId: "session-1",
    });
  });

  it("reads artifacts by session and bounded byte range", async () => {
    invoke.mockResolvedValueOnce({
      reference: {
        uri: "opend-artifact://session/session-1/abc",
        mime_type: "text/plain",
        size_bytes: 12,
        sha256: "abc",
      },
      bytes_base64: "aGVsbG8=",
      offset: 4,
      bytes_read: 5,
      eof: false,
    });
    const { api } = await import("../ipc");

    await api.readArtifact("opend-artifact://session/session-1/abc", "session-1", 4, 5);

    expect(invoke).toHaveBeenCalledWith("read_artifact", {
      input: {
        uri: "opend-artifact://session/session-1/abc",
        session_id: "session-1",
        offset: 4,
        limit: 5,
      },
    });
  });
});
