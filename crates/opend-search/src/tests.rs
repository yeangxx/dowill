use std::{collections::BTreeMap, time::Duration};

use crate::{
    canonicalize_http_url, classify_fetch_error, extract_structured, parse_bing_html,
    parse_duckduckgo_html, parse_page, plan_queries, source_id_from_url, url_from_source_id,
    validate_fetch_url, BraveSearchProvider, FetchResponse, FirecrawlSearchProvider, SearchBudget,
    SearchFilters, SearchMode, SearchOrchestrator, SearchOutputPolicy, SearchProviderConfig,
    SearchRequest, SearchRuntimeConfig, SearxngSearchProvider, StructuredExtractionRequest,
    TavilySearchProvider, WebErrorKind, WebResearchRequest, WebSearchEngine,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::sleep,
};

fn page_from_html(url: &str, html: &str) -> crate::WebPage {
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
fn search_types_round_trip_as_structured_json() {
    let request = SearchRequest {
        request_id: "req-1".to_owned(),
        task: "OpenAI pricing official".to_owned(),
        query: None,
        mode: SearchMode::Research,
        filters: SearchFilters {
            allowed_domains: vec!["openai.com".to_owned()],
            ..SearchFilters::default()
        },
        budget: SearchBudget {
            max_sources: 3,
            max_pages: 3,
            max_depth: 1,
        },
        output: SearchOutputPolicy {
            include_raw_content: false,
        },
        retrieval: Default::default(),
    };

    let value = serde_json::to_value(&request).unwrap();
    let round_trip: SearchRequest = serde_json::from_value(value).unwrap();

    assert_eq!(round_trip.request_id, "req-1");
    assert_eq!(round_trip.mode, SearchMode::Research);
    assert_eq!(round_trip.filters.allowed_domains, ["openai.com"]);
}

#[test]
fn url_policy_rejects_private_network_by_default() {
    assert_eq!(
        validate_fetch_url("http://127.0.0.1:8080", false).unwrap_err(),
        crate::UrlPolicyError::PrivateNetworkBlocked
    );
    assert_eq!(
        validate_fetch_url("file:///etc/passwd", false).unwrap_err(),
        crate::UrlPolicyError::InvalidUrl
    );
    assert_eq!(
        canonicalize_http_url("https://example.com/path?utm_source=x&a=1#section").as_deref(),
        Some("https://example.com/path?a=1")
    );
}

#[test]
fn fetch_url_policy_allows_search_provider_endpoints_without_result_filtering() {
    assert_eq!(
        validate_fetch_url("https://duckduckgo.com/html/?q=opend#results", false).as_deref(),
        Ok("https://duckduckgo.com/html/?q=opend")
    );
    assert_eq!(
        canonicalize_http_url("https://duckduckgo.com/html/?q=opend"),
        None,
        "DuckDuckGo pages are provider endpoints or redirects, not citable result URLs"
    );
}

#[test]
fn bing_html_parser_extracts_result_links_and_rejects_provider_pages() {
    let html = r#"
      <ol id="b_results">
        <li class="b_algo">
          <h2><a href="https://docs.example.com/pricing?utm_source=bing">Pricing docs</a></h2>
          <div class="b_caption"><p>Plan pricing and billing.</p></div>
        </li>
        <li class="b_algo">
          <h2><a href="https://www.bing.com/search?q=internal">Internal search page</a></h2>
          <p>Search page should not become a source.</p>
        </li>
      </ol>
    "#;

    let results = parse_bing_html(html, 10);

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].url, "https://docs.example.com/pricing");
    assert_eq!(results[0].title, "Pricing docs");
    assert!(results[0].snippet.contains("billing"));
    assert_eq!(
        canonicalize_http_url("https://www.bing.com/search?q=opend"),
        None
    );
}

#[test]
fn cjk_task_keywords_are_available_for_result_relevance() {
    let keywords = crate::task_keywords("周杰伦 最新发布的歌曲");

    assert!(keywords.contains(&"周杰伦".to_owned()));
    assert!(keywords.contains(&"杰伦".to_owned()));
    assert!(keywords.contains(&"歌曲".to_owned()));
    assert!(!keywords.contains(&"周".to_owned()));
}

