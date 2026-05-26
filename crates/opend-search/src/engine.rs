use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::Utc;
use futures_util::future::join_all;
use reqwest::header;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::time;
use url::Url;

use crate::{
    client::{FetchRequest, WebClient},
    config::{provider_general_search_capable, SearchProviderConfig, SearchRuntimeConfig},
    local::LocalDiscoveryProvider,
    parse::{parse_page, truncate, WebPage},
    score::{score_page, task_keywords},
    search::{canonicalize_http_url, SerpSearchResult},
    types::{ProjectCandidate, SearchMode, SearchRequest, SearchResult},
};

const DEFAULT_MAX_QUERIES: usize = 3;
const DEFAULT_MAX_EVIDENCE_PER_SOURCE: usize = 3;
const DEFAULT_MAX_EVIDENCE_CHARS: usize = 500;
const HARD_MAX_SOURCES: usize = 10;
const HARD_MAX_PAGES: usize = 20;
const BRAVE_DEFAULT_ENDPOINT: &str = "https://api.search.brave.com/res/v1/web/search";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebErrorKind {
    InvalidInput,
    InvalidUrl,
    UnsupportedUrlScheme,
    NetworkPolicyBlocked,
    PrivateNetworkBlocked,
    DeadLink,
    ProviderDisabled,
    ProviderAuthMissing,
    ProviderAuthFailed,
    ProviderRateLimited,
    ProviderTimeout,
    ProviderUnhealthy,
    ProviderHttpError,
    ProviderParseFailed,
    FetchTimeout,
    FetchHttpError,
    FetchTooLarge,
    FetchBlocked,
    FetchUnsupportedContent,
    ExtractEmpty,
    SchemaValidationFailed,
    RequiredFieldMissing,
    ApiPackIncomplete,
    JsRenderRequired,
    BrowserFallbackUnavailable,
    BrowserFetchTimeout,
    CacheStale,
    FreshnessUnverified,
    SourceOpenRequired,
    BudgetExhausted,
    NoGeneralProviderConfigured,
    AllProvidersFailed,
    PartialSuccess,
    VerificationConflict,
}

