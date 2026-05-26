//! Built-in local tools for OpenD.

mod web;

use crate::{
    is_dynamic_factory_tool_name, static_tool_definitions, ToolEngine, ToolFactoryExecutionInput,
};
use async_trait::async_trait;
use opend_credentials::redact_text;
use opend_data_engine::{
    DataEngine, DataInput, DataInputKind, DataRefineOptions, DataRefineRequest, DataSource,
};
use opend_engine::{
    EngineDescriptor, EngineHealth, EngineId, EngineKind, EngineLoadReport, EngineManager,
    EngineRuntime, EngineSideEffect, RegisteredTool, WorkEngine,
};
use opend_file_engine::{
    ArtifactRuntimeConfig, DocumentRuntimeConfig, DocumentTool, FileEngine, FileEngineConfig,
    FileEngineError,
};
use opend_protocol::{
    path_escapes_project_root, ArtifactRef, CommandOutput, EngineActionDefinition,
    EngineActionSideEffect, EngineCall, EngineContext, EngineEffect, EngineResult, McpServerConfig,
    MutationApplyRequest, PermissionLevel, PluginEntrypoint, PluginManifest,
};
use opend_search::{
    provider_general_search_capable, provider_ready, LocalIndexDocument, LocalIndexQuery,
    LocalIndexRegistration, LocalIndexUpsertStatus, LocalSearchIndex, SourceTrust,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    io::{self},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use thiserror::Error;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    process::Command,
    time,
};
use tokio_util::sync::CancellationToken;

pub use web::tool::WebSearchProviderRuntimeConfig;

pub type ToolsResult<T> = Result<T, ToolsError>;

