import { describe, expect, it } from "vitest";
import {
  buildRuntimeProjection,
  selectPendingPermission,
  selectRunDiagnostics,
  selectRuntimeProjectionView,
} from "../features/chat-runtime";
import type { RuntimeEvent } from "../types";

function event(
  sequence: number,
  type: string,
  payload: Record<string, unknown>,
): RuntimeEvent {
  return {
    id: `event-${sequence}`,
    run_id: "run-1",
    session_id: "session-1",
    sequence,
    timestamp: `2026-05-01T00:00:0${sequence}Z`,
    type,
    payload,
  };
}

function failedCommandResult(command: string, exitCode: number, message: string) {
  return {
    status: "error",
    summary: message,
    data: { command },
    artifacts: [{
      kind: "command",
      output: {
        stdout: "",
        stderr: message,
        exit_code: exitCode,
        timed_out: false,
        truncated: false,
      },
    }],
    effects: [{
      kind: "execute_command",
      command,
      exit_code: exitCode,
      timed_out: false,
    }],
    error: { message },
  };
}

describe("runtime projection selectors", () => {
  it("derives permission state from the replayed runtime projection", () => {
    const request = event(2, "permission_request", {
      id: "perm-1",
      action: { kind: "write", path: "src/App.tsx" },
      risk: "write",
      reason: "Apply generated patch",
    });
    const projection = buildRuntimeProjection([
      event(1, "run_started", { input: "edit app" }),
      request,
    ]);

    expect(selectPendingPermission(projection)?.id).toBe("event-2");
    expect(
      selectRuntimeProjectionView(projection, {
        messages: [],
        authorizationLevel: "auto",
      }).agentRunView.status,
    ).toBe("blocked");

    const resolved = buildRuntimeProjection([
      ...projection.orderedEvents,
      event(3, "permission_resolved", {
        request_id: "perm-1",
        decision: "allow",
      }),
    ]);
    expect(selectPendingPermission(resolved)).toBeUndefined();

    const fullAuth = selectRuntimeProjectionView(projection, {
      messages: [],
      authorizationLevel: "full",
    });
    expect(fullAuth.pendingPermission).toBeUndefined();
    expect(fullAuth.agentRunView.status).not.toBe("blocked");
  });

  it("drops stale permission prompts after a terminal replay event", () => {
    const projection = buildRuntimeProjection([
      event(1, "run_started", { input: "edit app" }),
      event(2, "permission_request", {
        id: "perm-1",
        action: { kind: "write", path: "src/App.tsx" },
        risk: "write",
      }),
      event(3, "run_activity", {
        activity_id: "run:run-1:error",
        kind: "error",
        status: "blocked",
        title: "Permission denied",
        detail: "User denied the write",
        visibility: "summary",
      }),
    ]);

    expect(selectPendingPermission(projection)).toBeUndefined();
    expect(selectRunDiagnostics(projection)?.status).toBe("blocked");
    expect(selectRunDiagnostics(projection)?.failureStage).toBe("error");
  });

  it("builds run diagnostics with failure stage, error code, tool, and permission evidence", () => {
    const projection = buildRuntimeProjection([
      event(1, "run_started", { input: "run tests" }),
      event(2, "agent_status", {
        phase: "running",
        stage: "loading_tools",
        summary: "Loading tools",
        elapsed_ms: 15,
      }),
      event(3, "permission_request", {
        id: "perm-1",
        action: { kind: "command", command: ["cargo", "test"] },
        risk: "execute",
        reason: "Run verification",
      }),
      event(4, "permission_resolved", {
        request_id: "perm-1",
        decision: "allow",
        record: { reason: "Approved for this session" },
      }),
      event(5, "engine_call_started", {
        engine_call: {
          id: "tool-1",
          name: "run_command",
          arguments: { command: "cargo test" },
        },
      }),
      event(6, "engine_call_finished", {
        engine_call_id: "tool-1",
        result: failedCommandResult("cargo test", 101, "test failed"),
      }),
      event(7, "error", {
        envelope: {
          code: "tool_failed",
          message: "cargo test failed",
        },
        source: "runtime",
      }),
    ]);

    const diagnostics = selectRunDiagnostics(projection)!;

    expect(diagnostics.status).toBe("failed");
    expect(diagnostics.traceId).toBe("run-1");
    expect(diagnostics.failureStage).toBe("error");
    expect(diagnostics.errorCode).toBe("tool_failed");
    expect(diagnostics.errorMessage).toBe("cargo test failed");
    expect(diagnostics.lastTool?.name).toBe("run_command");
    expect(diagnostics.lastTool?.status).toBe("failed");
    expect(diagnostics.lastTool?.error).toBe("test failed");
    expect(diagnostics.lastPermission?.status).toBe("allowed");
    expect(diagnostics.lastPermission?.policy).toBe("execute");
    expect(diagnostics.stageDurations[0]).toMatchObject({
      stage: "loading_tools",
      durationMs: 15,
    });
    expect(diagnostics.recentEvidence.map((item) => item.type)).toContain("engine_call_finished");
  });

  it("lets a later successful terminal event settle diagnostics after recovered errors", () => {
    const projection = buildRuntimeProjection([
      event(1, "run_started", { input: "recover and finish" }),
      event(2, "run_activity", {
        activity_id: "run:run-1:error",
        kind: "error",
        status: "blocked",
        title: "Recoverable interruption",
        detail: "waiting for retry",
        visibility: "summary",
      }),
      event(3, "done", { message: { content: "finished" } }),
      event(4, "run_activity", {
        activity_id: "run:run-1:final",
        kind: "final_response",
        status: "succeeded",
        title: "Final response ready",
        visibility: "summary",
      }),
    ]);

    const diagnostics = selectRunDiagnostics(projection)!;

    expect(diagnostics.status).toBe("succeeded");
    expect(diagnostics.lastFailure?.title).toBe("Recoverable interruption");
  });
});
