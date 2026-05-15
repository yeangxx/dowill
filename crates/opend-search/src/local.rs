use std::collections::{BTreeSet, VecDeque};

use async_trait::async_trait;
use chrono::Utc;
use regex::Regex;
use url::Url;

use crate::{
    client::{FetchRequest, WebClient},
    config::{SearchProviderConfig, SearchRuntimeConfig},
    engine::{
        ProviderCandidate, ProviderCapabilities, ProviderSearchRequest, ProviderSearchResult,
        SearchProvider, WebErrorKind, WebFailure,
    },
    parse::{clean_text, parse_page, truncate, WebPage},
    score::{rank_links, score_page, task_keywords},
    search::canonicalize_http_url,
    url_policy::allowed_by_domains,
};

const MAX_LOCAL_SEEDS: usize = 12;
const MAX_SITEMAP_URLS: usize = 60;
const MAX_LINKS_PER_PAGE: usize = 20;
const LOCAL_DISCOVERY_MAX_BYTES: usize = 512 * 1024;

#[derive(Clone, Debug)]
pub struct LocalDiscoveryProvider {
    config: SearchRuntimeConfig,
    provider: SearchProviderConfig,
}

impl LocalDiscoveryProvider {
    pub fn new(config: SearchRuntimeConfig, provider: SearchProviderConfig) -> Self {
        Self { config, provider }
    }
}

#[async_trait]
impl SearchProvider for LocalDiscoveryProvider {
    fn id(&self) -> &'static str {
        "local_discover"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            freshness: true,
            language: false,
            region: false,
            site_filter: true,
        }
    }

    async fn search(&self, request: ProviderSearchRequest) -> ProviderSearchResult {
        let seeds = seed_urls(&request.query, self.provider.base_url.as_deref());
        if seeds.is_empty() {
            return ProviderSearchResult {
                candidates: Vec::new(),
                failure: None,
            };
        }

        let mut client = match WebClient::new(self.config.clone()) {
            Ok(client) => client,
            Err(error) => {
                return ProviderSearchResult {
                    candidates: Vec::new(),
                    failure: Some(WebFailure::provider(
                        self.id(),
                        WebErrorKind::ProviderHttpError,
                        error,
                    )),
                };
            }
        };

        let seed_hosts = seeds
            .iter()
            .filter_map(|seed| Url::parse(seed).ok())
            .filter_map(|url| url.host_str().map(str::to_ascii_lowercase))
            .collect::<BTreeSet<_>>();
        let mut indexed = Vec::new();
        let mut queued = VecDeque::from(seeds);
        let mut seen_fetches = BTreeSet::new();
        let mut first_failure = None;

        while let Some(url) = queued.pop_front() {
            if seen_fetches.len() >= MAX_LOCAL_SEEDS {
                break;
            }
            let Some(canonical) = canonicalize_http_url(&url) else {
                continue;
            };
            if !seen_fetches.insert(canonical.clone()) {
                continue;
            }
            if !allowed_for_local_discovery(
                &canonical,
                &request.query.must_open_domains,
                &seed_hosts,
            ) || blocked_by_domains(&canonical, &request.query.avoid_domains)
            {
                continue;
            }

            let timeout = request.timeout.min(self.config.max_fetch_time);
            match client
                .fetch(FetchRequest {
                    url: canonical.clone(),
                    timeout,
                    max_bytes: LOCAL_DISCOVERY_MAX_BYTES,
                })
                .await
            {
                Ok(response)
                    if looks_like_sitemap(
                        &response.final_url,
                        response.content_type.as_deref(),
                        &response.body,
                    ) =>
                {
                    for sitemap_url in sitemap_urls(&response.body).into_iter().filter(|url| {
                        allowed_for_local_discovery(
                            url,
                            &request.query.must_open_domains,
                            &seed_hosts,
                        ) && !blocked_by_domains(url, &request.query.avoid_domains)
                    }) {
                        indexed.push(LocalIndexedCandidate::from_sitemap_url(
                            sitemap_url,
                            &request.query.query,
                            self.provider.weight,
                        ));
                    }
                }
                Ok(response) if looks_like_robots(&response.final_url) => {
                    for sitemap_url in robots_sitemap_urls(&response.body) {
                        if allowed_for_local_discovery(
                            &sitemap_url,
                            &request.query.must_open_domains,
                            &seed_hosts,
                        ) && !blocked_by_domains(&sitemap_url, &request.query.avoid_domains)
                        {
                            queued.push_back(sitemap_url);
                        }
                    }
                }
                Ok(response) => {
                    let page = parse_page(&response, Utc::now().to_rfc3339());
                    indexed.push(LocalIndexedCandidate::from_page(
                        &page,
                        &request.query.query,
                        self.provider.weight,
                    ));
                    for link in rank_links(&page, &request.query.query, MAX_LINKS_PER_PAGE) {
                        if allowed_for_local_discovery(
                            &link.url,
                            &request.query.must_open_domains,
                            &seed_hosts,
                        ) && !blocked_by_domains(&link.url, &request.query.avoid_domains)
                        {
                            indexed.push(LocalIndexedCandidate {
                                title: clean_text(&link.anchor),
                                score: self.provider.weight * 10.0
                                    + link.score
                                    + url_intent_score(&link.url, &request.query.query),
                                url: link.url,
                                snippet: link.reasons.join("; "),
                            });
                        }
                    }
                }
                Err(error) => {
                    if first_failure.is_none() {
                        first_failure = Some(WebFailure::provider(
                            self.id(),
                            classify_local_discovery_error(&error),
                            error,
                        ));
                    }
                }
            }
        }

        let candidates = ranked_candidates(indexed, request.top_k, self.id());
        ProviderSearchResult {
            failure: if candidates.is_empty() {
                first_failure
            } else {
                None
            },
            candidates,
        }
    }
}

