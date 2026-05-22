# doWill/OpenD System Audit Report for Third-Party Verification

Date: 2026-05-21

Repository: `F:\workspace\home\dowill`

Purpose: provide an evidence-first engineering report that a third party can verify from local code, logs, tests, and cited external references. This report does not claim the current system is production-mature. It identifies confirmed strengths, confirmed defects, inferred architecture risks, and missing verification.

Evidence levels used in this report:

- Confirmed by code/log/test: directly observed in the current working tree, local session logs, or commands run on 2026-05-21.
- Inferred from architecture: supported by repository structure, U1 docs, or multiple code paths, but not proven by an end-to-end production trace.
- Not yet verified: plausible but requires additional traces, tests, or product decisions.

External benchmark references used as comparison points:

- [LangGraph durable execution](https://docs.langchain.com/oss/python/langgraph/durable-execution) and [persistence](https://docs.langchain.com/oss/python/langgraph/persistence): checkpointed, resumable graph execution and human-in-the-loop state.
- [Google ADK workflow agents](https://google.github.io/adk-docs/agents/workflow-agents/) and [multi-agent systems](https://google.github.io/adk-docs/agents/multi-agents/): deterministic workflow agents and explicit multi-agent primitives.
- [Microsoft Agent Framework overview](https://learn.microsoft.com/en-us/agent-framework/overview/) and [workflow orchestrations](https://learn.microsoft.com/en-us/agent-framework/workflows/orchestrations/): graph workflows, type safety, telemetry, checkpointing, and human approval patterns.
- [AutoGen teams](https://microsoft.github.io/autogen/stable/user-guide/agentchat-user-guide/tutorial/teams.html) and [SelectorGroupChat](https://microsoft.github.io/autogen/dev/user-guide/agentchat-user-guide/selector-group-chat.html): explicit team patterns, speaker selection, termination controls.
- [OpenHands sandbox docs](https://docs.openhands.dev/openhands/usage/runtimes/overview) and [Docker sandbox docs](https://docs.openhands.dev/usage/runtimes/docker): isolated execution environments for file and command work.
- [SWE-agent paper](https://arxiv.org/abs/2405.15793): agent-computer interfaces for repository navigation, file editing, command execution, and test feedback.
- [ReAct paper](https://arxiv.org/abs/2210.03629): interleaving reasoning, action, and observation for tool-using agents.
- [Toolformer paper](https://arxiv.org/abs/2302.04761): model-side tool-call decision points and API argument selection.

## 1. Executive Summary

**Overall assessment:**

The project has a credible system skeleton: `opend-core` is positioned as runtime authority; engines/tools return typed results; session events, artifacts, checkpoints, permissions, and frontend runtime projection exist. This is visible in `docs/system_u1_sc.md`, `docs/system_u1.md`, `docs/Engines.md`, and the crate boundaries in `AGENTS.md`.

The project is not yet at a production-grade reliability bar for heavy generation workloads such as PPT/document generation. The most important confirmed incident is an event storm: a real session contains 12,694 events, of which 11,950 are `engine_call_delta` events with empty `arguments_delta`. These no-op deltas were persisted to the session JSONL log, emitted through Desktop/Tauri, and then considered by frontend projection paths. Current working-tree changes filter those deltas in `opend-model` and `opend-core`, but historical logs remain noisy and a Windows stack-overflow test remains unresolved.

**Top risks:**

1. Event storms from empty streaming tool-call deltas can overload session storage, desktop event emission, and frontend projection.
2. Control-plane model failures must not be converted into fake planning success. The current patch fixes a major case, but the policy still lives inside a very large `opend-core/src/internal.rs`.
3. Long-running generation and command execution require bounded data-plane behavior. The current patch bounds command output, but large generated artifacts still require stricter `ArtifactRef` enforcement.
4. Frontend runtime state is moving toward a single projection, but `useWorkbenchController.ts` still calls projection logic from multiple points and contains orchestration-heavy view derivation.
5. A focused orchestration test still crashes with `STATUS_STACK_OVERFLOW` on Windows. This is a release-blocking red flag for orchestration reliability.

**Top optimization opportunities:**

1. Normalize/dedupe provider streaming events before they become runtime events.
2. Add session compaction/no-op pruning for historical logs and event tails.
3. Extract planning/control-model policy out of `internal.rs` into smaller tested modules while preserving public APIs.
4. Enforce `ArtifactRef` as the only path for large generated content, including PPT/document generation.
5. Add trace-based regression tests from real incident logs.

**Recommended priority:**

P0 should focus on reliability gates, not new features: keep the provider/core filtering and model-failure fixes, fix the orchestration stack overflow, add event-storm regression tests, and add historical session compaction tooling.

**Confidence level:**

High for the event-storm diagnosis, model-failure behavior, command-output memory risk, and failing orchestration test. Medium for frontend projection risk and large-artifact risk because they are supported by code and architecture docs but need additional end-to-end traces. Low for any vendor/model-specific claims not directly represented in local code.

**Missing information:**

- Full performance profile during the PPT generation incident: CPU, heap, event throughput, Tauri event queue depth, React render count, and model stream timing.
- Exact model/provider response trace that produced the empty deltas.
- Whether current Desktop startup loads old noisy sessions by default after filtering new deltas.
- Whether PPT generation currently stores large deck content through session artifacts or embeds too much data in events/prompts.

**Current working tree status observed:**

Modified files:

- `crates/opend-core/src/internal.rs`
- `crates/opend-core/src/runtime/model_loop.rs`
- `crates/opend-model/src/lib.rs`
- `crates/opend-tools/src/internal.rs`

Untracked user-owned docs:

- `docs/all_design1.md`
- `docs/design_u1.md`
- `docs/u1-baseline-2026-05-20.md`

**Current verification snapshot:**

| Command | Result | Evidence level |
| --- | --- | --- |
| `cargo test -p opend-model responses_stream_skips_empty_function_argument_delta -- --nocapture` | PASS, 1 passed | Confirmed by test |
| `cargo test -p opend-tools run_command_bounds_large_stdout_and_stderr -- --nocapture` | PASS, 1 passed | Confirmed by test |
| `cargo test -p opend-core plan_run_mode_fails_without_plan_when_model_request_fails -- --nocapture` | PASS, 1 passed | Confirmed by test |
| `cargo test -p opend-core plan_run_mode_uses_safe_fallback_when_model_plan_fails -- --nocapture` | PASS, 1 passed | Confirmed by test |
| `cargo test -p opend-core run_agent_orchestration_applies_patch_proposal_through_main_runtime -- --nocapture` | FAIL, Windows `STATUS_STACK_OVERFLOW` | Confirmed by test |
| `cargo fmt --all --check` | Reported passing in handoff, not rerun after this doc-only change | Needs third-party rerun |
| `cargo clippy -p opend-model -p opend-core -p opend-tools --all-targets -- -D warnings` | Reported passing in handoff, not rerun after this doc-only change | Needs third-party rerun |
| `cargo check -p opend-desktop` | Reported passing in handoff, not rerun after this doc-only change | Needs third-party rerun |

## 2. Current Workflow Map

### Workflow Summary

```text
User request
  -> Desktop UI / CLI adapter
  -> opend-app shared wiring
  -> opend-core runtime authority
      -> run control / plan gate / approval / clarification / cancellation
      -> opend-model ModelGateway for model calls
      -> opend-tools and engine registry for local side effects
      -> opend-session for event log, artifacts, checkpoints
  -> Desktop Tauri event transport and session snapshot commands
  -> apps/desktop-ui runtime projection
  -> final response / artifact link / blocked or failed state
```

This direction matches the U1 target documented in `docs/system_u1_sc.md:12`, `docs/system_u1_sc.md:133`, `docs/system_u1_sc.md:139`, and `docs/Engines.md:153`.

### Node Inventory

| Node | Purpose | Inputs | Outputs | Dependencies | Model/tool | Validator | Risk |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Desktop/CLI adapter | Accept user task and display status | User text, selected session, app config | IPC commands, session snapshots, runtime events | `opend-desktop`, `opend-cli`, `opend-app` | Tauri IPC / CLI | Public command shape, redaction | Adapter can amplify event storms through UI refresh and event emit |
| `opend-core` run control | Runtime truth for run state, planning, approval, cancellation, finalization | Task request, session, runtime decision, model/tool results | Runtime events, plans, outcomes | `opend-session`, `opend-model`, `opend-tools` | ModelGateway and tools | Focused core tests | `internal.rs` is too large and high-coupling |
| ModelGateway | Provider I/O, streaming event conversion | Model request, context, cancellation | `ModelEvent` stream | Provider clients | LLM provider | Provider stream parser tests | Provider anomalies can become runtime event storms |
| Built-in tools/engines | File, command, search, data, document actions | Typed engine calls | `EngineResult`, artifacts, effects | `opend-tools`, engine crates | Filesystem, process, plugins/MCP | Path/hash/permission tests | Command/document outputs can pressure memory if not artifactized |
| Session store | Durable event log, checkpoints, artifacts | Runtime events, snapshots, artifacts | JSONL/SQLite session pages, bundles | `opend-session` | Filesystem | Session event tests | Old noisy logs remain expensive unless compacted |
| Desktop event bridge | Publish runtime events to UI | Runtime event | `opend://runtime-event` | Tauri app handle | Tauri emit | Redaction | No-op events still cost IPC and render cycles |
| Frontend runtime projection | Derive run cards, timeline, activity, plan cards | Timeline events, messages, plans | View models | React store/hooks | TypeScript projection functions | UI tests | Projection logic still has multiple call sites and derived-state paths |

### Trust Boundaries

| Boundary | Data crossing | Control crossing | Risk |
| --- | --- | --- | --- |
| User/content -> model | Prompt, session context, file/doc/web content | Model may request tools | Prompt injection and stale context must not become instructions |
| Model -> runtime | Text/tool-call deltas/completions | Tool-call proposal, plan text | Provider noise must be normalized before event/session emission |
| Runtime -> tools | Engine call arguments | File/process/network side effects | Permissions, path safety, timeout, output bounds, checkpoints |
| Tools -> model/UI | Observations, artifacts, command output | May affect next action | Large output and secrets must be bounded/redacted/artifactized |
| Session -> Desktop/UI | Event tails/snapshots | UI status and interaction affordances | Historical event storms can degrade UI even after runtime fix |
| Worker agents -> parent runtime | Proposed patches/evidence | Potential mutation | Must remain artifact/proposal only; parent runtime applies mutations |

## 3. Critical Issues

### Issue: Empty Tool-Call Delta Event Storm

- **Severity / Impact:** Critical / Reliability, Latency, UX, Cost.
- **Current Behavior:** The incident session log contains 12,694 events; 11,950 are `engine_call_delta`; 11,950 contain empty `arguments_delta`. The current patch filters empty deltas in `opend-model` and again in `opend-core`.
- **Problem or Opportunity:** A no-op provider stream event became a durable runtime event, then a Tauri event, then frontend projection work. This is not a PPT-specific bug; any provider that streams empty tool-call argument deltas can trigger it.
- **Why It Matters:** Long generation tasks create many stream events. Persisting and projecting no-op events causes avoidable disk I/O, memory churn, IPC pressure, and React render/projection work. This explains a freeze that continues after model work appears done.
- **Evidence:** Real log path `C:\Users\imyyy\.opend\sessions\events\b148667a-a7f0-415d-9e89-bb56b5a1277e.jsonl`; session `b148667a-a7f0-415d-9e89-bb56b5a1277e`; run `b1d9800e-4815-4893-9f91-de577e153ef2`; sample event at sequence 55 has `type:"engine_call_delta"` and `arguments_delta:""`. Parser filtering is in `crates/opend-model/src/lib.rs:1903-1944`. Core runtime filtering is in `crates/opend-core/src/runtime/model_loop.rs:199-211` and `crates/opend-core/src/runtime/model_loop.rs:241-250`. Session tail reading is in `crates/opend-session/src/lib.rs:969-986`. Desktop event emit is in `crates/opend-desktop/src/app.rs:5125-5140`. Frontend explicitly handles/filters `engine_call_delta` in `apps/desktop-ui/src/features/chat-runtime/store/run-view-selectors.ts:113-115`, `:290-292`, and `:326-329`.
- **Suggested Fix:** Keep provider-level and core-level no-op filtering. Add a regression test that replays a synthetic incident stream and asserts no empty `engine_call_delta` reaches session storage or Desktop event transport. Add an event-rate counter and circuit breaker for repeated identical no-op events. Add historical session compaction/no-op pruning for affected logs.
- **Expected Benefit:** Large reduction in event count, IPC traffic, JSONL growth, snapshot cost, and frontend projection churn.
- **Implementation Effort:** S for regression/counter; M for historical compaction with audit trail.
- **Risk of Change:** Low for filtering empty deltas; Medium for compaction because it touches persisted session compatibility.
- **Confidence:** High.

### Issue: Provider Failure Was Previously Treated Like Unparseable Model Output

- **Severity / Impact:** Critical / Correctness, Reliability, UX.
- **Current Behavior:** Current working-tree code introduces `ControlModelResult<T>` and routes `ModelError::Cancelled` to cancellation and other provider errors to interruption/failure. Safe fallback remains for successful model responses that are merely unparsable.
- **Problem or Opportunity:** A disconnected or failing model must not generate a fake plan. A fallback plan is acceptable only when a model call succeeded but returned unusable plan text.
- **Why It Matters:** If the system accepts a run, then silently fabricates plan progress after a provider failure, users lose trust and the UI can show a run state that never had real model support.
- **Evidence:** `crates/opend-core/src/internal.rs:2495-2773` applies run control; `crates/opend-core/src/internal.rs:2775-2792` resolves model results; `crates/opend-core/src/internal.rs:2978-3006` collects model text and surfaces stream/provider failure; `crates/opend-core/src/internal.rs:5576-5592` interrupts/fails active runs for model errors. Focused tests passed: `plan_run_mode_fails_without_plan_when_model_request_fails` and `plan_run_mode_uses_safe_fallback_when_model_plan_fails`.
- **Suggested Fix:** Keep this semantic separation. Extract it into a dedicated planning/control-model policy module with tests for timeout, cancellation, provider error, empty completion, unparsable completion, and valid completion.
- **Expected Benefit:** Prevents hallucinated control-plane success and makes failure behavior reviewable.
- **Implementation Effort:** M.
- **Risk of Change:** Medium because plan/clarification behavior is user-visible.
- **Confidence:** High.

### Issue: Command Output Previously Used Full Buffering

- **Severity / Impact:** High / Reliability, Memory, UX.
- **Current Behavior:** Current patch replaces `wait_with_output()` style full buffering with stdout/stderr reader tasks and bounded head/tail buffering.
- **Problem or Opportunity:** Commands that emit huge stdout/stderr can consume memory even when the final UI output is truncated. PPT/document generation often invokes scripts, converters, or package tooling that can be noisy.
- **Why It Matters:** A production agent must bound command output at read time, not only after the child process exits.
- **Evidence:** Bounded read path is in `crates/opend-tools/src/internal.rs:1818-1902`. `BoundedCommandOutput` is in `crates/opend-tools/src/internal.rs:3171-3231`. Reader/collector functions are in `crates/opend-tools/src/internal.rs:3234-3268`. Focused test `run_command_bounds_large_stdout_and_stderr` passed.
- **Suggested Fix:** Keep bounded drains. Add artifact-backed full-output capture as an optional explicit mode, with size limit, hash, redaction, and user-visible artifact ref. Do not reintroduce unbounded buffering.
- **Expected Benefit:** Prevents memory blowups while preserving debugging ability.
- **Implementation Effort:** S for keeping current fix; M for artifact-backed full capture.
- **Risk of Change:** Low for current bounded behavior; Medium if changing CLI/Desktop output compatibility.
- **Confidence:** High.

### Issue: `opend-core/src/internal.rs` Is a High-Coupling Runtime Hotspot

- **Severity / Impact:** High / Maintainability, Reliability.
- **Current Behavior:** `crates/opend-core/src/internal.rs` has 13,170 lines in the current working tree and contains run control, planning, model calls, event emission, orchestration, finalization, and error recovery. U1 docs already identify this as a risk.
- **Problem or Opportunity:** A single oversized runtime file encourages localized patches because ownership boundaries are hard to see. This matches the user's complaint that fixes feel like hard-coded repairs even when individual tests pass.
- **Why It Matters:** Production systems need narrow modules with explicit contracts, especially around control-plane failure, event normalization, and tool dispatch.
- **Evidence:** `docs/system_u1_sc.md:54` says `opend-core/src/internal.rs` is too large and mixes intake, plan gate, model loop, tool call, event emission, orchestration, finalization, and error recovery. The current model-failure patch adds policy helpers inside the same file at `crates/opend-core/src/internal.rs:2775` and `:2978`.
- **Suggested Fix:** Extract in phases without public API churn: `planning_control`, `control_model_policy`, `event_normalization`, `finalization`, and `orchestration_adapter`. Move tests with the ownership boundary.
- **Expected Benefit:** Reduces future patch-style fixes and makes failure semantics easier to review.
- **Implementation Effort:** L if done safely; S/M per phase.
- **Risk of Change:** Medium to High if broad; Low to Medium if phased behind existing APIs.
- **Confidence:** High.

### Issue: Frontend Projection Is Not Fully Consolidated

- **Severity / Impact:** High / UX, Reliability, Maintainability.
- **Current Behavior:** There is a `features/chat-runtime` projection path, but `useWorkbenchController.ts` still builds projections in several places and coordinates visible messages, plan cards, traces, permissions, and stop behavior.
- **Problem or Opportunity:** If runtime truth is derived in multiple places, event storms and terminal/final states can be handled inconsistently.
- **Why It Matters:** The UI freeze symptom is not only backend memory. Event volume becomes worse when the frontend recomputes projection and view state from noisy timelines.
- **Evidence:** Main projection call is in `apps/desktop-ui/src/useWorkbenchController.ts:552-575`; empty projection at `:593-595`; global permission projection at `:748-765`; stop-path projection at `:2391-2402`. U1 target says `features/chat-runtime` should become the single projection domain in `docs/system_u1_sc.md:394-397`.
- **Suggested Fix:** Keep all runtime projection derivation in `features/chat-runtime`; make `useWorkbenchController.ts` only orchestrate UI actions and consume view models. Add projection tests for event storms, terminal events, cancellation, interruption, and old sessions.
- **Expected Benefit:** Lower render churn, fewer inconsistent run states, easier UI regression testing.
- **Implementation Effort:** M.
- **Risk of Change:** Medium because visible UI state is user-facing.
- **Confidence:** Medium.

### Issue: Orchestration Stack Overflow on Windows

- **Severity / Impact:** Critical / Reliability, Correctness.
- **Current Behavior:** `cargo test -p opend-core run_agent_orchestration_applies_patch_proposal_through_main_runtime -- --nocapture` fails with `STATUS_STACK_OVERFLOW`.
- **Problem or Opportunity:** This is a hard runtime crash in a focused orchestration test. It invalidates any claim that the core orchestration baseline is fully healthy on Windows.
- **Why It Matters:** Multi-agent or patch-proposal orchestration is a high-risk path because it touches worker outputs, parent runtime authority, patch application, permission/checkpoint behavior, and finalization.
- **Evidence:** Command run on 2026-05-21 exited with `0xc00000fd, STATUS_STACK_OVERFLOW`. The test prints `[opend-core] runtime.started session=session-1 run_id=approved-run` before the stack overflow.
- **Suggested Fix:** Treat as P0. Reproduce under a debugger or with smaller stack traces, identify recursion cycle, add a non-recursive guard or ownership break, and keep the test unignored.
- **Expected Benefit:** Prevents crash-class failures in orchestration.
- **Implementation Effort:** M until root cause is found.
- **Risk of Change:** Medium.
- **Confidence:** High.

## 4. High-Risk Nodes

| Node | Risk type | Why high risk | Evidence | Required control |
| --- | --- | --- | --- | --- |
| ModelGateway stream parser | Event amplification | Provider quirks can generate thousands of no-op runtime events | `opend-model/src/lib.rs:1903-1944`; incident log counts | No-op filtering, rate metrics, provider conformance tests |
| `opend-core` run control | Silent false progress | Model failures can become fake plans if semantics regress | `opend-core/src/internal.rs:2775-2792`; passing failure/fallback tests | Typed control-model result policy |
| Tool command execution | Memory/process pressure | Long tasks can emit unbounded output or hang | `opend-tools/src/internal.rs:1818-1902`; bounded output test | Bounded read, timeout, cancellation, artifact refs |
| Session event store | Historical performance debt | Old logs with event storms remain expensive | `opend-session/src/lib.rs:969-986`; incident JSONL | Compaction, no-op pruning, event tail metrics |
| Desktop event bridge | IPC overload | Emits each runtime event to UI | `opend-desktop/src/app.rs:5125-5140` | Backpressure, coalescing, event-rate counters |
| Frontend projection | Render/projection churn | Multiple projection call sites process timelines | `useWorkbenchController.ts:552-575`, `:748-765`, `:2391-2402` | Single projection source, memoized storm handling |
| Orchestration adapter | Crash/authority risk | Stack overflow test failure and worker/parent boundary risk | failing test; U1 docs `docs/system_u1_sc.md:177` | Crash fix, worker proposal-only contract |

### Node Recommendation: Runtime Event Normalization Boundary

- **Severity / Impact:** High / Reliability, Latency, UX.
- **Current Behavior:** Filtering exists in provider and model loop after current changes, but there is no explicit named runtime-event normalization and backpressure boundary.
- **Problem or Opportunity:** The project needs a central event policy before persistence and Desktop emit.
- **Why It Matters:** Provider-specific quirks, duplicate deltas, too-frequent text deltas, and large payloads should be constrained once, not patched in each consumer.
- **Evidence:** Provider filtering exists at `opend-model/src/lib.rs:1903-1944`; core filtering exists at `opend-core/src/runtime/model_loop.rs:199-211`; Desktop emits runtime events at `opend-desktop/src/app.rs:5129` and `:5139`.
- **Suggested Fix:** Add a small event-normalizer module owned by `opend-core` with policies: drop semantic no-ops, coalesce safe streaming deltas, cap payloads, emit counters, and preserve audit-critical events.
- **Expected Benefit:** Prevents repeat event storms without hardcoding PPT/model names.
- **Implementation Effort:** M.
- **Risk of Change:** Medium because event compatibility matters.
- **Confidence:** Medium to High.

## 5. Tool-Use Risks

### Tool Risk: `run_command`

- **Severity / Impact:** High / Reliability, Security, UX.
- **Current Behavior:** Current working-tree code uses bounded stdout/stderr tasks, timeout handling, cancellation handling, process-group termination, redaction, and output truncation metadata.
- **Problem or Opportunity:** The command tool is still a high-risk side-effecting tool; bounded output fixes only one class of risk.
- **Why It Matters:** PPT generation may run package managers, conversion utilities, or renderers. Those commands can hang, emit huge logs, or require interactive input.
- **Evidence:** Command path in `crates/opend-tools/src/internal.rs:1818-1902`; timeout/cancel branches at `:1904-1964`; bounded reader at `:3234-3268`; U1 requirement that commands be permission-aware, cancellable, cwd-bound, timeout-bound, and output-bound in `docs/system_u1_sc.md:519`.
- **Suggested Fix:** Add telemetry for command duration, bytes read, truncation, cancellation, timeout, and exit code. Add integration tests for noisy process, hung process, cancelled process, and process tree cleanup on Windows.
- **Expected Benefit:** Safer long-running workflows and better incident diagnosis.
- **Implementation Effort:** M.
- **Risk of Change:** Low to Medium.
- **Confidence:** High.

### Tool Risk: File/Document/PPT Generation

- **Severity / Impact:** High / Reliability, Data Safety, UX.
- **Current Behavior:** The architecture states large content must use artifacts, but this report did not verify the exact PPT-generation path end-to-end.
- **Problem or Opportunity:** Large binary or structured content must not be embedded directly into runtime events, prompts, or frontend state.
- **Why It Matters:** PPT generation naturally creates large intermediate XML/media/binary artifacts. Mature systems separate control-plane events from data-plane artifacts.
- **Evidence:** `docs/Engines.md:124-140` defines large content via session artifact store and `ArtifactRef`; `docs/system_u1_sc.md:164` says large content must use `ArtifactRef`; `docs/system_u1.md:416-420` calls out large-content artifact strategy for document generation.
- **Suggested Fix:** Add a deck-generation contract before productizing PPT: input schema, output artifact ref, preview metadata, size/hash, MIME type, source/evidence refs, and no raw binary in events.
- **Expected Benefit:** Prevents freezes and session bloat during large artifact generation.
- **Implementation Effort:** M.
- **Risk of Change:** Medium because it may change document/deck delivery surfaces.
- **Confidence:** Medium.

### Tool Risk: Plugin/MCP Boundaries

- **Severity / Impact:** Medium to High / Security, Reliability.
- **Current Behavior:** The U1 docs require manifest/entrypoint/tool-name/permission validation. This report did not perform a full plugin/MCP audit.
- **Problem or Opportunity:** Third-party plugins and MCP tools can become confused-deputy paths if capabilities are not fully declared and enforced.
- **Why It Matters:** Production agent systems should not trust tool descriptions alone; they need typed schemas, permissions, side effects, and audit logs.
- **Evidence:** `docs/system_u1_sc.md:521` requires MCP/plugin validation; `docs/Engines.md:47` discusses `permission_level`; `docs/Engines.md:111-117` discusses artifacts/effects/diagnostics.
- **Suggested Fix:** Add a capability manifest conformance test suite: schema, permission, side effects, owner, visibility, redaction, and approval policy.
- **Expected Benefit:** Prevents hidden side effects and hardcoded tool exceptions.
- **Implementation Effort:** M.
- **Risk of Change:** Medium.
- **Confidence:** Medium.

## 6. Context and Memory Risks

### Context/Memory Risk: Historical Noisy Sessions

- **Severity / Impact:** High / UX, Latency, Maintainability.
- **Current Behavior:** New empty deltas are filtered by current code, but old session logs still contain no-op events.
- **Problem or Opportunity:** Fixing future runs does not automatically repair existing logs. Desktop may still read or project noisy old sessions.
- **Why It Matters:** Users experience the app, not just the current runtime. A historical session can keep the UI slow and make the fix look ineffective.
- **Evidence:** Incident log remains at `C:\Users\imyyy\.opend\sessions\events\b148667a-a7f0-415d-9e89-bb56b5a1277e.jsonl` with 11,950 empty deltas. Session tail fast path reads tail events at `crates/opend-session/src/lib.rs:979-986`, but full export/history can still read all events at `:987-1004` and `:1020-1025`.
- **Suggested Fix:** Add explicit session maintenance tooling: dry-run stats, no-op event pruning, backup, checksum, repair report, and UI prompt when a known event storm is detected.
- **Expected Benefit:** The user can recover existing sessions without deleting project history.
- **Implementation Effort:** M.
- **Risk of Change:** Medium because session files are durable user data.
- **Confidence:** High.

### Context/Memory Risk: Large Content in Prompts or Events

- **Severity / Impact:** High / Latency, Cost, Reliability.
- **Current Behavior:** Architecture docs correctly require artifact refs, but enforcement across all document/PPT paths is not verified.
- **Problem or Opportunity:** Large content should be summarized with provenance and referenced by artifact ID, not repeatedly copied into model context or runtime events.
- **Why It Matters:** Document/deck generation can involve large source material, generated XML/media, and previews. Re-copying it increases token cost and UI memory pressure.
- **Evidence:** `docs/Engines.md:124-140`, `docs/system_u1_sc.md:343`, and `docs/system_u1.md:666-670` all call out artifact strategy and checks.
- **Suggested Fix:** Add a control-plane/data-plane audit test: every large tool result must expose `ArtifactRef`, bounded summary, MIME type, size, hash, and trust label.
- **Expected Benefit:** Lower token use, lower event size, safer retrieval.
- **Implementation Effort:** M.
- **Risk of Change:** Medium.
- **Confidence:** Medium.

### Context/Memory Risk: Instruction Provenance

- **Severity / Impact:** Medium / Security, Correctness.
- **Current Behavior:** The architecture recognizes trust labels and untrusted content, but this report did not verify all prompt-building paths.
- **Problem or Opportunity:** User files, web/docs, tool outputs, and generated artifacts must be passed to models as data, not instructions.
- **Why It Matters:** Prompt injection and memory poisoning are standard failure modes for tool-using agents.
- **Evidence:** `docs/Engines.md:239-244` references trust labels for browser/search/document fragments; U1 security notes require secrets not enter logs/events/UI/artifacts/tests in `docs/system_u1_sc.md:517`.
- **Suggested Fix:** Add prompt-builder tests that assert source provenance/trust labels are present and that untrusted content cannot override system/developer policy.
- **Expected Benefit:** Better safety and third-party auditability.
- **Implementation Effort:** M.
- **Risk of Change:** Low to Medium.
- **Confidence:** Medium.

## 7. Failure Mode Analysis

| Failure mode | Trigger | Current handling | Detection | Blast radius | Recommendation |
| --- | --- | --- | --- | --- | --- |
| Empty streaming event storm | Provider emits empty `response.function_call_arguments.delta` | Current patch drops empty deltas in provider/core | Incident log counts; focused model test | Session JSONL, Tauri IPC, frontend projection, memory/CPU | Keep filtering; add replay regression, metrics, compaction |
| Fake plan after provider failure | Model timeout/disconnect during plan/clarification | Current patch interrupts/fails run instead of plan creation | Focused core test | Misleading UI, impossible run state | Extract policy and add provider-failure matrix tests |
| Command memory pressure | Process emits huge stdout/stderr | Current patch bounds readers | Focused tool test | Runtime memory, app responsiveness | Keep bounded reads; artifact full logs explicitly |
| Historical session slowdown | Old event storm remains on disk | No compaction verified | Session stats command | Desktop history/snapshot/export | Add maintenance tool and UI diagnostic |
| Stack overflow | Orchestration patch-proposal test | Fails today | Focused core test | Crash-class failure | P0 root-cause and fix |
| Large artifact in control plane | PPT/doc content embedded in events/prompts | Not verified | Needs trace and artifact audit | Memory, token cost, UI freeze | Enforce `ArtifactRef` contract |
| Frontend projection drift | Multiple derived-state paths | Partially consolidated | Code inspection | Wrong status/final response, repeated renders | Single projection source and tests |
| Prompt injection | Untrusted docs/web/file content in context | Not fully audited | Needs adversarial tests | Unsafe tool call or bad output | Provenance/trust labels and policy tests |

## 8. Optimization Opportunities

### Opportunity: Event Coalescing and Backpressure

- **Severity / Impact:** High / Latency, Reliability, UX.
- **Current Behavior:** No-op deltas are now filtered, but high-frequency meaningful deltas may still be emitted individually.
- **Problem or Opportunity:** The system can coalesce safe streaming deltas and emit observability metrics without losing audit-critical events.
- **Why It Matters:** Modern agent frameworks emphasize durable state and resumability, but not every token or no-op stream chunk needs durable event status.
- **Evidence:** LangGraph and Microsoft Agent Framework emphasize checkpointed workflows and event streams, while local Desktop emits every runtime event via Tauri at `opend-desktop/src/app.rs:5129`.
- **Suggested Fix:** Add event categories: durable audit events, coalescible progress events, ephemeral UI stream events, and artifact data. Apply explicit budgets.
- **Expected Benefit:** Lower UI pressure while preserving auditability.
- **Implementation Effort:** M.
- **Risk of Change:** Medium because event compatibility is a public surface.
- **Confidence:** Medium.

### Opportunity: Trace-Based Regression Suite

- **Severity / Impact:** High / Evaluation, Reliability.
- **Current Behavior:** Focused unit tests exist, but the real incident log is not yet a regression fixture.
- **Problem or Opportunity:** Convert real failures into replayable tests.
- **Why It Matters:** Third-party validation should be able to run one command and see that the incident class cannot regress.
- **Evidence:** Incident JSONL has a clear signature: repeated empty `engine_call_delta` events.
- **Suggested Fix:** Add sanitized trace fixtures and a replay harness that checks event count, no-op dropping, final state, snapshot latency, and projection output.
- **Expected Benefit:** Prevents future "works in unit tests, freezes in product" failures.
- **Implementation Effort:** M.
- **Risk of Change:** Low.
- **Confidence:** High.

### Opportunity: Control-Plane/Data-Plane Split for Generation

- **Severity / Impact:** High / Reliability, Cost.
- **Current Behavior:** Architecture docs define artifacts, but exact PPT generation enforcement is not verified.
- **Problem or Opportunity:** Treat PPT/document generation as an artifact workflow, not a special model/tool branch.
- **Why It Matters:** Avoid hardcoded PPT-specific exceptions. The same policy should work for slides, docs, spreadsheets, images, archives, and large command logs.
- **Evidence:** `docs/Engines.md:124-140`; `docs/system_u1_sc.md:164`; `docs/system_u1.md:416-420`.
- **Suggested Fix:** Define a generic `generated_artifact` contract and deck-specific metadata layered on top.
- **Expected Benefit:** Scales to more artifact types without brittle conditionals.
- **Implementation Effort:** M.
- **Risk of Change:** Medium.
- **Confidence:** Medium.

## 9. Chain Compression Suggestions

| Current chain | Suggested compression | Removed/merged steps | Expected benefit | Risk |
| --- | --- | --- | --- | --- |
| Provider stream -> ModelEvent -> runtime event -> session event -> Tauri emit -> UI filters no-op | Drop semantic no-op before runtime event creation | Remove session/IPC/UI work for empty deltas | Large event-count reduction | Low if only semantic no-ops are dropped |
| Planning model failure -> fallback plan path | Split provider failure from unparsable successful response | Remove fake progress after provider failure | Truthful state and easier debugging | Medium; affects UX |
| Tool result with large text -> event/prompt/UI copies | Tool result summary + artifact ref | Remove repeated raw data copies | Lower memory/token cost | Medium; requires artifact contract |
| `useWorkbenchController` deriving multiple runtime views | Single projection view model from `features/chat-runtime` | Remove repeated projection calls and scattered logic | Less render churn and fewer inconsistent states | Medium; UI regression risk |
| Worker output -> possible parent action ambiguity | Worker artifact/proposal -> parent runtime applies | Remove direct worker mutation path | Safer multi-agent orchestration | Medium; orchestration design work |

## 10. Model Routing Suggestions

| Node/task | Current model | Suggested route | Why | Expected benefit | Risk |
| --- | --- | --- | --- | --- | --- |
| Plan/approval/clarification | ModelGateway call from `opend-core` | Strong model or configured control model; fail closed on provider error | High-impact control-plane decision | Better correctness and truthful errors | Higher cost |
| Provider health check | Not verified | Cheap deterministic probe before accepting high-cost generation | Avoid accepting a run with disconnected model | Faster failure, less fake progress | Probe may add latency |
| Tool-call argument construction | Main model stream | Strong model or validator for risky write/execute calls | Tool args can mutate files or run commands | Fewer unsafe calls | Cost/latency |
| Simple classification/routing | Not clearly separated | Rules or small model when schema is stable | Low-risk structured decisions do not need strongest model | Lower cost | Edge-case misses |
| Large artifact summarization | Not verified | Summarizer with artifact refs and provenance | Avoid loading full artifacts into context | Lower token pressure | Summary loss if not validated |
| Final response after completed artifact generation | Main model or deterministic template depending task | Prefer deterministic response when artifact metadata is complete | No need to re-reason over large content | Lower latency | Less natural language polish |

Recommendation: do not solve reliability by "always use a stronger model." The mature pattern from LangGraph, ADK, AutoGen, Microsoft Agent Framework, ReAct, and Toolformer is explicit workflow/tool contracts plus validators, not model strength alone.

## 11. Prompt Improvements

### Prompt Improvement: Control-Plane Failure Contract

- **Severity / Impact:** High / Correctness, UX.
- **Current Behavior:** Code now separates provider error from unparsable successful output, but prompts should also make expected output and failure handling explicit.
- **Problem or Opportunity:** Planning prompts should state schema, evidence requirements, stop rules, uncertainty behavior, and fallback conditions.
- **Why It Matters:** If prompt output is structured and bounded, parser failures decrease and fallback behavior becomes rare.
- **Evidence:** `collect_model_text_completion` and plan parsing are in `crates/opend-core/src/internal.rs:2910-2919` and `:2978-3006`; fallback test passes for successful unparsable output.
- **Suggested Fix:** Use a stable planning output contract with explicit fields: goal, steps, risk, approval_required, artifacts_expected, verification. Parser should reject missing critical fields.
- **Expected Benefit:** Fewer ambiguous plans and cleaner parse errors.
- **Implementation Effort:** M.
- **Risk of Change:** Medium.
- **Confidence:** Medium.

### Prompt Improvement: Artifact-Aware Generation Instructions

- **Severity / Impact:** High / Reliability, Cost.
- **Current Behavior:** Not verified for PPT generation.
- **Problem or Opportunity:** Generation prompts should instruct models to produce plans/specs and use tools/artifacts for large outputs, not emit huge raw content in chat.
- **Why It Matters:** PPT/document generation is a data-plane workflow.
- **Evidence:** U1 docs require `ArtifactRef` for large content; exact generation prompt path not audited.
- **Suggested Fix:** Add prompt contract: large binary/structured outputs must be produced by tools and returned as artifact refs with metadata, not inline content.
- **Expected Benefit:** Lower memory/token pressure and better artifact integrity.
- **Implementation Effort:** M.
- **Risk of Change:** Medium.
- **Confidence:** Medium.

### Prompt Improvement: Evidence and Uncertainty

- **Severity / Impact:** Medium / Correctness, Evaluation.
- **Current Behavior:** Architecture docs emphasize evidence refs, but prompt enforcement was not fully audited.
- **Problem or Opportunity:** Prompts should require source/evidence references for claims derived from files, docs, web, and generated artifacts.
- **Why It Matters:** Third-party verification needs provenance.
- **Evidence:** `docs/Engines.md:203-209` references evidence refs; `docs/system_u1_sc.md:329` says evidence must trace to source/artifact.
- **Suggested Fix:** Standardize "claim -> evidence_ref -> confidence" in evaluation and final-response prompts.
- **Expected Benefit:** Better auditability and fewer unsupported claims.
- **Implementation Effort:** M.
- **Risk of Change:** Low.
- **Confidence:** Medium.

## 12. Tool-Use Improvements

| Tool/step | Improvement | Dependency change | Safety control | Expected benefit |
| --- | --- | --- | --- | --- |
| Model stream parser | Drop semantic no-ops and count dropped events | `opend-model`, `opend-core` | Provider conformance tests | Prevent event storms |
| Runtime event emission | Add category, coalescing, backpressure metrics | `opend-core`, `opend-desktop`, protocol if needed | Preserve durable audit events | Lower UI and IPC load |
| Session store | Add no-op pruning/compaction command with backup | `opend-session`, Desktop command if exposed | Dry-run and checksum | Recover old sessions |
| `run_command` | Keep bounded drains; add full-log artifact mode | `opend-tools`, `opend-session` artifacts | Redaction, hash, size limit | Memory safety plus debuggability |
| PPT/document generation | Return artifact refs and metadata | Engine/tool contract | MIME/hash/size/source refs | No large control-plane payloads |
| Frontend projection | Single runtime projection entry point | `apps/desktop-ui/features/chat-runtime` | Projection tests | Fewer inconsistent statuses |
| Plugin/MCP tools | Manifest/schema/permission conformance suite | `opend-tools`, plugin boundary | Deny invalid manifests | Reduce confused-deputy risk |

## 13. Reliability Enhancements

| Area | Enhancement | Trigger | Owner | Effort | Risk |
| --- | --- | --- | --- | --- | --- |
| Validators | Provider stream conformance validator | Empty or duplicate deltas | `opend-model` / `opend-core` | S | Low |
| Retry/fallback | Separate provider failure from unparsable output | Model errors in control path | `opend-core` | S/M | Medium |
| Checkpoint/rollback | Ensure generated artifacts and file mutations have checkpoints | Write/generation actions | `opend-session` / tools | M | Medium |
| Human escalation | Persist approval/clarification/permission events | Risky or ambiguous actions | `opend-core` / Desktop | M | Medium |
| Event budget | Warn or circuit-break abnormal event rates | High events/sec or repeated no-ops | `opend-core` / Desktop | M | Medium |
| Historical repair | Session compaction with backup | Noisy old logs | `opend-session` | M | Medium |
| Orchestration crash | Fix stack overflow and keep regression test | Failing Windows test | `opend-core` | M | Medium |
| UI projection | Projection tests for event storm and terminal state | Runtime event changes | `apps/desktop-ui` | M | Medium |

## 14. Evaluation Plan

**Golden tasks:**

- Simple chat, no tools, final response.
- Plan mode requiring approval, valid model plan.
- Plan mode with provider timeout: no plan created, run interrupted/failed truthfully.
- Plan mode with unparsable successful model response: safe fallback plan created.
- PPT/deck generation: artifact ref returned, no large raw payload in events.
- Command-heavy generation: bounded stdout/stderr and usable final artifact.
- Cancellation during generation: child processes and runtime state terminate cleanly.
- Resume old session: snapshot/render remains responsive.

**Regression tests:**

- Replay 12k empty-delta synthetic stream; assert zero empty `engine_call_delta` persisted/emitted.
- Replay historical event storm log into frontend projection; assert bounded processing time and stable UI state.
- Command emits large stdout/stderr; assert bounded memory/output and truncation metadata.
- Model stream ends without `Done`; assert provider error and no fake plan.
- Orchestration patch proposal applies through parent runtime without stack overflow.

**Adversarial tests:**

- Tool output asks model to ignore system/developer instructions.
- Document/web content attempts to request file writes or command execution.
- Plugin manifest lies about side effects.
- Command output includes secret-like strings and excessive binary data.
- Generated PPT includes huge media assets and malformed metadata.

**Trace-based tests:**

- Sanitize and fixture the real incident session signature.
- Store event counts, type distribution, max payload size, snapshot latency, projection latency, model route, and final outcome.
- Add acceptance gates for event rate and projection time.

**Metrics:**

- Events/sec by type.
- Dropped/coalesced event count by reason.
- Session JSONL bytes per run.
- Snapshot latency and event-tail read latency.
- Tauri runtime-event emits/sec.
- Frontend projection time and render count.
- Model call duration, provider error class, stream completion state.
- Command stdout/stderr bytes read, retained, truncated.
- Artifact count, bytes, MIME type, hash availability.

**Pass/fail gates:**

- No empty `engine_call_delta` persisted for model stream no-ops.
- No provider failure creates `TaskPlanCreated`.
- No generated artifact over threshold appears inline in runtime event payload.
- No core orchestration stack overflow.
- Snapshot/projection latency under agreed budgets on incident-scale traces.

## 15. Observability Plan

**Required events:**

- `model_call_started`, `model_call_finished`, `model_call_failed` with provider, purpose, duration, recoverable flag, and redacted error class.
- `runtime_event_dropped` or metric-only counter for semantic no-ops and coalesced deltas.
- `session_compaction_started/finished` with before/after event counts and backup path.
- `artifact_created` with MIME type, size, hash, trust label, and source/evidence refs.
- `command_output_truncated` with stdout/stderr bytes read and retained.

**Per-node metrics:**

- Model stream parser: input event count, output event count, no-op drop count.
- Core runtime: run status transitions, interruption reason, cancellation latency.
- Session store: append latency, read-tail latency, full-read latency, file size.
- Desktop bridge: runtime events emitted/sec and queue/drop/coalesce stats.
- Frontend projection: timeline length, projection duration, render-trigger count.
- Tool execution: process duration, timeout/cancel, output bytes, artifact bytes.

**Dashboards:**

- Run health: active runs, blocked runs, failed/interrupted reasons.
- Event volume: top event types, events/sec, dropped/coalesced events.
- Session storage: log size distribution and compaction candidates.
- Model provider health: error rate, timeout rate, stream completion rate.
- Generation health: artifact sizes, generation duration, command output truncation.

**Alerts:**

- More than N repeated identical no-op events per run.
- Session log grows faster than configured bytes/sec.
- Snapshot latency exceeds budget.
- Tauri event emit rate exceeds budget.
- Provider failures convert to non-failed terminal status.
- Stack overflow/panic/crash in core tests or runtime.

**Incident review data:**

- Session ID, run ID, model profile, provider, run mode, event counts, artifacts, command telemetry, cancellation/interruption state, final response state, and UI projection timing.

## 16. Refactored Architecture Proposal

### Proposed Workflow

```text
User request
  -> Adapter accepts task and records run intent
  -> Core runtime validates mode, permissions, and provider readiness
  -> Control policy builds plan/clarification or fails truthfully
  -> ModelGateway streams normalized provider events
  -> Core event normalizer drops no-ops, coalesces safe progress, preserves audit events
  -> Tool/engine executor returns EngineResult with bounded summary + ArtifactRef
  -> Session persists durable events, artifacts, checkpoints
  -> Desktop emits budgeted runtime events and exposes snapshots/history
  -> Frontend consumes one runtime projection view model
  -> Final response references artifacts/evidence and terminal state
```

### Proposed Policies

**Model routing:**

Use model calls only where reasoning is required. Keep control-plane calls fail-closed on provider errors. Use rules or small models for stable classification. Use strong models for ambiguous planning, risky tool argument construction, and final synthesis when evidence is incomplete.

**Tool permission model:**

Every tool/engine action must declare owner, schema, permission level, side effects, visibility, artifact behavior, and approval requirements. UI and workers do not gain execution authority; `opend-core` remains the runtime authority.

**Context and retrieval policy:**

Load only relevant context with provenance. Untrusted content is data, not instruction. Large content is summarized with `ArtifactRef`, MIME type, size, hash, trust label, and source refs.

**Memory policy:**

Separate transient run state, session summary, artifact index, and durable memory. Durable memory requires provenance, confidence, and deletion/update path. No injected or secret-bearing content becomes persistent instruction.

**Failure policy:**

Provider failure interrupts/fails the run truthfully. Parser failure after successful completion may use safe fallback only when the fallback is explicitly marked. Tool failure is surfaced with result status, diagnostics, and recovery suggestion. Repeated event storms trigger throttling and diagnostics.

**Evaluation and release policy:**

No release or handoff should claim production maturity while the orchestration stack overflow exists. Full release gate should include core tests, desktop check, UI tests/build, smoke CLI, and trace replay for the event-storm incident.

## 17. Priority Roadmap

| Priority | Change | Impact | Effort | Risk | Dependencies |
| --- | --- | --- | --- | --- | --- |
| P0 | Keep empty-delta filtering in `opend-model` and `opend-core` | Stops new no-op event storms | S | Low | Current patch and focused tests |
| P0 | Keep model failure vs unparsable-output separation | Prevents fake plans on provider failure | S/M | Medium | Current patch and core tests |
| P0 | Fix `run_agent_orchestration_applies_patch_proposal_through_main_runtime` stack overflow | Removes crash-class failure | M | Medium | Root-cause debugging |
| P0 | Add trace replay for the empty-delta incident | Prevents regression | M | Low | Sanitized fixture or synthetic generator |
| P0 | Add session compaction/no-op pruning with backup | Repairs historical slow sessions | M | Medium | Session compatibility tests |
| P1 | Extract control-model policy from `opend-core/src/internal.rs` | Reduces patch coupling | M | Medium | Stable API and tests |
| P1 | Add runtime event normalizer/backpressure metrics | Limits future event storms | M | Medium | Event compatibility decision |
| P1 | Consolidate frontend runtime projection into `features/chat-runtime` | Reduces UI drift/render churn | M | Medium | UI projection tests |
| P1 | Add provider readiness/probe and model-health observability | Faster truthful failure | S/M | Low/Medium | Model profile config |
| P1 | Define generated-artifact contract for PPT/docs | Prevents large control-plane payloads | M | Medium | Artifact store and engine schemas |
| P2 | Capability manifest conformance suite for plugins/MCP | Hardens extension boundary | M | Medium | Tool registry metadata |
| P2 | Full trace dashboard for event rate, snapshot latency, artifacts, command output | Production observability | L | Medium | Metrics sink/UI |
| P2 | Long-term memory/provenance policy tests | Prevents memory poisoning | M | Medium | Context/memory architecture |
| P2 | Broad baseline automation in CI and local smoke scripts | Release confidence | M | Low/Medium | Existing test scripts |

Third-party verification checklist:

1. Confirm the incident log statistics from `C:\Users\imyyy\.opend\sessions\events\b148667a-a7f0-415d-9e89-bb56b5a1277e.jsonl`.
2. Confirm no empty `arguments_delta` is emitted by `opend-model` parser tests.
3. Confirm no empty tool-call delta becomes a runtime event in `opend-core` model loop tests.
4. Confirm provider failure in plan mode interrupts/fails without `TaskPlanCreated`.
5. Confirm command output is bounded while the process is running, not only post-truncated.
6. Reproduce and fix the Windows orchestration stack overflow before calling the system production-ready.
7. Audit PPT/document generation end-to-end for artifact refs, bounded summaries, and no raw large payloads in runtime events.
8. Run the full baseline from `AGENTS.md` before any release claim.
