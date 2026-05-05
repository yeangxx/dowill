use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize)]
pub struct DesktopAppState {
    pub app_name: String,
    pub app_version: String,
    pub app_identifier: String,
    pub project_path: String,
    pub current_session_id: Option<String>,
    pub active_run: bool,
    pub model: String,
    pub permission_mode: PermissionMode,
    pub authorization_level: AuthorizationLevel,
    pub logs_dir: String,
    pub crash_dir: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct SessionSummaryDto {
    pub id: String,
    pub updated_at: String,
    pub project_path: String,
    pub message_count: u64,
    pub model_name: String,
    pub total_tokens: u64,
    pub cost_usd: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_message: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FileEntryDto {
    pub path: String,
    pub name: String,
    pub directory: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct FileContentDto {
    pub path: String,
    pub content: String,
    pub hash: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct DiffPreviewDto {
    pub path: String,
    pub diff: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct LogEntryDto {
    pub kind: String,
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct SessionSnapshotDto {
    pub session_id: Option<String>,
    pub messages: Vec<SessionMessageDto>,
    pub checkpoints: Vec<CheckpointDto>,
    pub events: Vec<RuntimeEvent>,
    pub plan: Option<TaskPlanDto>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub event_log_diagnostics: Vec<SessionEventDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_log_repair: Option<SessionEventLogRepair>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SessionMessageDto {
    pub role: String,
    pub content: String,
    pub timestamp: String,
    pub attachments: Vec<MessageAttachment>,
    pub tool_calls: usize,
    pub tool_call_id: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CheckpointDto {
    pub id: String,
    pub label: String,
    pub created_at: String,
    pub message_count: u64,
    pub total_tokens: u64,
    pub trigger: String,
    pub description: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct LogContentDto {
    pub path: String,
    pub content: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SendMessageInput {
    pub message: String,
    #[serde(default)]
    pub attachments: Vec<AttachmentInput>,
    #[serde(default)]
    pub execution_profile: Option<ExecutionProfileKind>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct AttachmentInput {
    pub path: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PermissionResponseInput {
    pub request_id: String,
    pub allow: bool,
    #[serde(default)]
    pub always_allow_session: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SettingsInput {
    pub permission_mode: Option<PermissionMode>,
    #[serde(default)]
    pub authorization_level: Option<AuthorizationLevel>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct GitAddInput {
    pub path: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct GitCommitInput {
    pub message: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct GitDiffInput {
    pub path: Option<String>,
    #[serde(default)]
    pub staged: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct GitRestoreInput {
    pub path: String,
    #[serde(default)]
    pub staged: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ModelSettingsScope {
    Global,
    Project,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProviderSettingsSnapshot {
    pub scope: ModelSettingsScope,
    pub config_path: String,
    pub global_config_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_config_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_model: Option<String>,
    pub context: ContextSettingsDraft,
    pub providers: Vec<ProviderDraft>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ContextSettingsDraft {
    pub max_file_size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProviderDraft {
    pub name: String,
    pub kind: ModelProviderKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_base: Option<String>,
    pub api_key_present: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http: Option<HttpModelTemplate>,
    pub models: Vec<ModelVariantDraft>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelVariantDraft {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ProviderSettingsInput {
    pub scope: ModelSettingsScope,
    #[serde(default)]
    pub active_provider: Option<String>,
    #[serde(default)]
    pub active_model: Option<String>,
    #[serde(default)]
    pub context: Option<ContextSettingsInput>,
    #[serde(default)]
    pub providers: Vec<ProviderInput>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ContextSettingsInput {
    #[serde(default)]
    pub max_file_size: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ProviderInput {
    pub name: String,
    pub kind: ModelProviderKind,
    #[serde(default)]
    pub api_base: Option<String>,
    #[serde(default)]
    pub api_key: Option<Option<String>>,
    #[serde(default)]
    pub credential_provider: Option<String>,
    #[serde(default)]
    pub http: Option<HttpModelTemplate>,
    #[serde(default)]
    pub models: Vec<ModelVariantInput>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ModelVariantInput {
    pub name: String,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TaskPlanDto {
    pub goal: String,
    pub updated_at: String,
    pub steps: Vec<TaskPlanStepDto>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TaskPlanStepDto {
    pub id: u64,
    pub title: String,
    pub status: TaskPlanStatus,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CreateTaskPlanInput {
    pub goal: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ExplainErrorInput {
    pub text: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SetActiveModelInput {
    pub provider: String,
    pub model: String,
}
