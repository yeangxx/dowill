use crate::{
    is_dynamic_tool_management_tool, DynamicToolPolicyInput, PrimaryGoal, RuntimeIntentContract,
    TaskCompilation,
};
use opend_protocol::{capability_tag, EngineActionDefinition, EngineCall};
use serde_json::Value;

const CONFIRMED_CAPABILITY_GAP_ARG: &str = "confirmed_capability_gap";

pub(crate) fn plan_execution_exposed_tools_for_contract(
    tools: &[EngineActionDefinition],
    contract: &crate::RuntimeIntentContract,
) -> Vec<EngineActionDefinition> {
    tools
        .iter()
        .filter(|tool| {
            !broad_web_search_unavailable(tool)
                && !tool_forbidden_by_contract(tool, contract)
                && (!is_dynamic_tool_management_tool(tool)
                    || contract.capability_gap
                        && contract.required_capability_tags.iter().any(|tag| {
                            tag == capability_tag::TOOL_DYNAMIC_MANAGE
                                || tag == capability_tag::PLUGIN_CALL
                        }))
        })
        .cloned()
        .collect()
}

pub(crate) fn dynamic_factory_execution_allowed(
    tool: &EngineActionDefinition,
    task: &TaskCompilation,
    policy: &DynamicToolPolicyInput,
) -> bool {
    if task.primary_goal != PrimaryGoal::Extend
        || !task.allow_dynamic_tool
        || !policy.enable_dynamic_tool_creation
    {
        return false;
    }
    is_dynamic_tool_management_tool(tool)
}

pub(crate) fn attach_dynamic_factory_contract_confirmation(
    call: &EngineCall,
    tool: Option<&EngineActionDefinition>,
    task: &TaskCompilation,
    contract: &RuntimeIntentContract,
    policy: &DynamicToolPolicyInput,
) -> EngineCall {
    let Some(tool) = tool else {
        return call.clone();
    };
    if !accepts_runtime_capability_gap_confirmation(tool) {
        return call.clone();
    }

    let confirmed =
        contract.capability_gap && dynamic_factory_execution_allowed(tool, task, policy);
    let mut call = call.clone();
    if let Value::Object(arguments) = &mut call.arguments {
        arguments.insert(
            CONFIRMED_CAPABILITY_GAP_ARG.to_owned(),
            Value::Bool(confirmed),
        );
    }
    call
}

fn accepts_runtime_capability_gap_confirmation(tool: &EngineActionDefinition) -> bool {
    is_dynamic_tool_management_tool(tool)
        && tool
            .input_schema
            .pointer("/properties/confirmed_capability_gap")
            .is_some()
}

fn broad_web_search_unavailable(tool: &EngineActionDefinition) -> bool {
    tool.capability_tags
        .iter()
        .any(|tag| tag == capability_tag::WEB_SEARCH_UNAVAILABLE)
}

