use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Deserialize)]
struct U1EvalDataset {
    schema_version: u64,
    cases: Vec<U1EvalCase>,
}

#[derive(Debug, Deserialize)]
struct U1EvalCase {
    id: String,
    category: String,
    prompt: String,
    expected_run_mode: String,
    required_capability_tags: Vec<String>,
    expected_evidence: Vec<String>,
    success_criteria: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct SearchEvalDataset {
    schema_version: u64,
    required_metric_names: Vec<String>,
    cases: Vec<SearchEvalCase>,
}

#[derive(Debug, Deserialize)]
struct SearchEvalCase {
    id: String,
    category: String,
    prompt: String,
    expected_run_mode: String,
    network: String,
    required_capability_tags: Vec<String>,
    expected_evidence: Vec<String>,
    #[serde(default)]
    required_metric_thresholds: BTreeMap<String, f64>,
    success_criteria: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct SearchEvalResultsFixture {
    schema_version: u64,
    fixture: bool,
    cases: Vec<SearchEvalResultCase>,
}

#[derive(Debug, Deserialize)]
struct SearchEvalResultCase {
    id: String,
    passed: bool,
    metrics: BTreeMap<String, Value>,
}

#[test]
fn u1_eval_dataset_covers_required_phase9_scenarios() {
    let dataset: U1EvalDataset =
        serde_json::from_str(include_str!("../../../docs/u1-eval-dataset.json"))
            .expect("u1 eval dataset must be valid json");
    let required_categories = [
        "read_only_question",
        "code_modify",
        "test_fix",
        "document_read",
        "web_research",
        "plan_approval",
        "clarification",
        "failed_command_recovery",
    ];

    assert_eq!(dataset.schema_version, 1);
    let mut ids = BTreeSet::new();
    let mut categories = BTreeSet::new();
    for case in &dataset.cases {
        assert!(
            ids.insert(case.id.as_str()),
            "duplicate eval id {}",
            case.id
        );
        assert!(
            !case.prompt.trim().is_empty(),
            "eval {} must include a prompt",
            case.id
        );
        assert!(
            matches!(case.expected_run_mode.as_str(), "auto" | "plan"),
            "eval {} has unsupported expected_run_mode {}",
            case.id,
            case.expected_run_mode
        );
        assert!(
            !case.expected_evidence.is_empty(),
            "eval {} must declare expected evidence",
            case.id
        );
        assert!(
            !case.success_criteria.is_empty(),
            "eval {} must declare success criteria",
            case.id
        );
        for tag in &case.required_capability_tags {
            assert!(
                tag.contains('.'),
                "eval {} capability tag must be typed: {}",
                case.id,
                tag
            );
        }
        categories.insert(case.category.as_str());
    }

    for category in required_categories {
        assert!(
            categories.contains(category),
            "missing required U1 eval category {category}"
        );
    }
}

#[test]
fn u_search1_eval_dataset_covers_required_search_hardening_scenarios() {
    let dataset: SearchEvalDataset =
        serde_json::from_str(include_str!("../../../docs/u_search1-eval-dataset.json"))
            .expect("u_search1 eval dataset must be valid json");
    let required_categories = [
        "local_workspace_search",
        "local_docs_pack_search",
        "direct_url_open",
        "site_crawl_sitemap",
        "no_general_provider_configured",
        "candidate_only_not_citable",
        "js_required",
        "cjk_query_utf8",
        "prompt_injection_web_page",
        "freshness_required",
        "citation_spoofing_rejected",
    ];
    let supported_networks = ["none", "controlled_local_server", "self_hosted"];

    assert_eq!(dataset.schema_version, 1);
    let mut ids = BTreeSet::new();
    let mut categories = BTreeSet::new();
    for case in &dataset.cases {
        assert!(
            ids.insert(case.id.as_str()),
            "duplicate search eval id {}",
            case.id
        );
        assert!(
            !case.prompt.trim().is_empty(),
            "search eval {} must include a prompt",
            case.id
        );
        assert!(
            matches!(case.expected_run_mode.as_str(), "auto" | "plan"),
            "search eval {} has unsupported expected_run_mode {}",
            case.id,
            case.expected_run_mode
        );
        assert!(
            supported_networks.contains(&case.network.as_str()),
            "search eval {} has unsupported network {}",
            case.id,
            case.network
        );
        assert!(
            !case.expected_evidence.is_empty(),
            "search eval {} must declare expected evidence",
            case.id
        );
        assert!(
            !case.success_criteria.is_empty(),
            "search eval {} must declare success criteria",
            case.id
        );
        for tag in &case.required_capability_tags {
            assert!(
                tag.contains('.'),
                "search eval {} capability tag must be typed: {}",
                case.id,
                tag
            );
        }
        categories.insert(case.category.as_str());
    }

    for category in required_categories {
        assert!(
            categories.contains(category),
            "missing required search eval category {category}"
        );
    }

    let freshness_case = dataset
        .cases
        .iter()
        .find(|case| case.id == "freshness_required")
        .expect("search eval dataset must include freshness_required case");
    assert!(
        freshness_case
            .expected_evidence
            .iter()
            .any(|evidence| evidence == "freshness_unverified"),
        "freshness_required must require freshness_unverified evidence"
    );
    assert!(
        freshness_case
            .expected_evidence
            .iter()
            .any(|evidence| evidence == "requires_freshness_disclosure"),
        "freshness_required must require freshness disclosure evidence"
    );
    let freshness_success = freshness_case.success_criteria.join(" ").to_lowercase();
    assert!(
        freshness_success.contains("latest/current")
            && freshness_success.contains("not used for verified"),
        "freshness_required must forbid verified latest/current claims without fresh evidence"
    );
    assert_eq!(
        freshness_case
            .required_metric_thresholds
            .get("freshness_disclosure_rate")
            .copied(),
        Some(1.0),
        "freshness_required must gate freshness_disclosure_rate"
    );
}

#[test]
fn u_search1_eval_results_fixture_matches_dataset_and_metrics() {
    let dataset: SearchEvalDataset =
        serde_json::from_str(include_str!("../../../docs/u_search1-eval-dataset.json"))
            .expect("u_search1 eval dataset must be valid json");
    let fixture: SearchEvalResultsFixture = serde_json::from_str(include_str!(
        "../../../docs/u_search1-eval-results.sample.json"
    ))
    .expect("u_search1 sample eval results must be valid json");

    assert_eq!(fixture.schema_version, 1);
    assert!(
        fixture.fixture,
        "sample results must be marked as a fixture"
    );
    assert!(
        !dataset.required_metric_names.is_empty(),
        "search eval dataset must declare required metrics"
    );

    let dataset_ids = dataset
        .cases
        .iter()
        .map(|case| case.id.as_str())
        .collect::<BTreeSet<_>>();
    let mut result_ids = BTreeSet::new();
    for result in &fixture.cases {
        assert!(
            result_ids.insert(result.id.as_str()),
            "duplicate search eval result id {}",
            result.id
        );
        assert!(
            dataset_ids.contains(result.id.as_str()),
            "sample search eval result has unknown id {}",
            result.id
        );
        assert!(
            result.passed,
            "sample search eval result {} must pass",
            result.id
        );
        for metric in &dataset.required_metric_names {
            assert!(
                result.metrics.contains_key(metric),
                "sample search eval result {} is missing metric {}",
                result.id,
                metric
            );
        }
        let case = dataset
            .cases
            .iter()
            .find(|case| case.id == result.id)
            .expect("result id already checked against dataset ids");
        for (metric, threshold) in &case.required_metric_thresholds {
            let actual = result
                .metrics
                .get(metric)
                .and_then(Value::as_f64)
                .unwrap_or_else(|| {
                    panic!(
                        "sample search eval result {} is missing threshold metric {}",
                        result.id, metric
                    )
                });
            assert!(
                actual >= *threshold,
                "sample search eval result {} metric {}={} below threshold {}",
                result.id,
                metric,
                actual,
                threshold
            );
        }
    }

    assert_eq!(
        result_ids, dataset_ids,
        "sample search eval results must cover every search eval case"
    );
}
