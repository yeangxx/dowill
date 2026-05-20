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

- `auto`: execute clear, low-risk requests through the normal runtime loop, but
  ask for clarification or draft a plan when the target, context, capability, or
  risk is uncertain.
- `plan`: create a visible `TaskPlan` for each user request and wait for explicit
  approval before write, command, or mutation work proceeds.

`permissions.mode` remains the safety policy for engine calls. It is still used
to decide whether a specific read, write, execute, plugin, MCP, or generated-tool
action may run. Changing run mode must not bypass permission checks.

`TaskPlan` is the durable session shape for run control. It includes `mode`,
`status`, `summary`, step states, and approval metadata so Desktop, CLI, and
future background modes can resume the same workflow without inferring approval
from natural-language text alone.

Plan steps may include legacy `allowed_tool_groups` / `forbidden_tool_groups`
for compatibility and typed `allowed_capability_tags` /
`forbidden_capability_tags` for durable capability routing. Runtime filtering
prefers action metadata tags when present and falls back to the legacy group
classification only for older plans or tools without tags.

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
  entering runtime events or session logs.

## User Expression

The final user-visible message comes from assistant synthesis. The runtime feeds
the model a bounded and redacted observation derived from `EngineResult`, not the
full raw JSON object. Desktop debug panels, CLI `--json`, and session inspection
may expose raw structured data, artifacts, and effects, with secret redaction and
untrusted-source markers preserved.
