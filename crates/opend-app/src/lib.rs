//! Shared application wiring for CLI and desktop entry points.

pub mod plan_actions;

use anyhow::{Context, Result};
use opend_config::{
    AppConfig, HttpModelTemplate, ModelProviderKind, ProviderCompatibilityConfig, StorageBackend,
    ToolSchemaCompatibility, TrimStrategy,
};
use opend_context::{
    ContextAssemblerOptions, ContextAssemblyOptions, ContextBudget, ContextTrimStrategy,
};
use opend_core::{
    CapabilityRuntimeConfig, CapabilityRuntimeMode as CoreCapabilityRuntimeMode, CostLedger,
    DynamicToolPolicyInput, EventBudgetConfig, ModelPricing, RuntimeConfig, RuntimeHookConfig,
};
use opend_credentials::{resolve_credential, CredentialScope};
use opend_model::{
    AnthropicConfig, AnthropicProvider, DefaultModelGateway, HttpRequestTemplate,
    HttpResponseTemplate, HttpTemplateConfig, HttpTemplateProvider, ModelGateway, ModelProvider,
    OpenAICompatibleConfig, OpenAICompatibleProvider, OpenAIResponsesConfig,
    OpenAIResponsesProvider, ToolSchemaMode,
};
use opend_protocol::{Action, ErrorCode, ErrorEnvelope, GeneratedToolsLoadMode};
use opend_session::{ArtifactStoreConfig, ConfiguredSessionStore, SessionStorageBackend};
use opend_tools::{BuiltInToolRegistry, ProjectToolRegistry, ToolRuntimeConfig, ToolsResult};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialScopeMode {
    Project,
    Global,
}

pub const PROJECT_ROOT_ENV: &str = "OPEND_PROJECT";
pub const PROJECT_ROOT_MARKERS: &[&str] = &["AGENTS.md", ".git"];

pub fn resolve_project_root_from(path: impl AsRef<Path>) -> Result<PathBuf> {
    let current = canonical_project_dir(path.as_ref().to_path_buf())?;
    if let Some(root) = nearest_project_root(&current) {
        return Ok(root);
    }
    Ok(current)
}

pub fn resolve_project_root_with_env(
    env_path: Option<PathBuf>,
    current: impl AsRef<Path>,
) -> Result<PathBuf> {
    if let Some(path) = env_path {
        return canonical_project_dir(path);
    }
    resolve_project_root_from(current)
}

fn canonical_project_dir(path: PathBuf) -> Result<PathBuf> {
    let path = path.canonicalize()?;
    if !path.is_dir() {
        anyhow::bail!("project path is not a directory: {}", path.display());
    }
    Ok(path)
}

fn nearest_project_root(start: &Path) -> Option<PathBuf> {
    start.ancestors().find_map(|candidate| {
        PROJECT_ROOT_MARKERS
            .iter()
            .any(|marker| candidate.join(marker).exists())
            .then(|| candidate.to_path_buf())
    })
}

pub fn credential_scope(project_path: &Path, mode: CredentialScopeMode) -> CredentialScope {
    CredentialScope {
        project_path: match mode {
            CredentialScopeMode::Project => Some(project_path.display().to_string()),
            CredentialScopeMode::Global => None,
        },
    }
}

