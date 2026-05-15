use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use url::Url;

use super::{
    client::{FetchRequest, WebClient},
    parse::clean_text,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SerpSearchResult {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub rank: usize,
}

pub async fn search_web(
    client: &mut WebClient,
    query: &str,
    site: Option<&str>,
    top_k: usize,
    timeout: std::time::Duration,
    max_bytes: usize,
) -> Result<Vec<SerpSearchResult>, String> {
    let query = match site {
        Some(site) if !site.trim().is_empty() => format!("site:{} {}", site.trim(), query),
        _ => query.to_owned(),
    };
    let mut url = Url::parse("https://duckduckgo.com/html/").expect("static url");
    url.query_pairs_mut().append_pair("q", &query);
    let response = client
        .fetch(FetchRequest {
            url: url.to_string(),
            timeout,
            max_bytes,
        })
        .await?;
    Ok(parse_duckduckgo_html(&response.body, top_k))
}

pub fn parse_duckduckgo_html(html: &str, top_k: usize) -> Vec<SerpSearchResult> {
    let document = Html::parse_document(html);
    let result_selector = Selector::parse(".result, .web-result").ok();
    let link_selector = Selector::parse("a.result__a, a.result__url, a[href]").ok();
    let snippet_selector = Selector::parse(".result__snippet, .result__body").ok();
    let mut results = Vec::new();

    if let Some(result_selector) = result_selector {
        for item in document.select(&result_selector) {
            if results.len() >= top_k {
                break;
            }
            let Some(link_selector) = &link_selector else {
                break;
            };
            let Some(link) = item.select(link_selector).next() else {
                continue;
            };
            let Some(raw_url) = link.value().attr("href") else {
                continue;
            };
            let Some(url) = normalize_duckduckgo_url(raw_url) else {
                continue;
            };
            let title = clean_text(&link.text().collect::<Vec<_>>().join(" "));
            let snippet = snippet_selector
                .as_ref()
                .and_then(|selector| item.select(selector).next())
                .map(|node| clean_text(&node.text().collect::<Vec<_>>().join(" ")))
                .unwrap_or_default();
            if title.is_empty() && snippet.is_empty() {
                continue;
            }
            results.push(SerpSearchResult {
                title,
                url,
                snippet,
                rank: results.len() + 1,
            });
        }
    }

    if results.is_empty() {
        parse_fallback_links(&document, top_k)
    } else {
        dedupe_results(results, top_k)
    }
}

fn parse_fallback_links(document: &Html, top_k: usize) -> Vec<SerpSearchResult> {
    let Ok(selector) = Selector::parse("a[href]") else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for link in document.select(&selector) {
        if results.len() >= top_k {
            break;
        }
        let Some(raw_url) = link.value().attr("href") else {
            continue;
        };
        let Some(url) = normalize_duckduckgo_url(raw_url) else {
            continue;
        };
        let title = clean_text(&link.text().collect::<Vec<_>>().join(" "));
        if title.is_empty() {
            continue;
        }
        results.push(SerpSearchResult {
            title,
            url,
            snippet: String::new(),
            rank: results.len() + 1,
        });
    }
    dedupe_results(results, top_k)
}

fn dedupe_results(results: Vec<SerpSearchResult>, top_k: usize) -> Vec<SerpSearchResult> {
    let mut seen = std::collections::BTreeSet::new();
    let mut deduped = Vec::new();
    for mut result in results {
        if seen.insert(result.url.clone()) {
            result.rank = deduped.len() + 1;
            deduped.push(result);
        }
        if deduped.len() >= top_k {
            break;
        }
    }
    deduped
}

fn normalize_duckduckgo_url(raw_url: &str) -> Option<String> {
    let raw_url = raw_url.trim();
    if raw_url.is_empty() {
        return None;
    }
    if raw_url.starts_with("//duckduckgo.com/l/?")
        || raw_url.starts_with("https://duckduckgo.com/l/?")
        || raw_url.starts_with("http://duckduckgo.com/l/?")
        || raw_url.starts_with("/l/?")
    {
        let full = if raw_url.starts_with("//") {
            format!("https:{raw_url}")
        } else if raw_url.starts_with('/') {
            format!("https://duckduckgo.com{raw_url}")
        } else {
            raw_url.to_owned()
        };
        let parsed = Url::parse(&full).ok()?;
        return parsed
            .query_pairs()
            .find(|(key, _)| key == "uddg")
            .and_then(|(_, value)| canonicalize_http_url(&value));
    }
    canonicalize_http_url(raw_url)
}

pub fn canonicalize_http_url(raw_url: &str) -> Option<String> {
    let raw_url = raw_url.trim();
    if raw_url.is_empty() || raw_url.starts_with("//") {
        return None;
    }
    let mut parsed = Url::parse(raw_url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    if parsed
        .host_str()
        .is_some_and(|host| host.contains("duckduckgo.com"))
    {
        return None;
    }
    parsed.set_fragment(None);
    let tracking_keys = [
        "utm_source",
        "utm_medium",
        "utm_campaign",
        "utm_term",
        "utm_content",
        "utm_id",
        "utm_name",
        "fbclid",
        "gclid",
        "msclkid",
        "yclid",
        "igshid",
        "mc_cid",
        "mc_eid",
    ];
    let kept_pairs = parsed
        .query_pairs()
        .filter(|(key, _)| {
            let key = key.to_ascii_lowercase();
            !tracking_keys.contains(&key.as_str())
        })
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect::<Vec<_>>();
    parsed.set_query(None);
    if !kept_pairs.is_empty() {
        parsed.query_pairs_mut().extend_pairs(kept_pairs);
    }
    Some(parsed.to_string())
}
