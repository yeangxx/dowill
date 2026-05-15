use std::time::Duration;

use chrono::Utc;
use opend_protocol::ToolResult;
use opend_search::{
    allowed_by_domains, api_summary_to_value, classify_fetch_error, extract_api_spec_from_page,
    extract_api_spec_from_url, extract_structured, failure_metadata, normalize_url, parse_page,
    rank_links, source_id_from_url, truncate, url_from_source_id, ExploreLimits, FetchRequest,
    QueueItem, ResearchSourceRecord, ScoredLink, SearchMode, SearchProviderConfig,
    SearchRuntimeConfig, StructuredExtractionRequest, VisitRecord, WebClient, WebErrorKind,
    WebExploreResult, WebExploreState, WebLink, WebPage, WebResearchRequest, WebSearchEngine,
};
use serde_json::{json, Value};
use url::Url;

pub type WebRuntimeConfig = SearchRuntimeConfig;
pub type WebSearchProviderRuntimeConfig = SearchProviderConfig;

const HARD_MAX_PAGES: usize = 30;
const DEFAULT_MAX_DEPTH: usize = 2;
const HARD_MAX_DEPTH: usize = 4;
const DEFAULT_TOP_K: usize = 5;
const DEFAULT_MAX_BYTES: usize = 2 * 1024 * 1024;

pub async fn execute_web_search(config: &WebRuntimeConfig, arguments: &Value) -> ToolResult {
    let query = match required_str(arguments, "query") {
        Ok(value) => value,
        Err(error) => return ToolResult::fail(error),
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
                "snippet": source.evidence.first().map(|item| item.text.clone()).unwrap_or_default(),
                "rank": index + 1,
                "source_id": source.source_id.clone(),
                "provider_ids": source.provider_ids.clone()
            })
        })
        .collect::<Vec<_>>();
    let has_results = !results.is_empty();
    let error_kind = if has_results && !result.failures.is_empty() {
        Some(WebErrorKind::PartialSuccess.as_str().to_owned())
    } else {
        result
            .failures
            .first()
            .map(|failure| failure.error_kind.clone())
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
    ToolResult {
        success: has_results,
        output: if has_results {
            format!(
                "found {} web search candidate(s) via web_research; open pages before citing them",
                metadata["results"].as_array().map_or(0, Vec::len)
            )
        } else {
            "web search found no usable candidates via web_research".to_owned()
        },
        error: if has_results {
            None
        } else {
            metadata["research"]["failures"]
                .as_array()
                .and_then(|failures| failures.first())
                .and_then(|failure| failure.get("message"))
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| {
                    Some("web search found no usable candidates via web_research".to_owned())
                })
        },
        metadata,
        command: None,
        file_changes: Vec::new(),
    }
}