pub async fn build_model_provider<F>(
    project_path: &Path,
    config: &AppConfig,
    scope_mode: CredentialScopeMode,
    on_missing_api_key: F,
) -> Result<Arc<dyn ModelProvider>>
where
    F: FnOnce(),
{
    let resolved = config.model.resolved();
    let credential_provider = resolved
        .credential_provider
        .as_deref()
        .unwrap_or_else(|| resolved.provider.credential_provider_name());
    let api_key = match resolve_credential(
        credential_scope(project_path, scope_mode),
        credential_provider,
    )
    .await
    {
        Ok((credential, _source)) => credential.expose_secret().to_owned(),
        Err(_) => {
            let api_key = resolved.api_key.clone().unwrap_or_default();
            if api_key.is_empty()
                && matches!(
                    resolved.provider,
                    ModelProviderKind::OpenAiCompatible
                        | ModelProviderKind::OpenAiResponses
                        | ModelProviderKind::Anthropic
                )
            {
                on_missing_api_key();
            }
            api_key
        }
    };
    match resolved.provider {
        ModelProviderKind::OpenAiCompatible => {
            let mut model_config = OpenAICompatibleConfig::new(api_key, resolved.default);
            if let Some(api_base) = resolved.api_base {
                model_config.api_base = api_base;
            }
            if let Some(secs) = resolved.timeout_secs {
                model_config.timeout = Duration::from_secs(secs);
            }
            if let Some(secs) = resolved.stream_chunk_timeout_secs {
                model_config.stream_chunk_timeout = Duration::from_secs(secs);
            }
            if let Some(retries) = resolved.max_retries {
                model_config.max_retries = retries;
            }
            apply_openai_compatible_compatibility(&mut model_config, &resolved.compatibility);
            let provider: Arc<dyn ModelProvider> =
                Arc::new(OpenAICompatibleProvider::new(model_config)?);
            Ok(provider)
        }
        ModelProviderKind::CustomHttp => {
            let http = resolved
                .http
                .context("model.http is required for custom-http provider")?;
            let api_base = resolved.api_base.unwrap_or_default();
            let provider: Arc<dyn ModelProvider> =
                Arc::new(HttpTemplateProvider::new(http_template_config(
                    api_key,
                    resolved.default,
                    api_base,
                    http,
                    resolved.timeout_secs,
                    resolved.max_retries,
                ))?);
            Ok(provider)
        }
        ModelProviderKind::OpenAiResponses => {
            let mut model_config = OpenAIResponsesConfig::new(api_key, resolved.default);
            if let Some(api_base) = resolved.api_base {
                model_config.api_base = api_base;
            }
            if let Some(secs) = resolved.timeout_secs {
                model_config.timeout = Duration::from_secs(secs);
            }
            if let Some(secs) = resolved.stream_chunk_timeout_secs {
                model_config.stream_chunk_timeout = Duration::from_secs(secs);
            }
            if let Some(retries) = resolved.max_retries {
                model_config.max_retries = retries;
            }
            apply_openai_responses_compatibility(&mut model_config, &resolved.compatibility);
            let provider: Arc<dyn ModelProvider> =
                Arc::new(OpenAIResponsesProvider::new(model_config)?);
            Ok(provider)
        }
        ModelProviderKind::Anthropic => {
            let mut model_config = AnthropicConfig::new(api_key, resolved.default);
            if let Some(api_base) = resolved.api_base {
                model_config.api_base = api_base;
            }
            if let Some(secs) = resolved.timeout_secs {
                model_config.timeout = Duration::from_secs(secs);
            }
            if let Some(secs) = resolved.stream_chunk_timeout_secs {
                model_config.stream_chunk_timeout = Duration::from_secs(secs);
            }
            if let Some(retries) = resolved.max_retries {
                model_config.max_retries = retries;
            }
            let provider: Arc<dyn ModelProvider> = Arc::new(AnthropicProvider::new(model_config)?);
            Ok(provider)
        }
    }
}

pub async fn build_model_gateway<F>(
    project_path: &Path,
    config: &AppConfig,
    scope_mode: CredentialScopeMode,
    on_missing_api_key: F,
) -> Result<Arc<dyn ModelGateway>>
where
    F: FnOnce(),
{
    let provider =
        build_model_provider(project_path, config, scope_mode, on_missing_api_key).await?;
    Ok(Arc::new(DefaultModelGateway::new(provider)))
}

fn apply_openai_compatible_compatibility(
    model_config: &mut OpenAICompatibleConfig,
    compatibility: &ProviderCompatibilityConfig,
) {
    if let Some(endpoint_path) = non_blank(compatibility.endpoint_path.as_deref()) {
        model_config.endpoint_path = endpoint_path.to_owned();
    }
    if let Some(include) = compatibility.include_temperature {
        model_config.include_temperature = include;
    }
    if let Some(include) = compatibility.include_max_tokens {
        model_config.include_max_tokens = include;
    }
    if let Some(include) = compatibility.include_stream_options {
        model_config.include_stream_options = include;
    }
    if let Some(include) = compatibility.include_tool_choice {
        model_config.include_tool_choice = include;
    }
    if let Some(mode) = compatibility.tool_schema {
        model_config.tool_schema = map_tool_schema_mode(mode);
    }
}

