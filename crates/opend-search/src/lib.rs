//! Reusable search engine for OpenD agents and tools.

pub mod api_spec;
pub mod client;
pub mod config;
pub mod engine;
pub mod local;
pub mod local_index;
pub mod parse;
pub mod score;
pub mod search;
pub mod state;
pub mod structured;
pub mod types;
pub mod url_policy;

pub use api_spec::{
    api_summary_to_value, extract_api_spec_from_page, extract_api_spec_from_url, ApiEndpoint,
    ApiSpecSummary,
};
pub use client::{FetchRequest, FetchResponse, WebClient};
pub use config::{
    default_provider_configs, provider_configured, provider_diagnosis, provider_effective_class,
    provider_general_search_capable, provider_ready, provider_tier, ProviderClass,
    SearchProviderConfig, SearchRuntimeConfig,
};
pub use engine::{
    classify_fetch_error, failure_metadata, plan_queries, source_id_from_url, url_from_source_id,
    BingHtmlProvider, BraveSearchProvider, CatalogSearchProvider, DuckDuckGoHtmlProvider,
    EvidenceLocator, EvidenceRecord, ExaSearchProvider, FirecrawlSearchProvider,
    ProviderCapabilities, ProviderSearchRequest, ProviderSearchResult, ResearchLimits,
    ResearchSourceRecord, SearchOrchestrator, SearchProvider, SearchQuerySpec,
    SearxngSearchProvider, SourceFetchStatus, SourceState, SourceTrust, TavilySearchProvider,
    WebErrorKind, WebFailure, WebResearchRequest, WebResearchResult, WebSearchEngine,
    WebSearchTelemetry,
};
pub use local::LocalDiscoveryProvider;
pub use local_index::{
    LocalIndexDocument, LocalIndexQuery, LocalIndexRegistration, LocalIndexUpsertStatus,
    LocalSearchIndex,
};
pub use parse::{parse_page, truncate, WebLink, WebPage};
pub use score::{rank_links, score_page, task_keywords, ScoredLink};
pub use search::{
    canonicalize_http_url, parse_bing_html, parse_duckduckgo_html, search_bing_html_with_endpoint,
    search_web, search_web_with_endpoint, BingHtmlSearchOptions, SerpSearchResult,
};
pub use state::{
    Evidence, ExploreFailure, ExploreLimits, QueueItem, SourceRecord, VisitRecord,
    WebExploreResult, WebExploreState,
};
pub use structured::{
    extract_structured, ApiEndpointExtractionSchema, FieldEvidence, MissingField,
    PricingExtractionSchema, PricingRecord, ProjectDiscoverySchema, StructuredExtractionRequest,
    StructuredExtractionResult,
};
pub use types::{
    ProjectCandidate, RetrievalPolicy, SearchBudget, SearchFilters, SearchMode, SearchOutputPolicy,
    SearchRequest, SearchResult, VerifiedClaim,
};
pub use url_policy::{
    allowed_by_domains, classify_url_policy, normalize_url, validate_fetch_url,
    NetworkPolicyDecision, UrlPolicyError,
};

pub type WebRuntimeConfig = SearchRuntimeConfig;
pub type WebSearchProviderRuntimeConfig = SearchProviderConfig;

#[cfg(test)]
mod tests;
