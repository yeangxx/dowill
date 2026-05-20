use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    ApprovalId, CheckpointId, ClarificationId, ClarificationItemId, Message, PlanId, ReplanId,
    RunId, SessionId, TokenUsage,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunMode {
    Plan,
    #[default]
    Auto,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSession {
    pub project_path: String,
    pub model_name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: SessionId,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub project_path: String,
    #[serde(default)]
    pub messages: Vec<SessionMessage>,
    #[serde(default)]
    pub usage: TokenUsage,
    #[serde(default)]
    pub model_name: String,
    #[serde(default)]
    pub cost_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<TaskPlan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<TaskRun>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub runtime_state: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionMessage {
    #[serde(flatten)]
    pub message: Message,
    pub timestamp: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub metadata: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub id: SessionId,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub project_path: String,
    pub message_count: u64,
    #[serde(default)]
    pub usage: TokenUsage,
    #[serde(default)]
    pub model_name: String,
    #[serde(default)]
    pub cost_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_message: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointSummary {
    pub id: CheckpointId,
    pub session_id: SessionId,
    pub created_at: DateTime<Utc>,
    pub label: String,
    pub message_count: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunBudgetSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_runtime_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls_used: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls_remaining: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_turns_used: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_turns_remaining: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replans_remaining: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuations_remaining: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRun {
    pub id: RunId,
    pub session_id: SessionId,
    pub mode: RunMode,
    pub status: TaskRunStatus,
    #[serde(default)]
    pub source: TaskRunSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_plan_id: Option<PlanId>,
    #[serde(default)]
    pub approvals: Vec<TaskPlanApprovalRecord>,
    #[serde(default = "utc_now")]
    pub created_at: DateTime<Utc>,
    #[serde(default = "utc_now")]
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_event_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_summary: Option<RunBudgetSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_requested_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_completed_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_latency_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskRunSource {
    #[default]
    Runtime,
    LegacyProjection,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskRunStatus {
    #[default]
    Intake,
    Classifying,
    Planning,
    AwaitingPlanApproval,
    BlockedOnClarification,
    ReadyToExecute,
    Executing,
    Verifying,
    Replanning,
    Completed,
    Rejected,
    Cancelled,
    Failed,
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlanApprovalRecord {
    #[serde(default = "ApprovalId::new")]
    pub id: ApprovalId,
    pub run_id: RunId,
    pub plan_id: PlanId,
    pub plan_revision: u64,
    pub decision: TaskPlanApprovalDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default = "utc_now")]
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskPlanApprovalDecision {
    #[default]
    Approved,
    Rejected,
    RequestChanges,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlan {
    #[serde(default = "PlanId::new")]
    pub id: PlanId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default)]
    pub mode: RunMode,
    #[serde(default)]
    pub status: TaskPlanLifecycleStatus,
    pub goal: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default)]
    pub steps: Vec<TaskPlanStep>,
    #[serde(default)]
    pub approval_required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_reason: Option<String>,
    #[serde(default)]
    pub requires_reapproval: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replans: Vec<TaskPlanReplanRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub approved_by_user: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approvals: Vec<TaskPlanApprovalRecord>,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clarification: Option<TaskPlanClarification>,
    #[serde(default = "utc_now")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlanClarification {
    #[serde(default = "ClarificationId::new")]
    pub id: ClarificationId,
    #[serde(default)]
    pub kind: TaskPlanClarificationKind,
    #[serde(default)]
    pub submit_mode: TaskPlanClarificationSubmitMode,
    pub question: String,
    #[serde(default)]
    pub options: Vec<TaskPlanClarificationOption>,
    #[serde(default)]
    pub allow_free_text: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<TaskPlanClarificationItem>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskPlanClarificationKind {
    #[default]
    Clarification,
    Confirmation,
    Choice,
    Review,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskPlanClarificationSubmitMode {
    #[default]
    AllRequired,
    AnyOne,
    Optional,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlanClarificationItem {
    #[serde(default = "ClarificationItemId::new")]
    pub id: ClarificationItemId,
    pub question: String,
    #[serde(default)]
    pub options: Vec<TaskPlanClarificationOption>,
    #[serde(default)]
    pub allow_free_text: bool,
    #[serde(default = "default_true")]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_response: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlanClarificationOption {
    pub label: String,
    pub response_text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanClarificationResponseItem {
    pub item_id: ClarificationItemId,
    pub response_text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlanReplanRecord {
    #[serde(default = "ReplanId::new")]
    pub id: ReplanId,
    pub run_id: RunId,
    pub plan_id: PlanId,
    pub from_revision: u64,
    pub to_revision: u64,
    pub reason: String,
    #[serde(default)]
    pub requires_reapproval: bool,
    #[serde(default = "utc_now")]
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskPlanLifecycleStatus {
    #[default]
    Draft,
    AwaitingApproval,
    Approved,
    Running,
    Done,
    Blocked,
    Rejected,
    Cancelled,
    Superseded,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPlanStep {
    pub id: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub step_id: String,
    pub title: String,
    pub status: TaskPlanStatus,
    #[serde(default)]
    pub kind: TaskPlanStepKind,
    #[serde(default)]
    pub risk: TaskPlanStepRisk,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_tool_groups: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbidden_tool_groups: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_capability_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbidden_capability_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected_effects: Vec<String>,
    #[serde(default)]
    pub checkpoint_policy: TaskPlanCheckpointPolicy,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub done_when: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
}

impl TaskPlanStep {
    pub fn new(id: u64, title: impl Into<String>, status: TaskPlanStatus) -> Self {
        Self {
            id,
            step_id: format!("step-{id}"),
            title: title.into(),
            status,
            kind: TaskPlanStepKind::default(),
            risk: TaskPlanStepRisk::default(),
            target_refs: Vec::new(),
            allowed_tool_groups: Vec::new(),
            forbidden_tool_groups: Vec::new(),
            allowed_capability_tags: Vec::new(),
            forbidden_capability_tags: Vec::new(),
            expected_effects: Vec::new(),
            checkpoint_policy: TaskPlanCheckpointPolicy::default(),
            done_when: Vec::new(),
            evidence: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskPlanStepKind {
    Clarify,
    Inspect,
    Plan,
    Modify,
    Command,
    Verify,
    Report,
    #[default]
    Other,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskPlanStepRisk {
    Low,
    Medium,
    High,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskPlanCheckpointPolicy {
    #[default]
    Inherit,
    RequiredBefore,
    Optional,
    NotNeeded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskPlanStatus {
    Pending,
    Running,
    Done,
    Blocked,
    Skipped,
    Superseded,
    Cancelled,
    Failed,
}

fn default_true() -> bool {
    true
}

fn utc_now() -> DateTime<Utc> {
    Utc::now()
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}
