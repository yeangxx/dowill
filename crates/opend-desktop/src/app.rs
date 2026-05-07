//! Tauri backend bridge for the OpenD desktop app.

use anyhow::{Context, Result};
use futures_util::StreamExt;
use opend_app::{
    action_summary, build_model_provider as build_shared_model_provider, context_assembler_options,
    cost_ledger, credential_source as shared_credential_source,
    desktop_error_envelope as to_error_envelope, parse_config_cli_value,
    resolve_project_root_with_env, session_store as build_session_store, set_nested_value,
    tool_runtime_config, CredentialScopeMode, PROJECT_ROOT_ENV,
};
use opend_config::{
    diagnose_model_config, evaluate_permission_rules, explain_error_text, load_project_config,
    AppConfig, ConfigLoader, ErrorDiagnostic, HttpModelTemplate, ModelDiagnosticReport,
    ModelProviderKind, ModelVariant, ProviderCompatibilityConfig, ToolSchemaCompatibility,
};
use opend_core::{
    permission_decision_record, AgentRuntime, CoreError, CoreResult, EventTransport,
    PermissionEngine, PermissionResolution, RunAgentRequest, RuntimeConfig, ToolRegistry,
};
use opend_credentials::{redact_json, redact_text};
use opend_model::{ModelEvent, ModelProbeReport, ModelProvider, ModelRequest, ToolSchemaMode};
use opend_protocol::{
    path_risk_reason, Action, AuthorizationLevel, CheckpointCreatedPayload, CheckpointId,
    CreateSession, ErrorCode, ErrorEnvelope, ErrorPayload, EventPayload, FileChangePayload,
    MessageAttachment, MessageRole, MutationApplyRequest, MutationApplyResult, MutationOperation,
    MutationPreview, PermissionDecision, PermissionMode, PermissionRequest,
    PermissionResolvedPayload, PermissionRisk, PermissionRule, PermissionRuleScope, RequestId,
    RunId, RuntimeEvent, RuntimeEventType, SessionId, SessionQuery, TaskPlan, TaskPlanStatus,
    TaskPlanStep,
};
use opend_session::{
    CheckpointTrigger, ConfiguredSessionStore, SessionEventDiagnostic, SessionEventLogRepair,
    SessionEventQuery, SessionHistoryQuery, StageAttachmentInput,
};
use opend_tools::{BuiltInToolRegistry, GitService, ProjectToolRegistry};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    env, fs, io,
    io::Write,
    panic::PanicHookInfo,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

pub const APP_NAME: &str = "OpenD";
pub const APP_IDENTIFIER: &str = "dev.opend.desktop";
pub const APP_DESCRIPTION: &str = "Local-first coding agent runtime";
const PERMISSION_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone)]
pub struct DesktopState {
    inner: Arc<DesktopStateInner>,
}

struct DesktopStateInner {
    config: Mutex<AppConfig>,
    project_path: Mutex<PathBuf>,
    session_store: Mutex<ConfiguredSessionStore>,
    current_session: Mutex<Option<SessionId>>,
    current_cancel: Mutex<Option<CancellationToken>>,
    permissions: Arc<DesktopPermissionEngine>,
    events: Arc<DesktopEventTransport>,
    runtime_paths: DesktopRuntimePaths,
}

