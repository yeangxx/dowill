//! Built-in local tools for OpenD.

mod web;

use crate::{
    read_document_tool_schema, DocumentRuntimeConfig, DocumentTool, DynamicToolPolicy,
    DynamicToolRegistry, ToolFactory, ToolFactoryInstallRequest,
};
use async_trait::async_trait;
use opend_core::ToolRegistry;
use opend_credentials::redact_text;
use opend_protocol::{
    path_escapes_project_root, ChangeId, CommandOutput, FileChange, GeneratedToolKind,
    GeneratedToolRiskLevel, McpAdapterConfig, McpServerConfig, MutationApplyRequest,
    MutationApplyResult, MutationOperation, MutationPreview, PermissionLevel, PluginEntrypoint,
    PluginManifest, ToolCall, ToolContext, ToolDefinition, ToolProposal, ToolResult,
};
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tempfile::NamedTempFile;
use thiserror::Error;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    process::Command,
    sync::Mutex as AsyncMutex,
    time,
};
use tokio_util::sync::CancellationToken;

pub use web::tool::WebSearchProviderRuntimeConfig;

pub type ToolsResult<T> = Result<T, ToolsError>;

const DEFAULT_MAX_FILE_SIZE: u64 = 1_000_000;
const DEFAULT_MAX_OUTPUT_LINES: usize = 200;
const DEFAULT_MAX_COMMAND_OUTPUT_BYTES: usize = 50_000;
const DEFAULT_COMMAND_TIMEOUT_SECS: u64 = 30;
const MCP_REQUEST_TIMEOUT_SECS: u64 = 20;

const DEFAULT_IGNORE_PATTERNS: &[&str] = &[
    ".git/",
    "__pycache__/",
    "node_modules/",
    ".opend/",
    "target/",
    "*.pyc",
    ".env",
];

const ALWAYS_SKIP_DIRS: &[&str] = &[
    ".git",
    "__pycache__",
    "node_modules",
    ".venv",
    "venv",
    ".tox",
    ".pytest_cache",
    ".ruff_cache",
    ".hg",
    ".svn",
    "dist",
    "build",
    ".eggs",
    ".opend",
    "target",
];

#[derive(Debug, Error)]
pub enum ToolsError {
    #[error("path cannot be resolved: {0}")]
    PathResolution(String),
    #[error("path is outside project root: {path} is not within {root}")]
    OutsideProject { path: String, root: String },
    #[error("path is ignored by .opendignore: {0}")]
    Ignored(String),
    #[error("tool not found: {0}")]
    ToolNotFound(String),
    #[error("invalid arguments for {tool}: {message}")]
    InvalidArguments { tool: String, message: String },
    #[error("plugin manifest error at {path}: {message}")]
    PluginManifest { path: String, message: String },
    #[error("mcp config error at {path}: {message}")]
    McpConfig { path: String, message: String },
    #[error("generated tools path error: {0}")]
    GeneratedToolPath(String),
    #[error("generated tool validation failed: {0}")]
    GeneratedToolValidation(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Clone, Debug)]
pub struct OpenDIgnore {
    patterns: Vec<String>,
}

impl OpenDIgnore {
    pub fn find_and_load(project_root: impl AsRef<Path>) -> Self {
        let path = project_root.as_ref().join(".opendignore");
        if let Ok(text) = fs::read_to_string(path) {
            Self::new(text.lines().map(ToOwned::to_owned).collect())
        } else {
            Self::default()
        }
    }

    pub fn new(patterns: Vec<String>) -> Self {
        Self { patterns }
    }

    pub fn is_ignored(&self, path: impl AsRef<Path>) -> bool {
        let rel = normalize_separators(path.as_ref());
        let basename = path
            .as_ref()
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");

        let mut ignored = false;
        for raw in &self.patterns {
            let mut pattern = raw.trim();
            if pattern.is_empty() || pattern.starts_with('#') {
                continue;
            }

            let negated = pattern.starts_with('!');
            if negated {
                pattern = &pattern[1..];
            }

            let directory_pattern = pattern.ends_with('/');
            pattern = pattern.trim_end_matches('/');

            let matched = if directory_pattern {
                rel == pattern || rel.starts_with(&format!("{pattern}/"))
            } else {
                glob_match(pattern, &rel) || glob_match(pattern, basename)
            };

            if matched {
                ignored = !negated;
            }
        }

        ignored
    }
}