impl WebErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidInput => "invalid_input",
            Self::InvalidUrl => "invalid_url",
            Self::UnsupportedUrlScheme => "unsupported_url_scheme",
            Self::NetworkPolicyBlocked => "network_policy_blocked",
            Self::PrivateNetworkBlocked => "private_network_blocked",
            Self::DeadLink => "dead_link",
            Self::ProviderDisabled => "provider_disabled",
            Self::ProviderAuthMissing => "provider_auth_missing",
            Self::ProviderAuthFailed => "provider_auth_failed",
            Self::ProviderRateLimited => "provider_rate_limited",
            Self::ProviderTimeout => "provider_timeout",
            Self::ProviderUnhealthy => "provider_unhealthy",
            Self::ProviderHttpError => "provider_http_error",
            Self::ProviderParseFailed => "provider_parse_failed",
            Self::FetchTimeout => "fetch_timeout",
            Self::FetchHttpError => "fetch_http_error",
            Self::FetchTooLarge => "fetch_too_large",
            Self::FetchBlocked => "fetch_blocked",
            Self::FetchUnsupportedContent => "fetch_unsupported_content",
            Self::ExtractEmpty => "extract_empty",
            Self::SchemaValidationFailed => "schema_validation_failed",
            Self::RequiredFieldMissing => "required_field_missing",
            Self::ApiPackIncomplete => "api_pack_incomplete",
            Self::JsRenderRequired => "js_render_required",
            Self::BrowserFallbackUnavailable => "browser_fallback_unavailable",
            Self::BrowserFetchTimeout => "browser_fetch_timeout",
            Self::CacheStale => "cache_stale",
            Self::FreshnessUnverified => "freshness_unverified",
            Self::SourceOpenRequired => "source_open_required",
            Self::BudgetExhausted => "budget_exhausted",
            Self::NoGeneralProviderConfigured => "no_general_provider_configured",
            Self::AllProvidersFailed => "all_providers_failed",
            Self::PartialSuccess => "partial_success",
            Self::VerificationConflict => "verification_conflict",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebFailure {
    pub error_kind: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl WebFailure {
    pub fn new(kind: WebErrorKind, message: impl Into<String>) -> Self {
        Self {
            error_kind: kind.as_str().to_owned(),
            message: message.into(),
            provider_id: None,
            url: None,
        }
    }

    pub fn provider(
        provider_id: impl Into<String>,
        kind: WebErrorKind,
        message: impl Into<String>,
    ) -> Self {
        Self {
            error_kind: kind.as_str().to_owned(),
            message: message.into(),
            provider_id: Some(provider_id.into()),
            url: None,
        }
    }

    pub fn url(url: impl Into<String>, kind: WebErrorKind, message: impl Into<String>) -> Self {
        Self {
            error_kind: kind.as_str().to_owned(),
            message: message.into(),
            provider_id: None,
            url: Some(url.into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchQuerySpec {
    pub query: String,
    pub intent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freshness: Option<String>,
    #[serde(default)]
    pub must_open_domains: Vec<String>,
    #[serde(default)]
    pub avoid_domains: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WebResearchRequest {
    pub task: String,
    pub query: Option<String>,
    pub mode: SearchMode,
    pub language: Option<String>,
    pub region: Option<String>,
    pub freshness: Option<String>,
    pub allowed_domains: Vec<String>,
    pub blocked_domains: Vec<String>,
    pub max_sources: usize,
    pub max_pages: usize,
    pub search_depth: String,
    pub include_raw_content: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebResearchResult {
    pub task: String,
    pub query_plan: Vec<SearchQuerySpec>,
    pub sources: Vec<ResearchSourceRecord>,
    pub facts: Vec<EvidenceRecord>,
    pub open_questions: Vec<String>,
    pub failures: Vec<WebFailure>,
    pub limits: ResearchLimits,
    pub telemetry: WebSearchTelemetry,
    #[serde(default)]
    pub project_candidates: Vec<ProjectCandidate>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResearchLimits {
    pub max_sources: usize,
    pub max_pages: usize,
    pub max_evidence_per_source: usize,
    pub max_evidence_chars: usize,
    pub include_raw_content: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceTrust {
    TrustedLocalFile,
    #[default]
    UntrustedWebSource,
    UserAttachment,
    GeneratedArtifact,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceFetchStatus {
    #[default]
    CandidateOnly,
    Fetched,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceState {
    #[default]
    CandidateOnly,
    Fetched,
    BrowserFetched,
    ArtifactRef,
    Failed,
    Stale,
}

impl SourceState {
    pub fn can_cite_as_fact(self) -> bool {
        matches!(
            self,
            Self::Fetched | Self::BrowserFetched | Self::ArtifactRef
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResearchSourceRecord {
    pub source_id: String,
    pub url: String,
    pub canonical_url: String,
    pub title: Option<String>,
    pub provider_ids: Vec<String>,
    pub source_type: String,
    #[serde(default)]
    pub trust: SourceTrust,
    #[serde(default)]
    pub fetch_status: SourceFetchStatus,
    #[serde(default)]
    pub source_state: SourceState,
    #[serde(default)]
    pub needs_verification: bool,
    pub fetched_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieved_at: Option<String>,
    pub published_at: Option<String>,
    pub score: f64,
    pub signals: Vec<String>,
    pub evidence: Vec<EvidenceRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_content: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvidenceRecord {
    pub evidence_id: String,
    pub source_id: String,
    pub kind: String,
    pub text: String,
    pub section: Option<String>,
    pub locator: EvidenceLocator,
    pub confidence: f64,
    pub char_range: Option<[usize; 2]>,
    pub needs_verification: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvidenceLocator {
    pub kind: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProviderAttempt {
    pub provider_id: String,
    pub query: String,
    pub capabilities: ProviderCapabilities,
    pub latency_ms: u128,
    pub returned: usize,
    pub success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebSearchTelemetry {
    pub provider_attempts: Vec<ProviderAttempt>,
    pub query_count: usize,
    pub returned_candidates: usize,
    pub deduped_candidates: usize,
    pub opened_pages: usize,
    pub skipped_urls: usize,
    pub cache_hits: usize,
    pub cache_misses: usize,
    pub fallback_used: Vec<String>,
    pub total_elapsed_ms: u128,
    pub stop_reason: String,
    pub estimated_output_chars: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProviderSearchRequest {
    pub query: SearchQuerySpec,
    pub top_k: usize,
    pub timeout: Duration,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProviderCandidate {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub rank: usize,
    pub provider_id: String,
    pub provider_weight: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProviderSearchResult {
    pub candidates: Vec<ProviderCandidate>,
    pub failure: Option<WebFailure>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProviderHealthStatus {
    pub checked: bool,
    pub healthy: bool,
    pub diagnosis: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u128>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCapabilities {
    pub freshness: bool,
    pub language: bool,
    pub region: bool,
    pub site_filter: bool,
}

#[async_trait]
pub trait SearchProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn capabilities(&self) -> ProviderCapabilities;
    async fn search(&self, request: ProviderSearchRequest) -> ProviderSearchResult;
}

#[derive(Clone, Debug)]
pub struct WebSearchEngine {
    config: SearchRuntimeConfig,
}

impl WebSearchEngine {
    pub fn new(config: SearchRuntimeConfig) -> Self {
        Self { config }
    }

    pub async fn research(&self, mut request: WebResearchRequest) -> WebResearchResult {
        let started = Instant::now();
        request.max_sources = request.max_sources.clamp(1, HARD_MAX_SOURCES);
        request.max_pages = request.max_pages.clamp(1, HARD_MAX_PAGES);

        let mut failures = Vec::new();
        if !self.config.enabled {
            failures.push(WebFailure::new(
                WebErrorKind::ProviderDisabled,
                "web search is disabled by configuration",
            ));
            return empty_result(request, failures, started, "web disabled");
        }

        let query_plan = plan_queries(&self.config, &request);
        if query_plan.is_empty() {
            failures.push(WebFailure::new(
                WebErrorKind::InvalidInput,
                "task or query is required",
            ));
            return empty_result(request, failures, started, "invalid input");
        }

        let mut telemetry = WebSearchTelemetry {
            provider_attempts: Vec::new(),
            query_count: query_plan.len(),
            returned_candidates: 0,
            deduped_candidates: 0,
            opened_pages: 0,
            skipped_urls: 0,
            cache_hits: 0,
            cache_misses: 0,
            fallback_used: Vec::new(),
            total_elapsed_ms: 0,
            stop_reason: "completed".to_owned(),
            estimated_output_chars: 0,
        };
        let providers = self.providers();
        if providers.is_empty() {
            failures.push(WebFailure::new(
                WebErrorKind::NoGeneralProviderConfigured,
                "no general web search provider is configured; use local index search, direct URL open, bounded site crawl, or enable a self-hosted metasearch provider",
            ));
            return empty_result(request, failures, started, "no_general_provider_configured");
        }
        let has_general_provider = providers.iter().any(|provider| {
            self.config
                .providers
                .get(provider.id())
                .is_some_and(|config| provider_general_search_capable(provider.id(), config))
        });

        let mut provider_candidates = Vec::new();
        let mut unhealthy_providers = BTreeSet::new();
        for query in &query_plan {
            if started.elapsed() >= self.config.max_total_time {
                failures.push(WebFailure::new(
                    WebErrorKind::BudgetExhausted,
                    "web research total time budget exhausted during provider fanout",
                ));
                telemetry.stop_reason = "total_time_budget_exhausted".to_owned();
                break;
            }
            let top_k = request.max_pages.max(request.max_sources);
            let active_providers = providers
                .iter()
                .filter(|provider| !unhealthy_providers.contains(provider.id()))
                .collect::<Vec<_>>();
            if active_providers.is_empty() {
                telemetry.stop_reason = "all_providers_unhealthy".to_owned();
                break;
            }
            let outcomes = join_all(active_providers.into_iter().map(|provider| {
                let query = query.clone();
                let timeout = provider_timeout(&self.config, provider.id());
                async move {
                    let provider_started = Instant::now();
                    let provider_id = provider.id().to_owned();
                    let capabilities = provider.capabilities();
                    let result = provider
                        .search(ProviderSearchRequest {
                            query: query.clone(),
                            top_k,
                            timeout,
                        })
                        .await;
                    (
                        provider_id,
                        query.query,
                        capabilities,
                        provider_started.elapsed(),
                        result,
                    )
                }
            }))
            .await;
            for (provider_id, query, capabilities, elapsed, result) in outcomes {
                let returned = result.candidates.len();
                telemetry.provider_attempts.push(ProviderAttempt {
                    provider_id: provider_id.clone(),
                    query,
                    capabilities,
                    latency_ms: elapsed.as_millis(),
                    returned,
                    success: result.failure.is_none(),
                    error_kind: result
                        .failure
                        .as_ref()
                        .map(|failure| failure.error_kind.clone()),
                    message: result
                        .failure
                        .as_ref()
                        .map(|failure| failure.message.clone()),
                });
                if let Some(failure) = result.failure {
                    if should_circuit_break_provider(&failure) {
                        unhealthy_providers.insert(provider_id);
                    }
                    failures.push(failure);
                }
                provider_candidates.extend(result.candidates);
            }
        }
        telemetry.returned_candidates = provider_candidates.len();

        let candidates = merge_candidates(provider_candidates, &request);
        let candidate_count_before_relevance_filter = candidates.len();
        let relevance_filtered_candidates = candidates.clone();
        let candidates = filter_relevant_candidates(candidates, &request);
        let all_candidates_filtered_by_relevance =
            candidate_count_before_relevance_filter > 0 && candidates.is_empty();
        telemetry.deduped_candidates = candidates.len();
        if candidate_count_before_relevance_filter > candidates.len() {
            telemetry.skipped_urls += candidate_count_before_relevance_filter - candidates.len();
        }
        let mut sources = Vec::new();
        let mut page_cache = BTreeMap::new();
        let mut client = match WebClient::new(self.config.clone()) {
            Ok(client) => client,
            Err(error) => {
                failures.push(WebFailure::new(WebErrorKind::FetchHttpError, error));
                return result_from_sources(
                    request,
                    query_plan,
                    sources,
                    failures,
                    started,
                    telemetry,
                    "client_build_failed",
                );
            }
        };

        for candidate in candidates.iter().take(request.max_pages).cloned() {
            if sources.len() >= request.max_sources {
                telemetry.stop_reason = "max_sources reached".to_owned();
                break;
            }
            if started.elapsed() >= self.config.max_total_time {
                failures.push(WebFailure::new(
                    WebErrorKind::BudgetExhausted,
                    "web research total time budget exhausted during fetch",
                ));
                telemetry.stop_reason = "total_time_budget_exhausted".to_owned();
                break;
            }
            let Some(canonical_url) = canonicalize_http_url(&candidate.url) else {
                telemetry.skipped_urls += 1;
                failures.push(WebFailure::url(
                    candidate.url,
                    WebErrorKind::InvalidUrl,
                    "invalid candidate URL",
                ));
                continue;
            };
            if !allowed_by_filters(
                &canonical_url,
                &request.allowed_domains,
                &request.blocked_domains,
            ) {
                telemetry.skipped_urls += 1;
                failures.push(WebFailure::url(
                    canonical_url,
                    WebErrorKind::FetchBlocked,
                    "candidate URL blocked by domain filters",
                ));
                continue;
            }
            match fetch_page_for_research_cached(
                &mut client,
                &canonical_url,
                &self.config,
                &mut page_cache,
                &mut telemetry,
            )
            .await
            {
                Ok(page) => {
                    telemetry.opened_pages += 1;
                    if page.text.trim().is_empty()
                        && page.tables.is_empty()
                        && page.headings.is_empty()
                        && page.title.as_deref().unwrap_or_default().trim().is_empty()
                    {
                        failures.push(WebFailure::url(
                            canonical_url,
                            WebErrorKind::ExtractEmpty,
                            "fetched page did not contain extractable text",
                        ));
                        continue;
                    }
                    let js_required = page_looks_js_required(&page);
                    if js_required {
                        failures.push(WebFailure::url(
                            page.final_url.clone(),
                            WebErrorKind::JsRenderRequired,
                            js_required_failure_message(&self.config),
                        ));
                    }
                    let source_id = source_id_from_url(&page.final_url);
                    let score = source_score(&page, &candidate, &request.task);
                    let evidence = build_evidence_records(
                        &source_id,
                        &page,
                        &request.task,
                        DEFAULT_MAX_EVIDENCE_PER_SOURCE,
                        DEFAULT_MAX_EVIDENCE_CHARS,
                    );
                    sources.push(ResearchSourceRecord {
                        source_id,
                        url: page.final_url.clone(),
                        canonical_url: canonicalize_http_url(&page.final_url)
                            .unwrap_or_else(|| page.final_url.clone()),
                        title: page
                            .title
                            .clone()
                            .or_else(|| non_empty(candidate.title.clone())),
                        provider_ids: vec![candidate.provider_id],
                        source_type: source_type(&page),
                        trust: SourceTrust::UntrustedWebSource,
                        fetch_status: if js_required {
                            SourceFetchStatus::CandidateOnly
                        } else {
                            SourceFetchStatus::Fetched
                        },
                        source_state: if js_required {
                            SourceState::Failed
                        } else {
                            SourceState::Fetched
                        },
                        needs_verification: js_required,
                        fetched_at: Some(page.fetched_at.clone()),
                        retrieved_at: Some(page.fetched_at.clone()),
                        published_at: None,
                        score,
                        signals: source_signals_with_fetch_gate(&page, js_required, &self.config),
                        evidence,
                        raw_content: if request.include_raw_content {
                            Some(truncate(page.text.clone(), 4_000))
                        } else {
                            None
                        },
                    });
                }
                Err(failure) => {
                    telemetry.skipped_urls += 1;
                    failures.push(failure);
                }
            }
        }

        if sources.is_empty() && !candidates.is_empty() {
            sources.extend(candidate_fallback_sources(
                &candidates,
                &request,
                CandidateFallbackReason::FetchUnavailable,
            ));
        } else if sources.is_empty() && all_candidates_filtered_by_relevance {
            sources.extend(candidate_fallback_sources(
                &relevance_filtered_candidates,
                &request,
                CandidateFallbackReason::LowRelevance,
            ));
            failures.push(WebFailure::new(
                WebErrorKind::SourceOpenRequired,
                "enabled general search providers returned candidates, but none met the relevance threshold for direct citation; treat returned candidates as leads and open or refine them before citation",
            ));
        }

        if let Some(freshness) = requested_freshness(&query_plan) {
            if !freshness_verified(&telemetry) {
                failures.push(WebFailure::new(
                    WebErrorKind::FreshnessUnverified,
                    format!(
                        "freshness hint '{freshness}' was requested but no successful freshness-capable provider returned candidates; disclose this limitation before making current or latest claims"
                    ),
                ));
                mark_freshness_unverified(&mut sources, freshness);
            }
        }

        if sources.is_empty() && all_candidates_filtered_by_relevance {
            failures.push(WebFailure::new(
                WebErrorKind::AllProvidersFailed,
                "enabled general search providers returned candidates, but none were relevant enough to use as web evidence",
            ));
            telemetry.stop_reason = "all_providers_failed".to_owned();
        } else if sources.is_empty()
            && telemetry
                .provider_attempts
                .iter()
                .all(|attempt| !attempt.success || attempt.returned == 0)
        {
            if has_general_provider {
                failures.push(WebFailure::new(
                    WebErrorKind::AllProvidersFailed,
                    "all enabled general search providers failed or returned no usable candidates",
                ));
                telemetry.stop_reason = "all_providers_failed".to_owned();
            } else {
                failures.push(WebFailure::new(
                WebErrorKind::NoGeneralProviderConfigured,
                "no general web search provider is configured; only explicit local discovery or direct source fetch candidates were available",
            ));
                telemetry.stop_reason = "no_general_provider_configured".to_owned();
            }
        } else if !failures.is_empty() {
            telemetry.stop_reason = "partial_success".to_owned();
        }

        result_from_sources(
            request,
            query_plan,
            sources,
            failures,
            started,
            telemetry,
            "completed",
        )
    }

    fn providers(&self) -> Vec<Box<dyn SearchProvider>> {
        let mut providers: Vec<Box<dyn SearchProvider>> = Vec::new();
        if provider_enabled(&self.config, "brave") {
            providers.push(Box::new(BraveSearchProvider::new(provider_config(
                &self.config,
                "brave",
            ))));
        }
        if provider_enabled(&self.config, "searxng") {
            providers.push(Box::new(SearxngSearchProvider::new(provider_config(
                &self.config,
                "searxng",
            ))));
        }
        if provider_enabled(&self.config, "tavily") {
            providers.push(Box::new(TavilySearchProvider::new(provider_config(
                &self.config,
                "tavily",
            ))));
        }
        if provider_enabled(&self.config, "exa") {
            providers.push(Box::new(ExaSearchProvider::new(provider_config(
                &self.config,
                "exa",
            ))));
        }
        if provider_enabled(&self.config, "firecrawl") {
            providers.push(Box::new(FirecrawlSearchProvider::new(provider_config(
                &self.config,
                "firecrawl",
            ))));
        }
        if provider_enabled(&self.config, "local_discover") {
            providers.push(Box::new(LocalDiscoveryProvider::new(
                self.config.clone(),
                provider_config(&self.config, "local_discover"),
            )));
        }
        if provider_enabled(&self.config, "bing_html") {
            providers.push(Box::new(BingHtmlProvider::new(
                self.config.clone(),
                provider_weight(&self.config, "bing_html"),
            )));
        }
        if provider_enabled(&self.config, "duckduckgo_html") {
            providers.push(Box::new(DuckDuckGoHtmlProvider::new(
                self.config.clone(),
                provider_weight(&self.config, "duckduckgo_html"),
            )));
        }
        providers
    }
}

pub struct BingHtmlProvider {
    config: SearchRuntimeConfig,
    weight: f64,
}

impl BingHtmlProvider {
    pub fn new(config: SearchRuntimeConfig, weight: f64) -> Self {
        Self { config, weight }
    }
}

#[async_trait]
impl SearchProvider for BingHtmlProvider {
    fn id(&self) -> &'static str {
        "bing_html"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            freshness: false,
            language: false,
            region: false,
            site_filter: true,
        }
    }

    async fn search(&self, request: ProviderSearchRequest) -> ProviderSearchResult {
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
        let site = request.query.must_open_domains.first().map(String::as_str);
        let endpoint = self
            .config
            .providers
            .get(self.id())
            .and_then(|provider| provider.base_url.as_deref())
            .unwrap_or("https://www.bing.com/search");
        match super::search::search_bing_html_with_endpoint(
            &mut client,
            endpoint,
            &request.query.query,
            super::search::BingHtmlSearchOptions {
                site,
                language: request.query.language.as_deref(),
                region: request.query.region.as_deref(),
                top_k: request.top_k,
                timeout: request.timeout,
                max_bytes: 512 * 1024,
            },
        )
        .await
        {
            Ok(results) => ProviderSearchResult {
                candidates: provider_candidates(self.id(), self.weight, results),
                failure: None,
            },
            Err(error) => ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    self.id(),
                    classify_provider_error(&error),
                    error,
                )),
            },
        }
    }
}

pub struct DuckDuckGoHtmlProvider {
    config: SearchRuntimeConfig,
    weight: f64,
}

impl DuckDuckGoHtmlProvider {
    pub fn new(config: SearchRuntimeConfig, weight: f64) -> Self {
        Self { config, weight }
    }
}

#[async_trait]
impl SearchProvider for DuckDuckGoHtmlProvider {
    fn id(&self) -> &'static str {
        "duckduckgo_html"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            freshness: false,
            language: false,
            region: false,
            site_filter: true,
        }
    }

    async fn search(&self, request: ProviderSearchRequest) -> ProviderSearchResult {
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
        let site = request.query.must_open_domains.first().map(String::as_str);
        let endpoint = self
            .config
            .providers
            .get(self.id())
            .and_then(|provider| provider.base_url.as_deref())
            .unwrap_or("https://duckduckgo.com/html/");
        match super::search::search_web_with_endpoint(
            &mut client,
            endpoint,
            &request.query.query,
            site,
            request.top_k,
            request.timeout,
            512 * 1024,
        )
        .await
        {
            Ok(results) => ProviderSearchResult {
                candidates: provider_candidates(self.id(), self.weight, results),
                failure: None,
            },
            Err(error) => ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    self.id(),
                    classify_provider_error(&error),
                    error,
                )),
            },
        }
    }
}

pub struct CatalogSearchProvider {
    weight: f64,
}

impl CatalogSearchProvider {
    pub fn new(weight: f64) -> Self {
        Self { weight }
    }
}

#[async_trait]
impl SearchProvider for CatalogSearchProvider {
    fn id(&self) -> &'static str {
        "catalog"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            freshness: false,
            language: true,
            region: true,
            site_filter: true,
        }
    }

    async fn search(&self, request: ProviderSearchRequest) -> ProviderSearchResult {
        let _ = (request, self.weight);
        ProviderSearchResult {
            candidates: Vec::new(),
            failure: None,
        }
    }
}

pub struct BraveSearchProvider {
    config: SearchProviderConfig,
}

impl BraveSearchProvider {
    pub fn new(config: SearchProviderConfig) -> Self {
        Self { config }
    }

    pub fn parse_response(body: &str, top_k: usize, weight: f64) -> ProviderSearchResult {
        let parsed: Value = match serde_json::from_str(body) {
            Ok(value) => value,
            Err(error) => {
                return ProviderSearchResult {
                    candidates: Vec::new(),
                    failure: Some(WebFailure::provider(
                        "brave",
                        WebErrorKind::ProviderParseFailed,
                        format!("failed to parse Brave response: {error}"),
                    )),
                };
            }
        };
        let results = parsed
            .pointer("/web/results")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(top_k)
            .enumerate()
            .filter_map(|(index, item)| {
                let url = item.get("url").and_then(Value::as_str)?;
                let canonical = canonicalize_http_url(url)?;
                Some(ProviderCandidate {
                    title: item
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    url: canonical,
                    snippet: item
                        .get("description")
                        .or_else(|| item.get("snippet"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    rank: index + 1,
                    provider_id: "brave".to_owned(),
                    provider_weight: weight,
                })
            })
            .collect::<Vec<_>>();
        ProviderSearchResult {
            candidates: results,
            failure: None,
        }
    }
}

#[async_trait]
impl SearchProvider for BraveSearchProvider {
    fn id(&self) -> &'static str {
        "brave"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            freshness: true,
            language: true,
            region: true,
            site_filter: true,
        }
    }

    async fn search(&self, request: ProviderSearchRequest) -> ProviderSearchResult {
        let Some(api_key) = self
            .config
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    self.id(),
                    WebErrorKind::ProviderAuthMissing,
                    "Brave Search provider is enabled but no API key is configured",
                )),
            };
        };
        let endpoint = self
            .config
            .base_url
            .as_deref()
            .unwrap_or(BRAVE_DEFAULT_ENDPOINT);
        let mut url = match Url::parse(endpoint) {
            Ok(url) => url,
            Err(error) => {
                return ProviderSearchResult {
                    candidates: Vec::new(),
                    failure: Some(WebFailure::provider(
                        self.id(),
                        WebErrorKind::ProviderDisabled,
                        format!("Brave Search endpoint is invalid: {error}"),
                    )),
                };
            }
        };
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("q", &request.query.query);
            query.append_pair("count", &request.top_k.min(20).to_string());
            if let Some(region) = request.query.region.as_deref().and_then(brave_region) {
                query.append_pair("country", &region);
            }
            if let Some(language) = request.query.language.as_deref().and_then(brave_language) {
                query.append_pair("search_lang", &language);
            }
            if let Some(freshness) = request.query.freshness.as_deref().and_then(brave_freshness) {
                query.append_pair("freshness", &freshness);
            }
        }

        let client = reqwest::Client::new();
        let sent = time::timeout(
            request.timeout,
            client
                .get(url)
                .header("X-Subscription-Token", api_key)
                .header(header::ACCEPT, "application/json")
                .send(),
        )
        .await;
        let response = match sent {
            Ok(Ok(response)) => response,
            Ok(Err(error)) => {
                return ProviderSearchResult {
                    candidates: Vec::new(),
                    failure: Some(WebFailure::provider(
                        self.id(),
                        WebErrorKind::ProviderHttpError,
                        format!("Brave Search request failed: {error}"),
                    )),
                };
            }
            Err(_) => {
                return ProviderSearchResult {
                    candidates: Vec::new(),
                    failure: Some(WebFailure::provider(
                        self.id(),
                        WebErrorKind::ProviderTimeout,
                        format!(
                            "Brave Search request timed out after {} ms",
                            request.timeout.as_millis()
                        ),
                    )),
                };
            }
        };
        let status = response.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    self.id(),
                    WebErrorKind::ProviderAuthFailed,
                    format!("Brave Search returned status {}", status.as_u16()),
                )),
            };
        }
        if status.as_u16() == 429 {
            return ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    self.id(),
                    WebErrorKind::ProviderRateLimited,
                    "Brave Search rate limited the request",
                )),
            };
        }
        if !status.is_success() {
            return ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    self.id(),
                    WebErrorKind::ProviderHttpError,
                    format!("Brave Search returned status {}", status.as_u16()),
                )),
            };
        }
        match response.text().await {
            Ok(body) => Self::parse_response(&body, request.top_k, self.config.weight),
            Err(error) => ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    self.id(),
                    WebErrorKind::ProviderHttpError,
                    format!("failed to read Brave Search response: {error}"),
                )),
            },
        }
    }
}

