//! Built-in local tools for OpenD.

mod web;

use crate::{DynamicToolPolicy, DynamicToolRegistry, ToolFactory, ToolFactoryInstallRequest};
use async_trait::async_trait;
use opend_core::ToolRegistry;
use opend_credentials::redact_text;
use opend_file_engine::{
    read_document_tool_schema, DocumentRuntimeConfig, DocumentTool, FileEngine, FileEngineConfig,
    FileEngineError,
};
use opend_protocol::{
    path_escapes_project_root, CommandOutput, GeneratedToolKind, GeneratedToolRiskLevel,
    McpAdapterConfig, McpServerConfig, MutationApplyRequest, PermissionLevel, PluginEntrypoint,
    PluginManifest, ToolCall, ToolContext, ToolDefinition, ToolProposal, ToolResult,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::{self},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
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

const DEFAULT_MAX_COMMAND_OUTPUT_BYTES: usize = 50_000;
const DEFAULT_COMMAND_TIMEOUT_SECS: u64 = 30;
const MCP_REQUEST_TIMEOUT_SECS: u64 = 20;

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
    #[error("file engine error: {0}")]
    FileEngine(#[from] FileEngineError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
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
            max_file_size: opend_file_engine::DEFAULT_MAX_FILE_SIZE,
            max_output_lines: opend_file_engine::DEFAULT_MAX_OUTPUT_LINES,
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
        let plugin_tools = load_plugin_manifests(built_in.file_engine.project_root())?;
        for tool in plugin_tools.values() {
            definitions.insert(tool.definition.name.clone(), tool.definition.clone());
        }
        let mcp_servers = load_mcp_servers(built_in.file_engine.project_root()).await?;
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
            DynamicToolRegistry::load(built_in.file_engine.project_root(), dynamic_policy, true)?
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
                "tool name is empty 鈥?the model response may be malformed. \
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
                    project_root: self
                        .built_in
                        .file_engine
                        .project_root()
                        .display()
                        .to_string(),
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
                self.built_in.file_engine.project_root(),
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
                self.built_in.file_engine.project_root(),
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
                    project_root: self
                        .built_in
                        .file_engine
                        .project_root()
                        .display()
                        .to_string(),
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
    file_engine: FileEngine,
    config: ToolRuntimeConfig,
    definitions: BTreeMap<String, ToolDefinition>,
    document_tool: DocumentTool,
}

impl BuiltInToolRegistry {
    pub fn new(config: ToolRuntimeConfig) -> ToolsResult<Self> {
        let mut file_config = FileEngineConfig::new(&config.project_root);
        file_config.max_file_size = config.max_file_size;
        file_config.max_output_lines = config.max_output_lines;
        let file_engine = FileEngine::new(file_config)?;
        let definitions = core_tool_definitions()
            .into_iter()
            .filter(|definition| built_in_tool_enabled(&config, &definition.name))
            .map(|definition| (definition.name.clone(), definition))
            .collect();

        let document_tool = DocumentTool::new(config.document.clone());

        Ok(Self {
            file_engine,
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
                    .execute(&arguments, self.file_engine.project_root())
                    .await
            }
            "web_research" => web::execute_web_research(&self.config.web, &arguments).await,
            "web_source_open" => web::execute_web_source_open(&self.config.web, &arguments).await,
            "web_provider_status" => {
                web::execute_web_provider_status(&self.config.web, &arguments).await
            }
            "search_research" => web::execute_search_research(&self.config.web, &arguments).await,
            "search_open_source" => {
                web::execute_search_open_source(&self.config.web, &arguments).await
            }
            "search_provider_status" => {
                web::execute_search_provider_status(&self.config.web, &arguments).await
            }
            "search_extract_structured" => {
                web::execute_search_extract_structured(&self.config.web, &arguments).await
            }
            "search_crawl_site" => {
                web::execute_search_crawl_site(&self.config.web, &arguments).await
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
    ) -> Result<opend_protocol::MutationPreview, String> {
        self.file_engine.preview_mutation_request(request)
    }

    pub fn apply_mutation_request(
        &self,
        request: &MutationApplyRequest,
    ) -> Result<opend_protocol::MutationApplyResult, String> {
        self.file_engine.apply_mutation_request(request)
    }

    pub fn read_workspace_file(
        &self,
        path_arg: &str,
    ) -> Result<opend_file_engine::WorkspaceFileContent, String> {
        self.file_engine.read_workspace_file(path_arg)
    }

    pub fn list_workspace_files(
        &self,
        path_arg: Option<&str>,
    ) -> Result<Vec<opend_file_engine::WorkspaceFileEntry>, String> {
        self.file_engine.list_workspace_files(path_arg)
    }

    pub fn search_workspace_entries(
        &self,
        query: &str,
    ) -> Result<Vec<opend_file_engine::WorkspaceFileEntry>, String> {
        self.file_engine.search_workspace_entries(query, 10, 50)
    }

    fn read_file(&self, arguments: &Value) -> ToolResult {
        self.file_engine.read_file_tool(arguments)
    }

    fn list_directory(&self, arguments: &Value) -> ToolResult {
        self.file_engine.list_directory_tool(arguments)
    }

    fn find_files(&self, arguments: &Value) -> ToolResult {
        self.file_engine.find_files_tool(arguments)
    }

    fn search_files(&self, arguments: &Value) -> ToolResult {
        self.file_engine.search_files_tool(arguments)
    }

    fn show_diff(&self, arguments: &Value) -> ToolResult {
        self.file_engine.show_diff_tool(arguments)
    }

    fn write_file(&self, arguments: &Value) -> ToolResult {
        self.file_engine.write_file_tool(arguments)
    }

    fn edit_file(&self, arguments: &Value) -> ToolResult {
        self.file_engine.edit_file_tool(arguments)
    }

    fn apply_patch(&self, arguments: &Value) -> ToolResult {
        self.file_engine.apply_patch_tool(arguments)
    }

    fn preview_mutation_tool(&self, arguments: &Value) -> ToolResult {
        self.file_engine.preview_mutation_tool(arguments)
    }

    fn apply_mutation_tool(&self, arguments: &Value) -> ToolResult {
        self.file_engine.apply_mutation_tool(arguments)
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

        let cwd = match self.file_engine.resolve_cwd(cwd_arg) {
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
        let before_effect_snapshot = self.file_engine.capture_workspace_effect_snapshot(&cwd);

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
        let after_effect_snapshot = self.file_engine.capture_workspace_effect_snapshot(&cwd);
        let file_changes = self
            .file_engine
            .file_changes_between_snapshots(&before_effect_snapshot, &after_effect_snapshot);
        let mut output = result.1;
        if !file_changes.is_empty() {
            output.push_str("\n[file effects]");
            for change in &file_changes {
                output.push_str(&format!("\n{}", change.path));
            }
        }

        ToolResult {
            success: result.0,
            output,
            error: result.2,
            metadata: json!({
                "cwd": self.file_engine.display_path(&cwd),
                "shell": shell,
                "command": command_display,
                "timeout_secs": timeout_secs,
                "file_effect_count": file_changes.len(),
            }),
            command: Some(result.3),
            file_changes,
        }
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

fn optional_str<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    arguments.get(key).and_then(Value::as_str)
}

fn optional_bool(arguments: &Value, key: &str) -> Option<bool> {
    arguments.get(key).and_then(Value::as_bool)
}

fn optional_u64(arguments: &Value, key: &str) -> Option<u64> {
    arguments.get(key).and_then(Value::as_u64)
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
    } else if lower.contains("secret_scan") {
        "secret_scan"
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
            "search_research",
            "Research a web task through the reusable opend-search engine and return compact evidence, failures, and telemetry.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "task": {"type": "string"},
                    "query": {"type": "string"},
                    "mode": {"type": "string", "description": "quick, research, deep_docs, verify, discover_projects, or extract_structured."},
                    "language": {"type": "string"},
                    "region": {"type": "string"},
                    "freshness": {"type": "string"},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}},
                    "blocked_domains": {"type": "array", "items": {"type": "string"}},
                    "max_sources": {"type": "integer"},
                    "max_pages": {"type": "integer"},
                    "include_raw_content": {"type": "boolean"}
                },
                "required": ["task"]
            }),
        ),
        tool_definition(
            "search_open_source",
            "Open a source returned by search_research or a URL and return bounded untrusted page evidence.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "source_id": {"type": "string"},
                    "url": {"type": "string"},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}},
                    "timeout_ms": {"type": "integer"},
                    "max_bytes": {"type": "integer"},
                    "max_chars": {"type": "integer"}
                }
            }),
        ),
        tool_definition(
            "search_provider_status",
            "Report opend-search provider configuration and diagnostics without exposing secrets.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "include_disabled": {"type": "boolean", "description": "Reserved; status currently reports all configured providers."}
                }
            }),
        ),
        tool_definition(
            "search_extract_structured",
            "Open a source and run schema-constrained structured extraction with field-level evidence.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "source_id": {"type": "string"},
                    "url": {"type": "string"},
                    "schema_id": {"type": "string", "description": "pricing or api_endpoint."},
                    "strict": {"type": "boolean"},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}},
                    "timeout_ms": {"type": "integer"},
                    "max_bytes": {"type": "integer"}
                }
            }),
        ),
        tool_definition(
            "search_crawl_site",
            "Run controlled site exploration for DeepDocs-style discovery with budgets, failures, and evidence.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "task": {"type": "string"},
                    "start_url": {"type": "string"},
                    "query": {"type": "string"},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}},
                    "max_pages": {"type": "integer"},
                    "max_depth": {"type": "integer"},
                    "top_k_sources": {"type": "integer"}
                },
                "required": ["task"]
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

        assert!(opend_file_engine::path_starts_with(path, root));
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
        let patch = "--- a.txt\r\n+++ a.txt\r\n@@ -1,2 +1,2 @@\r\n one\r\n-two\r\n+TWO\r\n@@ -4 +4 @@\r\n-four\r\n+FOUR\r\n";

        let result = registry
            .execute_named("apply_patch", json!({"path": "a.txt", "patch": patch}))
            .await;

        assert!(result.success, "{result:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "one\r\nTWO\r\nthree\r\nFOUR\r\n"
        );
    }

    #[tokio::test]
    async fn apply_mutation_reports_workspace_relative_change_path() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, "hello\n").unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named(
                "write_file",
                json!({"path": path.display().to_string(), "content": "world\n"}),
            )
            .await;

        assert!(result.success, "{result:?}");
        assert_eq!(result.file_changes[0].path, "a.txt");
        assert_eq!(result.metadata["path"], json!("a.txt"));
    }

    #[tokio::test]
    async fn apply_mutation_blocks_private_key_material() {
        let dir = tempdir().unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named(
                "write_file",
                json!({
                    "path": "id.txt",
                    "content": "-----BEGIN OPENSSH PRIVATE KEY-----\nsecret\n-----END OPENSSH PRIVATE KEY-----\n"
                }),
            )
            .await;

        assert!(!result.success);
        assert_eq!(result.metadata["error_kind"], json!("secret_scan"));
        assert!(!dir.path().join("id.txt").exists());
    }

    #[tokio::test]
    async fn read_file_range_allows_large_text_without_full_output() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("large.txt"), "one\ntwo\nthree\nfour\n").unwrap();
        let mut config = ToolRuntimeConfig::new(dir.path());
        config.max_file_size = 4;
        let registry = BuiltInToolRegistry::new(config).unwrap();

        let result = registry
            .execute_named(
                "read_file",
                json!({"path": "large.txt", "start_line": 2, "end_line": 3}),
            )
            .await;

        assert!(result.success, "{result:?}");
        assert!(result.output.contains("two\nthree"));
        assert!(!result.output.contains("four"));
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
    async fn run_command_reports_workspace_file_effects() {
        let dir = tempdir().unwrap();
        let registry = registry(dir.path());

        let command = if cfg!(windows) {
            json!(["cmd", "/C", "echo hello>generated.txt"])
        } else {
            json!(["sh", "-c", "printf hello > generated.txt"])
        };
        let result = registry
            .execute_named("run_command", json!({"command": command, "timeout": 5}))
            .await;

        assert!(result.success, "{result:?}");
        assert!(result.output.contains("[file effects]"));
        assert_eq!(result.file_changes.len(), 1);
        assert_eq!(result.file_changes[0].path, "generated.txt");
        assert!(result.file_changes[0].before_hash.is_none());
        assert!(result.file_changes[0].after_hash.is_some());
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
