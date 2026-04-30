//! Shared protocol types consumed by OpenD core, CLI, desktop, and future cloud transports.

mod cloud;
mod error;
mod event;
mod ids;
mod mcp;
mod message;
mod permission;
mod plugin;
mod session;
mod tool;
mod usage;

pub use cloud::{
    PermissionContext, RemoteAuth, RemoteEndpoint, RemoteEventTransportKind, TeamContext,
};
pub use error::{ProtocolError, ProtocolResult};
pub use event::{
    AssistantMessageCompletedPayload, CancelledPayload, CheckpointCreatedPayload, DonePayload,
    ErrorPayload, EventPayload, FileChangePayload, InterruptedPayload, PermissionResolvedPayload,
    RunStartedPayload, RuntimeEvent, RuntimeEventType, TextDeltaPayload, ToolCallStartPayload,
    ToolResultPayload, UsageUpdatedPayload,
};
pub use ids::{ChangeId, CheckpointId, EventId, RequestId, RunId, SessionId, ToolCallId};
pub use mcp::{McpAdapterConfig, McpServerConfig};
pub use message::{Message, MessageRole, ToolCallInfo};
pub use permission::{
    Action, AllowScope, PermissionDecision, PermissionMode, PermissionRequest,
    PermissionRequestPayload, PermissionRisk,
};
pub use plugin::{
    PluginEntrypoint, PluginManifest, PluginPermission, PluginToolManifest, ToolProviderKind,
    PLUGIN_SCHEMA_VERSION,
};
pub use session::{
    CheckpointSummary, CreateSession, Session, SessionMessage, SessionQuery, SessionSummary,
};
pub use tool::{
    CommandOutput, FileChange, PermissionLevel, ToolCall, ToolContext, ToolDefinition, ToolResult,
};
pub use usage::TokenUsage;
