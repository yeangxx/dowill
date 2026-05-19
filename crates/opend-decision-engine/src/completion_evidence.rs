//! Completion evidence checks for workspace-modification tasks.

use crate::{PrimaryGoal, TaskCompilation};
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

pub fn tool_evidence_followup_message() -> String {
    "This request is a workspace modification task. Do not finish with text-only narration. Call the appropriate existing tool(s) now, or reply with a concrete blocker if the change cannot be made.".to_owned()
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
    use crate::{compile_task, PrimaryGoal};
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