pub struct SearxngSearchProvider {
    config: SearchProviderConfig,
}

#[derive(Clone, Debug)]
pub struct SearchOrchestrator {
    engine: WebSearchEngine,
}

impl SearchOrchestrator {
    pub fn new(config: SearchRuntimeConfig) -> Self {
        Self {
            engine: WebSearchEngine::new(config),
        }
    }

    pub async fn search(&self, request: SearchRequest) -> SearchResult {
        let request_id = request.request_id.clone();
        let result = self.engine.research(request.into_research_request()).await;
        SearchResult::from_research_result(request_id, result)
    }

    pub async fn research(&self, request: WebResearchRequest) -> WebResearchResult {
        self.engine.research(request).await
    }
}

impl SearxngSearchProvider {
    pub fn new(config: SearchProviderConfig) -> Self {
        Self { config }
    }

    pub async fn health_check(
        config: &SearchProviderConfig,
        timeout: Duration,
    ) -> ProviderHealthStatus {
        if !config.enabled {
            return ProviderHealthStatus {
                checked: false,
                healthy: false,
                diagnosis: "disabled".to_owned(),
                error_kind: None,
                latency_ms: None,
            };
        }
        let Some(endpoint) = config
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return ProviderHealthStatus {
                checked: false,
                healthy: false,
                diagnosis: "missing_base_url".to_owned(),
                error_kind: Some(WebErrorKind::ProviderDisabled.as_str().to_owned()),
                latency_ms: None,
            };
        };
        let mut url = match searxng_search_url(endpoint) {
            Ok(url) => url,
            Err(_) => {
                return ProviderHealthStatus {
                    checked: false,
                    healthy: false,
                    diagnosis: "invalid_base_url".to_owned(),
                    error_kind: Some(WebErrorKind::ProviderDisabled.as_str().to_owned()),
                    latency_ms: None,
                };
            }
        };
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("q", "opend health check");
            query.append_pair("format", "json");
            query.append_pair("categories", "general");
        }
        let started = Instant::now();
        let client = reqwest::Client::new();
        let sent = time::timeout(
            timeout.min(Duration::from_secs(2)),
            client
                .get(url)
                .header(header::ACCEPT, "application/json")
                .send(),
        )
        .await;
        match sent {
            Ok(Ok(response)) if response.status().is_success() => match response.text().await {
                Ok(body) => match serde_json::from_str::<Value>(&body) {
                    Ok(value) if value.get("results").and_then(Value::as_array).is_some() => {
                        ProviderHealthStatus {
                            checked: true,
                            healthy: true,
                            diagnosis: "healthy".to_owned(),
                            error_kind: None,
                            latency_ms: Some(started.elapsed().as_millis()),
                        }
                    }
                    Ok(_) | Err(_) => ProviderHealthStatus {
                        checked: true,
                        healthy: false,
                        diagnosis: "parse_failed".to_owned(),
                        error_kind: Some(WebErrorKind::ProviderParseFailed.as_str().to_owned()),
                        latency_ms: Some(started.elapsed().as_millis()),
                    },
                },
                Err(_) => ProviderHealthStatus {
                    checked: true,
                    healthy: false,
                    diagnosis: "provider_unhealthy".to_owned(),
                    error_kind: Some(WebErrorKind::ProviderUnhealthy.as_str().to_owned()),
                    latency_ms: Some(started.elapsed().as_millis()),
                },
            },
            Ok(Ok(_response)) => ProviderHealthStatus {
                checked: true,
                healthy: false,
                diagnosis: "provider_unhealthy".to_owned(),
                error_kind: Some(WebErrorKind::ProviderUnhealthy.as_str().to_owned()),
                latency_ms: Some(started.elapsed().as_millis()),
            },
            Ok(Err(_)) => ProviderHealthStatus {
                checked: true,
                healthy: false,
                diagnosis: "provider_unhealthy".to_owned(),
                error_kind: Some(WebErrorKind::ProviderUnhealthy.as_str().to_owned()),
                latency_ms: Some(started.elapsed().as_millis()),
            },
            Err(_) => ProviderHealthStatus {
                checked: true,
                healthy: false,
                diagnosis: "timeout".to_owned(),
                error_kind: Some(WebErrorKind::ProviderTimeout.as_str().to_owned()),
                latency_ms: Some(started.elapsed().as_millis()),
            },
        }
    }

    pub fn parse_response(body: &str, top_k: usize, weight: f64) -> ProviderSearchResult {
        let parsed: Value = match serde_json::from_str(body) {
            Ok(value) => value,
            Err(error) => {
                return ProviderSearchResult {
                    candidates: Vec::new(),
                    failure: Some(WebFailure::provider(
                        "searxng",
                        WebErrorKind::ProviderParseFailed,
                        format!("failed to parse SearXNG response: {error}"),
                    )),
                };
            }
        };
        let results = parsed
            .get("results")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(top_k)
            .enumerate()
            .filter_map(|(index, item)| {
                let url = item.get("url").and_then(Value::as_str)?;
                let canonical = canonicalize_http_url(url)?;
                Some(ProviderCandidate {
                    title: item
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    url: canonical,
                    snippet: item
                        .get("content")
                        .or_else(|| item.get("snippet"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    rank: index + 1,
                    provider_id: "searxng".to_owned(),
                    provider_weight: weight,
                })
            })
            .collect::<Vec<_>>();
        ProviderSearchResult {
            candidates: results,
            failure: None,
        }
    }
}

#[async_trait]
impl SearchProvider for SearxngSearchProvider {
    fn id(&self) -> &'static str {
        "searxng"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            freshness: true,
            language: true,
            region: false,
            site_filter: false,
        }
    }

    async fn search(&self, request: ProviderSearchRequest) -> ProviderSearchResult {
        let endpoint = self
            .config
            .base_url
            .as_deref()
            .unwrap_or("http://localhost:8080");
        let mut url = match searxng_search_url(endpoint) {
            Ok(url) => url,
            Err(error) => {
                return ProviderSearchResult {
                    candidates: Vec::new(),
                    failure: Some(WebFailure::provider(
                        self.id(),
                        WebErrorKind::ProviderDisabled,
                        format!("SearXNG endpoint is invalid: {error}"),
                    )),
                };
            }
        };
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("q", &request.query.query);
            query.append_pair("format", "json");
            query.append_pair("categories", "general");
            if let Some(language) = request
                .query
                .language
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("auto"))
            {
                query.append_pair("language", language);
            }
            if let Some(freshness) = request
                .query
                .freshness
                .as_deref()
                .and_then(searxng_time_range)
            {
                query.append_pair("time_range", &freshness);
            }
        }

        let client = reqwest::Client::new();
        let sent = time::timeout(
            request.timeout,
            client
                .get(url)
                .header(header::ACCEPT, "application/json")
                .send(),
        )
        .await;
        let response = match sent {
            Ok(Ok(response)) => response,
            Ok(Err(error)) => {
                return ProviderSearchResult {
                    candidates: Vec::new(),
                    failure: Some(WebFailure::provider(
                        self.id(),
                        WebErrorKind::ProviderUnhealthy,
                        format!("SearXNG request failed: {error}"),
                    )),
                };
            }
            Err(_) => {
                return ProviderSearchResult {
                    candidates: Vec::new(),
                    failure: Some(WebFailure::provider(
                        self.id(),
                        WebErrorKind::ProviderTimeout,
                        format!(
                            "SearXNG request timed out after {} ms",
                            request.timeout.as_millis()
                        ),
                    )),
                };
            }
        };
        let status = response.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    self.id(),
                    WebErrorKind::ProviderAuthFailed,
                    format!("SearXNG returned status {}", status.as_u16()),
                )),
            };
        }
        if status.as_u16() == 429 {
            return ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    self.id(),
                    WebErrorKind::ProviderRateLimited,
                    "SearXNG rate limited the request",
                )),
            };
        }
        if !status.is_success() {
            let error_kind = if status.is_server_error() {
                WebErrorKind::ProviderUnhealthy
            } else {
                WebErrorKind::ProviderHttpError
            };
            return ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    self.id(),
                    error_kind,
                    format!("SearXNG returned status {}", status.as_u16()),
                )),
            };
        }
        match response.text().await {
            Ok(body) => Self::parse_response(&body, request.top_k, self.config.weight),
            Err(error) => ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    self.id(),
                    WebErrorKind::ProviderHttpError,
                    format!("failed to read SearXNG response: {error}"),
                )),
            },
        }
    }
}