#[derive(Clone, Debug)]
struct LocalIndexedCandidate {
    title: String,
    url: String,
    snippet: String,
    score: f64,
}

impl LocalIndexedCandidate {
    fn from_page(page: &WebPage, query: &str, weight: f64) -> Self {
        let (page_score, reasons) = score_page(page, query);
        Self {
            title: page
                .title
                .clone()
                .or_else(|| title_from_url(&page.final_url))
                .unwrap_or_else(|| page.final_url.clone()),
            url: page.final_url.clone(),
            snippet: best_snippet(page, query)
                .or_else(|| non_empty(reasons.join("; ")))
                .unwrap_or_default(),
            score: weight * 6.0 + page_score + url_intent_score(&page.final_url, query),
        }
    }

    fn from_sitemap_url(url: String, query: &str, weight: f64) -> Self {
        Self {
            title: title_from_url(&url).unwrap_or_else(|| url.clone()),
            snippet: "Discovered from local sitemap crawl".to_owned(),
            score: weight * 5.0 + url_intent_score(&url, query),
            url,
        }
    }
}

fn seed_urls(query: &crate::engine::SearchQuerySpec, configured_seed: Option<&str>) -> Vec<String> {
    let mut seeds = Vec::new();
    let mut explicit_seed = false;
    if let Some(seed) = configured_seed {
        add_seed(&mut seeds, seed);
        explicit_seed = true;
    }
    for domain in &query.must_open_domains {
        add_domain_seed(&mut seeds, domain);
        explicit_seed = true;
    }
    for url in extract_urls(&query.query) {
        add_seed(&mut seeds, &url);
        explicit_seed = true;
    }
    if !explicit_seed {
        for seed in known_official_seeds(&query.query) {
            add_seed(&mut seeds, seed);
        }
    }
    dedupe_preserve_order(seeds)
        .into_iter()
        .take(MAX_LOCAL_SEEDS)
        .collect()
}

