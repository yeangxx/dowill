use std::{collections::BTreeMap, time::Duration};

use chrono::Utc;
use opend_protocol::EngineResult;
use opend_search::{
    allowed_by_domains, api_summary_to_value, classify_fetch_error, extract_api_spec_from_page,
    extract_api_spec_from_url, extract_structured, failure_metadata, normalize_url, parse_page,
    provider_configured, provider_diagnosis, provider_effective_class,
    provider_general_search_capable, provider_ready, provider_tier, rank_links, source_id_from_url,
    truncate, url_from_source_id, ExploreLimits, FetchRequest, FetchResponse, QueueItem,
    ResearchSourceRecord, ScoredLink, SearchMode, SearchProviderConfig, SearchRuntimeConfig,
    SearxngSearchProvider, SourceState, StructuredExtractionRequest, VisitRecord, WebClient,
    WebErrorKind, WebExploreResult, WebExploreState, WebFailure, WebLink, WebPage,
    WebResearchRequest, WebSearchEngine,
};
use regex::Regex;
use serde_json::{json, Value};
use url::Url;

pub type WebRuntimeConfig = SearchRuntimeConfig;
pub type WebSearchProviderRuntimeConfig = SearchProviderConfig;

const HARD_MAX_PAGES: usize = 30;
const DEFAULT_MAX_DEPTH: usize = 2;
const HARD_MAX_DEPTH: usize = 4;
const DEFAULT_TOP_K: usize = 5;
const DEFAULT_MAX_BYTES: usize = 2 * 1024 * 1024;
const DISCOVERY_URL_LIMIT: usize = 60;

#[derive(Clone, Debug)]
struct RobotsPolicyDecision {
    checked: bool,
    robots_url: Option<String>,
    blocked: bool,
    disallow_paths: Vec<String>,
    skipped_reason: Option<String>,
    error: Option<String>,
}

impl RobotsPolicyDecision {
    fn skipped(reason: impl Into<String>) -> Self {
        Self {
            checked: false,
            robots_url: None,
            blocked: false,
            disallow_paths: Vec::new(),
            skipped_reason: Some(reason.into()),
            error: None,
        }
    }

    fn to_value(&self) -> Value {
        json!({
            "checked": self.checked,
            "robots_url": self.robots_url,
            "blocked": self.blocked,
            "disallow_paths": self.disallow_paths,
            "skipped_reason": self.skipped_reason,
            "error": self.error
        })
    }
}

#[derive(Clone, Debug)]
struct BrowserRenderResult {
    response: FetchResponse,
    backend: &'static str,
    render_mode: &'static str,
    rendered: bool,
    output_truncated: bool,
}

#[derive(Clone, Copy, Debug)]
struct BrowserFailureContext<'a> {
    stop_reason: &'a str,
    enabled: bool,
    timeout: Duration,
    backend: &'a str,
}

