# u_ufile1: File, Tool Execution, and Runtime Responsiveness Plan

Status: draft
Date: 2026-05-20
Scope: `crates/opend-file-engine`, `crates/opend-tools`, `crates/opend-core`, `crates/opend-session`, `crates/opend-app`, `crates/opend-desktop`, `apps/desktop-ui`

## 0. Conclusion

The current lag during file read/write and command/tool execution is not a single UI bug. It is a cross-layer responsiveness problem:

```text
Desktop IPC
  -> rebuilds engine/tool registry for many simple operations
  -> opend-core emits and persists runtime events synchronously in the hot path
  -> opend-tools executes file/command work with blocking filesystem scans, hashes, diffs, and full stdout/stderr buffering
  -> opend-session appends JSONL events and sometimes rewrites legacy session projection
  -> desktop-ui stores every event in a growing timeline and repeatedly rebuilds full runtime projections
```

The system already has the right strategic direction in `docs/Engines.md`, `docs/system_u1.md`, and `docs/system_u1_sc.md`: Core owns runtime authority, engines expose typed capability providers, large content belongs in artifacts, and UI renders a projection. The problem is that several hot paths still behave like a synchronous prototype pipeline. Fixing this with one-off delays, hardcoded tool names, or local UI patches would hide the symptom and leave the architecture weaker.

The target is an industrial file/tool execution substrate:

- file and command safety remains permission-aware, hash-aware, diff-aware, checkpoint-aware, and redacted;
- blocking filesystem, hashing, diffing, output capture, session projection, and UI projection work are moved out of the interactive hot path;
- Desktop and CLI share the same runtime contracts instead of Desktop rebuilding local registries for every view refresh;
- frontend state is driven by a single incremental runtime projection rather than repeated full-array sorting and reduction;
- future multi-agent workers receive stable capability contracts, event streams, artifacts, and resumable run state instead of direct file authority.

## 1. Product Requirement

When a user asks the agent to read files, edit code, run tests, generate documents, or execute tools, the product must stay responsive:

- the chat composer, stop button, permission UI, file tree, and trace view must not freeze during long commands or large file operations;
- command output must stream or be bounded, not accumulate unbounded raw buffers before the UI sees progress;
- file effects must be auditable without scanning and hashing the workspace on every command in a way that blocks the async runtime;
- session logs must remain durable, but event append must not repeatedly force full-session reads or rewrites in the critical path;
- UI must not rebuild full runtime projections for every non-token event as runs grow;
- any fix must preserve security, user approval, rollback, and compatibility surfaces.

## 2. Non-Negotiable Engineering Rules

- No frontend execution authority. `apps/desktop-ui` must not write files or execute commands directly.
- No bypass of `opend-core` runtime authority for run state, permissions, cancellation, checkpoints, or finalization.
- No weakening path safety, hash checks, diff checks, checkpoint behavior, command cancellation, output limits, or secret redaction.
- No raw large file content, command output, diffs, or page bodies stuffed into runtime events or prompts.
- No hardcoded special cases for a single tool, path, command, model, or UI status as the long-term policy.
- No broad rewrite that mixes unrelated engine redesign, UI redesign, generated tools, and session migration in one change.
- Public compatibility surfaces must remain stable unless a migration is planned and tested:
  - CLI arguments and JSON output;
  - Tauri IPC command names;
  - `EngineCall`, `EngineResult`, and runtime event serialization;
  - session event JSONL and snapshot shapes;
  - tool names, action schemas, permissions, and capability metadata.

## 3. Current Workflow Map

### 3.1 Agent tool execution

```text
model tool call
  -> opend-core AgentRuntime validates call
  -> emits engine_call_started
  -> permission / plan / runtime checks
  -> ToolRegistry.execute_cancellable
  -> opend-tools ProjectToolRegistry
  -> EngineManager routes to File / Command / Search / Data / Document / Tool / PluginMcp engine
  -> EngineResult
  -> opend-core budgets/redacts event
  -> opend-session append_event
  -> Desktop event transport
  -> desktop-ui runtime_event reducer
  -> timeline merge + runtime projection + optional snapshot/file refresh
```

### 3.2 Desktop file panel and command surface

