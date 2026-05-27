import { render, screen } from "@testing-library/react";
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

    expect(screen.getByText(t("runTracePermissionNeeded"))).toBeTruthy();
  });

  it("renders a Codex-style transcript without stage chips or metadata badges", async () => {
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
    expect(screen.getByText("Looking through the project")).toBeInTheDocument();
    expect(screen.getByText("Read README")).toBeInTheDocument();
    expect(screen.getByText("README.md")).toBeInTheDocument();
    expect(screen.queryByText(t("runTraceRead"))).toBeNull();
    expect(screen.queryByText("File Engine")).toBeNull();
    expect(screen.queryByText("read_file")).toBeNull();
    expect(screen.queryByText("hash checked")).toBeNull();
    expect(screen.queryByRole("link", { name: `artifact_ref: ${artifactUri}` })).toBeNull();
    expect(mocks.readArtifact).not.toHaveBeenCalled();
    expect(document.querySelector(".codex-run-transcript details")).toBeNull();
    expect(document.querySelector(".codex-run-transcript summary")).toBeNull();
    expect(document.querySelector(".codex-run-transcript .streaming-text")).toBeNull();

    const thought = screen.getByText("Looking through the project");
    const action = screen.getByText("Read README");
    expect(
      thought.compareDocumentPosition(action) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  it("keeps thinking and execution rows in trace order", () => {
    persistLocale("en-US");

    render(
      <RunTraceInline
        trace={blockedTrace({
          active: true,
          summary: {
            title: "Reading web",
            detail: "",
            status: "running",
            count: 2,
          },
          steps: [
            {
              id: "thought-1",
              runId: "run-1",
              kind: "thinking",
              status: "done",
              title: "I will search the official docs first.",
              target: "",
              detail: "",
              eventIds: ["event-1"],
              canAct: false,
              actions: [],
            },
            {
              id: "web-1",
              runId: "run-1",
              kind: "web",
              status: "done",
              title: "Searched web",
              target: "OpenAI models",
              detail: "",
              eventIds: ["event-2"],
              canAct: false,
              actions: [],
            },
            {
              id: "thought-2",
              runId: "run-1",
              kind: "thinking",
              status: "running",
              title: "I will open the most relevant source next.",
              target: "",
              detail: "",
              eventIds: ["event-3"],
              canAct: false,
              actions: [],
            },
            {
              id: "web-2",
              runId: "run-1",
              kind: "web",
              status: "running",
              title: "Reading web page",
              target: "https://openai.com/news/",
              detail: "",
              eventIds: ["event-4"],
              canAct: false,
              actions: [],
            },
          ],
        })}
      />,
    );

    const firstThought = screen.getByText("I will search the official docs first.");
    const firstAction = screen.getByText("Searched web");
    const secondThought = screen.getByText("I will open the most relevant source next.");
    const secondAction = screen.getByText("Reading web page");

    expect(
      firstThought.compareDocumentPosition(firstAction) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(
      firstAction.compareDocumentPosition(secondThought) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(
      secondThought.compareDocumentPosition(secondAction) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  it("does not expand completed progress by default", () => {
    persistLocale("en-US");

    render(
      <RunTraceInline
        trace={blockedTrace({
          active: false,
          summary: {
            title: "Run complete",
            detail: "1 action",
            status: "done",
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
            canAct: false,
            actions: [],
          }],
        })}
      />,
    );

    expect(screen.getByText(t("runTraceProcessed"))).toBeInTheDocument();
    expect(screen.queryByText("Read README")).toBeNull();
  });
});