impl DesktopState {
    pub fn new(project_path: impl Into<PathBuf>) -> Result<Self> {
        let project_path = project_path.into().canonicalize()?;
        let config = ConfigLoader::load(Some(&project_path))?;
        let session_store = build_session_store(&config)?;
        let runtime_paths = DesktopRuntimePaths::new()?;
        runtime_paths.ensure()?;
        let permissions = Arc::new(DesktopPermissionEngine::new(
            config.permissions.mode,
            config.permissions.authorization_level,
            config.permissions.auto_allow.clone(),
            config.permissions.rules.clone(),
        ));
        let events = Arc::new(DesktopEventTransport::default());
        let _ = append_app_log(
            &runtime_paths,
            &format!(
                "desktop state initialized version={} project={}",
                env!("CARGO_PKG_VERSION"),
                project_path.display()
            ),
        );
        Ok(Self {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project_path),
                session_store: Mutex::new(session_store),
                current_session: Mutex::new(None),
                current_cancel: Mutex::new(None),
                permissions,
                events,
                runtime_paths,
            }),
        })
    }

    fn set_app_handle(&self, app: AppHandle) {
        self.inner.events.set_app_handle(app);
    }

    fn session_store(&self) -> ConfiguredSessionStore {
        self.inner.session_store.lock().unwrap().clone()
    }
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let project_path = resolve_startup_project_path()?;
            let state = DesktopState::new(project_path)?;
            state.set_app_handle(app.handle().clone());
            install_crash_handler(state.inner.runtime_paths.clone());
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_state,
            open_project,
            list_sessions,
            list_project_sessions,
            new_session,
            resume_session,
            delete_session,
            send_message,
            stop_generation,
            respond_permission,
            get_session_snapshot,
            get_session_history,
            list_checkpoints,
            list_files,
            search_project_files,
            read_file,
            preview_mutation,
            apply_mutation,
            preview_diff,
            direct_save_file,
            save_file,
            revert_checkpoint,
            get_settings,
            update_settings,
            get_provider_settings,
            save_provider_settings,
            test_provider_settings,
            set_active_model,
            get_model_diagnostics,
            apply_model_calibration,
            explain_error,
            get_task_plan,
            create_task_plan,
            clear_task_plan,
            list_logs,
            read_log_file,
            git_status,
            git_diff,
            git_add,
            git_commit,
            git_restore,
            git_log,
            git_log_entries,
            git_show_diff,
            git_commit_files,
            git_show_file_diff,
            generate_commit_message
        ])
        .run(tauri::generate_context!())
        .expect("failed to run OpenD desktop");
}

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
    #[serde(
        default,
        skip_serializing_if = "ProviderCompatibilityConfig::is_default"
    )]
    pub compatibility: ProviderCompatibilityConfig,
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
    #[serde(
        default,
        skip_serializing_if = "ProviderCompatibilityConfig::is_default"
    )]
    pub compatibility: ProviderCompatibilityConfig,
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
    pub compatibility: ProviderCompatibilityConfig,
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
    #[serde(default)]
    pub compatibility: ProviderCompatibilityConfig,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProviderSettingsTestResult {
    pub provider: String,
    pub model: String,
    pub message: String,
    #[serde(
        default,
        skip_serializing_if = "ProviderCompatibilityConfig::is_default"
    )]
    pub compatibility: ProviderCompatibilityConfig,
    #[serde(default)]
    pub steps: Vec<ProviderSettingsTestStep>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProviderSettingsTestStep {
    pub code: String,
    pub status: String,
    pub detail: String,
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

#[tauri::command]
async fn get_app_state(state: State<'_, DesktopState>) -> Result<DesktopAppState, String> {
    Ok(state.snapshot())
}

#[tauri::command]
async fn open_project(
    path: String,
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    state.open_project(path).map_err(to_error)
}

#[tauri::command]
async fn list_sessions(state: State<'_, DesktopState>) -> Result<Vec<SessionSummaryDto>, String> {
    state.list_sessions().await.map_err(to_error)
}

#[tauri::command]
async fn list_project_sessions(
    path: String,
    state: State<'_, DesktopState>,
) -> Result<Vec<SessionSummaryDto>, String> {
    state.list_project_sessions(path).await.map_err(to_error)
}

#[tauri::command]
async fn new_session(state: State<'_, DesktopState>) -> Result<String, String> {
    state.new_session().await.map_err(to_error)
}

#[tauri::command]
async fn resume_session(id: String, state: State<'_, DesktopState>) -> Result<String, String> {
    state.resume_session(&id).map_err(to_error)
}

#[tauri::command]
async fn delete_session(id: String, state: State<'_, DesktopState>) -> Result<(), String> {
    state.delete_session(&id).map_err(to_error)
}

#[tauri::command]
async fn send_message(
    input: SendMessageInput,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state.send_message(input).await.map_err(to_error)
}

#[tauri::command]
async fn stop_generation(state: State<'_, DesktopState>) -> Result<(), String> {
    state.stop_generation();
    Ok(())
}

#[tauri::command]
async fn respond_permission(
    input: PermissionResponseInput,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state
        .inner
        .permissions
        .respond(&input.request_id, input.allow, input.always_allow_session)
        .map_err(to_error)
}

#[tauri::command]
async fn get_session_snapshot(
    state: State<'_, DesktopState>,
) -> Result<SessionSnapshotDto, String> {
    state.session_snapshot().map_err(to_error)
}

#[tauri::command]
async fn get_session_history(
    session_id: Option<String>,
    event_tail: Option<usize>,
    state: State<'_, DesktopState>,
) -> Result<SessionSnapshotDto, String> {
    state
        .session_history(session_id.as_deref(), event_tail.unwrap_or(200))
        .map_err(to_error)
}

#[tauri::command]
async fn list_checkpoints(state: State<'_, DesktopState>) -> Result<Vec<CheckpointDto>, String> {
    state.list_checkpoints().map_err(to_error)
}

#[tauri::command]
async fn list_files(
    path: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<Vec<FileEntryDto>, String> {
    state.list_files(path.as_deref()).map_err(to_error)
}

#[tauri::command]
async fn search_project_files(
    query: String,
    state: State<'_, DesktopState>,
) -> Result<Vec<FileEntryDto>, String> {
    state.search_files(&query).map_err(to_error)
}

#[tauri::command]
async fn read_file(
    path: String,
    state: State<'_, DesktopState>,
) -> Result<FileContentDto, ErrorEnvelope> {
    state.read_file(&path).map_err(to_error_envelope)
}

#[tauri::command]
async fn preview_mutation(
    request: MutationApplyRequest,
    state: State<'_, DesktopState>,
) -> Result<MutationPreview, String> {
    state.preview_mutation(&request).await.map_err(to_error)
}

#[tauri::command]
async fn apply_mutation(
    request: MutationApplyRequest,
    state: State<'_, DesktopState>,
) -> Result<MutationApplyResult, String> {
    state.apply_mutation(&request).await.map_err(to_error)
}

#[tauri::command]
async fn preview_diff(
    path: String,
    content: String,
    state: State<'_, DesktopState>,
) -> Result<DiffPreviewDto, String> {
    state.preview_diff(&path, &content).await.map_err(to_error)
}

/// Save a file directly from the file panel editor, bypassing the
/// permission system and session event pipeline.  This is a plain
/// text-editor-style write — the user explicitly chose to edit the
/// file, so no permission dialog or checkpoint is needed.
///
/// Path safety (traversal check) and optional hash validation are
/// still enforced so that stale writes are rejected.
#[tauri::command]
async fn direct_save_file(
    path: String,
    content: String,
    expected_hash: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<FileContentDto, String> {
    state
        .direct_save_file(&path, &content, expected_hash.as_deref())
        .map_err(to_error)
}

#[tauri::command]
async fn save_file(
    path: String,
    content: String,
    expected_hash: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state
        .save_file(&path, &content, expected_hash.as_deref())
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn revert_checkpoint(id: String, state: State<'_, DesktopState>) -> Result<String, String> {
    state.revert_checkpoint(&id).map_err(to_error)
}

#[tauri::command]
async fn get_settings(state: State<'_, DesktopState>) -> Result<DesktopAppState, String> {
    Ok(state.snapshot())
}

#[tauri::command]
async fn update_settings(
    input: SettingsInput,
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    state.update_settings(input).map_err(to_error)
}

#[tauri::command]
async fn get_provider_settings(
    scope: ModelSettingsScope,
    state: State<'_, DesktopState>,
) -> Result<ProviderSettingsSnapshot, String> {
    state.provider_settings(scope).map_err(to_error)
}

#[tauri::command]
async fn save_provider_settings(
    input: ProviderSettingsInput,
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    state.save_provider_settings(input).await.map_err(to_error)
}

#[tauri::command]
async fn test_provider_settings(
    input: ProviderSettingsInput,
    state: State<'_, DesktopState>,
) -> Result<ProviderSettingsTestResult, String> {
    state.test_provider_settings(input).await.map_err(to_error)
}

#[tauri::command]
async fn set_active_model(
    input: SetActiveModelInput,
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    state.set_active_model(input).await.map_err(to_error)
}

#[tauri::command]
async fn get_model_diagnostics(
    state: State<'_, DesktopState>,
) -> Result<ModelDiagnosticReport, String> {
    state.model_diagnostics().await.map_err(to_error)
}

#[tauri::command]
async fn apply_model_calibration(
    state: State<'_, DesktopState>,
) -> Result<ModelDiagnosticReport, String> {
    state.apply_model_calibration().await.map_err(to_error)
}

#[tauri::command]
async fn explain_error(
    input: ExplainErrorInput,
    state: State<'_, DesktopState>,
) -> Result<ErrorDiagnostic, String> {
    state.explain_error(&input.text).map_err(to_error)
}

#[tauri::command]
async fn get_task_plan(state: State<'_, DesktopState>) -> Result<Option<TaskPlanDto>, String> {
    state.get_task_plan().map_err(to_error)
}

#[tauri::command]
async fn create_task_plan(
    input: CreateTaskPlanInput,
    state: State<'_, DesktopState>,
) -> Result<TaskPlanDto, String> {
    state.create_task_plan(input.goal).await.map_err(to_error)
}

#[tauri::command]
async fn clear_task_plan(state: State<'_, DesktopState>) -> Result<(), String> {
    state.clear_task_plan().map_err(to_error)
}

#[tauri::command]
async fn list_logs(state: State<'_, DesktopState>) -> Result<Vec<LogEntryDto>, String> {
    state.list_logs().map_err(to_error)
}

#[tauri::command]
async fn read_log_file(
    path: String,
    tail: Option<usize>,
    state: State<'_, DesktopState>,
) -> Result<LogContentDto, String> {
    state
        .read_log_file(&path, tail.unwrap_or(200))
        .map_err(to_error)
}

#[tauri::command]
async fn git_status(state: State<'_, DesktopState>) -> Result<opend_tools::GitStatus, String> {
    state.git_status().await.map_err(to_error)
}

#[tauri::command]
async fn git_diff(
    input: GitDiffInput,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitDiffResult, String> {
    state
        .git_diff(input.path.as_deref(), input.staged)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn git_add(input: GitAddInput, state: State<'_, DesktopState>) -> Result<String, String> {
    state.git_add(&input.path).await.map_err(to_error)
}

#[tauri::command]
async fn git_commit(
    input: GitCommitInput,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitCommitResult, String> {
    state.git_commit(&input.message).await.map_err(to_error)
}

#[tauri::command]
async fn git_restore(
    input: GitRestoreInput,
    state: State<'_, DesktopState>,
) -> Result<String, String> {
    state
        .git_restore(&input.path, input.staged)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn git_log(state: State<'_, DesktopState>) -> Result<String, String> {
    state.git_log().await.map_err(to_error)
}

#[tauri::command]
async fn git_log_entries(
    count: Option<usize>,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitLogResult, String> {
    let n = count.unwrap_or(50);
    state.git_log_entries(n).await.map_err(to_error)
}

#[tauri::command]
async fn git_show_diff(
    hash: String,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitDiffResult, String> {
    state.git_show_diff(&hash).await.map_err(to_error)
}

#[tauri::command]
async fn git_commit_files(
    hash: String,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitCommitDetail, String> {
    state.git_commit_files(&hash).await.map_err(to_error)
}

#[tauri::command]
async fn git_show_file_diff(
    hash: String,
    path: String,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitDiffResult, String> {
    state
        .git_show_file_diff(&hash, &path)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn generate_commit_message(state: State<'_, DesktopState>) -> Result<String, String> {
    state.generate_commit_message().await.map_err(to_error)
}

impl DesktopState {
    fn snapshot(&self) -> DesktopAppState {
        let config = self.inner.config.lock().unwrap().clone();
        let resolved_model = config.model.resolved().default;
        DesktopAppState {
            app_name: APP_NAME.to_owned(),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            app_identifier: APP_IDENTIFIER.to_owned(),
            project_path: self
                .inner
                .project_path
                .lock()
                .unwrap()
                .display()
                .to_string(),
            current_session_id: self
                .inner
                .current_session
                .lock()
                .unwrap()
                .as_ref()
                .map(|id| id.as_str().to_owned()),
            active_run: self.has_active_run(),
            model: resolved_model,
            permission_mode: config.permissions.mode,
            authorization_level: config.permissions.authorization_level,
            logs_dir: self.inner.runtime_paths.logs_dir.display().to_string(),
            crash_dir: self.inner.runtime_paths.crash_dir.display().to_string(),
        }
    }

    fn open_project(&self, path: String) -> Result<DesktopAppState> {
        let path = PathBuf::from(path).canonicalize()?;
        if !path.is_dir() {
            anyhow::bail!("project path is not a directory: {}", path.display());
        }
        *self.inner.project_path.lock().unwrap() = path.clone();
        let config = ConfigLoader::load(Some(&path))?;
        let session_store = build_session_store(&config)?;
        self.inner.permissions.set_policy(
            config.permissions.mode,
            config.permissions.auto_allow.clone(),
            config.permissions.rules.clone(),
        );
        self.inner
            .permissions
            .set_authorization_level(config.permissions.authorization_level);
        *self.inner.config.lock().unwrap() = config;
        *self.inner.session_store.lock().unwrap() = session_store;
        *self.inner.current_session.lock().unwrap() = None;
        if let Some(cancel) = self.inner.current_cancel.lock().unwrap().take() {
            cancel.cancel();
        }
        Ok(self.snapshot())
    }

    fn has_active_run(&self) -> bool {
        self.inner
            .current_cancel
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|cancel| !cancel.is_cancelled())
    }

    async fn list_sessions(&self) -> Result<Vec<SessionSummaryDto>> {
        let project_path = self
            .inner
            .project_path
            .lock()
            .unwrap()
            .display()
            .to_string();
        let sessions = self
            .session_store()
            .list_sessions(SessionQuery {
                project_path: Some(project_path),
                limit: Some(100),
            })
            .await?;
        Ok(sessions
            .into_iter()
            .map(|item| SessionSummaryDto {
                id: item.id.as_str().to_owned(),
                updated_at: item.updated_at.to_rfc3339(),
                project_path: item.project_path,
                message_count: item.message_count,
                model_name: item.model_name,
                total_tokens: item.usage.total_tokens,
                cost_usd: item.cost_usd,
                first_message: item.first_message,
            })
            .collect())
    }

    async fn list_project_sessions(&self, path: String) -> Result<Vec<SessionSummaryDto>> {
        let path = PathBuf::from(path).canonicalize()?;
        if !path.is_dir() {
            anyhow::bail!("project path is not a directory: {}", path.display());
        }
        let project_path = path.display().to_string();
        let config = ConfigLoader::load(Some(&path))?;
        let session_store = build_session_store(&config)?;
        let sessions = session_store
            .list_sessions(SessionQuery {
                project_path: Some(project_path),
                limit: Some(100),
            })
            .await?;
        Ok(sessions
            .into_iter()
            .map(|item| SessionSummaryDto {
                id: item.id.as_str().to_owned(),
                updated_at: item.updated_at.to_rfc3339(),
                project_path: item.project_path,
                message_count: item.message_count,
                model_name: item.model_name,
                total_tokens: item.usage.total_tokens,
                cost_usd: item.cost_usd,
                first_message: item.first_message,
            })
            .collect())
    }

    async fn new_session(&self) -> Result<String> {
        let project_path = self
            .inner
            .project_path
            .lock()
            .unwrap()
            .display()
            .to_string();
        let model_name = self.inner.config.lock().unwrap().model.resolved().default;
        let session = self
            .session_store()
            .create_session(CreateSession {
                project_path,
                model_name,
            })
            .await?;
        let id = session.id.as_str().to_owned();
        *self.inner.current_session.lock().unwrap() = Some(session.id);
        Ok(id)
    }

    fn resume_session(&self, id: &str) -> Result<String> {
        let Some(session) = self.session_store().find_session(id)? else {
            anyhow::bail!("session not found: {id}");
        };
        let id = session.id.as_str().to_owned();
        *self.inner.current_session.lock().unwrap() = Some(session.id);
        Ok(id)
    }

    fn delete_session(&self, id: &str) -> Result<()> {
        let session_id = opend_protocol::SessionId::from(id);
        {
            let current = self.inner.current_session.lock().unwrap();
            if current.as_ref().is_some_and(|s| s.as_str() == id) {
                drop(current);
                *self.inner.current_session.lock().unwrap() = None;
            }
        }
        self.session_store().delete_session(&session_id)?;
        Ok(())
    }

    fn session_snapshot(&self) -> Result<SessionSnapshotDto> {
        let Some(session_id) = self.inner.current_session.lock().unwrap().clone() else {
            return Ok(SessionSnapshotDto {
                session_id: None,
                messages: Vec::new(),
                checkpoints: Vec::new(),
                events: Vec::new(),
                plan: None,
                event_log_diagnostics: Vec::new(),
                event_log_repair: None,
            });
        };
        self.session_history(Some(session_id.as_str()), 200)
    }

    fn session_history(
        &self,
        session_query: Option<&str>,
        event_tail: usize,
    ) -> Result<SessionSnapshotDto> {
        let session_id = if let Some(query) = session_query {
            let Some(session) = self.session_store().find_session(query)? else {
                anyhow::bail!("session not found: {query}");
            };
            session.id
        } else {
            let Some(session_id) = self.inner.current_session.lock().unwrap().clone() else {
                return Ok(SessionSnapshotDto {
                    session_id: None,
                    messages: Vec::new(),
                    checkpoints: Vec::new(),
                    events: Vec::new(),
                    plan: None,
                    event_log_diagnostics: Vec::new(),
                    event_log_repair: None,
                });
            };
            session_id
        };
        let history = self.session_store().session_history(SessionHistoryQuery {
            session_id,
            event_tail: Some(event_tail),
        })?;
        let plan = history.session.plan.as_ref().map(task_plan_dto);
        Ok(SessionSnapshotDto {
            session_id: Some(history.session.id.as_str().to_owned()),
            messages: history
                .session
                .messages
                .into_iter()
                .map(|entry| SessionMessageDto {
                    role: message_role_name(&entry.message.role).to_owned(),
                    content: redact_text(&entry.message.content.unwrap_or_default()),
                    timestamp: entry.timestamp.to_rfc3339(),
                    attachments: entry.message.attachments,
                    tool_calls: entry.message.tool_calls.len(),
                    tool_call_id: entry.message.tool_call_id.map(|id| id.as_str().to_owned()),
                })
                .collect(),
            checkpoints: history
                .checkpoints
                .into_iter()
                .map(checkpoint_dto)
                .collect(),
            events: history.events.into_iter().map(redacted_event).collect(),
            plan,
            event_log_diagnostics: history.event_log_diagnostics,
            event_log_repair: history.event_log_repair,
        })
    }

    fn list_checkpoints(&self) -> Result<Vec<CheckpointDto>> {
        let Some(session_id) = self.inner.current_session.lock().unwrap().clone() else {
            return Ok(Vec::new());
        };
        Ok(self
            .session_store()
            .list_checkpoints(&session_id)?
            .into_iter()
            .map(checkpoint_dto)
            .collect())
    }

    async fn send_message(&self, input: SendMessageInput) -> Result<()> {
        let session_id = self.ensure_session().await?;
        if self.has_active_run() {
            anyhow::bail!("session already has an active run");
        }
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let config = self.inner.config.lock().unwrap().clone();
        let attachment_inputs = input
            .attachments
            .iter()
            .map(|attachment| StageAttachmentInput {
                path: PathBuf::from(&attachment.path),
            })
            .collect::<Vec<_>>();
        let attachments = self.session_store().stage_attachments(
            &session_id,
            &project_path,
            &attachment_inputs,
            config.context.max_file_size,
        )?;
        let model = build_model_provider(&project_path, &config).await?;
        let tools =
            Arc::new(ProjectToolRegistry::new(tool_runtime_config(&project_path, &config)).await?);
        let cancel = CancellationToken::new();
        let resolved_model = config.model.resolved();

        let runtime = AgentRuntime::new(
            model,
            Arc::new(self.session_store()),
            tools,
            self.inner.permissions.clone(),
            self.inner.events.clone(),
            RuntimeConfig {
                permission_mode: config.permissions.mode,
                max_iterations: config.agent.max_iterations,
                temperature: Some(resolved_model.temperature),
                max_tokens: Some(resolved_model.max_tokens),
                cost_ledger: cost_ledger(&config),
                context_options: context_assembler_options(&config),
            },
        );

        let request = RunAgentRequest {
            session_id: session_id.clone(),
            project_root: project_path.display().to_string(),
            input: input.message,
            attachments,
        };
        let session_store = self.session_store();
        let events = self.inner.events.clone();
        let inner = self.inner.clone();
        *self.inner.current_cancel.lock().unwrap() = Some(cancel.clone());
        tokio::spawn(run_agent_task(RunAgentTask {
            runtime,
            request,
            cancel,
            project_path,
            config,
            session_store,
            events,
            session_id,
            inner,
        }));
        Ok(())
    }

    fn stop_generation(&self) {
        if let Some(cancel) = self.inner.current_cancel.lock().unwrap().take() {
            cancel.cancel();
        }
        self.inner.permissions.deny_all_pending();
    }

    async fn ensure_session(&self) -> Result<SessionId> {
        if let Some(id) = self.inner.current_session.lock().unwrap().clone() {
            return Ok(id);
        }
        let id = self.new_session().await?;
        Ok(SessionId::from(id.as_str()))
    }

    fn list_files(&self, path: Option<&str>) -> Result<Vec<FileEntryDto>> {
        let root = self.inner.project_path.lock().unwrap().clone();
        let dir = safe_project_path(&root, path.unwrap_or("."))?;
        if !dir.is_dir() {
            anyhow::bail!("path is not a directory: {}", dir.display());
        }
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let relative = path
                .strip_prefix(&root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            entries.push(FileEntryDto {
                name: entry.file_name().to_string_lossy().to_string(),
                path: relative,
                directory: path.is_dir(),
            });
        }
        entries.sort_by_key(|entry| (!entry.directory, entry.name.clone()));
        Ok(entries)
    }

    fn search_files(&self, query: &str) -> Result<Vec<FileEntryDto>> {
        if query.len() < 2 {
            return Ok(Vec::new());
        }
        let root = self.inner.project_path.lock().unwrap().clone();
        let query_lower = query.to_lowercase();
        let skip_dirs: HashSet<&str> = [
            ".git",
            ".svn",
            ".hg",
            "node_modules",
            "bower_components",
            "target",
            "dist",
            "build",
            "out",
            ".next",
            ".nuxt",
            "__pycache__",
            ".mypy_cache",
            ".cache",
            ".parcel-cache",
            "vendor",
            ".idea",
            ".vscode",
            ".DS_Store",
        ]
        .into_iter()
        .collect();
        const MAX_DEPTH: u32 = 10;
        const MAX_RESULTS: usize = 50;
        let mut results = Vec::new();
        let mut stack = vec![(root.clone(), 0u32)];
        while let Some((dir, depth)) = stack.pop() {
            if depth > MAX_DEPTH {
                continue;
            }
            let Ok(read_dir) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut dir_entries: Vec<_> = read_dir.filter_map(|e| e.ok()).collect();
            dir_entries.sort_by_key(|a| a.file_name());
            for entry in dir_entries {
                let path = entry.path();
                let file_name = entry.file_name();
                let file_name_str = file_name.to_string_lossy();
                if path.is_dir() && skip_dirs.contains(file_name_str.as_ref()) {
                    continue;
                }
                let name_lower = file_name_str.to_lowercase();
                if name_lower.contains(&query_lower) {
                    let relative = path
                        .strip_prefix(&root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .replace('\\', "/");
                    results.push(FileEntryDto {
                        name: file_name_str.to_string(),
                        path: relative,
                        directory: path.is_dir(),
                    });
                    if results.len() >= MAX_RESULTS {
                        results.sort_by(|a, b| a.path.cmp(&b.path));
                        return Ok(results);
                    }
                }
                if path.is_dir() {
                    stack.push((path, depth + 1));
                }
            }
        }
        results.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(results)
    }

    fn read_file(&self, path: &str) -> Result<FileContentDto> {
        let root = self.inner.project_path.lock().unwrap().clone();
        let path = safe_project_path(&root, path)?;
        if !path.is_file() {
            anyhow::bail!("path is not a file: {}", path.display());
        }
        let content = std::fs::read_to_string(&path)?;
        let hash = sha256_hex(content.as_bytes());
        Ok(FileContentDto {
            path: path
                .strip_prefix(&root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/"),
            content,
            hash,
        })
    }

    async fn preview_diff(&self, path: &str, content: &str) -> Result<DiffPreviewDto> {
        let request = MutationApplyRequest {
            path: path.to_owned(),
            mutation: MutationOperation::Write {
                content: content.to_owned(),
            },
            expected_hash: None,
            context_lines: Some(3),
        };
        let preview = self.preview_mutation(&request).await?;
        Ok(DiffPreviewDto {
            path: path.to_owned(),
            diff: preview.diff,
        })
    }

    async fn preview_mutation(&self, request: &MutationApplyRequest) -> Result<MutationPreview> {
        let root = self.inner.project_path.lock().unwrap().clone();
        let config = self.inner.config.lock().unwrap().clone();
        let tools = BuiltInToolRegistry::new(tool_runtime_config(&root, &config))?;
        tools
            .preview_mutation_request(request)
            .map_err(|error| anyhow::anyhow!(error))
    }

    async fn apply_mutation(&self, request: &MutationApplyRequest) -> Result<MutationApplyResult> {
        let Some(session_id) = self.inner.current_session.lock().unwrap().clone() else {
            anyhow::bail!("cannot save without an active session");
        };
        let root = self.inner.project_path.lock().unwrap().clone();
        let config = self.inner.config.lock().unwrap().clone();
        let tools = BuiltInToolRegistry::new(tool_runtime_config(&root, &config))?;
        let preview = tools
            .preview_mutation_request(request)
            .map_err(|error| anyhow::anyhow!(error))?;

        let run_id = RunId::new();
        let mut sequence = 1u64;
        let risk_reason = match &request.mutation {
            MutationOperation::Write { .. } => path_risk_reason("write", &request.path),
            MutationOperation::Replace { .. } => path_risk_reason("write", &request.path),
            MutationOperation::Patch { .. } => path_risk_reason("patch", &request.path),
        };
        let dangerous = risk_reason.is_some();
        let action = match &request.mutation {
            MutationOperation::Patch { .. } => Action::Patch {
                path: request.path.clone(),
            },
            MutationOperation::Write { .. } | MutationOperation::Replace { .. } => Action::Write {
                path: request.path.clone(),
            },
        };
        let permission_request = PermissionRequest {
            id: RequestId::new(),
            action,
            mode: config.permissions.mode,
            risk: if dangerous {
                PermissionRisk::Dangerous
            } else {
                PermissionRisk::Write
            },
            dangerous,
            reason: risk_reason,
            context: json!({
                "summary": if preview.changed {
                    format!("mutation {}", request.path)
                } else {
                    format!("mutation {} (no diff)", request.path)
                },
                "permission_key": format!("Write:{}", request.path),
                "mutation": &request.mutation,
                "before_hash": preview.before_hash,
                "after_hash": preview.after_hash,
            }),
        };
        // Only surface the permission event to the UI when a human decision
        // is actually required. Auto-resolved permissions (full authorization,
        // mode-based auto-approve, rules, session-allow, auto-allow list) resolve
        // without emitting the event to avoid a one-frame dialog flicker.
        if self
            .inner
            .permissions
            .needs_user_prompt(&permission_request)
        {
            self.emit_runtime_event(
                &run_id,
                &session_id,
                &mut sequence,
                EventPayload::PermissionRequest(permission_request.clone()),
            )
            .await?;
        }
        let resolution = self
            .inner
            .permissions
            .check(permission_request.clone())
            .await;
        let decision = resolution.decision;
        let record =
            permission_decision_record(&permission_request, &resolution, &run_id, &session_id);
        self.emit_runtime_event(
            &run_id,
            &session_id,
            &mut sequence,
            EventPayload::PermissionResolved(PermissionResolvedPayload {
                request_id: permission_request.id.clone(),
                decision,
                record: Some(record),
            }),
        )
        .await?;
        if decision == PermissionDecision::Deny {
            anyhow::bail!("permission denied for saving {}", request.path);
        }

        let session_store = self.session_store();
        let session = session_store.load(&session_id)?;
        let checkpoint = session_store.create_checkpoint(
            &session,
            "pre-file-save",
            CheckpointTrigger::PreEdit,
            format!("before saving {}", request.path),
        )?;
        self.emit_runtime_event(
            &run_id,
            &session_id,
            &mut sequence,
            EventPayload::CheckpointCreated(CheckpointCreatedPayload {
                checkpoint_id: checkpoint.metadata.id,
            }),
        )
        .await?;

        let result = tools
            .apply_mutation_request(request)
            .map_err(|error| anyhow::anyhow!(error))?;
        self.emit_runtime_event(
            &run_id,
            &session_id,
            &mut sequence,
            EventPayload::FileChange(FileChangePayload {
                change: result.file_change.clone(),
            }),
        )
        .await?;
        Ok(result)
    }

    async fn save_file(
        &self,
        path: &str,
        content: &str,
        expected_hash: Option<&str>,
    ) -> Result<()> {
        let request = MutationApplyRequest {
            path: path.to_owned(),
            mutation: MutationOperation::Write {
                content: content.to_owned(),
            },
            expected_hash: expected_hash.map(ToOwned::to_owned),
            context_lines: Some(3),
        };
        self.apply_mutation(&request).await.map(|_| ())
    }

    /// Write a file directly from the file-panel editor without going
    /// through the permission engine, session event pipeline, or
    /// checkpoint system.  The user explicitly chose to edit this file,
    /// so no confirmation dialog is required.
    ///
    /// Path safety (traversal check) and optional hash validation are
    /// still enforced so that stale or malicious writes are rejected.
    fn direct_save_file(
        &self,
        path: &str,
        content: &str,
        expected_hash: Option<&str>,
    ) -> Result<FileContentDto> {
        let root = self.inner.project_path.lock().unwrap().clone();
        let path = safe_project_path(&root, path)?;

        // Hash validation — reject stale writes.
        let original = if path.exists() {
            std::fs::read_to_string(&path)?
        } else {
            String::new()
        };
        let before_hash = sha256_hex(original.as_bytes());
        if let Some(expected) = expected_hash {
            if expected != before_hash {
                anyhow::bail!("hash mismatch: expected {expected}, actual {before_hash}");
            }
        }

        // Create parent directories if needed.
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, content)?;

        let new_hash = sha256_hex(content.as_bytes());
        Ok(FileContentDto {
            path: path
                .strip_prefix(&root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/"),
            content: content.to_owned(),
            hash: new_hash,
        })
    }

    async fn emit_runtime_event(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        payload: EventPayload,
    ) -> Result<()> {
        let event = RuntimeEvent::new(run_id.clone(), session_id.clone(), *sequence, payload);
        *sequence += 1;
        let event = redacted_event(event);
        self.session_store().append_event(event.clone()).await?;
        self.inner.events.publish(event).await?;
        Ok(())
    }

    fn revert_checkpoint(&self, id: &str) -> Result<String> {
        let Some(session_id) = self.inner.current_session.lock().unwrap().clone() else {
            anyhow::bail!("no active session");
        };
        let checkpoint_id = CheckpointId::from(id);
        let session = self
            .session_store()
            .restore_checkpoint(&session_id, &checkpoint_id)?;
        Ok(session.id.as_str().to_owned())
    }

    fn update_settings(&self, input: SettingsInput) -> Result<DesktopAppState> {
        if let Some(permission_mode) = input.permission_mode {
            let project_path = self.inner.project_path.lock().unwrap().clone();
            persist_project_config(&project_path, &input)?;
            let mut config = self.inner.config.lock().unwrap();
            config.permissions.mode = permission_mode;
            self.inner.permissions.set_policy(
                permission_mode,
                config.permissions.auto_allow.clone(),
                config.permissions.rules.clone(),
            );
            drop(config);
        }
        if let Some(authorization_level) = input.authorization_level {
            let project_path = self.inner.project_path.lock().unwrap().clone();
            persist_project_config(&project_path, &input)?;
            let mut config = self.inner.config.lock().unwrap();
            config.permissions.authorization_level = authorization_level;
            self.inner
                .permissions
                .set_authorization_level(authorization_level);
            drop(config);
        }
        Ok(self.snapshot())
    }

    fn provider_settings(&self, scope: ModelSettingsScope) -> Result<ProviderSettingsSnapshot> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let paths = ConfigLoader::paths(Some(&project_path))?;
        let path = model_settings_path(&paths, scope)?;
        let config = load_scoped_config(&path)?;
        Ok(build_provider_settings_snapshot(
            scope, &paths, &path, &config,
        ))
    }

    async fn save_provider_settings(
        &self,
        input: ProviderSettingsInput,
    ) -> Result<DesktopAppState> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        persist_provider_settings(&project_path, &input)?;
        let config = ConfigLoader::load(Some(&project_path))?;
        self.inner.permissions.set_policy(
            config.permissions.mode,
            config.permissions.auto_allow.clone(),
            config.permissions.rules.clone(),
        );
        self.inner
            .permissions
            .set_authorization_level(config.permissions.authorization_level);
        *self.inner.config.lock().unwrap() = config;
        Ok(self.snapshot())
    }

    async fn test_provider_settings(
        &self,
        input: ProviderSettingsInput,
    ) -> Result<ProviderSettingsTestResult> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let mut config = self.inner.config.lock().unwrap().clone();
        apply_provider_settings(&mut config, &input);
        let provider = build_model_provider(&project_path, &config).await?;
        let tools =
            BuiltInToolRegistry::new(tool_runtime_config(&project_path, &config))?.list_tools();
        let resolved = config.model.resolved();
        let provider_name = input
            .active_provider
            .unwrap_or_else(|| "default".to_owned());
        let model_name = resolved.default;
        match provider.smoke_test_report(tools).await {
            Ok(report) => Ok(build_provider_settings_test_result(
                provider_name,
                model_name,
                report,
            )),
            Err(error) => {
                self.save_last_error(&error.to_string())?;
                Err(error.into())
            }
        }
    }

    async fn set_active_model(&self, input: SetActiveModelInput) -> Result<DesktopAppState> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        set_global_config_string(&project_path, "model.active_provider", &input.provider)?;
        set_global_config_string(&project_path, "model.active_model", &input.model)?;
        let config = ConfigLoader::load(Some(&project_path))?;
        self.inner.permissions.set_policy(
            config.permissions.mode,
            config.permissions.auto_allow.clone(),
            config.permissions.rules.clone(),
        );
        self.inner
            .permissions
            .set_authorization_level(config.permissions.authorization_level);
        *self.inner.config.lock().unwrap() = config;
        Ok(self.snapshot())
    }

    async fn model_diagnostics(&self) -> Result<ModelDiagnosticReport> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let config = self.inner.config.lock().unwrap().clone();
        let credential_source = credential_source(&project_path, &config).await;
        let tools =
            BuiltInToolRegistry::new(tool_runtime_config(&project_path, &config))?.list_tools();
        Ok(diagnose_model_config(&config, credential_source, &tools))
    }

    async fn apply_model_calibration(&self) -> Result<ModelDiagnosticReport> {
        let report = self.model_diagnostics().await?;
        if let Some(calibration) = report.calibration.as_ref() {
            let project_path = self.inner.project_path.lock().unwrap().clone();
            if let Some(active_provider) = &calibration.active_provider {
                set_global_config_value(&project_path, "model.active_provider", active_provider)?;
            }
            if let Some(active_model) = &calibration.active_model {
                set_global_config_value(&project_path, "model.active_model", active_model)?;
            }
            let config = ConfigLoader::load(Some(&project_path))?;
            self.inner.permissions.set_policy(
                config.permissions.mode,
                config.permissions.auto_allow.clone(),
                config.permissions.rules.clone(),
            );
            self.inner
                .permissions
                .set_authorization_level(config.permissions.authorization_level);
            *self.inner.config.lock().unwrap() = config;
        }
        self.model_diagnostics().await
    }

    fn explain_error(&self, text: &str) -> Result<ErrorDiagnostic> {
        self.save_last_error(text)?;
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let paths = ConfigLoader::paths(Some(&project_path))?;
        // Project config is disabled 鈥?only pass global config path.
        Ok(explain_error_text(
            &redact_text(text),
            None,
            Some(paths.global.display().to_string()),
        ))
    }

    fn get_task_plan(&self) -> Result<Option<TaskPlanDto>> {
        let Some(session_id) = self.inner.current_session.lock().unwrap().clone() else {
            return Ok(None);
        };
        Ok(self
            .session_store()
            .load(&session_id)?
            .plan
            .as_ref()
            .map(task_plan_dto))
    }

    async fn create_task_plan(&self, goal: String) -> Result<TaskPlanDto> {
        let session_id = self.ensure_session().await?;
        let plan = TaskPlan {
            goal: goal.clone(),
            steps: vec![TaskPlanStep {
                id: 1,
                title: goal,
                status: TaskPlanStatus::Pending,
            }],
            updated_at: chrono::Utc::now(),
        };
        let plan = self.session_store().set_task_plan(&session_id, plan)?;
        Ok(task_plan_dto(&plan))
    }

    fn clear_task_plan(&self) -> Result<()> {
        let Some(session_id) = self.inner.current_session.lock().unwrap().clone() else {
            anyhow::bail!("no active session");
        };
        self.session_store().clear_task_plan(&session_id)?;
        Ok(())
    }

    fn save_last_error(&self, error: &str) -> Result<()> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let config = self.inner.config.lock().unwrap().clone();
        save_last_error_file(&project_path, &config, error)
    }

    async fn git_status(&self) -> Result<opend_tools::GitStatus> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let git = GitService::new(&project_path);
        git.status().await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_diff(
        &self,
        path: Option<&str>,
        staged: bool,
    ) -> Result<opend_tools::GitDiffResult> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let git = GitService::new(&project_path);
        git.diff(path, staged).await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_add(&self, path: &str) -> Result<String> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let git = GitService::new(&project_path);
        git.add(path).await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_commit(&self, message: &str) -> Result<opend_tools::GitCommitResult> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let git = GitService::new(&project_path);
        git.commit(message).await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_restore(&self, path: &str, staged: bool) -> Result<String> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let git = GitService::new(&project_path);
        git.restore(path, staged)
            .await
            .map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_log(&self) -> Result<String> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let git = GitService::new(&project_path);
        git.log(10).await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_log_entries(&self, count: usize) -> Result<opend_tools::GitLogResult> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let git = GitService::new(&project_path);
        git.log_entries(count).await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_show_diff(&self, hash: &str) -> Result<opend_tools::GitDiffResult> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let git = GitService::new(&project_path);
        git.show_diff(hash).await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_commit_files(&self, hash: &str) -> Result<opend_tools::GitCommitDetail> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let git = GitService::new(&project_path);
        git.commit_files(hash).await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_show_file_diff(
        &self,
        hash: &str,
        path: &str,
    ) -> Result<opend_tools::GitDiffResult> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let git = GitService::new(&project_path);
        git.show_file_diff(hash, path)
            .await
            .map_err(|e| anyhow::anyhow!(e))
    }

    async fn generate_commit_message(&self) -> Result<String> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let config = self.inner.config.lock().unwrap().clone();
        let git = GitService::new(&project_path);

        // Get staged diff
        let diff_result = git.diff(None, true).await.map_err(|e| anyhow::anyhow!(e))?;
        let diff = diff_result.diff;
        if diff.trim().is_empty() {
            anyhow::bail!("no staged changes to generate a commit message from");
        }

        // Build prompt
        let prompt = format!(
            "Generate a concise git commit message for the following staged changes. \
             Use the conventional commits format (type(scope): description). \
             Output ONLY the commit message text, nothing else. \
             Keep it under 72 characters for the first line. \
             If there are multiple logical changes, add a blank line and bullet points.\n\n\
             ```diff\n{}\n```",
            if diff.len() > 8000 {
                &diff[..8000]
            } else {
                &diff
            }
        );

        // Call model
        let model = build_model_provider(&project_path, &config).await?;
        let request = ModelRequest::new(vec![opend_protocol::Message {
            role: opend_protocol::MessageRole::User,
            content: Some(prompt),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        }]);

        let cancel = tokio_util::sync::CancellationToken::new();
        let mut stream = model
            .stream_chat(request, cancel)
            .await
            .map_err(|e| anyhow::anyhow!("model error: {e}"))?;

        let mut text = String::new();
        while let Some(event) = stream.next().await {
            match event {
                Ok(ModelEvent::TextDelta(delta)) => text.push_str(&delta),
                Ok(ModelEvent::Done(_)) => break,
                Err(e) => return Err(anyhow::anyhow!("model stream error: {e}")),
                _ => {}
            }
        }

        Ok(text.trim().to_owned())
    }

    fn list_logs(&self) -> Result<Vec<LogEntryDto>> {
        self.inner.runtime_paths.ensure()?;
        let save_dir = PathBuf::from(&self.inner.config.lock().unwrap().session.save_dir);
        let events = save_dir.join("events");
        let project_logs = self
            .inner
            .project_path
            .lock()
            .unwrap()
            .join(".opend")
            .join("logs");
        let mut logs = Vec::new();
        collect_logs(&mut logs, "app", &self.inner.runtime_paths.logs_dir)?;
        collect_logs(&mut logs, "crash", &self.inner.runtime_paths.crash_dir)?;
        collect_logs(&mut logs, "session", &events)?;
        collect_logs(&mut logs, "project", &project_logs)?;
        logs.sort_by(|left, right| {
            left.kind
                .cmp(&right.kind)
                .then_with(|| left.name.cmp(&right.name))
        });
        Ok(logs)
    }

    fn read_log_file(&self, path: &str, tail: usize) -> Result<LogContentDto> {
        let path = PathBuf::from(path).canonicalize()?;
        if !self.is_known_log_path(&path)? {
            anyhow::bail!("log path is outside known runtime log directories");
        }
        let text = fs::read_to_string(&path)?;
        Ok(LogContentDto {
            path: path.display().to_string(),
            content: redact_text(&tail_lines(&text, tail).join("\n")),
        })
    }

    fn is_known_log_path(&self, path: &Path) -> Result<bool> {
        let save_dir = PathBuf::from(&self.inner.config.lock().unwrap().session.save_dir);
        let project_logs = self
            .inner
            .project_path
            .lock()
            .unwrap()
            .join(".opend")
            .join("logs");
        let candidates = [
            self.inner.runtime_paths.logs_dir.clone(),
            self.inner.runtime_paths.crash_dir.clone(),
            save_dir.join("events"),
            project_logs,
        ];
        for candidate in candidates {
            if candidate.exists() && path.starts_with(candidate.canonicalize()?) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DesktopRuntimePaths {
    logs_dir: PathBuf,
    crash_dir: PathBuf,
}

impl DesktopRuntimePaths {
    fn new() -> Result<Self> {
        if let Some(base) = env::var_os("OPEND_DATA_DIR") {
            return Ok(Self::from_base(base));
        }
        default_runtime_paths()
    }

    fn from_base(base: impl Into<PathBuf>) -> Self {
        let base = base.into();
        Self {
            logs_dir: base.join("logs"),
            crash_dir: base.join("crashes"),
        }
    }

    fn ensure(&self) -> Result<()> {
        fs::create_dir_all(&self.logs_dir)
            .with_context(|| format!("failed to create logs dir {}", self.logs_dir.display()))?;
        fs::create_dir_all(&self.crash_dir).with_context(|| {
            format!(
                "failed to create crash logs dir {}",
                self.crash_dir.display()
            )
        })?;
        Ok(())
    }
}

#[cfg(target_os = "windows")]
fn default_runtime_paths() -> Result<DesktopRuntimePaths> {
    let base = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join("AppData").join("Local")))
        .context("LOCALAPPDATA or USERPROFILE is required for desktop runtime paths")?
        .join(APP_NAME);
    Ok(DesktopRuntimePaths::from_base(base))
}

#[cfg(target_os = "macos")]
fn default_runtime_paths() -> Result<DesktopRuntimePaths> {
    let home = home_dir().context("HOME is required for desktop runtime paths")?;
    Ok(DesktopRuntimePaths {
        logs_dir: home.join("Library").join("Logs").join(APP_NAME),
        crash_dir: home
            .join("Library")
            .join("Application Support")
            .join(APP_NAME)
            .join("crashes"),
    })
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn default_runtime_paths() -> Result<DesktopRuntimePaths> {
    let state_base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".local").join("state")))
        .context("XDG_STATE_HOME or HOME is required for desktop runtime paths")?
        .join("opend");
    Ok(DesktopRuntimePaths::from_base(state_base))
}

fn home_dir() -> Option<PathBuf> {
    env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(PathBuf::from))
}

fn resolve_startup_project_path() -> Result<PathBuf> {
    let current = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    resolve_project_root_with_env(env::var_os(PROJECT_ROOT_ENV).map(PathBuf::from), current)
}

fn collect_logs(logs: &mut Vec<LogEntryDto>, kind: &str, dir: &Path) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_logs(logs, kind, &path)?;
            continue;
        }
        let extension = path.extension().and_then(|ext| ext.to_str());
        if matches!(extension, Some("log" | "jsonl" | "txt")) {
            logs.push(LogEntryDto {
                kind: kind.to_owned(),
                name: entry.file_name().to_string_lossy().to_string(),
                path: path.display().to_string(),
            });
        }
    }
    Ok(())
}

fn message_role_name(role: &MessageRole) -> &'static str {
    match role {
        MessageRole::System => "system",
        MessageRole::User => "user",
        MessageRole::Assistant => "assistant",
        MessageRole::Tool => "tool",
    }
}

