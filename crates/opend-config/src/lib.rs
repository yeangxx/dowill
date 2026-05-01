//! Configuration models and loading helpers.

use opend_protocol::{PermissionMode, ToolDefinition};
use serde::{Deserialize, Serialize};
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
    pub permissions: PermissionConfig,
    #[serde(default)]
    pub context: ContextConfig,
    #[serde(default)]
    pub session: SessionConfig,
    #[serde(default)]
    pub hooks: HookConfig,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelConfig {
    pub default: String,
    #[serde(default)]
    pub api_base: Option<String>,
    #[serde(default, skip_serializing)]
    pub api_key: Option<String>,
    pub temperature: f32,
    pub max_tokens: u32,
    #[serde(default)]
    pub router: BTreeMap<String, String>,
    #[serde(default)]
    pub pricing: BTreeMap<String, ModelPricingConfig>,
    #[serde(default)]
    pub active_profile: Option<String>,
    #[serde(default)]
    pub profiles: BTreeMap<String, ModelProfile>,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            default: "gpt-4o".to_owned(),
            api_base: None,
            api_key: None,
            temperature: 0.0,
            max_tokens: 4096,
            router: BTreeMap::new(),
            pricing: BTreeMap::new(),
            active_profile: None,
            profiles: BTreeMap::new(),
        }
    }
}

