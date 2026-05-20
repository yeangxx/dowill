import { beforeEach, describe, expect, it } from "vitest";
import {
  deriveDebugTimeline,
  deriveAgentPhase,
  deriveAgentRunView,
  deriveLiveRunView,
  deriveRunPresentationModel,
  derivePermissionReview,
  deriveRunTimeline,
  deriveRunningAssistantText,
  deriveUserActivityTimeline,
  deriveUserActivityView,
  deriveVerificationSummary,
  mergeAssistantTurns,
  safeSummary,
} from "../runView";
import { persistLocale } from "../i18n";
import type { LiveRunView, RuntimeEvent, SessionMessage } from "../types";

function event(type: string, payload: Record<string, unknown>): RuntimeEvent {
  return { type, sequence: 1, timestamp: "2026-05-01T00:00:00Z", payload };
}

function sequencedEvent(sequence: number, type: string, payload: Record<string, unknown>): RuntimeEvent {
  return { type, sequence, timestamp: "2026-05-01T00:00:00Z", payload };
}

function engineTextResult(summary: string) {
  return {
    status: "ok",
    summary,
    artifacts: summary
      ? [{ kind: "text", text: summary, label: "summary" }]
      : [],
  };
}

function engineCommandResult(command: string, exitCode: number, stdout = "") {
  return {
    status: exitCode === 0 ? "ok" : "error",
    summary: stdout || command,
    data: { command },
    artifacts: [{
      kind: "command",
      output: {
        stdout,
        stderr: "",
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
    ...(exitCode === 0 ? {} : { error: { message: stdout || "command failed" } }),
  };
}

function engineFileChangeResult(path: string, summary = "changed") {
  const change = { id: "change-1", path };
  return {
    status: "ok",
    summary,
    data: { path },
    artifacts: [
      { kind: "text", text: summary, label: "summary" },
      { kind: "file_change", change },
    ],
    effects: [{ kind: "write_file", change }],
  };
}

beforeEach(() => {
  localStorage.clear();
  persistLocale("en-US");
});

describe("run view derivation", () => {
  it("derives idle, running, blocked, failed, cancelled, complete, and unknown-event states", () => {
    expect(deriveAgentRunView({ timeline: [], messages: [] }).status).toBe("idle");
    expect(deriveAgentRunView({ timeline: [event("engine_call_started", { summary: "run tests" })], messages: [] }).status).toBe("running");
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

  it("keeps a cancelled run terminal when stale progress events arrive after stop", () => {
    const events = [
      sequencedEvent(1, "run_started", { input: "convert to ppt", run_id: "run-1" }),
      sequencedEvent(2, "task_run_cancelled", { run_id: "run-1", status: "cancelled" }),
      sequencedEvent(3, "plan_step_started", {
        run_id: "run-1",
        plan_id: "plan-1",
        plan_revision: 1,
        step_id: "write",
        status: "running",
      }),
    ];

    expect(deriveAgentRunView({ timeline: events, messages: [] }).status).toBe("cancelled");
  });

  it("treats terminal run_activity after done as the same completed run", () => {
    const events = [
      sequencedEvent(1, "run_started", { input: "hello" }),
      sequencedEvent(2, "done", { message: { content: "final answer" } }),
      sequencedEvent(3, "run_activity", {
        activity_id: "run:run-1:final",
        kind: "final_response",
        status: "succeeded",
        title: "Final response ready",
        visibility: "summary",
      }),
    ];

    expect(deriveAgentRunView({ timeline: events, messages: [] }).status).toBe("complete");
    expect(deriveUserActivityView(events).current.status).toBe("done");
    expect(deriveRunningAssistantText(events)).toBe("");
  });

  it("treats terminal run_activity alone as terminal when raw done was trimmed", () => {
    const events = [
      sequencedEvent(201, "run_activity", {
        activity_id: "run:run-1:final",
        kind: "final_response",
        status: "succeeded",
        title: "Final response ready",
        visibility: "summary",
      }),
    ];

    expect(deriveAgentRunView({ timeline: events, messages: [] }).status).toBe("complete");
    expect(deriveLiveRunView({ events, messages: [] }).active).toBe(false);
    expect(deriveLiveRunView({ events, messages: [] }).terminalStatus).toBe("succeeded");
  });

  it("does not keep a stale completed live status when newer tool activity arrives", () => {
    const stored: LiveRunView = {
      runId: "run-1",
      sessionId: "session-1",
      active: false,
      terminalStatus: "succeeded",
      assistantDraft: "",
      finalText: "previous final",
      summary: "Run complete",
      hasNativeActivity: true,
      debugEvents: [],
      activities: [
        {
          id: "run:run-1:final",
          runId: "run-1",
          kind: "final_response",
          status: "succeeded",
          title: "Final response ready",
          detail: "",
          target: "",
          visibility: "summary",
        },
      ],
    };
    const events = [
      sequencedEvent(1, "run_activity", {
        activity_id: "tool:web-late",
        kind: "web_read",
        status: "running",
        title: "Reading web page",
        target: "https://platform.moonshot.cn/docs/pricing/chat",
        visibility: "user",
      }),
    ];

    const view = deriveLiveRunView({
      events,
      messages: [],
      liveRuns: { "run-1": stored },
      activeRunId: "run-1",
    });

    expect(view.active).toBe(true);
    expect(view.terminalStatus).toBeUndefined();
    expect(view.summary).toMatch(/Reading web page|Reading/i);
    expect(view.summary).not.toMatch(/Run complete|杩愯瀹屾垚/i);
  });

  it("does not report completed when a terminal event is followed by tool activity", () => {
    const events = [
      sequencedEvent(1, "run_started", { input: "pricing" }),
      sequencedEvent(2, "run_activity", {
        activity_id: "run:run-1:final",
        kind: "final_response",
        status: "succeeded",
        title: "Final response ready",
        visibility: "summary",
      }),
      sequencedEvent(3, "run_activity", {
        activity_id: "tool:web-late",
        kind: "web_search",
        status: "running",
        title: "Searching web",
        target: "Doubao pricing",
        visibility: "user",
      }),
    ];

    const view = deriveLiveRunView({ events, messages: [] });

    expect(view.active).toBe(true);
    expect(view.terminalStatus).toBeUndefined();
    expect(view.summary).toMatch(/Searching web|閹兼粎鍌ㄧ純鎴犵捕/);
  });

  it("extracts text from message payload variants without returning objects", () => {
    expect(deriveAgentRunView({ timeline: [event("assistant_message_completed", { message: { content: "done text" } })], messages: [] }).summary).toBe("done text");
    const completed = deriveAgentRunView({ timeline: [event("done", { message: { content: "final text" } })], messages: [] });
    expect(completed.summary).toBe("Run complete");
    expect(completed.final_text).toBe("final text");
    expect(safeSummary({ content: "object text" })).toBe("object text");
  });

  it("aggregates terminal items from command-like events", () => {
    const items = deriveDebugTimeline([
      event("engine_call_started", { engine_call: { name: "run_command", arguments: { command: "cargo test", cwd: "." } } }),
      event("engine_call_finished", { result: engineCommandResult("cargo test", 0, "ok") }),
      event("text_delta", { text: "ignored" }),
    ]);
    expect(items).toHaveLength(2);
    expect(items[0].command).toBe("cargo test");
    expect(items[1].detail).toContain("ok");
  });

  it("keeps raw tool output out of user activity while preserving debug details", () => {
    const events = [
      event("engine_call_started", { engine_call: { id: "read-1", name: "read_file", arguments: { path: "src/main.rs" } } }),
      event("engine_call_finished", {
        engine_call_id: "read-1",
        result: engineTextResult("raw stdout file contents"),
      }),
    ];
    const userItems = deriveUserActivityTimeline(events);
    const debugItems = deriveDebugTimeline(events);

    expect(userItems.map((item) => item.detail).join(" ")).not.toMatch(
      /raw stdout|stdout contents|stderr contents/,
    );
    expect(userItems.some((item) => item.title.match(/Read files|璇诲彇鏂囦欢/))).toBe(true);
    expect(debugItems.map((item) => item.detail).join(" ")).toMatch(/raw stdout/);
  });

  it("aggregates repeated file-read tools into one precise milestone", () => {
    const events = Array.from({ length: 60 }, (_, index) => [
      sequencedEvent(index * 2 + 1, "engine_call_started", {
        engine_call: { id: `read-${index}`, name: "read_file", arguments: { path: `src/${index}.ts` } },
      }),
      sequencedEvent(index * 2 + 2, "engine_call_finished", {
        engine_call_id: `read-${index}`,
        result: engineTextResult(`file ${index}`),
      }),
    ]).flat();

    const view = deriveUserActivityView(events);

    expect(view.metrics.inspectedCount).toBe(60);
    expect(view.metrics.fileReadCount).toBe(60);
    expect(view.milestones.filter((item) => item.kind === "read")).toHaveLength(1);
    expect(view.milestones[0].detail).toMatch(/60/);
    expect(view.operations).toHaveLength(60);
    expect(view.operations.filter((item) => item.kind === "read")).toHaveLength(60);
    expect(view.metrics.operationCount).toBe(60);
  });

  it("keeps repeated reads of the same path as distinct proved operations", () => {
    const view = deriveUserActivityView([
      sequencedEvent(1, "engine_call_started", {
        engine_call: { id: "read-a", name: "read_file", arguments: { path: "src/App.tsx" } },
      }),
      sequencedEvent(2, "engine_call_finished", {
        engine_call_id: "read-a",
        result: engineTextResult("first raw output"),
      }),
      sequencedEvent(3, "engine_call_started", {
        engine_call: { id: "read-b", name: "read_file", arguments: { path: "src/App.tsx" } },
      }),
      sequencedEvent(4, "engine_call_finished", {
        engine_call_id: "read-b",
        result: engineTextResult("second raw output"),
      }),
    ]);

    const readOperations = view.operations.filter((item) => item.kind === "read");
    expect(readOperations).toHaveLength(2);
    expect(readOperations.every((item) => item.status === "done")).toBe(true);
    expect(readOperations.map((item) => item.detail).join(" ")).not.toMatch(/raw output/i);
  });

  it("shows file reading only while a read tool call is open", () => {
    const start = sequencedEvent(1, "engine_call_started", {
      engine_call: { id: "read-1", name: "read_file", arguments: { path: "src/main.rs" } },
    });

    expect(deriveUserActivityView([start]).current.title).toMatch(/Reading files|璇诲彇鏂囦欢/);

    const result = sequencedEvent(2, "engine_call_finished", {
      engine_call_id: "read-1",
      result: engineTextResult("content"),
    });
    const view = deriveUserActivityView([start, result]);

    expect(view.current.title).not.toMatch(/Reading files|璇诲彇鏂囦欢/);
    expect(view.metrics.inspectedCount).toBe(1);
    expect(view.metrics.fileReadCount).toBe(1);
    expect(view.milestones.some((item) => item.detail.match(/1/))).toBe(true);
  });

  it("classifies web search as web activity instead of project inspection", () => {
    const start = sequencedEvent(1, "engine_call_started", {
      engine_call: {
        id: "web-1",
        name: "web_search",
        arguments: { query: "OpenAI official coding programming Codex API code generation" },
      },
    });

    const running = deriveUserActivityView([start]);
    expect(running.current.title).toMatch(/Searching web|鎼滅储缃戠粶/);
    expect(running.current.title).not.toMatch(/Inspecting project|鏌ョ湅椤圭洰/);

    const view = deriveUserActivityView([
      start,
      sequencedEvent(2, "engine_call_finished", {
        engine_call_id: "web-1",
        result: engineTextResult("raw web results"),
      }),
    ]);

    expect(view.metrics.webSearchCount).toBe(1);
    expect(view.metrics.inspectedCount).toBe(0);
    expect(view.milestones.some((item) => item.kind === "web" && item.title.match(/Searched web|鎼滅储缃戠粶/))).toBe(true);
    expect(view.operations.map((item) => item.detail).join(" ")).toContain("OpenAI official coding programming");
    expect(view.operations.map((item) => item.detail).join(" ")).not.toMatch(/raw web results|stdout|stderr/i);
  });

  it("classifies browser-backed page opens as web page activity", () => {
    const start = sequencedEvent(1, "engine_call_started", {
      engine_call: {
        id: "browser-open-1",
        name: "web_open_page_browser",
        arguments: { url: "https://example.com/js-docs" },
      },
    });

    const running = deriveUserActivityView([start]);
    expect(running.current.title).toMatch(/Reading web page|鐠囪褰囩純鎴︺€?/);
    expect(running.current.title).not.toMatch(/Inspecting project|閺屻儳婀呮い鍦窗/);

    const view = deriveUserActivityView([
      start,
      sequencedEvent(2, "engine_call_finished", {
        engine_call_id: "browser-open-1",
        result: {
          ...engineTextResult("browser rendered output"),
          data: { source_state: "browser_fetched" },
        },
      }),
    ]);

    expect(view.metrics.webPageCount).toBe(1);
    expect(view.metrics.inspectedCount).toBe(0);
    expect(view.milestones.some((item) => item.kind === "web" && item.title.match(/Read web page|鐠囪褰囩純鎴︺€?/))).toBe(true);
    expect(view.operations.map((item) => item.detail).join(" ")).toContain("https://example.com/js-docs");
    expect(view.operations.map((item) => item.detail).join(" ")).not.toMatch(/browser rendered output|stdout|stderr/i);
  });

  it("derives activity from the latest run instead of previous completed runs", () => {
    const events = [
      sequencedEvent(1, "run_started", { input: "previous task" }),
      sequencedEvent(2, "done", { message: { content: "previous result" } }),
      sequencedEvent(3, "agent_status", {
        phase: "submitted",
        summary: "current task",
        source: "frontend",
      }),
      sequencedEvent(4, "engine_call_started", {
        engine_call: {
          id: "web-current",
          name: "web_open_page",
          arguments: { url: "https://example.com/docs" },
        },
      }),
    ];

    const view = deriveUserActivityView(events);

    expect(view.current.title).toMatch(/Reading web page|璇诲彇缃戦〉/);
    expect(view.current.title).not.toMatch(/complete|瀹屾垚/i);
    expect(view.operations.some((item) => item.detail.includes("https://example.com/docs"))).toBe(true);
    expect(deriveRunningAssistantText(events)).toMatch(/Reading web page|璇诲彇缃戦〉/);
  });

  it("labels failed web operations as failed instead of still running", () => {
    const view = deriveLiveRunView({
      events: [
        sequencedEvent(1, "run_activity", {
          activity_id: "tool:web-failed",
          kind: "web_read",
          status: "failed",
          title: "Reading web page",
          detail: "response was truncated",
          target: "https://platform.moonshot.cn/docs/pricing/chat",
          visibility: "user",
        }),
      ],
      messages: [],
    });

    expect(view.activities[0].title).toMatch(/Read web page.*Failed|婢惰精瑙澶辫触/i);
    expect(view.activities[0].title).not.toMatch(/^Reading web page$/);
  });

  it("derives run status and title from the latest run segment", () => {
    const view = deriveAgentRunView({
      timeline: [
        sequencedEvent(1, "run_started", { input: "previous task" }),
        sequencedEvent(2, "done", { message: { content: "previous result" } }),
        sequencedEvent(3, "agent_status", {
          phase: "submitted",
          summary: "current URL task",
          source: "frontend",
        }),
        sequencedEvent(4, "engine_call_started", {
          engine_call: {
            id: "web-current",
            name: "web_open_page",
            arguments: { url: "https://example.com/docs" },
          },
        }),
      ],
      messages: [
        { role: "user", content: "previous task" },
        { role: "assistant", content: "previous result" },
        { role: "user", content: "current URL task" },
      ],
    });

    expect(view.status).toBe("running");
    expect(view.title).toBe("current URL task");
    expect(view.summary).not.toMatch(/previous result/);
  });

  it("merges stored live activities with timeline activities so long runs do not lose earlier steps", () => {
    const stored: LiveRunView = {
      runId: "run-1",
      sessionId: "session-1",
      active: true,
      assistantDraft: "",
      finalText: "",
      summary: "",
      hasNativeActivity: true,
      debugEvents: [],
      activities: [
        {
          id: "tool:read-old",
          runId: "run-1",
          kind: "file_read",
          status: "succeeded",
          title: "Read file",
          detail: "",
          target: "src/old.ts",
          visibility: "user",
        },
      ],
    };

    const view = deriveLiveRunView({
      events: [
        {
          type: "run_activity",
          run_id: "run-1",
          session_id: "session-1",
          sequence: 201,
          timestamp: "2026-05-01T00:00:00Z",
          payload: {
            activity_id: "tool:read-new",
            kind: "file_read",
            status: "succeeded",
            title: "Read file",
            target: "src/new.ts",
            visibility: "user",
          },
        },
      ],
      messages: [],
      liveRuns: { "run-1": stored },
      activeRunId: "run-1",
      runActive: true,
    });

    expect(view.activities.map((activity) => activity.id)).toEqual([
      "tool:read-old",
      "tool:read-new",
    ]);
  });

  it("prefers latest operational activity over stale request activity in live summaries", () => {
    const events = [
      sequencedEvent(1, "run_started", { input: "run tests" }),
      sequencedEvent(2, "run_activity", {
        activity_id: "run:run-1:request",
        kind: "request",
        status: "running",
        title: "Request submitted",
        detail: "Runtime accepted the task",
        visibility: "summary",
      }),
      sequencedEvent(3, "run_activity", {
        activity_id: "tool:cmd-1",
        kind: "command",
        status: "running",
        title: "Running command",
        target: "cargo test -p opend-core",
        visibility: "user",
      }),
    ];

    const view = deriveLiveRunView({ events, messages: [], runActive: true });
    const phase = deriveAgentPhase(events);

    expect(view.summary).toMatch(/Running command|姝ｅ湪杩愯鍛戒护/);
    expect(view.summary).toContain("cargo test -p opend-core");
    expect(view.summary).not.toMatch(/Request accepted/);
    expect(phase.label).toMatch(/Running command|姝ｅ湪杩愯鍛戒护/);
  });

  it("keeps request-only live activity out of the main live summary", () => {
    const events = [
      sequencedEvent(1, "run_started", { input: "start task" }),
      sequencedEvent(2, "run_activity", {
        activity_id: "run:run-1:request",
        kind: "request",
        status: "running",
        title: "Request submitted",
        detail: "Runtime accepted the task",
        visibility: "summary",
      }),
    ];

    const view = deriveLiveRunView({ events, messages: [], runActive: true });

    expect(view.active).toBe(true);
    expect(view.summary).toMatch(/DoWill is working|姝ｅ湪澶勭悊/);
    expect(view.summary).not.toMatch(/Request accepted|璇锋眰宸叉帴鏀秥Runtime accepted/);
  });

  it("classifies code search separately from project inspection", () => {
    const view = deriveUserActivityView([
      sequencedEvent(1, "engine_call_started", {
        engine_call: { id: "search-1", name: "search_files", arguments: { query: "StatusIndicator" } },
      }),
      sequencedEvent(2, "engine_call_finished", {
        engine_call_id: "search-1",
        result: engineTextResult("raw matches"),
      }),
    ]);

    expect(view.metrics.codeSearchCount).toBe(1);
    expect(view.metrics.projectInspectCount).toBe(0);
    expect(view.milestones.some((item) => item.kind === "search" && item.title.match(/Searched code|鎼滅储浠ｇ爜/))).toBe(true);
    expect(view.milestones.some((item) => item.title.match(/Inspected project|鏌ョ湅椤圭洰/))).toBe(false);
  });

  it("does not claim files changed before engine file-change evidence", () => {
    const start = sequencedEvent(1, "engine_call_started", {
      engine_call: { id: "edit-1", name: "apply_patch", arguments: { path: "src/App.tsx" } },
    });

    const running = deriveUserActivityView([start]);
    expect(running.current.title).toMatch(/Editing/);
    expect(running.metrics.changedFileCount).toBe(0);
    expect(running.milestones.some((item) => item.kind === "file")).toBe(false);

    const changed = deriveUserActivityView([
      start,
      sequencedEvent(2, "engine_call_finished", {
        engine_call_id: "edit-1",
        result: engineFileChangeResult("src/App.tsx", "ok"),
      }),
    ]);

    expect(changed.metrics.changedFileCount).toBe(1);
    expect(changed.milestones.some((item) => item.kind === "file" && item.status === "done")).toBe(true);
    expect(changed.operations.some((item) => item.kind === "file" && item.detail.includes("src/App.tsx"))).toBe(true);
  });

  it("tracks verification start and result from command evidence", () => {
    const start = sequencedEvent(1, "engine_call_started", {
      engine_call: { id: "cmd-1", name: "run_command", arguments: { command: "npm run test" } },
    });
    expect(deriveUserActivityView([start]).current.title).toMatch(/Verifying/);

    const passed = deriveUserActivityView([
      start,
      sequencedEvent(2, "engine_call_finished", {
        engine_call_id: "cmd-1",
        result: engineCommandResult("npm run test", 0),
      }),
    ]);
    expect(passed.milestones.some((item) => item.kind === "verification" && item.status === "passed")).toBe(true);
    expect(passed.operations.some((item) => item.kind === "verification" && item.detail === "npm run test")).toBe(true);

    const failed = deriveUserActivityView([
      start,
      sequencedEvent(2, "engine_call_finished", {
        engine_call_id: "cmd-1",
        result: engineCommandResult("npm run test", 1, "test failed"),
      }),
    ]);
    expect(failed.milestones.some((item) => item.kind === "verification" && item.status === "failed")).toBe(true);
  });

  it("derives user-level command operations without raw output", () => {
    const view = deriveUserActivityView([
      sequencedEvent(1, "engine_call_started", {
        engine_call: {
          id: "cmd-1",
          name: "run_command",
          arguments: { command: "git status --short" },
        },
      }),
      sequencedEvent(2, "engine_call_finished", {
        engine_call_id: "cmd-1",
        result: engineCommandResult("git status --short", 0, "raw output"),
      }),
    ]);

    expect(view.metrics.commandCount).toBe(1);
    expect(view.operations.some((item) => item.kind === "command" && item.detail === "git status --short")).toBe(true);
    expect(view.operations.map((item) => item.detail).join(" ")).not.toMatch(/secret|raw output|stdout|stderr/i);
    expect(view.operationSummary).toMatch(/1/);
  });

  it("builds presentation operations, approvals, and retained terminal conclusions", () => {
    const events = [
      sequencedEvent(1, "run_started", { input: "edit and test" }),
      sequencedEvent(2, "run_activity", {
        activity_id: "tool:read-1",
        kind: "file_read",
        status: "succeeded",
        title: "Read file",
        target: "src/App.tsx",
        visibility: "user",
      }),
      sequencedEvent(3, "permission_request", {
        id: "perm-1",
        action: { kind: "command", command: ["npm", "run", "test"] },
        risk: "execute",
        reason: "Run tests",
      }),
      sequencedEvent(4, "permission_resolved", {
        request_id: "perm-1",
        decision: "allow",
      }),
      sequencedEvent(5, "run_activity", {
        activity_id: "tool:cmd-1",
        kind: "verification",
        status: "succeeded",
        title: "Passed verification",
        target: "npm run test",
        detail: "exit 0",
        visibility: "user",
      }),
      sequencedEvent(6, "done", { message: { content: "Implemented the fix." } }),
    ];

    const view = deriveLiveRunView({
      events,
      messages: [
        {
          role: "assistant",
          content: "Implemented the fix.",
          timestamp: "2026-05-01T00:00:06Z",
          tool_calls: 0,
        },
      ],
    });

    expect(view.presentation?.operationItems.map((item) => item.target)).toEqual([
      "src/App.tsx",
      "npm run test",
    ]);
    expect(view.presentation?.approvalItems).toHaveLength(1);
    expect(view.presentation?.approvalItems[0].target).toContain("npm run test");
    expect(view.presentation?.summaryBar.count).toBe(2);
    expect(view.presentation?.summaryBar.title).toBe("Verification passed");
    expect(view.presentation?.summaryBar.detail).toBe("npm run test");
    expect(view.presentation?.finalConclusion).toMatchObject({
      type: "success",
      text: "Implemented the fix.",
    });
    expect(view.presentation?.retained).toBe(true);
  });

  it("keeps presentation permission items out of the operation rail", () => {
    const model = deriveRunPresentationModel({
      events: [],
      activities: [
        {
          id: "permission:perm-1",
          runId: "run-1",
          kind: "permission",
          status: "blocked",
          title: "Waiting for permission",
          detail: "Run command",
          target: "cargo test",
          visibility: "summary",
        },
        {
          id: "tool:cmd-1",
          runId: "run-1",
          kind: "command",
          status: "running",
          title: "Running command",
          detail: "",
          target: "cargo test",
          visibility: "user",
        },
        {
          id: "tool:empty",
          runId: "run-1",
          kind: "file_read",
          status: "succeeded",
          title: "Read file",
          detail: "",
          target: "",
          visibility: "user",
        },
      ],
      active: true,
    });

    expect(model.operationItems.map((item) => item.id)).toEqual(["tool:cmd-1"]);
    expect(model.approvalItems.map((item) => item.id)).toEqual(["permission:perm-1"]);
    expect(model.summaryBar.detail).toBe("cargo test");
  });

  it("closes running presentation operations when a terminal event arrives", () => {
    const model = deriveRunPresentationModel({
      terminalStatus: "succeeded",
      events: [sequencedEvent(2, "done", { message: { content: "Done." } })],
      finalText: "Done.",
      activities: [
        {
          id: "tool:read-open",
          runId: "run-1",
          kind: "file_read",
          status: "running",
          title: "Reading files",
          detail: "",
          target: "src/App.tsx",
          visibility: "user",
        },
      ],
    });

    expect(model.operationItems).toMatchObject([
      { id: "tool:read-open", status: "done", target: "src/App.tsx" },
    ]);
    expect(model.summaryBar.count).toBe(1);
    expect(model.finalConclusion?.type).toBe("success");
  });

  it("lets a successful terminal status drive the presentation summary after recovered failures", () => {
    const model = deriveRunPresentationModel({
      terminalStatus: "succeeded",
      events: [sequencedEvent(3, "done", { message: { content: "Done." } })],
      finalText: "Done.",
      activities: [
        {
          id: "tool:edit-failed",
          runId: "run-1",
          kind: "file_edit",
          status: "failed",
          title: "File edit failed",
          detail: "hash mismatch",
          target: "backend/pom.xml",
          visibility: "user",
        },
        {
          id: "tool:edit-retry",
          runId: "run-1",
          kind: "file_edit",
          status: "succeeded",
          title: "Edited file",
          detail: "1 file changed",
          target: "backend/pom.xml",
          visibility: "user",
        },
      ],
    });

    expect(model.operationItems).toMatchObject([
      { id: "tool:edit-failed", status: "failed" },
      { id: "tool:edit-retry", status: "done" },
    ]);
    expect(model.summaryBar).toMatchObject({
      status: "done",
      title: "Edited file",
    });
  });

  it("resolves permission blocked state only after permission_resolved", () => {
    const request = sequencedEvent(1, "permission_request", {
      id: "perm-1",
      reason: "edit file",
      context: { summary: "src/App.tsx" },
    });

    expect(deriveUserActivityView([request]).current.status).toBe("blocked");
    expect(deriveUserActivityView([
      request,
      sequencedEvent(2, "permission_resolved", { request_id: "perm-1", decision: "allow" }),
    ]).current.status).not.toBe("blocked");
    const resolved = deriveUserActivityView([
      request,
      sequencedEvent(2, "permission_resolved", { request_id: "perm-1", decision: "allow" }),
    ]);
    expect(resolved.operations.some((item) => item.kind === "permission" && item.status === "done")).toBe(true);
  });

  it("lets terminal events override open tools and ignores token-only events", () => {
    const openRead = sequencedEvent(1, "engine_call_started", {
      engine_call: { id: "read-1", name: "read_file", arguments: { path: "src/main.rs" } },
    });
    const view = deriveUserActivityView([
      openRead,
      sequencedEvent(2, "text_delta", { text: "I will inspect files" }),
      sequencedEvent(3, "usage_updated", { total_tokens: 42 }),
      sequencedEvent(4, "engine_call_delta", { arguments_delta: "{\"path\"" }),
      sequencedEvent(5, "done", { message: { content: "done" } }),
    ]);

    expect(view.current.status).toBe("done");
    expect(view.current.title).toMatch(/complete/i);
  });

  it("summarizes files, permissions, verification, and terminal states for user activity", () => {
    const items = deriveUserActivityTimeline([
      event("engine_call_started", { engine_call: { id: "edit-1", name: "apply_patch", arguments: { path: "src/main.rs" } } }),
      event("engine_call_finished", { engine_call_id: "edit-1", result: engineFileChangeResult("src/main.rs", "updated main entry") }),
      event("permission_request", { id: "p1", reason: "edit file", context: { summary: "src/App.tsx" } }),
      event("engine_call_started", { engine_call: { id: "cmd-1", name: "run_command", arguments: { command: "npm run test" } } }),
      event("engine_call_finished", { engine_call_id: "cmd-1", result: engineCommandResult("npm run test", 0) }),
      event("done", { message: { content: "done" } }),
    ]);

    expect(items.some((item) => item.kind === "file" && item.status === "done")).toBe(true);
    expect(items.some((item) => item.kind === "permission" && item.status === "blocked")).toBe(true);
    expect(items.some((item) => item.kind === "verification" && item.status === "passed")).toBe(true);
    expect(items.at(-1)?.kind).toBe("complete");
  });

  it("renders agent status events in the activity timeline", () => {
    const status = event("agent_status", {
      phase: "progress_narration",
      summary: "I will continue searching for the copied service implementation.",
      recoverable: true,
      source: "runtime",
    });
    const view = deriveUserActivityView([status]);

    expect(view.current.title).toMatch(/瑙勫垝|Planning|Preparing/);
    expect(deriveAgentRunView({ timeline: [status], messages: [] }).status).toBe(
      "running",
    );
  });

  it("surfaces running assistant narration without exposing raw tool output", () => {
    const narration = event("agent_status", {
      phase: "progress_narration",
      summary: "I will inspect the project first, then summarize the risk.",
      recoverable: true,
      source: "runtime",
    });
    expect(deriveRunningAssistantText([narration])).toBe(
      "I will inspect the project first, then summarize the risk.",
    );

    const unsafe = event("agent_status", {
      phase: "progress_narration",
      summary: "stdout: secret payload engine_call_id=abc",
      source: "runtime",
    });
    expect(deriveRunningAssistantText([unsafe])).toBe("");
  });

  it("falls back to precise activity evidence for running assistant text", () => {
    const events = [
      sequencedEvent(1, "engine_call_started", {
        engine_call: {
          id: "read-open",
          name: "read_file",
          arguments: { path: "src/App.tsx" },
        },
      }),
      sequencedEvent(2, "engine_call_started", {
        engine_call: {
          id: "read-done",
          name: "read_file",
          arguments: { path: "src/store.ts" },
        },
      }),
      sequencedEvent(3, "engine_call_finished", {
        engine_call_id: "read-done",
        result: engineTextResult("raw file output"),
      }),
    ];

    const text = deriveRunningAssistantText(events);

    expect(text).toMatch(/Reading files|璇诲彇鏂囦欢/);
    expect(text).toMatch(/1/);
    expect(text).not.toMatch(/raw file output|stdout|stderr|engine_call_id/i);
    expect(deriveRunningAssistantText([...events, event("done", {})])).toBe("");
  });

  it("derives verification status from known test commands", () => {
    const passed = deriveVerificationSummary(deriveRunTimeline([event("engine_call_finished", { result: engineCommandResult("npm run test", 0) })]));
    expect(passed.status).toBe("passed");
    expect(passed.passed).toBe(1);

    const failed = deriveVerificationSummary(deriveRunTimeline([event("engine_call_finished", { result: engineCommandResult("cargo check -p opend-desktop", 101, "check failed") })]));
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

  it("extracts command from engine_call_started payload", () => {
    const phase = deriveAgentPhase([
      event("engine_call_started", { engine_call: { name: "read_file", arguments: { command: "cat src/main.rs" } } }),
    ]);
    expect(phase.label).toContain("cat src/main.rs");
  });

  it("falls back to agentWorking when engine_call_finished has no summary-level fields", () => {
    const phase = deriveAgentPhase([event("engine_call_finished", { result: engineTextResult("raw output") })]);
    expect(phase.label).toContain("working");
  });

  it("falls back for engine file-change results without top-level summary", () => {
    const phase = deriveAgentPhase([
      event("engine_call_finished", { result: engineFileChangeResult("src/main.rs", "updated main entry") }),
    ]);
    expect(phase.label).toContain("working");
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
