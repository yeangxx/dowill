# AI Engineering Rules for doWill

This file is mandatory guidance for AI coding agents and human contributors working in this repository. Follow it before making any code, documentation, configuration, or test changes.

## 1. Operating Principles

- Preserve behavior unless the task explicitly asks for a behavior change.
- Prefer small, reviewable changes over broad rewrites.
- Read the existing implementation before proposing or editing. Do not invent a parallel architecture when a local pattern already exists.
- Keep public interfaces stable by default: CLI arguments, JSON output, Tauri command names, protocol serialization, session file formats, config formats, and smoke-script behavior are compatibility surfaces.
- Do not revert, delete, or reformat unrelated user changes. This repository may have a dirty worktree.
- Do not normalize line endings or run broad mechanical rewrites unless the task is explicitly about formatting.
- Treat code, tests, smoke scripts, and release checklists as the source of truth. Planning documents are secondary references.

## 2. Repository Boundaries

Use the current layered architecture:

- `crates/opend-protocol`: shared protocol types only. Keep serialization stable and covered by golden/stability tests.
- `crates/opend-core`: runtime source of truth for agent loop, event emission, tool orchestration, permission integration, context use, and cancellation semantics.
- `crates/opend-app`: shared application wiring used by CLI and Desktop. Put duplicated CLI/Desktop runtime setup here when it has no terminal or Tauri dependency.
- `crates/opend-tools`: built-in local tools, path safety, command execution, diff/patch, plugin and MCP tool boundaries.
- `crates/opend-session`: local session, event, checkpoint, restore, undo, import/export behavior.
- `crates/opend-config`: config loading, merge, diagnostics, model profile config.
- `crates/opend-context`: project context discovery and rendering.
- `crates/opend-credentials`: credential resolution and redaction.
- `crates/opend-cli`: CLI parsing, terminal I/O, command handlers, human and JSON output.
- `crates/opend-desktop`: Tauri backend, command handlers, state, desktop event bridge, permissions UI bridge.
- `apps/desktop-ui`: React/Tauri UI only. It must call backend IPC for file mutation and command execution.

Do not move responsibilities across these boundaries without updating the relevant tests and architecture documentation.

## 3. Rust Rules

- Keep crate roots (`lib.rs`, `main.rs`) as thin entrypoints or re-export surfaces when possible.
- Avoid adding new crates unless shared ownership or dependency direction justifies it.
- Shared CLI/Desktop logic belongs in `opend-app` only if it has no direct terminal, Tauri, or UI dependency.
- `opend-core` must not depend on CLI, Desktop, or UI crates.
- `opend-protocol` must stay low-level and must not depend on runtime, config, session, or tool implementation crates.
- Keep unsafe code forbidden.
- Do not weaken path safety, permission checks, hash checks, checkpoint behavior, diff behavior, or secret redaction for convenience.
- Prefer explicit error types at crate boundaries. Convert to user-facing envelopes only at CLI/Desktop edges.
- If clippy flags existing code while adding `-D warnings`, prefer a small local fix. Use `#[allow(...)]` only when the lint is demonstrably inappropriate and keep the allow as narrow as possible.

## 4. Frontend Rules

- `apps/desktop-ui` is an application UI, not an execution authority. It must not directly write project files or execute commands.
- Keep React components organized by product area:
  - `components/sidebar`
  - `components/chat`
  - `components/topbar`
  - `components/inspector`
  - `components/common`
- Keep state transitions in the store/reducer or focused hooks. Do not scatter durable workflow state across unrelated components.
- Preserve visible text, accessibility labels, test selectors, and DOM semantics unless the task requires a UI behavior change.
- Split CSS by area, but preserve selector behavior during refactors. Do not redesign while doing structural cleanup.
- Avoid giant components. When a component grows past one responsibility, extract a child component or hook before adding more logic.

## 5. Testing and Verification

Run the narrowest relevant checks during development, then run the baseline before handoff when feasible:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
```

If a check fails, report whether it is caused by the current change or an existing baseline mismatch. Do not hide failed checks.

For protocol, CLI JSON, session, checkpoint, permission, file mutation, or credential changes, add or update focused tests. For UI structure changes, keep `runView`, store, and App tests aligned with the current UI contract.

## 6. Security and Data Safety

- Secrets must never appear in logs, debug output, runtime events, UI, test fixtures, snapshots, or error diagnostics.
- File writes must remain permission-aware, hash-aware, diff-aware, and checkpoint-aware.
- Commands must remain permission-aware, cancellable where applicable, and bounded by configured timeout/output limits.
- Path handling must reject traversal outside the project root unless a documented feature explicitly permits it.
- Plugin and MCP boundaries must validate manifests, entrypoints, tool names, and permissions before execution.

## 7. Change Discipline

Before editing:

- Identify the smallest ownership area that can satisfy the request.
- Check for existing helpers, tests, and conventions.
- Decide whether the change is behavior, structure, test, documentation, or build tooling.

While editing:

- Keep unrelated cleanup out of the patch.
- Avoid mixing feature work, refactors, test rewrites, generated files, and documentation migrations in one change.
- Do not add dependencies unless they remove substantial complexity and fit the existing stack.
- Keep comments sparse and useful. Do not narrate obvious code.

Before final response:

- Summarize changed areas.
- List checks run and their result.
- Call out remaining risks or failing baseline tests.
- Mention any intentionally deferred cleanup.

## 8. Documentation Rules

- Update `README.md`, `docs/`, or ADRs when changing architecture, release behavior, protocol shape, security policy, or workflow acceptance criteria.
- Keep root-level documents minimal. Long research, planning, or operational documents should live under `docs/` unless they are canonical project entrypoints.
- Generated files must be clearly justified. Do not commit regenerated schema or build artifacts unless the change requires them.

## 9. When to Stop and Ask

Ask for clarification before proceeding if:

- The requested change would alter a public compatibility surface.
- Multiple architecture directions are plausible and the repository does not indicate a clear precedent.
- A required cleanup would require deleting or rewriting user changes.
- The safest implementation depends on product intent that cannot be inferred from code or docs.

When in doubt, prefer a smaller compatible change and state the assumption.