pub async fn execute_web_research(config: &WebRuntimeConfig, arguments: &Value) -> ToolResult {
    if optional_bool(arguments, "render_js").unwrap_or(false) {
        return unsupported_js_result();
    }
    let task = match required_str(arguments, "task") {
        Ok(value) => value.trim().to_owned(),
        Err(error) => {
            return ToolResult {
                success: false,
                output: String::new(),
                error: Some(error.clone()),
                metadata: failure_metadata(WebErrorKind::InvalidInput, error),
                command: None,
                file_changes: Vec::new(),
            }
        }
    };
    if task.is_empty() {
        return ToolResult {
            success: false,
            output: String::new(),
            error: Some("task is required".to_owned()),
            metadata: failure_metadata(WebErrorKind::InvalidInput, "task is required"),
            command: None,
            file_changes: Vec::new(),
        };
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
    let error_kind = if has_sources && !result.failures.is_empty() {
        Some(WebErrorKind::PartialSuccess.as_str())
    } else {
        result
            .failures
            .first()
            .map(|failure| failure.error_kind.as_str())
    };
    let output = if has_sources {
        format!(
            "web research selected {} source(s), {} evidence item(s), stop_reason={}",
            result.sources.len(),
            result.facts.len(),
            result.telemetry.stop_reason
        )
    } else {
        "web research found no usable sources".to_owned()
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
    ToolResult {
        success: has_sources,
        output,
        error: if has_sources {
            None
        } else {
            Some(
                result
                    .failures
                    .first()
                    .map(|failure| failure.message.clone())
                    .unwrap_or_else(|| "web research found no usable sources".to_owned()),
            )
        },
        metadata,
        command: None,
        file_changes: Vec::new(),
    }
}

pub async fn execute_web_source_open(config: &WebRuntimeConfig, arguments: &Value) -> ToolResult {
    if optional_bool(arguments, "render_js").unwrap_or(false) {
        return unsupported_js_result();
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
            let max_chars = clamp_usize(
                optional_usize(arguments, "max_chars").unwrap_or(8_000),
                500,
                20_000,
            );
            let mut metadata = json!({
                "source_id": source_id_from_url(&page.final_url),
                "url": page.final_url,
                "title": page.title,
                "content_type": page.content_type,
                "fetched_at": page.fetched_at,
                "body_truncated": page.body_truncated,
                "bytes_read": page.bytes_read,
                "byte_limit": page.byte_limit,
                "text": truncate(page.text.clone(), max_chars),
                "headings": page.headings,
                "tables": page.tables,
                "code_blocks": page.code_blocks,
                "doc_signals": page.doc_signals,
                "api_signals": page.api_signals
            });
            if let Some(object) = metadata.as_object_mut() {
                object.insert("tool".to_owned(), json!("web_source_open"));
            }
            ok_json(
                format!(
                    "opened source {} ({})",
                    page.title.as_deref().unwrap_or(&page.final_url),
                    page.final_url
                ),
                metadata,
            )
        }
        Err(error) => web_fail(classify_fetch_error(&error), error),
    }
}

pub async fn execute_web_provider_status(
    config: &WebRuntimeConfig,
    _arguments: &Value,
) -> ToolResult {
    let providers = config
        .providers
        .iter()
        .map(|(id, provider)| {
            json!({
                "provider_id": id,
                "enabled": provider.enabled,
                "configured": match id.as_str() {
                    "brave" | "tavily" | "exa" | "firecrawl" => provider
                        .api_key
                        .as_deref()
                        .is_some_and(|value| !value.trim().is_empty()),
                    "searxng" => provider
                        .base_url
                        .as_deref()
                        .is_some_and(|value| !value.trim().is_empty()),
                    _ => true,
                },
                "has_api_key": provider.api_key.as_deref().is_some_and(|value| !value.trim().is_empty()),
                "base_url_configured": provider.base_url.as_deref().is_some_and(|value| !value.trim().is_empty()),
                "weight": provider.weight,
                "timeout_ms": provider
                    .timeout
                    .map(|timeout| timeout.as_millis())
            })
        })
        .collect::<Vec<_>>();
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

pub async fn execute_web_open_page(config: &WebRuntimeConfig, arguments: &Value) -> ToolResult {
    if optional_bool(arguments, "render_js").unwrap_or(false) {
        return unsupported_js_result();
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
        Ok(page) => open_page_result(&page),
        Err(error) => web_fail(classify_fetch_error(&error), error),
    }
}

pub async fn execute_web_extract_links(config: &WebRuntimeConfig, arguments: &Value) -> ToolResult {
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

pub async fn execute_web_explore(config: &WebRuntimeConfig, arguments: &Value) -> ToolResult {
    if optional_bool(arguments, "render_js").unwrap_or(false) {
        return unsupported_js_result();
    }
    let task = match required_str(arguments, "task") {
        Ok(value) => value.trim().to_owned(),
        Err(error) => return ToolResult::fail(error),
    };
    if task.is_empty() {
        return ToolResult::fail("task is required");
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
        return ToolResult {
            success: false,
            output: String::new(),
            error: Some(message),
            metadata,
            command: None,
            file_changes: Vec::new(),
        };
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
        Err(error) => return ToolResult::fail(error),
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
    let mut stop_reason = "queue exhausted".to_owned();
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

        let cached = state.page_cache.get(&normalized).cloned();
        let page = if let Some(page) = cached {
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
            page
        } else {
            match fetch_page(&mut client, &normalized, timeout, DEFAULT_MAX_BYTES).await {
                Ok(page) => {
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
                    page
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
    explore_result(result)
}

pub async fn execute_web_extract_api_spec(
    config: &WebRuntimeConfig,
    arguments: &Value,
) -> ToolResult {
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
) -> ToolResult {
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
            ToolResult {
                success,
                output: if success {
                    format!(
                        "structured extraction returned {} record(s)",
                        metadata["extraction"]["records"]
                            .as_array()
                            .map_or(0, Vec::len)
                    )
                } else {
                    "structured extraction did not satisfy schema requirements".to_owned()
                },
                error: if success {
                    None
                } else {
                    Some("structured extraction did not satisfy schema requirements".to_owned())
                },
                metadata,
                command: None,
                file_changes: Vec::new(),
            }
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
    let response = client
        .fetch(FetchRequest {
            url: url.to_owned(),
            timeout,
            max_bytes,
        })
        .await?;
    Ok(parse_page(&response, Utc::now().to_rfc3339()))
}

fn open_page_result(page: &WebPage) -> ToolResult {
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

fn explore_result(result: WebExploreResult) -> ToolResult {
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

pub async fn execute_search_research(config: &WebRuntimeConfig, arguments: &Value) -> ToolResult {
    retag_tool(
        execute_web_research(config, arguments).await,
        "search_research",
        Some("web_research"),
    )
}

pub async fn execute_search_open_source(
    config: &WebRuntimeConfig,
    arguments: &Value,
) -> ToolResult {
    retag_tool(
        execute_web_source_open(config, arguments).await,
        "search_open_source",
        Some("web_source_open"),
    )
}

pub async fn execute_search_provider_status(
    config: &WebRuntimeConfig,
    arguments: &Value,
) -> ToolResult {
    retag_tool(
        execute_web_provider_status(config, arguments).await,
        "search_provider_status",
        Some("web_provider_status"),
    )
}

pub async fn execute_search_crawl_site(config: &WebRuntimeConfig, arguments: &Value) -> ToolResult {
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

fn ok_json(output: String, metadata: Value) -> ToolResult {
    ToolResult {
        success: true,
        output,
        error: None,
        metadata,
        command: None,
        file_changes: Vec::new(),
    }
}

fn retag_tool(mut result: ToolResult, tool: &str, legacy_tool: Option<&str>) -> ToolResult {
    if let Some(object) = result.metadata.as_object_mut() {
        object.insert("tool".to_owned(), json!(tool));
        if let Some(legacy_tool) = legacy_tool {
            object.insert("legacy_tool".to_owned(), json!(legacy_tool));
        }
    }
    result
}

fn web_fail(kind: WebErrorKind, error: impl Into<String>) -> ToolResult {
    let error = error.into();
    ToolResult {
        success: false,
        output: String::new(),
        error: Some(error.clone()),
        metadata: failure_metadata(kind, error),
        command: None,
        file_changes: Vec::new(),
    }
}

fn unsupported_js_result() -> ToolResult {
    ToolResult {
        success: false,
        output: String::new(),
        error: Some("render_js is not supported by the built-in HTTP-only MVP web tool".to_owned()),
        metadata: json!({
            "unsupported": "render_js",
            "reason": "MVP uses static HTTP fetching only; use a future browser/Playwright-backed tool for JS-heavy pages."
        }),
        command: None,
        file_changes: Vec::new(),
    }
}