impl Default for OpenDIgnore {
    fn default() -> Self {
        Self {
            patterns: DEFAULT_IGNORE_PATTERNS
                .iter()
                .map(|item| (*item).to_owned())
                .collect(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct PathValidator {
    project_root: PathBuf,
    ignore: OpenDIgnore,
    allow_outside_project: bool,
}

impl PathValidator {
    pub fn new(project_root: impl AsRef<Path>, ignore: OpenDIgnore) -> ToolsResult<Self> {
        let project_root = project_root
            .as_ref()
            .canonicalize()
            .map_err(|_| ToolsError::PathResolution(project_root.as_ref().display().to_string()))?;
        Ok(Self {
            project_root,
            ignore,
            allow_outside_project: false,
        })
    }

    pub fn validate(&self, path: impl AsRef<Path>, check_ignore: bool) -> ToolsResult<PathBuf> {
        let path = path.as_ref();
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.project_root.join(path)
        };
        let resolved = normalize_path(candidate)?;

        if !self.allow_outside_project && !path_starts_with(&resolved, &self.project_root) {
            return Err(ToolsError::OutsideProject {
                path: resolved.display().to_string(),
                root: self.project_root.display().to_string(),
            });
        }

        if check_ignore {
            if let Ok(relative) = resolved.strip_prefix(&self.project_root) {
                if self.ignore.is_ignored(relative) {
                    return Err(ToolsError::Ignored(normalize_separators(relative)));
                }
            }
        }

        Ok(resolved)
    }

    pub fn validate_for_write(&self, path: impl AsRef<Path>) -> ToolsResult<PathBuf> {
        let path = path.as_ref();
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.project_root.join(path)
        };
        let resolved = normalize_writable_path(candidate)?;

        if !self.allow_outside_project && !path_starts_with(&resolved, &self.project_root) {
            return Err(ToolsError::OutsideProject {
                path: resolved.display().to_string(),
                root: self.project_root.display().to_string(),
            });
        }

        if let Ok(relative) = resolved.strip_prefix(&self.project_root) {
            if self.ignore.is_ignored(relative) {
                return Err(ToolsError::Ignored(normalize_separators(relative)));
            }
        }

        Ok(resolved)
    }

    pub fn project_root(&self) -> &Path {
        &self.project_root
    }

    pub fn ignore(&self) -> &OpenDIgnore {
        &self.ignore
    }
}

#[derive(Clone, Debug)]
pub struct ToolRuntimeConfig {
    pub project_root: PathBuf,
    pub max_file_size: u64,
    pub max_output_lines: usize,
    pub max_command_output_bytes: usize,
    pub default_command_timeout: Duration,
    pub denied_command_patterns: Vec<String>,
    pub built_in_tools: BTreeMap<String, bool>,
    pub dynamic_tools: opend_config::DynamicToolSettings,
    pub web: web::WebRuntimeConfig,
    pub document: DocumentRuntimeConfig,
}

impl ToolRuntimeConfig {
    pub fn new(project_root: impl AsRef<Path>) -> Self {
        Self {
            project_root: project_root.as_ref().to_path_buf(),
            max_file_size: DEFAULT_MAX_FILE_SIZE,
            max_output_lines: DEFAULT_MAX_OUTPUT_LINES,
            max_command_output_bytes: DEFAULT_MAX_COMMAND_OUTPUT_BYTES,
            default_command_timeout: Duration::from_secs(DEFAULT_COMMAND_TIMEOUT_SECS),
            denied_command_patterns: opend_config::default_denied_command_patterns(),
            built_in_tools: BTreeMap::new(),
            dynamic_tools: opend_config::DynamicToolSettings::default(),
            web: web::WebRuntimeConfig::default(),
            document: DocumentRuntimeConfig::new(project_root.as_ref()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProjectToolRegistry {
    built_in: BuiltInToolRegistry,
    plugin_tools: BTreeMap<String, LoadedPluginTool>,
    mcp_servers: BTreeMap<String, LoadedMcpServer>,
    dynamic_tools: Option<Arc<AsyncMutex<DynamicToolRegistry>>>,
    definitions: BTreeMap<String, ToolDefinition>,
}

#[derive(Clone, Debug)]
struct LoadedPluginTool {
    plugin_id: String,
    definition: ToolDefinition,
}

#[derive(Clone, Debug)]
struct LoadedMcpServer {
    config: McpServerConfig,
    tools: BTreeMap<String, ToolDefinition>,
}

#[derive(Clone, Debug)]
struct PreparedMutation {
    path: PathBuf,
    existed_before: bool,
    before_hash: String,
    updated: String,
    output: String,
    preview: MutationPreview,
}

impl ProjectToolRegistry {
    pub async fn new(config: ToolRuntimeConfig) -> ToolsResult<Self> {
        let built_in = BuiltInToolRegistry::new(config.clone())?;
        let mut definitions = built_in
            .list_tools()
            .into_iter()
            .map(|definition| (definition.name.clone(), definition))
            .collect::<BTreeMap<_, _>>();
        if config.dynamic_tools.enable_dynamic_tool_creation {
            for definition in dynamic_factory_tool_definitions() {
                definitions.insert(definition.name.clone(), definition);
            }
        }
        let plugin_tools = load_plugin_manifests(built_in.validator.project_root())?;
        for tool in plugin_tools.values() {
            definitions.insert(tool.definition.name.clone(), tool.definition.clone());
        }
        let mcp_servers = load_mcp_servers(built_in.validator.project_root()).await?;
        for server in mcp_servers.values() {
            for definition in server.tools.values() {
                definitions.insert(definition.name.clone(), definition.clone());
            }
        }
        let dynamic_policy = DynamicToolPolicy::new(config.dynamic_tools.clone());
        let dynamic_tools = if dynamic_policy.enabled()
            && !dynamic_policy
                .settings
                .generated_tools_root_path
                .trim()
                .is_empty()
        {
            DynamicToolRegistry::load(built_in.validator.project_root(), dynamic_policy, true)?
        } else {
            None
        };
        if let Some(dynamic) = dynamic_tools.as_ref() {
            for definition in dynamic.list_tools() {
                definitions.insert(definition.name.clone(), definition);
            }
        }
        let dynamic_tools = dynamic_tools.map(|registry| Arc::new(AsyncMutex::new(registry)));
        Ok(Self {
            built_in,
            plugin_tools,
            mcp_servers,
            dynamic_tools,
            definitions,
        })
    }

    pub async fn execute_named(&self, name: &str, arguments: Value) -> ToolResult {
        if name.is_empty() {
            return ToolResult::fail(
                "tool name is empty — the model response may be malformed. \
                 This usually means the model provider did not include the function name in its tool call response."
            );
        }
        if self.built_in.definitions.contains_key(name) {
            return self.built_in.execute_named(name, arguments).await;
        }
        if is_dynamic_factory_tool_name(name) {
            if !self
                .built_in
                .config
                .dynamic_tools
                .enable_dynamic_tool_creation
            {
                return ToolResult::fail("dynamic tool creation is disabled by settings");
            }
            return self.execute_factory_tool(name, arguments).await;
        }
        if let Some(tool) = self.plugin_tools.get(name) {
            return ToolResult::fail(format!(
                "plugin tool execution is not enabled yet: {} from {}",
                tool.definition.name, tool.plugin_id
            ));
        }
        if let Some(dynamic) = self.dynamic_tools.as_ref() {
            let invocation = {
                let dynamic = dynamic.lock().await;
                dynamic.invocation(name)
            };
            if let Some((runtime, tool_dir, manifest)) = invocation {
                let ctx = ToolContext {
                    session_id: opend_protocol::SessionId::from("dynamic-tool"),
                    project_root: self.built_in.validator.project_root().display().to_string(),
                };
                return runtime.invoke(tool_dir, manifest, ctx, arguments).await;
            }
        }
        if let Some((server_name, tool_name)) = parse_mcp_tool_name(name) {
            let Some(server) = self.mcp_servers.get(server_name) else {
                return ToolResult::fail(format!("MCP server not loaded: {server_name}"));
            };
            return call_mcp_tool(
                &server.config,
                tool_name,
                arguments,
                self.built_in.validator.project_root(),
            )
            .await;
        }
        ToolResult::fail(format!("Tool not found: {name}"))
    }

    async fn execute_with_context(
        &self,
        ctx: ToolContext,
        name: &str,
        arguments: Value,
    ) -> ToolResult {
        if name.is_empty() {
            return ToolResult::fail(
                "tool name is empty - the model response may be malformed. \
                 This usually means the model provider did not include the function name in its tool call response.",
            );
        }
        if self.built_in.definitions.contains_key(name) {
            return self.built_in.execute_named(name, arguments).await;
        }
        if is_dynamic_factory_tool_name(name) {
            if !self
                .built_in
                .config
                .dynamic_tools
                .enable_dynamic_tool_creation
            {
                return ToolResult::fail("dynamic tool creation is disabled by settings");
            }
            return self.execute_factory_tool(name, arguments).await;
        }
        if let Some(tool) = self.plugin_tools.get(name) {
            return ToolResult::fail(format!(
                "plugin tool execution is not enabled yet: {} from {}",
                tool.definition.name, tool.plugin_id
            ));
        }
        if let Some(dynamic) = self.dynamic_tools.as_ref() {
            let invocation = {
                let dynamic = dynamic.lock().await;
                dynamic.invocation(name)
            };
            if let Some((runtime, tool_dir, manifest)) = invocation {
                return runtime.invoke(tool_dir, manifest, ctx, arguments).await;
            }
        }
        if let Some((server_name, tool_name)) = parse_mcp_tool_name(name) {
            let Some(server) = self.mcp_servers.get(server_name) else {
                return ToolResult::fail(format!("MCP server not loaded: {server_name}"));
            };
            return call_mcp_tool(
                &server.config,
                tool_name,
                arguments,
                self.built_in.validator.project_root(),
            )
            .await;
        }
        ToolResult::fail(format!("Tool not found: {name}"))
    }

    async fn execute_with_context_cancellable(
        &self,
        ctx: ToolContext,
        name: &str,
        arguments: Value,
        cancellation: CancellationToken,
    ) -> ToolResult {
        if self.built_in.definitions.contains_key(name) {
            return self
                .built_in
                .execute_named_cancellable(name, arguments, cancellation)
                .await;
        }
        tokio::select! {
            _ = cancellation.cancelled() => ToolResult::fail("tool execution cancelled"),
            result = self.execute_with_context(ctx, name, arguments) => result,
        }
    }

    async fn execute_factory_tool(&self, name: &str, arguments: Value) -> ToolResult {
        let Some(dynamic) = self.dynamic_tools.as_ref() else {
            return ToolResult::fail("dynamic tool creation is not configured");
        };
        match name {
            "tool_registry_list" => ToolResult::ok(
                serde_json::to_string_pretty(
                    &dynamic
                        .lock()
                        .await
                        .list_tools()
                        .into_iter()
                        .map(|tool| {
                            json!({
                                "name": tool.name,
                                "description": tool.description,
                                "permission_level": tool.permission_level,
                            })
                        })
                        .collect::<Vec<_>>(),
                )
                .unwrap_or_else(|_| "[]".to_owned()),
            ),
            "tool_discovery_analysis" => {
                let task = arguments
                    .get("task_description")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let engine = crate::ToolDiscoveryEngine::new(
                    self.built_in.list_tools(),
                    dynamic.lock().await.list_tools(),
                    self.mcp_servers
                        .values()
                        .flat_map(|server| server.tools.values().cloned())
                        .collect(),
                );
                let candidates = engine.discover(task);
                ToolResult::ok(serde_json::to_string_pretty(&candidates).unwrap_or_default())
            }
            "tool_factory_install" => {
                let request = match parse_tool_factory_install_request(&arguments) {
                    Ok(request) => request,
                    Err(error) => return ToolResult::fail(error),
                };
                let policy = DynamicToolPolicy::new(self.built_in.config.dynamic_tools.clone());
                let available_tools = self.definitions.values().cloned().collect();
                let mut dynamic = dynamic.lock().await;
                let mut factory = ToolFactory {
                    registry: &mut dynamic,
                    policy,
                    available_tools,
                };
                match factory.install(request) {
                    Ok(result) => ToolResult::ok(
                        serde_json::to_string_pretty(&json!({
                            "reuse": result.reuse,
                            "validation": result.validation,
                            "manifest": result.manifest,
                            "registered": result.registered
                        }))
                        .unwrap_or_default(),
                    ),
                    Err(error) => ToolResult::fail(error.to_string()),
                }
            }
            "tool_registry_invoke" => {
                let tool_name = arguments
                    .get("tool_name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let input = arguments.get("input").cloned().unwrap_or(Value::Null);
                let ctx = ToolContext {
                    session_id: opend_protocol::SessionId::from("dynamic-tool"),
                    project_root: self.built_in.validator.project_root().display().to_string(),
                };
                let invocation = {
                    let dynamic = dynamic.lock().await;
                    dynamic.invocation(tool_name)
                };
                match invocation {
                    Some((runtime, tool_dir, manifest)) => {
                        runtime.invoke(tool_dir, manifest, ctx, input).await
                    }
                    None => ToolResult::fail(format!("generated tool not found: {tool_name}")),
                }
            }
            _ => ToolResult::fail(format!("Tool not found: {name}")),
        }
    }
}

#[async_trait]
impl ToolRegistry for ProjectToolRegistry {
    fn list_tools(&self) -> Vec<ToolDefinition> {
        self.definitions.values().cloned().collect()
    }

    async fn execute(&self, _ctx: ToolContext, call: ToolCall) -> ToolResult {
        self.execute_with_context(_ctx, &call.name, call.arguments)
            .await
    }

    async fn execute_cancellable(
        &self,
        ctx: ToolContext,
        call: ToolCall,
        cancellation: CancellationToken,
    ) -> ToolResult {
        self.execute_with_context_cancellable(ctx, &call.name, call.arguments, cancellation)
            .await
    }
}

#[derive(Clone, Debug)]
pub struct BuiltInToolRegistry {
    validator: PathValidator,
    config: ToolRuntimeConfig,
    definitions: BTreeMap<String, ToolDefinition>,
    document_tool: DocumentTool,
}

impl BuiltInToolRegistry {
    pub fn new(config: ToolRuntimeConfig) -> ToolsResult<Self> {
        let ignore = OpenDIgnore::find_and_load(&config.project_root);
        let validator = PathValidator::new(&config.project_root, ignore)?;
        let definitions = core_tool_definitions()
            .into_iter()
            .filter(|definition| built_in_tool_enabled(&config, &definition.name))
            .map(|definition| (definition.name.clone(), definition))
            .collect();

        let document_tool = DocumentTool::new(config.document.clone());

        Ok(Self {
            validator,
            config,
            definitions,
            document_tool,
        })
    }

    pub async fn execute_named(&self, name: &str, arguments: Value) -> ToolResult {
        self.execute_named_with_cancellation(name, arguments, None)
            .await
    }

    async fn execute_named_cancellable(
        &self,
        name: &str,
        arguments: Value,
        cancellation: CancellationToken,
    ) -> ToolResult {
        self.execute_named_with_cancellation(name, arguments, Some(cancellation))
            .await
    }

    async fn execute_named_with_cancellation(
        &self,
        name: &str,
        arguments: Value,
        cancellation: Option<CancellationToken>,
    ) -> ToolResult {
        if !built_in_tool_enabled(&self.config, name) && is_core_tool_name(name) {
            return fail_with_kind(
                "tool_disabled",
                format!("built-in tool is disabled: {name}"),
            );
        }
        let result = match name {
            "read_file" => self.read_file(&arguments),
            "list_directory" => self.list_directory(&arguments),
            "find_files" => self.find_files(&arguments),
            "search_files" => self.search_files(&arguments),
            "show_diff" => self.show_diff(&arguments),
            "preview_mutation" => self.preview_mutation_tool(&arguments),
            "apply_mutation" => self.apply_mutation_tool(&arguments),
            "write_file" => self.write_file(&arguments),
            "edit_file" => self.edit_file(&arguments),
            "apply_patch" => self.apply_patch(&arguments),
            "run_command" => self.run_command(&arguments, cancellation).await,
            "read_document" => {
                self.document_tool
                    .execute(&arguments, self.validator.project_root())
                    .await
            }
            "web_research" => web::execute_web_research(&self.config.web, &arguments).await,
            "web_source_open" => web::execute_web_source_open(&self.config.web, &arguments).await,
            "web_provider_status" => {
                web::execute_web_provider_status(&self.config.web, &arguments).await
            }
            "web_search" => web::execute_web_search(&self.config.web, &arguments).await,
            "web_open_page" => web::execute_web_open_page(&self.config.web, &arguments).await,
            "web_extract_links" => {
                web::execute_web_extract_links(&self.config.web, &arguments).await
            }
            "web_explore" => web::execute_web_explore(&self.config.web, &arguments).await,
            "web_extract_api_spec" => {
                web::execute_web_extract_api_spec(&self.config.web, &arguments).await
            }
            _ => fail_with_kind("tool_not_found", format!("Tool not found: {name}")),
        };
        classify_tool_result(result)
    }

    pub fn preview_mutation_request(
        &self,
        request: &MutationApplyRequest,
    ) -> Result<MutationPreview, String> {
        self.prepare_mutation(request)
            .map(|prepared| prepared.preview)
    }

    pub fn apply_mutation_request(
        &self,
        request: &MutationApplyRequest,
    ) -> Result<MutationApplyResult, String> {
        let prepared = self.prepare_mutation(request)?;
        let preview = prepared.preview.clone();
        commit_prepared_mutation(&prepared)?;

        Ok(MutationApplyResult {
            output: prepared.output,
            preview: preview.clone(),
            file_change: FileChange {
                id: ChangeId::new(),
                path: prepared.path.display().to_string(),
                before_hash: Some(preview.before_hash.clone()),
                after_hash: Some(preview.after_hash.clone()),
                diff: Some(preview.diff.clone()),
            },
        })
    }

    fn read_file(&self, arguments: &Value) -> ToolResult {
        let path_arg = match required_str(arguments, "path") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let start_line = optional_usize(arguments, "start_line");
        let end_line = optional_usize(arguments, "end_line");

        let path = match self.validator.validate(path_arg, true) {
            Ok(path) => path,
            Err(error) => return ToolResult::fail(format!("path safety check failed: {error}")),
        };
        if !path.exists() {
            return fail_with_kind("not_found", format!("file does not exist: {path_arg}"));
        }
        if path.is_dir() {
            return fail_with_kind("invalid_input", format!("path is a directory: {path_arg}"));
        }

        let file_size = match path.metadata() {
            Ok(metadata) => metadata.len(),
            Err(error) => {
                return fail_with_kind("io", format!("failed to stat file: {error}"));
            }
        };
        if file_size > self.config.max_file_size && start_line.is_none() && end_line.is_none() {
            return fail_with_kind(
                "file_too_large",
                format!(
                "file is too large ({file_size} bytes, limit {} bytes); use start_line/end_line",
                self.config.max_file_size
                ),
            );
        }

        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => return fail_with_kind("io", format!("failed to read file: {error}")),
        };
        if looks_binary(&bytes) {
            return fail_with_kind(
                "binary_file",
                format!("file appears to be binary; text read is refused: {path_arg}"),
            );
        }
        let content = match String::from_utf8(bytes) {
            Ok(content) => content,
            Err(error) => {
                return fail_with_kind(
                    "non_utf8_text",
                    format!("file is not valid UTF-8 text: {error}"),
                );
            }
        };
        let lines = content.lines().collect::<Vec<_>>();
        let total_lines = lines.len();

        let output = if start_line.is_some() || end_line.is_some() {
            let start = start_line.unwrap_or(1).max(1);
            let end = end_line.unwrap_or(total_lines).min(total_lines);
            let selected = if start <= end && total_lines > 0 {
                lines[start - 1..end].join("\n")
            } else {
                String::new()
            };
            format!("[file: {path_arg}, lines {start}-{end} / {total_lines}]\n{selected}")
        } else if total_lines > self.config.max_output_lines {
            let kept = lines[..self.config.max_output_lines].join("\n");
            format!(
                "[file: {path_arg}, {total_lines} lines, showing first {}]\n{kept}\n... omitted {} lines ...",
                self.config.max_output_lines,
                total_lines - self.config.max_output_lines
            )
        } else {
            format!("[file: {path_arg}, {total_lines} lines]\n{content}")
        };

        ok_with_metadata(
            output.trim_end().to_owned(),
            json!({"path": path.display().to_string(), "total_lines": total_lines}),
        )
    }

    fn list_directory(&self, arguments: &Value) -> ToolResult {
        let path_arg = optional_str(arguments, "path").unwrap_or(".");
        let recursive = optional_bool(arguments, "recursive").unwrap_or(false);
        let max_entries = optional_usize(arguments, "max_entries").unwrap_or(200);

        let path = match self.validator.validate(path_arg, true) {
            Ok(path) => path,
            Err(error) => return ToolResult::fail(format!("path safety check failed: {error}")),
        };
        if !path.exists() {
            return ToolResult::fail(format!("directory does not exist: {path_arg}"));
        }
        if !path.is_dir() {
            return ToolResult::fail(format!("path is not a directory: {path_arg}"));
        }

        let mut entries = Vec::new();
        let mut count = 0;
        self.collect_directory_entries(
            &path,
            &path,
            recursive,
            0,
            max_entries,
            &mut count,
            &mut entries,
        );

        if count >= max_entries {
            entries.push(format!("... reached max entries ({max_entries})"));
        }

        ok_with_metadata(
            format!("[directory: {path_arg}]\n{}", entries.join("\n")),
            json!({"path": path.display().to_string(), "entry_count": count}),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_directory_entries(
        &self,
        dir: &Path,
        base: &Path,
        recursive: bool,
        depth: usize,
        max_entries: usize,
        count: &mut usize,
        entries: &mut Vec<String>,
    ) {
        if *count >= max_entries {
            return;
        }

        let mut items = match fs::read_dir(dir) {
            Ok(items) => items
                .filter_map(Result::ok)
                .map(|item| item.path())
                .collect::<Vec<_>>(),
            Err(_) => {
                entries.push(format!("{}(permission denied)", "  ".repeat(depth)));
                return;
            }
        };
        items.sort_by_key(|path| (!path.is_dir(), path.file_name().map(OsString::from)));

        for item in items {
            if *count >= max_entries {
                break;
            }
            if self.should_skip_path(&item, base) {
                continue;
            }

            let name = item
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            let indent = "  ".repeat(depth + 1);
            if item.is_dir() {
                entries.push(format!("{indent}[dir] {name}/"));
                *count += 1;
                if recursive {
                    self.collect_directory_entries(
                        &item,
                        base,
                        true,
                        depth + 1,
                        max_entries,
                        count,
                        entries,
                    );
                }
            } else {
                let size = item.metadata().map(|metadata| metadata.len()).unwrap_or(0);
                entries.push(format!("{indent}[file] {name} ({size}B)"));
                *count += 1;
            }
        }
    }

    fn find_files(&self, arguments: &Value) -> ToolResult {
        let pattern = match required_str(arguments, "pattern") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let path_arg = optional_str(arguments, "path").unwrap_or(".");
        let max_results = optional_usize(arguments, "max_results").unwrap_or(100);

        let root = match self.validator.validate(path_arg, false) {
            Ok(path) => path,
            Err(error) => return ToolResult::fail(format!("path safety check failed: {error}")),
        };
        if !root.is_dir() {
            return ToolResult::fail(format!("path is not a directory: {path_arg}"));
        }

        let mut matches = Vec::new();
        let mut scanned = 0usize;
        self.walk_files(&root, &root, &mut |file| {
            scanned += 1;
            let rel = file.strip_prefix(&root).unwrap_or(file);
            let rel_text = normalize_separators(rel);
            if glob_match(pattern, &rel_text)
                || file
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| glob_match(pattern, name))
            {
                matches.push(rel_text);
            }
            matches.len() < max_results
        });
        matches.sort();

        if matches.is_empty() {
            return ok_with_metadata(
                format!("no files matched '{pattern}' under {path_arg}"),
                json!({"match_count": 0, "total_scanned": scanned}),
            );
        }

        let mut output = format!("found {} files matching '{pattern}':", matches.len());
        for item in &matches {
            output.push_str(&format!("\n  {item}"));
        }
        if matches.len() >= max_results {
            output.push_str(&format!("\n... reached max results ({max_results})"));
        }

        ok_with_metadata(
            output,
            json!({"match_count": matches.len(), "total_scanned": scanned}),
        )
    }

    fn search_files(&self, arguments: &Value) -> ToolResult {
        let pattern = match required_str(arguments, "pattern") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let path_arg = optional_str(arguments, "path").unwrap_or(".");
        let include = optional_str(arguments, "include");
        let max_results = optional_usize(arguments, "max_results").unwrap_or(50);

        let regex = match Regex::new(pattern) {
            Ok(regex) => regex,
            Err(error) => return ToolResult::fail(format!("invalid regex: {error}")),
        };
        let root = match self.validator.validate(path_arg, true) {
            Ok(path) => path,
            Err(error) => return ToolResult::fail(format!("path safety check failed: {error}")),
        };

        let mut files = Vec::new();
        if root.is_file() {
            files.push(root.clone());
        } else if root.is_dir() {
            self.walk_files(&root, &root, &mut |file| {
                files.push(file.to_path_buf());
                true
            });
        } else {
            return ToolResult::fail(format!("path does not exist: {path_arg}"));
        }

        let mut matches = Vec::new();
        let mut searched = 0usize;
        let mut files_with_match = 0usize;
        for file in files {
            if matches.len() >= max_results {
                break;
            }
            if let Some(include) = include {
                let name = file
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("");
                if !glob_match(include, name) {
                    continue;
                }
            }
            if file
                .metadata()
                .map(|metadata| metadata.len())
                .unwrap_or(u64::MAX)
                > self.config.max_file_size
            {
                continue;
            }

            let content = match fs::read_to_string(&file) {
                Ok(content) => content,
                Err(_) => continue,
            };
            searched += 1;
            let mut had_match = false;
            for (line_index, line) in content.lines().enumerate() {
                if matches.len() >= max_results {
                    break;
                }
                if regex.is_match(line) {
                    let display_path = file
                        .strip_prefix(self.validator.project_root())
                        .map(normalize_separators)
                        .unwrap_or_else(|_| file.display().to_string());
                    matches.push(format!(
                        "{}:{}: {}",
                        display_path,
                        line_index + 1,
                        line.trim()
                    ));
                    had_match = true;
                }
            }
            if had_match {
                files_with_match += 1;
            }
        }

        if matches.is_empty() {
            return ok_with_metadata(
                format!("no matches found; searched {searched} files under {path_arg}"),
                json!({"match_count": 0, "files_searched": searched}),
            );
        }

        let mut output = format!(
            "found {} matches ({files_with_match}/{searched} files):",
            matches.len()
        );
        for item in &matches {
            output.push_str(&format!("\n{item}"));
        }
        if matches.len() >= max_results {
            output.push_str(&format!("\n... reached max results ({max_results})"));
        }

        ok_with_metadata(
            output,
            json!({"match_count": matches.len(), "files_searched": searched}),
        )
    }

    fn show_diff(&self, arguments: &Value) -> ToolResult {
        let path_arg = match required_str(arguments, "path") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let new_text =
            optional_str(arguments, "new_text").or_else(|| optional_str(arguments, "content"));
        let new_path_arg = optional_str(arguments, "new_path");
        let context_lines = optional_usize(arguments, "context_lines").unwrap_or(3);

        let path = match self.validator.validate(path_arg, true) {
            Ok(path) => path,
            Err(error) => return ToolResult::fail(format!("path safety check failed: {error}")),
        };
        let _old = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) => return ToolResult::fail(format!("failed to read file: {error}")),
        };
        let new_content = if let Some(new_text) = new_text {
            new_text.to_owned()
        } else if let Some(new_path_arg) = new_path_arg {
            let new_path = match self.validator.validate(new_path_arg, true) {
                Ok(path) => path,
                Err(error) => {
                    return ToolResult::fail(format!("path safety check failed: {error}"))
                }
            };
            let new_content = match fs::read_to_string(&new_path) {
                Ok(content) => content,
                Err(error) => {
                    return ToolResult::fail(format!("failed to read comparison file: {error}"))
                }
            };
            new_content
        } else {
            return ToolResult::fail("new_text or new_path is required");
        };
        let request = MutationApplyRequest {
            path: path_arg.to_owned(),
            mutation: MutationOperation::Write {
                content: new_content,
            },
            expected_hash: None,
            context_lines: Some(context_lines),
        };
        match self.preview_mutation_request(&request) {
            Ok(preview) if preview.diff.is_empty() => ToolResult::ok("no differences"),
            Ok(preview) => {
                let (added, removed) = diff_stats(&preview.diff);
                ok_with_metadata(
                    preview.diff,
                    json!({
                        "added": added,
                        "removed": removed,
                        "before_hash": preview.before_hash,
                        "after_hash": preview.after_hash,
                        "changed": preview.changed,
                        "path": path.display().to_string(),
                    }),
                )
            }
            Err(error) => ToolResult::fail(error),
        }
    }

    fn write_file(&self, arguments: &Value) -> ToolResult {
        let path_arg = match required_str(arguments, "path") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let content = match required_str(arguments, "content") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let request = MutationApplyRequest {
            path: path_arg.to_owned(),
            mutation: MutationOperation::Write {
                content: content.to_owned(),
            },
            expected_hash: optional_non_empty_str(arguments, "expected_hash")
                .map(ToOwned::to_owned),
            context_lines: Some(3),
        };
        self.apply_mutation_tool_result(&request)
    }

    fn edit_file(&self, arguments: &Value) -> ToolResult {
        let path_arg = match required_str(arguments, "path") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let old_text = match required_str(arguments, "old_text") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let new_text = match required_str(arguments, "new_text") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let replace_all = optional_bool(arguments, "replace_all").unwrap_or(false);
        let request = MutationApplyRequest {
            path: path_arg.to_owned(),
            mutation: MutationOperation::Replace {
                old_text: old_text.to_owned(),
                new_text: new_text.to_owned(),
                replace_all,
            },
            expected_hash: optional_non_empty_str(arguments, "expected_hash")
                .map(ToOwned::to_owned),
            context_lines: Some(3),
        };
        self.apply_mutation_tool_result(&request)
    }

    fn apply_patch(&self, arguments: &Value) -> ToolResult {
        let path_arg = match required_str(arguments, "path") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let patch = match required_str(arguments, "patch") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let dry_run = optional_bool(arguments, "dry_run").unwrap_or(false);
        let expected_hash = optional_non_empty_str(arguments, "expected_hash")
            .or_else(|| optional_non_empty_str(arguments, "before_hash"));
        let request = MutationApplyRequest {
            path: path_arg.to_owned(),
            mutation: MutationOperation::Patch {
                patch: patch.to_owned(),
            },
            expected_hash: expected_hash.map(ToOwned::to_owned),
            context_lines: Some(3),
        };
        if dry_run {
            return self.preview_mutation_tool(&json!(request));
        }
        self.apply_mutation_tool_result(&request)
    }

    fn preview_mutation_tool(&self, arguments: &Value) -> ToolResult {
        let request = match mutation_request_from_value(arguments) {
            Ok(request) => request,
            Err(result) => return *result,
        };
        match self.preview_mutation_request(&request) {
            Ok(preview) => ok_with_metadata(
                if preview.diff.is_empty() {
                    "no differences".to_owned()
                } else {
                    preview.diff.clone()
                },
                json!({
                    "path": preview.path,
                    "changed": preview.changed,
                    "before_hash": preview.before_hash,
                    "after_hash": preview.after_hash,
                    "diff": preview.diff,
                }),
            ),
            Err(error) => ToolResult::fail(error),
        }
    }

    fn apply_mutation_tool(&self, arguments: &Value) -> ToolResult {
        let request = match mutation_request_from_value(arguments) {
            Ok(request) => request,
            Err(result) => return *result,
        };
        self.apply_mutation_tool_result(&request)
    }

    fn apply_mutation_tool_result(&self, request: &MutationApplyRequest) -> ToolResult {
        match self.apply_mutation_request(request) {
            Ok(result) => ToolResult {
                success: true,
                output: result.output,
                error: None,
                metadata: json!({
                    "path": result.preview.path,
                    "changed": result.preview.changed,
                    "before_hash": result.preview.before_hash,
                    "after_hash": result.preview.after_hash,
                    "diff": result.preview.diff,
                }),
                command: None,
                file_changes: vec![result.file_change],
            },
            Err(error) => ToolResult::fail(error),
        }
    }

    fn prepare_mutation(&self, request: &MutationApplyRequest) -> Result<PreparedMutation, String> {
        let path = match request.mutation {
            MutationOperation::Write { .. } => self
                .validator
                .validate_for_write(&request.path)
                .map_err(|error| format!("path safety check failed: {error}"))?,
            MutationOperation::Replace { .. } | MutationOperation::Patch { .. } => self
                .validator
                .validate(&request.path, true)
                .map_err(|error| format!("path safety check failed: {error}"))?,
        };
        if path.is_dir() {
            return Err(format!("path is a directory: {}", request.path));
        }

        let existed_before = path.exists();
        let original = if existed_before {
            read_text_file_for_mutation(&path)?
        } else {
            match request.mutation {
                MutationOperation::Write { .. } => String::new(),
                MutationOperation::Replace { .. } | MutationOperation::Patch { .. } => {
                    return Err(format!("file does not exist: {}", request.path));
                }
            }
        };

        let before_hash = sha256_hex(original.as_bytes());
        if let Some(expected_hash) = request.expected_hash.as_deref() {
            if expected_hash != before_hash {
                return Err(format!(
                    "hash mismatch: expected {expected_hash}, actual {before_hash}"
                ));
            }
        }

        let context_lines = request.context_lines.unwrap_or(3);
        let (updated, output) = match &request.mutation {
            MutationOperation::Write { content } => (content.clone(), "wrote file".to_owned()),
            MutationOperation::Replace {
                old_text,
                new_text,
                replace_all,
            } => {
                let count = original.matches(old_text).count();
                if count == 0 {
                    return Err("old_text was not found".to_owned());
                }
                let updated = if *replace_all {
                    original.replace(old_text, new_text)
                } else {
                    original.replacen(old_text, new_text, 1)
                };
                let replacements = if *replace_all { count } else { 1 };
                (updated, format!("replaced {replacements} occurrence(s)"))
            }
            MutationOperation::Patch { patch } => (
                apply_unified_patch(&original, patch)?,
                "patch applied".to_owned(),
            ),
        };

        let diff = unified_diff(
            &original,
            &updated,
            &request.path,
            &request.path,
            context_lines,
        );
        let after_hash = sha256_hex(updated.as_bytes());
        let preview = MutationPreview {
            path: request.path.clone(),
            changed: original != updated,
            before_hash: before_hash.clone(),
            after_hash,
            diff,
        };

        Ok(PreparedMutation {
            path,
            existed_before,
            before_hash,
            updated,
            output: if preview.diff.is_empty() {
                output
            } else {
                format!("{output}\n\n{}", preview.diff)
            },
            preview,
        })
    }

    async fn run_command(
        &self,
        arguments: &Value,
        cancellation: Option<CancellationToken>,
    ) -> ToolResult {
        let shell = optional_bool(arguments, "shell").unwrap_or(false);
        let timeout_secs = optional_u64(arguments, "timeout")
            .unwrap_or(self.config.default_command_timeout.as_secs());
        let cwd_arg = optional_str(arguments, "cwd");

        let cwd = match self.resolve_cwd(cwd_arg) {
            Ok(cwd) => cwd,
            Err(error) => return ToolResult::fail(error),
        };

        let command_display = command_display(arguments);
        for pattern in &self.config.denied_command_patterns {
            if command_display
                .to_ascii_lowercase()
                .contains(&pattern.to_ascii_lowercase())
            {
                return ToolResult::fail(format!("command denied by pattern: {pattern}"));
            }
        }
        #[cfg(windows)]
        if shell {
            if let Some(error) = windows_shell_compatibility_error(&command_display) {
                return ToolResult::fail(error);
            }
        }

        let mut command = match build_command(arguments, shell) {
            Ok(command) => command,
            Err(error) => return ToolResult::fail(error),
        };
        if let Err(error) = apply_command_env(&mut command, arguments) {
            return ToolResult::fail(error);
        }
        configure_process_group(&mut command);
        command.current_dir(&cwd);
        command.kill_on_drop(true);
        command.stdin(std::process::Stdio::null());
        command.stdout(std::process::Stdio::piped());
        command.stderr(std::process::Stdio::piped());

        let child = match command.spawn() {
            Ok(child) => child,
            Err(error) => return ToolResult::fail(format!("failed to execute command: {error}")),
        };
        let child_id = child.id();
        let output_task = tokio::spawn(async move { child.wait_with_output().await });

        enum CommandWait {
            Output(io::Result<std::process::Output>),
            Timeout,
            Cancelled,
        }

        let wait = if let Some(cancellation) = cancellation {
            tokio::select! {
                output = output_task => CommandWait::Output(join_command_output(output)),
                _ = time::sleep(Duration::from_secs(timeout_secs)) => CommandWait::Timeout,
                _ = cancellation.cancelled() => CommandWait::Cancelled,
            }
        } else {
            tokio::select! {
                output = output_task => CommandWait::Output(join_command_output(output)),
                _ = time::sleep(Duration::from_secs(timeout_secs)) => CommandWait::Timeout,
            }
        };

        let result = match wait {
            CommandWait::Output(Ok(output)) => {
                let stdout_raw = String::from_utf8_lossy(&output.stdout).to_string();
                let stderr_raw = String::from_utf8_lossy(&output.stderr).to_string();
                let (stdout, stdout_truncated) = truncate_text(
                    &redact_text(&stdout_raw),
                    self.config.max_command_output_bytes,
                );
                let (stderr, stderr_truncated) = truncate_text(
                    &redact_text(&stderr_raw),
                    self.config.max_command_output_bytes,
                );
                let exit_code = output.status.code();
                let command_output = CommandOutput {
                    stdout: stdout.clone(),
                    stderr: stderr.clone(),
                    exit_code,
                    timed_out: false,
                    truncated: stdout_truncated || stderr_truncated,
                };
                let mut text = String::new();
                if !stdout.is_empty() {
                    text.push_str(&format!("[stdout]\n{stdout}\n"));
                }
                if !stderr.is_empty() {
                    text.push_str(&format!("[stderr]\n{stderr}\n"));
                }
                if text.is_empty() {
                    text.push_str("(no output)\n");
                }
                text.push_str(&format!("[exit code: {}]", exit_code.unwrap_or(-1)));
                let success = output.status.success();
                let error_hint = if !success
                    && (stdout_raw.contains("?") || stderr_raw.contains("?"))
                {
                    Some("Hint: This command may require interactive input. Use non-interactive flags (e.g., --yes, -y, --template) or provide answers via stdin.".to_owned())
                } else if !success {
                    Some(command_failure_hint(exit_code, &stdout, &stderr))
                } else {
                    None
                };
                (success, text, error_hint, command_output)
            }
            CommandWait::Output(Err(error)) => {
                return ToolResult::fail(format!("failed to execute command: {error}"));
            }
            CommandWait::Timeout => {
                let kill_status = match child_id {
                    Some(pid) => kill_process_tree(pid).await,
                    None => Err("process id unavailable".to_owned()),
                };
                let cleanup = match child_id {
                    Some(pid) => wait_for_process_exit(pid, Duration::from_secs(5)).await,
                    None => Err("process id unavailable".to_owned()),
                };
                let stderr = format_process_termination_stderr(kill_status, cleanup);
                let command_output = CommandOutput {
                    stdout: String::new(),
                    stderr: stderr.clone(),
                    exit_code: None,
                    timed_out: true,
                    truncated: false,
                };
                (
                    false,
                    format!("command timed out after {timeout_secs} seconds\n{stderr}")
                        .trim_end()
                        .to_owned(),
                    Some("command timed out and process tree was terminated".to_owned()),
                    command_output,
                )
            }
            CommandWait::Cancelled => {
                let kill_status = match child_id {
                    Some(pid) => kill_process_tree(pid).await,
                    None => Err("process id unavailable".to_owned()),
                };
                let cleanup = match child_id {
                    Some(pid) => wait_for_process_exit(pid, Duration::from_secs(5)).await,
                    None => Err("process id unavailable".to_owned()),
                };
                let stderr = format_process_termination_stderr(kill_status, cleanup);
                let command_output = CommandOutput {
                    stdout: String::new(),
                    stderr: stderr.clone(),
                    exit_code: None,
                    timed_out: false,
                    truncated: false,
                };
                (
                    false,
                    format!("command cancelled after {timeout_secs} seconds\n{stderr}")
                        .trim_end()
                        .to_owned(),
                    Some("command cancelled and process tree was terminated".to_owned()),
                    command_output,
                )
            }
        };

        ToolResult {
            success: result.0,
            output: result.1,
            error: result.2,
            metadata: json!({
                "cwd": cwd.display().to_string(),
                "shell": shell,
                "command": command_display,
                "timeout_secs": timeout_secs,
            }),
            command: Some(result.3),
            file_changes: Vec::new(),
        }
    }

    fn should_skip_path(&self, path: &Path, base: &Path) -> bool {
        let relative = path.strip_prefix(base).unwrap_or(path);
        if relative
            .components()
            .any(|part| ALWAYS_SKIP_DIRS.contains(&part.as_os_str().to_string_lossy().as_ref()))
        {
            return true;
        }
        if let Ok(project_relative) = path.strip_prefix(self.validator.project_root()) {
            return self.validator.ignore().is_ignored(project_relative);
        }
        false
    }

    fn walk_files(&self, dir: &Path, base: &Path, visit: &mut impl FnMut(&Path) -> bool) -> bool {
        let items = match fs::read_dir(dir) {
            Ok(items) => items,
            Err(_) => return true,
        };
        let mut paths = items
            .filter_map(Result::ok)
            .map(|item| item.path())
            .collect::<Vec<_>>();
        paths.sort();

        for path in paths {
            if self.should_skip_path(&path, base) {
                continue;
            }
            if path.is_dir() {
                if !self.walk_files(&path, base, visit) {
                    return false;
                }
            } else if path.is_file() && !visit(&path) {
                return false;
            }
        }
        true
    }

    fn resolve_cwd(&self, cwd_arg: Option<&str>) -> Result<PathBuf, String> {
        let cwd = cwd_arg.unwrap_or(".");
        let path = match self.validator.validate(cwd, false) {
            Ok(path) => path,
            Err(error) => return Err(format!("cwd safety check failed: {error}")),
        };
        if !path.is_dir() {
            return Err(format!("cwd is not a directory: {cwd}"));
        }
        Ok(path)
    }
}

pub fn core_built_in_tool_definitions() -> Vec<ToolDefinition> {
    core_tool_definitions()
}

#[async_trait]
impl ToolRegistry for BuiltInToolRegistry {
    fn list_tools(&self) -> Vec<ToolDefinition> {
        self.definitions.values().cloned().collect()
    }

    async fn execute(&self, _ctx: ToolContext, call: ToolCall) -> ToolResult {
        self.execute_named(&call.name, call.arguments).await
    }
}

fn load_plugin_manifests(root: &Path) -> ToolsResult<BTreeMap<String, LoadedPluginTool>> {
    let plugins_dir = root.join(".opend").join("plugins");
    let mut tools = BTreeMap::new();
    if !plugins_dir.exists() {
        return Ok(tools);
    }
    for entry in fs::read_dir(&plugins_dir)? {
        let entry = entry?;
        let plugin_dir = entry.path();
        if !plugin_dir.is_dir() {
            continue;
        }
        let candidates = [
            plugin_dir.join("plugin.json"),
            plugin_dir.join(".codex-plugin").join("plugin.json"),
        ];
        let Some(manifest_path) = candidates.iter().find(|path| path.exists()) else {
            continue;
        };
        let text = fs::read_to_string(manifest_path)?;
        let manifest = serde_json::from_str::<PluginManifest>(&text).map_err(|source| {
            ToolsError::PluginManifest {
                path: manifest_path.display().to_string(),
                message: source.to_string(),
            }
        })?;
        manifest
            .validate()
            .map_err(|source| ToolsError::PluginManifest {
                path: manifest_path.display().to_string(),
                message: source.to_string(),
            })?;
        validate_plugin_entrypoint(root, manifest_path, &manifest)?;
        append_plugin_log(root, &format!("loaded plugin {}", manifest.id));
        for tool in manifest.tools {
            if tool.name.trim().is_empty() {
                return Err(ToolsError::PluginManifest {
                    path: manifest_path.display().to_string(),
                    message: "plugin tool name is required".to_owned(),
                });
            }
            let name = if tool.name.contains('.') {
                tool.name
            } else {
                format!("{}.{}", manifest.id, tool.name)
            };
            tools.insert(
                name.clone(),
                LoadedPluginTool {
                    plugin_id: manifest.id.clone(),
                    definition: ToolDefinition {
                        name,
                        description: tool.description,
                        parameters_schema: if tool.parameters_schema.is_null() {
                            json!({"type": "object"})
                        } else {
                            tool.parameters_schema
                        },
                        permission_level: tool.permission_level,
                    },
                },
            );
        }
    }
    Ok(tools)
}

fn validate_plugin_entrypoint(
    root: &Path,
    manifest_path: &Path,
    manifest: &PluginManifest,
) -> ToolsResult<()> {
    match &manifest.entrypoint {
        PluginEntrypoint::Command { command, .. } if command.is_empty() => {
            Err(ToolsError::PluginManifest {
                path: manifest_path.display().to_string(),
                message: "plugin command entrypoint must not be empty".to_owned(),
            })
        }
        PluginEntrypoint::Wasm { module } => {
            if path_escapes_project_root(module) {
                return Err(ToolsError::PluginManifest {
                    path: manifest_path.display().to_string(),
                    message: "plugin wasm module escapes project root".to_owned(),
                });
            }
            let module_path = manifest_path.parent().unwrap_or(root).join(module);
            let canonical_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
            let canonical_module = module_path
                .canonicalize()
                .unwrap_or_else(|_| module_path.clone());
            if !canonical_module.starts_with(&canonical_root) {
                return Err(ToolsError::PluginManifest {
                    path: manifest_path.display().to_string(),
                    message: "plugin wasm module escapes project root".to_owned(),
                });
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

async fn load_mcp_servers(root: &Path) -> ToolsResult<BTreeMap<String, LoadedMcpServer>> {
    let path = root.join(".opend").join("mcp.json");
    let mut servers = BTreeMap::new();
    if !path.exists() {
        return Ok(servers);
    }
    let text = fs::read_to_string(&path)?;
    let config = serde_json::from_str::<McpAdapterConfig>(&text).map_err(|source| {
        ToolsError::McpConfig {
            path: path.display().to_string(),
            message: source.to_string(),
        }
    })?;
    for server in config.servers {
        if server.name.trim().is_empty() || server.command.trim().is_empty() {
            return Err(ToolsError::McpConfig {
                path: path.display().to_string(),
                message: "mcp server name and command are required".to_owned(),
            });
        }
        match list_mcp_tools(&server, root).await {
            Ok(tools) => {
                append_mcp_log(
                    root,
                    &server.name,
                    &format!("loaded {} tool(s)", tools.len()),
                );
                servers.insert(
                    server.name.clone(),
                    LoadedMcpServer {
                        config: server,
                        tools,
                    },
                );
            }
            Err(error) => {
                append_mcp_log(root, &server.name, &format!("load failed: {error}"));
                return Err(error);
            }
        }
    }
    Ok(servers)
}

async fn list_mcp_tools(
    server: &McpServerConfig,
    root: &Path,
) -> ToolsResult<BTreeMap<String, ToolDefinition>> {
    let result = run_mcp_request(server, root, "tools/list", json!({})).await?;
    let mut definitions = BTreeMap::new();
    let Some(items) = result.get("tools").and_then(Value::as_array) else {
        return Ok(definitions);
    };
    for item in items {
        let Some(raw_name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let name = format!("mcp.{}.{}", server.name, raw_name);
        definitions.insert(
            name.clone(),
            ToolDefinition {
                name,
                description: item
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("MCP tool")
                    .to_owned(),
                parameters_schema: item
                    .get("inputSchema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object"})),
                permission_level: PermissionLevel::Execute,
            },
        );
    }
    Ok(definitions)
}

async fn call_mcp_tool(
    server: &McpServerConfig,
    tool_name: &str,
    arguments: Value,
    root: &Path,
) -> ToolResult {
    let params = json!({"name": tool_name, "arguments": arguments});
    match run_mcp_request(server, root, "tools/call", params).await {
        Ok(result) => {
            append_mcp_log(root, &server.name, &format!("called {tool_name}"));
            ToolResult {
                success: true,
                output: mcp_result_text(&result),
                error: None,
                metadata: json!({"provider": "mcp", "server": server.name, "tool": tool_name}),
                command: None,
                file_changes: Vec::new(),
            }
        }
        Err(error) => {
            append_mcp_log(
                root,
                &server.name,
                &format!("call {tool_name} failed: {error}"),
            );
            ToolResult::fail(error.to_string())
        }
    }
}

async fn run_mcp_request(
    server: &McpServerConfig,
    root: &Path,
    method: &str,
    params: Value,
) -> ToolsResult<Value> {
    let mut command = Command::new(&server.command);
    command.args(&server.args);
    command.envs(&server.env);
    command.current_dir(root);
    command.kill_on_drop(true);
    command.stdin(std::process::Stdio::piped());
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::piped());
    let mut child = command.spawn()?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("missing stdin"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("missing stdout"))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| io::Error::other("missing stderr"))?;

    let response = async {
        write_mcp_message(
            &mut stdin,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": {"name": "opend", "version": env!("CARGO_PKG_VERSION")}
                }
            }),
        )
        .await?;
        let _ = read_mcp_response(&mut stdout, 1).await?;
        write_mcp_message(
            &mut stdin,
            json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}}),
        )
        .await?;
        write_mcp_message(
            &mut stdin,
            json!({"jsonrpc": "2.0", "id": 2, "method": method, "params": params}),
        )
        .await?;
        read_mcp_response(&mut stdout, 2).await
    }
    .await;
    let _ = stdin.shutdown().await;
    let _ = child.kill().await;
    let mut stderr_text = String::new();
    let _ = stderr.read_to_string(&mut stderr_text).await;
    if !stderr_text.trim().is_empty() {
        append_mcp_log(
            root,
            &server.name,
            &format!("stderr: {}", stderr_text.trim()),
        );
    }
    let response = response?;
    if let Some(error) = response.get("error") {
        return Err(ToolsError::McpConfig {
            path: server.name.clone(),
            message: error.to_string(),
        });
    }
    Ok(response.get("result").cloned().unwrap_or(Value::Null))
}