#[test]
fn cjk_query_planner_adds_phrase_supplement_without_user_precision() {
    let request = WebResearchRequest {
        task: "周杰伦 最新发布的歌曲".to_owned(),
        query: Some("周杰伦 最新发布的歌曲".to_owned()),
        mode: SearchMode::Research,
        language: Some("zh-CN".to_owned()),
        region: Some("CN".to_owned()),
        freshness: Some("month".to_owned()),
        allowed_domains: Vec::new(),
        blocked_domains: Vec::new(),
        max_sources: 3,
        max_pages: 3,
        search_depth: "standard".to_owned(),
        include_raw_content: false,
    };

    let plan = plan_queries(&SearchRuntimeConfig::default(), &request);

    assert!(plan.iter().any(|step| {
        step.intent == "cjk_phrase_supplement"
            && step.query.contains("\"周杰伦\"")
            && step.query.contains("\"歌曲\"")
            && !step.query.contains("\"最新发布的歌曲\"")
            && !step.query.contains("\"最新发布\"")
    }));
}

#[test]
fn provider_fixtures_parse_without_secrets() {
    let brave = BraveSearchProvider::parse_response(
        r#"{"web":{"results":[{"title":"Docs","url":"https://docs.example.com?utm_source=x","description":"Documentation"}]}}"#,
        5,
        1.0,
    );
    let tavily = TavilySearchProvider::parse_response(
        r#"{"results":[{"title":"Docs","url":"https://docs.example.com/start?utm_medium=x","content":"Documentation"}]}"#,
        5,
        1.0,
    );
    let searxng = SearxngSearchProvider::parse_response(
        r#"{"results":[{"title":"Docs","url":"https://docs.example.com/pricing?utm_campaign=x","content":"Pricing"}]}"#,
        5,
        0.7,
    );
    let firecrawl = FirecrawlSearchProvider::parse_response(
        r#"{"data":[{"title":"Docs","url":"https://docs.example.com/ref?utm_term=x","description":"Reference"}]}"#,
        5,
        0.9,
    );

    assert_eq!(brave.candidates[0].url, "https://docs.example.com/");
    assert_eq!(tavily.candidates[0].provider_id, "tavily");
    assert_eq!(searxng.candidates[0].provider_id, "searxng");
    assert_eq!(firecrawl.candidates[0].provider_id, "firecrawl");
}

#[test]
fn query_planner_supports_discover_projects_budget() {
    let request = WebResearchRequest {
        task: "视频生成 开源 项目".to_owned(),
        query: None,
        mode: SearchMode::DiscoverProjects,
        language: None,
        region: None,
        freshness: None,
        allowed_domains: Vec::new(),
        blocked_domains: Vec::new(),
        max_sources: 5,
        max_pages: 5,
        search_depth: "standard".to_owned(),
        include_raw_content: false,
    };

    let plan = plan_queries(&SearchRuntimeConfig::default(), &request);

    assert!(plan.len() >= 2);
    assert!(plan.iter().any(|step| step.intent == "discover_projects"));
    assert!(plan.iter().any(|step| step.query.contains("github")));
}

#[test]
fn default_search_providers_include_no_key_best_effort_without_static_catalog() {
    let config = SearchRuntimeConfig::default();

    assert!(!config.providers["duckduckgo_html"].enabled);
    assert!(config.providers["bing_html"].enabled);
    assert!(!config.providers["searxng"].enabled);
    assert!(!config.providers["local_discover"].enabled);
    assert!(!config.providers.contains_key("catalog"));
}

#[tokio::test]
async fn broad_query_without_general_provider_reports_no_general_provider() {
    let mut providers = BTreeMap::new();
    providers.insert(
        "local_discover".to_owned(),
        SearchProviderConfig {
            enabled: true,
            weight: 1.0,
            ..SearchProviderConfig::default()
        },
    );
    let config = SearchRuntimeConfig {
        providers,
        ..SearchRuntimeConfig::default()
    };
    let engine = WebSearchEngine::new(config);

    let result = engine
        .research(WebResearchRequest {
            task: "rare unindexed topic qzxjv baseline".to_owned(),
            query: Some("rare unindexed topic qzxjv baseline".to_owned()),
            mode: SearchMode::Research,
            language: None,
            region: None,
            freshness: None,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            max_sources: 1,
            max_pages: 1,
            search_depth: "standard".to_owned(),
            include_raw_content: false,
        })
        .await;

    assert!(result.sources.is_empty(), "{result:?}");
    assert_eq!(
        result
            .failures
            .last()
            .map(|failure| failure.error_kind.as_str()),
        Some(WebErrorKind::NoGeneralProviderConfigured.as_str())
    );
    assert_eq!(
        result.telemetry.stop_reason,
        "no_general_provider_configured"
    );
}

