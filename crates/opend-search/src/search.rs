use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
    Engine as _,
};
use scraper::{ElementRef, Html, Selector};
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

#[derive(Clone, Copy, Debug)]
pub struct BingHtmlSearchOptions<'a> {
    pub site: Option<&'a str>,
    pub language: Option<&'a str>,
    pub region: Option<&'a str>,
    pub top_k: usize,
    pub timeout: std::time::Duration,
    pub max_bytes: usize,
}

pub async fn search_web(
    client: &mut WebClient,
    query: &str,
    site: Option<&str>,
    top_k: usize,
    timeout: std::time::Duration,
    max_bytes: usize,
) -> Result<Vec<SerpSearchResult>, String> {
    search_web_with_endpoint(
        client,
        "https://duckduckgo.com/html/",
        query,
        site,
        top_k,
        timeout,
        max_bytes,
    )
    .await
}

pub async fn search_web_with_endpoint(
    client: &mut WebClient,
    endpoint: &str,
    query: &str,
    site: Option<&str>,
    top_k: usize,
    timeout: std::time::Duration,
    max_bytes: usize,
) -> Result<Vec<SerpSearchResult>, String> {
    let body = fetch_serp_html(
        client,
        endpoint,
        query,
        site,
        SerpLocale::default(),
        timeout,
        max_bytes,
    )
    .await?;
    Ok(parse_duckduckgo_html(&body, top_k))
}

pub async fn search_bing_html_with_endpoint(
    client: &mut WebClient,
    endpoint: &str,
    query: &str,
    options: BingHtmlSearchOptions<'_>,
) -> Result<Vec<SerpSearchResult>, String> {
    let body = fetch_serp_html(
        client,
        endpoint,
        query,
        options.site,
        SerpLocale {
            language: options.language,
            region: options.region,
        },
        options.timeout,
        options.max_bytes,
    )
    .await?;
    Ok(parse_bing_html(&body, options.top_k))
}

#[derive(Clone, Copy, Debug, Default)]
struct SerpLocale<'a> {
    language: Option<&'a str>,
    region: Option<&'a str>,
}

async fn fetch_serp_html(
    client: &mut WebClient,
    endpoint: &str,
    query: &str,
    site: Option<&str>,
    locale: SerpLocale<'_>,
    timeout: std::time::Duration,
    max_bytes: usize,
) -> Result<String, String> {
    let query = match site {
        Some(site) if !site.trim().is_empty() => format!("site:{} {}", site.trim(), query),
        _ => query.to_owned(),
    };
    let mut url = Url::parse(endpoint).map_err(|error| format!("invalid url: {error}"))?;
    url.query_pairs_mut().append_pair("q", &query);
    apply_serp_locale_params(&mut url, locale);
    let response = client
        .fetch(FetchRequest {
            url: url.to_string(),
            timeout,
            max_bytes,
        })
        .await?;
    Ok(response.body)
}

fn apply_serp_locale_params(url: &mut Url, locale: SerpLocale<'_>) {
    if !is_bing_host(url) {
        return;
    }
    let existing = url
        .query_pairs()
        .map(|(key, _)| key.into_owned())
        .collect::<std::collections::BTreeSet<_>>();
    let mut query = url.query_pairs_mut();
    if !existing.contains("setlang") {
        if let Some(language) = bing_setlang(locale.language) {
            query.append_pair("setlang", &language);
        }
    }
    if !existing.contains("mkt") {
        if let Some(market) = bing_market(locale.language, locale.region) {
            query.append_pair("mkt", &market);
        }
    }
}

fn bing_setlang(language: Option<&str>) -> Option<String> {
    let language = normalized_locale_token(language)?;
    match language.as_str() {
        "zh" | "zh-cn" | "cn" => Some("zh-CN".to_owned()),
        "zh-tw" | "tw" => Some("zh-TW".to_owned()),
        "en" | "en-us" | "us" => Some("en-US".to_owned()),
        other => Some(other.to_owned()),
    }
}

fn bing_market(language: Option<&str>, region: Option<&str>) -> Option<String> {
    let language = normalized_locale_token(language);
    let region = normalized_locale_token(region);
    match (
        language.as_deref().unwrap_or_default(),
        region.as_deref().unwrap_or_default(),
    ) {
        ("zh" | "zh-cn" | "cn", _) | (_, "cn") => Some("zh-CN".to_owned()),
        ("zh-tw" | "tw", _) | (_, "tw") => Some("zh-TW".to_owned()),
        ("en" | "en-us" | "us", _) | (_, "us") => Some("en-US".to_owned()),
        (language, region) if !language.is_empty() && region.len() == 2 => {
            Some(format!("{}-{}", language, region.to_ascii_uppercase()))
        }
        (language, _) if !language.is_empty() => Some(language.to_owned()),
        _ => None,
    }
}

