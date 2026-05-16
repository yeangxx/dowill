import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { OverviewView } from "../components/chat/OverviewView";
import type { AgentRunView, RunTimelineItem, UserActivityView } from "../types";

const mocks = vi.hoisted(() => ({
  readArtifact: vi.fn(),
}));

vi.mock("../ipc", () => ({
  api: {
    readArtifact: mocks.readArtifact,
  },
}));

function runView(): AgentRunView {
  return {
    status: "running",
    title: "Running",
    summary: "Running",
    event_count: 1,
  };
}

function userActivityView(): UserActivityView {
  return {
    current: {
      title: "Idle",
      detail: "",
      status: "running",
    },
    milestones: [],
    operations: [],
    operationSummary: "",
    metrics: {
      inspectedCount: 0,
      projectInspectCount: 0,
      fileReadCount: 0,
      codeSearchCount: 0,
      webSearchCount: 0,
      webPageCount: 0,
      toolCount: 0,
      commandCount: 0,
      operationCount: 0,
      changedFileCount: 0,
      verificationCount: 0,
      permissionCount: 0,
    },
    status: "running",
    debugCount: 0,
  };
}

function timelineItem(): RunTimelineItem {
  return {
    id: "event-1",
    type: "engine_call_finished",
    kind: "tool",
    title: "Tool result",
    detail: "diff preview",
    status: "done",
    artifact_refs: [{
      uri: "opend-artifact://session/session-1/abc",
      mime_type: "text/x-diff",
      size_bytes: 12,
      sha256: "abc",
    }],
    payload: {},
  };
}

describe("OverviewView artifact loading", () => {
  it("loads full artifact content only after the user clicks", async () => {
    mocks.readArtifact.mockResolvedValue({
      reference: timelineItem().artifact_refs![0],
      bytes_base64: btoa("full diff"),
      offset: 0,
      bytes_read: 9,
      eof: true,
    });

    render(
      <OverviewView
        messages={[{
          role: "user",
          content: "inspect",
          timestamp: "2026-05-01T00:00:00Z",
          tool_calls: 0,
        }]}
        runView={runView()}
        verification={undefined}
        timelineItems={[timelineItem()]}
        userActivityView={userActivityView()}
        runTraceView={{
          runId: "run-1",
          summary: { title: "", detail: "", status: "running", count: 0 },
          steps: [],
          permissions: [],
          debugEvents: [],
          active: false,
          retained: false,
        }}
        runTraceViews={[]}
        runInProgress={false}
        composerValue=""
        busy={false}
        error=""
        errorDiagnostic={undefined}
        onComposerChange={() => {}}
        onSubmit={(event) => event.preventDefault()}
        onAttachFiles={() => {}}
        pendingAttachments={[]}
        onRemoveAttachment={() => {}}
        onDropAttachments={() => {}}
        onCreatePlan={async () => {}}
        composerRef={{ current: null }}
        draftTask={false}
        chatScrollRef={{ current: null }}
        onChatScroll={() => {}}
        streamingText=""
      />,
    );

    expect(mocks.readArtifact).not.toHaveBeenCalled();
    fireEvent.click(
      screen.getByRole("button", {
        name: /Load full content|加载完整内容/,
      }),
    );

    await waitFor(() => {
      expect(mocks.readArtifact).toHaveBeenCalledWith(
        "opend-artifact://session/session-1/abc",
        "session-1",
        0,
        1024 * 1024,
      );
    });
    expect(await screen.findByText("full diff")).toBeInTheDocument();
  });
});
