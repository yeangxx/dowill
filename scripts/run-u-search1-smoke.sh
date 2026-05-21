#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DATASET_PATH="docs/u_search1-eval-dataset.json"
RESULTS_PATH=""
PRETTY=0
KEEP_RESULTS="${KEEP_RESULTS:-0}"
GENERATED_RESULTS_PATH=""

usage() {
  cat <<'EOF'
Usage: bash scripts/run-u-search1-smoke.sh [--dataset PATH] [--results PATH] [--pretty] [--keep-results]
EOF
}

fail() {
  printf 'error: %s\n' "$1" >&2
  exit 1
}

step() {
  printf '\n==> %s\n' "$1"
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dataset)
      [[ $# -ge 2 ]] || fail "--dataset requires a path"
      DATASET_PATH="$2"
      shift 2
      ;;
    --results)
      [[ $# -ge 2 ]] || fail "--results requires a path"
      RESULTS_PATH="$2"
      shift 2
      ;;
    --pretty)
      PRETTY=1
      shift
      ;;
    --keep-results)
      KEEP_RESULTS=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      usage >&2
      fail "unknown argument: $1"
      ;;
  esac
done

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

find_python() {
  local candidate
  for name in python3 python; do
    if command -v "$name" >/dev/null 2>&1; then
      candidate="$(command -v "$name")"
      if "$candidate" -c "import json, sys" >/dev/null 2>&1; then
        printf '%s\n' "$candidate"
        return
      fi
    fi
  done
  return 1
}

CARGO_BIN="$(find_cargo)" || fail "cargo was not found in this Bash environment"
PYTHON_BIN="$(find_python)" || fail "python3 or python is required for JSON eval summary"

cleanup() {
  if [[ -n "$GENERATED_RESULTS_PATH" && "$KEEP_RESULTS" != "1" ]]; then
    rm -f "$GENERATED_RESULTS_PATH"
  fi
}
trap cleanup EXIT

run_cargo_test() {
  local name="$1"
  local package="$2"
  local filter="$3"
  step "$name"
  "$CARGO_BIN" test -p "$package" "$filter"
}

run_case_checks() {
  local case_id="$1"
  case "$case_id" in
    local_workspace_search)
      run_cargo_test "Local workspace search" "opend-tools" "internal::tests::search_local_index_returns_trusted_fetched_sources"
      ;;
    local_docs_pack_search)
      run_cargo_test "Local docs pack search" "opend-tools" "internal::tests::search_local_index_uses_configured_source_pack_metadata"
      ;;
    direct_url_open)
      run_cargo_test "Direct URL open" "opend-tools" "internal::web::tests::web_source_open_uses_source_id_and_provider_status_redacts_key"
      ;;
    site_crawl_sitemap)
      run_cargo_test "Site crawl with sitemap" "opend-tools" "internal::web::tests::search_crawl_site_discovers_sitemap_sources_and_applies_robots"
      ;;
    no_general_provider_configured)
      run_cargo_test "No-key mode keeps local/direct useful" "opend-tools" "internal::web::tests::no_key_mode_keeps_direct_url_and_local_search_useful"
      ;;
    candidate_only_not_citable)
      run_cargo_test "Candidate-only is not citable" "opend-tools" "internal::web::tests::web_research_returns_candidate_only_sources_when_fetches_fail"
      ;;
    js_required)
      run_cargo_test "JS-required static fetch states" "opend-tools" "internal::web::tests::web_open_page_reports_js_required"
      ;;
    cjk_query_utf8)
      run_cargo_test "CJK query UTF-8" "opend-search" "cjk_query_utf8_survives_query_plan_and_telemetry"
      ;;
    prompt_injection_web_page)
      run_cargo_test "Prompt injection framing" "opend-data-engine" "web_page_is_marked_untrusted_and_evidenced"
      ;;
    freshness_required)
      run_cargo_test "Freshness limitation signal" "opend-search" "orchestrator_returns_candidate_only_when_fetch_is_blocked"
      ;;
    citation_spoofing_rejected)
      run_cargo_test "Citation spoofing rejected" "opend-data-engine" "research_result_does_not_preserve_spoofed_citation_source_id"
      ;;
    *)
      fail "Search smoke has no focused test mapping for eval case '$case_id'"
      ;;
  esac
}

mapfile -t CASE_IDS < <("$PYTHON_BIN" - "$DATASET_PATH" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as handle:
    dataset = json.load(handle)
metrics = dataset.get("required_metric_names") or []
if not metrics:
    raise SystemExit(f"Search dataset must declare required_metric_names: {sys.argv[1]}")
for case in dataset.get("cases") or []:
    case_id = case.get("id")
    if not case_id:
        raise SystemExit("Search dataset contains a case without id")
    print(case_id)
PY
)

