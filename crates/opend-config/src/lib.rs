//! Configuration models and loading helpers.

use opend_protocol::PermissionMode;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            model: ModelConfig::default(),
            permissions: PermissionConfig::default(),
            context: ContextConfig::default(),
            session: SessionConfig::default(),
            hooks: HookConfig::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelConfig {
    pub default: String,
    #[serde(default)]
    pub api_base: Option<String>,
    pub temperature: f32,
    pub max_tokens: u32,
    #[serde(default)]
    pub router: std::collections::BTreeMap<String, String>,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            default: "gpt-4o".to_owned(),
            api_base: None,
            temperature: 0.0,
            max_tokens: 4096,
            router: std::collections::BTreeMap::new(),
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

        if let Some(project_config) = paths.project.as_deref() {
            merge_value(&mut merged, load_optional_config(project_config)?);
        }

        merge_value(&mut merged, parse_env_overrides());

        serde_json::from_value(merged).map_err(ConfigError::Decode)
    }

    pub fn paths(project_path: Option<&Path>) -> ConfigResult<ConfigPaths> {
        let global = home_dir()
            .ok_or(ConfigError::HomeUnavailable)?
            .join(GLOBAL_CONFIG_RELATIVE_PATH);
        let project = project_path.map(|path| path.join(PROJECT_CONFIG_RELATIVE_PATH));
        Ok(ConfigPaths { global, project })
    }
}

pub fn load_project_config(path: impl AsRef<Path>) -> ConfigResult<AppConfig> {
    let path = path.as_ref();
    let text = fs::read_to_string(path).map_err(|source| ConfigError::Read {
        path: path.display().to_string(),
        source,
    })?;
    parse_config_text(path, &text)
}

fn load_optional_config(path: &Path) -> ConfigResult<Value> {
    if !path.exists() {
        return Ok(Value::Object(Map::new()));
    }
    let text = fs::read_to_string(path).map_err(|source| ConfigError::Read {
        path: path.display().to_string(),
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
                path: path.display().to_string(),
                source,
            })?;
            serde_json::to_value(value).map_err(ConfigError::Decode)
        }
        _ => serde_yaml::from_str(text).map_err(|source| ConfigError::ParseYaml {
            path: path.display().to_string(),
            source,
        }),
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
    home_dir()
        .map(|path| path.join(".opend").join("sessions"))
        .unwrap_or_else(|| PathBuf::from(".opend").join("sessions"))
        .display()
        .to_string()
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
        assert_eq!(config.permissions.mode, PermissionMode::Auto);
        assert_eq!(config.context.max_output_lines, 50);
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
