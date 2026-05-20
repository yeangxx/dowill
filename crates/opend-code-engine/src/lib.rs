//! Controlled multi-stage execution contract for code tasks.

use opend_protocol::{
    ArtifactRef, CommandOutput, EngineActionDefinition, EngineActionSideEffect, EngineArtifact,
    EngineEffect, EngineResult, EngineResultStatus, PermissionLevel,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const CODE_RUN_PROTOCOL_VERSION: u16 = 1;
pub const DEFAULT_CODE_MAX_STAGE_LOOPS: u32 = 12;
pub const DEFAULT_CODE_MAX_VERIFY_RETRIES: u32 = 2;
pub const DEFAULT_CODE_MAX_EDIT_ROUNDS: u32 = 3;
pub const DEFAULT_CODE_MAX_CONTINUATIONS: u32 = 2;
pub const DEFAULT_CODE_MAX_SAME_STAGE_RETRY: u32 = 1;
pub const DEFAULT_CODE_MAX_REPAIR_ROUNDS: u32 = 2;

fn default_code_run_protocol_version() -> u16 {
    CODE_RUN_PROTOCOL_VERSION
}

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeEvidenceKind {
    #[default]
    TaskIntent,
    ProjectGraph,
    FileRead,
    FileSearch,
    SymbolSearch,
    CodeIndex,
    PatchPreview,
    FileMutation,
    VerificationCommand,
    VerificationResult,
    FailureObservation,
    RepairHypothesis,
    Blocker,
    FinalSynthesis,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceTrust {
    #[default]
    TrustedLocal,
    UserAttachment,
    GeneratedArtifact,
    PluginExternal,
    UntrustedWeb,
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolTrustTier {
    #[default]
    BuiltinTrusted,
    ProjectLocal,
    GeneratedTemporary,
    GeneratedPersistent,
    PluginExternal,
    McpExternal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationKind {
    #[default]
    UnitTest,
    IntegrationTest,
    Typecheck,
    Build,
    Lint,
    FormatCheck,
    Smoke,
    ManualNotRequired,
    DocumentationOnly,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationResultStatus {
    #[default]
    Passed,
    FailedNeedRepair,
    FailedWithBlocker,
    PartialVerified,
    SkippedWithReason,
    EnvironmentBlocked,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationAcceptance {
    #[default]
    RequiredChecksPass,
    PartialAccepted,
    DocumentationOnlyAccepted,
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
pub struct StagePolicy {
    pub stage: CodeRunStage,
    pub allowed_capability_tags: Vec<String>,
    pub forbidden_capability_tags: Vec<String>,
    pub allowed_permission_levels: Vec<PermissionLevel>,
    pub forbidden_side_effects: Vec<EngineActionSideEffect>,
    pub allowed_trust_tiers: Vec<ToolTrustTier>,
    pub required_evidence_to_exit: Vec<CodeEvidenceKind>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagePolicyDecision {
    pub allowed: bool,
    pub reason: String,
    pub tool_stage: CodeRunStage,
    pub trust_tier: ToolTrustTier,
    pub used_metadata: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeEvidenceRecord {
    pub id: String,
    pub kind: String,
    pub summary: String,
    pub source_stage: CodeRunStage,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CodeEvidenceRecordV1 {
    pub id: String,
    pub kind: CodeEvidenceKind,
    pub source_stage: CodeRunStage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_name: Option<String>,
    #[serde(default)]
    pub artifact_refs: Vec<ArtifactRef>,
    #[serde(default)]
    pub affected_files: Vec<String>,
    pub trust: EvidenceTrust,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub diagnostics: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CodeEvidenceLedger {
    #[serde(default)]
    pub records: Vec<CodeEvidenceRecordV1>,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationCheck {
    pub id: String,
    pub kind: VerificationKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default)]
    pub capability_tags: Vec<String>,
    #[serde(default)]
    pub affected_files: Vec<String>,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedVerificationCheck {
    pub id: String,
    pub kind: VerificationKind,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationRetryPolicy {
    pub max_retries: u32,
}

impl Default for VerificationRetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: DEFAULT_CODE_MAX_VERIFY_RETRIES,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationPolicy {
    #[serde(default)]
    pub required_checks: Vec<VerificationCheck>,
    #[serde(default)]
    pub optional_checks: Vec<VerificationCheck>,
    #[serde(default)]
    pub expensive_checks: Vec<VerificationCheck>,
    #[serde(default)]
    pub skipped_checks: Vec<SkippedVerificationCheck>,
    pub minimum_acceptance: VerificationAcceptance,
    pub retry_policy: VerificationRetryPolicy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationResultRecord {
    pub check_id: String,
    pub status: VerificationResultStatus,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationPolicyState {
    pub policy: VerificationPolicy,
    #[serde(default)]
    pub results: Vec<VerificationResultRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairRecord {
    pub id: String,
    pub failed_command: String,
    pub key_error: String,
    #[serde(default)]
    pub attempted_fix: Option<String>,
    #[serde(default)]
    pub excluded_hypotheses: Vec<String>,
    pub next_repair_goal: String,
    pub source_stage: CodeRunStage,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairLoopState {
    #[serde(default)]
    pub records: Vec<RepairRecord>,
    pub max_repair_rounds: u32,
    pub remaining_repair_rounds: u32,
}

impl Default for RepairLoopState {
    fn default() -> Self {
        Self {
            records: Vec::new(),
            max_repair_rounds: DEFAULT_CODE_MAX_REPAIR_ROUNDS,
            remaining_repair_rounds: DEFAULT_CODE_MAX_REPAIR_ROUNDS,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CodeHandoffRequest {
    pub run_id: String,
    pub user_goal: String,
    pub current_stage: CodeRunStage,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    pub allowed_capability_tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatchProposalArtifact {
    pub id: String,
    pub summary: String,
    #[serde(default)]
    pub affected_files: Vec<String>,
    #[serde(default)]
    pub artifact_refs: Vec<ArtifactRef>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerificationRequest {
    pub id: String,
    #[serde(default)]
    pub checks: Vec<VerificationCheck>,
    #[serde(default)]
    pub affected_files: Vec<String>,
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
    pub allowed_capability_tags: Vec<String>,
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
    #[serde(default = "default_code_run_protocol_version")]
    pub protocol_version: u16,
    pub run_id: String,
    pub user_goal: String,
    pub current_stage: CodeRunStage,
    pub completed_steps: Vec<CodeRunStage>,
    pub tool_evidence: Vec<CodeEvidenceRecord>,
    #[serde(default)]
    pub evidence: CodeEvidenceLedger,
    pub file_changes: Vec<CodeFileChangeRecord>,
    pub test_results: Vec<CodeTestResult>,
    #[serde(default)]
    pub verification: VerificationPolicyState,
    #[serde(default)]
    pub repair: RepairLoopState,
    pub blockers: Vec<CodeBlocker>,
    pub remaining_budget: StageBudget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_model_partial: Option<String>,
    pub status: CodeRunStatus,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CodeRunCheckpoint {
    #[serde(default = "default_code_run_protocol_version")]
    pub protocol_version: u16,
    pub run_id: String,
    pub current_stage: CodeRunStage,
    pub completed_steps: Vec<CodeRunStage>,
    pub tool_evidence: Vec<CodeEvidenceRecord>,
    #[serde(default)]
    pub evidence: CodeEvidenceLedger,
    pub file_changes: Vec<CodeFileChangeRecord>,
    pub test_results: Vec<CodeTestResult>,
    #[serde(default)]
    pub verification: VerificationPolicyState,
    #[serde(default)]
    pub repair: RepairLoopState,
    pub blockers: Vec<CodeBlocker>,
    pub remaining_budget: StageBudget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_model_partial: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContinuationRequest {
    #[serde(default = "default_code_run_protocol_version")]
    pub protocol_version: u16,
    pub current_stage: CodeRunStage,
    pub completed_steps: Vec<CodeRunStage>,
    pub tool_evidence: Vec<CodeEvidenceRecord>,
    #[serde(default)]
    pub evidence: CodeEvidenceLedger,
    pub file_changes: Vec<CodeFileChangeRecord>,
    pub test_results: Vec<CodeTestResult>,
    #[serde(default)]
    pub verification: VerificationPolicyState,
    #[serde(default)]
    pub repair: RepairLoopState,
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
            protocol_version: CODE_RUN_PROTOCOL_VERSION,
            run_id: run_id.into(),
            user_goal: user_goal.into(),
            current_stage: CodeRunStage::Inspect,
            completed_steps: Vec::new(),
            tool_evidence: Vec::new(),
            evidence: CodeEvidenceLedger::default(),
            file_changes: Vec::new(),
            test_results: Vec::new(),
            verification: VerificationPolicyState::default(),
            repair: RepairLoopState::default(),
            blockers: Vec::new(),
            remaining_budget: StageBudget::default(),
            last_model_partial: None,
            status: CodeRunStatus::Running,
        }
    }

    pub fn checkpoint(&self) -> CodeRunCheckpoint {
        CodeRunCheckpoint {
            protocol_version: self.protocol_version,
            run_id: self.run_id.clone(),
            current_stage: self.current_stage,
            completed_steps: self.completed_steps.clone(),
            tool_evidence: self.tool_evidence.clone(),
            evidence: self.evidence.clone(),
            file_changes: self.file_changes.clone(),
            test_results: self.test_results.clone(),
            verification: self.verification.clone(),
            repair: self.repair.clone(),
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
        self.record_evidence_from_result(stage, tool_name, tool, result);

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
            self.verification.results.push(VerificationResultRecord {
                check_id: format!("verification-{}", self.verification.results.len() + 1),
                status: verification_result_status(outcome, result),
                summary: command_summary(command.stdout.as_str(), command.stderr.as_str()),
                command: Some(tool_name.to_owned()),
            });
            if matches!(outcome, VerifyOutcome::FailedNeedRepair) {
                self.record_repair_needed(stage, tool_name, command, result);
            }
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

    fn record_evidence_from_result(
        &mut self,
        stage: CodeRunStage,
        tool_name: &str,
        tool: Option<&EngineActionDefinition>,
        result: &EngineResult,
    ) {
        let kind = evidence_kind_for_result(stage, tool, result);
        let record = CodeEvidenceRecordV1 {
            id: format!("code-evidence-v1-{}", self.evidence.records.len() + 1),
            kind,
            source_stage: stage,
            engine_call_id: None,
            engine_id: tool.and_then(|tool| tool.engine_id.clone()),
            action_name: Some(tool_name.to_owned()),
            artifact_refs: artifact_refs_from_result(result),
            affected_files: affected_files_from_result(result),
            trust: evidence_trust_for_tool(tool),
            summary: bounded_summary(result),
            diagnostics: result.diagnostics.clone(),
        };
        self.evidence.records.push(record);
    }

    fn record_repair_needed(
        &mut self,
        stage: CodeRunStage,
        tool_name: &str,
        command: &CommandOutput,
        result: &EngineResult,
    ) {
        let key_error = command_summary(command.stdout.as_str(), command.stderr.as_str());
        let key_error = if key_error.is_empty() {
            result
                .error_message()
                .unwrap_or("verification failed without a detailed error")
                .to_owned()
        } else {
            key_error
        };
        self.repair.records.push(RepairRecord {
            id: format!("repair-{}", self.repair.records.len() + 1),
            failed_command: tool_name.to_owned(),
            key_error,
            attempted_fix: None,
            excluded_hypotheses: Vec::new(),
            next_repair_goal: "repair the failing verification and rerun the narrowest check"
                .to_owned(),
            source_stage: stage,
        });
        self.repair.remaining_repair_rounds = self.repair.remaining_repair_rounds.saturating_sub(1);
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

pub fn stage_policy(stage: CodeRunStage) -> StagePolicy {
    match stage {
        CodeRunStage::Inspect => StagePolicy {
            stage,
            allowed_capability_tags: tags([
                "project.read",
                "code.inspect",
                "code.search",
                "code.symbols",
            ]),
            forbidden_capability_tags: tags([
                "project.write",
                "project.write.preview",
                "command.execute",
            ]),
            allowed_permission_levels: vec![PermissionLevel::Read],
            forbidden_side_effects: vec![
                EngineActionSideEffect::Write,
                EngineActionSideEffect::Execute,
                EngineActionSideEffect::Network,
            ],
            allowed_trust_tiers: vec![ToolTrustTier::BuiltinTrusted, ToolTrustTier::ProjectLocal],
            required_evidence_to_exit: vec![
                CodeEvidenceKind::ProjectGraph,
                CodeEvidenceKind::FileRead,
                CodeEvidenceKind::FileSearch,
                CodeEvidenceKind::SymbolSearch,
                CodeEvidenceKind::CodeIndex,
                CodeEvidenceKind::Blocker,
            ],
        },
        CodeRunStage::PlanNextStep => StagePolicy {
            stage,
            allowed_capability_tags: tags([
                "project.read",
                "code.inspect",
                "code.search",
                "code.symbols",
                "project.write.preview",
                "project.write",
                "command.execute",
            ]),
            forbidden_capability_tags: Vec::new(),
            allowed_permission_levels: vec![
                PermissionLevel::Read,
                PermissionLevel::Write,
                PermissionLevel::Execute,
            ],
            forbidden_side_effects: Vec::new(),
            allowed_trust_tiers: vec![ToolTrustTier::BuiltinTrusted, ToolTrustTier::ProjectLocal],
            required_evidence_to_exit: Vec::new(),
        },
        CodeRunStage::Edit => StagePolicy {
            stage,
            allowed_capability_tags: tags([
                "project.read",
                "code.inspect",
                "code.search",
                "code.symbols",
                "project.write.preview",
                "project.write",
            ]),
            forbidden_capability_tags: tags(["command.execute"]),
            allowed_permission_levels: vec![PermissionLevel::Read, PermissionLevel::Write],
            forbidden_side_effects: vec![EngineActionSideEffect::Execute],
            allowed_trust_tiers: vec![ToolTrustTier::BuiltinTrusted, ToolTrustTier::ProjectLocal],
            required_evidence_to_exit: vec![
                CodeEvidenceKind::FileMutation,
                CodeEvidenceKind::Blocker,
            ],
        },
        CodeRunStage::Verify => StagePolicy {
            stage,
            allowed_capability_tags: tags([
                "command.execute",
                "code.verify.test",
                "code.verify.build",
                "code.verify.lint",
            ]),
            forbidden_capability_tags: tags(["project.write", "project.write.preview"]),
            allowed_permission_levels: vec![PermissionLevel::Execute],
            forbidden_side_effects: Vec::new(),
            allowed_trust_tiers: vec![ToolTrustTier::BuiltinTrusted, ToolTrustTier::ProjectLocal],
            required_evidence_to_exit: vec![
                CodeEvidenceKind::VerificationCommand,
                CodeEvidenceKind::VerificationResult,
                CodeEvidenceKind::Blocker,
            ],
        },
        CodeRunStage::SummarizeOrContinue => StagePolicy {
            stage,
            allowed_capability_tags: tags([
                "project.read",
                "code.inspect",
                "code.search",
                "code.symbols",
                "command.execute",
            ]),
            forbidden_capability_tags: tags(["project.write", "project.write.preview"]),
            allowed_permission_levels: vec![PermissionLevel::Read, PermissionLevel::Execute],
            forbidden_side_effects: Vec::new(),
            allowed_trust_tiers: vec![ToolTrustTier::BuiltinTrusted, ToolTrustTier::ProjectLocal],
            required_evidence_to_exit: Vec::new(),
        },
        CodeRunStage::Blocked | CodeRunStage::Completed | CodeRunStage::Failed => StagePolicy {
            stage,
            allowed_capability_tags: Vec::new(),
            forbidden_capability_tags: tags([
                "project.write",
                "project.write.preview",
                "command.execute",
            ]),
            allowed_permission_levels: Vec::new(),
            forbidden_side_effects: vec![
                EngineActionSideEffect::Write,
                EngineActionSideEffect::Execute,
                EngineActionSideEffect::Network,
            ],
            allowed_trust_tiers: Vec::new(),
            required_evidence_to_exit: Vec::new(),
        },
    }
}

pub fn stage_policy_allows_tool(
    stage: CodeRunStage,
    tool: &EngineActionDefinition,
) -> StagePolicyDecision {
    let policy = stage_policy(stage);
    let trust_tier = tool_trust_tier(tool);
    let tool_stage = code_stage_for_tool_definition(tool);
    if !policy.allowed_trust_tiers.contains(&trust_tier) {
        return StagePolicyDecision {
            allowed: false,
            reason: "tool trust tier is not allowed for code stage".to_owned(),
            tool_stage,
            trust_tier,
            used_metadata: true,
        };
    }
    if !policy
        .allowed_permission_levels
        .contains(&tool.permission_level)
    {
        return StagePolicyDecision {
            allowed: false,
            reason: "tool permission level is not allowed for code stage".to_owned(),
            tool_stage,
            trust_tier,
            used_metadata: true,
        };
    }
    if has_forbidden_tag(&tool.capability_tags, &policy.forbidden_capability_tags) {
        return StagePolicyDecision {
            allowed: false,
            reason: "tool capability tag is forbidden for code stage".to_owned(),
            tool_stage,
            trust_tier,
            used_metadata: true,
        };
    }
    if has_forbidden_side_effect(&tool.side_effects, &policy.forbidden_side_effects) {
        return StagePolicyDecision {
            allowed: false,
            reason: "tool side effect is forbidden for code stage".to_owned(),
            tool_stage,
            trust_tier,
            used_metadata: true,
        };
    }
    let allowed = if tool.capability_tags.is_empty() {
        true
    } else {
        has_allowed_tag(&tool.capability_tags, &policy.allowed_capability_tags)
    };
    StagePolicyDecision {
        allowed,
        reason: if allowed {
            "tool metadata matches code stage policy".to_owned()
        } else {
            "tool has no capability tag allowed for code stage".to_owned()
        },
        tool_stage,
        trust_tier,
        used_metadata: true,
    }
}

pub fn code_stage_for_tool_definition(tool: &EngineActionDefinition) -> CodeRunStage {
    if has_tag_prefix(&tool.capability_tags, "code.verify.")
        || has_tag(&tool.capability_tags, "command.execute")
    {
        return CodeRunStage::Verify;
    }
    if has_tag(&tool.capability_tags, "project.write")
        || has_tag(&tool.capability_tags, "project.write.preview")
    {
        return CodeRunStage::Edit;
    }
    if matches!(tool.permission_level, PermissionLevel::Write) {
        return CodeRunStage::Edit;
    }
    if matches!(tool.permission_level, PermissionLevel::Execute) {
        return CodeRunStage::Verify;
    }
    CodeRunStage::Inspect
}

pub fn tool_trust_tier(tool: &EngineActionDefinition) -> ToolTrustTier {
    match tool.engine_id.as_deref() {
        Some("plugin_mcp") => ToolTrustTier::McpExternal,
        Some("tool") => ToolTrustTier::GeneratedPersistent,
        Some("file" | "code" | "command" | "search" | "data" | "document") => {
            ToolTrustTier::BuiltinTrusted
        }
        Some(_) if has_tag(&tool.capability_tags, "plugin.call") => ToolTrustTier::PluginExternal,
        Some(_) => ToolTrustTier::ProjectLocal,
        None if has_tag(&tool.capability_tags, "plugin.call") => ToolTrustTier::PluginExternal,
        None => ToolTrustTier::ProjectLocal,
    }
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
            allowed_capability_tags: stage_policy(stage).allowed_capability_tags,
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
            allowed_capability_tags: stage_policy(stage).allowed_capability_tags,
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
            allowed_capability_tags: stage_policy(stage).allowed_capability_tags,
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
            allowed_capability_tags: stage_policy(stage).allowed_capability_tags,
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
            allowed_capability_tags: stage_policy(stage).allowed_capability_tags,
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
            allowed_capability_tags: Vec::new(),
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
        protocol_version: checkpoint.protocol_version,
        current_stage: checkpoint.current_stage,
        completed_steps: checkpoint.completed_steps.clone(),
        tool_evidence: checkpoint.tool_evidence.clone(),
        evidence: checkpoint.evidence.clone(),
        file_changes: checkpoint.file_changes.clone(),
        test_results: checkpoint.test_results.clone(),
        verification: checkpoint.verification.clone(),
        repair: checkpoint.repair.clone(),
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
    let has_mutation_evidence = !state.file_changes.is_empty()
        || state
            .evidence
            .records
            .iter()
            .any(|record| record.kind == CodeEvidenceKind::FileMutation);
    if !has_mutation_evidence {
        return CodeFinalDecision {
            outcome: CodeFinalOutcome::Incomplete,
            reasons: vec!["no file change evidence is present".to_owned()],
        };
    }
    let has_verification_evidence = !state.test_results.is_empty()
        || state.verification.results.iter().any(|result| {
            matches!(
                result.status,
                VerificationResultStatus::Passed
                    | VerificationResultStatus::PartialVerified
                    | VerificationResultStatus::SkippedWithReason
            )
        })
        || !state.verification.policy.skipped_checks.is_empty();
    if !has_verification_evidence {
        return CodeFinalDecision {
            outcome: CodeFinalOutcome::NeedsContinuation,
            reasons: vec!["no verification evidence is present".to_owned()],
        };
    }
    if state.repair.remaining_repair_rounds == 0 && !state.repair.records.is_empty() {
        return CodeFinalDecision {
            outcome: CodeFinalOutcome::Blocker,
            reasons: vec!["repair budget is exhausted".to_owned()],
        };
    }
    if state
        .test_results
        .iter()
        .any(|result| result.outcome == VerifyOutcome::FailedNeedRepair)
        || state
            .verification
            .results
            .iter()
            .any(|result| result.status == VerificationResultStatus::FailedNeedRepair)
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
        || state.verification.results.iter().any(|result| {
            matches!(
                result.status,
                VerificationResultStatus::FailedWithBlocker
                    | VerificationResultStatus::EnvironmentBlocked
                    | VerificationResultStatus::Cancelled
            )
        })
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
        || state
            .verification
            .results
            .iter()
            .any(|result| result.status == VerificationResultStatus::PartialVerified)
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
    tools.iter().any(|tool| {
        has_tag(&tool.capability_tags, "command.execute")
            || matches!(tool.permission_level, PermissionLevel::Execute)
            || tool.name.contains("run")
            || tool.name.contains("command")
    })
}

fn tags<const N: usize>(values: [&str; N]) -> Vec<String> {
    values.into_iter().map(ToOwned::to_owned).collect()
}

fn has_tag(tags: &[String], tag: &str) -> bool {
    tags.iter().any(|value| value == tag)
}

fn has_tag_prefix(tags: &[String], prefix: &str) -> bool {
    tags.iter().any(|value| value.starts_with(prefix))
}

fn has_allowed_tag(tags: &[String], allowed_tags: &[String]) -> bool {
    !allowed_tags.is_empty()
        && tags
            .iter()
            .any(|tag| allowed_tags.iter().any(|allowed| allowed == tag))
}

fn has_forbidden_tag(tags: &[String], forbidden_tags: &[String]) -> bool {
    tags.iter()
        .any(|tag| forbidden_tags.iter().any(|forbidden| forbidden == tag))
}

fn has_forbidden_side_effect(
    side_effects: &[EngineActionSideEffect],
    forbidden_side_effects: &[EngineActionSideEffect],
) -> bool {
    side_effects
        .iter()
        .any(|effect| forbidden_side_effects.contains(effect))
}

fn evidence_kind_for_result(
    stage: CodeRunStage,
    tool: Option<&EngineActionDefinition>,
    result: &EngineResult,
) -> CodeEvidenceKind {
    if result.is_failure() {
        return if matches!(
            result.status,
            EngineResultStatus::Blocked | EngineResultStatus::Cancelled
        ) {
            CodeEvidenceKind::Blocker
        } else {
            CodeEvidenceKind::FailureObservation
        };
    }
    if !result.file_changes().is_empty() {
        return CodeEvidenceKind::FileMutation;
    }
    if result.command_output().is_some() {
        return if matches!(stage, CodeRunStage::Verify) {
            CodeEvidenceKind::VerificationResult
        } else {
            CodeEvidenceKind::VerificationCommand
        };
    }
    match tool.map(code_stage_for_tool_definition).unwrap_or(stage) {
        CodeRunStage::Edit => CodeEvidenceKind::PatchPreview,
        CodeRunStage::Verify => CodeEvidenceKind::VerificationCommand,
        _ => {
            if tool.is_some_and(|tool| has_tag(&tool.capability_tags, "code.symbols")) {
                CodeEvidenceKind::SymbolSearch
            } else if tool.is_some_and(|tool| has_tag(&tool.capability_tags, "code.search")) {
                CodeEvidenceKind::FileSearch
            } else {
                CodeEvidenceKind::FileRead
            }
        }
    }
}

fn evidence_trust_for_tool(tool: Option<&EngineActionDefinition>) -> EvidenceTrust {
    match tool.map(tool_trust_tier) {
        Some(ToolTrustTier::PluginExternal | ToolTrustTier::McpExternal) => {
            EvidenceTrust::PluginExternal
        }
        Some(ToolTrustTier::GeneratedTemporary | ToolTrustTier::GeneratedPersistent) => {
            EvidenceTrust::GeneratedArtifact
        }
        Some(ToolTrustTier::BuiltinTrusted | ToolTrustTier::ProjectLocal) => {
            EvidenceTrust::TrustedLocal
        }
        None => EvidenceTrust::Unknown,
    }
}

fn artifact_refs_from_result(result: &EngineResult) -> Vec<ArtifactRef> {
    let mut refs = Vec::new();
    for artifact in &result.artifacts {
        match artifact {
            EngineArtifact::ArtifactRef { reference } => refs.push(reference.clone()),
            EngineArtifact::Command { output } => {
                if let Some(reference) = &output.stdout_ref {
                    refs.push(reference.clone());
                }
                if let Some(reference) = &output.stderr_ref {
                    refs.push(reference.clone());
                }
            }
            EngineArtifact::FileChange { change } => {
                if let Some(reference) = &change.diff_ref {
                    refs.push(reference.clone());
                }
            }
            EngineArtifact::Diff {
                diff_ref: Some(reference),
                ..
            } => refs.push(reference.clone()),
            EngineArtifact::Diff { diff_ref: None, .. } => {}
            _ => {}
        }
    }
    refs
}

fn affected_files_from_result(result: &EngineResult) -> Vec<String> {
    let mut files = result
        .file_changes()
        .into_iter()
        .map(|change| change.path.clone())
        .collect::<Vec<_>>();
    for effect in &result.effects {
        if let EngineEffect::ReadPath { path } = effect {
            files.push(path.clone());
        }
    }
    dedupe_preserve_order(files)
}

fn bounded_summary(result: &EngineResult) -> String {
    let summary = result
        .error_message()
        .unwrap_or(result.summary.as_str())
        .trim()
        .to_owned();
    summary.chars().take(240).collect()
}

fn verification_result_status(
    outcome: VerifyOutcome,
    result: &EngineResult,
) -> VerificationResultStatus {
    if matches!(result.status, EngineResultStatus::Cancelled) {
        return VerificationResultStatus::Cancelled;
    }
    match outcome {
        VerifyOutcome::Passed => VerificationResultStatus::Passed,
        VerifyOutcome::FailedWithBlocker => VerificationResultStatus::FailedWithBlocker,
        VerifyOutcome::FailedNeedRepair => VerificationResultStatus::FailedNeedRepair,
        VerifyOutcome::PartialVerified => VerificationResultStatus::PartialVerified,
    }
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
    use opend_protocol::{
        ArtifactRef, ChangeId, CommandOutput, EngineArtifact, EngineEffect, FileChange,
    };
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

    fn tool_with_tags(
        name: &str,
        permission_level: PermissionLevel,
        tags: &[&str],
    ) -> EngineActionDefinition {
        EngineActionDefinition {
            capability_tags: tags.iter().map(|tag| tag.to_string()).collect(),
            ..tool(name, permission_level)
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
    fn chinese_code_trigger_terms_are_utf8_and_detected() {
        let decision = trigger_code_task_runner(CodeTaskTriggerInput {
            user_request: "请搜索定位 src/main.rs，直接实现修复并验证",
            primary_goal: CodeTaskPrimaryGoal::Modify,
            target_kind: CodeTaskTargetKind::Code,
            tools: &[tool_with_tags(
                "run_command",
                PermissionLevel::Execute,
                &["command.execute"],
            )],
            execution_graph_triggered: false,
        });

        assert!(decision.should_enter);
        assert!(decision
            .reasons
            .contains(&"verification_or_command_required".to_owned()));
        assert!(decision
            .reasons
            .contains(&"cross_file_or_multi_stage_shape".to_owned()));
        assert!(decision
            .reasons
            .contains(&"diagnose_edit_verify_loop".to_owned()));
        assert!(decision
            .reasons
            .contains(&"execution_not_discussion".to_owned()));
    }

    #[test]
    fn old_code_run_state_json_deserializes_with_v1_defaults() {
        let state: CodeRunState = serde_json::from_value(json!({
            "run_id": "run-1",
            "user_goal": "fix bug",
            "current_stage": "inspect",
            "completed_steps": [],
            "tool_evidence": [],
            "file_changes": [],
            "test_results": [],
            "blockers": [],
            "remaining_budget": StageBudget::default(),
            "status": "running"
        }))
        .unwrap();

        assert_eq!(state.protocol_version, CODE_RUN_PROTOCOL_VERSION);
        assert!(state.evidence.records.is_empty());
        assert!(state.verification.results.is_empty());
        assert_eq!(
            state.repair.remaining_repair_rounds,
            DEFAULT_CODE_MAX_REPAIR_ROUNDS
        );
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
    fn docs_only_skip_reason_can_satisfy_verification_policy() {
        let mut state = CodeRunState::new("run-1", "update docs");
        state.file_changes.push(CodeFileChangeRecord {
            path: "docs/readme.md".to_owned(),
            change_id: "change-1".to_owned(),
        });
        state
            .verification
            .policy
            .skipped_checks
            .push(SkippedVerificationCheck {
                id: "docs-only".to_owned(),
                kind: VerificationKind::DocumentationOnly,
                reason: "documentation-only change".to_owned(),
            });

        let decision = final_decision(&state);

        assert_eq!(decision.outcome, CodeFinalOutcome::Success);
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
        assert!(output
            .allowed_capability_tags
            .contains(&"project.read".to_owned()));
    }

    #[test]
    fn stage_policy_uses_metadata_for_code_task_tool_access() {
        let read_tool = tool_with_tags("read_file", PermissionLevel::Read, &["project.read"]);
        let write_tool = tool_with_tags("write_file", PermissionLevel::Write, &["project.write"]);
        let command_tool = tool_with_tags(
            "run_command",
            PermissionLevel::Execute,
            &["command.execute"],
        );
        let external_tool = EngineActionDefinition {
            engine_id: Some("plugin_mcp".to_owned()),
            ..tool_with_tags("external.write", PermissionLevel::Write, &["project.write"])
        };

        assert!(stage_policy_allows_tool(CodeRunStage::Inspect, &read_tool).allowed);
        assert!(!stage_policy_allows_tool(CodeRunStage::Inspect, &write_tool).allowed);
        assert!(!stage_policy_allows_tool(CodeRunStage::Edit, &command_tool).allowed);
        assert!(!stage_policy_allows_tool(CodeRunStage::Verify, &write_tool).allowed);
        assert!(!stage_policy_allows_tool(CodeRunStage::Edit, &external_tool).allowed);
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
        assert!(state
            .evidence
            .records
            .iter()
            .any(|record| record.kind == CodeEvidenceKind::FileMutation));
        assert_eq!(
            state.verification.results[0].status,
            VerificationResultStatus::Passed
        );
    }

    #[test]
    fn evidence_ledger_tracks_artifact_refs_and_affected_files() {
        let mut state = CodeRunState::new("run-1", "inspect code");
        let reference = ArtifactRef::new(
            "artifact://run-1/readme",
            "text/plain",
            20,
            "sha",
            Some("preview".to_owned()),
            Some("read_file".to_owned()),
            Some("trusted_local".to_owned()),
        );
        let result = EngineResult::ok("read")
            .with_artifact(EngineArtifact::ArtifactRef {
                reference: reference.clone(),
            })
            .with_effect(EngineEffect::ReadPath {
                path: "src/main.rs".to_owned(),
            });

        state.record_tool_result(
            CodeRunStage::Inspect,
            "read_file",
            Some(&tool_with_tags(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
            )),
            &result,
        );

        let record = state.evidence.records.last().unwrap();
        assert_eq!(record.kind, CodeEvidenceKind::FileRead);
        assert_eq!(record.artifact_refs, vec![reference]);
        assert_eq!(record.affected_files, vec!["src/main.rs".to_owned()]);
    }

    #[test]
    fn failed_verification_creates_repair_record() {
        let mut state = CodeRunState::new("run-1", "fix bug");
        let result = EngineResult::fail("tests failed").with_command(CommandOutput {
            stdout: String::new(),
            stderr: "assertion failed".to_owned(),
            stdout_ref: None,
            stderr_ref: None,
            exit_code: Some(1),
            timed_out: false,
            truncated: false,
        });

        state.record_tool_result(
            CodeRunStage::Verify,
            "run_command",
            Some(&tool_with_tags(
                "run_command",
                PermissionLevel::Execute,
                &["command.execute"],
            )),
            &result,
        );

        assert_eq!(state.repair.records.len(), 1);
        assert_eq!(
            state.verification.results[0].status,
            VerificationResultStatus::FailedNeedRepair
        );
        assert_eq!(
            state.repair.remaining_repair_rounds,
            DEFAULT_CODE_MAX_REPAIR_ROUNDS - 1
        );
    }

    #[test]
    fn code_handoff_contract_serializes_artifact_only_worker_boundary() {
        let handoff = CodeHandoffRequest {
            run_id: "run-1".to_owned(),
            user_goal: "fix bug".to_owned(),
            current_stage: CodeRunStage::Edit,
            evidence_refs: vec!["code-evidence-v1-1".to_owned()],
            allowed_capability_tags: vec!["project.write.preview".to_owned()],
        };

        let value = serde_json::to_value(&handoff).unwrap();

        assert_eq!(value["current_stage"], "edit");
        assert_eq!(value["allowed_capability_tags"][0], "project.write.preview");
    }
}