pub async fn execute_web_search(config: &WebRuntimeConfig, arguments: &Value) -> EngineResult {
    let query = match required_str(arguments, "query") {
        Ok(value) => value,
        Err(error) => return EngineResult::fail(error),
    };
    let top_k = clamp_usize(
        optional_usize(arguments, "top_k").unwrap_or(DEFAULT_TOP_K),
        1,
        20,
    );
    let site = optional_str(arguments, "site");
    let allowed_domains = site.map(|value| vec![value.to_owned()]).unwrap_or_default();
    let request = WebResearchRequest {
        task: query.to_owned(),
        query: Some(query.to_owned()),
        mode: SearchMode::Quick,
        language: optional_str(arguments, "language").map(str::to_owned),
        region: optional_str(arguments, "region").map(str::to_owned),
        freshness: optional_str(arguments, "freshness").map(str::to_owned),
        allowed_domains,
        blocked_domains: Vec::new(),
        max_sources: top_k,
        max_pages: top_k,
        search_depth: "quick".to_owned(),
        include_raw_content: false,
    };
    let result = WebSearchEngine::new(config.clone()).research(request).await;
    let results = result
        .sources
        .iter()
        .take(top_k)
        .enumerate()
        .map(|(index, source)| {
            json!({
                "title": source.title.clone(),
                "url": source.url.clone(),
                "source_url": source.url.clone(),
                "snippet": source.evidence.first().map(|item| item.text.clone()).unwrap_or_default(),
                "rank": index + 1,
                "source_id": source.source_id.clone(),
                "provider": source.provider_ids.first().cloned(),
                "provider_ids": source.provider_ids.clone(),
                "source_type": source.source_type.clone(),
                "trust": source.trust,
                "fetch_status": source.fetch_status,
                "source_state": source.source_state,
                "needs_verification": source.needs_verification,
                "fetched_at": source.fetched_at.clone(),
                "retrieved_at": source.retrieved_at.clone(),
                "published_at": source.published_at.clone(),
                "score": source.score,
                "evidence": source.evidence.clone()
            })
        })
        .collect::<Vec<_>>();
    let has_results = !results.is_empty();
    let primary_failure = primary_web_failure(&result.failures);
    let error_kind = if has_results && !result.failures.is_empty() {
        Some(WebErrorKind::PartialSuccess.as_str().to_owned())
    } else {
        primary_failure.map(|failure| failure.error_kind.clone())
    };
    let mut metadata = json!({
        "tool": "web_search",
        "delegated_tool": "web_research",
        "query": query,
        "site": site,
        "results": results,
        "research": result,
        "note": "Search results are produced by web_research and are candidates with bounded evidence. Use web_source_open or web_open_page to inspect sources before citing them."
    });
    if let Some(object) = metadata.as_object_mut() {
        object.insert(
            "partial_success".to_owned(),
            json!(has_results && error_kind.is_some()),
        );
        if let Some(kind) = error_kind {
            object.insert("error_kind".to_owned(), json!(kind));
        }
    }
    let output = if has_results {
        format!(
            "found {} web search candidate(s) via web_research; open pages before citing them",
            metadata["results"].as_array().map_or(0, Vec::len)
        )
    } else {
        "web search found no usable candidates via web_research".to_owned()
    };
    let error = if has_results {
        None
    } else {
        metadata["research"]["failures"]
            .as_array()
            .and_then(|failures| {
                failures
                    .iter()
                    .find(|failure| {
                        failure.get("error_kind").and_then(Value::as_str)
                            != Some(WebErrorKind::FreshnessUnverified.as_str())
                    })
                    .or_else(|| failures.first())
            })
            .and_then(|failure| failure.get("message"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| Some("web search found no usable candidates via web_research".to_owned()))
    };
    web_result(has_results, output, metadata, error)
}

pub async fn execute_web_research(config: &WebRuntimeConfig, arguments: &Value) -> EngineResult {
    if optional_bool(arguments, "render_js").unwrap_or(false) {
        return browser_fallback_unavailable_result(
            config,
            None,
            "web_research",
            "render_js_requested",
        );
    }
    let task = match required_str(arguments, "task") {
        Ok(value) => value.trim().to_owned(),
        Err(error) => {
            return web_fail(WebErrorKind::InvalidInput, error);
        }
    };
    if task.is_empty() {
        return web_fail(WebErrorKind::InvalidInput, "task is required");
    }
    let max_sources = clamp_usize(
        optional_usize(arguments, "max_sources").unwrap_or(config.max_sources),
        1,
        10,
    );
    let max_pages = clamp_usize(
        optional_usize(arguments, "max_pages").unwrap_or(config.max_pages),
        1,
        20,
    );
    let request = WebResearchRequest {
        task: task.clone(),
        query: optional_str(arguments, "query").map(str::to_owned),
        mode: parse_search_mode(
            optional_str(arguments, "mode"),
            optional_str(arguments, "search_depth"),
        ),
        language: optional_str(arguments, "language").map(str::to_owned),
        region: optional_str(arguments, "region").map(str::to_owned),
        freshness: optional_str(arguments, "freshness").map(str::to_owned),
        allowed_domains: string_list(arguments, "allowed_domains"),
        blocked_domains: string_list(arguments, "blocked_domains"),
        max_sources,
        max_pages,
        search_depth: optional_str(arguments, "search_depth")
            .unwrap_or("standard")
            .to_owned(),
        include_raw_content: optional_bool(arguments, "include_raw_content").unwrap_or(false),
    };
    let engine = WebSearchEngine::new(config.clone());
    let result = engine.research(request).await;
    let has_sources = !result.sources.is_empty();
    let primary_failure = primary_web_failure(&result.failures);
    let error_kind = if has_sources && !result.failures.is_empty() {
        Some(WebErrorKind::PartialSuccess.as_str())
    } else {
        primary_failure.map(|failure| failure.error_kind.as_str())
    };
    let source_counts = research_source_counts(&result.sources);
    let failed_sources = source_counts.failed + result.failures.len();
    let freshness_detail = if result
        .failures
        .iter()
        .any(|failure| failure.error_kind == WebErrorKind::FreshnessUnverified.as_str())
    {
        ", freshness=unverified"
    } else {
        ""
    };
    let citation_rule = if source_counts.candidate_only > 0
        || source_counts.stale > 0
        || failed_sources > 0
    {
        " Citation rule: candidate-only, stale, and failed sources must be opened or refreshed successfully before citation."
    } else {
        ""
    };
    let output = if has_sources {
        format!(
            "web research selected {} source(s): fetched={}, candidate_only={}, stale={}, failed={}{}, evidence item(s)={}, stop_reason={}.{}",
            result.sources.len(),
            source_counts.fetched,
            source_counts.candidate_only,
            source_counts.stale,
            failed_sources,
            freshness_detail,
            result.facts.len(),
            result.telemetry.stop_reason,
            citation_rule
        )
    } else {
        format!(
            "web research found no usable sources: fetched=0, candidate_only=0, stale=0, failed={}{}, stop_reason={}",
            failed_sources, freshness_detail, result.telemetry.stop_reason
        )
    };
    let mut metadata = serde_json::to_value(&result).unwrap_or_else(|_| json!({}));
    if let Some(object) = metadata.as_object_mut() {
        if let Some(kind) = error_kind {
            object.insert("error_kind".to_owned(), json!(kind));
        }
        object.insert(
            "partial_success".to_owned(),
            json!(has_sources && !result.failures.is_empty()),
        );
        object.insert("tool".to_owned(), json!("web_research"));
    }
    web_result(
        has_sources,
        output,
        metadata,
        if has_sources {
            None
        } else {
            Some(
                result
                    .failures
                    .iter()
                    .find(|failure| {
                        failure.error_kind != WebErrorKind::FreshnessUnverified.as_str()
                    })
                    .or_else(|| result.failures.first())
                    .map(|failure| failure.message.clone())
                    .unwrap_or_else(|| "web research found no usable sources".to_owned()),
            )
        },
    )
}

fn primary_web_failure(failures: &[WebFailure]) -> Option<&WebFailure> {
    failures
        .iter()
        .find(|failure| failure.error_kind != WebErrorKind::FreshnessUnverified.as_str())
        .or_else(|| failures.first())
}

pub async fn execute_web_source_open(config: &WebRuntimeConfig, arguments: &Value) -> EngineResult {
    if optional_bool(arguments, "render_js").unwrap_or(false) {
        return browser_fallback_unavailable_result(
            config,
            optional_str(arguments, "url"),
            "web_source_open",
            "render_js_requested",
        );
    }
    let source_id = optional_str(arguments, "source_id");
    let url_arg = optional_str(arguments, "url");
    let raw_url = match url_arg
        .map(str::to_owned)
        .or_else(|| source_id.and_then(url_from_source_id))
    {
        Some(url) => url,
        None => {
            return web_fail(
                WebErrorKind::InvalidInput,
                "source_id or url is required for web_source_open",
            )
        }
    };
    let url = match validate_url(&raw_url) {
        Ok(url) => url,
        Err(error) => return web_fail(WebErrorKind::InvalidUrl, error),
    };
    let allowed_domains = string_list(arguments, "allowed_domains");
    let respect_robots =
        optional_bool(arguments, "respect_robots").unwrap_or(config.respect_robots);
    if !allowed_by_domains(&url, &allowed_domains) {
        let robots_policy = RobotsPolicyDecision::skipped("domain_policy_blocked");
        return web_fail(
            WebErrorKind::FetchBlocked,
            format!("url is outside allowed domains: {url}"),
        )
        .with_data(source_open_failure_metadata(
            WebErrorKind::FetchBlocked,
            &url,
            format!("url is outside allowed domains: {url}"),
            "domain_blocked",
            respect_robots,
            &robots_policy,
        ));
    }
    let timeout = timeout_arg(config, arguments);
    let mut client = match WebClient::new(config.clone()) {
        Ok(client) => client,
        Err(error) => {
            let robots_policy = RobotsPolicyDecision::skipped("client_unavailable");
            return web_fail(WebErrorKind::FetchHttpError, error.clone()).with_data(
                source_open_failure_metadata(
                    WebErrorKind::FetchHttpError,
                    &url,
                    error,
                    "client_unavailable",
                    respect_robots,
                    &robots_policy,
                ),
            );
        }
    };
    let robots_policy = if respect_robots && !looks_like_robots(&url) {
        check_robots_policy(&mut client, &url, timeout).await
    } else if respect_robots {
        RobotsPolicyDecision::skipped("robots_txt_target")
    } else {
        RobotsPolicyDecision::skipped("disabled")
    };
    if robots_policy.blocked {
        let message = format!("url is blocked by robots.txt: {url}");
        return web_fail(WebErrorKind::FetchBlocked, message.clone()).with_data(
            source_open_failure_metadata(
                WebErrorKind::FetchBlocked,
                &url,
                message,
                "robots_disallowed",
                respect_robots,
                &robots_policy,
            ),
        );
    }
    let max_bytes = clamp_usize(
        optional_usize(arguments, "max_bytes").unwrap_or(DEFAULT_MAX_BYTES),
        1_024,
        10 * 1024 * 1024,
    );
    match fetch_page(&mut client, &url, timeout, max_bytes).await {
        Ok(page) => {
            if page_looks_js_required(&page) {
                return js_render_required_result(config, &page, "web_source_open");
            }
            let max_chars = clamp_usize(
                optional_usize(arguments, "max_chars").unwrap_or(8_000),
                500,
                20_000,
            );
            let metadata =
                source_open_success_metadata(&page, max_chars, respect_robots, &robots_policy);
            ok_json(
                format!(
                    "opened source {} ({})",
                    page.title.as_deref().unwrap_or(&page.final_url),
                    page.final_url
                ),
                metadata,
            )
        }
        Err(error) => {
            let kind = classify_fetch_error(&error);
            web_fail(kind, error.clone()).with_data(source_open_failure_metadata(
                kind,
                &url,
                error,
                kind.as_str(),
                respect_robots,
                &robots_policy,
            ))
        }
    }
}

pub async fn execute_web_provider_status(
    config: &WebRuntimeConfig,
    _arguments: &Value,
) -> EngineResult {
    let mut providers = Vec::new();
    for (id, provider) in &config.providers {
        let health = provider_health_status(config, id, provider).await;
        providers.push(json!({
                "provider_id": id,
                "enabled": provider.enabled,
                "configured": provider_configured(id, provider),
                "ready": provider_ready(id, provider),
                "diagnosis": provider_diagnosis(id, provider),
                "tier": provider_tier(id, provider),
                "provider_class": provider_effective_class(id, provider),
                "general_search_capable": provider_general_search_capable(id, provider),
                "has_api_key": provider.api_key.as_deref().is_some_and(|value| !value.trim().is_empty()),
                "base_url_configured": provider.base_url.as_deref().is_some_and(|value| !value.trim().is_empty()),
                "weight": provider.weight,
                "timeout_ms": provider
                    .timeout
                    .map(|timeout| timeout.as_millis()),
                "health": health,
            }));
    }
    ok_json(
        format!("{} web provider(s) configured", providers.len()),
        json!({
            "tool": "web_provider_status",
            "enabled": config.enabled,
            "default_language": config.default_language,
            "default_region": config.default_region,
            "max_total_time_ms": config.max_total_time.as_millis(),
            "max_provider_time_ms": config.max_provider_time.as_millis(),
            "max_fetch_time_ms": config.max_fetch_time.as_millis(),
            "max_sources": config.max_sources,
            "max_pages": config.max_pages,
            "browser_fallback": {
                "enabled": config.browser_fallback_enabled,
                "timeout_ms": config.browser_fallback_timeout.as_millis()
            },
            "providers": providers
        }),
    )
}

async fn provider_health_status(
    config: &WebRuntimeConfig,
    provider_id: &str,
    provider: &SearchProviderConfig,
) -> Option<opend_search::engine::ProviderHealthStatus> {
    if provider_id != "searxng" {
        return None;
    }
    Some(
        SearxngSearchProvider::health_check(
            provider,
            provider.timeout.unwrap_or(config.max_provider_time),
        )
        .await,
    )
}

pub async fn execute_web_open_page(config: &WebRuntimeConfig, arguments: &Value) -> EngineResult {
    if optional_bool(arguments, "render_js").unwrap_or(false) {
        return browser_fallback_unavailable_result(
            config,
            optional_str(arguments, "url"),
            "web_open_page",
            "render_js_requested",
        );
    }
    let url = match required_str(arguments, "url").and_then(validate_url) {
        Ok(value) => value,
        Err(error) => return web_fail(WebErrorKind::InvalidUrl, error),
    };
    let allowed_domains = string_list(arguments, "allowed_domains");
    if !allowed_by_domains(&url, &allowed_domains) {
        return web_fail(
            WebErrorKind::FetchBlocked,
            format!("url is outside allowed domains: {url}"),
        );
    }
    let timeout = timeout_arg(config, arguments);
    let max_bytes = clamp_usize(
        optional_usize(arguments, "max_bytes").unwrap_or(DEFAULT_MAX_BYTES),
        1_024,
        10 * 1024 * 1024,
    );
    let mut client = match WebClient::new(config.clone()) {
        Ok(client) => client,
        Err(error) => return web_fail(WebErrorKind::FetchHttpError, error),
    };
    match fetch_page(&mut client, &url, timeout, max_bytes).await {
        Ok(page) => {
            if page_looks_js_required(&page) {
                return js_render_required_result(config, &page, "web_open_page");
            }
            open_page_result(&page)
        }
        Err(error) => web_fail(classify_fetch_error(&error), error),
    }
}

pub async fn execute_web_open_page_browser(
    config: &WebRuntimeConfig,
    arguments: &Value,
) -> EngineResult {
    let url = match required_str(arguments, "url").and_then(validate_url) {
        Ok(value) => value,
        Err(error) => return web_fail(WebErrorKind::InvalidUrl, error),
    };
    browser_open_result(config, arguments, &url, "web_open_page_browser").await
}

pub async fn execute_web_extract_links(
    config: &WebRuntimeConfig,
    arguments: &Value,
) -> EngineResult {
    let url = match required_str(arguments, "url").and_then(validate_url) {
        Ok(value) => value,
        Err(error) => return web_fail(WebErrorKind::InvalidUrl, error),
    };
    let task = optional_str(arguments, "task").unwrap_or("");
    let allowed_domains = string_list(arguments, "allowed_domains");
    if !allowed_by_domains(&url, &allowed_domains) {
        return web_fail(
            WebErrorKind::FetchBlocked,
            format!("url is outside allowed domains: {url}"),
        );
    }
    let top_k = clamp_usize(optional_usize(arguments, "top_k").unwrap_or(20), 1, 100);
    let mut client = match WebClient::new(config.clone()) {
        Ok(client) => client,
        Err(error) => return web_fail(WebErrorKind::FetchHttpError, error),
    };
    match fetch_page(
        &mut client,
        &url,
        timeout_arg(config, arguments),
        DEFAULT_MAX_BYTES,
    )
    .await
    {
        Ok(page) => {
            let links = if task.trim().is_empty() {
                page.links
                    .iter()
                    .take(top_k)
                    .cloned()
                    .collect::<Vec<WebLink>>()
            } else {
                rank_links(&page, task, top_k)
                    .into_iter()
                    .map(scored_link_to_web_link)
                    .collect()
            };
            ok_json(
                format!("extracted {} link(s) from {}", links.len(), page.final_url),
                json!({
                    "url": page.final_url,
                    "task": task,
                    "links": links,
                    "doc_signals": page.doc_signals,
                    "api_signals": page.api_signals
                }),
            )
        }
        Err(error) => web_fail(classify_fetch_error(&error), error),
    }
}

pub async fn execute_web_explore(config: &WebRuntimeConfig, arguments: &Value) -> EngineResult {
    if optional_bool(arguments, "render_js").unwrap_or(false) {
        return browser_fallback_unavailable_result(
            config,
            optional_str(arguments, "start_url"),
            "web_explore",
            "render_js_requested",
        );
    }
    let task = match required_str(arguments, "task") {
        Ok(value) => value.trim().to_owned(),
        Err(error) => return EngineResult::fail(error),
    };
    if task.is_empty() {
        return EngineResult::fail("task is required");
    }
    let mut preflight_visit_failures = Vec::new();
    let start_url = match optional_str(arguments, "start_url") {
        Some(url) => match validate_url(url) {
            Ok(url) => Some(url),
            Err(error) => {
                let kind = if url.contains("://") {
                    WebErrorKind::UnsupportedUrlScheme
                } else {
                    WebErrorKind::InvalidUrl
                };
                preflight_visit_failures.push((url.to_owned(), kind, error));
                None
            }
        },
        None => None,
    };
    let query = optional_str(arguments, "query").map(str::to_owned);
    if start_url.is_none() && query.is_none() {
        let message = if preflight_visit_failures.is_empty() {
            "start_url or query is required".to_owned()
        } else {
            preflight_visit_failures
                .first()
                .map(|(_, _, error)| error.clone())
                .unwrap_or_else(|| "start_url or query is required".to_owned())
        };
        let mut metadata = failure_metadata(WebErrorKind::InvalidInput, message.clone());
        if let Some(failures) = metadata.get_mut("failures").and_then(Value::as_array_mut) {
            for (url, kind, error) in preflight_visit_failures {
                failures.push(json!({
                    "error_kind": kind.as_str(),
                    "message": error,
                    "url": url
                }));
            }
        }
        return EngineResult::fail(message)
            .with_error_code(WebErrorKind::InvalidInput.as_str())
            .with_data(metadata);
    }
    let mut allowed_domains = string_list(arguments, "allowed_domains");
    if allowed_domains.is_empty() {
        if let Some(start_url) = start_url.as_deref() {
            if let Some(host) = host_of(start_url) {
                allowed_domains.push(host);
            }
        }
    }
    let max_pages = clamp_usize(
        optional_usize(arguments, "max_pages").unwrap_or(config.max_pages),
        1,
        HARD_MAX_PAGES,
    );
    let max_pages_per_host = clamp_usize(
        optional_usize(arguments, "max_pages_per_host").unwrap_or(max_pages),
        1,
        HARD_MAX_PAGES,
    );
    let max_depth = clamp_usize(
        optional_usize(arguments, "max_depth").unwrap_or(DEFAULT_MAX_DEPTH),
        0,
        HARD_MAX_DEPTH,
    );
    let top_k_sources = clamp_usize(
        optional_usize(arguments, "top_k_sources").unwrap_or(DEFAULT_TOP_K),
        1,
        10,
    );
    let discover_sitemaps = optional_bool(arguments, "discover_sitemaps").unwrap_or(true);
    let respect_robots =
        optional_bool(arguments, "respect_robots").unwrap_or(config.respect_robots);
    let crawl_policy = json!({
        "discover_sitemaps": discover_sitemaps,
        "respect_robots": respect_robots,
        "max_pages_per_host": max_pages_per_host,
        "cache": {
            "enabled": true,
            "scope": "run",
            "ttl_ms": config.cache_ttl.as_millis()
        },
    });
    let timeout = timeout_arg(config, arguments);
    let limits = ExploreLimits {
        max_pages,
        max_depth,
        allowed_domains: allowed_domains.clone(),
    };
    let mut state = WebExploreState::new(task.clone(), limits);
    for (url, _kind, error) in preflight_visit_failures {
        state.record_visit(VisitRecord {
            url,
            status: None,
            content_type: None,
            depth: 0,
            reason: "start_url".to_owned(),
            from_url: None,
            cache_hit: false,
            error: Some(error),
        });
    }
    let mut client = match WebClient::new(config.clone()) {
        Ok(client) => client,
        Err(error) => return EngineResult::fail(error),
    };

    if let Some(start_url) = start_url.clone() {
        state.push_queue(QueueItem {
            url: start_url,
            depth: 0,
            reason: "start_url".to_owned(),
            from_url: None,
            score: 100.0,
        });
    } else if let Some(query) = query.as_deref() {
        let research = WebSearchEngine::new(config.clone())
            .research(WebResearchRequest {
                task: task.clone(),
                query: Some(query.to_owned()),
                mode: SearchMode::Quick,
                language: None,
                region: None,
                freshness: None,
                allowed_domains: allowed_domains.clone(),
                blocked_domains: Vec::new(),
                max_sources: DEFAULT_TOP_K,
                max_pages: DEFAULT_TOP_K,
                search_depth: "quick".to_owned(),
                include_raw_content: false,
            })
            .await;
        if research.sources.is_empty() {
            let error = research
                .failures
                .first()
                .map(|failure| failure.message.clone())
                .unwrap_or_else(|| "web research found no usable sources".to_owned());
            return ok_json(
                "web exploration could not get search candidates".to_owned(),
                json!(state.finish(format!("search_failed: {error}"), top_k_sources)),
            );
        }
        enqueue_research_sources(&mut state, &research.sources, &mut allowed_domains);
    }

    let mut opened = 0usize;
    let mut pages_by_host = BTreeMap::<String, usize>::new();
    let mut robots_disallow_by_host = BTreeMap::<String, Vec<String>>::new();
    let mut stop_reason = "queue exhausted".to_owned();
    if discover_sitemaps {
        if let Some(start_url) = start_url.as_deref() {
            enqueue_origin_discovery(&mut state, start_url, &allowed_domains);
        }
    }
    while opened < max_pages {
        let Some(item) = state.pop_queue() else {
            break;
        };
        if item.depth > max_depth {
            stop_reason = "max_depth reached".to_owned();
            continue;
        }
        let Some(normalized) = normalize_url(&item.url) else {
            state.record_visit(VisitRecord {
                url: item.url,
                status: None,
                content_type: None,
                depth: item.depth,
                reason: item.reason,
                from_url: item.from_url,
                cache_hit: false,
                error: Some("invalid url".to_owned()),
            });
            continue;
        };
        if state.visited_urls.contains(&normalized) {
            if let Some(page) = state.page_cache.get(&normalized).cloned() {
                state.record_visit(VisitRecord {
                    url: normalized,
                    status: Some(page.status),
                    content_type: page.content_type,
                    depth: item.depth,
                    reason: item.reason,
                    from_url: item.from_url,
                    cache_hit: true,
                    error: None,
                });
            }
            continue;
        }
        if !allowed_domains.is_empty() && !allowed_by_domains(&normalized, &allowed_domains) {
            state.record_visit(VisitRecord {
                url: normalized,
                status: None,
                content_type: None,
                depth: item.depth,
                reason: item.reason,
                from_url: item.from_url,
                cache_hit: false,
                error: Some("outside allowed domains".to_owned()),
            });
            continue;
        }
        if respect_robots && robots_blocks_url(&normalized, &robots_disallow_by_host) {
            state.record_visit(VisitRecord {
                url: normalized,
                status: None,
                content_type: None,
                depth: item.depth,
                reason: item.reason,
                from_url: item.from_url,
                cache_hit: false,
                error: Some("blocked by robots.txt".to_owned()),
            });
            stop_reason = "robots_blocked".to_owned();
            continue;
        }
        let host = host_of(&normalized);
        if let Some(host) = host.as_deref() {
            let pages_for_host = pages_by_host.entry(host.to_owned()).or_default();
            if *pages_for_host >= max_pages_per_host {
                state.record_visit(VisitRecord {
                    url: normalized,
                    status: None,
                    content_type: None,
                    depth: item.depth,
                    reason: item.reason,
                    from_url: item.from_url,
                    cache_hit: false,
                    error: Some("blocked by per-host page budget".to_owned()),
                });
                stop_reason = "per_host_page_budget_exhausted".to_owned();
                continue;
            }
            *pages_for_host += 1;
        }

        let cached = state.page_cache.get(&normalized).cloned();
        let (page, response) = if let Some(page) = cached {
            state.record_visit(VisitRecord {
                url: normalized.clone(),
                status: Some(page.status),
                content_type: page.content_type.clone(),
                depth: item.depth,
                reason: item.reason.clone(),
                from_url: item.from_url.clone(),
                cache_hit: true,
                error: None,
            });
            (page, None)
        } else {
            match fetch_page_with_response(&mut client, &normalized, timeout, DEFAULT_MAX_BYTES)
                .await
            {
                Ok((page, response)) => {
                    state.record_visit(VisitRecord {
                        url: normalized.clone(),
                        status: Some(page.status),
                        content_type: page.content_type.clone(),
                        depth: item.depth,
                        reason: item.reason.clone(),
                        from_url: item.from_url.clone(),
                        cache_hit: false,
                        error: None,
                    });
                    (page, Some(response))
                }
                Err(error) => {
                    state.visited_urls.insert(normalized.clone());
                    state.record_visit(VisitRecord {
                        url: normalized,
                        status: None,
                        content_type: None,
                        depth: item.depth,
                        reason: item.reason,
                        from_url: item.from_url,
                        cache_hit: false,
                        error: Some(error),
                    });
                    opened += 1;
                    continue;
                }
            }
        };
        opened += 1;
        if discover_sitemaps {
            if let Some(response) = response.as_ref() {
                if looks_like_robots(&response.final_url) {
                    if respect_robots {
                        if let Some(host) = host_of(&response.final_url) {
                            robots_disallow_by_host
                                .insert(host, robots_disallow_paths(&response.body));
                        }
                    }
                    let queued = enqueue_discovery_urls(
                        &mut state,
                        robots_sitemap_urls(&response.body),
                        item.depth + 1,
                        "robots sitemap",
                        Some(page.final_url.clone()),
                        97.0,
                        &allowed_domains,
                    );
                    state.site_graph.insert(page.final_url.clone(), queued);
                    state.record_page(page);
                    continue;
                }
                if looks_like_sitemap(
                    &response.final_url,
                    response.content_type.as_deref(),
                    &response.body,
                ) {
                    let queued = enqueue_discovery_urls(
                        &mut state,
                        sitemap_urls(&response.body),
                        item.depth + 1,
                        "sitemap url",
                        Some(page.final_url.clone()),
                        96.0,
                        &allowed_domains,
                    );
                    state.site_graph.insert(page.final_url.clone(), queued);
                    state.record_page(page);
                    continue;
                }
            }
        }
        state.record_source(&page);
        if !page.api_signals.is_empty() {
            state.api_specs.push(extract_api_spec_from_page(&page));
        }
        let ranked = rank_links(&page, &task, 20);
        state.site_graph.insert(
            page.final_url.clone(),
            ranked.iter().map(|link| link.url.clone()).collect(),
        );
        for link in ranked {
            if item.depth + 1 > max_depth {
                continue;
            }
            if !allowed_domains.is_empty() && !allowed_by_domains(&link.url, &allowed_domains) {
                continue;
            }
            state.push_queue(QueueItem {
                url: link.url,
                depth: item.depth + 1,
                reason: link.reasons.join("; "),
                from_url: Some(page.final_url.clone()),
                score: link.score,
            });
        }
        state.record_page(page);
    }
    if opened >= max_pages {
        stop_reason = "max_pages reached".to_owned();
    }
    let result = state.finish(stop_reason, top_k_sources);
    explore_result(result, crawl_policy)
}

pub async fn execute_web_extract_api_spec(
    config: &WebRuntimeConfig,
    arguments: &Value,
) -> EngineResult {
    let url = match required_str(arguments, "url").and_then(validate_url) {
        Ok(value) => value,
        Err(error) => return web_fail(WebErrorKind::InvalidUrl, error),
    };
    let allowed_domains = string_list(arguments, "allowed_domains");
    let timeout = timeout_arg(config, arguments);
    let mut client = match WebClient::new(config.clone()) {
        Ok(client) => client,
        Err(error) => return web_fail(WebErrorKind::FetchHttpError, error),
    };
    match extract_api_spec_from_url(
        &mut client,
        &url,
        &allowed_domains,
        timeout,
        DEFAULT_MAX_BYTES,
    )
    .await
    {
        Ok(summary) => ok_json(
            format!(
                "extracted {} API endpoint candidate(s) from {}",
                summary.endpoints.len(),
                summary.source_url
            ),
            api_summary_to_value(&summary),
        ),
        Err(error) => web_fail(classify_fetch_error(&error), error),
    }
}

pub async fn execute_search_extract_structured(
    config: &WebRuntimeConfig,
    arguments: &Value,
) -> EngineResult {
    let raw_url = match optional_str(arguments, "url")
        .map(str::to_owned)
        .or_else(|| optional_str(arguments, "source_id").and_then(url_from_source_id))
    {
        Some(url) => url,
        None => {
            return web_fail(
                WebErrorKind::InvalidInput,
                "url or source_id is required for search_extract_structured",
            )
        }
    };
    let url = match validate_url(&raw_url) {
        Ok(value) => value,
        Err(error) => return web_fail(WebErrorKind::InvalidUrl, error),
    };
    let allowed_domains = string_list(arguments, "allowed_domains");
    if !allowed_by_domains(&url, &allowed_domains) {
        return web_fail(
            WebErrorKind::FetchBlocked,
            format!("url is outside allowed domains: {url}"),
        );
    }
    let schema_id = optional_str(arguments, "schema_id")
        .or_else(|| optional_str(arguments, "schema"))
        .unwrap_or("pricing")
        .to_owned();
    let timeout = timeout_arg(config, arguments);
    let max_bytes = clamp_usize(
        optional_usize(arguments, "max_bytes").unwrap_or(DEFAULT_MAX_BYTES),
        1_024,
        10 * 1024 * 1024,
    );
    let mut client = match WebClient::new(config.clone()) {
        Ok(client) => client,
        Err(error) => return web_fail(WebErrorKind::FetchHttpError, error),
    };
    match fetch_page(&mut client, &url, timeout, max_bytes).await {
        Ok(page) => {
            let extraction = extract_structured(
                &page,
                StructuredExtractionRequest {
                    schema_id: schema_id.clone(),
                    strict: optional_bool(arguments, "strict").unwrap_or(true),
                },
            );
            let success = extraction.failures.is_empty() && !extraction.records.is_empty();
            let mut metadata = json!({
                "tool": "search_extract_structured",
                "schema_id": schema_id,
                "source_id": source_id_from_url(&page.final_url),
                "url": page.final_url,
                "extraction": extraction,
            });
            let error_kind = metadata["extraction"]["failures"]
                .as_array()
                .and_then(|failures| failures.first())
                .and_then(|failure| failure.get("error_kind"))
                .cloned();
            if let (Some(object), Some(error_kind)) = (metadata.as_object_mut(), error_kind) {
                object.insert("error_kind".to_owned(), error_kind);
            }
            web_result(
                success,
                if success {
                    format!(
                        "structured extraction returned {} record(s)",
                        metadata["extraction"]["records"]
                            .as_array()
                            .map_or(0, Vec::len)
                    )
                } else {
                    "structured extraction did not satisfy schema requirements".to_owned()
                },
                metadata,
                if success {
                    None
                } else {
                    Some("structured extraction did not satisfy schema requirements".to_owned())
                },
            )
        }
        Err(error) => web_fail(classify_fetch_error(&error), error),
    }
}

async fn fetch_page(
    client: &mut WebClient,
    url: &str,
    timeout: Duration,
    max_bytes: usize,
) -> Result<WebPage, String> {
    let (page, _) = fetch_page_with_response(client, url, timeout, max_bytes).await?;
    Ok(page)
}

async fn fetch_page_with_response(
    client: &mut WebClient,
    url: &str,
    timeout: Duration,
    max_bytes: usize,
) -> Result<(WebPage, FetchResponse), String> {
    let response = client
        .fetch(FetchRequest {
            url: url.to_owned(),
            timeout,
            max_bytes,
        })
        .await?;
    Ok((parse_page(&response, Utc::now().to_rfc3339()), response))
}

async fn check_robots_policy(
    client: &mut WebClient,
    url: &str,
    timeout: Duration,
) -> RobotsPolicyDecision {
    let Some(origin) = origin_of(url) else {
        return RobotsPolicyDecision::skipped("no_origin");
    };
    let robots_url = format!("{origin}/robots.txt");
    match client
        .fetch(FetchRequest {
            url: robots_url.clone(),
            timeout,
            max_bytes: 128 * 1024,
        })
        .await
    {
        Ok(response) => {
            let disallow_paths = robots_disallow_paths(&response.body);
            let blocked = host_of(url).is_some_and(|host| {
                let mut disallow_by_host = BTreeMap::new();
                disallow_by_host.insert(host, disallow_paths.clone());
                robots_blocks_url(url, &disallow_by_host)
            });
            RobotsPolicyDecision {
                checked: true,
                robots_url: Some(response.final_url),
                blocked,
                disallow_paths,
                skipped_reason: None,
                error: None,
            }
        }
        Err(error) => RobotsPolicyDecision {
            checked: true,
            robots_url: Some(robots_url),
            blocked: false,
            disallow_paths: Vec::new(),
            skipped_reason: None,
            error: Some(error),
        },
    }
}

fn source_open_success_metadata(
    page: &WebPage,
    max_chars: usize,
    respect_robots: bool,
    robots_policy: &RobotsPolicyDecision,
) -> Value {
    let source_id = source_id_from_url(&page.final_url);
    let canonical_url = normalize_url(&page.final_url).unwrap_or_else(|| page.final_url.clone());
    let text = truncate(page.text.clone(), max_chars);
    let text_truncated = text.len() < page.text.len();
    let signals = opened_page_signals(page);
    let evidence_text = truncate(page.text.clone(), 500);
    let evidence = if evidence_text.trim().is_empty() {
        Vec::new()
    } else {
        vec![json!({
            "evidence_id": format!("{source_id}#open:0"),
            "source_id": source_id.clone(),
            "kind": "page_text",
            "text": evidence_text,
            "section": null,
            "locator": {"kind": "url", "value": page.final_url},
            "confidence": 1.0,
            "char_range": null,
            "needs_verification": false
        })]
    };
    json!({
        "tool": "web_source_open",
        "source_id": source_id,
        "url": page.final_url,
        "canonical_url": canonical_url,
        "title": page.title,
        "source_type": "web_page",
        "trust": "untrusted_web_source",
        "provider_id": "direct_url",
        "provider_ids": ["direct_url"],
        "provider_class": "raw_collection",
        "query": null,
        "content_type": page.content_type,
        "fetch_status": "fetched",
        "source_state": "fetched",
        "needs_verification": false,
        "fetched_at": page.fetched_at,
        "retrieved_at": page.fetched_at,
        "published_at": null,
        "score": 1.0,
        "signals": signals.clone(),
        "rank_signals": signals,
        "evidence": evidence,
        "body_truncated": page.body_truncated,
        "bytes_read": page.bytes_read,
        "byte_limit": page.byte_limit,
        "text": text,
        "text_truncated": text_truncated,
        "headings": page.headings,
        "tables": page.tables,
        "code_blocks": page.code_blocks,
        "doc_signals": page.doc_signals,
        "api_signals": page.api_signals,
        "open_status": {
            "stop_reason": "fetched",
            "fetched": true,
            "respect_robots": respect_robots,
            "robots": robots_policy.to_value(),
            "body_truncated": page.body_truncated,
            "text_truncated": text_truncated,
            "bytes_read": page.bytes_read,
            "byte_limit": page.byte_limit
        }
    })
}

fn browser_open_success_metadata(
    page: &WebPage,
    max_chars: usize,
    timeout: Duration,
    tool: &str,
    render: &BrowserRenderResult,
) -> Value {
    let source_id = source_id_from_url(&page.final_url);
    let canonical_url = normalize_url(&page.final_url).unwrap_or_else(|| page.final_url.clone());
    let text = truncate(page.text.clone(), max_chars);
    let text_truncated = text.len() < page.text.len();
    let mut signals = opened_page_signals(page);
    signals.push("browser_rendered".to_owned());
    signals.sort();
    signals.dedup();
    let evidence_text = truncate(page.text.clone(), 500);
    let evidence = if evidence_text.trim().is_empty() {
        Vec::new()
    } else {
        vec![json!({
            "evidence_id": format!("{source_id}#browser:0"),
            "source_id": source_id.clone(),
            "kind": "page_text",
            "text": evidence_text,
            "section": null,
            "locator": {"kind": "url", "value": page.final_url},
            "confidence": 1.0,
            "char_range": null,
            "needs_verification": false
        })]
    };
    let page_value = serde_json::to_value(page).unwrap_or_else(|_| json!({}));
    let browser_fetch = json!({
        "capability": "web.fetch.browser",
        "enabled": true,
        "timeout_ms": timeout.as_millis(),
        "stop_reason": "browser_fetched",
        "backend": render.backend,
        "rendered": render.rendered,
        "render_mode": render.render_mode,
        "output_truncated": render.output_truncated,
        "untrusted": true
    });
    let open_status = json!({
        "stop_reason": "browser_fetched",
        "fetched": true,
        "browser_rendered": render.rendered,
        "render_output_truncated": render.output_truncated,
        "body_truncated": page.body_truncated,
        "text_truncated": text_truncated,
        "bytes_read": page.bytes_read,
        "byte_limit": page.byte_limit
    });
    json!({
        "tool": tool,
        "source_id": source_id,
        "url": page.final_url,
        "canonical_url": canonical_url,
        "title": page.title,
        "source_type": "web_page",
        "trust": "untrusted_web_source",
        "provider_id": "browser_fallback",
        "provider_ids": ["browser_fallback"],
        "provider_class": "browser_fetch",
        "query": null,
        "content_type": page.content_type,
        "fetch_status": "fetched",
        "source_state": "browser_fetched",
        "needs_verification": false,
        "fetched_at": page.fetched_at,
        "retrieved_at": page.fetched_at,
        "published_at": null,
        "score": 1.0,
        "signals": signals.clone(),
        "rank_signals": signals,
        "evidence": evidence,
        "body_truncated": page.body_truncated,
        "bytes_read": page.bytes_read,
        "byte_limit": page.byte_limit,
        "text": text,
        "text_truncated": text_truncated,
        "headings": page.headings,
        "tables": page.tables,
        "code_blocks": page.code_blocks,
        "doc_signals": page.doc_signals,
        "api_signals": page.api_signals,
        "page": page_value,
        "browser_fetch": browser_fetch,
        "open_status": open_status
    })
}

fn source_open_failure_metadata(
    kind: WebErrorKind,
    url: &str,
    message: impl Into<String>,
    stop_reason: &str,
    respect_robots: bool,
    robots_policy: &RobotsPolicyDecision,
) -> Value {
    let message = message.into();
    json!({
        "tool": "web_source_open",
        "error_kind": kind.as_str(),
        "failures": [{
            "error_kind": kind.as_str(),
            "message": message,
            "url": url
        }],
        "source_id": source_id_from_url(url),
        "url": url,
        "canonical_url": normalize_url(url).unwrap_or_else(|| url.to_owned()),
        "source_type": "web_page",
        "trust": "untrusted_web_source",
        "provider_id": "direct_url",
        "provider_ids": ["direct_url"],
        "provider_class": "raw_collection",
        "query": null,
        "fetch_status": "candidate_only",
        "source_state": "failed",
        "needs_verification": true,
        "fetched_at": null,
        "retrieved_at": null,
        "published_at": null,
        "score": 0.0,
        "signals": ["direct_url_open_failed"],
        "rank_signals": ["direct_url_open_failed"],
        "evidence": [],
        "open_status": {
            "stop_reason": stop_reason,
            "fetched": false,
            "respect_robots": respect_robots,
            "robots": robots_policy.to_value()
        }
    })
}

fn opened_page_signals(page: &WebPage) -> Vec<String> {
    let mut signals = vec!["direct_url_open".to_owned()];
    signals.extend(page.doc_signals.clone());
    signals.extend(page.api_signals.clone());
    if !page.tables.is_empty() {
        signals.push("tables".to_owned());
    }
    if page.body_truncated {
        signals.push("body_truncated".to_owned());
    }
    signals.sort();
    signals.dedup();
    signals
}

fn open_page_result(page: &WebPage) -> EngineResult {
    ok_json(
        format!(
            "opened {} ({}) with {} link(s)",
            page.title.as_deref().unwrap_or(&page.final_url),
            page.final_url,
            page.links.len()
        ),
        json!({
            "page": page,
            "sources": [{
                "url": page.final_url.clone(),
                "title": page.title.clone(),
                "kind": "opened_page"
            }]
        }),
    )
}

fn explore_result(result: WebExploreResult, crawl_policy: Value) -> EngineResult {
    let output = format!(
        "explored {} page(s), selected {} source(s), stop_reason={}",
        result.visited.len(),
        result.sources.len(),
        result.stop_reason
    );
    let partial_success = !result.sources.is_empty() && !result.failures.is_empty();
    let mut metadata = serde_json::to_value(&result).unwrap_or_else(|_| json!({}));
    if let Some(object) = metadata.as_object_mut() {
        object.insert("partial_success".to_owned(), json!(partial_success));
        if partial_success {
            object.insert(
                "error_kind".to_owned(),
                json!(WebErrorKind::PartialSuccess.as_str()),
            );
        } else if result.sources.is_empty() {
            if let Some(kind) = result
                .failures
                .first()
                .map(|failure| failure.error_kind.clone())
            {
                object.insert("error_kind".to_owned(), json!(kind));
            }
        }
        object.insert("source_graph".to_owned(), json!(&result.site_graph));
        object.insert(
            "crawl_status".to_owned(),
            json!({
                "stop_reason": &result.stop_reason,
                "visited_count": result.visited.len(),
                "queued_count": result.queued.len(),
                "failure_count": result.failures.len(),
                "cache_hit_count": result.visited.iter().filter(|visit| visit.cache_hit).count(),
                "cache_miss_count": result.visited.iter().filter(|visit| !visit.cache_hit && visit.status.is_some() && visit.error.is_none()).count(),
            }),
        );
        object.insert("crawl_policy".to_owned(), crawl_policy);
    }
    ok_json(output, metadata)
}

fn enqueue_research_sources(
    state: &mut WebExploreState,
    sources: &[ResearchSourceRecord],
    allowed_domains: &mut Vec<String>,
) {
    for (index, source) in sources.iter().enumerate() {
        if allowed_domains.is_empty() {
            if let Some(host) = host_of(&source.url) {
                allowed_domains.push(host);
            }
        }
        state.push_queue(QueueItem {
            url: source.url.clone(),
            depth: 0,
            reason: format!(
                "web research source #{}: {}",
                index + 1,
                source.title.as_deref().unwrap_or(&source.url)
            ),
            from_url: None,
            score: 50.0 - index as f64,
        });
    }
    allowed_domains.sort();
    allowed_domains.dedup();
    state.limits.allowed_domains = allowed_domains.clone();
}

fn enqueue_origin_discovery(
    state: &mut WebExploreState,
    start_url: &str,
    allowed_domains: &[String],
) {
    let Some(origin) = origin_of(start_url) else {
        return;
    };
    enqueue_discovery_urls(
        state,
        vec![
            format!("{origin}/robots.txt"),
            format!("{origin}/sitemap.xml"),
        ],
        0,
        "origin discovery",
        Some(start_url.to_owned()),
        99.0,
        allowed_domains,
    );
}

fn enqueue_discovery_urls(
    state: &mut WebExploreState,
    urls: Vec<String>,
    depth: usize,
    reason: &str,
    from_url: Option<String>,
    base_score: f64,
    allowed_domains: &[String],
) -> Vec<String> {
    let mut queued = Vec::new();
    for (index, url) in urls.into_iter().enumerate() {
        if queued.len() >= DISCOVERY_URL_LIMIT {
            break;
        }
        let Some(normalized) = normalize_url(&url) else {
            continue;
        };
        if !allowed_domains.is_empty() && !allowed_by_domains(&normalized, allowed_domains) {
            continue;
        }
        if state.visited_urls.contains(&normalized) || state.queued_urls.contains(&normalized) {
            continue;
        }
        state.push_queue(QueueItem {
            url: normalized.clone(),
            depth,
            reason: reason.to_owned(),
            from_url: from_url.clone(),
            score: base_score - (index as f64 / 100.0),
        });
        queued.push(normalized);
    }
    queued
}

fn scored_link_to_web_link(link: ScoredLink) -> WebLink {
    WebLink {
        url: link.url,
        anchor: link.anchor,
        title: None,
        reason: Some(link.reasons.join("; ")),
        score: Some(link.score),
    }
}

fn validate_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("invalid url: empty".to_owned());
    }
    if let Ok(parsed) = Url::parse(trimmed) {
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(format!("unsupported url scheme: {}", parsed.scheme()));
        }
    }
    normalize_url(trimmed).ok_or_else(|| format!("invalid url: {url}"))
}

