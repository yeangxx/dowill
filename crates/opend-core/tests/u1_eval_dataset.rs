use serde::Deserialize;
use std::collections::BTreeSet;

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
