//! Shared protocol types consumed by OpenD core, CLI, desktop, and future cloud transports.

mod cloud;
mod error;
mod event;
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
    AgentStatusPayload, AgentStatusPhase, AgentStatusSource, AssistantMessageCompletedPayload,
    CancelledPayload, CheckpointCreatedPayload, ContextCompactedPayload, DonePayload, ErrorPayload,
    EventPayload, FileChangePayload, InterruptedPayload, PermissionResolvedPayload,
    RunActivityKind, RunActivityPayload, RunActivityStatus, RunActivityVisibility, RunDiagnostics,
    RunStartedPayload, RuntimeEvent, RuntimeEventType, TextDeltaPayload, ToolCallCompletedPayload,
    ToolCallDeltaPayload, ToolCallStartPayload, ToolResultPayload, UsageUpdatedPayload,
};
pub use ids::{ChangeId, CheckpointId, EventId, RequestId, RunId, SessionId, ToolCallId};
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
    CapabilityGapReport, CleanupReport, CommandOutput, FileChange, GeneratedToolInstallStatus,
    GeneratedToolKind, GeneratedToolManifest, GeneratedToolMetadata, GeneratedToolRiskLevel,
    GeneratedToolSourceType, GeneratedToolStatus, GeneratedToolTestCase, GeneratedToolTests,
    GeneratedToolValidationStatus, GeneratedToolsLoadMode, MutationApplyRequest,
    MutationApplyResult, MutationOperation, MutationPreview, PermissionLevel, ReuseDecisionReport,
    ReuseRecommendedAction, ToolAcquisitionStrategy, ToolCall, ToolContext, ToolDefinition,
    ToolDiscoveryCandidate, ToolDiscoveryCandidateType, ToolDiscoverySource, ToolProposal,
    ToolResult, ValidationReport,
};
pub use usage::TokenUsage;
