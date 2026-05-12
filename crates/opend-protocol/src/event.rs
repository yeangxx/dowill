use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    CheckpointId, ErrorEnvelope, EventId, FileChange, Message, MessageAttachment,
    PermissionDecision, PermissionDecisionRecord, PermissionRequest, ProtocolError, ProtocolResult,
    RequestId, RunId, SessionId, TokenUsage, ToolCall, ToolCallId, ToolResult,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeEventType {
    RunStarted,
    AgentStatus,
    TextDelta,
    AssistantMessageCompleted,
    RunActivity,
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
pub enum EventPayload {
    RunStarted(RunStartedPayload),
    AgentStatus(AgentStatusPayload),
    TextDelta(TextDeltaPayload),
    AssistantMessageCompleted(AssistantMessageCompletedPayload),
    RunActivity(RunActivityPayload),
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
    Done(DonePayload),
    Cancelled(CancelledPayload),
    Interrupted(InterruptedPayload),
    Error(ErrorPayload),
}

impl EventPayload {
    pub fn event_type(&self) -> RuntimeEventType {
        match self {
            EventPayload::RunStarted(_) => RuntimeEventType::RunStarted,
            EventPayload::AgentStatus(_) => RuntimeEventType::AgentStatus,
            EventPayload::TextDelta(_) => RuntimeEventType::TextDelta,
            EventPayload::AssistantMessageCompleted(_) => {
                RuntimeEventType::AssistantMessageCompleted
            }
            EventPayload::RunActivity(_) => RuntimeEventType::RunActivity,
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
            EventPayload::Done(_) => RuntimeEventType::Done,
            EventPayload::Cancelled(_) => RuntimeEventType::Cancelled,
            EventPayload::Interrupted(_) => RuntimeEventType::Interrupted,
            EventPayload::Error(_) => RuntimeEventType::Error,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            EventPayload::RunStarted(_) => "RunStartedPayload",
            EventPayload::AgentStatus(_) => "AgentStatusPayload",
            EventPayload::TextDelta(_) => "TextDeltaPayload",
            EventPayload::AssistantMessageCompleted(_) => "AssistantMessageCompletedPayload",
            EventPayload::RunActivity(_) => "RunActivityPayload",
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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentStatusPayload {
    pub phase: AgentStatusPhase,
    pub summary: String,
    #[serde(default)]
    pub recoverable: bool,
    pub source: AgentStatusSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatusPhase {
    Queued,
    Submitted,
    Preparing,
    RunStarting,
    ProgressNarration,
    RecoverableInterrupted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatusSource {
    Frontend,
    Runtime,
    ModelTimeout,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunActivityKind {
    Request,
    Thinking,
    ProjectScan,
    FileRead,
    CodeSearch,
    WebSearch,
    WebRead,
    FileEdit,
    Command,
    Verification,
    Permission,
    Checkpoint,
    FinalResponse,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunActivityStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Blocked,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunActivityVisibility {
    User,
    Summary,
    Debug,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunDiagnostics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recoverable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_steps: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_change_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_result_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuations_left: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunActivityPayload {
    pub activity_id: String,
    pub kind: RunActivityKind,
    pub status: RunActivityStatus,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub visibility: RunActivityVisibility,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_event_ids: Vec<EventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<ToolCallId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_request_id: Option<RequestId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<RunDiagnostics>,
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