fn apply_openai_responses_compatibility(
    model_config: &mut OpenAIResponsesConfig,
    compatibility: &ProviderCompatibilityConfig,
) {
    if let Some(endpoint_path) = non_blank(compatibility.endpoint_path.as_deref()) {
        model_config.endpoint_path = endpoint_path.to_owned();
    }
    if compatibility.auto_instructions == Some(true) {
        model_config.instructions = None;
        model_config.auto_instructions = true;
    } else {
        model_config.instructions =
            non_blank(compatibility.instructions.as_deref()).map(str::to_owned);
        model_config.auto_instructions = false;
    }
    if let Some(include) = compatibility.include_temperature {
        model_config.include_temperature = include;
    }
    if let Some(include) = compatibility.include_max_tokens {
        model_config.include_max_tokens = include;
    }
    if let Some(include) = compatibility.include_tool_choice {
        model_config.include_tool_choice = include;
    }
    if let Some(mode) = compatibility.tool_schema {
        model_config.tool_schema = map_tool_schema_mode(mode);
    }
}

fn map_tool_schema_mode(mode: ToolSchemaCompatibility) -> ToolSchemaMode {
    match mode {
        ToolSchemaCompatibility::Strict => ToolSchemaMode::Strict,
        ToolSchemaCompatibility::Compatible => ToolSchemaMode::Compatible,
    }
}

