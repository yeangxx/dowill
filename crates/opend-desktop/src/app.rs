//! Tauri backend bridge for the OpenD desktop app.

use anyhow::{Context, Result};
use opend_app::{
    action_summary, build_model_provider as build_shared_model_provider, cost_ledger,
    credential_source as shared_credential_source, desktop_error_envelope as to_error_envelope,
    parse_config_cli_value, resolve_project_root_with_env, set_nested_value, tool_runtime_config,
    CredentialScopeMode, PROJECT_ROOT_ENV,
};
use opend_config::{
    diagnose_model_config, explain_error_text, AppConfig, ConfigLoader, ErrorDiagnostic,
    ModelDiagnosticReport,
};
use opend_core::{
    AgentRuntime, CoreError, CoreResult, EventTransport, PermissionEngine, RunAgentRequest,
    RuntimeConfig, SessionStore, ToolRegistry,
};
use opend_credentials::{redact_json, redact_text};
use opend_model::OpenAICompatibleProvider;
use opend_protocol::{
    path_risk_reason, Action, CheckpointCreatedPayload, CheckpointId, CreateSession, ErrorCode,
    ErrorEnvelope, ErrorPayload, EventPayload, FileChangePayload, MessageRole, PermissionDecision,
    PermissionMode, PermissionRequest, PermissionResolvedPayload, PermissionRisk, RequestId, RunId,
    RuntimeEvent, SessionId, SessionQuery, TaskPlan, TaskPlanStatus, TaskPlanStep,
};
use opend_session::{CheckpointTrigger, LocalSessionStore, SessionEventQuery, SessionHistoryQuery};
use opend_tools::{BuiltInToolRegistry, ProjectToolRegistry};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    env, fs, io,
    io::Write,
    panic::PanicHookInfo,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

pub const APP_NAME: &str = "OpenD";
pub const APP_IDENTIFIER: &str = "dev.opend.desktop";
pub const APP_DESCRIPTION: &str = "Local-first coding agent runtime";

#[derive(Clone)]
pub struct DesktopState {
    inner: Arc<DesktopStateInner>,
}

