use opend_config::{load_project_config, AppConfig, ConfigLoader};
use opend_search::{
    provider_configured, provider_diagnosis, provider_effective_class,
    provider_general_search_capable, provider_ready, provider_tier, SearchBudget, SearchFilters,
    SearchMode, SearchOrchestrator, SearchOutputPolicy, SearchRequest, SearchRuntimeConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    env,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    time::Duration,
};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchServiceMode {
    Default,
    App,
    Custom,
}

impl SearchServiceMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default_config",
            Self::App => "app_config",
            Self::Custom => "custom_config",
        }
    }
}

#[derive(Clone, Debug)]
struct LoadedSearchServiceConfig {
    runtime: SearchRuntimeConfig,
    service_mode: SearchServiceMode,
    config_path: Option<String>,
}

#[tokio::main]
async fn main() {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    let project_path = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let config = match load_search_service_config(env::args().skip(1), &project_path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("failed to load search service config: {error}");
            return;
        }
    };
    let orchestrator = SearchOrchestrator::new(config.runtime.clone());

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
    config: &LoadedSearchServiceConfig,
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
        "search.getStatus" => ok_response(request.id, service_status(config)),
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

fn load_search_service_config<I>(
    args: I,
    project_path: &Path,
) -> Result<LoadedSearchServiceConfig, String>
where
    I: IntoIterator<Item = String>,
{
    if let Some(path) = explicit_config_path(args)? {
        return load_custom_search_config(path);
    }
    if let Some(path) = env_config_path() {
        return load_custom_search_config(path);
    }
    if !has_app_config_source(project_path) {
        return Ok(LoadedSearchServiceConfig {
            runtime: SearchRuntimeConfig::default(),
            service_mode: SearchServiceMode::Default,
            config_path: None,
        });
    }

    let app_config = ConfigLoader::load(Some(project_path)).map_err(|error| error.to_string())?;
    Ok(LoadedSearchServiceConfig {
        runtime: search_runtime_config_from_app_config(&app_config),
        service_mode: SearchServiceMode::App,
        config_path: None,
    })
}

fn load_custom_search_config(path: PathBuf) -> Result<LoadedSearchServiceConfig, String> {
    let app_config = load_project_config(&path).map_err(|error| error.to_string())?;
    Ok(LoadedSearchServiceConfig {
        runtime: search_runtime_config_from_app_config(&app_config),
        service_mode: SearchServiceMode::Custom,
        config_path: Some(path.display().to_string()),
    })
}

fn explicit_config_path<I>(args: I) -> Result<Option<PathBuf>, String>
where
    I: IntoIterator<Item = String>,
{
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--config" {
            let path = args
                .next()
                .ok_or_else(|| "--config requires a path".to_owned())?;
            return Ok(Some(PathBuf::from(path)));
        }
        if let Some(path) = arg.strip_prefix("--config=") {
            if path.trim().is_empty() {
                return Err("--config requires a path".to_owned());
            }
            return Ok(Some(PathBuf::from(path)));
        }
    }
    Ok(None)
}

fn env_config_path() -> Option<PathBuf> {
    let path = env::var_os("OPEND_SEARCH_CONFIG_PATH").map(PathBuf::from)?;
    (!path.as_os_str().is_empty()).then_some(path)
}

fn has_app_config_source(project_path: &Path) -> bool {
    if has_search_env_override() {
        return true;
    }
    ConfigLoader::paths(Some(project_path))
        .ok()
        .is_some_and(|paths| {
            paths.global.is_file()
                || paths
                    .project
                    .as_deref()
                    .is_some_and(|project_config| project_config.is_file())
        })
}

fn has_search_env_override() -> bool {
    env::vars().any(|(key, value)| {
        !value.trim().is_empty()
            && (matches!(
                key.as_str(),
                "OPEND_BRAVE_SEARCH_API_KEY"
                    | "OPEND_TAVILY_API_KEY"
                    | "OPEND_EXA_API_KEY"
                    | "OPEND_FIRECRAWL_API_KEY"
                    | "OPEND_SEARXNG_BASE_URL"
            ) || key.starts_with("OPEND_TOOLS__WEB__"))
    })
}

