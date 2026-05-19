import { beforeEach, describe, expect, it } from "vitest";
import {
  bindPlanCardsToUserMessages,
  buildRuntimeProjection,
  hasTerminalRunEvent,
  isBlockedFinalResponseRunActivity,
  selectPendingPermission,
  runtimeEventPreservesStreamingText,
  selectRunDiagnostics,
  selectRunPlanViewState,
  selectRunSummaryViewState,
  selectTimelineRows,
  selectRuntimeProjectionView,
} from "../features/chat-runtime";
import type { RunTraceViewEntry } from "../features/chat-runtime";
import { persistLocale, t } from "../i18n";
import type { AgentRunView, PlanCardView, RuntimeEvent, SessionMessage, TaskPlan } from "../types";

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
    timestamp: `2026-05-01T00:00:0${sequence}Z`,
    type,
    payload,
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
    effects: [{
      kind: "execute_command",
      command,
      exit_code: exitCode,
      timed_out: false,
    }],
    error: { message },
  };
}

function planCard(overrides: Partial<PlanCardView> & Pick<PlanCardView, "key">): PlanCardView {
  return {
    goal: overrides.key,
    approvalRequired: false,
    steps: [],
    actionable: false,
    ...overrides,
  };
}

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

function agentRunView(status: AgentRunView["status"], title = "Runtime title"): AgentRunView {
  return {
    status,
    title,
    summary: "",
    event_count: 0,
  };
}

function taskPlan(goal: string): TaskPlan {
  return {
    goal,
    updated_at: "2026-05-01T00:00:00Z",
    steps: [],
  };
}

function runTraceEntry(
  runId: string,
  input: string,
  startedAt: string,
): RunTraceViewEntry {
  return {
    runId,
    input,
    firstSequence: 1,
    startedAt,
    lastEventAt: startedAt,
    finalText: "",
    trace: {
      runId,
      summary: {
        title: "Run",
        detail: "",
        status: "done",
        count: 0,
      },
      steps: [],
      permissions: [],
      debugEvents: [],
      active: false,
      retained: false,
    },
  };
}

beforeEach(() => {
  localStorage.clear();
  persistLocale("en-US");
});

