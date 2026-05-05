use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::execution::TaskPlan;
use crate::{
    ApprovalNode, BudgetLimitExceeded, CheckpointId, ErrorEnvelope, EventId, ExecutionProfileKind,
    FileChange, Message, MessageAttachment, PermissionDecision, PermissionDecisionRecord,
    PermissionRequest, ProtocolError, ProtocolResult, ReduceResult, RequestId, RouteDecision,
    RunId, RunMetrics, RunStatus, RunTraceEvent, SessionId, TaskId, TaskNode, TokenUsage, ToolCall,
    ToolCallId, ToolResult, VerifyResult, WorkerResult,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeEventType {
    RunStarted,
    RouteSelected,
    PlanCreated,
    TaskQueued,
    TaskStarted,
    TaskFinished,
    TaskFailed,
    ReduceStarted,
    ReduceFinished,
    VerificationStarted,
    VerificationFinished,
    BudgetLimitExceeded,
    RunMetricsUpdated,
    RunTraceRecorded,
    RunPauseRequested,
    RunPaused,
    RunResumeRequested,
    RunResumed,
    ApprovalNodeCreated,
    ApprovalNodeResolved,
    TextDelta,
    AssistantMessageCompleted,
    ToolCallStart,
    ToolCallDelta,
    ToolCallCompleted,
    PermissionRequest,
    PermissionResolved,
    ToolResult,
    FileChange,
    CheckpointCreated,
    ContextCompacted,
    UsageUpdated,
    BudgetUpdated,
    Done,
    Cancelled,
    Interrupted,
    Error,
}

impl RuntimeEventType {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            RuntimeEventType::Done
                | RuntimeEventType::Cancelled
                | RuntimeEventType::Interrupted
                | RuntimeEventType::Error
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RuntimeEvent {
    pub id: EventId,
    pub run_id: RunId,
    pub session_id: SessionId,
    pub sequence: u64,
    pub timestamp: DateTime<Utc>,
    #[serde(rename = "type")]
    pub event_type: RuntimeEventType,
    pub payload: EventPayload,
}

impl RuntimeEvent {
    pub fn new(run_id: RunId, session_id: SessionId, sequence: u64, payload: EventPayload) -> Self {
        Self {
            id: EventId::new(),
            run_id,
            session_id,
            sequence,
            timestamp: Utc::now(),
            event_type: payload.event_type(),
            payload,
        }
    }

    pub fn validate(&self) -> ProtocolResult<()> {
        let payload_type = self.payload.event_type();
        if self.event_type != payload_type {
            return Err(ProtocolError::EventPayloadMismatch {
                event_type: self.event_type,
                payload_name: self.payload.name(),
            });
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
#[allow(clippy::large_enum_variant)]
pub enum EventPayload {
    RunStarted(RunStartedPayload),
    RouteSelected(RouteSelectedPayload),
    PlanCreated(PlanCreatedPayload),
    TaskQueued(TaskQueuedPayload),
    TaskStarted(TaskStartedPayload),
    TaskFinished(TaskFinishedPayload),
    TaskFailed(TaskFailedPayload),
    ReduceStarted(ReduceStartedPayload),
    ReduceFinished(ReduceFinishedPayload),
    VerificationStarted(VerificationStartedPayload),
    VerificationFinished(VerificationFinishedPayload),
    BudgetLimitExceeded(BudgetLimitExceededPayload),
    RunMetricsUpdated(RunMetricsUpdatedPayload),
    RunTraceRecorded(RunTraceRecordedPayload),
    RunPauseRequested(RunControlPayload),
    RunPaused(RunControlPayload),
    RunResumeRequested(RunControlPayload),
    RunResumed(RunControlPayload),
    ApprovalNodeCreated(ApprovalNodePayload),
    ApprovalNodeResolved(ApprovalNodePayload),
    TextDelta(TextDeltaPayload),
    AssistantMessageCompleted(AssistantMessageCompletedPayload),
    ToolCallStart(ToolCallStartPayload),
    ToolCallDelta(ToolCallDeltaPayload),
    ToolCallCompleted(ToolCallCompletedPayload),
    PermissionRequest(PermissionRequestPayload),
    PermissionResolved(PermissionResolvedPayload),
    ToolResult(ToolResultPayload),
    FileChange(FileChangePayload),
    CheckpointCreated(CheckpointCreatedPayload),
    ContextCompacted(ContextCompactedPayload),
    UsageUpdated(UsageUpdatedPayload),
    BudgetUpdated(BudgetUpdatedPayload),
    Done(DonePayload),
    Cancelled(CancelledPayload),
    Interrupted(InterruptedPayload),
    Error(ErrorPayload),
}

impl EventPayload {
    pub fn event_type(&self) -> RuntimeEventType {
        match self {
            EventPayload::RunStarted(_) => RuntimeEventType::RunStarted,
            EventPayload::RouteSelected(_) => RuntimeEventType::RouteSelected,
            EventPayload::PlanCreated(_) => RuntimeEventType::PlanCreated,
            EventPayload::TaskQueued(_) => RuntimeEventType::TaskQueued,
            EventPayload::TaskStarted(_) => RuntimeEventType::TaskStarted,
            EventPayload::TaskFinished(_) => RuntimeEventType::TaskFinished,
            EventPayload::TaskFailed(_) => RuntimeEventType::TaskFailed,
            EventPayload::ReduceStarted(_) => RuntimeEventType::ReduceStarted,
            EventPayload::ReduceFinished(_) => RuntimeEventType::ReduceFinished,
            EventPayload::VerificationStarted(_) => RuntimeEventType::VerificationStarted,
            EventPayload::VerificationFinished(_) => RuntimeEventType::VerificationFinished,
            EventPayload::BudgetLimitExceeded(_) => RuntimeEventType::BudgetLimitExceeded,
            EventPayload::RunMetricsUpdated(_) => RuntimeEventType::RunMetricsUpdated,
            EventPayload::RunTraceRecorded(_) => RuntimeEventType::RunTraceRecorded,
            EventPayload::RunPauseRequested(_) => RuntimeEventType::RunPauseRequested,
            EventPayload::RunPaused(_) => RuntimeEventType::RunPaused,
            EventPayload::RunResumeRequested(_) => RuntimeEventType::RunResumeRequested,
            EventPayload::RunResumed(_) => RuntimeEventType::RunResumed,
            EventPayload::ApprovalNodeCreated(_) => RuntimeEventType::ApprovalNodeCreated,
            EventPayload::ApprovalNodeResolved(_) => RuntimeEventType::ApprovalNodeResolved,
            EventPayload::TextDelta(_) => RuntimeEventType::TextDelta,
            EventPayload::AssistantMessageCompleted(_) => {
                RuntimeEventType::AssistantMessageCompleted
            }
            EventPayload::ToolCallStart(_) => RuntimeEventType::ToolCallStart,
            EventPayload::ToolCallDelta(_) => RuntimeEventType::ToolCallDelta,
            EventPayload::ToolCallCompleted(_) => RuntimeEventType::ToolCallCompleted,
            EventPayload::PermissionRequest(_) => RuntimeEventType::PermissionRequest,
            EventPayload::PermissionResolved(_) => RuntimeEventType::PermissionResolved,
            EventPayload::ToolResult(_) => RuntimeEventType::ToolResult,
            EventPayload::FileChange(_) => RuntimeEventType::FileChange,
            EventPayload::CheckpointCreated(_) => RuntimeEventType::CheckpointCreated,
            EventPayload::ContextCompacted(_) => RuntimeEventType::ContextCompacted,
            EventPayload::UsageUpdated(_) => RuntimeEventType::UsageUpdated,
            EventPayload::BudgetUpdated(_) => RuntimeEventType::BudgetUpdated,
            EventPayload::Done(_) => RuntimeEventType::Done,
            EventPayload::Cancelled(_) => RuntimeEventType::Cancelled,
            EventPayload::Interrupted(_) => RuntimeEventType::Interrupted,
            EventPayload::Error(_) => RuntimeEventType::Error,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            EventPayload::RunStarted(_) => "RunStartedPayload",
            EventPayload::RouteSelected(_) => "RouteSelectedPayload",
            EventPayload::PlanCreated(_) => "PlanCreatedPayload",
            EventPayload::TaskQueued(_) => "TaskQueuedPayload",
            EventPayload::TaskStarted(_) => "TaskStartedPayload",
            EventPayload::TaskFinished(_) => "TaskFinishedPayload",
            EventPayload::TaskFailed(_) => "TaskFailedPayload",
            EventPayload::ReduceStarted(_) => "ReduceStartedPayload",
            EventPayload::ReduceFinished(_) => "ReduceFinishedPayload",
            EventPayload::VerificationStarted(_) => "VerificationStartedPayload",
            EventPayload::VerificationFinished(_) => "VerificationFinishedPayload",
            EventPayload::BudgetLimitExceeded(_) => "BudgetLimitExceededPayload",
            EventPayload::RunMetricsUpdated(_) => "RunMetricsUpdatedPayload",
            EventPayload::RunTraceRecorded(_) => "RunTraceRecordedPayload",
            EventPayload::RunPauseRequested(_) => "RunPauseRequestedPayload",
            EventPayload::RunPaused(_) => "RunPausedPayload",
            EventPayload::RunResumeRequested(_) => "RunResumeRequestedPayload",
            EventPayload::RunResumed(_) => "RunResumedPayload",
            EventPayload::ApprovalNodeCreated(_) => "ApprovalNodeCreatedPayload",
            EventPayload::ApprovalNodeResolved(_) => "ApprovalNodeResolvedPayload",
            EventPayload::TextDelta(_) => "TextDeltaPayload",
            EventPayload::AssistantMessageCompleted(_) => "AssistantMessageCompletedPayload",
            EventPayload::ToolCallStart(_) => "ToolCallStartPayload",
            EventPayload::ToolCallDelta(_) => "ToolCallDeltaPayload",
            EventPayload::ToolCallCompleted(_) => "ToolCallCompletedPayload",
            EventPayload::PermissionRequest(_) => "PermissionRequestPayload",
            EventPayload::PermissionResolved(_) => "PermissionResolvedPayload",
            EventPayload::ToolResult(_) => "ToolResultPayload",
            EventPayload::FileChange(_) => "FileChangePayload",
            EventPayload::CheckpointCreated(_) => "CheckpointCreatedPayload",
            EventPayload::ContextCompacted(_) => "ContextCompactedPayload",
            EventPayload::UsageUpdated(_) => "UsageUpdatedPayload",
            EventPayload::BudgetUpdated(_) => "BudgetUpdatedPayload",
            EventPayload::Done(_) => "DonePayload",
            EventPayload::Cancelled(_) => "CancelledPayload",
            EventPayload::Interrupted(_) => "InterruptedPayload",
            EventPayload::Error(_) => "ErrorPayload",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunStartedPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<MessageAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ExecutionProfileKind>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteSelectedPayload {
    pub decision: RouteDecision,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanCreatedPayload {
    pub plan: TaskPlan,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskQueuedPayload {
    pub task: TaskNode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskStartedPayload {
    pub task_id: TaskId,
    pub goal: String,
    pub assigned_capability: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskFinishedPayload {
    pub task_id: TaskId,
    pub result: WorkerResult,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskFailedPayload {
    pub task_id: TaskId,
    pub error: ErrorEnvelope,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReduceStartedPayload {
    pub task_ids: Vec<TaskId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReduceFinishedPayload {
    pub result: ReduceResult,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationStartedPayload {
    pub task_ids: Vec<TaskId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationFinishedPayload {
    pub result: VerifyResult,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetLimitExceededPayload {
    pub limit: BudgetLimitExceeded,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunMetricsUpdatedPayload {
    pub metrics: RunMetrics,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunTraceRecordedPayload {
    pub trace: RunTraceEvent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunControlPayload {
    pub status: RunStatus,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalNodePayload {
    pub node: ApprovalNode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextDeltaPayload {
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssistantMessageCompletedPayload {
    pub message: Message,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolCallStartPayload {
    pub tool_call: ToolCall,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolCallDeltaPayload {
    pub index: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_delta: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments_delta: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolCallCompletedPayload {
    pub tool_call_info: crate::ToolCallInfo,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermissionResolvedPayload {
    pub request_id: RequestId,
    pub decision: PermissionDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<PermissionDecisionRecord>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolResultPayload {
    pub tool_call_id: ToolCallId,
    pub result: ToolResult,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileChangePayload {
    pub change: FileChange,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointCreatedPayload {
    pub checkpoint_id: CheckpointId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextCompactedPayload {
    pub strategy: String,
    pub message_count: u64,
    pub retained_message_count: u64,
    pub available_tokens: u32,
    pub estimated_tokens: u32,
    pub budget_trimmed: bool,
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageUpdatedPayload {
    pub usage: TokenUsage,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetUpdatedPayload {
    pub usage: TokenUsage,
    pub model_calls: u32,
    pub cost_usd: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DonePayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<Message>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelledPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InterruptedPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope: Option<ErrorEnvelope>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorPayload {
    pub error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope: Option<ErrorEnvelope>,
}

pub type PermissionRequestPayload = PermissionRequest;
