use crate::{is_dynamic_factory_tool_name, DynamicToolPolicyInput, PrimaryGoal};
use opend_protocol::EngineActionDefinition;

pub(crate) fn plan_execution_exposed_tools(
    tools: &[EngineActionDefinition],
) -> Vec<EngineActionDefinition> {
    tools
        .iter()
        .filter(|tool| !is_dynamic_factory_tool_name(&tool.name))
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