fn checkpoint_dto(checkpoint: opend_session::LocalCheckpointMetadata) -> CheckpointDto {
    CheckpointDto {
        id: checkpoint.id.as_str().to_owned(),
        label: checkpoint.label,
        created_at: checkpoint.created_at.to_rfc3339(),
        message_count: checkpoint.message_count,
        total_tokens: checkpoint.total_tokens,
        trigger: format!("{:?}", checkpoint.trigger),
        description: checkpoint.description,
    }
}

fn task_plan_dto(plan: &TaskPlan) -> TaskPlanDto {
    TaskPlanDto {
        goal: plan.goal.clone(),
        updated_at: plan.updated_at.to_rfc3339(),
        steps: plan
            .steps
            .iter()
            .map(|step| TaskPlanStepDto {
                id: step.id,
                title: step.title.clone(),
                status: step.status,
            })
            .collect(),
    }
}

fn tail_lines(text: &str, tail: usize) -> Vec<&str> {
    let lines = text.lines().collect::<Vec<_>>();
    let start = lines.len().saturating_sub(tail);
    lines[start..].to_vec()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn redacted_event(event: RuntimeEvent) -> RuntimeEvent {
    let Ok(mut value) = serde_json::to_value(&event) else {
        return event;
    };
    redact_json(&mut value);
    serde_json::from_value(value).unwrap_or(event)
}

fn install_crash_handler(paths: DesktopRuntimePaths) {
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = write_crash_report(&paths, info);
        previous_hook(info);
    }));
}