```text
list_files / search_files / read_file / preview_mutation / apply_mutation / runtime_surface
  -> DesktopState resolves session binding
  -> build_engine_manager(project_path, config)
  -> ProjectToolRegistry::new
  -> load builtins, dynamic tool factory, plugin manifests, MCP servers, generated tools
  -> call simple file helper or list descriptors
```

This means a file tree refresh or file read can pay the cost of loading capabilities that are unrelated to the requested operation.

### 3.3 Frontend runtime projection

```text
runtime event arrives
  -> handleRuntimeEvent normalizes event
  -> invalidateSnapshot
  -> dispatch runtime_event unless text_delta
  -> reducer mergeTimelineEvents([...timeline, event])
  -> Set-based dedupe + full sort
  -> useWorkbenchController useMemo buildRuntimeProjection(full timeline)
  -> selectors derive run view, trace view, plan cards, visible messages, timeline rows
  -> some events trigger refreshRuntimeState or refreshFiles
```

The text streaming path has a local optimization for `text_delta`, but tool-heavy runs still perform repeated full-history work.

## 4. Evidence From Current Code

This section records inspected evidence so future work starts from the real implementation rather than assumptions.

### 4.1 Command execution scans workspace before and after every command

Evidence:

- `crates/opend-tools/src/internal.rs` calls `capture_workspace_effect_snapshot(&cwd)` before command execution and again after command completion.
- `crates/opend-file-engine/src/lib.rs` `capture_workspace_effect_snapshot` walks files, visits up to 512 files, skips files above `max_file_size`, and computes SHA-256 hashes for visited files.

Impact:

- Even a simple command pays for two filesystem walks and up to 1024 file hashes.
- The scan is synchronous filesystem work on the command execution path.
- On Windows, antivirus, network folders, large repos, or slow disks can make this visible as product jank.

### 4.2 Command output is fully buffered before truncation

Evidence:

- `crates/opend-tools/src/internal.rs` spawns a process and waits through `child.wait_with_output().await`.
- Only after the child exits does it convert all stdout/stderr to strings, redact, truncate, and build `CommandOutput`.
- `stdout_ref` and `stderr_ref` are currently set to `None`.

Impact:

- Long-running commands provide no structured incremental output.
- Large stdout/stderr can consume memory and delay result delivery even though final display is truncated.
- The artifact/data-plane policy in `docs/Engines.md` is not fully used for large command streams.

### 4.3 File reads, mutation preparation, hashes, diffs, fsync, and verification are synchronous

Evidence:

- `crates/opend-file-engine/src/lib.rs` `read_file_tool` uses synchronous metadata reads, prefix reads, line-range reads, and `fs::read` for full content reads.
- `prepare_mutation` reads the original file, builds updated content, computes hashes, creates full unified diff, and scans the diff for secrets.
- `commit_prepared_mutation` writes a temp file, flushes and `sync_all`s it, persists the temp file, syncs the parent directory, and hashes again for verification.

Impact:

- Safety is strong, which must be preserved.
- The expensive work currently shares the same broad path as interactive runtime progress.
- Large diffs and hashes can stall command/tool responsiveness if not isolated or budgeted.

### 4.4 Session append is durable but may project legacy plan state in the same append path

Evidence:

- `crates/opend-session/src/lib.rs` `append_event` opens the JSONL log, appends the event, then calls `project_task_plan_event`.
- `project_task_plan_event` loads the session and saves it when plan/run projection events change legacy session state.
- `session_events` already has a tail fast path, but full reads still happen when `tail: None` is used.

Impact:

- Every plan/run event append can become JSONL append plus session JSON load/save.
- This preserves compatibility, but it mixes durable event append with projection maintenance.
- Long histories make full `session_events(tail: None)` calls risky in UI or run-start hot paths.

### 4.5 Desktop repeatedly rebuilds the engine manager

Evidence:

- `crates/opend-app/src/lib.rs` `build_engine_manager` calls `ProjectToolRegistry::new`.
- `ProjectToolRegistry::new` creates built-ins, tool engine, loads plugin manifests, loads MCP servers, lists generated tools, and registers multiple engines.
- `crates/opend-desktop/src/app.rs` calls `build_engine_manager` in `runtime_surface`, capability commands, `list_files`, `search_files`, `read_file`, `preview_mutation`, `apply_mutation`, and run preflight.
- `crates/opend-desktop/src/runtime/orchestrator.rs` `prepare_run` builds the engine manager to count tools, and `send_message_preflight` builds it again for actual runtime.

