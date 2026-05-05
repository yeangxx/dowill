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
    ModelProviderKind, ModelVariant,
};
use opend_core::execution::RunControlHandle;
use opend_core::{
    permission_decision_record, AgentRuntime, CoreError, CoreResult, EventTransport,
    PermissionEngine, PermissionResolution, RunAgentRequest, RuntimeConfig, ToolRegistry,
};
use opend_credentials::{redact_json, redact_text};
use opend_model::{ModelEvent, ModelProvider, ModelRequest};
use opend_protocol::{
    path_risk_reason, Action, AuthorizationLevel, CheckpointCreatedPayload, CheckpointId,
    CreateSession, ErrorCode, ErrorEnvelope, ErrorPayload, EventPayload, ExecutionProfileKind,
    FileChangePayload, MessageAttachment, MessageRole, MutationApplyRequest, MutationApplyResult,
    MutationOperation, MutationPreview, PermissionDecision, PermissionMode, PermissionRequest,
    PermissionResolvedPayload, PermissionRisk, PermissionRule, PermissionRuleScope, RequestId,
    RunId, RuntimeEvent, RuntimeEventType, SessionId, SessionQuery, TaskPlan, TaskPlanStatus,
    TaskPlanStep,
};
use opend_session::{
    CheckpointTrigger, ConfiguredSessionStore, SessionEventDiagnostic, SessionEventLogRepair,
    SessionEventQuery, SessionHistoryQuery, StageAttachmentInput,
};
use opend_tools::{BuiltInToolRegistry, GitService, ProjectToolRegistry};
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
    current_run_id: Mutex<Option<RunId>>,
    current_control: Mutex<Option<RunControlHandle>>,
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
                current_run_id: Mutex::new(None),
                current_control: Mutex::new(None),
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
            commands::get_app_state,
            commands::open_project,
            commands::list_sessions,
            commands::list_project_sessions,
            commands::new_session,
            commands::resume_session,
            commands::delete_session,
            commands::send_message,
            commands::stop_generation,
            commands::pause_run,
            commands::resume_run,
            commands::respond_permission,
            commands::get_session_snapshot,
            commands::get_session_history,
            commands::list_checkpoints,
            commands::list_files,
            commands::search_project_files,
            commands::read_file,
            commands::preview_mutation,
            commands::apply_mutation,
            commands::preview_diff,
            commands::direct_save_file,
            commands::save_file,
            commands::revert_checkpoint,
            commands::get_settings,
            commands::update_settings,
            commands::get_provider_settings,
            commands::save_provider_settings,
            commands::test_provider_settings,
            commands::set_active_model,
            commands::get_model_diagnostics,
            commands::apply_model_calibration,
            commands::explain_error,
            commands::get_task_plan,
            commands::create_task_plan,
            commands::clear_task_plan,
            commands::list_logs,
            commands::read_log_file,
            commands::git_status,
            commands::git_diff,
            commands::git_add,
            commands::git_commit,
            commands::git_restore,
            commands::git_log,
            commands::git_log_entries,
            commands::git_show_diff,
            commands::git_commit_files,
            commands::git_show_file_diff,
            commands::generate_commit_message
        ])
        .run(tauri::generate_context!())
        .expect("failed to run OpenD desktop");
}

mod commands;
mod dto;
mod logs;
mod permissions;
mod runtime_task;
mod settings;