fn append_app_log(paths: &DesktopRuntimePaths, message: &str) -> io::Result<()> {
    fs::create_dir_all(&paths.logs_dir)?;
    let path = paths.logs_dir.join("opend-desktop.log");
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{} {}", current_epoch_seconds(), redact_text(message))
}

#[allow(clippy::incompatible_msrv)]
fn write_crash_report(
    paths: &DesktopRuntimePaths,
    info: &PanicHookInfo<'_>,
) -> io::Result<PathBuf> {
    let payload = if let Some(value) = info.payload().downcast_ref::<&str>() {
        *value
    } else if let Some(value) = info.payload().downcast_ref::<String>() {
        value.as_str()
    } else {
        "unknown panic payload"
    };
    let location = info
        .location()
        .map(|location| {
            format!(
                "{}:{}:{}",
                location.file(),
                location.line(),
                location.column()
            )
        })
        .unwrap_or_else(|| "unknown".to_owned());
    write_crash_report_text(paths, &redact_text(payload), &redact_text(&location))
}

fn write_crash_report_text(
    paths: &DesktopRuntimePaths,
    payload: &str,
    location: &str,
) -> io::Result<PathBuf> {
    fs::create_dir_all(&paths.crash_dir)?;
    let path = paths
        .crash_dir
        .join(format!("crash-{}.log", current_epoch_seconds()));
    let mut file = fs::File::create(&path)?;
    writeln!(file, "app={APP_NAME}")?;
    writeln!(file, "identifier={APP_IDENTIFIER}")?;
    writeln!(file, "version={}", env!("CARGO_PKG_VERSION"))?;
    writeln!(file, "timestamp={}", current_epoch_seconds())?;
    writeln!(file, "location={location}")?;
    writeln!(file, "panic={payload}")?;
    Ok(path)
}

fn current_epoch_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

async fn publish_runtime_error_fallback(
    session_store: &ConfiguredSessionStore,
    events: &DesktopEventTransport,
    session_id: SessionId,
    error: CoreError,
) -> CoreResult<()> {
    if matches!(
        error,
        CoreError::PermissionDenied(_)
            | CoreError::MaxIterationsExceeded(_)
            | CoreError::ToolFailure(_)
    ) {
        return Ok(());
    }
    if let Ok(Some((_run_id, Some(_terminal_event)))) = latest_run_state(session_store, &session_id)
    {
        return Ok(());
    }
    let (run_id, sequence) = session_store
        .session_events(SessionEventQuery {
            session_id: session_id.clone(),
            tail: None,
        })
        .map(|page| {
            page.events.last().map_or((RunId::new(), 0), |event| {
                (event.run_id.clone(), event.sequence + 1)
            })
        })
        .unwrap_or_else(|_| (RunId::new(), 0));
    let message = error.to_string();
    let event = redacted_event(RuntimeEvent::new(
        run_id,
        session_id,
        sequence,
        EventPayload::Error(ErrorPayload {
            error: message.clone(),
            envelope: Some(ErrorEnvelope::new(runtime_error_code(&error), message)),
        }),
    ));
    session_store.append_event(event.clone()).await?;
    events.publish(event).await
}

fn latest_run_state(
    session_store: &ConfiguredSessionStore,
    session_id: &SessionId,
) -> Result<Option<(RunId, Option<RuntimeEventType>)>> {
    let events = session_store
        .session_events(SessionEventQuery {
            session_id: session_id.clone(),
            tail: None,
        })?
        .events;
    let Some(run_id) = events
        .iter()
        .rev()
        .find(|event| matches!(event.payload, EventPayload::RunStarted(_)))
        .map(|event| event.run_id.clone())
    else {
        return Ok(None);
    };
    let terminal_event = events
        .iter()
        .rev()
        .find(|event| event.run_id == run_id && event.event_type.is_terminal())
        .map(|event| event.event_type);
    Ok(Some((run_id, terminal_event)))
}

struct RunAgentTask {
    runtime: AgentRuntime,
    request: RunAgentRequest,
    cancel: CancellationToken,
    project_path: PathBuf,
    config: AppConfig,
    session_store: ConfiguredSessionStore,
    events: Arc<DesktopEventTransport>,
    session_id: SessionId,
    inner: Arc<DesktopStateInner>,
}

async fn run_agent_task(task: RunAgentTask) {
    let RunAgentTask {
        runtime,
        request,
        cancel,
        project_path,
        config,
        session_store,
        events,
        session_id,
        inner,
    } = task;

    match runtime.run_agent(request, cancel.clone()).await {
        Ok(_) => {}
        Err(error) => {
            let _ = save_last_error_file(&project_path, &config, &error.to_string());
            let _ =
                publish_runtime_error_fallback(&session_store, &events, session_id, error).await;
        }
    }
    clear_completed_run_cancel(&inner, &cancel);
}

fn clear_completed_run_cancel(inner: &DesktopStateInner, cancel: &CancellationToken) {
    cancel.cancel();
    let mut current_cancel = inner.current_cancel.lock().unwrap();
    if current_cancel
        .as_ref()
        .is_some_and(|current| current.is_cancelled())
    {
        current_cancel.take();
    }
}