impl ModelConfig {
    pub fn resolved(&self) -> ResolvedModelConfig {
        let profile = self
            .active_profile
            .as_deref()
            .and_then(|name| self.profiles.get(name));
        ResolvedModelConfig {
            default: profile
                .and_then(|profile| profile.default.clone())
                .unwrap_or_else(|| self.default.clone()),
            api_base: profile
                .and_then(|profile| profile.api_base.clone())
                .or_else(|| self.api_base.clone()),
            api_key: profile
                .and_then(|profile| profile.api_key.clone())
                .or_else(|| self.api_key.clone()),
            temperature: profile
                .and_then(|profile| profile.temperature)
                .unwrap_or(self.temperature),
            max_tokens: profile
                .and_then(|profile| profile.max_tokens)
                .unwrap_or(self.max_tokens),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelProfile {
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub api_base: Option<String>,
    #[serde(default, skip_serializing)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelPricingConfig {
    pub input_per_million: f64,
    pub output_per_million: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedModelConfig {
    pub default: String,
    pub api_base: Option<String>,
    pub api_key: Option<String>,
    pub temperature: f32,
    pub max_tokens: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelProfileSummary {
    pub name: String,
    pub model: String,
    pub api_base: Option<String>,
    pub has_api_key: bool,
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
    pub active_profile: Option<String>,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelDiagnosticReport {
    pub active_profile: Option<String>,
    pub resolved_model: String,
    pub api_base: Option<String>,
    pub temperature: String,
    pub max_tokens: u32,
    pub credential_source: String,
    pub profiles: Vec<ModelProfileSummary>,
    pub diagnostics: Vec<ModelDiagnostic>,
    pub calibration: Option<ModelCalibrationPatch>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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

pub fn model_profile_summaries(config: &AppConfig) -> Vec<ModelProfileSummary> {
    let active = config.model.active_profile.as_deref();
    config
        .model
        .profiles
        .iter()
        .map(|(name, profile)| ModelProfileSummary {
            name: name.clone(),
            model: profile
                .default
                .clone()
                .unwrap_or_else(|| config.model.default.clone()),
            api_base: profile
                .api_base
                .clone()
                .or_else(|| config.model.api_base.clone()),
            has_api_key: profile.api_key.is_some() || config.model.api_key.is_some(),
            active: active == Some(name.as_str()),
        })
        .collect()
}

pub fn diagnose_model_config(
    config: &AppConfig,
    credential_source: impl Into<String>,
    tools: &[ToolDefinition],
) -> ModelDiagnosticReport {
    let resolved = config.model.resolved();
    let mut diagnostics = Vec::new();
    let mut calibration = None;

    if let Some(active_profile) = &config.model.active_profile {
        if !config.model.profiles.contains_key(active_profile) {
            let suggested = config.model.profiles.keys().next().cloned();
            let recommended_fix = suggested
                .as_ref()
                .map(|name| format!("set model.active_profile to {name}"))
                .unwrap_or_else(|| {
                    "remove model.active_profile or add a matching profile".to_owned()
                });
            diagnostics.push(ModelDiagnostic {
                severity: DiagnosticSeverity::Warning,
                code: "active_profile_missing".to_owned(),
                summary: format!("active_profile `{active_profile}` does not exist"),
                recommended_fix: recommended_fix.clone(),
            });
            if let Some(active_profile) = suggested {
                calibration = Some(ModelCalibrationPatch {
                    active_profile: Some(active_profile),
                    reason: "active profile is missing".to_owned(),
                });
            }
        }
    }

    if resolved.api_key.as_deref().unwrap_or_default().is_empty() {
        diagnostics.push(ModelDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: "credential_missing".to_owned(),
            summary: "model API credential is missing".to_owned(),
            recommended_fix:
                "set credential with `opend credentials set` or configure model api_key".to_owned(),
        });
    }

    for tool in tools {
        let schema = &tool.parameters_schema;
        let has_properties = schema
            .get("properties")
            .and_then(Value::as_object)
            .is_some_and(|properties| !properties.is_empty());
        if schema.get("type").and_then(Value::as_str) != Some("object") || !has_properties {
            diagnostics.push(ModelDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: "tool_schema_invalid".to_owned(),
                summary: format!("tool `{}` has an OpenAI-incompatible schema", tool.name),
                recommended_fix: "add object properties to the tool parameters schema".to_owned(),
            });
        }
    }

    ModelDiagnosticReport {
        active_profile: config.model.active_profile.clone(),
        resolved_model: resolved.default,
        api_base: resolved.api_base,
        temperature: resolved.temperature.to_string(),
        max_tokens: resolved.max_tokens,
        credential_source: credential_source.into(),
        profiles: model_profile_summaries(config),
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
                "The API key is missing, expired, or not accepted by the configured api_base."
                    .to_owned(),
            recommended_fix:
                "Run `opend credentials status` and set a valid key with `opend credentials set`."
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
            likely_cause: "The model name is wrong for the active api_base/profile.".to_owned(),
            recommended_fix: "Run `opend model profiles` and set model.default or model.active_profile to a known working value.".to_owned(),
            config_path,
            global_config_path: global_config_path.clone(),
        }
    } else if lower.contains("active_profile") || lower.contains("profile") {
        ErrorDiagnostic {
            category: "profile".to_owned(),
            summary: "Model profile configuration looks inconsistent.".to_owned(),
            likely_cause:
                "The active profile may not exist or may be missing model/api_base settings."
                    .to_owned(),
            recommended_fix:
                "Run `opend model calibrate --apply` to apply the suggested profile fix.".to_owned(),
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
    } else if lower.contains("permission denied") {
        ErrorDiagnostic {
            category: "permission".to_owned(),
            summary: "A tool call was denied by permissions.".to_owned(),
            likely_cause: "The requested action needs explicit approval or is classified as dangerous.".to_owned(),
            recommended_fix: "Review the permission prompt, use session allow when appropriate, or change permission mode intentionally.".to_owned(),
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
    pub auto_allow: Vec<String>,
    #[serde(default)]
    pub denied_commands: Vec<String>,
}

impl Default for PermissionConfig {
    fn default() -> Self {
        Self {
            mode: PermissionMode::Ask,
            auto_allow: vec![
                "read_file".to_owned(),
                "list_directory".to_owned(),
                "search_files".to_owned(),
                "find_files".to_owned(),
            ],
            denied_commands: vec![
                "rm -rf /".to_owned(),
                "rm -rf ~".to_owned(),
                "sudo rm".to_owned(),
                "mkfs".to_owned(),
                "dd if=".to_owned(),
            ],
        }
    }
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
    pub pre_tool_call: Vec<String>,
    #[serde(default)]
    pub post_tool_call: Vec<String>,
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

        // Project config disabled — all settings come from global config only.
        // if let Some(project_config) = paths.project.as_deref() {
        //     merge_value(&mut merged, load_optional_config(project_config)?);
        // }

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
            insert_path(&mut root, &["model", "default"], Value::String(value));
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

    #[test]
    fn parses_yaml_project_config() {
        let path = Path::new("config.yaml");
        let config = parse_config_text(
            path,
            r#"
model:
  default: gpt-test
permissions:
  mode: auto
context:
  max_output_lines: 50
"#,
        )
        .unwrap();

        assert_eq!(config.model.default, "gpt-test");
        assert_eq!(config.model.api_key.as_deref(), None);
        assert_eq!(config.permissions.mode, PermissionMode::Auto);
        assert_eq!(config.context.max_output_lines, 50);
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

        assert_eq!(config.model.api_key.as_deref(), Some("sk-test"));
        let serialized = serde_json::to_value(&config).unwrap();
        assert!(serialized["model"].get("api_key").is_none());
    }

    #[test]
    fn resolves_active_model_profile() {
        let path = Path::new("config.yaml");
        let config = parse_config_text(
            path,
            r#"
model:
  default: gpt-base
  api_base: https://base.example/v1
  api_key: sk-base
  active_profile: relay
  profiles:
    relay:
      default: gpt-relay
      api_base: https://relay.example/v1
      api_key: sk-relay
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
        assert!(serialized["model"]["profiles"]["relay"]
            .get("api_key")
            .is_none());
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
    fn model_diagnostics_detect_missing_active_profile_and_tool_schema() {
        let mut config = AppConfig::default();
        config.model.active_profile = Some("missing".to_owned());
        config.model.profiles.insert(
            "local".to_owned(),
            ModelProfile {
                default: Some("gpt-test".to_owned()),
                api_base: Some("http://localhost/v1".to_owned()),
                api_key: Some("sk-test".to_owned()),
                temperature: None,
                max_tokens: None,
            },
        );

        let report = diagnose_model_config(
            &config,
            "config",
            &[ToolDefinition {
                name: "bad_tool".to_owned(),
                description: "Bad".to_owned(),
                parameters_schema: serde_json::json!({"type": "object"}),
                permission_level: opend_protocol::PermissionLevel::Read,
            }],
        );

        assert!(report
            .diagnostics
            .iter()
            .any(|item| item.code == "active_profile_missing"));
        assert!(report
            .diagnostics
            .iter()
            .any(|item| item.code == "tool_schema_invalid"));
        assert_eq!(
            report.calibration.unwrap().active_profile.as_deref(),
            Some("local")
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
}