#[tokio::test]
async fn research_with_all_providers_disabled_still_reports_provider_disabled() {
    let mut config = SearchRuntimeConfig::default();
    for provider in config.providers.values_mut() {
        provider.enabled = false;
    }
    let engine = WebSearchEngine::new(config);

    let result = engine
        .research(WebResearchRequest {
            task: "OpenD docs".to_owned(),
            query: Some("OpenD docs".to_owned()),
            mode: SearchMode::Research,
            language: None,
            region: None,
            freshness: None,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            max_sources: 1,
            max_pages: 1,
            search_depth: "standard".to_owned(),
            include_raw_content: false,
        })
        .await;

    assert_eq!(
        result
            .failures
            .first()
            .map(|failure| failure.error_kind.as_str()),
        Some(WebErrorKind::NoGeneralProviderConfigured.as_str())
    );
    assert_eq!(
        result.telemetry.stop_reason,
        "no_general_provider_configured"
    );
}

#[tokio::test]
async fn searxng_search_reports_provider_unhealthy_for_5xx() {
    let server = TestWebServer::start().await;
    let mut providers = BTreeMap::new();
    providers.insert(
        "searxng".to_owned(),
        SearchProviderConfig {
            enabled: true,
            base_url: Some(server.url("/unhealthy-searxng")),
            weight: 0.7,
            timeout: Some(Duration::from_secs(2)),
            ..SearchProviderConfig::default()
        },
    );
    let config = SearchRuntimeConfig {
        providers,
        max_provider_time: Duration::from_secs(2),
        rate_limit: Duration::from_millis(0),
        ..SearchRuntimeConfig::default()
    };
    let engine = WebSearchEngine::new(config);

    let result = engine
        .research(WebResearchRequest {
            task: "OpenD docs".to_owned(),
            query: Some("OpenD docs".to_owned()),
            mode: SearchMode::Research,
            language: None,
            region: None,
            freshness: None,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            max_sources: 1,
            max_pages: 1,
            search_depth: "standard".to_owned(),
            include_raw_content: false,
        })
        .await;

    assert!(result.sources.is_empty(), "{result:?}");
    assert!(result
        .failures
        .iter()
        .any(|failure| failure.error_kind == WebErrorKind::ProviderUnhealthy.as_str()));
    assert_eq!(
        result
            .telemetry
            .provider_attempts
            .first()
            .and_then(|attempt| attempt.error_kind.as_ref())
            .map(|kind| kind.as_str()),
        Some(WebErrorKind::ProviderUnhealthy.as_str())
    );
}

#[tokio::test]
async fn cjk_query_utf8_survives_query_plan_and_telemetry() {
    let server = TestWebServer::start().await;
    let mut providers = BTreeMap::new();
    providers.insert(
        "searxng".to_owned(),
        SearchProviderConfig {
            enabled: true,
            base_url: Some(server.url("/searxng")),
            weight: 1.0,
            timeout: Some(Duration::from_secs(2)),
            ..SearchProviderConfig::default()
        },
    );
    let config = SearchRuntimeConfig {
        providers,
        allow_private_network: true,
        max_provider_time: Duration::from_secs(2),
        rate_limit: Duration::from_millis(0),
        ..SearchRuntimeConfig::default()
    };
    let engine = WebSearchEngine::new(config);
    let query = "AI Agent 最新论文 工业实践";

    let result = engine
        .research(WebResearchRequest {
            task: query.to_owned(),
            query: Some(query.to_owned()),
            mode: SearchMode::Research,
            language: None,
            region: None,
            freshness: None,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            max_sources: 1,
            max_pages: 1,
            search_depth: "standard".to_owned(),
            include_raw_content: false,
        })
        .await;

    assert!(result
        .query_plan
        .iter()
        .any(|step| step.query.contains("最新论文")));
    assert!(result
        .telemetry
        .provider_attempts
        .iter()
        .any(|attempt| attempt.query.contains("工业实践")));
}

