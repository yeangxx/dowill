//! Feature-gated assist/orchestrate planning primitives.

use crate::{
    CapabilityRuntimeMode, FileCapabilityRegistry, PrimaryGoal, TaskCompilation, ToolRegistry,
};
use opend_decision_engine::{
    CompletionEvidence, DecisionEngine, DecisionInput, DynamicToolPolicyInput,
};
use opend_orchestration_engine::{
    OrchestrationEngine, OrchestrationInput, OrchestrationMode, OrchestrationRuntimeConfig,
    OrchestrationRuntimeMode,
};
use opend_protocol::PermissionLevel;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistContext {
    pub instructions: Vec<String>,
    pub selected_capabilities: Vec<String>,
    pub rejected_capabilities: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionPlan {
    pub plan_id: String,
    pub primary_goal: String,
    pub selected_capabilities: Vec<String>,
    pub steps: Vec<ExecutionStep>,
    pub allowed_tools: Vec<String>,
    pub forbidden_tools: Vec<String>,
    pub done_when: String,
    pub fallback: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionStep {
    pub id: u32,
    pub title: String,
    pub tool_name: Option<String>,
    pub permission_level: Option<PermissionLevel>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrchestrationDecision {
    Disabled,
    Assist(AssistContext),
    Plan(ExecutionPlan),
    Blocked(String),
}

pub fn build_assist_context(
    registry: &FileCapabilityRegistry,
    tools: &dyn ToolRegistry,
) -> AssistContext {
    let tool_names = tools
        .list_tools()
        .into_iter()
        .map(|tool| tool.name)
        .collect::<BTreeSet<_>>();
    let mut instructions = Vec::new();
    let mut selected_capabilities = Vec::new();
    let mut rejected_capabilities = Vec::new();

    for capability in registry.active_candidates() {
        let missing_tool = capability
            .manifest
            .permissions
            .tools
            .iter()
            .any(|tool| !tool_names.contains(tool));
        if missing_tool {
            rejected_capabilities.push(capability.manifest.id.clone());
            continue;
        }
        selected_capabilities.push(capability.manifest.id.clone());
        instructions.push(format!(
            "Capability {} may provide context only; all tool calls must use registered tools.",
            capability.manifest.id
        ));
    }

    AssistContext {
        instructions,
        selected_capabilities,
        rejected_capabilities,
    }
}

pub fn plan_orchestration(
    mode: CapabilityRuntimeMode,
    task: &TaskCompilation,
    registry: &FileCapabilityRegistry,
    tools: &dyn ToolRegistry,
) -> OrchestrationDecision {
    match mode {
        CapabilityRuntimeMode::Off | CapabilityRuntimeMode::Observe => {
            OrchestrationDecision::Disabled
        }
        CapabilityRuntimeMode::Assist => {
            OrchestrationDecision::Assist(build_assist_context(registry, tools))
        }
        CapabilityRuntimeMode::Orchestrate => build_execution_plan(task, registry, tools),
    }
}

fn build_execution_plan(
    task: &TaskCompilation,
    registry: &FileCapabilityRegistry,
    tools: &dyn ToolRegistry,
) -> OrchestrationDecision {
    let available_tools = tools.list_tools();
    let dynamic_policy = DynamicToolPolicyInput::default();
    let synthetic_request = format!("{} {}", task.target.description, task.done_when.description);
    let engine_descriptors = tools.engine_descriptors();
    let registered_tools = tools.registered_tools();
    let runtime_decision = DecisionEngine::new().decide_runtime(DecisionInput {
        user_request: &synthetic_request,
        task,
        tools: &available_tools,
        engine_descriptors: &engine_descriptors,
        registered_tools: &registered_tools,
        dynamic_policy: &dynamic_policy,
        project_root: None,
        requirement_analysis: None,
        requirement_analysis_failed: false,
        intent: None,
        evidence: &CompletionEvidence::default(),
    });
    let plan = OrchestrationEngine::new().plan(OrchestrationInput {
        user_request: &synthetic_request,
        task,
        runtime_decision: &runtime_decision,
        tools: &available_tools,
        engine_descriptors: &engine_descriptors,
        registered_tools: &registered_tools,
        dynamic_policy: &dynamic_policy,
        runtime_config: OrchestrationRuntimeConfig {
            enabled: true,
            runtime_mode: OrchestrationRuntimeMode::Orchestrate,
            budgets: opend_orchestration_engine::OrchestrationBudgets::default(),
        },
    });
    if plan.mode == OrchestrationMode::MultiWorker {
        return OrchestrationDecision::Plan(adapt_orchestration_plan(
            task,
            registry,
            available_tools,
            plan,
        ));
    }

    legacy_execution_plan(task, registry, available_tools)
}

fn legacy_execution_plan(
    task: &TaskCompilation,
    registry: &FileCapabilityRegistry,
    available_tools: Vec<opend_protocol::EngineActionDefinition>,
) -> OrchestrationDecision {
    let tool_names = available_tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<BTreeSet<_>>();
    let selected = registry
        .active_candidates()
        .into_iter()
        .filter(|capability| {
            capability
                .manifest
                .permissions
                .tools
                .iter()
                .all(|tool| tool_names.contains(tool))
        })
        .map(|capability| capability.manifest.id.clone())
        .collect::<Vec<_>>();

    let allowed_tools = available_tools
        .iter()
        .filter(|tool| match task.primary_goal {
            PrimaryGoal::Answer | PrimaryGoal::Understand => {
                tool.permission_level == PermissionLevel::Read
            }
            PrimaryGoal::Modify | PrimaryGoal::Extend => true,
        })
        .map(|tool| tool.name.clone())
        .collect::<Vec<_>>();
    if allowed_tools.is_empty() {
        return OrchestrationDecision::Blocked(
            "no registered tool is available for an orchestrated plan".to_owned(),
        );
    }
    let primary_tool = available_tools
        .iter()
        .find(|tool| allowed_tools.contains(&tool.name))
        .expect("allowed_tools is non-empty");
    OrchestrationDecision::Plan(ExecutionPlan {
        plan_id: "orchestrate-1".to_owned(),
        primary_goal: primary_goal_name(task.primary_goal).to_owned(),
        selected_capabilities: selected,
        steps: vec![ExecutionStep {
            id: 1,
            title: "Execute through registered tool boundary".to_owned(),
            tool_name: Some(primary_tool.name.clone()),
            permission_level: Some(primary_tool.permission_level.clone()),
        }],
        allowed_tools,
        forbidden_tools: available_tools
            .into_iter()
            .filter(|tool| {
                matches!(
                    task.primary_goal,
                    PrimaryGoal::Answer | PrimaryGoal::Understand
                ) && tool.permission_level != PermissionLevel::Read
            })
            .map(|tool| tool.name)
            .collect(),
        done_when: task.done_when.description.clone(),
        fallback: "fall back to the existing AgentRuntime loop if planning cannot proceed"
            .to_owned(),
    })
}

fn adapt_orchestration_plan(
    task: &TaskCompilation,
    registry: &FileCapabilityRegistry,
    available_tools: Vec<opend_protocol::EngineActionDefinition>,
    plan: opend_orchestration_engine::OrchestrationPlan,
) -> ExecutionPlan {
    let tool_names = available_tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<BTreeSet<_>>();
    let selected = registry
        .active_candidates()
        .into_iter()
        .filter(|capability| {
            capability
                .manifest
                .permissions
                .tools
                .iter()
                .all(|tool| tool_names.contains(tool))
        })
        .map(|capability| capability.manifest.id.clone())
        .collect::<Vec<_>>();
    let allowed_tools = plan
        .workers
        .iter()
        .flat_map(|worker| worker.allowed_tools.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let forbidden_tools = plan
        .workers
        .iter()
        .flat_map(|worker| worker.forbidden_tools.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let steps =
        plan.nodes
            .iter()
            .enumerate()
            .map(|(index, node)| {
                let worker = node.worker_id.as_deref().and_then(|worker_id| {
                    plan.workers.iter().find(|worker| worker.id == worker_id)
                });
                ExecutionStep {
                    id: (index + 1) as u32,
                    title: worker
                        .map(|worker| worker.title.clone())
                        .unwrap_or_else(|| format!("{:?}", node.kind)),
                    tool_name: worker.and_then(|worker| worker.allowed_tools.first().cloned()),
                    permission_level: worker
                        .and_then(|worker| worker.allowed_tools.first())
                        .and_then(|name| available_tools.iter().find(|tool| tool.name == *name))
                        .map(|tool| tool.permission_level.clone()),
                }
            })
            .collect();
    ExecutionPlan {
        plan_id: plan.plan_id,
        primary_goal: primary_goal_name(task.primary_goal).to_owned(),
        selected_capabilities: selected,
        steps,
        allowed_tools,
        forbidden_tools,
        done_when: task.done_when.description.clone(),
        fallback: "fall back to the existing AgentRuntime loop if orchestration cannot proceed"
            .to_owned(),
    }
}

fn primary_goal_name(goal: PrimaryGoal) -> &'static str {
    match goal {
        PrimaryGoal::Modify => "modify",
        PrimaryGoal::Understand => "understand",
        PrimaryGoal::Answer => "answer",
        PrimaryGoal::Extend => "extend",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compile_task, ToolRegistry};
    use async_trait::async_trait;
    use opend_protocol::{EngineActionDefinition, EngineCall, EngineContext, EngineResult};
    use serde_json::json;
    use tempfile::tempdir;

    struct TestTools(Vec<EngineActionDefinition>);

    #[async_trait]
    impl ToolRegistry for TestTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            self.0.clone()
        }

        async fn execute(&self, _ctx: EngineContext, _call: EngineCall) -> EngineResult {
            EngineResult::ok("ok")
        }
    }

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

    fn registry_with_tool(tool_name: &str) -> FileCapabilityRegistry {
        let root = tempdir().unwrap();
        let cap = root.path().join("skill-a");
        std::fs::create_dir_all(&cap).unwrap();
        std::fs::write(
            cap.join("capability.yaml"),
            format!(
                "id: skill-a\ntype: skill\nname: Skill A\npermissions:\n  tools:\n    - {tool_name}\n"
            ),
        )
        .unwrap();
        FileCapabilityRegistry::load(Some(root.path()), &[tool(tool_name, PermissionLevel::Read)])
    }

    #[test]
    fn assist_does_not_select_capability_with_missing_tool() {
        let registry = registry_with_tool("read_file");
        let tools = TestTools(Vec::new());
        let assist = build_assist_context(&registry, &tools);

        assert!(assist.selected_capabilities.is_empty());
        assert_eq!(assist.rejected_capabilities, vec!["skill-a"]);
    }

    #[test]
    fn orchestrator_filters_write_tools_for_understand_tasks() {
        let registry = registry_with_tool("read_file");
        let tools = TestTools(vec![
            tool("read_file", PermissionLevel::Read),
            tool("write_file", PermissionLevel::Write),
        ]);
        let task = compile_task("analyze the project without changing code");

        let decision =
            plan_orchestration(CapabilityRuntimeMode::Orchestrate, &task, &registry, &tools);

        let OrchestrationDecision::Plan(plan) = decision else {
            panic!("expected plan");
        };
        assert_eq!(plan.allowed_tools, vec!["read_file"]);
        assert_eq!(plan.forbidden_tools, vec!["write_file"]);
    }

    #[test]
    fn observe_mode_does_not_plan() {
        let registry = registry_with_tool("read_file");
        let tools = TestTools(vec![tool("read_file", PermissionLevel::Read)]);
        let decision = plan_orchestration(
            CapabilityRuntimeMode::Observe,
            &compile_task("explain the project"),
            &registry,
            &tools,
        );

        assert_eq!(decision, OrchestrationDecision::Disabled);
    }
}
