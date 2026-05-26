use crate::{is_dynamic_tool_management_tool, DynamicToolPolicyInput, PrimaryGoal};
use opend_protocol::{capability_tag, EngineActionDefinition};

pub(crate) fn plan_execution_exposed_tools(
    tools: &[EngineActionDefinition],
) -> Vec<EngineActionDefinition> {
    tools
        .iter()
        .filter(|tool| {
            !is_dynamic_tool_management_tool(tool) && !broad_web_search_unavailable(tool)
        })
        .cloned()
        .collect()
}

pub(crate) fn plan_execution_exposed_tools_for_contract(
    tools: &[EngineActionDefinition],
    contract: &crate::RuntimeIntentContract,
) -> Vec<EngineActionDefinition> {
    plan_execution_exposed_tools(tools)
        .into_iter()
        .filter(|tool| !tool_forbidden_by_contract(tool, contract))
        .collect()
}

pub(crate) fn dynamic_factory_execution_allowed(
    tool: &EngineActionDefinition,
    task: &crate::TaskCompilation,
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
    use crate::{compile_runtime_intent_contract, compile_task};
    use opend_protocol::PermissionLevel;
    use serde_json::json;

    fn tool(name: &str, capability_tags: &[&str]) -> EngineActionDefinition {
        EngineActionDefinition::new(name, "", json!({"type": "object"}), PermissionLevel::Read)
            .with_capability_tags(capability_tags.iter().copied())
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

        let exposed = plan_execution_exposed_tools(&tools)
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
}
