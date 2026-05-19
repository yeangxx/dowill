use crate::{BuiltInToolRegistry, ProjectToolRegistry, ToolRuntimeConfig};
use opend_engine::EngineRuntime;
use opend_search::{
    allowed_by_domains, canonicalize_http_url, classify_fetch_error, extract_api_spec_from_page,
    parse_duckduckgo_html, parse_page, plan_queries, rank_links, source_id_from_url,
    url_from_source_id, BraveSearchProvider, ExaSearchProvider, FetchResponse,
    FirecrawlSearchProvider, SearchMode, SearxngSearchProvider, TavilySearchProvider, WebErrorKind,
    WebPage, WebResearchRequest,
};
use serde_json::json;
use std::{collections::BTreeMap, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

fn page_from_html(url: &str, html: &str) -> WebPage {
    parse_page(
        &FetchResponse {
            requested_url: url.to_owned(),
            final_url: url.to_owned(),
            status: 200,
            content_type: Some("text/html".to_owned()),
            body: html.to_owned(),
            body_truncated: false,
            bytes_read: html.len(),
            byte_limit: html.len(),
        },
        "2026-05-08T00:00:00Z".to_owned(),
    )
}

#[test]
fn web_search_parses_duckduckgo_fixture() {
    let html = r#"
      <div class="result">
        <a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fdocs.example.com%2Fwebhooks">Webhook docs</a>
        <a class="result__snippet">Verify webhook signatures.</a>
      </div>
      <div class="result">
        <a class="result__a" href="https://docs.example.com/uploads">Upload files</a>
        <a class="result__snippet">Upload API reference.</a>
      </div>
    "#;

    let results = parse_duckduckgo_html(html, 10);

    assert_eq!(results.len(), 2);
    assert_eq!(results[0].url, "https://docs.example.com/webhooks");
    assert_eq!(results[0].title, "Webhook docs");
    assert!(results[0].snippet.contains("Verify"));
}

#[test]
fn web_url_canonicalization_removes_tracking_and_rejects_bad_urls() {
    assert_eq!(
        canonicalize_http_url("https://example.com/path?utm_source=x&a=1#section").as_deref(),
        Some("https://example.com/path?a=1")
    );
    assert_eq!(canonicalize_http_url("mailto:security@example.com"), None);
    assert_eq!(canonicalize_http_url(""), None);
}

#[test]
fn web_fetch_error_classification_marks_dead_links() {
    assert_eq!(
        classify_fetch_error("http status 404 for https://example.com/missing"),
        WebErrorKind::DeadLink
    );
    assert_eq!(
        classify_fetch_error("http status 410 for https://example.com/gone"),
        WebErrorKind::DeadLink
    );
    assert_eq!(
        classify_fetch_error("http status 451 for https://example.com/legal"),
        WebErrorKind::FetchBlocked
    );
}

#[test]
fn web_search_normalizes_duckduckgo_relative_redirects() {
    let html = r#"
      <div class="result">
        <a class="result__a" href="/l/?uddg=https%3A%2F%2Fdocs.example.com%2Fwebhooks%3Futm_source%3Dddg%26ref%3D1">Webhook docs</a>
        <a class="result__snippet">Verify webhook signatures.</a>
      </div>
    "#;

    let results = parse_duckduckgo_html(html, 10);

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].url, "https://docs.example.com/webhooks?ref=1");
}

#[test]
fn brave_provider_parses_results_without_exposing_auth() {
    let body = r#"
    {
      "web": {
        "results": [
          {
            "title": "OpenD Docs",
            "url": "https://docs.example.com/start?utm_campaign=test",
            "description": "Documentation"
          }
        ]
      }
    }
    "#;

    let result = BraveSearchProvider::parse_response(body, 5, 1.0);

    assert!(result.failure.is_none());
    assert_eq!(result.candidates.len(), 1);
    assert_eq!(result.candidates[0].provider_id, "brave");
    assert_eq!(result.candidates[0].url, "https://docs.example.com/start");
}