pub struct TavilySearchProvider {
    config: SearchProviderConfig,
}

impl TavilySearchProvider {
    pub fn new(config: SearchProviderConfig) -> Self {
        Self { config }
    }

    pub fn parse_response(body: &str, top_k: usize, weight: f64) -> ProviderSearchResult {
        let parsed: Value = match serde_json::from_str(body) {
            Ok(value) => value,
            Err(error) => {
                return ProviderSearchResult {
                    candidates: Vec::new(),
                    failure: Some(WebFailure::provider(
                        "tavily",
                        WebErrorKind::ProviderParseFailed,
                        format!("failed to parse Tavily response: {error}"),
                    )),
                };
            }
        };
        let results = parsed
            .get("results")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(top_k)
            .enumerate()
            .filter_map(|(index, item)| {
                let url = item.get("url").and_then(Value::as_str)?;
                let canonical = canonicalize_http_url(url)?;
                Some(ProviderCandidate {
                    title: item
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    url: canonical,
                    snippet: item
                        .get("content")
                        .or_else(|| item.get("snippet"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    rank: index + 1,
                    provider_id: "tavily".to_owned(),
                    provider_weight: weight,
                })
            })
            .collect::<Vec<_>>();
        ProviderSearchResult {
            candidates: results,
            failure: None,
        }
    }
}

#[async_trait]
impl SearchProvider for TavilySearchProvider {
    fn id(&self) -> &'static str {
        "tavily"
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
        let Some(api_key) = self
            .config
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    self.id(),
                    WebErrorKind::ProviderAuthMissing,
                    "Tavily provider is enabled but no API key is configured",
                )),
            };
        };
        let endpoint = self
            .config
            .base_url
            .as_deref()
            .unwrap_or("https://api.tavily.com/search");
        let body = json!({
            "api_key": api_key,
            "query": request.query.query,
            "max_results": request.top_k.min(20),
            "search_depth": "basic",
            "include_answer": false,
            "include_raw_content": false,
            "include_domains": request.query.must_open_domains,
            "exclude_domains": request.query.avoid_domains
        });
        post_json_search(self.id(), endpoint, None, body, request.timeout, |body| {
            Self::parse_response(body, request.top_k, self.config.weight)
        })
        .await
    }
}

async fn post_json_search<F>(
    provider_id: &'static str,
    endpoint: &str,
    auth_header: Option<(&'static str, String)>,
    body: Value,
    timeout: Duration,
    parse: F,
) -> ProviderSearchResult
where
    F: FnOnce(&str) -> ProviderSearchResult,
{
    let url = match Url::parse(endpoint) {
        Ok(url) => url,
        Err(error) => {
            return ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    provider_id,
                    WebErrorKind::ProviderDisabled,
                    format!("{provider_id} endpoint is invalid: {error}"),
                )),
            };
        }
    };
    let client = reqwest::Client::new();
    let mut request = client
        .post(url)
        .header(header::ACCEPT, "application/json")
        .json(&body);
    if let Some((name, value)) = auth_header {
        request = request.header(name, value);
    }
    let sent = time::timeout(timeout, request.send()).await;
    let response = match sent {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => {
            return ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    provider_id,
                    WebErrorKind::ProviderHttpError,
                    format!("{provider_id} request failed: {error}"),
                )),
            };
        }
        Err(_) => {
            return ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    provider_id,
                    WebErrorKind::ProviderTimeout,
                    format!(
                        "{provider_id} request timed out after {} ms",
                        timeout.as_millis()
                    ),
                )),
            };
        }
    };
    let status = response.status();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return ProviderSearchResult {
            candidates: Vec::new(),
            failure: Some(WebFailure::provider(
                provider_id,
                WebErrorKind::ProviderAuthFailed,
                format!("{provider_id} returned status {}", status.as_u16()),
            )),
        };
    }
    if status.as_u16() == 429 {
        return ProviderSearchResult {
            candidates: Vec::new(),
            failure: Some(WebFailure::provider(
                provider_id,
                WebErrorKind::ProviderRateLimited,
                format!("{provider_id} rate limited the request"),
            )),
        };
    }
    if !status.is_success() {
        return ProviderSearchResult {
            candidates: Vec::new(),
            failure: Some(WebFailure::provider(
                provider_id,
                WebErrorKind::ProviderHttpError,
                format!("{provider_id} returned status {}", status.as_u16()),
            )),
        };
    }
    match response.text().await {
        Ok(body) => parse(&body),
        Err(error) => ProviderSearchResult {
            candidates: Vec::new(),
            failure: Some(WebFailure::provider(
                provider_id,
                WebErrorKind::ProviderHttpError,
                format!("failed to read {provider_id} response: {error}"),
            )),
        },
    }
}

