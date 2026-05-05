//! Built-in local tools for OpenD.

use async_trait::async_trait;
use opend_core::ToolRegistry;
use opend_credentials::redact_text;
use opend_protocol::{
    path_escapes_project_root, ChangeId, CommandOutput, FileChange, McpAdapterConfig,
    McpServerConfig, MutationApplyRequest, MutationApplyResult, MutationOperation, MutationPreview,
    PermissionLevel, PluginEntrypoint, PluginManifest, ToolCall, ToolContext, ToolDefinition,
    ToolResult,
};
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};
use thiserror::Error;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    process::Command,
    time,
};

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

mod command;
mod diff_patch;
mod mcp;
mod path;
mod plugin;
mod schema;

use command::*;
use diff_patch::*;
use mcp::*;
use path::*;
use plugin::*;
use schema::*;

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
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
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
}

impl ToolRuntimeConfig {
    pub fn new(project_root: impl AsRef<Path>) -> Self {
        Self {
            project_root: project_root.as_ref().to_path_buf(),
            max_file_size: DEFAULT_MAX_FILE_SIZE,
            max_output_lines: DEFAULT_MAX_OUTPUT_LINES,
            max_command_output_bytes: DEFAULT_MAX_COMMAND_OUTPUT_BYTES,
            default_command_timeout: Duration::from_secs(DEFAULT_COMMAND_TIMEOUT_SECS),
            denied_command_patterns: vec![
                "rm -rf /".to_owned(),
                "rm -rf ~".to_owned(),
                "sudo rm".to_owned(),
                "mkfs".to_owned(),
                "dd if=".to_owned(),
                "del /f /s /q".to_owned(),
                "format ".to_owned(),
            ],
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProjectToolRegistry {
    built_in: BuiltInToolRegistry,
    plugin_tools: BTreeMap<String, LoadedPluginTool>,
    mcp_servers: BTreeMap<String, LoadedMcpServer>,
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
        Ok(Self {
            built_in,
            plugin_tools,
            mcp_servers,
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
        if let Some(tool) = self.plugin_tools.get(name) {
            return ToolResult::fail(format!(
                "plugin tool execution is not enabled yet: {} from {}",
                tool.definition.name, tool.plugin_id
            ));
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
}

#[async_trait]
impl ToolRegistry for ProjectToolRegistry {
    fn list_tools(&self) -> Vec<ToolDefinition> {
        self.definitions.values().cloned().collect()
    }

    async fn execute(&self, _ctx: ToolContext, call: ToolCall) -> ToolResult {
        self.execute_named(&call.name, call.arguments).await
    }
}

#[derive(Clone, Debug)]
pub struct BuiltInToolRegistry {
    validator: PathValidator,
    config: ToolRuntimeConfig,
    definitions: BTreeMap<String, ToolDefinition>,
}

impl BuiltInToolRegistry {
    pub fn new(config: ToolRuntimeConfig) -> ToolsResult<Self> {
        let ignore = OpenDIgnore::find_and_load(&config.project_root);
        let validator = PathValidator::new(&config.project_root, ignore)?;
        let definitions = core_tool_definitions()
            .into_iter()
            .map(|definition| (definition.name.clone(), definition))
            .collect();

        Ok(Self {
            validator,
            config,
            definitions,
        })
    }

    pub async fn execute_named(&self, name: &str, arguments: Value) -> ToolResult {
        match name {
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
            "run_command" => self.run_command(&arguments).await,
            _ => ToolResult::fail(format!("Tool not found: {name}")),
        }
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
        if let Some(parent) = prepared.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("failed to create parent directory: {error}"))?;
        }
        fs::write(&prepared.path, &prepared.updated)
            .map_err(|error| format!("failed to write file: {error}"))?;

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
            return ToolResult::fail(format!("file does not exist: {path_arg}"));
        }
        if path.is_dir() {
            return ToolResult::fail(format!("path is a directory: {path_arg}"));
        }

        let file_size = match path.metadata() {
            Ok(metadata) => metadata.len(),
            Err(error) => return ToolResult::fail(format!("failed to stat file: {error}")),
        };
        if file_size > self.config.max_file_size && start_line.is_none() && end_line.is_none() {
            return ToolResult::fail(format!(
                "file is too large ({file_size} bytes, limit {} bytes); use start_line/end_line",
                self.config.max_file_size
            ));
        }

        let content = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) => return ToolResult::fail(format!("failed to read file: {error}")),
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
            expected_hash: optional_str(arguments, "expected_hash").map(ToOwned::to_owned),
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
            expected_hash: optional_str(arguments, "expected_hash").map(ToOwned::to_owned),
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
        let expected_hash = optional_str(arguments, "expected_hash")
            .or_else(|| optional_str(arguments, "before_hash"));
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

        let original = if path.exists() {
            fs::read_to_string(&path).map_err(|error| format!("failed to read file: {error}"))?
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
            before_hash,
            after_hash,
            diff,
        };

        Ok(PreparedMutation {
            path,
            updated,
            output: if preview.diff.is_empty() {
                output
            } else {
                format!("{output}\n\n{}", preview.diff)
            },
            preview,
        })
    }

    async fn run_command(&self, arguments: &Value) -> ToolResult {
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

        let mut command = match build_command(arguments, shell) {
            Ok(command) => command,
            Err(error) => return ToolResult::fail(error),
        };
        command.current_dir(&cwd);
        command.kill_on_drop(true);
        command.stdin(std::process::Stdio::null());
        command.stdout(std::process::Stdio::piped());
        command.stderr(std::process::Stdio::piped());

        let result = match time::timeout(Duration::from_secs(timeout_secs), command.output()).await
        {
            Ok(Ok(output)) => {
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
                } else {
                    None
                };
                (success, text, error_hint, command_output)
            }
            Ok(Err(error)) => {
                return ToolResult::fail(format!("failed to execute command: {error}"));
            }
            Err(_) => {
                let command_output = CommandOutput {
                    stdout: String::new(),
                    stderr: String::new(),
                    exit_code: None,
                    timed_out: true,
                    truncated: false,
                };
                (
                    false,
                    format!("command timed out after {timeout_secs} seconds"),
                    Some("command timed out".to_owned()),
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

#[async_trait]
impl ToolRegistry for BuiltInToolRegistry {
    fn list_tools(&self) -> Vec<ToolDefinition> {
        self.definitions.values().cloned().collect()
    }

    async fn execute(&self, _ctx: ToolContext, call: ToolCall) -> ToolResult {
        self.execute_named(&call.name, call.arguments).await
    }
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
    serde_json::from_value(arguments.clone()).map_err(|error| {
        Box::new(ToolResult::fail(format!(
            "invalid mutation request: {error}"
        )))
    })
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

#[cfg(test)]
mod tests;