struct DesktopStateInner {
    config: Mutex<AppConfig>,
    project_path: Mutex<PathBuf>,
    session_store: Mutex<LocalSessionStore>,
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
        let session_store = LocalSessionStore::new(&config.session.save_dir)?;
        let runtime_paths = DesktopRuntimePaths::new()?;
        runtime_paths.ensure()?;
        let permissions = Arc::new(DesktopPermissionEngine::new(
            config.permissions.mode,
            config.permissions.auto_allow.clone(),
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

    fn session_store(&self) -> LocalSessionStore {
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
            send_message,
            stop_generation,
            respond_permission,
            get_session_snapshot,
            get_session_history,
            list_checkpoints,
            list_files,
            read_file,
            preview_diff,
            save_file,
            revert_checkpoint,
            get_settings,
            update_settings,
            get_model_diagnostics,
            test_model_profile,
            apply_model_calibration,
            explain_error,
            get_task_plan,
            create_task_plan,
            clear_task_plan,
            list_logs,
            read_log_file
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
}

#[derive(Clone, Debug, Serialize)]
pub struct SessionMessageDto {
    pub role: String,
    pub content: String,
    pub timestamp: String,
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
    pub model: Option<String>,
    pub permission_mode: Option<PermissionMode>,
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
async fn send_message(
    input: SendMessageInput,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state.send_message(input.message).await.map_err(to_error)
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
async fn read_file(
    path: String,
    state: State<'_, DesktopState>,
) -> Result<FileContentDto, ErrorEnvelope> {
    state.read_file(&path).map_err(to_error_envelope)
}

#[tauri::command]
async fn preview_diff(
    path: String,
    content: String,
    state: State<'_, DesktopState>,
) -> Result<DiffPreviewDto, String> {
    state.preview_diff(&path, &content).await.map_err(to_error)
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
async fn get_model_diagnostics(
    state: State<'_, DesktopState>,
) -> Result<ModelDiagnosticReport, String> {
    state.model_diagnostics().await.map_err(to_error)
}

#[tauri::command]
async fn test_model_profile(
    profile: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<String, String> {
    state.test_model_profile(profile).await.map_err(to_error)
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

impl DesktopState {
    fn snapshot(&self) -> DesktopAppState {
        let config = self.inner.config.lock().unwrap().clone();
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
            model: config.model.default,
            permission_mode: config.permissions.mode,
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
        let session_store = LocalSessionStore::new(&config.session.save_dir)?;
        self.inner.permissions.set_policy(
            config.permissions.mode,
            config.permissions.auto_allow.clone(),
        );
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
        let session_store = LocalSessionStore::new(&config.session.save_dir)?;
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
        let model_name = self.inner.config.lock().unwrap().model.default.clone();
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

    fn session_snapshot(&self) -> Result<SessionSnapshotDto> {
        let Some(session_id) = self.inner.current_session.lock().unwrap().clone() else {
            return Ok(SessionSnapshotDto {
                session_id: None,
                messages: Vec::new(),
                checkpoints: Vec::new(),
                events: Vec::new(),
                plan: None,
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

    async fn send_message(&self, message: String) -> Result<()> {
        let session_id = self.ensure_session().await?;
        if self.has_active_run() {
            anyhow::bail!("session already has an active run");
        }
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let config = self.inner.config.lock().unwrap().clone();
        let model = Arc::new(build_model_provider(&project_path, &config).await?);
        let tools =
            Arc::new(ProjectToolRegistry::new(tool_runtime_config(&project_path, &config)).await?);
        let cancel = CancellationToken::new();
        *self.inner.current_cancel.lock().unwrap() = Some(cancel.clone());
        let resolved_model = config.model.resolved();

        let runtime = AgentRuntime::new(
            model,
            Arc::new(self.session_store()),
            tools,
            self.inner.permissions.clone(),
            self.inner.events.clone(),
            RuntimeConfig {
                permission_mode: config.permissions.mode,
                temperature: Some(resolved_model.temperature),
                max_tokens: Some(resolved_model.max_tokens),
                cost_ledger: cost_ledger(&config),
                ..RuntimeConfig::default()
            },
        );

        let request = RunAgentRequest {
            session_id: session_id.clone(),
            project_root: project_path.display().to_string(),
            input: message,
        };
        let session_store = self.session_store();
        let events = self.inner.events.clone();
        let inner = self.inner.clone();
        tokio::spawn(async move {
            if let Err(error) = runtime.run_agent(request, cancel).await {
                let _ = save_last_error_file(&project_path, &config, &error.to_string());
                let _ = publish_runtime_error_fallback(&session_store, &events, session_id, error)
                    .await;
            }
            let _ = inner.current_cancel.lock().unwrap().take();
        });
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
        let root = self.inner.project_path.lock().unwrap().clone();
        let config = self.inner.config.lock().unwrap().clone();
        let tools = BuiltInToolRegistry::new(tool_runtime_config(&root, &config))?;
        let result = tools
            .execute_named("show_diff", json!({"path": path, "new_text": content}))
            .await;
        if !result.success {
            anyhow::bail!(
                "{}",
                result
                    .error
                    .unwrap_or_else(|| "failed to preview diff".to_owned())
            );
        }
        Ok(DiffPreviewDto {
            path: path.to_owned(),
            diff: result.output,
        })
    }

    async fn save_file(
        &self,
        path: &str,
        content: &str,
        expected_hash: Option<&str>,
    ) -> Result<()> {
        let Some(session_id) = self.inner.current_session.lock().unwrap().clone() else {
            anyhow::bail!("cannot save without an active session");
        };
        if let Some(expected_hash) = expected_hash {
            let root = self.inner.project_path.lock().unwrap().clone();
            let path_on_disk = safe_project_path(&root, path)?;
            let current = if path_on_disk.exists() {
                fs::read_to_string(&path_on_disk)?
            } else {
                String::new()
            };
            let current_hash = sha256_hex(current.as_bytes());
            if current_hash != expected_hash {
                anyhow::bail!(
                    "hash mismatch while saving {path}: expected {expected_hash}, actual {current_hash}"
                );
            }
        }
        let run_id = RunId::new();
        let mut sequence = 1u64;
        let risk_reason = path_risk_reason("write", path);
        let dangerous = risk_reason.is_some();
        let permission_request = PermissionRequest {
            id: RequestId::new(),
            action: Action::Write {
                path: path.to_owned(),
            },
            mode: self.inner.config.lock().unwrap().permissions.mode,
            risk: if dangerous {
                PermissionRisk::Dangerous
            } else {
                PermissionRisk::Write
            },
            dangerous,
            reason: risk_reason,
            context: json!({
                "summary": format!("write {path}"),
                "permission_key": format!("Write:write {path}"),
            }),
        };
        self.emit_runtime_event(
            &run_id,
            &session_id,
            &mut sequence,
            EventPayload::PermissionRequest(permission_request.clone()),
        )
        .await?;
        let decision = self
            .inner
            .permissions
            .check(permission_request.clone())
            .await;
        self.emit_runtime_event(
            &run_id,
            &session_id,
            &mut sequence,
            EventPayload::PermissionResolved(PermissionResolvedPayload {
                request_id: permission_request.id,
                decision,
            }),
        )
        .await?;
        if decision == PermissionDecision::Deny {
            anyhow::bail!("permission denied for saving {path}");
        }

        let session_store = self.session_store();
        let session = session_store.load(&session_id)?;
        let checkpoint = session_store.create_checkpoint(
            &session,
            "pre-file-save",
            CheckpointTrigger::PreEdit,
            format!("before saving {path}"),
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

        let root = self.inner.project_path.lock().unwrap().clone();
        let config = self.inner.config.lock().unwrap().clone();
        let tools = BuiltInToolRegistry::new(tool_runtime_config(&root, &config))?;
        let result = tools
            .execute_named("write_file", json!({"path": path, "content": content}))
            .await;
        if !result.success {
            anyhow::bail!(
                "{}",
                result
                    .error
                    .unwrap_or_else(|| "failed to save file".to_owned())
            );
        }

        for change in result.file_changes {
            self.emit_runtime_event(
                &run_id,
                &session_id,
                &mut sequence,
                EventPayload::FileChange(FileChangePayload { change }),
            )
            .await?;
        }
        Ok(())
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
        let mut config = self.inner.config.lock().unwrap();
        if let Some(model) = input.model {
            config.model.default = model;
        }
        if let Some(permission_mode) = input.permission_mode {
            config.permissions.mode = permission_mode;
            self.inner
                .permissions
                .set_policy(permission_mode, config.permissions.auto_allow.clone());
        }
        drop(config);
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

    async fn test_model_profile(&self, profile: Option<String>) -> Result<String> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let mut config = self.inner.config.lock().unwrap().clone();
        if let Some(profile) = profile {
            if !config.model.profiles.contains_key(&profile) {
                anyhow::bail!("model profile not found: {profile}");
            }
            config.model.active_profile = Some(profile);
        }
        let provider = build_model_provider(&project_path, &config).await?;
        let tools =
            BuiltInToolRegistry::new(tool_runtime_config(&project_path, &config))?.list_tools();
        match provider.smoke_test(tools).await {
            Ok(()) => Ok("model.test=ok".to_owned()),
            Err(error) => {
                self.save_last_error(&error.to_string())?;
                Err(error.into())
            }
        }
    }

    async fn apply_model_calibration(&self) -> Result<ModelDiagnosticReport> {
        let report = self.model_diagnostics().await?;
        if let Some(active_profile) = report
            .calibration
            .as_ref()
            .and_then(|calibration| calibration.active_profile.clone())
        {
            let project_path = self.inner.project_path.lock().unwrap().clone();
            set_global_config_value(&project_path, "model.active_profile", &active_profile)?;
            let config = ConfigLoader::load(Some(&project_path))?;
            self.inner.permissions.set_policy(
                config.permissions.mode,
                config.permissions.auto_allow.clone(),
            );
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
    session_store: &LocalSessionStore,
    events: &DesktopEventTransport,
    session_id: SessionId,
    error: CoreError,
) -> CoreResult<()> {
    if matches!(
        error,
        CoreError::PermissionDenied(_) | CoreError::MaxIterationsExceeded(_)
    ) {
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

fn runtime_error_code(error: &CoreError) -> ErrorCode {
    match error {
        CoreError::SessionNotFound(_) => ErrorCode::Session,
        CoreError::ToolNotFound(_) => ErrorCode::Tool,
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
    auto_allow: Mutex<HashSet<String>>,
    pending: Mutex<HashMap<String, PendingPermission>>,
    session_allow: Mutex<HashSet<String>>,
}

struct PendingPermission {
    request: PermissionRequest,
    sender: oneshot::Sender<PermissionDecision>,
}

impl DesktopPermissionEngine {
    fn new(mode: PermissionMode, auto_allow: Vec<String>) -> Self {
        Self {
            mode: Mutex::new(mode),
            auto_allow: Mutex::new(auto_allow.into_iter().collect()),
            pending: Mutex::new(HashMap::new()),
            session_allow: Mutex::new(HashSet::new()),
        }
    }

    fn set_policy(&self, mode: PermissionMode, auto_allow: Vec<String>) {
        *self.mode.lock().unwrap() = mode;
        *self.auto_allow.lock().unwrap() = auto_allow.into_iter().collect();
    }

    fn respond(&self, request_id: &str, allow: bool, always_allow_session: bool) -> Result<()> {
        let Some(pending) = self.pending.lock().unwrap().remove(request_id) else {
            anyhow::bail!("permission request not found: {request_id}");
        };
        if allow && always_allow_session {
            self.session_allow
                .lock()
                .unwrap()
                .insert(permission_key(&pending.request));
        }
        let decision = if allow {
            PermissionDecision::Allow
        } else {
            PermissionDecision::Deny
        };
        let _ = pending.sender.send(decision);
        Ok(())
    }

    fn deny_all_pending(&self) {
        let pending = std::mem::take(&mut *self.pending.lock().unwrap());
        for (_, pending) in pending {
            let _ = pending.sender.send(PermissionDecision::Deny);
        }
    }
}

#[async_trait::async_trait]
impl PermissionEngine for DesktopPermissionEngine {
    async fn check(&self, mut request: PermissionRequest) -> PermissionDecision {
        let mode = *self.mode.lock().unwrap();
        request.mode = mode;
        match mode {
            PermissionMode::Auto if request.dangerous => PermissionDecision::Deny,
            PermissionMode::Auto => PermissionDecision::Allow,
            PermissionMode::Plan if request.risk == PermissionRisk::Read => {
                PermissionDecision::Allow
            }
            PermissionMode::Plan => PermissionDecision::Deny,
            PermissionMode::Ask => {
                if !request.dangerous
                    && self
                        .auto_allow
                        .lock()
                        .unwrap()
                        .contains(&tool_name(&request))
                {
                    return PermissionDecision::Allow;
                }
                let key = permission_key(&request);
                if self.session_allow.lock().unwrap().contains(&key) {
                    return PermissionDecision::Allow;
                }
                let id = request.id.as_str().to_owned();
                let (sender, receiver) = oneshot::channel();
                self.pending
                    .lock()
                    .unwrap()
                    .insert(id, PendingPermission { request, sender });
                receiver.await.unwrap_or(PermissionDecision::Deny)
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
) -> Result<OpenAICompatibleProvider> {
    build_shared_model_provider(project_path, config, CredentialScopeMode::Global, || {}).await
}

async fn credential_source(project_path: &Path, config: &AppConfig) -> String {
    shared_credential_source(project_path, config, CredentialScopeMode::Global).await
}

fn set_global_config_value(project_path: &Path, key: &str, raw_value: &str) -> Result<()> {
    let paths = ConfigLoader::paths(Some(project_path))?;
    let path = paths.global;
    let mut value = if path.exists() {
        let text = fs::read_to_string(&path)?;
        serde_yaml::from_str::<serde_json::Value>(&text)?
    } else {
        serde_json::Value::Object(Default::default())
    };
    set_nested_value(&mut value, key, parse_config_cli_value(raw_value));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, serde_yaml::to_string(&value)?)?;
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
    use opend_protocol::ErrorCode;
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

        assert_eq!(envelope.code, ErrorCode::InvalidInput);
        assert!(envelope.message.contains("path escapes project root"));
    }

    #[tokio::test]
    async fn save_file_uses_tool_chain_and_emits_file_change() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        config.permissions.mode = PermissionMode::Auto;
        let session_store = LocalSessionStore::new(&config.session.save_dir).unwrap();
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
        let session_store = LocalSessionStore::new(&config.session.save_dir).unwrap();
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
        let session_store = LocalSessionStore::new(&config.session.save_dir).unwrap();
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
        let session_store = LocalSessionStore::new(&config.session.save_dir).unwrap();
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
                    Vec::new(),
                )),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };

        let result = state.send_message("second run".to_owned()).await;

        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("session already has an active run"));
    }

    #[tokio::test]
    async fn runtime_error_fallback_persists_terminal_error_event() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let store = LocalSessionStore::new(sessions.path()).unwrap();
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
                session_store: Mutex::new(LocalSessionStore::new(sessions_one.path()).unwrap()),
                current_session: Mutex::new(None),
                current_cancel: Mutex::new(None),
                permissions: Arc::new(DesktopPermissionEngine::new(
                    PermissionMode::Auto,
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
                session_store: Mutex::new(LocalSessionStore::new(sessions_one.path()).unwrap()),
                current_session: Mutex::new(Some(SessionId::from("current-one"))),
                current_cancel: Mutex::new(None),
                permissions: Arc::new(DesktopPermissionEngine::new(
                    PermissionMode::Auto,
                    Vec::new(),
                )),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };
        let target_store = LocalSessionStore::new(sessions_two.path()).unwrap();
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
                session_store: Mutex::new(LocalSessionStore::new(sessions.path()).unwrap()),
                current_session: Mutex::new(None),
                current_cancel: Mutex::new(None),
                permissions: Arc::new(DesktopPermissionEngine::new(
                    PermissionMode::Auto,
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
        let engine = DesktopPermissionEngine::new(PermissionMode::Ask, Vec::new());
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
    async fn desktop_permission_modes_respect_risk() {
        let engine = DesktopPermissionEngine::new(PermissionMode::Plan, Vec::new());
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
        write.action = Action::Write {
            path: "README.md".to_owned(),
        };
        write.risk = PermissionRisk::Write;

        assert_eq!(engine.check(read).await, PermissionDecision::Allow);
        assert_eq!(engine.check(write).await, PermissionDecision::Deny);

        engine.set_policy(PermissionMode::Auto, Vec::new());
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
        assert_eq!(engine.check(dangerous).await, PermissionDecision::Deny);
    }

    #[tokio::test]
    async fn ask_mode_auto_allows_configured_read_tools_without_pending_prompt() {
        let engine = DesktopPermissionEngine::new(
            PermissionMode::Ask,
            vec!["read_file".to_owned(), "list_directory".to_owned()],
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

        let decision =
            tokio::time::timeout(std::time::Duration::from_millis(100), engine.check(request))
                .await
                .expect("configured read tool should not block for UI permission");

        assert_eq!(decision, PermissionDecision::Allow);
        assert!(engine.pending.lock().unwrap().is_empty());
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