#[tokio::test]
async fn duckduckgo_html_provider_fetches_configured_search_endpoint() {
    let server = TestWebServer::start().await;
    let mut providers = BTreeMap::new();
    providers.insert(
        "duckduckgo_html".to_owned(),
        SearchProviderConfig {
            enabled: true,
            base_url: Some(server.url("/duckduckgo-html")),
            weight: 1.0,
            timeout: Some(Duration::from_secs(2)),
            ..SearchProviderConfig::default()
        },
    );
    let mut config = SearchRuntimeConfig {
        providers,
        allow_private_network: true,
        rate_limit: Duration::from_millis(0),
        ..SearchRuntimeConfig::default()
    };
    config.max_provider_time = Duration::from_secs(2);
    config.max_fetch_time = Duration::from_secs(2);
    let engine = WebSearchEngine::new(config);

    let result = engine
        .research(WebResearchRequest {
            task: "GLM Coding Plan pricing".to_owned(),
            query: Some("GLM Coding Plan pricing".to_owned()),
            mode: SearchMode::Research,
            language: None,
            region: None,
            freshness: None,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            max_sources: 1,
            max_pages: 1,
            search_depth: "standard".to_owned(),
            include_raw_content: false,
        })
        .await;

    assert!(
        result
            .failures
            .iter()
            .all(|failure| failure.error_kind != WebErrorKind::InvalidUrl.as_str()),
        "{result:?}"
    );
    assert_eq!(result.sources.len(), 1, "{result:?}");
    assert_eq!(result.sources[0].source_state, crate::SourceState::Fetched);
    assert!(result.sources[0].canonical_url.ends_with("/pricing"));
    assert_eq!(
        result.telemetry.provider_attempts[0].provider_id,
        "duckduckgo_html"
    );
    assert!(result.telemetry.provider_attempts[0].success);
}

#[tokio::test]
async fn bing_html_provider_fetches_configured_search_endpoint() {
    let server = TestWebServer::start().await;
    let mut providers = BTreeMap::new();
    providers.insert(
        "bing_html".to_owned(),
        SearchProviderConfig {
            enabled: true,
            base_url: Some(server.url("/bing-search")),
            weight: 1.0,
            timeout: Some(Duration::from_secs(2)),
            ..SearchProviderConfig::default()
        },
    );
    let mut config = SearchRuntimeConfig {
        providers,
        allow_private_network: true,
        rate_limit: Duration::from_millis(0),
        ..SearchRuntimeConfig::default()
    };
    config.max_provider_time = Duration::from_secs(2);
    config.max_fetch_time = Duration::from_secs(2);
    let engine = WebSearchEngine::new(config);

    let result = engine
        .research(WebResearchRequest {
            task: "GLM Coding Plan pricing".to_owned(),
            query: Some("GLM Coding Plan pricing".to_owned()),
            mode: SearchMode::Research,
            language: None,
            region: None,
            freshness: None,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            max_sources: 1,
            max_pages: 1,
            search_depth: "standard".to_owned(),
            include_raw_content: false,
        })
        .await;

    assert_eq!(result.sources.len(), 1, "{result:?}");
    assert_eq!(result.sources[0].source_state, crate::SourceState::Fetched);
    assert!(result.sources[0].canonical_url.ends_with("/pricing"));
    assert_eq!(
        result.telemetry.provider_attempts[0].provider_id,
        "bing_html"
    );
    assert!(result.telemetry.provider_attempts[0].success);
}

#[tokio::test]
async fn html_serp_fallback_succeeds_when_duckduckgo_times_out() {
    let server = TestWebServer::start().await;
    let mut providers = BTreeMap::new();
    providers.insert(
        "duckduckgo_html".to_owned(),
        SearchProviderConfig {
            enabled: true,
            base_url: Some(server.url("/slow-duckduckgo-html")),
            weight: 0.3,
            timeout: Some(Duration::from_millis(50)),
            ..SearchProviderConfig::default()
        },
    );
    providers.insert(
        "bing_html".to_owned(),
        SearchProviderConfig {
            enabled: true,
            base_url: Some(server.url("/bing-search")),
            weight: 1.0,
            timeout: Some(Duration::from_secs(2)),
            ..SearchProviderConfig::default()
        },
    );
    let config = SearchRuntimeConfig {
        providers,
        allow_private_network: true,
        max_provider_time: Duration::from_secs(2),
        max_fetch_time: Duration::from_secs(2),
        rate_limit: Duration::from_millis(0),
        ..SearchRuntimeConfig::default()
    };
    let engine = WebSearchEngine::new(config);

    let result = engine
        .research(WebResearchRequest {
            task: "GLM Coding Plan pricing".to_owned(),
            query: Some("GLM Coding Plan pricing".to_owned()),
            mode: SearchMode::Research,
            language: None,
            region: None,
            freshness: None,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            max_sources: 1,
            max_pages: 1,
            search_depth: "standard".to_owned(),
            include_raw_content: false,
        })
        .await;

    assert_eq!(result.sources.len(), 1, "{result:?}");
    assert_eq!(result.telemetry.stop_reason, "partial_success");
    let duckduckgo_attempt = result
        .telemetry
        .provider_attempts
        .iter()
        .find(|attempt| attempt.provider_id == "duckduckgo_html")
        .unwrap();
    assert!(duckduckgo_attempt.latency_ms < 500, "{result:?}");
    assert!(result.failures.iter().any(|failure| {
        failure.provider_id.as_deref() == Some("duckduckgo_html")
            && failure.error_kind == WebErrorKind::ProviderTimeout.as_str()
    }));
    assert!(result.telemetry.provider_attempts.iter().any(|attempt| {
        attempt.provider_id == "bing_html" && attempt.success && attempt.returned > 0
    }));
    assert!(!result
        .failures
        .iter()
        .any(|failure| failure.error_kind == WebErrorKind::AllProvidersFailed.as_str()));
}

