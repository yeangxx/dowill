//! Pure runtime decision contracts for OpenD.
//!
//! The decision engine evaluates intent, available capabilities, tool exposure,
//! workflow triggers, code-run triggers, and completion evidence. It does not
//! execute tools, call models, read files, write files, emit events, or bypass
//! permission checks.

mod capability_map;
mod code_step_runner;
mod completion_evidence;
mod evidence_policy;
mod execution_graph;
mod intent_policy;
mod intent_signals;
mod task_compilation;
mod tool_exposure;

pub use capability_map::*;
pub use code_step_runner::*;
pub use completion_evidence::*;
pub use evidence_policy::*;
pub use execution_graph::*;
pub use intent_policy::*;
pub use task_compilation::*;
pub use tool_exposure::*;

use opend_engine::{EngineDescriptor, RegisteredTool};
use opend_protocol::EngineActionDefinition;
use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub struct DecisionInput<'a> {
    pub user_request: &'a str,
    pub task: &'a TaskCompilation,
    pub tools: &'a [EngineActionDefinition],
    pub engine_descriptors: &'a [EngineDescriptor],
    pub registered_tools: &'a [RegisteredTool],
    pub dynamic_policy: &'a DynamicToolPolicyInput,
    pub project_root: Option<&'a Path>,
    pub intent: Option<&'a CompiledIntent>,
    pub evidence: &'a CompletionEvidence,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeDecision {
    pub task: TaskCompilation,
    pub capability_map: CapabilityMap,
    pub tool_exposure: ToolExposure,
    pub execution_graph: ExecutionGraphTriggerDecision,
    pub code_step: StepRunnerTriggerDecision,
    pub completion: CompletionDecision,
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct DecisionEngine;

impl DecisionEngine {
    pub fn new() -> Self {
        Self
    }

    pub fn decide_runtime(&self, input: DecisionInput<'_>) -> RuntimeDecision {
        let capability_map = build_capability_map_with_engine_metadata(
            CapabilityMapInput {
                tools: input.tools,
                dynamic_policy: input.dynamic_policy,
                project_root: input.project_root,
                task: input.task,
            },
            CapabilityMapEngineMetadata {
                descriptors: input.engine_descriptors,
                registered_tools: input.registered_tools,
            },
        );
        let needs_web_research = input.intent.is_some_and(|intent| intent.needs_web_research)
            || task_needs_web_research(input.task);
        let needs_draft_or_replan = input.intent.is_some_and(|intent| {
            intent.needs_tool_draft || intent.needs_skill_draft || intent.capability_gap
        });
        let tool_exposure = exposed_tools_for_task(ToolExposureInput {
            tools: input.tools,
            task: input.task,
            capability_map: &capability_map,
            needs_web_research,
        });
        let execution_graph = trigger_execution_graph(ExecutionGraphTriggerInput {
            user_request: input.user_request,
            task: input.task,
            capability_map: &capability_map,
            needs_web_research,
            needs_draft_or_replan,
        });
        let code_step = trigger_code_step_runner(StepRunnerTriggerInput {
            user_request: input.user_request,
            task: input.task,
            tools: input.tools,
            execution_graph_triggered: execution_graph.should_enter,
        });
        let completion = completion_decision(input.task, input.evidence, None);
        let reasons = runtime_reasons(
            &capability_map,
            &tool_exposure,
            &execution_graph,
            &code_step,
            completion,
        );

        RuntimeDecision {
            task: input.task.clone(),
            capability_map,
            tool_exposure,
            execution_graph,
            code_step,
            completion,
            reasons,
        }
    }
}