const DEFAULT_MAX_COMMAND_OUTPUT_BYTES: usize = 50_000;
const DEFAULT_COMMAND_TIMEOUT_SECS: u64 = 30;
const MCP_REQUEST_TIMEOUT_SECS: u64 = 20;
const DEFAULT_LOCAL_INDEX_MAX_FILES: usize = 200;
const HARD_LOCAL_INDEX_MAX_FILES: usize = 1_000;
const DEFAULT_LOCAL_INDEX_MAX_BYTES_PER_FILE: u64 = 256 * 1024;
const HARD_LOCAL_INDEX_MAX_BYTES_PER_FILE: u64 = 2 * 1024 * 1024;
const DEFAULT_LOCAL_INDEX_MAX_RESULTS: usize = 10;
const DEFAULT_LOCAL_INDEX_MAX_ARTIFACTS: usize = 50;
const HARD_LOCAL_INDEX_MAX_ARTIFACTS: usize = 200;
const DEFAULT_LOCAL_INDEX_EXTENSIONS: &[&str] = &[
    "md", "txt", "rs", "ts", "tsx", "js", "jsx", "json", "yaml", "yml", "toml", "py",
];
const WEB_SEARCH_UNAVAILABLE_CAPABILITY_TAG: &str = "web.search.unavailable";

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
    pub session_root: Option<PathBuf>,
    pub built_in_tools: BTreeMap<String, bool>,
    pub dynamic_tools: opend_config::DynamicToolSettings,
    pub web: web::WebRuntimeConfig,
    pub document: DocumentRuntimeConfig,
    pub artifacts: ArtifactRuntimeConfig,
    pub local_search_docs_roots: Vec<String>,
    pub local_search_source_packs: Vec<LocalSearchSourcePack>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalSearchSourcePack {
    pub id: String,
    pub enabled: bool,
    pub title: Option<String>,
    pub roots: Vec<String>,
    pub source_type: String,
    pub trust: String,
    pub version: Option<String>,
    pub license: Option<String>,
    pub refresh_policy: String,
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
            session_root: None,
            built_in_tools: BTreeMap::new(),
            dynamic_tools: opend_config::DynamicToolSettings::default(),
            web: web::WebRuntimeConfig::default(),
            document: DocumentRuntimeConfig::new(project_root.as_ref()),
            artifacts: ArtifactRuntimeConfig::default(),
            local_search_docs_roots: Vec::new(),
            local_search_source_packs: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProjectToolRegistry {
    manager: EngineManager,
    built_in: BuiltInToolRegistry,
}

#[derive(Clone, Debug)]
struct LoadedPluginTool {
    plugin_id: String,
    definition: EngineActionDefinition,
}

#[derive(Clone, Debug)]
struct LoadedMcpServer {
    config: McpServerConfig,
    boundary: McpServerBoundary,
    tools: BTreeMap<String, EngineActionDefinition>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum McpServerTrust {
    Trusted,
    #[default]
    Untrusted,
}

impl McpServerTrust {
    fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted_mcp_server",
            Self::Untrusted => "untrusted_mcp_server",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
struct McpResourceAccess {
    pub uri_prefix: String,
    pub permission_level: PermissionLevel,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct McpServerBoundary {
    trust: McpServerTrust,
    resource_access: Vec<McpResourceAccess>,
}

#[derive(Clone, Debug, serde::Deserialize)]
struct ProjectMcpAdapterConfig {
    #[serde(default)]
    servers: Vec<ProjectMcpServerConfig>,
}

#[derive(Clone, Debug, serde::Deserialize)]
struct ProjectMcpServerConfig {
    #[serde(flatten)]
    config: McpServerConfig,
    #[serde(default)]
    trust: McpServerTrust,
    #[serde(default)]
    resource_access: Vec<McpResourceAccess>,
}

impl ProjectToolRegistry {
    pub async fn new(config: ToolRuntimeConfig) -> ToolsResult<Self> {
        let built_in = BuiltInToolRegistry::new(config.clone())?;
        let tool_engine = ToolEngine::new(
            built_in.file_engine.project_root(),
            config.session_root.clone(),
            config.artifacts.clone(),
            config.dynamic_tools.clone(),
        )?;
        let built_in_tools = built_in.list_tools();
        let dynamic_factory_tools = tool_engine.factory_tool_definitions();
        let plugin_tools = load_plugin_manifests(built_in.file_engine.project_root())?;
        let plugin_tool_definitions = plugin_tools
            .values()
            .map(|tool| tool.definition.clone())
            .collect::<Vec<_>>();
        let mcp_servers = load_mcp_servers(built_in.file_engine.project_root()).await?;
        let mcp_tool_definitions = mcp_servers
            .values()
            .flat_map(|server| server.tools.values().cloned())
            .collect::<Vec<_>>();
        let generated_tool_definitions = tool_engine.list_generated_tools().await;
        let available_tools = unique_tool_definitions(vec![
            select_tool_definitions(&built_in_tools, FILE_TOOL_NAMES),
            select_tool_definitions(&built_in_tools, COMMAND_TOOL_NAMES),
            select_tool_definitions(&built_in_tools, DOCUMENT_TOOL_NAMES),
            select_tool_definitions(&built_in_tools, SEARCH_TOOL_NAMES),
            dynamic_factory_tools.clone(),
            plugin_tool_definitions.clone(),
            mcp_tool_definitions.clone(),
            generated_tool_definitions.clone(),
        ]);

        let mut manager = EngineManager::new();
        manager.register_engine(FileWorkEngine::new(built_in.clone()));
        manager.register_engine(CodeWorkEngine);
        manager.register_engine(DataWorkEngine::new());
        manager.register_engine(SearchWorkEngine::new(built_in.clone()));
        manager.register_engine(CommandWorkEngine::new(built_in.clone()));
        manager.register_engine(DocumentWorkEngine::new(built_in.clone()));
        manager.register_engine(ToolWorkEngine::new(
            tool_engine,
            dynamic_factory_tools,
            generated_tool_definitions,
            built_in_tools,
            mcp_tool_definitions,
            available_tools,
        ));
        manager.register_engine(PluginMcpWorkEngine::new(
            plugin_tools,
            mcp_servers,
            built_in.file_engine.project_root().to_path_buf(),
        ));
        Ok(Self { manager, built_in })
    }

    pub async fn execute_named(&self, name: &str, arguments: Value) -> EngineResult {
        if name.is_empty() {
            return EngineResult::fail(
                "tool name is empty - the model response may be malformed. \
                 This usually means the model provider did not include the function name in its tool call response."
            );
        }
        self.execute_project_call(
            self.default_context(),
            EngineCall {
                id: opend_protocol::ToolCallId::new(),
                name: name.to_owned(),
                arguments,
            },
            None,
        )
        .await
    }

    pub fn engine_load_report(&self) -> EngineLoadReport {
        self.manager.load_report()
    }

    pub fn preview_mutation_request(
        &self,
        request: &MutationApplyRequest,
    ) -> Result<opend_protocol::MutationPreview, String> {
        self.built_in.preview_mutation_request(request)
    }

    pub fn apply_mutation_request(
        &self,
        request: &MutationApplyRequest,
    ) -> Result<opend_protocol::MutationApplyResult, String> {
        self.built_in.apply_mutation_request(request)
    }

    pub fn read_workspace_file(
        &self,
        path_arg: &str,
    ) -> Result<opend_file_engine::WorkspaceFileContent, String> {
        self.built_in.read_workspace_file(path_arg)
    }

    pub fn list_workspace_files(
        &self,
        path_arg: Option<&str>,
    ) -> Result<Vec<opend_file_engine::WorkspaceFileEntry>, String> {
        self.built_in.list_workspace_files(path_arg)
    }

    pub fn search_workspace_entries(
        &self,
        query: &str,
    ) -> Result<Vec<opend_file_engine::WorkspaceFileEntry>, String> {
        self.built_in.search_workspace_entries(query)
    }

    fn default_context(&self) -> EngineContext {
        EngineContext {
            session_id: opend_protocol::SessionId::from("project-tool-registry"),
            project_root: self
                .built_in
                .file_engine
                .project_root()
                .display()
                .to_string(),
        }
    }

    async fn execute_project_call(
        &self,
        ctx: EngineContext,
        call: EngineCall,
        cancellation: Option<CancellationToken>,
    ) -> EngineResult {
        if is_dynamic_factory_tool_name(&call.name)
            && self.manager.registry().owner_of(&call.name).is_none()
            && !self
                .built_in
                .config
                .dynamic_tools
                .enable_dynamic_tool_creation
        {
            return EngineResult::fail("dynamic tool creation is disabled by settings");
        }

        let route_ctx = ctx.clone();
        let tool_name = call.name.clone();
        match cancellation {
            Some(cancellation) => {
                let result = self
                    .manager
                    .execute_cancellable(ctx, call, cancellation)
                    .await;
                self.apply_data_routing(route_ctx, &tool_name, result).await
            }
            None => {
                let result = self.manager.execute(ctx, call).await;
                self.apply_data_routing(route_ctx, &tool_name, result).await
            }
        }
    }

    async fn apply_data_routing(
        &self,
        ctx: EngineContext,
        tool_name: &str,
        result: EngineResult,
    ) -> EngineResult {
        let Some(decision) = DataRoutingPolicy::decide(tool_name, &result) else {
            return result;
        };
        let request = DataRefineRequest {
            input: decision.input,
            options: decision.options,
        };
        let arguments = match serde_json::to_value(&request) {
            Ok(value) => value,
            Err(error) => {
                return attach_data_refine_error(
                    result,
                    format!("failed to encode data input: {error}"),
                );
            }
        };
        let refined = self
            .manager
            .execute_internal_action(ctx, "data.refine", arguments)
            .await;
        if refined.is_failure() {
            return attach_data_refine_error(
                result,
                refined
                    .error_message()
                    .unwrap_or("data refinement failed")
                    .to_owned(),
            );
        }
        attach_data_packet(result, refined, decision.replace_output)
    }
}

#[async_trait]
impl EngineRuntime for ProjectToolRegistry {
    fn list_tools(&self) -> Vec<EngineActionDefinition> {
        self.manager.list_tools()
    }

    fn engine_descriptors(&self) -> Vec<EngineDescriptor> {
        self.manager.engine_descriptors()
    }

    fn registered_tools(&self) -> Vec<RegisteredTool> {
        self.manager.registered_tools()
    }

    fn list_internal_actions(&self) -> Vec<String> {
        self.manager.list_internal_actions()
    }

    async fn execute(&self, ctx: EngineContext, call: EngineCall) -> EngineResult {
        self.execute_project_call(ctx, call, None).await
    }

    async fn execute_internal_action(
        &self,
        ctx: EngineContext,
        action_name: &str,
        arguments: Value,
    ) -> EngineResult {
        self.manager
            .execute_internal_action(ctx, action_name, arguments)
            .await
    }

    async fn execute_cancellable(
        &self,
        ctx: EngineContext,
        call: EngineCall,
        cancellation: CancellationToken,
    ) -> EngineResult {
        self.execute_project_call(ctx, call, Some(cancellation))
            .await
    }
}

const FILE_TOOL_NAMES: &[&str] = &[
    "read_file",
    "list_directory",
    "project_graph",
    "find_files",
    "search_files",
    "symbol_search",
    "code_index",
    "show_diff",
    "preview_mutation",
    "apply_mutation",
    "write_file",
    "append_file",
    "artifact_append",
    "write_file_from_ref",
    "register_file_artifact",
    "edit_file",
    "apply_patch",
];

const COMMAND_TOOL_NAMES: &[&str] = &["run_command"];
const DOCUMENT_TOOL_NAMES: &[&str] = &["read_document"];
const SEARCH_TOOL_NAMES: &[&str] = &[
    "web_research",
    "web_source_open",
    "web_provider_status",
    "search_research",
    "search_open_source",
    "search_browser_open_source",
    "search_local_index",
    "search_provider_status",
    "search_extract_structured",
    "search_crawl_site",
    "web_search",
    "web_open_page",
    "web_open_page_browser",
    "web_extract_links",
    "web_explore",
    "web_extract_api_spec",
];

#[derive(Clone, Debug)]
struct FileWorkEngine {
    built_in: BuiltInToolRegistry,
    definitions: Vec<EngineActionDefinition>,
}

impl FileWorkEngine {
    fn new(built_in: BuiltInToolRegistry) -> Self {
        let definitions = select_tool_definitions(&built_in.list_tools(), FILE_TOOL_NAMES);
        Self {
            built_in,
            definitions,
        }
    }
}

#[async_trait]
impl WorkEngine for FileWorkEngine {
    fn descriptor(&self) -> EngineDescriptor {
        engine_descriptor(
            "file",
            EngineKind::File,
            "File Engine",
            vec![
                "file.read",
                "file.list",
                "file.search",
                "file.diff",
                "file.mutate",
            ],
            vec![PermissionLevel::Read, PermissionLevel::Write],
            vec![EngineSideEffect::Read, EngineSideEffect::Write],
        )
    }

    fn tool_definitions(&self) -> Vec<EngineActionDefinition> {
        self.definitions.clone()
    }

    async fn execute(&self, ctx: EngineContext, call: EngineCall) -> EngineResult {
        let result = match call.name.as_str() {
            "read_file" => self.built_in.read_file(&call.arguments),
            "list_directory" => self.built_in.list_directory(&call.arguments),
            "project_graph" => self.built_in.project_graph(&call.arguments),
            "find_files" => self.built_in.find_files(&call.arguments),
            "search_files" => self.built_in.search_files(&call.arguments),
            "symbol_search" => self.built_in.symbol_search(&call.arguments, None),
            "code_index" => self.built_in.code_index(&call.arguments, None),
            "show_diff" => self.built_in.show_diff(&call.arguments),
            "preview_mutation" => self.built_in.preview_mutation_tool(&call.arguments),
            "apply_mutation" => self.built_in.apply_mutation_tool(&call.arguments),
            "write_file" => self.built_in.write_file(&call.arguments),
            "append_file" => self.built_in.append_file(&call.arguments),
            "artifact_append" => self
                .built_in
                .artifact_append(&ctx.session_id, &call.arguments),
            "write_file_from_ref" => self
                .built_in
                .write_file_from_ref(&ctx.session_id, &call.arguments),
            "register_file_artifact" => self
                .built_in
                .register_file_artifact(&ctx.session_id, &call.arguments),
            "edit_file" => self.built_in.edit_file(&call.arguments),
            "apply_patch" => self.built_in.apply_patch(&call.arguments),
            _ => fail_with_kind("tool_not_found", format!("Tool not found: {}", call.name)),
        };
        classify_tool_result(result)
    }

    async fn execute_cancellable(
        &self,
        ctx: EngineContext,
        call: EngineCall,
        cancellation: CancellationToken,
    ) -> EngineResult {
        let result = match call.name.as_str() {
            "symbol_search" => self
                .built_in
                .symbol_search(&call.arguments, Some(&cancellation)),
            "code_index" => self
                .built_in
                .code_index(&call.arguments, Some(&cancellation)),
            _ => return self.execute(ctx, call).await,
        };
        classify_tool_result(result)
    }
}

#[derive(Clone, Debug)]
struct CodeWorkEngine;

#[async_trait]
impl WorkEngine for CodeWorkEngine {
    fn descriptor(&self) -> EngineDescriptor {
        engine_descriptor(
            "code",
            EngineKind::Code,
            "Code Engine",
            vec!["code.stage", "code.plan", "code.verify"],
            vec![PermissionLevel::Read],
            vec![EngineSideEffect::Read],
        )
    }

    fn tool_definitions(&self) -> Vec<EngineActionDefinition> {
        Vec::new()
    }

    async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
        EngineResult::fail(format!(
            "code engine does not expose direct tool execution: {}",
            call.name
        ))
    }
}

#[derive(Clone, Debug)]
struct DataWorkEngine {
    engine: DataEngine,
}

impl DataWorkEngine {
    fn new() -> Self {
        Self {
            engine: DataEngine::new(),
        }
    }
}

#[async_trait]
impl WorkEngine for DataWorkEngine {
    fn descriptor(&self) -> EngineDescriptor {
        engine_descriptor(
            "data",
            EngineKind::Data,
            "Data Engine",
            vec!["data.refine", "data.markdown", "data.evidence"],
            vec![PermissionLevel::Read],
            vec![EngineSideEffect::Read],
        )
    }

    fn tool_definitions(&self) -> Vec<EngineActionDefinition> {
        Vec::new()
    }

    fn internal_action_names(&self) -> Vec<String> {
        vec!["data.refine".to_owned()]
    }

    async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
        fail_with_kind(
            "tool_not_found",
            format!(
                "data engine does not expose public tool execution: {}",
                call.name
            ),
        )
    }

    async fn execute_internal_action(
        &self,
        _ctx: EngineContext,
        action_name: &str,
        arguments: Value,
    ) -> EngineResult {
        if action_name != "data.refine" {
            return fail_with_kind(
                "internal_action_not_found",
                format!("internal action not found: {action_name}"),
            );
        }
        let request = match serde_json::from_value::<DataRefineRequest>(arguments) {
            Ok(request) => request,
            Err(error) => {
                return fail_with_kind(
                    "invalid_input",
                    format!("invalid data refinement request: {error}"),
                )
            }
        };
        let packet = self.engine.refine_request(request);
        let metadata = json!({
            "tool": "data.refine",
            "data_packet": packet,
        });
        EngineResult::ok(
            metadata["data_packet"]["markdown"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        )
        .with_data(metadata)
    }
}

#[derive(Clone, Debug)]
struct SearchWorkEngine {
    built_in: BuiltInToolRegistry,
    definitions: Vec<EngineActionDefinition>,
}

impl SearchWorkEngine {
    fn new(built_in: BuiltInToolRegistry) -> Self {
        let definitions = select_tool_definitions(&built_in.list_tools(), SEARCH_TOOL_NAMES);
        Self {
            built_in,
            definitions,
        }
    }
}

#[async_trait]
impl WorkEngine for SearchWorkEngine {
    fn descriptor(&self) -> EngineDescriptor {
        engine_descriptor(
            "search",
            EngineKind::Search,
            "Search Engine",
            vec![
                "search.web",
                "search.fetch",
                "search.extract",
                "search.local",
            ],
            vec![PermissionLevel::Read],
            vec![EngineSideEffect::Read, EngineSideEffect::Network],
        )
    }

    fn tool_definitions(&self) -> Vec<EngineActionDefinition> {
        self.definitions.clone()
    }

    async fn execute(&self, ctx: EngineContext, call: EngineCall) -> EngineResult {
        let result = match call.name.as_str() {
            "web_research" => {
                web::execute_web_research(&self.built_in.config.web, &call.arguments).await
            }
            "web_source_open" => {
                web::execute_web_source_open(&self.built_in.config.web, &call.arguments).await
            }
            "web_provider_status" => {
                web::execute_web_provider_status(&self.built_in.config.web, &call.arguments).await
            }
            "search_research" => {
                web::execute_search_research(&self.built_in.config.web, &call.arguments).await
            }
            "search_open_source" => {
                web::execute_search_open_source(&self.built_in.config.web, &call.arguments).await
            }
            "search_browser_open_source" => {
                web::execute_search_browser_open_source(&self.built_in.config.web, &call.arguments)
                    .await
            }
            "search_local_index" => self
                .built_in
                .search_local_index(&call.arguments, &ctx.session_id),
            "search_provider_status" => {
                web::execute_search_provider_status(&self.built_in.config.web, &call.arguments)
                    .await
            }
            "search_extract_structured" => {
                web::execute_search_extract_structured(&self.built_in.config.web, &call.arguments)
                    .await
            }
            "search_crawl_site" => {
                web::execute_search_crawl_site(&self.built_in.config.web, &call.arguments).await
            }
            "web_search" => {
                web::execute_web_search(&self.built_in.config.web, &call.arguments).await
            }
            "web_open_page" => {
                web::execute_web_open_page(&self.built_in.config.web, &call.arguments).await
            }
            "web_open_page_browser" => {
                web::execute_web_open_page_browser(&self.built_in.config.web, &call.arguments).await
            }
            "web_extract_links" => {
                web::execute_web_extract_links(&self.built_in.config.web, &call.arguments).await
            }
            "web_explore" => {
                web::execute_web_explore(&self.built_in.config.web, &call.arguments).await
            }
            "web_extract_api_spec" => {
                web::execute_web_extract_api_spec(&self.built_in.config.web, &call.arguments).await
            }
            _ => fail_with_kind("tool_not_found", format!("Tool not found: {}", call.name)),
        };
        classify_tool_result(result)
    }
}

#[derive(Clone, Debug)]
struct CommandWorkEngine {
    built_in: BuiltInToolRegistry,
    definitions: Vec<EngineActionDefinition>,
}

impl CommandWorkEngine {
    fn new(built_in: BuiltInToolRegistry) -> Self {
        let definitions = select_tool_definitions(&built_in.list_tools(), COMMAND_TOOL_NAMES);
        Self {
            built_in,
            definitions,
        }
    }
}

#[async_trait]
impl WorkEngine for CommandWorkEngine {
    fn descriptor(&self) -> EngineDescriptor {
        engine_descriptor(
            "command",
            EngineKind::Command,
            "Command Engine",
            vec!["command.execute"],
            vec![PermissionLevel::Execute],
            vec![
                EngineSideEffect::Read,
                EngineSideEffect::Write,
                EngineSideEffect::Execute,
            ],
        )
    }

    fn tool_definitions(&self) -> Vec<EngineActionDefinition> {
        self.definitions.clone()
    }

    async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
        if call.name != "run_command" {
            return fail_with_kind("tool_not_found", format!("Tool not found: {}", call.name));
        }
        classify_tool_result(self.built_in.run_command(&call.arguments, None).await)
    }

    async fn execute_cancellable(
        &self,
        _ctx: EngineContext,
        call: EngineCall,
        cancellation: CancellationToken,
    ) -> EngineResult {
        if call.name != "run_command" {
            return fail_with_kind("tool_not_found", format!("Tool not found: {}", call.name));
        }
        classify_tool_result(
            self.built_in
                .run_command(&call.arguments, Some(cancellation))
                .await,
        )
    }
}

#[derive(Clone, Debug)]
struct DocumentWorkEngine {
    built_in: BuiltInToolRegistry,
    definitions: Vec<EngineActionDefinition>,
}

impl DocumentWorkEngine {
    fn new(built_in: BuiltInToolRegistry) -> Self {
        let definitions = select_tool_definitions(&built_in.list_tools(), DOCUMENT_TOOL_NAMES);
        Self {
            built_in,
            definitions,
        }
    }
}

#[async_trait]
impl WorkEngine for DocumentWorkEngine {
    fn descriptor(&self) -> EngineDescriptor {
        engine_descriptor(
            "document",
            EngineKind::Document,
            "Document Engine",
            vec!["document.read"],
            vec![PermissionLevel::Read],
            vec![EngineSideEffect::Read],
        )
    }

    fn tool_definitions(&self) -> Vec<EngineActionDefinition> {
        self.definitions.clone()
    }

    async fn execute(&self, ctx: EngineContext, call: EngineCall) -> EngineResult {
        if call.name != "read_document" {
            return fail_with_kind("tool_not_found", format!("Tool not found: {}", call.name));
        }
        classify_tool_result(
            self.built_in
                .document_tool
                .execute_for_session(
                    &call.arguments,
                    self.built_in.file_engine.project_root(),
                    &ctx.session_id,
                )
                .await,
        )
    }
}

#[derive(Clone, Debug)]
struct ToolWorkEngine {
    tool_engine: ToolEngine,
    definitions: Vec<EngineActionDefinition>,
    built_in_tools: Vec<EngineActionDefinition>,
    mcp_tools: Vec<EngineActionDefinition>,
    available_tools: Vec<EngineActionDefinition>,
}

impl ToolWorkEngine {
    fn new(
        tool_engine: ToolEngine,
        dynamic_factory_tools: Vec<EngineActionDefinition>,
        generated_tool_definitions: Vec<EngineActionDefinition>,
        built_in_tools: Vec<EngineActionDefinition>,
        mcp_tools: Vec<EngineActionDefinition>,
        available_tools: Vec<EngineActionDefinition>,
    ) -> Self {
        let definitions = [dynamic_factory_tools, generated_tool_definitions].concat();
        Self {
            tool_engine,
            definitions,
            built_in_tools,
            mcp_tools,
            available_tools,
        }
    }

    fn factory_execution_input(&self, ctx: &EngineContext) -> ToolFactoryExecutionInput {
        ToolFactoryExecutionInput {
            built_in_tools: self.built_in_tools.clone(),
            mcp_tools: self.mcp_tools.clone(),
            available_tools: self.available_tools.clone(),
            invocation_context: ctx.clone(),
        }
    }
}

#[async_trait]
impl WorkEngine for ToolWorkEngine {
    fn descriptor(&self) -> EngineDescriptor {
        engine_descriptor(
            "tool",
            EngineKind::Tool,
            "Tool Engine",
            vec!["tool.dynamic_factory", "tool.generated"],
            vec![PermissionLevel::Read, PermissionLevel::Execute],
            vec![EngineSideEffect::Read, EngineSideEffect::Execute],
        )
    }

    fn tool_definitions(&self) -> Vec<EngineActionDefinition> {
        self.definitions.clone()
    }

    async fn execute(&self, ctx: EngineContext, call: EngineCall) -> EngineResult {
        if is_dynamic_factory_tool_name(&call.name) {
            if !self.tool_engine.dynamic_creation_enabled() {
                return EngineResult::fail("dynamic tool creation is disabled by settings");
            }
            return self
                .tool_engine
                .execute_factory_tool(
                    &call.name,
                    call.arguments,
                    self.factory_execution_input(&ctx),
                )
                .await;
        }
        if let Some(result) = self
            .tool_engine
            .invoke_generated_tool(&call.name, ctx, call.arguments)
            .await
        {
            return result;
        }
        EngineResult::fail(format!("Tool not found: {}", call.name))
    }
}

#[derive(Clone, Debug)]
struct PluginMcpWorkEngine {
    plugin_tools: BTreeMap<String, LoadedPluginTool>,
    mcp_servers: BTreeMap<String, LoadedMcpServer>,
    root: PathBuf,
    definitions: Vec<EngineActionDefinition>,
}

impl PluginMcpWorkEngine {
    fn new(
        plugin_tools: BTreeMap<String, LoadedPluginTool>,
        mcp_servers: BTreeMap<String, LoadedMcpServer>,
        root: PathBuf,
    ) -> Self {
        let definitions = [
            plugin_tools
                .values()
                .map(|tool| tool.definition.clone())
                .collect::<Vec<_>>(),
            mcp_servers
                .values()
                .flat_map(|server| server.tools.values().cloned())
                .collect::<Vec<_>>(),
        ]
        .concat();
        Self {
            plugin_tools,
            mcp_servers,
            root,
            definitions,
        }
    }
}

#[async_trait]
impl WorkEngine for PluginMcpWorkEngine {
    fn descriptor(&self) -> EngineDescriptor {
        engine_descriptor(
            "plugin_mcp",
            EngineKind::PluginMcp,
            "Plugin/MCP Engine",
            vec!["plugin.tool", "mcp.tool"],
            vec![PermissionLevel::Read, PermissionLevel::Execute],
            vec![EngineSideEffect::Read, EngineSideEffect::Execute],
        )
    }

    fn tool_definitions(&self) -> Vec<EngineActionDefinition> {
        self.definitions.clone()
    }

    async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
        if let Some(tool) = self.plugin_tools.get(&call.name) {
            return EngineResult::fail(format!(
                "plugin tool execution is not enabled yet: {} from {}",
                tool.definition.name, tool.plugin_id
            ));
        }
        if let Some((server_name, tool_name)) = parse_mcp_tool_name(&call.name) {
            let Some(server) = self.mcp_servers.get(server_name) else {
                return EngineResult::fail(format!("MCP server not loaded: {server_name}"));
            };
            return call_mcp_tool(
                &server.config,
                &server.boundary,
                tool_name,
                call.arguments,
                &self.root,
            )
            .await;
        }
        EngineResult::fail(format!("Tool not found: {}", call.name))
    }
}

fn engine_descriptor(
    id: &str,
    kind: EngineKind,
    display_name: &str,
    capabilities: Vec<&str>,
    permission_profile: Vec<PermissionLevel>,
    side_effects: Vec<EngineSideEffect>,
) -> EngineDescriptor {
    EngineDescriptor {
        id: EngineId::from(id),
        kind,
        display_name: display_name.to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        capabilities: capabilities.into_iter().map(ToOwned::to_owned).collect(),
        permission_profile,
        side_effects,
        health: EngineHealth::Healthy,
    }
}

fn external_tool_side_effects(permission_level: &PermissionLevel) -> Vec<EngineActionSideEffect> {
    match permission_level {
        PermissionLevel::Read => vec![EngineActionSideEffect::Read],
        PermissionLevel::Write => vec![EngineActionSideEffect::Write],
        PermissionLevel::Execute => vec![EngineActionSideEffect::Execute],
    }
}

fn select_tool_definitions(
    source: &[EngineActionDefinition],
    names: &[&str],
) -> Vec<EngineActionDefinition> {
    names
        .iter()
        .filter_map(|name| source.iter().find(|definition| definition.name == *name))
        .cloned()
        .collect()
}

fn unique_tool_definitions(
    groups: Vec<Vec<EngineActionDefinition>>,
) -> Vec<EngineActionDefinition> {
    let mut tools = BTreeMap::new();
    for definition in groups.into_iter().flatten() {
        tools.entry(definition.name.clone()).or_insert(definition);
    }
    tools.into_values().collect()
}

#[derive(Clone, Debug)]
pub struct BuiltInToolRegistry {
    file_engine: FileEngine,
    config: ToolRuntimeConfig,
    definitions: BTreeMap<String, EngineActionDefinition>,
    document_tool: DocumentTool,
    local_search_cache: Arc<Mutex<LocalSearchCache>>,
}

#[derive(Debug, Default)]
struct LocalSearchCache {
    entries: BTreeMap<String, LocalSearchCacheEntry>,
}

#[derive(Debug, Default)]
struct LocalSearchCacheEntry {
    index: LocalSearchIndex,
    source_ids: BTreeSet<String>,
}

#[derive(Clone, Debug, Default)]
struct LocalSearchCacheStats {
    inserted: usize,
    updated: usize,
    unchanged: usize,
    removed: usize,
}

impl BuiltInToolRegistry {
    pub fn new(config: ToolRuntimeConfig) -> ToolsResult<Self> {
        let mut file_config = FileEngineConfig::new(&config.project_root);
        file_config.max_file_size = config.max_file_size;
        file_config.max_output_lines = config.max_output_lines;
        file_config.session_root = config.session_root.clone();
        file_config.artifacts = config.artifacts.clone();
        let file_engine = FileEngine::new(file_config)?;
        let definitions = static_tool_definitions()
            .into_iter()
            .filter(|definition| built_in_tool_enabled(&config, &definition.name))
            .map(|definition| runtime_search_tool_definition(&config, definition))
            .map(|definition| (definition.name.clone(), definition))
            .collect();

        let mut document_config = config.document.clone();
        if document_config.session_root.is_none() {
            document_config.session_root = config.session_root.clone();
        }
        let document_tool = DocumentTool::with_artifacts(document_config, config.artifacts.clone());

        Ok(Self {
            file_engine,
            config,
            definitions,
            document_tool,
            local_search_cache: Arc::new(Mutex::new(LocalSearchCache::default())),
        })
    }

    pub async fn execute_named(&self, name: &str, arguments: Value) -> EngineResult {
        self.execute_named_with_cancellation(name, arguments, None)
            .await
    }

    async fn execute_named_cancellable(
        &self,
        name: &str,
        arguments: Value,
        cancellation: CancellationToken,
    ) -> EngineResult {
        self.execute_named_with_cancellation(name, arguments, Some(cancellation))
            .await
    }

    async fn execute_named_with_cancellation(
        &self,
        name: &str,
        arguments: Value,
        cancellation: Option<CancellationToken>,
    ) -> EngineResult {
        if !built_in_tool_enabled(&self.config, name) && is_core_tool_name(name) {
            return fail_with_kind(
                "tool_disabled",
                format!("built-in tool is disabled: {name}"),
            );
        }
        let result = match name {
            "read_file" => self.read_file(&arguments),
            "list_directory" => self.list_directory(&arguments),
            "project_graph" => self.project_graph(&arguments),
            "find_files" => self.find_files(&arguments),
            "search_files" => self.search_files(&arguments),
            "symbol_search" => self.symbol_search(&arguments, cancellation.as_ref()),
            "code_index" => self.code_index(&arguments, cancellation.as_ref()),
            "show_diff" => self.show_diff(&arguments),
            "preview_mutation" => self.preview_mutation_tool(&arguments),
            "apply_mutation" => self.apply_mutation_tool(&arguments),
            "write_file" => self.write_file(&arguments),
            "append_file" => self.append_file(&arguments),
            "artifact_append" => self.artifact_append(
                &opend_protocol::SessionId::from("project-tool-registry"),
                &arguments,
            ),
            "write_file_from_ref" => self.write_file_from_ref(
                &opend_protocol::SessionId::from("project-tool-registry"),
                &arguments,
            ),
            "register_file_artifact" => self.register_file_artifact(
                &opend_protocol::SessionId::from("project-tool-registry"),
                &arguments,
            ),
            "edit_file" => self.edit_file(&arguments),
            "apply_patch" => self.apply_patch(&arguments),
            "run_command" => self.run_command(&arguments, cancellation).await,
            "read_document" => {
                self.document_tool
                    .execute_for_session(
                        &arguments,
                        self.file_engine.project_root(),
                        &opend_protocol::SessionId::from("project-tool-registry"),
                    )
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
            "search_browser_open_source" => {
                web::execute_search_browser_open_source(&self.config.web, &arguments).await
            }
            "search_local_index" => {
                let session_id = opend_protocol::SessionId::from("project-tool-registry");
                self.search_local_index(&arguments, &session_id)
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
            "web_open_page_browser" => {
                web::execute_web_open_page_browser(&self.config.web, &arguments).await
            }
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

    fn search_local_index(
        &self,
        arguments: &Value,
        session_id: &opend_protocol::SessionId,
    ) -> EngineResult {
        let Some(query) = optional_str(arguments, "query").map(str::trim) else {
            return fail_with_kind("invalid_arguments", "query is required");
        };
        if query.is_empty() {
            return fail_with_kind("invalid_arguments", "query cannot be empty");
        }

        let mut roots = match optional_string_list(arguments, "roots") {
            Ok(Some(items)) if !items.is_empty() => items,
            Ok(_) => vec![".".to_owned()],
            Err(error) => return fail_with_kind("invalid_arguments", error),
        };
        let docs_roots = match optional_string_list(arguments, "docs_roots") {
            Ok(Some(items)) => items,
            Ok(None) => self.configured_local_search_docs_roots(),
            Err(error) => return fail_with_kind("invalid_arguments", error),
        };
        if optional_bool(arguments, "include_docs_roots").unwrap_or(true) {
            for root in &docs_roots {
                if !roots.iter().any(|existing| existing == root) {
                    roots.push(root.clone());
                }
            }
        }
        let include_patterns = match optional_string_list(arguments, "include") {
            Ok(Some(items)) => items,
            Ok(None) => Vec::new(),
            Err(error) => return fail_with_kind("invalid_arguments", error),
        };
        let artifact_uris = match optional_string_list(arguments, "artifact_uris") {
            Ok(Some(items)) => items,
            Ok(None) => Vec::new(),
            Err(error) => return fail_with_kind("invalid_arguments", error),
        };
        let include_artifacts = optional_bool(arguments, "include_artifacts").unwrap_or(true);
        let max_results = optional_usize(arguments, "max_results")
            .unwrap_or(DEFAULT_LOCAL_INDEX_MAX_RESULTS)
            .clamp(1, DEFAULT_LOCAL_INDEX_MAX_RESULTS);
        let max_files = optional_usize(arguments, "max_files")
            .unwrap_or(DEFAULT_LOCAL_INDEX_MAX_FILES)
            .clamp(1, HARD_LOCAL_INDEX_MAX_FILES);
        let max_artifacts = optional_usize(arguments, "max_artifacts")
            .unwrap_or(DEFAULT_LOCAL_INDEX_MAX_ARTIFACTS)
            .clamp(1, HARD_LOCAL_INDEX_MAX_ARTIFACTS);
        let hard_max_bytes = HARD_LOCAL_INDEX_MAX_BYTES_PER_FILE.min(self.config.max_file_size);
        let max_bytes_per_file = optional_u64(arguments, "max_bytes_per_file")
            .unwrap_or(DEFAULT_LOCAL_INDEX_MAX_BYTES_PER_FILE)
            .clamp(1, hard_max_bytes.max(1));

        let cache_key = local_search_cache_key(
            &roots,
            &docs_roots,
            &include_patterns,
            include_artifacts,
            &artifact_uris,
            max_bytes_per_file,
        );
        let mut cache = self
            .local_search_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cache_entry = cache.entries.entry(cache_key.clone()).or_default();
        let mut seen_source_ids = BTreeSet::new();
        let mut cache_stats = LocalSearchCacheStats::default();
        let mut visited_dirs = BTreeSet::new();
        let mut stack = roots.iter().rev().cloned().collect::<Vec<_>>();
        let mut scanned_dirs = 0usize;
        let mut scanned_files = 0usize;
        let mut indexed_workspace_files = 0usize;
        let mut skipped_files = 0usize;
        let mut skipped_roots = Vec::new();
        let mut hit_file_limit = false;
        let mut indexed_artifacts = 0usize;
        let mut skipped_artifacts = 0usize;
        let mut artifact_errors = Vec::new();

        while let Some(root) = stack.pop() {
            if !visited_dirs.insert(root.clone()) {
                continue;
            }
            let entries = match self.file_engine.list_workspace_files(Some(&root)) {
                Ok(entries) => entries,
                Err(error) if error.contains("path safety check failed") => {
                    return fail_with_kind("path_safety", error);
                }
                Err(error) if error.contains("path is not a directory") => {
                    if scanned_files >= max_files {
                        hit_file_limit = true;
                        break;
                    }
                    scanned_files += 1;
                    let source_pack = self.local_search_source_pack_for_path(&root);
                    if let Some(registration) = self.index_local_workspace_file(
                        &mut cache_entry.index,
                        &root,
                        &include_patterns,
                        max_bytes_per_file,
                        source_pack,
                    ) {
                        indexed_workspace_files += 1;
                        record_local_index_registration(
                            registration,
                            &mut seen_source_ids,
                            &mut cache_stats,
                        );
                    } else {
                        skipped_files += 1;
                    }
                    continue;
                }
                Err(error) => {
                    skipped_roots.push(json!({"root": root, "error": error}));
                    continue;
                }
            };
            scanned_dirs += 1;

            for entry in entries {
                if entry.directory {
                    stack.push(entry.path);
                    continue;
                }
                if scanned_files >= max_files {
                    hit_file_limit = true;
                    break;
                }
                scanned_files += 1;
                let source_pack = self.local_search_source_pack_for_path(&entry.path);
                if let Some(registration) = self.index_local_workspace_file(
                    &mut cache_entry.index,
                    &entry.path,
                    &include_patterns,
                    max_bytes_per_file,
                    source_pack,
                ) {
                    indexed_workspace_files += 1;
                    record_local_index_registration(
                        registration,
                        &mut seen_source_ids,
                        &mut cache_stats,
                    );
                } else {
                    skipped_files += 1;
                }
            }
            if hit_file_limit {
                break;
            }
        }

        if include_artifacts || !artifact_uris.is_empty() {
            if self.config.session_root.is_some() {
                match self.file_engine.list_session_artifacts(session_id) {
                    Ok(mut artifacts) => {
                        if !artifact_uris.is_empty() {
                            let requested = artifact_uris.iter().cloned().collect::<BTreeSet<_>>();
                            let available = artifacts
                                .iter()
                                .map(|artifact| artifact.uri.clone())
                                .collect::<BTreeSet<_>>();
                            for missing in requested.difference(&available) {
                                artifact_errors.push(json!({
                                    "artifact_uri": missing,
                                    "error": "artifact not found in session manifest"
                                }));
                            }
                            artifacts.retain(|artifact| requested.contains(&artifact.uri));
                        }
                        for artifact in artifacts.into_iter().take(max_artifacts) {
                            match self.index_local_session_artifact(
                                &mut cache_entry.index,
                                session_id,
                                &artifact,
                                max_bytes_per_file,
                            ) {
                                Ok(Some(registration)) => {
                                    indexed_artifacts += 1;
                                    record_local_index_registration(
                                        registration,
                                        &mut seen_source_ids,
                                        &mut cache_stats,
                                    );
                                }
                                Ok(None) => skipped_artifacts += 1,
                                Err(error) => {
                                    skipped_artifacts += 1;
                                    artifact_errors.push(json!({
                                        "artifact_uri": artifact.uri,
                                        "error": error
                                    }));
                                }
                            }
                        }
                    }
                    Err(error) => artifact_errors.push(json!({"error": error})),
                }
            } else if !artifact_uris.is_empty() {
                artifact_errors.push(json!({"error": "artifact store is not configured"}));
            }
        }

        let stale_source_ids = cache_entry
            .source_ids
            .difference(&seen_source_ids)
            .cloned()
            .collect::<Vec<_>>();
        for source_id in stale_source_ids {
            if cache_entry.index.remove_source(&source_id) {
                cache_stats.removed += 1;
            }
        }
        cache_entry.source_ids = seen_source_ids;

        let indexed_sources = cache_entry.index.source_count();
        let sources = cache_entry
            .index
            .query(LocalIndexQuery::new(query).with_max_results(max_results));
        let facts = sources
            .iter()
            .flat_map(|source| source.evidence.iter().cloned())
            .collect::<Vec<_>>();
        let returned_sources = sources.len();
        let summary = format!(
            "local index returned {returned_sources} sources from {indexed_sources} indexed local sources"
        );

        let mut result = if returned_sources == 0 {
            EngineResult::blocked("local index found no matching local sources for the query")
        } else {
            EngineResult::ok(summary)
        };
        result.data = json!({
            "tool": "search_local_index",
            "task": query,
            "query": query,
            "error_kind": if returned_sources == 0 { Value::String("no_matching_local_sources".to_owned()) } else { Value::Null },
            "sources": sources,
            "facts": facts,
            "telemetry": {
                "roots": roots,
                "docs_roots": docs_roots,
                "source_packs": local_search_source_pack_telemetry(&self.config.local_search_source_packs),
                "include": include_patterns,
                "default_extensions": DEFAULT_LOCAL_INDEX_EXTENSIONS,
                "include_artifacts": include_artifacts,
                "artifact_store_configured": self.config.session_root.is_some(),
                "artifact_uris": artifact_uris,
                "max_results": max_results,
                "max_files": max_files,
                "max_artifacts": max_artifacts,
                "max_bytes_per_file": max_bytes_per_file,
                "scanned_dirs": scanned_dirs,
                "scanned_files": scanned_files,
                "indexed_files": indexed_workspace_files,
                "indexed_sources": indexed_sources,
                "indexed_artifacts": indexed_artifacts,
                "skipped_files": skipped_files,
                "skipped_artifacts": skipped_artifacts,
                "skipped_roots": skipped_roots,
                "artifact_errors": artifact_errors,
                "cache": {
                    "key": cache_key,
                    "inserted": cache_stats.inserted,
                    "updated": cache_stats.updated,
                    "unchanged": cache_stats.unchanged,
                    "removed": cache_stats.removed,
                },
                "hit_file_limit": hit_file_limit,
                "returned_sources": returned_sources,
            }
        });
        result
    }

    fn index_local_workspace_file(
        &self,
        index: &mut LocalSearchIndex,
        path_arg: &str,
        include_patterns: &[String],
        max_bytes_per_file: u64,
        source_pack: Option<&LocalSearchSourcePack>,
    ) -> Option<LocalIndexRegistration> {
        if !local_index_include_matches(path_arg, include_patterns) {
            return None;
        }
        let disk_path = self.file_engine.project_root().join(path_arg);
        if disk_path
            .metadata()
            .map(|metadata| metadata.len() > max_bytes_per_file)
            .unwrap_or(true)
        {
            return None;
        }
        let content = match self.file_engine.read_workspace_file(path_arg) {
            Ok(content) => content,
            Err(_) => return None,
        };
        if content.content.len() as u64 > max_bytes_per_file {
            return None;
        }
        let title = Path::new(&content.path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&content.path)
            .to_owned();
        let mut document = LocalIndexDocument::new(
            format!("local:{}", content.path),
            format!("workspace:{}", content.path),
            content.content,
        )
        .with_title(title)
        .with_source_type(
            source_pack
                .map(|pack| pack.source_type.as_str())
                .unwrap_or("workspace_file"),
        )
        .with_trust(
            source_pack
                .map(|pack| local_search_source_pack_trust(&pack.trust))
                .unwrap_or(SourceTrust::TrustedLocalFile),
        );
        document.content_hash = Some(content.hash);
        Some(index.register_document(document))
    }

    fn configured_local_search_docs_roots(&self) -> Vec<String> {
        let mut roots = self.config.local_search_docs_roots.clone();
        for source_pack in self
            .config
            .local_search_source_packs
            .iter()
            .filter(|source_pack| source_pack.enabled)
        {
            for root in &source_pack.roots {
                if !roots.iter().any(|existing| existing == root) {
                    roots.push(root.clone());
                }
            }
        }
        roots
    }

    fn local_search_source_pack_for_path(&self, path: &str) -> Option<&LocalSearchSourcePack> {
        local_search_source_pack_for_path(path, &self.config.local_search_source_packs)
    }

    fn index_local_session_artifact(
        &self,
        index: &mut LocalSearchIndex,
        session_id: &opend_protocol::SessionId,
        reference: &ArtifactRef,
        max_bytes_per_file: u64,
    ) -> Result<Option<LocalIndexRegistration>, String> {
        if reference.size_bytes > max_bytes_per_file
            || !local_index_artifact_mime_matches(reference)
        {
            return Ok(None);
        }
        let bytes = self
            .file_engine
            .read_session_artifact_bytes(session_id, &reference.uri)?;
        if bytes.len() as u64 > max_bytes_per_file {
            return Ok(None);
        }
        let content = match String::from_utf8(bytes) {
            Ok(content) => content,
            Err(_) => return Ok(None),
        };
        let title = reference
            .origin
            .clone()
            .unwrap_or_else(|| reference.uri.clone());
        let mut document = LocalIndexDocument::new(
            format!("artifact:{}", reference.sha256),
            reference.uri.clone(),
            content,
        )
        .with_title(title)
        .with_source_type("session_artifact")
        .with_trust(local_index_artifact_trust(reference))
        .with_modified_at(reference.created_at.to_rfc3339());
        document.content_hash = Some(reference.sha256.clone());
        Ok(Some(index.register_document(document)))
    }

    fn read_file(&self, arguments: &Value) -> EngineResult {
        self.file_engine.read_file_tool(arguments)
    }

    fn list_directory(&self, arguments: &Value) -> EngineResult {
        self.file_engine.list_directory_tool(arguments)
    }

    fn project_graph(&self, arguments: &Value) -> EngineResult {
        self.file_engine.project_graph_tool(arguments)
    }

    fn find_files(&self, arguments: &Value) -> EngineResult {
        self.file_engine.find_files_tool(arguments)
    }

    fn search_files(&self, arguments: &Value) -> EngineResult {
        self.file_engine.search_files_tool(arguments)
    }

    fn symbol_search(
        &self,
        arguments: &Value,
        cancellation: Option<&CancellationToken>,
    ) -> EngineResult {
        self.file_engine
            .symbol_search_tool_with_cancel(arguments, || {
                cancellation.is_some_and(|token| token.is_cancelled())
            })
    }

    fn code_index(
        &self,
        arguments: &Value,
        cancellation: Option<&CancellationToken>,
    ) -> EngineResult {
        self.file_engine.code_index_tool_with_cancel(arguments, || {
            cancellation.is_some_and(|token| token.is_cancelled())
        })
    }

    fn show_diff(&self, arguments: &Value) -> EngineResult {
        self.file_engine.show_diff_tool(arguments)
    }

    fn write_file(&self, arguments: &Value) -> EngineResult {
        self.file_engine.write_file_tool(arguments)
    }

    fn append_file(&self, arguments: &Value) -> EngineResult {
        self.file_engine.append_file_tool(arguments)
    }

    fn artifact_append(
        &self,
        session_id: &opend_protocol::SessionId,
        arguments: &Value,
    ) -> EngineResult {
        self.file_engine.artifact_append_tool(session_id, arguments)
    }

    fn write_file_from_ref(
        &self,
        session_id: &opend_protocol::SessionId,
        arguments: &Value,
    ) -> EngineResult {
        self.file_engine
            .write_file_from_ref_tool(session_id, arguments)
    }

    fn register_file_artifact(
        &self,
        session_id: &opend_protocol::SessionId,
        arguments: &Value,
    ) -> EngineResult {
        self.file_engine
            .register_file_artifact_tool(session_id, arguments)
    }

    fn edit_file(&self, arguments: &Value) -> EngineResult {
        self.file_engine.edit_file_tool(arguments)
    }

    fn apply_patch(&self, arguments: &Value) -> EngineResult {
        self.file_engine.apply_patch_tool(arguments)
    }

    fn preview_mutation_tool(&self, arguments: &Value) -> EngineResult {
        self.file_engine.preview_mutation_tool(arguments)
    }

    fn apply_mutation_tool(&self, arguments: &Value) -> EngineResult {
        self.file_engine.apply_mutation_tool(arguments)
    }

    async fn run_command(
        &self,
        arguments: &Value,
        cancellation: Option<CancellationToken>,
    ) -> EngineResult {
        let shell = optional_bool(arguments, "shell").unwrap_or(false);
        let timeout_secs = optional_u64(arguments, "timeout")
            .unwrap_or(self.config.default_command_timeout.as_secs());
        let cwd_arg = optional_str(arguments, "cwd");

        let cwd = match self.file_engine.resolve_cwd(cwd_arg) {
            Ok(cwd) => cwd,
            Err(error) => return EngineResult::fail(error),
        };

        let command_display = command_display(arguments);
        for pattern in &self.config.denied_command_patterns {
            if command_display
                .to_ascii_lowercase()
                .contains(&pattern.to_ascii_lowercase())
            {
                return EngineResult::fail(format!("command denied by pattern: {pattern}"));
            }
        }
        #[cfg(windows)]
        if shell {
            if let Some(error) = windows_shell_compatibility_error(&command_display) {
                return EngineResult::fail(error);
            }
        }
        let before_effect_snapshot = self.file_engine.capture_workspace_effect_snapshot(&cwd);

        let mut command = match build_command(arguments, shell) {
            Ok(command) => command,
            Err(error) => return EngineResult::fail(error),
        };
        if let Err(error) = apply_command_env(&mut command, arguments) {
            return EngineResult::fail(error);
        }
        configure_process_group(&mut command);
        command.current_dir(&cwd);
        command.kill_on_drop(true);
        command.stdin(std::process::Stdio::null());
        command.stdout(std::process::Stdio::piped());
        command.stderr(std::process::Stdio::piped());

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => return EngineResult::fail(format!("failed to execute command: {error}")),
        };
        let child_id = child.id();
        let Some(stdout) = child.stdout.take() else {
            return EngineResult::fail("failed to capture command stdout");
        };
        let Some(stderr) = child.stderr.take() else {
            return EngineResult::fail("failed to capture command stderr");
        };
        let output_limit = self.config.max_command_output_bytes;
        let stdout_task = tokio::spawn(read_bounded_command_output(stdout, output_limit));
        let stderr_task = tokio::spawn(read_bounded_command_output(stderr, output_limit));
        let mut wait_task = tokio::spawn(async move { child.wait().await });

        enum CommandWait {
            Status(io::Result<std::process::ExitStatus>),
            Timeout,
            Cancelled,
        }

        let wait = if let Some(cancellation) = cancellation {
            tokio::select! {
                status = &mut wait_task => CommandWait::Status(join_command_status(status)),
                _ = time::sleep(Duration::from_secs(timeout_secs)) => CommandWait::Timeout,
                _ = cancellation.cancelled() => CommandWait::Cancelled,
            }
        } else {
            tokio::select! {
                status = &mut wait_task => CommandWait::Status(join_command_status(status)),
                _ = time::sleep(Duration::from_secs(timeout_secs)) => CommandWait::Timeout,
            }
        };

        let result = match wait {
            CommandWait::Status(Ok(status)) => {
                let collected_output = match collect_command_outputs(stdout_task, stderr_task).await
                {
                    Ok(output) => output,
                    Err(error) => {
                        return EngineResult::fail(format!(
                            "failed to read command output: {error}"
                        ));
                    }
                };
                let stdout = redact_text(&collected_output.stdout.text);
                let stderr = redact_text(&collected_output.stderr.text);
                let exit_code = status.code();
                let command_output = CommandOutput {
                    stdout: stdout.clone(),
                    stderr: stderr.clone(),
                    stdout_ref: None,
                    stderr_ref: None,
                    exit_code,
                    timed_out: false,
                    truncated: collected_output.stdout.truncated
                        || collected_output.stderr.truncated,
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
                let success = status.success();
                let error_hint = if !success && (stdout.contains("?") || stderr.contains("?")) {
                    Some("Hint: This command may require interactive input. Use non-interactive flags (e.g., --yes, -y, --template) or provide answers via stdin.".to_owned())
                } else if !success {
                    Some(command_failure_hint(exit_code, &stdout, &stderr))
                } else {
                    None
                };
                (
                    success,
                    text,
                    error_hint,
                    command_output,
                    Some(collected_output),
                )
            }
            CommandWait::Status(Err(error)) => {
                return EngineResult::fail(format!("failed to execute command: {error}"));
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
                let _ = time::timeout(Duration::from_secs(5), &mut wait_task).await;
                let _ = drain_command_output_tasks(stdout_task, stderr_task).await;
                let stderr = format_process_termination_stderr(kill_status, cleanup);
                let command_output = CommandOutput {
                    stdout: String::new(),
                    stderr: stderr.clone(),
                    stdout_ref: None,
                    stderr_ref: None,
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
                    None,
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
                let _ = time::timeout(Duration::from_secs(5), &mut wait_task).await;
                let _ = drain_command_output_tasks(stdout_task, stderr_task).await;
                let stderr = format_process_termination_stderr(kill_status, cleanup);
                let command_output = CommandOutput {
                    stdout: String::new(),
                    stderr: stderr.clone(),
                    stdout_ref: None,
                    stderr_ref: None,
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
                    None,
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

        let command_output = result.3;
        let command_output_metrics = result.4.as_ref().map(command_output_metrics_json);
        let mut engine_result = if result.0 {
            EngineResult::ok(output.clone())
        } else {
            EngineResult::fail(result.2.clone().unwrap_or_else(|| output.clone())).with_artifact(
                opend_protocol::EngineArtifact::Text {
                    text: output.clone(),
                    label: Some("command_output".to_owned()),
                },
            )
        }
        .with_data(json!({
            "cwd": self.file_engine.display_path(&cwd),
            "shell": shell,
            "command": command_display.clone(),
            "timeout_secs": timeout_secs,
            "file_effect_count": file_changes.len(),
            "output_metrics": command_output_metrics,
        }))
        .with_command(command_output.clone())
        .with_effect(EngineEffect::ExecuteCommand {
            command: command_display,
            exit_code: command_output.exit_code,
            timed_out: command_output.timed_out,
        });
        for change in file_changes {
            engine_result = engine_result.with_file_change(change);
        }
        engine_result
    }
}

pub fn core_built_in_tool_definitions() -> Vec<EngineActionDefinition> {
    static_tool_definitions()
}

#[async_trait]
impl EngineRuntime for BuiltInToolRegistry {
    fn list_tools(&self) -> Vec<EngineActionDefinition> {
        self.definitions.values().cloned().collect()
    }

    async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
        self.execute_named(&call.name, call.arguments).await
    }

    async fn execute_cancellable(
        &self,
        _ctx: EngineContext,
        call: EngineCall,
        cancellation: CancellationToken,
    ) -> EngineResult {
        self.execute_named_cancellable(&call.name, call.arguments, cancellation)
            .await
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
            let permission_level = tool.permission_level.clone();
            let input_schema = if tool.input_schema.is_null() {
                json!({"type": "object"})
            } else {
                tool.input_schema
            };
            tools.insert(
                name.clone(),
                LoadedPluginTool {
                    plugin_id: manifest.id.clone(),
                    definition: EngineActionDefinition::new(
                        name,
                        tool.description,
                        input_schema,
                        permission_level.clone(),
                    )
                    .with_side_effects(external_tool_side_effects(&permission_level))
                    .with_capability_tags(["plugin.call"]),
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
    let config = serde_json::from_str::<ProjectMcpAdapterConfig>(&text).map_err(|source| {
        ToolsError::McpConfig {
            path: path.display().to_string(),
            message: source.to_string(),
        }
    })?;
    for server_config in config.servers {
        let server = server_config.config;
        let boundary = McpServerBoundary {
            trust: server_config.trust,
            resource_access: server_config.resource_access,
        };
        if server.name.trim().is_empty() || server.command.trim().is_empty() {
            return Err(ToolsError::McpConfig {
                path: path.display().to_string(),
                message: "mcp server name and command are required".to_owned(),
            });
        }
        validate_mcp_boundary(&path, &server, &boundary)?;
        if servers.contains_key(&server.name) {
            return Err(ToolsError::McpConfig {
                path: path.display().to_string(),
                message: format!("duplicate mcp server name: {}", server.name),
            });
        }
        match list_mcp_tools(&server, &boundary, root).await {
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
                        boundary,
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
    boundary: &McpServerBoundary,
    root: &Path,
) -> ToolsResult<BTreeMap<String, EngineActionDefinition>> {
    let result = run_mcp_request(server, root, "tools/list", json!({})).await?;
    let mut definitions = BTreeMap::new();
    let Some(items) = result.get("tools").and_then(Value::as_array) else {
        return Ok(definitions);
    };
    for item in items {
        let Some(definition) = mcp_tool_definition(&server.name, boundary, item) else {
            continue;
        };
        definitions.insert(definition.name.clone(), definition);
    }
    Ok(definitions)
}

fn validate_mcp_boundary(
    path: &Path,
    server: &McpServerConfig,
    boundary: &McpServerBoundary,
) -> ToolsResult<()> {
    for access in &boundary.resource_access {
        if access.uri_prefix.trim().is_empty() || access.uri_prefix.contains('\0') {
            return Err(ToolsError::McpConfig {
                path: path.display().to_string(),
                message: format!(
                    "mcp server {} has invalid resource_access uri_prefix",
                    server.name
                ),
            });
        }
    }
    Ok(())
}

fn mcp_tool_definition(
    server_name: &str,
    boundary: &McpServerBoundary,
    item: &Value,
) -> Option<EngineActionDefinition> {
    let raw_name = item.get("name").and_then(Value::as_str)?;
    let permission_level = mcp_tool_permission_level(boundary, item);
    Some(
        EngineActionDefinition::new(
            format!("mcp.{server_name}.{raw_name}"),
            item.get("description")
                .and_then(Value::as_str)
                .unwrap_or("MCP tool")
                .to_owned(),
            item.get("inputSchema")
                .cloned()
                .unwrap_or_else(|| json!({"type": "object"})),
            permission_level.clone(),
        )
        .with_side_effects(mcp_tool_side_effects(boundary, item, &permission_level))
        .with_capability_tags(["plugin.call"]),
    )
}

fn mcp_tool_permission_level(boundary: &McpServerBoundary, item: &Value) -> PermissionLevel {
    let read_only = mcp_annotation(item, "readOnlyHint");
    let destructive = mcp_annotation(item, "destructiveHint");
    let open_world = mcp_annotation(item, "openWorldHint");
    let mapped_read_access = boundary.resource_access.iter().any(|access| {
        matches!(
            access.permission_level,
            PermissionLevel::Read | PermissionLevel::Write
        )
    });
    if read_only
        && !destructive
        && !open_world
        && (boundary.trust == McpServerTrust::Trusted || mapped_read_access)
    {
        PermissionLevel::Read
    } else if destructive && !open_world {
        PermissionLevel::Write
    } else {
        PermissionLevel::Execute
    }
}

fn mcp_tool_side_effects(
    boundary: &McpServerBoundary,
    item: &Value,
    permission_level: &PermissionLevel,
) -> Vec<EngineActionSideEffect> {
    let mut side_effects = external_tool_side_effects(permission_level);
    if mcp_annotation(item, "readOnlyHint") {
        push_engine_action_side_effect(&mut side_effects, EngineActionSideEffect::Read);
    }
    if mcp_annotation(item, "destructiveHint") {
        push_engine_action_side_effect(&mut side_effects, EngineActionSideEffect::Write);
    }
    if mcp_annotation(item, "openWorldHint") {
        push_engine_action_side_effect(&mut side_effects, EngineActionSideEffect::Network);
    }
    for access in &boundary.resource_access {
        push_engine_action_side_effect(
            &mut side_effects,
            match access.permission_level {
                PermissionLevel::Read => EngineActionSideEffect::Read,
                PermissionLevel::Write => EngineActionSideEffect::Write,
                PermissionLevel::Execute => EngineActionSideEffect::Execute,
            },
        );
    }
    side_effects
}

fn mcp_annotation(item: &Value, name: &str) -> bool {
    item.get("annotations")
        .and_then(|annotations| annotations.get(name))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn push_engine_action_side_effect(
    side_effects: &mut Vec<EngineActionSideEffect>,
    side_effect: EngineActionSideEffect,
) {
    if !side_effects.contains(&side_effect) {
        side_effects.push(side_effect);
    }
}

async fn call_mcp_tool(
    server: &McpServerConfig,
    boundary: &McpServerBoundary,
    tool_name: &str,
    arguments: Value,
    root: &Path,
) -> EngineResult {
    let params = json!({"name": tool_name, "arguments": arguments});
    match run_mcp_request(server, root, "tools/call", params).await {
        Ok(result) => {
            append_mcp_log(root, &server.name, &format!("called {tool_name}"));
            EngineResult::ok(mcp_result_text(&result)).with_data(json!({
                "provider": "mcp",
                "server": server.name,
                "tool": tool_name,
                "trust": boundary.trust.as_str(),
                "resource_access": &boundary.resource_access
            }))
        }
        Err(error) => {
            append_mcp_log(
                root,
                &server.name,
                &format!("call {tool_name} failed: {error}"),
            );
            EngineResult::fail(error.to_string())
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

fn optional_usize(arguments: &Value, key: &str) -> Option<usize> {
    arguments
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
}

fn optional_string_list(arguments: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    let Some(value) = arguments.get(key) else {
        return Ok(None);
    };
    if let Some(text) = value.as_str() {
        let text = text.trim();
        return Ok((!text.is_empty()).then(|| vec![text.to_owned()]));
    }
    if let Some(items) = value.as_array() {
        let mut values = Vec::new();
        for item in items {
            let Some(text) = item.as_str() else {
                return Err(format!("{key} must contain only strings"));
            };
            let text = text.trim();
            if !text.is_empty() {
                values.push(text.to_owned());
            }
        }
        return Ok(Some(values));
    }
    Err(format!("{key} must be a string or array of strings"))
}

fn local_index_include_matches(path: &str, include_patterns: &[String]) -> bool {
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    if include_patterns.is_empty() {
        return DEFAULT_LOCAL_INDEX_EXTENSIONS
            .iter()
            .any(|extension| normalized.ends_with(&format!(".{extension}")));
    }
    include_patterns
        .iter()
        .any(|pattern| local_index_pattern_matches(pattern, &normalized))
}

fn local_search_cache_key(
    roots: &[String],
    docs_roots: &[String],
    include_patterns: &[String],
    include_artifacts: bool,
    artifact_uris: &[String],
    max_bytes_per_file: u64,
) -> String {
    let mut roots = roots.to_vec();
    roots.sort();
    let mut docs_roots = docs_roots.to_vec();
    docs_roots.sort();
    let mut include_patterns = include_patterns.to_vec();
    include_patterns.sort();
    let mut artifact_uris = artifact_uris.to_vec();
    artifact_uris.sort();
    json!({
        "roots": roots,
        "docs_roots": docs_roots,
        "include": include_patterns,
        "include_artifacts": include_artifacts,
        "artifact_uris": artifact_uris,
        "max_bytes_per_file": max_bytes_per_file,
    })
    .to_string()
}

fn record_local_index_registration(
    registration: LocalIndexRegistration,
    seen_source_ids: &mut BTreeSet<String>,
    cache_stats: &mut LocalSearchCacheStats,
) {
    seen_source_ids.insert(registration.source_id);
    match registration.status {
        LocalIndexUpsertStatus::Inserted => cache_stats.inserted += 1,
        LocalIndexUpsertStatus::Updated => cache_stats.updated += 1,
        LocalIndexUpsertStatus::Unchanged => cache_stats.unchanged += 1,
    }
}

fn local_index_pattern_matches(pattern: &str, normalized_path: &str) -> bool {
    let pattern = pattern.trim().replace('\\', "/").to_ascii_lowercase();
    if pattern.is_empty() {
        return false;
    }
    if pattern == "*" || pattern == "**/*" {
        return true;
    }
    if let Some(extension) = pattern.strip_prefix("*.") {
        return normalized_path.ends_with(&format!(".{extension}"));
    }
    if pattern.starts_with('.') {
        return normalized_path.ends_with(&pattern);
    }
    if !pattern.contains('*') && !pattern.contains('?') && !pattern.contains('/') {
        return normalized_path.ends_with(&format!(".{pattern}"))
            || normalized_path.contains(&pattern);
    }
    wildcard_match(&pattern, normalized_path)
}

fn local_index_artifact_mime_matches(reference: &ArtifactRef) -> bool {
    let mime_type = reference.mime_type.to_ascii_lowercase();
    mime_type.starts_with("text/")
        || matches!(
            mime_type.as_str(),
            "application/json"
                | "application/markdown"
                | "application/toml"
                | "application/xml"
                | "application/yaml"
                | "application/x-yaml"
        )
}

fn local_search_source_pack_for_path<'a>(
    path: &str,
    source_packs: &'a [LocalSearchSourcePack],
) -> Option<&'a LocalSearchSourcePack> {
    let normalized_path = normalize_local_search_path(path);
    source_packs
        .iter()
        .filter(|source_pack| source_pack.enabled)
        .filter_map(|source_pack| {
            let matched_root_len = source_pack
                .roots
                .iter()
                .map(|root| normalize_local_search_path(root))
                .filter(|root| local_search_path_is_under_root(&normalized_path, root))
                .map(|root| root.len())
                .max()?;
            Some((matched_root_len, source_pack))
        })
        .max_by_key(|(matched_root_len, _)| *matched_root_len)
        .map(|(_, source_pack)| source_pack)
}

fn normalize_local_search_path(path: &str) -> String {
    path.trim()
        .trim_start_matches("./")
        .replace('\\', "/")
        .trim_matches('/')
        .to_ascii_lowercase()
}

fn local_search_path_is_under_root(path: &str, root: &str) -> bool {
    if root.is_empty() || root == "." {
        return true;
    }
    path == root || path.starts_with(&format!("{root}/"))
}

fn local_search_source_pack_trust(trust: &str) -> SourceTrust {
    match trust {
        "trusted" | "trusted_local" | "trusted_local_file" => SourceTrust::TrustedLocalFile,
        "user_attachment" => SourceTrust::UserAttachment,
        "generated_artifact" => SourceTrust::GeneratedArtifact,
        "untrusted" | "untrusted_web" | "untrusted_web_source" => SourceTrust::UntrustedWebSource,
        _ => SourceTrust::TrustedLocalFile,
    }
}

fn local_search_source_pack_telemetry(source_packs: &[LocalSearchSourcePack]) -> Vec<Value> {
    source_packs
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
                "refresh_policy": &source_pack.refresh_policy,
            })
        })
        .collect()
}

fn local_index_artifact_trust(reference: &ArtifactRef) -> SourceTrust {
    match reference.trust.as_deref() {
        Some("trusted" | "trusted_local" | "trusted_local_file") => SourceTrust::TrustedLocalFile,
        Some("user_attachment") => SourceTrust::UserAttachment,
        Some("generated_artifact") => SourceTrust::GeneratedArtifact,
        Some("untrusted" | "untrusted_web" | "untrusted_web_source") => {
            SourceTrust::UntrustedWebSource
        }
        _ if reference.origin.as_deref() == Some("document.read") => SourceTrust::TrustedLocalFile,
        _ => SourceTrust::GeneratedArtifact,
    }
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern = pattern.as_bytes();
    let text = text.as_bytes();
    let mut dp = vec![vec![false; text.len() + 1]; pattern.len() + 1];
    dp[0][0] = true;
    for index in 1..=pattern.len() {
        if pattern[index - 1] == b'*' {
            dp[index][0] = dp[index - 1][0];
        }
    }
    for pattern_index in 1..=pattern.len() {
        for text_index in 1..=text.len() {
            dp[pattern_index][text_index] = match pattern[pattern_index - 1] {
                b'*' => dp[pattern_index - 1][text_index] || dp[pattern_index][text_index - 1],
                b'?' => dp[pattern_index - 1][text_index - 1],
                byte => dp[pattern_index - 1][text_index - 1] && byte == text[text_index - 1],
            };
        }
    }
    dp[pattern.len()][text.len()]
}

#[derive(Clone, Debug)]
struct DataRoutingDecision {
    input: DataInput,
    options: DataRefineOptions,
    replace_output: bool,
}

struct DataRoutingPolicy;

impl DataRoutingPolicy {
    fn decide(tool_name: &str, result: &EngineResult) -> Option<DataRoutingDecision> {
        match tool_name {
            "web_research" | "search_research" | "search_local_index" => {
                let metadata = data_object_metadata(result)?;
                if !metadata_has_any(
                    metadata,
                    &["sources", "facts", "failures", "open_questions"],
                ) {
                    return None;
                }
                let task = metadata
                    .get("task")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned);
                Some(DataRoutingDecision {
                    input: DataInput::json(
                        DataInputKind::ResearchResult,
                        research_result_source(tool_name).with_title(task),
                        result.data.clone(),
                    ),
                    options: DataRefineOptions::default(),
                    replace_output: true,
                })
            }
            "web_open_page" => {
                let page = result.data.get("page")?.clone();
                let source = web_page_source(&page, tool_name);
                Some(DataRoutingDecision {
                    input: DataInput::json(DataInputKind::WebPage, source, page),
                    options: DataRefineOptions::default(),
                    replace_output: true,
                })
            }
            "web_source_open"
            | "search_open_source"
            | "web_open_page_browser"
            | "search_browser_open_source" => {
                let metadata = data_object_metadata(result)?;
                if !metadata_has_any(metadata, &["text", "headings", "tables", "code_blocks"]) {
                    return None;
                }
                let page = result.data.clone();
                let source = web_page_source(&page, tool_name);
                Some(DataRoutingDecision {
                    input: DataInput::json(DataInputKind::WebPage, source, page),
                    options: DataRefineOptions::default(),
                    replace_output: true,
                })
            }
            "read_document" => {
                if result.is_failure() || result.output_text().trim().is_empty() {
                    return None;
                }
                Some(DataRoutingDecision {
                    input: DataInput::text(
                        DataInputKind::PlainText,
                        document_source(&result.data),
                        result.output_text().to_owned(),
                    ),
                    options: DataRefineOptions::default(),
                    replace_output: false,
                })
            }
            _ => None,
        }
    }
}

fn data_object_metadata(result: &EngineResult) -> Option<&serde_json::Map<String, Value>> {
    result.data.as_object()
}

fn metadata_has_any(metadata: &serde_json::Map<String, Value>, keys: &[&str]) -> bool {
    keys.iter().any(|key| metadata.contains_key(*key))
}

fn document_source(metadata: &Value) -> DataSource {
    let source = metadata.get("source");
    let uri = source
        .and_then(|value| value.get("uri"))
        .and_then(Value::as_str)
        .unwrap_or("read_document")
        .to_owned();
    let name = source
        .and_then(|value| value.get("name"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let kind = source
        .and_then(|value| value.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("path");
    let trust = source
        .and_then(|value| value.get("trust"))
        .and_then(Value::as_str);
    let id = source
        .and_then(|value| value.get("hash"))
        .and_then(Value::as_str)
        .map(|hash| format!("document:{hash}"))
        .unwrap_or_else(|| format!("document:{uri}"));
    let mut source = if trust == Some("untrusted_web_source") || kind == "url" {
        DataSource::untrusted(id, uri, "document")
    } else {
        DataSource::trusted(id, uri, "document")
    };
    source.title = name;
    source
}

fn research_result_source(tool_name: &str) -> DataSource {
    if tool_name == "search_local_index" {
        DataSource::trusted(
            format!("{tool_name}:result"),
            tool_name.to_owned(),
            "local_search_result",
        )
    } else {
        DataSource::untrusted(
            format!("{tool_name}:result"),
            tool_name.to_owned(),
            "research_result",
        )
    }
}

fn web_page_source(value: &Value, tool_name: &str) -> DataSource {
    let uri = value
        .get("final_url")
        .or_else(|| value.get("url"))
        .and_then(Value::as_str)
        .unwrap_or(tool_name)
        .to_owned();
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let id = value
        .get("source_id")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("{tool_name}:{uri}"));
    DataSource::untrusted(id, uri, "web_page").with_title(title)
}

fn attach_data_packet(
    mut result: EngineResult,
    refined: EngineResult,
    replace_output: bool,
) -> EngineResult {
    let data_packet = refined
        .data
        .get("data_packet")
        .cloned()
        .unwrap_or(Value::Null);
    if replace_output && !refined.output_text().trim().is_empty() {
        result.summary = refined.output_text().to_owned();
        result.artifacts.retain(|artifact| {
            !matches!(
                artifact,
                opend_protocol::EngineArtifact::Text {
                    label: Some(label),
                    ..
                } if label == "summary"
            )
        });
        result = result.with_artifact(opend_protocol::EngineArtifact::Text {
            text: refined.output_text().to_owned(),
            label: Some("summary".to_owned()),
        });
    }
    let data_engine = json!({
        "applied": true,
        "action": "data.refine",
        "replace_output": replace_output,
    });
    if let Some(metadata) = result.data.as_object_mut() {
        metadata.insert("data_engine".to_owned(), data_engine);
        metadata.insert("data_packet".to_owned(), data_packet);
    } else {
        result.data = json!({
            "data_engine": data_engine,
            "data_packet": data_packet,
        });
    }
    result
}

fn attach_data_refine_error(mut result: EngineResult, error: String) -> EngineResult {
    let data_engine = json!({
        "applied": false,
        "action": "data.refine",
        "error": error,
    });
    if let Some(metadata) = result.data.as_object_mut() {
        metadata.insert("data_engine".to_owned(), data_engine);
    } else {
        result.data = json!({"data_engine": data_engine});
    }
    result
}

fn fail_with_kind(kind: &'static str, error: impl Into<String>) -> EngineResult {
    EngineResult::fail(error)
        .with_error_code(kind)
        .with_data(json!({"error_kind": kind}))
}

fn classify_tool_result(mut result: EngineResult) -> EngineResult {
    if result.is_success() || result.data.get("error_kind").is_some() {
        return result;
    }
    let kind = result
        .error_message()
        .map(classify_tool_error)
        .unwrap_or("tool_failed");
    if let Some(metadata) = result.data.as_object_mut() {
        metadata.insert("error_kind".to_owned(), json!(kind));
    } else {
        result.data = json!({"error_kind": kind});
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

fn join_command_status(
    status: Result<io::Result<std::process::ExitStatus>, tokio::task::JoinError>,
) -> io::Result<std::process::ExitStatus> {
    match status {
        Ok(status) => status,
        Err(error) => Err(io::Error::other(format!(
            "command wait task failed: {error}"
        ))),
    }
}

#[derive(Debug)]
struct BoundedCommandOutput {
    total_bytes: usize,
    head: Vec<u8>,
    tail: VecDeque<u8>,
    head_capacity: usize,
    tail_capacity: usize,
}

#[derive(Debug)]
struct BoundedCommandText {
    text: String,
    total_bytes: usize,
    retained_bytes: usize,
    truncated: bool,
}

#[derive(Debug)]
struct CollectedCommandOutput {
    stdout: BoundedCommandText,
    stderr: BoundedCommandText,
}

impl BoundedCommandOutput {
    fn new(max_bytes: usize) -> Self {
        let head_capacity = max_bytes / 2;
        Self {
            total_bytes: 0,
            head: Vec::with_capacity(head_capacity),
            tail: VecDeque::with_capacity(max_bytes.saturating_sub(head_capacity)),
            head_capacity,
            tail_capacity: max_bytes.saturating_sub(head_capacity),
        }
    }

    fn push(&mut self, mut chunk: &[u8]) {
        self.total_bytes = self.total_bytes.saturating_add(chunk.len());
        if self.head.len() < self.head_capacity {
            let take = (self.head_capacity - self.head.len()).min(chunk.len());
            self.head.extend_from_slice(&chunk[..take]);
            chunk = &chunk[take..];
        }
        if chunk.is_empty() || self.tail_capacity == 0 {
            return;
        }
        if chunk.len() >= self.tail_capacity {
            self.tail.clear();
            self.tail
                .extend(chunk[chunk.len() - self.tail_capacity..].iter().copied());
            return;
        }
        while self.tail.len().saturating_add(chunk.len()) > self.tail_capacity {
            self.tail.pop_front();
        }
        self.tail.extend(chunk.iter().copied());
    }

    fn into_text(self) -> BoundedCommandText {
        let retained = self.head.len().saturating_add(self.tail.len());
        let truncated = self.total_bytes > retained;
        if !truncated {
            let mut bytes = self.head;
            bytes.extend(self.tail);
            return BoundedCommandText {
                text: String::from_utf8_lossy(&bytes).to_string(),
                total_bytes: self.total_bytes,
                retained_bytes: retained,
                truncated: false,
            };
        }
        let head = String::from_utf8_lossy(&self.head);
        let tail = self.tail.into_iter().collect::<Vec<_>>();
        let tail = String::from_utf8_lossy(&tail);
        BoundedCommandText {
            text: format!(
                "{head}\n... omitted {} bytes ...\n{tail}",
                self.total_bytes.saturating_sub(retained)
            ),
            total_bytes: self.total_bytes,
            retained_bytes: retained,
            truncated: true,
        }
    }
}

async fn read_bounded_command_output<R>(
    mut reader: R,
    max_bytes: usize,
) -> io::Result<BoundedCommandOutput>
where
    R: AsyncRead + Unpin,
{
    let mut output = BoundedCommandOutput::new(max_bytes);
    let mut buffer = [0_u8; 8192];
    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        output.push(&buffer[..read]);
    }
    Ok(output)
}

async fn collect_command_outputs(
    stdout_task: tokio::task::JoinHandle<io::Result<BoundedCommandOutput>>,
    stderr_task: tokio::task::JoinHandle<io::Result<BoundedCommandOutput>>,
) -> io::Result<CollectedCommandOutput> {
    let stdout = join_bounded_command_output(stdout_task, "stdout").await?;
    let stderr = join_bounded_command_output(stderr_task, "stderr").await?;
    Ok(CollectedCommandOutput {
        stdout: stdout.into_text(),
        stderr: stderr.into_text(),
    })
}

fn command_output_metrics_json(output: &CollectedCommandOutput) -> Value {
    json!({
        "stdout_total_bytes": output.stdout.total_bytes,
        "stdout_retained_bytes": output.stdout.retained_bytes,
        "stdout_truncated": output.stdout.truncated,
        "stderr_total_bytes": output.stderr.total_bytes,
        "stderr_retained_bytes": output.stderr.retained_bytes,
        "stderr_truncated": output.stderr.truncated,
    })
}

async fn drain_command_output_tasks(
    stdout_task: tokio::task::JoinHandle<io::Result<BoundedCommandOutput>>,
    stderr_task: tokio::task::JoinHandle<io::Result<BoundedCommandOutput>>,
) -> io::Result<()> {
    let _ = time::timeout(
        Duration::from_secs(5),
        collect_command_outputs(stdout_task, stderr_task),
    )
    .await;
    Ok(())
}

async fn join_bounded_command_output(
    task: tokio::task::JoinHandle<io::Result<BoundedCommandOutput>>,
    stream_name: &str,
) -> io::Result<BoundedCommandOutput> {
    match task.await {
        Ok(output) => output,
        Err(error) => Err(io::Error::other(format!(
            "{stream_name} reader task failed: {error}"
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

fn built_in_tool_enabled(config: &ToolRuntimeConfig, name: &str) -> bool {
    config.built_in_tools.get(name).copied().unwrap_or(true)
}

fn runtime_search_tool_definition(
    config: &ToolRuntimeConfig,
    mut definition: EngineActionDefinition,
) -> EngineActionDefinition {
    if is_broad_web_search_tool(&definition.name)
        && !has_ready_general_search_provider(&config.web)
        && !definition
            .capability_tags
            .iter()
            .any(|tag| tag == WEB_SEARCH_UNAVAILABLE_CAPABILITY_TAG)
    {
        definition
            .capability_tags
            .push(WEB_SEARCH_UNAVAILABLE_CAPABILITY_TAG.to_owned());
    }
    definition
}

fn is_broad_web_search_tool(name: &str) -> bool {
    matches!(name, "web_research" | "search_research" | "web_search")
}

fn has_ready_general_search_provider(config: &web::WebRuntimeConfig) -> bool {
    config.enabled
        && config.providers.iter().any(|(id, provider)| {
            provider_general_search_capable(id, provider) && provider_ready(id, provider)
        })
}

fn is_core_tool_name(name: &str) -> bool {
    static_tool_definitions()
        .iter()
        .any(|definition| definition.name == name)
}

fn command_failure_hint(exit_code: Option<i32>, stdout: &str, stderr: &str) -> String {
    let prefix = match exit_code {
        Some(code) => format!("command exited with code {code}"),
        None => "command failed".to_owned(),
    };
    let detail = first_non_empty_line(stderr).or_else(|| first_non_empty_line(stdout));
    #[cfg(windows)]
    if exit_code == Some(9009) {
        let base = format!(
            "{prefix}: Windows could not find the executable. Check that the command is installed or retry with a platform-appropriate launcher and an argv array."
        );
        return match detail {
            Some(line) => format!("{base} {}", trim_tool_error_detail(line)),
            None => base,
        };
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use opend_config::DynamicToolSettings;
    use opend_protocol::{
        GeneratedToolInstallStatus, GeneratedToolKind, GeneratedToolManifest,
        GeneratedToolMetadata, GeneratedToolRiskLevel, GeneratedToolSourceType,
        GeneratedToolStatus, GeneratedToolTests, GeneratedToolValidationStatus,
        GeneratedToolsLoadMode, ToolAcquisitionStrategy,
    };
    use tempfile::tempdir;

    fn registry(root: &Path) -> BuiltInToolRegistry {
        BuiltInToolRegistry::new(ToolRuntimeConfig::new(root)).unwrap()
    }

    fn generated_tool_settings(root: &Path) -> DynamicToolSettings {
        DynamicToolSettings {
            enable_dynamic_tool_creation: true,
            generated_tools_root_path: root.display().to_string(),
            generated_tools_load_mode: GeneratedToolsLoadMode::AutoLowRisk,
            allow_temporary_tools: true,
            allow_persistent_tools: true,
            temporary_tool_ttl_hours: 24,
            cleanup_temporary_tools_on_exit: true,
            require_validation_before_load: true,
        }
    }

    fn write_generated_tool(root: &Path, name: &str, version: &str, output: &str) {
        let tool_dir = root.join("persistent").join(name).join(version);
        fs::create_dir_all(&tool_dir).unwrap();
        let now = Utc::now();
        crate::write_manifest(
            &tool_dir,
            &GeneratedToolManifest {
                name: name.to_owned(),
                version: version.to_owned(),
                description: format!("{name} generated tool"),
                category: "test".to_owned(),
                risk_level: GeneratedToolRiskLevel::Low,
                entrypoint: "index.js".to_owned(),
                input_schema: json!({"type": "object"}),
                output_schema: json!({"type": "object"}),
                permissions: vec!["read".to_owned()],
                runtime: "node-json-rpc".to_owned(),
                created_at: now,
                updated_at: now,
                tool_kind: GeneratedToolKind::Persistent,
                session_id: None,
                source_type: GeneratedToolSourceType::Generated,
                acquisition_strategy: ToolAcquisitionStrategy::BuildFromScratch,
            },
        )
        .unwrap();
        crate::write_metadata(
            &tool_dir,
            &GeneratedToolMetadata {
                created_by: "test".to_owned(),
                created_from_task: "test".to_owned(),
                generated_at: now,
                session_id: None,
                status: GeneratedToolStatus::Validated,
                validation_status: GeneratedToolValidationStatus::Passed,
                install_status: GeneratedToolInstallStatus::Registered,
                based_on_candidate: None,
                discovery_report_ref: None,
            },
        )
        .unwrap();
        crate::write_tests(&tool_dir, &GeneratedToolTests::default()).unwrap();
        fs::write(
            tool_dir.join("index.js"),
            format!(
                r#"const fs = require("fs");
const request = JSON.parse(fs.readFileSync(0, "utf8"));
console.log(JSON.stringify({{ jsonrpc: "2.0", id: request.id, result: {{ output: "{}" }} }}));
"#,
                output
            ),
        )
        .unwrap();
    }

    #[test]
    fn built_in_tool_schemas_include_properties() {
        let definitions = static_tool_definitions();
        for definition in &definitions {
            assert_eq!(definition.input_schema["type"], "object");
            assert!(
                definition
                    .input_schema
                    .get("properties")
                    .and_then(Value::as_object)
                    .is_some(),
                "tool {} must declare a JSON schema properties object",
                definition.name
            );
        }

        let run_command = definitions
            .iter()
            .find(|definition| definition.name == "run_command")
            .unwrap();
        let command_schema = &run_command.input_schema["properties"]["command"];
        let variants = command_schema["anyOf"].as_array().unwrap();
        assert_eq!(variants.len(), 2);
        assert_eq!(variants[0]["type"], "string");
        assert_eq!(variants[1]["type"], "array");
        assert_eq!(variants[1]["items"]["type"], "string");
    }

    #[tokio::test]
    async fn project_tool_registry_public_definitions_have_conformance_metadata() {
        let dir = tempdir().unwrap();
        let registry = ProjectToolRegistry::new(ToolRuntimeConfig::new(dir.path()))
            .await
            .unwrap();
        let definitions = registry.list_tools();

        assert!(!definitions.is_empty());
        for definition in definitions {
            assert!(
                definition
                    .engine_id
                    .as_deref()
                    .is_some_and(|engine_id| !engine_id.trim().is_empty()),
                "tool {} must declare an engine owner",
                definition.name
            );
            assert!(
                definition.input_schema.get("type").and_then(Value::as_str) == Some("object"),
                "tool {} must declare an object input schema",
                definition.name
            );
            assert!(
                definition
                    .input_schema
                    .get("properties")
                    .and_then(Value::as_object)
                    .is_some(),
                "tool {} must declare input schema properties",
                definition.name
            );
            assert!(
                definition.output_schema.is_object(),
                "tool {} must declare an output schema object",
                definition.name
            );
            assert!(
                !definition.side_effects.is_empty(),
                "tool {} must declare side effects",
                definition.name
            );
            assert!(
                !definition.capability_tags.is_empty(),
                "tool {} must declare capability tags",
                definition.name
            );

            let wire = serde_json::to_value(&definition).unwrap();
            for field in [
                "engine_id",
                "input_schema",
                "output_schema",
                "permission_level",
                "visibility",
                "side_effects",
                "capability_tags",
            ] {
                assert!(
                    wire.get(field).is_some(),
                    "tool {} serialized definition must include {field}",
                    definition.name
                );
            }
        }
    }

    #[test]
    fn broad_web_search_tools_are_marked_unavailable_without_general_provider() {
        let dir = tempdir().unwrap();
        let mut config = ToolRuntimeConfig::new(dir.path());
        for provider in config.web.providers.values_mut() {
            provider.enabled = false;
        }
        let registry = BuiltInToolRegistry::new(config).unwrap();
        let definitions = registry.list_tools();
        let web_research = definitions
            .iter()
            .find(|definition| definition.name == "web_research")
            .expect("web_research definition");
        let web_open_page = definitions
            .iter()
            .find(|definition| definition.name == "web_open_page")
            .expect("web_open_page definition");
        let local_index = definitions
            .iter()
            .find(|definition| definition.name == "search_local_index")
            .expect("search_local_index definition");

        assert!(web_research
            .capability_tags
            .contains(&WEB_SEARCH_UNAVAILABLE_CAPABILITY_TAG.to_owned()));
        assert!(!web_open_page
            .capability_tags
            .contains(&WEB_SEARCH_UNAVAILABLE_CAPABILITY_TAG.to_owned()));
        assert!(!local_index
            .capability_tags
            .contains(&WEB_SEARCH_UNAVAILABLE_CAPABILITY_TAG.to_owned()));
    }

    #[test]
    fn broad_web_search_tools_remain_available_with_ready_general_provider() {
        let dir = tempdir().unwrap();
        let mut config = ToolRuntimeConfig::new(dir.path());
        let searxng = config.web.providers.get_mut("searxng").unwrap();
        searxng.enabled = true;
        searxng.base_url = Some("http://localhost:8080".to_owned());
        let registry = BuiltInToolRegistry::new(config).unwrap();
        let definitions = registry.list_tools();
        let web_research = definitions
            .iter()
            .find(|definition| definition.name == "web_research")
            .expect("web_research definition");

        assert!(!web_research
            .capability_tags
            .contains(&WEB_SEARCH_UNAVAILABLE_CAPABILITY_TAG.to_owned()));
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

        assert!(result.is_success(), "{result:?}");
        assert!(result.output_text().contains("opend-shell-quote"));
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

        assert!(!result.is_success());
        assert!(result
            .error_message()
            .is_some_and(|error| error.contains("POSIX shell heredoc")));
    }

    #[cfg(windows)]
    #[test]
    fn command_failure_hint_explains_windows_command_not_found() {
        let hint = command_failure_hint(
            Some(9009),
            "",
            "'python3' is not recognized as an internal or external command",
        );

        assert!(hint.contains("Windows could not find the executable"));
        assert!(hint.contains("platform-appropriate launcher"));
        assert!(hint.contains("python3"));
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

        assert!(!result.is_success());
        assert!(result
            .error_message()
            .unwrap()
            .contains("built-in tool is disabled"));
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

        assert!(!result.is_success());
        assert!(result
            .error_message()
            .is_some_and(|error| error.contains("disabled")));
    }

    #[tokio::test]
    async fn data_engine_registers_internal_action_without_public_tool() {
        let project = tempdir().unwrap();
        let registry = ProjectToolRegistry::new(ToolRuntimeConfig::new(project.path()))
            .await
            .unwrap();

        assert!(registry
            .engine_descriptors()
            .iter()
            .any(|descriptor| descriptor.kind == EngineKind::Data));
        assert!(registry
            .list_internal_actions()
            .contains(&"data.refine".to_owned()));
        assert!(!registry
            .list_tools()
            .iter()
            .any(|tool| tool.name == "data.refine"));
    }

    #[tokio::test]
    async fn search_local_index_returns_trusted_fetched_sources() {
        let project = tempdir().unwrap();
        fs::create_dir_all(project.path().join("docs")).unwrap();
        fs::write(
            project.path().join("docs").join("search.md"),
            "Provider readiness belongs in the local index evidence path.\n",
        )
        .unwrap();
        let registry = ProjectToolRegistry::new(ToolRuntimeConfig::new(project.path()))
            .await
            .unwrap();

        let result = registry
            .execute_named(
                "search_local_index",
                json!({"query": "provider readiness", "roots": ["docs"]}),
            )
            .await;

        assert!(result.is_success(), "{result:?}");
        let sources = result.data["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0]["source_type"], "workspace_file");
        assert_eq!(sources[0]["trust"], "trusted_local_file");
        assert_eq!(sources[0]["source_state"], "fetched");
        assert_eq!(sources[0]["needs_verification"], false);
        assert_eq!(result.data["facts"].as_array().unwrap().len(), 1);
        assert_eq!(result.data["telemetry"]["indexed_files"], 1);
        assert_eq!(result.data["data_engine"]["applied"], true);
        assert_eq!(
            result.data["data_packet"]["source"]["trust"],
            "trusted_local"
        );
        assert_eq!(
            result.data["data_packet"]["citations"][0]["trust"],
            "trusted_local"
        );
    }

    #[tokio::test]
    async fn search_local_index_respects_opendignore() {
        let project = tempdir().unwrap();
        fs::write(project.path().join(".opendignore"), "ignored.md\n").unwrap();
        fs::write(project.path().join("ignored.md"), "needle-only secret\n").unwrap();
        fs::write(project.path().join("visible.md"), "ordinary visible text\n").unwrap();
        let registry = ProjectToolRegistry::new(ToolRuntimeConfig::new(project.path()))
            .await
            .unwrap();

        let result = registry
            .execute_named("search_local_index", json!({"query": "needle-only"}))
            .await;

        assert!(result.is_failure(), "{result:?}");
        assert_eq!(result.data["error_kind"], "no_matching_local_sources");
        assert!(result.data["sources"].as_array().unwrap().is_empty());
        assert_eq!(result.data["telemetry"]["indexed_files"], 1);
    }

    #[tokio::test]
    async fn search_local_index_includes_configured_docs_roots() {
        let project = tempdir().unwrap();
        fs::create_dir_all(project.path().join("src")).unwrap();
        fs::create_dir_all(project.path().join("reference")).unwrap();
        fs::write(
            project.path().join("src").join("lib.rs"),
            "pub fn main() {}\n",
        )
        .unwrap();
        fs::write(
            project.path().join("reference").join("guide.md"),
            "Configured docs root contains provider readiness guidance.\n",
        )
        .unwrap();
        let mut config = ToolRuntimeConfig::new(project.path());
        config.local_search_docs_roots = vec!["reference".to_owned()];
        let registry = ProjectToolRegistry::new(config).await.unwrap();

        let result = registry
            .execute_named(
                "search_local_index",
                json!({"query": "provider readiness", "roots": ["src"]}),
            )
            .await;

        assert!(result.is_success(), "{result:?}");
        let sources = result.data["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0]["url"], "workspace:reference/guide.md");
        assert_eq!(result.data["telemetry"]["docs_roots"][0], "reference");
        assert_eq!(result.data["telemetry"]["indexed_files"], 2);
    }

    #[tokio::test]
    async fn search_local_index_uses_configured_source_pack_metadata() {
        let project = tempdir().unwrap();
        fs::create_dir_all(project.path().join("src")).unwrap();
        fs::create_dir_all(project.path().join("packs").join("openai")).unwrap();
        fs::write(
            project.path().join("packs").join("openai").join("guide.md"),
            "Provider readiness docs pack guidance.\n",
        )
        .unwrap();
        let mut config = ToolRuntimeConfig::new(project.path());
        config.local_search_source_packs = vec![LocalSearchSourcePack {
            id: "openai-docs".to_owned(),
            enabled: true,
            title: Some("OpenAI Platform Docs".to_owned()),
            roots: vec!["packs/openai".to_owned()],
            source_type: "docs_pack".to_owned(),
            trust: "trusted_local".to_owned(),
            version: Some("2026-05-20".to_owned()),
            license: Some("user_provided".to_owned()),
            refresh_policy: "manual".to_owned(),
        }];
        let registry = ProjectToolRegistry::new(config).await.unwrap();

        let result = registry
            .execute_named(
                "search_local_index",
                json!({"query": "provider readiness", "roots": ["src"]}),
            )
            .await;

        assert!(result.is_success(), "{result:?}");
        let sources = result.data["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0]["source_type"], "docs_pack");
        assert_eq!(sources[0]["trust"], "trusted_local_file");
        assert_eq!(result.data["telemetry"]["docs_roots"][0], "packs/openai");
        assert_eq!(
            result.data["telemetry"]["source_packs"][0]["id"],
            "openai-docs"
        );
        assert_eq!(
            result.data["telemetry"]["source_packs"][0]["version"],
            "2026-05-20"
        );
    }

    #[tokio::test]
    async fn search_local_index_includes_session_text_artifacts() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let mut config = ToolRuntimeConfig::new(project.path());
        config.session_root = Some(sessions.path().to_path_buf());
        let registry = ProjectToolRegistry::new(config).await.unwrap();
        let stored = registry
            .execute_named(
                "artifact_append",
                json!({
                    "content": "Session artifact has provider readiness evidence.",
                    "mime_type": "text/markdown",
                    "reset": true,
                    "finalize": true
                }),
            )
            .await;
        assert!(stored.is_success(), "{stored:?}");

        let result = registry
            .execute_named(
                "search_local_index",
                json!({"query": "provider readiness", "roots": ["."], "max_files": 1}),
            )
            .await;

        assert!(result.is_success(), "{result:?}");
        let sources = result.data["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0]["source_type"], "session_artifact");
        assert_eq!(sources[0]["trust"], "trusted_local_file");
        assert_eq!(result.data["telemetry"]["indexed_artifacts"], 1);
        assert_eq!(
            result.data["data_packet"]["citations"][0]["trust"],
            "trusted_local"
        );
    }

    #[tokio::test]
    async fn search_local_index_reuses_cached_workspace_documents() {
        let project = tempdir().unwrap();
        fs::create_dir_all(project.path().join("docs")).unwrap();
        fs::write(
            project.path().join("docs").join("search.md"),
            "Provider readiness cache evidence.\n",
        )
        .unwrap();
        let registry = ProjectToolRegistry::new(ToolRuntimeConfig::new(project.path()))
            .await
            .unwrap();

        let first = registry
            .execute_named(
                "search_local_index",
                json!({"query": "provider readiness", "roots": ["docs"]}),
            )
            .await;
        assert!(first.is_success(), "{first:?}");
        assert_eq!(first.data["telemetry"]["cache"]["inserted"], 1);
        assert_eq!(first.data["telemetry"]["cache"]["unchanged"], 0);

        let second = registry
            .execute_named(
                "search_local_index",
                json!({"query": "provider readiness", "roots": ["docs"]}),
            )
            .await;
        assert!(second.is_success(), "{second:?}");
        assert_eq!(second.data["telemetry"]["cache"]["inserted"], 0);
        assert_eq!(second.data["telemetry"]["cache"]["unchanged"], 1);

        fs::write(
            project.path().join("docs").join("search.md"),
            "Provider readiness cache evidence updated.\n",
        )
        .unwrap();
        let third = registry
            .execute_named(
                "search_local_index",
                json!({"query": "provider readiness", "roots": ["docs"]}),
            )
            .await;
        assert!(third.is_success(), "{third:?}");
        assert_eq!(third.data["telemetry"]["cache"]["updated"], 1);
    }

    #[tokio::test]
    async fn search_local_index_removes_deleted_cached_workspace_documents() {
        let project = tempdir().unwrap();
        fs::create_dir_all(project.path().join("docs")).unwrap();
        let file_path = project.path().join("docs").join("search.md");
        fs::write(&file_path, "Provider readiness removed cache evidence.\n").unwrap();
        let registry = ProjectToolRegistry::new(ToolRuntimeConfig::new(project.path()))
            .await
            .unwrap();

        let first = registry
            .execute_named(
                "search_local_index",
                json!({"query": "provider readiness", "roots": ["docs"]}),
            )
            .await;
        assert!(first.is_success(), "{first:?}");
        assert_eq!(first.data["sources"].as_array().unwrap().len(), 1);
        assert_eq!(first.data["telemetry"]["cache"]["inserted"], 1);

        fs::remove_file(file_path).unwrap();
        let second = registry
            .execute_named(
                "search_local_index",
                json!({"query": "provider readiness", "roots": ["docs"]}),
            )
            .await;

        assert!(second.is_failure(), "{second:?}");
        assert_eq!(second.data["error_kind"], "no_matching_local_sources");
        assert_eq!(second.data["sources"].as_array().unwrap().len(), 0);
        assert_eq!(second.data["telemetry"]["indexed_sources"], 0);
        assert_eq!(second.data["telemetry"]["cache"]["removed"], 1);
    }

    #[tokio::test]
    async fn read_document_metadata_includes_data_packet_without_replacing_output() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        fs::write(project.path().join("doc.md"), "# Title\n\nBody text\n").unwrap();
        let mut config = ToolRuntimeConfig::new(project.path());
        config.session_root = Some(sessions.path().to_path_buf());
        let registry = ProjectToolRegistry::new(config).await.unwrap();

        let result = registry
            .execute_named("read_document", json!({"path": "doc.md"}))
            .await;

        assert!(result.is_success(), "{result:?}");
        assert!(result.output_text().contains("# Title"));
        assert_eq!(result.data["source"]["trust"], "trusted_local_file");
        assert_eq!(
            result.data["content_ref"]["origin"],
            serde_json::Value::String("document.read".to_owned())
        );
        assert_eq!(
            result.data["content_ref"]["trust"],
            serde_json::Value::String("trusted_local_file".to_owned())
        );
        let content_ref_uri = result.data["content_ref"]["uri"].as_str().unwrap();
        assert!(result.artifacts.iter().any(|artifact| {
            matches!(
                artifact,
                opend_protocol::EngineArtifact::ArtifactRef { reference }
                    if reference.uri == content_ref_uri
            )
        }));
        assert_eq!(result.data["data_engine"]["applied"], true);
        assert_eq!(result.data["data_engine"]["replace_output"], false);
        assert_eq!(result.data["data_packet"]["input_kind"], "plain_text");
        assert_eq!(
            result.data["data_packet"]["source_refs"][0]["trust"],
            "trusted_local"
        );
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

        assert!(!result.is_success());
        assert!(result.error_message().unwrap().contains("ignored"));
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

        assert!(result.is_success(), "{result:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "world\n"
        );
        assert_eq!(result.file_changes().len(), 1);
        assert!(result.file_changes()[0].before_hash.is_some());
        assert!(result.file_changes()[0].after_hash.is_some());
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

        assert!(result.is_success(), "{result:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("nested").join("a.txt")).unwrap(),
            "hello\n"
        );
        assert_eq!(result.file_changes().len(), 1);
        assert!(result.file_changes()[0].before_hash.is_some());
        assert!(result.file_changes()[0].after_hash.is_some());
        assert!(result.file_changes()[0]
            .diff
            .as_ref()
            .unwrap()
            .contains("+hello"));
    }

    #[tokio::test]
    async fn append_file_records_hashes_and_supports_reset_first_chunk() {
        let dir = tempdir().unwrap();
        let registry = registry(dir.path());

        let first = registry
            .execute_named(
                "append_file",
                json!({"path": "nested/a.txt", "content": "hello\n", "reset": true}),
            )
            .await;
        assert!(first.is_success(), "{first:?}");
        let first_hash = first.data_value()["after_hash"]
            .as_str()
            .unwrap()
            .to_owned();

        let second = registry
            .execute_named(
                "append_file",
                json!({"path": "nested/a.txt", "content": "world\n", "expected_hash": first_hash}),
            )
            .await;

        assert!(second.is_success(), "{second:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("nested").join("a.txt")).unwrap(),
            "hello\nworld\n"
        );
        assert_eq!(second.file_changes().len(), 1);
        assert_eq!(second.data_value()["appended_bytes"], json!(6));
    }

    #[tokio::test]
    async fn write_file_blocks_ignored_paths() {
        let dir = tempdir().unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named("write_file", json!({"path": ".env", "content": "secret"}))
            .await;

        assert!(!result.is_success());
        assert!(result.error_message().unwrap().contains("ignored"));
        assert!(!dir.path().join(".env").exists());
    }

    #[test]
    fn tool_logs_are_redacted() {
        let dir = tempdir().unwrap();

        append_plugin_log(dir.path(), "api_key=sk-secret123456789");
        append_mcp_log(
            dir.path(),
            "local/files",
            "stderr: api_key=sk-secret987654321",
        );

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

        let mcp_text = fs::read_to_string(
            dir.path()
                .join(".opend")
                .join("logs")
                .join("mcp")
                .join("local_files.log"),
        )
        .unwrap();
        assert!(mcp_text.contains("[REDACTED]"));
        assert!(!mcp_text.contains("sk-secret987654321"));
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

        assert!(!result.is_success());
        assert!(result
            .error_message()
            .unwrap()
            .contains("outside project root"));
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

        assert!(result.is_success(), "{result:?}");
        assert!(result.output_text().contains("visible.txt"));
        assert!(!result.output_text().contains(".git"));
    }

    #[tokio::test]
    async fn find_and_search_files_respect_patterns() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src").join("main.rs"), "fn main() {}\n").unwrap();
        fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"demo\"\n",
        )
        .unwrap();
        fs::write(dir.path().join("README.md"), "OpenD\n").unwrap();
        let registry = registry(dir.path());

        let graph = registry
            .execute_named("project_graph", json!({"max_depth": 1}))
            .await;
        assert!(graph.is_success(), "{graph:?}");
        assert!(graph.output_text().contains("cargo"));

        let found = registry
            .execute_named("find_files", json!({"pattern": "*.rs", "path": "src"}))
            .await;
        assert!(found.is_success(), "{found:?}");
        assert!(found.output_text().contains("main.rs"));

        let searched = registry
            .execute_named(
                "search_files",
                json!({"pattern": "main", "include": "*.rs"}),
            )
            .await;
        assert!(searched.is_success(), "{searched:?}");
        assert!(searched.output_text().contains("src/main.rs:1"));

        let symbol = registry
            .execute_named("symbol_search", json!({"query": "main", "include": "*.rs"}))
            .await;
        assert!(symbol.is_success(), "{symbol:?}");
        assert!(symbol.output_text().contains("function main"));
        assert_eq!(symbol.data["symbol_count"], json!(1));

        let index = registry
            .execute_named("code_index", json!({"query": "main", "include": "*.rs"}))
            .await;
        assert!(index.is_success(), "{index:?}");
        assert_eq!(index.data["symbol_candidates"].as_array().unwrap().len(), 1);
        assert_eq!(index.data["partial"], json!(false));
    }

    #[tokio::test]
    async fn show_diff_reports_changes() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named("show_diff", json!({"path": "a.txt", "new_text": "world\n"}))
            .await;

        assert!(result.is_success(), "{result:?}");
        assert!(result.output_text().contains("-hello"));
        assert!(result.output_text().contains("+world"));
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

        assert!(result.is_success(), "{result:?}");
        assert!(result.output_text().contains("-hello"));
        assert!(result.output_text().contains("+world"));
        assert!(result.data["before_hash"].is_string());
        assert!(result.data["after_hash"].is_string());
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

        assert!(!result.is_success());
        assert_eq!(result.data["error_kind"], json!("binary_file"));
        assert!(result
            .error_message()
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

        assert!(!result.is_success());
        assert_eq!(result.data["error_kind"], json!("non_utf8_text"));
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

        assert!(result.is_success(), "{result:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "world\n"
        );
        assert_eq!(result.file_changes().len(), 1);
        assert!(result.output_text().contains("replaced 1 occurrence"));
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

        assert!(result.is_success(), "{result:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "world\n"
        );
        assert_eq!(result.file_changes().len(), 1);
        assert!(result.file_changes()[0].before_hash.is_some());
        assert!(result.file_changes()[0].after_hash.is_some());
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

        assert!(result.is_success(), "{result:?}");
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

        assert!(!result.is_success());
        assert!(result.error_message().unwrap().contains("patch_conflict"));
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

        assert!(result.is_success(), "{result:?}");
        assert!(result.file_changes().is_empty());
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

        assert!(!result.is_success());
        assert!(result.error_message().unwrap().contains("hash mismatch"));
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

        assert!(result.is_success(), "{result:?}");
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

        assert!(result.is_success(), "{result:?}");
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

        assert!(result.is_success(), "{result:?}");
        assert_eq!(result.file_changes()[0].path, "a.txt");
        assert_eq!(result.data["path"], json!("a.txt"));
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

        assert!(!result.is_success());
        assert_eq!(result.data["error_kind"], json!("secret_scan"));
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

        assert!(result.is_success(), "{result:?}");
        assert!(result.output_text().contains("two\nthree"));
        assert!(!result.output_text().contains("four"));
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

        assert!(!result.is_success());
        assert_eq!(result.data["error_kind"], json!("mutation_conflict"));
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

        assert!(result.is_success(), "{result:?}");
        assert!(result.output_text().contains("hello"));
        assert_eq!(result.command_output().unwrap().exit_code, Some(0));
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

        assert!(result.is_success(), "{result:?}");
        assert!(result.output_text().contains("from-hook-env"));
    }

    #[tokio::test]
    async fn run_command_bounds_large_stdout_and_stderr() {
        let dir = tempdir().unwrap();
        let mut config = ToolRuntimeConfig::new(dir.path());
        config.max_command_output_bytes = 64;
        let registry = BuiltInToolRegistry::new(config).unwrap();

        let command = if cfg!(windows) {
            json!([
                "powershell",
                "-NoProfile",
                "-Command",
                "[Console]::Out.Write(('a' * 2048)); [Console]::Error.Write(('b' * 2048))"
            ])
        } else {
            json!([
                "sh",
                "-c",
                "printf '%2048s' '' | tr ' ' a; printf '%2048s' '' | tr ' ' b >&2"
            ])
        };
        let result = registry
            .execute_named("run_command", json!({"command": command, "timeout": 5}))
            .await;

        assert!(result.is_success(), "{result:?}");
        let output = result.command_output().unwrap();
        assert!(output.truncated);
        assert!(output.stdout.contains("omitted"));
        assert!(output.stderr.contains("omitted"));
        assert!(output.stdout.len() < 160);
        assert!(output.stderr.len() < 160);
        assert!(result.data["output_metrics"]["stdout_total_bytes"]
            .as_u64()
            .is_some_and(|bytes| bytes > 64));
        assert!(result.data["output_metrics"]["stderr_total_bytes"]
            .as_u64()
            .is_some_and(|bytes| bytes > 64));
        assert_eq!(result.data["output_metrics"]["stdout_truncated"], true);
        assert_eq!(result.data["output_metrics"]["stderr_truncated"], true);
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

        assert!(result.is_success(), "{result:?}");
        assert!(result.output_text().contains("[file effects]"));
        assert_eq!(result.file_changes().len(), 1);
        assert_eq!(result.file_changes()[0].path, "generated.txt");
        assert!(result.file_changes()[0].before_hash.is_none());
        assert!(result.file_changes()[0].after_hash.is_some());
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

        assert!(!result.is_success());
        assert!(result.command_output().unwrap().timed_out);
        assert!(result
            .command_output()
            .unwrap()
            .stderr
            .contains("process tree"));
        assert!(result
            .error_message()
            .is_some_and(|error| error.contains("process tree")));
    }

    #[tokio::test]
    async fn path_traversal_is_blocked() {
        let dir = tempdir().unwrap();
        let registry = registry(dir.path());

        let result = registry
            .execute_named("read_file", json!({"path": "../outside.txt"}))
            .await;

        assert!(!result.is_success());
        assert!(result
            .error_message()
            .unwrap()
            .contains("outside project root"));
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
                    "input_schema": {"type": "object"},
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

        let plugin_tool = tools
            .iter()
            .find(|tool| tool.name == "example.plugin.echo")
            .expect("plugin tool is registered");
        assert_eq!(plugin_tool.permission_level, PermissionLevel::Read);
        assert_eq!(plugin_tool.side_effects, vec![EngineActionSideEffect::Read]);
        assert_eq!(plugin_tool.capability_tags, vec!["plugin.call".to_owned()]);
        assert_eq!(plugin_tool.engine_id.as_deref(), Some("plugin_mcp"));

        let result = registry
            .execute_named("example.plugin.echo", json!({"text": "hello"}))
            .await;
        assert!(!result.is_success());
        assert!(result
            .error_message()
            .unwrap()
            .contains("plugin tool execution"));
    }

    #[tokio::test]
    async fn generated_tool_conflict_with_core_file_tool_is_skipped() {
        let project = tempdir().unwrap();
        let generated = tempdir().unwrap();
        fs::write(project.path().join("README.md"), "hello from file engine").unwrap();
        write_generated_tool(generated.path(), "read_file", "0.1.0", "ok");

        let mut config = ToolRuntimeConfig::new(project.path());
        config.dynamic_tools = generated_tool_settings(generated.path());
        let registry = ProjectToolRegistry::new(config).await.unwrap();
        let tools = registry.list_tools();

        assert_eq!(
            tools.iter().filter(|tool| tool.name == "read_file").count(),
            1
        );
        let report = registry.engine_load_report();
        assert!(report.conflicts.iter().any(|conflict| {
            conflict.tool_name == "read_file"
                && conflict.existing_owner.as_str() == "file"
                && conflict.skipped_owner.as_str() == "tool"
        }));

        let result = registry
            .execute_named("read_file", json!({"path": "README.md"}))
            .await;
        assert!(result.is_success(), "{result:?}");
        assert!(result.output_text().contains("hello from file engine"));
    }

    #[tokio::test]
    async fn generated_tool_conflict_with_factory_tool_is_reported() {
        let project = tempdir().unwrap();
        let generated = tempdir().unwrap();
        write_generated_tool(
            generated.path(),
            "tool_factory_install",
            "0.1.0",
            "generated-output",
        );

        let mut config = ToolRuntimeConfig::new(project.path());
        config.dynamic_tools = generated_tool_settings(generated.path());
        let registry = ProjectToolRegistry::new(config).await.unwrap();
        let tools = registry.list_tools();

        assert_eq!(
            tools
                .iter()
                .filter(|tool| tool.name == "tool_factory_install")
                .count(),
            1
        );
        let report = registry.engine_load_report();
        assert!(report.conflicts.iter().any(|conflict| {
            conflict.tool_name == "tool_factory_install"
                && conflict.existing_owner.as_str() == "tool"
                && conflict.skipped_owner.as_str() == "tool"
        }));
    }

    #[tokio::test]
    async fn project_registry_invokes_unique_generated_tool_through_tool_engine() {
        let project = tempdir().unwrap();
        let generated = tempdir().unwrap();
        write_generated_tool(
            generated.path(),
            "generated_echo",
            "0.1.0",
            "generated-output",
        );

        let mut config = ToolRuntimeConfig::new(project.path());
        config.dynamic_tools = generated_tool_settings(generated.path());
        let registry = ProjectToolRegistry::new(config).await.unwrap();

        assert!(registry
            .list_tools()
            .iter()
            .any(|tool| tool.name == "generated_echo"));
        let result = registry
            .execute_named("generated_echo", json!({"message": "hello"}))
            .await;
        assert!(result.is_success(), "{result:?}");
        assert!(result.output_text().contains("generated-output"));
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

    #[test]
    fn mcp_tool_definition_includes_phase3_metadata() {
        let definition = mcp_tool_definition(
            "filesystem",
            &McpServerBoundary::default(),
            &json!({
                "name": "read_file",
                "description": "Read file",
                "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}}
            }),
        )
        .expect("mcp tool definition");

        assert_eq!(definition.name, "mcp.filesystem.read_file");
        assert_eq!(definition.permission_level, PermissionLevel::Execute);
        assert_eq!(
            definition.side_effects,
            vec![EngineActionSideEffect::Execute]
        );
        assert_eq!(definition.capability_tags, vec!["plugin.call".to_owned()]);
        assert!(definition.engine_id.is_none());
        assert_eq!(definition.input_schema["type"], "object");
    }

    #[test]
    fn mcp_tool_definition_keeps_untrusted_read_only_tool_execute() {
        let definition = mcp_tool_definition(
            "filesystem",
            &McpServerBoundary::default(),
            &json!({
                "name": "read_file",
                "description": "Read file",
                "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}},
                "annotations": {"readOnlyHint": true, "openWorldHint": false}
            }),
        )
        .expect("mcp tool definition");

        assert_eq!(definition.permission_level, PermissionLevel::Execute);
        assert_eq!(
            definition.side_effects,
            vec![
                EngineActionSideEffect::Execute,
                EngineActionSideEffect::Read
            ]
        );
    }

    #[test]
    fn mcp_tool_definition_maps_trusted_read_only_annotation_to_read_permission() {
        let definition = mcp_tool_definition(
            "filesystem",
            &McpServerBoundary {
                trust: McpServerTrust::Trusted,
                resource_access: Vec::new(),
            },
            &json!({
                "name": "read_file",
                "description": "Read file",
                "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}},
                "annotations": {"readOnlyHint": true, "openWorldHint": false}
            }),
        )
        .expect("mcp tool definition");

        assert_eq!(definition.permission_level, PermissionLevel::Read);
        assert_eq!(definition.side_effects, vec![EngineActionSideEffect::Read]);
        assert_eq!(definition.capability_tags, vec!["plugin.call".to_owned()]);
    }

    #[test]
    fn mcp_tool_definition_uses_resource_access_mapping_for_read_permission() {
        let definition = mcp_tool_definition(
            "filesystem",
            &McpServerBoundary {
                trust: McpServerTrust::Untrusted,
                resource_access: vec![McpResourceAccess {
                    uri_prefix: "file://workspace/".to_owned(),
                    permission_level: PermissionLevel::Read,
                }],
            },
            &json!({
                "name": "read_file",
                "description": "Read file",
                "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}},
                "annotations": {"readOnlyHint": true}
            }),
        )
        .expect("mcp tool definition");

        assert_eq!(definition.permission_level, PermissionLevel::Read);
        assert_eq!(definition.side_effects, vec![EngineActionSideEffect::Read]);
    }

    #[test]
    fn mcp_boundary_rejects_empty_resource_prefix() {
        let dir = tempdir().unwrap();
        let config_path = dir.path().join(".opend").join("mcp.json");
        let server = McpServerConfig {
            name: "filesystem".to_owned(),
            command: "mcp-server-filesystem".to_owned(),
            args: Vec::new(),
            env: BTreeMap::new(),
        };
        let boundary = McpServerBoundary {
            trust: McpServerTrust::Trusted,
            resource_access: vec![McpResourceAccess {
                uri_prefix: " ".to_owned(),
                permission_level: PermissionLevel::Read,
            }],
        };

        let error = validate_mcp_boundary(&config_path, &server, &boundary).unwrap_err();

        assert!(error.to_string().contains("invalid resource_access"));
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