fn add_seed(seeds: &mut Vec<String>, raw: &str) {
    let Some(canonical) = canonicalize_http_url(raw) else {
        return;
    };
    seeds.push(canonical.clone());
    if let Some(origin) = origin_of(&canonical) {
        seeds.push(format!("{origin}/sitemap.xml"));
        seeds.push(format!("{origin}/robots.txt"));
    }
}

fn add_domain_seed(seeds: &mut Vec<String>, raw: &str) {
    let value = raw.trim().trim_start_matches("*.").trim_end_matches('/');
    if value.is_empty() {
        return;
    }
    if value.starts_with("http://") || value.starts_with("https://") {
        add_seed(seeds, value);
    } else {
        add_seed(seeds, &format!("https://{value}/"));
    }
}

fn extract_urls(text: &str) -> Vec<String> {
    let Ok(regex) = Regex::new(r#"https?://[^\s<>"')\]]+"#) else {
        return Vec::new();
    };
    regex
        .find_iter(text)
        .map(|match_| match_.as_str().trim_end_matches(['.', ',', ';']).to_owned())
        .collect()
}

fn known_official_seeds(query: &str) -> Vec<&'static str> {
    let lower = query.to_ascii_lowercase();
    let mut seeds = Vec::new();
    if lower.contains("z.ai")
        || lower.contains("zhipu")
        || lower.contains("bigmodel")
        || lower.contains("glm")
        || query.contains("智谱")
        || query.contains("智普")
    {
        seeds.extend([
            "https://docs.z.ai/devpack/overview",
            "https://docs.z.ai/devpack/usage-policy",
            "https://docs.z.ai/devpack/transition",
            "https://docs.z.ai/",
            "https://z.ai/",
            "https://bigmodel.cn/",
            "https://docs.bigmodel.cn/",
        ]);
    }
    if lower.contains("github") {
        seeds.push("https://github.com/");
    }
    if lower.contains("npm") || lower.contains("javascript package") {
        seeds.push("https://www.npmjs.com/");
    }
    if lower.contains("pypi") || lower.contains("python package") {
        seeds.push("https://pypi.org/");
    }
    seeds
}

fn sitemap_urls(body: &str) -> Vec<String> {
    let Ok(regex) = Regex::new(r"(?is)<loc>\s*([^<]+?)\s*</loc>") else {
        return Vec::new();
    };
    regex
        .captures_iter(body)
        .filter_map(|captures| captures.get(1).map(|value| html_unescape(value.as_str())))
        .filter_map(|url| canonicalize_http_url(&url))
        .take(MAX_SITEMAP_URLS)
        .collect()
}

fn robots_sitemap_urls(body: &str) -> Vec<String> {
    body.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case("sitemap")
                .then(|| value.trim().to_owned())
        })
        .filter_map(|url| canonicalize_http_url(&url))
        .take(MAX_SITEMAP_URLS)
        .collect()
}

fn ranked_candidates(
    indexed: Vec<LocalIndexedCandidate>,
    top_k: usize,
    provider_id: &str,
) -> Vec<ProviderCandidate> {
    let mut deduped = std::collections::BTreeMap::<String, LocalIndexedCandidate>::new();
    for candidate in indexed {
        let Some(canonical) = canonicalize_http_url(&candidate.url) else {
            continue;
        };
        if is_low_value_url(&canonical) {
            continue;
        }
        match deduped.get(&canonical) {
            Some(existing) if existing.score >= candidate.score => {}
            _ => {
                deduped.insert(canonical, candidate);
            }
        }
    }
    let mut ranked = deduped.into_values().collect::<Vec<_>>();
    ranked.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.url.cmp(&right.url))
    });
    ranked
        .into_iter()
        .take(top_k)
        .enumerate()
        .map(|(index, candidate)| ProviderCandidate {
            title: if candidate.title.trim().is_empty() {
                title_from_url(&candidate.url).unwrap_or_else(|| candidate.url.clone())
            } else {
                candidate.title
            },
            url: candidate.url,
            snippet: truncate(candidate.snippet, 500),
            rank: index + 1,
            provider_id: provider_id.to_owned(),
            provider_weight: 1.0 + candidate.score / 20.0,
        })
        .collect()
}

