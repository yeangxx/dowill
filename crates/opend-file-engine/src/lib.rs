//! System file engine for OpenD.
//!
//! This crate owns project file policy, model-facing reads, text mutations,
//! command file-effect observation, and document refinement. The Tool Engine
//! composes this engine for file-class tools instead of reimplementing file
//! authority itself.

mod document;

pub use document::{read_document_tool_schema, DocumentRuntimeConfig, DocumentTool};

use opend_protocol::{
    ArtifactRef, ChangeId, EngineArtifact, EngineResult, FileChange, MutationApplyRequest,
    MutationApplyResult, MutationOperation, MutationPreview,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;
use thiserror::Error;

pub type FileEngineResult<T> = Result<T, FileEngineError>;

pub const DEFAULT_MAX_FILE_SIZE: u64 = 1_000_000;
pub const DEFAULT_MAX_OUTPUT_LINES: usize = 200;
pub const DEFAULT_ARTIFACT_READ_CHUNK_MAX_BYTES: usize = 1024 * 1024;
pub const DEFAULT_ARTIFACT_APPEND_CHUNK_MAX_BYTES: usize = 1024 * 1024;
pub const DEFAULT_SINGLE_ARTIFACT_MAX_BYTES: u64 = 50 * 1024 * 1024;
pub const DEFAULT_SESSION_ARTIFACT_QUOTA_BYTES: u64 = 256 * 1024 * 1024;
pub const DEFAULT_TOTAL_ARTIFACT_QUOTA_BYTES: u64 = 2 * 1024 * 1024 * 1024;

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
pub enum FileEngineError {
    #[error("path cannot be resolved: {0}")]
    PathResolution(String),
    #[error("path is outside project root: {path} is not within {root}")]
    OutsideProject { path: String, root: String },
    #[error("path is ignored by .opendignore: {0}")]
    Ignored(String),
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
pub struct PathPolicy {
    project_root: PathBuf,
    ignore: OpenDIgnore,
    allow_outside_project: bool,
}

impl PathPolicy {
    pub fn new(project_root: impl AsRef<Path>, ignore: OpenDIgnore) -> FileEngineResult<Self> {
        let project_root = project_root.as_ref().canonicalize().map_err(|_| {
            FileEngineError::PathResolution(project_root.as_ref().display().to_string())
        })?;
        Ok(Self {
            project_root,
            ignore,
            allow_outside_project: false,
        })
    }

    pub fn validate(
        &self,
        path: impl AsRef<Path>,
        check_ignore: bool,
    ) -> FileEngineResult<PathBuf> {
        let path = path.as_ref();
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.project_root.join(path)
        };
        let resolved = normalize_path(candidate)?;

        if !self.allow_outside_project && !path_starts_with(&resolved, &self.project_root) {
            return Err(FileEngineError::OutsideProject {
                path: resolved.display().to_string(),
                root: self.project_root.display().to_string(),
            });
        }

        if check_ignore {
            if let Ok(relative) = resolved.strip_prefix(&self.project_root) {
                if self.ignore.is_ignored(relative) {
                    return Err(FileEngineError::Ignored(normalize_separators(relative)));
                }
            }
        }

        Ok(resolved)
    }

    pub fn validate_for_write(&self, path: impl AsRef<Path>) -> FileEngineResult<PathBuf> {
        let path = path.as_ref();
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.project_root.join(path)
        };
        let resolved = normalize_writable_path(candidate)?;

        if !self.allow_outside_project && !path_starts_with(&resolved, &self.project_root) {
            return Err(FileEngineError::OutsideProject {
                path: resolved.display().to_string(),
                root: self.project_root.display().to_string(),
            });
        }

        if let Ok(relative) = resolved.strip_prefix(&self.project_root) {
            if self.ignore.is_ignored(relative) {
                return Err(FileEngineError::Ignored(normalize_separators(relative)));
            }
        }

        Ok(resolved)
    }

    pub fn project_root(&self) -> &Path {
        &self.project_root
    }

    pub fn display_path(&self, path: impl AsRef<Path>) -> String {
        path.as_ref()
            .strip_prefix(&self.project_root)
            .map(normalize_separators)
            .unwrap_or_else(|_| normalize_separators(path.as_ref()))
    }

    pub fn ignore(&self) -> &OpenDIgnore {
        &self.ignore
    }
}

#[derive(Clone, Debug)]
pub struct FileEngineConfig {
    pub project_root: PathBuf,
    pub max_file_size: u64,
    pub max_output_lines: usize,
    pub session_root: Option<PathBuf>,
    pub artifacts: ArtifactRuntimeConfig,
}