Impact:

- Simple file UI operations can pay plugin/MCP/generated-tool load cost.
- Starting a run can duplicate registry construction.
- Tool list stability and deterministic ordering are not exploited as a cache boundary.

### 4.6 Run sequence calculation can read the full event log

Evidence:

- `crates/opend-desktop/src/app.rs` `next_sequence_for_run` calls `session_events` with `tail: None`, then scans all events for the run id.

Impact:

- Starting or resuming work in a long session can become proportional to full event history.
- This is avoidable because sequence can be tracked incrementally, indexed, or queried by run id.

### 4.7 Frontend event storage and projection are full-history operations

Evidence:

- `apps/desktop-ui/src/features/chat-runtime/store/workspace-runtime-event-state.ts` appends an event via `mergeTimelineEvents([...timelineBase, event])`.
- `mergeTimelineEvents` builds a `Set`, dedupes all events, and sorts the full array.
- `buildRuntimeProjection` reduces the full event array into a projection.
- `useWorkbenchController.ts` rebuilds runtime projection and multiple selectors from `currentWorkspace.timeline`.
- `handleRuntimeEvent` invalidates snapshots on every event and calls `refreshRuntimeState` for run start and terminal events; `engine_call_finished` with file change calls `refreshFiles`.

Impact:

- For N events, repeated append + sort + reduce trends toward O(N^2 log N) behavior across a run.
- Tool-heavy runs are affected even after optimizing `text_delta`.
- Runtime-state refresh and file refresh can contend with event handling.

## 5. External Alignment

The target architecture should align with these production agent patterns:

- OpenAI Agents SDK separates application-owned orchestration, tool execution, approvals, state, handoffs, sandbox execution, and observability. This supports doWill keeping `opend-core` as runtime authority while engines remain capability providers.
- Anthropic's "Building Effective Agents" distinguishes predefined workflows from open-ended agents. doWill should use workflow-style control for safety-sensitive file and command work, and reserve dynamic agent behavior for bounded decisions inside the runtime.
- LangGraph durable interrupt patterns emphasize checkpointed state, resumable execution, and idempotent side effects around human approval. doWill's plan/permission/checkpoint path should follow the same principle without copying the framework.
- MCP's specification treats tools as arbitrary code execution and requires user consent, trust boundaries, authorization, cancellation, progress, and deterministic tool lists where possible. This supports caching tool lists while preserving trust and permission checks.
- ReAct supports interleaved reasoning and actions, but observations must be bounded and evidence-based; raw tool strings should not become uncontrolled state.
- ReWOO and LLMCompiler show that planning/tool execution can be separated and parallelized where dependencies permit. Future multi-agent work should use explicit task DAGs, budgets, and typed artifacts rather than shared mutable UI state.
- SWE-agent and OpenHands both point toward a high-quality Agent-Computer Interface: stable file navigation, editing, command execution, test feedback, event streaming, and safety validation matter as much as model prompts.

## 6. Critical Issues

### Issue 1: Synchronous filesystem and hashing work sits in interactive tool paths

Severity: High
Impact: Latency, UX, Reliability
Confidence: High

Current behavior:

- File read, mutation preparation, mutation commit, workspace effect snapshots, and command file-effect scans use blocking filesystem work.

Problem:

- The runtime can be async at the process boundary while still blocking on local CPU and filesystem operations.

Suggested fix:

- Introduce a bounded file I/O execution lane for expensive local filesystem work.
- Use `tokio::task::spawn_blocking` or a dedicated file-operation worker for hashing, diffing, snapshotting, directory traversal, and fsync-heavy commits.
- Keep all existing validation and safety checks inside the worker result contract.

Expected benefit:

- The agent loop, event transport, cancellation, and Desktop UI can remain responsive while expensive local work runs.

Risk of change:

- Medium. Needs careful lifetime, cancellation, and error propagation design. It must not reorder write safety checks.

### Issue 2: Command output lacks streaming and artifact-backed large-output handling

Severity: High
Impact: Latency, Memory, UX, Observability
Confidence: High

Current behavior:

- Command stdout/stderr are collected through `wait_with_output`, then converted, redacted, truncated, and returned at process exit.

Problem:

- Users see little progress for noisy or long-running commands.
- Large output can become memory pressure before truncation.
- `stdout_ref` / `stderr_ref` are unused even though `docs/Engines.md` defines artifact refs for large content.