fn tool_forbidden_by_contract(
    tool: &EngineActionDefinition,
    contract: &crate::RuntimeIntentContract,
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
            opend_protocol::PermissionLevel::Write => contract
                .forbidden_capability_tags
                .iter()
                .any(|tag| tag == capability_tag::PROJECT_WRITE),
            opend_protocol::PermissionLevel::Execute => contract
                .forbidden_capability_tags
                .iter()
                .any(|tag| tag == capability_tag::COMMAND_EXECUTE),
            opend_protocol::PermissionLevel::Read => false,
        };
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        compile_runtime_intent_contract, compile_runtime_intent_contract_with_analysis,
        compile_task, DoneWhen, NextAction, NextActionKind, RequirementAnalysisReport,
        RequirementTargetKind, RequirementWorkKind, TaskTarget, TaskTargetKind,
    };
    use opend_protocol::PermissionLevel;
    use serde_json::json;

    fn tool(name: &str, capability_tags: &[&str]) -> EngineActionDefinition {
        EngineActionDefinition::new(name, "", json!({"type": "object"}), PermissionLevel::Read)
            .with_capability_tags(capability_tags.iter().copied())
    }

    fn extend_task() -> crate::TaskCompilation {
        crate::TaskCompilation {
            primary_goal: PrimaryGoal::Extend,
            target: TaskTarget {
                kind: TaskTargetKind::ExternalCapability,
                description: "not integrated external API capability".to_owned(),
            },
            constraints: Vec::new(),
            missing_context: Vec::new(),
            evidence_requirements: Vec::new(),
            next_action: NextAction {
                kind: NextActionKind::ResearchCapabilityGap,
                description: "research capability gap".to_owned(),
            },
            allow_dynamic_tool: true,
            done_when: DoneWhen {
                description: "capability gap is handled".to_owned(),
            },
            confidence: 0.9,
            evidence: Vec::new(),
        }
    }

    fn extend_analysis() -> RequirementAnalysisReport {
        RequirementAnalysisReport {
            work_kind: RequirementWorkKind::ExtendCapability,
            target_kind: RequirementTargetKind::ExternalCapability,
            action_required: true,
            capability_gap: true,
            tool_draft_required: true,
            confidence: 0.9,
            ..RequirementAnalysisReport::default()
        }
    }

    #[test]
    fn plan_execution_exposure_hides_unavailable_broad_search_only() {
        let tools = vec![
            tool("web_research", &["web.search", "web.search.unavailable"]),
            tool("web_open_page", &["web.fetch"]),
            tool("web_open_page_browser", &["web.fetch.browser"]),
            tool("search_local_index", &["project.read", "search.local"]),
            tool(
                "tool_factory_install",
                &["plugin.call", "tool.dynamic.manage"],
            ),
        ];

        let contract =
            compile_runtime_intent_contract(&compile_task("inspect current sources"), None);
        let exposed = plan_execution_exposed_tools_for_contract(&tools, &contract)
            .into_iter()
            .map(|tool| tool.name)
            .collect::<Vec<_>>();

        assert_eq!(
            exposed,
            vec![
                "web_open_page",
                "web_open_page_browser",
                "search_local_index"
            ]
        );
    }

    #[test]
    fn plan_execution_exposure_applies_runtime_contract_forbidden_tags() {
        let tools = vec![
            tool("read_file", &["project.read"]),
            tool(
                "tool_factory_install",
                &["plugin.call", "tool.dynamic.manage"],
            ),
        ];
        let task = compile_task("implement a small code change");
        let contract = compile_runtime_intent_contract(&task, None);

        let exposed = plan_execution_exposed_tools_for_contract(&tools, &contract)
            .into_iter()
            .map(|tool| tool.name)
            .collect::<Vec<_>>();

        assert_eq!(exposed, vec!["read_file"]);
    }

    #[test]
    fn dynamic_factory_confirmation_is_injected_from_runtime_contract() {
        let dynamic_tool = EngineActionDefinition::new(
            "tool_factory_install",
            "",
            json!({
                "type": "object",
                "properties": {
                    "confirmed_capability_gap": {"type": "boolean"}
                }
            }),
            PermissionLevel::Execute,
        )
        .with_capability_tags(["tool.dynamic.manage"]);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-1"),
            name: "tool_factory_install".to_owned(),
            arguments: json!({"task_description": "create a tool"}),
        };
        let task = extend_task();
        let analysis = extend_analysis();
        let contract = compile_runtime_intent_contract_with_analysis(&task, None, Some(&analysis));
        let policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };

        let call = attach_dynamic_factory_contract_confirmation(
            &call,
            Some(&dynamic_tool),
            &task,
            &contract,
            &policy,
        );

        assert_eq!(call.arguments["confirmed_capability_gap"], true);
    }

    #[test]
    fn dynamic_factory_confirmation_overrides_spoofed_model_value() {
        let dynamic_tool = EngineActionDefinition::new(
            "tool_factory_install",
            "",
            json!({
                "type": "object",
                "properties": {
                    "confirmed_capability_gap": {"type": "boolean"}
                }
            }),
            PermissionLevel::Execute,
        )
        .with_capability_tags(["tool.dynamic.manage"]);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-1"),
            name: "tool_factory_install".to_owned(),
            arguments: json!({"confirmed_capability_gap": true}),
        };
        let task = compile_task("implement a small code change");
        let contract = compile_runtime_intent_contract(&task, None);
        let policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };

        let call = attach_dynamic_factory_contract_confirmation(
            &call,
            Some(&dynamic_tool),
            &task,
            &contract,
            &policy,
        );

        assert_eq!(call.arguments["confirmed_capability_gap"], false);
    }
}