#[tokio::test]
async fn cjk_query_returns_low_relevance_html_serp_candidates_as_uncitable_leads() {
    let server = TestWebServer::start().await;
    let mut providers = BTreeMap::new();
    providers.insert(
        "bing_html".to_owned(),
        SearchProviderConfig {
            enabled: true,
            base_url: Some(server.url("/bing-low-relevance")),
            weight: 1.0,
            timeout: Some(Duration::from_secs(2)),
            ..SearchProviderConfig::default()
        },
    );
    let config = SearchRuntimeConfig {
        providers,
        allow_private_network: true,
        max_provider_time: Duration::from_secs(2),
        max_fetch_time: Duration::from_secs(2),
        rate_limit: Duration::from_millis(0),
        ..SearchRuntimeConfig::default()
    };
    let engine = WebSearchEngine::new(config);

    let result = engine
        .research(WebResearchRequest {
            task: "周杰伦 最新发布的歌曲".to_owned(),
            query: Some("周杰伦 最新发布的歌曲".to_owned()),
            mode: SearchMode::Research,
            language: Some("zh-CN".to_owned()),
            region: Some("CN".to_owned()),
            freshness: Some("month".to_owned()),
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            max_sources: 1,
            max_pages: 3,
            search_depth: "standard".to_owned(),
            include_raw_content: false,
        })
        .await;

    assert_eq!(result.sources.len(), 1, "{result:?}");
    assert_eq!(
        result.sources[0].source_state,
        crate::SourceState::CandidateOnly
    );
    assert!(result.sources[0].needs_verification);
    assert!(result.sources[0]
        .signals
        .iter()
        .any(|signal| signal == "relevance_unverified"));
    assert!(result.sources[0]
        .signals
        .iter()
        .any(|signal| signal == "requires_query_refinement"));
    assert_eq!(result.telemetry.returned_candidates, 6, "{result:?}");
    assert_eq!(result.telemetry.deduped_candidates, 0, "{result:?}");
    assert_eq!(result.telemetry.stop_reason, "partial_success");
    assert!(result
        .failures
        .iter()
        .any(|failure| failure.error_kind == WebErrorKind::SourceOpenRequired.as_str()));
    assert!(!result
        .failures
        .iter()
        .any(|failure| failure.error_kind == WebErrorKind::AllProvidersFailed.as_str()));
}

#[tokio::test]
async fn local_discovery_crawls_seed_site_without_search_api() {
    let server = TestWebServer::start().await;
    let mut providers = BTreeMap::new();
    providers.insert(
        "local_discover".to_owned(),
        SearchProviderConfig {
            enabled: true,
            base_url: Some(server.url("/")),
            weight: 1.0,
            timeout: Some(Duration::from_secs(2)),
            ..SearchProviderConfig::default()
        },
    );
    let mut config = SearchRuntimeConfig {
        providers,
        allow_private_network: true,
        ..SearchRuntimeConfig::default()
    };
    config.max_fetch_time = Duration::from_secs(2);
    config.max_provider_time = Duration::from_secs(2);
    config.rate_limit = Duration::from_millis(0);
    let engine = WebSearchEngine::new(config);

    let result = engine
        .research(WebResearchRequest {
            task: "GLM Coding Plan pricing billing".to_owned(),
            query: Some("GLM Coding Plan pricing billing".to_owned()),
            mode: SearchMode::Research,
            language: None,
            region: None,
            freshness: None,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            max_sources: 1,
            max_pages: 4,
            search_depth: "standard".to_owned(),
            include_raw_content: false,
        })
        .await;

    assert!(result.failures.is_empty(), "{result:?}");
    assert_eq!(
        result.telemetry.provider_attempts[0].provider_id,
        "local_discover"
    );
    assert_eq!(result.sources.len(), 1, "{result:?}");
    assert_eq!(result.sources[0].provider_ids, ["local_discover"]);
    assert_eq!(result.sources[0].source_state, crate::SourceState::Fetched);
    assert!(!result.sources[0].needs_verification);
    assert!(result.sources[0].canonical_url.ends_with("/pricing"));
    assert!(result
        .facts
        .iter()
        .any(|evidence| evidence.text.contains("$18")
            && evidence.text.contains("Lite")
            && !evidence.needs_verification));
}

