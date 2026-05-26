import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { RunTraceInline } from "../features/chat-runtime/components/RunTraceInline";
import type { RunTraceView } from "../features/chat-runtime/domain/run-trace";
import { persistLocale, t } from "../i18n";

const mocks = vi.hoisted(() => ({
  readArtifact: vi.fn(),
}));

vi.mock("../ipc", () => ({
  api: {
    readArtifact: mocks.readArtifact,
  },
}));

function blockedTrace(overrides: Partial<RunTraceView> = {}): RunTraceView {
  return {
    runId: "run-1",
    summary: {
      title: "Plan awaiting approval",
      detail: "",
      status: "blocked",
      count: 1,
    },
    steps: [],
    permissions: [],
    debugEvents: [],
    active: false,
    retained: true,
    ...overrides,
  };
}

describe("RunTraceInline", () => {
  beforeEach(() => {
    mocks.readArtifact.mockReset();
  });

  it("does not label non-permission blocked summaries as permission approvals", () => {
    persistLocale("en-US");

    render(<RunTraceInline trace={blockedTrace()} />);

    expect(screen.getByText("Plan awaiting approval")).toBeTruthy();
    expect(screen.queryByText(/DoWill needs your approval/)).toBeNull();
  });

  it("keeps the permission approval prefix for real permission requests", () => {
    persistLocale("en-US");

    render(
      <RunTraceInline
        trace={blockedTrace({
          summary: {
            title: "Waiting for permission",
            detail: "src/main.rs",
            status: "blocked",
            count: 1,
          },
          permissions: [{
            id: "permission:perm-1",
            runId: "run-1",
            kind: "permission",
            status: "blocked",
            title: "Waiting for permission",
            target: "src/main.rs",
            detail: "",
            eventIds: ["event-1"],
            permissionRequestId: "perm-1",
            canAct: true,
            actions: [],
          }],
        })}
      />,
    );

    expect(screen.getByText(`${t("agentWaitingPermission")} - Waiting for permission`)).toBeTruthy();
  });

  it("renders compact stages and structured metadata chips", async () => {
    persistLocale("en-US");

    const artifactUri = "opend-artifact://session/session-1/readme";
    mocks.readArtifact.mockResolvedValue({
      reference: {
        uri: artifactUri,
        mime_type: "text/markdown",
        size_bytes: 13,
        sha256: "readme",
      },
      bytes_base64: btoa("full README"),
      offset: 0,
      bytes_read: 11,
      eof: true,
    });

    render(
      <RunTraceInline
        progressStreamingText="Looking through the project"
        trace={blockedTrace({
          active: true,
          summary: {
            title: "Inspect project",
            detail: "Reading files",
            status: "running",
            count: 1,
          },
          steps: [{
            id: "step-read",
            runId: "run-1",
            kind: "read",
            status: "done",
            title: "Read README",
            target: "README.md",
            detail: "",
            eventIds: ["event-1"],
            engine: "File Engine",
            action: "read_file",
            effects: ["hash checked"],
            artifacts: [`artifact_ref: ${artifactUri}`],
            canAct: false,
            actions: [],
          }],
        })}
      />,
    );

    expect(screen.getAllByText(t("runTraceThinking")).length).toBeGreaterThan(0);
    expect(screen.getByText(t("runTraceRead"))).toBeInTheDocument();
    expect(screen.getByText("File Engine")).toBeInTheDocument();
    expect(screen.getByText("read_file")).toBeInTheDocument();
    expect(screen.getByText("hash checked")).toBeInTheDocument();
    const artifactLink = screen.getByRole("link", {
      name: `artifact_ref: ${artifactUri}`,
    });
    expect(artifactLink).toHaveAttribute(
      "href",
      artifactUri,
    );
    expect(mocks.readArtifact).not.toHaveBeenCalled();
    fireEvent.click(artifactLink);
    await waitFor(() => {
      expect(mocks.readArtifact).toHaveBeenCalledWith(
        artifactUri,
        "session-1",
        0,
        1024 * 1024,
      );
    });
    expect(await screen.findByText("full README")).toBeInTheDocument();
    expect(screen.queryByText(/Engine:/)).toBeNull();
    expect(screen.queryByText(/Action:/)).toBeNull();
  });
});
