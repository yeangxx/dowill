use std::{collections::BTreeMap, time::Duration};

use serde::{Deserialize, Serialize};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_MAX_SOURCES: usize = 5;
const DEFAULT_MAX_PAGES: usize = 8;
const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(600);
const DEFAULT_RATE_LIMIT: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderClass {
    AgentAnswerSearch,
    SemanticSearch,
    SerpSearch,
    ScrapeRefinement,
    StructuredExtraction,
    RawCollection,
    SelfHostedMetasearch,
    LocalDiscovery,
    Catalog,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchRuntimeConfig {
    pub enabled: bool,
    pub user_agent: String,
    pub timeout: Duration,
    pub default_language: String,
    pub default_region: String,
    pub max_total_time: Duration,
    pub max_provider_time: Duration,
    pub max_fetch_time: Duration,
    pub max_sources: usize,
    pub max_pages: usize,
    pub cache_ttl: Duration,
    pub rate_limit: Duration,
    pub providers: BTreeMap<String, SearchProviderConfig>,
    pub browser_fallback_enabled: bool,
    pub browser_fallback_timeout: Duration,
    pub allow_private_network: bool,
    pub respect_robots: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchProviderConfig {
    pub enabled: bool,
    pub api_key: Option<String>,
    pub base_url: Option<String>,
    pub weight: f64,
    pub timeout: Option<Duration>,
    pub provider_class: Option<ProviderClass>,
}

impl Default for SearchRuntimeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            user_agent: "OpenD-Search/0.1 (+https://opend.local)".to_owned(),
            timeout: DEFAULT_TIMEOUT,
            default_language: "auto".to_owned(),
            default_region: "auto".to_owned(),
            max_total_time: Duration::from_secs(30),
            max_provider_time: Duration::from_secs(8),
            max_fetch_time: Duration::from_secs(12),
            max_sources: DEFAULT_MAX_SOURCES,
            max_pages: DEFAULT_MAX_PAGES,
            cache_ttl: DEFAULT_CACHE_TTL,
            rate_limit: DEFAULT_RATE_LIMIT,
            providers: default_provider_configs(),
            browser_fallback_enabled: false,
            browser_fallback_timeout: Duration::from_secs(20),
            allow_private_network: false,
            respect_robots: true,
        }
    }
}

impl Default for SearchProviderConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            api_key: None,
            base_url: None,
            weight: 1.0,
            timeout: None,
            provider_class: None,
        }
    }
}

pub fn default_provider_configs() -> BTreeMap<String, SearchProviderConfig> {
    let mut providers = BTreeMap::new();
    providers.insert(
        "duckduckgo_html".to_owned(),
        SearchProviderConfig {
            enabled: false,
            api_key: None,
            base_url: None,
            weight: 0.3,
            timeout: Some(Duration::from_secs(8)),
            provider_class: Some(ProviderClass::SerpSearch),
        },
    );
    providers.insert(
        "brave".to_owned(),
        SearchProviderConfig {
            enabled: false,
            api_key: None,
            base_url: Some("https://api.search.brave.com/res/v1/web/search".to_owned()),
            weight: 1.0,
            timeout: Some(Duration::from_secs(8)),
            provider_class: Some(ProviderClass::SerpSearch),
        },
    );
    providers.insert(
        "tavily".to_owned(),
        SearchProviderConfig {
            enabled: false,
            api_key: None,
            base_url: Some("https://api.tavily.com/search".to_owned()),
            weight: 1.0,
            timeout: Some(Duration::from_secs(8)),
            provider_class: Some(ProviderClass::AgentAnswerSearch),
        },
    );
    providers.insert(
        "exa".to_owned(),
        SearchProviderConfig {
            enabled: false,
            api_key: None,
            base_url: Some("https://api.exa.ai/search".to_owned()),
            weight: 0.9,
            timeout: Some(Duration::from_secs(8)),
            provider_class: Some(ProviderClass::SemanticSearch),
        },
    );
    providers.insert(
        "firecrawl".to_owned(),
        SearchProviderConfig {
            enabled: false,
            api_key: None,
            base_url: Some("https://api.firecrawl.dev/v2/search".to_owned()),
            weight: 0.9,
            timeout: Some(Duration::from_secs(8)),
            provider_class: Some(ProviderClass::ScrapeRefinement),
        },
    );
    providers.insert(
        "searxng".to_owned(),
        SearchProviderConfig {
            enabled: false,
            api_key: None,
            base_url: Some("http://localhost:8080".to_owned()),
            weight: 0.7,
            timeout: Some(Duration::from_secs(8)),
            provider_class: Some(ProviderClass::SelfHostedMetasearch),
        },
    );
    providers.insert(
        "local_discover".to_owned(),
        SearchProviderConfig {
            enabled: true,
            api_key: None,
            base_url: None,
            weight: 0.85,
            timeout: Some(Duration::from_secs(10)),
            provider_class: Some(ProviderClass::LocalDiscovery),
        },
    );
    providers.insert(
        "catalog".to_owned(),
        SearchProviderConfig {
            enabled: true,
            api_key: None,
            base_url: None,
            weight: 0.95,
            timeout: None,
            provider_class: Some(ProviderClass::Catalog),
        },
    );
    providers
}
