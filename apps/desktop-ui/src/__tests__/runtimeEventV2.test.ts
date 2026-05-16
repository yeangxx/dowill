import { describe, expect, it } from "vitest";
import {
  engineCallCommand,
  engineCallId,
  engineCallName,
  engineCallTarget,
  engineResultCommand,
  engineResultError,
  engineResultExitCode,
  engineResultArtifactRefs,
  engineResultFileChanges,
  engineResultHasFileChange,
  engineResultOutput,
  engineResultPath,
  engineResultStatus,
  normalizeRuntimeEvent,
  normalizeRuntimeEvents,
} from "../runtimeEventV2";
import type { RuntimeEvent } from "../types";

function event(type: string, payload: Record<string, unknown>): RuntimeEvent {
  return {
    id: `${type}-1`,
    run_id: "run-1",
    session_id: "session-1",
    sequence: 1,
    timestamp: "2026-05-01T00:00:00Z",
    type,
    payload,
  };
}

function commandResult(command: string, exitCode: number, message = "") {
  return {
    status: exitCode === 0 ? "ok" : "error",
    summary: message || command,
    data: { command },
    artifacts: [{
      kind: "command",
      output: {
        stdout: message,
        stderr: exitCode === 0 ? "" : "failed",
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
    ...(exitCode === 0 ? {} : { error: { message: "failed" } }),
  };
}

describe("runtimeEventV2 adapter", () => {
  it("passes through non-result events and does not synthesize legacy tool_call payloads", () => {
    const passthroughTypes = [
      "run_started",
      "agent_status",
      "text_delta",
      "assistant_message_completed",
      "run_activity",
      "permission_request",
      "permission_resolved",
      "checkpoint_created",
      "usage_updated",
      "done",
      "cancelled",
      "interrupted",
      "error",
    ];

    for (const type of passthroughTypes) {
      const input = event(type, { summary: type });
      expect(normalizeRuntimeEvent(input)).toEqual(input);
    }

    const started = normalizeRuntimeEvent(event("engine_call_started", {
      engine_call: {
        id: "call-1",
        name: "run_command",
        arguments: { command: "npm run test", path: "package.json" },
      },
    }));

    expect(started.payload).not.toHaveProperty("tool_call");
    expect(engineCallId(started)).toBe("call-1");
    expect(engineCallName(started)).toBe("run_command");
    expect(engineCallCommand(started)).toBe("npm run test");
    expect(engineCallTarget(started)).toBe("package.json");
  });

  it("normalizes EngineResult command output through new protocol fields", () => {
    const finished = normalizeRuntimeEvent(event("engine_call_finished", {
      engine_call_id: "cmd-1",
      result: commandResult("cargo test", 101, "test failed"),
    }));

    expect(finished.payload).not.toHaveProperty("tool_call");
    expect(engineCallId(finished)).toBe("cmd-1");
    expect(engineResultStatus(finished)).toBe("error");
    expect(engineResultCommand(finished)).toBe("cargo test");
    expect(engineResultExitCode(finished)).toBe(101);
    expect(engineResultOutput(finished)).toBe("test failed");
    expect(engineResultError(finished)).toBe("failed");
    expect(finished.payload.result).toMatchObject({
      success: false,
      command: "cargo test",
      exit_code: 101,
      output: "test failed",
      error_message: "failed",
    });
  });

  it("extracts file changes from artifacts and effects", () => {
    const artifactChange = { id: "change-a", path: "src/App.tsx" };
    const effectChange = { id: "change-b", path: "src/store.ts" };
    const finished = normalizeRuntimeEvent(event("engine_call_finished", {
      engine_call_id: "edit-1",
      result: {
        status: "ok",
        summary: "updated files",
        artifacts: [{ kind: "file_change", change: artifactChange }],
        effects: [{ kind: "write_file", change: effectChange }],
      },
    }));

    expect(engineResultHasFileChange(finished)).toBe(true);
    expect(engineResultFileChanges(finished)).toEqual([artifactChange, effectChange]);
    expect(engineResultPath(finished)).toBe("src/App.tsx");
    expect(finished.payload.result).toMatchObject({
      file_changes: [artifactChange, effectChange],
      path: "src/App.tsx",
    });
  });

  it("preserves artifact refs without loading large payloads", () => {
    const diffRef = {
      uri: "opend-artifact://session/session-1/diff",
      mime_type: "text/x-diff",
      size_bytes: 100000,
      sha256: "diff",
      preview: "diff --git",
    };
    const stdoutRef = {
      uri: "opend-artifact://session/session-1/stdout",
      mime_type: "text/plain",
      size_bytes: 90000,
      sha256: "stdout",
    };
    const finished = normalizeRuntimeEvent(event("engine_call_finished", {
      engine_call_id: "edit-1",
      result: {
        status: "ok",
        summary: "updated files",
        artifacts: [
          { kind: "file_change", change: { id: "change-a", path: "src/App.tsx", diff: "preview", diff_ref: diffRef, diff_truncated: true } },
          { kind: "command", output: { stdout: "preview", stderr: "", stdout_ref: stdoutRef, exit_code: 0, timed_out: false, truncated: true } },
        ],
      },
    }));

    expect(engineResultArtifactRefs(finished)).toEqual([diffRef, stdoutRef]);
    expect(engineResultFileChanges(finished)[0]).toMatchObject({
      diff_ref: diffRef,
      diff_truncated: true,
    });
    expect(finished.payload.result).toMatchObject({
      artifact_refs: [diffRef, stdoutRef],
    });
  });

  it("normalizes event batches consistently", () => {
    const events = normalizeRuntimeEvents([
      event("run_started", { input: "ship it" }),
      event("engine_call_finished", {
        engine_call_id: "cmd-1",
        result: commandResult("npm run build", 0, "built"),
      }),
    ]);

    expect(events[0].type).toBe("run_started");
    expect(engineResultCommand(events[1])).toBe("npm run build");
    expect(engineResultStatus(events[1])).toBe("ok");
  });
});
