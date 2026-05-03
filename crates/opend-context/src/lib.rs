//! Project context discovery and assembly.

use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs, path::Path};
use thiserror::Error;

const CHARS_PER_TOKEN_ESTIMATE: usize = 4;
const CONTEXT_TRIM_MARKER: &str = "\n... trimmed to fit context budget ...";

#[derive(Debug, Error)]
pub enum ContextError {
    #[error("project root is not a directory: {0}")]
    NotDirectory(String),
    #[error("failed to read {path}: {source}")]
    Read {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

pub type ContextResult<T> = Result<T, ContextError>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextAssemblyOptions {
    pub max_instruction_bytes: usize,
    pub max_project_map_entries: usize,
    pub max_file_size: u64,
}

impl Default for ContextAssemblyOptions {
    fn default() -> Self {
        Self {
            max_instruction_bytes: 24_000,
            max_project_map_entries: 200,
            max_file_size: 1_000_000,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextTrimStrategy {
    #[default]
    SlidingWindow,
    Summary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextBudget {
    pub max_tokens: u32,
    pub reserved_tokens: u32,
}

impl ContextBudget {
    pub fn available_tokens(self) -> u32 {
        self.max_tokens.saturating_sub(self.reserved_tokens)
    }
}

impl Default for ContextBudget {
    fn default() -> Self {
        Self {
            max_tokens: 128_000,
            reserved_tokens: 4096,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextAssemblerOptions {
    pub project: ContextAssemblyOptions,
    pub budget: ContextBudget,
    #[serde(default)]
    pub trim_strategy: ContextTrimStrategy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextFileInput {
    pub path: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextAssemblyRequest {
    pub base_prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected_files: Vec<ContextFileInput>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextBudgetReport {
    pub available_tokens: u32,
    pub estimated_tokens: u32,
    pub trimmed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextAssemblyOutput {
    pub prompt: String,
    pub project_context: ProjectContext,
    pub budget: ContextBudgetReport,
}

#[derive(Clone, Debug)]
pub struct ContextAssembler {
    options: ContextAssemblerOptions,
}

impl ContextAssembler {
    pub fn new(options: ContextAssemblerOptions) -> Self {
        Self { options }
    }

    pub fn options(&self) -> &ContextAssemblerOptions {
        &self.options
    }

    pub fn assemble(
        &self,
        root: impl AsRef<Path>,
        request: ContextAssemblyRequest,
    ) -> ContextResult<ContextAssemblyOutput> {
        let project_context = assemble_project_context(root, self.options.project.clone())?;
        let mut prompt = render_runtime_context(&request.base_prompt, &project_context);

        if let Some(summary) = request.session_summary {
            prompt.push_str("\n\nConversation summary:\n");
            prompt.push_str(summary.trim());
        }

        if !request.selected_files.is_empty() {
            prompt.push_str("\n\nSelected files:\n");
            for file in request.selected_files {
                prompt.push_str("- ");
                prompt.push_str(&file.path);
                prompt.push_str("\n```text\n");
                prompt.push_str(&file.content);
                prompt.push_str("\n```\n");
            }
        }

        let available_tokens = self.options.budget.available_tokens();
        let budget_chars = available_tokens as usize * CHARS_PER_TOKEN_ESTIMATE;
        let trimmed = prompt.chars().count() > budget_chars && budget_chars > 0;
        if trimmed {
            prompt = truncate_to_budget(&prompt, budget_chars);
        }
        let estimated_tokens = estimate_tokens(&prompt);

        Ok(ContextAssemblyOutput {
            prompt,
            project_context,
            budget: ContextBudgetReport {
                available_tokens,
                estimated_tokens,
                trimmed,
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectContext {
    pub root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(default)]
    pub ignore_patterns: Vec<String>,
    #[serde(default)]
    pub project_map: Vec<ProjectMapEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectMapEntry {
    pub path: String,
    pub kind: ProjectMapEntryKind,
    pub size_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectMapEntryKind {
    File,
    Directory,
}

pub fn assemble_project_context(
    root: impl AsRef<Path>,
    options: ContextAssemblyOptions,
) -> ContextResult<ProjectContext> {
    let root = root.as_ref();
    if !root.is_dir() {
        return Err(ContextError::NotDirectory(root.display().to_string()));
    }
    let root = root.canonicalize().map_err(|source| ContextError::Read {
        path: root.display().to_string(),
        source,
    })?;
    let ignore_patterns = read_ignore_patterns(&root)?;
    let instructions = read_project_instructions(&root, options.max_instruction_bytes)?;
    let project_map = build_project_map(&root, &ignore_patterns, &options)?;

    Ok(ProjectContext {
        root: root.display().to_string(),
        instructions,
        ignore_patterns,
        project_map,
    })
}

pub fn render_runtime_context(base_prompt: &str, context: &ProjectContext) -> String {
    let mut output = base_prompt.to_owned();
    if let Some(instructions) = &context.instructions {
        output.push_str("\n\nProject instructions from OPEND.md:\n");
        output.push_str(instructions);
    }
    if !context.project_map.is_empty() {
        output.push_str("\n\nProject map:\n");
        for entry in context.project_map.iter().take(80) {
            let marker = match entry.kind {
                ProjectMapEntryKind::Directory => "dir",
                ProjectMapEntryKind::File => "file",
            };
            output.push_str("- ");
            output.push_str(marker);
            output.push(' ');
            output.push_str(&entry.path);
            output.push('\n');
        }
    }
    output
}

fn read_project_instructions(root: &Path, max_bytes: usize) -> ContextResult<Option<String>> {
    let path = root.join("OPEND.md");
    if !path.exists() || !path_is_under_root(root, &path) {
        return Ok(None);
    }
    let text = fs::read_to_string(&path).map_err(|source| ContextError::Read {
        path: path.display().to_string(),
        source,
    })?;
    Ok(Some(truncate_chars(&text, max_bytes)))
}

fn read_ignore_patterns(root: &Path) -> ContextResult<Vec<String>> {
    let path = root.join(".opendignore");
    let mut patterns = vec![
        ".git".to_owned(),
        "node_modules".to_owned(),
        "target".to_owned(),
        "dist".to_owned(),
    ];
    if path.exists() && path_is_under_root(root, &path) {
        let text = fs::read_to_string(&path).map_err(|source| ContextError::Read {
            path: path.display().to_string(),
            source,
        })?;
        patterns.extend(
            text.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .map(|line| line.trim_matches('/').replace('\\', "/")),
        );
    }
    let mut unique = BTreeSet::new();
    Ok(patterns
        .into_iter()
        .filter(|pattern| unique.insert(pattern.clone()))
        .collect())
}

fn build_project_map(
    root: &Path,
    ignore_patterns: &[String],
    options: &ContextAssemblyOptions,
) -> ContextResult<Vec<ProjectMapEntry>> {
    let mut entries = Vec::new();
    visit(root, root, ignore_patterns, options, &mut entries)?;
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    entries.truncate(options.max_project_map_entries);
    Ok(entries)
}

fn visit(
    root: &Path,
    dir: &Path,
    ignore_patterns: &[String],
    options: &ContextAssemblyOptions,
    entries: &mut Vec<ProjectMapEntry>,
) -> ContextResult<()> {
    if entries.len() >= options.max_project_map_entries {
        return Ok(());
    }
    let mut children = fs::read_dir(dir)
        .map_err(|source| ContextError::Read {
            path: dir.display().to_string(),
            source,
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|source| ContextError::Read {
            path: dir.display().to_string(),
            source,
        })?;
    children.sort_by_key(|entry| entry.file_name());

    for child in children {
        if entries.len() >= options.max_project_map_entries {
            break;
        }
        let path = child.path();
        let relative = relative_path(root, &path);
        if should_ignore(&relative, ignore_patterns) {
            continue;
        }
        let metadata = child.metadata().map_err(|source| ContextError::Read {
            path: path.display().to_string(),
            source,
        })?;
        if metadata.is_dir() {
            entries.push(ProjectMapEntry {
                path: relative.clone(),
                kind: ProjectMapEntryKind::Directory,
                size_bytes: 0,
            });
            visit(root, &path, ignore_patterns, options, entries)?;
        } else if metadata.len() <= options.max_file_size {
            entries.push(ProjectMapEntry {
                path: relative,
                kind: ProjectMapEntryKind::File,
                size_bytes: metadata.len(),
            });
        }
    }
    Ok(())
}

fn should_ignore(relative: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|pattern| {
        relative == pattern
            || relative.starts_with(&format!("{pattern}/"))
            || relative.split('/').any(|part| part == pattern)
    })
}

fn relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn path_is_under_root(root: &Path, path: &Path) -> bool {
    match (root.canonicalize(), path.canonicalize()) {
        (Ok(root), Ok(path)) => path.starts_with(root),
        _ => false,
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut output = text.chars().take(max_chars).collect::<String>();
    output.push_str("\n... truncated ...");
    output
}

fn truncate_to_budget(text: &str, budget_chars: usize) -> String {
    if budget_chars == 0 {
        return String::new();
    }
    if text.chars().count() <= budget_chars {
        return text.to_owned();
    }
    let marker_len = CONTEXT_TRIM_MARKER.chars().count();
    if budget_chars <= marker_len {
        return text.chars().take(budget_chars).collect();
    }
    let keep = budget_chars - marker_len;
    let mut output = text.chars().take(keep).collect::<String>();
    output.push_str(CONTEXT_TRIM_MARKER);
    output
}

fn estimate_tokens(text: &str) -> u32 {
    text.chars()
        .count()
        .div_ceil(CHARS_PER_TOKEN_ESTIMATE)
        .try_into()
        .unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assembles_opend_md_ignore_and_project_map() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("OPEND.md"), "Use local rules.").unwrap();
        fs::write(dir.path().join(".opendignore"), "secret\n").unwrap();
        fs::write(dir.path().join("main.rs"), "fn main() {}\n").unwrap();
        fs::create_dir(dir.path().join("secret")).unwrap();
        fs::write(dir.path().join("secret").join("token.txt"), "sk-test").unwrap();

        let context =
            assemble_project_context(dir.path(), ContextAssemblyOptions::default()).unwrap();

        assert_eq!(context.instructions.as_deref(), Some("Use local rules."));
        assert!(context
            .project_map
            .iter()
            .any(|entry| entry.path == "main.rs"));
        assert!(!context
            .project_map
            .iter()
            .any(|entry| entry.path.starts_with("secret")));
    }

    #[test]
    fn renders_context_for_runtime() {
        let context = ProjectContext {
            root: ".".to_owned(),
            instructions: Some("Stay scoped.".to_owned()),
            ignore_patterns: Vec::new(),
            project_map: vec![ProjectMapEntry {
                path: "src/lib.rs".to_owned(),
                kind: ProjectMapEntryKind::File,
                size_bytes: 10,
            }],
        };

        let rendered = render_runtime_context("base", &context);
        assert!(rendered.contains("Project instructions from OPEND.md"));
        assert!(rendered.contains("src/lib.rs"));
    }

    #[test]
    fn context_assembler_includes_summary_and_budget_report() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("OPEND.md"), "Use local rules.").unwrap();
        fs::write(dir.path().join("main.rs"), "fn main() {}\n").unwrap();

        let assembler = ContextAssembler::new(ContextAssemblerOptions {
            budget: ContextBudget {
                max_tokens: 256,
                reserved_tokens: 16,
            },
            ..ContextAssemblerOptions::default()
        });
        let output = assembler
            .assemble(
                dir.path(),
                ContextAssemblyRequest {
                    base_prompt: "base".to_owned(),
                    session_summary: Some("Older conversation context.".to_owned()),
                    selected_files: vec![ContextFileInput {
                        path: "main.rs".to_owned(),
                        content: "fn main() {}".to_owned(),
                    }],
                },
            )
            .unwrap();

        assert!(output.prompt.contains("Project instructions from OPEND.md"));
        assert!(output.prompt.contains("Conversation summary"));
        assert!(output.prompt.contains("Selected files"));
        assert_eq!(output.budget.available_tokens, 240);
        assert!(!output.budget.trimmed);
    }

    #[test]
    fn context_assembler_trims_to_token_budget() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("OPEND.md"), "Use local rules.").unwrap();
        fs::write(dir.path().join("large.txt"), "x".repeat(1000)).unwrap();

        let assembler = ContextAssembler::new(ContextAssemblerOptions {
            budget: ContextBudget {
                max_tokens: 20,
                reserved_tokens: 0,
            },
            ..ContextAssemblerOptions::default()
        });
        let output = assembler
            .assemble(
                dir.path(),
                ContextAssemblyRequest {
                    base_prompt: "base".to_owned(),
                    session_summary: Some("summary ".repeat(100)),
                    selected_files: Vec::new(),
                },
            )
            .unwrap();

        assert!(output.budget.trimmed);
        assert!(output.budget.estimated_tokens <= output.budget.available_tokens);
    }
}