Suggested fix:

- Replace full buffering with streaming readers for stdout/stderr.
- Emit bounded `engine_call_delta` or run activity progress events at a throttled cadence.
- Store large stdout/stderr chunks in session artifacts and return `stdout_ref` / `stderr_ref`.
- Keep bounded previews in `EngineResult.summary` / artifacts for model observation.

Expected benefit:

- Faster perceived progress, lower memory risk, better trace inspection, and stronger alignment with Engine Protocol v2.

Risk of change:

- Medium to High. Needs stable redaction, ordering, cancellation, and artifact integrity tests.

### Issue 3: Workspace effect detection is too expensive and too broad

Severity: High
Impact: Latency, Scalability, UX
Confidence: High

Current behavior:

- Every command scans and hashes up to 512 files before and after execution.

Problem:

- This is a useful safety/audit feature implemented with a costly default strategy.
- It does not distinguish commands that cannot affect files, commands scoped to a known path, or repositories with many irrelevant files.

Suggested fix:

- Keep file-effect auditing, but make it policy-driven:
  - default to cheap metadata snapshots for low-risk commands;
  - use hash snapshots for commands with write risk;
  - scope snapshots to declared cwd plus known changed paths where possible;
  - use incremental workspace indexes when available;
  - record partial/timeout diagnostics instead of blocking indefinitely.

Expected benefit:

- Preserve auditability while reducing per-command overhead.

Risk of change:

- Medium. Must avoid missing important file effects. Add conservative fallback and diagnostics.

### Issue 4: Desktop rebuilds tool runtime for operations that only need file services

Severity: High
Impact: Latency, UX, Maintainability
Confidence: High

Current behavior:

- Desktop calls `build_engine_manager` for file listing, file read, mutation preview, mutation apply, runtime surface, capability report, and run startup.

Problem:

- Registry construction loads more than the current request needs.
- Run preflight builds the manager for a tool count hint, then builds again for runtime.

Suggested fix:

- Add a project/session-scoped `RuntimeSurfaceCache` or `ToolRegistryCache` in shared app/Desktop wiring.
- Cache deterministic tool descriptors with invalidation based on config, plugin manifest mtimes/hashes, MCP config, generated tool directory version, and project root.
- Split lightweight file-panel service construction from full tool registry construction, while still using the same file engine safety policy.
- Reuse the preflight registry for the actual runtime when the config/root/tool generation version has not changed.

Expected benefit:

- Simple UI operations become cheap, and run startup avoids duplicate tool loading.

Risk of change:

- Medium. Cache invalidation must be explicit and tested. Never cache permission decisions or mutable authorization results.

### Issue 5: Session event append mixes source-of-truth log write with projection maintenance

Severity: Medium to High
Impact: Latency, Durability, Maintainability
Confidence: Medium

Current behavior:

- `append_event` writes JSONL and updates legacy task plan projection by loading/saving the session when relevant.

Problem:

- This preserves compatibility but makes append latency variable.
- Projection updates are not clearly separated from immutable event logging.

Suggested fix:

- Keep JSONL append as the source of truth.
- Move legacy plan/session projection to an explicit projection updater with measured latency and idempotent semantics.
- Consider batching projection updates, or updating them after event append with a bounded queue.
- Add event-log indexes for latest sequence by run/session and current plan/run state.

Expected benefit:

- Faster event append and clearer durability/projection ownership.

Risk of change:

- Medium. Session snapshot compatibility must be preserved.

### Issue 6: Frontend runtime projection repeatedly processes the full timeline

Severity: High
Impact: UX, Latency, Maintainability
Confidence: High

Current behavior:

- Every non-text event creates a new timeline array, dedupes/sorts the full event list, and rebuilds projection from scratch.

Problem:

- Runs with many tool events get increasingly expensive.
- Several selectors rebuild from the same timeline independently.

Suggested fix:

- Introduce an incremental runtime event index in `features/chat-runtime`.
- Store events by identity plus an ordered id list.
- Maintain a cached `RuntimeProjectionState` by applying only new normalized events.
- Make selectors consume the cached projection and view models.
- Coalesce snapshot/file refreshes after bursts of events.

Expected benefit:

- UI remains responsive on long runs and tool-heavy sessions.

Risk of change:

- Medium. Needs careful tests for ordering, dedupe, local optimistic events, snapshot merge, terminal run state, and permission inbox behavior.

### Issue 7: Observability is not yet precise enough to prove the bottleneck budget

Severity: Medium
Impact: Evaluation, Reliability, Maintainability
Confidence: High

Current behavior:

- `docs/Engines.md` allows diagnostics trace metrics, but hot paths do not consistently report time spent in registry build, file snapshot, hashing, diffing, event append, Desktop IPC, and frontend projection.

Problem:

- Without structured timings, future patches can move latency rather than remove it.

Suggested fix:

- Add structured trace diagnostics around engine manager build, command spawn/wait/output handling, file snapshot, file mutation phases, session append/projection, Desktop IPC duration, and frontend projection/reducer duration.

Expected benefit:

- Performance regressions become testable and visible.

Risk of change:

- Low to Medium. Ensure diagnostics are bounded and do not leak secrets.

## 7. Target Architecture

### 7.1 Runtime ownership

`opend-core` remains the authority for:

- run state;
- plan/auto gating;
- approvals and permission resolution;
- cancellation;
- tool dispatch;
- event emission;
- checkpoint and finalization policy.

It should not own low-level file hashing, diff implementation, command stdout readers, Desktop DTOs, or UI state.

### 7.2 File and command execution lanes

Introduce explicit execution lanes:

```text
Runtime lane:
  model loop, permission, cancellation, event emission, result budgeting

Command lane:
  process spawn, stdout/stderr streaming, timeout, cancellation, process-tree cleanup

File I/O lane:
  read, stat, hash, diff, patch, fsync, snapshot, artifact write

Projection lane:
  session projection update, UI runtime projection, derived views
```

The lanes are not new product "engines". They are implementation isolation boundaries so slow local work does not block control-plane responsiveness.

### 7.3 Registry and capability surface

`ProjectToolRegistry` remains the shared execution surface, but construction should become cacheable and observable:

```text
ToolRuntimeConfig fingerprint
  + project root canonical path
  + app config relevant fields
  + plugin manifest fingerprint
  + MCP config fingerprint
  + generated tool version
  -> cached RuntimeSurface / ProjectToolRegistry
```

Cache rules:

- cache descriptors and registry construction, not permission decisions;
- invalidate on config/tool/plugin/MCP/generated-tool changes;
- expose cache hit/miss and build duration diagnostics;
- keep deterministic tool ordering to improve model prompt cache behavior;
- allow explicit refresh when the user changes tool settings.

### 7.4 Artifact data plane

Command output, large diffs, full file content, generated documents, and large web evidence should use session artifacts:

```text
small preview -> EngineResult summary/artifact preview/event
full content  -> ArtifactRef with uri, mime_type, size_bytes, sha256, trust
read access   -> session-scoped read_artifact(offset, limit)
model input   -> bounded redacted observation only
```

This is already the contract in `docs/Engines.md`; the plan is to make command/file hot paths consistently use it.

### 7.5 Frontend projection

Frontend should maintain one runtime projection per workspace/session:

```text
event arrives
  -> normalize
  -> identity dedupe
  -> append/order incrementally
  -> reduce only new event into RuntimeProjectionState
  -> derive view models from cached projection
  -> schedule/coalesce snapshot and file refreshes
```

The UI remains a projection, not an executor.

## 8. Phased Roadmap

### Phase 0: Baseline and measurement

Goal:

- Establish reproducible latency data before changing behavior.

Tasks:

1. Add or use existing debug logs to measure:
   - `build_engine_manager` duration and loaded counts;
   - command pre-snapshot duration;
   - command spawn-to-first-output duration;
   - command wait duration;
   - stdout/stderr raw bytes and truncated bytes;
   - command post-snapshot duration;
   - file read/mutation prepare/commit/hash/diff/fsync durations;
   - `append_event` duration and `project_task_plan_event` duration;
   - `session_events(tail: None)` duration and event count;
   - frontend reducer/projection duration and timeline length.
2. Capture three traces:
   - simple file read;
   - medium code edit with diff;
   - long command with continuous output.
3. Record baseline with current dirty worktree state and do not revert unrelated changes.

Acceptance:

- A developer can point to which layer dominates lag for a concrete run.

Validation:

```powershell
cargo test -p opend-tools
cargo test -p opend-file-engine
cargo test -p opend-session
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts runView.test.ts store.test.ts useWorkbenchController.test.ts
```

### Phase 1: Structured performance diagnostics

Goal:

- Add bounded trace diagnostics without changing behavior.

Likely files:

- `crates/opend-core/src/internal.rs`
- `crates/opend-tools/src/internal.rs`
- `crates/opend-file-engine/src/lib.rs`
- `crates/opend-session/src/lib.rs`
- `crates/opend-desktop/src/app.rs`
- `apps/desktop-ui/src/features/chat-runtime/*`

Tasks:

1. Define small trace records in existing diagnostics maps:
   - `phase`;
   - `duration_ms`;
   - `bytes`;
   - `count`;
   - `truncated`;
   - `partial`;
   - `source`.
2. Add trace entries around file snapshot, command output handling, file mutation, event append, and registry build.
3. Add frontend development-only performance marks for timeline merge/projection.

Acceptance:

- `EngineResult.diagnostics.trace` can explain where a slow command spent time.
- Diagnostics are bounded, redacted, and do not change public command behavior.

### Phase 2: Engine manager and runtime surface reuse

Goal:

- Remove repeated full registry construction from Desktop hot paths.

Likely files:

- `crates/opend-app/src/lib.rs`
- `crates/opend-desktop/src/app.rs`
- `crates/opend-desktop/src/runtime/orchestrator.rs`
- `crates/opend-tools/src/internal.rs`

Tasks:

1. Introduce a shared cache/factory for project-scoped tool registry and runtime surface.
2. Fingerprint only config/tool fields that affect registry construction.
3. Invalidate on plugin/MCP/generated-tool changes.
4. Reuse preflight registry for runtime startup when safe.
5. Keep a separate lightweight file service path for file tree/read/preview where full tool registry is unnecessary.

Acceptance:

- `list_files`, `read_file`, and `runtime_surface` no longer rebuild the full registry on every call unless invalidated.
- Run startup builds the registry once per compatible request.

Validation:

```powershell
cargo test -p opend-app
cargo test -p opend-tools
cargo check -p opend-desktop
```

### Phase 3: Move expensive file work off the async control path

Goal:

- Preserve safety while isolating blocking file operations.

Likely files:

- `crates/opend-file-engine/src/lib.rs`
- `crates/opend-tools/src/internal.rs`
- `crates/opend-core/src/runtime/tool_dispatch.rs`

Tasks:

1. Wrap expensive read/hash/diff/snapshot/commit operations in a bounded blocking lane.
2. Keep mutation prepare/commit atomicity and hash verification unchanged.
3. Add operation budgets:
   - max snapshot files;
   - max snapshot duration;
   - max diff preview bytes;
   - artifact fallback for large diffs.
4. Return partial diagnostics rather than freezing on best-effort audit work.

Acceptance:

- Slow filesystem operations no longer block event publication or cancellation handling.
- Safety checks remain in place and tests still prove conflict detection.

Validation:

```powershell
cargo test -p opend-file-engine
cargo test -p opend-tools
cargo test -p opend-core tool_dispatch
```

### Phase 4: Stream and bound command output

Goal:

- Replace full-buffer command output with bounded streaming and artifact refs.

Likely files:

- `crates/opend-tools/src/internal.rs`
- `crates/opend-protocol/src/*`
- `crates/opend-core/src/internal.rs`
- `crates/opend-session/src/lib.rs`
- `apps/desktop-ui/src/features/chat-runtime/*`

Tasks:

1. Read stdout/stderr concurrently while the process runs.
2. Redact before display, event emission, and artifact preview.
3. Throttle progress events to avoid event storms.
4. Store full or overflow output in artifacts.
5. Populate `CommandOutput.stdout_ref` and `stderr_ref`.
6. Preserve timeout, cancellation, and process-tree cleanup semantics.

Acceptance:

- Long commands show progress before exit.
- Large output does not grow unbounded in memory or runtime events.
- Existing CLI/Desktop consumers still receive bounded previews.

Validation:

```powershell
cargo test -p opend-tools command
cargo test -p opend-core engine_call
cargo test -p opend-session artifact
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts runtimeTraceProjection.test.ts
```

### Phase 5: Session append and event-log indexing

Goal:

- Make session event append predictable and reduce full-log reads.

Likely files:

- `crates/opend-session/src/lib.rs`
- `crates/opend-app/src/plan_actions.rs`
- `crates/opend-desktop/src/app.rs`
- `crates/opend-cli/src/app.rs`

Tasks:

1. Add or expose efficient "latest sequence for run" query.
2. Replace Desktop `next_sequence_for_run(... tail: None)` with the indexed/tail-safe API.
3. Separate event append from legacy projection update behind an idempotent projection updater.
4. Add metrics for append and projection durations.
5. Preserve import/export and full repair behavior for explicit full-log operations.

Acceptance:

- Run start/resume does not parse full event logs.
- Session snapshots remain compatible.

Validation:

```powershell
cargo test -p opend-session
cargo test -p opend-app
cargo check -p opend-desktop
cargo test -p opend-cli session
```

### Phase 6: Incremental frontend runtime projection

Goal:

- Remove full timeline merge/sort/reduce from each runtime event.

Likely files:

- `apps/desktop-ui/src/features/chat-runtime/store/*`
- `apps/desktop-ui/src/store.ts`
- `apps/desktop-ui/src/useWorkbenchController.ts`
- `apps/desktop-ui/src/__tests__/runtimeProjection.test.ts`
- `apps/desktop-ui/src/__tests__/runtimeTraceProjection.test.ts`
- `apps/desktop-ui/src/__tests__/store.test.ts`
- `apps/desktop-ui/src/__tests__/runView.test.ts`

Tasks:

1. Introduce `RuntimeEventIndex`:
   - event identity map;
   - ordered ids;
   - last applied cursor;
   - cached `RuntimeProjectionState`.
2. Apply new events incrementally and keep deterministic ordering.
3. Make selectors consume cached projection/view models.
4. Coalesce snapshot and file refreshes:
   - terminal events refresh state once;
   - file-change events schedule a debounced file refresh;
   - repeated runtime events do not trigger repeated full snapshots.
5. Keep optimistic frontend events and backend replacement semantics covered by tests.

Acceptance:

- UI event handling cost stays near O(1) per appended event after ordering/dedupe.
- Long tool runs remain interactive.

Validation:

```powershell
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts runtimeTraceProjection.test.ts runView.test.ts store.test.ts useWorkbenchController.test.ts App.test.tsx
npm run build --prefix apps/desktop-ui
```

### Phase 7: Multi-agent ready execution contracts

Goal:

- Prepare file/tool work for future multi-agent composition without giving workers direct write authority.

Likely files:

- `crates/opend-protocol`
- `crates/opend-core`
- `crates/opend-tools`
- `crates/opend-session`
- `docs/Engines.md`

Tasks:

1. Define worker-facing capability grants:
   - allowed capability tags;
   - path roots;
   - command policy;
   - artifact access;
   - budget;
   - handoff evidence requirements.
2. Ensure worker tools route through parent runtime permissions/checkpoints for writes and commands.
3. Add typed evidence ledger entries for file reads, mutations, command outputs, tests, and generated artifacts.
4. Add handoff summaries that refer to artifact/evidence ids, not raw copied content.

Acceptance:

- A future worker agent can inspect, edit, and verify through delegated capabilities without bypassing Core.

Validation:

```powershell
cargo test -p opend-protocol
cargo test -p opend-core
cargo test -p opend-tools
cargo test -p opend-session
```

### Phase 8: Performance and regression gates

Goal:

- Prevent future "small fixes" from reintroducing jank.

Tasks:

1. Add synthetic performance tests or benches for:
   - 1,000 runtime events;
   - large command output;
   - mutation with large diff;
   - file tree refresh;
   - session with large JSONL event log.
2. Add trace-budget assertions where deterministic enough.
3. Document acceptable budgets:
   - UI event apply budget;
   - command first-output budget;
   - file read/mutation budget by size;
   - registry build/cache-hit budget.
4. Add release checklist items for responsiveness.

Acceptance:

- Regression is visible in CI or local baseline checks before users feel it.

## 9. Suggested Acceptance Budgets

These are initial targets and should be calibrated with Phase 0 measurements:

- Desktop `list_files` cache hit: under 100 ms for normal repos.
- Desktop `read_file` small text file: under 100 ms excluding disk cold-start.
- Runtime event reducer/projection for a single appended event at 1,000-event history: under 5 ms in development build.
- Command first progress event: under 500 ms after first stdout/stderr bytes.
- Command output event cadence: no more than 4 progress events per second per stream by default.
- Command output inline preview: bounded by configured event budget; overflow goes to artifact refs.
- Workspace effect snapshot: bounded by count and duration; partial audit must be explicit in diagnostics.
- Run start should not parse an entire session event log.