#[tokio::test]
async fn local_discovery_does_not_seed_vendor_urls_from_query_text() {
    let mut providers = BTreeMap::new();
    providers.insert(
        "local_discover".to_owned(),
        SearchProviderConfig {
            enabled: true,
            weight: 1.0,
            ..SearchProviderConfig::default()
        },
    );
    let config = SearchRuntimeConfig {
        providers,
        rate_limit: Duration::from_millis(0),
        ..SearchRuntimeConfig::default()
    };
    let engine = WebSearchEngine::new(config);

    let result = engine
        .research(WebResearchRequest {
            task: "智谱 GLM Coding Plan pricing billing".to_owned(),
            query: Some("智谱 GLM Coding Plan pricing billing".to_owned()),
            mode: SearchMode::Research,
            language: None,
            region: None,
            freshness: None,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            max_sources: 1,
            max_pages: 4,
            search_depth: "standard".to_owned(),
            include_raw_content: false,
        })
        .await;

    assert!(result.sources.is_empty(), "{result:?}");
    assert!(result
        .telemetry
        .provider_attempts
        .iter()
        .all(|attempt| { attempt.provider_id == "local_discover" && attempt.returned == 0 }));
}

#[test]
fn pricing_schema_reports_field_evidence_and_missing_fields() {
    let page = page_from_html(
        "https://pricing.example.com",
        r#"
        <html><head><title>Model Pricing</title></head><body><main>
          <table><tr><th>Model</th><th>Input</th><th>Output</th><th>Unit</th></tr>
          <tr><td>gpt-test</td><td>$1.00</td><td>$2.00</td><td>per 1M tokens</td></tr></table>
        </main></body></html>
        "#,
    );

    let result = extract_structured(
        &page,
        StructuredExtractionRequest {
            schema_id: "pricing".to_owned(),
            strict: true,
        },
    );

    assert!(result.failures.is_empty(), "{result:?}");
    assert_eq!(result.records.len(), 1);
    assert!(result
        .field_evidence
        .iter()
        .any(|field| field.field == "model_name"));
    assert!(result.missing_fields.is_empty(), "{result:?}");
}

#[tokio::test]
async fn orchestrator_returns_candidate_only_when_candidates_cannot_be_opened() {
    let server = TestWebServer::start().await;
    let mut config = SearchRuntimeConfig {
        providers: std::collections::BTreeMap::new(),
        ..SearchRuntimeConfig::default()
    };
    config.providers.insert(
        "searxng".to_owned(),
        SearchProviderConfig {
            enabled: true,
            base_url: Some(server.url("/searxng-redirect-cache")),
            weight: 1.0,
            ..SearchProviderConfig::default()
        },
    );
    config.max_fetch_time = Duration::from_millis(100);
    config.allow_private_network = false;
    let orchestrator = SearchOrchestrator::new(config);

    let result = orchestrator
        .search(SearchRequest {
            request_id: "req-candidate-only".to_owned(),
            task: "GLM Coding Plan pricing official".to_owned(),
            query: None,
            mode: SearchMode::Research,
            filters: SearchFilters::default(),
            budget: SearchBudget {
                max_sources: 1,
                max_pages: 1,
                max_depth: 0,
            },
            output: SearchOutputPolicy::default(),
            retrieval: Default::default(),
        })
        .await;

    assert_eq!(result.request_id, "req-candidate-only");
    assert_eq!(result.telemetry.stop_reason, "partial_success");
    assert!(!result.sources.is_empty(), "{result:?}");
    assert_eq!(
        result.sources[0].source_state,
        crate::SourceState::CandidateOnly
    );
    assert!(result.sources[0].needs_verification);
    assert!(result.sources[0]
        .evidence
        .iter()
        .any(|evidence| evidence.needs_verification));
    assert!(result.sources[0]
        .signals
        .iter()
        .any(|signal| signal == "requires_open_before_citation"));
}

