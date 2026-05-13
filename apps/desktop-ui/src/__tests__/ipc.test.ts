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
      session_id: "session-1",
      event_tail: undefined,
      include_all_events: true,
    });
  });
});
