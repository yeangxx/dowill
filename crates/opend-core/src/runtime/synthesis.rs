use opend_credentials::redact_text;
use opend_protocol::{
    AcceptanceCriterion, FinalResultContract, PlanId, RunDiagnostics, RunId, VerificationResult,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

const FINAL_SUMMARY_LIMIT_CHARS: usize = 1_200;
const MAX_FINAL_EVIDENCE_IDS: usize = 64;
const FRESHNESS_DISCLOSURE_CRITERION_ID: &str = "web_freshness_limitation_disclosed";

pub(crate) struct ResultSynthesisInput<'a> {
    pub(crate) run_id: &'a RunId,
    pub(crate) plan_id: Option<&'a PlanId>,
    pub(crate) task: Option<&'a crate::TaskCompilation>,
    pub(crate) status: &'a str,
    pub(crate) final_answer: Option<&'a str>,
    pub(crate) evidence_packet_ids: &'a [String],
    pub(crate) verifications: &'a [VerificationResult],
    pub(crate) finish_reason: Option<&'a str>,
}

pub(crate) fn synthesize_final_result(input: ResultSynthesisInput<'_>) -> FinalResultContract {
    let evidence_packet_ids = bounded_evidence_packet_ids(input.evidence_packet_ids);
    let acceptance_criteria = acceptance_criteria(input.task, input.verifications);
    let verification =
        final_result_verification(&acceptance_criteria, &evidence_packet_ids, &input);
    let status = final_contract_status(input.status, &verification);
    FinalResultContract {
        run_id: input.run_id.clone(),
        plan_id: input.plan_id.cloned(),
        status,
        summary: bounded_summary(input.final_answer.unwrap_or_default()),
        evidence_packet_ids,
        acceptance_criteria,
        verification: Some(verification),
        diagnostics: json!({
            "stage": "result_synthesis",
            "finish_reason": input.finish_reason,
            "source": "runtime_minimal",
            "evidence_packet_count": input.evidence_packet_ids.len(),
            "evidence_packet_refs_truncated": input.evidence_packet_ids.len() > MAX_FINAL_EVIDENCE_IDS,
        }),
    }
}

fn final_contract_status(input_status: &str, verification: &VerificationResult) -> String {
    if input_status == "completed" && verification.status != "passed" {
        "failed".to_owned()
    } else {
        input_status.to_owned()
    }
}

pub(crate) fn final_result_diagnostics(contract: &FinalResultContract) -> RunDiagnostics {
    let mut reasons = Vec::new();
    reasons.push("synthesis:runtime_minimal".to_owned());
    if let Some(verification) = &contract.verification {
        reasons.push(format!("verification:{}", verification.status));
        if !verification.unmet_criteria.is_empty() {
            reasons.push(format!(
                "unmet_criteria:{}",
                verification.unmet_criteria.join(",")
            ));
        }
        if let Some(freshness_disclosure) = verification.diagnostics.get("freshness_disclosure") {
            if freshness_disclosure
                .get("required")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                reasons.push("freshness_disclosure_required".to_owned());
                if freshness_disclosure
                    .get("satisfied")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    reasons.push("freshness_disclosure_satisfied".to_owned());
                } else {
                    reasons.push("freshness_disclosure_unmet".to_owned());
                }
            }
        }
    }
    if !contract.acceptance_criteria.is_empty() {
        reasons.push(format!(
            "acceptance_criteria:{}",
            contract.acceptance_criteria.len()
        ));
    }
    if contract
        .diagnostics
        .get("evidence_packet_refs_truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        reasons.push("evidence_packet_refs_truncated".to_owned());
    }

    RunDiagnostics {
        stage: Some("result_synthesis".to_owned()),
        status: Some(contract.status.clone()),
        final_outcome: Some(contract.status.clone()),
        recoverable: Some(contract.status == "blocked"),
        evidence_count: Some(contract.evidence_packet_ids.len() as u64),
        evidence_refs: contract.evidence_packet_ids.clone(),
        reasons,
        ..RunDiagnostics::default()
    }
}