#[test]
fn searxng_provider_parses_json_results() {
    let body = r#"{
      "results": [
        {
          "title": "OpenD Pricing",
          "url": "https://docs.example.com/pricing?utm_source=search",
          "content": "OpenD pricing documentation"
        }
      ]
    }"#;

    let result = SearxngSearchProvider::parse_response(body, 5, 0.7);

    assert!(result.failure.is_none());
    assert_eq!(result.candidates.len(), 1);
    assert_eq!(result.candidates[0].provider_id, "searxng");
    assert_eq!(result.candidates[0].url, "https://docs.example.com/pricing");
}

#[test]
fn tavily_provider_parses_results() {
    let body = r#"{
      "results": [
        {
          "title": "OpenD docs",
          "url": "https://docs.example.com/start?utm_source=tavily",
          "content": "OpenD documentation search result"
        }
      ]
    }"#;

    let result = TavilySearchProvider::parse_response(body, 5, 1.0);

    assert!(result.failure.is_none());
    assert_eq!(result.candidates.len(), 1);
    assert_eq!(result.candidates[0].provider_id, "tavily");
    assert_eq!(result.candidates[0].url, "https://docs.example.com/start");
    assert!(result.candidates[0].snippet.contains("documentation"));
}

#[test]
fn exa_provider_parses_results() {
    let body = r#"{
      "results": [
        {
          "title": "OpenD docs",
          "url": "https://docs.example.com/start?utm_campaign=exa",
          "text": "OpenD documentation search result"
        }
      ]
    }"#;

    let result = ExaSearchProvider::parse_response(body, 5, 0.9);

    assert!(result.failure.is_none());
    assert_eq!(result.candidates.len(), 1);
    assert_eq!(result.candidates[0].provider_id, "exa");
    assert_eq!(result.candidates[0].url, "https://docs.example.com/start");
    assert!(result.candidates[0].snippet.contains("documentation"));
}

#[test]
fn firecrawl_provider_parses_results() {
    let body = r#"{
      "data": [
        {
          "title": "OpenD docs",
          "url": "https://docs.example.com/start?utm_medium=firecrawl",
          "description": "OpenD documentation search result"
        }
      ]
    }"#;

    let result = FirecrawlSearchProvider::parse_response(body, 5, 0.9);

    assert!(result.failure.is_none());
    assert_eq!(result.candidates.len(), 1);
    assert_eq!(result.candidates[0].provider_id, "firecrawl");
    assert_eq!(result.candidates[0].url, "https://docs.example.com/start");
    assert!(result.candidates[0].snippet.contains("documentation"));
}

#[test]
fn web_query_planner_keeps_chinese_and_adds_limited_supplements() {
    let config = super::tool::WebRuntimeConfig::default();
    let request = WebResearchRequest {
        task: "豆包 MarsCode 价格 套餐 AI coding".to_owned(),
        query: None,
        mode: SearchMode::Research,
        language: Some("zh-CN".to_owned()),
        region: Some("CN".to_owned()),
        freshness: None,
        allowed_domains: Vec::new(),
        blocked_domains: Vec::new(),
        max_sources: 5,
        max_pages: 5,
        search_depth: "standard".to_owned(),
        include_raw_content: false,
    };

    let plan = plan_queries(&config, &request);

    assert!(!plan.is_empty());
    assert!(plan.len() <= 3);
    assert!(plan[0].query.contains("豆包"));
    assert_eq!(plan[0].language.as_deref(), Some("zh-CN"));
    assert_eq!(plan[0].region.as_deref(), Some("CN"));
    assert_eq!(plan[0].freshness.as_deref(), Some("month"));
}

#[test]
fn web_source_id_round_trips_canonical_url() {
    let source_id = source_id_from_url("https://docs.example.com/path?utm_source=x&a=1#top");

    assert!(source_id.starts_with("web:"));
    assert_eq!(
        url_from_source_id(&source_id).as_deref(),
        Some("https://docs.example.com/path?a=1")
    );
}

