//! Runtime tool exposure policy for the su1 execution contract.

use crate::{CapabilityMap, PrimaryGoal, TaskCompilation};
use opend_protocol::EngineActionDefinition;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HiddenToolReason {
    DynamicToolNotEligible,
    DynamicToolExecutionDeferred,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HiddenTool {
    pub name: String,
    pub reason: HiddenToolReason,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolExposure {
    pub tools: Vec<EngineActionDefinition>,
    pub hidden_tools: Vec<HiddenTool>,
}

#[derive(Clone, Copy, Debug)]
pub struct ToolExposureInput<'a> {
    pub tools: &'a [EngineActionDefinition],
    pub task: &'a TaskCompilation,
    pub capability_map: &'a CapabilityMap,
}

pub fn exposed_tools_for_task(input: ToolExposureInput<'_>) -> ToolExposure {
    let mut exposed = Vec::new();
    let mut hidden = Vec::new();

    for tool in input.tools {
        if is_dynamic_factory_tool_name(&tool.name) {
            if can_expose_dynamic_tool(&tool.name, input.task, input.capability_map) {
                exposed.push(tool.clone());
            } else {
                hidden.push(HiddenTool {
                    name: tool.name.clone(),
                    reason: if matches!(
                        tool.name.as_str(),
                        "tool_factory_install" | "tool_registry_invoke"
                    ) {
                        HiddenToolReason::DynamicToolExecutionDeferred
                    } else {
                        HiddenToolReason::DynamicToolNotEligible
                    },
                });
            }
            continue;
        }

        exposed.push(tool.clone());
    }

    ToolExposure {
        tools: exposed,
        hidden_tools: hidden,
    }
}

pub fn is_dynamic_factory_tool_name(name: &str) -> bool {
    matches!(
        name,
        "tool_discovery_analysis"
            | "tool_factory_install"
            | "tool_registry_list"
            | "tool_registry_invoke"
    )
}

fn can_expose_dynamic_tool(
    name: &str,
    task: &TaskCompilation,
    capability_map: &CapabilityMap,
) -> bool {
    if task.primary_goal != PrimaryGoal::Extend
        || !task.allow_dynamic_tool
        || !capability_map.dynamic_tool_policy.eligible_for_current_task
    {
        return false;
    }

    is_dynamic_factory_tool_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        build_capability_map, compile_task, CapabilityMapInput, DynamicToolPolicyInput, PrimaryGoal,
    };
    use opend_protocol::{EngineActionDefinition, PermissionLevel};
    use serde_json::json;

    fn tool(name: &str, permission_level: PermissionLevel) -> EngineActionDefinition {
        EngineActionDefinition {
            name: name.to_owned(),
            description: String::new(),
            input_schema: json!({"type": "object"}),
            permission_level,
        }
    }

    #[test]
    fn tool_exposure_hides_dynamic_factory_tools_for_modify_tasks() {
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("tool_discovery_analysis", PermissionLevel::Read),
            tool("tool_factory_install", PermissionLevel::Execute),
            tool("tool_registry_invoke", PermissionLevel::Execute),
        ];
        let mut task = compile_task("implement the config change");
        task.primary_goal = PrimaryGoal::Modify;
        task.allow_dynamic_tool = false;
        let policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };
        let capability_map = build_capability_map(CapabilityMapInput {
            tools: &tools,
            dynamic_policy: &policy,
            project_root: None,
            task: &task,
        });

        let exposure = exposed_tools_for_task(ToolExposureInput {
            tools: &tools,
            task: &task,
            capability_map: &capability_map,
        });

        assert_eq!(
            exposure
                .tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read_file"]
        );
        assert_eq!(exposure.hidden_tools.len(), 3);
    }

    #[test]
    fn tool_exposure_allows_dynamic_tools_only_for_eligible_extend_tasks() {
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("tool_discovery_analysis", PermissionLevel::Read),
            tool("tool_factory_install", PermissionLevel::Execute),
            tool("tool_registry_invoke", PermissionLevel::Execute),
        ];
        let mut task = compile_task("create a tool for a not integrated external api");
        task.primary_goal = PrimaryGoal::Extend;
        task.allow_dynamic_tool = true;
        let policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };
        let capability_map = build_capability_map(CapabilityMapInput {
            tools: &tools,
            dynamic_policy: &policy,
            project_root: None,
            task: &task,
        });

        let exposure = exposed_tools_for_task(ToolExposureInput {
            tools: &tools,
            task: &task,
            capability_map: &capability_map,
        });

        assert_eq!(
            exposure
                .tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec![
                "read_file",
                "tool_discovery_analysis",
                "tool_factory_install",
                "tool_registry_invoke"
            ]
        );
        assert!(exposure.hidden_tools.is_empty());
    }
}
