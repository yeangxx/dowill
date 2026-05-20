use opend_search::config::provider_source_registry_metadata;
use opend_search::{
    provider_diagnosis, provider_effective_class, provider_general_search_capable, provider_ready,
    provider_tier, SearchBudget, SearchFilters, SearchMode, SearchOrchestrator, SearchOutputPolicy,
    SearchRequest, SearchRuntimeConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[serde(default)]
    jsonrpc: Option<String>,
    id: Value,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i64,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
}

#[tokio::main]
async fn main() {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    let config = SearchRuntimeConfig::default();
    let orchestrator = SearchOrchestrator::new(config.clone());

    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<JsonRpcRequest>(&line) {
            Ok(request) => handle_request(&orchestrator, &config, request).await,
            Err(error) => JsonRpcResponse {
                jsonrpc: "2.0",
                id: Value::Null,
                result: None,
                error: Some(JsonRpcError {
                    code: -32700,
                    message: format!("invalid JSON-RPC request: {error}"),
                    data: None,
                }),
            },
        };
        let line = serde_json::to_string(&response).unwrap_or_else(|error| {
            json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": {"code": -32603, "message": error.to_string()}
            })
            .to_string()
        });
        if stdout.write_all(line.as_bytes()).is_err() {
            break;
        }
        if stdout.write_all(b"\n").is_err() {
            break;
        }
        let _ = stdout.flush();
    }
}

async fn handle_request(
    orchestrator: &SearchOrchestrator,
    config: &SearchRuntimeConfig,
    request: JsonRpcRequest,
) -> JsonRpcResponse {
    if request.jsonrpc.as_deref().unwrap_or("2.0") != "2.0" {
        return error_response(request.id, -32600, "jsonrpc must be 2.0", None);
    }
    match request.method.as_str() {
        "search.research" => match parse_search_request(request.params) {
            Ok(search_request) => {
                let result = orchestrator.search(search_request).await;
                ok_response(
                    request.id,
                    serde_json::to_value(result).unwrap_or_else(|_| json!({})),
                )
            }
            Err(error) => error_response(request.id, -32602, error, None),
        },
        "search.providerStatus" => ok_response(request.id, provider_status(config)),
        "search.cancel" => ok_response(
            request.id,
            json!({"cancelled": false, "reason": "no active request state is held by the MVP stdio service"}),
        ),
        "search.getStatus" => ok_response(
            request.id,
            json!({"status": "stateless", "transport": "stdio", "service_mode": "default_config"}),
        ),
        "search.clearCache" => ok_response(
            request.id,
            json!({"cleared": true, "scope": "in_memory_mvp"}),
        ),
        other => error_response(
            request.id,
            -32601,
            format!("unknown search service method: {other}"),
            None,
        ),
    }
}

fn parse_search_request(params: Value) -> Result<SearchRequest, String> {
    let object = params
        .as_object()
        .ok_or_else(|| "params must be an object".to_owned())?;
    let task = object
        .get("task")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "params.task is required".to_owned())?;
    let request_id = object
        .get("request_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("search-stdio-request")
        .to_owned();
    Ok(SearchRequest {
        request_id,
        task: task.to_owned(),
        query: object
            .get("query")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        mode: object
            .get("mode")
            .and_then(Value::as_str)
            .map(parse_mode)
            .unwrap_or_default(),
        filters: SearchFilters {
            allowed_domains: string_array(object.get("allowed_domains")),
            blocked_domains: string_array(object.get("blocked_domains")),
            language: object
                .get("language")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            region: object
                .get("region")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            freshness: object
                .get("freshness")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
        },
        budget: SearchBudget {
            max_sources: usize_field(object, "max_sources").unwrap_or(5),
            max_pages: usize_field(object, "max_pages").unwrap_or(8),
            max_depth: usize_field(object, "max_depth").unwrap_or(2),
        },
        output: SearchOutputPolicy {
            include_raw_content: object
                .get("include_raw_content")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        },
        retrieval: Default::default(),
    })
}

