import { describe, expect, it } from "vitest";
import {
  buildRuntimeProjection,
  selectRunTraceMessageViewState,
  selectRunTraceViews,
  selectRunTraceView,
} from "../features/chat-runtime";
import { persistLocale, t } from "../i18n";
import type { RuntimeEvent, SessionMessage } from "../types";

function event(
  sequence: number,
  type: string,
  payload: Record<string, unknown>,
): RuntimeEvent {
  return {
    id: `event-${sequence}`,
    run_id: "run-1",
    session_id: "session-1",
    sequence,
    timestamp: `2026-05-01T00:00:${String(sequence).padStart(2, "0")}Z`,
    type,
    payload,
  };
}

function message(
  role: "user" | "assistant",
  content: string,
  timestamp: string,
): SessionMessage {
  return {
    role,
    content,
    timestamp,
    tool_calls: 0,
  };
}

function engineTextResult(summary: string) {
  return {
    status: "ok",
    summary,
    artifacts: summary ? [{ kind: "text", text: summary, label: "summary" }] : [],
  };
}

function engineFileChangeResult(path: string) {
  const change = { id: "change-1", path };
  return {
    status: "ok",
    summary: "1 file changed",
    data: { path },
    artifacts: [{ kind: "file_change", change }],
    effects: [{ kind: "write_file", change }],
  };
}

function failedCommandResult(command: string, exitCode: number, message: string) {
  return {
    status: "error",
    summary: message,
    data: { command },
    artifacts: [{
      kind: "command",
      output: {
        stdout: "",
        stderr: message,
        exit_code: exitCode,
        timed_out: false,
        truncated: false,
      },
    }],
    effects: [{ kind: "execute_command", command, exit_code: exitCode, timed_out: false }],
    error: { message },
  };
}

function trace(events: RuntimeEvent[], runActive = false) {
  return selectRunTraceView(buildRuntimeProjection(events), {
    runActive,
    activeRunId: "run-1",
    authorizationLevel: "strict",
  });
}