fn allowed_for_local_discovery(
    url: &str,
    allowed_domains: &[String],
    seed_hosts: &BTreeSet<String>,
) -> bool {
    if !allowed_domains.is_empty() {
        return allowed_by_domains(url, allowed_domains);
    }
    let Some(host) = Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
    else {
        return false;
    };
    seed_hosts
        .iter()
        .any(|seed| host == *seed || host.ends_with(&format!(".{seed}")))
}

fn blocked_by_domains(url: &str, blocked_domains: &[String]) -> bool {
    !blocked_domains.is_empty() && allowed_by_domains(url, blocked_domains)
}

fn best_snippet(page: &WebPage, query: &str) -> Option<String> {
    let keywords = task_keywords(query);
    let mut candidates = Vec::new();
    candidates.extend(page.tables.iter().map(String::as_str));
    candidates.extend(page.headings.iter().map(String::as_str));
    candidates.extend(page.text.split(['.', '\n']).map(str::trim));
    candidates
        .into_iter()
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .max_by_key(|text| {
            let lower = text.to_ascii_lowercase();
            keywords
                .iter()
                .filter(|keyword| lower.contains(keyword.as_str()))
                .count()
        })
        .map(|text| truncate(text, 500))
}

fn url_intent_score(url: &str, query: &str) -> f64 {
    let lower_url = url.to_ascii_lowercase();
    let lower_query = query.to_ascii_lowercase();
    let mut score = 0.0;
    for (needle, boost) in [
        ("pricing", 8.0),
        ("price", 6.0),
        ("billing", 6.0),
        ("plans", 4.0),
        ("plan", 3.0),
        ("docs", 2.0),
        ("devpack", 3.0),
        ("usage", 2.0),
        ("transition", 1.5),
        ("api", 1.5),
    ] {
        if lower_query.contains(needle) && lower_url.contains(needle) {
            score += boost;
        }
    }
    for keyword in task_keywords(query) {
        if lower_url.contains(&keyword) {
            score += 1.5;
        }
    }
    score
}

fn looks_like_sitemap(url: &str, content_type: Option<&str>, body: &str) -> bool {
    url.to_ascii_lowercase().contains("sitemap")
        || content_type
            .unwrap_or_default()
            .to_ascii_lowercase()
            .contains("xml")
        || body.contains("<urlset")
        || body.contains("<sitemapindex")
}

fn looks_like_robots(url: &str) -> bool {
    url.to_ascii_lowercase().ends_with("/robots.txt")
}

fn is_low_value_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".gif")
        || lower.ends_with(".svg")
        || lower.ends_with(".ico")
        || lower.ends_with(".css")
        || lower.ends_with(".js")
        || lower.ends_with(".woff")
        || lower.ends_with(".woff2")
}

fn origin_of(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    let port = parsed
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    Some(format!("{}://{}{}", parsed.scheme(), host, port))
}

fn title_from_url(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let last = parsed
        .path_segments()
        .and_then(|mut segments| segments.rfind(|segment| !segment.is_empty()))
        .unwrap_or_else(|| parsed.host_str().unwrap_or_default());
    let title = clean_text(&last.replace(['-', '_'], " "));
    non_empty(title)
}

fn non_empty(value: String) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.trim().to_owned())
}

fn html_unescape(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

fn dedupe_preserve_order(values: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    values
        .into_iter()
        .filter(|value| seen.insert(value.clone()))
        .collect()
}

fn classify_local_discovery_error(error: &str) -> WebErrorKind {
    let lower = error.to_ascii_lowercase();
    if lower.contains("timed out") || lower.contains("timeout") {
        WebErrorKind::ProviderTimeout
    } else if lower.contains("private network") {
        WebErrorKind::PrivateNetworkBlocked
    } else {
        WebErrorKind::ProviderHttpError
    }
}