async fn write_mcp_message<W>(stdin: &mut W, value: Value) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
{
    let body = serde_json::to_vec(&value)?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    stdin.write_all(header.as_bytes()).await?;
    stdin.write_all(&body).await?;
    stdin.flush().await
}

async fn read_mcp_response(
    stdout: &mut tokio::process::ChildStdout,
    id: u64,
) -> ToolsResult<Value> {
    read_mcp_response_with_timeout(stdout, id, Duration::from_secs(MCP_REQUEST_TIMEOUT_SECS)).await
}

async fn read_mcp_response_with_timeout<R>(
    stdout: &mut R,
    id: u64,
    timeout: Duration,
) -> ToolsResult<Value>
where
    R: AsyncRead + Unpin,
{
    let response = time::timeout(timeout, async {
        loop {
            let value = read_mcp_message(stdout).await?;
            if value.get("id").and_then(Value::as_u64) == Some(id) {
                return Ok::<_, io::Error>(value);
            }
        }
    })
    .await
    .map_err(|_| ToolsError::McpConfig {
        path: "stdio".to_owned(),
        message: "MCP request timed out".to_owned(),
    })??;
    Ok(response)
}

async fn read_mcp_message<R>(stdout: &mut R) -> io::Result<Value>
where
    R: AsyncRead + Unpin,
{
    let mut header = Vec::new();
    let mut byte = [0u8; 1];
    while !header.ends_with(b"\r\n\r\n") {
        stdout.read_exact(&mut byte).await?;
        header.push(byte[0]);
    }
    let header_text = String::from_utf8_lossy(&header);
    let content_length = header_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("Content-Length:")
                .and_then(|value| value.trim().parse::<usize>().ok())
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length"))?;
    let mut body = vec![0; content_length];
    stdout.read_exact(&mut body).await?;
    serde_json::from_slice(&body)
        .map_err(|source| io::Error::new(io::ErrorKind::InvalidData, source))
}