fn normalized_locale_token(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("auto"))
        .map(|value| value.replace('_', "-").to_ascii_lowercase())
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

pub fn parse_bing_html(html: &str, top_k: usize) -> Vec<SerpSearchResult> {
    let document = Html::parse_document(html);
    let result_selector = Selector::parse(".b_algo").ok();
    let link_selector = Selector::parse("h2 a[href], a[href]").ok();
    let snippet_selectors = [
        ".b_caption p",
        ".b_snippet",
        ".b_lineclamp2",
        ".b_lineclamp3",
        "p",
    ];
    let mut results = Vec::new();

    if let (Some(result_selector), Some(link_selector)) = (result_selector, link_selector) {
        for item in document.select(&result_selector) {
            if results.len() >= top_k {
                break;
            }
            let Some((url, title)) = item.select(&link_selector).find_map(|link| {
                let raw_url = link.value().attr("href")?;
                let url = normalize_bing_url(raw_url)?;
                let title = clean_text(&link.text().collect::<Vec<_>>().join(" "));
                if title.is_empty() {
                    None
                } else {
                    Some((url, title))
                }
            }) else {
                continue;
            };
            let snippet = first_text_by_selectors(item, &snippet_selectors);
            results.push(SerpSearchResult {
                title,
                url,
                snippet,
                rank: results.len() + 1,
            });
        }
    }

    if results.is_empty() {
        parse_bing_fallback_links(&document, top_k)
    } else {
        dedupe_results(results, top_k)
    }
}

fn first_text_by_selectors(item: ElementRef<'_>, selectors: &[&str]) -> String {
    for selector in selectors {
        let Ok(selector) = Selector::parse(selector) else {
            continue;
        };
        let Some(node) = item.select(&selector).next() else {
            continue;
        };
        let text = clean_text(&node.text().collect::<Vec<_>>().join(" "));
        if !text.is_empty() {
            return text;
        }
    }
    String::new()
}

fn parse_bing_fallback_links(document: &Html, top_k: usize) -> Vec<SerpSearchResult> {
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
        let Some(url) = normalize_bing_url(raw_url) else {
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

fn normalize_bing_url(raw_url: &str) -> Option<String> {
    let raw_url = raw_url.trim();
    if raw_url.is_empty() {
        return None;
    }
    let full = if raw_url.starts_with("//") {
        format!("https:{raw_url}")
    } else if raw_url.starts_with('/') {
        format!("https://www.bing.com{raw_url}")
    } else {
        raw_url.to_owned()
    };
    let parsed = Url::parse(&full).ok()?;
    if is_bing_host(&parsed) {
        if let Some(target) = parsed
            .query_pairs()
            .find(|(key, _)| matches!(key.as_ref(), "u" | "url"))
            .and_then(|(_, value)| decode_bing_target(&value))
        {
            return Some(target);
        }
        return None;
    }
    canonicalize_http_url(&full)
}

fn decode_bing_target(value: &str) -> Option<String> {
    if let Some(canonical) = canonicalize_http_url(value) {
        return Some(canonical);
    }
    let mut candidates = vec![value];
    if let Some(stripped) = value
        .strip_prefix("a1")
        .or_else(|| value.strip_prefix("a2"))
    {
        candidates.push(stripped);
    }
    for candidate in candidates {
        for engine in [URL_SAFE_NO_PAD, URL_SAFE, STANDARD_NO_PAD, STANDARD] {
            let Ok(bytes) = engine.decode(candidate) else {
                continue;
            };
            let Ok(decoded) = String::from_utf8(bytes) else {
                continue;
            };
            if let Some(canonical) = canonicalize_http_url(&decoded) {
                return Some(canonical);
            }
        }
    }
    None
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
    if is_non_citable_search_provider_url(&parsed) {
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

fn is_non_citable_search_provider_url(parsed: &Url) -> bool {
    if parsed
        .host_str()
        .is_some_and(|host| host.contains("duckduckgo.com"))
    {
        return true;
    }
    if is_bing_host(parsed) {
        let path = parsed.path().to_ascii_lowercase();
        return matches!(path.as_str(), "" | "/" | "/search")
            || path.starts_with("/ck/")
            || path.starts_with("/aclick")
            || path.starts_with("/images/search")
            || path.starts_with("/videos/search");
    }
    false
}

fn is_bing_host(parsed: &Url) -> bool {
    parsed.host_str().is_some_and(|host| {
        let host = host.to_ascii_lowercase();
        host == "bing.com" || host.ends_with(".bing.com")
    })
}