fn non_blank(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

pub async fn credential_source(
    project_path: &Path,
    config: &AppConfig,
    scope_mode: CredentialScopeMode,
) -> String {
    let resolved = config.model.resolved();
    let credential_provider = resolved
        .credential_provider
        .as_deref()
        .unwrap_or_else(|| resolved.provider.credential_provider_name());
    match resolve_credential(
        credential_scope(project_path, scope_mode),
        credential_provider,
    )
    .await
    {
        Ok((_credential, source)) => source.to_owned(),
        Err(_) if resolved.api_key.is_some() => "config".to_owned(),
        Err(_) => "missing".to_owned(),
    }
}

fn http_template_config(
    api_key: String,
    model: String,
    api_base: String,
    template: HttpModelTemplate,
    timeout_secs: Option<u64>,
    max_retries: Option<usize>,
) -> HttpTemplateConfig {
    HttpTemplateConfig {
        api_key,
        model,
        api_base,
        timeout: Duration::from_secs(timeout_secs.unwrap_or(120)),
        stream_chunk_timeout: Duration::from_secs(120),
        max_retries: max_retries.unwrap_or(3),
        request: HttpRequestTemplate {
            method: template.method,
            url: template.url,
            headers: template.headers,
            body: template.body,
        },
        response: HttpResponseTemplate {
            text: template.response.text,
            tool_calls: template.response.tool_calls,
            finish_reason: template.response.finish_reason,
            input_tokens: template.response.input_tokens,
            output_tokens: template.response.output_tokens,
            total_tokens: template.response.total_tokens,
        },
    }
}

pub fn tool_runtime_config(project_path: &Path, config: &AppConfig) -> ToolRuntimeConfig {
    let mut runtime_config = ToolRuntimeConfig::new(project_path);
    runtime_config.max_file_size = config.context.max_file_size;
    runtime_config.max_output_lines = config.context.max_output_lines as usize;
    runtime_config.denied_command_patterns = config.permissions.denied_commands.clone();
    runtime_config.web.enabled = config.tools.web.enabled;
    runtime_config.web.user_agent = config.tools.web.user_agent.clone();
    runtime_config.web.timeout = Duration::from_millis(config.tools.web.timeout_ms);
    runtime_config.web.default_language = config.tools.web.default_language.clone();
    runtime_config.web.default_region = config.tools.web.default_region.clone();
    runtime_config.web.max_total_time = Duration::from_millis(config.tools.web.max_total_time_ms);
    runtime_config.web.max_provider_time =
        Duration::from_millis(config.tools.web.max_provider_time_ms);
    runtime_config.web.max_fetch_time = Duration::from_millis(config.tools.web.max_fetch_time_ms);
    runtime_config.web.max_sources = config.tools.web.max_sources;
    runtime_config.web.max_pages = config.tools.web.max_pages;
    runtime_config.web.cache_ttl = Duration::from_secs(config.tools.web.cache_ttl_seconds);
    runtime_config.web.rate_limit = Duration::from_millis(config.tools.web.rate_limit_ms);
    runtime_config.web.providers = config
        .tools
        .web
        .providers
        .iter()
        .map(|(name, provider)| {
            (
                name.clone(),
                opend_tools::WebSearchProviderRuntimeConfig {
                    enabled: provider.enabled,
                    api_key: provider.api_key.clone(),
                    base_url: provider.base_url.clone(),
                    weight: provider.weight,
                    timeout: provider.timeout_ms.map(Duration::from_millis),
                    provider_class: None,
                },
            )
        })
        .collect();
    runtime_config.web.browser_fallback_enabled = config.tools.web.browser_fallback.enabled;
    runtime_config.web.browser_fallback_timeout =
        Duration::from_millis(config.tools.web.browser_fallback.timeout_ms);
    runtime_config.local_search_source_packs = config
        .tools
        .web
        .source_packs
        .iter()
        .map(|(id, source_pack)| opend_tools::LocalSearchSourcePack {
            id: id.clone(),
            enabled: source_pack.enabled,
            title: source_pack.title.clone(),
            roots: source_pack.roots.clone(),
            source_type: source_pack.source_type.clone(),
            trust: source_pack.trust.clone(),
            version: source_pack.version.clone(),
            license: source_pack.license.clone(),
            refresh_policy: source_pack.refresh_policy.clone(),
        })
        .collect();
    for root in runtime_config
        .local_search_source_packs
        .iter()
        .filter(|source_pack| source_pack.enabled)
        .flat_map(|source_pack| source_pack.roots.iter())
    {
        if !runtime_config
            .local_search_docs_roots
            .iter()
            .any(|existing| existing == root)
        {
            runtime_config.local_search_docs_roots.push(root.clone());
        }
    }
    runtime_config.session_root = Some(PathBuf::from(&config.session.save_dir));
    runtime_config.document.session_root = Some(PathBuf::from(&config.session.save_dir));
    runtime_config.artifacts = artifact_runtime_config(config);
    runtime_config.dynamic_tools = config.tools.dynamic.clone();
    runtime_config.built_in_tools = config
        .tools
        .builtins
        .iter()
        .map(|(name, tool)| (name.clone(), tool.enabled))
        .collect();
    runtime_config
}

pub async fn build_engine_manager(
    project_path: &Path,
    config: &AppConfig,
) -> ToolsResult<ProjectToolRegistry> {
    ProjectToolRegistry::new(tool_runtime_config(project_path, config)).await
}

pub async fn search_status_report(project_path: &Path, config: &AppConfig) -> Result<Value> {
    let runtime_config = tool_runtime_config(project_path, config);
    let local_search = search_local_status(&runtime_config);
    let registry = BuiltInToolRegistry::new(runtime_config)?;
    let status = registry
        .execute_named("search_provider_status", json!({}))
        .await;
    if status.is_failure() {
        anyhow::bail!(
            "failed to load search provider status: {}",
            status.error_message().unwrap_or(status.summary.as_str())
        );
    }
    let mut report = if status.data.is_object() {
        status.data
    } else {
        json!({})
    };
    if let Some(object) = report.as_object_mut() {
        object.insert("local_search".to_owned(), local_search);
    }
    let diagnostics = search_status_diagnostics(&report);
    if let Some(object) = report.as_object_mut() {
        object.insert("diagnostics".to_owned(), Value::Array(diagnostics));
    }
    Ok(report)
}

fn search_local_status(runtime_config: &ToolRuntimeConfig) -> Value {
    let enabled_source_packs = runtime_config
        .local_search_source_packs
        .iter()
        .filter(|source_pack| source_pack.enabled)
        .count();
    let source_packs = runtime_config
        .local_search_source_packs
        .iter()
        .map(|source_pack| {
            json!({
                "id": &source_pack.id,
                "enabled": source_pack.enabled,
                "title": &source_pack.title,
                "roots": &source_pack.roots,
                "source_type": &source_pack.source_type,
                "trust": &source_pack.trust,
                "version": &source_pack.version,
                "license": &source_pack.license,
                "refresh_policy": &source_pack.refresh_policy
            })
        })
        .collect::<Vec<_>>();
    json!({
        "workspace": {
            "enabled": true,
            "root": runtime_config.project_root.display().to_string()
        },
        "docs_roots": &runtime_config.local_search_docs_roots,
        "docs_roots_count": runtime_config.local_search_docs_roots.len(),
        "source_packs": source_packs,
        "source_packs_count": runtime_config.local_search_source_packs.len(),
        "enabled_source_packs_count": enabled_source_packs,
        "session_artifacts_enabled": runtime_config.session_root.is_some()
    })
}

fn search_status_diagnostics(report: &Value) -> Vec<Value> {
    let providers = report["providers"].as_array().cloned().unwrap_or_default();
    let general_ready = providers.iter().any(|provider| {
        provider["general_search_capable"].as_bool() == Some(true)
            && provider["ready"].as_bool() == Some(true)
    });
    let mut diagnostics = Vec::new();
    if !general_ready {
        diagnostics.push(json!({
            "severity": "warning",
            "code": "no_general_provider_configured",
            "summary": "No ready general web search provider is configured.",
            "action": "Use local search for workspace/docs/session artifacts, provide a direct URL or bounded site crawl, or enable a self-hosted SearXNG endpoint with tools.web.providers.searxng.enabled=true and a base_url."
        }));
    }
    for provider in providers {
        if provider["provider_id"].as_str() != Some("searxng") {
            continue;
        }
        if provider["enabled"].as_bool() != Some(true) || provider["ready"].as_bool() != Some(true)
        {
            continue;
        }
        let health = &provider["health"];
        if health["checked"].as_bool() == Some(true) && health["healthy"].as_bool() == Some(false) {
            diagnostics.push(json!({
                "severity": "error",
                "code": health["error_kind"].as_str().unwrap_or("provider_unhealthy"),
                "summary": "Configured SearXNG endpoint is not healthy.",
                "provider_id": "searxng",
                "diagnosis": health["diagnosis"],
                "action": "Check the SearXNG service and base_url, then rerun search diagnostics."
            }));
        }
    }
    diagnostics
}

pub fn dynamic_tool_policy_input(config: &AppConfig) -> DynamicToolPolicyInput {
    let dynamic = &config.tools.dynamic;
    DynamicToolPolicyInput {
        enable_dynamic_tool_creation: dynamic.enable_dynamic_tool_creation,
        generated_tools_load_mode: generated_tools_load_mode_name(
            dynamic.generated_tools_load_mode,
        )
        .to_owned(),
        allow_temporary_tools: dynamic.allow_temporary_tools,
        allow_persistent_tools: dynamic.allow_persistent_tools,
        require_validation_before_load: dynamic.require_validation_before_load,
    }
}

pub fn capability_runtime_config(config: &AppConfig) -> CapabilityRuntimeConfig {
    CapabilityRuntimeConfig {
        enabled: config.capabilities.enabled,
        directory: config.capabilities.directory.clone(),
        runtime_mode: match config.capabilities.runtime_mode {
            opend_config::CapabilityRuntimeMode::Off => CoreCapabilityRuntimeMode::Off,
            opend_config::CapabilityRuntimeMode::Observe => CoreCapabilityRuntimeMode::Observe,
            opend_config::CapabilityRuntimeMode::Assist => CoreCapabilityRuntimeMode::Assist,
            opend_config::CapabilityRuntimeMode::Orchestrate => {
                CoreCapabilityRuntimeMode::Orchestrate
            }
        },
        max_skill_depth: config.capabilities.max_skill_depth,
        max_generated_skills_per_run: config.capabilities.max_generated_skills_per_run,
        max_generated_agents_per_run: config.capabilities.max_generated_agents_per_run,
        max_tool_drafts_per_run: config.capabilities.max_tool_drafts_per_run,
    }
}

pub fn runtime_hook_config(config: &AppConfig) -> RuntimeHookConfig {
    RuntimeHookConfig {
        pre_engine_call: config.hooks.pre_engine_call.clone(),
        post_engine_call: config.hooks.post_engine_call.clone(),
        pre_response: config.hooks.pre_response.clone(),
        post_response: config.hooks.post_response.clone(),
    }
}

pub fn runtime_config(config: &AppConfig) -> RuntimeConfig {
    let resolved_model = config.model.resolved();
    RuntimeConfig {
        permission_mode: config.permissions.mode,
        run_mode: config.agent.run_mode,
        max_iterations: config.agent.max_iterations,
        temperature: Some(resolved_model.temperature),
        max_tokens: Some(resolved_model.max_tokens),
        cost_ledger: cost_ledger(config),
        context_options: context_assembler_options(config),
        dynamic_tool_policy: dynamic_tool_policy_input(config),
        capability_runtime: capability_runtime_config(config),
        hooks: runtime_hook_config(config),
        denied_command_patterns: config.permissions.denied_commands.clone(),
        event_budget: event_budget_config(config),
    }
}

fn event_budget_config(config: &AppConfig) -> EventBudgetConfig {
    EventBudgetConfig {
        inline_string_threshold_bytes: config.artifacts.inline_string_threshold_bytes,
        argument_delta_threshold_bytes: config.artifacts.argument_delta_threshold_bytes,
        preview_bytes: config.artifacts.preview_bytes,
        event_jsonl_max_bytes: config.artifacts.event_jsonl_max_bytes,
    }
}

fn artifact_store_config(config: &AppConfig) -> ArtifactStoreConfig {
    ArtifactStoreConfig {
        read_chunk_max_bytes: config.artifacts.read_chunk_max_bytes,
        single_artifact_max_bytes: config.artifacts.single_artifact_max_bytes,
        per_session_quota_bytes: config.artifacts.per_session_quota_bytes,
        total_quota_bytes: config.artifacts.total_quota_bytes,
    }
}

fn artifact_runtime_config(config: &AppConfig) -> opend_tools::ArtifactRuntimeConfig {
    opend_tools::ArtifactRuntimeConfig {
        read_chunk_max_bytes: config.artifacts.read_chunk_max_bytes,
        append_chunk_max_bytes: config.artifacts.append_chunk_max_bytes,
        single_artifact_max_bytes: config.artifacts.single_artifact_max_bytes,
        per_session_quota_bytes: config.artifacts.per_session_quota_bytes,
        total_quota_bytes: config.artifacts.total_quota_bytes,
    }
}

fn generated_tools_load_mode_name(mode: GeneratedToolsLoadMode) -> &'static str {
    match mode {
        GeneratedToolsLoadMode::Manual => "manual",
        GeneratedToolsLoadMode::ValidatedOnly => "validated_only",
        GeneratedToolsLoadMode::AutoLowRisk => "auto_low_risk",
    }
}

