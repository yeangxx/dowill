use std::time::Duration;

use chrono::Utc;
use opend_protocol::ToolResult;
use serde_json::{json, Value};
use url::Url;

use super::{
    api_spec::{api_summary_to_value, extract_api_spec_from_page, extract_api_spec_from_url},
    client::{FetchRequest, WebClient},
    parse::{parse_page, WebLink, WebPage},
    score::{rank_links, ScoredLink},
    search::{search_web, SearchResult},
    state::{ExploreLimits, QueueItem, VisitRecord, WebExploreResult, WebExploreState},
};

const DEFAULT_MAX_PAGES: usize = 8;
const HARD_MAX_PAGES: usize = 30;
const DEFAULT_MAX_DEPTH: usize = 2;
const HARD_MAX_DEPTH: usize = 4;
const DEFAULT_TOP_K: usize = 5;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_MAX_BYTES: usize = 2 * 1024 * 1024;
const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(600);
const DEFAULT_RATE_LIMIT: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebRuntimeConfig {
    pub user_agent: String,
    pub timeout: Duration,
    pub max_pages: usize,
    pub cache_ttl: Duration,
    pub rate_limit: Duration,
}

impl Default for WebRuntimeConfig {
    fn default() -> Self {
        Self {
            user_agent: "OpenD-WebTool/0.1 (+https://opend.local)".to_owned(),
            timeout: DEFAULT_TIMEOUT,
            max_pages: DEFAULT_MAX_PAGES,
            cache_ttl: DEFAULT_CACHE_TTL,
            rate_limit: DEFAULT_RATE_LIMIT,
        }
    }
}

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
    let timeout = timeout_arg(config, arguments);
    let mut client = match WebClient::new(config.clone()) {
        Ok(client) => client,
        Err(error) => return ToolResult::fail(error),
    };
    match search_web(&mut client, query, site, top_k, timeout, DEFAULT_MAX_BYTES).await {
        Ok(results) => ok_json(
            format!(
                "found {} web search candidate(s); open pages before citing them",
                results.len()
            ),
            json!({
                "query": query,
                "site": site,
                "results": results,
                "note": "Search results are candidates only, not evidence. Use web_open_page or web_explore to verify sources."
            }),
        ),
        Err(error) => ToolResult::fail(error),
    }
}

pub async fn execute_web_open_page(config: &WebRuntimeConfig, arguments: &Value) -> ToolResult {
    if optional_bool(arguments, "render_js").unwrap_or(false) {
        return unsupported_js_result();
    }
    let url = match required_str(arguments, "url").and_then(validate_url) {
        Ok(value) => value,
        Err(error) => return ToolResult::fail(error),
    };
    let allowed_domains = string_list(arguments, "allowed_domains");
    if !allowed_by_domains(&url, &allowed_domains) {
        return ToolResult::fail(format!("url is outside allowed domains: {url}"));
    }
    let timeout = timeout_arg(config, arguments);
    let max_bytes = clamp_usize(
        optional_usize(arguments, "max_bytes").unwrap_or(DEFAULT_MAX_BYTES),
        1_024,
        10 * 1024 * 1024,
    );
    let mut client = match WebClient::new(config.clone()) {
        Ok(client) => client,
        Err(error) => return ToolResult::fail(error),
    };
    match fetch_page(&mut client, &url, timeout, max_bytes).await {
        Ok(page) => open_page_result(&page),
        Err(error) => ToolResult::fail(error),
    }
}

pub async fn execute_web_extract_links(config: &WebRuntimeConfig, arguments: &Value) -> ToolResult {
    let url = match required_str(arguments, "url").and_then(validate_url) {
        Ok(value) => value,
        Err(error) => return ToolResult::fail(error),
    };
    let task = optional_str(arguments, "task").unwrap_or("");
    let allowed_domains = string_list(arguments, "allowed_domains");
    if !allowed_by_domains(&url, &allowed_domains) {
        return ToolResult::fail(format!("url is outside allowed domains: {url}"));
    }
    let top_k = clamp_usize(optional_usize(arguments, "top_k").unwrap_or(20), 1, 100);
    let mut client = match WebClient::new(config.clone()) {
        Ok(client) => client,
        Err(error) => return ToolResult::fail(error),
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
        Err(error) => ToolResult::fail(error),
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
    let start_url = match optional_str(arguments, "start_url") {
        Some(url) => match validate_url(url) {
            Ok(url) => Some(url),
            Err(error) => return ToolResult::fail(error),
        },
        None => None,
    };
    let query = optional_str(arguments, "query").map(str::to_owned);
    if start_url.is_none() && query.is_none() {
        return ToolResult::fail("start_url or query is required");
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
        match search_web(
            &mut client,
            query,
            None,
            DEFAULT_TOP_K,
            timeout,
            DEFAULT_MAX_BYTES,
        )
        .await
        {
            Ok(results) => enqueue_search_results(&mut state, &results, &mut allowed_domains),
            Err(error) => {
                return ok_json(
                    "web exploration could not get search candidates".to_owned(),
                    json!(state.finish(format!("search_failed: {error}"), top_k_sources)),
                )
            }
        }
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
        Err(error) => return ToolResult::fail(error),
    };
    let allowed_domains = string_list(arguments, "allowed_domains");
    let timeout = timeout_arg(config, arguments);
    let mut client = match WebClient::new(config.clone()) {
        Ok(client) => client,
        Err(error) => return ToolResult::fail(error),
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
        Err(error) => ToolResult::fail(error),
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
                "url": page.final_url,
                "title": page.title,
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
    ok_json(output, json!(result))
}

fn enqueue_search_results(
    state: &mut WebExploreState,
    results: &[SearchResult],
    allowed_domains: &mut Vec<String>,
) {
    for result in results {
        if allowed_domains.is_empty() {
            if let Some(host) = host_of(&result.url) {
                allowed_domains.push(host);
            }
        }
        state.push_queue(QueueItem {
            url: result.url.clone(),
            depth: 0,
            reason: format!("search result #{}: {}", result.rank, result.title),
            from_url: None,
            score: 50.0 - result.rank as f64,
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

pub fn allowed_by_domains(url: &str, allowed_domains: &[String]) -> bool {
    if allowed_domains.is_empty() {
        return true;
    }
    let Some(host) = host_of(url) else {
        return false;
    };
    allowed_domains.iter().any(|domain| {
        let domain = domain.trim().trim_start_matches("*.").to_ascii_lowercase();
        host == domain || host.ends_with(&format!(".{domain}"))
    })
}

pub fn normalize_url(url: &str) -> Option<String> {
    let mut parsed = Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    parsed.set_fragment(None);
    Some(parsed.to_string())
}

fn validate_url(url: &str) -> Result<String, String> {
    normalize_url(url).ok_or_else(|| format!("invalid or unsupported url: {url}"))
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
