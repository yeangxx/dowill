# U1 Release Checklist

Use this checklist before tagging or handing off a U1 release candidate. Record
the command output, OS, date, commit, and any known baseline failures.

## Required Baseline

Run the full gate through the stable script entrypoint:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\release-gate.ps1
```

The script writes per-check logs and a JSON summary under
`target\release-gate\<run-id>\`. For targeted local verification, use
`-List` to inspect available check ids and `-Only <id>` to run one or more
checks.

Equivalent explicit commands:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\run-trace-replay.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\run-u1-eval.ps1 -Pretty
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\run-u1-eval.ps1 -DatasetPath docs\u_search1-eval-dataset.json -Pretty
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\run-u1-eval.ps1 -DatasetPath docs\u_search1-eval-dataset.json -ResultsPath docs\u_search1-eval-results.sample.json -Pretty
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\run-u-search1-smoke.ps1 -Pretty
```

On Unix runners, run:

```bash
bash scripts/smoke-cli.sh
bash scripts/run-u-search1-smoke.sh --pretty
```

## Evidence To Record

- Protocol compatibility: `cargo test -p opend-protocol`.
- Runtime control: focused `opend-core` runtime tests plus workspace tests.
- CLI/Desktop parity: plan action tests, desktop check, and CLI smoke.
- Desktop event stream: focused desktop runtime/file tests that assert
  `checkpoint_created`, `engine_call_finished`, and file-change artifact events.
- Frontend projection: runtime projection tests and desktop UI build.
- Capability safety: generated tool, plugin, MCP, and capability tests.
- Worker graph: protocol/session compatibility, core orchestration worker
  guardrails, and UI worker projection tests. On Windows developer machines,
  record when focused orchestration tests require `RUST_MIN_STACK=16777216`.
- Error taxonomy: `opend errors explain` smoke output for timeout and cancellation.
- Trace replay: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\run-trace-replay.ps1`.
- Eval dataset: `cargo test -p opend-core u1_eval_dataset`.
- Eval runner JSON: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\run-u1-eval.ps1 -Pretty`.
- Search eval runner JSON: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\run-u1-eval.ps1 -DatasetPath docs\u_search1-eval-dataset.json -Pretty`.
- Search eval fixture validation: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\run-u1-eval.ps1 -DatasetPath docs\u_search1-eval-dataset.json -ResultsPath docs\u_search1-eval-results.sample.json -Pretty`.
- Search eval thresholds: record any `required_metric_thresholds` failures,
  especially `freshness_required` freshness disclosure and citation blocking.
- Search smoke eval: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\run-u-search1-smoke.ps1 -Pretty`.

## Release Gates

- No secret appears in logs, snapshots, artifacts, UI fixtures, or test output.
- Any failed baseline command is classified as pre-existing or release-blocking.
- Public protocol or config changes have compatibility tests.
- File mutation paths remain hash-aware, diff-aware, and checkpoint-aware.
- Command execution remains permission-aware, cancellable, timeout-bound, and cwd-bound.
- Dynamic tools, plugins, and MCP tools remain disabled unless explicitly validated and allowed.
- Worker graph DTOs remain projections only; worker output cannot bypass parent
  runtime permission, checkpoint, redaction, or mutation apply paths.
- Search eval case-level thresholds pass; current/latest answers must disclose
  `freshness_unverified` before making recency claims.