fn parse_mcp_tool_name(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix("mcp.")?;
    let (server, tool) = rest.split_once('.')?;
    Some((server, tool))
}

fn mcp_result_text(result: &Value) -> String {
    if let Some(items) = result.get("content").and_then(Value::as_array) {
        let text = items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n");
        if !text.is_empty() {
            return text;
        }
    }
    result.to_string()
}

fn append_plugin_log(root: &Path, message: &str) {
    let _ = append_tool_log(root, "plugins", "loader.log", message);
}

fn append_mcp_log(root: &Path, server: &str, message: &str) {
    let name = format!("{}.log", sanitize_log_name(server));
    let _ = append_tool_log(root, "mcp", &name, message);
}

fn append_tool_log(root: &Path, kind: &str, name: &str, message: &str) -> io::Result<()> {
    let dir = root.join(".opend").join("logs").join(kind);
    fs::create_dir_all(&dir)?;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(name))?;
    use std::io::Write;
    writeln!(file, "{} {}", current_epoch_seconds(), redact_text(message))
}

fn sanitize_log_name(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

fn current_epoch_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn required_str<'a>(arguments: &'a Value, key: &str) -> Result<&'a str, Box<ToolResult>> {
    optional_str(arguments, key).ok_or_else(|| {
        Box::new(ToolResult::fail(format!(
            "missing required argument: {key}"
        )))
    })
}

fn optional_str<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    arguments.get(key).and_then(Value::as_str)
}

fn optional_non_empty_str<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    optional_str(arguments, key)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn optional_bool(arguments: &Value, key: &str) -> Option<bool> {
    arguments.get(key).and_then(Value::as_bool)
}

fn optional_u64(arguments: &Value, key: &str) -> Option<u64> {
    arguments.get(key).and_then(Value::as_u64)
}

fn optional_usize(arguments: &Value, key: &str) -> Option<usize> {
    optional_u64(arguments, key).and_then(|value| usize::try_from(value).ok())
}

fn mutation_request_from_value(arguments: &Value) -> Result<MutationApplyRequest, Box<ToolResult>> {
    let mut request: MutationApplyRequest =
        serde_json::from_value(arguments.clone()).map_err(|error| {
            Box::new(ToolResult::fail(format!(
                "invalid mutation request: {error}"
            )))
        })?;
    request.expected_hash = request
        .expected_hash
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    Ok(request)
}

fn ok_with_metadata(output: String, metadata: Value) -> ToolResult {
    ToolResult {
        success: true,
        output,
        error: None,
        metadata,
        command: None,
        file_changes: Vec::new(),
    }
}

fn fail_with_kind(kind: &'static str, error: impl Into<String>) -> ToolResult {
    ToolResult {
        success: false,
        output: String::new(),
        error: Some(error.into()),
        metadata: json!({"error_kind": kind}),
        command: None,
        file_changes: Vec::new(),
    }
}

fn classify_tool_result(mut result: ToolResult) -> ToolResult {
    if result.success || result.metadata.get("error_kind").is_some() {
        return result;
    }
    let kind = result
        .error
        .as_deref()
        .map(classify_tool_error)
        .unwrap_or("tool_failed");
    if let Some(metadata) = result.metadata.as_object_mut() {
        metadata.insert("error_kind".to_owned(), json!(kind));
    } else {
        result.metadata = json!({"error_kind": kind});
    }
    result
}