fn runtime_reasons(
    capability_map: &CapabilityMap,
    tool_exposure: &ToolExposure,
    execution_graph: &ExecutionGraphTriggerDecision,
    code_step: &StepRunnerTriggerDecision,
    completion: CompletionDecision,
) -> Vec<String> {
    let mut reasons = Vec::new();
    if !capability_map.unknowns.is_empty() {
        reasons.push("capability_map_has_unknowns".to_owned());
    }
    if !tool_exposure.hidden_tools.is_empty() {
        reasons.push("tools_hidden_by_exposure_policy".to_owned());
    }
    reasons.extend(
        execution_graph
            .reasons
            .iter()
            .map(|reason| format!("execution_graph:{reason}")),
    );
    reasons.extend(
        code_step
            .reasons
            .iter()
            .map(|reason| format!("code_step:{reason}")),
    );
    if completion != CompletionDecision::Complete {
        reasons.push(format!("completion:{completion:?}"));
    }
    reasons
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_engine::{
        EngineDescriptor, EngineHealth, EngineId, EngineKind, EngineSideEffect, RegisteredTool,
    };
    use opend_protocol::PermissionLevel;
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

    fn dynamic_tool(name: &str, permission_level: PermissionLevel) -> EngineActionDefinition {
        tool(name, permission_level).with_capability_tags(["plugin.call", "tool.dynamic.manage"])
    }

    fn descriptor(id: &str, kind: EngineKind) -> EngineDescriptor {
        EngineDescriptor {
            id: EngineId::from(id),
            kind,
            display_name: id.to_owned(),
            version: "test".to_owned(),
            capabilities: Vec::new(),
            permission_profile: vec![PermissionLevel::Read],
            side_effects: vec![EngineSideEffect::Read],
            health: EngineHealth::Healthy,
        }
    }

    fn registered_tool(
        name: &str,
        owner: &str,
        permission_level: PermissionLevel,
    ) -> RegisteredTool {
        RegisteredTool {
            definition: tool(name, permission_level),
            owner: EngineId::from(owner),
        }
    }

    fn decide<'a>(
        user_request: &'a str,
        task: &'a TaskCompilation,
        tools: &'a [EngineActionDefinition],
        policy: &'a DynamicToolPolicyInput,
        intent: Option<&'a CompiledIntent>,
        evidence: &'a CompletionEvidence,
    ) -> RuntimeDecision {
        DecisionEngine::new().decide_runtime(DecisionInput {
            user_request,
            task,
            tools,
            engine_descriptors: &[],
            registered_tools: &[],
            dynamic_policy: policy,
            project_root: None,
            intent,
            evidence,
        })
    }

    #[test]
    fn analysis_task_exposes_read_tools_and_skips_code_step() {
        let request = "analyze the project without changing code";
        let task = compile_task(request);
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("write_file", PermissionLevel::Write),
        ];
        let decision = decide(
            request,
            &task,
            &tools,
            &DynamicToolPolicyInput::default(),
            None,
            &CompletionEvidence::default(),
        );

        assert!(!decision.code_step.should_enter);
        assert!(decision
            .tool_exposure
            .tools
            .iter()
            .any(|tool| tool.name == "read_file"));
    }

    #[test]
    fn modify_code_task_enters_code_step_and_requires_evidence() {
        let request = "fix src/main.rs bug and run tests";
        let mut task = compile_task(request);
        task.primary_goal = PrimaryGoal::Modify;
        task.target.kind = TaskTargetKind::Code;
        let tools = vec![tool("run_command", PermissionLevel::Execute)];
        let decision = decide(
            request,
            &task,
            &tools,
            &DynamicToolPolicyInput::default(),
            None,
            &CompletionEvidence::default(),
        );

        assert!(decision.code_step.should_enter);
        assert_eq!(decision.completion, CompletionDecision::NeedsToolEvidence);
    }

    #[test]
    fn style_transform_request_exposes_workspace_tools() {
        let request = "把个人日程改为google风格";
        let task = compile_task(request);
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("write_file", PermissionLevel::Write),
        ];
        let decision = decide(
            request,
            &task,
            &tools,
            &DynamicToolPolicyInput::default(),
            None,
            &CompletionEvidence::default(),
        );

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Modify);
        assert!(decision
            .tool_exposure
            .tools
            .iter()
            .any(|tool| tool.name == "read_file"));
        assert!(decision
            .tool_exposure
            .tools
            .iter()
            .any(|tool| tool.name == "write_file"));
        assert_eq!(decision.completion, CompletionDecision::NeedsToolEvidence);
    }

    #[test]
    fn external_capability_gap_enters_graph_without_dynamic_invoke() {
        let request = "create a tool for a not integrated external api to generate video";
        let mut task = compile_task(request);
        task.primary_goal = PrimaryGoal::Extend;
        task.allow_dynamic_tool = false;
        let intent = CompiledIntent {
            primary_goal: IntentPrimaryGoal::Extend,
            requested_artifact: Some("video".to_owned()),
            capability_gap: true,
            needs_web_research: true,
            needs_skill_draft: true,
            needs_tool_draft: true,
            allow_dynamic_tool_requested: true,
            confidence: 0.8,
            evidence: vec!["external video capability".to_owned()],
            next_action: IntentNextAction::ResearchCapabilityGap,
        };
        let tools = vec![
            dynamic_tool("tool_registry_invoke", PermissionLevel::Execute),
            dynamic_tool("tool_factory_install", PermissionLevel::Execute),
        ];
        let decision = decide(
            request,
            &task,
            &tools,
            &DynamicToolPolicyInput::default(),
            Some(&intent),
            &CompletionEvidence::default(),
        );

        assert!(decision.execution_graph.should_enter);
        assert!(decision
            .tool_exposure
            .hidden_tools
            .iter()
            .any(|tool| tool.name == "tool_registry_invoke"));
    }

    #[test]
    fn disabled_dynamic_tools_allow_research_but_not_install_or_invoke() {
        let request = "create a tool for a not integrated external api";
        let mut task = compile_task(request);
        task.primary_goal = PrimaryGoal::Extend;
        task.allow_dynamic_tool = true;
        let tools = vec![
            dynamic_tool("tool_discovery_analysis", PermissionLevel::Read),
            dynamic_tool("tool_factory_install", PermissionLevel::Execute),
            dynamic_tool("tool_registry_invoke", PermissionLevel::Execute),
        ];
        let decision = decide(
            request,
            &task,
            &tools,
            &DynamicToolPolicyInput::default(),
            None,
            &CompletionEvidence::default(),
        );

        assert!(decision.execution_graph.should_enter);
        assert_eq!(decision.tool_exposure.tools.len(), 0);
        assert_eq!(decision.tool_exposure.hidden_tools.len(), 3);
    }

    #[test]
    fn engine_metadata_maps_core_engine_capabilities() {
        let request = "research docs and modify code";
        let task = compile_task(request);
        let tools = vec![
            tool("lookup_reference", PermissionLevel::Read),
            tool("run_project_tests", PermissionLevel::Execute),
            tool("edit_workspace", PermissionLevel::Write),
            tool("read_document", PermissionLevel::Read),
        ];
        let descriptors = vec![
            descriptor("search", EngineKind::Search),
            descriptor("command", EngineKind::Command),
            descriptor("file", EngineKind::File),
            descriptor("document", EngineKind::Document),
        ];
        let registered = vec![
            registered_tool("lookup_reference", "search", PermissionLevel::Read),
            registered_tool("run_project_tests", "command", PermissionLevel::Execute),
            registered_tool("edit_workspace", "file", PermissionLevel::Write),
            registered_tool("read_document", "document", PermissionLevel::Read),
        ];

        let decision = DecisionEngine::new().decide_runtime(DecisionInput {
            user_request: request,
            task: &task,
            tools: &tools,
            engine_descriptors: &descriptors,
            registered_tools: &registered,
            dynamic_policy: &DynamicToolPolicyInput::default(),
            project_root: None,
            intent: None,
            evidence: &CompletionEvidence::default(),
        });

        assert!(decision
            .capability_map
            .groups
            .contains(&CapabilityGroup::WebRead));
        assert!(decision
            .capability_map
            .groups
            .contains(&CapabilityGroup::CommandExecution));
        assert!(decision
            .capability_map
            .groups
            .contains(&CapabilityGroup::CodeModify));
        assert!(decision
            .capability_map
            .groups
            .contains(&CapabilityGroup::DocumentRead));
    }
}