## 10. Validation Matrix

Backend baseline:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opend-desktop
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
```

Focused backend checks:

```powershell
cargo test -p opend-file-engine
cargo test -p opend-tools
cargo test -p opend-core
cargo test -p opend-session
cargo test -p opend-app
```

Frontend checks:

```powershell
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts runtimeTraceProjection.test.ts runView.test.ts store.test.ts useWorkbenchController.test.ts App.test.tsx
npm run build --prefix apps/desktop-ui
```

Manual scenarios:

1. Read a small file and a large file with line range.
2. Apply a patch with expected hash and verify conflict detection still works.
3. Run a command that prints continuously for at least 30 seconds.
4. Run a command that produces output above the inline event budget.
5. Cancel a command while output is streaming.
6. Start a run in a session with a large event log.
7. Open Desktop file tree while a command is running.
8. Approve a plan step and verify the same run resumes without duplicate sequence issues.

## 11. Files Likely To Change

- `crates/opend-file-engine/src/lib.rs`
- `crates/opend-tools/src/internal.rs`
- `crates/opend-core/src/internal.rs`
- `crates/opend-core/src/runtime/tool_dispatch.rs`
- `crates/opend-session/src/lib.rs`
- `crates/opend-app/src/lib.rs`
- `crates/opend-app/src/plan_actions.rs`
- `crates/opend-desktop/src/app.rs`
- `crates/opend-desktop/src/runtime/orchestrator.rs`
- `apps/desktop-ui/src/features/chat-runtime/store/*`
- `apps/desktop-ui/src/store.ts`
- `apps/desktop-ui/src/useWorkbenchController.ts`
- focused tests in the same ownership areas.

## 12. Files That Should Not Change Without Separate Approval

- unrelated UI redesign files;
- model provider behavior unrelated to runtime/tool responsiveness;
- credential resolution and redaction policy except where command/file output redaction tests require integration;
- public CLI command names and Tauri IPC command names;
- protocol serialization shape without golden/stability tests;
- generated build artifacts.

## 13. Rollback Plan

Each phase must be independently revertible:

- diagnostics changes can be removed without behavior changes;
- registry caching must have a config or code path to force rebuild;
- streaming command output must keep a compatibility path for bounded final `CommandOutput`;
- artifact-backed output must retain inline preview compatibility;
- frontend incremental projection must be covered by snapshot/reducer tests before deleting old full-build assumptions;
- session indexing must preserve full JSONL import/export and repair paths.

If a phase causes instability, revert that phase only and keep previous completed phases if their tests still pass.

## 14. Deferred Work

The following are related but should not be mixed into the first responsiveness repair:

- full code engine redesign;
- search engine provider strategy;
- image/document generation product flows;
- multi-agent orchestration UI;
- plugin marketplace lifecycle;
- broad `internal.rs` decomposition unrelated to the measured hot paths.

These should reference this plan, `docs/u_code1.md`, `docs/u_search1.md`, and the U1 system documents when scheduled.

## 15. References

- `docs/Engines.md`
- `docs/system_u1.md`
- `docs/system_u1_sc.md`
- OpenAI Agents SDK documentation: https://developers.openai.com/api/docs/guides/agents
- OpenAI Agents SDK running agents and durable execution: https://openai.github.io/openai-agents-python/running_agents/
- Anthropic Building Effective Agents: https://www.anthropic.com/engineering/building-effective-agents
- LangGraph interrupts and human-in-the-loop persistence: https://docs.langchain.com/oss/python/langgraph/interrupts
- Model Context Protocol specification: https://modelcontextprotocol.io/specification/
- MCP tools specification: https://modelcontextprotocol.io/specification/draft/server/tools
- ReAct: https://arxiv.org/abs/2210.03629
- ReWOO: https://arxiv.org/abs/2305.18323
- LLMCompiler: https://arxiv.org/abs/2312.04511
- SWE-agent ACI paper: https://arxiv.org/abs/2405.15793
- OpenHands SDK agent architecture: https://docs.openhands.dev/sdk/arch/agent
