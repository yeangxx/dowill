//! Controlled multi-stage execution contract for code tasks.

use opend_protocol::{EngineActionDefinition, EngineResult, PermissionLevel};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const DEFAULT_CODE_MAX_STAGE_LOOPS: u32 = 12;
pub const DEFAULT_CODE_MAX_VERIFY_RETRIES: u32 = 2;
pub const DEFAULT_CODE_MAX_EDIT_ROUNDS: u32 = 3;
pub const DEFAULT_CODE_MAX_CONTINUATIONS: u32 = 2;
pub const DEFAULT_CODE_MAX_SAME_STAGE_RETRY: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeRunStage {
    Inspect,
    PlanNextStep,
    Edit,
    Verify,
    SummarizeOrContinue,
    Blocked,
    Completed,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeRunStatus {
    Running,
    Blocked,
    Completed,
    Failed,
    RecoverableInterrupted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifyOutcome {
    Passed,
    FailedWithBlocker,
    FailedNeedRepair,
    PartialVerified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeFinalOutcome {
    Success,
    Blocker,
    NeedsContinuation,
    Incomplete,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageBudget {
    pub max_stage_loops: u32,
    pub max_verify_retries: u32,
    pub max_edit_rounds: u32,
    pub max_continuations_per_run: u32,
    pub max_same_stage_retry: u32,
}

impl Default for StageBudget {
    fn default() -> Self {
        Self {
            max_stage_loops: DEFAULT_CODE_MAX_STAGE_LOOPS,
            max_verify_retries: DEFAULT_CODE_MAX_VERIFY_RETRIES,
            max_edit_rounds: DEFAULT_CODE_MAX_EDIT_ROUNDS,
            max_continuations_per_run: DEFAULT_CODE_MAX_CONTINUATIONS,
            max_same_stage_retry: DEFAULT_CODE_MAX_SAME_STAGE_RETRY,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeEvidenceRecord {
    pub id: String,
    pub kind: String,
    pub summary: String,
    pub source_stage: CodeRunStage,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeFileChangeRecord {
    pub path: String,
    pub change_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeTestResult {
    pub command: String,
    pub outcome: VerifyOutcome,
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeBlocker {
    pub code: String,
    pub message: String,
    pub source_stage: CodeRunStage,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StageInput {
    pub stage: CodeRunStage,
    pub user_goal: String,
    pub context_summary: String,
    #[serde(default)]
    pub existing_evidence: Vec<CodeEvidenceRecord>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StageOutput {
    pub stage: CodeRunStage,
    pub next_stage: CodeRunStage,
    pub objective: String,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    #[serde(default)]
    pub output: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StageResult {
    pub stage: CodeRunStage,
    pub success: bool,
    pub output: StageOutput,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_outcome: Option<VerifyOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker: Option<CodeBlocker>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CodeRunState {
    pub run_id: String,
    pub user_goal: String,
    pub current_stage: CodeRunStage,
    pub completed_steps: Vec<CodeRunStage>,
    pub tool_evidence: Vec<CodeEvidenceRecord>,
    pub file_changes: Vec<CodeFileChangeRecord>,
    pub test_results: Vec<CodeTestResult>,
    pub blockers: Vec<CodeBlocker>,
    pub remaining_budget: StageBudget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_model_partial: Option<String>,
    pub status: CodeRunStatus,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CodeRunCheckpoint {
    pub run_id: String,
    pub current_stage: CodeRunStage,
    pub completed_steps: Vec<CodeRunStage>,
    pub tool_evidence: Vec<CodeEvidenceRecord>,
    pub file_changes: Vec<CodeFileChangeRecord>,
    pub test_results: Vec<CodeTestResult>,
    pub blockers: Vec<CodeBlocker>,
    pub remaining_budget: StageBudget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_model_partial: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContinuationRequest {
    pub current_stage: CodeRunStage,
    pub completed_steps: Vec<CodeRunStage>,
    pub tool_evidence: Vec<CodeEvidenceRecord>,
    pub file_changes: Vec<CodeFileChangeRecord>,
    pub test_results: Vec<CodeTestResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_model_partial: Option<String>,
    pub remaining_budget: StageBudget,
    pub why_timeout: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeFinalDecision {
    pub outcome: CodeFinalOutcome,
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepRunnerTriggerDecision {
    pub should_enter: bool,
    pub reasons: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeTaskPrimaryGoal {
    Modify,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeTaskTargetKind {
    Code,
    Other,
}

#[derive(Clone, Debug)]
pub struct CodeTaskTriggerInput<'a> {
    pub user_request: &'a str,
    pub primary_goal: CodeTaskPrimaryGoal,
    pub target_kind: CodeTaskTargetKind,
    pub tools: &'a [EngineActionDefinition],
    pub execution_graph_triggered: bool,
}

impl CodeRunState {
    pub fn new(run_id: impl Into<String>, user_goal: impl Into<String>) -> Self {
        Self {
            run_id: run_id.into(),
            user_goal: user_goal.into(),
            current_stage: CodeRunStage::Inspect,
            completed_steps: Vec::new(),
            tool_evidence: Vec::new(),
            file_changes: Vec::new(),
            test_results: Vec::new(),
            blockers: Vec::new(),
            remaining_budget: StageBudget::default(),
            last_model_partial: None,
            status: CodeRunStatus::Running,
        }
    }

    pub fn checkpoint(&self) -> CodeRunCheckpoint {
        CodeRunCheckpoint {
            run_id: self.run_id.clone(),
            current_stage: self.current_stage,
            completed_steps: self.completed_steps.clone(),
            tool_evidence: self.tool_evidence.clone(),
            file_changes: self.file_changes.clone(),
            test_results: self.test_results.clone(),
            blockers: self.blockers.clone(),
            remaining_budget: self.remaining_budget.clone(),
            last_model_partial: self.last_model_partial.clone(),
        }
    }

    pub fn record_tool_result(
        &mut self,
        stage: CodeRunStage,
        tool_name: &str,
        tool: Option<&EngineActionDefinition>,
        result: &EngineResult,
    ) {
        if let Some(command) = result.command_output() {
            let outcome = if result.is_success() && command.exit_code.unwrap_or_default() == 0 {
                VerifyOutcome::Passed
            } else if command.timed_out {
                VerifyOutcome::FailedWithBlocker
            } else {
                VerifyOutcome::FailedNeedRepair
            };
            self.test_results.push(CodeTestResult {
                command: tool_name.to_owned(),
                outcome,
                summary: command_summary(command.stdout.as_str(), command.stderr.as_str()),
            });
            if command.timed_out {
                self.blockers.push(CodeBlocker {
                    code: "command_timeout".to_owned(),
                    message: result
                        .error_message()
                        .unwrap_or("verification command timed out")
                        .to_owned(),
                    source_stage: stage,
                });
            }
        }

        if result.is_failure() {
            if result.command_output().is_none() {
                if let Some(error) = result.error_message() {
                    self.blockers.push(CodeBlocker {
                        code: "tool_failed".to_owned(),
                        message: error.to_owned(),
                        source_stage: stage,
                    });
                }
            } else if matches!(
                result.command_output().map(|command| command.timed_out),
                Some(true)
            ) && result.error_message().is_some()
            {
                self.blockers.push(CodeBlocker {
                    code: "tool_failed".to_owned(),
                    message: result.error_message().unwrap_or_default().to_owned(),
                    source_stage: stage,
                });
            }
            return;
        }

        let permission = tool
            .map(|tool| tool.permission_level.clone())
            .unwrap_or(PermissionLevel::Execute);
        let kind = match permission {
            PermissionLevel::Read => "tool_read",
            PermissionLevel::Write => "tool_write",
            PermissionLevel::Execute => "tool_execute",
        };
        let evidence_id = format!("code-evidence-{}", self.tool_evidence.len() + 1);
        self.tool_evidence.push(CodeEvidenceRecord {
            id: evidence_id,
            kind: kind.to_owned(),
            summary: tool_name.to_owned(),
            source_stage: stage,
        });

        for change in result.file_changes() {
            self.file_changes.push(CodeFileChangeRecord {
                path: change.path.clone(),
                change_id: change.id.as_str().to_owned(),
            });
        }
    }

    pub fn complete_stage(&mut self, next: CodeRunStage) -> Result<(), String> {
        if !can_code_stage_transition(self.current_stage, next) {
            return Err(format!(
                "invalid code stage transition {:?} -> {:?}",
                self.current_stage, next
            ));
        }
        if self.remaining_budget.max_stage_loops == 0 {
            self.status = CodeRunStatus::Blocked;
            self.blockers.push(CodeBlocker {
                code: "stage_budget_exceeded".to_owned(),
                message: "code step runner stage budget was exhausted".to_owned(),
                source_stage: self.current_stage,
            });
            return Ok(());
        }
        self.remaining_budget.max_stage_loops -= 1;
        self.completed_steps.push(self.current_stage);
        self.current_stage = next;
        match next {
            CodeRunStage::Blocked => self.status = CodeRunStatus::Blocked,
            CodeRunStage::Completed => self.status = CodeRunStatus::Completed,
            CodeRunStage::Failed => self.status = CodeRunStatus::Failed,
            _ => self.status = CodeRunStatus::Running,
        }
        Ok(())
    }
}

pub fn can_code_stage_transition(from: CodeRunStage, to: CodeRunStage) -> bool {
    matches!(
        (from, to),
        (CodeRunStage::Inspect, CodeRunStage::PlanNextStep)
            | (CodeRunStage::Inspect, CodeRunStage::Edit)
            | (CodeRunStage::Inspect, CodeRunStage::Blocked)
            | (CodeRunStage::PlanNextStep, CodeRunStage::Edit)
            | (CodeRunStage::PlanNextStep, CodeRunStage::Verify)
            | (CodeRunStage::PlanNextStep, CodeRunStage::Blocked)
            | (CodeRunStage::Edit, CodeRunStage::Verify)
            | (CodeRunStage::Edit, CodeRunStage::Blocked)
            | (CodeRunStage::Verify, CodeRunStage::SummarizeOrContinue)
            | (CodeRunStage::Verify, CodeRunStage::Inspect)
            | (CodeRunStage::Verify, CodeRunStage::Edit)
            | (CodeRunStage::Verify, CodeRunStage::Blocked)
            | (
                CodeRunStage::SummarizeOrContinue,
                CodeRunStage::PlanNextStep,
            )
            | (CodeRunStage::SummarizeOrContinue, CodeRunStage::Completed)
            | (CodeRunStage::SummarizeOrContinue, CodeRunStage::Blocked)
    )
}

pub fn trigger_code_task_runner(input: CodeTaskTriggerInput<'_>) -> StepRunnerTriggerDecision {
    if input.execution_graph_triggered || input.primary_goal != CodeTaskPrimaryGoal::Modify {
        return StepRunnerTriggerDecision {
            should_enter: false,
            reasons: Vec::new(),
        };
    }

    let text = normalize(input.user_request);
    let mut reasons = Vec::new();
    if input.target_kind == CodeTaskTargetKind::Code {
        reasons.push("code_target".to_owned());
    }
    if mentions_real_file(&text) {
        reasons.push("real_file_evidence_needed".to_owned());
    }
    if asks_for_verification(&text) || has_command_tools(input.tools) {
        reasons.push("verification_or_command_required".to_owned());
    }
    if asks_for_cross_file_work(&text) {
        reasons.push("cross_file_or_multi_stage_shape".to_owned());
    }
    if asks_for_repair_loop(&text) {
        reasons.push("diagnose_edit_verify_loop".to_owned());
    }
    if asks_for_execution_not_discussion(&text) {
        reasons.push("execution_not_discussion".to_owned());
    }

    let strong_shape = reasons.iter().any(|reason| {
        matches!(
            reason.as_str(),
            "real_file_evidence_needed"
                | "verification_or_command_required"
                | "cross_file_or_multi_stage_shape"
                | "diagnose_edit_verify_loop"
                | "execution_not_discussion"
        )
    });
    StepRunnerTriggerDecision {
        should_enter: strong_shape && reasons.iter().any(|reason| reason == "code_target"),
        reasons,
    }
}

pub fn inspect_stage_input(state: &CodeRunState, context_summary: impl Into<String>) -> StageInput {
    StageInput {
        stage: CodeRunStage::Inspect,
        user_goal: state.user_goal.clone(),
        context_summary: context_summary.into(),
        existing_evidence: state.tool_evidence.clone(),
    }
}

pub fn stage_output_contract(stage: CodeRunStage) -> StageOutput {
    match stage {
        CodeRunStage::Inspect => StageOutput {
            stage,
            next_stage: CodeRunStage::PlanNextStep,
            objective:
                "Start with project_graph to understand modules, then use bounded symbol/search/find/read to locate target files, missing context, and the next stage."
                    .to_owned(),
            allowed_tools: vec![
                "project_graph".to_owned(),
                "symbol_search".to_owned(),
                "code_index".to_owned(),
                "list_directory".to_owned(),
                "find_files".to_owned(),
                "search_files".to_owned(),
                "read_file".to_owned(),
            ],
            output: json!({
                "location_findings": [],
                "missing_context": [],
                "next_stage_suggestion": "plan_next_step"
            }),
        },
        CodeRunStage::PlanNextStep => StageOutput {
            stage,
            next_stage: CodeRunStage::Edit,
            objective: "Choose exactly one next implementation or verification step.".to_owned(),
            allowed_tools: Vec::new(),
            output: json!({
                "next_stage": "edit",
                "next_objective": "",
                "allowed_tool_scope": []
            }),
        },
        CodeRunStage::Edit => StageOutput {
            stage,
            next_stage: CodeRunStage::Verify,
            objective: "Apply the minimal code change and record file evidence.".to_owned(),
            allowed_tools: vec![
                "apply_patch".to_owned(),
                "write_file".to_owned(),
                "edit_file".to_owned(),
            ],
            output: json!({
                "file_changes": [],
                "reason": "",
                "affected_files": []
            }),
        },
        CodeRunStage::Verify => StageOutput {
            stage,
            next_stage: CodeRunStage::SummarizeOrContinue,
            objective: "Run the narrowest available verification and classify the result."
                .to_owned(),
            allowed_tools: vec!["run_command".to_owned()],
            output: json!({
                "verify_outcome": "partial_verified",
                "commands": [],
                "blocker": null
            }),
        },
        CodeRunStage::SummarizeOrContinue => StageOutput {
            stage,
            next_stage: CodeRunStage::Completed,
            objective: "Summarize evidence or continue with a bounded next step.".to_owned(),
            allowed_tools: Vec::new(),
            output: json!({
                "final_ready": false,
                "continue_reason": null
            }),
        },
        CodeRunStage::Blocked | CodeRunStage::Completed | CodeRunStage::Failed => StageOutput {
            stage,
            next_stage: stage,
            objective: "Terminal stage.".to_owned(),
            allowed_tools: Vec::new(),
            output: json!({}),
        },
    }
}

pub fn continuation_request(
    checkpoint: &CodeRunCheckpoint,
    why_timeout: impl Into<String>,
) -> Result<ContinuationRequest, CodeBlocker> {
    if checkpoint.remaining_budget.max_continuations_per_run == 0 {
        return Err(CodeBlocker {
            code: "continuation_budget_exhausted".to_owned(),
            message: "model request timed out and continuation budget is exhausted".to_owned(),
            source_stage: checkpoint.current_stage,
        });
    }
    Ok(ContinuationRequest {
        current_stage: checkpoint.current_stage,
        completed_steps: checkpoint.completed_steps.clone(),
        tool_evidence: checkpoint.tool_evidence.clone(),
        file_changes: checkpoint.file_changes.clone(),
        test_results: checkpoint.test_results.clone(),
        last_model_partial: checkpoint.last_model_partial.clone(),
        remaining_budget: checkpoint.remaining_budget.clone(),
        why_timeout: why_timeout.into(),
    })
}

pub fn final_decision(state: &CodeRunState) -> CodeFinalDecision {
    if !state.blockers.is_empty() {
        return CodeFinalDecision {
            outcome: CodeFinalOutcome::Blocker,
            reasons: vec!["blocker evidence is present".to_owned()],
        };
    }
    if state.file_changes.is_empty() {
        return CodeFinalDecision {
            outcome: CodeFinalOutcome::Incomplete,
            reasons: vec!["no file change evidence is present".to_owned()],
        };
    }
    if state.test_results.is_empty() {
        return CodeFinalDecision {
            outcome: CodeFinalOutcome::NeedsContinuation,
            reasons: vec!["no verification evidence is present".to_owned()],
        };
    }
    if state
        .test_results
        .iter()
        .any(|result| result.outcome == VerifyOutcome::FailedNeedRepair)
    {
        return CodeFinalDecision {
            outcome: CodeFinalOutcome::NeedsContinuation,
            reasons: vec!["verification failed and can be repaired".to_owned()],
        };
    }
    if state
        .test_results
        .iter()
        .any(|result| result.outcome == VerifyOutcome::FailedWithBlocker)
    {
        return CodeFinalDecision {
            outcome: CodeFinalOutcome::Blocker,
            reasons: vec!["verification failed with blocker".to_owned()],
        };
    }
    if state
        .test_results
        .iter()
        .any(|result| result.outcome == VerifyOutcome::PartialVerified)
    {
        return CodeFinalDecision {
            outcome: CodeFinalOutcome::NeedsContinuation,
            reasons: vec!["verification is partial".to_owned()],
        };
    }
    CodeFinalDecision {
        outcome: CodeFinalOutcome::Success,
        reasons: vec!["file change and verification evidence are present".to_owned()],
    }
}

pub fn code_stage_name(stage: CodeRunStage) -> &'static str {
    match stage {
        CodeRunStage::Inspect => "inspect",
        CodeRunStage::PlanNextStep => "plan_next_step",
        CodeRunStage::Edit => "edit",
        CodeRunStage::Verify => "verify",
        CodeRunStage::SummarizeOrContinue => "summarize_or_continue",
        CodeRunStage::Blocked => "blocked",
        CodeRunStage::Completed => "completed",
        CodeRunStage::Failed => "failed",
    }
}

pub fn code_status_name(status: CodeRunStatus) -> &'static str {
    match status {
        CodeRunStatus::Running => "running",
        CodeRunStatus::Blocked => "blocked",
        CodeRunStatus::Completed => "completed",
        CodeRunStatus::Failed => "failed",
        CodeRunStatus::RecoverableInterrupted => "recoverable_interrupted",
    }
}

pub fn verify_outcome_name(outcome: VerifyOutcome) -> &'static str {
    match outcome {
        VerifyOutcome::Passed => "passed",
        VerifyOutcome::FailedWithBlocker => "failed_with_blocker",
        VerifyOutcome::FailedNeedRepair => "failed_need_repair",
        VerifyOutcome::PartialVerified => "partial_verified",
    }
}

pub fn suggested_verification_commands(state: &CodeRunState) -> Vec<String> {
    let paths = state
        .file_changes
        .iter()
        .map(|change| change.path.as_str())
        .collect::<Vec<_>>();
    if paths.is_empty() {
        return Vec::new();
    }
    let mut commands = Vec::new();
    if paths.iter().any(|path| path.starts_with("crates/")) {
        commands.push("cargo test -p <affected-crate>".to_owned());
        commands.push("cargo check -p <affected-crate>".to_owned());
    } else if paths
        .iter()
        .any(|path| path.ends_with(".rs") || *path == "Cargo.toml")
    {
        commands.push("cargo test --workspace".to_owned());
        commands.push("cargo check --workspace".to_owned());
    }
    if paths
        .iter()
        .any(|path| path.starts_with("apps/desktop-ui/"))
    {
        commands.push("npm run test --prefix apps/desktop-ui".to_owned());
        commands.push("npm run build --prefix apps/desktop-ui".to_owned());
    } else if paths.iter().any(|path| {
        path.ends_with(".ts")
            || path.ends_with(".tsx")
            || path.ends_with(".js")
            || path.ends_with(".jsx")
    }) {
        commands.push("npm run test".to_owned());
        commands.push("npm run build".to_owned());
    }
    if paths.iter().any(|path| path.ends_with(".md")) {
        commands.push("documentation-only change; no code verification required".to_owned());
    }
    dedupe_preserve_order(commands)
}

fn dedupe_preserve_order(values: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for value in values {
        if !out.contains(&value) {
            out.push(value);
        }
    }
    out
}

fn normalize(input: &str) -> String {
    input
        .replace("\r\n", "\n")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn contains_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

fn mentions_real_file(text: &str) -> bool {
    contains_any(
        text,
        &[
            ".rs", ".ts", ".tsx", ".js", ".jsx", ".py", ".java", ".go", ".css", ".html", ".toml",
            ".json", "src/", "crates/", "apps/",
        ],
    )
}

fn asks_for_verification(text: &str) -> bool {
    contains_any(
        text,
        &[
            "test",
            "tests",
            "cargo test",
            "npm test",
            "verify",
            "lint",
            "clippy",
            "typecheck",
            "run checks",
            "run tests",
            "验证",
            "check",
        ],
    )
}

fn asks_for_cross_file_work(text: &str) -> bool {
    contains_any(
        text,
        &[
            "across files",
            "multiple files",
            "cross-file",
            "project",
            "repo",
            "search",
            "locate",
            "trace",
            "很多文件",
            "多个文件",
            "cross file",
            "搜索",
            "定位",
            "链路",
        ],
    )
}

fn asks_for_repair_loop(text: &str) -> bool {
    contains_any(
        text,
        &[
            "fix",
            "bug",
            "diagnose",
            "root cause",
            "repair",
            "continue until",
            "修复",
            "bug",
            "根因",
            "诊断",
            "直到修好",
        ],
    )
}

fn asks_for_execution_not_discussion(text: &str) -> bool {
    contains_any(
        text,
        &[
            "implement",
            "edit",
            "modify",
            "apply",
            "don't just",
            "not just plan",
            "直接实现",
            "不要只给方案",
            "修改",
            "实现",
            "develop",
        ],
    )
}

fn has_command_tools(tools: &[EngineActionDefinition]) -> bool {
    tools
        .iter()
        .any(|tool| tool.name.contains("run") || tool.name.contains("command"))
}

fn command_summary(stdout: &str, stderr: &str) -> String {
    let mut summary = String::new();
    if !stdout.trim().is_empty() {
        summary.push_str(stdout.trim().lines().next().unwrap_or_default());
    }
    if !stderr.trim().is_empty() {
        if !summary.is_empty() {
            summary.push_str(" | ");
        }
        summary.push_str(stderr.trim().lines().next().unwrap_or_default());
    }
    summary.chars().take(240).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::{ChangeId, CommandOutput, FileChange};
    use serde_json::json;

    fn tool(name: &str, permission_level: PermissionLevel) -> EngineActionDefinition {
        EngineActionDefinition {
            name: name.to_owned(),
            description: String::new(),
            input_schema: json!({"type": "object"}),
            permission_level,
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
        }
    }

    #[test]
    fn code_step_runner_triggers_for_code_modify_shape() {
        let decision = trigger_code_task_runner(CodeTaskTriggerInput {
            user_request: "modify src/main.rs and run cargo test",
            primary_goal: CodeTaskPrimaryGoal::Modify,
            target_kind: CodeTaskTargetKind::Code,
            tools: &[tool("run_command", PermissionLevel::Execute)],
            execution_graph_triggered: false,
        });

        assert!(decision.should_enter);
        assert!(decision
            .reasons
            .contains(&"real_file_evidence_needed".to_owned()));
        assert!(decision
            .reasons
            .contains(&"verification_or_command_required".to_owned()));
    }

    #[test]
    fn code_step_runner_does_not_trigger_for_answer_or_artifact() {
        let answer_decision = trigger_code_task_runner(CodeTaskTriggerInput {
            user_request: "explain Capability Map",
            primary_goal: CodeTaskPrimaryGoal::Other,
            target_kind: CodeTaskTargetKind::Other,
            tools: &[],
            execution_graph_triggered: false,
        });
        assert!(!answer_decision.should_enter);

        let artifact_decision = trigger_code_task_runner(CodeTaskTriggerInput {
            user_request: "I need a PDF artifact",
            primary_goal: CodeTaskPrimaryGoal::Other,
            target_kind: CodeTaskTargetKind::Other,
            tools: &[],
            execution_graph_triggered: true,
        });
        assert!(!artifact_decision.should_enter);
    }

    #[test]
    fn complexity_alone_does_not_trigger_without_code_shape() {
        let decision = trigger_code_task_runner(CodeTaskTriggerInput {
            user_request: "complex task with many files and many locations to search",
            primary_goal: CodeTaskPrimaryGoal::Other,
            target_kind: CodeTaskTargetKind::Other,
            tools: &[tool("run_command", PermissionLevel::Execute)],
            execution_graph_triggered: false,
        });

        assert!(!decision.should_enter);
    }

    #[test]
    fn stage_transition_and_budget_are_enforced() {
        let mut state = CodeRunState::new("run-1", "fix bug");
        assert!(state.complete_stage(CodeRunStage::PlanNextStep).is_ok());
        assert_eq!(state.current_stage, CodeRunStage::PlanNextStep);
        assert!(state.complete_stage(CodeRunStage::Completed).is_err());
    }

    #[test]
    fn verify_failed_need_repair_is_not_terminal_failure() {
        let mut state = CodeRunState::new("run-1", "fix bug");
        state.file_changes.push(CodeFileChangeRecord {
            path: "src/main.rs".to_owned(),
            change_id: "change-1".to_owned(),
        });
        state.test_results.push(CodeTestResult {
            command: "cargo test".to_owned(),
            outcome: VerifyOutcome::FailedNeedRepair,
            summary: "one test failed".to_owned(),
        });

        let decision = final_decision(&state);

        assert_eq!(decision.outcome, CodeFinalOutcome::NeedsContinuation);
    }

    #[test]
    fn last_model_partial_alone_cannot_complete() {
        let mut state = CodeRunState::new("run-1", "fix bug");
        state.last_model_partial = Some("I changed the file and tests passed".to_owned());

        let decision = final_decision(&state);

        assert_eq!(decision.outcome, CodeFinalOutcome::Incomplete);
    }

    #[test]
    fn continuation_request_requires_budget_and_carries_state() {
        let mut state = CodeRunState::new("run-1", "fix bug");
        state.completed_steps.push(CodeRunStage::Inspect);
        state.tool_evidence.push(CodeEvidenceRecord {
            id: "ev-1".to_owned(),
            kind: "tool_read".to_owned(),
            summary: "read_file".to_owned(),
            source_stage: CodeRunStage::Inspect,
        });
        state.file_changes.push(CodeFileChangeRecord {
            path: "src/main.rs".to_owned(),
            change_id: "change-1".to_owned(),
        });
        state.last_model_partial = Some("partial reasoning".to_owned());

        let request = continuation_request(&state.checkpoint(), "model_idle_timeout").unwrap();

        assert_eq!(request.current_stage, CodeRunStage::Inspect);
        assert_eq!(request.completed_steps, vec![CodeRunStage::Inspect]);
        assert_eq!(request.file_changes.len(), 1);
        assert_eq!(request.why_timeout, "model_idle_timeout");
    }

    #[test]
    fn continuation_budget_exhaustion_returns_blocker() {
        let mut state = CodeRunState::new("run-1", "fix bug");
        state.remaining_budget.max_continuations_per_run = 0;

        let blocker = continuation_request(&state.checkpoint(), "model_timeout").unwrap_err();

        assert_eq!(blocker.code, "continuation_budget_exhausted");
    }

    #[test]
    fn suggested_verification_commands_follow_changed_paths() {
        let mut state = CodeRunState::new("run-1", "fix bug");
        state.file_changes.push(CodeFileChangeRecord {
            path: "crates/opend-core/src/internal.rs".to_owned(),
            change_id: "change-1".to_owned(),
        });
        state.file_changes.push(CodeFileChangeRecord {
            path: "apps/desktop-ui/src/App.tsx".to_owned(),
            change_id: "change-2".to_owned(),
        });

        let commands = suggested_verification_commands(&state);

        assert!(commands.contains(&"cargo test -p <affected-crate>".to_owned()));
        assert!(commands.contains(&"npm run test --prefix apps/desktop-ui".to_owned()));
    }

    #[test]
    fn inspect_stage_contract_starts_with_project_graph_without_search_code_alias() {
        let output = stage_output_contract(CodeRunStage::Inspect);

        assert!(output.objective.contains("Start with project_graph"));
        assert_eq!(
            output.allowed_tools.first().map(String::as_str),
            Some("project_graph")
        );
        assert!(output.allowed_tools.contains(&"symbol_search".to_owned()));
        assert!(output.allowed_tools.contains(&"code_index".to_owned()));
        assert!(output.allowed_tools.contains(&"search_files".to_owned()));
        assert!(!output.allowed_tools.contains(&"search_code".to_owned()));
    }

    #[test]
    fn records_file_change_and_verification_evidence_from_tools() {
        let mut state = CodeRunState::new("run-1", "fix bug");
        let result = EngineResult::ok("")
            .with_data(json!({}))
            .with_command(CommandOutput {
                stdout: "ok".to_owned(),
                stderr: String::new(),
                stdout_ref: None,
                stderr_ref: None,
                exit_code: Some(0),
                timed_out: false,
                truncated: false,
            })
            .with_file_change(FileChange {
                id: ChangeId::from("change-1"),
                path: "src/main.rs".to_owned(),
                before_hash: None,
                after_hash: None,
                diff: None,
                diff_ref: None,
                diff_truncated: false,
            });

        state.record_tool_result(
            CodeRunStage::Edit,
            "run_command",
            Some(&tool("run_command", PermissionLevel::Execute)),
            &result,
        );

        assert_eq!(state.file_changes.len(), 1);
        assert_eq!(state.test_results[0].outcome, VerifyOutcome::Passed);
    }
}