pub fn context_assembler_options(config: &AppConfig) -> ContextAssemblerOptions {
    ContextAssemblerOptions {
        project: ContextAssemblyOptions {
            max_file_size: config.context.max_file_size,
            ..ContextAssemblyOptions::default()
        },
        budget: ContextBudget {
            max_tokens: config.context.max_tokens,
            reserved_tokens: config.context.reserved_tokens,
        },
        trim_strategy: match config.context.trim_strategy {
            TrimStrategy::SlidingWindow => ContextTrimStrategy::SlidingWindow,
            TrimStrategy::Summary => ContextTrimStrategy::Summary,
        },
    }
}

pub fn session_store(config: &AppConfig) -> Result<ConfiguredSessionStore> {
    let backend = match config.session.storage {
        StorageBackend::Json => SessionStorageBackend::Json,
        StorageBackend::Sqlite => SessionStorageBackend::Sqlite,
    };
    Ok(
        ConfiguredSessionStore::new(&config.session.save_dir, backend)?
            .with_artifact_config(artifact_store_config(config)),
    )
}

pub fn cost_ledger(config: &AppConfig) -> CostLedger {
    CostLedger::new(
        config
            .model
            .pricing
            .iter()
            .map(|(model, pricing)| {
                (
                    model.clone(),
                    ModelPricing {
                        input_per_million: pricing.input_per_million,
                        output_per_million: pricing.output_per_million,
                    },
                )
            })
            .collect(),
    )
}

