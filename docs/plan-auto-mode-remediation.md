# Plan / Auto Remediation Plan

Status: implemented repair slice for the current pass

Date: 2026-05-17

## Customer-visible failures

1. A generated plan no longer keeps the floating task-progress panel visible.
2. Clarification and confirmation questions can appear as normal assistant output,
   leaving the user without a structured way to choose, edit, or submit the
   answer before execution continues.
3. Plan mode currently turns very small chat inputs such as `nihao` into a task
   plan, even though the runtime has a decision engine that can classify direct
   chat separately from executable work.

## Current evidence

- `opend-core::AgentRuntime` already calls `compile_task` and
  `DecisionEngine::decide_runtime` before run control.
- `planning_control.rs` then treats `RunMode::Plan` as
  `AwaitApproval` for every non-clarification request, bypassing the direct chat
  and read-only decisions that Auto mode already uses.
- `TaskPlanClarification` exists in protocol and Desktop IPC, but the Desktop UI
  renders it as inline option buttons instead of a review/edit card.
- `OverviewView` can render `PlanProgressPanel`, but its visibility is coupled
  to the derived run terminal status instead of the actionable plan status.
- `TaskTopbar` hides Stop from a single `hasActiveRun` boolean, which can miss
  projection states that are still running or blocked.

## Design constraints

- Keep backend run control as the authority. UI submits actions by stable IDs
  and never decides whether a task should execute.
- Keep plan approval separate from tool permission. A plan approval only resumes
  the task run; writes, commands, plugins, MCP, and generated tools still go
  through permission/tool safety.
- Avoid natural-language approval matching. Use run/plan/revision IDs already
  present in the current implementation.
- Do not restore the deleted frontend `request-control` decision tree. It is not
  the durable authority.

## External references applied

- LangGraph interrupts model human input as a resumable pause with a structured,
  JSON-serializable payload and a same-thread resume value.
- AutoGen distinguishes feedback during a run from feedback to a subsequent run,
  and warns that blocking human input should be used deliberately.
- OpenAI Agents SDK documents a small runtime primitive set: agent loop, tools,
  guardrails, sessions, tracing, and human-in-the-loop. This supports keeping
  doWill's control plane in core rather than in the UI.

Reference links:

- https://docs.langchain.com/oss/python/langgraph/interrupts
- https://microsoft.github.io/autogen/stable/user-guide/agentchat-user-guide/tutorial/human-in-the-loop.html
- https://openai.github.io/openai-agents-python/
- https://openai.github.io/openai-agents-python/human_in_the_loop/
- https://openai.github.io/openai-agents-python/guardrails/

## Repair slice

1. Use the existing `RunGatePolicy` for Plan mode too. Direct chat can continue
   directly; clarification stays clarification; side-effectful or uncertain work
   remains plan-gated.
2. Add deterministic handling for greeting-only requests so they do not become
   low-confidence planning tasks.
3. Render plan clarification as a card with selectable options, free text,
   previous/next navigation, and one final submit action.
4. Keep the floating plan progress panel visible while a plan is awaiting
   approval, blocked on clarification, approved, or running.
5. Show the Stop control whenever the backend or current run projection says the
   session is running, planning, or blocked.
6. Add focused tests for the changed Plan-mode gate and UI projection behavior.

## Deferred work

- A broader output guardrail for arbitrary final assistant text that is not tied
  to a typed plan step should be added later as a runtime transition, not as
  brittle UI string parsing.
- Multi-question clarification should eventually be promoted into protocol as a
  first-class schema if backend planning begins emitting multiple independent
  interrupts per run.

## Implementation outcome

- Plan mode now uses the same backend run-gate policy as Auto mode for direct
  chat/read-only requests while keeping side-effectful or uncertain work gated by
  plan approval.
- Plan clarification is rendered as a structured review card with option
  selection, editable free text, previous/next navigation, and one final submit.
- Approved-plan `Clarify` steps now convert model final text into a typed
  `PlanClarificationRequested` event instead of persisting it as ordinary
  assistant output or streaming it as `text_delta`.
- The floating task-progress panel is driven by plan lifecycle state, so blocked
  or approval-waiting plans remain visible even after a terminal control event.
- The topbar Stop affordance also considers current run projection states
  (`running`, `planning`, and `blocked`) so it stays available while the backend
  still has a stoppable run.
