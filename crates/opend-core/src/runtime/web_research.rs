use opend_protocol::{capability_tag, EngineActionDefinition, PermissionLevel};
use serde_json::{json, Value};

pub(crate) fn select_web_evidence_tool(
    tools: &[EngineActionDefinition],
) -> Option<&EngineActionDefinition> {
    tools
        .iter()
        .filter(|tool| {
            tool.permission_level == PermissionLevel::Read
                && accepts_unstructured_web_evidence_request(tool)
                && tool.capability_tags.iter().any(|tag| {
                    matches!(
                        tag.as_str(),
                        capability_tag::WEB_SEARCH
                            | capability_tag::SEARCH_LOCAL
                            | capability_tag::WEB_FETCH
                            | capability_tag::WEB_FETCH_BROWSER
                    )
                })
        })
        .max_by_key(|tool| web_evidence_tool_rank(tool))
}

fn accepts_unstructured_web_evidence_request(tool: &EngineActionDefinition) -> bool {
    !schema_has_any_property(&tool.input_schema, &["url", "start_url", "source_id"])
        && (schema_has_property(&tool.input_schema, "task")
            || schema_has_property(&tool.input_schema, "query"))
}

pub(crate) fn web_evidence_arguments_for_schema(
    tool: &EngineActionDefinition,
    user_request: &str,
) -> Value {
    let mut arguments = serde_json::Map::new();
    if schema_has_property(&tool.input_schema, "task") {
        arguments.insert("task".to_owned(), json!(user_request));
    }
    if schema_has_property(&tool.input_schema, "query")
        || !schema_has_property(&tool.input_schema, "task")
    {
        arguments.insert("query".to_owned(), json!(user_request));
    }
    if schema_has_property(&tool.input_schema, "max_sources") {
        arguments.insert("max_sources".to_owned(), json!(5));
    }
    if schema_has_property(&tool.input_schema, "max_pages") {
        arguments.insert("max_pages".to_owned(), json!(8));
    }
    if schema_has_property(&tool.input_schema, "max_results") {
        arguments.insert("max_results".to_owned(), json!(5));
    }
    if schema_has_property(&tool.input_schema, "top_k") {
        arguments.insert("top_k".to_owned(), json!(5));
    }
    Value::Object(arguments)
}

fn web_evidence_tool_rank(tool: &EngineActionDefinition) -> u8 {
    let capability_rank = if tool
        .capability_tags
        .iter()
        .any(|tag| tag == capability_tag::WEB_SEARCH)
    {
        20
    } else if tool
        .capability_tags
        .iter()
        .any(|tag| tag == capability_tag::SEARCH_LOCAL)
    {
        15
    } else if tool
        .capability_tags
        .iter()
        .any(|tag| tag == capability_tag::WEB_FETCH_BROWSER)
    {
        10
    } else {
        5
    };
    let schema_rank = if schema_has_property(&tool.input_schema, "task")
        && schema_has_property(&tool.input_schema, "max_sources")
    {
        2
    } else if schema_has_property(&tool.input_schema, "task") {
        1
    } else {
        0
    };
    capability_rank + schema_rank
}

fn schema_has_property(schema: &Value, property: &str) -> bool {
    schema
        .get("properties")
        .and_then(Value::as_object)
        .is_some_and(|properties| properties.contains_key(property))
}