pub use dto::*;
use logs::*;
use permissions::*;
use runtime_task::*;
use settings::*;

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
        if let Some(control) = self.inner.current_control.lock().unwrap().take() {
            control.cancel();
        }
        self.inner.current_run_id.lock().unwrap().take();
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
        self.inner.permissions.clear_session_allow();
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
        self.inner.permissions.clear_session_allow();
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

        let run_id = RunId::new();
        let run_control = runtime.run_control_registry().register(run_id.clone());
        let execution_profile = input
            .execution_profile
            .unwrap_or(ExecutionProfileKind::Normal);

        let request = RunAgentRequest {
            run_id: Some(run_id.clone()),
            session_id: session_id.clone(),
            project_root: project_path.display().to_string(),
            input: input.message,
            attachments,
            execution_profile: Some(execution_profile),
        };
        let session_store = self.session_store();
        let events = self.inner.events.clone();
        let inner = self.inner.clone();
        *self.inner.current_cancel.lock().unwrap() = Some(cancel.clone());
        *self.inner.current_run_id.lock().unwrap() = Some(run_id.clone());
        *self.inner.current_control.lock().unwrap() = Some(run_control);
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
        if let Some(control) = self.inner.current_control.lock().unwrap().take() {
            control.cancel();
        }
        self.inner.current_run_id.lock().unwrap().take();
        self.inner.permissions.deny_all_pending();
    }

    async fn pause_run(&self) -> Result<()> {
        let Some(control) = self.inner.current_control.lock().unwrap().clone() else {
            anyhow::bail!("no active run");
        };
        control.request_pause();
        self.emit_run_control_event(
            control.run_id(),
            opend_protocol::RunStatus::Pausing,
            "pause requested",
            EventPayload::RunPauseRequested,
        )
        .await
    }

    async fn resume_run(&self) -> Result<()> {
        let Some(control) = self.inner.current_control.lock().unwrap().clone() else {
            anyhow::bail!("no active run");
        };
        control.request_resume();
        self.emit_run_control_event(
            control.run_id(),
            opend_protocol::RunStatus::Resuming,
            "resume requested",
            EventPayload::RunResumeRequested,
        )
        .await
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
    ) -> Result<MutationApplyResult> {
        let request = MutationApplyRequest {
            path: path.to_owned(),
            mutation: MutationOperation::Write {
                content: content.to_owned(),
            },
            expected_hash: expected_hash.map(ToOwned::to_owned),
            context_lines: Some(3),
        };
        self.apply_mutation(&request).await
    }

    /// Save a file-panel edit through the normal mutation pipeline.
    async fn direct_save_file(
        &self,
        path: &str,
        content: &str,
        expected_hash: Option<&str>,
    ) -> Result<FileContentDto> {
        let root = self.inner.project_path.lock().unwrap().clone();
        if self.inner.current_session.lock().unwrap().is_none() {
            self.new_session().await?;
        }
        let result = self.save_file(path, content, expected_hash).await?;
        Ok(FileContentDto {
            path: project_relative_display(&root, path),
            content: content.to_owned(),
            hash: result.preview.after_hash,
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

    async fn emit_run_control_event(
        &self,
        run_id: &RunId,
        status: opend_protocol::RunStatus,
        reason: &str,
        payload: fn(opend_protocol::RunControlPayload) -> EventPayload,
    ) -> Result<()> {
        let Some(session_id) = self.inner.current_session.lock().unwrap().clone() else {
            anyhow::bail!("no active session");
        };
        let mut sequence = self
            .session_store()
            .session_events(SessionEventQuery {
                session_id: session_id.clone(),
                tail: None,
            })
            .map(|page| {
                page.events
                    .iter()
                    .filter(|event| &event.run_id == run_id)
                    .map(|event| event.sequence)
                    .max()
                    .unwrap_or(0)
                    + 1
            })
            .unwrap_or(1);
        self.emit_runtime_event(
            run_id,
            &session_id,
            &mut sequence,
            payload(opend_protocol::RunControlPayload {
                status,
                reason: reason.to_owned(),
            }),
        )
        .await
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

    async fn test_provider_settings(&self, input: ProviderSettingsInput) -> Result<String> {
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
        match provider.smoke_test(tools).await {
            Ok(()) => Ok(format!(
                "{} / {} — {}",
                provider_name, model_name, "model.test=ok"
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
            truncate_at_char_boundary(&diff, 8000)
        );

        // Call model
        let model = build_model_provider(&project_path, &config).await?;
        let request = ModelRequest::new(vec![opend_protocol::Message {
            role: opend_protocol::MessageRole::User,
            content: Some(prompt),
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

fn truncate_at_char_boundary(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn project_relative_display(root: &Path, path: &str) -> String {
    let input = Path::new(path);
    let candidate = if input.is_absolute() {
        input.to_path_buf()
    } else {
        root.join(input)
    };
    candidate
        .strip_prefix(root)
        .unwrap_or(input)
        .to_string_lossy()
        .replace('\\', "/")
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
mod tests;
