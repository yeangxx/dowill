use opend_credentials::redact_text;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::{Component, Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{process::Command, time};

const DEFAULT_SANDBOX_TIMEOUT_SECS: u64 = 5;
const DEFAULT_MAX_OUTPUT_BYTES: usize = 16_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolManifestDraft {
    pub id: String,
    pub name: String,
    pub description: String,
    pub entrypoint: String,
    pub runtime: String,
    pub risk_level: String,
    pub permissions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDraftSourceFile {
    pub relative_path: String,
    pub content: String,
    pub executable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDraftTestCase {
    pub id: String,
    pub command: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolDraft {
    pub manifest: ToolManifestDraft,
    pub input_schema: Option<Value>,
    pub output_schema: Option<Value>,
    pub documentation: String,
    pub source_files: Vec<ToolDraftSourceFile>,
    pub test_cases: Vec<ToolDraftTestCase>,
    pub install_notes: Vec<String>,
    pub required_credentials: Vec<String>,
    pub risk_assessment: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDraftValidationReport {
    pub passed: bool,
    pub warnings: Vec<String>,
    pub blocking_issues: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxTestRequest {
    pub draft_id: String,
    pub test_case_id: String,
    pub temp_root: PathBuf,
    pub timeout_seconds: u64,
    pub max_output_bytes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxOutputFile {
    pub relative_path: String,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxDiagnostic {
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxTestResult {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub produced_files: Vec<SandboxOutputFile>,
    pub diagnostics: Vec<SandboxDiagnostic>,
}

pub fn validate_tool_draft(draft: &ToolDraft) -> ToolDraftValidationReport {
    let mut report = ToolDraftValidationReport::default();
    if draft.manifest.id.trim().is_empty() {
        report
            .blocking_issues
            .push("manifest.id is required".to_owned());
    }
    if draft.manifest.name.trim().is_empty() {
        report
            .blocking_issues
            .push("manifest.name is required".to_owned());
    }
    if draft.manifest.entrypoint.trim().is_empty() {
        report
            .blocking_issues
            .push("manifest.entrypoint is required".to_owned());
    }
    if !safe_relative_path(&draft.manifest.entrypoint) {
        report
            .blocking_issues
            .push("entrypoint must be a safe relative path".to_owned());
    }
    if draft.manifest.risk_level.eq_ignore_ascii_case("critical") {
        report
            .blocking_issues
            .push("critical risk tool drafts cannot be promoted".to_owned());
    }
    if draft.source_files.is_empty() {
        report
            .blocking_issues
            .push("tool draft must include source files".to_owned());
    }
    for source in &draft.source_files {
        if !safe_relative_path(&source.relative_path) {
            report.blocking_issues.push(format!(
                "source file path is unsafe: {}",
                source.relative_path
            ));
        }
        if contains_dangerous_pattern(&source.content) {
            report.blocking_issues.push(format!(
                "source file contains dangerous pattern: {}",
                source.relative_path
            ));
        }
    }
    if !draft
        .source_files
        .iter()
        .any(|source| source.relative_path == draft.manifest.entrypoint)
    {
        report
            .blocking_issues
            .push("entrypoint is not included in source files".to_owned());
    }
    if draft.input_schema.is_none() {
        report
            .warnings
            .push("input schema is missing; tool cannot be promoted without review".to_owned());
    }
    report.passed = report.blocking_issues.is_empty();
    report
}

pub async fn run_tool_draft_sandbox(
    draft: &ToolDraft,
    request: SandboxTestRequest,
) -> SandboxTestResult {
    let validation = validate_tool_draft(draft);
    if !validation.passed {
        return SandboxTestResult {
            success: false,
            stdout: String::new(),
            stderr: String::new(),
            exit_code: None,
            timed_out: false,
            produced_files: Vec::new(),
            diagnostics: validation
                .blocking_issues
                .into_iter()
                .map(|message| SandboxDiagnostic { message })
                .collect(),
        };
    }
    if let Err(error) = write_draft_files(draft, &request.temp_root) {
        return SandboxTestResult {
            success: false,
            stdout: String::new(),
            stderr: redact_text(&error.to_string()),
            exit_code: None,
            timed_out: false,
            produced_files: Vec::new(),
            diagnostics: vec![SandboxDiagnostic {
                message: "failed to write draft files into sandbox".to_owned(),
            }],
        };
    }
    let Some(test_case) = draft
        .test_cases
        .iter()
        .find(|case| case.id == request.test_case_id)
        .or_else(|| draft.test_cases.first())
    else {
        return SandboxTestResult {
            success: false,
            stdout: String::new(),
            stderr: String::new(),
            exit_code: None,
            timed_out: false,
            produced_files: Vec::new(),
            diagnostics: vec![SandboxDiagnostic {
                message: "tool draft has no sandbox test case".to_owned(),
            }],
        };
    };
    if test_case.command.is_empty() {
        return SandboxTestResult {
            success: false,
            stdout: String::new(),
            stderr: String::new(),
            exit_code: None,
            timed_out: false,
            produced_files: Vec::new(),
            diagnostics: vec![SandboxDiagnostic {
                message: "sandbox test command is empty".to_owned(),
            }],
        };
    }
    let mut command = Command::new(&test_case.command[0]);
    command
        .args(&test_case.command[1..])
        .current_dir(&request.temp_root)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let timeout_seconds = if request.timeout_seconds == 0 {
        DEFAULT_SANDBOX_TIMEOUT_SECS
    } else {
        request.timeout_seconds
    };
    let max_output_bytes = if request.max_output_bytes == 0 {
        DEFAULT_MAX_OUTPUT_BYTES
    } else {
        request.max_output_bytes
    };
    let output = match time::timeout(Duration::from_secs(timeout_seconds), command.output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            return SandboxTestResult {
                success: false,
                stdout: String::new(),
                stderr: redact_text(&error.to_string()),
                exit_code: None,
                timed_out: false,
                produced_files: collect_output_files(&request.temp_root),
                diagnostics: vec![SandboxDiagnostic {
                    message: "sandbox command failed to start".to_owned(),
                }],
            };
        }
        Err(_) => {
            return SandboxTestResult {
                success: false,
                stdout: String::new(),
                stderr: String::new(),
                exit_code: None,
                timed_out: true,
                produced_files: collect_output_files(&request.temp_root),
                diagnostics: vec![SandboxDiagnostic {
                    message: "sandbox command timed out".to_owned(),
                }],
            };
        }
    };

    SandboxTestResult {
        success: output.status.success(),
        stdout: redact_text(&limit_text(output.stdout, max_output_bytes)),
        stderr: redact_text(&limit_text(output.stderr, max_output_bytes)),
        exit_code: output.status.code(),
        timed_out: false,
        produced_files: collect_output_files(&request.temp_root),
        diagnostics: Vec::new(),
    }
}

fn write_draft_files(draft: &ToolDraft, root: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(root)?;
    for source in &draft.source_files {
        let path = root.join(&source.relative_path);
        if !path.starts_with(root) {
            return Err(std::io::Error::other("source path escapes sandbox root"));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, &source.content)?;
    }
    Ok(())
}

fn collect_output_files(root: &Path) -> Vec<SandboxOutputFile> {
    let mut files = Vec::new();
    collect_output_files_inner(root, root, &mut files);
    files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    files
}

fn collect_output_files_inner(root: &Path, dir: &Path, files: &mut Vec<SandboxOutputFile>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_output_files_inner(root, &path, files);
        } else if let Ok(metadata) = entry.metadata() {
            files.push(SandboxOutputFile {
                relative_path: path
                    .strip_prefix(root)
                    .unwrap_or(path.as_path())
                    .display()
                    .to_string(),
                size_bytes: metadata.len(),
            });
        }
    }
}

fn limit_text(mut bytes: Vec<u8>, max: usize) -> String {
    if bytes.len() > max {
        bytes.truncate(max);
    }
    String::from_utf8_lossy(&bytes).to_string()
}

fn safe_relative_path(path: &str) -> bool {
    let path = Path::new(path);
    !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

fn contains_dangerous_pattern(content: &str) -> bool {
    let lowered = content.to_ascii_lowercase();
    [
        "rm -rf",
        "remove-item",
        "del /s",
        "format ",
        "credential",
        "api_key",
        "process.env",
        "curl ",
        "invoke-webrequest",
        "postinstall",
    ]
    .iter()
    .any(|pattern| lowered.contains(pattern))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn draft(command: Vec<String>) -> ToolDraft {
        ToolDraft {
            manifest: ToolManifestDraft {
                id: "draft-a".to_owned(),
                name: "draft-a".to_owned(),
                description: "draft".to_owned(),
                entrypoint: "index.txt".to_owned(),
                runtime: "sandbox-command".to_owned(),
                risk_level: "low".to_owned(),
                permissions: Vec::new(),
            },
            input_schema: Some(serde_json::json!({"type": "object"})),
            output_schema: Some(serde_json::json!({"type": "object"})),
            documentation: "doc".to_owned(),
            source_files: vec![ToolDraftSourceFile {
                relative_path: "index.txt".to_owned(),
                content: "hello".to_owned(),
                executable: false,
            }],
            test_cases: vec![ToolDraftTestCase {
                id: "test".to_owned(),
                command,
            }],
            install_notes: Vec::new(),
            required_credentials: Vec::new(),
            risk_assessment: Vec::new(),
        }
    }

    #[test]
    fn tool_draft_validation_rejects_path_traversal() {
        let mut draft = draft(vec![
            "cmd".to_owned(),
            "/C".to_owned(),
            "echo ok".to_owned(),
        ]);
        draft.source_files[0].relative_path = "..\\escape.txt".to_owned();

        let report = validate_tool_draft(&draft);

        assert!(!report.passed);
        assert!(report
            .blocking_issues
            .iter()
            .any(|issue| issue.contains("unsafe")));
    }

    #[test]
    fn tool_draft_validation_rejects_dangerous_content() {
        let mut draft = draft(vec![
            "cmd".to_owned(),
            "/C".to_owned(),
            "echo ok".to_owned(),
        ]);
        draft.source_files[0].content = "process.env.OPENAI_API_KEY".to_owned();

        let report = validate_tool_draft(&draft);

        assert!(!report.passed);
        assert!(report
            .blocking_issues
            .iter()
            .any(|issue| issue.contains("dangerous")));
    }

    #[tokio::test]
    async fn sandbox_runs_in_temp_root_and_collects_output() {
        let root = tempdir().unwrap();
        let command = if cfg!(windows) {
            vec![
                "cmd".to_owned(),
                "/C".to_owned(),
                "echo ok>out.txt".to_owned(),
            ]
        } else {
            vec![
                "sh".to_owned(),
                "-c".to_owned(),
                "echo ok > out.txt".to_owned(),
            ]
        };
        let result = run_tool_draft_sandbox(
            &draft(command),
            SandboxTestRequest {
                draft_id: "draft-a".to_owned(),
                test_case_id: "test".to_owned(),
                temp_root: root.path().join("sandbox"),
                timeout_seconds: 5,
                max_output_bytes: 100,
            },
        )
        .await;

        assert!(result.success);
        assert!(result
            .produced_files
            .iter()
            .any(|file| file.relative_path.ends_with("out.txt")));
    }
}