fn classify_tool_error(error: &str) -> &'static str {
    let lower = error.to_ascii_lowercase();
    if lower.contains("non_utf8_text") || lower.contains("not valid utf-8") {
        "non_utf8_text"
    } else if lower.contains("timed out") {
        "timeout"
    } else if lower.contains("cancelled") {
        "cancelled"
    } else if lower.contains("permission denied") {
        "permission_denied"
    } else if lower.contains("outside project root")
        || lower.contains("path safety")
        || lower.contains("ignored")
        || lower.contains("sensitive")
    {
        "path_policy"
    } else if lower.contains("hash mismatch") || lower.contains("mutation conflict") {
        "mutation_conflict"
    } else if lower.contains("binary") {
        "binary_file"
    } else if lower.contains("too large") {
        "file_too_large"
    } else if lower.contains("does not exist") || lower.contains("not found") {
        "not_found"
    } else if lower.contains("invalid") || lower.contains("parse_error") {
        "invalid_input"
    } else if lower.contains("command denied") {
        "command_denied"
    } else {
        "tool_failed"
    }
}

fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|byte| *byte == 0)
}

fn read_text_file_for_mutation(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|error| format!("failed to read file: {error}"))?;
    if looks_binary(&bytes) {
        return Err("binary_file: refusing to mutate binary file as text".to_owned());
    }
    String::from_utf8(bytes).map_err(|error| format!("non_utf8_text: {error}"))
}

fn normalize_path(path: PathBuf) -> ToolsResult<PathBuf> {
    if path.exists() {
        return path
            .canonicalize()
            .map_err(|_| ToolsError::PathResolution(path.display().to_string()));
    }

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let parent = parent
        .canonicalize()
        .map_err(|_| ToolsError::PathResolution(path.display().to_string()))?;
    let file_name = path
        .file_name()
        .ok_or_else(|| ToolsError::PathResolution(path.display().to_string()))?;
    Ok(parent.join(file_name))
}

fn normalize_writable_path(path: PathBuf) -> ToolsResult<PathBuf> {
    if path.exists() {
        return path
            .canonicalize()
            .map_err(|_| ToolsError::PathResolution(path.display().to_string()));
    }

    let mut ancestor = path.parent().unwrap_or_else(|| Path::new("."));
    while !ancestor.exists() {
        ancestor = ancestor
            .parent()
            .ok_or_else(|| ToolsError::PathResolution(path.display().to_string()))?;
    }
    let ancestor = ancestor
        .canonicalize()
        .map_err(|_| ToolsError::PathResolution(path.display().to_string()))?;
    let relative = path
        .strip_prefix(&ancestor)
        .map_err(|_| ToolsError::PathResolution(path.display().to_string()))?;
    Ok(ancestor.join(relative))
}

fn normalize_separators(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn path_starts_with(path: &Path, root: &Path) -> bool {
    path.starts_with(root) || path_text(path).starts_with(&path_prefix_text(root))
}

fn path_prefix_text(path: &Path) -> String {
    let text = path_text(path);
    if text.ends_with('/') {
        text
    } else {
        format!("{text}/")
    }
}

fn path_text(path: &Path) -> String {
    #[cfg(windows)]
    {
        normalize_separators(path)
            .trim_start_matches("//?/")
            .to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        normalize_separators(path)
    }
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern = pattern.as_bytes();
    let text = text.as_bytes();
    let mut dp = vec![vec![false; text.len() + 1]; pattern.len() + 1];
    dp[0][0] = true;
    for i in 1..=pattern.len() {
        if pattern[i - 1] == b'*' {
            dp[i][0] = dp[i - 1][0];
        }
    }
    for i in 1..=pattern.len() {
        for j in 1..=text.len() {
            dp[i][j] = match pattern[i - 1] {
                b'*' => dp[i - 1][j] || dp[i][j - 1],
                b'?' => dp[i - 1][j - 1],
                byte => dp[i - 1][j - 1] && byte == text[j - 1],
            };
        }
    }
    dp[pattern.len()][text.len()]
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn file_sha256_hex(path: &Path) -> io::Result<String> {
    if !path.exists() {
        return Ok(sha256_hex(b""));
    }
    fs::read(path).map(|bytes| sha256_hex(&bytes))
}

fn commit_prepared_mutation(prepared: &PreparedMutation) -> Result<(), String> {
    let parent = prepared
        .path
        .parent()
        .ok_or_else(|| "target path has no parent directory".to_owned())?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("failed to create parent directory: {error}"))?;

    let temp = write_temp_file_for_atomic_commit(parent, &prepared.updated)?;
    let current_exists = prepared.path.exists();
    if current_exists != prepared.existed_before {
        return Err(format!(
            "mutation conflict: target existence changed before commit (prepared {}, current {})",
            prepared.existed_before, current_exists
        ));
    }
    let current_hash = match file_sha256_hex(&prepared.path) {
        Ok(hash) => hash,
        Err(error) => {
            return Err(format!("failed to hash target before commit: {error}"));
        }
    };
    if current_hash != prepared.before_hash {
        return Err(format!(
            "mutation conflict: target changed before commit (prepared {}, current {})",
            prepared.before_hash, current_hash
        ));
    }

    if let Err(error) = temp.persist(&prepared.path) {
        return Err(format!(
            "failed to atomically replace file: {}",
            error.error
        ));
    }
    sync_parent_dir(parent);

    let after_hash = file_sha256_hex(&prepared.path)
        .map_err(|error| format!("failed to hash target after commit: {error}"))?;
    if after_hash != prepared.preview.after_hash {
        return Err(format!(
            "mutation commit verification failed: expected {}, actual {}",
            prepared.preview.after_hash, after_hash
        ));
    }
    Ok(())
}

fn write_temp_file_for_atomic_commit(
    parent: &Path,
    updated: &str,
) -> Result<NamedTempFile, String> {
    let mut temp = NamedTempFile::new_in(parent)
        .map_err(|error| format!("failed to create temporary file: {error}"))?;
    temp.write_all(updated.as_bytes())
        .map_err(|error| format!("failed to write temporary file: {error}"))?;
    temp.flush()
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|error| format!("failed to flush temporary file: {error}"))?;
    Ok(temp)
}

fn sync_parent_dir(parent: &Path) {
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
}

fn unified_diff(
    old: &str,
    new: &str,
    old_label: &str,
    new_label: &str,
    context_lines: usize,
) -> String {
    if old == new {
        return String::new();
    }

    let old_lines = split_patch_text(old).0;
    let new_lines = split_patch_text(new).0;
    let edits = diff_edits(&old_lines, &new_lines);
    let grouped = grouped_diff_edits(&edits, context_lines);
    let mut output = format!("--- {old_label}\n+++ {new_label}\n");

    for group in grouped {
        let old_start = group
            .iter()
            .find_map(|edit| edit.old_index.map(|index| index + 1))
            .unwrap_or(1);
        let new_start = group
            .iter()
            .find_map(|edit| edit.new_index.map(|index| index + 1))
            .unwrap_or(1);
        let old_len = group.iter().filter(|edit| edit.old_index.is_some()).count();
        let new_len = group.iter().filter(|edit| edit.new_index.is_some()).count();

        output.push_str(&format!(
            "@@ -{} +{} @@\n",
            hunk_range(old_start, old_len),
            hunk_range(new_start, new_len)
        ));
        for edit in group {
            match edit.kind {
                DiffEditKind::Equal => output.push_str(&format!(" {}\n", edit.line)),
                DiffEditKind::Delete => output.push_str(&format!("-{}\n", edit.line)),
                DiffEditKind::Insert => output.push_str(&format!("+{}\n", edit.line)),
            }
        }
    }

    output
}

fn diff_stats(diff: &str) -> (usize, usize) {
    let added = diff
        .lines()
        .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
        .count();
    let removed = diff
        .lines()
        .filter(|line| line.starts_with('-') && !line.starts_with("---"))
        .count();
    (added, removed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiffEditKind {
    Equal,
    Delete,
    Insert,
}

#[derive(Clone, Debug)]
struct DiffEdit {
    kind: DiffEditKind,
    line: String,
    old_index: Option<usize>,
    new_index: Option<usize>,
}

fn diff_edits(old_lines: &[String], new_lines: &[String]) -> Vec<DiffEdit> {
    let mut lcs = vec![vec![0usize; new_lines.len() + 1]; old_lines.len() + 1];
    for old_index in (0..old_lines.len()).rev() {
        for new_index in (0..new_lines.len()).rev() {
            lcs[old_index][new_index] = if old_lines[old_index] == new_lines[new_index] {
                lcs[old_index + 1][new_index + 1] + 1
            } else {
                lcs[old_index + 1][new_index].max(lcs[old_index][new_index + 1])
            };
        }
    }

    let mut edits = Vec::new();
    let mut old_index = 0usize;
    let mut new_index = 0usize;
    while old_index < old_lines.len() || new_index < new_lines.len() {
        if old_index < old_lines.len()
            && new_index < new_lines.len()
            && old_lines[old_index] == new_lines[new_index]
        {
            edits.push(DiffEdit {
                kind: DiffEditKind::Equal,
                line: old_lines[old_index].clone(),
                old_index: Some(old_index),
                new_index: Some(new_index),
            });
            old_index += 1;
            new_index += 1;
        } else if new_index < new_lines.len()
            && (old_index == old_lines.len()
                || lcs[old_index][new_index + 1] >= lcs[old_index + 1][new_index])
        {
            edits.push(DiffEdit {
                kind: DiffEditKind::Insert,
                line: new_lines[new_index].clone(),
                old_index: None,
                new_index: Some(new_index),
            });
            new_index += 1;
        } else {
            edits.push(DiffEdit {
                kind: DiffEditKind::Delete,
                line: old_lines[old_index].clone(),
                old_index: Some(old_index),
                new_index: None,
            });
            old_index += 1;
        }
    }
    edits
}

fn grouped_diff_edits(edits: &[DiffEdit], context_lines: usize) -> Vec<Vec<DiffEdit>> {
    let changed = edits
        .iter()
        .enumerate()
        .filter_map(|(index, edit)| (edit.kind != DiffEditKind::Equal).then_some(index))
        .collect::<Vec<_>>();
    if changed.is_empty() {
        return Vec::new();
    }

    let mut ranges = Vec::<(usize, usize)>::new();
    for index in changed {
        let start = index.saturating_sub(context_lines);
        let end = (index + context_lines + 1).min(edits.len());
        if let Some((_, previous_end)) = ranges.last_mut() {
            if start <= *previous_end {
                *previous_end = (*previous_end).max(end);
                continue;
            }
        }
        ranges.push((start, end));
    }

    ranges
        .into_iter()
        .map(|(start, end)| edits[start..end].to_vec())
        .collect()
}

fn hunk_range(start: usize, len: usize) -> String {
    if len == 1 {
        start.to_string()
    } else if len == 0 {
        format!("{},0", start.saturating_sub(1))
    } else {
        format!("{start},{len}")
    }
}

#[derive(Clone, Debug)]
struct ParsedHunk {
    old_start: usize,
    old_len: usize,
    new_len: usize,
    lines: Vec<PatchLine>,
}

#[derive(Clone, Debug)]
enum PatchLine {
    Context(String),
    Remove(String),
    Add(String),
}

fn apply_unified_patch(original: &str, patch: &str) -> Result<String, String> {
    let (original_lines, had_final_newline) = split_patch_text(original);
    let newline = if original.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut output = original_lines.clone();
    let hunks = parse_unified_patch(patch)?;
    let mut offset = 0isize;

    for (hunk_index, hunk) in hunks.iter().enumerate() {
        let base_start = if hunk.old_start == 0 {
            0
        } else {
            hunk.old_start - 1
        };
        let start = base_start as isize + offset;
        if start < 0 {
            return Err(format!(
                "patch_conflict: hunk {} starts before beginning of file",
                hunk_index + 1
            ));
        }
        let start = start as usize;
        let old_chunk = hunk.old_lines();
        let new_chunk = hunk.new_lines();
        let end = start + old_chunk.len();

        if end > output.len() || output[start..end] != old_chunk {
            return Err(format!(
                "patch_conflict: hunk {} context mismatch at line {}",
                hunk_index + 1,
                hunk.old_start
            ));
        }

        output.splice(start..end, new_chunk.iter().cloned());
        offset += new_chunk.len() as isize - old_chunk.len() as isize;
    }

    let mut text = output.join(newline);
    if had_final_newline {
        text.push_str(newline);
    }
    Ok(text)
}

impl ParsedHunk {
    fn old_lines(&self) -> Vec<String> {
        self.lines
            .iter()
            .filter_map(|line| match line {
                PatchLine::Context(text) | PatchLine::Remove(text) => Some(text.clone()),
                PatchLine::Add(_) => None,
            })
            .collect()
    }

    fn new_lines(&self) -> Vec<String> {
        self.lines
            .iter()
            .filter_map(|line| match line {
                PatchLine::Context(text) | PatchLine::Add(text) => Some(text.clone()),
                PatchLine::Remove(_) => None,
            })
            .collect()
    }
}

fn parse_unified_patch(patch: &str) -> Result<Vec<ParsedHunk>, String> {
    let header_regex = Regex::new(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")
        .map_err(|error| format!("failed to compile patch parser: {error}"))?;
    let normalized = patch.replace("\r\n", "\n");
    let mut hunks = Vec::<ParsedHunk>::new();
    let mut current = None::<ParsedHunk>;

    for raw_line in normalized.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.starts_with("--- ") || line.starts_with("+++ ") {
            continue;
        }
        if let Some(captures) = header_regex.captures(line) {
            if let Some(hunk) = current.take() {
                validate_hunk_counts(&hunk)?;
                hunks.push(hunk);
            }
            let old_start = parse_hunk_number(&captures[1], "old start")?;
            let old_len = captures
                .get(2)
                .map(|value| parse_hunk_number(value.as_str(), "old length"))
                .transpose()?
                .unwrap_or(1);
            let new_len = captures
                .get(4)
                .map(|value| parse_hunk_number(value.as_str(), "new length"))
                .transpose()?
                .unwrap_or(1);
            current = Some(ParsedHunk {
                old_start,
                old_len,
                new_len,
                lines: Vec::new(),
            });
            continue;
        }
        if line.starts_with("\\ No newline at end of file") {
            continue;
        }

        let Some(hunk) = current.as_mut() else {
            continue;
        };
        if line.is_empty() {
            return Err("patch_parse_error: hunk line is missing a prefix".to_owned());
        }
        let body = line[1..].to_owned();
        match line.as_bytes()[0] {
            b' ' => hunk.lines.push(PatchLine::Context(body)),
            b'-' => hunk.lines.push(PatchLine::Remove(body)),
            b'+' => hunk.lines.push(PatchLine::Add(body)),
            prefix => {
                return Err(format!(
                    "patch_parse_error: unsupported hunk line prefix '{}'",
                    prefix as char
                ))
            }
        }
    }

    if let Some(hunk) = current {
        validate_hunk_counts(&hunk)?;
        hunks.push(hunk);
    }
    if hunks.is_empty() {
        return Err("patch contains no hunks".to_owned());
    }
    Ok(hunks)
}

fn parse_hunk_number(value: &str, label: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .map_err(|_| format!("patch_parse_error: invalid {label}: {value}"))
}

fn validate_hunk_counts(hunk: &ParsedHunk) -> Result<(), String> {
    let old_count = hunk
        .lines
        .iter()
        .filter(|line| matches!(line, PatchLine::Context(_) | PatchLine::Remove(_)))
        .count();
    let new_count = hunk
        .lines
        .iter()
        .filter(|line| matches!(line, PatchLine::Context(_) | PatchLine::Add(_)))
        .count();
    if old_count != hunk.old_len || new_count != hunk.new_len {
        return Err(format!(
            "patch_parse_error: hunk count mismatch, header expected -{} +{} but body has -{} +{}",
            hunk.old_len, hunk.new_len, old_count, new_count
        ));
    }
    Ok(())
}

fn split_patch_text(text: &str) -> (Vec<String>, bool) {
    let normalized = text.replace("\r\n", "\n");
    let had_final_newline = normalized.ends_with('\n');
    let mut lines = normalized
        .split('\n')
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    if had_final_newline {
        lines.pop();
    }
    (lines, had_final_newline)
}

fn truncate_text(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_owned(), false);
    }
    let half = max_bytes / 2;
    (
        format!(
            "{}\n... omitted {} bytes ...\n{}",
            &text[..half],
            text.len() - max_bytes,
            &text[text.len() - half..]
        ),
        true,
    )
}

