# Engine Protocol v2

doWill uses the engine protocol as the runtime contract between the agent loop,
local engines, generated tools, plugins, MCP adapters, CLI JSON, Desktop traces,
and session logs.

The v2 rule is simple: engine boundaries are structured, user-facing output is
synthesized.

## Boundary Model

```text
model/provider tool dialect
        |
        v
Model I/O Gateway
        |  provider request/response, stream events, usage, retry,
        |  structured output and tool-call dialect adaptation only
        |
        v
EngineCall { id, name, arguments }
        |
        v
engine/runtime/permissions/checkpoints
        |
        v
EngineResult { status, summary, data, artifacts, effects, diagnostics, error }
        |
        +--> bounded redacted observation for the next model turn
        +--> v2 runtime/session events for trace, audit, CLI --json, Desktop debug
        +--> assistant final synthesis for normal user-visible output
```

Normal CLI and Desktop surfaces must not print raw engine JSON as the assistant's
answer. Raw `data`, `artifacts`, and `effects` belong in JSON mode, debug views,
logs, and inspectors after redaction.

## Action Definition

`EngineActionDefinition` is the registry-facing schema for an executable engine
action:

- `name`: stable action name used by routing and model/tool adapters.
- `description`: short model-visible capability description.
- `input_schema`: JSON Schema for arguments.
- `output_schema`: JSON Schema for result data when available.
- `permission_level`: `read`, `write`, or `execute`.
- `visibility`: `user`, `summary`, or `debug`.
- `side_effects`: declared effects such as `read`, `write`, `execute`, and
  `network`.
- `capability_tags`: typed capability labels such as `project.read`,
  `project.write`, `command.execute`, `web.search`, `document.read`,
  `data.refine`, and `plugin.call`.
- `engine_id`: optional owner metadata populated by the registry when the
  action is registered.

The registry owns name conflict detection, owner routing, and internal action
routing. Engines should keep Rust-internal logic typed; JSON is the boundary
format for providers, plugins, MCP, CLI JSON, Desktop transport, and sessions.

## Model I/O Gateway

`opend-model` is the model I/O gateway, not a work engine. It owns provider
adapters, streaming model events, tool/function-call dialect conversion,
structured-output compatibility, usage metadata, retries, cancellation, and
provider diagnostics. Runtime code and any model-assisted internal subsystem
must call models through this gateway with a `ModelCallContext` purpose such as
`agent_turn`, `intent_compile`, `tool_factory`, `code_synthesis`,
`summarization`, `evaluation`, or `provider_probe`.

The gateway must not read or write workspace files, execute commands, call
network tools, or perform MCP/plugin actions. It may return model-requested tool
calls, but only the runtime/engine permission path may execute them and emit
`EngineResult` evidence.

## Call And Result

`EngineCall` is the runtime request:

```json
{
  "id": "call-1",
  "name": "read_file",
  "arguments": { "path": "README.md" }
}
```

`EngineResult` is the runtime response:

```json
{
  "status": "ok",
  "summary": "Read README.md",
  "data": { "path": "README.md", "sha256": "..." },
  "artifacts": [
    { "kind": "text", "label": "content", "text": "..." }
  ],
  "effects": [
    { "kind": "read_path", "path": "README.md" }
  ],
  "diagnostics": { "truncated": false }
}
```

Field rules:

- `status`: `ok`, `error`, `blocked`, or `cancelled`.
- `summary`: short observation for model trace and UI trace only. Do not encode
  machine facts here.
- `data`: engine-domain structured payload.
- `artifacts`: inspectable outputs such as text snippets, command output, file
  changes, diffs, web sources, tables, and JSON fragments.
- `effects`: auditable impacts such as path reads, file writes, command
  execution, and network access.
- `diagnostics`: bounded runtime details such as timeout, truncation, provider,
  retry, validation information, and `trace` metrics. Runtime-attached
  `trace` entries include duration, result status, failure kind, artifact
  budget, and model-observation size/limit metadata.
- `error`: structured error envelope with `message`, optional `code`, and
  optional `details`.

### Large Content

JSON remains the control plane for engine calls, results, events, CLI JSON, and
Desktop traces. Large generated or observed content uses the session artifact
data plane:

- Inline strings stay inline while they are small.
- Large arguments, text artifacts, command output, and diffs are stored under
  the session artifact store and represented by `ArtifactRef` metadata:
  `uri`, `mime_type`, `size_bytes`, `sha256`, optional `preview`, `origin`, and
  `trust`.
- `diff` fields become bounded previews when `diff_ref` is present, with
  `diff_truncated: true`.
- The model observation remains bounded and redacted; full artifact content is
  never fed back to the model automatically.

