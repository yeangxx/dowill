#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RUST_TOOLCHAIN="${RUST_TOOLCHAIN:-}"
KEEP_TEMP="${KEEP_TEMP:-0}"

step() {
  printf '\n==> %s\n' "$1"
}

fail() {
  printf 'error: %s\n' "$1" >&2
  exit 1
}

assert_contains() {
  local text="$1"
  local expected="$2"
  local context="$3"
  if [[ "$text" != *"$expected"* ]]; then
    printf "Expected '%s' in %s. Output:\n%s\n" "$expected" "$context" "$text" >&2
    exit 1
  fi
}

cd "$ROOT"

find_cargo() {
  if command -v cargo >/dev/null 2>&1; then
    command -v cargo
    return
  fi
  if command -v cargo.exe >/dev/null 2>&1; then
    command -v cargo.exe
    return
  fi
  local windows_cargo="/mnt/c/Users/$(whoami)/.cargo/bin/cargo.exe"
  if [[ -x "$windows_cargo" ]]; then
    printf '%s\n' "$windows_cargo"
    return
  fi
  return 1
}

CARGO_BIN="$(find_cargo)" || fail "cargo was not found in this Bash environment"

step "Build CLI debug binary"
if [[ -n "$RUST_TOOLCHAIN" ]]; then
  "$CARGO_BIN" "+${RUST_TOOLCHAIN}" build -p opend-cli
else
  "$CARGO_BIN" build -p opend-cli
fi

OPEND="$ROOT/target/debug/opend"
if [[ -x "$ROOT/target/debug/opend.exe" ]]; then
  OPEND="$ROOT/target/debug/opend.exe"
fi
[[ -x "$OPEND" ]] || fail "opend debug binary not found under target/debug"

mkdir -p "$ROOT/target/tmp"
TEMP_ROOT="$(mktemp -d "$ROOT/target/tmp/opend-cli-smoke.XXXXXX")"
TEMP_HOME="$TEMP_ROOT/home"
PROJECT="$TEMP_ROOT/project"
BUNDLE="$TEMP_ROOT/session.json"
mkdir -p "$TEMP_HOME" "$PROJECT"

cleanup() {
  if [[ "$KEEP_TEMP" != "1" ]]; then
    rm -rf "$TEMP_ROOT"
  else
    printf 'Temp root kept: %s\n' "$TEMP_ROOT"
  fi
}
trap cleanup EXIT

OLD_HOME="${HOME:-}"
OLD_USERPROFILE="${USERPROFILE:-}"
OLD_OPENAI_API_KEY="${OPENAI_API_KEY:-}"
OLD_OPEND_MODEL_API_KEY="${OPEND_MODEL__API_KEY:-}"
export HOME="$TEMP_HOME"
export USERPROFILE="$TEMP_HOME"
unset OPENAI_API_KEY
unset OPEND_MODEL__API_KEY

PROJECT_ARG="$PROJECT"
TEMP_HOME_ARG="$TEMP_HOME"
BUNDLE_ARG="$BUNDLE"
if [[ "$OPEND" == *.exe && "$(command -v wslpath || true)" != "" ]]; then
  PROJECT_ARG="$(wslpath -w "$PROJECT")"
  TEMP_HOME_ARG="$(wslpath -w "$TEMP_HOME")"
  BUNDLE_ARG="$(wslpath -w "$BUNDLE")"
  export HOME="$TEMP_HOME_ARG"
  export USERPROFILE="$TEMP_HOME_ARG"
fi

mkdir -p "$PROJECT/.opend"
cat > "$PROJECT/.opend/config.yaml" <<EOF
model:
  active_model: gpt-4o
session:
  save_dir: '$TEMP_HOME_ARG/.opend/sessions'
EOF

run_opend() {
  "$OPEND" "$@"
}

step "Version command"
output="$(run_opend --project "$PROJECT_ARG" version)"
assert_contains "$output" "opend" "version"

step "Doctor without credentials"
output="$(run_opend --project "$PROJECT_ARG" doctor)"
assert_contains "$output" "session_store=ok" "doctor"
assert_contains "$output" "credential.openai-responses=" "doctor"
output="$(run_opend --json --project "$PROJECT_ARG" doctor)"
assert_contains "$output" '"session"' "doctor --json"
assert_contains "$output" '"status": "ok"' "doctor --json"
assert_contains "$output" '"model"' "doctor --json"

step "Config get"
output="$(run_opend --project "$PROJECT_ARG" config get model.active_model)"
assert_contains "$output" "model.active_model=" "config get"

step "Credential status"
output="$(run_opend --project "$PROJECT_ARG" credentials status openai-compatible)"
assert_contains "$output" "credential.openai-compatible=" "credentials status"
output="$(run_opend --json --project "$PROJECT_ARG" credentials status openai-compatible)"
assert_contains "$output" '"provider": "openai-compatible"' "credentials status --json"

step "Error taxonomy"
output="$(run_opend --project "$PROJECT_ARG" errors explain --text "agent run timed out after 30 seconds")"
assert_contains "$output" "category=timeout" "errors explain timeout"
assert_contains "$output" "taxonomy=timeout" "errors explain timeout taxonomy"
output="$(run_opend --json --project "$PROJECT_ARG" errors explain --text "model request was cancelled by the runtime")"
assert_contains "$output" '"category": "cancellation"' "errors explain cancellation --json"
assert_contains "$output" '"taxonomy": "cancellation"' "errors explain cancellation taxonomy --json"