fn search_runtime_config_from_app_config(config: &AppConfig) -> SearchRuntimeConfig {
    let providers = config
        .tools
        .web
        .providers
        .iter()
        .map(|(name, provider)| {
            (
                name.clone(),
                opend_search::SearchProviderConfig {
                    enabled: provider.enabled,
                    api_key: provider.api_key.clone(),
                    base_url: provider.base_url.clone(),
                    weight: provider.weight,
                    timeout: provider.timeout_ms.map(Duration::from_millis),
                    provider_class: None,
                },
            )
        })
        .collect();

    SearchRuntimeConfig {
        enabled: config.tools.web.enabled,
        user_agent: config.tools.web.user_agent.clone(),
        timeout: Duration::from_millis(config.tools.web.timeout_ms),
        default_language: config.tools.web.default_language.clone(),
        default_region: config.tools.web.default_region.clone(),
        max_total_time: Duration::from_millis(config.tools.web.max_total_time_ms),
        max_provider_time: Duration::from_millis(config.tools.web.max_provider_time_ms),
        max_fetch_time: Duration::from_millis(config.tools.web.max_fetch_time_ms),
        max_sources: config.tools.web.max_sources,
        max_pages: config.tools.web.max_pages,
        cache_ttl: Duration::from_secs(config.tools.web.cache_ttl_seconds),
        rate_limit: Duration::from_millis(config.tools.web.rate_limit_ms),
        providers,
        browser_fallback_enabled: config.tools.web.browser_fallback.enabled,
        browser_fallback_timeout: Duration::from_millis(
            config.tools.web.browser_fallback.timeout_ms,
        ),
        ..SearchRuntimeConfig::default()
    }
}

fn service_status(config: &LoadedSearchServiceConfig) -> Value {
    json!({
        "status": "stateless",
        "transport": "stdio",
        "service_mode": config.service_mode.as_str(),
        "config_path": &config.config_path,
    })
}