fn bounded_evidence_packet_ids(ids: &[String]) -> Vec<String> {
    let mut output = Vec::new();
    for id in ids.iter().filter(|id| !id.trim().is_empty()) {
        if !output.iter().any(|existing| existing == id) {
            output.push(id.clone());
        }
        if output.len() >= MAX_FINAL_EVIDENCE_IDS {
            break;
        }
    }
    output
}

fn acceptance_criteria(
    task: Option<&crate::TaskCompilation>,
    verifications: &[VerificationResult],
) -> Vec<AcceptanceCriterion> {
    let mut output = task.map(run_level_acceptance_criteria).unwrap_or_default();
    let mut seen = output
        .iter()
        .map(|criterion| criterion.id.clone())
        .collect::<BTreeSet<_>>();
    for verification in verifications {
        let tool_criteria: Vec<AcceptanceCriterion> = verification
            .diagnostics
            .get("criteria")
            .cloned()
            .and_then(|criteria| serde_json::from_value(criteria).ok())
            .unwrap_or_default();
        for criterion in tool_criteria {
            if seen.insert(criterion.id.clone()) {
                output.push(criterion);
            }
        }
    }
    output
}

fn run_level_acceptance_criteria(task: &crate::TaskCompilation) -> Vec<AcceptanceCriterion> {
    let mut criteria = vec![
        AcceptanceCriterion {
            id: "run_final_response_present".to_owned(),
            description: "Final response was produced for the run.".to_owned(),
            required: true,
            evidence_kinds: vec!["final_response".to_owned()],
            verification: opend_protocol::AcceptanceVerification::Evidence,
        },
        AcceptanceCriterion {
            id: "run_done_when_addressed".to_owned(),
            description: truncate_chars(&task.done_when.description, FINAL_SUMMARY_LIMIT_CHARS),
            required: true,
            evidence_kinds: vec!["final_response".to_owned(), "engine_result".to_owned()],
            verification: opend_protocol::AcceptanceVerification::Evidence,
        },
    ];
    match task.primary_goal {
        crate::PrimaryGoal::Modify => criteria.push(AcceptanceCriterion {
            id: "run_mutation_evidence_traceable".to_owned(),
            description: "Workspace modification result links to bounded mutation evidence."
                .to_owned(),
            required: true,
            evidence_kinds: vec![
                "file_change".to_owned(),
                "diff".to_owned(),
                "engine_result".to_owned(),
            ],
            verification: opend_protocol::AcceptanceVerification::Evidence,
        }),
        crate::PrimaryGoal::Extend => criteria.push(AcceptanceCriterion {
            id: "run_capability_outcome_traceable".to_owned(),
            description: "Capability extension result links to evidence or an explicit blocker."
                .to_owned(),
            required: true,
            evidence_kinds: vec![
                "artifact_ref".to_owned(),
                "engine_result".to_owned(),
                "final_response".to_owned(),
            ],
            verification: opend_protocol::AcceptanceVerification::Evidence,
        }),
        crate::PrimaryGoal::Understand => criteria.push(AcceptanceCriterion {
            id: "run_answer_source_bounded".to_owned(),
            description: "Answer was synthesized from bounded runtime context or evidence."
                .to_owned(),
            required: true,
            evidence_kinds: vec![
                "final_response".to_owned(),
                "engine_result".to_owned(),
                "read_path".to_owned(),
                "web_source".to_owned(),
            ],
            verification: opend_protocol::AcceptanceVerification::Evidence,
        }),
        crate::PrimaryGoal::Answer => {}
    }
    criteria
}

