import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { RunTraceDetails, type RunTraceView } from "../features/chat-runtime";
import type { ArtifactRef } from "../types";

const mocks = vi.hoisted(() => ({
  readArtifact: vi.fn(),
}));

vi.mock("../ipc", () => ({
  api: {
    readArtifact: mocks.readArtifact,
  },
}));

const artifactRef: ArtifactRef = {
  uri: "opend-artifact://session/session-1/abc",
  mime_type: "text/x-diff",
  size_bytes: 12,
  sha256: "abc",
};

function traceWithArtifact(): RunTraceView {
  return {
    runId: "run-1",
    summary: { title: "Tool result", detail: "", status: "done", count: 1 },
    steps: [{
      id: "event-1",
      runId: "run-1",
      kind: "read",
      title: "Tool result",
      target: "diff preview",
      detail: "",
      status: "done",
      eventIds: ["event-1"],
      artifacts: [`artifact_ref: ${artifactRef.uri}`],
      canAct: false,
      actions: [],
    }],
    permissions: [],
    debugEvents: [],
    active: false,
    retained: true,
  };
}

describe("RunTraceDetails artifact loading", () => {
  it("loads full artifact content only after the user clicks", async () => {
    mocks.readArtifact.mockResolvedValue({
      reference: artifactRef,
      bytes_base64: btoa("full diff"),
      offset: 0,
      bytes_read: 9,
      eof: true,
    });

    render(<RunTraceDetails trace={traceWithArtifact()} />);

    expect(mocks.readArtifact).not.toHaveBeenCalled();
    fireEvent.click(
      screen.getByRole("link", {
        name: `artifact_ref: ${artifactRef.uri}`,
      }),
    );

    await waitFor(() => {
      expect(mocks.readArtifact).toHaveBeenCalledWith(
        artifactRef.uri,
        "session-1",
        0,
        1024 * 1024,
      );
    });
    expect(await screen.findByText("full diff")).toBeInTheDocument();
  });
});