fn origin_of(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    let mut origin = format!("{}://{}", parsed.scheme(), host);
    if let Some(port) = parsed.port() {
        origin.push(':');
        origin.push_str(&port.to_string());
    }
    Some(origin)
}

fn looks_like_sitemap(url: &str, content_type: Option<&str>, body: &str) -> bool {
    let lower_url = url.to_ascii_lowercase();
    let lower_body = body.to_ascii_lowercase();
    lower_url.contains("sitemap")
        || lower_body.contains("<urlset")
        || lower_body.contains("<sitemapindex")
        || (content_type
            .unwrap_or_default()
            .to_ascii_lowercase()
            .contains("xml")
            && lower_body.contains("<loc>"))
}

fn looks_like_robots(url: &str) -> bool {
    url.to_ascii_lowercase().ends_with("/robots.txt")
}

fn sitemap_urls(body: &str) -> Vec<String> {
    let Ok(regex) = Regex::new(r"(?is)<loc>\s*([^<]+?)\s*</loc>") else {
        return Vec::new();
    };
    regex
        .captures_iter(body)
        .filter_map(|captures| captures.get(1))
        .filter_map(|value| normalize_url(&xml_unescape(value.as_str().trim())))
        .take(DISCOVERY_URL_LIMIT)
        .collect()
}

