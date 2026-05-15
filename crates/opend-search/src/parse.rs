use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use url::Url;

use super::client::FetchResponse;

const TEXT_LIMIT: usize = 20_000;
const CODE_LIMIT: usize = 40;
const LINK_LIMIT: usize = 300;
const TABLE_LIMIT: usize = 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebPage {
    pub url: String,
    pub final_url: String,
    pub status: u16,
    pub content_type: Option<String>,
    pub title: Option<String>,
    pub text: String,
    pub headings: Vec<String>,
    pub code_blocks: Vec<String>,
    pub tables: Vec<String>,
    pub links: Vec<WebLink>,
    pub doc_signals: Vec<String>,
    pub api_signals: Vec<String>,
    pub fetched_at: String,
    pub body_truncated: bool,
    pub bytes_read: usize,
    pub byte_limit: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebLink {
    pub url: String,
    pub anchor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
}

pub fn parse_page(response: &FetchResponse, fetched_at: String) -> WebPage {
    let is_html = response
        .content_type
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .contains("html")
        || response.body.contains("<html")
        || response.body.contains("<!doctype");
    if !is_html {
        return WebPage {
            url: response.requested_url.clone(),
            final_url: response.final_url.clone(),
            status: response.status,
            content_type: response.content_type.clone(),
            title: None,
            text: truncate(clean_text(&response.body), TEXT_LIMIT),
            headings: Vec::new(),
            code_blocks: Vec::new(),
            tables: Vec::new(),
            links: Vec::new(),
            doc_signals: Vec::new(),
            api_signals: detect_api_signals(&response.body, None, &[]),
            fetched_at,
            body_truncated: response.body_truncated,
            bytes_read: response.bytes_read,
            byte_limit: response.byte_limit,
        };
    }

    let document = Html::parse_document(&response.body);
    let title = select_first_text(&document, "title")
        .or_else(|| select_meta_content(&document, "meta[property=\"og:title\"]"))
        .filter(|value| !value.trim().is_empty());
    let headings = collect_texts(&document, "h1, h2, h3", 60);
    let code_blocks = collect_texts(&document, "pre, code", CODE_LIMIT)
        .into_iter()
        .map(|text| truncate(text, 4_000))
        .collect::<Vec<_>>();
    let tables = collect_tables(&document);
    let links = collect_links(&document, &response.final_url);
    let text = extract_main_text(&document);
    let doc_signals = detect_doc_signals(&response.body, &links);
    let api_signals = detect_api_signals(&response.body, title.as_deref(), &headings);

    WebPage {
        url: response.requested_url.clone(),
        final_url: response.final_url.clone(),
        status: response.status,
        content_type: response.content_type.clone(),
        title,
        text,
        headings,
        code_blocks,
        tables,
        links,
        doc_signals,
        api_signals,
        fetched_at,
        body_truncated: response.body_truncated,
        bytes_read: response.bytes_read,
        byte_limit: response.byte_limit,
    }
}

pub fn detect_openapi_links(page: &WebPage) -> Vec<String> {
    let mut links = Vec::new();
    for link in &page.links {
        let lower_url = link.url.to_ascii_lowercase();
        let lower_anchor = link.anchor.to_ascii_lowercase();
        if lower_url.contains("openapi")
            || lower_url.contains("swagger")
            || lower_url.ends_with("/api-docs")
            || lower_url.ends_with("api-docs")
            || lower_anchor.contains("openapi")
            || lower_anchor.contains("swagger")
        {
            links.push(link.url.clone());
        }
    }
    links.sort();
    links.dedup();
    links
}

fn extract_main_text(document: &Html) -> String {
    for selector in [
        "main",
        "article",
        "[role=\"main\"]",
        ".markdown",
        ".theme-doc-markdown",
        ".docs-content",
        ".content",
        "body",
    ] {
        let text = collect_texts(document, selector, 1)
            .into_iter()
            .next()
            .unwrap_or_default();
        if text.len() > 200 || selector == "body" {
            return truncate(text, TEXT_LIMIT);
        }
    }
    String::new()
}

fn collect_links(document: &Html, base_url: &str) -> Vec<WebLink> {
    let Ok(selector) = Selector::parse("a[href]") else {
        return Vec::new();
    };
    let base = Url::parse(base_url).ok();
    let mut links = Vec::new();
    for element in document.select(&selector) {
        if links.len() >= LINK_LIMIT {
            break;
        }
        let Some(href) = element.value().attr("href") else {
            continue;
        };
        let Some(url) = normalize_link(href, base.as_ref()) else {
            continue;
        };
        let anchor = clean_text(&element.text().collect::<Vec<_>>().join(" "));
        let title = element
            .value()
            .attr("title")
            .map(clean_text)
            .filter(|value| !value.is_empty());
        links.push(WebLink {
            url,
            anchor,
            title,
            reason: None,
            score: None,
        });
    }
    links
}

fn normalize_link(href: &str, base: Option<&Url>) -> Option<String> {
    let trimmed = href.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("mailto:")
        || trimmed.starts_with("tel:")
        || trimmed.starts_with("javascript:")
    {
        return None;
    }
    let mut url = match Url::parse(trimmed) {
        Ok(url) => url,
        Err(_) => base?.join(trimmed).ok()?,
    };
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    url.set_fragment(None);
    Some(url.to_string())
}

fn collect_tables(document: &Html) -> Vec<String> {
    let Ok(selector) = Selector::parse("table") else {
        return Vec::new();
    };
    document
        .select(&selector)
        .take(TABLE_LIMIT)
        .map(|element| {
            truncate(
                clean_text(&element.text().collect::<Vec<_>>().join(" ")),
                2_000,
            )
        })
        .filter(|text| !text.is_empty())
        .collect()
}

fn select_first_text(document: &Html, selector: &str) -> Option<String> {
    let selector = Selector::parse(selector).ok()?;
    document
        .select(&selector)
        .next()
        .map(|element| clean_text(&element.text().collect::<Vec<_>>().join(" ")))
}

fn select_meta_content(document: &Html, selector: &str) -> Option<String> {
    let selector = Selector::parse(selector).ok()?;
    document
        .select(&selector)
        .next()
        .and_then(|element| element.value().attr("content"))
        .map(clean_text)
}

fn collect_texts(document: &Html, selector: &str, limit: usize) -> Vec<String> {
    let Ok(selector) = Selector::parse(selector) else {
        return Vec::new();
    };
    document
        .select(&selector)
        .take(limit)
        .map(|element| clean_text(&element.text().collect::<Vec<_>>().join(" ")))
        .filter(|text| !text.is_empty())
        .collect()
}

fn detect_doc_signals(body: &str, links: &[WebLink]) -> Vec<String> {
    let lower = body.to_ascii_lowercase();
    let mut signals = Vec::new();
    for (needle, label) in [
        ("docusaurus", "docusaurus"),
        ("gitbook", "gitbook"),
        ("mintlify", "mintlify"),
        ("readme.io", "readme"),
        ("redoc", "redoc"),
        ("swagger-ui", "swagger-ui"),
        ("api reference", "api-reference"),
        ("docs-sidebar", "docs-navigation"),
    ] {
        if lower.contains(needle) {
            signals.push(label.to_owned());
        }
    }
    if links.iter().any(|link| {
        let lower = link.anchor.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "guides" | "api reference" | "reference" | "docs"
        )
    }) {
        signals.push("doc-navigation".to_owned());
    }
    signals.sort();
    signals.dedup();
    signals
}

fn detect_api_signals(body: &str, title: Option<&str>, headings: &[String]) -> Vec<String> {
    let haystack = format!(
        "{}\n{}\n{}",
        title.unwrap_or_default(),
        headings.join("\n"),
        body
    )
    .to_ascii_lowercase();
    let mut signals = Vec::new();
    for (needle, label) in [
        ("openapi", "openapi"),
        ("swagger", "swagger"),
        ("redoc", "redoc"),
        ("authorization", "auth"),
        ("authentication", "auth"),
        ("api key", "auth"),
        ("bearer", "auth"),
        ("rate limit", "rate-limit"),
        ("error code", "error-codes"),
        ("request body", "request-body"),
        ("response schema", "response-schema"),
        ("curl ", "example-request"),
    ] {
        if haystack.contains(needle) {
            signals.push(label.to_owned());
        }
    }
    for method in ["get ", "post ", "put ", "patch ", "delete "] {
        if haystack.contains(method) {
            signals.push("http-method".to_owned());
            break;
        }
    }
    signals.sort();
    signals.dedup();
    signals
}

pub fn clean_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn truncate(mut text: String, limit: usize) -> String {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str("...");
    text
}