pub struct ExaSearchProvider {
    config: SearchProviderConfig,
}

impl ExaSearchProvider {
    pub fn new(config: SearchProviderConfig) -> Self {
        Self { config }
    }

    pub fn parse_response(body: &str, top_k: usize, weight: f64) -> ProviderSearchResult {
        let parsed: Value = match serde_json::from_str(body) {
            Ok(value) => value,
            Err(error) => {
                return ProviderSearchResult {
                    candidates: Vec::new(),
                    failure: Some(WebFailure::provider(
                        "exa",
                        WebErrorKind::ProviderParseFailed,
                        format!("failed to parse Exa response: {error}"),
                    )),
                };
            }
        };
        let results = parsed
            .get("results")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(top_k)
            .enumerate()
            .filter_map(|(index, item)| {
                let url = item.get("url").and_then(Value::as_str)?;
                let canonical = canonicalize_http_url(url)?;
                let snippet = item
                    .get("text")
                    .or_else(|| item.get("summary"))
                    .or_else(|| item.get("highlights").and_then(|value| value.get(0)))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                Some(ProviderCandidate {
                    title: item
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    url: canonical,
                    snippet,
                    rank: index + 1,
                    provider_id: "exa".to_owned(),
                    provider_weight: weight,
                })
            })
            .collect::<Vec<_>>();
        ProviderSearchResult {
            candidates: results,
            failure: None,
        }
    }
}

#[async_trait]
impl SearchProvider for ExaSearchProvider {
    fn id(&self) -> &'static str {
        "exa"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            freshness: false,
            language: false,
            region: false,
            site_filter: true,
        }
    }

    async fn search(&self, request: ProviderSearchRequest) -> ProviderSearchResult {
        let Some(api_key) = self
            .config
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    self.id(),
                    WebErrorKind::ProviderAuthMissing,
                    "Exa provider is enabled but no API key is configured",
                )),
            };
        };
        let endpoint = self
            .config
            .base_url
            .as_deref()
            .unwrap_or("https://api.exa.ai/search");
        let mut body = json!({
            "query": request.query.query,
            "numResults": request.top_k.min(10)
        });
        if !request.query.must_open_domains.is_empty() {
            body["includeDomains"] = json!(request.query.must_open_domains);
        }
        if !request.query.avoid_domains.is_empty() {
            body["excludeDomains"] = json!(request.query.avoid_domains);
        }
        post_json_search(
            self.id(),
            endpoint,
            Some(("x-api-key", api_key.to_owned())),
            body,
            request.timeout,
            |body| Self::parse_response(body, request.top_k, self.config.weight),
        )
        .await
    }
}

pub struct FirecrawlSearchProvider {
    config: SearchProviderConfig,
}

impl FirecrawlSearchProvider {
    pub fn new(config: SearchProviderConfig) -> Self {
        Self { config }
    }

    pub fn parse_response(body: &str, top_k: usize, weight: f64) -> ProviderSearchResult {
        let parsed: Value = match serde_json::from_str(body) {
            Ok(value) => value,
            Err(error) => {
                return ProviderSearchResult {
                    candidates: Vec::new(),
                    failure: Some(WebFailure::provider(
                        "firecrawl",
                        WebErrorKind::ProviderParseFailed,
                        format!("failed to parse Firecrawl response: {error}"),
                    )),
                };
            }
        };
        let items = parsed
            .get("data")
            .or_else(|| parsed.get("results"))
            .and_then(Value::as_array);
        let results = items
            .into_iter()
            .flatten()
            .take(top_k)
            .enumerate()
            .filter_map(|(index, item)| {
                let url = item
                    .get("url")
                    .or_else(|| item.get("source_url"))
                    .and_then(Value::as_str)?;
                let canonical = canonicalize_http_url(url)?;
                Some(ProviderCandidate {
                    title: item
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    url: canonical,
                    snippet: item
                        .get("description")
                        .or_else(|| item.get("markdown"))
                        .or_else(|| item.get("content"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    rank: index + 1,
                    provider_id: "firecrawl".to_owned(),
                    provider_weight: weight,
                })
            })
            .collect::<Vec<_>>();
        ProviderSearchResult {
            candidates: results,
            failure: None,
        }
    }
}

#[async_trait]
impl SearchProvider for FirecrawlSearchProvider {
    fn id(&self) -> &'static str {
        "firecrawl"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            freshness: false,
            language: false,
            region: false,
            site_filter: false,
        }
    }

    async fn search(&self, request: ProviderSearchRequest) -> ProviderSearchResult {
        let Some(api_key) = self
            .config
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return ProviderSearchResult {
                candidates: Vec::new(),
                failure: Some(WebFailure::provider(
                    self.id(),
                    WebErrorKind::ProviderAuthMissing,
                    "Firecrawl provider is enabled but no API key is configured",
                )),
            };
        };
        let endpoint = self
            .config
            .base_url
            .as_deref()
            .unwrap_or("https://api.firecrawl.dev/v2/search");
        let body = json!({
            "query": request.query.query,
            "limit": request.top_k.min(10),
            "sources": ["web"],
            "scrapeOptions": {
                "formats": ["markdown"]
            }
        });
        post_json_search(
            self.id(),
            endpoint,
            Some(("Authorization", format!("Bearer {api_key}"))),
            body,
            request.timeout,
            |body| Self::parse_response(body, request.top_k, self.config.weight),
        )
        .await
    }
}

pub fn plan_queries(
    config: &SearchRuntimeConfig,
    request: &WebResearchRequest,
) -> Vec<SearchQuerySpec> {
    let base = request
        .query
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| request.task.trim());
    if base.is_empty() {
        return Vec::new();
    }
    let language = request
        .language
        .clone()
        .filter(|value| value != "auto")
        .or_else(|| infer_language(base))
        .or_else(|| (config.default_language != "auto").then(|| config.default_language.clone()));
    let region = request
        .region
        .clone()
        .filter(|value| value != "auto")
        .or_else(|| infer_region(base))
        .or_else(|| (config.default_region != "auto").then(|| config.default_region.clone()));
    let freshness = request.freshness.clone().or_else(|| infer_freshness(base));
    let mut specs = Vec::new();
    specs.push(SearchQuerySpec {
        query: apply_site_filters(base, &request.allowed_domains),
        intent: infer_intent(base),
        language: language.clone(),
        region: region.clone(),
        freshness: freshness.clone(),
        must_open_domains: request.allowed_domains.clone(),
        avoid_domains: request.blocked_domains.clone(),
    });
    let max_queries = max_queries_for_mode(request.mode);
    if request.mode == SearchMode::DiscoverProjects && specs.len() < max_queries {
        specs.push(SearchQuerySpec {
            query: apply_site_filters(
                &format!("{base} github open source license demo paper"),
                &request.allowed_domains,
            ),
            intent: "discover_projects".to_owned(),
            language: Some("en".to_owned()),
            region: region.clone(),
            freshness: freshness.clone(),
            must_open_domains: request.allowed_domains.clone(),
            avoid_domains: request.blocked_domains.clone(),
        });
    }
    if request.mode == SearchMode::DeepDocs && specs.len() < max_queries {
        specs.push(SearchQuerySpec {
            query: apply_site_filters(
                &format!("{base} api reference authentication examples OpenAPI"),
                &request.allowed_domains,
            ),
            intent: "deep_docs".to_owned(),
            language: language.clone(),
            region: region.clone(),
            freshness: freshness.clone(),
            must_open_domains: request.allowed_domains.clone(),
            avoid_domains: request.blocked_domains.clone(),
        });
    }
    if specs.len() < max_queries && contains_cjk(base) {
        if let Some(quoted_query) = cjk_quoted_phrase_query(base) {
            specs.push(SearchQuerySpec {
                query: apply_site_filters(&quoted_query, &request.allowed_domains),
                intent: "cjk_phrase_supplement".to_owned(),
                language: language.clone(),
                region: region.clone(),
                freshness: freshness.clone(),
                must_open_domains: request.allowed_domains.clone(),
                avoid_domains: request.blocked_domains.clone(),
            });
        }
    }
    if specs.len() < max_queries && contains_cjk(base) {
        specs.push(SearchQuerySpec {
            query: apply_site_filters(&format!("{base} official"), &request.allowed_domains),
            intent: "cross_language_supplement".to_owned(),
            language: Some("en".to_owned()),
            region,
            freshness,
            must_open_domains: request.allowed_domains.clone(),
            avoid_domains: request.blocked_domains.clone(),
        });
    }
    dedupe_query_specs(specs, max_queries)
}

fn max_queries_for_mode(mode: SearchMode) -> usize {
    match mode {
        SearchMode::Quick | SearchMode::OpenSource | SearchMode::ExtractStructured => 1,
        SearchMode::DeepDocs | SearchMode::DiscoverProjects => 5,
        SearchMode::Research | SearchMode::Verify => DEFAULT_MAX_QUERIES,
    }
}