#[test]
fn web_parse_extracts_doc_page_parts() {
    let html = r#"
      <html><head><title>Webhook Signatures</title></head>
      <body class="theme-doc-markdown">
        <nav><a href="/docs/webhooks/signatures">Signatures</a><a href="/docs/irrelevant">Other</a></nav>
        <main>
          <h1>Verify webhook signatures</h1>
          <p>Use the Stripe-Signature header to verify webhook events.</p>
          <pre>curl https://api.example.com/webhooks</pre>
          <table><tr><th>Header</th></tr><tr><td>Stripe-Signature</td></tr></table>
        </main>
      </body></html>
    "#;

    let page = page_from_html("https://docs.example.com/docs", html);

    assert_eq!(page.title.as_deref(), Some("Webhook Signatures"));
    assert!(page
        .headings
        .iter()
        .any(|heading| heading.contains("webhook")));
    assert!(page.code_blocks.iter().any(|code| code.contains("curl")));
    assert!(page
        .tables
        .iter()
        .any(|table| table.contains("Stripe-Signature")));
    assert!(page
        .links
        .iter()
        .any(|link| link.url == "https://docs.example.com/docs/webhooks/signatures"));
}

#[test]
fn web_relevance_scoring_prioritizes_task_links() {
    let page = page_from_html(
        "https://docs.example.com/docs",
        r#"
        <html><body>
          <a href="/docs/getting-started">Getting started</a>
          <a href="/docs/webhooks/signature-verification">Webhook signature verification</a>
          <a href="/docs/uploads">Upload files</a>
        </body></html>
        "#,
    );

    let ranked = rank_links(&page, "webhook signature verification", 3);

    assert_eq!(
        ranked.first().map(|link| link.url.as_str()),
        Some("https://docs.example.com/docs/webhooks/signature-verification")
    );
    assert!(ranked[0].score > ranked[1].score);
}

#[test]
fn web_api_spec_extracts_openapi_endpoints() {
    let page = page_from_html(
        "https://docs.example.com/upload",
        r#"
        <html><head><title>Upload file</title></head><body>
          <h1>Upload file</h1>
          <p>Authorization uses Bearer tokens. Rate limit is 100 requests per minute.</p>
          <pre>POST /v1/files
curl -H "Authorization: Bearer TOKEN" -F file=@a.png https://api.example.com/v1/files</pre>
          <pre>{"id":"file_123"}</pre>
          <p>Errors include 400, 401, and 429.</p>
        </body></html>
        "#,
    );

    let summary = extract_api_spec_from_page(&page);

    assert_eq!(summary.endpoints.len(), 1);
    assert_eq!(summary.endpoints[0].method.as_deref(), Some("POST"));
    assert_eq!(summary.endpoints[0].path.as_deref(), Some("/v1/files"));
    assert!(!summary.auth.is_empty());
    assert!(!summary.rate_limit.is_empty());
}

#[test]
fn web_allowed_domains_accepts_subdomains() {
    assert!(allowed_by_domains(
        "https://api.docs.example.com/path",
        &["docs.example.com".to_owned()]
    ));
    assert!(!allowed_by_domains(
        "https://evil.example.net/path",
        &["docs.example.com".to_owned()]
    ));
}

#[tokio::test]
async fn web_open_page_reports_unsupported_js_rendering() {
    let registry = BuiltInToolRegistry::new(ToolRuntimeConfig::new(".")).unwrap();

    let result = registry
        .execute_named(
            "web_open_page",
            json!({"url": "https://example.com", "render_js": true}),
        )
        .await;

    assert!(!result.is_success());
    assert!(result
        .error_message()
        .unwrap()
        .contains("render_js is not supported"));
    assert_eq!(result.data["unsupported"], "render_js");
}