fn final_result_verification(
    criteria: &[AcceptanceCriterion],
    evidence_packet_ids: &[String],
    input: &ResultSynthesisInput<'_>,
) -> VerificationResult {
    let mut satisfied_criteria = Vec::new();
    let mut unmet_criteria = Vec::new();
    for criterion in criteria {
        if final_criterion_satisfied(criterion.id.as_str(), evidence_packet_ids, input)
            || any_verification_satisfied(input.verifications, criterion.id.as_str())
        {
            satisfied_criteria.push(criterion.id.clone());
        } else if any_verification_unmet(input.verifications, criterion.id.as_str())
            || criterion.required
        {
            unmet_criteria.push(criterion.id.clone());
        }
    }
    let evidence_packet_ids = merged_verification_evidence_ids(evidence_packet_ids, input);
    let freshness_disclosure =
        freshness_disclosure_diagnostics(criteria, input, &satisfied_criteria, &unmet_criteria);
    VerificationResult {
        status: if unmet_criteria.is_empty() {
            "passed".to_owned()
        } else {
            "failed".to_owned()
        },
        satisfied_criteria,
        unmet_criteria,
        evidence_packet_ids,
        diagnostics: json!({
            "stage": "result_synthesis",
            "tool_verification_statuses": input.verifications.iter().map(|verification| verification.status.as_str()).collect::<Vec<_>>(),
            "criteria_count": criteria.len(),
            "freshness_disclosure": freshness_disclosure,
        }),
    }
}

fn freshness_disclosure_diagnostics(
    criteria: &[AcceptanceCriterion],
    input: &ResultSynthesisInput<'_>,
    satisfied_criteria: &[String],
    unmet_criteria: &[String],
) -> Value {
    let criterion_present = criteria
        .iter()
        .any(|criterion| criterion.id == FRESHNESS_DISCLOSURE_CRITERION_ID);
    let criterion_required = criteria
        .iter()
        .any(|criterion| criterion.id == FRESHNESS_DISCLOSURE_CRITERION_ID && criterion.required);
    let required_by_tool_verification =
        any_verification_unmet(input.verifications, FRESHNESS_DISCLOSURE_CRITERION_ID);
    let required = criterion_required || required_by_tool_verification;
    let satisfied = satisfied_criteria
        .iter()
        .any(|criterion| criterion == FRESHNESS_DISCLOSURE_CRITERION_ID);
    let unmet = unmet_criteria
        .iter()
        .any(|criterion| criterion == FRESHNESS_DISCLOSURE_CRITERION_ID);
    let source = if required_by_tool_verification {
        "tool_verification_unmet"
    } else if criterion_required {
        "acceptance_criteria"
    } else if criterion_present {
        "optional_acceptance_criteria"
    } else {
        "not_required"
    };
    json!({
        "required": required,
        "satisfied": satisfied,
        "unmet": unmet,
        "source": source,
        "satisfaction_source": if satisfied { "structured_verification" } else { "none" },
        "required_by_acceptance_criteria": criterion_required,
        "required_by_tool_verification": required_by_tool_verification,
    })
}

fn any_verification_satisfied(verifications: &[VerificationResult], criterion_id: &str) -> bool {
    verifications.iter().any(|verification| {
        verification
            .satisfied_criteria
            .iter()
            .any(|id| id == criterion_id)
    })
}

fn any_verification_unmet(verifications: &[VerificationResult], criterion_id: &str) -> bool {
    verifications.iter().any(|verification| {
        verification
            .unmet_criteria
            .iter()
            .any(|id| id == criterion_id)
    })
}

fn merged_verification_evidence_ids(
    evidence_packet_ids: &[String],
    input: &ResultSynthesisInput<'_>,
) -> Vec<String> {
    let mut output = evidence_packet_ids.to_vec();
    for verification in input.verifications {
        for id in &verification.evidence_packet_ids {
            if !output.iter().any(|existing| existing == id) {
                output.push(id.clone());
            }
            if output.len() >= MAX_FINAL_EVIDENCE_IDS {
                return output;
            }
        }
    }
    output
}