fn cjk_quoted_phrase_query(query: &str) -> Option<String> {
    let phrases = cjk_query_phrases(query);
    if phrases.len() < 2 {
        return None;
    }
    Some(
        phrases
            .into_iter()
            .take(4)
            .map(|phrase| format!("\"{phrase}\""))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn cjk_query_phrases(query: &str) -> Vec<String> {
    let mut phrases = Vec::new();
    let mut current = String::new();
    for ch in query.chars() {
        if ('\u{4e00}'..='\u{9fff}').contains(&ch) {
            current.push(ch);
        } else {
            push_cjk_query_phrases(&mut phrases, &current);
            current.clear();
        }
    }
    push_cjk_query_phrases(&mut phrases, &current);
    phrases.dedup();
    phrases
}

fn push_cjk_query_phrases(phrases: &mut Vec<String>, token: &str) {
    let token = token.trim();
    if token.chars().count() < 2 {
        return;
    }
    if !contains_common_cjk_query_boundary(token) && !is_generic_cjk_query_phrase(token) {
        phrases.push(token.to_owned());
        return;
    }
    for chunk in split_cjk_phrase_chunks(token) {
        if chunk.chars().count() >= 2 && !is_generic_cjk_query_phrase(&chunk) {
            phrases.push(chunk);
        }
    }
}

fn split_cjk_phrase_chunks(token: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    for ch in token.chars() {
        if is_common_cjk_query_boundary(ch) {
            if current.chars().count() >= 2 {
                chunks.push(current.clone());
            }
            current.clear();
        } else {
            current.push(ch);
        }
    }
    if current.chars().count() >= 2 {
        chunks.push(current);
    }
    chunks
}

fn is_common_cjk_query_boundary(ch: char) -> bool {
    matches!(
        ch,
        '的' | '了' | '和' | '与' | '或' | '在' | '是' | '有' | '也' | '就' | '都' | '很' | '更'
    )
}

fn contains_common_cjk_query_boundary(token: &str) -> bool {
    token.chars().any(is_common_cjk_query_boundary)
}

fn is_generic_cjk_query_phrase(token: &str) -> bool {
    matches!(
        token,
        "最新"
            | "最近"
            | "近期"
            | "发布"
            | "发表"
            | "推出"
            | "官方"
            | "官网"
            | "新闻"
            | "消息"
            | "资讯"
            | "时间"
            | "日期"
            | "今天"
            | "现在"
            | "什么"
            | "怎么"
            | "哪里"
    ) || token.chars().all(is_generic_cjk_query_char)
}

fn is_generic_cjk_query_char(ch: char) -> bool {
    matches!(
        ch,
        '最' | '新'
            | '近'
            | '期'
            | '发'
            | '布'
            | '表'
            | '推'
            | '出'
            | '官'
            | '方'
            | '网'
            | '闻'
            | '消'
            | '息'
            | '资'
            | '讯'
            | '时'
            | '间'
            | '日'
            | '今'
            | '天'
            | '现'
            | '在'
            | '什'
            | '么'
            | '怎'
            | '哪'
            | '里'
    )
}

pub fn classify_fetch_error(error: &str) -> WebErrorKind {
    let lower = error.to_ascii_lowercase();
    if http_status_in_error(&lower, 404) || http_status_in_error(&lower, 410) {
        WebErrorKind::DeadLink
    } else if lower.contains("private network") {
        WebErrorKind::PrivateNetworkBlocked
    } else if http_status_in_error(&lower, 451)
        || lower.contains("status 401")
        || lower.contains("status 403")
        || lower.contains("blocked")
    {
        WebErrorKind::FetchBlocked
    } else if lower.contains("timed out") {
        WebErrorKind::FetchTimeout
    } else if lower.contains("too large") || lower.contains("limit") && lower.contains("bytes") {
        WebErrorKind::FetchTooLarge
    } else if lower.contains("unsupported url scheme") {
        WebErrorKind::UnsupportedUrlScheme
    } else if lower.contains("invalid url") {
        WebErrorKind::InvalidUrl
    } else {
        WebErrorKind::FetchHttpError
    }
}

fn http_status_in_error(error: &str, status: u16) -> bool {
    error.contains(&format!("status {status}"))
}

pub fn source_id_from_url(url: &str) -> String {
    let canonical = canonicalize_http_url(url).unwrap_or_else(|| url.trim().to_owned());
    format!("web:{}", URL_SAFE_NO_PAD.encode(canonical.as_bytes()))
}

fn evidence_id(source_id: &str, kind: &str, index: usize) -> String {
    format!("{source_id}#e:{kind}:{index}")
}

pub fn url_from_source_id(source_id: &str) -> Option<String> {
    let encoded = source_id.trim().strip_prefix("web:")?;
    let bytes = URL_SAFE_NO_PAD.decode(encoded).ok()?;
    let value = String::from_utf8(bytes).ok()?;
    canonicalize_http_url(&value)
}

pub fn failure_metadata(kind: WebErrorKind, message: impl Into<String>) -> Value {
    json!({
        "error_kind": kind.as_str(),
        "failures": [WebFailure::new(kind, message)]
    })
}

fn empty_result(
    request: WebResearchRequest,
    failures: Vec<WebFailure>,
    started: Instant,
    stop_reason: &str,
) -> WebResearchResult {
    WebResearchResult {
        task: request.task,
        query_plan: Vec::new(),
        sources: Vec::new(),
        facts: Vec::new(),
        open_questions: Vec::new(),
        failures,
        limits: ResearchLimits {
            max_sources: request.max_sources,
            max_pages: request.max_pages,
            max_evidence_per_source: DEFAULT_MAX_EVIDENCE_PER_SOURCE,
            max_evidence_chars: DEFAULT_MAX_EVIDENCE_CHARS,
            include_raw_content: request.include_raw_content,
        },
        telemetry: WebSearchTelemetry {
            provider_attempts: Vec::new(),
            query_count: 0,
            returned_candidates: 0,
            deduped_candidates: 0,
            opened_pages: 0,
            skipped_urls: 0,
            cache_hits: 0,
            cache_misses: 0,
            fallback_used: Vec::new(),
            total_elapsed_ms: started.elapsed().as_millis(),
            stop_reason: stop_reason.to_owned(),
            estimated_output_chars: 0,
        },
        project_candidates: Vec::new(),
    }
}

fn result_from_sources(
    request: WebResearchRequest,
    query_plan: Vec<SearchQuerySpec>,
    mut sources: Vec<ResearchSourceRecord>,
    failures: Vec<WebFailure>,
    started: Instant,
    mut telemetry: WebSearchTelemetry,
    fallback_stop_reason: &str,
) -> WebResearchResult {
    sources.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.canonical_url.cmp(&right.canonical_url))
    });
    let facts = sources
        .iter()
        .flat_map(|source| source.evidence.iter().cloned())
        .take(request.max_sources * DEFAULT_MAX_EVIDENCE_PER_SOURCE)
        .collect::<Vec<_>>();
    let estimated_sources = sources
        .iter()
        .map(|source| {
            source.url.len()
                + source.title.as_deref().unwrap_or_default().len()
                + source
                    .evidence
                    .iter()
                    .map(|item| item.text.len())
                    .sum::<usize>()
        })
        .sum::<usize>();
    telemetry.estimated_output_chars = estimated_sources;
    telemetry.total_elapsed_ms = started.elapsed().as_millis();
    if telemetry.stop_reason == "completed" && !fallback_stop_reason.is_empty() {
        telemetry.stop_reason = fallback_stop_reason.to_owned();
    }
    let project_candidates = if request.mode == SearchMode::DiscoverProjects {
        discover_project_candidates(&sources)
    } else {
        Vec::new()
    };
    WebResearchResult {
        task: request.task,
        query_plan,
        sources,
        facts,
        open_questions: Vec::new(),
        failures,
        limits: ResearchLimits {
            max_sources: request.max_sources,
            max_pages: request.max_pages,
            max_evidence_per_source: DEFAULT_MAX_EVIDENCE_PER_SOURCE,
            max_evidence_chars: DEFAULT_MAX_EVIDENCE_CHARS,
            include_raw_content: request.include_raw_content,
        },
        telemetry,
        project_candidates,
    }
}