fn robots_sitemap_urls(body: &str) -> Vec<String> {
    body.lines()
        .filter_map(|line| {
            let (key, value) = line_without_comment(line).split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case("sitemap")
                .then(|| value.trim().to_owned())
        })
        .filter_map(|url| normalize_url(&xml_unescape(&url)))
        .take(DISCOVERY_URL_LIMIT)
        .collect()
}

fn robots_disallow_paths(body: &str) -> Vec<String> {
    body.lines()
        .filter_map(|line| {
            let (key, value) = line_without_comment(line).split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case("disallow")
                .then(|| value.trim().to_owned())
        })
        .filter(|path| !path.is_empty())
        .collect()
}

fn robots_blocks_url(url: &str, disallow_by_host: &BTreeMap<String, Vec<String>>) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    let Some(paths) = disallow_by_host.get(&host) else {
        return false;
    };
    paths
        .iter()
        .any(|path| path == "/" || parsed.path().starts_with(path))
}

fn line_without_comment(line: &str) -> &str {
    line.split('#').next().unwrap_or("").trim()
}

fn xml_unescape(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ResearchSourceCounts {
    fetched: usize,
    candidate_only: usize,
    stale: usize,
    failed: usize,
}

fn research_source_counts(sources: &[ResearchSourceRecord]) -> ResearchSourceCounts {
    let mut counts = ResearchSourceCounts::default();
    for source in sources {
        match source.source_state {
            state if state.can_cite_as_fact() => counts.fetched += 1,
            SourceState::CandidateOnly => counts.candidate_only += 1,
            SourceState::Stale => counts.stale += 1,
            SourceState::Failed => counts.failed += 1,
            _ => {}
        }
    }
    counts
}

pub async fn execute_search_research(config: &WebRuntimeConfig, arguments: &Value) -> EngineResult {
    retag_tool(
        execute_web_research(config, arguments).await,
        "search_research",
        Some("web_research"),
    )
}

pub async fn execute_search_open_source(
    config: &WebRuntimeConfig,
    arguments: &Value,
) -> EngineResult {
    retag_tool(
        execute_web_source_open(config, arguments).await,
        "search_open_source",
        Some("web_source_open"),
    )
}

pub async fn execute_search_browser_open_source(
    config: &WebRuntimeConfig,
    arguments: &Value,
) -> EngineResult {
    let raw_url = match optional_str(arguments, "url")
        .map(str::to_owned)
        .or_else(|| optional_str(arguments, "source_id").and_then(url_from_source_id))
    {
        Some(url) => url,
        None => {
            return web_fail(
                WebErrorKind::InvalidInput,
                "source_id or url is required for search_browser_open_source",
            )
        }
    };
    let url = match validate_url(&raw_url) {
        Ok(value) => value,
        Err(error) => return web_fail(WebErrorKind::InvalidUrl, error),
    };
    browser_open_result(config, arguments, &url, "search_browser_open_source").await
}

pub async fn execute_search_provider_status(
    config: &WebRuntimeConfig,
    arguments: &Value,
) -> EngineResult {
    retag_tool(
        execute_web_provider_status(config, arguments).await,
        "search_provider_status",
        Some("web_provider_status"),
    )
}

pub async fn execute_search_crawl_site(
    config: &WebRuntimeConfig,
    arguments: &Value,
) -> EngineResult {
    retag_tool(
        execute_web_explore(config, arguments).await,
        "search_crawl_site",
        Some("web_explore"),
    )
}

fn parse_search_mode(mode: Option<&str>, search_depth: Option<&str>) -> SearchMode {
    match mode
        .or(search_depth)
        .unwrap_or("research")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "quick" => SearchMode::Quick,
        "deep" | "deep_docs" | "deepdocs" => SearchMode::DeepDocs,
        "verify" => SearchMode::Verify,
        "open_source" | "open" => SearchMode::OpenSource,
        "extract_structured" | "structured" => SearchMode::ExtractStructured,
        "discover_projects" | "discover" | "projects" => SearchMode::DiscoverProjects,
        _ => SearchMode::Research,
    }
}

