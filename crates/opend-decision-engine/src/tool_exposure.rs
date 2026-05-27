//! Runtime tool exposure policy for the su1 execution contract.

use crate::{
    compile_runtime_intent_contract, CapabilityMap, NextActionKind, PrimaryGoal,
    RuntimeIntentContract, TaskCompilation, TaskConstraintKind,
};
use opend_protocol::{capability_tag, EngineActionDefinition, PermissionLevel};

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
    pub needs_web_research: bool,
}

pub fn exposed_tools_for_task(input: ToolExposureInput<'_>) -> ToolExposure {
    let contract = compile_runtime_intent_contract(input.task, None);
    exposed_tools_for_contract(input, &contract)
}

pub fn exposed_tools_for_contract(
    input: ToolExposureInput<'_>,
    contract: &RuntimeIntentContract,
) -> ToolExposure {
    let mut exposed = Vec::new();
    let mut hidden = Vec::new();
    let no_modification = input
        .task
        .constraints
        .iter()
        .any(|constraint| constraint.kind == TaskConstraintKind::NoModification);
    let expose_read_only = matches!(
        input.task.next_action.kind,
        NextActionKind::InspectWorkspace
    ) || (matches!(input.task.next_action.kind, NextActionKind::Diagnose)
        && (no_modification
            || contract_forbids_capability(contract, capability_tag::COMMAND_EXECUTE)));
    let expose_read_or_execute = matches!(input.task.next_action.kind, NextActionKind::Diagnose)
        && !no_modification
        && !contract_forbids_capability(contract, capability_tag::COMMAND_EXECUTE);
    let expose_all_registered = matches!(
        input.task.next_action.kind,
        NextActionKind::ModifyWorkspace | NextActionKind::ResearchCapabilityGap
    );

    for tool in input.tools {
        if is_dynamic_tool_management_tool(tool) {
            if can_expose_dynamic_tool(tool, input.task, input.capability_map) {
                exposed.push(tool.clone());
            } else {
                hidden.push(HiddenTool {
                    name: tool.name.clone(),
                    reason: if tool.permission_level != PermissionLevel::Read {
                        HiddenToolReason::DynamicToolExecutionDeferred
                    } else {
                        HiddenToolReason::DynamicToolNotEligible
                    },
                });
            }
            continue;
        }

        if is_broad_web_search_unavailable_tool(tool)
            && !(contract.fresh_external_evidence_required && exposes_read_capability(tool))
        {
            hidden.push(HiddenTool {
                name: tool.name.clone(),
                reason: HiddenToolReason::BroadWebSearchUnavailable,
            });
            continue;
        }

        if tool_is_forbidden_by_contract(tool, contract) {
            continue;
        }

        if (expose_all_registered && tool_is_supported_by_contract(tool, contract))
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

fn can_expose_dynamic_tool(
    tool: &EngineActionDefinition,
    task: &TaskCompilation,
    capability_map: &CapabilityMap,
) -> bool {
    if task.primary_goal != PrimaryGoal::Extend
        || !task.allow_dynamic_tool
        || !capability_map.dynamic_tool_policy.eligible_for_current_task
    {
        return false;
    }

    is_dynamic_tool_management_tool(tool)
}

fn contract_forbids_capability(contract: &RuntimeIntentContract, capability: &str) -> bool {
    contract
        .forbidden_capability_tags
        .iter()
        .any(|tag| tag == capability)
}

fn tool_is_forbidden_by_contract(
    tool: &EngineActionDefinition,
    contract: &RuntimeIntentContract,
) -> bool {
    if tool.capability_tags.iter().any(|tag| {
        contract
            .forbidden_capability_tags
            .iter()
            .any(|forbidden| forbidden == tag)
    }) {
        return true;
    }

    if tool.capability_tags.is_empty() {
        return match tool.permission_level {
            PermissionLevel::Write => {
                contract_forbids_capability(contract, capability_tag::PROJECT_WRITE)
                    || contract_forbids_capability(contract, capability_tag::DOCUMENT_GENERATE)
                    || contract_forbids_capability(contract, capability_tag::IMAGE_GENERATE)
            }
            PermissionLevel::Execute => {
                contract_forbids_capability(contract, capability_tag::COMMAND_EXECUTE)
            }
            PermissionLevel::Read => false,
        };
    }

    false
}

fn tool_is_supported_by_contract(
    tool: &EngineActionDefinition,
    contract: &RuntimeIntentContract,
) -> bool {
    if tool.capability_tags.is_empty() {
        return true;
    }

    let contract_requires = |capability: &str| {
        contract
            .required_capability_tags
            .iter()
            .any(|required| required == capability)
    };

    for gated in [
        capability_tag::COMMAND_EXECUTE,
        capability_tag::PLUGIN_CALL,
        capability_tag::DOCUMENT_GENERATE,
        capability_tag::IMAGE_GENERATE,
    ] {
        if tool.capability_tags.iter().any(|tag| tag == gated) && !contract_requires(gated) {
            return false;
        }
    }

    if tool.capability_tags.iter().any(|tag| {
        contract
            .required_capability_tags
            .iter()
            .any(|required| required == tag)
    }) {
        return true;
    }

    tool.capability_tags
        .iter()
        .any(|tag| matches_support_capability(tag.as_str()))
}

fn matches_support_capability(tag: &str) -> bool {
    matches!(
        tag,
        capability_tag::PROJECT_READ
            | capability_tag::PROJECT_WRITE_PREVIEW
            | capability_tag::WEB_SEARCH
            | capability_tag::WEB_FETCH
            | capability_tag::WEB_FETCH_BROWSER
            | capability_tag::DATA_REFINE
            | capability_tag::DOCUMENT_READ
            | capability_tag::SESSION_MEMORY
    )
}

pub fn is_dynamic_tool_management_tool(tool: &EngineActionDefinition) -> bool {
    tool.capability_tags
        .iter()
        .any(|tag| tag == capability_tag::TOOL_DYNAMIC_MANAGE)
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
            capability_tag::PROJECT_READ
                | capability_tag::PROJECT_WRITE_PREVIEW
                | capability_tag::WEB_SEARCH
                | capability_tag::WEB_FETCH
                | capability_tag::WEB_FETCH_BROWSER
                | capability_tag::DATA_REFINE
                | capability_tag::DOCUMENT_READ
                | capability_tag::SESSION_MEMORY
        )
    })
}