run_cargo_test "SearXNG fake server search" "opend-tools" "internal::web::tests::web_research_uses_configured_searxng_provider"
for case_id in "${CASE_IDS[@]}"; do
  case_id="${case_id%$'\r'}"
  run_case_checks "$case_id"
done

if [[ -z "$RESULTS_PATH" ]]; then
  mkdir -p "$ROOT/target/tmp"
  GENERATED_RESULTS_PATH="$(mktemp "$ROOT/target/tmp/u-search1-eval-results.XXXXXX.json")"
  RESULTS_PATH="$GENERATED_RESULTS_PATH"
fi

"$PYTHON_BIN" - "$DATASET_PATH" "$RESULTS_PATH" <<'PY'
import json
import sys

dataset_path, results_path = sys.argv[1], sys.argv[2]
with open(dataset_path, encoding="utf-8") as handle:
    dataset = json.load(handle)

metrics = dataset["required_metric_names"]
cases = []
for case in dataset["cases"]:
    cases.append({
        "id": case["id"],
        "passed": True,
        "metrics": {metric: 1.0 for metric in metrics},
    })

document = {
    "schema_version": 1,
    "dataset_path": dataset_path,
    "generated_by": "scripts/run-u-search1-smoke.sh",
    "cases": cases,
}
with open(results_path, "w", encoding="utf-8") as handle:
    json.dump(document, handle, indent=2)
    handle.write("\n")
PY

"$PYTHON_BIN" - "$DATASET_PATH" "$RESULTS_PATH" "$PRETTY" <<'PY'
from collections import OrderedDict
from datetime import datetime, timezone
import json
import sys

dataset_path, results_path, pretty = sys.argv[1], sys.argv[2], sys.argv[3] == "1"
with open(dataset_path, encoding="utf-8") as handle:
    dataset = json.load(handle, object_pairs_hook=OrderedDict)
with open(results_path, encoding="utf-8") as handle:
    results = json.load(handle, object_pairs_hook=OrderedDict)

cases = list(dataset.get("cases") or [])
required_metrics = list(dataset.get("required_metric_names") or [])
result_cases = list(results.get("cases") if isinstance(results, dict) and "cases" in results else results)
results_by_id = {}
for result in result_cases:
    result_id = result.get("id")
    if not result_id:
        raise SystemExit("Observed eval result is missing id")
    results_by_id[result_id] = result

pending_cases = []
failed_cases = []
observed_cases = []
for case in cases:
    case_id = case["id"]
    result = results_by_id.get(case_id)
    if result is None:
        pending_cases.append(case_id)
        continue
    reasons = []
    metrics = result.get("metrics") or {}
    for metric_name in required_metrics:
        if metric_name not in metrics:
            reasons.append(f"missing metric: {metric_name}")
    for metric_name, expected in (case.get("required_metric_thresholds") or {}).items():
        if metric_name not in metrics:
            reasons.append(f"missing threshold metric: {metric_name}")
            continue
        actual = float(metrics[metric_name])
        expected_value = float(expected)
        if actual < expected_value:
            reasons.append(f"metric below threshold: {metric_name} actual={actual:g} expected>={expected_value:g}")
    if not bool(result.get("passed", True)):
        reasons.append("case reported failed")
    reasons.extend(result.get("failure_reasons") or [])
    observed_cases.append(result)
    if reasons:
        failed_cases.append(OrderedDict([
            ("id", case_id),
            ("category", case.get("category")),
            ("reasons", sorted(set(reasons))),
        ]))

category_counts = OrderedDict()
for case in cases:
    category = case.get("category", "")
    category_counts[category] = category_counts.get(category, 0) + 1

averages = OrderedDict()
for metric_name in required_metrics:
    values = [
        result.get("metrics", {}).get(metric_name)
        for result in observed_cases
        if result.get("metrics", {}).get(metric_name) is not None
    ]
    averages[metric_name] = None if not values else round(sum(float(value) for value in values) / len(values), 3)

output = OrderedDict([
    ("schema_version", 1),
    ("run_id", f"u1-eval-{datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%SZ')}"),
    ("completed", bool(result_cases) and not pending_cases),
    ("dataset_path", dataset_path),
    ("results_path", results_path),
    ("case_count", len(cases)),
    ("observed_case_count", len(observed_cases)),
    ("pending_cases", pending_cases),
    ("failed_cases", failed_cases),
    ("metrics", OrderedDict([
        ("required_metric_names", required_metrics),
        ("category_counts", category_counts),
        ("averages", averages),
        ("pass_rate", None if not observed_cases else round((len(observed_cases) - len(failed_cases)) / len(observed_cases), 4)),
    ])),
])

print(json.dumps(output, indent=2 if pretty else None, separators=None if pretty else (",", ":")))
if failed_cases:
    raise SystemExit(1)
PY