fn runtime_error_code(error: &CoreError) -> ErrorCode {
    match error {
        CoreError::SessionNotFound(_) => ErrorCode::Session,
        CoreError::ToolNotFound(_) => ErrorCode::Tool,
        CoreError::ToolFailure(_) => ErrorCode::Tool,
        CoreError::Model(_) => ErrorCode::Model,
        CoreError::Runtime(_) => ErrorCode::Runtime,
        CoreError::PermissionDenied(_) => ErrorCode::PermissionDenied,
        CoreError::MaxIterationsExceeded(_) => ErrorCode::Runtime,
    }
}

#[derive(Default)]
struct DesktopEventTransport {
    app: Mutex<Option<AppHandle>>,
}

impl DesktopEventTransport {
    fn set_app_handle(&self, app: AppHandle) {
        *self.app.lock().unwrap() = Some(app);
    }
}

#[async_trait::async_trait]
impl EventTransport for DesktopEventTransport {
    async fn publish(&self, event: RuntimeEvent) -> CoreResult<()> {
        if let Some(app) = self.app.lock().unwrap().as_ref() {
            let _ = app.emit("opend://runtime-event", redacted_event(event));
        }
        Ok(())
    }
}

struct DesktopPermissionEngine {
    mode: Mutex<PermissionMode>,
    authorization_level: Mutex<AuthorizationLevel>,
    auto_allow: Mutex<HashSet<String>>,
    rules: Mutex<Vec<PermissionRule>>,
    pending: Mutex<HashMap<String, PendingPermission>>,
    early_responses: Mutex<HashMap<String, PermissionResponse>>,
    session_allow: Mutex<HashSet<String>>,
}

struct PendingPermission {
    request: PermissionRequest,
    sender: oneshot::Sender<PermissionResolution>,
}

#[derive(Clone, Copy)]
struct PermissionResponse {
    allow: bool,
    always_allow_session: bool,
}

impl DesktopPermissionEngine {
    fn new(
        mode: PermissionMode,
        authorization_level: AuthorizationLevel,
        auto_allow: Vec<String>,
        rules: Vec<PermissionRule>,
    ) -> Self {
        Self {
            mode: Mutex::new(mode),
            authorization_level: Mutex::new(authorization_level),
            auto_allow: Mutex::new(auto_allow.into_iter().collect()),
            rules: Mutex::new(rules),
            pending: Mutex::new(HashMap::new()),
            early_responses: Mutex::new(HashMap::new()),
            session_allow: Mutex::new(HashSet::new()),
        }
    }

    fn set_policy(
        &self,
        mode: PermissionMode,
        auto_allow: Vec<String>,
        rules: Vec<PermissionRule>,
    ) {
        *self.mode.lock().unwrap() = mode;
        *self.auto_allow.lock().unwrap() = auto_allow.into_iter().collect();
        *self.rules.lock().unwrap() = rules;
    }

    fn set_authorization_level(&self, level: AuthorizationLevel) {
        *self.authorization_level.lock().unwrap() = level;
    }

    fn respond(&self, request_id: &str, allow: bool, always_allow_session: bool) -> Result<()> {
        let response = PermissionResponse {
            allow,
            always_allow_session,
        };
        if let Some(pending) = self.pending.lock().unwrap().remove(request_id) {
            self.resolve_pending(pending, response);
        } else {
            self.early_responses
                .lock()
                .unwrap()
                .insert(request_id.to_owned(), response);
        }
        Ok(())
    }

    fn take_early_response(&self, request_id: &str) -> Option<PermissionResponse> {
        self.early_responses.lock().unwrap().remove(request_id)
    }

    fn resolve_pending(&self, pending: PendingPermission, response: PermissionResponse) {
        let resolution = self.resolution_from_response(&pending.request, response);
        let _ = pending.sender.send(resolution);
    }

    fn resolution_from_response(
        &self,
        request: &PermissionRequest,
        response: PermissionResponse,
    ) -> PermissionResolution {
        if response.allow && response.always_allow_session {
            self.session_allow
                .lock()
                .unwrap()
                .insert(permission_key(request));
        }
        if response.allow {
            PermissionResolution::allow()
                .with_scope(if response.always_allow_session {
                    PermissionRuleScope::Session
                } else {
                    PermissionRuleScope::Once
                })
                .with_reason(if response.always_allow_session {
                    "allowed for this session"
                } else {
                    "allowed once"
                })
        } else {
            PermissionResolution::deny()
                .with_scope(PermissionRuleScope::Once)
                .with_reason("denied from permission panel")
        }
    }

    fn deny_all_pending(&self) {
        self.early_responses.lock().unwrap().clear();
        let pending = std::mem::take(&mut *self.pending.lock().unwrap());
        for (_, pending) in pending {
            let _ = pending
                .sender
                .send(PermissionResolution::deny().with_reason("generation stopped"));
        }
    }
}

#[async_trait::async_trait]
impl PermissionEngine for DesktopPermissionEngine {
    fn needs_user_prompt(&self, request: &PermissionRequest) -> bool {
        let mode = *self.mode.lock().unwrap();
        let authorization_level = *self.authorization_level.lock().unwrap();
        // Full authorization: never need a user prompt.
        if authorization_level == AuthorizationLevel::Full {
            return false;
        }
        // A matching permission rule auto-resolves the request without a prompt.
        if evaluate_permission_rules(request, &self.rules.lock().unwrap(), chrono::Utc::now())
            .is_some()
        {
            return false;
        }
        // In Strict mode, skip mode-based auto-approve — everything needs a prompt
        // unless already covered by rules, auto-allow, or session-allow below.
        if authorization_level != AuthorizationLevel::Strict {
            // Operations that the current mode auto-approves never need a prompt.
            match mode {
                PermissionMode::Auto if !request.dangerous => return false,
                PermissionMode::Plan if request.risk == PermissionRisk::Read => return false,
                _ => {}
            }
        }
        // Non-dangerous tools in the auto-allow list are approved without a prompt.
        if !request.dangerous
            && self
                .auto_allow
                .lock()
                .unwrap()
                .contains(&tool_name(request))
        {
            return false;
        }
        // Session-allowed keys never need a prompt.
        if self
            .session_allow
            .lock()
            .unwrap()
            .contains(&permission_key(request))
        {
            return false;
        }
        // A pre-answered early response is already in the queue — no prompt needed.
        if self
            .early_responses
            .lock()
            .unwrap()
            .contains_key(request.id.as_str())
        {
            return false;
        }
        true
    }

    async fn check(&self, mut request: PermissionRequest) -> PermissionResolution {
        let mode = *self.mode.lock().unwrap();
        let authorization_level = *self.authorization_level.lock().unwrap();
        request.mode = mode;
        // Explicit permission rules take highest priority.
        if let Some(matched) =
            evaluate_permission_rules(&request, &self.rules.lock().unwrap(), chrono::Utc::now())
        {
            return PermissionResolution::new(matched.decision)
                .with_scope(matched.scope)
                .with_matched_rule(matched.rule_id.clone())
                .with_reason(format!("matched permission rule {}", matched.rule_id));
        }
        // Full authorization: auto-approve everything.
        if authorization_level == AuthorizationLevel::Full {
            return PermissionResolution::allow()
                .with_scope(PermissionRuleScope::Global)
                .with_reason("allowed by full authorization");
        }
        // Auto-approve operations that the current mode considers safe.
        // Nothing is ever auto-denied here — only auto-approved or forwarded to the user.
        // In Strict mode, skip mode-based auto-approve.
        if authorization_level != AuthorizationLevel::Strict {
            match mode {
                PermissionMode::Auto if !request.dangerous => {
                    return PermissionResolution::allow()
                        .with_scope(PermissionRuleScope::Global)
                        .with_reason("allowed by auto mode");
                }
                PermissionMode::Plan if request.risk == PermissionRisk::Read => {
                    return PermissionResolution::allow()
                        .with_scope(PermissionRuleScope::Global)
                        .with_reason("allowed by plan mode for read-only requests");
                }
                _ => {}
            }
        }
        // All remaining operations — dangerous in Auto, non-read in Plan, everything in Ask —
        // require an explicit user decision. Check fast-path caches before blocking.
        //
        // Non-dangerous tools in the auto-allow list are approved without a prompt.
        if !request.dangerous
            && self
                .auto_allow
                .lock()
                .unwrap()
                .contains(&tool_name(&request))
        {
            return PermissionResolution::allow()
                .with_scope(PermissionRuleScope::Global)
                .with_reason("allowed by configured auto-allow tool list");
        }
        // Session-allowed key — user already said “always allow this session”.
        let key = permission_key(&request);
        if self.session_allow.lock().unwrap().contains(&key) {
            return PermissionResolution::allow()
                .with_scope(PermissionRuleScope::Session)
                .with_reason("allowed by session permission");
        }
        let id = request.id.as_str().to_owned();
        // Early response — frontend answered before the backend started waiting.
        if let Some(response) = self.take_early_response(&id) {
            return self.resolution_from_response(&request, response);
        }
        // Block waiting for the user to respond in the UI.
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().unwrap().insert(
            id.clone(),
            PendingPermission {
                request: request.clone(),
                sender,
            },
        );
        // Re-check for a race between inserting and the frontend responding.
        if let Some(response) = self.take_early_response(&id) {
            if let Some(pending) = self.pending.lock().unwrap().remove(&id) {
                self.resolve_pending(pending, response);
            }
        }
        match tokio::time::timeout(PERMISSION_REQUEST_TIMEOUT, receiver).await {
            Ok(Ok(resolution)) => resolution,
            Ok(Err(_)) => PermissionResolution::deny().with_reason("permission request cancelled"),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                PermissionResolution::deny().with_reason("permission request timed out")
            }
        }
    }
}

fn permission_key(request: &PermissionRequest) -> String {
    request
        .context
        .get("permission_key")
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("{:?}:{}", request.risk, action_summary(&request.action)))
}