fn discover_project_candidates(sources: &[ResearchSourceRecord]) -> Vec<ProjectCandidate> {
    let mut candidates = sources
        .iter()
        .filter_map(|source| {
            let haystack = format!(
                "{} {} {}",
                source.title.as_deref().unwrap_or_default(),
                source.url,
                source
                    .evidence
                    .iter()
                    .map(|evidence| evidence.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            let lower = haystack.to_ascii_lowercase();
            let is_repo = lower.contains("github.com")
                || lower.contains("gitlab.com")
                || lower.contains("license")
                || lower.contains("open source");
            if !is_repo {
                return None;
            }
            let mut signals = Vec::new();
            for (needle, signal) in [
                ("github.com", "repo"),
                ("license", "license"),
                ("stars", "stars"),
                ("release", "release"),
                ("demo", "demo"),
                ("paper", "paper"),
                ("arxiv", "paper"),
                ("docs", "docs"),
                ("readme", "readme"),
            ] {
                if lower.contains(needle) {
                    signals.push(signal.to_owned());
                }
            }
            signals.sort();
            signals.dedup();
            let name = source
                .title
                .clone()
                .or_else(|| project_name_from_url(&source.url))
                .unwrap_or_else(|| source.url.clone());
            let repo_url = lower
                .contains("github.com")
                .then(|| source.canonical_url.clone());
            let score = source.score
                + signals.len() as f64
                + if repo_url.is_some() { 4.0 } else { 0.0 }
                + if signals.iter().any(|signal| signal == "license") {
                    2.0
                } else {
                    0.0
                };
            Some(ProjectCandidate {
                name,
                repo_url,
                homepage: Some(source.canonical_url.clone()),
                license: infer_license(&lower),
                stars: infer_stars(&lower),
                last_release: None,
                primary_language: infer_primary_language(&lower),
                paper_url: lower
                    .contains("arxiv")
                    .then(|| source.canonical_url.clone()),
                demo_url: lower.contains("demo").then(|| source.canonical_url.clone()),
                docs_url: lower.contains("docs").then(|| source.canonical_url.clone()),
                signals,
                score,
                source_id: source.source_id.clone(),
            })
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.name.cmp(&right.name))
    });
    candidates
}

fn project_name_from_url(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let mut segments = parsed
        .path_segments()?
        .filter(|segment| !segment.is_empty());
    let owner = segments.next()?;
    let repo = segments.next()?;
    Some(format!("{owner}/{repo}"))
}

fn infer_license(lower: &str) -> Option<String> {
    for license in ["mit", "apache-2.0", "bsd", "gpl", "agpl", "mpl"] {
        if lower.contains(license) {
            return Some(license.to_owned());
        }
    }
    lower.contains("license").then(|| "unknown".to_owned())
}

fn infer_stars(lower: &str) -> Option<u64> {
    let regex = regex::Regex::new(r#"(?i)(\d+(?:\.\d+)?)\s*k?\s+stars?"#).ok()?;
    let captures = regex.captures(lower)?;
    let raw = captures.get(1)?.as_str().parse::<f64>().ok()?;
    let multiplier = if captures.get(0)?.as_str().contains('k') {
        1000.0
    } else {
        1.0
    };
    Some((raw * multiplier) as u64)
}

fn infer_primary_language(lower: &str) -> Option<String> {
    for language in ["rust", "python", "typescript", "javascript", "go", "java"] {
        if lower.contains(language) {
            return Some(language.to_owned());
        }
    }
    None
}

fn provider_candidates(
    provider_id: &str,
    weight: f64,
    results: Vec<SerpSearchResult>,
) -> Vec<ProviderCandidate> {
    results
        .into_iter()
        .filter_map(|result| {
            let url = canonicalize_http_url(&result.url)?;
            Some(ProviderCandidate {
                title: result.title,
                url,
                snippet: result.snippet,
                rank: result.rank,
                provider_id: provider_id.to_owned(),
                provider_weight: weight,
            })
        })
        .collect()
}

fn merge_candidates(
    candidates: Vec<ProviderCandidate>,
    request: &WebResearchRequest,
) -> Vec<ProviderCandidate> {
    let mut merged: BTreeMap<String, ProviderCandidate> = BTreeMap::new();
    for candidate in candidates {
        let Some(canonical) = canonicalize_http_url(&candidate.url) else {
            continue;
        };
        if !allowed_by_filters(
            &canonical,
            &request.allowed_domains,
            &request.blocked_domains,
        ) {
            continue;
        }
        match merged.get_mut(&canonical) {
            Some(existing) => {
                if candidate.provider_weight > existing.provider_weight
                    || candidate.rank < existing.rank
                {
                    *existing = candidate;
                }
            }
            None => {
                merged.insert(canonical, candidate);
            }
        }
    }
    let keywords = task_keywords(&request.task);
    let mut candidates = merged.into_values().collect::<Vec<_>>();
    candidates.sort_by(|left, right| {
        candidate_score(right, &keywords)
            .partial_cmp(&candidate_score(left, &keywords))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.url.cmp(&right.url))
    });
    candidates
}

fn filter_relevant_candidates(
    candidates: Vec<ProviderCandidate>,
    request: &WebResearchRequest,
) -> Vec<ProviderCandidate> {
    let keywords = task_keywords(&request.task);
    if keywords.is_empty() {
        return candidates;
    }
    let min_hits = min_relevance_keyword_hits(&keywords);
    let relevant = candidates
        .iter()
        .filter(|candidate| candidate_keyword_hits(candidate, &keywords) >= min_hits)
        .cloned()
        .collect::<Vec<_>>();
    relevant
}

fn min_relevance_keyword_hits(keywords: &[String]) -> usize {
    if keywords.iter().any(|keyword| contains_cjk(keyword)) && keywords.len() >= 3 {
        2
    } else {
        1
    }
}

fn candidate_score(candidate: &ProviderCandidate, keywords: &[String]) -> f64 {
    let keyword_hits = candidate_keyword_hits(candidate, keywords) as f64;
    let mut score = candidate.provider_weight * 10.0 + keyword_hits * 2.0;
    score += 1.0 / candidate.rank.max(1) as f64;
    let lower = candidate.url.to_ascii_lowercase();
    for (needle, boost) in [
        ("docs", 1.5),
        ("documentation", 1.5),
        ("developer", 1.0),
        ("api", 1.0),
        ("pricing", 2.0),
        ("reference", 1.0),
        ("github.com", 0.8),
    ] {
        if lower.contains(needle) {
            score += boost;
        }
    }
    score
}

fn candidate_keyword_hits(candidate: &ProviderCandidate, keywords: &[String]) -> usize {
    let haystack = format!(
        "{} {} {}",
        candidate.title, candidate.snippet, candidate.url
    )
    .to_ascii_lowercase();
    keywords
        .iter()
        .filter(|keyword| haystack.contains(keyword.as_str()))
        .count()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CandidateFallbackReason {
    FetchUnavailable,
    LowRelevance,
}

fn candidate_fallback_sources(
    candidates: &[ProviderCandidate],
    request: &WebResearchRequest,
    reason: CandidateFallbackReason,
) -> Vec<ResearchSourceRecord> {
    candidates
        .iter()
        .take(request.max_sources)
        .filter_map(|candidate| {
            let canonical_url = canonicalize_http_url(&candidate.url)?;
            let source_id = source_id_from_url(&canonical_url);
            let title = non_empty(candidate.title.clone());
            let signals = candidate_fallback_signals(reason);
            let evidence_text = if candidate.snippet.trim().is_empty() {
                format!(
                    "Search candidate from {}: {}",
                    candidate.provider_id,
                    title.as_deref().unwrap_or(&canonical_url)
                )
            } else {
                format!(
                    "Search candidate from {}: {}",
                    candidate.provider_id,
                    truncate(candidate.snippet.clone(), DEFAULT_MAX_EVIDENCE_CHARS)
                )
            };
            Some(ResearchSourceRecord {
                source_id: source_id.clone(),
                url: canonical_url.clone(),
                canonical_url,
                title,
                provider_ids: vec![candidate.provider_id.clone()],
                source_type: "search_candidate".to_owned(),
                trust: SourceTrust::UntrustedWebSource,
                fetch_status: SourceFetchStatus::CandidateOnly,
                source_state: SourceState::CandidateOnly,
                needs_verification: true,
                fetched_at: None,
                retrieved_at: None,
                published_at: None,
                score: candidate_score(candidate, &task_keywords(&request.task)),
                signals,
                evidence: vec![EvidenceRecord {
                    evidence_id: evidence_id(&source_id, "metadata", 0),
                    source_id,
                    kind: "metadata".to_owned(),
                    text: evidence_text,
                    section: None,
                    locator: EvidenceLocator {
                        kind: "candidate".to_owned(),
                        value: "search_result".to_owned(),
                    },
                    confidence: 0.35,
                    char_range: None,
                    needs_verification: true,
                }],
                raw_content: None,
            })
        })
        .collect()
}

fn candidate_fallback_signals(reason: CandidateFallbackReason) -> Vec<String> {
    let mut signals = vec![
        "candidate_only".to_owned(),
        "requires_open_before_citation".to_owned(),
    ];
    if reason == CandidateFallbackReason::LowRelevance {
        signals.push("relevance_unverified".to_owned());
        signals.push("requires_query_refinement".to_owned());
    }
    signals
}

async fn fetch_page_for_research(
    client: &mut WebClient,
    url: &str,
    config: &SearchRuntimeConfig,
) -> Result<WebPage, WebFailure> {
    match client
        .fetch(FetchRequest {
            url: url.to_owned(),
            timeout: config.max_fetch_time,
            max_bytes: 2 * 1024 * 1024,
        })
        .await
    {
        Ok(response) => Ok(parse_page(&response, Utc::now().to_rfc3339())),
        Err(error) => Err(WebFailure::url(url, classify_fetch_error(&error), error)),
    }
}

#[derive(Clone, Debug)]
struct PageCacheEntry {
    page: WebPage,
    cached_at: Instant,
}

async fn fetch_page_for_research_cached(
    client: &mut WebClient,
    url: &str,
    config: &SearchRuntimeConfig,
    cache: &mut BTreeMap<String, PageCacheEntry>,
    telemetry: &mut WebSearchTelemetry,
) -> Result<WebPage, WebFailure> {
    if !config.cache_ttl.is_zero() {
        if let Some(entry) = cache.get(url) {
            if entry.cached_at.elapsed() <= config.cache_ttl {
                telemetry.cache_hits += 1;
                return Ok(entry.page.clone());
            }
        }
    }

    telemetry.cache_misses += 1;
    let page = fetch_page_for_research(client, url, config).await?;
    if !config.cache_ttl.is_zero() {
        let entry = PageCacheEntry {
            page: page.clone(),
            cached_at: Instant::now(),
        };
        cache.insert(url.to_owned(), entry.clone());
        if let Some(final_url) = canonicalize_http_url(&page.final_url) {
            cache.insert(final_url, entry);
        }
    }
    Ok(page)
}

fn requested_freshness(query_plan: &[SearchQuerySpec]) -> Option<&str> {
    query_plan
        .iter()
        .filter_map(|query| query.freshness.as_deref())
        .map(str::trim)
        .find(|value| !value.is_empty())
}

fn freshness_verified(telemetry: &WebSearchTelemetry) -> bool {
    telemetry
        .provider_attempts
        .iter()
        .any(|attempt| attempt.success && attempt.returned > 0 && attempt.capabilities.freshness)
}

fn mark_freshness_unverified(sources: &mut [ResearchSourceRecord], freshness: &str) {
    for source in sources {
        source.signals.extend([
            format!("freshness_required:{freshness}"),
            "freshness_unverified".to_owned(),
            "requires_freshness_disclosure".to_owned(),
        ]);
        source.signals.sort();
        source.signals.dedup();
    }
}

fn build_evidence_records(
    source_id: &str,
    page: &WebPage,
    task: &str,
    max_items: usize,
    max_chars: usize,
) -> Vec<EvidenceRecord> {
    let keywords = task_keywords(task);
    let mut evidence = Vec::new();
    for (index, table) in page.tables.iter().take(2).enumerate() {
        if evidence.len() >= max_items {
            break;
        }
        if keyword_matches(table, &keywords) || table.len() > 20 {
            let evidence_index = evidence.len();
            evidence.push(EvidenceRecord {
                evidence_id: evidence_id(source_id, "table", evidence_index),
                source_id: source_id.to_owned(),
                kind: "table".to_owned(),
                text: truncate(table.clone(), max_chars),
                section: Some(format!("table {}", index + 1)),
                locator: EvidenceLocator {
                    kind: "table".to_owned(),
                    value: (index + 1).to_string(),
                },
                confidence: 0.75,
                char_range: None,
                needs_verification: false,
            });
        }
    }
    for heading in &page.headings {
        if evidence.len() >= max_items {
            break;
        }
        if keyword_matches(heading, &keywords) {
            let evidence_index = evidence.len();
            evidence.push(EvidenceRecord {
                evidence_id: evidence_id(source_id, "heading", evidence_index),
                source_id: source_id.to_owned(),
                kind: "heading".to_owned(),
                text: truncate(heading.clone(), max_chars),
                section: Some(heading.clone()),
                locator: EvidenceLocator {
                    kind: "heading".to_owned(),
                    value: heading.clone(),
                },
                confidence: 0.7,
                char_range: None,
                needs_verification: false,
            });
        }
    }
    for (start, sentence) in split_sentences_with_offsets(&page.text) {
        if evidence.len() >= max_items {
            break;
        }
        if keyword_matches(&sentence, &keywords) && sentence.len() > 24 {
            let end = start + sentence.len();
            let evidence_index = evidence.len();
            evidence.push(EvidenceRecord {
                evidence_id: evidence_id(source_id, "quote", evidence_index),
                source_id: source_id.to_owned(),
                kind: "quote".to_owned(),
                text: truncate(sentence, max_chars),
                section: nearest_section(page, &keywords),
                locator: EvidenceLocator {
                    kind: "char_range".to_owned(),
                    value: format!("{start}-{end}"),
                },
                confidence: 0.8,
                char_range: Some([start, end]),
                needs_verification: false,
            });
        }
    }
    if evidence.is_empty() {
        if let Some(title) = page.title.as_ref().filter(|title| !title.trim().is_empty()) {
            evidence.push(EvidenceRecord {
                evidence_id: evidence_id(source_id, "metadata", evidence.len()),
                source_id: source_id.to_owned(),
                kind: "metadata".to_owned(),
                text: truncate(format!("Page title: {title}"), max_chars),
                section: None,
                locator: EvidenceLocator {
                    kind: "title".to_owned(),
                    value: "title".to_owned(),
                },
                confidence: 0.5,
                char_range: None,
                needs_verification: true,
            });
        }
    }
    if evidence.len() < max_items && (!page.doc_signals.is_empty() || !page.api_signals.is_empty())
    {
        let evidence_index = evidence.len();
        evidence.push(EvidenceRecord {
            evidence_id: evidence_id(source_id, "inferred", evidence_index),
            source_id: source_id.to_owned(),
            kind: "inferred".to_owned(),
            text: truncate(
                format!(
                    "Detected source signals: docs=[{}], api=[{}]",
                    page.doc_signals.join(", "),
                    page.api_signals.join(", ")
                ),
                max_chars,
            ),
            section: None,
            locator: EvidenceLocator {
                kind: "signals".to_owned(),
                value: "doc_api_signals".to_owned(),
            },
            confidence: 0.45,
            char_range: None,
            needs_verification: true,
        });
    }
    evidence.truncate(max_items);
    evidence
}

fn split_sentences_with_offsets(text: &str) -> Vec<(usize, String)> {
    let mut sentences = Vec::new();
    let mut start = 0usize;
    for (index, ch) in text.char_indices() {
        if matches!(ch, '.' | ';' | '\n' | '。' | '；' | '，' | '！' | '？') {
            let sentence = text[start..index]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if !sentence.is_empty() {
                sentences.push((start, sentence));
            }
            start = index + ch.len_utf8();
        }
    }
    if start < text.len() {
        let sentence = text[start..]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !sentence.is_empty() {
            sentences.push((start, sentence));
        }
    }
    sentences
}

fn keyword_matches(text: &str, keywords: &[String]) -> bool {
    if keywords.is_empty() {
        return !text.trim().is_empty();
    }
    let lower = text.to_ascii_lowercase();
    keywords.iter().any(|keyword| lower.contains(keyword))
}

fn nearest_section(page: &WebPage, keywords: &[String]) -> Option<String> {
    page.headings
        .iter()
        .find(|heading| keyword_matches(heading, keywords))
        .cloned()
        .or_else(|| page.headings.first().cloned())
}

fn source_score(page: &WebPage, candidate: &ProviderCandidate, task: &str) -> f64 {
    let (page_score, _) = score_page(page, task);
    page_score + candidate_score(candidate, &task_keywords(task))
}

fn source_signals(page: &WebPage) -> Vec<String> {
    let mut signals = page.doc_signals.clone();
    signals.extend(page.api_signals.clone());
    if !page.tables.is_empty() {
        signals.push("tables".to_owned());
    }
    if page_looks_js_required(page) {
        signals.push("js_required".to_owned());
    }
    if page.body_truncated {
        signals.push("body_truncated".to_owned());
    }
    signals.sort();
    signals.dedup();
    signals
}

fn source_signals_with_fetch_gate(
    page: &WebPage,
    js_required: bool,
    config: &SearchRuntimeConfig,
) -> Vec<String> {
    let mut signals = source_signals(page);
    if js_required {
        signals.push("requires_browser_fetch".to_owned());
        signals.push(if config.browser_fallback_enabled {
            "browser_fallback_available".to_owned()
        } else {
            "browser_fallback_disabled".to_owned()
        });
        signals.sort();
        signals.dedup();
    }
    signals
}

fn js_required_failure_message(config: &SearchRuntimeConfig) -> &'static str {
    if config.browser_fallback_enabled {
        "page appears to require JavaScript rendering; open with web.fetch.browser before citing"
    } else {
        "page appears to require JavaScript rendering; browser fallback is disabled"
    }
}

fn source_type(page: &WebPage) -> String {
    if !page.api_signals.is_empty() {
        "api_doc".to_owned()
    } else if !page.doc_signals.is_empty() {
        "documentation".to_owned()
    } else if page_looks_js_required(page) {
        "js_required".to_owned()
    } else {
        "web_page".to_owned()
    }
}

fn page_looks_js_required(page: &WebPage) -> bool {
    let text = page.text.to_ascii_lowercase();
    let title = page
        .title
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    (text.len() < 200
        && (text.contains("enable javascript") || text.contains("requires javascript")))
        || title.contains("just a moment")
        || text.contains("please enable javascript")
}

fn allowed_by_filters(url: &str, allowed_domains: &[String], blocked_domains: &[String]) -> bool {
    let Some(host) = host_of(url) else {
        return false;
    };
    if blocked_domains
        .iter()
        .any(|domain| domain_matches(&host, domain))
    {
        return false;
    }
    allowed_domains.is_empty()
        || allowed_domains
            .iter()
            .any(|domain| domain_matches(&host, domain))
}

fn host_of(url: &str) -> Option<String> {
    Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(|host| host.to_ascii_lowercase()))
}