pub fn action_summary(action: &Action) -> String {
    match action {
        Action::Read { target } => format!("read {target}"),
        Action::Write { path } => format!("write {path}"),
        Action::Patch { path } => format!("patch {path}"),
        Action::Shell { command } => format!("shell {command}"),
        Action::Plugin { name } => format!("plugin {name}"),
        Action::EngineCall { call } => format!("tool {} {}", call.name, call.arguments),
        Action::FileWrite { path } => format!("write {path}"),
        Action::Command { command, shell } => {
            format!("command shell={shell} {}", command.join(" "))
        }
    }
}

pub fn cli_error_envelope(error: &anyhow::Error) -> ErrorEnvelope {
    let message = format!("{error:#}");
    ErrorEnvelope::new(classify_cli_error_message(&message), message)
}

fn message_is_timeout(lower: &str) -> bool {
    lower.contains("timed out") || lower.contains("timeout")
}

pub fn classify_cli_error_message(message: &str) -> ErrorCode {
    let lower = message.to_ascii_lowercase();
    if message_is_timeout(&lower) {
        ErrorCode::Runtime
    } else if lower.contains("unknown config key")
        || lower.contains("unknown permission mode")
        || lower.contains("project path is not a directory")
    {
        ErrorCode::InvalidInput
    } else if lower.contains("session not found") || lower.contains("no session found") {
        ErrorCode::NotFound
    } else if lower.contains("permission denied") {
        ErrorCode::PermissionDenied
    } else if lower.contains("config") {
        ErrorCode::Config
    } else if lower.contains("model") {
        ErrorCode::Model
    } else if lower.contains("tool") {
        ErrorCode::Tool
    } else if lower.contains("session") {
        ErrorCode::Session
    } else {
        ErrorCode::Internal
    }
}

pub fn desktop_error_envelope(error: impl std::fmt::Display) -> ErrorEnvelope {
    let message = error.to_string();
    ErrorEnvelope::new(classify_desktop_error_message(&message), message)
}