fn command_display(arguments: &Value) -> String {
    if let Some(command) = arguments.get("command") {
        if let Some(text) = command.as_str() {
            return text.to_owned();
        }
        if let Some(items) = command.as_array() {
            return items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ");
        }
    }
    String::new()
}

fn build_command(arguments: &Value, shell: bool) -> Result<Command, String> {
    let command_value = arguments
        .get("command")
        .ok_or_else(|| "missing required argument: command".to_owned())?;

    if shell {
        let command_text = if let Some(text) = command_value.as_str() {
            text.to_owned()
        } else if let Some(items) = command_value.as_array() {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            return Err("command must be a string or string array".to_owned());
        };

        #[cfg(windows)]
        {
            let mut command = Command::new("cmd");
            command.arg("/D");
            command.raw_arg(" /C ");
            command.raw_arg(command_text);
            return Ok(command);
        }
        #[cfg(not(windows))]
        {
            let mut command = Command::new("sh");
            command.arg("-c").arg(command_text);
            return Ok(command);
        }
    }

    if let Some(items) = command_value.as_array() {
        let mut parts = items.iter().filter_map(Value::as_str);
        let Some(program) = parts.next() else {
            return Err("command array must not be empty".to_owned());
        };
        let mut command = Command::new(program);
        command.args(parts);
        return Ok(command);
    }

    if let Some(text) = command_value.as_str() {
        let mut parts = text.split_whitespace();
        let Some(program) = parts.next() else {
            return Err("command must not be empty".to_owned());
        };
        let mut command = Command::new(program);
        command.args(parts);
        return Ok(command);
    }

    Err("command must be a string or string array".to_owned())
}

fn apply_command_env(command: &mut Command, arguments: &Value) -> Result<(), String> {
    let Some(env) = arguments.get("env") else {
        return Ok(());
    };
    let env = env
        .as_object()
        .ok_or_else(|| "env must be an object of string values".to_owned())?;
    for (key, value) in env {
        if key.is_empty() || key.contains('=') || key.contains('\0') {
            return Err(format!("invalid env var name: {key}"));
        }
        if value.is_null() {
            command.env_remove(key);
        } else if let Some(value) = value.as_str() {
            if value.contains('\0') {
                return Err(format!("env var {key} contains a NUL byte"));
            }
            command.env(key, value);
        } else {
            return Err(format!("env var {key} must be a string or null"));
        }
    }
    Ok(())
}

fn join_command_output(
    output: Result<io::Result<std::process::Output>, tokio::task::JoinError>,
) -> io::Result<std::process::Output> {
    match output {
        Ok(output) => output,
        Err(error) => Err(io::Error::other(format!(
            "command wait task failed: {error}"
        ))),
    }
}

fn configure_process_group(command: &mut Command) {
    #[cfg(unix)]
    {
        command.process_group(0);
    }
    #[cfg(not(unix))]
    {
        let _ = command;
    }
}

async fn kill_process_tree(pid: u32) -> Result<(), String> {
    #[cfg(windows)]
    {
        let status = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .map_err(|error| format!("failed to start taskkill: {error}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "taskkill exited with code {}",
                status.code().unwrap_or(-1)
            ))
        }
    }
    #[cfg(unix)]
    {
        let group = format!("-{pid}");
        let status = Command::new("kill")
            .args(["-TERM", &group])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .map_err(|error| format!("failed to start kill: {error}"))?;
        if !status.success() {
            return Err(format!(
                "kill -TERM exited with code {}",
                status.code().unwrap_or(-1)
            ));
        }
        time::sleep(Duration::from_millis(200)).await;
        let _ = Command::new("kill")
            .args(["-KILL", &group])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await;
        Ok(())
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = pid;
        Err("process tree termination is not supported on this platform".to_owned())
    }
}

async fn wait_for_process_exit(pid: u32, deadline: Duration) -> Result<(), String> {
    let started = std::time::Instant::now();
    while started.elapsed() < deadline {
        if !process_exists(pid).await {
            return Ok(());
        }
        time::sleep(Duration::from_millis(100)).await;
    }
    Err(format!(
        "process tree still visible after {} ms",
        deadline.as_millis()
    ))
}

async fn process_exists(pid: u32) -> bool {
    #[cfg(windows)]
    {
        let output = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}")])
            .stdin(std::process::Stdio::null())
            .output()
            .await;
        output
            .ok()
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .is_some_and(|stdout| stdout.contains(&pid.to_string()))
    }
    #[cfg(unix)]
    {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .is_ok_and(|status| status.success())
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = pid;
        false
    }
}

fn format_process_termination_stderr(
    kill_status: Result<(), String>,
    cleanup_status: Result<(), String>,
) -> String {
    let mut parts = Vec::new();
    match kill_status {
        Ok(()) => parts.push("process tree termination requested".to_owned()),
        Err(error) => parts.push(format!("process tree termination failed: {error}")),
    }
    match cleanup_status {
        Ok(()) => parts.push("process tree exited".to_owned()),
        Err(error) => parts.push(format!("process cleanup warning: {error}")),
    }
    parts.join("\n")
}

fn core_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        tool_definition(
            "read_file",
            "Read a UTF-8 file, optionally by line range.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Workspace-relative file path."},
                    "start_line": {"type": "integer", "minimum": 1},
                    "end_line": {"type": "integer", "minimum": 1}
                },
                "required": ["path"]
            }),
        ),
        tool_definition(
            "list_directory",
            "List directory entries.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Workspace-relative directory path."},
                    "recursive": {"type": "boolean"}
                }
            }),
        ),
        tool_definition(
            "find_files",
            "Find files using a glob-like pattern.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string"},
                    "path": {"type": "string"}
                },
                "required": ["pattern"]
            }),
        ),
        tool_definition(
            "search_files",
            "Search file contents using a regular expression.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string"},
                    "path": {"type": "string"}
                },
                "required": ["pattern"]
            }),
        ),
        tool_definition(
            "show_diff",
            "Show a unified diff for a file and replacement text or file.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "new_text": {"type": "string"},
                    "content": {"type": "string"},
                    "new_path": {"type": "string"}
                },
                "required": ["path"]
            }),
        ),
        tool_definition(
            "preview_mutation",
            "Preview a file mutation and return diff plus hashes without writing.",
            PermissionLevel::Write,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "mutation": {
                        "type": "object",
                        "description": "Tagged mutation request with write, replace, or patch operation."
                    },
                    "expected_hash": {"type": "string"},
                    "context_lines": {"type": "integer", "minimum": 0}
                },
                "required": ["path", "mutation"]
            }),
        ),
        tool_definition(
            "apply_mutation",
            "Apply a file mutation with hash validation and return diff plus hashes.",
            PermissionLevel::Write,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "mutation": {
                        "type": "object",
                        "description": "Tagged mutation request with write, replace, or patch operation."
                    },
                    "expected_hash": {"type": "string"},
                    "context_lines": {"type": "integer", "minimum": 0}
                },
                "required": ["path", "mutation"]
            }),
        ),
        tool_definition(
            "write_file",
            "Write a UTF-8 file and record file hashes and diff.",
            PermissionLevel::Write,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "content": {"type": "string"},
                    "expected_hash": {"type": "string"}
                },
                "required": ["path", "content"]
            }),
        ),
        tool_definition(
            "edit_file",
            "Replace exact text in a file and record file hashes.",
            PermissionLevel::Write,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "old_text": {"type": "string"},
                    "new_text": {"type": "string"},
                    "expected_hash": {"type": "string"}
                },
                "required": ["path", "old_text", "new_text"]
            }),
        ),
        tool_definition(
            "apply_patch",
            "Apply a unified diff patch with hunk context checks and record file hashes.",
            PermissionLevel::Write,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "patch": {"type": "string", "description": "Unified diff patch text."},
                    "dry_run": {"type": "boolean"},
                    "expected_hash": {"type": "string"},
                    "before_hash": {"type": "string"}
                },
                "required": ["path", "patch"]
            }),
        ),
        tool_definition(
            "read_document",
            "Read a document through format routing, specialized parsers, fallback, cache, and a unified Markdown plus structured JSON output.",
            PermissionLevel::Read,
            read_document_tool_schema(),
        ),
        tool_definition(
            "web_research",
            "Research a web task through query planning, provider fanout, page fetching, ranking, compact evidence, failures, and telemetry.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "task": {"type": "string", "description": "Research task or question."},
                    "query": {"type": "string", "description": "Optional explicit search query."},
                    "language": {"type": "string", "description": "Optional language hint such as auto, en, zh-CN."},
                    "region": {"type": "string", "description": "Optional region hint such as auto, US, CN."},
                    "freshness": {"type": "string", "description": "Optional freshness hint such as day, week, month, year."},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}, "description": "Allowed hostnames or parent domains."},
                    "blocked_domains": {"type": "array", "items": {"type": "string"}, "description": "Blocked hostnames or parent domains."},
                    "max_sources": {"type": "integer", "description": "Maximum selected sources to return."},
                    "max_pages": {"type": "integer", "description": "Maximum candidate pages to open."},
                    "search_depth": {"type": "string", "description": "Reserved search depth hint: quick, standard, deep."},
                    "include_raw_content": {"type": "boolean", "description": "Include bounded raw content snippets. Defaults to false."},
                    "render_js": {"type": "boolean", "description": "Reserved for browser-backed rendering; true is unsupported in the MVP."}
                },
                "required": ["task"]
            }),
        ),
        tool_definition(
            "web_source_open",
            "Open a previously selected web source by source_id or URL and return bounded page content.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "source_id": {"type": "string", "description": "Stable source handle from web_research."},
                    "url": {"type": "string", "description": "HTTP or HTTPS URL to open when source_id is unavailable."},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}, "description": "Allowed hostnames or parent domains."},
                    "timeout_ms": {"type": "integer", "description": "Request timeout in milliseconds."},
                    "max_bytes": {"type": "integer", "description": "Maximum retained response body bytes; larger pages are truncated before parsing."},
                    "max_chars": {"type": "integer", "description": "Maximum returned text characters."},
                    "render_js": {"type": "boolean", "description": "Reserved for browser-backed rendering; true is unsupported in the MVP."}
                }
            }),
        ),
        tool_definition(
            "web_provider_status",
            "Report web search provider configuration status without exposing provider secrets.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "include_disabled": {"type": "boolean", "description": "Reserved; status currently reports all configured providers."}
                }
            }),
        ),
        tool_definition(
            "web_search",
            "Compatibility search wrapper backed by web_research. Results are candidates only; open pages before citing them.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Search query."},
                    "site": {"type": "string", "description": "Optional site/domain restriction."},
                    "top_k": {"type": "integer", "description": "Maximum number of candidates to return."},
                    "language": {"type": "string", "description": "Optional language hint such as auto, en, zh-CN."},
                    "region": {"type": "string", "description": "Optional region hint such as auto, US, CN."},
                    "freshness": {"type": "string", "description": "Optional freshness hint such as day, week, month, year."}
                },
                "required": ["query"]
            }),
        ),
        tool_definition(
            "web_open_page",
            "Open a web page with static HTTP fetching, parse text, headings, code blocks, tables, links, and documentation signals.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "HTTP or HTTPS URL to open."},
                    "render_js": {"type": "boolean", "description": "Reserved for browser-backed rendering; true is unsupported in the MVP."},
                    "timeout_ms": {"type": "integer", "description": "Request timeout in milliseconds."},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}, "description": "Allowed hostnames or parent domains."},
                    "max_bytes": {"type": "integer", "description": "Maximum retained response body bytes; larger pages are truncated before parsing."}
                },
                "required": ["url"]
            }),
        ),
        tool_definition(
            "web_extract_links",
            "Open a page and return links, optionally ranked against a task.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "HTTP or HTTPS URL to inspect."},
                    "task": {"type": "string", "description": "Optional task used for relevance ranking."},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}, "description": "Allowed hostnames or parent domains."},
                    "top_k": {"type": "integer", "description": "Maximum number of links to return."}
                },
                "required": ["url"]
            }),
        ),
        tool_definition(
            "web_explore",
            "Run a controlled web exploration from a URL or search query, with budgets, dedupe, relevance ranking, trace, and source evidence.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "task": {"type": "string", "description": "Information goal for the exploration."},
                    "start_url": {"type": "string", "description": "Optional starting URL."},
                    "query": {"type": "string", "description": "Optional web search query used when start_url is absent."},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}, "description": "Allowed hostnames or parent domains."},
                    "max_depth": {"type": "integer", "description": "Maximum link depth to explore."},
                    "max_pages": {"type": "integer", "description": "Maximum pages to open."},
                    "top_k_sources": {"type": "integer", "description": "Maximum source pages to return."},
                    "timeout_ms": {"type": "integer", "description": "Request timeout in milliseconds."},
                    "render_js": {"type": "boolean", "description": "Reserved for browser-backed rendering; true is unsupported in the MVP."}
                },
                "required": ["task"]
            }),
        ),
        tool_definition(
            "web_extract_api_spec",
            "Extract API documentation details from an OpenAPI/Swagger document or an API reference HTML page.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "HTTP or HTTPS URL to an API document or spec."},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}, "description": "Allowed hostnames or parent domains."},
                    "timeout_ms": {"type": "integer", "description": "Request timeout in milliseconds."}
                },
                "required": ["url"]
            }),
        ),
        tool_definition(
            "run_command",
            "Run a non-interactive command with timeout, cwd boundary, and captured output. Prefer an argv array with shell=false. On Windows, shell=true runs through cmd.exe; POSIX heredocs are unsupported.",
            PermissionLevel::Execute,
            json!({
                "type": "object",
                "properties": {
                    "command": {
                        "description": "Shell command text or an argv array.",
                        "anyOf": [
                            {"type": "string"},
                            {"type": "array", "items": {"type": "string"}}
                        ]
                    },
                    "shell": {"type": "boolean"},
                    "cwd": {"type": "string"},
                    "env": {
                        "type": "object",
                        "additionalProperties": {"type": ["string", "null"]},
                        "description": "Optional per-command environment overrides. Null removes a variable."
                    },
                    "timeout": {"type": "integer", "minimum": 1}
                },
                "required": ["command"]
            }),
        ),
    ]
}