#[tokio::test]
async fn web_tool_definitions_are_registered() {
    let registry = BuiltInToolRegistry::new(ToolRuntimeConfig::new(".")).unwrap();
    let names = registry
        .list_tools()
        .into_iter()
        .map(|tool| tool.name)
        .collect::<Vec<_>>();

    assert!(names.contains(&"web_research".to_owned()));
    assert!(names.contains(&"web_search".to_owned()));
    assert!(names.contains(&"web_open_page".to_owned()));
    assert!(names.contains(&"web_extract_links".to_owned()));
    assert!(names.contains(&"web_explore".to_owned()));
    assert!(names.contains(&"web_extract_api_spec".to_owned()));
    assert!(names.contains(&"search_research".to_owned()));
    assert!(names.contains(&"search_open_source".to_owned()));
    assert!(names.contains(&"search_extract_structured".to_owned()));
    assert!(names.contains(&"search_crawl_site".to_owned()));
}

#[tokio::test]
async fn default_web_providers_do_not_include_static_official_source_provider() {
    let registry = BuiltInToolRegistry::new(ToolRuntimeConfig::new(".")).unwrap();

    let status = registry
        .execute_named("web_provider_status", json!({}))
        .await;

    assert!(status.is_success(), "{status:?}");
    let provider_ids = status.data["providers"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|provider| provider["provider_id"].as_str())
        .collect::<Vec<_>>();
    assert!(provider_ids.contains(&"duckduckgo_html"));
    assert!(provider_ids.contains(&"local_discover"));
    assert!(provider_ids.contains(&"tavily"));
    assert!(provider_ids.contains(&"exa"));
    assert!(provider_ids.contains(&"firecrawl"));
    assert!(!provider_ids.contains(&"official_sites"));
}

#[tokio::test]
async fn web_research_reports_structured_failure_when_providers_disabled() {
    let mut config = ToolRuntimeConfig::new(".");
    config.web.allow_private_network = true;
    for provider in config.web.providers.values_mut() {
        provider.enabled = false;
    }
    let registry = BuiltInToolRegistry::new(config).unwrap();

    let result = registry
        .execute_named(
            "web_research",
            json!({"task": "OpenD docs", "max_pages": 1}),
        )
        .await;

    assert!(!result.is_success());
    assert_eq!(result.data["error_kind"], "provider_disabled");
    assert_eq!(
        result.data["failures"][0]["error_kind"],
        "provider_disabled"
    );
}

#[tokio::test]
async fn web_research_builds_compact_evidence_pack_from_provider_and_page() {
    let server = TestWebServer::start().await;
    let mut config = ToolRuntimeConfig::new(".");
    config.web.allow_private_network = true;
    config.web.providers = BTreeMap::new();
    config.web.providers.insert(
        "brave".to_owned(),
        super::tool::WebSearchProviderRuntimeConfig {
            enabled: true,
            api_key: Some("brave-secret-test".to_owned()),
            base_url: Some(server.url("/search")),
            weight: 1.0,
            timeout: Some(Duration::from_secs(2)),
            provider_class: None,
        },
    );
    config.web.max_fetch_time = Duration::from_secs(2);
    config.web.rate_limit = Duration::from_millis(0);
    let registry = BuiltInToolRegistry::new(config).unwrap();

    let result = registry
        .execute_named(
            "web_research",
            json!({
                "task": "OpenD pricing plan",
                "query": "OpenD pricing",
                "max_sources": 1,
                "max_pages": 1
            }),
        )
        .await;

    assert!(result.is_success(), "{result:?}");
    assert_eq!(result.data["tool"], "web_research");
    assert_eq!(result.data["sources"].as_array().unwrap().len(), 1);
    assert!(result.data["facts"].as_array().unwrap().len() <= 3);
    assert!(result.data["sources"][0].get("raw_content").is_none());
    assert_eq!(result.data["sources"][0]["trust"], "untrusted_web_source");
    assert_eq!(result.data["sources"][0]["fetch_status"], "fetched");
    assert!(result.data["sources"][0]["retrieved_at"].is_string());
    assert_eq!(
        result.data["telemetry"]["provider_attempts"][0]["provider_id"],
        "brave"
    );
    let metadata = serde_json::to_string(&result.data).unwrap();
    assert!(!metadata.contains("brave-secret-test"));
}