fn final_criterion_satisfied(
    criterion_id: &str,
    evidence_packet_ids: &[String],
    input: &ResultSynthesisInput<'_>,
) -> bool {
    match criterion_id {
        "run_final_response_present" => input
            .final_answer
            .is_some_and(|answer| !answer.trim().is_empty()),
        "run_done_when_addressed" => {
            input.status == "completed"
                && input
                    .final_answer
                    .is_some_and(|answer| !answer.trim().is_empty())
        }
        "run_mutation_evidence_traceable" => input.verifications.iter().any(|verification| {
            verification.status == "passed"
                && verification
                    .satisfied_criteria
                    .iter()
                    .any(|id| id == "file_change_evidence_present")
        }),
        "run_capability_outcome_traceable" => {
            if input.status == "blocked" {
                return true;
            }
            if artifact_output_required(input.task) {
                return any_verification_satisfied(input.verifications, "artifact_ref_present");
            }
            !evidence_packet_ids.is_empty()
        }
        "run_answer_source_bounded" => {
            input
                .final_answer
                .is_some_and(|answer| !answer.trim().is_empty())
                && input.verifications.iter().any(|verification| {
                    verification.satisfied_criteria.iter().any(|criterion| {
                        criterion == "read_evidence_present"
                            || criterion == "web_citable_source_present"
                    })
                })
        }
        FRESHNESS_DISCLOSURE_CRITERION_ID => false,
        _ => false,
    }
}

fn artifact_output_required(task: Option<&crate::TaskCompilation>) -> bool {
    task.is_some_and(|task| {
        task.primary_goal == crate::PrimaryGoal::Extend
            && matches!(
                task.target.kind,
                crate::TaskTargetKind::Document | crate::TaskTargetKind::Image
            )
    })
}