fn domain_matches(host: &str, domain: &str) -> bool {
    let domain = domain.trim().trim_start_matches("*.").to_ascii_lowercase();
    !domain.is_empty() && (host == domain || host.ends_with(&format!(".{domain}")))
}

fn infer_intent(query: &str) -> String {
    let lower = query.to_ascii_lowercase();
    if lower.contains("price")
        || lower.contains("pricing")
        || query.contains("价格")
        || query.contains("套餐")
    {
        "pricing".to_owned()
    } else if lower.contains("api")
        || lower.contains("docs")
        || lower.contains("documentation")
        || lower.contains("guide")
        || lower.contains("help")
        || query.contains("文档")
        || query.contains("帮助")
        || query.contains("代码管理")
    {
        "documentation".to_owned()
    } else if lower.contains("release") || lower.contains("changelog") {
        "release".to_owned()
    } else if lower.contains("news") || query.contains("新闻") || query.contains("公告") {
        "news".to_owned()
    } else {
        "general".to_owned()
    }
}

fn infer_freshness(query: &str) -> Option<String> {
    let lower = query.to_ascii_lowercase();
    if lower.contains("price")
        || lower.contains("pricing")
        || lower.contains("latest")
        || lower.contains("release")
        || lower.contains("news")
        || query.contains("价格")
        || query.contains("套餐")
        || query.contains("最新")
        || query.contains("新闻")
        || query.contains("公告")
    {
        Some("month".to_owned())
    } else {
        None
    }
}

fn apply_site_filters(query: &str, allowed_domains: &[String]) -> String {
    if allowed_domains.is_empty() {
        return query.to_owned();
    }
    let site_filters = allowed_domains
        .iter()
        .take(3)
        .map(|domain| format!("site:{}", domain.trim()))
        .collect::<Vec<_>>()
        .join(" OR ");
    format!("({site_filters}) {query}")
}

fn dedupe_query_specs(specs: Vec<SearchQuerySpec>, max_queries: usize) -> Vec<SearchQuerySpec> {
    let mut seen = BTreeSet::new();
    let mut deduped = Vec::new();
    for spec in specs {
        if seen.insert(spec.query.clone()) {
            deduped.push(spec);
        }
        if deduped.len() >= max_queries {
            break;
        }
    }
    deduped
}

fn contains_cjk(text: &str) -> bool {
    text.chars()
        .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch))
}

fn infer_language(query: &str) -> Option<String> {
    contains_cjk(query).then(|| "zh-CN".to_owned())
}

fn infer_region(query: &str) -> Option<String> {
    if contains_cjk(query) {
        Some("CN".to_owned())
    } else {
        None
    }
}

fn provider_enabled(config: &SearchRuntimeConfig, id: &str) -> bool {
    config
        .providers
        .get(id)
        .map(|provider| provider.enabled)
        .unwrap_or(false)
}

fn provider_config(config: &SearchRuntimeConfig, id: &str) -> SearchProviderConfig {
    config.providers.get(id).cloned().unwrap_or_default()
}

fn provider_weight(config: &SearchRuntimeConfig, id: &str) -> f64 {
    config
        .providers
        .get(id)
        .map(|provider| provider.weight)
        .unwrap_or(1.0)
}

fn searxng_search_url(endpoint: &str) -> Result<Url, url::ParseError> {
    let mut url = Url::parse(endpoint)?;
    if url.path().is_empty() || url.path() == "/" {
        url.set_path("search");
    }
    Ok(url)
}

fn provider_timeout(config: &SearchRuntimeConfig, id: &str) -> Duration {
    config
        .providers
        .get(id)
        .and_then(|provider| provider.timeout)
        .unwrap_or(config.max_provider_time)
}

fn should_circuit_break_provider(failure: &WebFailure) -> bool {
    matches!(
        failure.error_kind.as_str(),
        "provider_auth_missing"
            | "provider_auth_failed"
            | "provider_rate_limited"
            | "provider_timeout"
            | "provider_unhealthy"
            | "provider_http_error"
            | "provider_parse_failed"
    )
}

fn classify_provider_error(error: &str) -> WebErrorKind {
    let lower = error.to_ascii_lowercase();
    if lower.contains("invalid url") {
        WebErrorKind::InvalidUrl
    } else if lower.contains("unsupported url scheme") {
        WebErrorKind::UnsupportedUrlScheme
    } else if lower.contains("private network") {
        WebErrorKind::PrivateNetworkBlocked
    } else if lower.contains("timed out") {
        WebErrorKind::ProviderTimeout
    } else if lower.contains("status 429") || lower.contains("rate limit") {
        WebErrorKind::ProviderRateLimited
    } else if lower.contains("parse") {
        WebErrorKind::ProviderParseFailed
    } else {
        WebErrorKind::ProviderHttpError
    }
}

fn searxng_time_range(freshness: &str) -> Option<String> {
    match freshness.trim().to_ascii_lowercase().as_str() {
        "day" | "d" => Some("day".to_owned()),
        "week" | "w" => Some("week".to_owned()),
        "month" | "m" => Some("month".to_owned()),
        "year" | "y" => Some("year".to_owned()),
        _ => None,
    }
}

fn brave_language(language: &str) -> Option<String> {
    let normalized = language.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "" | "auto" => None,
        "zh" | "zh-cn" | "cn" => Some("zh-hans".to_owned()),
        "zh-tw" => Some("zh-hant".to_owned()),
        "en" | "en-us" | "us" => Some("en".to_owned()),
        other => Some(other.to_owned()),
    }
}

fn brave_region(region: &str) -> Option<String> {
    let normalized = region.trim().to_ascii_uppercase();
    match normalized.as_str() {
        "" | "AUTO" => None,
        "CN" | "ZH-CN" => Some("cn".to_owned()),
        "US" | "EN-US" => Some("us".to_owned()),
        "GB" | "UK" => Some("gb".to_owned()),
        other => Some(other.to_ascii_lowercase()),
    }
}

fn brave_freshness(freshness: &str) -> Option<String> {
    match freshness.trim().to_ascii_lowercase().as_str() {
        "" | "auto" => None,
        "day" | "d" | "24h" => Some("pd".to_owned()),
        "week" | "w" => Some("pw".to_owned()),
        "month" | "m" => Some("pm".to_owned()),
        "year" | "y" => Some("py".to_owned()),
        other => Some(other.to_owned()),
    }
}

fn non_empty(value: String) -> Option<String> {
    (!value.trim().is_empty()).then_some(value)
}
