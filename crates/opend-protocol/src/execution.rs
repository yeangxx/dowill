use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::{ErrorEnvelope, RequestId, RunId, SessionId, TaskId, TokenUsage, ToolCallId};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionProfileKind {
    #[default]
    Normal,
    Fast,
    Faster,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExecutionProfile {
    pub kind: ExecutionProfileKind,
    pub planner_enabled: bool,
    pub max_parallelism: usize,
    pub max_tasks: usize,
    pub budget: RunBudget,
    pub verifier_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunBudget {
    pub max_model_calls: u32,
    #[serde(default)]
    pub max_tokens: u64,
    #[serde(default)]
    pub max_workers: u32,
    #[serde(default)]
    pub max_depth: u32,
    pub max_tool_rounds: u32,
    pub max_wall_time_ms: u64,
    pub max_cost_usd: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteKind {
    Direct,
    LightweightPlan,
    FullPlan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    Direct,
    Sequential,
    Parallel,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteDecision {
    pub profile: ExecutionProfileKind,
    pub route_kind: RouteKind,
    pub execution_mode: ExecutionMode,
    pub planner_required: bool,
    pub signals: RouteSignals,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteSignals {
    pub input_chars: usize,
    pub attachment_count: usize,
    pub mentioned_paths: Vec<String>,
    pub estimated_file_count: u32,
    pub likely_mutation: bool,
    pub confidence: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TaskPlan {
    pub run_id: RunId,
    pub goal: String,
    pub done_criteria: Vec<String>,
    pub tasks: Vec<TaskNode>,
    pub dependencies: Vec<TaskDependency>,
    pub execution_mode: ExecutionMode,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TaskGraph {
    pub run_id: RunId,
    pub nodes: BTreeMap<TaskId, TaskNode>,
    pub status: TaskStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TaskNode {
    pub task_id: TaskId,
    pub parent_task_id: Option<TaskId>,
    pub kind: TaskKind,
    pub goal: String,
    pub done_criteria: Vec<String>,
    #[serde(default)]
    pub input_scope: TaskInputScope,
    pub dependencies: Vec<TaskId>,
    pub assigned_capability: String,
    #[serde(default)]
    pub budget: TaskBudget,
    pub status: TaskStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<WorkerResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorEnvelope>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDependency {
    pub before: TaskId,
    pub after: TaskId,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Direct,
    Planning,
    FileAnalysis,
    PermissionReview,
    Approval,
    FollowUp,
    Reduction,
    Verification,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Pending,
    Running,
    Blocked,
    Paused,
    Succeeded,
    Failed,
    Cancelled,
    Skipped,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskInputScope {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskBudget {
    pub max_model_calls: u32,
    pub max_wall_time_ms: u64,
}

impl Default for TaskBudget {
    fn default() -> Self {
        Self {
            max_model_calls: 1,
            max_wall_time_ms: 120_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkerResult {
    pub task_id: TaskId,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<WorkerFinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<WorkerEvidence>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub touched_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub risks: Vec<WorkerRisk>,
    pub confidence: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmet_criteria: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerFinding {
    pub title: String,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerEvidence {
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerRisk {
    pub title: String,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReduceResult {
    pub run_id: RunId,
    pub summary: String,
    pub candidate_response: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<WorkerFinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<WorkerEvidence>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub touched_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub risks: Vec<WorkerRisk>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<ReduceConflict>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub criteria_coverage: Vec<CriteriaCoverage>,
    pub confidence: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_task_ids: Vec<TaskId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReduceConflict {
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub task_ids: Vec<TaskId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CriteriaCoverage {
    pub criterion: String,
    pub satisfied: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub task_ids: Vec<TaskId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<WorkerEvidence>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerifyResult {
    pub satisfied: bool,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_criteria: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_tasks: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unsatisfied_criteria: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<ReduceConflict>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicting_findings: Vec<ReduceConflict>,
    pub needs_follow_up: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub follow_up_tasks: Vec<TaskNode>,
    #[serde(default = "default_confidence")]
    pub confidence: f32,
}

fn default_confidence() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunMetrics {
    pub run_id: RunId,
    pub profile: ExecutionProfileKind,
    pub status: RunStatus,
    pub model_calls: u32,
    pub tool_rounds: u32,
    pub workers_started: u32,
    pub workers_completed: u32,
    pub workers_failed: u32,
    pub retry_count: u32,
    pub usage: TokenUsage,
    pub cost_usd: f64,
    pub latency_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

impl RunMetrics {
    pub fn new(run_id: RunId, profile: ExecutionProfileKind) -> Self {
        Self {
            run_id,
            profile,
            status: RunStatus::Queued,
            model_calls: 0,
            tool_rounds: 0,
            workers_started: 0,
            workers_completed: 0,
            workers_failed: 0,
            retry_count: 0,
            usage: TokenUsage::default(),
            cost_usd: 0.0,
            latency_ms: 0,
            failure_reason: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TaskMetrics {
    pub task_id: TaskId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_task_id: Option<TaskId>,
    pub status: TaskStatus,
    pub model_calls: u32,
    pub retry_count: u32,
    pub usage: TokenUsage,
    pub latency_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunTraceEvent {
    pub run_id: RunId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_task_id: Option<TaskId>,
    pub profile: ExecutionProfileKind,
    pub phase: String,
    pub message: String,
    pub timestamp: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    #[serde(default)]
    pub retry_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BudgetDecision {
    pub allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<BudgetLimitExceeded>,
}

impl BudgetDecision {
    pub fn allow() -> Self {
        Self {
            allowed: true,
            reason: None,
            limit: None,
        }
    }

    pub fn deny(limit: BudgetLimitExceeded) -> Self {
        Self {
            allowed: false,
            reason: Some(limit.message.clone()),
            limit: Some(limit),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BudgetLimitExceeded {
    pub run_id: RunId,
    pub metric: BudgetLimitMetric,
    pub limit: u64,
    pub observed: u64,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetLimitMetric {
    ModelCalls,
    Tokens,
    Workers,
    Depth,
    ToolRounds,
    WallTimeMs,
    CostUsdCents,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalNode {
    pub node_id: TaskId,
    pub request_id: RequestId,
    pub tool_call_id: ToolCallId,
    pub status: ApprovalStatus,
    pub created_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Denied,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub run_id: RunId,
    pub session_id: SessionId,
    pub profile: ExecutionProfileKind,
    pub status: RunStatus,
    pub route: Option<RouteDecision>,
    pub usage: TokenUsage,
    pub cost_usd: f64,
    pub model_calls: u32,
    pub started_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub error: Option<ErrorEnvelope>,
}

impl Run {
    pub fn new(run_id: RunId, session_id: SessionId, profile: ExecutionProfileKind) -> Self {
        let now = Utc::now();
        Self {
            run_id,
            session_id,
            profile,
            status: RunStatus::Queued,
            route: None,
            usage: TokenUsage::default(),
            cost_usd: 0.0,
            model_calls: 0,
            started_at: now,
            updated_at: now,
            finished_at: None,
            error: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Queued,
    Routing,
    Planning,
    Running,
    Pausing,
    Paused,
    Resuming,
    WaitingForApproval,
    Reducing,
    Verifying,
    Complete,
    Failed,
    BudgetExceeded,
    Cancelled,
    Interrupted,
}
