use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use super::{
    client::{FetchRequest, WebClient},
    parse::{detect_openapi_links, truncate, WebPage},
    url_policy::{allowed_by_domains, normalize_url},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApiSpecSummary {
    pub source_url: String,
    pub title: Option<String>,
    pub endpoints: Vec<ApiEndpoint>,
    pub auth: Vec<String>,
    pub rate_limit: Vec<String>,
    pub notes: Vec<String>,
    pub discovery: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApiEndpoint {
    pub method: Option<String>,
    pub path: Option<String>,
    pub auth: Vec<String>,
    pub headers: Vec<String>,
    pub path_params: Vec<String>,
    pub query_params: Vec<String>,
    pub body_schema: Option<Value>,
    pub response_schema: Option<Value>,
    pub example_request: Option<String>,
    pub example_response: Option<String>,
    pub error_codes: Vec<String>,
    pub rate_limit: Vec<String>,
    pub notes: Vec<String>,
}

impl ApiEndpoint {
    fn empty() -> Self {
        Self {
            method: None,
            path: None,
            auth: Vec::new(),
            headers: Vec::new(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            body_schema: None,
            response_schema: None,
            example_request: None,
            example_response: None,
            error_codes: Vec::new(),
            rate_limit: Vec::new(),
            notes: Vec::new(),
        }
    }
}

pub async fn extract_api_spec_from_url(
    client: &mut WebClient,
    url: &str,
    allowed_domains: &[String],
    timeout: std::time::Duration,
    max_bytes: usize,
) -> Result<ApiSpecSummary, String> {
    if !allowed_by_domains(url, allowed_domains) {
        return Err(format!("url is outside allowed domains: {url}"));
    }
    let response = client
        .fetch(FetchRequest {
            url: url.to_owned(),
            timeout,
            max_bytes,
        })
        .await?;
    if let Some(summary) = parse_openapi_value(&response.final_url, &response.body) {
        return Ok(summary);
    }
    let page = super::parse::parse_page(&response, chrono::Utc::now().to_rfc3339());
    let mut summary = extract_api_spec_from_page(&page);
    let links = discover_spec_candidates(&page);
    for link in links.into_iter().take(4) {
        if !allowed_by_domains(&link, allowed_domains) {
            continue;
        }
        if let Ok(response) = client
            .fetch(FetchRequest {
                url: link,
                timeout,
                max_bytes,
            })
            .await
        {
            if let Some(spec) = parse_openapi_value(&response.final_url, &response.body) {
                return Ok(spec);
            }
        }
    }
    summary
        .discovery
        .push("html heuristics used; no parseable OpenAPI spec found".to_owned());
    Ok(summary)
}

pub fn extract_api_spec_from_page(page: &WebPage) -> ApiSpecSummary {
    let endpoint = extract_endpoint_from_page(page);
    ApiSpecSummary {
        source_url: page.final_url.clone(),
        title: page.title.clone(),
        endpoints: endpoint.into_iter().collect(),
        auth: extract_lines(
            &page.text,
            &[
                "auth",
                "authorization",
                "authentication",
                "bearer",
                "api key",
            ],
            8,
        ),
        rate_limit: extract_lines(&page.text, &["rate limit", "quota", "429"], 6),
        notes: extract_lines(&page.text, &["note", "warning", "caution", "important"], 6),
        discovery: page.api_signals.clone(),
    }
}

fn extract_endpoint_from_page(page: &WebPage) -> Option<ApiEndpoint> {
    let mut endpoint = ApiEndpoint::empty();
    for code in &page.code_blocks {
        if endpoint.example_request.is_none()
            && (code.contains("curl ") || code.contains("http ") || code.contains("fetch("))
        {
            endpoint.example_request = Some(truncate(code.clone(), 2_000));
        }
        if endpoint.example_response.is_none()
            && (code.trim_start().starts_with('{') || code.trim_start().starts_with('['))
        {
            endpoint.example_response = Some(truncate(code.clone(), 2_000));
        }
        if endpoint.method.is_none() || endpoint.path.is_none() {
            if let Some((method, path)) = find_method_path(code) {
                endpoint.method = Some(method);
                endpoint.path = Some(path);
            }
        }
    }
    if endpoint.method.is_none() || endpoint.path.is_none() {
        if let Some((method, path)) = find_method_path(&format!(
            "{}\n{}\n{}",
            page.title.as_deref().unwrap_or_default(),
            page.headings.join("\n"),
            page.text
        )) {
            endpoint.method = Some(method);
            endpoint.path = Some(path);
        }
    }
    endpoint.auth = extract_lines(
        &page.text,
        &[
            "auth",
            "authorization",
            "authentication",
            "bearer",
            "api key",
        ],
        4,
    );
    endpoint.headers = extract_lines(&page.text, &["header", "content-type", "authorization"], 8);
    endpoint.path_params = extract_lines(&page.text, &["path parameter", "path param"], 8);
    endpoint.query_params = extract_lines(&page.text, &["query parameter", "query param"], 8);
    endpoint.error_codes = extract_lines(
        &page.text,
        &["400", "401", "403", "404", "409", "429", "500", "error"],
        10,
    );
    endpoint.rate_limit = extract_lines(&page.text, &["rate limit", "quota", "429"], 4);
    endpoint.notes = extract_lines(&page.text, &["note", "warning", "caution", "important"], 4);
    if endpoint.method.is_some()
        || endpoint.path.is_some()
        || endpoint.example_request.is_some()
        || !endpoint.auth.is_empty()
        || !endpoint.error_codes.is_empty()
    {
        Some(endpoint)
    } else {
        None
    }
}

fn parse_openapi_value(source_url: &str, text: &str) -> Option<ApiSpecSummary> {
    let value: Value = serde_json::from_str(text)
        .ok()
        .or_else(|| serde_yaml::from_str(text).ok())?;
    let openapi = value
        .get("openapi")
        .or_else(|| value.get("swagger"))
        .and_then(Value::as_str)?;
    let title = value
        .pointer("/info/title")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let mut endpoints = Vec::new();
    if let Some(paths) = value.get("paths").and_then(Value::as_object) {
        for (path, item) in paths {
            let Some(methods) = item.as_object() else {
                continue;
            };
            for (method, operation) in methods {
                let upper = method.to_ascii_uppercase();
                if !matches!(
                    upper.as_str(),
                    "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS"
                ) {
                    continue;
                }
                let mut endpoint = ApiEndpoint::empty();
                endpoint.method = Some(upper);
                endpoint.path = Some(path.clone());
                endpoint.body_schema = operation.get("requestBody").cloned();
                endpoint.response_schema = operation.get("responses").cloned();
                endpoint.path_params = collect_openapi_params(operation, "path")
                    .into_iter()
                    .collect();
                endpoint.query_params = collect_openapi_params(operation, "query")
                    .into_iter()
                    .collect();
                endpoint.headers = collect_openapi_params(operation, "header")
                    .into_iter()
                    .collect();
                endpoint.notes = operation
                    .get("summary")
                    .and_then(Value::as_str)
                    .into_iter()
                    .chain(operation.get("description").and_then(Value::as_str))
                    .map(ToOwned::to_owned)
                    .collect();
                endpoints.push(endpoint);
            }
        }
    }
    Some(ApiSpecSummary {
        source_url: source_url.to_owned(),
        title,
        endpoints,
        auth: value
            .get("components")
            .and_then(|components| components.get("securitySchemes"))
            .map(|schemes| vec![schemes.to_string()])
            .unwrap_or_default(),
        rate_limit: Vec::new(),
        notes: vec![format!("parsed OpenAPI/Swagger version {openapi}")],
        discovery: vec!["openapi-spec".to_owned()],
    })
}

fn collect_openapi_params(operation: &Value, location: &str) -> Vec<String> {
    operation
        .get("parameters")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|param| param.get("in").and_then(Value::as_str) == Some(location))
        .filter_map(|param| param.get("name").and_then(Value::as_str))
        .map(ToOwned::to_owned)
        .collect()
}

fn discover_spec_candidates(page: &WebPage) -> Vec<String> {
    let mut candidates = detect_openapi_links(page);
    if let Ok(base) = Url::parse(&page.final_url) {
        for suffix in [
            "openapi.json",
            "swagger.json",
            "api-docs",
            "openapi.yaml",
            "swagger.yaml",
        ] {
            if let Ok(url) = base.join(suffix) {
                candidates.push(url.to_string());
            }
            if let Ok(url) = base.join(&format!("/{suffix}")) {
                candidates.push(url.to_string());
            }
        }
    }
    for code in &page.code_blocks {
        for url in find_urls(code) {
            let lower = url.to_ascii_lowercase();
            if lower.contains("openapi") || lower.contains("swagger") || lower.contains("api-docs")
            {
                candidates.push(url);
            }
        }
    }
    candidates
        .into_iter()
        .filter_map(|url| normalize_url(&url))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn find_method_path(text: &str) -> Option<(String, String)> {
    let regex =
        Regex::new(r#"(?im)\b(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS)\s+(/[^\s<>"']+)"#).ok()?;
    let captures = regex.captures(text)?;
    Some((
        captures.get(1)?.as_str().to_ascii_uppercase(),
        captures.get(2)?.as_str().to_owned(),
    ))
}

fn extract_lines(text: &str, needles: &[&str], limit: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for sentence in text.split(['.', '\n', ';']) {
        if lines.len() >= limit {
            break;
        }
        let lower = sentence.to_ascii_lowercase();
        if needles.iter().any(|needle| lower.contains(needle)) {
            let cleaned = sentence.split_whitespace().collect::<Vec<_>>().join(" ");
            if !cleaned.is_empty() {
                lines.push(truncate(cleaned, 400));
            }
        }
    }
    lines.sort();
    lines.dedup();
    lines
}

fn find_urls(text: &str) -> Vec<String> {
    let Ok(regex) = Regex::new(r#"https?://[^\s"'<>)]+"#) else {
        return Vec::new();
    };
    regex
        .find_iter(text)
        .map(|item| item.as_str().trim_end_matches([',', ';']).to_owned())
        .collect()
}

pub fn api_summary_to_value(summary: &ApiSpecSummary) -> Value {
    serde_json::to_value(summary).unwrap_or_else(|_| json!({}))
}
