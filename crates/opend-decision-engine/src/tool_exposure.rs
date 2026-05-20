//! Runtime tool exposure policy for the su1 execution contract.

use crate::{CapabilityMap, NextActionKind, PrimaryGoal, TaskCompilation};
use opend_protocol::{EngineActionDefinition, PermissionLevel};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HiddenToolReason {
    DynamicToolNotEligible,
    DynamicToolExecutionDeferred,
    BroadWebSearchUnavailable,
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
    let expose_read_only = matches!(
        input.task.next_action.kind,
        NextActionKind::InspectWorkspace
    );
    let expose_read_or_execute = matches!(input.task.next_action.kind, NextActionKind::Diagnose);
    let expose_all_registered = matches!(
        input.task.next_action.kind,
        NextActionKind::ModifyWorkspace | NextActionKind::ResearchCapabilityGap
    );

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

        if is_broad_web_search_unavailable_tool(tool) {
            hidden.push(HiddenTool {
                name: tool.name.clone(),
                reason: HiddenToolReason::BroadWebSearchUnavailable,
            });
            continue;
        }

        if expose_all_registered
            || (expose_read_only && exposes_read_capability(tool))
            || (expose_read_or_execute && exposes_read_or_execute_capability(tool))
        {
            exposed.push(tool.clone());
        }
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

fn exposes_read_capability(tool: &EngineActionDefinition) -> bool {
    if tool.capability_tags.is_empty() {
        return tool.permission_level == PermissionLevel::Read;
    }
    has_read_capability_tag(tool) && !has_mutating_capability_tag(tool)
}

fn exposes_read_or_execute_capability(tool: &EngineActionDefinition) -> bool {
    if tool.capability_tags.is_empty() {
        return matches!(
            tool.permission_level,
            PermissionLevel::Read | PermissionLevel::Execute
        );
    }
    (has_read_capability_tag(tool) || has_execute_capability_tag(tool))
        && !has_write_capability_tag(tool)
}

fn has_read_capability_tag(tool: &EngineActionDefinition) -> bool {
    tool.capability_tags.iter().any(|tag| {
        matches!(
            tag.as_str(),
            "project.read"
                | "project.write.preview"
                | "web.search"
                | "web.fetch"
                | "web.fetch.browser"
                | "data.refine"
                | "document.read"
                | "session.memory"
        )
    })
}

fn is_broad_web_search_unavailable_tool(tool: &EngineActionDefinition) -> bool {
    tool.capability_tags
        .iter()
        .any(|tag| tag == "web.search.unavailable")
}

fn has_execute_capability_tag(tool: &EngineActionDefinition) -> bool {
    tool.capability_tags
        .iter()
        .any(|tag| tag == "command.execute")
}

fn has_write_capability_tag(tool: &EngineActionDefinition) -> bool {
    tool.capability_tags.iter().any(|tag| {
        matches!(
            tag.as_str(),
            "project.write" | "document.generate" | "image.generate"
        )
    })
}

fn has_mutating_capability_tag(tool: &EngineActionDefinition) -> bool {
    has_write_capability_tag(tool)
        || has_execute_capability_tag(tool)
        || has_plugin_capability_tag(tool)
}

fn has_plugin_capability_tag(tool: &EngineActionDefinition) -> bool {
    tool.capability_tags.iter().any(|tag| tag == "plugin.call")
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
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
        }
    }

    fn tagged_tool(
        name: &str,
        permission_level: PermissionLevel,
        tags: &[&str],
    ) -> EngineActionDefinition {
        tool(name, permission_level).with_capability_tags(tags.iter().copied())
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
        task.next_action.kind = NextActionKind::ModifyWorkspace;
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
    fn tool_exposure_hides_tools_for_direct_answer_tasks() {
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("run_command", PermissionLevel::Execute),
        ];
        let task = compile_task("hello");
        let policy = DynamicToolPolicyInput::default();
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

        assert!(exposure.tools.is_empty());
    }

    #[test]
    fn tool_exposure_allows_read_and_execute_tools_for_diagnosis_tasks() {
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("write_file", PermissionLevel::Write),
            tool("run_command", PermissionLevel::Execute),
        ];
        let task = compile_task("analyze the project without changing code");
        let policy = DynamicToolPolicyInput::default();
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
            vec!["read_file", "run_command"]
        );
    }

    #[test]
    fn tool_exposure_prefers_capability_tags_over_permission_fallback() {
        let tools = vec![
            tagged_tool("network_reader", PermissionLevel::Execute, &["web.fetch"]),
            tagged_tool(
                "browser_reader",
                PermissionLevel::Read,
                &["web.fetch.browser"],
            ),
            tagged_tool(
                "misclassified_writer",
                PermissionLevel::Read,
                &["project.write"],
            ),
            tagged_tool("plugin_reader", PermissionLevel::Read, &["plugin.call"]),
            tool("legacy_reader", PermissionLevel::Read),
        ];
        let task = compile_task("inspect the project context");
        let policy = DynamicToolPolicyInput::default();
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
            vec!["network_reader", "browser_reader", "legacy_reader"]
        );
    }

    #[test]
    fn tool_exposure_hides_unavailable_broad_search_but_keeps_fetch_and_local_search() {
        let tools = vec![
            tagged_tool(
                "search_research",
                PermissionLevel::Read,
                &["web.search", "web.search.unavailable"],
            ),
            tagged_tool("web_open_page", PermissionLevel::Read, &["web.fetch"]),
            tagged_tool(
                "web_open_page_browser",
                PermissionLevel::Read,
                &["web.fetch.browser"],
            ),
            tagged_tool(
                "search_local_index",
                PermissionLevel::Read,
                &["project.read", "search.local"],
            ),
        ];
        let task = compile_task("inspect docs without changing code");
        let policy = DynamicToolPolicyInput::default();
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
                "web_open_page",
                "web_open_page_browser",
                "search_local_index"
            ]
        );
        assert_eq!(
            exposure.hidden_tools,
            vec![HiddenTool {
                name: "search_research".to_owned(),
                reason: HiddenToolReason::BroadWebSearchUnavailable,
            }]
        );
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