describe("runtime projection selectors", () => {
  it("derives permission state from the replayed runtime projection", () => {
    const request = event(2, "permission_request", {
      id: "perm-1",
      action: { kind: "write", path: "src/App.tsx" },
      risk: "write",
      reason: "Apply generated patch",
    });
    const projection = buildRuntimeProjection([
      event(1, "run_started", { input: "edit app" }),
      request,
    ]);

    expect(selectPendingPermission(projection)?.id).toBe("event-2");
    expect(
      selectRuntimeProjectionView(projection, {
        messages: [],
        authorizationLevel: "auto",
      }).agentRunView.status,
    ).toBe("blocked");

    const resolved = buildRuntimeProjection([
      ...projection.orderedEvents,
      event(3, "permission_resolved", {
        request_id: "perm-1",
        decision: "allow",
      }),
    ]);
    expect(selectPendingPermission(resolved)).toBeUndefined();

    const fullAuth = selectRuntimeProjectionView(projection, {
      messages: [],
      authorizationLevel: "full",
    });
    expect(fullAuth.pendingPermission).toBeUndefined();
    expect(fullAuth.agentRunView.status).not.toBe("blocked");
  });

  it("drops stale permission prompts after a terminal replay event", () => {
    const projection = buildRuntimeProjection([
      event(1, "run_started", { input: "edit app" }),
      event(2, "permission_request", {
        id: "perm-1",
        action: { kind: "write", path: "src/App.tsx" },
        risk: "write",
      }),
      event(3, "run_activity", {
        activity_id: "run:run-1:error",
        kind: "error",
        status: "blocked",
        title: "Permission denied",
        detail: "User denied the write",
        visibility: "summary",
      }),
    ]);

    expect(selectPendingPermission(projection)).toBeUndefined();
    expect(selectRunDiagnostics(projection)?.status).toBe("blocked");
    expect(selectRunDiagnostics(projection)?.failureStage).toBe("error");
  });

  it("detects terminal events within a target run boundary when run id is missing", () => {
    const runOneStart = event(1, "run_started", { input: "first" });
    const runOneDone = {
      ...event(2, "done", { message: { content: "first answer" } }),
      run_id: undefined,
    };
    const runTwoStart = {
      ...event(3, "run_started", { input: "second" }),
      run_id: "run-2",
    };

    expect(hasTerminalRunEvent([runOneStart, runOneDone], "run-1")).toBe(true);
    expect(hasTerminalRunEvent([runOneStart, runOneDone, runTwoStart], "run-2")).toBe(false);
    expect(hasTerminalRunEvent([runOneStart, runOneDone, runTwoStart], undefined)).toBe(false);
  });

  it("centralizes runtime event clear-state semantics", () => {
    expect(isBlockedFinalResponseRunActivity(event(1, "run_activity", {
      kind: "final_response",
      status: "blocked",
    }))).toBe(true);
    expect(isBlockedFinalResponseRunActivity(event(2, "run_activity", {
      kind: "error",
      status: "blocked",
    }))).toBe(false);
    expect(runtimeEventPreservesStreamingText(event(3, "error", {
      error: "failed",
    }))).toBe(true);
    expect(runtimeEventPreservesStreamingText(event(4, "done", {
      message: { content: "done" },
    }))).toBe(false);
  });

  it("projects shared terminal run events as runtime timeline rows", () => {
    const completedRows = selectTimelineRows(buildRuntimeProjection([
      event(1, "run_started", { input: "finish task" }),
      event(2, "task_run_completed", {
        run_id: "run-1",
        status: "completed",
        message: "All steps completed",
      }),
    ]));

    expect(completedRows).toHaveLength(1);
    expect(completedRows[0]).toMatchObject({
      type: "task_run_completed",
      kind: "runtime",
      groupLabel: "Run",
      title: "Run completed",
      detailSummary: "Runtime accepted the request and queued the new run. All steps completed",
      status: "done",
      accent: "success",
      emphasis: "primary",
    });

    const blockedRows = selectTimelineRows(buildRuntimeProjection([
      event(1, "run_started", { input: "approve plan" }),
      event(2, "run_activity", {
        activity_id: "run:run-1:final",
        kind: "final_response",
        status: "blocked",
        title: "Plan awaiting approval",
        detail: "plan_awaiting_approval",
        visibility: "summary",
      }),
    ]));

    expect(blockedRows).toHaveLength(1);
    expect(blockedRows[0]).toMatchObject({
      type: "run_activity",
      kind: "runtime",
      groupLabel: "Run",
      title: "Plan awaiting approval",
      detailSummary: "Runtime accepted the request and queued the new run. plan_awaiting_approval",
      status: "blocked",
      accent: "warning",
      emphasis: "primary",
    });
  });

  it("selects plan view state from projected plan cards", () => {
    const firstActionable = planCard({
      key: "plan-old",
      runId: "run-old",
      status: "awaiting_approval",
      actionable: true,
    });
    const latestActionable = planCard({
      key: "plan-approve",
      runId: "run-current",
      status: "awaiting_approval",
      actionable: true,
    });
    const currentProgress = planCard({
      key: "plan-running",
      runId: "run-current",
      status: "running",
      steps: [{
        id: 1,
        step_id: "write",
        title: "Write code",
        status: "running",
      }],
    });

    const state = selectRunPlanViewState(
      [firstActionable, latestActionable, currentProgress],
      "running",
      true,
      "run-current",
    );

    expect(state.actionablePlanCard?.key).toBe("plan-approve");
    expect(state.progressPlanCard?.key).toBe("plan-running");
    expect(state.currentStepId).toBe("write");
    expect(state.progressPanelVisible).toBe(true);
    expect(state.terminalReason).toBeUndefined();
  });

  it("selects run summary view state outside the overview component", () => {
    const running = selectRunSummaryViewState(
      agentRunView("running"),
      taskPlan("Implement U1"),
    );

    expect(running).toMatchObject({
      title: "Implement U1",
      detail: "Implement U1",
      eyebrow: t("agentWorking"),
      statusLabel: t("running"),
    });

    const complete = selectRunSummaryViewState(agentRunView("complete", ""));
    expect(complete).toMatchObject({
      title: t("agentComplete"),
      detail: t("agentComplete"),
      eyebrow: t("agentComplete"),
      statusLabel: t("done"),
    });
  });

  it("hides stale plan progress while a pending run is active", () => {
    const staleProgress = planCard({
      key: "plan-old",
      runId: "run-old",
      status: "approved",
    });

    expect(
      selectRunPlanViewState([staleProgress], "planning", true, "__pending__")
        .progressPlanCard,
    ).toBeUndefined();

    const settledState = selectRunPlanViewState(
      [staleProgress],
      "idle",
      false,
      "__pending__",
    );

    expect(settledState.progressPlanCard?.key).toBe("plan-old");
    expect(settledState.progressPanelVisible).toBe(true);
  });

  it("does not show a running plan progress panel after the run becomes terminal", () => {
    const runningPlan = planCard({
      key: "plan-stop",
      runId: "run-stop",
      status: "running",
      steps: [{
        id: 1,
        step_id: "write",
        title: "Write document",
        status: "running",
      }],
    });

    const state = selectRunPlanViewState(
      [runningPlan],
      "cancelled",
      false,
      "run-stop",
    );

    expect(state.progressPlanCard?.key).toBe("plan-stop");
    expect(state.currentStepId).toBe("write");
    expect(state.terminalReason).toBe("cancelled");
    expect(state.progressPanelVisible).toBe(false);
  });

  it("binds projected plan cards to the matching user messages", () => {
    const messages = [
      userMessage("first task", "2026-05-01T00:00:00Z"),
      assistantMessage("first answer", "2026-05-01T00:00:05Z"),
      userMessage("second task", "2026-05-01T00:01:00Z"),
    ];
    const firstPlan = planCard({
      key: "plan-first",
      runId: "run-1",
      status: "approved",
      runStartedAt: "2026-05-01T00:00:01Z",
    });
    const secondPlan = planCard({
      key: "plan-second",
      runId: "run-2",
      status: "awaiting_approval",
      runStartedAt: "2026-05-01T00:01:01Z",
    });

    const bindings = bindPlanCardsToUserMessages(
      messages,
      [secondPlan, firstPlan],
      [
        runTraceEntry("run-1", "first task", "2026-05-01T00:00:01Z"),
        runTraceEntry("run-2", "second task", "2026-05-01T00:01:01Z"),
      ],
    );

    expect(bindings.get(0)?.map((card) => card.key)).toEqual(["plan-first"]);
    expect(bindings.get(2)?.map((card) => card.key)).toEqual(["plan-second"]);
  });

  it("builds run diagnostics with failure stage, error code, tool, and permission evidence", () => {
    const projection = buildRuntimeProjection([
      event(1, "run_started", { input: "run tests" }),
      event(2, "agent_status", {
        phase: "running",
        stage: "loading_tools",
        summary: "Loading tools",
        elapsed_ms: 15,
      }),
      event(3, "permission_request", {
        id: "perm-1",
        action: { kind: "command", command: ["cargo", "test"] },
        risk: "execute",
        reason: "Run verification",
      }),
      event(4, "permission_resolved", {
        request_id: "perm-1",
        decision: "allow",
        record: { reason: "Approved for this session" },
      }),
      event(5, "engine_call_started", {
        engine_call: {
          id: "tool-1",
          name: "run_command",
          arguments: { command: "cargo test" },
        },
      }),
      event(6, "engine_call_finished", {
        engine_call_id: "tool-1",
        result: {
          ...failedCommandResult("cargo test", 101, "test failed"),
          diagnostics: {
            trace: {
              duration_ms: 88,
              artifact_count: 1,
              artifact_size_bytes: 11,
            },
          },
        },
      }),
      event(7, "error", {
        envelope: {
          code: "tool_failed",
          message: "cargo test failed",
        },
        source: "runtime",
      }),
    ]);

    const diagnostics = selectRunDiagnostics(projection)!;

    expect(diagnostics.status).toBe("failed");
    expect(diagnostics.traceId).toBe("run-1");
    expect(diagnostics.failureStage).toBe("error");
    expect(diagnostics.errorCode).toBe("tool_failed");
    expect(diagnostics.errorMessage).toBe("cargo test failed");
    expect(diagnostics.lastTool?.name).toBe("run_command");
    expect(diagnostics.lastTool?.status).toBe("failed");
    expect(diagnostics.lastTool?.error).toBe("test failed");
    expect(diagnostics.lastTool?.durationMs).toBe(88);
    expect(diagnostics.lastPermission?.status).toBe("allowed");
    expect(diagnostics.lastPermission?.policy).toBe("execute");
    expect(diagnostics.stageDurations[0]).toMatchObject({
      stage: "loading_tools",
      durationMs: 15,
    });
    expect(diagnostics.recentEvidence.map((item) => item.type)).toContain("engine_call_finished");
    expect(diagnostics.recentEvidence.find((item) => item.type === "engine_call_finished")?.detail)
      .toBe("88 ms, 1 artifacts, 11 bytes");
  });

  it("lets a later successful terminal event settle diagnostics after recovered errors", () => {
    const projection = buildRuntimeProjection([
      event(1, "run_started", { input: "recover and finish" }),
      event(2, "run_activity", {
        activity_id: "run:run-1:error",
        kind: "error",
        status: "blocked",
        title: "Recoverable interruption",
        detail: "waiting for retry",
        visibility: "summary",
      }),
      event(3, "done", { message: { content: "finished" } }),
      event(4, "run_activity", {
        activity_id: "run:run-1:final",
        kind: "final_response",
        status: "succeeded",
        title: "Final response ready",
        visibility: "summary",
      }),
    ]);

    const diagnostics = selectRunDiagnostics(projection)!;

    expect(diagnostics.status).toBe("succeeded");
    expect(diagnostics.lastFailure?.title).toBe("Recoverable interruption");
  });
});