The file engine owns large write workflows through `artifact_append`,
`write_file_from_ref`, and `register_file_artifact`. Desktop may read artifacts
only through the session-scoped `read_artifact` IPC command with `offset` and
`limit`; it must not bypass engine/session authority to read workspace files
directly.

Document ingestion and generation use separate contracts. `document.read`
returns extracted text/markdown as bounded tool output and, when a session
artifact store is configured, a `content_ref` artifact for the full extracted
markdown. Any generated-tool action that advertises `document.generate` must
return a structured object with required `format` and `artifact_ref`; the
`artifact_ref` must include `uri`, `mime_type`, `size_bytes`, and `sha256`.

## Runtime Events

Runtime/session logs use only v2 engine events:

- `engine_call_started` with `EngineCallStartedPayload { engine_call }`
- `engine_call_delta` with streamed name/argument deltas
- `engine_call_finished` with `EngineCallFinishedPayload { engine_call_id, result }`

There are no standalone v1 `tool_result` or `file_change` events. File changes,
command output, web evidence, and other observations are derived from
`EngineCallFinished.result.artifacts` and `EngineCallFinished.result.effects`.

## Run Control

Agent run control is separate from engine permissions. `agent.run_mode` controls
task flow:

- `auto`: execute clear, low-risk requests through the normal runtime loop, and
  ask for clarification or draft a visible plan only when requirement analysis
  marks the target, context, capability, or risk as blocking.
- `plan`: prefer plan-oriented presentation, but do not force a visible
  `TaskPlan` for every request. Requirement analysis decides whether the task
  needs no plan, an internal execution graph, or a user-visible plan based on
  complexity, risk, persistent side effects, and acceptance needs.

`permissions.mode` remains the safety policy for engine calls. It is still used
to decide whether a specific read, write, execute, plugin, MCP, or generated-tool
action may run. Changing run mode must not bypass permission checks.

`TaskPlan` is the durable session shape for run control. It includes `mode`,
`status`, `summary`, step states, and approval metadata so Desktop, CLI, and
future background modes can resume the same workflow without inferring approval
from natural-language text alone.

`TaskRun.worker_graph` is the U1-compatible DTO for controlled worker runs. It
is optional for legacy sessions and records the parent run id, worker run ids,
worker role, status, allowed capability tags, and artifact handoffs. This DTO is
a projection and audit contract only: workers do not gain execution authority
from it, and all mutation, checkpoint, permission, and redaction decisions stay
with the parent runtime.

Plan steps may include legacy `allowed_tool_groups` / `forbidden_tool_groups`
for compatibility and typed `allowed_capability_tags` /
`forbidden_capability_tags` for durable capability routing. Runtime filtering
prefers action metadata tags when present and falls back to the legacy group
classification only for older plans or tools without tags.

## Evidence And Acceptance Contracts

The protocol layer provides structured contracts for the later
evidence/acceptance/synthesis loop:

- `AcceptanceCriterion` describes a user-visible completion criterion, whether
  it is required, the evidence kinds expected, and the verification mode.
- `EvidenceRef` points to event ids, engine call ids, or artifact URIs without
  embedding large content in the control plane.
- `EvidencePacket` groups structured evidence for a run, optional plan/step,
  engine owner, action name, status, summary, references, diagnostics, and
  optional confidence.
- `RunActivity` diagnostics may carry the same optional plan/step identity and
  evidence packet references so UI projections can attach evidence without
  parsing large or nested engine output.
- `VerificationResult` records satisfied and unmet criteria plus the evidence
  packets used during verification.
- `FinalResultContract` ties the final run outcome to evidence packets,
  acceptance criteria, optional verification, and diagnostics.
- Final verification diagnostics record whether freshness disclosure was
  required, satisfied, or unmet so `freshness_unverified` source signals remain
  auditable after synthesis.

These structs are stable DTOs only. They do not grant runtime authority and do
not replace `EngineResult`; engines still return `EngineResult`, and the runtime
decides how engine results become evidence packets and final user-facing
synthesis.

## Engine Responsibilities

- File engine: text reads return text artifacts and read effects. Mutations
  return diff/file-change artifacts plus write effects with hashes and paths in
  structured fields.
- Project graph/code search actions: module/build/source/test-root summaries,
  search hits, and symbol/file candidates are structured evidence for inspect
  stages; they must stay read-only and bounded. `find_files` and `search_files`
  expose bounded traversal controls such as `max_results`, `max_depth`, and
  `timeout_ms`; `search_files` also exposes `include` and `context_lines`.
  `symbol_search` builds a temporary CodeIndex from project graph source roots
  and returns symbol/reference matches with `project.read`, `code.search`, and
  `code.symbols`. `code_index` is the structured CodeIndex surface: it returns
  `module_candidates`, `symbol_candidates`, `reference_candidates`, `partial`,
  and bounded diagnostics.