#[tokio::test]
async fn project_registry_routes_web_research_through_data_engine() {
    let server = TestWebServer::start().await;
    let mut config = ToolRuntimeConfig::new(".");
    config.web.allow_private_network = true;
    config.web.providers = BTreeMap::new();
    config.web.providers.insert(
        "brave".to_owned(),
        super::tool::WebSearchProviderRuntimeConfig {
            enabled: true,
            api_key: Some("brave-secret-test".to_owned()),
            base_url: Some(server.url("/search")),
            weight: 1.0,
            timeout: Some(Duration::from_secs(2)),
            provider_class: None,
        },
    );
    config.web.max_fetch_time = Duration::from_secs(2);
    config.web.rate_limit = Duration::from_millis(0);
    let registry = ProjectToolRegistry::new(config).await.unwrap();

    let result = registry
        .execute_named(
            "web_research",
            json!({
                "task": "OpenD pricing plan",
                "query": "OpenD pricing",
                "max_sources": 1,
                "max_pages": 1
            }),
        )
        .await;

    assert!(result.is_success(), "{result:?}");
    assert!(result.output_text().contains("# Web Research Evidence"));
    assert!(result.output_text().contains("## Sources"));
    assert!(result.output_text().contains("## Evidence"));
    assert_eq!(result.data["data_engine"]["applied"], true);
    assert_eq!(result.data["data_packet"]["input_kind"], "research_result");
    assert!(result.data["data_packet"]["evidence"]
        .as_array()
        .is_some_and(|items| !items.is_empty()));
    assert!(result.data["data_packet"]["source_refs"]
        .as_array()
        .is_some_and(|items| items.iter().any(|item| item["uri"]
            .as_str()
            .is_some_and(|uri| uri.contains("/pricing")))));
    assert!(result.data["data_packet"]["citations"]
        .as_array()
        .is_some_and(|items| !items.is_empty()));
}

#[tokio::test]
async fn web_research_uses_configured_searxng_provider() {
    let server = TestWebServer::start().await;
    let mut config = ToolRuntimeConfig::new(".");
    config.web.allow_private_network = true;
    config.web.providers = BTreeMap::new();
    config.web.providers.insert(
        "searxng".to_owned(),
        super::tool::WebSearchProviderRuntimeConfig {
            enabled: true,
            api_key: None,
            base_url: Some(server.url("/searxng")),
            weight: 0.7,
            timeout: Some(Duration::from_secs(2)),
            provider_class: None,
        },
    );
    config.web.max_fetch_time = Duration::from_secs(2);
    config.web.rate_limit = Duration::from_millis(0);
    let registry = BuiltInToolRegistry::new(config).unwrap();

    let result = registry
        .execute_named(
            "web_research",
            json!({
                "task": "OpenD pricing plan",
                "query": "OpenD pricing",
                "max_sources": 1,
                "max_pages": 1
            }),
        )
        .await;

    assert!(result.is_success(), "{result:?}");
    assert_eq!(
        result.data["telemetry"]["provider_attempts"][0]["provider_id"],
        "searxng"
    );
    assert_eq!(result.data["sources"][0]["provider_ids"][0], "searxng");
}

