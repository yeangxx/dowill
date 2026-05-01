# OpenD / doWill

`doWill` is the Rust rewrite workspace for OpenD, a local-first coding agent with a shared Rust runtime, Rust CLI, Tauri desktop backend, and React/TypeScript desktop UI.

## Current Execution Entry

The implementation source of truth is the code, tests, smoke scripts, and release checklist in this workspace.

- [Release checklist](docs/release-checklist.md)
- [Desktop smoke checklist](docs/desktop-smoke-checklist.zh-CN.md)
- [Development plan](DEVELOPMENT_PLAN.zh-CN.md)
- [Deep research report](deep-research-report.md)

## Stack

```text
Rust Core Runtime
Rust CLI
Tauri Desktop Backend
React + TypeScript Desktop UI
Future local plugin / MCP extension boundary
Future Rust or Go cloud boundary
```

The old Python OpenD implementation is only a behavior and migration reference. New development should happen directly in this workspace.

## Repository Layout

```text
crates/
  opend-protocol      Shared event, tool, permission, session, error, plugin/MCP types
  opend-core          Agent runtime, event emission, tool orchestration, permission integration
  opend-model         OpenAI-compatible model provider
  opend-tools         Built-in local tools, patch/diff, command execution, MCP boundary
  opend-session       Local sessions, events, checkpoints, restore, undo, bundles
  opend-config        Global/project/env configuration and diagnostics
  opend-context       OPEND.md, project map, compact runtime context
  opend-credentials   Credential resolution and redaction
  opend-cli           CLI entry point and product commands
  opend-desktop       Tauri backend and desktop IPC
apps/
  desktop-ui          React + Vite desktop UI
scripts/
  build-release.*     Release build scripts
  smoke-cli.*         CLI smoke verification scripts
docs/
  adr/                Architecture decision records
  *.md                v1 planning, release, security, and smoke documentation
```

## Verification

Run the baseline checks before and after changes:

```powershell
cargo test --workspace
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
```

CLI smoke also verifies machine-readable output for non-interactive commands. Use `--json` when CI or automation needs stable structured data:

```powershell
target\debug\opend.exe --json --project . doctor
target\debug\opend.exe --json --project . sessions --limit 20
target\debug\opend.exe --json --project . credentials status openai-compatible
```

For Bash environments:

```bash
bash scripts/smoke-cli.sh
```

For a lightweight release check without building the desktop bundle:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-release.ps1 -SkipInstall -SkipDesktop
```

## Development Rules

- Keep `opend-core` as the runtime source of truth.
- CLI and Desktop must reuse the same core, tools, session, permission, and config semantics.
- Desktop UI must not directly write project files or execute commands.
- File mutations must stay hash-, diff-, checkpoint-, and permission-aware.
- Secrets must not appear in debug output, logs, events, UI, or test fixtures.
- Update the v1 plan or the relevant ADR when changing architecture, release behavior, protocol shape, security policy, or workflow acceptance criteria.