fn bounded_summary(text: &str) -> String {
    truncate_chars(&redact_text(text), FINAL_SUMMARY_LIMIT_CHARS)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut output = text.chars().take(max_chars).collect::<String>();
    output.push_str("\n... truncated ...");
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        DoneWhen, NextAction, NextActionKind, PrimaryGoal, TaskCompilation, TaskTarget,
        TaskTargetKind,
    };
    use opend_protocol::{AcceptanceVerification, PlanId};

    fn verification() -> VerificationResult {
        VerificationResult {
            status: "passed".to_owned(),
            satisfied_criteria: vec![
                "engine_result_status_ok".to_owned(),
                "file_change_evidence_present".to_owned(),
            ],
            unmet_criteria: Vec::new(),
            evidence_packet_ids: vec!["evidence:run-1:call-1".to_owned()],
            diagnostics: json!({
                "criteria": [{
                    "id": "engine_result_status_ok",
                    "description": "Engine result completed successfully.",
                    "required": true,
                    "evidence_kinds": ["engine_result"],
                    "verification": "evidence",
                }]
            }),
        }
    }

    fn read_verification() -> VerificationResult {
        VerificationResult {
            status: "passed".to_owned(),
            satisfied_criteria: vec![
                "engine_result_status_ok".to_owned(),
                "read_evidence_present".to_owned(),
            ],
            unmet_criteria: Vec::new(),
            evidence_packet_ids: vec!["evidence:run-1:call-2".to_owned()],
            diagnostics: json!({
                "criteria": [{
                    "id": "read_evidence_present",
                    "description": "Read-only action produced bounded evidence.",
                    "required": true,
                    "evidence_kinds": ["engine_result", "read_path"],
                    "verification": "evidence",
                }]
            }),
        }
    }

    fn freshness_disclosure_verification() -> VerificationResult {
        VerificationResult {
            status: "failed".to_owned(),
            satisfied_criteria: vec![
                "engine_result_status_ok".to_owned(),
                "read_evidence_present".to_owned(),
                "web_citable_source_present".to_owned(),
            ],
            unmet_criteria: vec!["web_freshness_limitation_disclosed".to_owned()],
            evidence_packet_ids: vec!["evidence:run-1:call-search".to_owned()],
            diagnostics: json!({
                "criteria": [{
                    "id": "web_freshness_limitation_disclosed",
                    "description": "Final answer discloses that requested source freshness was not verified.",
                    "required": true,
                    "evidence_kinds": ["final_response", "web_source"],
                    "verification": "evidence",
                }]
            }),
        }
    }

    fn freshness_disclosure_satisfied_verification() -> VerificationResult {
        VerificationResult {
            status: "passed".to_owned(),
            satisfied_criteria: vec![
                "engine_result_status_ok".to_owned(),
                "read_evidence_present".to_owned(),
                "web_citable_source_present".to_owned(),
                "web_freshness_limitation_disclosed".to_owned(),
            ],
            unmet_criteria: Vec::new(),
            evidence_packet_ids: vec!["evidence:run-1:call-search".to_owned()],
            diagnostics: json!({
                "criteria": [{
                    "id": "web_freshness_limitation_disclosed",
                    "description": "Freshness disclosure was recorded as structured verification evidence.",
                    "required": true,
                    "evidence_kinds": ["final_response", "web_source"],
                    "verification": "evidence",
                }]
            }),
        }
    }

    fn task(primary_goal: PrimaryGoal) -> TaskCompilation {
        TaskCompilation {
            primary_goal,
            target: TaskTarget {
                kind: TaskTargetKind::Code,
                description: "workspace".to_owned(),
            },
            constraints: Vec::new(),
            missing_context: Vec::new(),
            evidence_requirements: Vec::new(),
            next_action: NextAction {
                kind: NextActionKind::ModifyWorkspace,
                description: "modify workspace".to_owned(),
            },
            allow_dynamic_tool: false,
            done_when: DoneWhen {
                description: "Focused change is implemented and verified.".to_owned(),
            },
            confidence: 0.9,
            evidence: Vec::new(),
        }
    }

    fn artifact_task(kind: TaskTargetKind) -> TaskCompilation {
        let mut task = task(PrimaryGoal::Extend);
        task.target.kind = kind;
        task.target.description = "generated artifact".to_owned();
        task.next_action.kind = NextActionKind::ResearchCapabilityGap;
        task.next_action.description = "generate artifact".to_owned();
        task.done_when.description = "Artifact is generated and traceable.".to_owned();
        task
    }

    fn artifact_verification(with_artifact_ref: bool) -> VerificationResult {
        let mut satisfied_criteria = vec!["engine_result_status_ok".to_owned()];
        if with_artifact_ref {
            satisfied_criteria.push("artifact_ref_present".to_owned());
        }
        VerificationResult {
            status: "passed".to_owned(),
            satisfied_criteria,
            unmet_criteria: Vec::new(),
            evidence_packet_ids: vec!["evidence:run-1:call-artifact".to_owned()],
            diagnostics: json!({
                "criteria": [{
                    "id": "artifact_ref_present",
                    "description": "Engine result produced an artifact reference.",
                    "required": false,
                    "evidence_kinds": ["artifact_ref"],
                    "verification": "evidence",
                }]
            }),
        }
    }

    #[test]
    fn final_result_contract_bounds_and_redacts_summary() {
        let run_id = RunId::from("run-1");
        let plan_id = PlanId::from("plan-1");
        let secret_summary = "Completed with sk-secret123456789. ".repeat(100);
        let evidence_ids = vec![
            "evidence:run-1:call-1".to_owned(),
            "evidence:run-1:call-1".to_owned(),
            "evidence:run-1:call-2".to_owned(),
        ];

        let contract = synthesize_final_result(ResultSynthesisInput {
            run_id: &run_id,
            plan_id: Some(&plan_id),
            task: Some(&task(PrimaryGoal::Modify)),
            status: "completed",
            final_answer: Some(&secret_summary),
            evidence_packet_ids: &evidence_ids,
            verifications: &[verification()],
            finish_reason: Some("stop"),
        });

        assert_eq!(contract.run_id, run_id);
        assert_eq!(contract.plan_id, Some(plan_id));
        assert_eq!(
            contract.evidence_packet_ids,
            vec![
                "evidence:run-1:call-1".to_owned(),
                "evidence:run-1:call-2".to_owned()
            ]
        );
        assert!(contract.summary.contains("[REDACTED]"));
        assert!(contract.summary.contains("truncated"));
        assert!(contract
            .acceptance_criteria
            .iter()
            .any(|criterion| criterion.id == "run_final_response_present"));
        assert!(contract
            .acceptance_criteria
            .iter()
            .any(|criterion| criterion.id == "run_mutation_evidence_traceable"));
        assert!(contract.acceptance_criteria.iter().any(|criterion| {
            criterion.id == "engine_result_status_ok"
                && criterion.verification == AcceptanceVerification::Evidence
        }));
        let verification = contract.verification.as_ref().expect("verification");
        assert_eq!(verification.status, "passed");
        assert!(verification
            .satisfied_criteria
            .contains(&"run_mutation_evidence_traceable".to_owned()));
    }

    #[test]
    fn final_result_diagnostics_reference_evidence_and_verification() {
        let run_id = RunId::from("run-1");
        let evidence_ids = vec!["evidence:run-1:call-1".to_owned()];
        let contract = synthesize_final_result(ResultSynthesisInput {
            run_id: &run_id,
            plan_id: None,
            task: Some(&task(PrimaryGoal::Understand)),
            status: "completed",
            final_answer: Some("Done."),
            evidence_packet_ids: &evidence_ids,
            verifications: &[read_verification()],
            finish_reason: Some("stop"),
        });

        let diagnostics = final_result_diagnostics(&contract);

        assert_eq!(diagnostics.stage.as_deref(), Some("result_synthesis"));
        assert_eq!(diagnostics.status.as_deref(), Some("completed"));
        assert_eq!(diagnostics.final_outcome.as_deref(), Some("completed"));
        assert_eq!(diagnostics.recoverable, Some(false));
        assert_eq!(diagnostics.evidence_count, Some(1));
        assert_eq!(diagnostics.evidence_refs, evidence_ids);
        assert!(diagnostics
            .reasons
            .contains(&"verification:passed".to_owned()));
        assert!(diagnostics
            .reasons
            .iter()
            .any(|reason| reason.starts_with("acceptance_criteria:")));
    }

    #[test]
    fn final_result_verification_fails_modify_without_mutation_evidence() {
        let run_id = RunId::from("run-1");
        let evidence_ids = vec!["evidence:run-1:call-1".to_owned()];
        let mut verification = verification();
        verification
            .satisfied_criteria
            .retain(|id| id != "file_change_evidence_present");
        let contract = synthesize_final_result(ResultSynthesisInput {
            run_id: &run_id,
            plan_id: None,
            task: Some(&task(PrimaryGoal::Modify)),
            status: "completed",
            final_answer: Some("Done."),
            evidence_packet_ids: &evidence_ids,
            verifications: &[verification],
            finish_reason: Some("stop"),
        });

        let verification = contract.verification.as_ref().expect("verification");

        assert_eq!(verification.status, "failed");
        assert_eq!(contract.status, "failed");
        assert!(verification
            .unmet_criteria
            .contains(&"run_mutation_evidence_traceable".to_owned()));
    }

    #[test]
    fn final_result_verification_aggregates_all_tool_verifications() {
        let run_id = RunId::from("run-1");
        let evidence_ids = vec![
            "evidence:run-1:call-1".to_owned(),
            "evidence:run-1:call-2".to_owned(),
        ];
        let verifications = vec![verification(), read_verification()];

        let contract = synthesize_final_result(ResultSynthesisInput {
            run_id: &run_id,
            plan_id: None,
            task: Some(&task(PrimaryGoal::Modify)),
            status: "completed",
            final_answer: Some("Done."),
            evidence_packet_ids: &evidence_ids,
            verifications: &verifications,
            finish_reason: Some("stop"),
        });

        let verification = contract.verification.as_ref().expect("verification");

        assert_eq!(verification.status, "passed");
        assert_eq!(contract.status, "completed");
        assert!(verification
            .satisfied_criteria
            .contains(&"run_mutation_evidence_traceable".to_owned()));
        assert!(verification
            .satisfied_criteria
            .contains(&"read_evidence_present".to_owned()));
        assert_eq!(verification.evidence_packet_ids, evidence_ids);
    }

    #[test]
    fn final_result_verification_fails_understand_without_bounded_read_or_web_evidence() {
        let run_id = RunId::from("run-1");
        let evidence_ids = vec!["evidence:run-1:call-command".to_owned()];
        let command_only = VerificationResult {
            status: "passed".to_owned(),
            satisfied_criteria: vec!["engine_result_status_ok".to_owned()],
            unmet_criteria: Vec::new(),
            evidence_packet_ids: evidence_ids.clone(),
            diagnostics: json!({
                "criteria": [{
                    "id": "engine_result_status_ok",
                    "description": "Engine result completed successfully.",
                    "required": true,
                    "evidence_kinds": ["engine_result"],
                    "verification": "evidence",
                }]
            }),
        };

        let contract = synthesize_final_result(ResultSynthesisInput {
            run_id: &run_id,
            plan_id: None,
            task: Some(&task(PrimaryGoal::Understand)),
            status: "completed",
            final_answer: Some("I ran a command and summarized the result."),
            evidence_packet_ids: &evidence_ids,
            verifications: &[command_only],
            finish_reason: Some("stop"),
        });

        let verification = contract.verification.as_ref().expect("verification");
        assert_eq!(verification.status, "failed");
        assert!(verification
            .unmet_criteria
            .contains(&"run_answer_source_bounded".to_owned()));
    }

    #[test]
    fn final_result_verification_accepts_understand_with_bounded_read_evidence() {
        let run_id = RunId::from("run-1");
        let evidence_ids = vec!["evidence:run-1:call-read".to_owned()];

        let contract = synthesize_final_result(ResultSynthesisInput {
            run_id: &run_id,
            plan_id: None,
            task: Some(&task(PrimaryGoal::Understand)),
            status: "completed",
            final_answer: Some("I inspected the relevant files and summarized the issue."),
            evidence_packet_ids: &evidence_ids,
            verifications: &[read_verification()],
            finish_reason: Some("stop"),
        });

        let verification = contract.verification.as_ref().expect("verification");
        assert_eq!(verification.status, "passed");
        assert!(verification
            .satisfied_criteria
            .contains(&"run_answer_source_bounded".to_owned()));
    }

    #[test]
    fn final_result_verification_requires_artifact_ref_for_image_artifact_tasks() {
        let run_id = RunId::from("run-1");
        let evidence_ids = vec!["evidence:run-1:call-artifact".to_owned()];
        let contract = synthesize_final_result(ResultSynthesisInput {
            run_id: &run_id,
            plan_id: None,
            task: Some(&artifact_task(TaskTargetKind::Image)),
            status: "completed",
            final_answer: Some("Generated the image."),
            evidence_packet_ids: &evidence_ids,
            verifications: &[artifact_verification(false)],
            finish_reason: Some("stop"),
        });

        let verification = contract.verification.as_ref().expect("verification");
        assert_eq!(verification.status, "failed");
        assert!(verification
            .unmet_criteria
            .contains(&"run_capability_outcome_traceable".to_owned()));
    }

    #[test]
    fn final_result_verification_accepts_artifact_ref_for_document_artifact_tasks() {
        let run_id = RunId::from("run-1");
        let evidence_ids = vec!["evidence:run-1:call-artifact".to_owned()];
        let contract = synthesize_final_result(ResultSynthesisInput {
            run_id: &run_id,
            plan_id: None,
            task: Some(&artifact_task(TaskTargetKind::Document)),
            status: "completed",
            final_answer: Some("Generated the document."),
            evidence_packet_ids: &evidence_ids,
            verifications: &[artifact_verification(true)],
            finish_reason: Some("stop"),
        });

        let verification = contract.verification.as_ref().expect("verification");
        assert_eq!(verification.status, "passed");
        assert!(verification
            .satisfied_criteria
            .contains(&"run_capability_outcome_traceable".to_owned()));
    }

    #[test]
    fn final_result_verification_keeps_direct_answer_path_for_answer_tasks() {
        let run_id = RunId::from("run-1");
        let contract = synthesize_final_result(ResultSynthesisInput {
            run_id: &run_id,
            plan_id: None,
            task: Some(&task(PrimaryGoal::Answer)),
            status: "completed",
            final_answer: Some("Paris."),
            evidence_packet_ids: &[],
            verifications: &[],
            finish_reason: Some("stop"),
        });

        let verification = contract.verification.as_ref().expect("verification");
        assert_eq!(verification.status, "passed");
        assert!(!verification
            .unmet_criteria
            .contains(&"run_answer_source_bounded".to_owned()));
    }

    #[test]
    fn final_result_verification_requires_freshness_disclosure() {
        let run_id = RunId::from("run-1");
        let evidence_ids = vec!["evidence:run-1:call-search".to_owned()];
        let missing_disclosure = synthesize_final_result(ResultSynthesisInput {
            run_id: &run_id,
            plan_id: None,
            task: Some(&task(PrimaryGoal::Answer)),
            status: "completed",
            final_answer: Some("The latest provider is ready."),
            evidence_packet_ids: &evidence_ids,
            verifications: &[freshness_disclosure_verification()],
            finish_reason: Some("stop"),
        });

        let verification = missing_disclosure
            .verification
            .as_ref()
            .expect("verification");
        assert_eq!(verification.status, "failed");
        assert!(verification
            .unmet_criteria
            .contains(&"web_freshness_limitation_disclosed".to_owned()));
        assert_eq!(
            verification.diagnostics["freshness_disclosure"]["required"],
            json!(true)
        );
        assert_eq!(
            verification.diagnostics["freshness_disclosure"]["satisfied"],
            json!(false)
        );
        assert_eq!(
            verification.diagnostics["freshness_disclosure"]["unmet"],
            json!(true)
        );
        assert_eq!(
            verification.diagnostics["freshness_disclosure"]["source"],
            json!("tool_verification_unmet")
        );

        let structured_disclosure = synthesize_final_result(ResultSynthesisInput {
            run_id: &run_id,
            plan_id: None,
            task: Some(&task(PrimaryGoal::Answer)),
            status: "completed",
            final_answer: Some("The answer includes the runtime disclosure metadata."),
            evidence_packet_ids: &evidence_ids,
            verifications: &[freshness_disclosure_satisfied_verification()],
            finish_reason: Some("stop"),
        });

        let verification = structured_disclosure
            .verification
            .as_ref()
            .expect("verification");
        assert_eq!(verification.status, "passed");
        assert!(verification
            .satisfied_criteria
            .contains(&"web_freshness_limitation_disclosed".to_owned()));
        assert_eq!(
            verification.diagnostics["freshness_disclosure"]["required"],
            json!(true)
        );
        assert_eq!(
            verification.diagnostics["freshness_disclosure"]["satisfied"],
            json!(true)
        );
        assert_eq!(
            verification.diagnostics["freshness_disclosure"]["satisfaction_source"],
            json!("structured_verification")
        );
        let diagnostics = final_result_diagnostics(&structured_disclosure);
        assert!(diagnostics
            .reasons
            .contains(&"freshness_disclosure_required".to_owned()));
        assert!(diagnostics
            .reasons
            .contains(&"freshness_disclosure_satisfied".to_owned()));
    }
}