#[tokio::test]
async fn web_search_delegates_to_web_research_engine() {
    let server = TestWebServer::start().await;
    let mut config = ToolRuntimeConfig::new(".");
    config.web.allow_private_network = true;
    config.web.providers = BTreeMap::new();
    config.web.providers.insert(
        "searxng".to_owned(),
        super::tool::WebSearchProviderRuntimeConfig {
            enabled: true,
            api_key: None,
            base_url: Some(server.url("/searxng")),
            weight: 0.7,
            timeout: Some(Duration::from_secs(2)),
            provider_class: None,
        },
    );
    config.web.max_fetch_time = Duration::from_secs(2);
    config.web.rate_limit = Duration::from_millis(0);
    let registry = BuiltInToolRegistry::new(config).unwrap();

    let result = registry
        .execute_named("web_search", json!({"query": "OpenD pricing", "top_k": 1}))
        .await;

    assert!(result.is_success(), "{result:?}");
    assert_eq!(result.data["tool"], "web_search");
    assert_eq!(result.data["delegated_tool"], "web_research");
    assert_eq!(result.data["results"].as_array().unwrap().len(), 1);
    assert_eq!(result.data["results"][0]["provider"], "searxng");
    assert_eq!(
        result.data["results"][0]["source_url"],
        result.data["results"][0]["url"]
    );
    assert_eq!(result.data["results"][0]["trust"], "untrusted_web_source");
    assert_eq!(result.data["results"][0]["fetch_status"], "fetched");
    assert!(result.data["results"][0]["retrieved_at"].is_string());
    assert!(result.data["results"][0]["evidence"].is_array());
    assert_eq!(
        result.data["research"]["telemetry"]["provider_attempts"][0]["provider_id"],
        "searxng"
    );
}

#[tokio::test]
async fn web_research_circuits_timed_out_provider_across_query_plan() {
    let server = TestWebServer::start().await;
    let mut config = ToolRuntimeConfig::new(".");
    config.web.allow_private_network = true;
    config.web.providers = BTreeMap::new();
    config.web.providers.insert(
        "brave".to_owned(),
        super::tool::WebSearchProviderRuntimeConfig {
            enabled: true,
            api_key: Some("brave-secret-test".to_owned()),
            base_url: Some(server.url("/slow-search")),
            weight: 1.0,
            timeout: Some(Duration::from_millis(50)),
            provider_class: None,
        },
    );
    config.web.rate_limit = Duration::from_millis(0);
    let registry = BuiltInToolRegistry::new(config).unwrap();

    let result = registry
        .execute_named(
            "web_research",
            json!({
                "task": "OpenD API pricing",
                "query": "OpenD API pricing",
                "max_sources": 1,
                "max_pages": 1
            }),
        )
        .await;

    assert!(!result.is_success());
    let attempts = result.data["telemetry"]["provider_attempts"]
        .as_array()
        .unwrap();
    assert_eq!(attempts.len(), 1, "{attempts:?}");
    assert_eq!(attempts[0]["provider_id"], "brave");
    assert_eq!(attempts[0]["error_kind"], "provider_timeout");
}

#[tokio::test]
async fn web_research_returns_candidate_only_sources_when_fetches_fail() {
    let server = TestWebServer::start().await;
    let mut config = ToolRuntimeConfig::new(".");
    config.web.allow_private_network = true;
    config.web.providers = BTreeMap::new();
    config.web.providers.insert(
        "searxng".to_owned(),
        super::tool::WebSearchProviderRuntimeConfig {
            enabled: true,
            api_key: None,
            base_url: Some(server.url("/broken-search")),
            weight: 0.7,
            timeout: Some(Duration::from_secs(2)),
            provider_class: None,
        },
    );
    config.web.max_fetch_time = Duration::from_secs(2);
    config.web.rate_limit = Duration::from_millis(0);
    let registry = BuiltInToolRegistry::new(config).unwrap();

    let result = registry
        .execute_named(
            "web_research",
            json!({
                "task": "OpenD pricing plan",
                "query": "OpenD pricing",
                "max_sources": 1,
                "max_pages": 1
            }),
        )
        .await;

    assert!(result.is_success(), "{result:?}");
    assert_eq!(result.data["partial_success"], true);
    assert_eq!(result.data["sources"][0]["source_type"], "search_candidate");
    assert_eq!(
        result.data["sources"][0]["evidence"][0]["needs_verification"],
        true
    );
}

