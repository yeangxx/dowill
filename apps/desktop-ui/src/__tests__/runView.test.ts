import { describe, expect, it } from "vitest";
import {
  deriveAgentRunView,
  derivePermissionReview,
  deriveRunTimeline,
  deriveVerificationSummary,
  safeSummary,
} from "../runView";
import type { RuntimeEvent } from "../types";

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