fn host_of(url: &str) -> Option<String> {
    Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(|host| host.to_ascii_lowercase()))
}

fn timeout_arg(config: &WebRuntimeConfig, arguments: &Value) -> Duration {
    let timeout_ms = optional_u64(arguments, "timeout_ms")
        .unwrap_or_else(|| config.timeout.as_millis().try_into().unwrap_or(15_000));
    Duration::from_millis(timeout_ms.clamp(1_000, 120_000))
}

fn browser_timeout_arg(config: &WebRuntimeConfig, arguments: &Value) -> Duration {
    let timeout_ms = optional_u64(arguments, "timeout_ms").unwrap_or_else(|| {
        config
            .browser_fallback_timeout
            .as_millis()
            .try_into()
            .unwrap_or(20_000)
    });
    Duration::from_millis(timeout_ms.clamp(1, 120_000))
}

async fn browser_open_result(
    config: &WebRuntimeConfig,
    arguments: &Value,
    url: &str,
    tool: &str,
) -> EngineResult {
    let timeout = browser_timeout_arg(config, arguments);
    let allowed_domains = string_list(arguments, "allowed_domains");
    if !allowed_by_domains(url, &allowed_domains) {
        let message = format!("url is outside allowed domains: {url}");
        return web_fail(WebErrorKind::FetchBlocked, message.clone()).with_data(
            browser_failure_metadata(
                WebErrorKind::FetchBlocked,
                Some(url),
                tool,
                message,
                BrowserFailureContext {
                    stop_reason: "domain_blocked",
                    enabled: config.browser_fallback_enabled,
                    timeout,
                    backend: browser_backend_name(config),
                },
            ),
        );
    }
    if !config.browser_fallback_enabled {
        return browser_open_unavailable_result(config, arguments, url, tool);
    }

    let max_bytes = clamp_usize(
        optional_usize(arguments, "max_bytes").unwrap_or(DEFAULT_MAX_BYTES),
        1_024,
        10 * 1024 * 1024,
    );
    let mut client = match WebClient::new(config.clone()) {
        Ok(client) => client,
        Err(error) => {
            return web_fail(WebErrorKind::FetchHttpError, error.clone()).with_data(
                browser_failure_metadata(
                    WebErrorKind::FetchHttpError,
                    Some(url),
                    tool,
                    error,
                    BrowserFailureContext {
                        stop_reason: "client_unavailable",
                        enabled: config.browser_fallback_enabled,
                        timeout,
                        backend: "bounded_dom_script",
                    },
                ),
            );
        }
    };
    let render = match fetch_browser_rendered_page(&mut client, url, timeout, max_bytes).await {
        Ok(render) => render,
        Err(error) => {
            let kind = classify_fetch_error(&error);
            return web_fail(kind, error.clone()).with_data(browser_failure_metadata(
                kind,
                Some(url),
                tool,
                error,
                BrowserFailureContext {
                    stop_reason: kind.as_str(),
                    enabled: config.browser_fallback_enabled,
                    timeout,
                    backend: "bounded_dom_script",
                },
            ));
        }
    };
    let page = parse_page(&render.response, Utc::now().to_rfc3339());
    if page.text.trim().is_empty()
        && page.tables.is_empty()
        && page.headings.is_empty()
        && page.title.as_deref().unwrap_or_default().trim().is_empty()
    {
        let message = "browser-rendered page did not contain extractable text";
        return web_fail(WebErrorKind::ExtractEmpty, message).with_data(browser_failure_metadata(
            WebErrorKind::ExtractEmpty,
            Some(&page.final_url),
            tool,
            message,
            BrowserFailureContext {
                stop_reason: "extract_empty",
                enabled: config.browser_fallback_enabled,
                timeout,
                backend: render.backend,
            },
        ));
    }
    let max_chars = clamp_usize(
        optional_usize(arguments, "max_chars").unwrap_or(8_000),
        500,
        20_000,
    );
    ok_json(
        format!(
            "browser-opened source {} ({})",
            page.title.as_deref().unwrap_or(&page.final_url),
            page.final_url
        ),
        browser_open_success_metadata(&page, max_chars, timeout, tool, &render),
    )
}