describe("runtime trace projection", () => {
  it("does not render a retained cancelled trace under a later unmatched user message", () => {
    const events: RuntimeEvent[] = [
      {
        id: "local-submit",
        type: "agent_status",
        run_id: "__pending__",
        session_id: "session-1",
        sequence: 0,
        timestamp: "2026-05-01T00:00:00Z",
        payload: {
          phase: "submitted",
          summary: "old document plan",
          source: "frontend",
          run_id: "__pending__",
        },
      },
      {
        id: "old-cancelled",
        type: "cancelled",
        run_id: "run-old",
        session_id: "session-1",
        sequence: 1,
        timestamp: "2026-05-01T00:00:01Z",
        payload: { run_id: "run-old", message: "user stopped generation" },
      },
    ];
    const projection = buildRuntimeProjection(events);
    const runTraceViews = selectRunTraceViews(projection);
    const runTraceView = selectRunTraceView(projection, { activeRunId: "run-old" });
    const messageViewState = selectRunTraceMessageViewState({
      messages: [
        message("user", "old document plan", "2026-05-01T00:00:00Z"),
        message("user", "你好啊", "2026-05-01T00:00:02Z"),
      ],
      runTraceView,
      runTraceViews,
      runInProgress: false,
    });

    expect(runTraceViews[0]?.input).toBe("old document plan");
    expect(messageViewState.showStandaloneRunningProgress).toBe(false);
    expect(messageViewState.traceBindings.size).toBe(0);
  });

  it("keeps repeated per-run sequences in chronological input order", () => {
    const events: RuntimeEvent[] = [
      {
        ...event(1, "run_started", { input: "first" }),
        id: "run-1-start",
        run_id: "run-1",
        timestamp: "2026-05-01T00:00:00Z",
      },
      {
        ...event(2, "done", { message: { content: "first answer" } }),
        id: "run-1-done",
        run_id: "run-1",
        timestamp: "2026-05-01T00:00:01Z",
      },
      {
        ...event(1, "run_started", { input: "second" }),
        id: "run-2-start",
        run_id: "run-2",
        timestamp: "2026-05-01T00:01:00Z",
      },
      {
        ...event(2, "done", { message: { content: "second answer" } }),
        id: "run-2-done",
        run_id: "run-2",
        timestamp: "2026-05-01T00:01:01Z",
      },
    ];

    const projection = buildRuntimeProjection(events);
    const traces = selectRunTraceViews(projection);
    expect(traces.map((trace) => trace.input)).toEqual(["first", "second"]);
    expect(traces.map((trace) => trace.runId)).toEqual(["run-1", "run-2"]);
  });

  it("uses chronological group order instead of per-run sequence order", () => {
    const events: RuntimeEvent[] = [
      {
        ...event(50, "run_started", { input: "older long run" }),
        id: "run-old-start",
        run_id: "run-old",
        timestamp: "2026-05-01T00:00:00Z",
      },
      {
        ...event(51, "done", { message: { content: "older answer" } }),
        id: "run-old-done",
        run_id: "run-old",
        timestamp: "2026-05-01T00:00:02Z",
      },
      {
        ...event(1, "run_started", { input: "new short run" }),
        id: "run-new-start",
        run_id: "run-new",
        timestamp: "2026-05-01T00:01:00Z",
      },
      {
        ...event(2, "done", { message: { content: "new answer" } }),
        id: "run-new-done",
        run_id: "run-new",
        timestamp: "2026-05-01T00:01:02Z",
      },
    ];

    const projection = buildRuntimeProjection(events);
    const traces = selectRunTraceViews(projection);
    expect(traces.map((trace) => trace.runId)).toEqual(["run-old", "run-new"]);
    expect(selectRunTraceView(projection).runId).toBe("run-new");
  });

  it("does not fall back to a stale trace for a pending active run", () => {
    const events: RuntimeEvent[] = [
      {
        ...event(1, "run_started", { input: "previous document task" }),
        id: "run-old-start",
        run_id: "run-old",
        timestamp: "2026-05-01T00:00:00Z",
      },
      {
        ...event(2, "task_run_cancelled", {
          run_id: "run-old",
          status: "cancelled",
          message: "user stopped generation",
        }),
        id: "run-old-cancelled",
        run_id: "run-old",
        timestamp: "2026-05-01T00:00:03Z",
      },
    ];

    const view = selectRunTraceView(buildRuntimeProjection(events), {
      activeRunId: "run-new",
      runActive: true,
    });

    expect(view.runId).toBe("run-new");
    expect(view.active).toBe(true);
    expect(view.finalStep).toBeUndefined();
    expect(view.debugEvents).toEqual([]);
  });

  it("binds completed run traces to their assistant messages", () => {
    const projection = buildRuntimeProjection([
      event(1, "run_started", { input: "summarize repo" }),
      event(2, "done", { message: { content: "repo summary" } }),
    ]);
    const runTraceViews = selectRunTraceViews(projection);
    const state = selectRunTraceMessageViewState({
      messages: [
        message("user", "summarize repo", "2026-05-01T00:00:01Z"),
        message("assistant", "repo summary", "2026-05-01T00:00:02Z"),
      ],
      runTraceView: runTraceViews[0].trace,
      runTraceViews,
      runInProgress: false,
      hasAnswerStreamingText: true,
    });

    expect(state.traceBindings.get(1)?.runId).toBe("run-1");
    expect(state.currentRunTraceBound).toBe(true);
    expect(state.showLiveRunCard).toBe(false);
    expect(state.showStandaloneRunningProgress).toBe(false);
    expect(state.showSeparateStreamingAnswer).toBe(true);
  });

  it("shows an unbound active run trace as standalone progress", () => {
    const projection = buildRuntimeProjection([
      event(1, "run_started", { input: "inspect project" }),
      event(2, "run_activity", {
        activity_id: "tool:read-1",
        kind: "file_read",
        status: "running",
        title: "Reading file",
        target: "README.md",
        visibility: "user",
      }),
    ]);
    const runTraceView = selectRunTraceView(projection, {
      activeRunId: "run-1",
      runActive: true,
    });
    const runTraceViews = selectRunTraceViews(projection, {
      activeRunId: "run-1",
      runActive: true,
    });

    const state = selectRunTraceMessageViewState({
      messages: [message("user", "inspect project", "2026-05-01T00:00:01Z")],
      runTraceView,
      runTraceViews,
      runInProgress: true,
    });

    expect(state.traceBindings.size).toBe(0);
    expect(state.currentRunTraceBound).toBe(false);
    expect(state.showLiveRunCard).toBe(true);
    expect(state.showStandaloneRunningProgress).toBe(true);
    expect(state.showSeparateStreamingAnswer).toBe(false);
  });

  it("separates streaming answers when no live run card is visible", () => {
    const projection = buildRuntimeProjection([]);
    const state = selectRunTraceMessageViewState({
      messages: [],
      runTraceView: selectRunTraceView(projection),
      runTraceViews: selectRunTraceViews(projection),
      runInProgress: false,
      hasAnswerStreamingText: true,
    });

    expect(state.showLiveRunCard).toBe(false);
    expect(state.showStandaloneRunningProgress).toBe(false);
    expect(state.showSeparateStreamingAnswer).toBe(true);
  });

  it("projects plain text completion without treating text_delta as a step", () => {
    const view = trace([
      event(1, "run_started", { input: "hello" }),
      event(2, "text_delta", { text: "final answer" }),
      event(3, "assistant_message_completed", {
        message: { content: "final answer" },
      }),
      event(4, "done", { message: { content: "final answer" } }),
      event(5, "run_activity", {
        activity_id: "run:run-1:final",
        kind: "final_response",
        status: "succeeded",
        title: "Final response ready",
        visibility: "summary",
        evidence_event_ids: ["event-4"],
      }),
    ]);

    expect(view.steps.map((step) => step.kind)).toEqual([]);
    expect(view.finalStep).toMatchObject({ kind: "final", status: "done" });
    expect(view.debugEvents.map((debug) => debug.type)).not.toContain("text_delta");
  });

  it("retains an idle legacy assistant_message_completed trace as complete", () => {
    const projection = buildRuntimeProjection([
      event(1, "run_started", { input: "hello" }),
      event(2, "assistant_message_completed", {
        message: { content: "final answer" },
      }),
    ]);

    const traces = selectRunTraceViews(projection);
    expect(traces).toHaveLength(1);
    expect(traces[0].finalText).toBe("final answer");
    expect(traces[0].trace.finalStep).toMatchObject({
      kind: "final",
      status: "done",
    });
  });

  it("keeps a run active when assistant_message_completed is followed by more work", () => {
    const view = trace([
      event(1, "run_started", { input: "search pricing" }),
      event(2, "text_delta", { text: "I found candidates." }),
      event(3, "assistant_message_completed", {
        message: { content: "I found candidates." },
      }),
      event(4, "agent_status", {
        phase: "progress_narration",
        summary: "I will open the official pricing pages next.",
        recoverable: true,
        source: "runtime",
      }),
      event(5, "run_activity", {
        activity_id: "tool:web-1",
        kind: "web_read",
        status: "running",
        title: "Reading web page",
        target: "https://platform.moonshot.cn/docs/pricing/chat",
        visibility: "user",
        engine_call_id: "web-1",
      }),
    ], true);

    expect(view.active).toBe(true);
    expect(view.finalStep).toBeUndefined();
    expect(view.summary.status).toBe("running");
    expect(view.steps.map((step) => step.kind)).toEqual(["thinking", "web"]);
    expect(view.steps.at(-1)).toMatchObject({
      kind: "web",
      status: "running",
      target: "https://platform.moonshot.cn/docs/pricing/chat",
    });
  });

  it("does not synthesize completion from assistant_message_completed when later work exists", () => {
    const view = trace([
      event(1, "run_started", { input: "search pricing" }),
      event(2, "assistant_message_completed", {
        message: { content: "I found candidates." },
      }),
      event(3, "run_activity", {
        activity_id: "tool:web-1",
        kind: "web_read",
        status: "running",
        title: "Reading web page",
        target: "https://platform.moonshot.cn/docs/pricing/chat",
        visibility: "user",
        engine_call_id: "web-1",
      }),
    ]);

    expect(view.active).toBe(false);
    expect(view.finalStep).toBeUndefined();
    expect(view.summary.status).toBe("running");
    expect(view.steps).toMatchObject([
      {
        kind: "web",
        status: "running",
        target: "https://platform.moonshot.cn/docs/pricing/chat",
      },
    ]);
  });

  it("projects read_file from run_activity and keeps tool lifecycle as evidence", () => {
    const view = trace([
      event(1, "run_started", { input: "inspect event protocol" }),
      event(2, "run_activity", {
        activity_id: "tool:read-1",
        kind: "file_read",
        status: "running",
        title: "Reading file",
        target: "crates/opend-protocol/src/event.rs",
        visibility: "user",
        evidence_event_ids: ["event-3"],
        engine_call_id: "read-1",
      }),
      event(3, "engine_call_started", {
        engine_call: {
          id: "read-1",
          name: "read_file",
          arguments: { path: "crates/opend-protocol/src/event.rs" },
        },
      }),
      event(4, "engine_call_finished", {
        engine_call_id: "read-1",
        result: engineTextResult("raw file contents"),
      }),
      event(5, "run_activity", {
        activity_id: "tool:read-1",
        kind: "file_read",
        status: "succeeded",
        title: "Read file",
        target: "crates/opend-protocol/src/event.rs",
        visibility: "user",
        evidence_event_ids: ["event-4"],
        engine_call_id: "read-1",
        duration_ms: 42,
        diagnostics: {
          evidence_count: 1,
          evidence_refs: ["evidence:run-1:read-1"],
        },
      }),
    ]);

    expect(view.steps).toHaveLength(1);
    expect(view.steps[0]).toMatchObject({
      kind: "read",
      status: "done",
      target: "crates/opend-protocol/src/event.rs",
      toolCallId: "read-1",
      durationMs: 42,
    });
    expect(view.steps[0].detail).toContain("evidence:run-1:read-1");
    expect(view.steps[0].eventIds).toEqual(expect.arrayContaining([
      "event-2",
      "event-3",
      "event-4",
      "event-5",
    ]));
  });

  it("projects orchestration worker activity as worker rows", () => {
    const view = trace([
      event(1, "run_started", { input: "coordinate workers" }),
      event(2, "run_activity", {
        activity_id: "run:run-1:orchestration:worker:context",
        kind: "thinking",
        status: "running",
        title: "Context Worker",
        target: "context",
        detail: "Collect repository evidence",
        visibility: "summary",
        diagnostics: { stage: "orchestration", status: "Running" },
      }),
      event(3, "run_activity", {
        activity_id: "run:run-1:orchestration:worker:context",
        kind: "thinking",
        status: "succeeded",
        title: "Context Worker",
        target: "context",
        detail: "Found service module",
        visibility: "summary",
        diagnostics: { stage: "orchestration", status: "Success" },
      }),
      event(4, "run_activity", {
        activity_id: "run:run-1:orchestration:worker:verification",
        kind: "thinking",
        status: "blocked",
        title: "Verification Worker",
        target: "verification",
        detail: "Tests require permission",
        visibility: "summary",
        diagnostics: {
          stage: "orchestration",
          status: "Blocked",
          blocker_count: 1,
        },
      }),
    ]);

    expect(view.steps).toMatchObject([
      {
        id: "run:run-1:orchestration:worker:context",
        kind: "worker",
        status: "done",
        title: "Context Worker",
        target: "context",
        detail: "Found service module",
      },
      {
        id: "run:run-1:orchestration:worker:verification",
        kind: "worker",
        status: "blocked",
        title: "Verification Worker",
        target: "verification",
        detail: "Tests require permission",
      },
    ]);
    expect(view.steps[0].eventIds).toEqual(["event-2", "event-3"]);
    expect(view.summary).toMatchObject({
      status: "blocked",
      title: "Verification Worker",
      detail: "verification",
    });
  });

  it("projects file edit, file change, checkpoint, and final as stable rows", () => {
    const view = trace([
      event(1, "run_started", { input: "edit UI" }),
      event(2, "run_activity", {
        activity_id: "tool:edit-1",
        kind: "file_edit",
        status: "running",
        title: "Editing file",
        target: "apps/desktop-ui/src/App.tsx",
        detail: "applying patch",
        visibility: "user",
        engine_call_id: "edit-1",
      }),
      event(3, "engine_call_finished", {
        engine_call_id: "edit-1",
        result: engineFileChangeResult("apps/desktop-ui/src/App.tsx"),
      }),
      event(4, "run_activity", {
        activity_id: "tool:edit-1",
        kind: "file_edit",
        status: "succeeded",
        title: "Edited file",
        target: "apps/desktop-ui/src/App.tsx",
        detail: "1 file changed",
        visibility: "user",
        engine_call_id: "edit-1",
      }),
      event(6, "run_activity", {
        activity_id: "checkpoint:cp-1",
        kind: "checkpoint",
        status: "succeeded",
        title: "Checkpoint created",
        target: "mutation committed",
        visibility: "summary",
      }),
      event(7, "done", { message: { content: "done" } }),
    ]);

    expect(view.steps.map((step) => step.kind)).toEqual(["edit", "checkpoint"]);
    expect(view.steps[0]).toMatchObject({
      status: "done",
      target: "apps/desktop-ui/src/App.tsx",
    });
    expect(view.finalStep?.kind).toBe("final");
  });

  it("projects engine action, effects, artifacts, and diagnostics onto run trace rows", () => {
    const stdoutRef = {
      uri: "opend-artifact://session/session-1/stdout",
      mime_type: "text/plain",
      size_bytes: 90000,
      sha256: "stdout",
    };
    const fileChangeResult = engineFileChangeResult("src/main.rs");
    const view = trace([
      event(1, "run_started", { input: "edit file" }),
      event(2, "run_activity", {
        activity_id: "tool:edit-1",
        kind: "file_edit",
        status: "running",
        title: "Editing file",
        target: "src/main.rs",
        visibility: "user",
        engine_call_id: "edit-1",
      }),
      event(3, "engine_call_started", {
        engine_call: {
          id: "edit-1",
          name: "write_file",
          engine_id: "file",
          arguments: { path: "src/main.rs" },
        },
      }),
      event(4, "engine_call_finished", {
        engine_call_id: "edit-1",
        result: {
          ...fileChangeResult,
          artifacts: [
            ...fileChangeResult.artifacts,
            { kind: "artifact_ref", ...stdoutRef },
          ],
          diagnostics: {
            engine: "file",
            trace: {
              status: "ok",
              duration_ms: 37,
              artifact_count: 1,
            },
          },
        },
      }),
      event(5, "run_activity", {
        activity_id: "tool:edit-1",
        kind: "file_edit",
        status: "succeeded",
        title: "Edited file",
        target: "src/main.rs",
        detail: "1 file changed",
        visibility: "user",
        engine_call_id: "edit-1",
        diagnostics: {
          stage: "tool",
          status: "succeeded",
          file_change_count: 1,
          evidence_refs: ["evidence:run-1:edit-1"],
        },
      }),
    ]);

    expect(view.steps[0]).toMatchObject({
      kind: "edit",
      status: "done",
      engine: "file",
      action: "write_file",
      effects: ["write_file: src/main.rs"],
    });
    expect(view.steps[0].artifacts).toEqual(expect.arrayContaining([
      "file_change: src/main.rs",
      "artifact_ref: opend-artifact://session/session-1/stdout",
    ]));
    expect(view.steps[0].diagnostics).toEqual(expect.arrayContaining([
      "engine=file",
      "status=ok",
      "duration=37ms",
      "artifacts=1",
      "stage=tool",
      "files=1",
    ]));
    expect(view.steps[0].detail).toContain("evidence:run-1:edit-1");
  });

  it("projects structured data artifact refs onto run trace rows", () => {
    const documentRef = {
      uri: "opend-artifact://session/session-1/document-md",
      mime_type: "text/markdown",
      size_bytes: 120000,
      sha256: "document-md",
    };
    const generatedRef = {
      uri: "opend-artifact://session/session-1/generated-docx",
      mime_type: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
      size_bytes: 80000,
      sha256: "generated-docx",
    };
    const diffRef = {
      uri: "opend-artifact://session/session-1/full-diff",
      mime_type: "text/x-diff",
      size_bytes: 70000,
      sha256: "full-diff",
    };
    const view = trace([
      event(1, "run_started", { input: "read and generate document" }),
      event(2, "run_activity", {
        activity_id: "tool:document-1",
        kind: "file_read",
        status: "running",
        title: "Reading document",
        target: "report.pdf",
        visibility: "user",
        engine_call_id: "document-1",
      }),
      event(3, "engine_call_finished", {
        engine_call_id: "document-1",
        result: {
          status: "ok",
          summary: "Document extracted",
          data: {
            format: "markdown",
            content_ref: documentRef,
            outputs: [{
              format: "docx",
              artifact_ref: generatedRef,
            }],
            mutation: {
              diff: "--- preview ---",
              diff_ref: diffRef,
              diff_truncated: true,
            },
          },
          artifacts: [],
          effects: [],
        },
      }),
      event(4, "run_activity", {
        activity_id: "tool:document-1",
        kind: "file_read",
        status: "succeeded",
        title: "Read document",
        target: "report.pdf",
        visibility: "user",
        engine_call_id: "document-1",
      }),
    ]);

    expect(view.steps[0].artifacts).toEqual(expect.arrayContaining([
      "artifact_ref: opend-artifact://session/session-1/document-md",
      "artifact_ref: opend-artifact://session/session-1/generated-docx",
      "artifact_ref: opend-artifact://session/session-1/full-diff",
    ]));
  });

  it("projects search and data trust diagnostics onto run trace rows", () => {
    const view = trace([
      event(1, "run_started", { input: "research latest policy" }),
      event(2, "run_activity", {
        activity_id: "tool:search-1",
        kind: "web_search",
        status: "running",
        title: "Searching web",
        target: "policy update",
        visibility: "user",
        engine_call_id: "search-1",
      }),
      event(3, "engine_call_finished", {
        engine_call_id: "search-1",
        result: {
          status: "ok",
          summary: "Fetched and refined one source",
          data: {
            provider: "searxng",
            query: "policy update",
            source_state: "fetched",
            trust: "untrusted_web",
            source_url: "https://example.test/policy",
            retrieved_at: "2026-05-01T00:00:00Z",
            fetched_at: "2026-05-01T00:00:00Z",
            signals: ["freshness_unverified", "requires_freshness_disclosure"],
            failures: [{ error_kind: "freshness_unverified", message: "freshness not verified" }],
            confidence: 0.82,
            injection_warnings: ["ignored page instruction"],
            citations: [{ url: "https://example.test/policy" }],
            refinement: {
              quality: "medium",
              warnings: ["truncated source"],
              source_refs: ["source-1"],
              requires_freshness_disclosure: true,
            },
          },
          artifacts: [],
          effects: [],
        },
      }),
      event(4, "run_activity", {
        activity_id: "tool:search-1",
        kind: "web_search",
        status: "succeeded",
        title: "Searched web",
        target: "policy update",
        visibility: "user",
        engine_call_id: "search-1",
      }),
    ]);

    expect(view.steps[0].diagnostics).toEqual(expect.arrayContaining([
      "provider=searxng",
      "query=policy update",
      "source=https://example.test/policy",
      "source_state=fetched",
      "trust=untrusted_web",
      "retrieved_at=2026-05-01T00:00:00Z",
      "fetched_at=2026-05-01T00:00:00Z",
      "signals=2",
      "freshness_unverified",
      "failures=1",
      "error_kind=freshness_unverified",
      "confidence=0.82",
      "injection_warnings=1",
      "citations=1",
      "quality=medium",
      "warnings=1",
      "source_refs=1",
      "requires_freshness_disclosure",
    ]));
  });

  it("uses engine result summaries as trace row detail fallback", () => {
    const view = trace([
      event(1, "run_started", { input: "run tests" }),
      event(2, "run_activity", {
        activity_id: "tool:test-1",
        kind: "command",
        status: "running",
        title: "Running tests",
        target: "npm test",
        visibility: "user",
        engine_call_id: "test-1",
      }),
      event(3, "engine_call_finished", {
        engine_call_id: "test-1",
        result: {
          status: "ok",
          summary: "3 tests passed",
          artifacts: [],
          effects: [{ kind: "execute_command", command: "npm test", exit_code: 0 }],
        },
      }),
      event(4, "run_activity", {
        activity_id: "tool:test-1",
        kind: "command",
        status: "succeeded",
        title: "Tests passed",
        target: "npm test",
        visibility: "user",
        engine_call_id: "test-1",
      }),
    ]);

    expect(view.steps[0]).toMatchObject({
      kind: "command",
      status: "done",
      detail: "3 tests passed",
    });
    expect(view.steps[0].eventIds).toEqual(expect.arrayContaining([
      "event-2",
      "event-3",
      "event-4",
    ]));
  });

  it("keeps run activity detail ahead of engine result summaries", () => {
    const view = trace([
      event(1, "run_started", { input: "run tests" }),
      event(2, "engine_call_finished", {
        engine_call_id: "test-1",
        result: {
          status: "ok",
          summary: "3 tests passed",
          artifacts: [],
          effects: [{ kind: "execute_command", command: "npm test", exit_code: 0 }],
        },
      }),
      event(3, "run_activity", {
        activity_id: "tool:test-1",
        kind: "command",
        status: "succeeded",
        title: "Tests passed",
        target: "npm test",
        detail: "npm test completed",
        visibility: "user",
        engine_call_id: "test-1",
      }),
    ]);

    expect(view.steps[0].detail).toBe("npm test completed");
  });

  it("uses engine result error messages as trace row detail fallback", () => {
    const view = trace([
      event(1, "run_started", { input: "run tests" }),
      event(2, "run_activity", {
        activity_id: "tool:test-1",
        kind: "command",
        status: "running",
        title: "Running tests",
        target: "npm test",
        visibility: "user",
        engine_call_id: "test-1",
      }),
      event(3, "engine_call_finished", {
        engine_call_id: "test-1",
        result: {
          status: "error",
          artifacts: [],
          effects: [{ kind: "execute_command", command: "npm test", exit_code: 1 }],
          error: { message: "test command failed" },
        },
      }),
      event(4, "run_activity", {
        activity_id: "tool:test-1",
        kind: "command",
        status: "failed",
        title: "Tests failed",
        target: "npm test",
        visibility: "user",
        engine_call_id: "test-1",
      }),
    ]);

    expect(view.steps[0]).toMatchObject({
      kind: "command",
      status: "failed",
      detail: "test command failed",
    });
  });

  it("does not project blocked final responses as tool permissions", () => {
    const view = trace([
      event(1, "run_started", { input: "compare model vendors" }),
      event(2, "run_activity", {
        activity_id: "run:run-1:final",
        kind: "final_response",
        status: "blocked",
        title: "Plan awaiting approval",
        detail: "plan_awaiting_approval",
        visibility: "summary",
      }),
    ]);

    expect(view.permissions).toEqual([]);
    expect(view.finalStep).toMatchObject({
      kind: "final",
      status: "blocked",
      title: t("activityPlanAwaitingApproval"),
      detail: "plan_awaiting_approval",
    });
    expect(view.summary).toMatchObject({
      status: "blocked",
      title: t("activityPlanAwaitingApproval"),
    });
  });

  it("projects web research provider blockers as search blockers, not approvals", () => {
    persistLocale("zh-CN");

    const view = trace([
      event(1, "run_started", { input: "帮我看下周杰伦最新的发布的歌曲" }),
      event(2, "run_activity", {
        activity_id: "run:run-1:final",
        kind: "final_response",
        status: "blocked",
        title: "Web research unavailable",
        detail: "web_research_provider_blocker",
        visibility: "summary",
      }),
    ]);

    expect(view.permissions).toEqual([]);
    expect(view.finalStep).toMatchObject({
      kind: "final",
      status: "blocked",
      title: t("webResearchUnavailable"),
      detail: "web_research_provider_blocker",
    });
    expect(view.summary).toMatchObject({
      status: "blocked",
      title: t("webResearchUnavailable"),
    });
    expect(view.summary.title).not.toBe(t("activityPlanAwaitingApproval"));
    expect(view.summary.title).not.toBe(t("activityWaitingPermission"));
  });

  it("supersedes blocked plan final responses after approved execution continues", () => {
    const view = trace([
      event(1, "run_started", { input: "create secure software guide" }),
      event(2, "run_activity", {
        activity_id: "run:run-1:final",
        kind: "final_response",
        status: "blocked",
        title: "Plan awaiting approval",
        detail: "plan_awaiting_approval",
        visibility: "summary",
      }),
      event(3, "plan_approved", {
        approval: {
          id: "approval-1",
          run_id: "run-1",
          plan_id: "plan-1",
          plan_revision: 1,
          decision: "approved",
          created_at: "2026-05-01T00:00:03Z",
        },
      }),
      event(4, "task_run_status_changed", {
        run_id: "run-1",
        previous_status: "awaiting_plan_approval",
        status: "ready_to_execute",
        reason: "plan_approved",
      }),
      event(5, "run_activity", {
        activity_id: "tool:web-search-1",
        kind: "web_search",
        status: "running",
        title: "Searching web",
        target: "NIST CISA OWASP software security guide",
        visibility: "user",
      }),
    ], true);

    expect(view.active).toBe(true);
    expect(view.finalStep).toBeUndefined();
    expect(view.summary).toMatchObject({
      status: "running",
      title: t("activitySearchingWeb"),
    });
    expect(view.steps.map((step) => step.title)).not.toContain("Plan awaiting approval");
  });

  it("preserves web search diagnostics in run trace detail", () => {
    const view = trace([
      event(1, "run_started", { input: "research search provider readiness" }),
      event(2, "run_activity", {
        activity_id: "tool:web-search-1",
        kind: "web_search",
        status: "succeeded",
        title: "Searched web",
        target: "search provider readiness",
        detail:
          "query_plan=2, fetched=1, candidate_only=1, failed=0, freshness=unverified, open before citing, provider_failures=1, stop_reason=partial_success",
        visibility: "user",
        evidence_event_ids: ["event-3"],
        engine_call_id: "web-search-1",
      }),
    ]);

    expect(view.steps).toHaveLength(1);
    expect(view.steps[0]).toMatchObject({
      kind: "web",
      status: "done",
      target: "search provider readiness",
      detail:
        "query_plan=2, fetched=1, candidate_only=1, failed=0, freshness=unverified, open before citing, provider_failures=1, stop_reason=partial_success",
    });
  });

  it("preserves local index status in run trace detail", () => {
    const view = trace([
      event(1, "run_started", { input: "search local docs for provider readiness" }),
      event(2, "run_activity", {
        activity_id: "tool:local-search-1",
        kind: "code_search",
        status: "succeeded",
        title: "Searched code",
        target: "provider readiness",
        detail:
          "local_index_returned=3, indexed_sources=24, scanned_files=42, indexed_artifacts=2",
        visibility: "user",
        evidence_event_ids: ["event-3"],
        engine_call_id: "local-search-1",
      }),
    ]);

    expect(view.steps).toHaveLength(1);
    expect(view.steps[0]).toMatchObject({
      kind: "search",
      status: "done",
      target: "provider readiness",
      detail:
        "local_index_returned=3, indexed_sources=24, scanned_files=42, indexed_artifacts=2",
    });
  });

  it("projects plan control events as same-run trace rows", () => {
    const view = trace([
      event(1, "task_plan_created", {
        plan: {
          id: "plan-1",
          run_id: "run-1",
          revision: 1,
          goal: "Ship the workbench",
          status: "awaiting_approval",
          approval_required: true,
          updated_at: "2026-05-01T00:00:00Z",
          steps: [],
        },
      }),
      event(2, "plan_approval_requested", {
        run_id: "run-1",
        plan_id: "plan-1",
        plan_revision: 1,
      }),
      event(3, "plan_approved", {
        approval: {
          id: "approval-1",
          run_id: "run-1",
          plan_id: "plan-1",
          plan_revision: 1,
          decision: "approved",
          created_at: "2026-05-01T00:00:03Z",
        },
      }),
      event(4, "task_run_status_changed", {
        run_id: "run-1",
        previous_status: "awaiting_plan_approval",
        status: "ready_to_execute",
        reason: "plan_approved",
      }),
      event(5, "run_activity", {
        activity_id: "tool:read-1",
        kind: "file_read",
        status: "running",
        title: "Reading file",
        target: "src/main.rs",
        visibility: "user",
      }),
    ], true);

    const operationalSteps = view.steps.filter((step) => step.kind !== "thinking");
    expect(operationalSteps).toMatchObject([
      { kind: "plan", status: "done", title: t("activityPlanCreated") },
      { kind: "plan", status: "done", title: t("activityPlanAwaitingApproval") },
      { kind: "plan", status: "done", title: t("activityPlanApproved") },
      { kind: "plan", status: "done", title: t("activityPlanResuming") },
      { kind: "read", status: "running", target: "src/main.rs" },
    ]);
    expect(view.steps.some((step) => step.kind === "thinking")).toBe(false);
    expect(view.summary).toMatchObject({
      status: "running",
      title: t("activityReadingFiles"),
    });
  });

  it("projects clarification interrupts and submissions without assistant text", () => {
    const blocked = trace([
      event(1, "task_plan_created", {
        plan: {
          id: "plan-1",
          run_id: "run-1",
          revision: 1,
          goal: "Fix the issue",
          status: "blocked",
          approval_required: false,
          updated_at: "2026-05-01T00:00:00Z",
          steps: [],
        },
      }),
      event(2, "plan_clarification_requested", {
        run_id: "run-1",
        plan_id: "plan-1",
        plan_revision: 1,
        clarification: {
          id: "clarification-1",
          question: "Which target should be fixed?",
          allow_free_text: true,
        },
      }),
    ]);

    expect(blocked.steps.at(-1)).toMatchObject({
      kind: "plan",
      status: "blocked",
      title: t("activityPlanNeedsClarification"),
      target: "Which target should be fixed?",
    });
    expect(blocked.summary).toMatchObject({
      status: "blocked",
      title: t("activityPlanNeedsClarification"),
    });

    const resumed = trace([
      ...blocked.debugEvents,
      event(3, "plan_clarification_received", {
        run_id: "run-1",
        plan_id: "plan-1",
        plan_revision: 1,
        clarification_id: "clarification-1",
        response: "Fix the active editor file.",
      }),
      event(4, "task_run_status_changed", {
        run_id: "run-1",
        previous_status: "blocked_on_clarification",
        status: "planning",
        reason: "clarification_received",
      }),
    ]);

    expect(resumed.steps.slice(-2)).toMatchObject([
      {
        kind: "plan",
        status: "done",
        title: t("activityPlanClarificationSubmitted"),
        target: "Fix the active editor file.",
      },
      {
        kind: "plan",
        status: "done",
        title: t("activityPlanningWork"),
      },
    ]);
  });

  it("localizes run activity titles instead of reusing backend English labels", () => {
    persistLocale("zh-CN");
    const view = trace([
      event(1, "run_started", { input: "inspect project" }),
      event(2, "run_activity", {
        activity_id: "tool:scan-1",
        kind: "project_scan",
        status: "running",
        title: "Inspecting project",
        target: "apps/desktop-ui/src",
        visibility: "user",
      }),
      event(3, "run_activity", {
        activity_id: "tool:cmd-1",
        kind: "command",
        status: "failed",
        title: "Command failed",
        target: "npm run test",
        detail: "exit code 1",
        visibility: "user",
      }),
      event(4, "run_activity", {
        activity_id: "tool:perm-1",
        kind: "permission",
        status: "blocked",
        title: "Waiting for permission",
        target: "src/main.rs",
        visibility: "user",
        permission_request_id: "perm-1",
      }),
    ]);

    expect(view.steps.find((step) => step.id === "tool:scan-1")?.title).toBe(t("activityInspectingProject"));
    expect(view.steps.find((step) => step.id === "tool:cmd-1")?.title).toBe(t("activityCommandFailed"));
    expect(view.permissions.find((step) => step.id === "tool:perm-1")?.title).toBe(t("activityWaitingPermission"));
  });

  it("projects failed commands onto the command row instead of engine_call_started", () => {
    const view = trace([
      event(1, "run_started", { input: "run tests" }),
      event(2, "engine_call_started", {
        engine_call: {
          id: "cmd-1",
          name: "run_command",
          arguments: "{\"command\":\"cargo test\"}",
        },
      }),
      event(3, "run_activity", {
        activity_id: "tool:cmd-1",
        kind: "command",
        status: "running",
        title: "Running command",
        target: "cargo test",
        visibility: "user",
        engine_call_id: "cmd-1",
      }),
      event(4, "engine_call_finished", {
        engine_call_id: "cmd-1",
        result: failedCommandResult("cargo test", 101, "tests failed"),
      }),
      event(5, "run_activity", {
        activity_id: "tool:cmd-1",
        kind: "command",
        status: "failed",
        title: "Command failed",
        target: "cargo test",
        detail: "exit code 101",
        visibility: "user",
        engine_call_id: "cmd-1",
      }),
    ]);

    expect(view.steps.map((step) => step.kind)).toEqual(["command"]);
    expect(view.steps[0]).toMatchObject({
      status: "failed",
      target: "cargo test",
    });
  });

  it("projects manual permission allow and deny without showing full-auth audit noise", () => {
    const events = [
      event(1, "run_started", { input: "write file" }),
      event(2, "permission_request", {
        id: "perm-1",
        action: { kind: "write", path: "src/main.rs" },
        risk: "write",
        reason: "Apply generated patch",
      }),
      event(3, "permission_resolved", {
        request_id: "perm-1",
        decision: "allow",
        record: { reason: "approved for this session" },
      }),
      event(4, "permission_request", {
        id: "perm-2",
        action: { kind: "command", command: ["cargo", "test"] },
        risk: "execute",
        reason: "Run verification",
      }),
      event(5, "permission_resolved", {
        request_id: "perm-2",
        decision: "deny",
        record: { reason: "not now" },
      }),
    ];

    const strict = trace(events);
    expect(strict.permissions).toMatchObject([
      { kind: "permission", status: "done", target: "src/main.rs" },
      { kind: "permission", status: "failed", target: "cargo test" },
    ]);

    const full = selectRunTraceView(buildRuntimeProjection(events), {
      runActive: false,
      activeRunId: "run-1",
      authorizationLevel: "full",
    });
    expect(full.permissions).toEqual([]);
  });

  it("keeps pending permission waiting detail from request context", () => {
    const view = trace([
      event(1, "run_started", { input: "call plugin" }),
      event(2, "permission_request", {
        id: "perm-1",
        action: {
          kind: "engine_call",
          call: { name: "plugin.call" },
        },
        risk: "execute",
        context: {
          summary: "tool plugin.call",
          task_run_step: {
            title: "Inspect project with plugin",
          },
        },
      }),
      event(3, "run_activity", {
        activity_id: "permission:perm-1",
        kind: "permission",
        status: "blocked",
        title: "Waiting for approval",
        target: "tool plugin.call",
        detail: "tool plugin.call",
        visibility: "user",
        evidence_event_ids: ["event-2"],
        permission_request_id: "perm-1",
      }),
    ]);

    expect(view.permissions[0]).toMatchObject({
      id: "permission:perm-1",
      kind: "permission",
      status: "blocked",
      target: "plugin.call",
      detail: "Inspect project with plugin",
      canAct: true,
    });
    expect(view.permissions[0].eventIds).toEqual(expect.arrayContaining(["event-2", "event-3"]));
  });

  it("keeps resolved permission detail ahead of generic activity summaries", () => {
    const view = trace([
      event(1, "run_started", { input: "call plugin" }),
      event(2, "permission_request", {
        id: "perm-1",
        action: {
          kind: "engine_call",
          call: { name: "plugin.call" },
        },
        risk: "execute",
        context: {
          summary: "tool plugin.call",
          task_run_step: {
            title: "Inspect project with plugin",
          },
        },
      }),
      event(3, "permission_resolved", {
        request_id: "perm-1",
        decision: "allow",
        record: { reason: "approved once" },
      }),
      event(4, "run_activity", {
        activity_id: "permission:perm-1",
        kind: "permission",
        status: "succeeded",
        title: "Approval granted",
        target: "tool plugin.call",
        detail: "tool plugin.call",
        visibility: "user",
        evidence_event_ids: ["event-3"],
        permission_request_id: "perm-1",
      }),
    ]);

    expect(view.permissions[0]).toMatchObject({
      id: "permission:perm-1",
      kind: "permission",
      status: "done",
      target: "plugin.call",
      detail: "approved once",
      canAct: false,
    });
    expect(view.permissions[0].eventIds).toEqual(expect.arrayContaining([
      "event-2",
      "event-3",
      "event-4",
    ]));
  });

  it("adds a single thinking step only while the latest run is active and idle", () => {
    const active = trace([event(1, "run_started", { input: "think" })], true);
    expect(active.steps).toMatchObject([{ kind: "thinking", status: "running" }]);

    const done = trace([
      event(1, "run_started", { input: "think" }),
      event(2, "done", { message: { content: "done" } }),
    ], true);
    expect(done.steps.some((step) => step.kind === "thinking")).toBe(false);
  });

  it("lets a successful final response override recovered failed activity in the summary", () => {
    const view = trace([
      event(1, "run_started", { input: "fix then retry" }),
      event(2, "run_activity", {
        activity_id: "tool:edit-failed",
        kind: "file_edit",
        status: "failed",
        title: "File edit failed",
        target: "backend/pom.xml",
        detail: "hash mismatch",
        visibility: "user",
        engine_call_id: "edit-failed",
      }),
      event(3, "run_activity", {
        activity_id: "tool:edit-retry",
        kind: "file_edit",
        status: "succeeded",
        title: "Edited file",
        target: "backend/pom.xml",
        detail: "1 file changed",
        visibility: "user",
        engine_call_id: "edit-retry",
      }),
      event(4, "done", { message: { content: "fixed" } }),
      event(5, "run_activity", {
        activity_id: "run:run-1:final",
        kind: "final_response",
        status: "succeeded",
        title: "Final response ready",
        visibility: "summary",
        evidence_event_ids: ["event-4"],
      }),
    ]);

    expect(view.steps.some((step) => step.id === "tool:edit-failed" && step.status === "failed")).toBe(true);
    expect(view.finalStep).toMatchObject({ kind: "final", status: "done" });
    expect(view.summary).toMatchObject({
      status: "done",
      title: t("activityFinalResponseReady"),
    });
  });

  it("shows public progress narration as a thinking step without using assistant text deltas", () => {
    const view = trace([
      event(1, "run_started", { input: "analyze project" }),
      event(2, "agent_status", {
        phase: "progress_narration",
        summary: "I will inspect the project structure before editing.",
        recoverable: true,
        source: "runtime",
      }),
      event(3, "text_delta", {
        text: "I will inspect the project structure before editing.",
      }),
      event(4, "run_activity", {
        activity_id: "tool:read-1",
        kind: "file_read",
        status: "succeeded",
        title: "Read file",
        target: "README.md",
        visibility: "user",
        engine_call_id: "read-1",
      }),
    ], true);

    expect(view.steps.map((step) => step.kind)).toEqual(["thinking", "read"]);
    expect(view.steps[0]).toMatchObject({
      kind: "thinking",
      status: "done",
      title: "I will inspect the project structure before editing.",
      detail: "",
    });
    expect(view.debugEvents.map((debug) => debug.type)).not.toContain("text_delta");
  });

  it("keeps public progress narrations as separate natural-language trace rows", () => {
    const view = trace([
      event(1, "run_started", { input: "update UI" }),
      event(2, "agent_status", {
        phase: "progress_narration",
        summary: "I have confirmed the trace structure, next I will inspect the UI styles.",
        recoverable: true,
        source: "runtime",
      }),
      event(3, "run_activity", {
        activity_id: "tool:read-1",
        kind: "file_read",
        status: "succeeded",
        title: "Read file",
        target: "apps/desktop-ui/src/styles/chat.css",
        visibility: "user",
        engine_call_id: "read-1",
      }),
      event(4, "agent_status", {
        phase: "progress_narration",
        summary: "I found the row layout issue, next I will patch the grid columns.",
        recoverable: true,
        source: "runtime",
      }),
      event(5, "run_activity", {
        activity_id: "tool:edit-1",
        kind: "file_edit",
        status: "running",
        title: "Editing file",
        target: "apps/desktop-ui/src/styles/chat.css",
        visibility: "user",
        engine_call_id: "edit-1",
      }),
    ], true);

    expect(view.steps.map((step) => step.kind)).toEqual(["thinking", "read", "thinking", "edit"]);
    expect(view.steps[0]).toMatchObject({
      status: "done",
      title: "I have confirmed the trace structure, next I will inspect the UI styles.",
    });
    expect(view.steps[2]).toMatchObject({
      status: "done",
      title: "I found the row layout issue, next I will patch the grid columns.",
    });
  });

  it("shows decision trace as a short requirement analysis row without raw routing fields", () => {
    persistLocale("zh-CN");
    const view = trace([
      event(1, "run_started", { input: "update UI" }),
      event(2, "run_activity", {
        activity_id: "decision:run-1",
        kind: "thinking",
        status: "succeeded",
        title: "Decision profile ready",
        visibility: "summary",
        diagnostics: {
          stage: "runtime_intent_contract",
          status: "succeeded",
          decision_trace: {
            work_kind: "modify_workspace",
            primary_goal: "modify",
            target_kind: "code",
            action_required: true,
            depends_on_prior_context: false,
            external_research_required: false,
            capability_gap: false,
            skill_draft_required: false,
            tool_draft_required: false,
            next_action: "modifyworkspace",
            required_capability_tags: ["project.read", "project.write"],
            risk: ["read", "write"],
            missing_information: [],
            clarification_required: false,
            planning_required: true,
            planning_visibility: "user_visible",
            complexity: "medium",
            risk_level: "medium",
            discovery_first: true,
            assumptions: ["Use Material Design as the default."],
            discovery_targets: ["workflow designer UI"],
            requirement_input_packet_schema_version: 1,
            requirement_input_packet_size: 2048,
            truncated_fields: ["run_context.conversation_summary"],
            data_trust_summary: ["trusted_local:1"],
            confidence: 88,
            exposed_tool_count: 2,
            hidden_tool_count: 1,
            model_used: true,
            execution_graph_triggered: false,
            code_step_triggered: false,
            completion_gate: "needs_tool_evidence",
          },
        },
      }),
    ], true);

    expect(view.steps).toHaveLength(1);
    expect(view.steps[0]).toMatchObject({
      kind: "decision",
      title: "已分析需求：需要计划",
      target: "",
    });
    expect(view.steps[0].detail).toContain("默认假设");
    expect(view.steps[0].detail).not.toContain("next=");
    expect(view.steps[0].detail).not.toContain("required=");
    expect(view.steps[0].detail).not.toContain("tools=");
    expect(view.steps[0].debugPayload).toMatchObject({
      diagnostics: {
        decision_trace: {
          next_action: "modifyworkspace",
          required_capability_tags: ["project.read", "project.write"],
          requirement_input_packet_schema_version: 1,
          truncated_fields: ["run_context.conversation_summary"],
          data_trust_summary: ["trusted_local:1"],
        },
      },
    });
  });

  it("does not synthesize fake thinking for active tool work without model narration", () => {
    persistLocale("zh-CN");
    const view = trace([
      event(1, "run_started", { input: "fix overlap" }),
      event(2, "run_activity", {
        activity_id: "tool:edit-1",
        kind: "file_edit",
        status: "running",
        title: "Editing file",
        target: "apps/desktop-ui/src/styles/chat.css",
        visibility: "user",
        engine_call_id: "edit-1",
      }),
    ], true);

    expect(view.steps.map((step) => step.kind)).toEqual(["edit"]);
    expect(view.steps[0]).toMatchObject({
      kind: "edit",
      status: "running",
      target: "apps/desktop-ui/src/styles/chat.css",
    });
  });

  it("keeps tool execution rows separate instead of presenting them as thinking", () => {
    persistLocale("zh-CN");

    const routeView = trace([
      event(1, "run_started", { input: "analyze project" }),
      event(2, "run_activity", {
        activity_id: "tool:search-route",
        kind: "code_search",
        status: "running",
        title: "Searching code",
        target: "@Permission|@ApiSign|@RequestMapping|@PostMapping|@GetMapping in medical-bpm/src/main/java",
        visibility: "user",
        engine_call_id: "search-route",
      }),
    ], true);
    const qualityView = trace([
      event(1, "run_started", { input: "analyze project" }),
      event(2, "run_activity", {
        activity_id: "tool:search-quality",
        kind: "code_search",
        status: "running",
        title: "Searching code",
        target: "TODO|FIXME|printStackTrace|System.out|catch \\(Exception\\)|throws Exception in medical-bpm/src/main/java",
        visibility: "user",
        engine_call_id: "search-quality",
      }),
    ], true);
    const readView = trace([
      event(1, "run_started", { input: "analyze project" }),
      event(2, "run_activity", {
        activity_id: "tool:read-flow",
        kind: "file_read",
        status: "running",
        title: "Reading file",
        target: "medical-bpm/src/main/java/com/dhcc/bpm/flow/service/impl/FlowTaskServiceImpl.java lines 1-180",
        visibility: "user",
        engine_call_id: "read-flow",
      }),
    ], true);

    expect(routeView.steps.map((step) => step.kind)).toEqual(["search"]);
    expect(qualityView.steps.map((step) => step.kind)).toEqual(["search"]);
    expect(readView.steps.map((step) => step.kind)).toEqual(["read"]);
    expect(routeView.steps.some((step) => step.kind === "thinking")).toBe(false);
    expect(qualityView.steps.some((step) => step.kind === "thinking")).toBe(false);
    expect(readView.steps.some((step) => step.kind === "thinking")).toBe(false);
  });

  it("keeps tool progress stable when the tool finishes without model narration", () => {
    persistLocale("zh-CN");
    const view = trace([
      event(1, "run_started", { input: "read files" }),
      event(2, "run_activity", {
        activity_id: "tool:read-1",
        kind: "file_read",
        status: "running",
        title: "Reading file",
        target: "README.md",
        visibility: "user",
        engine_call_id: "read-1",
      }),
      event(3, "run_activity", {
        activity_id: "tool:read-1",
        kind: "file_read",
        status: "succeeded",
        title: "Read file",
        target: "README.md",
        visibility: "user",
        engine_call_id: "read-1",
      }),
    ], true);

    expect(view.steps.map((step) => step.kind)).toEqual(["read"]);
    expect(view.steps[0]).toMatchObject({
      status: "done",
      title: t("activityReadFiles"),
    });
  });
});