fn dynamic_factory_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        tool_definition(
            "tool_discovery_analysis",
            "Analyze existing built-in, generated, and MCP tools before creating any dynamic tool.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "task_description": {"type": "string"}
                },
                "required": ["task_description"]
            }),
        ),
        tool_definition(
            "tool_factory_install",
            "Install a generated Node.js JSON-RPC tool after reuse and capability-gap analysis, manifest generation, validation, and registry registration. The entrypoint must be a .js file that reads one JSON-RPC request from stdin and writes JSON to stdout.",
            PermissionLevel::Execute,
            json!({
                "type": "object",
                "properties": {
                    "task_description": {"type": "string"},
                    "tool_name": {"type": "string"},
                    "version": {"type": "string"},
                    "tool_kind": {"type": "string", "enum": ["temporary", "persistent"]},
                    "session_id": {"type": "string"},
                    "entrypoint": {"type": "string", "description": "Node.js entrypoint filename, usually index.js. Python, shell, and other runtime entrypoints are not supported by generated tools."},
                    "source_code": {"type": "string", "description": "Complete Node.js JSON-RPC source code. It must read stdin, parse the JSON-RPC request, and print a JSON-RPC response."},
                    "proposal": {
                        "type": "object",
                        "description": "Optional creation rationale. If omitted, OpenD derives a conservative low-risk proposal.",
                        "properties": {
                            "reason": {"type": "string"},
                            "expected_benefit": {"type": "string"},
                            "why_existing_tools_are_insufficient": {"type": "string"},
                            "expected_reusability": {"type": "string"},
                            "estimated_risk": {"type": "string", "enum": ["low", "medium", "high", "critical"]},
                            "proposed_category": {"type": "string"}
                        }
                    },
                    "input_schema": {"type": "object"},
                    "output_schema": {"type": "object"}
                },
                "required": ["task_description", "tool_name", "version", "tool_kind", "entrypoint", "source_code"]
            }),
        ),
        tool_definition(
            "tool_registry_list",
            "List registered generated tools from the dynamic tool registry.",
            PermissionLevel::Read,
            json!({"type": "object", "properties": {}}),
        ),
        tool_definition(
            "tool_registry_invoke",
            "Invoke a registered generated tool through the dynamic tool registry.",
            PermissionLevel::Execute,
            json!({
                "type": "object",
                "properties": {
                    "tool_name": {"type": "string"},
                    "input": {"type": "object"}
                },
                "required": ["tool_name"]
            }),
        ),
    ]
}

fn built_in_tool_enabled(config: &ToolRuntimeConfig, name: &str) -> bool {
    config.built_in_tools.get(name).copied().unwrap_or(true)
}

fn is_core_tool_name(name: &str) -> bool {
    core_tool_definitions()
        .iter()
        .any(|definition| definition.name == name)
}

fn is_dynamic_factory_tool_name(name: &str) -> bool {
    matches!(
        name,
        "tool_discovery_analysis"
            | "tool_factory_install"
            | "tool_registry_list"
            | "tool_registry_invoke"
    )
}

fn parse_tool_factory_install_request(
    arguments: &Value,
) -> Result<ToolFactoryInstallRequest, String> {
    let task_description = required_string(arguments, "task_description")?;
    let tool_name = required_string(arguments, "tool_name")?;
    let version = required_string(arguments, "version")?;
    let entrypoint = required_string(arguments, "entrypoint")?;
    if !entrypoint.to_ascii_lowercase().ends_with(".js") {
        return Err(
            "tool_factory_install supports node-json-rpc tools only; entrypoint must be a .js file"
                .to_owned(),
        );
    }
    let source_code = required_string(arguments, "source_code")?;
    let tool_kind = match required_string(arguments, "tool_kind")?.as_str() {
        "temporary" => GeneratedToolKind::Temporary,
        "persistent" => GeneratedToolKind::Persistent,
        other => return Err(format!("unsupported tool_kind: {other}")),
    };
    let proposal = match arguments.get("proposal").cloned() {
        Some(value) => parse_tool_proposal(value)?,
        None => default_tool_proposal(&task_description, &tool_name),
    };
    let session_id = arguments
        .get("session_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            if matches!(tool_kind, GeneratedToolKind::Temporary) {
                Some("session".to_owned())
            } else {
                None
            }
        });
    Ok(ToolFactoryInstallRequest {
        task_description,
        proposal,
        tool_kind,
        session_id,
        tool_name,
        version,
        source_code,
        entrypoint,
        input_schema: arguments
            .get("input_schema")
            .cloned()
            .unwrap_or_else(|| json!({"type": "object"})),
        output_schema: arguments
            .get("output_schema")
            .cloned()
            .unwrap_or_else(|| json!({"type": "object"})),
    })
}

fn default_tool_proposal(task_description: &str, tool_name: &str) -> ToolProposal {
    ToolProposal {
        reason: format!("Generated tool for {tool_name}"),
        expected_benefit: "Provide a reusable tool for the requested workflow".to_owned(),
        why_existing_tools_are_insufficient: format!(
            "No existing registered generated tool was selected for: {}",
            task_description.trim()
        ),
        expected_reusability: "Reusable for similar local tasks".to_owned(),
        estimated_risk: GeneratedToolRiskLevel::Low,
        proposed_category: "general".to_owned(),
    }
}

fn parse_tool_proposal(value: Value) -> Result<ToolProposal, String> {
    let risk = value
        .get("estimated_risk")
        .and_then(Value::as_str)
        .unwrap_or("low");
    let estimated_risk = match risk {
        "low" => GeneratedToolRiskLevel::Low,
        "medium" => GeneratedToolRiskLevel::Medium,
        "high" => GeneratedToolRiskLevel::High,
        "critical" => GeneratedToolRiskLevel::Critical,
        other => return Err(format!("unsupported estimated_risk: {other}")),
    };
    Ok(ToolProposal {
        reason: value_string(&value, "reason", "Generated tool"),
        expected_benefit: value_string(&value, "expected_benefit", ""),
        why_existing_tools_are_insufficient: value_string(
            &value,
            "why_existing_tools_are_insufficient",
            "",
        ),
        expected_reusability: value_string(&value, "expected_reusability", ""),
        estimated_risk,
        proposed_category: value_string(&value, "proposed_category", "general"),
    })
}

fn command_failure_hint(exit_code: Option<i32>, stdout: &str, stderr: &str) -> String {
    let prefix = match exit_code {
        Some(code) => format!("command exited with code {code}"),
        None => "command failed".to_owned(),
    };
    let detail = first_non_empty_line(stderr).or_else(|| first_non_empty_line(stdout));
    match detail {
        Some(line) => format!("{prefix}: {}", trim_tool_error_detail(line)),
        None => prefix,
    }
}

fn first_non_empty_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).find(|line| !line.is_empty())
}

fn trim_tool_error_detail(detail: &str) -> String {
    const MAX_CHARS: usize = 160;
    if detail.chars().count() <= MAX_CHARS {
        return detail.to_owned();
    }
    let mut output = detail.chars().take(MAX_CHARS).collect::<String>();
    output.push_str("...");
    output
}

#[cfg(windows)]
fn windows_shell_compatibility_error(command: &str) -> Option<String> {
    if command.contains("<<") {
        return Some(
            "POSIX shell heredoc syntax is not supported by the Windows command runner; use an argv array with shell=false or write a temporary script file before running it.".to_owned(),
        );
    }
    None
}

fn value_string(value: &Value, key: &str, default: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or(default)
        .to_owned()
}

fn required_string(arguments: &Value, key: &str) -> Result<String, String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("{key} is required"))
}