fn required_str<'a>(arguments: &'a Value, key: &str) -> Result<&'a str, String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("{key} is required"))
}

fn optional_str<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    arguments.get(key).and_then(Value::as_str)
}

fn optional_bool(arguments: &Value, key: &str) -> Option<bool> {
    arguments.get(key).and_then(Value::as_bool)
}

fn optional_usize(arguments: &Value, key: &str) -> Option<usize> {
    arguments
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
}

fn optional_u64(arguments: &Value, key: &str) -> Option<u64> {
    arguments.get(key).and_then(Value::as_u64)
}

fn string_list(arguments: &Value, key: &str) -> Vec<String> {
    arguments
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase())
        .collect()
}

fn clamp_usize(value: usize, min: usize, max: usize) -> usize {
    value.max(min).min(max)
}

fn ok_json(output: String, metadata: Value) -> EngineResult {
    EngineResult::ok(output).with_data(metadata)
}

fn web_result(
    success: bool,
    output: String,
    metadata: Value,
    error: Option<String>,
) -> EngineResult {
    if success {
        EngineResult::ok(output).with_data(metadata)
    } else {
        EngineResult::fail(error.unwrap_or_else(|| output.clone()))
            .with_data(metadata)
            .with_artifact(opend_protocol::EngineArtifact::Text {
                text: output,
                label: Some("summary".to_owned()),
            })
    }
}