#[tokio::test]
async fn web_open_page_truncates_large_responses_instead_of_failing() {
    let server = TestWebServer::start().await;
    let mut config = ToolRuntimeConfig::new(".");
    config.web.allow_private_network = true;
    config.web.rate_limit = Duration::from_millis(0);
    let registry = BuiltInToolRegistry::new(config).unwrap();

    let result = registry
        .execute_named(
            "web_open_page",
            json!({
                "url": server.url("/large"),
                "max_bytes": 200_000,
                "max_chars": 2_000
            }),
        )
        .await;

    assert!(result.is_success(), "{result:?}");
    assert_eq!(result.data["page"]["body_truncated"], true);
    assert_eq!(result.data["page"]["byte_limit"], 200_000);
    assert!(result.data["page"]["bytes_read"]
        .as_u64()
        .is_some_and(|bytes| bytes > 200_000));
}

#[tokio::test]
async fn web_open_page_reports_dead_link_for_404() {
    let server = TestWebServer::start().await;
    let mut config = ToolRuntimeConfig::new(".");
    config.web.allow_private_network = true;
    config.web.rate_limit = Duration::from_millis(0);
    let registry = BuiltInToolRegistry::new(config).unwrap();

    let result = registry
        .execute_named("web_open_page", json!({"url": server.url("/not-found")}))
        .await;

    assert!(!result.is_success());
    assert_eq!(result.data["error_kind"], "dead_link");
    assert_eq!(result.data["failures"][0]["error_kind"], "dead_link");
    assert!(result
        .error_message()
        .is_some_and(|error| error.contains("http status 404")));
}

#[tokio::test]
async fn web_explore_records_dead_link_failures() {
    let server = TestWebServer::start().await;
    let mut config = ToolRuntimeConfig::new(".");
    config.web.allow_private_network = true;
    config.web.rate_limit = Duration::from_millis(0);
    let registry = BuiltInToolRegistry::new(config).unwrap();

    let result = registry
        .execute_named(
            "web_explore",
            json!({
                "task": "inspect missing page",
                "start_url": server.url("/not-found"),
                "max_pages": 1,
                "max_depth": 0
            }),
        )
        .await;

    assert!(result.is_success(), "{result:?}");
    assert_eq!(result.data["failures"][0]["error_kind"], "dead_link");
}

#[tokio::test]
async fn web_source_open_uses_source_id_and_provider_status_redacts_key() {
    let server = TestWebServer::start().await;
    let mut config = ToolRuntimeConfig::new(".");
    config.web.allow_private_network = true;
    config.web.providers = BTreeMap::new();
    config.web.providers.insert(
        "brave".to_owned(),
        super::tool::WebSearchProviderRuntimeConfig {
            enabled: true,
            api_key: Some("brave-secret-test".to_owned()),
            base_url: Some(server.url("/search")),
            weight: 1.0,
            timeout: Some(Duration::from_secs(2)),
            provider_class: None,
        },
    );
    config.web.rate_limit = Duration::from_millis(0);
    let registry = BuiltInToolRegistry::new(config).unwrap();
    let source_id = source_id_from_url(&server.url("/pricing"));

    let opened = registry
        .execute_named(
            "web_source_open",
            json!({"source_id": source_id, "max_chars": 1000}),
        )
        .await;
    assert!(opened.is_success(), "{opened:?}");
    assert_eq!(opened.data["tool"], "web_source_open");
    assert!(opened.data["text"]
        .as_str()
        .is_some_and(|text| text.contains("free tier")));

    let status = registry
        .execute_named("web_provider_status", json!({}))
        .await;
    assert!(status.is_success(), "{status:?}");
    assert_eq!(status.data["providers"][0]["has_api_key"], true);
    let metadata = serde_json::to_string(&status.data).unwrap();
    assert!(!metadata.contains("brave-secret-test"));
}