fn is_broad_web_search_unavailable_tool(tool: &EngineActionDefinition) -> bool {
    tool.capability_tags
        .iter()
        .any(|tag| tag == capability_tag::WEB_SEARCH_UNAVAILABLE)
}

fn has_execute_capability_tag(tool: &EngineActionDefinition) -> bool {
    tool.capability_tags
        .iter()
        .any(|tag| tag == capability_tag::COMMAND_EXECUTE)
}

fn has_write_capability_tag(tool: &EngineActionDefinition) -> bool {
    tool.capability_tags.iter().any(|tag| {
        matches!(
            tag.as_str(),
            capability_tag::PROJECT_WRITE
                | capability_tag::DOCUMENT_GENERATE
                | capability_tag::IMAGE_GENERATE
        )
    })
}

fn has_mutating_capability_tag(tool: &EngineActionDefinition) -> bool {
    has_write_capability_tag(tool)
        || has_execute_capability_tag(tool)
        || has_plugin_capability_tag(tool)
}

fn has_plugin_capability_tag(tool: &EngineActionDefinition) -> bool {
    tool.capability_tags
        .iter()
        .any(|tag| tag == capability_tag::PLUGIN_CALL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        build_capability_map, compile_task, CapabilityMapInput, DynamicToolPolicyInput,
        PrimaryGoal, TaskConstraint, TaskConstraintKind, TaskTargetKind,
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

    fn dynamic_tool(name: &str, permission_level: PermissionLevel) -> EngineActionDefinition {
        tagged_tool(
            name,
            permission_level,
            &["plugin.call", "tool.dynamic.manage"],
        )
    }

    fn inspect_task() -> TaskCompilation {
        let mut task = compile_task("opaque user request");
        task.primary_goal = PrimaryGoal::Understand;
        task.target.kind = TaskTargetKind::Project;
        task.next_action.kind = NextActionKind::InspectWorkspace;
        task
    }

    fn diagnose_task(no_modification: bool) -> TaskCompilation {
        let mut task = compile_task("opaque user request");
        task.primary_goal = PrimaryGoal::Understand;
        task.target.kind = TaskTargetKind::Code;
        task.next_action.kind = NextActionKind::Diagnose;
        if no_modification {
            task.constraints.push(TaskConstraint {
                kind: TaskConstraintKind::NoModification,
                description: "Do not modify workspace files.".to_owned(),
            });
        }
        task
    }

    fn modify_task(target: TaskTargetKind) -> TaskCompilation {
        let mut task = compile_task("opaque user request");
        task.primary_goal = PrimaryGoal::Modify;
        task.target.kind = target;
        task.next_action.kind = NextActionKind::ModifyWorkspace;
        task
    }

    #[test]
    fn tool_exposure_hides_dynamic_factory_tools_for_modify_tasks() {
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            dynamic_tool("tool_discovery_analysis", PermissionLevel::Read),
            dynamic_tool("tool_factory_install", PermissionLevel::Execute),
            dynamic_tool("tool_registry_invoke", PermissionLevel::Execute),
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
            needs_web_research: false,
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
            needs_web_research: false,
        });

        assert!(exposure.tools.is_empty());
    }

    #[test]
    fn tool_exposure_allows_only_read_tools_for_no_modification_diagnosis_tasks() {
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("write_file", PermissionLevel::Write),
            tool("run_command", PermissionLevel::Execute),
        ];
        let task = diagnose_task(true);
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
            needs_web_research: false,
        });

        assert_eq!(
            exposure
                .tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read_file"]
        );
    }

    #[test]
    fn tool_exposure_allows_read_and_execute_tools_for_unconstrained_diagnosis_tasks() {
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("write_file", PermissionLevel::Write),
            tool("run_command", PermissionLevel::Execute),
        ];
        let mut task = compile_task("diagnose the failing project tests");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::Diagnose;
        task.constraints
            .retain(|constraint| constraint.kind != TaskConstraintKind::NoModification);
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
            needs_web_research: false,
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
    fn tool_exposure_allows_read_tools_for_explicit_workspace_search() {
        let tools = vec![
            tagged_tool("read_file", PermissionLevel::Read, &["project.read"]),
            tagged_tool(
                "search_local_index",
                PermissionLevel::Read,
                &["project.read", "search.local"],
            ),
            tagged_tool("write_file", PermissionLevel::Write, &["project.write"]),
            tagged_tool(
                "run_command",
                PermissionLevel::Execute,
                &["command.execute"],
            ),
        ];
        let task = inspect_task();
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
            needs_web_research: false,
        });

        assert_eq!(
            exposure
                .tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read_file", "search_local_index"]
        );
    }

    #[test]
    fn tool_exposure_allows_registered_write_tools_for_explicit_modify() {
        let tools = vec![
            tagged_tool("read_file", PermissionLevel::Read, &["project.read"]),
            tagged_tool("write_file", PermissionLevel::Write, &["project.write"]),
            tagged_tool("apply_patch", PermissionLevel::Write, &["project.write"]),
        ];
        let task = modify_task(TaskTargetKind::Code);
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
            needs_web_research: false,
        });

        assert_eq!(
            exposure
                .tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read_file", "write_file", "apply_patch"]
        );
    }

    #[test]
    fn tool_exposure_hides_unrequired_command_plugin_and_artifact_tools_for_file_modify() {
        let tools = vec![
            tagged_tool("read_file", PermissionLevel::Read, &["project.read"]),
            tagged_tool("write_file", PermissionLevel::Write, &["project.write"]),
            tagged_tool(
                "run_command",
                PermissionLevel::Execute,
                &["command.execute"],
            ),
            tagged_tool("plugin_reader", PermissionLevel::Read, &["plugin.call"]),
            tagged_tool(
                "document_writer",
                PermissionLevel::Write,
                &["document.generate"],
            ),
            tagged_tool("image_writer", PermissionLevel::Write, &["image.generate"]),
        ];
        let mut task = compile_task("update the notes file");
        task.primary_goal = PrimaryGoal::Modify;
        task.target.kind = TaskTargetKind::File;
        task.next_action.kind = NextActionKind::ModifyWorkspace;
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
            needs_web_research: false,
        });

        assert_eq!(
            exposure
                .tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read_file", "write_file"]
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
        let task = inspect_task();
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
            needs_web_research: false,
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
        let task = inspect_task();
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
            needs_web_research: false,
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
    fn tool_exposure_keeps_broad_search_for_explicit_fresh_web_research() {
        let tools = vec![
            tagged_tool(
                "web_research",
                PermissionLevel::Read,
                &["web.search", "web.search.unavailable"],
            ),
            tagged_tool("web_open_page", PermissionLevel::Read, &["web.fetch"]),
            tagged_tool(
                "search_local_index",
                PermissionLevel::Read,
                &["project.read", "search.local"],
            ),
            tagged_tool("write_file", PermissionLevel::Write, &["project.write"]),
        ];
        let mut task = compile_task("current external source evidence");
        task.primary_goal = PrimaryGoal::Understand;
        task.next_action.kind = NextActionKind::InspectWorkspace;
        task.target.kind = TaskTargetKind::ExternalCapability;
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
            needs_web_research: true,
        });

        assert_eq!(
            exposure
                .tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["web_research", "web_open_page", "search_local_index"]
        );
        assert!(exposure.hidden_tools.is_empty());
    }

    #[test]
    fn tool_exposure_allows_dynamic_tools_only_for_eligible_extend_tasks() {
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            dynamic_tool("tool_discovery_analysis", PermissionLevel::Read),
            dynamic_tool("tool_factory_install", PermissionLevel::Execute),
            dynamic_tool("tool_registry_invoke", PermissionLevel::Execute),
        ];
        let mut task = compile_task("create a tool for a not integrated external api");
        task.primary_goal = PrimaryGoal::Extend;
        task.target.kind = TaskTargetKind::ExternalCapability;
        task.next_action.kind = NextActionKind::ResearchCapabilityGap;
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
            needs_web_research: false,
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