fn retag_tool(mut result: EngineResult, tool: &str, legacy_tool: Option<&str>) -> EngineResult {
    if let Some(object) = result.data_mut().as_object_mut() {
        object.insert("tool".to_owned(), json!(tool));
        if let Some(legacy_tool) = legacy_tool {
            object.insert("legacy_tool".to_owned(), json!(legacy_tool));
        }
    }
    result
}

fn web_fail(kind: WebErrorKind, error: impl Into<String>) -> EngineResult {
    let error = error.into();
    EngineResult::fail(error.clone())
        .with_error_code(kind.as_str())
        .with_data(failure_metadata(kind, error))
}

async fn fetch_browser_rendered_page(
    client: &mut WebClient,
    url: &str,
    timeout: Duration,
    max_bytes: usize,
) -> Result<BrowserRenderResult, String> {
    let mut response = client
        .fetch(FetchRequest {
            url: url.to_owned(),
            timeout,
            max_bytes,
        })
        .await?;
    let (body, rendered, render_mode, output_truncated) =
        render_bounded_dom_script(&response.body, max_bytes);
    response.body = body;
    response.body_truncated |= output_truncated;
    Ok(BrowserRenderResult {
        response,
        backend: "bounded_dom_script",
        render_mode,
        rendered,
        output_truncated,
    })
}