#[tokio::test]
async fn search_extract_structured_returns_pricing_field_evidence() {
    let server = TestWebServer::start().await;
    let mut config = ToolRuntimeConfig::new(".");
    config.web.allow_private_network = true;
    config.web.rate_limit = Duration::from_millis(0);
    let registry = BuiltInToolRegistry::new(config).unwrap();

    let result = registry
        .execute_named(
            "search_extract_structured",
            json!({
                "url": server.url("/pricing"),
                "schema_id": "pricing",
                "strict": true
            }),
        )
        .await;

    assert!(result.is_success(), "{result:?}");
    assert_eq!(result.data["tool"], "search_extract_structured");
    assert!(!result.data["extraction"]["field_evidence"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn web_explore_records_bad_start_url_without_network_when_query_is_missing() {
    let registry = BuiltInToolRegistry::new(ToolRuntimeConfig::new(".")).unwrap();

    let result = registry
        .execute_named(
            "web_explore",
            json!({
                "task": "OpenD docs",
                "start_url": "notaurl",
                "max_pages": 1
            }),
        )
        .await;

    assert!(!result.is_success());
    assert_eq!(
        result.data["error_kind"],
        WebErrorKind::InvalidInput.as_str()
    );
    assert!(result.data["failures"]
        .as_array()
        .is_some_and(|failures| failures
            .iter()
            .any(|failure| failure["error_kind"] == WebErrorKind::InvalidUrl.as_str())));
}

struct TestWebServer {
    base_url: String,
}

impl TestWebServer {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buffer = [0_u8; 2048];
                    let Ok(n) = stream.read(&mut buffer).await else {
                        return;
                    };
                    let request = String::from_utf8_lossy(&buffer[..n]);
                    let path = request
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let (status, content_type, body) = if path.starts_with("/slow-search") {
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        (
                            "200 OK",
                            "application/json",
                            r#"{"web":{"results":[]}}"#.to_owned(),
                        )
                    } else if path.starts_with("/broken-search") {
                        (
                            "200 OK",
                            "application/json",
                            format!(
                                r#"{{"results":[{{"title":"Broken Pricing","url":"http://{addr}/broken","content":"Broken pricing candidate"}}]}}"#
                            ),
                        )
                    } else if path.starts_with("/searxng") {
                        (
                            "200 OK",
                            "application/json",
                            format!(
                                r#"{{"results":[{{"title":"OpenD Pricing","url":"http://{addr}/pricing","content":"OpenD pricing plan documentation"}}]}}"#
                            ),
                        )
                    } else if path.starts_with("/search") {
                        (
                            "200 OK",
                            "application/json",
                            format!(
                                r#"{{"web":{{"results":[{{"title":"OpenD Pricing","url":"http://{addr}/pricing","description":"OpenD pricing plan documentation"}}]}}}}"#
                            ),
                        )
                    } else if path.starts_with("/broken") {
                        (
                            "500 Internal Server Error",
                            "text/plain",
                            "broken".to_owned(),
                        )
                    } else if path.starts_with("/not-found") {
                        (
                            "404 Not Found",
                            "text/html",
                            "<html><head><title>Not Found</title></head><body>not found</body></html>"
                                .to_owned(),
                        )
                    } else if path.starts_with("/pricing") {
                        (
                            "200 OK",
                            "text/html",
                            r#"
                            <html><head><title>OpenD Pricing</title></head>
                            <body><main>
                              <h1>OpenD pricing plan</h1>
                              <p>The OpenD pricing plan includes a free tier and a team tier.</p>
                              <table><tr><th>Model</th><th>Input</th><th>Output</th><th>Unit</th></tr><tr><td>OpenD Free</td><td>$0</td><td>$0</td><td>per 1M tokens</td></tr></table>
                            </main></body></html>
                            "#
                            .to_owned(),
                        )
                    } else if path.starts_with("/large") {
                        let repeated = "Moonshot Kimi pricing token billing. ".repeat(8_000);
                        (
                            "200 OK",
                            "text/html",
                            format!(
                                "<html><head><title>Large Pricing</title></head><body><main><h1>Large pricing page</h1><p>{repeated}</p></main></body></html>"
                            ),
                        )
                    } else {
                        ("200 OK", "text/plain", "not found".to_owned())
                    };
                    let response = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                });
            }
        });
        Self {
            base_url: format!("http://{addr}"),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }
}
