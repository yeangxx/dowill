# OpenD

OpenD is a Codex-style local coding agent runtime with a Rust CLI and a Tauri desktop app. The UI keeps the current desktop-compatible styling while the execution authority stays in the Rust backend.

## Repository Layout

- `crates/opend-cli`: command-line entrypoint.
- `crates/opend-desktop`: Tauri backend and IPC commands.
- `apps/desktop-ui`: React desktop frontend.
- `crates/opend-core`, `crates/opend-code-engine`, `crates/opend-file-engine`, `crates/opend-tools`, `crates/opend-session`, `crates/opend-config`: shared runtime, code task engine, file authority, tool engine, sessions, and config.

## Engine Protocol

OpenD uses engine protocol v2 for runtime actions. Engines exchange structured
`EngineCall -> EngineResult` values, session logs store v2
`engine_call_started/engine_call_delta/engine_call_finished` events, and CLI
`--json`/Desktop debug views expose the structured result. Normal user-facing
answers are synthesized from bounded, redacted observations rather than raw
engine JSON. See [docs/Engines.md](docs/Engines.md).

Model calls go through the `opend-model` Model I/O Gateway. The gateway adapts
provider request/response formats and streaming events, while tool execution,
permissions, checkpoints, and engine evidence stay in the runtime/engine path.

## Requirements

- Rust 1.79 or newer.
- Node.js and npm for the desktop UI.
- On Windows PowerShell, use `npm.cmd` if the local execution policy blocks `npm.ps1`.

## Configure A Model

Global config is read from `%USERPROFILE%\.opend\config.yaml` on Windows or `$HOME/.opend/config.yaml` on Unix. Project config is read from `.opend/config.yaml` and overrides global config.

Minimal example:

```yaml
model:
  default: gpt-4o
  active_profile: openai
  profiles:
    openai:
      default: gpt-4o
      api_base: https://api.openai.com/v1
permissions:
  mode: ask
```

Provide the credential through the platform keychain, `OPENAI_API_KEY`, `OPEND_MODEL__API_KEY`, or `model.api_key` in config. Do not commit real keys.

## Run The CLI

```powershell
cargo run -p opend-cli -- --help
cargo run -p opend-cli -- doctor
cargo run -p opend-cli -- run "inspect this project" --permission ask
cargo run -p opend-cli -- run "review these files" --attach README.md --attach assets/screenshot.png
```

In interactive mode, use `/attach <path>` to queue files for the next message,
`/attachments` to list pending files, and `/clear-attachments` to discard them.
Attached text files and PNG/JPEG/GIF/WebP images are included in model requests;
other file types are stored with the session and sent as metadata.

Build the CLI binary:

```powershell
cargo build -p opend-cli
.\target\debug\opend.exe doctor
```

## Run The Desktop App

Install UI dependencies once:

```powershell
npm.cmd install --prefix apps/desktop-ui
```

Start Tauri in development mode:

```powershell
cd crates/opend-desktop
..\..\apps\desktop-ui\node_modules\.bin\tauri.cmd dev
```

The Tauri config starts the frontend dev server on `http://127.0.0.1:1420`.

## Verification

Use the narrow checks while developing, then run the full baseline before release:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opend-desktop
node apps/desktop-ui/node_modules/typescript/bin/tsc --noEmit -p apps/desktop-ui/tsconfig.json
npm.cmd run test --prefix apps/desktop-ui
npm.cmd run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
```