impl FileEngineConfig {
    pub fn new(project_root: impl AsRef<Path>) -> Self {
        Self {
            project_root: project_root.as_ref().to_path_buf(),
            max_file_size: DEFAULT_MAX_FILE_SIZE,
            max_output_lines: DEFAULT_MAX_OUTPUT_LINES,
            session_root: None,
            artifacts: ArtifactRuntimeConfig::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactRuntimeConfig {
    pub read_chunk_max_bytes: usize,
    pub append_chunk_max_bytes: usize,
    pub single_artifact_max_bytes: u64,
    pub per_session_quota_bytes: u64,
    pub total_quota_bytes: u64,
}

impl Default for ArtifactRuntimeConfig {
    fn default() -> Self {
        Self {
            read_chunk_max_bytes: DEFAULT_ARTIFACT_READ_CHUNK_MAX_BYTES,
            append_chunk_max_bytes: DEFAULT_ARTIFACT_APPEND_CHUNK_MAX_BYTES,
            single_artifact_max_bytes: DEFAULT_SINGLE_ARTIFACT_MAX_BYTES,
            per_session_quota_bytes: DEFAULT_SESSION_ARTIFACT_QUOTA_BYTES,
            total_quota_bytes: DEFAULT_TOTAL_ARTIFACT_QUOTA_BYTES,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ArtifactManifest {
    schema_version: u32,
    session_id: String,
    #[serde(default)]
    artifacts: Vec<ArtifactManifestEntry>,
    updated_at_unix_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ArtifactManifestEntry {
    reference: ArtifactRef,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceFileEntry {
    pub name: String,
    pub path: String,
    pub directory: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceFileContent {
    pub path: String,
    pub content: String,
    pub hash: String,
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

#[derive(Clone, Debug)]
pub struct FileEngine {
    policy: PathPolicy,
    config: FileEngineConfig,
}

impl FileEngine {
    pub fn new(config: FileEngineConfig) -> FileEngineResult<Self> {
        let ignore = OpenDIgnore::find_and_load(&config.project_root);
        let policy = PathPolicy::new(&config.project_root, ignore)?;
        Ok(Self { policy, config })
    }

    pub fn project_root(&self) -> &Path {
        self.policy.project_root()
    }

    pub fn display_path(&self, path: impl AsRef<Path>) -> String {
        self.policy.display_path(path)
    }

    fn write_artifact_bytes(
        &self,
        session_id: &opend_protocol::SessionId,
        bytes: &[u8],
        mime_type: &str,
        preview: Option<String>,
        origin: Option<String>,
        trust: Option<String>,
    ) -> Result<ArtifactRef, String> {
        let session_root = self
            .config
            .session_root
            .as_ref()
            .ok_or_else(|| "artifact store is not configured".to_owned())?;
        write_session_artifact(ArtifactWriteRequest {
            session_root,
            session_id,
            bytes,
            mime_type,
            preview,
            origin,
            trust,
            config: &self.config.artifacts,
        })
    }

    fn read_artifact_bytes(
        &self,
        session_id: &opend_protocol::SessionId,
        uri: &str,
    ) -> Result<Vec<u8>, String> {
        let session_root = self
            .config
            .session_root
            .as_ref()
            .ok_or_else(|| "artifact store is not configured".to_owned())?;
        read_session_artifact(session_root, session_id, uri, &self.config.artifacts)
    }

    pub fn read_workspace_file(&self, path_arg: &str) -> Result<WorkspaceFileContent, String> {
        let path = self
            .policy
            .validate(path_arg, true)
            .map_err(|error| format!("path safety check failed: {error}"))?;
        if !path.is_file() {
            return Err(format!("path is not a file: {path_arg}"));
        }
        let content =
            fs::read_to_string(&path).map_err(|error| format!("failed to read file: {error}"))?;
        let hash = sha256_hex(content.as_bytes());
        Ok(WorkspaceFileContent {
            path: self.policy.display_path(&path),
            content,
            hash,
        })
    }

    pub fn list_workspace_files(
        &self,
        path_arg: Option<&str>,
    ) -> Result<Vec<WorkspaceFileEntry>, String> {
        let path_arg = path_arg.unwrap_or(".");
        let dir = self
            .policy
            .validate(path_arg, true)
            .map_err(|error| format!("path safety check failed: {error}"))?;
        if !dir.is_dir() {
            return Err(format!("path is not a directory: {path_arg}"));
        }

        let mut entries = Vec::new();
        let read_dir =
            fs::read_dir(&dir).map_err(|error| format!("failed to list directory: {error}"))?;
        for entry in read_dir {
            let entry =
                entry.map_err(|error| format!("failed to read directory entry: {error}"))?;
            let path = entry.path();
            if self.should_skip_path(&path, &dir) {
                continue;
            }
            entries.push(WorkspaceFileEntry {
                name: entry.file_name().to_string_lossy().to_string(),
                path: self.policy.display_path(&path),
                directory: path.is_dir(),
            });
        }
        entries.sort_by_key(|entry| (!entry.directory, entry.name.clone()));
        Ok(entries)
    }

    pub fn search_workspace_entries(
        &self,
        query: &str,
        max_depth: u32,
        max_results: usize,
    ) -> Result<Vec<WorkspaceFileEntry>, String> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let query_lower = query.to_lowercase();
        let root = self.policy.project_root().to_path_buf();
        let mut results = Vec::new();
        let mut stack = vec![(root.clone(), 0u32)];

        while let Some((dir, depth)) = stack.pop() {
            if depth > max_depth {
                continue;
            }
            let Ok(read_dir) = fs::read_dir(&dir) else {
                continue;
            };
            let mut dir_entries = read_dir.filter_map(Result::ok).collect::<Vec<_>>();
            dir_entries.sort_by_key(|entry| entry.file_name());
            for entry in dir_entries {
                let path = entry.path();
                if self.should_skip_path(&path, &root) {
                    continue;
                }
                let file_name = entry.file_name();
                let file_name_text = file_name.to_string_lossy();
                if file_name_text.to_lowercase().contains(&query_lower) {
                    results.push(WorkspaceFileEntry {
                        name: file_name_text.to_string(),
                        path: self.policy.display_path(&path),
                        directory: path.is_dir(),
                    });
                    if results.len() >= max_results {
                        results.sort_by(|left, right| left.path.cmp(&right.path));
                        return Ok(results);
                    }
                }
                if path.is_dir() {
                    stack.push((path, depth + 1));
                }
            }
        }

        results.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(results)
    }

    pub fn read_file_tool(&self, arguments: &Value) -> EngineResult {
        let path_arg = match required_str(arguments, "path") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let start_line = optional_usize(arguments, "start_line");
        let end_line = optional_usize(arguments, "end_line");

        let path = match self.policy.validate(path_arg, true) {
            Ok(path) => path,
            Err(error) => return EngineResult::fail(format!("path safety check failed: {error}")),
        };
        if !path.exists() {
            return fail_with_kind("not_found", format!("file does not exist: {path_arg}"));
        }
        if path.is_dir() {
            return fail_with_kind("invalid_input", format!("path is a directory: {path_arg}"));
        }

        let file_size = match path.metadata() {
            Ok(metadata) => metadata.len(),
            Err(error) => return fail_with_kind("io", format!("failed to stat file: {error}")),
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

        let prefix = match read_file_prefix(&path, 8 * 1024) {
            Ok(bytes) => bytes,
            Err(error) => return fail_with_kind("io", format!("failed to read file: {error}")),
        };
        if looks_binary(&prefix) {
            return fail_with_kind(
                "binary_file",
                format!("file appears to be binary; text read is refused: {path_arg}"),
            );
        }

        let display_path = self.policy.display_path(&path);
        if start_line.is_some() || end_line.is_some() {
            let range = match read_text_line_range(&path, start_line, end_line) {
                Ok(range) => range,
                Err(error) => return fail_with_kind("io", error),
            };
            return ok_with_metadata(
                format!(
                    "[file: {path_arg}, lines {}-{} / {}]\n{}",
                    range.start, range.end, range.total_lines, range.selected
                )
                .trim_end()
                .to_owned(),
                json!({"path": display_path, "total_lines": range.total_lines}),
            );
        }

        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => return fail_with_kind("io", format!("failed to read file: {error}")),
        };
        let content = match String::from_utf8(bytes) {
            Ok(content) => content,
            Err(error) => {
                return fail_with_kind(
                    "non_utf8_text",
                    format!("file is not valid UTF-8 text: {error}"),
                )
            }
        };
        let lines = content.lines().collect::<Vec<_>>();
        let total_lines = lines.len();
        let output = if total_lines > self.config.max_output_lines {
            let shown = lines
                .iter()
                .take(self.config.max_output_lines)
                .copied()
                .collect::<Vec<_>>()
                .join("\n");
            format!(
                "[file: {path_arg}, showing first {} of {total_lines} lines]\n{shown}\n... truncated; use start_line/end_line",
                self.config.max_output_lines
            )
        } else {
            format!("[file: {path_arg}, {total_lines} lines]\n{content}")
        };

        ok_with_metadata(
            output.trim_end().to_owned(),
            json!({"path": display_path, "total_lines": total_lines}),
        )
    }

    pub fn list_directory_tool(&self, arguments: &Value) -> EngineResult {
        let path_arg = optional_str(arguments, "path").unwrap_or(".");
        let recursive = optional_bool(arguments, "recursive").unwrap_or(false);
        let max_entries = optional_usize(arguments, "max_entries").unwrap_or(200);

        let path = match self.policy.validate(path_arg, true) {
            Ok(path) => path,
            Err(error) => return EngineResult::fail(format!("path safety check failed: {error}")),
        };
        if !path.exists() {
            return EngineResult::fail(format!("directory does not exist: {path_arg}"));
        }
        if !path.is_dir() {
            return EngineResult::fail(format!("path is not a directory: {path_arg}"));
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
            json!({"path": self.policy.display_path(&path), "entry_count": count}),
        )
    }

    pub fn find_files_tool(&self, arguments: &Value) -> EngineResult {
        let pattern = match required_str(arguments, "pattern") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let path_arg = optional_str(arguments, "path").unwrap_or(".");
        let max_results = optional_usize(arguments, "max_results").unwrap_or(100);

        let root = match self.policy.validate(path_arg, false) {
            Ok(path) => path,
            Err(error) => return EngineResult::fail(format!("path safety check failed: {error}")),
        };
        if !root.is_dir() {
            return EngineResult::fail(format!("path is not a directory: {path_arg}"));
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

    pub fn search_files_tool(&self, arguments: &Value) -> EngineResult {
        let pattern = match required_str(arguments, "pattern") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let path_arg = optional_str(arguments, "path").unwrap_or(".");
        let include = optional_str(arguments, "include");
        let max_results = optional_usize(arguments, "max_results").unwrap_or(50);

        let regex = match Regex::new(pattern) {
            Ok(regex) => regex,
            Err(error) => return EngineResult::fail(format!("invalid regex: {error}")),
        };
        let root = match self.policy.validate(path_arg, true) {
            Ok(path) => path,
            Err(error) => return EngineResult::fail(format!("path safety check failed: {error}")),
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
            return EngineResult::fail(format!("path does not exist: {path_arg}"));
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
                    let display_path = self.policy.display_path(&file);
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

    pub fn show_diff_tool(&self, arguments: &Value) -> EngineResult {
        let path_arg = match required_str(arguments, "path") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let new_text =
            optional_str(arguments, "new_text").or_else(|| optional_str(arguments, "content"));
        let new_path_arg = optional_str(arguments, "new_path");
        let context_lines = optional_usize(arguments, "context_lines").unwrap_or(3);

        let path = match self.policy.validate(path_arg, true) {
            Ok(path) => path,
            Err(error) => return EngineResult::fail(format!("path safety check failed: {error}")),
        };
        let _old = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) => return EngineResult::fail(format!("failed to read file: {error}")),
        };
        let new_content = if let Some(new_text) = new_text {
            new_text.to_owned()
        } else if let Some(new_path_arg) = new_path_arg {
            let new_path = match self.policy.validate(new_path_arg, true) {
                Ok(path) => path,
                Err(error) => {
                    return EngineResult::fail(format!("path safety check failed: {error}"))
                }
            };
            match fs::read_to_string(&new_path) {
                Ok(content) => content,
                Err(error) => {
                    return EngineResult::fail(format!("failed to read comparison file: {error}"))
                }
            }
        } else {
            return EngineResult::fail("new_text or new_path is required");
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
            Ok(preview) if preview.diff.is_empty() => EngineResult::ok("no differences"),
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
                        "path": self.policy.display_path(&path),
                    }),
                )
            }
            Err(error) => EngineResult::fail(error),
        }
    }

    pub fn write_file_tool(&self, arguments: &Value) -> EngineResult {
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

    pub fn append_file_tool(&self, arguments: &Value) -> EngineResult {
        let path_arg = match required_str(arguments, "path") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let content = match required_str(arguments, "content") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let expected_hash =
            optional_non_empty_str(arguments, "expected_hash").map(ToOwned::to_owned);
        let reset = optional_bool(arguments, "reset").unwrap_or(false);
        let path = match self.policy.validate_for_write(path_arg) {
            Ok(path) => path,
            Err(error) => {
                return EngineResult::fail(format!("path safety check failed: {error}"));
            }
        };
        if let Some(kind) = secret_scan_added_text(content) {
            return EngineResult::fail(format!(
                "secret_scan_blocked: refusing to write possible {kind}"
            ));
        }
        let before_hash = if path.exists() {
            match sha256_file_hex(&path) {
                Ok(hash) => Some(hash),
                Err(error) => return EngineResult::fail(format!("failed to hash file: {error}")),
            }
        } else {
            None
        };
        if let Some(expected_hash) = expected_hash.as_deref() {
            if before_hash.as_deref() != Some(expected_hash) {
                return EngineResult::fail(format!(
                    "hash mismatch for {path_arg}: expected {expected_hash}, found {}",
                    before_hash.as_deref().unwrap_or("<missing>")
                ));
            }
        }
        if let Some(parent) = path.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                return EngineResult::fail(format!("failed to create parent directory: {error}"));
            }
        }
        let write_result = if reset {
            fs::write(&path, content)
        } else {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .and_then(|mut file| file.write_all(content.as_bytes()))
        };
        if let Err(error) = write_result {
            return EngineResult::fail(format!("failed to append file: {error}"));
        }
        let after_hash = match sha256_file_hex(&path) {
            Ok(hash) => hash,
            Err(error) => return EngineResult::fail(format!("failed to hash file: {error}")),
        };
        let display_path = self.policy.display_path(&path);
        let changed = before_hash.as_deref() != Some(after_hash.as_str());
        let preview = truncate_chars(content, 1_000);
        let file_change = FileChange {
            id: ChangeId::new(),
            path: display_path.clone(),
            before_hash: before_hash.clone(),
            after_hash: Some(after_hash.clone()),
            diff: None,
            diff_ref: None,
            diff_truncated: false,
        };
        EngineResult::ok(format!(
            "appended {} bytes to {display_path}",
            content.len()
        ))
        .with_data(json!({
            "path": display_path,
            "changed": changed,
            "before_hash": before_hash,
            "after_hash": after_hash,
            "appended_bytes": content.len(),
            "reset": reset,
            "preview": preview,
        }))
        .with_file_change(file_change)
    }

    pub fn artifact_append_tool(
        &self,
        session_id: &opend_protocol::SessionId,
        arguments: &Value,
    ) -> EngineResult {
        let content = match required_str(arguments, "content") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        if content.len() > self.config.artifacts.append_chunk_max_bytes {
            return EngineResult::fail(format!(
                "artifact chunk exceeds append limit: requested {} bytes, limit {} bytes",
                content.len(),
                self.config.artifacts.append_chunk_max_bytes
            ));
        }
        let reset = optional_bool(arguments, "reset").unwrap_or(false);
        let finalize = optional_bool(arguments, "finalize").unwrap_or(false);
        let mime_type = optional_non_empty_str(arguments, "mime_type").unwrap_or("text/plain");
        let existing_uri = optional_non_empty_str(arguments, "artifact_uri")
            .or_else(|| optional_non_empty_str(arguments, "uri"));
        if reset || existing_uri.is_some_and(is_staging_artifact_uri) {
            let session_root = match self.config.session_root.as_ref() {
                Some(root) => root,
                None => return EngineResult::fail("artifact store is not configured"),
            };
            let staging_uri = if reset {
                let handle = staging_handle(content.as_bytes());
                staging_artifact_uri(session_id, &handle)
            } else {
                existing_uri.unwrap_or_default().to_owned()
            };
            let handle = match staging_handle_for_session(session_id, &staging_uri) {
                Ok(handle) => handle,
                Err(error) => return EngineResult::fail(error),
            };
            let total_bytes = match append_staging_artifact(
                session_root,
                session_id,
                &handle,
                content.as_bytes(),
                reset,
                &self.config.artifacts,
            ) {
                Ok(total) => total,
                Err(error) => return EngineResult::fail(error),
            };
            if finalize {
                let bytes = match read_staging_artifact(session_root, session_id, &handle) {
                    Ok(bytes) => bytes,
                    Err(error) => return EngineResult::fail(error),
                };
                let preview_text = String::from_utf8_lossy(&bytes);
                return match self.write_artifact_bytes(
                    session_id,
                    &bytes,
                    mime_type,
                    Some(truncate_chars(preview_text.as_ref(), 1_000)),
                    Some("model".to_owned()),
                    Some("trusted".to_owned()),
                ) {
                    Ok(reference) => {
                        let _ = remove_staging_artifact(session_root, session_id, &handle);
                        let artifact_uri = reference.uri.clone();
                        let data = json!({
                            "artifact_ref": artifact_ref_data(&reference),
                            "artifact_uri": artifact_uri,
                            "finalized": true,
                            "total_bytes": total_bytes,
                            "appended_bytes": content.len(),
                        });
                        artifact_result("artifact finalized", reference).with_data(data)
                    }
                    Err(error) => EngineResult::fail(error),
                };
            }

            return EngineResult::ok("artifact chunk staged").with_data(json!({
                "artifact_uri": staging_uri,
                "append_handle": handle,
                "finalized": false,
                "total_bytes": total_bytes,
                "appended_bytes": content.len(),
            }));
        }
        let mut bytes = if reset {
            Vec::new()
        } else if let Some(uri) = existing_uri {
            match self.read_artifact_bytes(session_id, uri) {
                Ok(bytes) => bytes,
                Err(error) => return EngineResult::fail(error),
            }
        } else {
            return EngineResult::fail("artifact_uri is required unless reset=true");
        };
        bytes.extend_from_slice(content.as_bytes());
        let preview_text = String::from_utf8_lossy(&bytes);
        match self.write_artifact_bytes(
            session_id,
            &bytes,
            mime_type,
            Some(truncate_chars(preview_text.as_ref(), 1_000)),
            Some("model".to_owned()),
            Some("trusted".to_owned()),
        ) {
            Ok(reference) => artifact_result("artifact chunk stored", reference),
            Err(error) => EngineResult::fail(error),
        }
    }

    pub fn write_file_from_ref_tool(
        &self,
        session_id: &opend_protocol::SessionId,
        arguments: &Value,
    ) -> EngineResult {
        let path_arg = match required_str(arguments, "path") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let uri = match content_ref_uri(arguments, "content_ref") {
            Ok(uri) => uri,
            Err(result) => return *result,
        };
        let bytes = match self.read_artifact_bytes(session_id, &uri) {
            Ok(bytes) => bytes,
            Err(error) => return EngineResult::fail(error),
        };
        let content = match String::from_utf8(bytes) {
            Ok(content) => content,
            Err(error) => return EngineResult::fail(format!("content_ref is not UTF-8: {error}")),
        };
        let request = MutationApplyRequest {
            path: path_arg.to_owned(),
            mutation: MutationOperation::Write { content },
            expected_hash: optional_non_empty_str(arguments, "expected_hash")
                .map(ToOwned::to_owned),
            context_lines: Some(3),
        };
        self.apply_mutation_tool_result(&request)
    }

    pub fn register_file_artifact_tool(
        &self,
        session_id: &opend_protocol::SessionId,
        arguments: &Value,
    ) -> EngineResult {
        let path_arg = match required_str(arguments, "path") {
            Ok(value) => value,
            Err(result) => return *result,
        };
        let path = match self.policy.validate(path_arg, false) {
            Ok(path) => path,
            Err(error) => return EngineResult::fail(format!("path safety check failed: {error}")),
        };
        if !path.is_file() {
            return EngineResult::fail(format!("path is not a file: {path_arg}"));
        }
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => return EngineResult::fail(format!("failed to read file: {error}")),
        };
        let mime_type = optional_non_empty_str(arguments, "mime_type")
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| mime_type_for_path(&path).to_owned());
        match self.write_artifact_bytes(
            session_id,
            &bytes,
            &mime_type,
            None,
            Some("tool".to_owned()),
            Some("trusted".to_owned()),
        ) {
            Ok(reference) => artifact_result("file artifact registered", reference).with_effect(
                opend_protocol::EngineEffect::ReadPath {
                    path: self.policy.display_path(&path),
                },
            ),
            Err(error) => EngineResult::fail(error),
        }
    }

    pub fn edit_file_tool(&self, arguments: &Value) -> EngineResult {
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

    pub fn apply_patch_tool(&self, arguments: &Value) -> EngineResult {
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

    pub fn preview_mutation_tool(&self, arguments: &Value) -> EngineResult {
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
            Err(error) => EngineResult::fail(error),
        }
    }

    pub fn apply_mutation_tool(&self, arguments: &Value) -> EngineResult {
        let request = match mutation_request_from_value(arguments) {
            Ok(request) => request,
            Err(result) => return *result,
        };
        self.apply_mutation_tool_result(&request)
    }

    pub fn apply_mutation_tool_result(&self, request: &MutationApplyRequest) -> EngineResult {
        match self.apply_mutation_request(request) {
            Ok(result) => {
                let data = json!({
                    "path": result.preview.path,
                    "changed": result.preview.changed,
                    "before_hash": result.preview.before_hash,
                    "after_hash": result.preview.after_hash,
                    "diff": result.preview.diff,
                });
                EngineResult::ok(result.output)
                    .with_data(data)
                    .with_file_change(result.file_change)
            }
            Err(error) => EngineResult::fail(error),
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
        commit_prepared_mutation(&prepared)?;

        Ok(MutationApplyResult {
            output: prepared.output,
            preview: preview.clone(),
            file_change: FileChange {
                id: ChangeId::new(),
                path: preview.path.clone(),
                before_hash: Some(preview.before_hash.clone()),
                after_hash: Some(preview.after_hash.clone()),
                diff: Some(preview.diff.clone()),
                diff_ref: None,
                diff_truncated: false,
            },
        })
    }

    pub fn resolve_cwd(&self, cwd_arg: Option<&str>) -> Result<PathBuf, String> {
        let cwd = cwd_arg.unwrap_or(".");
        let path = match self.policy.validate(cwd, false) {
            Ok(path) => path,
            Err(error) => return Err(format!("cwd safety check failed: {error}")),
        };
        if !path.is_dir() {
            return Err(format!("cwd is not a directory: {cwd}"));
        }
        Ok(path)
    }

    pub fn capture_workspace_effect_snapshot(
        &self,
        root: &Path,
    ) -> BTreeMap<String, FileEffectEntry> {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let mut files = BTreeMap::new();
        let mut visited = 0usize;
        self.walk_files(&root, &root, &mut |file| {
            if visited >= 512 {
                return false;
            }
            visited += 1;
            let Ok(metadata) = file.metadata() else {
                return true;
            };
            if metadata.len() > self.config.max_file_size {
                return true;
            }
            let Ok(hash) = file_sha256_hex(file) else {
                return true;
            };
            files.insert(
                self.policy.display_path(file),
                FileEffectEntry {
                    hash,
                    size: metadata.len(),
                },
            );
            true
        });
        files
    }

    pub fn file_changes_between_snapshots(
        &self,
        before: &BTreeMap<String, FileEffectEntry>,
        after: &BTreeMap<String, FileEffectEntry>,
    ) -> Vec<FileChange> {
        let mut changes = Vec::new();
        for (path, after_entry) in after {
            match before.get(path) {
                Some(before_entry) if before_entry.hash == after_entry.hash => {}
                Some(before_entry) => changes.push(FileChange {
                    id: ChangeId::new(),
                    path: path.clone(),
                    before_hash: Some(before_entry.hash.clone()),
                    after_hash: Some(after_entry.hash.clone()),
                    diff: None,
                    diff_ref: None,
                    diff_truncated: false,
                }),
                None => changes.push(FileChange {
                    id: ChangeId::new(),
                    path: path.clone(),
                    before_hash: None,
                    after_hash: Some(after_entry.hash.clone()),
                    diff: None,
                    diff_ref: None,
                    diff_truncated: false,
                }),
            }
            if changes.len() >= 100 {
                return changes;
            }
        }
        for (path, before_entry) in before {
            if !after.contains_key(path) {
                changes.push(FileChange {
                    id: ChangeId::new(),
                    path: path.clone(),
                    before_hash: Some(before_entry.hash.clone()),
                    after_hash: None,
                    diff: None,
                    diff_ref: None,
                    diff_truncated: false,
                });
                if changes.len() >= 100 {
                    break;
                }
            }
        }
        changes
    }

    fn prepare_mutation(&self, request: &MutationApplyRequest) -> Result<PreparedMutation, String> {
        let path = match request.mutation {
            MutationOperation::Write { .. } => self
                .policy
                .validate_for_write(&request.path)
                .map_err(|error| format!("path safety check failed: {error}"))?,
            MutationOperation::Replace { .. } | MutationOperation::Patch { .. } => self
                .policy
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
        let display_path = self.policy.display_path(&path);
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
            &display_path,
            &display_path,
            context_lines,
        );
        if let Some(reason) = secret_scan_diff(&diff) {
            return Err(format!(
                "secret_scan: refusing to write likely secret material ({reason})"
            ));
        }
        let after_hash = sha256_hex(updated.as_bytes());
        let preview = MutationPreview {
            path: display_path,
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

    fn should_skip_path(&self, path: &Path, base: &Path) -> bool {
        let relative = path.strip_prefix(base).unwrap_or(path);
        if relative
            .components()
            .any(|part| ALWAYS_SKIP_DIRS.contains(&part.as_os_str().to_string_lossy().as_ref()))
        {
            return true;
        }
        if let Ok(project_relative) = path.strip_prefix(self.policy.project_root()) {
            return self.policy.ignore().is_ignored(project_relative);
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEffectEntry {
    pub hash: String,
    pub size: u64,
}

#[derive(Clone, Debug)]
struct LineRangeRead {
    start: usize,
    end: usize,
    total_lines: usize,
    selected: String,
}

fn required_str<'a>(arguments: &'a Value, key: &str) -> Result<&'a str, Box<EngineResult>> {
    optional_str(arguments, key).ok_or_else(|| {
        Box::new(EngineResult::fail(format!(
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

fn content_ref_uri(arguments: &Value, key: &str) -> Result<String, Box<EngineResult>> {
    let Some(value) = arguments.get(key) else {
        return Err(Box::new(EngineResult::fail(format!(
            "missing required argument: {key}"
        ))));
    };
    if let Some(uri) = value
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Ok(uri.to_owned());
    }
    if let Some(uri) = value
        .as_object()
        .and_then(|object| object.get("uri"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Ok(uri.to_owned());
    }
    Err(Box::new(EngineResult::fail(format!(
        "{key} must be an artifact URI string or object with uri"
    ))))
}

fn mutation_request_from_value(
    arguments: &Value,
) -> Result<MutationApplyRequest, Box<EngineResult>> {
    let mut request: MutationApplyRequest =
        serde_json::from_value(arguments.clone()).map_err(|error| {
            Box::new(EngineResult::fail(format!(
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

fn ok_with_metadata(output: String, metadata: Value) -> EngineResult {
    EngineResult::ok(output).with_data(metadata)
}

fn fail_with_kind(kind: &'static str, error: impl Into<String>) -> EngineResult {
    EngineResult::fail(error).with_data(json!({"error_kind": kind}))
}

fn artifact_result(summary: &str, reference: ArtifactRef) -> EngineResult {
    EngineResult::ok(summary)
        .with_data(json!({ "artifact_ref": reference }))
        .with_artifact(EngineArtifact::ArtifactRef { reference })
}

fn artifact_ref_data(reference: &ArtifactRef) -> Value {
    serde_json::to_value(reference).unwrap_or(Value::Null)
}

struct ArtifactWriteRequest<'a> {
    session_root: &'a Path,
    session_id: &'a opend_protocol::SessionId,
    bytes: &'a [u8],
    mime_type: &'a str,
    preview: Option<String>,
    origin: Option<String>,
    trust: Option<String>,
    config: &'a ArtifactRuntimeConfig,
}

fn write_session_artifact(request: ArtifactWriteRequest<'_>) -> Result<ArtifactRef, String> {
    let ArtifactWriteRequest {
        session_root,
        session_id,
        bytes,
        mime_type,
        preview,
        origin,
        trust,
        config,
    } = request;
    check_artifact_size(bytes.len() as u64, config)?;
    let sha256 = sha256_hex(bytes);
    let dir = artifact_dir(session_root, session_id);
    fs::create_dir_all(&dir).map_err(|error| format!("failed to create artifact dir: {error}"))?;
    let blob_path = dir.join(&sha256);
    if !blob_path.exists() {
        check_artifact_quota(session_root, session_id, bytes.len() as u64, config)?;
    }
    if !blob_path.exists() {
        write_atomic(&dir, &blob_path, bytes)?;
    }
    let reference = ArtifactRef::new(
        artifact_uri(session_id, &sha256),
        mime_type.to_owned(),
        bytes.len() as u64,
        sha256,
        preview,
        origin,
        trust,
    );
    write_artifact_metadata(&dir, &reference)?;
    upsert_artifact_manifest(&dir, session_id, reference.clone())?;
    Ok(reference)
}

pub fn read_session_artifact(
    session_root: &Path,
    session_id: &opend_protocol::SessionId,
    uri: &str,
    config: &ArtifactRuntimeConfig,
) -> Result<Vec<u8>, String> {
    let sha256 = artifact_sha_for_session(session_id, uri)?;
    let dir = artifact_dir(session_root, session_id);
    let meta_path = dir.join(format!("{sha256}.meta.json"));
    let metadata = fs::read_to_string(&meta_path)
        .map_err(|error| format!("failed to read artifact metadata: {error}"))?;
    let reference: ArtifactRef = serde_json::from_str(&metadata)
        .map_err(|error| format!("failed to parse artifact metadata: {error}"))?;
    let path = dir.join(sha256);
    let bytes = fs::read(&path).map_err(|error| format!("failed to read artifact: {error}"))?;
    if bytes.len() as u64 > config.single_artifact_max_bytes {
        return Err(format!(
            "artifact exceeds configured max size: {} bytes",
            bytes.len()
        ));
    }
    verify_artifact_bytes(&reference, &bytes)?;
    Ok(bytes)
}

fn artifact_dir(session_root: &Path, session_id: &opend_protocol::SessionId) -> PathBuf {
    session_root
        .join("artifacts")
        .join(safe_artifact_id(session_id.as_str()))
}

fn artifact_staging_dir(session_root: &Path, session_id: &opend_protocol::SessionId) -> PathBuf {
    artifact_dir(session_root, session_id).join("staging")
}

fn append_staging_artifact(
    session_root: &Path,
    session_id: &opend_protocol::SessionId,
    handle: &str,
    bytes: &[u8],
    reset: bool,
    config: &ArtifactRuntimeConfig,
) -> Result<u64, String> {
    let dir = artifact_staging_dir(session_root, session_id);
    fs::create_dir_all(&dir)
        .map_err(|error| format!("failed to create artifact staging dir: {error}"))?;
    let path = dir.join(handle);
    let existing_size = if reset || !path.exists() {
        0
    } else {
        path.metadata()
            .map_err(|error| format!("failed to inspect artifact staging: {error}"))?
            .len()
    };
    let total = existing_size.saturating_add(bytes.len() as u64);
    check_artifact_size(total, config)?;
    check_artifact_quota(session_root, session_id, total, config)?;
    if reset {
        let mut file = File::create(&path)
            .map_err(|error| format!("failed to reset artifact staging: {error}"))?;
        file.write_all(bytes)
            .map_err(|error| format!("failed to append artifact staging: {error}"))?;
        file.sync_all()
            .map_err(|error| format!("failed to sync artifact staging: {error}"))?;
    } else {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|error| format!("failed to open artifact staging: {error}"))?;
        file.write_all(bytes)
            .map_err(|error| format!("failed to append artifact staging: {error}"))?;
        file.sync_all()
            .map_err(|error| format!("failed to sync artifact staging: {error}"))?;
    }
    let total = path
        .metadata()
        .map_err(|error| format!("failed to inspect artifact staging: {error}"))?
        .len();
    Ok(total)
}

fn read_staging_artifact(
    session_root: &Path,
    session_id: &opend_protocol::SessionId,
    handle: &str,
) -> Result<Vec<u8>, String> {
    let path = artifact_staging_dir(session_root, session_id).join(handle);
    fs::read(&path).map_err(|error| format!("failed to read artifact staging: {error}"))
}

fn remove_staging_artifact(
    session_root: &Path,
    session_id: &opend_protocol::SessionId,
    handle: &str,
) -> Result<(), String> {
    let path = artifact_staging_dir(session_root, session_id).join(handle);
    if path.exists() {
        fs::remove_file(&path)
            .map_err(|error| format!("failed to remove artifact staging: {error}"))?;
    }
    Ok(())
}

fn artifact_manifest_path(dir: &Path) -> PathBuf {
    dir.join("manifest.json")
}

fn write_artifact_metadata(dir: &Path, reference: &ArtifactRef) -> Result<(), String> {
    let meta_path = dir.join(format!("{}.meta.json", reference.sha256));
    let metadata = serde_json::to_vec_pretty(reference)
        .map_err(|error| format!("failed to serialize artifact metadata: {error}"))?;
    write_atomic(dir, &meta_path, &metadata)
}

fn upsert_artifact_manifest(
    dir: &Path,
    session_id: &opend_protocol::SessionId,
    reference: ArtifactRef,
) -> Result<(), String> {
    let path = artifact_manifest_path(dir);
    let mut manifest = if path.exists() {
        let text = fs::read_to_string(&path)
            .map_err(|error| format!("failed to read artifact manifest: {error}"))?;
        serde_json::from_str::<ArtifactManifest>(&text)
            .map_err(|error| format!("failed to parse artifact manifest: {error}"))?
    } else {
        ArtifactManifest {
            schema_version: 1,
            session_id: session_id.as_str().to_owned(),
            artifacts: Vec::new(),
            updated_at_unix_ms: now_unix_ms(),
        }
    };
    manifest.session_id = session_id.as_str().to_owned();
    manifest.updated_at_unix_ms = now_unix_ms();
    let entry = ArtifactManifestEntry { reference };
    if let Some(existing) = manifest
        .artifacts
        .iter_mut()
        .find(|item| item.reference.sha256 == entry.reference.sha256)
    {
        *existing = entry;
    } else {
        manifest.artifacts.push(entry);
    }
    let bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| format!("failed to serialize artifact manifest: {error}"))?;
    write_atomic(dir, &path, &bytes)
}

fn write_atomic(dir: &Path, target: &Path, bytes: &[u8]) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|error| format!("failed to create artifact dir: {error}"))?;
    let target_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("artifact");
    let temp_path = dir.join(format!(".tmp-{}-{target_name}", now_unix_ms()));
    {
        let mut file = File::create(&temp_path)
            .map_err(|error| format!("failed to write temp artifact: {error}"))?;
        file.write_all(bytes)
            .map_err(|error| format!("failed to write temp artifact: {error}"))?;
        file.sync_all()
            .map_err(|error| format!("failed to sync temp artifact: {error}"))?;
    }
    fs::rename(&temp_path, target)
        .map_err(|error| format!("failed to commit artifact atomically: {error}"))
}

fn check_artifact_size(size: u64, config: &ArtifactRuntimeConfig) -> Result<(), String> {
    if size > config.single_artifact_max_bytes {
        return Err(format!(
            "artifact exceeds single artifact limit: requested {size} bytes, limit {} bytes",
            config.single_artifact_max_bytes
        ));
    }
    Ok(())
}

fn check_artifact_quota(
    session_root: &Path,
    session_id: &opend_protocol::SessionId,
    new_size: u64,
    config: &ArtifactRuntimeConfig,
) -> Result<(), String> {
    let session_total = artifact_blob_dir_size(&artifact_dir(session_root, session_id))?;
    let requested_session = session_total.saturating_add(new_size);
    if requested_session > config.per_session_quota_bytes {
        return Err(format!(
            "artifact session quota exceeded: requested {requested_session} bytes, limit {} bytes",
            config.per_session_quota_bytes
        ));
    }

    let total = artifact_blob_dir_size(&session_root.join("artifacts"))?;
    let requested_total = total.saturating_add(new_size);
    if requested_total > config.total_quota_bytes {
        return Err(format!(
            "artifact total quota exceeded: requested {requested_total} bytes, limit {} bytes",
            config.total_quota_bytes
        ));
    }
    Ok(())
}

fn artifact_blob_dir_size(path: &Path) -> Result<u64, String> {
    if !path.exists() {
        return Ok(0);
    }
    let mut total = 0u64;
    for entry in
        fs::read_dir(path).map_err(|error| format!("failed to read artifact dir: {error}"))?
    {
        let path = entry
            .map_err(|error| format!("failed to read artifact entry: {error}"))?
            .path();
        if path.is_dir() {
            if path.file_name().and_then(|name| name.to_str()) == Some("staging") {
                continue;
            }
            total = total.saturating_add(artifact_blob_dir_size(&path)?);
        } else if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(is_sha256_hex)
        {
            total = total.saturating_add(
                path.metadata()
                    .map_err(|error| format!("failed to read artifact metadata: {error}"))?
                    .len(),
            );
        }
    }
    Ok(total)
}

fn verify_artifact_bytes(reference: &ArtifactRef, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 != reference.size_bytes {
        return Err(format!("artifact size mismatch: {}", reference.uri));
    }
    let actual = sha256_hex(bytes);
    if actual != reference.sha256 {
        return Err(format!("artifact hash mismatch: {}", reference.uri));
    }
    Ok(())
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or_default()
}

fn artifact_uri(session_id: &opend_protocol::SessionId, sha256: &str) -> String {
    format!("opend-artifact://session/{}/{sha256}", session_id.as_str())
}

fn staging_artifact_uri(session_id: &opend_protocol::SessionId, handle: &str) -> String {
    format!(
        "opend-artifact://session/{}/staging/{handle}",
        session_id.as_str()
    )
}

fn is_staging_artifact_uri(uri: &str) -> bool {
    uri.strip_prefix("opend-artifact://session/")
        .and_then(|rest| rest.rsplit_once("/staging/"))
        .is_some()
}

fn staging_handle(content: &[u8]) -> String {
    sha256_hex(format!("{}:{}", now_unix_ms(), sha256_hex(content)).as_bytes())
}

fn staging_handle_for_session(
    session_id: &opend_protocol::SessionId,
    uri: &str,
) -> Result<String, String> {
    let rest = uri
        .strip_prefix("opend-artifact://session/")
        .ok_or_else(|| format!("invalid artifact staging uri: {uri}"))?;
    let Some((uri_session_id, handle)) = rest.rsplit_once("/staging/") else {
        return Err(format!("invalid artifact staging uri: {uri}"));
    };
    if uri_session_id != session_id.as_str() || !is_sha256_hex(handle) {
        return Err(format!("invalid artifact staging uri for session: {uri}"));
    }
    Ok(handle.to_owned())
}

fn artifact_sha_for_session(
    session_id: &opend_protocol::SessionId,
    uri: &str,
) -> Result<String, String> {
    let rest = uri
        .strip_prefix("opend-artifact://session/")
        .ok_or_else(|| format!("invalid artifact uri: {uri}"))?;
    let Some((uri_session_id, sha256)) = rest.rsplit_once('/') else {
        return Err(format!("invalid artifact uri: {uri}"));
    };
    if uri_session_id != session_id.as_str() || !is_sha256_hex(sha256) {
        return Err(format!("invalid artifact uri for session: {uri}"));
    }
    Ok(sha256.to_owned())
}

fn safe_artifact_id(id: &str) -> String {
    id.replace(['/', '\\'], "_").replace("..", "_")
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut output = text.chars().take(max_chars).collect::<String>();
    output.push_str("\n... truncated ...");
    output
}

fn sha256_file_hex(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 8192];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn secret_scan_added_text(text: &str) -> Option<&'static str> {
    let diff = text
        .lines()
        .map(|line| format!("+{line}"))
        .collect::<Vec<_>>()
        .join("\n");
    secret_scan_diff(&diff)
}

fn mime_type_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
        .as_deref()
    {
        Some("txt") | Some("log") => "text/plain",
        Some("md") => "text/markdown",
        Some("json") => "application/json",
        Some("csv") => "text/csv",
        Some("py") => "text/x-python",
        Some("js") | Some("mjs") | Some("cjs") => "text/javascript",
        Some("ts") | Some("tsx") => "text/typescript",
        Some("html") => "text/html",
        Some("css") => "text/css",
        Some("pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("pdf") => "application/pdf",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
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

fn read_file_prefix(path: &Path, max_bytes: usize) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let mut buffer = vec![0; max_bytes];
    let read = std::io::Read::read(&mut file, &mut buffer)?;
    buffer.truncate(read);
    Ok(buffer)
}

fn read_text_line_range(
    path: &Path,
    start_line: Option<usize>,
    end_line: Option<usize>,
) -> Result<LineRangeRead, String> {
    let start = start_line.unwrap_or(1).max(1);
    let requested_end = end_line.unwrap_or(usize::MAX);
    let file = File::open(path).map_err(|error| format!("failed to read file: {error}"))?;
    let reader = BufReader::new(file);
    let mut total_lines = 0usize;
    let mut selected = Vec::new();

    for line in reader.lines() {
        let line = line.map_err(|error| format!("failed to read text line: {error}"))?;
        total_lines += 1;
        if total_lines >= start && total_lines <= requested_end {
            selected.push(line);
        }
    }

    let end = if total_lines == 0 {
        0
    } else {
        requested_end.min(total_lines)
    };

    Ok(LineRangeRead {
        start,
        end,
        total_lines,
        selected: selected.join("\n"),
    })
}

fn normalize_path(path: PathBuf) -> FileEngineResult<PathBuf> {
    if path.exists() {
        return path
            .canonicalize()
            .map_err(|_| FileEngineError::PathResolution(path.display().to_string()));
    }

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let parent = parent
        .canonicalize()
        .map_err(|_| FileEngineError::PathResolution(path.display().to_string()))?;
    let file_name = path
        .file_name()
        .ok_or_else(|| FileEngineError::PathResolution(path.display().to_string()))?;
    Ok(parent.join(file_name))
}

fn normalize_writable_path(path: PathBuf) -> FileEngineResult<PathBuf> {
    if path.exists() {
        return path
            .canonicalize()
            .map_err(|_| FileEngineError::PathResolution(path.display().to_string()));
    }

    let mut ancestor = path
        .parent()
        .ok_or_else(|| FileEngineError::PathResolution(path.display().to_string()))?;
    while !ancestor.exists() {
        ancestor = ancestor
            .parent()
            .ok_or_else(|| FileEngineError::PathResolution(path.display().to_string()))?;
    }
    let ancestor_canonical = ancestor
        .canonicalize()
        .map_err(|_| FileEngineError::PathResolution(path.display().to_string()))?;
    let relative = path
        .strip_prefix(ancestor)
        .map_err(|_| FileEngineError::PathResolution(path.display().to_string()))?;
    Ok(ancestor_canonical.join(relative))
}

fn normalize_separators(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub fn path_starts_with(path: &Path, root: &Path) -> bool {
    let path = normalize_prefix_text(path);
    let root = normalize_prefix_text(root);
    path == root || path.starts_with(&format!("{root}/"))
}

fn normalize_prefix_text(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('\\', "/");
    if let Some(stripped) = text.strip_prefix("//?/") {
        text = stripped.to_owned();
    }
    while text.len() > 1 && text.ends_with('/') {
        text.pop();
    }
    #[cfg(windows)]
    {
        text.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        text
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

fn secret_scan_diff(diff: &str) -> Option<&'static str> {
    for line in diff.lines() {
        if !line.starts_with('+') || line.starts_with("+++") {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.contains("begin openssh private key")
            || lower.contains("begin rsa private key")
            || lower.contains("begin ec private key")
            || lower.contains("begin dsa private key")
            || lower.contains("begin private key")
        {
            return Some("private key block");
        }
        if line.contains("ghp_") || line.contains("github_pat_") || line.contains("xoxb-") {
            return Some("known access token prefix");
        }
        if let Some(index) = line.find("sk-") {
            let token_len = line[index..]
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_')
                .count();
            if token_len >= 24 {
                return Some("api key prefix");
            }
        }
        if let Some(index) = line.find("AKIA") {
            let token_len = line[index..]
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric())
                .count();
            if token_len >= 20 {
                return Some("aws access key prefix");
            }
        }
    }
    None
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
        Err(error) => return Err(format!("failed to hash target before commit: {error}")),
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

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::MutationOperation;
    use tempfile::tempdir;

    #[test]
    fn path_policy_blocks_traversal() {
        let dir = tempdir().unwrap();
        let policy = PathPolicy::new(dir.path(), OpenDIgnore::default()).unwrap();
        let blocked = policy.validate("../outside.txt", false).unwrap_err();
        assert!(matches!(blocked, FileEngineError::OutsideProject { .. }));
    }

    #[test]
    fn apply_mutation_records_workspace_relative_path() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        let engine = FileEngine::new(FileEngineConfig::new(dir.path())).unwrap();
        let result = engine
            .apply_mutation_request(&MutationApplyRequest {
                path: "a.txt".to_owned(),
                mutation: MutationOperation::Write {
                    content: "hello world\n".to_owned(),
                },
                expected_hash: None,
                context_lines: Some(3),
            })
            .unwrap();

        assert_eq!(result.file_change.path, "a.txt");
        assert!(result.file_change.before_hash.is_some());
        assert!(result.file_change.after_hash.is_some());
    }

    #[test]
    fn append_file_tool_writes_chunks_and_reports_hashes() {
        let dir = tempdir().unwrap();
        let engine = FileEngine::new(FileEngineConfig::new(dir.path())).unwrap();

        let first = engine.append_file_tool(&json!({
            "path": "out/generated.txt",
            "content": "one\n",
            "reset": true
        }));
        assert!(first.is_success(), "{first:?}");
        let first_hash = first.data_value()["after_hash"]
            .as_str()
            .unwrap()
            .to_owned();

        let second = engine.append_file_tool(&json!({
            "path": "out/generated.txt",
            "content": "two\n",
            "expected_hash": first_hash
        }));

        assert!(second.is_success(), "{second:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("out").join("generated.txt")).unwrap(),
            "one\ntwo\n"
        );
        assert_eq!(second.file_changes().len(), 1);
        assert_eq!(second.data_value()["appended_bytes"], json!(4));
        assert_eq!(second.data_value()["reset"], json!(false));
    }

    #[test]
    fn artifact_append_and_write_file_from_ref_write_large_content() {
        let dir = tempdir().unwrap();
        let session_root = tempdir().unwrap();
        let mut config = FileEngineConfig::new(dir.path());
        config.session_root = Some(session_root.path().to_path_buf());
        let engine = FileEngine::new(config).unwrap();
        let session_id = opend_protocol::SessionId::from("session-1");

        let first = engine.artifact_append_tool(
            &session_id,
            &json!({
                "content": "print('hello')\n",
                "mime_type": "text/x-python",
                "reset": true
            }),
        );
        assert!(first.is_success(), "{first:?}");
        let staging_uri = first.data_value()["artifact_uri"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(first.data_value()["finalized"], json!(false));

        let second = engine.artifact_append_tool(
            &session_id,
            &json!({
                "artifact_uri": staging_uri,
                "content": "print('world')\n",
                "finalize": true
            }),
        );
        assert!(second.is_success(), "{second:?}");
        let content_ref: ArtifactRef =
            serde_json::from_value(second.data_value()["artifact_ref"].clone()).unwrap();

        let written = engine.write_file_from_ref_tool(
            &session_id,
            &json!({
                "path": "scripts/build_ppt.py",
                "content_ref": {"uri": content_ref.uri}
            }),
        );
        assert!(written.is_success(), "{written:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("scripts").join("build_ppt.py")).unwrap(),
            "print('hello')\nprint('world')\n"
        );
        assert_eq!(written.file_changes().len(), 1);
        assert!(written.file_changes()[0].diff.is_some());
    }

    #[test]
    fn artifact_append_limit_failure_does_not_grow_staging_file() {
        let dir = tempdir().unwrap();
        let session_root = tempdir().unwrap();
        let mut config = FileEngineConfig::new(dir.path());
        config.session_root = Some(session_root.path().to_path_buf());
        config.artifacts.single_artifact_max_bytes = 5;
        let engine = FileEngine::new(config).unwrap();
        let session_id = opend_protocol::SessionId::from("session-1");

        let first = engine.artifact_append_tool(
            &session_id,
            &json!({
                "content": "1234",
                "reset": true
            }),
        );
        assert!(first.is_success(), "{first:?}");
        let handle = first.data_value()["append_handle"].as_str().unwrap();
        let staging_path = session_root
            .path()
            .join("artifacts")
            .join("session-1")
            .join("staging")
            .join(handle);
        assert_eq!(fs::read(&staging_path).unwrap(), b"1234");

        let too_large = engine.artifact_append_tool(
            &session_id,
            &json!({
                "artifact_uri": first.data_value()["artifact_uri"],
                "content": "56"
            }),
        );
        assert!(too_large.is_failure(), "{too_large:?}");
        assert_eq!(fs::read(&staging_path).unwrap(), b"1234");
    }

    #[test]
    fn write_file_from_ref_preserves_hash_and_path_safety() {
        let dir = tempdir().unwrap();
        let session_root = tempdir().unwrap();
        fs::write(dir.path().join("existing.txt"), "old\n").unwrap();
        let mut config = FileEngineConfig::new(dir.path());
        config.session_root = Some(session_root.path().to_path_buf());
        let engine = FileEngine::new(config).unwrap();
        let session_id = opend_protocol::SessionId::from("session-1");
        let stored = engine.artifact_append_tool(
            &session_id,
            &json!({
                "content": "new\n",
                "reset": true,
                "finalize": true
            }),
        );
        let content_ref: ArtifactRef =
            serde_json::from_value(stored.data_value()["artifact_ref"].clone()).unwrap();

        let hash_mismatch = engine.write_file_from_ref_tool(
            &session_id,
            &json!({
                "path": "existing.txt",
                "content_ref": content_ref.uri,
                "expected_hash": "not-the-current-hash"
            }),
        );
        assert!(hash_mismatch.is_failure(), "{hash_mismatch:?}");
        assert_eq!(
            fs::read_to_string(dir.path().join("existing.txt")).unwrap(),
            "old\n"
        );

        let traversal = engine.write_file_from_ref_tool(
            &session_id,
            &json!({
                "path": "../outside.txt",
                "content_ref": content_ref.uri
            }),
        );
        assert!(traversal.is_failure(), "{traversal:?}");
        assert!(!dir.path().join("..").join("outside.txt").exists());
    }

    #[test]
    fn read_file_range_streams_text() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("large.txt"), "one\ntwo\nthree\nfour\n").unwrap();
        let mut config = FileEngineConfig::new(dir.path());
        config.max_file_size = 4;
        let engine = FileEngine::new(config).unwrap();
        let result =
            engine.read_file_tool(&json!({"path": "large.txt", "start_line": 2, "end_line": 3}));

        assert!(result.is_success());
        assert!(result.output_text().contains("two\nthree"));
        assert!(!result.output_text().contains("one\n"));
    }

    #[test]
    fn command_effect_observer_reports_created_file() {
        let dir = tempdir().unwrap();
        let engine = FileEngine::new(FileEngineConfig::new(dir.path())).unwrap();
        let before = engine.capture_workspace_effect_snapshot(dir.path());
        fs::write(dir.path().join("generated.txt"), "created\n").unwrap();
        let after = engine.capture_workspace_effect_snapshot(dir.path());
        let changes = engine.file_changes_between_snapshots(&before, &after);

        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].path, "generated.txt");
        assert!(changes[0].before_hash.is_none());
        assert!(changes[0].after_hash.is_some());
    }

    #[test]
    fn apply_mutation_rechecks_hash_before_atomic_commit() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        let engine = FileEngine::new(FileEngineConfig::new(dir.path())).unwrap();
        let request = MutationApplyRequest {
            path: "a.txt".to_owned(),
            mutation: MutationOperation::Write {
                content: "world\n".to_owned(),
            },
            expected_hash: None,
            context_lines: Some(3),
        };
        let mut prepared = engine.prepare_mutation(&request).unwrap();
        fs::write(dir.path().join("a.txt"), "external\n").unwrap();
        prepared.updated = "world\n".to_owned();

        let error = commit_prepared_mutation(&prepared).unwrap_err();

        assert!(error.contains("mutation conflict"));
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "external\n"
        );
    }
}
