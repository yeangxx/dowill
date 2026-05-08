use super::{
    api_spec::extract_api_spec_from_page,
    parse::{parse_page, WebPage},
    score::rank_links,
    search::parse_duckduckgo_html,
    tool::allowed_by_domains,
};
use crate::{BuiltInToolRegistry, ToolRuntimeConfig};
use opend_core::ToolRegistry;
use serde_json::json;

fn page_from_html(url: &str, html: &str) -> WebPage {
    parse_page(
        &super::client::FetchResponse {
            requested_url: url.to_owned(),
            final_url: url.to_owned(),
            status: 200,
            content_type: Some("text/html".to_owned()),
            body: html.to_owned(),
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

    assert!(!result.success);
    assert!(result.error.unwrap().contains("render_js is not supported"));
    assert_eq!(result.metadata["unsupported"], "render_js");
}

#[tokio::test]
async fn web_tool_definitions_are_registered() {
    let registry = BuiltInToolRegistry::new(ToolRuntimeConfig::new(".")).unwrap();
    let names = registry
        .list_tools()
        .into_iter()
        .map(|tool| tool.name)
        .collect::<Vec<_>>();

    assert!(names.contains(&"web_search".to_owned()));
    assert!(names.contains(&"web_open_page".to_owned()));
    assert!(names.contains(&"web_extract_links".to_owned()));
    assert!(names.contains(&"web_explore".to_owned()));
    assert!(names.contains(&"web_extract_api_spec".to_owned()));
}
