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
    CancelledPayload, CheckpointCreatedPayload, ContextCompactedPayload, DonePayload,
    EngineCallDeltaPayload, EngineCallFinishedPayload, EngineCallStartedPayload, ErrorPayload,
    EventPayload, InterruptedPayload, PermissionResolvedPayload, PlanApprovalRequestedPayload,
    PlanApprovedPayload, PlanClarificationReceivedPayload, PlanClarificationRequestedPayload,
    PlanRejectedPayload, PlanStepStatusPayload, ReplanRequestedPayload, RunActivityKind,
    RunActivityPayload, RunActivityStatus, RunActivityVisibility,
    RunDecisionConfigurationItemTrace, RunDecisionTrace, RunDiagnostics, RunStartedPayload,
    RuntimeEvent, RuntimeEventType, TaskPlanPayload, TaskRunPayload, TaskRunStatusChangedPayload,
    TaskRunTerminalPayload, TextDeltaPayload, UsageUpdatedPayload, RUNTIME_EVENT_PROTOCOL_VERSION,
};
pub use ids::{
    ApprovalId, ChangeId, CheckpointId, ClarificationId, ClarificationItemId, EventId, PlanId,
    ReplanId, RequestId, RunId, SessionId, ToolCallId,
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
    AcceptanceCriterion, AcceptanceVerification, CheckpointSummary, CreateSession, EvidencePacket,
    EvidenceRef, FinalResultContract, PlanClarificationResponseItem, RunBudgetSummary, RunMode,
    Session, SessionMessage, SessionQuery, SessionSummary, TaskPlan, TaskPlanApprovalDecision,
    TaskPlanApprovalRecord, TaskPlanCheckpointPolicy, TaskPlanClarification,
    TaskPlanClarificationItem, TaskPlanClarificationKind, TaskPlanClarificationOption,
    TaskPlanClarificationSubmitMode, TaskPlanLifecycleStatus, TaskPlanReplanRecord, TaskPlanStatus,
    TaskPlanStep, TaskPlanStepKind, TaskPlanStepRisk, TaskRun, TaskRunSource, TaskRunStatus,
    VerificationResult, WorkerArtifactHandoff, WorkerGraph, WorkerGraphStatus, WorkerRun,
    WorkerRunStatus,
};
pub use tool::{
    capability_tag, ArtifactRef, CapabilityGapReport, CleanupReport, CommandOutput,
    EngineActionDefinition, EngineActionSideEffect, EngineActionVisibility, EngineArtifact,
    EngineCall, EngineContext, EngineEffect, EngineResult, EngineResultError, EngineResultStatus,
    FileChange, GeneratedToolInstallStatus, GeneratedToolKind, GeneratedToolManifest,
    GeneratedToolMetadata, GeneratedToolRiskLevel, GeneratedToolSourceType, GeneratedToolStatus,
    GeneratedToolTestCase, GeneratedToolTests, GeneratedToolValidationStatus,
    GeneratedToolsLoadMode, MutationApplyRequest, MutationApplyResult, MutationOperation,
    MutationPreview, PermissionLevel, ReuseDecisionReport, ReuseRecommendedAction,
    ToolAcquisitionStrategy, ToolDiscoveryCandidate, ToolDiscoveryCandidateType,
    ToolDiscoverySource, ToolProposal, ValidationReport, ENGINE_RESULT_PROTOCOL_VERSION,
};
pub use usage::TokenUsage;