fn tool_definition(
    name: &str,
    description: &str,
    permission_level: PermissionLevel,
    parameters_schema: Value,
) -> ToolDefinition {
    ToolDefinition {
        name: name.to_owned(),
        description: description.to_owned(),
        parameters_schema,
        permission_level,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn registry(root: &Path) -> BuiltInToolRegistry {
        BuiltInToolRegistry::new(ToolRuntimeConfig::new(root)).unwrap()
    }

    #[test]
    fn built_in_tool_schemas_include_properties() {
        let definitions = core_tool_definitions();
        for definition in &definitions {
            assert_eq!(definition.parameters_schema["type"], "object");
            assert!(
                definition
                    .parameters_schema
                    .get("properties")
                    .and_then(Value::as_object)
                    .is_some_and(|properties| !properties.is_empty()),
                "tool {} must declare JSON schema properties",
                definition.name
            );
        }

        let run_command = definitions
            .iter()
            .find(|definition| definition.name == "run_command")
            .unwrap();
        let command_schema = &run_command.parameters_schema["properties"]["command"];
        let variants = command_schema["anyOf"].as_array().unwrap();
        assert_eq!(variants.len(), 2);
        assert_eq!(variants[0]["type"], "string");
        assert_eq!(variants[1]["type"], "array");
        assert_eq!(variants[1]["items"]["type"], "string");
    }

    #[test]
    fn tool_factory_install_defaults_missing_proposal_and_temporary_session() {
        let request = parse_tool_factory_install_request(&json!({
            "task_description": "Create a reusable JSON helper for a local workflow",
            "tool_name": "json_helper",
            "version": "0.1.0",
            "tool_kind": "temporary",
            "entrypoint": "index.js",
            "source_code": "process.stdin.resume();"
        }))
        .unwrap();

        assert_eq!(request.session_id.as_deref(), Some("session"));
        assert_eq!(request.proposal.estimated_risk, GeneratedToolRiskLevel::Low);
        assert!(request
            .proposal
            .why_existing_tools_are_insufficient
            .contains("Create a reusable JSON helper"));
    }

    #[test]
    fn tool_factory_install_rejects_non_node_entrypoint() {
        let error = parse_tool_factory_install_request(&json!({
            "task_description": "Create a Python helper",
            "tool_name": "python_helper",
            "version": "0.1.0",
            "tool_kind": "temporary",
            "entrypoint": "helper.py",
            "source_code": "print('ok')"
        }))
        .unwrap_err();

        assert!(error.contains("node-json-rpc"));
        assert!(error.contains(".js"));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn run_command_shell_preserves_nested_quotes_on_windows() {
        let dir = tempdir().unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named(
                "run_command",
                json!({
                    "command": "powershell -NoProfile -Command \"Write-Output opend-shell-quote\"",
                    "shell": true,
                    "timeout": 10
                }),
            )
            .await;

        assert!(result.success, "{result:?}");
        assert!(result.output.contains("opend-shell-quote"));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn run_command_rejects_posix_heredoc_on_windows() {
        let dir = tempdir().unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named(
                "run_command",
                json!({
                    "command": "python - <<'PY'\nprint('hi')\nPY",
                    "shell": true,
                    "timeout": 10
                }),
            )
            .await;

        assert!(!result.success);
        assert!(result
            .error
            .as_deref()
            .is_some_and(|error| error.contains("POSIX shell heredoc")));
    }

    #[tokio::test]
    async fn disabled_built_in_tools_are_hidden_and_rejected() {
        let dir = tempdir().unwrap();
        let mut config = ToolRuntimeConfig::new(dir.path());
        config.built_in_tools.insert("read_file".to_owned(), false);
        let registry = BuiltInToolRegistry::new(config).unwrap();

        assert!(!registry
            .list_tools()
            .iter()
            .any(|tool| tool.name == "read_file"));
        let result = registry
            .execute_named("read_file", json!({"path": "README.md"}))
            .await;

        assert!(!result.success);
        assert!(result.error.unwrap().contains("built-in tool is disabled"));
    }

    #[tokio::test]
    async fn dynamic_factory_execution_requires_explicit_enable_flag() {
        let project = tempdir().unwrap();
        let generated = tempdir().unwrap();
        let mut config = ToolRuntimeConfig::new(project.path());
        config.dynamic_tools.generated_tools_root_path = generated.path().display().to_string();
        config.dynamic_tools.allow_persistent_tools = true;
        config.dynamic_tools.enable_dynamic_tool_creation = false;
        let registry = ProjectToolRegistry::new(config).await.unwrap();

        assert!(!registry
            .list_tools()
            .iter()
            .any(|tool| tool.name == "tool_factory_install"));
        let result = registry
            .execute_named(
                "tool_factory_install",
                json!({"task_description": "external api"}),
            )
            .await;

        assert!(!result.success);
        assert!(result
            .error
            .as_deref()
            .is_some_and(|error| error.contains("disabled")));
    }

    #[cfg(windows)]
    #[test]
    fn path_prefix_check_accepts_windows_extended_prefix() {
        let path = Path::new(r"\\?\F:\workspace\testspace\test1\.opend\config.yaml");
        let root = Path::new(r"F:\workspace\testspace\test1");

        assert!(path_starts_with(path, root));
    }

    #[tokio::test]
    async fn read_file_blocks_ignored_paths() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join(".env"), "secret").unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named("read_file", json!({"path": ".env"}))
            .await;

        assert!(!result.success);
        assert!(result.error.unwrap().contains("ignored"));
    }

    #[tokio::test]
    async fn edit_file_records_hashes_and_diff() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named(
                "edit_file",
                json!({"path": "a.txt", "old_text": "hello", "new_text": "world"}),
            )
            .await;

        assert!(result.success, "{result:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "world\n"
        );
        assert_eq!(result.file_changes.len(), 1);
        assert!(result.file_changes[0].before_hash.is_some());
        assert!(result.file_changes[0].after_hash.is_some());
    }

    #[tokio::test]
    async fn write_file_records_hashes_diff_and_creates_parent() {
        let dir = tempdir().unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named(
                "write_file",
                json!({"path": "nested/a.txt", "content": "hello\n"}),
            )
            .await;

        assert!(result.success, "{result:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("nested").join("a.txt")).unwrap(),
            "hello\n"
        );
        assert_eq!(result.file_changes.len(), 1);
        assert!(result.file_changes[0].before_hash.is_some());
        assert!(result.file_changes[0].after_hash.is_some());
        assert!(result.file_changes[0]
            .diff
            .as_ref()
            .unwrap()
            .contains("+hello"));
    }

    #[tokio::test]
    async fn write_file_blocks_ignored_paths() {
        let dir = tempdir().unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named("write_file", json!({"path": ".env", "content": "secret"}))
            .await;

        assert!(!result.success);
        assert!(result.error.unwrap().contains("ignored"));
        assert!(!dir.path().join(".env").exists());
    }

    #[test]
    fn tool_logs_are_redacted() {
        let dir = tempdir().unwrap();

        append_plugin_log(dir.path(), "api_key=sk-secret123456789");

        let text = fs::read_to_string(
            dir.path()
                .join(".opend")
                .join("logs")
                .join("plugins")
                .join("loader.log"),
        )
        .unwrap();
        assert!(text.contains("[REDACTED]"));
        assert!(!text.contains("sk-secret123456789"));
    }

    #[tokio::test]
    async fn write_file_blocks_path_traversal() {
        let dir = tempdir().unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named(
                "write_file",
                json!({"path": "../outside.txt", "content": "nope"}),
            )
            .await;

        assert!(!result.success);
        assert!(result.error.unwrap().contains("outside project root"));
        assert!(!dir.path().parent().unwrap().join("outside.txt").exists());
    }

    #[tokio::test]
    async fn list_directory_skips_ignored_entries() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("visible.txt"), "ok").unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".git").join("config"), "ignored").unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named("list_directory", json!({"path": ".", "recursive": true}))
            .await;

        assert!(result.success, "{result:?}");
        assert!(result.output.contains("visible.txt"));
        assert!(!result.output.contains(".git"));
    }

    #[tokio::test]
    async fn find_and_search_files_respect_patterns() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src").join("main.rs"), "fn main() {}\n").unwrap();
        fs::write(dir.path().join("README.md"), "OpenD\n").unwrap();
        let registry = registry(dir.path());

        let found = registry
            .execute_named("find_files", json!({"pattern": "*.rs", "path": "src"}))
            .await;
        assert!(found.success, "{found:?}");
        assert!(found.output.contains("main.rs"));

        let searched = registry
            .execute_named(
                "search_files",
                json!({"pattern": "main", "include": "*.rs"}),
            )
            .await;
        assert!(searched.success, "{searched:?}");
        assert!(searched.output.contains("src/main.rs:1"));
    }

    #[tokio::test]
    async fn show_diff_reports_changes() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named("show_diff", json!({"path": "a.txt", "new_text": "world\n"}))
            .await;

        assert!(result.success, "{result:?}");
        assert!(result.output.contains("-hello"));
        assert!(result.output.contains("+world"));
    }

    #[tokio::test]
    async fn preview_mutation_returns_hashes_and_diff_without_writing() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named(
                "preview_mutation",
                json!({
                    "path": "a.txt",
                    "mutation": {
                        "kind": "write",
                        "content": "world\n"
                    }
                }),
            )
            .await;

        assert!(result.success, "{result:?}");
        assert!(result.output.contains("-hello"));
        assert!(result.output.contains("+world"));
        assert!(result.metadata["before_hash"].is_string());
        assert!(result.metadata["after_hash"].is_string());
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "hello\n"
        );
    }

    #[tokio::test]
    async fn read_file_rejects_binary_content_with_error_kind() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("image.bin"), [0_u8, 159, 146, 150]).unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named("read_file", json!({"path": "image.bin"}))
            .await;

        assert!(!result.success);
        assert_eq!(result.metadata["error_kind"], json!("binary_file"));
        assert!(result
            .error
            .as_deref()
            .is_some_and(|error| error.contains("binary")));
    }

    #[tokio::test]
    async fn apply_mutation_rejects_non_utf8_text_with_error_kind() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), [0xff_u8, 0xfe]).unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named(
                "apply_mutation",
                json!({
                    "path": "a.txt",
                    "mutation": {
                        "kind": "replace",
                        "old_text": "a",
                        "new_text": "b"
                    }
                }),
            )
            .await;

        assert!(!result.success);
        assert_eq!(result.metadata["error_kind"], json!("non_utf8_text"));
    }

    #[tokio::test]
    async fn apply_mutation_writes_file_and_records_change() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named(
                "apply_mutation",
                json!({
                    "path": "a.txt",
                    "mutation": {
                        "kind": "replace",
                        "old_text": "hello",
                        "new_text": "world"
                    }
                }),
            )
            .await;

        assert!(result.success, "{result:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "world\n"
        );
        assert_eq!(result.file_changes.len(), 1);
        assert!(result.output.contains("replaced 1 occurrence"));
    }

    #[tokio::test]
    async fn apply_patch_updates_file_and_records_hashes() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        let registry = registry(dir.path());
        let patch = "--- a.txt\n+++ a.txt\n@@ -1,1 +1,1 @@\n-hello\n+world\n";

        let result = registry
            .execute_named("apply_patch", json!({"path": "a.txt", "patch": patch}))
            .await;

        assert!(result.success, "{result:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "world\n"
        );
        assert_eq!(result.file_changes.len(), 1);
        assert!(result.file_changes[0].before_hash.is_some());
        assert!(result.file_changes[0].after_hash.is_some());
    }

    #[tokio::test]
    async fn apply_patch_uses_hunk_position_for_repeated_lines() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "same\nkeep\nsame\nend\n").unwrap();
        let registry = registry(dir.path());
        let patch = "--- a.txt\n+++ a.txt\n@@ -3,2 +3,2 @@\n-same\n+changed\n end\n";

        let result = registry
            .execute_named("apply_patch", json!({"path": "a.txt", "patch": patch}))
            .await;

        assert!(result.success, "{result:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "same\nkeep\nchanged\nend\n"
        );
    }

    #[tokio::test]
    async fn apply_patch_rejects_context_mismatch() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "alpha\nbeta\n").unwrap();
        let registry = registry(dir.path());
        let patch = "--- a.txt\n+++ a.txt\n@@ -1,2 +1,2 @@\n alpha\n-gamma\n+delta\n";

        let result = registry
            .execute_named("apply_patch", json!({"path": "a.txt", "patch": patch}))
            .await;

        assert!(!result.success);
        assert!(result.error.unwrap().contains("patch_conflict"));
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "alpha\nbeta\n"
        );
    }

    #[tokio::test]
    async fn apply_patch_dry_run_does_not_write_file() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        let registry = registry(dir.path());
        let patch = "--- a.txt\n+++ a.txt\n@@ -1 +1 @@\n-hello\n+world\n";

        let result = registry
            .execute_named(
                "apply_patch",
                json!({"path": "a.txt", "patch": patch, "dry_run": true}),
            )
            .await;

        assert!(result.success, "{result:?}");
        assert!(result.file_changes.is_empty());
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "hello\n"
        );
    }

    #[tokio::test]
    async fn apply_patch_rejects_hash_mismatch() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        let registry = registry(dir.path());
        let patch = "--- a.txt\n+++ a.txt\n@@ -1 +1 @@\n-hello\n+world\n";

        let result = registry
            .execute_named(
                "apply_patch",
                json!({"path": "a.txt", "patch": patch, "expected_hash": "not-the-current-hash"}),
            )
            .await;

        assert!(!result.success);
        assert!(result.error.unwrap().contains("hash mismatch"));
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "hello\n"
        );
    }

    #[tokio::test]
    async fn write_file_ignores_blank_expected_hash() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "").unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named(
                "write_file",
                json!({"path": "a.txt", "content": "updated", "expected_hash": ""}),
            )
            .await;

        assert!(result.success, "{result:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "updated"
        );
    }

    #[tokio::test]
    async fn apply_patch_supports_multiple_hunks_and_crlf() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "one\r\ntwo\r\nthree\r\nfour\r\n").unwrap();
        let registry = registry(dir.path());
        let before_hash = sha256_hex("one\r\ntwo\r\nthree\r\nfour\r\n".as_bytes());
        let patch = "--- a.txt\r\n+++ a.txt\r\n@@ -1,2 +1,2 @@\r\n one\r\n-two\r\n+TWO\r\n@@ -4 +4 @@\r\n-four\r\n+FOUR\r\n";

        let result = registry
            .execute_named(
                "apply_patch",
                json!({"path": "a.txt", "patch": patch, "before_hash": before_hash}),
            )
            .await;

        assert!(result.success, "{result:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "one\r\nTWO\r\nthree\r\nFOUR\r\n"
        );
    }

    #[tokio::test]
    async fn apply_mutation_rechecks_hash_before_atomic_commit() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        let registry = registry(dir.path());
        let request = MutationApplyRequest {
            path: "a.txt".to_owned(),
            mutation: MutationOperation::Write {
                content: "world\n".to_owned(),
            },
            expected_hash: None,
            context_lines: Some(3),
        };
        let mut prepared = registry.prepare_mutation(&request).unwrap();
        fs::write(dir.path().join("a.txt"), "external\n").unwrap();
        prepared.updated = "world\n".to_owned();

        let error = commit_prepared_mutation(&prepared).unwrap_err();

        assert!(error.contains("mutation conflict"));
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "external\n"
        );
    }

    #[tokio::test]
    async fn failed_mutation_reports_structured_error_kind() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named(
                "apply_mutation",
                json!({
                    "path": "a.txt",
                    "expected_hash": "stale",
                    "mutation": {
                        "kind": "write",
                        "content": "world\n"
                    }
                }),
            )
            .await;

        assert!(!result.success);
        assert_eq!(result.metadata["error_kind"], json!("mutation_conflict"));
    }

    #[tokio::test]
    async fn run_command_captures_output_without_shell() {
        let dir = tempdir().unwrap();
        let registry = registry(dir.path());

        let command = if cfg!(windows) {
            json!(["cmd", "/C", "echo", "hello"])
        } else {
            json!(["printf", "hello"])
        };
        let result = registry
            .execute_named("run_command", json!({"command": command, "timeout": 5}))
            .await;

        assert!(result.success, "{result:?}");
        assert!(result.output.contains("hello"));
        assert_eq!(result.command.unwrap().exit_code, Some(0));
    }

    #[tokio::test]
    async fn run_command_applies_env_overrides() {
        let dir = tempdir().unwrap();
        let registry = registry(dir.path());

        let command = if cfg!(windows) {
            json!(["cmd", "/C", "echo %OPEND_TEST_HOOK_ENV%"])
        } else {
            json!(["sh", "-c", "printf %s \"$OPEND_TEST_HOOK_ENV\""])
        };
        let result = registry
            .execute_named(
                "run_command",
                json!({
                    "command": command,
                    "timeout": 5,
                    "env": {
                        "OPEND_TEST_HOOK_ENV": "from-hook-env"
                    }
                }),
            )
            .await;

        assert!(result.success, "{result:?}");
        assert!(result.output.contains("from-hook-env"));
    }

    #[tokio::test]
    async fn run_command_timeout_marks_killed_process_tree() {
        let dir = tempdir().unwrap();
        let registry = registry(dir.path());

        let command = if cfg!(windows) {
            json!([
                "powershell",
                "-NoProfile",
                "-Command",
                "Start-Sleep -Seconds 10"
            ])
        } else {
            json!(["sh", "-c", "sleep 10"])
        };
        let result = registry
            .execute_named("run_command", json!({"command": command, "timeout": 1}))
            .await;

        assert!(!result.success);
        assert!(result.command.as_ref().unwrap().timed_out);
        assert!(result
            .command
            .as_ref()
            .unwrap()
            .stderr
            .contains("process tree"));
        assert!(result
            .error
            .as_deref()
            .is_some_and(|error| error.contains("process tree")));
    }

    #[tokio::test]
    async fn path_traversal_is_blocked() {
        let dir = tempdir().unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named("read_file", json!({"path": "../outside.txt"}))
            .await;

        assert!(!result.success);
        assert!(result.error.unwrap().contains("outside project root"));
    }

    #[tokio::test]
    async fn project_registry_loads_plugin_manifest_tools() {
        let dir = tempdir().unwrap();
        let plugin_dir = dir.path().join(".opend").join("plugins").join("example");
        fs::create_dir_all(&plugin_dir).unwrap();
        fs::write(
            plugin_dir.join("plugin.json"),
            serde_json::to_string(&json!({
                "schema_version": "opend.plugin.v1",
                "id": "example.plugin",
                "name": "Example",
                "version": "0.1.0",
                "entrypoint": {"kind": "command", "command": ["example"]},
                "tools": [{
                    "name": "echo",
                    "description": "Echo input",
                    "parameters_schema": {"type": "object"},
                    "permission_level": "read"
                }]
            }))
            .unwrap(),
        )
        .unwrap();

        let registry = ProjectToolRegistry::new(ToolRuntimeConfig::new(dir.path()))
            .await
            .unwrap();
        let tools = registry.list_tools();

        assert!(tools.iter().any(|tool| tool.name == "example.plugin.echo"));
        let result = registry
            .execute_named("example.plugin.echo", json!({"text": "hello"}))
            .await;
        assert!(!result.success);
        assert!(result.error.unwrap().contains("plugin tool execution"));
    }

    #[tokio::test]
    async fn plugin_manifest_rejects_invalid_entrypoints() {
        let dir = tempdir().unwrap();
        let plugin_dir = dir.path().join(".opend").join("plugins").join("bad");
        fs::create_dir_all(&plugin_dir).unwrap();
        fs::write(
            plugin_dir.join("plugin.json"),
            serde_json::to_string(&json!({
                "schema_version": "opend.plugin.v1",
                "id": "bad.plugin",
                "name": "Bad",
                "version": "0.1.0",
                "entrypoint": {"kind": "command", "command": []}
            }))
            .unwrap(),
        )
        .unwrap();

        let error = match ProjectToolRegistry::new(ToolRuntimeConfig::new(dir.path())).await {
            Ok(_) => panic!("invalid plugin entrypoint should fail"),
            Err(error) => error,
        };

        assert!(error
            .to_string()
            .contains("plugin command entrypoint must not be empty"));
    }

    #[tokio::test]
    async fn plugin_manifest_rejects_wasm_entrypoint_that_escapes_project() {
        let dir = tempdir().unwrap();
        let plugin_dir = dir.path().join(".opend").join("plugins").join("bad");
        fs::create_dir_all(&plugin_dir).unwrap();
        fs::write(
            plugin_dir.join("plugin.json"),
            serde_json::to_string(&json!({
                "schema_version": "opend.plugin.v1",
                "id": "bad.plugin",
                "name": "Bad",
                "version": "0.1.0",
                "entrypoint": {"kind": "wasm", "module": "../../outside.wasm"}
            }))
            .unwrap(),
        )
        .unwrap();

        let error = match ProjectToolRegistry::new(ToolRuntimeConfig::new(dir.path())).await {
            Ok(_) => panic!("escaping wasm entrypoint should fail"),
            Err(error) => error,
        };

        assert!(error
            .to_string()
            .contains("plugin wasm module escapes project root"));
    }

    #[test]
    fn mcp_tool_name_parses_provider_prefix() {
        assert_eq!(
            parse_mcp_tool_name("mcp.filesystem.read_file"),
            Some(("filesystem", "read_file"))
        );
        assert_eq!(parse_mcp_tool_name("read_file"), None);
    }

    #[tokio::test]
    async fn mcp_message_round_trips_content_length_frame() {
        let (mut writer, mut reader) = tokio::io::duplex(1024);
        write_mcp_message(
            &mut writer,
            json!({"jsonrpc": "2.0", "id": 1, "result": {"ok": true}}),
        )
        .await
        .unwrap();
        drop(writer);

        let message = read_mcp_message(&mut reader).await.unwrap();

        assert_eq!(message["id"], 1);
        assert_eq!(message["result"]["ok"], true);
    }

    #[tokio::test]
    async fn mcp_response_timeout_returns_stable_error() {
        let (_writer, mut reader) = tokio::io::duplex(1024);

        let error = read_mcp_response_with_timeout(&mut reader, 1, Duration::from_millis(10))
            .await
            .unwrap_err();

        assert!(error.to_string().contains("MCP request timed out"));
    }
}