fn tool_name(request: &PermissionRequest) -> String {
    request
        .context
        .get("tool_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

async fn build_model_provider(
    project_path: &Path,
    config: &AppConfig,
) -> Result<Arc<dyn ModelProvider>> {
    build_shared_model_provider(project_path, config, CredentialScopeMode::Global, || {}).await
}

async fn credential_source(project_path: &Path, config: &AppConfig) -> String {
    shared_credential_source(project_path, config, CredentialScopeMode::Global).await
}

fn model_settings_path(
    paths: &opend_config::ConfigPaths,
    scope: ModelSettingsScope,
) -> Result<PathBuf> {
    match scope {
        ModelSettingsScope::Global => Ok(paths.global.clone()),
        ModelSettingsScope::Project => paths
            .project
            .clone()
            .context("project config path is unavailable"),
    }
}

fn load_scoped_config(path: &Path) -> Result<AppConfig> {
    if path.exists() {
        load_project_config(path).map_err(Into::into)
    } else {
        Ok(AppConfig::default())
    }
}

fn build_provider_settings_snapshot(
    scope: ModelSettingsScope,
    paths: &opend_config::ConfigPaths,
    config_path: &Path,
    config: &AppConfig,
) -> ProviderSettingsSnapshot {
    let model = &config.model;
    ProviderSettingsSnapshot {
        scope,
        config_path: config_path.display().to_string(),
        global_config_path: paths.global.display().to_string(),
        project_config_path: paths
            .project
            .as_ref()
            .map(|path| path.display().to_string()),
        active_provider: model.active_provider.clone(),
        active_model: model.active_model.clone(),
        context: ContextSettingsDraft {
            max_file_size: config.context.max_file_size,
        },
        providers: model
            .providers
            .iter()
            .map(|(name, provider)| ProviderDraft {
                name: name.clone(),
                kind: provider.kind.clone(),
                api_base: provider.api_base.clone(),
                api_key_present: provider
                    .api_key
                    .as_deref()
                    .is_some_and(|value| !value.trim().is_empty()),
                credential_provider: provider.credential_provider.clone(),
                compatibility: provider.compatibility.clone(),
                http: provider.http.clone(),
                models: provider
                    .models
                    .iter()
                    .map(|(model_name, variant)| ModelVariantDraft {
                        name: model_name.clone(),
                        temperature: variant.temperature,
                        max_tokens: variant.max_tokens,
                        compatibility: variant.compatibility.clone(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

fn apply_provider_settings(config: &mut AppConfig, input: &ProviderSettingsInput) {
    if let Some(max_file_size) = input
        .context
        .as_ref()
        .and_then(|context| context.max_file_size)
        .filter(|max_file_size| *max_file_size > 0)
    {
        config.context.max_file_size = max_file_size;
    }
    config.model.active_provider =
        valid_input_active_provider(&input.active_provider, &input.providers);
    config.model.active_model = input.active_model.clone();
    let existing_providers = config.model.providers.clone();
    config.model.providers = input
        .providers
        .iter()
        .filter(|provider| !provider.name.trim().is_empty())
        .map(|provider_input| {
            let mut next = existing_providers
                .get(&provider_input.name)
                .cloned()
                .unwrap_or_default();
            next.kind = provider_input.kind.clone();
            next.api_base = blank_to_none(provider_input.api_base.clone());
            next.credential_provider = blank_to_none(provider_input.credential_provider.clone());
            next.compatibility = provider_input.compatibility.clone();
            apply_secret(&mut next.api_key, &provider_input.api_key);
            next.http = provider_input.http.clone();
            next.models = provider_input
                .models
                .iter()
                .map(|model_input| {
                    (
                        model_input.name.clone(),
                        ModelVariant {
                            temperature: model_input.temperature,
                            max_tokens: model_input.max_tokens,
                            compatibility: model_input.compatibility.clone(),
                        },
                    )
                })
                .collect();
            (provider_input.name.clone(), next)
        })
        .collect();
}

fn build_provider_settings_test_result(
    provider: String,
    model: String,
    report: ModelProbeReport,
) -> ProviderSettingsTestResult {
    ProviderSettingsTestResult {
        provider: provider.clone(),
        model: model.clone(),
        message: format!("{} / {} - {}", provider, model, report.message),
        compatibility: provider_compatibility_from_probe(&report),
        steps: report
            .steps
            .into_iter()
            .map(|step| ProviderSettingsTestStep {
                code: step.code,
                status: format!("{:?}", step.status).to_ascii_lowercase(),
                detail: step.detail,
            })
            .collect(),
    }
}

fn provider_compatibility_from_probe(report: &ModelProbeReport) -> ProviderCompatibilityConfig {
    let compatibility = &report.compatibility;
    ProviderCompatibilityConfig {
        endpoint_path: compatibility.endpoint_path.clone(),
        instructions: compatibility.instructions.clone(),
        auto_instructions: compatibility.auto_instructions,
        include_temperature: compatibility.include_temperature,
        include_max_tokens: compatibility.include_max_tokens,
        include_stream_options: compatibility.include_stream_options,
        include_tool_choice: compatibility.include_tool_choice,
        tool_schema: compatibility.tool_schema.map(|mode| match mode {
            ToolSchemaMode::Strict => ToolSchemaCompatibility::Strict,
            ToolSchemaMode::Compatible => ToolSchemaCompatibility::Compatible,
        }),
    }
}

fn apply_secret(current: &mut Option<String>, update: &Option<Option<String>>) {
    match update {
        Some(Some(value)) if !value.trim().is_empty() => *current = Some(value.clone()),
        Some(_) => *current = None,
        None => {}
    }
}

fn blank_to_none(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    })
}

fn set_global_config_value(project_path: &Path, key: &str, raw_value: &str) -> Result<()> {
    let paths = ConfigLoader::paths(Some(project_path))?;
    let path = paths.global;
    let mut value = if path.exists() {
        let text = fs::read_to_string(&path)?;
        serde_yaml::from_str::<Value>(&text)?
    } else {
        Value::Object(Default::default())
    };
    set_nested_value(&mut value, key, parse_config_cli_value(raw_value));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, serde_yaml::to_string(&value)?)?;
    Ok(())
}

fn set_global_config_string(project_path: &Path, key: &str, value: &str) -> Result<()> {
    let paths = ConfigLoader::paths(Some(project_path))?;
    let path = paths.global;
    let mut config_value = if path.exists() {
        let text = fs::read_to_string(&path)?;
        serde_yaml::from_str::<Value>(&text)?
    } else {
        Value::Object(Default::default())
    };
    set_nested_value(&mut config_value, key, Value::String(value.to_owned()));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, serde_yaml::to_string(&config_value)?)?;
    Ok(())
}

fn persist_provider_settings(project_path: &Path, input: &ProviderSettingsInput) -> Result<()> {
    let paths = ConfigLoader::paths(Some(project_path))?;
    let path = model_settings_path(&paths, input.scope)?;
    let mut value = read_config_value(&path)?;
    let existing_providers = value
        .get("model")
        .and_then(|model| model.get("providers"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    set_nested_value(
        &mut value,
        "model.active_provider",
        json!(valid_input_active_provider(
            &input.active_provider,
            &input.providers
        )),
    );
    set_nested_value(&mut value, "model.active_model", json!(input.active_model));
    set_nested_value(
        &mut value,
        "model.providers",
        providers_to_json_value(existing_providers, &input.providers),
    );
    if let Some(max_file_size) = input
        .context
        .as_ref()
        .and_then(|context| context.max_file_size)
        .filter(|max_file_size| *max_file_size > 0)
    {
        set_nested_value(&mut value, "context.max_file_size", json!(max_file_size));
    }
    // Remove old-format keys to prevent mixed state on next load
    if let Some(model) = value.get_mut("model").and_then(|m| m.as_object_mut()) {
        for key in [
            "default",
            "provider",
            "api_base",
            "api_key",
            "credential_provider",
            "temperature",
            "max_tokens",
            "http",
            "active_profile",
            "profiles",
        ] {
            model.remove(key);
        }
    }
    write_config_value(&path, &value)
}

fn read_config_value(path: &Path) -> Result<Value> {
    if path.exists() {
        let text = fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        serde_yaml::from_str::<Value>(&text)
            .with_context(|| format!("failed to parse {}", path.display()))
    } else {
        Ok(Value::Object(Map::new()))
    }
}

fn write_config_value(path: &Path, value: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let mut clean_value = value.clone();
    prune_null_values(&mut clean_value);
    let text = serde_yaml::to_string(&clean_value)?;
    fs::write(path, text).with_context(|| format!("failed to write {}", path.display()))?;
    Ok(())
}

fn providers_to_json_value(
    existing_providers: Map<String, Value>,
    providers: &[ProviderInput],
) -> Value {
    let mut providers_map = Map::new();
    for provider in providers {
        let name = provider.name.trim();
        if name.is_empty() {
            continue;
        }
        let mut provider_value = existing_providers
            .get(name)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        provider_value.insert("kind".to_owned(), json!(provider.kind));
        provider_value.insert(
            "api_base".to_owned(),
            json!(blank_to_none(provider.api_base.clone())),
        );
        if let Some(api_key) = secret_update_value(&provider.api_key) {
            provider_value.insert("api_key".to_owned(), api_key);
        }
        provider_value.insert(
            "credential_provider".to_owned(),
            json!(blank_to_none(provider.credential_provider.clone())),
        );
        if provider.compatibility.is_default() {
            provider_value.remove("compatibility");
        } else {
            provider_value.insert("compatibility".to_owned(), json!(provider.compatibility));
        }
        provider_value.insert("http".to_owned(), json!(provider.http));
        let mut models_map = Map::new();
        for model in &provider.models {
            let model_name = model.name.trim();
            if model_name.is_empty() {
                continue;
            }
            let mut variant = Map::new();
            if let Some(t) = model.temperature {
                variant.insert("temperature".to_owned(), json!(t));
            }
            if let Some(t) = model.max_tokens {
                variant.insert("max_tokens".to_owned(), json!(t));
            }
            if !model.compatibility.is_default() {
                variant.insert("compatibility".to_owned(), json!(model.compatibility));
            }
            models_map.insert(model_name.to_owned(), Value::Object(variant));
        }
        provider_value.insert("models".to_owned(), Value::Object(models_map));
        providers_map.insert(name.to_owned(), Value::Object(provider_value));
    }
    Value::Object(providers_map)
}

fn secret_update_value(update: &Option<Option<String>>) -> Option<Value> {
    match update {
        Some(Some(value)) if !value.trim().is_empty() => Some(json!(value)),
        Some(_) => Some(Value::Null),
        None => None,
    }
}

fn valid_input_active_provider(
    active_provider: &Option<String>,
    providers: &[ProviderInput],
) -> Option<String> {
    let active_provider = active_provider.as_deref()?.trim();
    if active_provider.is_empty() {
        return None;
    }
    providers
        .iter()
        .map(|provider| provider.name.trim())
        .any(|name| name == active_provider)
        .then(|| active_provider.to_owned())
}

fn prune_null_values(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for value in map.values_mut() {
                prune_null_values(value);
            }
            map.retain(|_, value| !value.is_null());
        }
        Value::Array(items) => {
            for item in items {
                prune_null_values(item);
            }
        }
        _ => {}
    }
}

fn persist_project_config(project_path: &Path, input: &SettingsInput) -> Result<()> {
    let path = project_path.join(".opend").join("config.yaml");
    let mut value = if path.exists() {
        let text = fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        serde_yaml::from_str::<Value>(&text)
            .with_context(|| format!("failed to parse {}", path.display()))?
    } else {
        Value::Object(Default::default())
    };
    let mut updated = false;
    if let Some(permission_mode) = input.permission_mode {
        set_nested_value(&mut value, "permissions.mode", json!(permission_mode));
        updated = true;
    }
    if let Some(authorization_level) = input.authorization_level {
        set_nested_value(
            &mut value,
            "permissions.authorization_level",
            json!(authorization_level),
        );
        updated = true;
    }
    if !updated {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let text = serde_yaml::to_string(&value)?;
    fs::write(&path, text).with_context(|| format!("failed to write {}", path.display()))?;
    Ok(())
}

fn save_last_error_file(project_path: &Path, config: &AppConfig, error: &str) -> Result<()> {
    let path = project_path.join(".opend").join("last-error.json");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let redacted = redact_text(error);
    let paths = ConfigLoader::paths(Some(project_path))?;
    // Project config is disabled 鈥?only pass global config path.
    let diagnostic = explain_error_text(&redacted, None, Some(paths.global.display().to_string()));
    fs::write(
        &path,
        serde_json::to_string_pretty(&json!({
            "error": redacted,
            "diagnostic": diagnostic,
            "model": config.model.resolved().default,
        }))?,
    )?;
    Ok(())
}

fn safe_project_path(root: &Path, path: &str) -> Result<PathBuf> {
    let candidate = if Path::new(path).is_absolute() {
        PathBuf::from(path)
    } else {
        root.join(path)
    };
    let resolved = if candidate.exists() {
        candidate.canonicalize()?
    } else {
        let parent = candidate
            .parent()
            .context("path has no parent")?
            .canonicalize()?;
        parent.join(candidate.file_name().context("path has no file name")?)
    };
    if !resolved.starts_with(root) {
        anyhow::bail!("path escapes project root: {}", resolved.display());
    }
    Ok(resolved)
}

fn to_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::{
        Action, ErrorCode, PermissionRuleAction, PermissionRuleEffect, RunStartedPayload,
    };
    use std::collections::BTreeMap;
    use tempfile::tempdir;

    #[test]
    fn safe_project_path_blocks_escape() {
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();

        let blocked = safe_project_path(&root, "../outside.txt");

        assert!(blocked.is_err());
    }

    #[test]
    fn desktop_error_envelope_classifies_ipc_errors() {
        let envelope = to_error_envelope("path escapes project root: C:\\outside.txt");
        let timeout = to_error_envelope("agent run timed out after 300 seconds");

        assert_eq!(envelope.code, ErrorCode::InvalidInput);
        assert!(envelope.message.contains("path escapes project root"));
        assert_eq!(timeout.code, ErrorCode::Runtime);
    }

    #[tokio::test]
    async fn save_file_uses_tool_chain_and_emits_file_change() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        config.permissions.mode = PermissionMode::Auto;
        let session_store = ConfiguredSessionStore::json(&config.session.save_dir).unwrap();
        let session = session_store
            .create_session(CreateSession {
                project_path: project.path().display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let state = DesktopState {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project.path().canonicalize().unwrap()),
                session_store: Mutex::new(session_store),
                current_session: Mutex::new(Some(session.id.clone())),
                current_cancel: Mutex::new(None),
                permissions: Arc::new(DesktopPermissionEngine::new(
                    PermissionMode::Auto,
                    AuthorizationLevel::Auto,
                    Vec::new(),
                    Vec::new(),
                )),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };

        state
            .save_file("nested/a.txt", "hello\n", None)
            .await
            .unwrap();

        assert_eq!(
            std::fs::read_to_string(project.path().join("nested").join("a.txt")).unwrap(),
            "hello\n"
        );
        assert_eq!(
            state
                .inner
                .session_store
                .lock()
                .unwrap()
                .list_checkpoints(&session.id)
                .unwrap()
                .len(),
            2
        );

        let event_log = std::fs::read_to_string(
            PathBuf::from(&state.inner.config.lock().unwrap().session.save_dir)
                .join("events")
                .join(format!("{}.jsonl", session.id.as_str())),
        )
        .unwrap();
        assert!(event_log.contains("\"type\":\"checkpoint_created\""));
        assert!(event_log.contains("\"type\":\"file_change\""));
        assert!(event_log.contains("\"before_hash\""));
        assert!(event_log.contains("\"after_hash\""));
    }

    #[tokio::test]
    async fn save_file_blocks_ignored_paths() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let session_store = ConfiguredSessionStore::json(&config.session.save_dir).unwrap();
        let session = session_store
            .create_session(CreateSession {
                project_path: project.path().display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let state = DesktopState {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project.path().canonicalize().unwrap()),
                session_store: Mutex::new(session_store),
                current_session: Mutex::new(Some(session.id)),
                current_cancel: Mutex::new(None),
                permissions: Arc::new(DesktopPermissionEngine::new(
                    PermissionMode::Auto,
                    AuthorizationLevel::Auto,
                    Vec::new(),
                    Vec::new(),
                )),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };

        let result = state.save_file(".env", "secret", None).await;

        assert!(result.is_err());
        assert!(!project.path().join(".env").exists());
    }

    #[tokio::test]
    async fn save_file_rejects_hash_mismatch_before_write() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        fs::write(project.path().join("a.txt"), "current").unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        config.permissions.mode = PermissionMode::Auto;
        let session_store = ConfiguredSessionStore::json(&config.session.save_dir).unwrap();
        let session = session_store
            .create_session(CreateSession {
                project_path: project.path().display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let state = DesktopState {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project.path().canonicalize().unwrap()),
                session_store: Mutex::new(session_store),
                current_session: Mutex::new(Some(session.id)),
                current_cancel: Mutex::new(None),
                permissions: Arc::new(DesktopPermissionEngine::new(
                    PermissionMode::Auto,
                    AuthorizationLevel::Auto,
                    Vec::new(),
                    Vec::new(),
                )),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };

        let result = state
            .save_file("a.txt", "updated", Some("definitely-not-the-current-hash"))
            .await;

        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("hash mismatch"));
        assert_eq!(
            std::fs::read_to_string(project.path().join("a.txt")).unwrap(),
            "current"
        );
        assert_eq!(
            to_error_envelope("hash mismatch while saving a.txt").code,
            ErrorCode::InvalidInput
        );
    }

    #[tokio::test]
    async fn send_message_rejects_second_active_run() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let session_store = ConfiguredSessionStore::json(&config.session.save_dir).unwrap();
        let session = session_store
            .create_session(CreateSession {
                project_path: project.path().display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let state = DesktopState {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project.path().canonicalize().unwrap()),
                session_store: Mutex::new(session_store),
                current_session: Mutex::new(Some(session.id)),
                current_cancel: Mutex::new(Some(CancellationToken::new())),
                permissions: Arc::new(DesktopPermissionEngine::new(
                    PermissionMode::Auto,
                    AuthorizationLevel::Auto,
                    Vec::new(),
                    Vec::new(),
                )),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };

        let result = state
            .send_message(SendMessageInput {
                message: "second run".to_owned(),
                attachments: Vec::new(),
            })
            .await;

        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("session already has an active run"));
    }

    #[test]
    fn completed_old_run_does_not_clear_new_active_cancel() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let config = AppConfig::default();
        let old_cancel = CancellationToken::new();
        let next_cancel = CancellationToken::new();
        let inner = DesktopStateInner {
            config: Mutex::new(config),
            project_path: Mutex::new(project.path().canonicalize().unwrap()),
            session_store: Mutex::new(ConfiguredSessionStore::json(sessions.path()).unwrap()),
            current_session: Mutex::new(None),
            current_cancel: Mutex::new(Some(next_cancel)),
            permissions: Arc::new(DesktopPermissionEngine::new(
                PermissionMode::Auto,
                AuthorizationLevel::Auto,
                Vec::new(),
                Vec::new(),
            )),
            events: Arc::new(DesktopEventTransport::default()),
            runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
        };

        clear_completed_run_cancel(&inner, &old_cancel);

        let current_cancel = inner.current_cancel.lock().unwrap();
        let current_cancel = current_cancel
            .as_ref()
            .expect("new active run cancellation token should remain");
        assert!(!current_cancel.is_cancelled());
    }

    #[tokio::test]
    async fn runtime_error_fallback_persists_terminal_error_event() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let store = ConfiguredSessionStore::json(sessions.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: project.path().display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        publish_runtime_error_fallback(
            &store,
            &DesktopEventTransport::default(),
            session.id.clone(),
            CoreError::Model("provider unavailable".to_owned()),
        )
        .await
        .unwrap();

        let events = store
            .session_events(SessionEventQuery {
                session_id: session.id,
                tail: None,
            })
            .unwrap()
            .events;
        let event = events.last().expect("fallback event");
        assert!(matches!(event.payload, EventPayload::Error(_)));
        if let EventPayload::Error(payload) = &event.payload {
            assert_eq!(
                payload.envelope.as_ref().map(|envelope| envelope.code),
                Some(ErrorCode::Model)
            );
            assert!(payload.error.contains("provider unavailable"));
        }
    }

    #[tokio::test]
    async fn runtime_error_fallback_skips_existing_terminal_event() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let store = ConfiguredSessionStore::json(sessions.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: project.path().display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let run_id = RunId::new();
        store
            .append_event(RuntimeEvent::new(
                run_id.clone(),
                session.id.clone(),
                1,
                EventPayload::RunStarted(RunStartedPayload {
                    input: None,
                    attachments: Vec::new(),
                }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                run_id,
                session.id.clone(),
                2,
                EventPayload::Error(ErrorPayload {
                    error: "existing error".to_owned(),
                    envelope: Some(ErrorEnvelope::new(
                        ErrorCode::Runtime,
                        "existing error".to_owned(),
                    )),
                }),
            ))
            .await
            .unwrap();

        publish_runtime_error_fallback(
            &store,
            &DesktopEventTransport::default(),
            session.id.clone(),
            CoreError::Runtime("duplicate fallback".to_owned()),
        )
        .await
        .unwrap();

        let events = store
            .session_events(SessionEventQuery {
                session_id: session.id,
                tail: None,
            })
            .unwrap()
            .events;
        assert_eq!(events.len(), 2);
        assert!(matches!(
            &events.last().unwrap().payload,
            EventPayload::Error(payload) if payload.error == "existing error"
        ));
    }

    #[tokio::test]
    async fn latest_run_state_detects_terminal_event() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let store = ConfiguredSessionStore::json(sessions.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: project.path().display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let run_id = RunId::new();
        store
            .append_event(RuntimeEvent::new(
                run_id.clone(),
                session.id.clone(),
                1,
                EventPayload::RunStarted(opend_protocol::RunStartedPayload {
                    input: None,
                    attachments: Vec::new(),
                }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                run_id.clone(),
                session.id.clone(),
                2,
                EventPayload::Done(opend_protocol::DonePayload {
                    message: None,
                    usage: None,
                    finish_reason: Some("stop".to_owned()),
                }),
            ))
            .await
            .unwrap();

        let (state_run_id, terminal_event) =
            latest_run_state(&store, &session.id).unwrap().unwrap();

        assert_eq!(state_run_id, run_id);
        assert_eq!(terminal_event, Some(RuntimeEventType::Done));
    }

    #[tokio::test]
    async fn open_project_rebuilds_session_store_from_project_config() {
        let project_one = tempdir().unwrap();
        let project_two = tempdir().unwrap();
        let sessions_one = tempdir().unwrap();
        let sessions_two = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        fs::create_dir_all(project_two.path().join(".opend")).unwrap();
        fs::write(
            project_two.path().join(".opend").join("config.yaml"),
            format!(
                "session:\n  save_dir: \"{}\"\n",
                sessions_two
                    .path()
                    .display()
                    .to_string()
                    .replace('\\', "\\\\")
            ),
        )
        .unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions_one.path().display().to_string();
        let state = DesktopState {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project_one.path().canonicalize().unwrap()),
                session_store: Mutex::new(
                    ConfiguredSessionStore::json(sessions_one.path()).unwrap(),
                ),
                current_session: Mutex::new(None),
                current_cancel: Mutex::new(None),
                permissions: Arc::new(DesktopPermissionEngine::new(
                    PermissionMode::Auto,
                    AuthorizationLevel::Auto,
                    Vec::new(),
                    Vec::new(),
                )),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };

        state
            .open_project(project_two.path().display().to_string())
            .unwrap();
        state.new_session().await.unwrap();

        assert!(sessions_two.path().join("index.json").exists());
        assert!(!sessions_one.path().join("index.json").exists());
    }

    #[tokio::test]
    async fn update_settings_persists_permission_mode() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        fs::create_dir_all(project.path().join(".opend")).unwrap();
        fs::write(
            project.path().join(".opend").join("config.yaml"),
            r#"
model:
  default: gpt-original
context:
  max_tokens: 1234
permissions:
  mode: ask
"#,
        )
        .unwrap();
        let mut config = AppConfig::default();
        config.model.active_model = Some("gpt-original".to_owned());
        config.session.save_dir = sessions.path().display().to_string();
        let state = DesktopState {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project.path().canonicalize().unwrap()),
                session_store: Mutex::new(ConfiguredSessionStore::json(sessions.path()).unwrap()),
                current_session: Mutex::new(None),
                current_cancel: Mutex::new(None),
                permissions: Arc::new(DesktopPermissionEngine::new(
                    PermissionMode::Ask,
                    AuthorizationLevel::Auto,
                    Vec::new(),
                    Vec::new(),
                )),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };

        let snapshot = state
            .update_settings(SettingsInput {
                permission_mode: Some(PermissionMode::Auto),
                authorization_level: None,
            })
            .unwrap();
        let persisted = serde_yaml::from_str::<serde_json::Value>(
            &fs::read_to_string(project.path().join(".opend").join("config.yaml")).unwrap(),
        )
        .unwrap();

        assert_eq!(snapshot.model, "gpt-original");
        assert_eq!(snapshot.permission_mode, PermissionMode::Auto);
        assert_eq!(persisted["model"]["default"], "gpt-original");
        assert_eq!(persisted["permissions"]["mode"], "auto");
        assert_eq!(persisted["context"]["max_tokens"], 1234);
    }

    #[tokio::test]
    async fn save_provider_settings_persists_project_scope_and_redacts_snapshot_secret() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        fs::create_dir_all(project.path().join(".opend")).unwrap();
        fs::write(
            project.path().join(".opend").join("config.yaml"),
            r#"
model:
  active_provider: default
  active_model: gpt-original
  providers:
    default:
      kind: openai-compatible
      models:
        gpt-original:
          temperature: 0.0
          max_tokens: 4096
context:
  max_tokens: 1234
"#,
        )
        .unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let state = DesktopState {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project.path().canonicalize().unwrap()),
                session_store: Mutex::new(ConfiguredSessionStore::json(sessions.path()).unwrap()),
                current_session: Mutex::new(None),
                current_cancel: Mutex::new(None),
                permissions: Arc::new(DesktopPermissionEngine::new(
                    PermissionMode::Ask,
                    AuthorizationLevel::Auto,
                    Vec::new(),
                    Vec::new(),
                )),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };

        let snapshot = state
            .save_provider_settings(ProviderSettingsInput {
                scope: ModelSettingsScope::Project,
                active_provider: Some("relay".to_owned()),
                active_model: Some("gpt-profile".to_owned()),
                context: Some(ContextSettingsInput {
                    max_file_size: Some(2_000_000),
                }),
                providers: vec![
                    ProviderInput {
                        name: "default".to_owned(),
                        kind: ModelProviderKind::CustomHttp,
                        credential_provider: Some("relay".to_owned()),
                        api_base: Some("https://relay.example/v1".to_owned()),
                        api_key: Some(Some("sk-secret123456789".to_owned())),
                        compatibility: ProviderCompatibilityConfig::default(),
                        http: Some(HttpModelTemplate {
                            method: "POST".to_owned(),
                            url: "{{api_base}}/generate".to_owned(),
                            headers: BTreeMap::new(),
                            body: json!({"model": "{{model}}", "messages": "{{messages}}"}),
                            response: opend_config::HttpModelResponseMapping {
                                text: Some("choices.0.text".to_owned()),
                                ..Default::default()
                            },
                        }),
                        models: vec![ModelVariantInput {
                            name: "gpt-updated".to_owned(),
                            temperature: Some(0.2),
                            max_tokens: Some(8192),
                            compatibility: ProviderCompatibilityConfig::default(),
                        }],
                    },
                    ProviderInput {
                        name: "relay".to_owned(),
                        kind: ModelProviderKind::CustomHttp,
                        credential_provider: Some("relay-profile".to_owned()),
                        api_base: Some("https://profile.example/v1".to_owned()),
                        api_key: Some(None),
                        compatibility: ProviderCompatibilityConfig::default(),
                        http: None,
                        models: vec![ModelVariantInput {
                            name: "gpt-profile".to_owned(),
                            temperature: Some(0.1),
                            max_tokens: Some(4096),
                            compatibility: ProviderCompatibilityConfig::default(),
                        }],
                    },
                ],
            })
            .await
            .unwrap();
        let persisted = serde_yaml::from_str::<Value>(
            &fs::read_to_string(project.path().join(".opend").join("config.yaml")).unwrap(),
        )
        .unwrap();
        let settings = state
            .provider_settings(ModelSettingsScope::Project)
            .unwrap();

        assert_eq!(snapshot.model, "gpt-profile");
        assert_eq!(
            persisted["model"]["providers"]["default"]["kind"],
            "custom-http"
        );
        assert_eq!(
            persisted["model"]["providers"]["default"]["api_key"],
            "sk-secret123456789"
        );
        assert_eq!(
            persisted["model"]["providers"]["relay"]["models"]["gpt-profile"]["temperature"],
            0.1
        );
        assert!(persisted["context"]["max_tokens"].as_i64().is_some());
        assert_eq!(persisted["context"]["max_file_size"], 2_000_000);
        assert_eq!(settings.context.max_file_size, 2_000_000);
        assert!(persisted["model"]["providers"]["default"]
            .get("compatibility")
            .is_none());
        assert!(settings
            .providers
            .iter()
            .any(|p| p.name == "default" && p.api_key_present));
    }

    #[tokio::test]
    async fn save_provider_settings_drops_missing_active_provider_and_null_fields() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        fs::create_dir_all(project.path().join(".opend")).unwrap();
        fs::write(
            project.path().join(".opend").join("config.yaml"),
            r#"
model:
  active_provider: default
  active_model: gpt-original
  providers:
    default:
      kind: openai-compatible
      models:
        gpt-original:
          temperature: 0.0
          max_tokens: 4096
"#,
        )
        .unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let state = DesktopState {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project.path().canonicalize().unwrap()),
                session_store: Mutex::new(ConfiguredSessionStore::json(sessions.path()).unwrap()),
                current_session: Mutex::new(None),
                current_cancel: Mutex::new(None),
                permissions: Arc::new(DesktopPermissionEngine::new(
                    PermissionMode::Ask,
                    AuthorizationLevel::Auto,
                    Vec::new(),
                    Vec::new(),
                )),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };

        let snapshot = state
            .save_provider_settings(ProviderSettingsInput {
                scope: ModelSettingsScope::Project,
                active_provider: Some("missing".to_owned()),
                active_model: Some("gpt-updated".to_owned()),
                context: None,
                providers: vec![ProviderInput {
                    name: "relay".to_owned(),
                    kind: ModelProviderKind::OpenAiCompatible,
                    credential_provider: Some(String::new()),
                    api_base: Some(String::new()),
                    api_key: Some(None),
                    compatibility: ProviderCompatibilityConfig::default(),
                    http: None,
                    models: vec![ModelVariantInput {
                        name: "gpt-relay".to_owned(),
                        temperature: None,
                        max_tokens: None,
                        compatibility: ProviderCompatibilityConfig::default(),
                    }],
                }],
            })
            .await
            .unwrap();
        let persisted = serde_yaml::from_str::<Value>(
            &fs::read_to_string(project.path().join(".opend").join("config.yaml")).unwrap(),
        )
        .unwrap();

        assert_eq!(snapshot.model, "gpt-updated");
        assert!(persisted["model"].get("active_provider").is_none());
        assert!(persisted["model"]["providers"]["relay"]
            .get("credential_provider")
            .is_none());
        assert!(persisted["model"]["providers"]["relay"]
            .get("api_base")
            .is_none());
        assert!(persisted["model"]["providers"]["relay"]
            .get("api_key")
            .is_none());
        assert!(persisted["model"]["providers"]["relay"]
            .get("compatibility")
            .is_none());
    }

    #[tokio::test]
    async fn list_project_sessions_reads_target_without_switching_current_project() {
        let project_one = tempdir().unwrap();
        let project_two = tempdir().unwrap();
        let sessions_one = tempdir().unwrap();
        let sessions_two = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        fs::create_dir_all(project_two.path().join(".opend")).unwrap();
        fs::write(
            project_two.path().join(".opend").join("config.yaml"),
            format!(
                "session:\n  save_dir: \"{}\"\n",
                sessions_two
                    .path()
                    .display()
                    .to_string()
                    .replace('\\', "\\\\")
            ),
        )
        .unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions_one.path().display().to_string();
        let state = DesktopState {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project_one.path().canonicalize().unwrap()),
                session_store: Mutex::new(
                    ConfiguredSessionStore::json(sessions_one.path()).unwrap(),
                ),
                current_session: Mutex::new(Some(SessionId::from("current-one"))),
                current_cancel: Mutex::new(None),
                permissions: Arc::new(DesktopPermissionEngine::new(
                    PermissionMode::Auto,
                    AuthorizationLevel::Auto,
                    Vec::new(),
                    Vec::new(),
                )),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };
        let target_store = ConfiguredSessionStore::json(sessions_two.path()).unwrap();
        let target_session = target_store
            .create_session(CreateSession {
                project_path: project_two
                    .path()
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();

        let listed = state
            .list_project_sessions(project_two.path().display().to_string())
            .await
            .unwrap();

        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, target_session.id.as_str());
        assert_eq!(
            state.inner.project_path.lock().unwrap().as_path(),
            project_one.path().canonicalize().unwrap().as_path()
        );
        assert_eq!(
            state
                .inner
                .current_session
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .as_str(),
            "current-one"
        );
    }

    #[tokio::test]
    async fn list_project_sessions_rejects_non_directory_path() {
        let project = tempdir().unwrap();
        let file = project.path().join("README.md");
        fs::write(&file, "test").unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let state = DesktopState {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project.path().canonicalize().unwrap()),
                session_store: Mutex::new(ConfiguredSessionStore::json(sessions.path()).unwrap()),
                current_session: Mutex::new(None),
                current_cancel: Mutex::new(None),
                permissions: Arc::new(DesktopPermissionEngine::new(
                    PermissionMode::Auto,
                    AuthorizationLevel::Auto,
                    Vec::new(),
                    Vec::new(),
                )),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };

        let error = state
            .list_project_sessions(file.display().to_string())
            .await
            .unwrap_err()
            .to_string();

        assert!(error.contains("project path is not a directory"));
    }

    #[test]
    fn permission_response_uses_action_key_for_allow_session() {
        let engine = DesktopPermissionEngine::new(
            PermissionMode::Ask,
            AuthorizationLevel::Auto,
            Vec::new(),
            Vec::new(),
        );
        let request = PermissionRequest {
            id: RequestId::from("request-1"),
            action: Action::Write {
                path: "src/main.rs".to_owned(),
            },
            mode: PermissionMode::Ask,
            risk: PermissionRisk::Write,
            dangerous: false,
            reason: None,
            context: json!({"permission_key": "Write:write src/main.rs"}),
        };
        engine
            .session_allow
            .lock()
            .unwrap()
            .insert(permission_key(&request));

        assert!(engine
            .session_allow
            .lock()
            .unwrap()
            .contains("Write:write src/main.rs"));
        assert!(!engine.session_allow.lock().unwrap().contains("write_file"));
    }

    #[tokio::test]
    async fn session_allow_response_sets_session_scope_for_followup_requests() {
        let engine = Arc::new(DesktopPermissionEngine::new(
            PermissionMode::Ask,
            AuthorizationLevel::Auto,
            Vec::new(),
            Vec::new(),
        ));
        let request = PermissionRequest {
            id: RequestId::from("request-2"),
            action: Action::Write {
                path: "src/main.rs".to_owned(),
            },
            mode: PermissionMode::Ask,
            risk: PermissionRisk::Write,
            dangerous: false,
            reason: None,
            context: json!({"permission_key": "Write:write src/main.rs"}),
        };

        let pending = {
            let engine = engine.clone();
            let request = request.clone();
            tokio::spawn(async move { engine.check(request).await })
        };
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        engine
            .respond(request.id.as_str(), true, true)
            .expect("permission response should succeed");

        let resolution = pending.await.unwrap();
        assert_eq!(resolution.decision, PermissionDecision::Allow);
        assert_eq!(resolution.scope, PermissionRuleScope::Session);
        assert!(engine.pending.lock().unwrap().is_empty());

        let follow_up = engine.check(request).await;
        assert_eq!(follow_up.decision, PermissionDecision::Allow);
        assert_eq!(follow_up.scope, PermissionRuleScope::Session);
    }

    #[tokio::test]
    async fn early_permission_allow_response_is_consumed_when_check_starts() {
        let engine = DesktopPermissionEngine::new(
            PermissionMode::Ask,
            AuthorizationLevel::Auto,
            Vec::new(),
            Vec::new(),
        );
        let request = permission_test_request("request-early-allow", "src/lib.rs");

        engine
            .respond(request.id.as_str(), true, false)
            .expect("permission response should be queued");

        let resolution =
            tokio::time::timeout(std::time::Duration::from_millis(100), engine.check(request))
                .await
                .expect("queued response should resolve immediately");

        assert_eq!(resolution.decision, PermissionDecision::Allow);
        assert_eq!(resolution.scope, PermissionRuleScope::Once);
        assert!(engine.pending.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn early_permission_session_allow_response_updates_session_allow_list() {
        let engine = DesktopPermissionEngine::new(
            PermissionMode::Ask,
            AuthorizationLevel::Auto,
            Vec::new(),
            Vec::new(),
        );
        let request = permission_test_request("request-early-session", "src/lib.rs");

        engine
            .respond(request.id.as_str(), true, true)
            .expect("permission response should be queued");

        let resolution = engine.check(request.clone()).await;
        assert_eq!(resolution.decision, PermissionDecision::Allow);
        assert_eq!(resolution.scope, PermissionRuleScope::Session);
        assert!(engine.pending.lock().unwrap().is_empty());
        assert!(engine
            .session_allow
            .lock()
            .unwrap()
            .contains("Write:write src/lib.rs"));

        let follow_up = permission_test_request("request-early-session-follow-up", "src/lib.rs");
        let follow_up_resolution = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            engine.check(follow_up),
        )
        .await
        .expect("session allowance should bypass a second prompt");

        assert_eq!(follow_up_resolution.decision, PermissionDecision::Allow);
        assert_eq!(follow_up_resolution.scope, PermissionRuleScope::Session);
        assert!(engine.pending.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn early_permission_deny_response_is_consumed_when_check_starts() {
        let engine = DesktopPermissionEngine::new(
            PermissionMode::Ask,
            AuthorizationLevel::Auto,
            Vec::new(),
            Vec::new(),
        );
        let request = permission_test_request("request-early-deny", "src/lib.rs");

        engine
            .respond(request.id.as_str(), false, false)
            .expect("permission response should be queued");

        let resolution = engine.check(request).await;
        assert_eq!(resolution.decision, PermissionDecision::Deny);
        assert_eq!(resolution.scope, PermissionRuleScope::Once);
        assert!(engine.pending.lock().unwrap().is_empty());
    }

    #[test]
    fn deny_all_pending_clears_queued_permission_responses() {
        let engine = DesktopPermissionEngine::new(
            PermissionMode::Ask,
            AuthorizationLevel::Auto,
            Vec::new(),
            Vec::new(),
        );

        engine
            .respond("request-clear", true, true)
            .expect("permission response should be queued");
        assert!(!engine.early_responses.lock().unwrap().is_empty());

        engine.deny_all_pending();

        assert!(engine.early_responses.lock().unwrap().is_empty());
    }

    /// Mode controls what is auto-approved, never what is auto-denied.
    /// Dangerous requests in Auto mode and write requests in Plan mode
    /// must block until the user responds — they must not be silently denied.
    #[tokio::test]
    async fn desktop_permission_modes_respect_risk() {
        // Plan mode: reads are auto-approved without prompting.
        let engine = DesktopPermissionEngine::new(
            PermissionMode::Plan,
            AuthorizationLevel::Auto,
            Vec::new(),
            Vec::new(),
        );
        let read = PermissionRequest {
            id: RequestId::from("request-read"),
            action: Action::Read {
                target: "README.md".to_owned(),
            },
            mode: PermissionMode::Ask,
            risk: PermissionRisk::Read,
            dangerous: false,
            reason: None,
            context: serde_json::Value::Null,
        };
        let mut write = read.clone();
        write.id = RequestId::from("request-write");
        write.action = Action::Write {
            path: "README.md".to_owned(),
        };
        write.risk = PermissionRisk::Write;

        assert_eq!(engine.check(read).await.decision, PermissionDecision::Allow);

        // Plan+write: requires user input; pre-register a deny response so
        // check() resolves via early_response without blocking the test.
        engine
            .respond(write.id.as_str(), false, false)
            .expect("queuing early deny response must succeed");
        let write_resolution =
            tokio::time::timeout(std::time::Duration::from_millis(100), engine.check(write))
                .await
                .expect("early response must resolve plan-mode write immediately");
        assert_eq!(write_resolution.decision, PermissionDecision::Deny);

        // Auto mode: non-dangerous operations are auto-approved.
        engine.set_policy(PermissionMode::Auto, Vec::new(), Vec::new());
        let safe = PermissionRequest {
            id: RequestId::from("request-safe"),
            action: Action::Read {
                target: "README.md".to_owned(),
            },
            mode: PermissionMode::Ask,
            risk: PermissionRisk::Read,
            dangerous: false,
            reason: None,
            context: serde_json::Value::Null,
        };
        let dangerous = PermissionRequest {
            id: RequestId::from("request-danger"),
            action: Action::Shell {
                command: "rm -rf target".to_owned(),
            },
            mode: PermissionMode::Ask,
            risk: PermissionRisk::Dangerous,
            dangerous: true,
            reason: Some("shell execution".to_owned()),
            context: serde_json::Value::Null,
        };

        assert_eq!(engine.check(safe).await.decision, PermissionDecision::Allow);

        // Auto+dangerous: requires user input; pre-register an allow response.
        engine
            .respond(dangerous.id.as_str(), true, false)
            .expect("queuing early allow response must succeed");
        let danger_resolution = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            engine.check(dangerous),
        )
        .await
        .expect("early response must resolve auto-mode dangerous request immediately");
        assert_eq!(danger_resolution.decision, PermissionDecision::Allow);
    }

    #[tokio::test]
    async fn desktop_permission_rule_resolution_records_metadata() {
        let engine = DesktopPermissionEngine::new(
            PermissionMode::Ask,
            AuthorizationLevel::Auto,
            Vec::new(),
            vec![PermissionRule {
                id: "allow-read".to_owned(),
                effect: PermissionRuleEffect::Allow,
                scope: PermissionRuleScope::Global,
                expires_at: None,
                tool: None,
                action: Some(PermissionRuleAction::Read),
                path_pattern: None,
                command_pattern: None,
                risk_max: None,
            }],
        );
        let request = PermissionRequest {
            id: RequestId::from("request-read"),
            action: Action::Read {
                target: "README.md".to_owned(),
            },
            mode: PermissionMode::Ask,
            risk: PermissionRisk::Read,
            dangerous: false,
            reason: None,
            context: serde_json::Value::Null,
        };

        let resolution = engine.check(request).await;

        assert_eq!(resolution.decision, PermissionDecision::Allow);
        assert_eq!(resolution.scope, PermissionRuleScope::Global);
        assert_eq!(resolution.matched_rule.as_deref(), Some("allow-read"));
    }

    #[tokio::test]
    async fn ask_mode_auto_allows_configured_read_tools_without_pending_prompt() {
        let engine = DesktopPermissionEngine::new(
            PermissionMode::Ask,
            AuthorizationLevel::Auto,
            vec!["read_file".to_owned(), "list_directory".to_owned()],
            Vec::new(),
        );
        let request = PermissionRequest {
            id: RequestId::from("request-read"),
            action: Action::Read {
                target: "pom.xml".to_owned(),
            },
            mode: PermissionMode::Ask,
            risk: PermissionRisk::Read,
            dangerous: false,
            reason: None,
            context: json!({
                "tool_name": "read_file",
                "permission_key": "Read:read pom.xml"
            }),
        };

        let resolution =
            tokio::time::timeout(std::time::Duration::from_millis(100), engine.check(request))
                .await
                .expect("configured read tool should not block for UI permission");

        assert_eq!(resolution.decision, PermissionDecision::Allow);
        assert!(engine.pending.lock().unwrap().is_empty());
    }

    fn permission_test_request(id: &'static str, path: &'static str) -> PermissionRequest {
        PermissionRequest {
            id: RequestId::from(id),
            action: Action::Write {
                path: path.to_owned(),
            },
            mode: PermissionMode::Ask,
            risk: PermissionRisk::Write,
            dangerous: false,
            reason: None,
            context: json!({
                "permission_key": format!("Write:write {path}"),
                "tool_name": "write_file",
            }),
        }
    }

    #[test]
    fn runtime_paths_use_dedicated_log_and_crash_dirs() {
        let dir = tempdir().unwrap();
        let paths = DesktopRuntimePaths::from_base(dir.path());

        assert_eq!(paths.logs_dir, dir.path().join("logs"));
        assert_eq!(paths.crash_dir, dir.path().join("crashes"));
        paths.ensure().unwrap();
        assert!(paths.logs_dir.is_dir());
        assert!(paths.crash_dir.is_dir());
    }

    #[test]
    fn writes_app_and_crash_logs() {
        let dir = tempdir().unwrap();
        let paths = DesktopRuntimePaths::from_base(dir.path());

        append_app_log(&paths, "started").unwrap();
        let crash = write_crash_report_text(&paths, "boom", "test:1:1").unwrap();

        let app_log = std::fs::read_to_string(paths.logs_dir.join("opend-desktop.log")).unwrap();
        let crash_log = std::fs::read_to_string(crash).unwrap();
        assert!(app_log.contains("started"));
        assert!(crash_log.contains("panic=boom"));
        assert!(crash_log.contains("identifier=dev.opend.desktop"));
    }

    #[test]
    fn collect_logs_labels_runtime_log_kinds() {
        let dir = tempdir().unwrap();
        let paths = DesktopRuntimePaths::from_base(dir.path());
        append_app_log(&paths, "started").unwrap();
        let _ = write_crash_report_text(&paths, "boom", "test:1:1").unwrap();

        let mut logs = Vec::new();
        collect_logs(&mut logs, "app", &paths.logs_dir).unwrap();
        collect_logs(&mut logs, "crash", &paths.crash_dir).unwrap();

        assert!(logs
            .iter()
            .any(|entry| entry.kind == "app" && entry.name == "opend-desktop.log"));
        assert!(logs.iter().any(|entry| entry.kind == "crash"));
    }
}
