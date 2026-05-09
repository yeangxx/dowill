import { describe, expect, it } from "vitest";
import {
  deriveAgentPhase,
  deriveAgentRunView,
  derivePermissionReview,
  deriveRunTimeline,
  deriveVerificationSummary,
  mergeAssistantTurns,
  safeSummary,
} from "../runView";
import type { RuntimeEvent, SessionMessage } from "../types";

function event(type: string, payload: Record<string, unknown>): RuntimeEvent {
  return { type, sequence: 1, timestamp: "2026-05-01T00:00:00Z", payload };
}

describe("run view derivation", () => {
  it("derives idle, running, blocked, failed, cancelled, complete, and unknown-event states", () => {
    expect(deriveAgentRunView({ timeline: [], messages: [] }).status).toBe("idle");
    expect(deriveAgentRunView({ timeline: [event("tool_call_start", { summary: "run tests" })], messages: [] }).status).toBe("running");
    expect(deriveAgentRunView({ timeline: [], messages: [], pendingPermission: event("permission_request", { id: "p1", reason: "needs write" }) }).status).toBe("blocked");
    expect(deriveAgentRunView({ timeline: [event("error", { error: "failed" })], messages: [] }).status).toBe("failed");
    expect(deriveAgentRunView({ timeline: [event("cancelled", { message: "stopped" })], messages: [] }).status).toBe("cancelled");
    expect(deriveAgentRunView({ timeline: [event("done", { message: { content: "done" } })], messages: [] }).status).toBe("complete");
    expect(deriveAgentRunView({ timeline: [event("future_event", { nested: { value: true } })], messages: [] }).status).toBe("running");
  });

  it("does not mark non-terminal activity as a completed agent run", () => {
    expect(deriveAgentRunView({ timeline: [event("checkpoint_created", { summary: "before save" })], messages: [] }).status).toBe("running");
    expect(deriveAgentRunView({ timeline: [event("assistant_message_completed", { message: { content: "draft after tool call" } })], messages: [] }).status).toBe("running");
    expect(deriveAgentRunView({
      timeline: [
        event("done", { message: { content: "done" } }),
        event("usage_updated", { total_tokens: 100 }),
      ],
      messages: [],
    }).status).toBe("complete");
  });

  it("extracts text from message payload variants without returning objects", () => {
    expect(deriveAgentRunView({ timeline: [event("assistant_message_completed", { message: { content: "done text" } })], messages: [] }).summary).toBe("done text");
    expect(deriveAgentRunView({ timeline: [event("done", { message: { content: "final text" } })], messages: [] }).summary).toBe("final text");
    expect(safeSummary({ content: "object text" })).toBe("object text");
  });

  it("aggregates terminal items from command-like events", () => {
    const items = deriveRunTimeline([
      event("tool_call_start", { tool_call: { name: "run_command", arguments: { command: "cargo test", cwd: "." } } }),
      event("tool_result", { result: { output: "ok", command: "cargo test", exit_code: 0 } }),
      event("text_delta", { text: "ignored" }),
    ]);
    expect(items).toHaveLength(2);
    expect(items[0].command).toBe("cargo test");
    expect(items[1].detail).toContain("ok");
  });

  it("renders agent status events in the activity timeline", () => {
    const status = event("agent_status", {
      phase: "progress_narration",
      summary: "让我继续查找抄送服务的实现。",
      recoverable: true,
      source: "runtime",
    });
    const items = deriveRunTimeline([status]);

    expect(items).toHaveLength(1);
    expect(items[0].title).toMatch(/准备|Preparing/);
    expect(items[0].detail).toContain("继续查找");
    expect(deriveAgentRunView({ timeline: [status], messages: [] }).status).toBe(
      "running",
    );
  });

  it("derives verification status from known test commands", () => {
    const passed = deriveVerificationSummary(deriveRunTimeline([event("tool_result", { command: "npm run test", exit_code: 0 })]));
    expect(passed.status).toBe("passed");
    expect(passed.passed).toBe(1);

    const failed = deriveVerificationSummary(deriveRunTimeline([event("tool_result", { command: "cargo check -p opend-desktop", exit_code: 101 })]));
    expect(failed.status).toBe("failed");
    expect(failed.failed).toBe(1);

    const empty = deriveVerificationSummary([]);
    expect(empty.status).toBe("unknown");
  });

  it("creates structured permission review data", () => {
    const review = derivePermissionReview(event("permission_request", {
      id: "perm-1",
      action: "write_file",
      risk: "write",
      reason: "edit file",
      dangerous: true,
      context: { summary: "src/App.tsx" },
    }));
    expect(review?.request_id).toBe("perm-1");
    expect(review?.dangerous).toBe(true);
    expect(review?.affected).toBe("src/App.tsx");
  });
});