step "Plan lifecycle"
session_id="smoke-plan-session"
json_project_path="${PROJECT_ARG//\\/\\\\}"
cat > "$BUNDLE" <<EOF
{
  "schema_version": 1,
  "session": {
    "id": "$session_id",
    "created_at": "2026-01-01T00:00:00Z",
    "updated_at": "2026-01-01T00:00:00Z",
    "project_path": "$json_project_path",
    "messages": [],
    "usage": {
      "prompt_tokens": 0,
      "completion_tokens": 0,
      "total_tokens": 0
    },
    "model_name": "gpt-test",
    "cost_usd": 0.0,
    "plan": {
      "id": "smoke-plan",
      "run_id": "smoke-run",
      "mode": "plan",
      "status": "awaiting_approval",
      "goal": "smoke goal",
      "steps": [
        {
          "id": 1,
          "step_id": "step-1",
          "title": "Smoke step",
          "status": "pending",
          "kind": "verify",
          "risk": "low",
          "checkpoint_policy": "not_needed"
        }
      ],
      "approval_required": true,
      "requires_reapproval": true,
      "revision": 1,
      "updated_at": "2026-01-01T00:00:00Z"
    },
    "active_run_id": "smoke-run",
    "runs": [
      {
        "id": "smoke-run",
        "session_id": "$session_id",
        "mode": "plan",
        "status": "awaiting_plan_approval",
        "source": "runtime",
        "active_plan_id": "smoke-plan",
        "created_at": "2026-01-01T00:00:00Z",
        "updated_at": "2026-01-01T00:00:00Z"
      }
    ],
    "runtime_state": null
  },
  "checkpoints": [],
  "events": []
}
EOF
output="$(run_opend --project "$PROJECT_ARG" import-session --input "$BUNDLE_ARG")"
assert_contains "$output" "$session_id" "import-session plan fixture"

output="$(run_opend --project "$PROJECT_ARG" plan show --session "$session_id")"
assert_contains "$output" "goal=smoke goal" "plan show"

output="$(run_opend --json --project "$PROJECT_ARG" plan show --session "$session_id")"
plan_id="$(printf '%s\n' "$output" | sed -n 's/.*"id": "\([^"]*\)".*/\1/p' | head -n 1)"
revision="$(printf '%s\n' "$output" | sed -n 's/.*"revision": \([0-9][0-9]*\).*/\1/p' | head -n 1)"
[[ -n "$plan_id" ]] || fail "plan show --json did not include plan.id"
[[ -n "$revision" ]] || fail "plan show --json did not include plan.revision"
assert_contains "$output" '"run_id": "' "plan show --json"

output="$(run_opend --project "$PROJECT_ARG" plan approve --session "$session_id" --plan-id "$plan_id" --revision "$revision")"
assert_contains "$output" "goal=smoke goal" "plan approve"

output="$(run_opend --json --project "$PROJECT_ARG" plan show --session "$session_id")"
assert_contains "$output" '"status": "approved"' "plan approve"
assert_contains "$output" '"approved_by_user": true' "plan approve"

output="$(run_opend --project "$PROJECT_ARG" plan cancel --session "$session_id" --run-id smoke-run --plan-id "$plan_id" --revision "$revision" --reason "smoke complete")"
assert_contains "$output" "goal=smoke goal" "plan cancel"

step "Sessions list"
output="$(run_opend --project "$PROJECT_ARG" sessions --limit 5)"
[[ -n "$output" ]] || true
output="$(run_opend --json --project "$PROJECT_ARG" sessions --limit 5)"
assert_contains "$output" '"sessions"' "sessions --json"

step "Checkpoint and history"
output="$(run_opend --project "$PROJECT_ARG" checkpoint --session "$session_id" --label smoke)"
[[ -n "$output" ]] || fail "checkpoint did not print an id"

output="$(run_opend --project "$PROJECT_ARG" history --session "$session_id" --events 5)"
assert_contains "$output" "checkpoints=" "history"

step "Logs include task run event log"
output="$(run_opend --project "$PROJECT_ARG" logs --session "$session_id" --tail 5)"
assert_contains "$output" "task_run_cancelled" "logs"

step "Session bundle export/import"
output="$(run_opend --project "$PROJECT_ARG" export-session --session "$session_id" --output "$BUNDLE_ARG")"
assert_contains "$output" "exported session" "export-session"
[[ -f "$BUNDLE" ]] || fail "session bundle was not written: $BUNDLE"

output="$(run_opend --project "$PROJECT_ARG" import-session --input "$BUNDLE_ARG" --overwrite)"
assert_contains "$output" "imported session" "import-session"

export HOME="$OLD_HOME"
export USERPROFILE="$OLD_USERPROFILE"
export OPENAI_API_KEY="$OLD_OPENAI_API_KEY"
export OPEND_MODEL__API_KEY="$OLD_OPEND_MODEL_API_KEY"

printf '\nCLI smoke passed\n'
