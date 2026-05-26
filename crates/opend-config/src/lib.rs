//! Configuration models and loading helpers.

use chrono::{DateTime, Utc};
use opend_protocol::{
    Action, AuthorizationLevel, EngineActionDefinition, GeneratedToolsLoadMode, PermissionDecision,
    PermissionMode, PermissionRequest, PermissionRisk, PermissionRule, PermissionRuleAction,
    PermissionRuleEffect, PermissionRuleScope, RunMode,
};
use serde::{ser::SerializeStruct, Deserialize, Serialize, Serializer};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};
use thiserror::Error;

pub type ConfigResult<T> = Result<T, ConfigError>;

pub const GLOBAL_CONFIG_RELATIVE_PATH: &str = ".opend/config.yaml";
pub const PROJECT_CONFIG_RELATIVE_PATH: &str = ".opend/config.yaml";
pub const ENV_PREFIX: &str = "OPEND_";
pub const ENV_SEPARATOR: &str = "__";
const OPENAI_DEFAULT_API_BASE: &str = "https://api.openai.com/v1";
const ANTHROPIC_DEFAULT_API_BASE: &str = "https://api.anthropic.com";

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config {path}: {source}")]
    Read {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse config {path}: {source}")]
    Parse {
        path: String,
        #[source]
        source: toml::de::Error,
    },
    #[error("failed to parse yaml config {path}: {source}")]
    ParseYaml {
        path: String,
        #[source]
        source: serde_yaml::Error,
    },
    #[error("failed to decode config: {0}")]
    Decode(#[from] serde_json::Error),
    #[error("home directory is unavailable")]
    HomeUnavailable,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub model: ModelConfig,
    #[serde(default)]
    pub tools: ToolConfig,
    #[serde(default)]
    pub capabilities: CapabilityConfig,
    #[serde(default)]
    pub permissions: PermissionConfig,
    #[serde(default)]
    pub context: ContextConfig,
    #[serde(default)]
    pub session: SessionConfig,
    #[serde(default)]
    pub artifacts: ArtifactConfig,
    #[serde(default)]
    pub hooks: HookConfig,
    #[serde(default)]
    pub agent: AgentConfig,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactConfig {
    pub inline_string_threshold_bytes: usize,
    pub argument_delta_threshold_bytes: usize,
    pub preview_bytes: usize,
    pub read_chunk_max_bytes: usize,
    pub append_chunk_max_bytes: usize,
    pub single_artifact_max_bytes: u64,
    pub per_session_quota_bytes: u64,
    pub total_quota_bytes: u64,
    pub event_jsonl_max_bytes: usize,
}

impl Default for ArtifactConfig {
    fn default() -> Self {
        Self {
            inline_string_threshold_bytes: 64 * 1024,
            argument_delta_threshold_bytes: 16 * 1024,
            preview_bytes: 8 * 1024,
            read_chunk_max_bytes: 1024 * 1024,
            append_chunk_max_bytes: 1024 * 1024,
            single_artifact_max_bytes: 50 * 1024 * 1024,
            per_session_quota_bytes: 256 * 1024 * 1024,
            total_quota_bytes: 2 * 1024 * 1024 * 1024,
            event_jsonl_max_bytes: 256 * 1024,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolConfig {
    #[serde(default)]
    pub builtins: BTreeMap<String, BuiltInToolConfig>,
    #[serde(default)]
    pub web: WebToolConfig,
    #[serde(default)]
    pub dynamic: DynamicToolSettings,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuiltInToolConfig {
    #[serde(default = "default_tool_enabled")]
    pub enabled: bool,
}

impl Default for BuiltInToolConfig {
    fn default() -> Self {
        Self {
            enabled: default_tool_enabled(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicToolSettings {
    #[serde(default)]
    pub enable_dynamic_tool_creation: bool,
    #[serde(default)]
    pub generated_tools_root_path: String,
    #[serde(default)]
    pub generated_tools_load_mode: GeneratedToolsLoadMode,
    #[serde(default = "default_allow_temporary_tools")]
    pub allow_temporary_tools: bool,
    #[serde(default)]
    pub allow_persistent_tools: bool,
    #[serde(default = "default_temporary_tool_ttl_hours")]
    pub temporary_tool_ttl_hours: u64,
    #[serde(default = "default_cleanup_temporary_tools_on_exit")]
    pub cleanup_temporary_tools_on_exit: bool,
    #[serde(default = "default_require_validation_before_load")]
    pub require_validation_before_load: bool,
}

impl Default for DynamicToolSettings {
    fn default() -> Self {
        Self {
            enable_dynamic_tool_creation: false,
            generated_tools_root_path: String::new(),
            generated_tools_load_mode: GeneratedToolsLoadMode::Manual,
            allow_temporary_tools: default_allow_temporary_tools(),
            allow_persistent_tools: false,
            temporary_tool_ttl_hours: default_temporary_tool_ttl_hours(),
            cleanup_temporary_tools_on_exit: default_cleanup_temporary_tools_on_exit(),
            require_validation_before_load: default_require_validation_before_load(),
        }
    }
}

fn default_allow_temporary_tools() -> bool {
    true
}

fn default_temporary_tool_ttl_hours() -> u64 {
    24
}

fn default_cleanup_temporary_tools_on_exit() -> bool {
    true
}

fn default_require_validation_before_load() -> bool {
    true
}

fn default_tool_enabled() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub directory: Option<PathBuf>,
    #[serde(default)]
    pub runtime_mode: CapabilityRuntimeMode,
    #[serde(default = "default_max_skill_depth")]
    pub max_skill_depth: u32,
    #[serde(default)]
    pub max_generated_skills_per_run: u32,
    #[serde(default)]
    pub max_generated_agents_per_run: u32,
    #[serde(default)]
    pub max_tool_drafts_per_run: u32,
}

impl Default for CapabilityConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            directory: None,
            runtime_mode: CapabilityRuntimeMode::Observe,
            max_skill_depth: default_max_skill_depth(),
            max_generated_skills_per_run: 0,
            max_generated_agents_per_run: 0,
            max_tool_drafts_per_run: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityRuntimeMode {
    Off,
    #[default]
    Observe,
    Assist,
    Orchestrate,
}

fn default_max_skill_depth() -> u32 {
    2
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebToolConfig {
    #[serde(default = "default_web_enabled")]
    pub enabled: bool,
    #[serde(default = "default_web_user_agent")]
    pub user_agent: String,
    #[serde(default = "default_web_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default = "default_web_language")]
    pub default_language: String,
    #[serde(default = "default_web_region")]
    pub default_region: String,
    #[serde(default = "default_web_max_total_time_ms")]
    pub max_total_time_ms: u64,
    #[serde(default = "default_web_max_provider_time_ms")]
    pub max_provider_time_ms: u64,
    #[serde(default = "default_web_max_fetch_time_ms")]
    pub max_fetch_time_ms: u64,
    #[serde(default = "default_web_max_sources")]
    pub max_sources: usize,
    #[serde(default = "default_web_max_pages")]
    pub max_pages: usize,
    #[serde(default = "default_web_cache_ttl_seconds")]
    pub cache_ttl_seconds: u64,
    #[serde(default = "default_web_rate_limit_ms")]
    pub rate_limit_ms: u64,
    #[serde(default = "default_web_providers")]
    pub providers: BTreeMap<String, WebSearchProviderConfig>,
    #[serde(default)]
    pub source_packs: BTreeMap<String, WebSourcePackConfig>,
    #[serde(default)]
    pub browser_fallback: WebBrowserFallbackConfig,
}

impl Default for WebToolConfig {
    fn default() -> Self {
        Self {
            enabled: default_web_enabled(),
            user_agent: default_web_user_agent(),
            timeout_ms: default_web_timeout_ms(),
            default_language: default_web_language(),
            default_region: default_web_region(),
            max_total_time_ms: default_web_max_total_time_ms(),
            max_provider_time_ms: default_web_max_provider_time_ms(),
            max_fetch_time_ms: default_web_max_fetch_time_ms(),
            max_sources: default_web_max_sources(),
            max_pages: default_web_max_pages(),
            cache_ttl_seconds: default_web_cache_ttl_seconds(),
            rate_limit_ms: default_web_rate_limit_ms(),
            providers: default_web_providers(),
            source_packs: BTreeMap::new(),
            browser_fallback: WebBrowserFallbackConfig::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebSearchProviderConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, skip_serializing)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default = "default_web_provider_weight")]
    pub weight: f64,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

impl Default for WebSearchProviderConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            api_key: None,
            base_url: None,
            weight: default_web_provider_weight(),
            timeout_ms: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSourcePackConfig {
    #[serde(default = "default_source_pack_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub roots: Vec<String>,
    #[serde(default = "default_source_pack_type")]
    pub source_type: String,
    #[serde(default = "default_source_pack_trust")]
    pub trust: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default = "default_source_pack_refresh_policy")]
    pub refresh_policy: String,
}

impl Default for WebSourcePackConfig {
    fn default() -> Self {
        Self {
            enabled: default_source_pack_enabled(),
            title: None,
            roots: Vec::new(),
            source_type: default_source_pack_type(),
            trust: default_source_pack_trust(),
            version: None,
            license: None,
            refresh_policy: default_source_pack_refresh_policy(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebBrowserFallbackConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_web_browser_fallback_timeout_ms")]
    pub timeout_ms: u64,
}

impl Default for WebBrowserFallbackConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            timeout_ms: default_web_browser_fallback_timeout_ms(),
        }
    }
}

fn default_web_enabled() -> bool {
    true
}

fn default_web_user_agent() -> String {
    "OpenD-WebTool/0.1 (+https://opend.local)".to_owned()
}

fn default_web_timeout_ms() -> u64 {
    15_000
}

fn default_web_language() -> String {
    "auto".to_owned()
}

fn default_web_region() -> String {
    "auto".to_owned()
}

fn default_web_max_total_time_ms() -> u64 {
    30_000
}

fn default_web_max_provider_time_ms() -> u64 {
    8_000
}

fn default_web_max_fetch_time_ms() -> u64 {
    12_000
}

fn default_web_max_sources() -> usize {
    5
}

fn default_web_max_pages() -> usize {
    8
}

fn default_web_cache_ttl_seconds() -> u64 {
    600
}

fn default_web_rate_limit_ms() -> u64 {
    500
}

fn default_web_provider_weight() -> f64 {
    1.0
}

fn default_source_pack_enabled() -> bool {
    true
}

fn default_source_pack_type() -> String {
    "docs_pack".to_owned()
}

fn default_source_pack_trust() -> String {
    "trusted_local".to_owned()
}

fn default_source_pack_refresh_policy() -> String {
    "manual".to_owned()
}

fn default_web_browser_fallback_timeout_ms() -> u64 {
    20_000
}

fn default_web_providers() -> BTreeMap<String, WebSearchProviderConfig> {
    let mut providers = BTreeMap::new();
    providers.insert(
        "duckduckgo_html".to_owned(),
        WebSearchProviderConfig {
            enabled: false,
            api_key: None,
            base_url: None,
            weight: 0.3,
            timeout_ms: Some(default_web_max_provider_time_ms()),
        },
    );
    providers.insert(
        "bing_html".to_owned(),
        WebSearchProviderConfig {
            enabled: true,
            api_key: None,
            base_url: None,
            weight: 0.35,
            timeout_ms: Some(default_web_max_provider_time_ms()),
        },
    );
    providers.insert(
        "brave".to_owned(),
        WebSearchProviderConfig {
            enabled: false,
            api_key: None,
            base_url: Some("https://api.search.brave.com/res/v1/web/search".to_owned()),
            weight: 1.0,
            timeout_ms: Some(default_web_max_provider_time_ms()),
        },
    );
    providers.insert(
        "tavily".to_owned(),
        WebSearchProviderConfig {
            enabled: false,
            api_key: None,
            base_url: None,
            weight: 1.0,
            timeout_ms: Some(default_web_max_provider_time_ms()),
        },
    );
    providers.insert(
        "exa".to_owned(),
        WebSearchProviderConfig {
            enabled: false,
            api_key: None,
            base_url: None,
            weight: 0.9,
            timeout_ms: Some(default_web_max_provider_time_ms()),
        },
    );
    providers.insert(
        "firecrawl".to_owned(),
        WebSearchProviderConfig {
            enabled: false,
            api_key: None,
            base_url: Some("https://api.firecrawl.dev/v2/search".to_owned()),
            weight: 0.9,
            timeout_ms: Some(default_web_max_provider_time_ms()),
        },
    );
    providers.insert(
        "searxng".to_owned(),
        WebSearchProviderConfig {
            enabled: false,
            api_key: None,
            base_url: Some("http://localhost:8080".to_owned()),
            weight: 0.7,
            timeout_ms: Some(default_web_max_provider_time_ms()),
        },
    );
    providers.insert(
        "local_discover".to_owned(),
        WebSearchProviderConfig {
            enabled: false,
            api_key: None,
            base_url: None,
            weight: 0.85,
            timeout_ms: Some(10_000),
        },
    );
    providers
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentConfig {
    /// Maximum number of *productive* tool-execution rounds per agent run.
    /// Narration retries and invalid-tool-call overhead do not count against this budget.
    ///
    /// 100 is sufficient for virtually all real-world tasks.
    /// For very large codebases or long multi-step automations, increase this value:
    ///
    /// ```yaml
    /// agent:
    ///   max_iterations: 200
    /// ```
    #[serde(default = "default_max_iterations")]
    pub max_iterations: usize,
    #[serde(default)]
    pub run_mode: RunMode,
}

fn default_max_iterations() -> usize {
    100
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            max_iterations: default_max_iterations(),
            run_mode: RunMode::Auto,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelConfig {
    #[serde(default)]
    pub active_provider: Option<String>,
    #[serde(default)]
    pub active_model: Option<String>,
    #[serde(default)]
    pub providers: BTreeMap<String, ProviderConfig>,
    #[serde(default)]
    pub router: BTreeMap<String, String>,
    #[serde(default)]
    pub pricing: BTreeMap<String, ModelPricingConfig>,
}

impl ModelConfig {
    pub fn resolved(&self) -> ResolvedModelConfig {
        let provider_name = self
            .active_provider
            .as_deref()
            .or_else(|| self.providers.keys().next().map(|s| s.as_str()))
            .unwrap_or("");
        let provider = self.providers.get(provider_name);

        let (provider_cfg, model_name) = match provider {
            Some(p) => {
                let mn = self
                    .active_model
                    .as_deref()
                    .or_else(|| p.models.keys().next().map(|s| s.as_str()))
                    .unwrap_or("");
                (p, mn.to_owned())
            }
            None => (
                &ProviderConfig::default(),
                self.active_model.clone().unwrap_or_default(),
            ),
        };

        let variant = provider_cfg
            .models
            .get(&model_name)
            .or_else(|| provider_cfg.models.values().next());

        let compatibility = variant
            .map(|variant| provider_cfg.compatibility.merged(&variant.compatibility))
            .unwrap_or_else(|| provider_cfg.compatibility.clone());

        ResolvedModelConfig {
            default: if model_name.is_empty() {
                "gpt-4o".to_owned()
            } else {
                model_name
            },
            provider: provider_cfg.kind.clone(),
            credential_provider: provider_cfg.credential_provider.clone(),
            api_base: provider_cfg.api_base.clone(),
            api_key: provider_cfg.api_key.clone(),
            compatibility,
            temperature: variant.and_then(|v| v.temperature).unwrap_or(0.0),
            max_tokens: variant.and_then(|v| v.max_tokens).unwrap_or(4096),
            http: provider_cfg.http.clone(),
            timeout_secs: provider_cfg.timeout_secs,
            stream_chunk_timeout_secs: provider_cfg.stream_chunk_timeout_secs,
            max_retries: provider_cfg.max_retries,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProviderConfig {
    #[serde(default)]
    pub kind: ModelProviderKind,
    #[serde(default)]
    pub api_base: Option<String>,
    #[serde(default, skip_serializing)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub credential_provider: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "ProviderCompatibilityConfig::is_default")]
    pub compatibility: ProviderCompatibilityConfig,
    #[serde(default)]
    pub http: Option<HttpModelTemplate>,
    #[serde(default)]
    pub models: BTreeMap<String, ModelVariant>,
    /// Overall request timeout in seconds. Defaults to 120.
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// Maximum seconds to wait between stream chunks. Defaults to 120.
    #[serde(default)]
    pub stream_chunk_timeout_secs: Option<u64>,
    /// Maximum number of retry attempts on transient errors. Defaults to 3.
    #[serde(default)]
    pub max_retries: Option<usize>,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            kind: ModelProviderKind::OpenAiResponses,
            api_base: None,
            api_key: None,
            credential_provider: None,
            compatibility: ProviderCompatibilityConfig::default(),
            http: None,
            models: BTreeMap::new(),
            timeout_secs: None,
            stream_chunk_timeout_secs: None,
            max_retries: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCompatibilityConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_instructions: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_temperature: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_max_tokens: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_stream_options: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_tool_choice: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_schema: Option<ToolSchemaCompatibility>,
}

impl ProviderCompatibilityConfig {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub fn merged(&self, override_config: &Self) -> Self {
        Self {
            endpoint_path: override_config
                .endpoint_path
                .clone()
                .or_else(|| self.endpoint_path.clone()),
            instructions: override_config
                .instructions
                .clone()
                .or_else(|| self.instructions.clone()),
            auto_instructions: override_config.auto_instructions.or(self.auto_instructions),
            include_temperature: override_config
                .include_temperature
                .or(self.include_temperature),
            include_max_tokens: override_config
                .include_max_tokens
                .or(self.include_max_tokens),
            include_stream_options: override_config
                .include_stream_options
                .or(self.include_stream_options),
            include_tool_choice: override_config
                .include_tool_choice
                .or(self.include_tool_choice),
            tool_schema: override_config.tool_schema.or(self.tool_schema),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolSchemaCompatibility {
    Strict,
    Compatible,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelVariant {
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    #[serde(skip_serializing_if = "ProviderCompatibilityConfig::is_default")]
    pub compatibility: ProviderCompatibilityConfig,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelProviderKind {
    #[serde(
        rename = "openai-compatible",
        alias = "openai_compatible",
        alias = "openai"
    )]
    OpenAiCompatible,
    #[serde(rename = "custom-http", alias = "custom_http", alias = "http")]
    CustomHttp,
    #[default]
    #[serde(rename = "openai-responses", alias = "openai_responses")]
    OpenAiResponses,
    #[serde(rename = "anthropic", alias = "Anthropic")]
    Anthropic,
}

impl ModelProviderKind {
    pub fn credential_provider_name(&self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "openai-compatible",
            Self::CustomHttp => "custom-http",
            Self::OpenAiResponses => "openai-responses",
            Self::Anthropic => "anthropic",
        }
    }

    pub fn request_protocol(&self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "openai-compatible-chat-completions",
            Self::CustomHttp => "custom-http-template",
            Self::OpenAiResponses => "openai-responses",
            Self::Anthropic => "anthropic-messages",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HttpModelTemplate {
    #[serde(default = "default_http_method")]
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub body: Value,
    #[serde(default)]
    pub response: HttpModelResponseMapping,
}

impl Default for HttpModelTemplate {
    fn default() -> Self {
        Self {
            method: default_http_method(),
            url: String::new(),
            headers: BTreeMap::new(),
            body: Value::Object(Map::new()),
            response: HttpModelResponseMapping::default(),
        }
    }
}

fn default_http_method() -> String {
    "POST".to_owned()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpModelResponseMapping {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub tool_calls: Option<String>,
    #[serde(default)]
    pub finish_reason: Option<String>,
    #[serde(default)]
    pub input_tokens: Option<String>,
    #[serde(default)]
    pub output_tokens: Option<String>,
    #[serde(default)]
    pub total_tokens: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelPricingConfig {
    pub input_per_million: f64,
    pub output_per_million: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedModelConfig {
    pub default: String,
    pub provider: ModelProviderKind,
    pub credential_provider: Option<String>,
    pub api_base: Option<String>,
    pub api_key: Option<String>,
    pub compatibility: ProviderCompatibilityConfig,
    pub temperature: f32,
    pub max_tokens: u32,
    pub http: Option<HttpModelTemplate>,
    pub timeout_secs: Option<u64>,
    pub stream_chunk_timeout_secs: Option<u64>,
    pub max_retries: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderSummary {
    pub name: String,
    pub kind: ModelProviderKind,
    pub credential_provider: Option<String>,
    #[serde(default)]
    pub effective_credential_provider: String,
    pub api_base: Option<String>,
    #[serde(default)]
    pub request_protocol: String,
    pub request_url: Option<String>,
    #[serde(default)]
    pub auth_strategy: String,
    pub has_api_key: bool,
    pub active: bool,
    pub models: Vec<ModelVariantSummary>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelVariantSummary {
    pub name: String,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelDiagnostic {
    pub severity: DiagnosticSeverity,
    pub code: String,
    pub summary: String,
    pub recommended_fix: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCalibrationPatch {
    pub active_provider: Option<String>,
    pub active_model: Option<String>,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelDiagnosticReport {
    pub active_provider: Option<String>,
    pub active_model: Option<String>,
    pub provider: ModelProviderKind,
    pub credential_provider: Option<String>,
    #[serde(default)]
    pub effective_credential_provider: String,
    pub resolved_model: String,
    pub api_base: Option<String>,
    #[serde(default)]
    pub request_protocol: String,
    pub request_url: Option<String>,
    #[serde(default)]
    pub auth_strategy: String,
    pub temperature: String,
    pub max_tokens: u32,
    pub credential_source: String,
    pub providers: Vec<ProviderSummary>,
    pub diagnostics: Vec<ModelDiagnostic>,
    pub calibration: Option<ModelCalibrationPatch>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ErrorDiagnostic {
    pub category: String,
    pub summary: String,
    pub likely_cause: String,
    pub recommended_fix: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_config_path: Option<String>,
}

impl Serialize for ErrorDiagnostic {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let field_count = 5
            + usize::from(self.config_path.is_some())
            + usize::from(self.global_config_path.is_some());
        let mut state = serializer.serialize_struct("ErrorDiagnostic", field_count)?;
        state.serialize_field("category", &self.category)?;
        state.serialize_field("taxonomy", error_taxonomy_for_category(&self.category))?;
        state.serialize_field("summary", &self.summary)?;
        state.serialize_field("likely_cause", &self.likely_cause)?;
        state.serialize_field("recommended_fix", &self.recommended_fix)?;
        if let Some(config_path) = &self.config_path {
            state.serialize_field("config_path", config_path)?;
        }
        if let Some(global_config_path) = &self.global_config_path {
            state.serialize_field("global_config_path", global_config_path)?;
        }
        state.end()
    }
}

pub fn error_taxonomy_for_category(category: &str) -> &'static str {
    match category {
        "auth" | "authz" | "model" | "model_not_found" | "provider" | "upstream_auth" => "model",
        "tool" | "tool_schema" | "repeated_tool_failure" | "malformed_response" => "tool",
        "permission" => "permission",
        "active_run" | "session" => "session",
        "config" => "config",
        "model_protocol" | "tool_call_protocol" | "protocol" => "protocol",
        "timeout" | "max_iterations" => "timeout",
        "cancellation" => "cancellation",
        _ => "unknown",
    }
}

pub fn provider_summaries(config: &AppConfig) -> Vec<ProviderSummary> {
    let active_provider = config.model.active_provider.as_deref();
    let active_model = config.model.active_model.as_deref();
    config
        .model
        .providers
        .iter()
        .map(|(name, provider)| ProviderSummary {
            name: name.clone(),
            kind: provider.kind.clone(),
            credential_provider: provider.credential_provider.clone(),
            effective_credential_provider: effective_credential_provider(
                &provider.kind,
                provider.credential_provider.as_deref(),
            ),
            api_base: provider.api_base.clone(),
            request_protocol: provider.kind.request_protocol().to_owned(),
            request_url: provider_request_url(
                &provider.kind,
                provider.api_base.as_deref(),
                summary_model_name(
                    provider,
                    active_provider == Some(name.as_str()),
                    active_model,
                ),
                provider.http.as_ref(),
                &provider.compatibility,
                summary_temperature(provider),
                summary_max_tokens(provider),
            ),
            auth_strategy: auth_strategy(&provider.kind, provider.http.as_ref()).to_owned(),
            has_api_key: provider.api_key.is_some(),
            active: active_provider == Some(name.as_str()),
            models: provider
                .models
                .keys()
                .map(|model_name| ModelVariantSummary {
                    name: model_name.clone(),
                    active: active_provider == Some(name.as_str())
                        && active_model == Some(model_name.as_str()),
                })
                .collect(),
        })
        .collect()
}

fn summary_model_name<'a>(
    provider: &'a ProviderConfig,
    active: bool,
    active_model: Option<&'a str>,
) -> &'a str {
    if active {
        if let Some(model) = active_model {
            return model;
        }
    }
    provider
        .models
        .keys()
        .next()
        .map(|model| model.as_str())
        .unwrap_or("gpt-4o")
}

fn summary_temperature(provider: &ProviderConfig) -> f32 {
    provider
        .models
        .values()
        .next()
        .and_then(|variant| variant.temperature)
        .unwrap_or(0.0)
}

fn summary_max_tokens(provider: &ProviderConfig) -> u32 {
    provider
        .models
        .values()
        .next()
        .and_then(|variant| variant.max_tokens)
        .unwrap_or(4096)
}

fn effective_credential_provider(kind: &ModelProviderKind, configured: Option<&str>) -> String {
    configured
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| kind.credential_provider_name())
        .to_owned()
}

fn auth_strategy(kind: &ModelProviderKind, http: Option<&HttpModelTemplate>) -> &'static str {
    match kind {
        ModelProviderKind::OpenAiCompatible | ModelProviderKind::OpenAiResponses => {
            "bearer_api_key"
        }
        ModelProviderKind::Anthropic => "x-api-key",
        ModelProviderKind::CustomHttp => {
            if http.is_some_and(|template| {
                template.headers.keys().any(|name| {
                    name.eq_ignore_ascii_case("authorization")
                        || name.eq_ignore_ascii_case("x-api-key")
                        || name.eq_ignore_ascii_case("api-key")
                })
            }) {
                "custom_template_header"
            } else {
                "custom_template_or_bearer_api_key"
            }
        }
    }
}

fn provider_request_url(
    kind: &ModelProviderKind,
    api_base: Option<&str>,
    model: &str,
    http: Option<&HttpModelTemplate>,
    compatibility: &ProviderCompatibilityConfig,
    temperature: f32,
    max_tokens: u32,
) -> Option<String> {
    match kind {
        ModelProviderKind::OpenAiCompatible => Some(join_endpoint(
            api_base.unwrap_or(OPENAI_DEFAULT_API_BASE),
            compatibility
                .endpoint_path
                .as_deref()
                .unwrap_or("chat/completions"),
        )),
        ModelProviderKind::OpenAiResponses => Some(join_endpoint(
            api_base.unwrap_or(OPENAI_DEFAULT_API_BASE),
            compatibility
                .endpoint_path
                .as_deref()
                .unwrap_or("responses"),
        )),
        ModelProviderKind::Anthropic => Some(join_endpoint(
            api_base.unwrap_or(ANTHROPIC_DEFAULT_API_BASE),
            "v1/messages",
        )),
        ModelProviderKind::CustomHttp => http.map(|template| {
            render_diagnostic_template_url(
                &template.url,
                api_base.unwrap_or_default(),
                model,
                temperature,
                max_tokens,
            )
        }),
    }
}

fn join_endpoint(api_base: &str, endpoint: &str) -> String {
    let base = api_base.trim_end_matches('/');
    let endpoint = endpoint.trim().trim_start_matches('/');
    if endpoint.is_empty() {
        base.to_owned()
    } else {
        format!("{base}/{endpoint}")
    }
}

fn render_diagnostic_template_url(
    template: &str,
    api_base: &str,
    model: &str,
    temperature: f32,
    max_tokens: u32,
) -> String {
    let mut output = template.to_owned();
    for (needle, replacement) in [
        ("{{api_base}}", api_base.to_owned()),
        ("{{model}}", model.to_owned()),
        ("{{temperature}}", temperature.to_string()),
        ("{{max_tokens}}", max_tokens.to_string()),
        ("{{api_key}}", "[REDACTED]".to_owned()),
        ("{{messages}}", "<messages>".to_owned()),
        ("{{messages_json}}", "<messages>".to_owned()),
        ("{{tools}}", "<tools>".to_owned()),
        ("{{tools_json}}", "<tools>".to_owned()),
    ] {
        output = output.replace(needle, &replacement);
    }
    output
}

pub fn diagnose_model_config(
    config: &AppConfig,
    credential_source: impl Into<String>,
    tools: &[EngineActionDefinition],
) -> ModelDiagnosticReport {
    let resolved = config.model.resolved();
    let credential_source = credential_source.into();
    let mut diagnostics = Vec::new();
    let mut calibration = None;

    if let Some(active_provider) = &config.model.active_provider {
        if !config.model.providers.contains_key(active_provider) {
            let suggested = config.model.providers.keys().next().cloned();
            let recommended_fix = suggested
                .as_ref()
                .map(|name| format!("set model.active_provider to {name}"))
                .unwrap_or_else(|| {
                    "remove model.active_provider or add a matching provider".to_owned()
                });
            diagnostics.push(ModelDiagnostic {
                severity: DiagnosticSeverity::Warning,
                code: "active_provider_missing".to_owned(),
                summary: format!("active_provider `{active_provider}` does not exist"),
                recommended_fix: recommended_fix.clone(),
            });
            if let Some(suggested_provider) = suggested {
                let suggested_model = config
                    .model
                    .providers
                    .get(&suggested_provider)
                    .and_then(|p| p.models.keys().next().cloned());
                calibration = Some(ModelCalibrationPatch {
                    active_provider: Some(suggested_provider),
                    active_model: suggested_model,
                    reason: "active provider is missing".to_owned(),
                });
            }
        }
    }

    if let (Some(active_provider), Some(active_model)) =
        (&config.model.active_provider, &config.model.active_model)
    {
        if let Some(provider) = config.model.providers.get(active_provider) {
            if !provider.models.is_empty() && !provider.models.contains_key(active_model) {
                let suggested_model = provider.models.keys().next().cloned();
                diagnostics.push(ModelDiagnostic {
                    severity: DiagnosticSeverity::Warning,
                    code: "active_model_missing".to_owned(),
                    summary: format!(
                        "active_model `{active_model}` is not listed under provider `{active_provider}`"
                    ),
                    recommended_fix: suggested_model
                        .as_ref()
                        .map(|model| format!("set model.active_model to {model}"))
                        .unwrap_or_else(|| "add the model under the active provider".to_owned()),
                });
                if calibration.is_none() {
                    calibration = Some(ModelCalibrationPatch {
                        active_provider: Some(active_provider.clone()),
                        active_model: suggested_model,
                        reason: "active model is missing from the active provider".to_owned(),
                    });
                }
            }
        }
    }

    if matches!(
        resolved.provider,
        ModelProviderKind::OpenAiCompatible
            | ModelProviderKind::OpenAiResponses
            | ModelProviderKind::Anthropic
    ) && credential_source == "missing"
        && resolved.api_key.as_deref().unwrap_or_default().is_empty()
    {
        diagnostics.push(ModelDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: "credential_missing".to_owned(),
            summary: "model API credential is missing".to_owned(),
            recommended_fix:
                "set credential with `opend credentials set` or configure model api_key".to_owned(),
        });
    }

    if matches!(resolved.provider, ModelProviderKind::CustomHttp) && resolved.http.is_none() {
        diagnostics.push(ModelDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: "custom_http_template_missing".to_owned(),
            summary: "custom-http provider is missing model.http request template".to_owned(),
            recommended_fix:
                "configure model.providers.<name>.http.url, body, and response mappings".to_owned(),
        });
    }

    for tool in tools {
        let schema = &tool.input_schema;
        let has_properties = schema
            .get("properties")
            .and_then(Value::as_object)
            .is_some();
        if schema.get("type").and_then(Value::as_str) != Some("object") || !has_properties {
            diagnostics.push(ModelDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: "tool_schema_invalid".to_owned(),
                summary: format!("tool `{}` has an OpenAI-incompatible schema", tool.name),
                recommended_fix: "add object properties to the tool parameters schema".to_owned(),
            });
        }
    }

    let effective_credential_provider =
        effective_credential_provider(&resolved.provider, resolved.credential_provider.as_deref());
    let request_protocol = resolved.provider.request_protocol().to_owned();
    let request_url = provider_request_url(
        &resolved.provider,
        resolved.api_base.as_deref(),
        &resolved.default,
        resolved.http.as_ref(),
        &resolved.compatibility,
        resolved.temperature,
        resolved.max_tokens,
    );
    let auth_strategy = auth_strategy(&resolved.provider, resolved.http.as_ref()).to_owned();

    ModelDiagnosticReport {
        active_provider: config.model.active_provider.clone(),
        active_model: config.model.active_model.clone(),
        provider: resolved.provider,
        credential_provider: resolved.credential_provider,
        effective_credential_provider,
        resolved_model: resolved.default,
        api_base: resolved.api_base,
        request_protocol,
        request_url,
        auth_strategy,
        temperature: resolved.temperature.to_string(),
        max_tokens: resolved.max_tokens,
        credential_source,
        providers: provider_summaries(config),
        diagnostics,
        calibration,
    }
}

pub fn explain_error_text(
    text: &str,
    config_path: Option<String>,
    global_config_path: Option<String>,
) -> ErrorDiagnostic {
    let lower = text.to_ascii_lowercase();
    let config_path = config_path.map(|path| display_path(Path::new(&path)));
    let global_config_path = global_config_path.map(|path| display_path(Path::new(&path)));
    if lower.contains("active run") || lower.contains("already has an active") {
        ErrorDiagnostic {
            category: "active_run".to_owned(),
            summary: "A run is already in progress for this session.".to_owned(),
            likely_cause: "The previous agent run has not finished yet. Only one run can be active per session at a time.".to_owned(),
            recommended_fix: "Wait for the current run to complete, or cancel it before sending a new message.".to_owned(),
            config_path,
            global_config_path,
        }
    } else if lower.contains("cancelled")
        || lower.contains("canceled")
        || lower.contains("cancellation")
    {
        ErrorDiagnostic {
            category: "cancellation".to_owned(),
            summary: "The operation was cancelled before it finished.".to_owned(),
            likely_cause:
                "The user, runtime, or host process cancelled an in-flight model request, tool call, or agent run."
                    .to_owned(),
            recommended_fix:
                "If this was intentional, no action is needed. Otherwise retry and inspect the latest session logs for the cancellation source."
                    .to_owned(),
            config_path,
            global_config_path,
        }
    } else if lower.contains("timed out") || lower.contains("timeout") {
        ErrorDiagnostic {
            category: "timeout".to_owned(),
            summary: "The operation timed out before it finished.".to_owned(),
            likely_cause:
                "A model request, local command, permission wait, or agent run exceeded its configured deadline."
                    .to_owned(),
            recommended_fix:
                "Retry the run, then inspect the latest session logs for the slow step if it repeats."
                    .to_owned(),
            config_path,
            global_config_path,
        }
    } else if lower.contains("session not found")
        || lower.contains("no session found")
        || lower.contains("failed to load session")
        || lower.contains("session store")
    {
        ErrorDiagnostic {
            category: "session".to_owned(),
            summary: "The session state could not be loaded or resolved.".to_owned(),
            likely_cause:
                "The requested session id does not exist, the session store is unavailable, or the session bundle is invalid."
                    .to_owned(),
            recommended_fix:
                "Run `opend sessions` to choose a valid session, or inspect the configured session save directory."
                    .to_owned(),
            config_path,
            global_config_path,
        }
    } else if lower.contains("unknown config key")
        || lower.contains("failed to read config")
        || lower.contains("failed to parse config")
        || lower.contains("failed to decode config")
        || lower.contains("config path")
    {
        ErrorDiagnostic {
            category: "config".to_owned(),
            summary: "Configuration could not be read or applied.".to_owned(),
            likely_cause:
                "A config file is missing, malformed, or contains an unsupported key for this build."
                    .to_owned(),
            recommended_fix:
                "Run `opend doctor` and fix the reported config path, key, or YAML syntax."
                    .to_owned(),
            config_path,
            global_config_path,
        }
    } else if lower.contains("invalid schema")
        || lower.contains("function") && lower.contains("schema")
    {
        ErrorDiagnostic {
            category: "tool_schema".to_owned(),
            summary: "Model provider rejected the tool/function schema.".to_owned(),
            likely_cause: "A tool parameters schema is missing object properties or uses an incompatible shape.".to_owned(),
            recommended_fix: "Run `opend model doctor`; update to the latest build or disable the incompatible tool.".to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("reasoning_content") && lower.contains("thinking mode") {
        ErrorDiagnostic {
            category: "model_protocol".to_owned(),
            summary: "Model provider rejected the conversation state replay.".to_owned(),
            likely_cause:
                "The active thinking model requires assistant reasoning_content from earlier turns to be preserved and sent back on follow-up requests."
                    .to_owned(),
            recommended_fix:
                "Retry with the latest build so assistant reasoning_content is preserved in session history and replayed to the provider."
                    .to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("expected an id that begins with 'fc'")
        || lower.contains("expected an id that begins with \"fc\"")
    {
        ErrorDiagnostic {
            category: "model_protocol".to_owned(),
            summary: "Model provider rejected the Responses tool-call replay.".to_owned(),
            likely_cause:
                "A chat-completions style tool call id was replayed as a Responses function_call item id instead of only as the call_id correlation value."
                    .to_owned(),
            recommended_fix:
                "Retry with the latest build so non-Responses function_call item ids are omitted while call_id correlation is preserved."
                    .to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("engine_call_id")
        && lower.contains("mismatch")
        && lower.contains("message format")
    {
        ErrorDiagnostic {
            category: "model_protocol".to_owned(),
            summary: "Model provider rejected the tool-call result replay.".to_owned(),
            likely_cause:
                "A tool result was replayed with a correlation id that did not match the assistant tool_call id required by chat-completions providers."
                    .to_owned(),
            recommended_fix:
                "Retry with the latest build so chat-completions requests normalize tool result ids while preserving Responses call_id correlation."
                    .to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("upstream authentication failed")
        || lower.contains("upstream_error") && lower.contains("authentication")
    {
        ErrorDiagnostic {
            category: "upstream_auth".to_owned(),
            summary: "The configured model relay reported upstream authentication failure."
                .to_owned(),
            likely_cause:
                "The active api_base accepted the request but its upstream credential, quota, or relay account is invalid. Check the global config file for the correct api_base and api_key."
                    .to_owned(),
            recommended_fix:
                "Check the global config file for the correct api_base and api_key. Ensure your API key is valid and has sufficient quota.".to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("401") || lower.contains("unauthorized") {
        ErrorDiagnostic {
            category: "auth".to_owned(),
            summary: "Model provider rejected the credential.".to_owned(),
            likely_cause:
                "The API key is missing, expired, shadowed by the active credential provider, or not accepted by the active provider request URL."
                    .to_owned(),
            recommended_fix:
                "Run `opend model doctor` to confirm active_provider, request_url, and credential_provider; then set a valid key with `opend credentials set` or update the provider api_key/api_base."
                    .to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("403") || lower.contains("forbidden") {
        ErrorDiagnostic {
            category: "authz".to_owned(),
            summary: "Model provider denied access.".to_owned(),
            likely_cause: "The key does not have permission for the selected model or endpoint."
                .to_owned(),
            recommended_fix: "Choose an allowed model/profile or update provider permissions."
                .to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("404") || lower.contains("model not found") {
        ErrorDiagnostic {
            category: "model_not_found".to_owned(),
            summary: "The configured model was not found.".to_owned(),
            likely_cause: "The model name, provider protocol, or request URL is wrong for the active provider.".to_owned(),
            recommended_fix: "Run `opend model doctor` and set model.active_provider/active_model/api_base to a known working value.".to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("no tool output found") {
        ErrorDiagnostic {
            category: "tool_call_protocol".to_owned(),
            summary: "Model provider expected a tool result that was not sent.".to_owned(),
            likely_cause:
                "A previous assistant message contained a tool call, but the next model request did not include the matching tool output message."
                    .to_owned(),
            recommended_fix:
                "Retry the run with the latest build; if it repeats, start a fresh session or inspect the session timeline for a missing tool result."
                    .to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("model error")
        || lower.contains("model request")
        || lower.contains("model stream")
        || lower.contains("model provider")
    {
        ErrorDiagnostic {
            category: "model".to_owned(),
            summary: "A model call failed.".to_owned(),
            likely_cause:
                "The provider request failed, the stream ended unexpectedly, or the active model returned an unusable response."
                    .to_owned(),
            recommended_fix:
                "Run `opend model doctor`; if provider settings are valid, retry with a fresh session or a compatible model."
                    .to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("invalid protocol")
        || lower.contains("protocol error")
        || lower.contains("protocol json")
    {
        ErrorDiagnostic {
            category: "protocol".to_owned(),
            summary: "A protocol payload was invalid or incompatible.".to_owned(),
            likely_cause:
                "A runtime event, model replay item, or tool payload did not match the expected protocol contract."
                    .to_owned(),
            recommended_fix:
                "Retry with the latest build. If it repeats, export the session and inspect the event log around the failing protocol payload."
                    .to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("active_provider") || lower.contains("provider") {
        ErrorDiagnostic {
            category: "provider".to_owned(),
            summary: "Model provider configuration looks inconsistent.".to_owned(),
            likely_cause:
                "The active provider may not exist or may be missing model/api_base settings."
                    .to_owned(),
            recommended_fix:
                "Run `opend model calibrate --apply` to apply the suggested provider fix."
                    .to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("permission denied") {
        ErrorDiagnostic {
            category: "permission".to_owned(),
            summary: "A tool call was denied by permissions.".to_owned(),
            likely_cause: "The requested action needs explicit approval or is classified as dangerous.".to_owned(),
            recommended_fix: "Review the permission prompt, use session allow when appropriate, or change permission mode intentionally.".to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("max iterations") || lower.contains("max_iterations") {
        ErrorDiagnostic {
            category: "max_iterations".to_owned(),
            summary: "The agent ran out of allowed tool-call iterations.".to_owned(),
            likely_cause: "The model kept calling tools without completing the task within the iteration limit. This can happen when tools keep failing, the model is confused about available tools, or the task is too complex for one run.".to_owned(),
            recommended_fix: "Check the session timeline for the failing tool calls. If the model was calling unknown or empty-named tools, try a different model provider. If the task is genuinely complex, consider breaking it into smaller steps.".to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("failed") && lower.contains("identical arguments") {
        ErrorDiagnostic {
            category: "repeated_tool_failure".to_owned(),
            summary: "The same tool call with identical arguments failed repeatedly.".to_owned(),
            likely_cause: "The tool kept failing for the same reason and the model did not adapt its approach.".to_owned(),
            recommended_fix: "Check the session timeline for the specific error. The tool arguments or the target path/command may be fundamentally incorrect.".to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("malformed") || lower.contains("empty name") {
        ErrorDiagnostic {
            category: "malformed_response".to_owned(),
            summary: "The model returned an invalid tool call.".to_owned(),
            likely_cause: "The model provider returned a tool call without a function name, possibly because it does not fully support function calling or the response was truncated.".to_owned(),
            recommended_fix: "Try a different model provider that fully supports OpenAI function calling, or switch to a model with better tool-use capabilities.".to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("tool") {
        ErrorDiagnostic {
            category: "tool".to_owned(),
            summary: "A tool call failed.".to_owned(),
            likely_cause: "Tool arguments, path boundaries, or local command execution failed."
                .to_owned(),
            recommended_fix:
                "Check the timeline/logs for the failing tool and rerun with corrected arguments."
                    .to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else {
        ErrorDiagnostic {
            category: "unknown".to_owned(),
            summary: "OpenD could not classify this error precisely.".to_owned(),
            likely_cause: "The error does not match a known local diagnostic rule.".to_owned(),
            recommended_fix: "Run `opend doctor` and inspect the latest session logs.".to_owned(),
            config_path,
            global_config_path,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionConfig {
    pub mode: PermissionMode,
    #[serde(default)]
    pub authorization_level: AuthorizationLevel,
    #[serde(default)]
    pub auto_allow: Vec<String>,
    #[serde(default)]
    pub denied_commands: Vec<String>,
    #[serde(default)]
    pub rules: Vec<PermissionRule>,
}

pub const DEFAULT_DENIED_COMMAND_PATTERNS: &[&str] = &[
    "rm -rf /",
    "rm -rf ~",
    "sudo rm",
    "mkfs",
    "dd if=",
    "del /f /s /q",
    "format ",
];

pub fn default_denied_command_patterns() -> Vec<String> {
    DEFAULT_DENIED_COMMAND_PATTERNS
        .iter()
        .map(|pattern| (*pattern).to_owned())
        .collect()
}

impl Default for PermissionConfig {
    fn default() -> Self {
        Self {
            mode: PermissionMode::Ask,
            authorization_level: AuthorizationLevel::Auto,
            auto_allow: vec![
                "read_file".to_owned(),
                "list_directory".to_owned(),
                "project_graph".to_owned(),
                "symbol_search".to_owned(),
                "code_index".to_owned(),
                "search_files".to_owned(),
                "find_files".to_owned(),
            ],
            denied_commands: default_denied_command_patterns(),
            rules: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionRuleMatch {
    pub rule_id: String,
    pub effect: PermissionRuleEffect,
    pub scope: PermissionRuleScope,
    pub decision: PermissionDecision,
}

pub fn evaluate_permission_rules(
    request: &PermissionRequest,
    rules: &[PermissionRule],
    now: DateTime<Utc>,
) -> Option<PermissionRuleMatch> {
    let mut allow_match = None;
    for rule in rules {
        if !permission_rule_matches(request, rule, now) {
            continue;
        }
        let matched = PermissionRuleMatch {
            rule_id: rule.id.clone(),
            effect: rule.effect,
            scope: rule.scope,
            decision: match rule.effect {
                PermissionRuleEffect::Allow => PermissionDecision::Allow,
                PermissionRuleEffect::Deny => PermissionDecision::Deny,
            },
        };
        if rule.effect == PermissionRuleEffect::Deny {
            return Some(matched);
        }
        allow_match.get_or_insert(matched);
    }
    allow_match
}

fn permission_rule_matches(
    request: &PermissionRequest,
    rule: &PermissionRule,
    now: DateTime<Utc>,
) -> bool {
    if rule.expires_at.is_some_and(|expires_at| expires_at <= now) {
        return false;
    }
    if let Some(tool) = &rule.tool {
        if tool_name(request).as_deref() != Some(tool.as_str()) {
            return false;
        }
    }
    if let Some(action) = rule.action {
        if action_kind(&request.action) != action {
            return false;
        }
    }
    if let Some(risk_max) = rule.risk_max {
        if risk_rank(request.risk) > risk_rank(risk_max) {
            return false;
        }
    }
    if let Some(pattern) = &rule.path_pattern {
        let Some(path) = action_path(&request.action) else {
            return false;
        };
        if !pattern_matches(pattern, &path) {
            return false;
        }
    }
    if let Some(pattern) = &rule.command_pattern {
        let Some(command) = action_command(&request.action) else {
            return false;
        };
        if !pattern_matches(pattern, &command) {
            return false;
        }
    }
    true
}

fn action_kind(action: &Action) -> PermissionRuleAction {
    match action {
        Action::Read { .. } => PermissionRuleAction::Read,
        Action::Write { .. } => PermissionRuleAction::Write,
        Action::Patch { .. } => PermissionRuleAction::Patch,
        Action::Shell { .. } => PermissionRuleAction::Shell,
        Action::Plugin { .. } => PermissionRuleAction::Plugin,
        Action::EngineCall { .. } => PermissionRuleAction::EngineCall,
        Action::FileWrite { .. } => PermissionRuleAction::FileWrite,
        Action::Command { .. } => PermissionRuleAction::Command,
    }
}

fn action_path(action: &Action) -> Option<String> {
    match action {
        Action::Read { target } => Some(target.clone()),
        Action::Write { path } | Action::Patch { path } | Action::FileWrite { path } => {
            Some(path.clone())
        }
        _ => None,
    }
}

fn action_command(action: &Action) -> Option<String> {
    match action {
        Action::Shell { command } => Some(command.clone()),
        Action::Command { command, .. } => Some(command.join(" ")),
        _ => None,
    }
}

fn tool_name(request: &PermissionRequest) -> Option<String> {
    request
        .context
        .get("tool_name")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

fn risk_rank(risk: PermissionRisk) -> u8 {
    match risk {
        PermissionRisk::Read => 0,
        PermissionRisk::Write => 1,
        PermissionRisk::Execute => 2,
        PermissionRisk::Dangerous => 3,
    }
}

fn pattern_matches(pattern: &str, value: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if !pattern.contains('*') {
        return pattern == value || value.contains(pattern);
    }

    let mut rest = value;
    let mut parts = pattern.split('*').peekable();
    let starts_with_wildcard = pattern.starts_with('*');
    let ends_with_wildcard = pattern.ends_with('*');
    let first = parts.next().unwrap_or_default();
    if !starts_with_wildcard {
        if !rest.starts_with(first) {
            return false;
        }
        rest = &rest[first.len()..];
    } else if let Some(index) = rest.find(first) {
        rest = &rest[index + first.len()..];
    } else {
        return false;
    }

    let mut last_non_empty = first;
    for part in parts {
        if part.is_empty() {
            continue;
        }
        last_non_empty = part;
        let Some(index) = rest.find(part) else {
            return false;
        };
        rest = &rest[index + part.len()..];
    }

    ends_with_wildcard || value.ends_with(last_non_empty)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrimStrategy {
    SlidingWindow,
    Summary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageBackend {
    Json,
    Sqlite,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextConfig {
    pub max_tokens: u32,
    pub reserved_tokens: u32,
    pub trim_strategy: TrimStrategy,
    pub max_file_size: u64,
    pub max_output_lines: u32,
}

impl Default for ContextConfig {
    fn default() -> Self {
        Self {
            max_tokens: 128_000,
            reserved_tokens: 4096,
            trim_strategy: TrimStrategy::SlidingWindow,
            max_file_size: 1_000_000,
            max_output_lines: 200,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionConfig {
    pub save_dir: String,
    pub auto_save: bool,
    pub storage: StorageBackend,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            save_dir: default_session_dir(),
            auto_save: true,
            storage: StorageBackend::Json,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookConfig {
    #[serde(default)]
    pub pre_engine_call: Vec<String>,
    #[serde(default)]
    pub post_engine_call: Vec<String>,
    #[serde(default)]
    pub pre_response: Vec<String>,
    #[serde(default)]
    pub post_response: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigPaths {
    pub global: PathBuf,
    pub project: Option<PathBuf>,
}

pub struct ConfigLoader;

impl ConfigLoader {
    pub fn load(project_path: Option<&Path>) -> ConfigResult<AppConfig> {
        let mut merged = serde_json::to_value(AppConfig::default())?;

        let paths = Self::paths(project_path)?;
        merge_value(&mut merged, load_optional_config(&paths.global)?);
        if let Some(project_config) = paths.project.as_deref() {
            merge_value(&mut merged, load_optional_config(project_config)?);
        }

        migrate_model_config(&mut merged);

        merge_value(&mut merged, parse_env_overrides());

        serde_json::from_value(merged).map_err(ConfigError::Decode)
    }

    pub fn paths(project_path: Option<&Path>) -> ConfigResult<ConfigPaths> {
        let global = normalize_config_path(
            home_dir()
                .ok_or(ConfigError::HomeUnavailable)?
                .join(GLOBAL_CONFIG_RELATIVE_PATH),
        );
        let project =
            project_path.map(|path| normalize_config_path(path.join(PROJECT_CONFIG_RELATIVE_PATH)));
        Ok(ConfigPaths { global, project })
    }
}

// unicode trigger removed
/// Old: `{ default, provider, api_base, ..., active_profile, profiles: { ... } }`
/// New: `{ active_provider, active_model, providers: { ... } }`
fn migrate_model_config(merged: &mut Value) {
    let model = match merged.get_mut("model") {
        Some(m) => m,
        None => return,
    };

    // Already in new format if "providers" key exists AND no old keys present
    let has_providers = model
        .get("providers")
        .and_then(Value::as_object)
        .is_some_and(|m| !m.is_empty());
    let has_old_default = model.get("default").is_some();
    let has_old_profiles = model
        .get("profiles")
        .and_then(Value::as_object)
        .is_some_and(|m| !m.is_empty());
    let has_old_active_profile = model.get("active_profile").is_some();

    if has_providers && !has_old_default && !has_old_profiles && !has_old_active_profile {
        return;
    }

    // If providers already exist alongside old keys, preserve providers and only clean old keys
    if has_providers {
        if let Some(model) = merged.get_mut("model").and_then(|m| m.as_object_mut()) {
            // Derive active_provider from old active_profile if not already set
            if !model.contains_key("active_provider")
                || model
                    .get("active_provider")
                    .and_then(Value::as_str)
                    .is_none()
            {
                if let Some(ap) = model.get("active_profile").and_then(Value::as_str) {
                    model.insert("active_provider".to_owned(), Value::from(ap.to_owned()));
                } else if let Some(first) = model
                    .get("providers")
                    .and_then(Value::as_object)
                    .and_then(|m| m.keys().next())
                {
                    model.insert("active_provider".to_owned(), Value::from(first.to_owned()));
                }
            }
            // Derive active_model from the active provider's first model if not already set
            if !model.contains_key("active_model")
                || model.get("active_model").and_then(Value::as_str).is_none()
            {
                let provider_name = model
                    .get("active_provider")
                    .and_then(Value::as_str)
                    .map(|s| s.to_owned());
                let first_model = provider_name.as_deref().and_then(|pn| {
                    model
                        .get("providers")
                        .and_then(Value::as_object)
                        .and_then(|p| p.get(pn))
                        .and_then(Value::as_object)
                        .and_then(|p| p.get("models"))
                        .and_then(Value::as_object)
                        .and_then(|m| m.keys().next())
                });
                if let Some(fm) = first_model {
                    model.insert("active_model".to_owned(), Value::from(fm.to_owned()));
                }
            }
            // Remove old-format keys
            for key in [
                "default",
                "provider",
                "api_base",
                "api_key",
                "credential_provider",
                "temperature",
                "max_tokens",
                "http",
                "active_profile",
                "profiles",
            ] {
                model.remove(key);
            }
        }
        return;
    }

    if !has_old_default && !has_old_profiles && !has_old_active_profile {
        return;
    }

    let default = model
        .get("default")
        .and_then(Value::as_str)
        .unwrap_or("gpt-4o");
    let provider = model
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or("openai-compatible");
    let api_base = model.get("api_base").and_then(Value::as_str);
    let api_key = model.get("api_key").and_then(Value::as_str);
    let credential_provider = model.get("credential_provider").and_then(Value::as_str);
    let temperature = model.get("temperature").and_then(|v| v.as_f64());
    let max_tokens = model.get("max_tokens").and_then(|v| v.as_u64());
    let http = model.get("http").cloned().filter(|v| !v.is_null());
    let active_profile = model
        .get("active_profile")
        .and_then(Value::as_str)
        .map(|s| s.to_owned());

    let profiles = model
        .get("profiles")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let mut providers = Map::new();

    // Create "default" provider from root-level settings
    let mut root_models = Map::new();
    let mut root_variant = Map::new();
    if let Some(t) = temperature {
        root_variant.insert("temperature".to_owned(), Value::from(t));
    }
    if let Some(t) = max_tokens {
        root_variant.insert("max_tokens".to_owned(), Value::from(t));
    }
    root_models.insert(default.to_owned(), Value::Object(root_variant));

    let mut root_provider = Map::new();
    root_provider.insert("kind".to_owned(), Value::from(provider));
    if let Some(v) = api_base {
        root_provider.insert("api_base".to_owned(), Value::from(v));
    }
    if let Some(v) = api_key {
        root_provider.insert("api_key".to_owned(), Value::from(v));
    }
    if let Some(v) = credential_provider {
        root_provider.insert("credential_provider".to_owned(), Value::from(v));
    }
    if let Some(ref v) = http {
        root_provider.insert("http".to_owned(), v.clone());
    }
    root_provider.insert("models".to_owned(), Value::Object(root_models));
    providers.insert("default".to_owned(), Value::Object(root_provider));

    // Migrate each old profile as a new provider
    for (profile_name, profile_value) in &profiles {
        let p = match profile_value {
            Value::Object(m) => m,
            _ => continue,
        };

        let profile_default = p.get("default").and_then(Value::as_str).unwrap_or(default);
        let profile_provider = p
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or(provider);
        let profile_api_base = p.get("api_base").and_then(Value::as_str).or(api_base);
        let profile_api_key = p.get("api_key").and_then(Value::as_str).or(api_key);
        let profile_credential = p
            .get("credential_provider")
            .and_then(Value::as_str)
            .or(credential_provider);
        let profile_temp = p
            .get("temperature")
            .and_then(|v| v.as_f64())
            .or(temperature);
        let profile_max = p.get("max_tokens").and_then(|v| v.as_u64()).or(max_tokens);
        let profile_http = p
            .get("http")
            .cloned()
            .filter(|v| !v.is_null())
            .or_else(|| http.clone());

        let mut m = Map::new();
        let mut variant = Map::new();
        if let Some(t) = profile_temp {
            variant.insert("temperature".to_owned(), Value::from(t));
        }
        if let Some(t) = profile_max {
            variant.insert("max_tokens".to_owned(), Value::from(t));
        }
        m.insert(profile_default.to_owned(), Value::Object(variant));

        let mut prov = Map::new();
        prov.insert("kind".to_owned(), Value::from(profile_provider));
        if let Some(v) = profile_api_base {
            prov.insert("api_base".to_owned(), Value::from(v));
        }
        if let Some(v) = profile_api_key {
            prov.insert("api_key".to_owned(), Value::from(v));
        }
        if let Some(v) = profile_credential {
            prov.insert("credential_provider".to_owned(), Value::from(v));
        }
        if let Some(v) = profile_http {
            prov.insert("http".to_owned(), v);
        }
        prov.insert("models".to_owned(), Value::Object(m));

        providers.insert(profile_name.clone(), Value::Object(prov));
    }

    let active_provider_name = active_profile.as_deref().unwrap_or("default");
    // Derive active_model from old default field
    let active_model_name = providers
        .get(active_provider_name)
        .and_then(|v| v.get("models"))
        .and_then(|v| v.as_object())
        .and_then(|m| m.keys().next())
        .cloned()
        .unwrap_or_else(|| default.to_owned());

    // Replace old model section with new, preserving router and pricing
    let mut new_model = Map::new();
    new_model.insert(
        "active_provider".to_owned(),
        Value::from(active_provider_name),
    );
    new_model.insert("active_model".to_owned(), Value::from(active_model_name));
    new_model.insert("providers".to_owned(), Value::Object(providers));
    if let Some(router) = model.get("router").cloned() {
        new_model.insert("router".to_owned(), router);
    }
    if let Some(pricing) = model.get("pricing").cloned() {
        new_model.insert("pricing".to_owned(), pricing);
    }

    *model = Value::Object(new_model);
}

pub fn load_project_config(path: impl AsRef<Path>) -> ConfigResult<AppConfig> {
    let path = path.as_ref();
    let text = fs::read_to_string(path).map_err(|source| ConfigError::Read {
        path: display_path(path),
        source,
    })?;
    parse_config_text(path, &text)
}

fn load_optional_config(path: &Path) -> ConfigResult<Value> {
    if !path.exists() {
        return Ok(Value::Object(Map::new()));
    }
    let text = fs::read_to_string(path).map_err(|source| ConfigError::Read {
        path: display_path(path),
        source,
    })?;
    parse_config_value(path, &text)
}

fn parse_config_text(path: &Path, text: &str) -> ConfigResult<AppConfig> {
    let mut merged = serde_json::to_value(AppConfig::default())?;
    merge_value(&mut merged, parse_config_value(path, text)?);
    migrate_model_config(&mut merged);
    serde_json::from_value(merged).map_err(ConfigError::Decode)
}

fn parse_config_value(path: &Path, text: &str) -> ConfigResult<Value> {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("toml") => {
            let value: toml::Value = toml::from_str(text).map_err(|source| ConfigError::Parse {
                path: display_path(path),
                source,
            })?;
            serde_json::to_value(value).map_err(ConfigError::Decode)
        }
        _ => {
            // Use multi-document parser and take the first document only.
            // This handles both single-document and multi-document YAML files.
            let mut docs = serde_yaml::Deserializer::from_str(text);
            match docs.next() {
                Some(doc) => {
                    serde_yaml::with::singleton_map_recursive::deserialize(doc).map_err(|source| {
                        ConfigError::ParseYaml {
                            path: display_path(path),
                            source,
                        }
                    })
                }
                None => Ok(Value::Object(Map::new())),
            }
        }
    }
}

fn parse_env_overrides() -> Value {
    let mut root = Value::Object(Map::new());

    for (key, value) in env::vars() {
        if !key.starts_with(ENV_PREFIX) {
            continue;
        }

        let config_key = key[ENV_PREFIX.len()..].to_ascii_lowercase();
        if config_key == "model" {
            insert_path(&mut root, &["model", "active_model"], Value::String(value));
            continue;
        }
        if let Some((provider, field)) = web_provider_env_path(&key[ENV_PREFIX.len()..]) {
            insert_path(
                &mut root,
                &["tools", "web", "providers", provider, field],
                parse_env_value(&value),
            );
            continue;
        }

        let parts = config_key.split(ENV_SEPARATOR).collect::<Vec<_>>();
        if parts.is_empty() || parts.iter().any(|part| part.is_empty()) {
            continue;
        }

        if parts == ["model", "api_key"] {
            continue;
        }

        insert_path(&mut root, &parts, parse_env_value(&value));
    }

    root
}

fn web_provider_env_path(rest: &str) -> Option<(&'static str, &'static str)> {
    match rest {
        "BRAVE_SEARCH_API_KEY" => Some(("brave", "api_key")),
        "TAVILY_API_KEY" => Some(("tavily", "api_key")),
        "EXA_API_KEY" => Some(("exa", "api_key")),
        "FIRECRAWL_API_KEY" => Some(("firecrawl", "api_key")),
        "SEARXNG_BASE_URL" => Some(("searxng", "base_url")),
        _ => None,
    }
}

fn parse_env_value(value: &str) -> Value {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => return Value::Bool(true),
        "false" | "0" | "no" => return Value::Bool(false),
        _ => {}
    }
    if let Ok(value) = value.parse::<i64>() {
        return Value::Number(value.into());
    }
    if let Ok(value) = value.parse::<f64>() {
        if let Some(number) = serde_json::Number::from_f64(value) {
            return Value::Number(number);
        }
    }
    if value.contains(',') {
        return Value::Array(
            value
                .split(',')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .map(|part| Value::String(part.to_owned()))
                .collect(),
        );
    }
    Value::String(value.to_owned())
}

fn insert_path(root: &mut Value, parts: &[&str], value: Value) {
    if parts.is_empty() {
        return;
    }

    let mut current = root;
    for part in &parts[..parts.len() - 1] {
        if !current.is_object() {
            *current = Value::Object(Map::new());
        }
        let object = current.as_object_mut().expect("object just initialized");
        current = object
            .entry((*part).to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
    }

    if !current.is_object() {
        *current = Value::Object(Map::new());
    }
    let object = current.as_object_mut().expect("object just initialized");
    object.insert(parts[parts.len() - 1].to_owned(), value);
}

fn merge_value(base: &mut Value, override_value: Value) {
    match (base, override_value) {
        (Value::Object(base), Value::Object(override_map)) => {
            for (key, value) in override_map {
                match base.get_mut(&key) {
                    Some(existing) => merge_value(existing, value),
                    None => {
                        base.insert(key, value);
                    }
                }
            }
        }
        (base, override_value) => *base = override_value,
    }
}

fn home_dir() -> Option<PathBuf> {
    env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(PathBuf::from))
}

fn default_session_dir() -> String {
    let path = home_dir()
        .map(|path| path.join(".opend").join("sessions"))
        .unwrap_or_else(|| PathBuf::from(".opend").join("sessions"));
    display_path(&path)
}

fn normalize_config_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.display().to_string();
        if let Some(stripped) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{stripped}"));
        }
        if let Some(stripped) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
        path
    }
    #[cfg(not(windows))]
    {
        path
    }
}

fn display_path(path: &Path) -> String {
    let text = path.display().to_string();
    #[cfg(windows)]
    {
        text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
    }
    #[cfg(not(windows))]
    {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::sync::Mutex;
    use tempfile::tempdir;

    static ENV_GUARD: Mutex<()> = Mutex::new(());

    #[test]
    fn parses_yaml_project_config() {
        let path = Path::new("config.yaml");
        let config = parse_config_text(
            path,
            r#"
model:
  default: gpt-test
agent:
  run_mode: plan
permissions:
  mode: auto
context:
  max_output_lines: 50
"#,
        )
        .unwrap();

        assert_eq!(config.model.active_provider.as_deref(), Some("default"));
        assert_eq!(config.model.active_model.as_deref(), Some("gpt-test"));
        assert_eq!(config.agent.run_mode, RunMode::Plan);
        assert_eq!(config.permissions.mode, PermissionMode::Auto);
        assert_eq!(config.context.max_output_lines, 50);
    }

    #[test]
    fn default_agent_run_mode_is_auto() {
        let config = parse_config_text(Path::new("config.yaml"), "{}").unwrap();

        assert_eq!(config.agent.run_mode, RunMode::Auto);
    }

    #[test]
    fn parses_builtin_tool_settings() {
        let path = Path::new("config.yaml");
        let config = parse_config_text(
            path,
            r#"
tools:
  builtins:
    read_file:
      enabled: false
"#,
        )
        .unwrap();

        assert_eq!(
            config
                .tools
                .builtins
                .get("read_file")
                .map(|tool| tool.enabled),
            Some(false)
        );
    }

    #[test]
    fn parses_optional_web_tool_config() {
        let path = Path::new("config.yaml");
        let config = parse_config_text(
            path,
            r#"
tools:
  web:
    enabled: true
    user_agent: OpenD-Test/1.0
    timeout_ms: 5000
    default_language: zh-CN
    default_region: CN
    max_total_time_ms: 25000
    max_provider_time_ms: 7000
    max_fetch_time_ms: 9000
    max_sources: 4
    max_pages: 12
    cache_ttl_seconds: 60
    rate_limit_ms: 25
    providers:
      brave:
        enabled: true
        api_key: brave-secret
        weight: 1.2
        timeout_ms: 3000
      duckduckgo_html:
        enabled: true
        weight: 0.2
    source_packs:
      openai-docs:
        title: OpenAI Platform Docs
        roots:
          - docs/openai
          - reference/openai
        source_type: docs_pack
        trust: trusted_local
        version: "2026-05-20"
        license: user_provided
        refresh_policy: manual
    browser_fallback:
      enabled: false
      timeout_ms: 18000
"#,
        )
        .unwrap();

        assert!(config.tools.web.enabled);
        assert_eq!(config.tools.web.user_agent, "OpenD-Test/1.0");
        assert_eq!(config.tools.web.timeout_ms, 5000);
        assert_eq!(config.tools.web.default_language, "zh-CN");
        assert_eq!(config.tools.web.default_region, "CN");
        assert_eq!(config.tools.web.max_total_time_ms, 25000);
        assert_eq!(config.tools.web.max_provider_time_ms, 7000);
        assert_eq!(config.tools.web.max_fetch_time_ms, 9000);
        assert_eq!(config.tools.web.max_sources, 4);
        assert_eq!(config.tools.web.max_pages, 12);
        assert_eq!(config.tools.web.cache_ttl_seconds, 60);
        assert_eq!(config.tools.web.rate_limit_ms, 25);
        let brave = config.tools.web.providers.get("brave").unwrap();
        assert!(brave.enabled);
        assert_eq!(brave.api_key.as_deref(), Some("brave-secret"));
        assert_eq!(brave.weight, 1.2);
        assert_eq!(brave.timeout_ms, Some(3000));
        let source_pack = config.tools.web.source_packs.get("openai-docs").unwrap();
        assert!(source_pack.enabled);
        assert_eq!(source_pack.title.as_deref(), Some("OpenAI Platform Docs"));
        assert_eq!(
            source_pack.roots,
            ["docs/openai".to_owned(), "reference/openai".to_owned()]
        );
        assert_eq!(source_pack.source_type, "docs_pack");
        assert_eq!(source_pack.trust, "trusted_local");
        assert_eq!(source_pack.version.as_deref(), Some("2026-05-20"));
        assert_eq!(source_pack.license.as_deref(), Some("user_provided"));
        assert_eq!(source_pack.refresh_policy, "manual");
        assert_eq!(config.tools.web.browser_fallback.timeout_ms, 18000);

        let serialized = serde_json::to_value(&config).unwrap();
        assert!(serialized["tools"]["web"]["providers"]["brave"]
            .get("api_key")
            .is_none());

        let old_config = parse_config_text(
            path,
            "tools:\n  builtins:\n    read_file:\n      enabled: true\n",
        )
        .unwrap();
        assert_eq!(old_config.tools.web.timeout_ms, 15_000);
        assert!(!old_config.tools.web.providers["duckduckgo_html"].enabled);
        assert!(old_config.tools.web.providers["bing_html"].enabled);
        assert!(!old_config.tools.web.providers["local_discover"].enabled);
        assert!(!old_config.tools.web.providers["brave"].enabled);
        assert!(!old_config.tools.web.providers["tavily"].enabled);
        assert!(!old_config.tools.web.providers["exa"].enabled);
        assert!(!old_config.tools.web.providers["firecrawl"].enabled);
        assert!(!old_config.tools.web.providers["searxng"].enabled);
        assert!(!old_config.tools.web.providers.contains_key("catalog"));
    }

    #[test]
    fn parses_dynamic_tool_settings_with_safe_defaults() {
        let path = Path::new("config.yaml");
        let default_config = AppConfig::default();
        assert!(!default_config.tools.dynamic.enable_dynamic_tool_creation);
        assert_eq!(
            default_config.tools.dynamic.generated_tools_load_mode,
            GeneratedToolsLoadMode::Manual
        );
        assert_eq!(default_config.tools.dynamic.temporary_tool_ttl_hours, 24);

        let config = parse_config_text(
            path,
            r#"
tools:
  dynamic:
    enable_dynamic_tool_creation: true
    generated_tools_root_path: C:\tools\generated
    generated_tools_load_mode: auto_low_risk
    allow_temporary_tools: true
    allow_persistent_tools: true
    temporary_tool_ttl_hours: 12
    cleanup_temporary_tools_on_exit: true
    require_validation_before_load: true
"#,
        )
        .unwrap();

        assert!(config.tools.dynamic.enable_dynamic_tool_creation);
        assert_eq!(
            config.tools.dynamic.generated_tools_load_mode,
            GeneratedToolsLoadMode::AutoLowRisk
        );
        assert!(config.tools.dynamic.allow_persistent_tools);
        assert_eq!(config.tools.dynamic.temporary_tool_ttl_hours, 12);
    }

    #[test]
    fn capabilities_config_defaults_to_disabled_observe() {
        let path = Path::new("config.yaml");
        let config = parse_config_text(path, "model:\n  default: gpt-test\n").unwrap();

        assert!(!config.capabilities.enabled);
        assert_eq!(config.capabilities.directory, None);
        assert_eq!(
            config.capabilities.runtime_mode,
            CapabilityRuntimeMode::Observe
        );
        assert_eq!(config.capabilities.max_skill_depth, 2);
        assert_eq!(config.capabilities.max_generated_skills_per_run, 0);
        assert_eq!(config.capabilities.max_generated_agents_per_run, 0);
        assert_eq!(config.capabilities.max_tool_drafts_per_run, 0);
    }

    #[test]
    fn parses_optional_capabilities_config() {
        let path = Path::new("config.yaml");
        let config = parse_config_text(
            path,
            r#"
capabilities:
  enabled: true
  directory: C:\opend\capabilities
  runtime_mode: assist
  max_skill_depth: 3
  max_generated_skills_per_run: 1
  max_generated_agents_per_run: 1
  max_tool_drafts_per_run: 1
"#,
        )
        .unwrap();

        assert!(config.capabilities.enabled);
        assert_eq!(
            config.capabilities.directory,
            Some(PathBuf::from(r"C:\opend\capabilities"))
        );
        assert_eq!(
            config.capabilities.runtime_mode,
            CapabilityRuntimeMode::Assist
        );
        assert_eq!(config.capabilities.max_skill_depth, 3);
        assert_eq!(config.capabilities.max_generated_skills_per_run, 1);
        assert_eq!(config.capabilities.max_generated_agents_per_run, 1);
        assert_eq!(config.capabilities.max_tool_drafts_per_run, 1);
    }

    #[test]
    fn reads_legacy_model_api_key_without_serializing_it() {
        let path = Path::new("config.yaml");
        let config = parse_config_text(
            path,
            r#"
model:
  default: gpt-test
  api_key: sk-test
"#,
        )
        .unwrap();

        let provider = config.model.providers.get("default").unwrap();
        assert_eq!(provider.api_key.as_deref(), Some("sk-test"));
        let serialized = serde_json::to_value(&config).unwrap();
        assert!(serialized["model"]["providers"]["default"]
            .get("api_key")
            .is_none());
    }

    #[test]
    fn resolves_active_model_from_provider() {
        let path = Path::new("config.yaml");
        let config = parse_config_text(
            path,
            r#"
model:
  active_provider: relay
  active_model: gpt-relay
  providers:
    default:
      kind: openai-compatible
      api_base: https://base.example/v1
      api_key: sk-base
      models:
        gpt-base:
          temperature: 0.0
          max_tokens: 4096
    relay:
      kind: openai-compatible
      api_base: https://relay.example/v1
      api_key: sk-relay
      models:
        gpt-relay:
          temperature: 0.0
          max_tokens: 4096
"#,
        )
        .unwrap();

        let resolved = config.model.resolved();
        assert_eq!(resolved.default, "gpt-relay");
        assert_eq!(
            resolved.api_base.as_deref(),
            Some("https://relay.example/v1")
        );
        assert_eq!(resolved.api_key.as_deref(), Some("sk-relay"));

        let serialized = serde_json::to_value(&config).unwrap();
        assert!(serialized["model"]["providers"]["relay"]
            .get("api_key")
            .is_none());
    }

    #[test]
    fn parses_provider_compatibility_config() {
        let path = Path::new("config.yaml");
        let config = parse_config_text(
            path,
            r#"
model:
  active_provider: relay
  active_model: gpt-relay
  providers:
    relay:
      kind: openai-responses
      api_base: https://relay.example/v1
      compatibility:
        endpoint_path: responses
        instructions: Reply as OpenD.
        include_temperature: false
        include_max_tokens: false
        include_tool_choice: false
        tool_schema: compatible
      models:
        gpt-relay: {}
"#,
        )
        .unwrap();

        let resolved = config.model.resolved();
        assert_eq!(
            resolved.compatibility.endpoint_path.as_deref(),
            Some("responses")
        );
        assert_eq!(
            resolved.compatibility.instructions.as_deref(),
            Some("Reply as OpenD.")
        );
        assert_eq!(resolved.compatibility.include_temperature, Some(false));
        assert_eq!(resolved.compatibility.include_max_tokens, Some(false));
        assert_eq!(resolved.compatibility.include_tool_choice, Some(false));
        assert_eq!(
            resolved.compatibility.tool_schema,
            Some(ToolSchemaCompatibility::Compatible)
        );
    }

    #[test]
    fn model_compatibility_overrides_provider_compatibility() {
        let path = Path::new("config.yaml");
        let config = parse_config_text(
            path,
            r#"
model:
  active_provider: relay
  active_model: gpt-special
  providers:
    relay:
      kind: openai-responses
      api_base: https://relay.example/v1
      compatibility:
        include_temperature: true
        include_tool_choice: true
      models:
        gpt-special:
          compatibility:
            include_temperature: false
            auto_instructions: true
"#,
        )
        .unwrap();

        let resolved = config.model.resolved();
        assert_eq!(resolved.compatibility.include_temperature, Some(false));
        assert_eq!(resolved.compatibility.include_tool_choice, Some(true));
        assert_eq!(resolved.compatibility.auto_instructions, Some(true));
    }

    #[test]
    fn parses_model_pricing_config() {
        let path = Path::new("config.yaml");
        let config = parse_config_text(
            path,
            r#"
model:
  pricing:
    gpt-test:
      input_per_million: 1.25
      output_per_million: 5.0
"#,
        )
        .unwrap();

        let pricing = config.model.pricing.get("gpt-test").unwrap();
        assert_eq!(pricing.input_per_million, 1.25);
        assert_eq!(pricing.output_per_million, 5.0);
    }

    #[test]
    fn model_diagnostics_detect_missing_active_provider_and_tool_schema() {
        let mut config = AppConfig::default();
        config.model.active_provider = Some("missing".to_owned());
        config.model.providers.insert(
            "local".to_owned(),
            ProviderConfig {
                kind: ModelProviderKind::OpenAiCompatible,
                api_base: Some("http://localhost/v1".to_owned()),
                api_key: Some("sk-test".to_owned()),
                credential_provider: None,
                compatibility: ProviderCompatibilityConfig::default(),
                http: None,
                models: {
                    let mut m = BTreeMap::new();
                    m.insert(
                        "gpt-test".to_owned(),
                        ModelVariant {
                            temperature: None,
                            max_tokens: None,
                            compatibility: ProviderCompatibilityConfig::default(),
                        },
                    );
                    m
                },
                timeout_secs: None,
                stream_chunk_timeout_secs: None,
                max_retries: None,
            },
        );

        let report = diagnose_model_config(
            &config,
            "config",
            &[EngineActionDefinition {
                name: "bad_tool".to_owned(),
                description: "Bad".to_owned(),
                input_schema: serde_json::json!({"type": "object"}),
                permission_level: opend_protocol::PermissionLevel::Read,
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: Vec::new(),
                engine_id: None,
            }],
        );

        assert!(report
            .diagnostics
            .iter()
            .any(|item| item.code == "active_provider_missing"));
        assert!(report
            .diagnostics
            .iter()
            .any(|item| item.code == "tool_schema_invalid"));
        assert_eq!(
            report.calibration.unwrap().active_provider.as_deref(),
            Some("local")
        );
    }

    #[test]
    fn model_diagnostics_accept_empty_properties_for_no_arg_tool() {
        let mut config = AppConfig::default();
        config.model.active_provider = Some("local".to_owned());
        config.model.active_model = Some("gpt-test".to_owned());
        config.model.providers.insert(
            "local".to_owned(),
            ProviderConfig {
                kind: ModelProviderKind::OpenAiResponses,
                api_base: Some("http://localhost/v1".to_owned()),
                api_key: Some("sk-test".to_owned()),
                credential_provider: None,
                compatibility: ProviderCompatibilityConfig::default(),
                http: None,
                models: {
                    let mut m = BTreeMap::new();
                    m.insert("gpt-test".to_owned(), ModelVariant::default());
                    m
                },
                timeout_secs: None,
                stream_chunk_timeout_secs: None,
                max_retries: None,
            },
        );

        let report = diagnose_model_config(
            &config,
            "config",
            &[EngineActionDefinition {
                name: "no_arg_tool".to_owned(),
                description: "No args".to_owned(),
                input_schema: serde_json::json!({"type": "object", "properties": {}}),
                permission_level: opend_protocol::PermissionLevel::Read,
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: Vec::new(),
                engine_id: None,
            }],
        );

        assert!(
            !report
                .diagnostics
                .iter()
                .any(|item| item.code == "tool_schema_invalid"),
            "{:?}",
            report.diagnostics
        );
    }

    #[test]
    fn model_diagnostics_report_provider_request_shape() {
        let mut config = AppConfig::default();
        config.model.active_provider = Some("allinai".to_owned());
        config.model.active_model = Some("gpt-5.5".to_owned());
        config.model.providers.insert(
            "allinai".to_owned(),
            ProviderConfig {
                kind: ModelProviderKind::OpenAiResponses,
                api_base: Some("https://allinai7.cloud/v1".to_owned()),
                api_key: Some("sk-test".to_owned()),
                credential_provider: None,
                compatibility: ProviderCompatibilityConfig {
                    endpoint_path: Some("responses-alt".to_owned()),
                    ..Default::default()
                },
                http: None,
                models: {
                    let mut m = BTreeMap::new();
                    m.insert("gpt-5.5".to_owned(), ModelVariant::default());
                    m
                },
                timeout_secs: None,
                stream_chunk_timeout_secs: None,
                max_retries: None,
            },
        );

        let report = diagnose_model_config(&config, "config", &[]);

        assert_eq!(report.request_protocol, "openai-responses");
        assert_eq!(
            report.request_url.as_deref(),
            Some("https://allinai7.cloud/v1/responses-alt")
        );
        assert_eq!(report.effective_credential_provider, "openai-responses");
        assert_eq!(report.auth_strategy, "bearer_api_key");
        assert!(report.diagnostics.is_empty());
        let provider = report
            .providers
            .iter()
            .find(|provider| provider.name == "allinai")
            .unwrap();
        assert_eq!(
            provider.request_url.as_deref(),
            Some("https://allinai7.cloud/v1/responses-alt")
        );
    }

    #[test]
    fn model_diagnostics_detect_active_model_missing() {
        let mut config = AppConfig::default();
        config.model.active_provider = Some("deepseek".to_owned());
        config.model.active_model = Some("wrong-model".to_owned());
        config.model.providers.insert(
            "deepseek".to_owned(),
            ProviderConfig {
                kind: ModelProviderKind::OpenAiCompatible,
                api_base: Some("https://api.deepseek.com".to_owned()),
                api_key: Some("sk-test".to_owned()),
                credential_provider: None,
                compatibility: ProviderCompatibilityConfig::default(),
                http: None,
                models: {
                    let mut m = BTreeMap::new();
                    m.insert("deepseek-v4-flash".to_owned(), ModelVariant::default());
                    m
                },
                timeout_secs: None,
                stream_chunk_timeout_secs: None,
                max_retries: None,
            },
        );

        let report = diagnose_model_config(&config, "config", &[]);

        assert!(report
            .diagnostics
            .iter()
            .any(|item| item.code == "active_model_missing"));
        assert_eq!(
            report.calibration.unwrap().active_model.as_deref(),
            Some("deepseek-v4-flash")
        );
    }

    #[test]
    fn explain_error_detects_upstream_authentication_failure() {
        let diagnostic = explain_error_text(
            r#"model provider returned status 502 Bad Gateway: {"error":{"message":"Upstream authentication failed, please contact administrator","type":"upstream_error"}}"#,
            Some("config.yaml".to_owned()),
            Some("/home/.opend/config.yaml".to_owned()),
        );

        assert_eq!(diagnostic.category, "upstream_auth");
        assert!(diagnostic.summary.contains("upstream authentication"));
        assert!(diagnostic.recommended_fix.contains("global config"));
    }

    #[test]
    fn explain_error_detects_missing_tool_output() {
        let diagnostic = explain_error_text(
            r#"model provider returned status 400 Bad Request: {"error":{"message":"No tool output found for function call call_123","type":"invalid_request_error"}}"#,
            Some(r"\\?\F:\workspace\testspace\test1\.opend\config.yaml".to_owned()),
            None,
        );

        assert_eq!(diagnostic.category, "tool_call_protocol");
        assert!(diagnostic.summary.contains("tool result"));
    }

    #[test]
    fn explain_error_detects_reasoning_content_replay_failure() {
        let diagnostic = explain_error_text(
            r#"model provider returned status 400 Bad Request: {"error":{"message":"The `reasoning_content` in the thinking mode must be passed back to the API.","type":"invalid_request_error"}}"#,
            Some("config.yaml".to_owned()),
            None,
        );

        assert_eq!(diagnostic.category, "model_protocol");
        assert!(diagnostic.likely_cause.contains("reasoning_content"));
    }

    #[test]
    fn explain_error_detects_responses_function_call_item_id_failure() {
        let diagnostic = explain_error_text(
            r#"model provider returned status 400 Bad Request: { "error": { "message": "Invalid 'input[5].id': 'call_00_9OfxHsUOR5ZqArJYprwT3150'. Expected an ID that begins with 'fc'.", "type": "invalid_request_error" } }"#,
            Some("config.yaml".to_owned()),
            None,
        );

        assert_eq!(diagnostic.category, "model_protocol");
        assert!(diagnostic.summary.contains("Responses tool-call replay"));
    }

    #[test]
    fn explain_error_detects_chat_engine_call_id_mismatch() {
        let diagnostic = explain_error_text(
            r#"model provider returned status 400 Bad Request: {"error":{"code":"invalid_argument","message":"Message format error, index[34] engine_call_id[call_D9p1Zvfcor2623QlfzKZAJOT] mismatch","type":"invalid_request_error"}}"#,
            Some("config.yaml".to_owned()),
            None,
        );

        assert_eq!(diagnostic.category, "model_protocol");
        assert!(diagnostic.summary.contains("tool-call result replay"));
    }

    #[test]
    fn explain_error_detects_timeout() {
        let diagnostic = explain_error_text(
            "agent run timed out after 300 seconds",
            Some("config.yaml".to_owned()),
            Some("/home/.opend/config.yaml".to_owned()),
        );

        assert_eq!(diagnostic.category, "timeout");
        assert!(diagnostic.summary.contains("timed out"));
        assert!(diagnostic.recommended_fix.contains("logs"));
    }

    #[test]
    fn explain_error_detects_cancellation() {
        let diagnostic = explain_error_text(
            "model request was cancelled by the runtime",
            Some("config.yaml".to_owned()),
            Some("/home/.opend/config.yaml".to_owned()),
        );

        assert_eq!(diagnostic.category, "cancellation");
        assert!(diagnostic.summary.contains("cancelled"));
        assert!(diagnostic.recommended_fix.contains("retry"));
    }

    #[test]
    fn explain_error_maps_phase9_taxonomy_categories() {
        let cases = [
            ("model stream ended without a completion", "model", "model"),
            ("tool execution failed with bad arguments", "tool", "tool"),
            ("permission denied for command", "permission", "permission"),
            ("session not found: session-1", "session", "session"),
            ("unknown config key: model.missing", "config", "config"),
            ("invalid protocol json payload", "protocol", "protocol"),
            (
                "agent run timed out after 300 seconds",
                "timeout",
                "timeout",
            ),
            (
                "model request was cancelled by the runtime",
                "cancellation",
                "cancellation",
            ),
        ];

        for (text, expected_category, expected_taxonomy) in cases {
            let diagnostic = explain_error_text(text, None, None);
            assert_eq!(
                diagnostic.category, expected_category,
                "unexpected category for {text}"
            );

            let serialized = serde_json::to_value(&diagnostic).unwrap();
            assert_eq!(
                serialized["category"].as_str(),
                Some(expected_category),
                "category should remain serialized for {text}"
            );
            assert_eq!(
                serialized["taxonomy"].as_str(),
                Some(expected_taxonomy),
                "unexpected taxonomy for {text}"
            );
        }
    }

    #[test]
    fn deep_merge_keeps_nested_defaults() {
        let mut base = serde_json::json!({
            "model": {"default": "gpt-4o", "max_tokens": 4096},
            "permissions": {"mode": "ask"}
        });
        merge_value(
            &mut base,
            serde_json::json!({
                "model": {"default": "gpt-test"}
            }),
        );

        assert_eq!(base["model"]["default"], "gpt-test");
        assert_eq!(base["model"]["max_tokens"], 4096);
        assert_eq!(base["permissions"]["mode"], "ask");
    }

    #[test]
    fn permission_rules_prioritize_deny_and_skip_expired_rules() {
        let request = PermissionRequest {
            id: opend_protocol::RequestId::from("request-1"),
            action: Action::Write {
                path: "src/main.rs".to_owned(),
            },
            mode: PermissionMode::Ask,
            risk: PermissionRisk::Write,
            dangerous: false,
            reason: None,
            context: serde_json::json!({"tool_name": "write_file"}),
        };
        let now = Utc::now();
        let rules = vec![
            PermissionRule {
                id: "expired-allow".to_owned(),
                effect: PermissionRuleEffect::Allow,
                scope: PermissionRuleScope::Session,
                expires_at: Some(now - chrono::Duration::seconds(1)),
                tool: Some("write_file".to_owned()),
                action: None,
                path_pattern: Some("src/*".to_owned()),
                command_pattern: None,
                risk_max: Some(PermissionRisk::Write),
            },
            PermissionRule {
                id: "allow-src".to_owned(),
                effect: PermissionRuleEffect::Allow,
                scope: PermissionRuleScope::Session,
                expires_at: None,
                tool: Some("write_file".to_owned()),
                action: Some(PermissionRuleAction::Write),
                path_pattern: Some("src/*".to_owned()),
                command_pattern: None,
                risk_max: Some(PermissionRisk::Write),
            },
            PermissionRule {
                id: "deny-main".to_owned(),
                effect: PermissionRuleEffect::Deny,
                scope: PermissionRuleScope::Global,
                expires_at: None,
                tool: None,
                action: Some(PermissionRuleAction::Write),
                path_pattern: Some("*main.rs".to_owned()),
                command_pattern: None,
                risk_max: Some(PermissionRisk::Dangerous),
            },
        ];

        let matched = evaluate_permission_rules(&request, &rules, now).unwrap();

        assert_eq!(matched.rule_id, "deny-main");
        assert_eq!(matched.decision, PermissionDecision::Deny);
    }

    #[test]
    fn permission_rule_risk_max_rejects_higher_risk_requests() {
        let request = PermissionRequest {
            id: opend_protocol::RequestId::from("request-danger"),
            action: Action::Shell {
                command: "rm -rf target".to_owned(),
            },
            mode: PermissionMode::Auto,
            risk: PermissionRisk::Dangerous,
            dangerous: true,
            reason: None,
            context: serde_json::Value::Null,
        };
        let rule = PermissionRule {
            id: "allow-commands".to_owned(),
            effect: PermissionRuleEffect::Allow,
            scope: PermissionRuleScope::Session,
            expires_at: None,
            tool: None,
            action: Some(PermissionRuleAction::Shell),
            path_pattern: None,
            command_pattern: Some("*target".to_owned()),
            risk_max: Some(PermissionRisk::Execute),
        };

        assert!(evaluate_permission_rules(&request, &[rule], Utc::now()).is_none());
    }

    #[test]
    fn config_loader_merges_global_project_and_env_in_order() {
        let _guard = ENV_GUARD.lock().unwrap();

        let original_userprofile = env::var_os("USERPROFILE");
        let original_home = env::var_os("HOME");
        let original_model = env::var_os("OPEND_MODEL");
        let original_reserved = env::var_os("OPEND_CONTEXT__RESERVED_TOKENS");
        let original_brave = env::var_os("OPEND_BRAVE_SEARCH_API_KEY");

        let home = tempdir().unwrap();
        let project = tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".opend")).unwrap();
        std::fs::create_dir_all(project.path().join(".opend")).unwrap();
        std::fs::write(
            home.path().join(".opend").join("config.yaml"),
            r#"
model:
  default: gpt-global
  temperature: 0.4
permissions:
  mode: ask
"#,
        )
        .unwrap();
        std::fs::write(
            project.path().join(".opend").join("config.yaml"),
            r#"
model:
  default: gpt-project
context:
  max_tokens: 256000
"#,
        )
        .unwrap();

        env::set_var("USERPROFILE", home.path());
        env::set_var("HOME", home.path());
        env::set_var("OPEND_MODEL", "gpt-env");
        env::set_var("OPEND_CONTEXT__RESERVED_TOKENS", "1024");
        env::set_var("OPEND_BRAVE_SEARCH_API_KEY", "brave-env-secret");

        let loaded = ConfigLoader::load(Some(project.path())).unwrap();

        let resolved = loaded.model.resolved();
        assert_eq!(resolved.default, "gpt-env");
        assert_eq!(resolved.temperature, 0.4);
        assert_eq!(loaded.context.max_tokens, 256000);
        assert_eq!(loaded.context.reserved_tokens, 1024);
        assert_eq!(loaded.permissions.mode, PermissionMode::Ask);
        assert_eq!(
            loaded.tools.web.providers["brave"].api_key.as_deref(),
            Some("brave-env-secret")
        );

        restore_env("USERPROFILE", original_userprofile);
        restore_env("HOME", original_home);
        restore_env("OPEND_MODEL", original_model);
        restore_env("OPEND_CONTEXT__RESERVED_TOKENS", original_reserved);
        restore_env("OPEND_BRAVE_SEARCH_API_KEY", original_brave);
    }

    fn restore_env(key: &str, value: Option<std::ffi::OsString>) {
        match value {
            Some(value) => env::set_var(key, value),
            None => env::remove_var(key),
        }
    }
}
