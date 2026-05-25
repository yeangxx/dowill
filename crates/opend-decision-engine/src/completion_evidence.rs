//! Completion evidence checks for workspace-modification tasks.

use crate::{NextActionKind, PrimaryGoal, TaskCompilation, TaskTargetKind};
use opend_protocol::{EngineActionDefinition, EngineCall, EngineResult, PermissionLevel};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompletionEvidence {
    pub successful_tool_calls: usize,
    pub successful_mutating_tool_calls: usize,
    pub file_changes: usize,
    pub completed_tool_calls: usize,
    pub failed_tool_calls: usize,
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
        if permission_level != PermissionLevel::Read {
            self.successful_mutating_tool_calls += 1;
        }
    }

    pub fn has_modify_evidence(&self) -> bool {
        self.file_changes > 0 || self.successful_mutating_tool_calls > 0
    }
}

pub fn completion_decision(
    task: &TaskCompilation,
    evidence: &CompletionEvidence,
    content: Option<&str>,
) -> CompletionDecision {
    if task.primary_goal == PrimaryGoal::Understand && requires_read_evidence(task) {
        if evidence.successful_tool_calls > 0 {
            return CompletionDecision::Complete;
        }
        if evidence.completed_tool_calls > 0 && content.is_some_and(looks_like_explicit_blocker) {
            return CompletionDecision::ExplicitBlocker;
        }
        return CompletionDecision::NeedsToolEvidence;
    }
    if task.primary_goal != PrimaryGoal::Modify {
        return CompletionDecision::Complete;
    }
    if evidence.has_modify_evidence() {
        return CompletionDecision::Complete;
    }
    if content.is_some_and(looks_like_explicit_blocker) {
        return CompletionDecision::ExplicitBlocker;
    }
    CompletionDecision::NeedsToolEvidence
}

fn requires_read_evidence(task: &TaskCompilation) -> bool {
    matches!(
        task.next_action.kind,
        NextActionKind::InspectWorkspace | NextActionKind::Diagnose
    ) && matches!(
        task.target.kind,
        TaskTargetKind::Code
            | TaskTargetKind::File
            | TaskTargetKind::Document
            | TaskTargetKind::ExternalCapability
            | TaskTargetKind::Project
            | TaskTargetKind::Unknown
    )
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
            "workspace modification task completed without structured tool evidence".to_owned()
        }
        PrimaryGoal::Understand => {
            "evidence-grounded task completed without structured read evidence".to_owned()
        }
        PrimaryGoal::Answer | PrimaryGoal::Extend => {
            "task completed without required structured tool evidence".to_owned()
        }
    }
}

fn looks_like_explicit_blocker(content: &str) -> bool {
    let lower = content.to_ascii_lowercase();
    contains_any(
        &lower,
        &[
            "blocked",
            "blocker",
            "cannot",
            "can't",
            "unable",
            "not able",
            "permission denied",
            "need clarification",
            "need more information",
            "no target",
            "missing context",
            "cannot modify",
            "can't modify",
        ],
    )
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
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
            completion_decision(&task, &evidence, Some("不能实时联网核验官网最新价格。")),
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
    fn completion_evidence_rejects_text_only_blocker_before_read_attempt() {
        let mut task = compile_task("current external source evidence");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::InspectWorkspace;
        task.target.kind = TaskTargetKind::ExternalCapability;
        let evidence = CompletionEvidence::default();

        assert_eq!(
            completion_decision(&task, &evidence, Some("I cannot browse the web.")),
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

        assert_eq!(
            completion_decision(&task, &evidence, Some("Done.")),
            CompletionDecision::Complete
        );
    }

    #[test]
    fn completion_evidence_accepts_file_change_for_modify() {
        let mut task = compile_task("implement a small code change");
        task.primary_goal = PrimaryGoal::Modify;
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

        assert_eq!(
            completion_decision(&task, &evidence, Some("Done.")),
            CompletionDecision::Complete
        );
    }

    #[test]
    fn completion_evidence_accepts_explicit_blocker_for_modify() {
        let mut task = compile_task("implement a small code change");
        task.primary_goal = PrimaryGoal::Modify;
        let evidence = CompletionEvidence::default();

        assert_eq!(
            completion_decision(
                &task,
                &evidence,
                Some("Blocked: I need clarification about the target file."),
            ),
            CompletionDecision::ExplicitBlocker
        );
    }
}
