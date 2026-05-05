//! Shared protocol types consumed by OpenD core, CLI, desktop, and future cloud transports.

mod cloud;
mod error;
mod event;
mod execution;
mod ids;
mod mcp;
mod message;
mod permission;
mod plugin;
mod security;
mod session;
mod tool;
mod usage;

pub use cloud::{
    PermissionContext, RemoteAuth, RemoteEndpoint, RemoteEventTransportKind, TeamContext,
};
pub use error::{ErrorCode, ErrorEnvelope, ProtocolError, ProtocolResult};
pub use event::{
    ApprovalNodePayload, AssistantMessageCompletedPayload, BudgetLimitExceededPayload,
    BudgetUpdatedPayload, CancelledPayload, CheckpointCreatedPayload, ContextCompactedPayload,
    DonePayload, ErrorPayload, EventPayload, FileChangePayload, InterruptedPayload,
    PermissionResolvedPayload, PlanCreatedPayload, ReduceFinishedPayload, ReduceStartedPayload,
    RouteSelectedPayload, RunControlPayload, RunMetricsUpdatedPayload, RunStartedPayload,
    RunTraceRecordedPayload, RuntimeEvent, RuntimeEventType, TaskFailedPayload,
    TaskFinishedPayload, TaskQueuedPayload, TaskStartedPayload, TextDeltaPayload,
    ToolCallCompletedPayload, ToolCallDeltaPayload, ToolCallStartPayload, ToolResultPayload,
    UsageUpdatedPayload, VerificationFinishedPayload, VerificationStartedPayload,
};
pub use execution::{
    ApprovalNode, ApprovalStatus, BudgetDecision, BudgetLimitExceeded, BudgetLimitMetric,
    CriteriaCoverage, ExecutionMode, ExecutionProfile, ExecutionProfileKind, ReduceConflict,
    ReduceResult, RouteDecision, RouteKind, RouteSignals, Run, RunBudget, RunMetrics, RunStatus,
    RunTraceEvent, TaskBudget, TaskDependency, TaskGraph, TaskInputScope, TaskKind, TaskMetrics,
    TaskNode, TaskPlan as ExecutionTaskPlan, TaskStatus, VerifyResult, WorkerEvidence,
    WorkerFinding, WorkerResult, WorkerRisk,
};
pub use ids::{
    ChangeId, CheckpointId, EventId, PlanId, RequestId, RunId, SessionId, TaskId, ToolCallId,
};
pub use mcp::{McpAdapterConfig, McpServerConfig};
pub use message::{Message, MessageAttachment, MessageAttachmentKind, MessageRole, ToolCallInfo};
pub use permission::{
    Action, AllowScope, AuthorizationLevel, PermissionDecision, PermissionDecisionRecord,
    PermissionMode, PermissionRequest, PermissionRequestPayload, PermissionRisk, PermissionRule,
    PermissionRuleAction, PermissionRuleEffect, PermissionRuleScope,
};
pub use plugin::{
    PluginEntrypoint, PluginManifest, PluginPermission, PluginToolManifest, ToolProviderKind,
    PLUGIN_SCHEMA_VERSION,
};
pub use security::{is_sensitive_path, path_escapes_project_root, path_risk_reason};
pub use session::{
    CheckpointSummary, CreateSession, Session, SessionMessage, SessionQuery, SessionSummary,
    TaskPlan, TaskPlanStatus, TaskPlanStep,
};
pub use tool::{
    CommandOutput, FileChange, MutationApplyRequest, MutationApplyResult, MutationOperation,
    MutationPreview, PermissionLevel, ToolCall, ToolContext, ToolDefinition, ToolResult,
};
pub use usage::TokenUsage;
