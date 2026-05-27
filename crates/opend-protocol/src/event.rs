use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};

use crate::{
    CheckpointId, ClarificationId, EngineCall, EngineResult, ErrorEnvelope, EventId,
    FinalResultContract, Message, MessageAttachment, PermissionDecision, PermissionDecisionRecord,
    PermissionRequest, PlanClarificationResponseItem, PlanId, ProtocolError, ProtocolResult,
    RequestId, RunBudgetSummary, RunId, SessionId, TaskPlan, TaskPlanApprovalRecord,
    TaskPlanClarification, TaskPlanStatus, TaskRun, TaskRunStatus, TokenUsage, ToolCallId,
};

pub const RUNTIME_EVENT_PROTOCOL_VERSION: u16 = 3;

fn runtime_event_protocol_version() -> u16 {
    RUNTIME_EVENT_PROTOCOL_VERSION
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeEventType {
    RunStarted,
    TaskRunCreated,
    TaskRunStatusChanged,
    TaskPlanCreated,
    TaskPlanUpdated,
    PlanApprovalRequested,
    PlanApproved,
    PlanRejected,
    PlanClarificationRequested,
    PlanClarificationReceived,
    PlanStepStarted,
    PlanStepCompleted,
    PlanStepFailed,
    ReplanRequested,
    TaskRunCompleted,
    TaskRunFailed,
    TaskRunCancelled,
    AgentStatus,
    TextDelta,
    AssistantMessageCompleted,
    RunActivity,
    EngineCallStarted,
    EngineCallDelta,
    EngineCallFinished,
    PermissionRequest,
    PermissionResolved,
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
            RuntimeEventType::TaskRunCompleted
                | RuntimeEventType::TaskRunFailed
                | RuntimeEventType::TaskRunCancelled
                | RuntimeEventType::Done
                | RuntimeEventType::Cancelled
                | RuntimeEventType::Interrupted
                | RuntimeEventType::Error
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RuntimeEvent {
    #[serde(default = "runtime_event_protocol_version")]
    pub protocol_version: u16,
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
            protocol_version: RUNTIME_EVENT_PROTOCOL_VERSION,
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

impl<'de> Deserialize<'de> for RuntimeEvent {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct RuntimeEventWire {
            id: EventId,
            run_id: RunId,
            session_id: SessionId,
            sequence: u64,
            timestamp: DateTime<Utc>,
            #[serde(rename = "type")]
            event_type: RuntimeEventType,
            payload: serde_json::Value,
            #[serde(default = "runtime_event_protocol_version")]
            protocol_version: u16,
        }

        let wire = RuntimeEventWire::deserialize(deserializer)?;
        let payload = deserialize_event_payload(wire.event_type, wire.payload)
            .map_err(serde::de::Error::custom)?;
        Ok(Self {
            protocol_version: wire.protocol_version,
            id: wire.id,
            run_id: wire.run_id,
            session_id: wire.session_id,
            sequence: wire.sequence,
            timestamp: wire.timestamp,
            event_type: wire.event_type,
            payload,
        })
    }
}

fn deserialize_event_payload(
    event_type: RuntimeEventType,
    payload: serde_json::Value,
) -> Result<EventPayload, serde_json::Error> {
    match event_type {
        RuntimeEventType::RunStarted => {
            serde_json::from_value(payload).map(EventPayload::RunStarted)
        }
        RuntimeEventType::TaskRunCreated => {
            serde_json::from_value(payload).map(EventPayload::TaskRunCreated)
        }
        RuntimeEventType::TaskRunStatusChanged => {
            serde_json::from_value(payload).map(EventPayload::TaskRunStatusChanged)
        }
        RuntimeEventType::TaskPlanCreated => {
            serde_json::from_value(payload).map(EventPayload::TaskPlanCreated)
        }
        RuntimeEventType::TaskPlanUpdated => {
            serde_json::from_value(payload).map(EventPayload::TaskPlanUpdated)
        }
        RuntimeEventType::PlanApprovalRequested => {
            serde_json::from_value(payload).map(EventPayload::PlanApprovalRequested)
        }
        RuntimeEventType::PlanApproved => {
            serde_json::from_value(payload).map(EventPayload::PlanApproved)
        }
        RuntimeEventType::PlanRejected => {
            serde_json::from_value(payload).map(EventPayload::PlanRejected)
        }
        RuntimeEventType::PlanClarificationRequested => {
            serde_json::from_value(payload).map(EventPayload::PlanClarificationRequested)
        }
        RuntimeEventType::PlanClarificationReceived => {
            serde_json::from_value(payload).map(EventPayload::PlanClarificationReceived)
        }
        RuntimeEventType::PlanStepStarted => {
            serde_json::from_value(payload).map(EventPayload::PlanStepStarted)
        }
        RuntimeEventType::PlanStepCompleted => {
            serde_json::from_value(payload).map(EventPayload::PlanStepCompleted)
        }
        RuntimeEventType::PlanStepFailed => {
            serde_json::from_value(payload).map(EventPayload::PlanStepFailed)
        }
        RuntimeEventType::ReplanRequested => {
            serde_json::from_value(payload).map(EventPayload::ReplanRequested)
        }
        RuntimeEventType::TaskRunCompleted => {
            serde_json::from_value(payload).map(EventPayload::TaskRunCompleted)
        }
        RuntimeEventType::TaskRunFailed => {
            serde_json::from_value(payload).map(EventPayload::TaskRunFailed)
        }
        RuntimeEventType::TaskRunCancelled => {
            serde_json::from_value(payload).map(EventPayload::TaskRunCancelled)
        }
        RuntimeEventType::AgentStatus => {
            serde_json::from_value(payload).map(EventPayload::AgentStatus)
        }
        RuntimeEventType::TextDelta => serde_json::from_value(payload).map(EventPayload::TextDelta),
        RuntimeEventType::AssistantMessageCompleted => {
            serde_json::from_value(payload).map(EventPayload::AssistantMessageCompleted)
        }
        RuntimeEventType::RunActivity => {
            serde_json::from_value(payload).map(EventPayload::RunActivity)
        }
        RuntimeEventType::EngineCallStarted => {
            serde_json::from_value(payload).map(EventPayload::EngineCallStarted)
        }
        RuntimeEventType::EngineCallDelta => {
            serde_json::from_value(payload).map(EventPayload::EngineCallDelta)
        }
        RuntimeEventType::EngineCallFinished => {
            serde_json::from_value(payload).map(EventPayload::EngineCallFinished)
        }
        RuntimeEventType::PermissionRequest => {
            serde_json::from_value(payload).map(EventPayload::PermissionRequest)
        }
        RuntimeEventType::PermissionResolved => {
            serde_json::from_value(payload).map(EventPayload::PermissionResolved)
        }
        RuntimeEventType::CheckpointCreated => {
            serde_json::from_value(payload).map(EventPayload::CheckpointCreated)
        }
        RuntimeEventType::ContextCompacted => {
            serde_json::from_value(payload).map(EventPayload::ContextCompacted)
        }
        RuntimeEventType::UsageUpdated => {
            serde_json::from_value(payload).map(EventPayload::UsageUpdated)
        }
        RuntimeEventType::Done => serde_json::from_value(payload).map(EventPayload::Done),
        RuntimeEventType::Cancelled => serde_json::from_value(payload).map(EventPayload::Cancelled),
        RuntimeEventType::Interrupted => {
            serde_json::from_value(payload).map(EventPayload::Interrupted)
        }
        RuntimeEventType::Error => serde_json::from_value(payload).map(EventPayload::Error),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
#[allow(clippy::large_enum_variant)]
pub enum EventPayload {
    RunStarted(RunStartedPayload),
    TaskRunCreated(TaskRunPayload),
    TaskRunStatusChanged(TaskRunStatusChangedPayload),
    TaskPlanCreated(TaskPlanPayload),
    TaskPlanUpdated(TaskPlanPayload),
    PlanApprovalRequested(PlanApprovalRequestedPayload),
    PlanApproved(PlanApprovedPayload),
    PlanRejected(PlanRejectedPayload),
    PlanClarificationRequested(PlanClarificationRequestedPayload),
    PlanClarificationReceived(PlanClarificationReceivedPayload),
    PlanStepStarted(PlanStepStatusPayload),
    PlanStepCompleted(PlanStepStatusPayload),
    PlanStepFailed(PlanStepStatusPayload),
    ReplanRequested(ReplanRequestedPayload),
    TaskRunCompleted(TaskRunTerminalPayload),
    TaskRunFailed(TaskRunTerminalPayload),
    TaskRunCancelled(TaskRunTerminalPayload),
    AgentStatus(AgentStatusPayload),
    TextDelta(TextDeltaPayload),
    AssistantMessageCompleted(AssistantMessageCompletedPayload),
    RunActivity(RunActivityPayload),
    EngineCallStarted(EngineCallStartedPayload),
    EngineCallDelta(EngineCallDeltaPayload),
    EngineCallFinished(EngineCallFinishedPayload),
    PermissionRequest(PermissionRequestPayload),
    PermissionResolved(PermissionResolvedPayload),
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
            EventPayload::TaskRunCreated(_) => RuntimeEventType::TaskRunCreated,
            EventPayload::TaskRunStatusChanged(_) => RuntimeEventType::TaskRunStatusChanged,
            EventPayload::TaskPlanCreated(_) => RuntimeEventType::TaskPlanCreated,
            EventPayload::TaskPlanUpdated(_) => RuntimeEventType::TaskPlanUpdated,
            EventPayload::PlanApprovalRequested(_) => RuntimeEventType::PlanApprovalRequested,
            EventPayload::PlanApproved(_) => RuntimeEventType::PlanApproved,
            EventPayload::PlanRejected(_) => RuntimeEventType::PlanRejected,
            EventPayload::PlanClarificationRequested(_) => {
                RuntimeEventType::PlanClarificationRequested
            }
            EventPayload::PlanClarificationReceived(_) => {
                RuntimeEventType::PlanClarificationReceived
            }
            EventPayload::PlanStepStarted(_) => RuntimeEventType::PlanStepStarted,
            EventPayload::PlanStepCompleted(_) => RuntimeEventType::PlanStepCompleted,
            EventPayload::PlanStepFailed(_) => RuntimeEventType::PlanStepFailed,
            EventPayload::ReplanRequested(_) => RuntimeEventType::ReplanRequested,
            EventPayload::TaskRunCompleted(_) => RuntimeEventType::TaskRunCompleted,
            EventPayload::TaskRunFailed(_) => RuntimeEventType::TaskRunFailed,
            EventPayload::TaskRunCancelled(_) => RuntimeEventType::TaskRunCancelled,
            EventPayload::AgentStatus(_) => RuntimeEventType::AgentStatus,
            EventPayload::TextDelta(_) => RuntimeEventType::TextDelta,
            EventPayload::AssistantMessageCompleted(_) => {
                RuntimeEventType::AssistantMessageCompleted
            }
            EventPayload::RunActivity(_) => RuntimeEventType::RunActivity,
            EventPayload::EngineCallStarted(_) => RuntimeEventType::EngineCallStarted,
            EventPayload::EngineCallDelta(_) => RuntimeEventType::EngineCallDelta,
            EventPayload::EngineCallFinished(_) => RuntimeEventType::EngineCallFinished,
            EventPayload::PermissionRequest(_) => RuntimeEventType::PermissionRequest,
            EventPayload::PermissionResolved(_) => RuntimeEventType::PermissionResolved,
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
            EventPayload::TaskRunCreated(_) => "TaskRunPayload",
            EventPayload::TaskRunStatusChanged(_) => "TaskRunStatusChangedPayload",
            EventPayload::TaskPlanCreated(_) => "TaskPlanPayload",
            EventPayload::TaskPlanUpdated(_) => "TaskPlanPayload",
            EventPayload::PlanApprovalRequested(_) => "PlanApprovalRequestedPayload",
            EventPayload::PlanApproved(_) => "PlanApprovedPayload",
            EventPayload::PlanRejected(_) => "PlanRejectedPayload",
            EventPayload::PlanClarificationRequested(_) => "PlanClarificationRequestedPayload",
            EventPayload::PlanClarificationReceived(_) => "PlanClarificationReceivedPayload",
            EventPayload::PlanStepStarted(_) => "PlanStepStatusPayload",
            EventPayload::PlanStepCompleted(_) => "PlanStepStatusPayload",
            EventPayload::PlanStepFailed(_) => "PlanStepStatusPayload",
            EventPayload::ReplanRequested(_) => "ReplanRequestedPayload",
            EventPayload::TaskRunCompleted(_) => "TaskRunTerminalPayload",
            EventPayload::TaskRunFailed(_) => "TaskRunTerminalPayload",
            EventPayload::TaskRunCancelled(_) => "TaskRunTerminalPayload",
            EventPayload::AgentStatus(_) => "AgentStatusPayload",
            EventPayload::TextDelta(_) => "TextDeltaPayload",
            EventPayload::AssistantMessageCompleted(_) => "AssistantMessageCompletedPayload",
            EventPayload::RunActivity(_) => "RunActivityPayload",
            EventPayload::EngineCallStarted(_) => "EngineCallStartedPayload",
            EventPayload::EngineCallDelta(_) => "EngineCallDeltaPayload",
            EventPayload::EngineCallFinished(_) => "EngineCallFinishedPayload",
            EventPayload::PermissionRequest(_) => "PermissionRequestPayload",
            EventPayload::PermissionResolved(_) => "PermissionResolvedPayload",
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
pub struct TaskRunPayload {
    pub run: TaskRun,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskRunStatusChangedPayload {
    pub run_id: RunId,
    pub previous_status: TaskRunStatus,
    pub status: TaskRunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskPlanPayload {
    pub plan: TaskPlan,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanApprovalRequestedPayload {
    pub run_id: RunId,
    pub plan_id: PlanId,
    pub plan_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanApprovedPayload {
    pub approval: TaskPlanApprovalRecord,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanRejectedPayload {
    pub approval: TaskPlanApprovalRecord,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanClarificationRequestedPayload {
    pub run_id: RunId,
    pub plan_id: PlanId,
    pub plan_revision: u64,
    pub clarification: TaskPlanClarification,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanClarificationReceivedPayload {
    pub run_id: RunId,
    pub plan_id: PlanId,
    pub plan_revision: u64,
    pub clarification_id: ClarificationId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub responses: Vec<PlanClarificationResponseItem>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub response: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanStepStatusPayload {
    pub run_id: RunId,
    pub plan_id: PlanId,
    pub plan_revision: u64,
    pub step_id: String,
    pub status: TaskPlanStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplanRequestedPayload {
    pub run_id: RunId,
    pub plan_id: PlanId,
    pub from_revision: u64,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskRunTerminalPayload {
    pub run_id: RunId,
    pub status: TaskRunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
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
pub struct RunDecisionTrace {
    pub work_kind: String,
    pub primary_goal: String,
    pub target_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_kind: Option<String>,
    pub action_required: bool,
    pub depends_on_prior_context: bool,
    pub external_research_required: bool,
    pub capability_gap: bool,
    pub skill_draft_required: bool,
    pub tool_draft_required: bool,
    pub next_action: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_capability_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbidden_capability_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub risk: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_information: Vec<String>,
    #[serde(default)]
    pub clarification_required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clarification_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clarification_reason: Option<String>,
    #[serde(default)]
    pub planning_required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planning_visibility: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complexity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_level: Option<String>,
    #[serde(default)]
    pub discovery_first: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub discovery_targets: Vec<String>,
    #[serde(default)]
    pub configuration_required_before_execution: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration_interaction: Option<String>,
    #[serde(default)]
    pub configuration_item_count: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub configuration_items: Vec<RunDecisionConfigurationItemTrace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirement_input_packet_schema_version: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirement_input_packet_size: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub truncated_fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data_trust_summary: Vec<String>,
    pub confidence: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    pub exposed_tool_count: u64,
    pub hidden_tool_count: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_tool_reasons: Vec<String>,
    pub model_used: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_fallback_reason: Option<String>,
    pub execution_graph_triggered: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub execution_graph_reasons: Vec<String>,
    pub code_step_triggered: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code_step_reasons: Vec<String>,
    pub completion_gate: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_final_modes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_evidence_kinds: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunDecisionConfigurationItemTrace {
    pub key: String,
    pub label: String,
    pub importance: String,
    pub resolution: String,
    #[serde(default)]
    pub required_before_execution: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_strategy: Option<String>,
    #[serde(default)]
    pub requires_fresh_info: bool,
    pub authority_requirement: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunDiagnostics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<PlanId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_budget: Option<RunBudgetSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_event_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_latency_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circuit_breaker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_trace: Option<Box<RunDecisionTrace>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_refs: Vec<String>,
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
    pub engine_call_id: Option<ToolCallId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_request_id: Option<RequestId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<RunDiagnostics>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineCallStartedPayload {
    pub engine_call: EngineCall,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineCallDeltaPayload {
    pub index: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_delta: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments_delta: Option<String>,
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
pub struct EngineCallFinishedPayload {
    pub engine_call_id: ToolCallId,
    pub result: EngineResult,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_result: Option<FinalResultContract>,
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