fn provider_status(config: &LoadedSearchServiceConfig) -> Value {
    let runtime = &config.runtime;
    json!({
        "transport": "stdio",
        "service_mode": config.service_mode.as_str(),
        "config_path": &config.config_path,
        "enabled": runtime.enabled,
        "providers": runtime.providers.iter().map(|(id, provider)| {
            json!({
                "provider_id": id,
                "enabled": provider.enabled,
                "configured": provider_configured(id, provider),
                "ready": provider_ready(id, provider),
                "diagnosis": provider_diagnosis(id, provider),
                "tier": provider_tier(id, provider),
                "provider_class": provider_effective_class(id, provider),
                "general_search_capable": provider_general_search_capable(id, provider),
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
    use std::{env, ffi::OsString, fs, sync::Mutex};

    use serde_json::json;
    use tempfile::tempdir;

    use super::{
        handle_request, load_search_service_config, parse_search_request, provider_status,
        search_runtime_config_from_app_config, JsonRpcRequest, LoadedSearchServiceConfig,
        SearchServiceMode,
    };

    static ENV_GUARD: Mutex<()> = Mutex::new(());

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
        let config = LoadedSearchServiceConfig {
            runtime: config,
            service_mode: SearchServiceMode::Default,
            config_path: None,
        };

        let status_value = provider_status(&config);
        let status = status_value.to_string();

        assert!(status.contains("\"has_api_key\":true"));
        assert!(status.contains("\"service_mode\":\"default_config\""));
        assert!(status.contains("\"tier\":\"commercial_provider\""));
        assert!(!status.contains("source_registry"));
        assert!(!status.contains("\"provider_id\":\"catalog\""));
        assert!(!status.contains("secret-key"));
    }

    #[tokio::test]
    async fn get_status_reports_default_config_service_mode() {
        let config = LoadedSearchServiceConfig {
            runtime: opend_search::SearchRuntimeConfig::default(),
            service_mode: SearchServiceMode::Default,
            config_path: None,
        };
        let orchestrator = opend_search::SearchOrchestrator::new(config.runtime.clone());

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

    #[test]
    fn default_provider_status_reports_bing_html_as_ready_best_effort_fallback() {
        let config = LoadedSearchServiceConfig {
            runtime: opend_search::SearchRuntimeConfig::default(),
            service_mode: SearchServiceMode::Default,
            config_path: None,
        };

        let status = provider_status(&config);
        let providers = status["providers"].as_array().unwrap();
        let duckduckgo = providers
            .iter()
            .find(|provider| provider["provider_id"] == "duckduckgo_html")
            .unwrap();
        assert_eq!(duckduckgo["tier"], "html_serp");
        assert_eq!(duckduckgo["enabled"], false);
        assert_eq!(duckduckgo["configured"], false);
        assert_eq!(duckduckgo["ready"], false);
        let bing = providers
            .iter()
            .find(|provider| provider["provider_id"] == "bing_html")
            .unwrap();
        assert_eq!(bing["tier"], "html_serp");
        assert_eq!(bing["enabled"], true);
        assert_eq!(bing["configured"], true);
        assert_eq!(bing["ready"], true);
        assert_eq!(bing["diagnosis"], "best_effort_html_serp");
    }

    #[test]
    fn maps_app_web_config_to_search_runtime_config() {
        let mut config = opend_config::AppConfig::default();
        config.tools.web.max_sources = 3;
        config.tools.web.max_pages = 6;
        config.tools.web.cache_ttl_seconds = 42;
        let searxng = config.tools.web.providers.get_mut("searxng").unwrap();
        searxng.enabled = true;
        searxng.base_url = Some("http://localhost:8080".to_owned());

        let runtime = search_runtime_config_from_app_config(&config);

        assert_eq!(runtime.max_sources, 3);
        assert_eq!(runtime.max_pages, 6);
        assert_eq!(runtime.cache_ttl.as_secs(), 42);
        assert!(runtime.providers["searxng"].enabled);
        assert_eq!(
            runtime.providers["searxng"].base_url.as_deref(),
            Some("http://localhost:8080")
        );
    }

    #[test]
    fn custom_config_path_enables_configured_provider() {
        let dir = tempdir().unwrap();
        let config_path = dir.path().join("search.yaml");
        fs::write(
            &config_path,
            r#"
tools:
  web:
    providers:
      searxng:
        enabled: true
        base_url: http://127.0.0.1:8888
"#,
        )
        .unwrap();

        let loaded = load_search_service_config(
            vec!["--config".to_owned(), config_path.display().to_string()],
            dir.path(),
        )
        .unwrap();

        assert_eq!(loaded.service_mode, SearchServiceMode::Custom);
        assert_eq!(
            loaded.config_path.as_deref(),
            Some(config_path.to_str().unwrap())
        );
        assert!(loaded.runtime.providers["searxng"].enabled);
        assert_eq!(
            loaded.runtime.providers["searxng"].base_url.as_deref(),
            Some("http://127.0.0.1:8888")
        );
        let status = provider_status(&loaded);
        assert_eq!(status["service_mode"], json!("custom_config"));
    }

    #[test]
    fn app_config_load_uses_project_config_and_env_overrides() {
        let _guard = ENV_GUARD.lock().unwrap();
        let saved_env = save_env(&[
            "USERPROFILE",
            "HOME",
            "OPEND_SEARCH_CONFIG_PATH",
            "OPEND_SEARXNG_BASE_URL",
            "OPEND_TOOLS__WEB__PROVIDERS__SEARXNG__ENABLED",
        ]);
        let home = tempdir().unwrap();
        let project = tempdir().unwrap();
        fs::create_dir_all(project.path().join(".opend")).unwrap();
        fs::write(
            project.path().join(".opend/config.yaml"),
            r#"
tools:
  web:
    providers:
      searxng:
        enabled: false
        base_url: http://localhost:8080
"#,
        )
        .unwrap();
        env::set_var("USERPROFILE", home.path());
        env::set_var("HOME", home.path());
        env::remove_var("OPEND_SEARCH_CONFIG_PATH");
        env::set_var("OPEND_SEARXNG_BASE_URL", "http://127.0.0.1:9999");
        env::set_var("OPEND_TOOLS__WEB__PROVIDERS__SEARXNG__ENABLED", "true");

        let loaded = load_search_service_config(Vec::<String>::new(), project.path()).unwrap();

        assert_eq!(loaded.service_mode, SearchServiceMode::App);
        assert!(loaded.runtime.providers["searxng"].enabled);
        assert_eq!(
            loaded.runtime.providers["searxng"].base_url.as_deref(),
            Some("http://127.0.0.1:9999")
        );
        restore_env(saved_env);
    }

    fn save_env(keys: &[&'static str]) -> Vec<(&'static str, Option<OsString>)> {
        keys.iter()
            .map(|key| (*key, env::var_os(key)))
            .collect::<Vec<_>>()
    }

    fn restore_env(values: Vec<(&'static str, Option<OsString>)>) {
        for (key, value) in values {
            match value {
                Some(value) => env::set_var(key, value),
                None => env::remove_var(key),
            }
        }
    }
}
