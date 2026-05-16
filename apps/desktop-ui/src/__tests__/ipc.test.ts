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