#[tokio::test]
async fn research_marks_js_required_static_fetch_as_failed_lead() {
    let server = TestWebServer::start().await;
    let mut providers = BTreeMap::new();
    providers.insert(
        "searxng".to_owned(),
        SearchProviderConfig {
            enabled: true,
            base_url: Some(server.url("/searxng-js")),
            weight: 0.7,
            timeout: Some(Duration::from_secs(2)),
            ..SearchProviderConfig::default()
        },
    );
    let config = SearchRuntimeConfig {
        providers,
        allow_private_network: true,
        max_fetch_time: Duration::from_secs(2),
        max_provider_time: Duration::from_secs(2),
        rate_limit: Duration::from_millis(0),
        ..SearchRuntimeConfig::default()
    };
    let engine = WebSearchEngine::new(config);

    let result = engine
        .research(WebResearchRequest {
            task: "Rendered docs browser evidence".to_owned(),
            query: Some("Rendered docs browser evidence".to_owned()),
            mode: SearchMode::Research,
            language: None,
            region: None,
            freshness: None,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            max_sources: 1,
            max_pages: 1,
            search_depth: "standard".to_owned(),
            include_raw_content: false,
        })
        .await;

    assert_eq!(result.sources.len(), 1, "{result:?}");
    assert!(result
        .failures
        .iter()
        .any(|failure| failure.error_kind == WebErrorKind::JsRenderRequired.as_str()));
    let source = &result.sources[0];
    assert_eq!(source.source_state, crate::SourceState::Failed);
    assert_eq!(source.fetch_status, crate::SourceFetchStatus::CandidateOnly);
    assert!(source.needs_verification);
    assert!(source.signals.iter().any(|signal| signal == "js_required"));
    assert!(source
        .signals
        .iter()
        .any(|signal| signal == "requires_browser_fetch"));
    assert!(source
        .signals
        .iter()
        .any(|signal| signal == "browser_fallback_disabled"));
}

#[tokio::test]
async fn research_reports_page_cache_hits_for_redirected_final_urls() {
    let server = TestWebServer::start().await;
    let mut providers = BTreeMap::new();
    providers.insert(
        "searxng".to_owned(),
        SearchProviderConfig {
            enabled: true,
            base_url: Some(server.url("/searxng-redirect-cache")),
            weight: 0.7,
            timeout: Some(Duration::from_secs(2)),
            ..SearchProviderConfig::default()
        },
    );
    let config = SearchRuntimeConfig {
        providers,
        allow_private_network: true,
        max_fetch_time: Duration::from_secs(2),
        max_provider_time: Duration::from_secs(2),
        rate_limit: Duration::from_millis(0),
        ..SearchRuntimeConfig::default()
    };
    let engine = WebSearchEngine::new(config);

    let result = engine
        .research(WebResearchRequest {
            task: "GLM Coding Plan pricing".to_owned(),
            query: Some("GLM Coding Plan pricing".to_owned()),
            mode: SearchMode::Research,
            language: None,
            region: None,
            freshness: None,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            max_sources: 2,
            max_pages: 2,
            search_depth: "standard".to_owned(),
            include_raw_content: false,
        })
        .await;

    assert_eq!(result.telemetry.cache_misses, 1, "{result:?}");
    assert_eq!(result.telemetry.cache_hits, 1, "{result:?}");
    assert_eq!(result.sources.len(), 2, "{result:?}");
    assert!(result
        .sources
        .iter()
        .all(|source| source.canonical_url.ends_with("/pricing")));
}