pub fn classify_desktop_error_message(message: &str) -> ErrorCode {
    let lower = message.to_ascii_lowercase();
    if message_is_timeout(&lower) {
        ErrorCode::Runtime
    } else if lower.contains("path escapes project root")
        || lower.contains("path is not a file")
        || lower.contains("path is not a directory")
        || lower.contains("project path is not a directory")
        || lower.contains("hash mismatch")
    {
        ErrorCode::InvalidInput
    } else if lower.contains("permission denied") {
        ErrorCode::PermissionDenied
    } else if lower.contains("session not found") || lower.contains("no active session") {
        ErrorCode::NotFound
    } else if lower.contains("model") {
        ErrorCode::Model
    } else if lower.contains("tool") {
        ErrorCode::Tool
    } else if lower.contains("config") {
        ErrorCode::Config
    } else {
        ErrorCode::Internal
    }
}

pub fn set_nested_value(value: &mut Value, key: &str, new_value: Value) {
    let parts = key.split('.').collect::<Vec<_>>();
    let mut current = value;
    for part in &parts[..parts.len().saturating_sub(1)] {
        if !current.is_object() {
            *current = Value::Object(Default::default());
        }
        current = current
            .as_object_mut()
            .unwrap()
            .entry((*part).to_owned())
            .or_insert_with(|| Value::Object(Default::default()));
    }
    if !current.is_object() {
        *current = Value::Object(Default::default());
    }
    if let Some(last) = parts.last() {
        current
            .as_object_mut()
            .unwrap()
            .insert((*last).to_owned(), new_value);
    }
}