- Command engine: stdout/stderr/exit code live in command artifacts; timeout and
  truncation live in diagnostics/effects.
- Search, web, data, and document engines: sources, evidence, tables, code
  blocks, and document fragments live in artifacts. Raw page content is marked
  untrusted and is not a user answer. Data packets use canonical trust classes:
  `trusted_local`, `untrusted_web`, `user_attachment`, `generated_artifact`, and
  `plugin_external`; legacy source strings are accepted only as compatibility
  aliases when refining existing tool output.
- Code, decision, and orchestration engines: compute evidence, blockers,
  verification, and changed-file summaries from `EngineResult` helpers rather
  than raw strings.
- MCP and generated tools: external calls may use JSON-RPC and JSON Schema at
  their own boundary, but they must be converted to `EngineResult` before
  entering runtime events or session logs. Generated-tool runtime validates that
  the tool directory and entrypoint remain under the generated tools root before
  invoking Node, and stderr/error text is redacted before surfacing. Plugin
  manifests must declare a non-empty entrypoint before their tools can be
  accepted.

## Search Source Contract

Search results must preserve source state, trust, and freshness signals in
structured `data`, not only in summary text.

- `source_state` is the citation gate. `fetched`, `browser_fetched`, and
  `artifact_ref` may be cited as factual evidence when the source record also
  carries evidence. `candidate_only`, `failed`, and `stale` are leads only and
  must be opened or refreshed before citation.
- Page fetch cache telemetry records cache hits and misses. A cache hit is
  usable only while it is within the configured TTL; stale cache material is
  exploratory and cannot satisfy current/latest claims.
- `search_local_index` is the local-first read path for workspace files,
  configured docs/source packs, and session text artifacts. Workspace reads must
  stay path-safe and ignore-aware; session artifacts must be read through the
  artifact manifest and hash-checked artifact store.
- `tools.web.source_packs` is the app configuration surface for local source
  registry entries. Enabled pack roots feed local search as trusted local
  content, and result telemetry must keep pack provenance such as id, roots,
  source type, trust, version, license, and refresh policy.
- There is no built-in URL catalog in the default runtime. Source registries
  must be configured explicitly through `tools.web.source_packs` or provider
  configuration. Candidate-only results from any provider remain leads, carry
  `requires_open_before_citation`, and must not be used as factual citations
  until the target source is fetched.
- `freshness_unverified` or `requires_freshness_disclosure` signals mean a
  freshness-capable provider did not verify the requested recency. Final answers
  must disclose this limitation before making current or latest claims.
- DataEngine refinement may keep candidate-only sources as leads or warnings,
  but it must not turn candidate-only, failed, stale, or
  `needs_verification=true` records into factual citations.

### Self-Hosted Metasearch Setup

SearXNG is the preferred no-commercial-key general web search path when the
user wants a local or self-hosted endpoint. It is disabled by default and only
becomes a general provider when the user enables it and provides a `base_url`:

```yaml
tools:
  web:
    providers:
      searxng:
        enabled: true
        base_url: http://localhost:8080
```

`OPEND_SEARXNG_BASE_URL` may provide the endpoint, and
`OPEND_TOOLS__WEB__PROVIDERS__SEARXNG__ENABLED=true` may enable the provider in
environments that prefer env overrides. Provider status surfaces the configured
tier, readiness diagnosis, and SearXNG health probe. If the endpoint is down or
returns a server error, search reports `provider_unhealthy` so users can fix or
restart the self-hosted service instead of treating it as a generic search
failure.

For a no-key out-of-the-box path, `bing_html` is enabled as a best-effort
`html_serp` provider. It is not freshness-capable and must be disclosed as
best-effort evidence; users can disable it with
`tools.web.providers.bing_html.enabled=false` or replace it with SearXNG.

`opend-search-service` loads the merged app config from the current workspace
when a project/global web config or web env override is present. `--config
<path>` or `OPEND_SEARCH_CONFIG_PATH` forces a single custom config file, and
service status reports `default_config`, `app_config`, or `custom_config`.

CLI users can inspect this path with `opend search status` or
`opend search doctor`; JSON mode returns the same provider readiness, health,
local source pack, and diagnostic fields for automation.

## User Expression

The final user-visible message comes from assistant synthesis. The runtime feeds
the model a bounded and redacted observation derived from `EngineResult`, not the
full raw JSON object. Desktop debug panels, CLI `--json`, and session inspection
may expose raw structured data, artifacts, and effects, with secret redaction and
untrusted-source markers preserved.