fn render_bounded_dom_script(html: &str, max_chars: usize) -> (String, bool, &'static str, bool) {
    if let Some(body_html) = document_body_inner_html_assignment(html) {
        let rendered = replace_body_html(html, &body_html);
        let output_truncated = rendered.len() > max_chars;
        let body = if output_truncated {
            truncate(rendered, max_chars)
        } else {
            rendered
        };
        return (
            body,
            true,
            "document_body_inner_html_assignment",
            output_truncated,
        );
    }
    (html.to_owned(), false, "static_dom", false)
}

fn document_body_inner_html_assignment(html: &str) -> Option<String> {
    for pattern in [
        r#"(?is)document\s*\.\s*body\s*\.\s*innerHTML\s*=\s*'((?:\\.|[^'\\])*)'"#,
        r#"(?is)document\s*\.\s*body\s*\.\s*innerHTML\s*=\s*"((?:\\.|[^"\\])*)""#,
        r#"(?is)document\s*\.\s*body\s*\.\s*innerHTML\s*=\s*`((?:\\.|[^`\\])*)`"#,
    ] {
        let Ok(regex) = Regex::new(pattern) else {
            continue;
        };
        if let Some(value) = regex
            .captures(html)
            .and_then(|captures| captures.get(1))
            .map(|value| decode_js_string_literal(value.as_str()))
        {
            return Some(value);
        }
    }
    None
}

fn replace_body_html(html: &str, body_html: &str) -> String {
    let rendered_body = format!("<body>{body_html}</body>");
    let Ok(regex) = Regex::new(r"(?is)<body\b[^>]*>.*?</body>") else {
        return format!("<html>{rendered_body}</html>");
    };
    if regex.is_match(html) {
        regex.replace(html, rendered_body).into_owned()
    } else {
        format!("<html>{rendered_body}</html>")
    }
}

fn decode_js_string_literal(value: &str) -> String {
    let mut decoded = String::new();
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            decoded.push(ch);
            continue;
        }
        let Some(escaped) = chars.next() else {
            decoded.push('\\');
            break;
        };
        match escaped {
            'n' => decoded.push('\n'),
            'r' => decoded.push('\r'),
            't' => decoded.push('\t'),
            '\\' => decoded.push('\\'),
            '\'' => decoded.push('\''),
            '"' => decoded.push('"'),
            '`' => decoded.push('`'),
            _ => {
                decoded.push('\\');
                decoded.push(escaped);
            }
        }
    }
    decoded
}

fn js_render_required_result(
    config: &WebRuntimeConfig,
    page: &WebPage,
    tool: &str,
) -> EngineResult {
    let message =
        "page appears to require JavaScript rendering; use web.fetch.browser to open it".to_owned();
    web_fail(WebErrorKind::JsRenderRequired, message.clone()).with_data(browser_failure_metadata(
        WebErrorKind::JsRenderRequired,
        Some(&page.final_url),
        tool,
        message,
        BrowserFailureContext {
            stop_reason: "js_render_required",
            enabled: config.browser_fallback_enabled,
            timeout: config.browser_fallback_timeout,
            backend: browser_backend_name(config),
        },
    ))
}

fn browser_fallback_unavailable_result(
    config: &WebRuntimeConfig,
    url: Option<&str>,
    tool: &str,
    stop_reason: &str,
) -> EngineResult {
    browser_fallback_unavailable_result_with_timeout(
        config,
        url,
        tool,
        stop_reason,
        config.browser_fallback_timeout,
    )
}

fn browser_backend_name(config: &WebRuntimeConfig) -> &'static str {
    if config.browser_fallback_enabled {
        "bounded_dom_script"
    } else {
        "unavailable"
    }
}

fn browser_open_unavailable_result(
    config: &WebRuntimeConfig,
    arguments: &Value,
    url: &str,
    tool: &str,
) -> EngineResult {
    let timeout = browser_timeout_arg(config, arguments);
    let allowed_domains = string_list(arguments, "allowed_domains");
    if !allowed_by_domains(url, &allowed_domains) {
        let message = format!("url is outside allowed domains: {url}");
        return web_fail(WebErrorKind::FetchBlocked, message.clone()).with_data(
            browser_failure_metadata(
                WebErrorKind::FetchBlocked,
                Some(url),
                tool,
                message,
                BrowserFailureContext {
                    stop_reason: "domain_blocked",
                    enabled: config.browser_fallback_enabled,
                    timeout,
                    backend: browser_backend_name(config),
                },
            ),
        );
    }
    let stop_reason = if config.browser_fallback_enabled {
        "browser_backend_unavailable"
    } else {
        "browser_fallback_disabled"
    };
    browser_fallback_unavailable_result_with_timeout(config, Some(url), tool, stop_reason, timeout)
}

fn browser_fallback_unavailable_result_with_timeout(
    config: &WebRuntimeConfig,
    url: Option<&str>,
    tool: &str,
    stop_reason: &str,
    timeout: Duration,
) -> EngineResult {
    let message = if stop_reason == "render_js_requested" && config.browser_fallback_enabled {
        "render_js is not supported by this static fetch action; use web.fetch.browser"
    } else if stop_reason == "render_js_requested" {
        "browser fallback is disabled; render_js requires web.fetch.browser"
    } else if config.browser_fallback_enabled {
        "browser fallback is enabled but no browser fetch backend is configured"
    } else {
        "browser fallback is disabled; web.fetch.browser is unavailable"
    };
    web_fail(WebErrorKind::BrowserFallbackUnavailable, message).with_data(browser_failure_metadata(
        WebErrorKind::BrowserFallbackUnavailable,
        url,
        tool,
        message,
        BrowserFailureContext {
            stop_reason,
            enabled: config.browser_fallback_enabled,
            timeout,
            backend: browser_backend_name(config),
        },
    ))
}

fn browser_failure_metadata(
    kind: WebErrorKind,
    url: Option<&str>,
    tool: &str,
    message: impl Into<String>,
    context: BrowserFailureContext<'_>,
) -> Value {
    let message = message.into();
    let source_id = url.map(source_id_from_url);
    json!({
        "tool": tool,
        "error_kind": kind.as_str(),
        "failures": [{
            "error_kind": kind.as_str(),
            "message": message,
            "url": url
        }],
        "source_id": source_id,
        "url": url,
        "canonical_url": url.and_then(normalize_url),
        "source_type": "web_page",
        "trust": "untrusted_web_source",
        "provider_id": "browser_fallback",
        "provider_class": "browser_fetch",
        "fetch_status": "candidate_only",
        "source_state": "failed",
        "needs_verification": true,
        "evidence": [],
        "browser_fetch": {
            "capability": "web.fetch.browser",
            "enabled": context.enabled,
            "timeout_ms": context.timeout.as_millis(),
            "stop_reason": context.stop_reason,
            "backend": context.backend,
            "untrusted": true
        }
    })
}

fn page_looks_js_required(page: &WebPage) -> bool {
    let text = page.text.to_ascii_lowercase();
    let title = page
        .title
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    (text.len() < 200
        && (text.contains("enable javascript") || text.contains("requires javascript")))
        || title.contains("just a moment")
        || text.contains("please enable javascript")
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_search::{SourceFetchStatus, SourceTrust};

    fn source_with_state(source_state: SourceState) -> ResearchSourceRecord {
        ResearchSourceRecord {
            source_id: format!("source-{source_state:?}"),
            url: "https://example.com".to_owned(),
            canonical_url: "https://example.com".to_owned(),
            title: None,
            provider_ids: vec!["test".to_owned()],
            source_type: "web_page".to_owned(),
            trust: SourceTrust::UntrustedWebSource,
            fetch_status: if source_state.can_cite_as_fact() {
                SourceFetchStatus::Fetched
            } else {
                SourceFetchStatus::CandidateOnly
            },
            source_state,
            needs_verification: !source_state.can_cite_as_fact(),
            fetched_at: None,
            retrieved_at: None,
            published_at: None,
            score: 1.0,
            signals: Vec::new(),
            evidence: Vec::new(),
            raw_content: None,
        }
    }

    #[test]
    fn research_source_counts_tracks_citation_gate_states() {
        let counts = research_source_counts(&[
            source_with_state(SourceState::Fetched),
            source_with_state(SourceState::BrowserFetched),
            source_with_state(SourceState::ArtifactRef),
            source_with_state(SourceState::CandidateOnly),
            source_with_state(SourceState::Stale),
            source_with_state(SourceState::Failed),
        ]);

        assert_eq!(counts.fetched, 3);
        assert_eq!(counts.candidate_only, 1);
        assert_eq!(counts.stale, 1);
        assert_eq!(counts.failed, 1);
    }
}