pub fn parse_config_cli_value(value: &str) -> Value {
    serde_yaml::from_str(value).unwrap_or_else(|_| Value::String(value.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn project_root_resolves_from_target_release() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("AGENTS.md"), "instructions").unwrap();
        let nested = dir.path().join("target").join("release");
        fs::create_dir_all(&nested).unwrap();

        let resolved = resolve_project_root_from(&nested).unwrap();

        assert_eq!(resolved, dir.path().canonicalize().unwrap());
    }

    #[test]
    fn project_root_resolves_from_desktop_crate() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();
        let nested = dir.path().join("crates").join("opend-desktop");
        fs::create_dir_all(&nested).unwrap();

        let resolved = resolve_project_root_from(&nested).unwrap();

        assert_eq!(resolved, dir.path().canonicalize().unwrap());
    }

    #[test]
    fn project_root_env_override_wins_over_markers() {
        let root = tempdir().unwrap();
        fs::write(root.path().join("AGENTS.md"), "instructions").unwrap();
        let override_dir = tempdir().unwrap();

        let resolved =
            resolve_project_root_with_env(Some(override_dir.path().to_path_buf()), root.path())
                .unwrap();

        assert_eq!(resolved, override_dir.path().canonicalize().unwrap());
    }

    #[test]
    fn tool_runtime_config_exposes_session_root_for_artifacts_and_document_attachments() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();

        let runtime_config = tool_runtime_config(project.path(), &config);

        assert_eq!(
            runtime_config.session_root.as_deref(),
            Some(sessions.path())
        );
        assert_eq!(
            runtime_config.document.session_root.as_deref(),
            Some(sessions.path())
        );
    }

    #[test]
    fn tool_runtime_config_maps_web_source_packs_to_local_search_roots() {
        let project = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.tools.web.source_packs.insert(
            "openai-docs".to_owned(),
            opend_config::WebSourcePackConfig {
                title: Some("OpenAI Platform Docs".to_owned()),
                roots: vec!["docs/openai".to_owned(), "reference/openai".to_owned()],
                version: Some("2026-05-20".to_owned()),
                license: Some("user_provided".to_owned()),
                ..opend_config::WebSourcePackConfig::default()
            },
        );
        config.tools.web.source_packs.insert(
            "disabled-pack".to_owned(),
            opend_config::WebSourcePackConfig {
                enabled: false,
                roots: vec!["ignored".to_owned()],
                ..opend_config::WebSourcePackConfig::default()
            },
        );

        let runtime_config = tool_runtime_config(project.path(), &config);

        assert_eq!(
            runtime_config.local_search_docs_roots,
            ["docs/openai".to_owned(), "reference/openai".to_owned()]
        );
        assert_eq!(runtime_config.local_search_source_packs.len(), 2);
        let source_pack = runtime_config
            .local_search_source_packs
            .iter()
            .find(|source_pack| source_pack.id == "openai-docs")
            .unwrap();
        assert!(source_pack.enabled);
        assert_eq!(source_pack.source_type, "docs_pack");
        assert_eq!(source_pack.trust, "trusted_local");
        assert_eq!(source_pack.version.as_deref(), Some("2026-05-20"));
    }

    #[tokio::test]
    async fn search_status_report_marks_disabled_general_providers() {
        let project = tempdir().unwrap();
        let mut config = AppConfig::default();
        for provider in config.tools.web.providers.values_mut() {
            provider.enabled = false;
        }

        let report = search_status_report(project.path(), &config).await.unwrap();

        assert_eq!(report["tool"], "search_provider_status");
        assert!(report["local_search"]["workspace"]["enabled"]
            .as_bool()
            .unwrap_or(false));
        assert!(report["providers"]
            .as_array()
            .is_some_and(|providers| providers
                .iter()
                .any(|provider| provider["provider_id"] == "searxng")));
        assert!(report["diagnostics"].as_array().is_some_and(|diagnostics| {
            diagnostics.iter().any(|diagnostic| {
                diagnostic["code"] == "no_general_provider_configured"
                    && diagnostic["action"]
                        .as_str()
                        .is_some_and(|action| action.contains("local search"))
                    && diagnostic["action"]
                        .as_str()
                        .is_some_and(|action| !action.contains("commercial provider key"))
            })
        }));
    }

    #[test]
    fn capability_dynamic_policy_input_defaults_to_disabled_manual() {
        let config = AppConfig::default();

        let policy = dynamic_tool_policy_input(&config);

        assert!(!policy.enable_dynamic_tool_creation);
        assert_eq!(policy.generated_tools_load_mode, "manual");
        assert!(policy.allow_temporary_tools);
        assert!(!policy.allow_persistent_tools);
        assert!(policy.require_validation_before_load);
    }

    #[test]
    fn capability_dynamic_policy_input_preserves_enabled_settings() {
        let mut config = AppConfig::default();
        config.tools.dynamic.enable_dynamic_tool_creation = true;
        config.tools.dynamic.generated_tools_load_mode = GeneratedToolsLoadMode::AutoLowRisk;
        config.tools.dynamic.allow_persistent_tools = true;
        config.tools.dynamic.require_validation_before_load = false;

        let policy = dynamic_tool_policy_input(&config);

        assert!(policy.enable_dynamic_tool_creation);
        assert_eq!(policy.generated_tools_load_mode, "auto_low_risk");
        assert!(policy.allow_persistent_tools);
        assert!(!policy.require_validation_before_load);
    }

    #[tokio::test]
    async fn build_model_gateway_wraps_existing_provider_kinds() {
        for kind in [
            ModelProviderKind::OpenAiCompatible,
            ModelProviderKind::OpenAiResponses,
            ModelProviderKind::Anthropic,
            ModelProviderKind::CustomHttp,
        ] {
            let project = tempdir().unwrap();
            let mut config = AppConfig::default();
            config.model.active_provider = Some("test".to_owned());
            config.model.active_model = Some("model-test".to_owned());
            let mut provider = opend_config::ProviderConfig {
                kind,
                api_key: Some("test-key".to_owned()),
                ..opend_config::ProviderConfig::default()
            };
            if provider.kind == ModelProviderKind::CustomHttp {
                provider.http = Some(HttpModelTemplate {
                    url: "{{api_base}}/chat".to_owned(),
                    ..HttpModelTemplate::default()
                });
                provider.api_base = Some("https://example.test".to_owned());
            }
            config.model.providers.insert("test".to_owned(), provider);

            let gateway =
                build_model_gateway(project.path(), &config, CredentialScopeMode::Project, || {})
                    .await;

            assert!(gateway.is_ok());
        }
    }

    #[test]
    fn timeout_errors_classify_as_runtime() {
        let cli = cli_error_envelope(&anyhow::anyhow!("run timed out after 300 seconds"));
        let desktop = desktop_error_envelope("command timeout after 30 seconds");

        assert_eq!(cli.code, ErrorCode::Runtime);
        assert_eq!(desktop.code, ErrorCode::Runtime);
    }

    #[cfg(not(feature = "sqlite"))]
    #[test]
    fn session_store_reports_sqlite_unavailable_without_feature() {
        let dir = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = dir.path().display().to_string();
        config.session.storage = StorageBackend::Sqlite;

        let error = session_store(&config).unwrap_err();

        assert!(error
            .to_string()
            .contains("sqlite session storage is not enabled"));
    }
}
