use crate::{is_dynamic_factory_tool_name, DynamicToolPolicyInput, PrimaryGoal};
use opend_protocol::EngineActionDefinition;

pub(crate) fn plan_execution_exposed_tools(
    tools: &[EngineActionDefinition],
) -> Vec<EngineActionDefinition> {
    tools
        .iter()
        .filter(|tool| {
            !is_dynamic_factory_tool_name(&tool.name) && !broad_web_search_unavailable(tool)
        })
        .cloned()
        .collect()
}

pub(crate) fn dynamic_factory_execution_allowed(
    tool_name: &str,
    task: &crate::TaskCompilation,
    policy: &DynamicToolPolicyInput,
) -> bool {
    if task.primary_goal != PrimaryGoal::Extend
        || !task.allow_dynamic_tool
        || !policy.enable_dynamic_tool_creation
    {
        return false;
    }
    is_dynamic_factory_tool_name(tool_name)
}

fn broad_web_search_unavailable(tool: &EngineActionDefinition) -> bool {
    tool.capability_tags
        .iter()
        .any(|tag| tag == "web.search.unavailable")
}

#[cfg(test)]
mod tests {
    use super::*;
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
            tool("tool_factory_install", &["plugin.call"]),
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
}
