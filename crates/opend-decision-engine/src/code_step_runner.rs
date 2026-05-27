//! Compatibility adapter for the standalone code engine.

use crate::{PrimaryGoal, TaskCompilation, TaskTargetKind};
use opend_protocol::EngineActionDefinition;

pub use opend_code_engine::*;

#[derive(Clone, Debug)]
pub struct StepRunnerTriggerInput<'a> {
    pub user_request: &'a str,
    pub task: &'a TaskCompilation,
    pub tools: &'a [EngineActionDefinition],
    pub execution_graph_triggered: bool,
}

pub fn trigger_code_step_runner(input: StepRunnerTriggerInput<'_>) -> StepRunnerTriggerDecision {
    trigger_code_task_runner(CodeTaskTriggerInput {
        user_request: input.user_request,
        primary_goal: match input.task.primary_goal {
            PrimaryGoal::Modify => CodeTaskPrimaryGoal::Modify,
            _ => CodeTaskPrimaryGoal::Other,
        },
        target_kind: match input.task.target.kind {
            TaskTargetKind::Code => CodeTaskTargetKind::Code,
            _ => CodeTaskTargetKind::Other,
        },
        tools: input.tools,
        execution_graph_triggered: input.execution_graph_triggered,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::{EngineActionDefinition, PermissionLevel};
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

    #[test]
    fn adapter_triggers_for_core_code_modify_shape() {
        let mut task = crate::compile_task("opaque user request");
        task.primary_goal = PrimaryGoal::Modify;
        task.target.kind = TaskTargetKind::Code;
        let decision = trigger_code_step_runner(StepRunnerTriggerInput {
            user_request: "fix apps/desktop-ui/src/App.tsx bug and run tests",
            task: &task,
            tools: &[tool("run_command", PermissionLevel::Execute)],
            execution_graph_triggered: false,
        });

        assert!(decision.should_enter);
        assert!(decision
            .reasons
            .contains(&"real_file_evidence_needed".to_owned()));
        assert!(decision
            .reasons
            .contains(&"verification_or_command_required".to_owned()));
    }

    #[test]
    fn adapter_preserves_core_non_code_behavior() {
        let answer = crate::compile_task("explain Capability Map");
        let decision = trigger_code_step_runner(StepRunnerTriggerInput {
            user_request: "explain Capability Map",
            task: &answer,
            tools: &[],
            execution_graph_triggered: false,
        });

        assert!(!decision.should_enter);
    }
}
