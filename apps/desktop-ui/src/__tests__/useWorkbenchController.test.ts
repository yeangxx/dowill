import { describe, expect, it } from "vitest";
import { visibleConversationMessages } from "../useWorkbenchController";
import type { RuntimeEvent, SessionMessage } from "../types";

function userMessage(content: string, timestamp: string): SessionMessage {
  return {
    role: "user",
    content,
    timestamp,
    tool_calls: 0,
  };
}

function assistantMessage(content: string, timestamp: string): SessionMessage {
  return {
    role: "assistant",
    content,
    timestamp,
    tool_calls: 0,
  };
}

function runStarted(input: string, timestamp: string): RuntimeEvent {
  return {
    id: `run-started-${timestamp}`,
    type: "run_started",
    run_id: "run-1",
    session_id: "session-1",
    sequence: 1,
    timestamp,
    payload: { input },
  };
}

describe("visibleConversationMessages", () => {
  it("does not duplicate the local submitted message with the run_started fallback", () => {
    const submitted = userMessage(
      "How should this behave?",
      "local-submitted-message-1",
    );

    const messages = visibleConversationMessages(
      [],
      submitted,
      [runStarted("How should this behave?", "2026-05-01T00:00:00Z")],
      true,
    );

    expect(messages).toEqual([submitted]);
  });

  it("keeps completed repeated user turns as independent messages", () => {
    const messages = visibleConversationMessages(
      [
        userMessage("repeatable question", "2026-05-01T00:00:00Z"),
        assistantMessage("first answer", "2026-05-01T00:00:01Z"),
        userMessage("repeatable question", "2026-05-01T00:01:00Z"),
      ],
      undefined,
      [],
      false,
    );

    expect(messages.filter((message) => message.role === "user")).toHaveLength(2);
  });

  it("still shows a new in-flight repeated turn after the previous answer", () => {
    const messages = visibleConversationMessages(
      [
        userMessage("repeatable question", "2026-05-01T00:00:00Z"),
        assistantMessage("first answer", "2026-05-01T00:00:01Z"),
      ],
      undefined,
      [runStarted("repeatable question", "2026-05-01T00:01:00Z")],
      true,
    );

    expect(messages.filter((message) => message.role === "user")).toHaveLength(2);
    expect(messages.at(-1)?.content).toBe("repeatable question");
  });

  it("does not suppress a repeated fallback after an older user-only turn", () => {
    const messages = visibleConversationMessages(
      [userMessage("repeatable question", "2026-05-01T00:00:00Z")],
      undefined,
      [runStarted("repeatable question", "2026-05-01T00:01:00Z")],
      true,
    );

    expect(messages.filter((message) => message.role === "user")).toHaveLength(2);
  });
});
