//! Completion evidence checks for workspace-modification tasks.

use crate::{
    compile_runtime_intent_contract, AllowedFinalMode, PrimaryGoal, RequiredEvidenceKind,
    RuntimeIntentContract, TaskCompilation, TaskTargetKind,
};
use opend_protocol::{
    EngineActionDefinition, EngineCall, EngineResult, PermissionLevel, VerificationResult,
};

#[cfg(test)]
const FRESHNESS_DISCLOSURE_CRITERION_ID: &str = "web_freshness_limitation_disclosed";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompletionEvidence {
    pub successful_tool_calls: usize,
    pub successful_write_tool_calls: usize,
    pub file_changes: usize,
    pub completed_tool_calls: usize,
    pub failed_tool_calls: usize,
    pub satisfied_criteria: Vec<String>,
    pub unmet_criteria: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionDecision {
    Complete,
    ExplicitBlocker,
    NeedsToolEvidence,
}

impl CompletionEvidence {
    pub fn record_tool_result(
        &mut self,
        call: &EngineCall,
        tools: &[EngineActionDefinition],
        result: &EngineResult,
    ) {
        self.completed_tool_calls += 1;
        if result.is_failure() {
            self.failed_tool_calls += 1;
            return;
        }

        self.successful_tool_calls += 1;
        self.file_changes += result.file_changes().len();

        let permission_level = tools
            .iter()
            .find(|tool| tool.name == call.name)
            .map(|tool| tool.permission_level.clone())
            .unwrap_or(PermissionLevel::Execute);
        if permission_level == PermissionLevel::Write {
            self.successful_write_tool_calls += 1;
        }
    }

    pub fn has_modify_evidence(&self) -> bool {
        self.file_changes > 0
            || self.satisfied_criteria.iter().any(|criterion| {
                criterion == "file_change_evidence_present"
                    || criterion == "run_mutation_evidence_traceable"
            })
    }

    pub fn record_verification(&mut self, verification: &VerificationResult) {
        for criterion in &verification.satisfied_criteria {
            if !self
                .satisfied_criteria
                .iter()
                .any(|existing| existing == criterion)
            {
                self.satisfied_criteria.push(criterion.clone());
            }
        }
        for criterion in &verification.unmet_criteria {
            if !self
                .unmet_criteria
                .iter()
                .any(|existing| existing == criterion)
            {
                self.unmet_criteria.push(criterion.clone());
            }
        }
    }
}

pub fn completion_decision(
    task: &TaskCompilation,
    evidence: &CompletionEvidence,
    content: Option<&str>,
) -> CompletionDecision {
    let contract = compile_runtime_intent_contract(task, None);
    completion_decision_for_contract(&contract, evidence, content)
}

pub fn completion_decision_for_contract(
    contract: &RuntimeIntentContract,
    evidence: &CompletionEvidence,
    _content: Option<&str>,
) -> CompletionDecision {
    let requires_tool_backed_completion = contract
        .allowed_final_modes
        .contains(&AllowedFinalMode::ToolBackedCompletion);
    let direct_answer_allowed = contract
        .allowed_final_modes
        .contains(&AllowedFinalMode::DirectAnswerWithoutTool);
    let explicit_blocker_allowed = contract
        .allowed_final_modes
        .contains(&AllowedFinalMode::ExplicitBlocker);

    let required_evidence = contract
        .required_evidence_kinds
        .iter()
        .copied()
        .filter(|kind| *kind != RequiredEvidenceKind::ExplicitBlocker)
        .collect::<Vec<_>>();

    if required_evidence.is_empty() {
        if direct_answer_allowed || !requires_tool_backed_completion {
            return CompletionDecision::Complete;
        }
        if evidence.successful_tool_calls > 0 {
            return CompletionDecision::Complete;
        }
        if explicit_blocker_allowed && has_structured_blocker_evidence(evidence) {
            return CompletionDecision::ExplicitBlocker;
        }
        return CompletionDecision::NeedsToolEvidence;
    }

    let has_required_evidence = required_evidence
        .iter()
        .all(|kind| evidence_satisfies_requirement(evidence, *kind));
    if has_required_evidence {
        return CompletionDecision::Complete;
    }
    if explicit_blocker_allowed && has_structured_blocker_evidence(evidence) {
        return if required_evidence
            .iter()
            .all(|kind| blocker_can_satisfy_requirement(evidence, *kind))
        {
            CompletionDecision::ExplicitBlocker
        } else {
            CompletionDecision::NeedsToolEvidence
        };
    }
    CompletionDecision::NeedsToolEvidence
}

fn evidence_satisfies_requirement(
    evidence: &CompletionEvidence,
    requirement: RequiredEvidenceKind,
) -> bool {
    match requirement {
        RequiredEvidenceKind::ProjectRead => {
            evidence_has_satisfied_criterion(evidence, "read_evidence_present")
        }
        RequiredEvidenceKind::WebEvidence => {
            evidence_has_satisfied_criterion(evidence, "web_citable_source_present")
        }
        RequiredEvidenceKind::DataRefinement => {
            evidence_has_satisfied_criterion(evidence, "data_refinement_present")
        }
        RequiredEvidenceKind::CommandResult => {
            evidence_has_satisfied_criterion(evidence, "command_output_exit_code_present")
        }
        RequiredEvidenceKind::DocumentArtifact | RequiredEvidenceKind::ImageArtifact => {
            evidence_has_satisfied_criterion(evidence, "artifact_ref_present")
        }
        RequiredEvidenceKind::WorkerOutput => {
            evidence_has_satisfied_criterion(evidence, "worker_output_present")
        }
        RequiredEvidenceKind::VerificationResult => has_verification_result(evidence),
        RequiredEvidenceKind::ProjectMutation => evidence.has_modify_evidence(),
        RequiredEvidenceKind::ExplicitBlocker => false,
    }
}

fn blocker_can_satisfy_requirement(
    evidence: &CompletionEvidence,
    requirement: RequiredEvidenceKind,
) -> bool {
    match requirement {
        RequiredEvidenceKind::ProjectRead
        | RequiredEvidenceKind::WebEvidence
        | RequiredEvidenceKind::DataRefinement
        | RequiredEvidenceKind::DocumentArtifact
        | RequiredEvidenceKind::ImageArtifact => evidence.completed_tool_calls > 0,
        RequiredEvidenceKind::WorkerOutput => true,
        RequiredEvidenceKind::CommandResult | RequiredEvidenceKind::VerificationResult => true,
        RequiredEvidenceKind::ProjectMutation => evidence.failed_tool_calls > 0,
        RequiredEvidenceKind::ExplicitBlocker => true,
    }
}

fn evidence_has_satisfied_criterion(evidence: &CompletionEvidence, criterion: &str) -> bool {
    evidence
        .satisfied_criteria
        .iter()
        .any(|existing| existing == criterion)
}

fn has_verification_result(evidence: &CompletionEvidence) -> bool {
    !evidence.satisfied_criteria.is_empty() || !evidence.unmet_criteria.is_empty()
}

fn has_structured_blocker_evidence(evidence: &CompletionEvidence) -> bool {
    evidence.failed_tool_calls > 0
}

pub fn tool_evidence_followup_message(task: &TaskCompilation) -> String {
    match task.primary_goal {
        PrimaryGoal::Modify => "This request is a workspace modification task. Do not finish with text-only narration. Call the appropriate existing tool(s) now, or reply with a concrete blocker if the change cannot be made.".to_owned(),
        PrimaryGoal::Understand => {
            "This request requires grounded evidence before the final answer. Call the appropriate read-only tool(s) now, or reply with a concrete source/provider blocker if evidence cannot be collected.".to_owned()
        }
        PrimaryGoal::Answer | PrimaryGoal::Extend => {
            "Do not finish with text-only narration. Call the appropriate existing tool(s) now, or reply with a concrete blocker if the task cannot be completed.".to_owned()
        }
    }
}

pub fn missing_evidence_error_message(task: &TaskCompilation) -> String {
    match task.primary_goal {
        PrimaryGoal::Modify => {
            "workspace modification task completed without structured mutation evidence".to_owned()
        }
        PrimaryGoal::Understand => {
            "evidence-grounded task completed without structured read evidence".to_owned()
        }
        PrimaryGoal::Extend if matches!(task.target.kind, TaskTargetKind::Document) => {
            "artifact task completed without structured document artifact evidence".to_owned()
        }
        PrimaryGoal::Extend if matches!(task.target.kind, TaskTargetKind::Image) => {
            "artifact task completed without structured image artifact evidence".to_owned()
        }
        PrimaryGoal::Answer | PrimaryGoal::Extend => {
            "task completed without required structured tool evidence".to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compile_task, NextActionKind, PrimaryGoal, TaskTargetKind};
    use opend_protocol::{ChangeId, FileChange, ToolCallId};
    use serde_json::json;

    fn tool(name: &str, permission_level: PermissionLevel) -> EngineActionDefinition {
        EngineActionDefinition {
            name: name.to_owned(),
            description: String::new(),
            input_schema: json!({"type": "object"}),
            permission_level,
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
        }
    }

    fn call(name: &str) -> EngineCall {
        EngineCall {
            id: ToolCallId::from("call-1"),
            name: name.to_owned(),
            arguments: json!({}),
        }
    }

    #[test]
    fn completion_evidence_requires_tool_evidence_for_modify() {
        let mut task = compile_task("implement a small code change");
        task.primary_goal = PrimaryGoal::Modify;
        let evidence = CompletionEvidence::default();

        assert_eq!(
            completion_decision(&task, &evidence, Some("I changed the file.")),
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn completion_evidence_requires_read_evidence_for_fresh_web_understanding() {
        let mut task = compile_task("current external source evidence");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::InspectWorkspace;
        task.target.kind = TaskTargetKind::ExternalCapability;
        let evidence = CompletionEvidence::default();

        assert_eq!(
            completion_decision(
                &task,
                &evidence,
                Some("Current source evidence is missing.")
            ),
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn completion_evidence_requires_read_evidence_for_project_diagnosis() {
        let mut task = compile_task("project issue location");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::Diagnose;
        task.target.kind = TaskTargetKind::Code;
        let evidence = CompletionEvidence::default();

        assert_eq!(
            completion_decision(&task, &evidence, Some("需要查看代码。")),
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn completion_evidence_rejects_command_only_result_for_project_diagnosis() {
        let mut task = compile_task("project issue location");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::Diagnose;
        task.target.kind = TaskTargetKind::Code;
        let mut evidence = CompletionEvidence::default();
        let tools = vec![tool("run_command", PermissionLevel::Execute)];
        let result = EngineResult::ok("npm version 10.0.0").with_data(json!({"exit_code": 0}));
        evidence.record_tool_result(&call("run_command"), &tools, &result);

        assert_eq!(
            completion_decision(&task, &evidence, Some("The environment looks healthy.")),
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn completion_evidence_accepts_read_acceptance_for_project_diagnosis() {
        let mut task = compile_task("project issue location");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::Diagnose;
        task.target.kind = TaskTargetKind::Code;
        let evidence = CompletionEvidence {
            successful_tool_calls: 1,
            satisfied_criteria: vec!["read_evidence_present".to_owned()],
            ..CompletionEvidence::default()
        };

        assert_eq!(
            completion_decision(&task, &evidence, Some("I inspected the relevant files.")),
            CompletionDecision::Complete
        );
    }

    #[test]
    fn completion_evidence_rejects_text_only_project_artifact_location_answer() {
        let mut task = compile_task("opaque user request");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::InspectWorkspace;
        task.target.kind = TaskTargetKind::Project;
        let evidence = CompletionEvidence::default();

        assert_eq!(
            completion_decision(&task, &evidence, Some("大概率是某个后端 Controller。")),
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn completion_evidence_rejects_text_only_blocker_before_read_attempt() {
        let mut task = compile_task("current external source evidence");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::InspectWorkspace;
        task.target.kind = TaskTargetKind::ExternalCapability;
        let evidence = CompletionEvidence::default();

        assert_eq!(
            completion_decision(&task, &evidence, Some("A provider result is required.")),
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn completion_evidence_accepts_blocker_after_read_attempt() {
        let mut task = compile_task("current external source evidence");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::InspectWorkspace;
        task.target.kind = TaskTargetKind::ExternalCapability;
        let evidence = CompletionEvidence {
            completed_tool_calls: 1,
            failed_tool_calls: 1,
            ..CompletionEvidence::default()
        };

        assert_eq!(
            completion_decision(
                &task,
                &evidence,
                Some("Blocked: general search provider is not configured.")
            ),
            CompletionDecision::ExplicitBlocker
        );
    }

    #[test]
    fn completion_evidence_accepts_mutating_tool_result_for_modify() {
        let mut task = compile_task("implement a small code change");
        task.primary_goal = PrimaryGoal::Modify;
        let mut evidence = CompletionEvidence::default();
        let tools = vec![tool("write_file", PermissionLevel::Write)];
        evidence.record_tool_result(&call("write_file"), &tools, &EngineResult::ok("wrote"));
        evidence.record_verification(&VerificationResult {
            status: "passed".to_owned(),
            satisfied_criteria: vec![
                "file_change_evidence_present".to_owned(),
                "command_output_exit_code_present".to_owned(),
            ],
            unmet_criteria: Vec::new(),
            evidence_packet_ids: vec!["evidence:run-1:call-1".to_owned()],
            diagnostics: json!({}),
        });

        assert_eq!(
            completion_decision(&task, &evidence, Some("Done.")),
            CompletionDecision::Complete
        );
    }

    #[test]
    fn completion_evidence_rejects_write_success_without_mutation_evidence() {
        let mut task = compile_task("implement a small code change");
        task.primary_goal = PrimaryGoal::Modify;
        let mut evidence = CompletionEvidence::default();
        let tools = vec![tool("write_file", PermissionLevel::Write)];
        evidence.record_tool_result(&call("write_file"), &tools, &EngineResult::ok("wrote"));

        assert_eq!(
            completion_decision(&task, &evidence, Some("Done.")),
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn completion_evidence_requires_command_result_for_code_modify() {
        let mut task = compile_task("implement a small code change");
        task.primary_goal = PrimaryGoal::Modify;
        task.target.kind = TaskTargetKind::Code;
        let evidence = CompletionEvidence {
            file_changes: 1,
            successful_write_tool_calls: 1,
            satisfied_criteria: vec!["file_change_evidence_present".to_owned()],
            ..CompletionEvidence::default()
        };

        assert_eq!(
            completion_decision(&task, &evidence, Some("Done.")),
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn completion_evidence_requires_citable_web_acceptance_for_fresh_web_queries() {
        let mut task = compile_task("current pricing from vendor website");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::InspectWorkspace;
        task.target.kind = TaskTargetKind::ExternalCapability;
        let evidence = CompletionEvidence {
            successful_tool_calls: 1,
            satisfied_criteria: vec!["read_evidence_present".to_owned()],
            ..CompletionEvidence::default()
        };

        assert_eq!(
            completion_decision(&task, &evidence, Some("I found some results.")),
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn completion_evidence_accepts_citable_web_acceptance_for_fresh_web_queries() {
        let mut task = compile_task("current pricing from vendor website");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::InspectWorkspace;
        task.target.kind = TaskTargetKind::ExternalCapability;
        let evidence = CompletionEvidence {
            successful_tool_calls: 1,
            satisfied_criteria: vec![
                "data_refinement_present".to_owned(),
                "read_evidence_present".to_owned(),
                "web_citable_source_present".to_owned(),
            ],
            ..CompletionEvidence::default()
        };

        assert_eq!(
            completion_decision(&task, &evidence, Some("I found current pricing.")),
            CompletionDecision::Complete
        );
    }

    #[test]
    fn completion_evidence_requires_artifact_ref_for_image_generation() {
        let mut task = compile_task("generate a product hero image for the landing page");
        task.primary_goal = PrimaryGoal::Extend;
        task.target.kind = TaskTargetKind::Image;
        let evidence = CompletionEvidence {
            successful_tool_calls: 1,
            completed_tool_calls: 1,
            ..CompletionEvidence::default()
        };

        assert_eq!(
            completion_decision(&task, &evidence, Some("Done.")),
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn completion_evidence_accepts_artifact_ref_for_image_generation() {
        let mut task = compile_task("generate a product hero image for the landing page");
        task.primary_goal = PrimaryGoal::Extend;
        task.target.kind = TaskTargetKind::Image;
        let evidence = CompletionEvidence {
            successful_tool_calls: 1,
            completed_tool_calls: 1,
            satisfied_criteria: vec!["artifact_ref_present".to_owned()],
            ..CompletionEvidence::default()
        };

        assert_eq!(
            completion_decision(&task, &evidence, Some("Done.")),
            CompletionDecision::Complete
        );
    }

    #[test]
    fn completion_evidence_accepts_successful_tool_result_for_generic_extend() {
        let mut task = compile_task("opaque user request");
        task.primary_goal = PrimaryGoal::Extend;
        task.target.kind = TaskTargetKind::ExternalCapability;
        let evidence = CompletionEvidence {
            successful_tool_calls: 1,
            completed_tool_calls: 1,
            satisfied_criteria: vec!["engine_result_status_ok".to_owned()],
            ..CompletionEvidence::default()
        };

        assert_eq!(
            completion_decision(
                &task,
                &evidence,
                Some("Dynamic tool draft was handled by the controlled path.")
            ),
            CompletionDecision::Complete
        );
    }

    #[test]
    fn completion_evidence_requires_verification_result_for_generic_extend() {
        let mut task = compile_task("opaque user request");
        task.primary_goal = PrimaryGoal::Extend;
        task.target.kind = TaskTargetKind::ExternalCapability;
        let evidence = CompletionEvidence {
            successful_tool_calls: 1,
            completed_tool_calls: 1,
            ..CompletionEvidence::default()
        };

        assert_eq!(
            completion_decision(
                &task,
                &evidence,
                Some("Dynamic tool draft was handled by the controlled path.")
            ),
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn completion_evidence_requires_worker_output_when_contract_requires_it() {
        let task = compile_task("coordinate workers to analyze the project");
        let mut contract = compile_runtime_intent_contract(&task, None);
        contract.required_evidence_kinds = vec![
            RequiredEvidenceKind::WorkerOutput,
            RequiredEvidenceKind::VerificationResult,
            RequiredEvidenceKind::ExplicitBlocker,
        ];
        contract.allowed_final_modes = vec![
            AllowedFinalMode::ToolBackedCompletion,
            AllowedFinalMode::ExplicitBlocker,
        ];
        let missing_worker = CompletionEvidence {
            successful_tool_calls: 1,
            completed_tool_calls: 1,
            satisfied_criteria: vec!["engine_result_status_ok".to_owned()],
            ..CompletionEvidence::default()
        };

        assert_eq!(
            completion_decision_for_contract(
                &contract,
                &missing_worker,
                Some("Worker analysis is ready."),
            ),
            CompletionDecision::NeedsToolEvidence
        );

        let with_worker = CompletionEvidence {
            successful_tool_calls: 1,
            completed_tool_calls: 1,
            satisfied_criteria: vec![
                "worker_output_present".to_owned(),
                "engine_result_status_ok".to_owned(),
            ],
            ..CompletionEvidence::default()
        };
        assert_eq!(
            completion_decision_for_contract(
                &contract,
                &with_worker,
                Some("Worker analysis is ready."),
            ),
            CompletionDecision::Complete
        );
    }

    #[test]
    fn completion_evidence_leaves_freshness_disclosure_to_final_result_contract() {
        let mut task = compile_task("latest provider pricing from official website");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::InspectWorkspace;
        task.target.kind = TaskTargetKind::ExternalCapability;
        let evidence = CompletionEvidence {
            successful_tool_calls: 1,
            satisfied_criteria: vec![
                "data_refinement_present".to_owned(),
                "read_evidence_present".to_owned(),
                "web_citable_source_present".to_owned(),
            ],
            unmet_criteria: vec![FRESHNESS_DISCLOSURE_CRITERION_ID.to_owned()],
            ..CompletionEvidence::default()
        };

        assert_eq!(
            completion_decision(&task, &evidence, Some("I found the latest pricing.")),
            CompletionDecision::Complete
        );
    }

    #[test]
    fn completion_evidence_does_not_parse_text_only_freshness_disclosure() {
        let mut task = compile_task("latest provider pricing from official website");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::InspectWorkspace;
        task.target.kind = TaskTargetKind::ExternalCapability;
        let evidence = CompletionEvidence {
            successful_tool_calls: 1,
            satisfied_criteria: vec![
                "data_refinement_present".to_owned(),
                "read_evidence_present".to_owned(),
                "web_citable_source_present".to_owned(),
            ],
            unmet_criteria: vec![FRESHNESS_DISCLOSURE_CRITERION_ID.to_owned()],
            ..CompletionEvidence::default()
        };

        assert_eq!(
            completion_decision(
                &task,
                &evidence,
                Some("Current pricing includes a structured freshness disclosure."),
            ),
            CompletionDecision::Complete
        );
    }

    #[test]
    fn completion_evidence_requires_data_refinement_for_fresh_web_queries() {
        let mut task = compile_task("current pricing from vendor website");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::InspectWorkspace;
        task.target.kind = TaskTargetKind::ExternalCapability;
        let evidence = CompletionEvidence {
            successful_tool_calls: 1,
            satisfied_criteria: vec![
                "read_evidence_present".to_owned(),
                "web_citable_source_present".to_owned(),
            ],
            ..CompletionEvidence::default()
        };

        assert_eq!(
            completion_decision(&task, &evidence, Some("I found current pricing.")),
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn completion_evidence_rejects_command_only_result_for_modify() {
        let mut task = compile_task("implement a small code change");
        task.primary_goal = PrimaryGoal::Modify;
        let mut evidence = CompletionEvidence::default();
        let tools = vec![tool("run_command", PermissionLevel::Execute)];
        let result = EngineResult::ok("tests passed").with_data(json!({"exit_code": 0}));
        evidence.record_tool_result(&call("run_command"), &tools, &result);

        assert_eq!(
            completion_decision(&task, &evidence, Some("Done.")),
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn completion_evidence_rejects_text_only_blocker_for_modify_without_tool_attempt() {
        let mut task = compile_task("implement a small code change");
        task.primary_goal = PrimaryGoal::Modify;
        let evidence = CompletionEvidence::default();

        assert_eq!(
            completion_decision(
                &task,
                &evidence,
                Some("Blocked: no target file was provided.")
            ),
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn completion_evidence_accepts_file_change_for_modify() {
        let mut task = compile_task("update README.md");
        task.primary_goal = PrimaryGoal::Modify;
        task.target.kind = TaskTargetKind::File;
        let mut evidence = CompletionEvidence::default();
        let tools = vec![tool("read_file", PermissionLevel::Read)];
        let result = EngineResult::ok("")
            .with_data(json!({}))
            .with_file_change(FileChange {
                id: ChangeId::from("change-1"),
                path: "src/main.rs".to_owned(),
                before_hash: Some("a".to_owned()),
                after_hash: Some("b".to_owned()),
                diff: Some("@@".to_owned()),
                diff_ref: None,
                diff_truncated: false,
            });
        evidence.record_tool_result(&call("read_file"), &tools, &result);
        evidence.record_verification(&VerificationResult {
            status: "passed".to_owned(),
            satisfied_criteria: vec!["file_change_evidence_present".to_owned()],
            unmet_criteria: Vec::new(),
            evidence_packet_ids: vec!["evidence:run-1:call-1".to_owned()],
            diagnostics: json!({}),
        });

        assert_eq!(
            completion_decision(&task, &evidence, Some("Done.")),
            CompletionDecision::Complete
        );
    }

    #[test]
    fn completion_evidence_accepts_structured_tool_blocker_for_modify() {
        let mut task = compile_task("update README.md");
        task.primary_goal = PrimaryGoal::Modify;
        task.target.kind = TaskTargetKind::File;
        let evidence = CompletionEvidence {
            completed_tool_calls: 1,
            failed_tool_calls: 1,
            ..CompletionEvidence::default()
        };

        assert_eq!(
            completion_decision(&task, &evidence, Some("A structured blocker was recorded.")),
            CompletionDecision::ExplicitBlocker
        );
    }
}