describe("deriveAgentPhase", () => {
  it("extracts input from run_started payload", () => {
    const phase = deriveAgentPhase([event("run_started", { input: "hello" })]);
    expect(phase.label).toBe("hello");
  });

  it("extracts content from assistant_message_completed payload", () => {
    const phase = deriveAgentPhase([event("assistant_message_completed", { message: { content: "draft text" } })]);
    expect(phase.label).toBe("draft text");
  });

  it("extracts command from tool_call_start payload", () => {
    const phase = deriveAgentPhase([
      event("tool_call_start", { tool_call: { name: "read_file", arguments: { command: "cat src/main.rs" } } }),
    ]);
    expect(phase.label).toContain("cat src/main.rs");
  });

  it("falls back to agentWorking when tool_result has no summary-level fields", () => {
    const phase = deriveAgentPhase([event("tool_result", { result: { output: "raw output" } })]);
    expect(phase.label).toContain("working");
  });

  it("extracts context summary for file_change events with summary", () => {
    const phase = deriveAgentPhase([
      event("file_change", { change: { path: "src/main.rs" }, summary: "updated main entry" }),
    ]);
    expect(phase.label).toBe("updated main entry");
  });

  it("extracts permission summary for pending permission", () => {
    const phase = deriveAgentPhase(
      [],
      event("permission_request", { id: "p1", reason: "edit file", context: { summary: "src/App.tsx" } }),
    );
    expect(phase.label).toContain("approval");
    expect(phase.detail).toContain("src/App.tsx");
  });

  it("skips usage_updated and uses the previous meaningful event", () => {
    const phase = deriveAgentPhase([
      event("run_started", { input: "refactor code" }),
      event("usage_updated", { total_tokens: 100 }),
    ]);
    expect(phase.label).toBe("refactor code");
  });

  it("falls back to agentWorking when no events", () => {
    const phase = deriveAgentPhase([]);
    expect(phase.label).toContain("working");
  });
});

describe("mergeAssistantTurns", () => {
  function msg(role: string, content: string, timestamp = "2026-05-01T00:00:00Z"): SessionMessage {
    return { role, content, timestamp, tool_calls: 0 };
  }

  it("passes through a single assistant message unchanged", () => {
    const result = mergeAssistantTurns([msg("user", "hi"), msg("assistant", "hello")]);
    expect(result).toHaveLength(2);
    expect(result[1].content).toBe("hello");
  });

  it("merges consecutive assistant messages", () => {
    const result = mergeAssistantTurns([
      msg("user", "hi"),
      msg("assistant", "part 1"),
      msg("assistant", "part 2"),
    ]);
    expect(result).toHaveLength(2);
    expect(result[1].role).toBe("assistant");
    expect(result[1].content).toBe("part 1\n\npart 2");
  });

  it("merges each group of assistant messages between user messages independently", () => {
    const result = mergeAssistantTurns([
      msg("user", "a"),
      msg("assistant", "a1"),
      msg("assistant", "a2"),
      msg("user", "b"),
      msg("assistant", "b1"),
    ]);
    expect(result).toHaveLength(4);
    expect(result[1].content).toBe("a1\n\na2");
    expect(result[3].content).toBe("b1");
  });

  it("skips empty assistant messages during merge", () => {
    const result = mergeAssistantTurns([
      msg("user", "hi"),
      msg("assistant", "part 1"),
      msg("assistant", ""),
      msg("assistant", "part 2"),
    ]);
    expect(result).toHaveLength(2);
    expect(result[1].content).toBe("part 1\n\npart 2");
  });

  it("preserves the timestamp of the first message in a merged group", () => {
    const result = mergeAssistantTurns([
      msg("user", "hi"),
      msg("assistant", "first", "2026-05-01T00:00:01Z"),
      msg("assistant", "second", "2026-05-01T00:00:02Z"),
    ]);
    expect(result[1].timestamp).toBe("2026-05-01T00:00:01Z");
  });
});