#[test]
fn compatibility_helpers_stay_stable() {
    let html = r#"
      <div class="result">
        <a class="result__a" href="/l/?uddg=https%3A%2F%2Fdocs.example.com%2Fwebhooks%3Futm_source%3Dddg%26ref%3D1">Webhook docs</a>
        <a class="result__snippet">Verify webhook signatures.</a>
      </div>
    "#;

    let results = parse_duckduckgo_html(html, 10);
    let source_id = source_id_from_url("https://docs.example.com/path?utm_source=x&a=1#top");

    assert_eq!(results[0].url, "https://docs.example.com/webhooks?ref=1");
    assert_eq!(
        url_from_source_id(&source_id).as_deref(),
        Some("https://docs.example.com/path?a=1")
    );
    assert_eq!(
        classify_fetch_error("http status 404 for https://example.com/missing"),
        WebErrorKind::DeadLink
    );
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
                    if path.starts_with("/slow-duckduckgo-html") {
                        sleep(Duration::from_millis(250)).await;
                    }
                    if path.starts_with("/redirect-pricing") {
                        let response = format!(
                            "HTTP/1.1 302 Found\r\nLocation: http://{addr}/pricing\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(response.as_bytes()).await;
                        return;
                    }
                    let (status, content_type, body) = if path.starts_with("/sitemap.xml") {
                        (
                            "200 OK",
                            "application/xml",
                            format!(
                                r#"<urlset><url><loc>http://{addr}/pricing</loc></url></urlset>"#
                            ),
                        )
                    } else if path.starts_with("/robots.txt") {
                        (
                            "200 OK",
                            "text/plain",
                            format!(
                                "User-agent: *\nAllow: /\nSitemap: http://{addr}/sitemap.xml\n"
                            ),
                        )
                    } else if path.starts_with("/pricing") {
                        (
                            "200 OK",
                            "text/html",
                            r#"
                            <html><head><title>GLM Coding Plan pricing</title></head>
                            <body><main>
                              <h1>GLM Coding Plan pricing</h1>
                              <table>
                                <tr><th>Plan</th><th>Monthly</th><th>Billing</th></tr>
                                <tr><td>Lite</td><td>$18</td><td>monthly subscription</td></tr>
                              </table>
                            </main></body></html>
                            "#
                            .to_owned(),
                        )
                    } else if path.starts_with("/unhealthy-searxng") {
                        (
                            "503 Service Unavailable",
                            "application/json",
                            r#"{"error":"unavailable"}"#.to_owned(),
                        )
                    } else if path.starts_with("/searxng-js") {
                        (
                            "200 OK",
                            "application/json",
                            format!(
                                r#"{{"results":[{{"title":"Rendered docs","url":"http://{addr}/js-required","content":"Browser-rendered evidence."}}]}}"#
                            ),
                        )
                    } else if path.starts_with("/searxng-redirect-cache") {
                        (
                            "200 OK",
                            "application/json",
                            format!(
                                r#"{{"results":[{{"title":"GLM Coding Plan pricing redirect","url":"http://{addr}/redirect-pricing","content":"Pricing page redirect."}},{{"title":"GLM Coding Plan pricing direct","url":"http://{addr}/pricing","content":"Pricing page direct."}}]}}"#
                            ),
                        )
                    } else if path.starts_with("/duckduckgo-html") {
                        (
                            "200 OK",
                            "text/html",
                            format!(
                                r#"
                                <html><body>
                                  <div class="result">
                                    <a class="result__a" href="/l/?uddg={}">GLM Coding Plan pricing</a>
                                    <a class="result__snippet">Pricing and billing.</a>
                                  </div>
                                </body></html>
                                "#,
                                urlencoding_like(&format!("http://{addr}/pricing"))
                            ),
                        )
                    } else if path.starts_with("/bing-search") {
                        (
                            "200 OK",
                            "text/html",
                            format!(
                                r#"
                                <html><body>
                                  <ol id="b_results">
                                    <li class="b_algo">
                                      <h2><a href="http://{addr}/pricing">GLM Coding Plan pricing</a></h2>
                                      <div class="b_caption"><p>Pricing and billing.</p></div>
                                    </li>
                                  </ol>
                                </body></html>
                                "#
                            ),
                        )
                    } else if path.starts_with("/bing-low-relevance") {
                        (
                            "200 OK",
                            "text/html",
                            format!(
                                r#"
                                <html><body>
                                  <ol id="b_results">
                                    <li class="b_algo">
                                      <h2><a href="http://{addr}/pricing">雨课堂下载</a></h2>
                                      <div class="b_caption"><p>最新版本下载中心。</p></div>
                                    </li>
                                    <li class="b_algo">
                                      <h2><a href="http://{addr}/">在线课堂登录</a></h2>
                                      <div class="b_caption"><p>发布课程和教学资源。</p></div>
                                    </li>
                                  </ol>
                                </body></html>
                                "#
                            ),
                        )
                    } else if path.starts_with("/js-required") {
                        (
                            "200 OK",
                            "text/html",
                            r#"
                            <html><head><title>Just a moment</title></head>
                            <body><main>Please enable JavaScript to view this page.</main>
                            <script>document.body.innerHTML = '<main><h1>Rendered docs</h1><p>Browser-rendered evidence.</p></main>';</script>
                            </body></html>
                            "#
                            .to_owned(),
                        )
                    } else {
                        (
                            "200 OK",
                            "text/html",
                            r#"
                            <html><head><title>GLM Coding Plan docs</title></head>
                            <body><main>
                              <h1>GLM Coding Plan</h1>
                              <a href="/pricing">Coding Plan pricing and billing</a>
                            </main></body></html>
                            "#
                            .to_owned(),
                        )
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

fn urlencoding_like(value: &str) -> String {
    value
        .replace(':', "%3A")
        .replace('/', "%2F")
        .replace('?', "%3F")
        .replace('&', "%26")
        .replace('=', "%3D")
}
