# OpenD Security Baseline

## Credential Storage

M21 uses `KeychainCredentialStore` as the first credential source for OpenAI-compatible providers.

Priority:

1. OS keychain through the Rust `keyring` backend.
2. Environment variables such as `OPEND_MODEL__API_KEY` or `OPENAI_API_KEY`.
3. Legacy config `model.api_key` / profile `api_key` fallback for compatibility.

CLI usage:

```powershell
opend credentials set openai-compatible <api-key>
opend credentials status openai-compatible
opend doctor
```

Platform fallback:

| Platform | Primary backend | Fallback |
|---|---|---|
| Windows | Windows Credential Manager | env/config if Credential Manager is unavailable |
| macOS | Keychain | env/config if Keychain access is denied |
| Linux | Secret Service / keyring backend | env/config if no desktop secret service is available |

Secrets are never printed by `doctor`; only `[REDACTED]` and the source are shown.

## Redaction

Runtime events, CLI log output, Desktop IPC events, Desktop log/crash output, tool logs, and command stdout/stderr pass through redaction before display or persistence.

The redactor masks common API key assignments, token/secret/password assignments, OpenAI-style `sk-*` keys, and PEM private keys. This is a safety baseline, not a replacement for avoiding secrets in prompts.

## Sensitive Paths

CLI agent runtime and Desktop file-save permissions use the shared protocol helpers:

- `is_sensitive_path`
- `path_escapes_project_root`
- `path_risk_reason`

Sensitive or escaping paths are classified as dangerous permission requests in both CLI and Desktop.

## Desktop CSP And Capability

`tauri.conf.json` uses a non-null CSP for production builds. The main window capability stays limited to runtime event listening/unlistening; file and command access still goes through OpenD IPC handlers and the shared permission gate rather than direct frontend filesystem or shell permissions.