fn parse_mode(mode: &str) -> SearchMode {
    match mode.trim().to_ascii_lowercase().as_str() {
        "quick" => SearchMode::Quick,
        "deep_docs" | "deepdocs" | "deep" => SearchMode::DeepDocs,
        "verify" => SearchMode::Verify,
        "open_source" | "open" => SearchMode::OpenSource,
        "extract_structured" | "structured" => SearchMode::ExtractStructured,
        "discover_projects" | "discover" | "projects" => SearchMode::DiscoverProjects,
        _ => SearchMode::Research,
    }
}

fn string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn usize_field(object: &serde_json::Map<String, Value>, key: &str) -> Option<usize> {
    object
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
}

fn provider_status(config: &SearchRuntimeConfig) -> Value {
    json!({
        "transport": "stdio",
        "service_mode": "default_config",
        "enabled": config.enabled,
        "providers": config.providers.iter().map(|(id, provider)| {
            json!({
                "provider_id": id,
                "enabled": provider.enabled,
                "configured": provider.api_key.as_deref().is_some_and(|value| !value.trim().is_empty()) || provider.base_url.is_some() || id == "catalog" || id == "duckduckgo_html",
                "ready": provider_ready(id, provider),
                "diagnosis": provider_diagnosis(id, provider),
                "tier": provider_tier(id, provider),
                "provider_class": provider_effective_class(id, provider),
                "general_search_capable": provider_general_search_capable(id, provider),
                "source_registry": provider_source_registry_metadata(id, provider),
                "has_api_key": provider.api_key.as_deref().is_some_and(|value| !value.trim().is_empty()),
                "base_url_configured": provider.base_url.is_some()
            })
        }).collect::<Vec<_>>()
    })
}

fn ok_response(id: Value, result: Value) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0",
        id,
        result: Some(result),
        error: None,
    }
}

fn error_response(
    id: Value,
    code: i64,
    message: impl Into<String>,
    data: Option<Value>,
) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0",
        id,
        result: None,
        error: Some(JsonRpcError {
            code,
            message: message.into(),
            data,
        }),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{handle_request, parse_search_request, provider_status, JsonRpcRequest};

    #[test]
    fn parses_minimal_research_request() {
        let request = parse_search_request(json!({
            "request_id": "req-1",
            "task": "OpenAI pricing",
            "mode": "quick",
            "max_sources": 2
        }))
        .unwrap();

        assert_eq!(request.request_id, "req-1");
        assert_eq!(request.budget.max_sources, 2);
    }

    #[test]
    fn provider_status_redacts_provider_secret() {
        let mut config = opend_search::SearchRuntimeConfig::default();
        config.providers.get_mut("brave").unwrap().api_key = Some("secret-key".to_owned());

        let status_value = provider_status(&config);
        let status = status_value.to_string();
        let catalog = status_value["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|provider| provider["provider_id"] == "catalog")
            .unwrap();

        assert!(status.contains("\"has_api_key\":true"));
        assert!(status.contains("\"service_mode\":\"default_config\""));
        assert!(status.contains("\"tier\":\"commercial_provider\""));
        assert_eq!(catalog["source_registry"]["id"], "builtin-catalog");
        assert_eq!(
            catalog["source_registry"]["freshness"],
            "static_bootstrap_not_fresh"
        );
        assert_eq!(
            catalog["source_registry"]["requires_open_before_citation"],
            true
        );
        assert!(!status.contains("secret-key"));
    }

    #[tokio::test]
    async fn get_status_reports_default_config_service_mode() {
        let config = opend_search::SearchRuntimeConfig::default();
        let orchestrator = opend_search::SearchOrchestrator::new(config.clone());

        let response = handle_request(
            &orchestrator,
            &config,
            JsonRpcRequest {
                jsonrpc: Some("2.0".to_owned()),
                id: json!(1),
                method: "search.getStatus".to_owned(),
                params: json!({}),
            },
        )
        .await;

        assert_eq!(
            response.result.unwrap()["service_mode"],
            json!("default_config")
        );
    }
}
