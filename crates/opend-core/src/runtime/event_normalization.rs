use crate::runtime::event_budget::ToolArgumentDeltaBudget;
use opend_model::ToolCallDelta;

pub(crate) fn is_semantic_noop_tool_call_delta(delta: &ToolCallDelta) -> bool {
    is_empty_optional_delta(delta.name_delta.as_deref())
        && is_empty_optional_delta(delta.arguments_delta.as_deref())
}

pub(crate) fn normalize_tool_call_delta(
    delta: ToolCallDelta,
    argument_delta_budget: &mut ToolArgumentDeltaBudget,
) -> Option<ToolCallDelta> {
    let name_delta = delta.name_delta.filter(|value| !value.is_empty());
    let arguments_delta =
        normalize_tool_arguments_delta(delta.index, delta.arguments_delta, argument_delta_budget);
    if name_delta.is_none() && arguments_delta.is_none() {
        return None;
    }
    Some(ToolCallDelta {
        index: delta.index,
        id: delta.id,
        name_delta,
        arguments_delta,
    })
}

fn normalize_tool_arguments_delta(
    index: u64,
    delta: Option<String>,
    argument_delta_budget: &mut ToolArgumentDeltaBudget,
) -> Option<String> {
    if delta.as_deref().is_some_and(str::is_empty) {
        return None;
    }
    argument_delta_budget.filter(index, delta)
}

fn is_empty_optional_delta(value: Option<&str>) -> bool {
    match value {
        Some(value) => value.is_empty(),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn budget() -> ToolArgumentDeltaBudget {
        ToolArgumentDeltaBudget::new(4)
    }

    #[test]
    fn drops_semantic_noop_tool_call_delta_without_content() {
        let mut budget = budget();
        let delta = ToolCallDelta {
            index: 0,
            id: None,
            name_delta: None,
            arguments_delta: None,
        };
        assert!(is_semantic_noop_tool_call_delta(&delta));
        assert_eq!(normalize_tool_call_delta(delta, &mut budget), None);
    }

    #[test]
    fn drops_pending_empty_tool_call_delta() {
        let mut budget = budget();
        let delta = ToolCallDelta {
            index: 0,
            id: Some("pending".to_owned()),
            name_delta: None,
            arguments_delta: Some(String::new()),
        };
        assert!(is_semantic_noop_tool_call_delta(&delta));
        assert_eq!(normalize_tool_call_delta(delta, &mut budget), None);
    }

    #[test]
    fn retains_non_empty_name_only_tool_call_delta() {
        let mut budget = budget();
        let normalized = normalize_tool_call_delta(
            ToolCallDelta {
                index: 0,
                id: Some("call-1".to_owned()),
                name_delta: Some("write_file".to_owned()),
                arguments_delta: None,
            },
            &mut budget,
        )
        .expect("name-only delta should be retained");

        assert_eq!(normalized.id.as_deref(), Some("call-1"));
        assert_eq!(normalized.name_delta.as_deref(), Some("write_file"));
        assert_eq!(normalized.arguments_delta, None);
    }

    #[test]
    fn retains_and_budgets_non_empty_argument_delta() {
        let mut budget = budget();
        let normalized = normalize_tool_call_delta(
            ToolCallDelta {
                index: 0,
                id: Some("call-1".to_owned()),
                name_delta: None,
                arguments_delta: Some("abcdef".to_owned()),
            },
            &mut budget,
        )
        .expect("argument delta should be retained");

        let arguments_delta = normalized.arguments_delta.expect("argument delta");
        assert!(arguments_delta.starts_with("abcd"));
        assert!(arguments_delta.contains("omitted after 4 bytes"));
    }
}