fn schema_has_any_property(schema: &Value, candidates: &[&str]) -> bool {
    schema
        .get("properties")
        .and_then(Value::as_object)
        .is_some_and(|properties| {
            candidates
                .iter()
                .any(|property| properties.contains_key(*property))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::EngineActionVisibility;

    fn tool(
        name: &str,
        permission_level: PermissionLevel,
        tags: &[&str],
        schema: Value,
    ) -> EngineActionDefinition {
        EngineActionDefinition {
            name: name.to_owned(),
            description: String::new(),
            input_schema: schema,
            permission_level,
            output_schema: json!({"type": "object"}),
            visibility: EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            engine_id: None,
        }
    }

    #[test]
    fn select_web_evidence_tool_prefers_read_web_search_capability() {
        let tools = vec![
            tool(
                "web_open_page",
                PermissionLevel::Read,
                &[capability_tag::WEB_FETCH_BROWSER],
                json!({"type": "object", "properties": {"task": {"type": "string"}}}),
            ),
            tool(
                "web_research",
                PermissionLevel::Read,
                &[capability_tag::WEB_SEARCH],
                json!({
                    "type": "object",
                    "properties": {
                        "task": {"type": "string"},
                        "max_sources": {"type": "integer"}
                    }
                }),
            ),
            tool(
                "run_command",
                PermissionLevel::Execute,
                &[capability_tag::COMMAND_EXECUTE],
                json!({"type": "object"}),
            ),
        ];

        let selected = select_web_evidence_tool(&tools).expect("selected web evidence tool");

        assert_eq!(selected.name, "web_research");
    }

    #[test]
    fn select_web_evidence_tool_keeps_unavailable_broad_search_for_diagnostics() {
        let tools = vec![
            tool(
                "web_research",
                PermissionLevel::Read,
                &[
                    capability_tag::WEB_SEARCH,
                    capability_tag::WEB_SEARCH_UNAVAILABLE,
                ],
                json!({
                    "type": "object",
                    "properties": {
                        "task": {"type": "string"},
                        "max_sources": {"type": "integer"}
                    }
                }),
            ),
            tool(
                "web_open_page",
                PermissionLevel::Read,
                &[capability_tag::WEB_FETCH],
                json!({"type": "object", "properties": {"url": {"type": "string"}}}),
            ),
        ];

        let selected = select_web_evidence_tool(&tools).expect("selected diagnostic web tool");

        assert_eq!(selected.name, "web_research");
    }

    #[test]
    fn select_web_evidence_tool_prefers_broad_search_diagnostics_over_local_no_match() {
        let tools = vec![
            tool(
                "web_research",
                PermissionLevel::Read,
                &[
                    capability_tag::WEB_SEARCH,
                    capability_tag::WEB_SEARCH_UNAVAILABLE,
                ],
                json!({
                    "type": "object",
                    "properties": {
                        "task": {"type": "string"},
                        "max_sources": {"type": "integer"}
                    }
                }),
            ),
            tool(
                "search_local_index",
                PermissionLevel::Read,
                &[capability_tag::PROJECT_READ, capability_tag::SEARCH_LOCAL],
                json!({
                    "type": "object",
                    "properties": {
                        "query": {"type": "string"},
                        "max_results": {"type": "integer"}
                    },
                    "required": ["query"]
                }),
            ),
            tool(
                "web_open_page",
                PermissionLevel::Read,
                &[capability_tag::WEB_FETCH],
                json!({"type": "object", "properties": {"url": {"type": "string"}}}),
            ),
        ];

        let selected = select_web_evidence_tool(&tools).expect("selected web search tool");

        assert_eq!(selected.name, "web_research");
        assert_eq!(
            web_evidence_arguments_for_schema(selected, "latest pricing"),
            json!({"task": "latest pricing", "max_sources": 5})
        );
    }

    #[test]
    fn select_web_evidence_tool_falls_back_to_local_search_without_broad_tool() {
        let tools = vec![
            tool(
                "search_local_index",
                PermissionLevel::Read,
                &[capability_tag::PROJECT_READ, capability_tag::SEARCH_LOCAL],
                json!({
                    "type": "object",
                    "properties": {
                        "query": {"type": "string"},
                        "max_results": {"type": "integer"}
                    },
                    "required": ["query"]
                }),
            ),
            tool(
                "web_open_page",
                PermissionLevel::Read,
                &[capability_tag::WEB_FETCH],
                json!({"type": "object", "properties": {"url": {"type": "string"}}}),
            ),
        ];

        let selected = select_web_evidence_tool(&tools).expect("selected local search tool");

        assert_eq!(selected.name, "search_local_index");
        assert_eq!(
            web_evidence_arguments_for_schema(selected, "latest pricing"),
            json!({"query": "latest pricing", "max_results": 5})
        );
    }

    #[test]
    fn select_web_evidence_tool_can_use_query_capable_fetch_adapter() {
        let tools = vec![tool(
            "web_fetch_evidence",
            PermissionLevel::Read,
            &[capability_tag::WEB_FETCH],
            json!({"type": "object", "properties": {"query": {"type": "string"}}}),
        )];

        let selected = select_web_evidence_tool(&tools).expect("selected web evidence tool");

        assert_eq!(selected.name, "web_fetch_evidence");
    }

    #[test]
    fn select_web_evidence_tool_ignores_bounded_site_crawl_without_url() {
        let tools = vec![tool(
            "search_crawl_site",
            PermissionLevel::Read,
            &[capability_tag::WEB_FETCH],
            json!({
                "type": "object",
                "properties": {
                    "task": {"type": "string"},
                    "query": {"type": "string"},
                    "start_url": {"type": "string"}
                }
            }),
        )];

        assert!(select_web_evidence_tool(&tools).is_none());
    }

    #[test]
    fn web_evidence_arguments_match_registered_schema() {
        let task_tool = tool(
            "web_research",
            PermissionLevel::Read,
            &[capability_tag::WEB_SEARCH],
            json!({
                "type": "object",
                "properties": {
                    "task": {"type": "string"},
                    "max_sources": {"type": "integer"},
                    "max_pages": {"type": "integer"}
                }
            }),
        );
        let query_tool = tool(
            "web_search",
            PermissionLevel::Read,
            &[capability_tag::WEB_FETCH],
            json!({"type": "object", "properties": {"query": {"type": "string"}, "top_k": {"type": "integer"}}}),
        );
        let local_tool = tool(
            "search_local_index",
            PermissionLevel::Read,
            &[capability_tag::SEARCH_LOCAL],
            json!({"type": "object", "properties": {"query": {"type": "string"}, "max_results": {"type": "integer"}}}),
        );

        assert_eq!(
            web_evidence_arguments_for_schema(&task_tool, "latest pricing"),
            json!({"task": "latest pricing", "max_sources": 5, "max_pages": 8})
        );
        assert_eq!(
            web_evidence_arguments_for_schema(&query_tool, "latest pricing"),
            json!({"query": "latest pricing", "top_k": 5})
        );
        assert_eq!(
            web_evidence_arguments_for_schema(&local_tool, "latest pricing"),
            json!({"query": "latest pricing", "max_results": 5})
        );
    }
}
