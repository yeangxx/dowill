//! Tauri backend bridge for the OpenD desktop app.

use anyhow::{Context, Result};
use futures_util::{FutureExt, StreamExt};
use opend_app::{
    action_summary, build_engine_manager, build_model_gateway as build_shared_model_gateway,
    credential_source as shared_credential_source, desktop_error_envelope as to_error_envelope,
    parse_config_cli_value,
    plan_actions::{
        submit_task_run_action as submit_shared_task_run_action,
        SubmitTaskRunAction as SharedSubmitTaskRunAction,
        SubmittedTaskRunAction as SharedSubmittedTaskRunAction,
        TaskRunAction as SharedTaskRunAction,
    },
    resolve_project_root_with_env, runtime_config as build_runtime_config, search_status_report,
    session_store as build_session_store, set_nested_value, CredentialScopeMode, PROJECT_ROOT_ENV,
};
use opend_config::{
    diagnose_model_config, evaluate_permission_rules, explain_error_text, load_project_config,
    AppConfig, CapabilityRuntimeMode as ConfigCapabilityRuntimeMode, ConfigLoader,
    DiagnosticSeverity, DynamicToolSettings, ErrorDiagnostic, HttpModelTemplate,
    ModelDiagnosticReport, ModelProviderKind, ModelVariant, ProviderCompatibilityConfig,
    ToolSchemaCompatibility,
};
use opend_core::{
    evaluate_capabilities, permission_decision_record, promotion_allowed, AgentRuntime,
    CapabilityDiagnostic, CapabilityLoadReport, CapabilityManifest, CapabilityPromotionDecision,
    CapabilityStatus, CapabilityTrustLevel, CoreError, CoreResult, EventTransport,
    FileCapabilityRegistry, PermissionEngine, PermissionResolution, RunAgentRequest, ToolRegistry,
};
use opend_credentials::{redact_json, redact_text};
use opend_engine::{
    EngineDescriptor, EngineHealth, EngineKind, EngineSideEffect, RegisteredTool, ToolConflict,
};
use opend_model::{
    ModelCallContext, ModelCallPurpose, ModelEvent, ModelGateway, ModelProbeReport, ModelRequest,
    ToolSchemaMode,
};
use opend_protocol::{
    path_risk_reason, Action, AgentStatusPayload, AgentStatusPhase, AgentStatusSource,
    AuthorizationLevel, CheckpointCreatedPayload, CheckpointId, CleanupReport, CreateSession,
    EngineActionDefinition, EngineCallFinishedPayload, EngineResult, ErrorCode, ErrorEnvelope,
    ErrorPayload, EventPayload, GeneratedToolsLoadMode, InterruptedPayload, MessageAttachment,
    MessageRole, MutationApplyRequest, MutationApplyResult, MutationOperation, MutationPreview,
    PermissionDecision, PermissionLevel, PermissionMode, PermissionRequest,
    PermissionResolvedPayload, PermissionRisk, PermissionRule, PermissionRuleScope,
    PlanClarificationResponseItem, RequestId, RunActivityKind, RunActivityPayload,
    RunActivityStatus, RunActivityVisibility, RunId, RunMode, RuntimeEvent, RuntimeEventType,
    SessionId, SessionQuery, TaskPlan, TaskPlanCheckpointPolicy, TaskPlanClarification,
    TaskPlanLifecycleStatus, TaskPlanStatus, TaskPlanStepKind, TaskPlanStepRisk, TaskRun,
    TaskRunStatus, TaskRunTerminalPayload, ToolCallId,
};
use opend_session::{
    ArtifactRead, CheckpointTrigger, ConfiguredSessionStore, SessionEventDiagnostic,
    SessionEventLogCompaction, SessionEventLogRepair, SessionEventQuery, WorkspaceSnapshotRequest,
};
use opend_tools::{cleanup_expired_temporary_tools, GeneratedToolsPathValidator, GitService};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::{HashMap, HashSet},
    env, fs, io,
    io::Write,
    panic::PanicHookInfo,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::{
    runtime::{DesktopRunOrchestrator, DesktopRunOrchestratorDeps},
    session_binding::{
        collect_known_project_paths, resolve_session_binding_for_query, SessionBinding,
    },
};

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
    session_bindings: Mutex<HashMap<SessionId, SessionBinding>>,
    known_projects: Mutex<HashSet<PathBuf>>,
    active_runs: Mutex<HashMap<SessionId, ActiveRunLane>>,
    next_run_lane_id: Mutex<u64>,
    permission_hub: Arc<DesktopPermissionHub>,
    events: Arc<DesktopEventTransport>,
    runtime_paths: DesktopRuntimePaths,
}

/// Identifies one agent run within a session so completion/stop callbacks never
/// detach a newer run registered for the same `SessionId`.
struct ActiveRunLane {
    lane_id: u64,
    run_id: RunId,
    phase: AgentStatusPhase,
    cancel: CancellationToken,
}

struct ActiveRunSnapshot {
    session_id: SessionId,
    run_id: RunId,
    phase: AgentStatusPhase,
}

struct SendMessagePreflight {
    session_id: SessionId,
    binding: SessionBinding,
    run_id: RunId,
    cancel: CancellationToken,
    run_lane_id: u64,
    started_at: Instant,
}

#[cfg(test)]
fn test_active_run_lane(lane_id: u64, cancel: CancellationToken) -> ActiveRunLane {
    ActiveRunLane {
        lane_id,
        run_id: RunId::new(),
        phase: AgentStatusPhase::Queued,
        cancel,
    }
}

struct SnapshotTrace {
    cmd: &'static str,
    start: Instant,
    last: Instant,
    stages: Vec<SnapshotStageMetricDto>,
}

impl SnapshotTrace {
    fn start(cmd: &'static str) -> Self {
        let now = Instant::now();
        eprintln!("[opend-desktop] cmd={cmd} start");
        Self {
            cmd,
            start: now,
            last: now,
            stages: Vec::new(),
        }
    }

    fn stage(&mut self, stage: &'static str) {
        let now = Instant::now();
        let elapsed_ms = duration_millis(now.duration_since(self.last));
        let total_ms = duration_millis(now.duration_since(self.start));
        eprintln!(
            "[opend-desktop] cmd={} stage={} elapsed_ms={} total_ms={}",
            self.cmd, stage, elapsed_ms, total_ms
        );
        self.stages.push(SnapshotStageMetricDto {
            stage: stage.to_owned(),
            elapsed_ms,
            total_ms,
        });
        self.last = now;
    }

    fn metrics(&self, input: SnapshotMetricsInput) -> SnapshotMetricsDto {
        SnapshotMetricsDto {
            total_ms: duration_millis(self.start.elapsed()),
            stages: self.stages.clone(),
            event_tail: input.event_tail,
            event_count: input.event_count,
            message_count: input.message_count,
            checkpoint_count: input.checkpoint_count,
            plan_count: input.plan_count,
            run_count: input.run_count,
        }
    }
}

struct SnapshotMetricsInput {
    event_tail: Option<usize>,
    event_count: usize,
    message_count: usize,
    checkpoint_count: usize,
    plan_count: usize,
    run_count: usize,
}

fn duration_millis(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

impl DesktopState {
    pub fn new(project_path: impl Into<PathBuf>) -> Result<Self> {
        let project_path = project_path.into().canonicalize()?;
        let config = ConfigLoader::load(Some(&project_path))?;
        let session_store = build_session_store(&config)?;
        let runtime_paths = DesktopRuntimePaths::new()?;
        runtime_paths.ensure()?;
        let mut known_projects = HashSet::new();
        known_projects.insert(project_path.clone());
        let permission_hub = Arc::new(DesktopPermissionHub::new());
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
                session_bindings: Mutex::new(HashMap::new()),
                known_projects: Mutex::new(known_projects),
                active_runs: Mutex::new(HashMap::new()),
                next_run_lane_id: Mutex::new(0),
                permission_hub,
                events,
                runtime_paths,
            }),
        })
    }

    fn set_app_handle(&self, app: AppHandle) {
        self.inner.events.set_app_handle(app);
    }

    fn register_known_project(&self, path: &Path) {
        self.inner
            .known_projects
            .lock()
            .unwrap()
            .insert(path.to_path_buf());
    }

    fn remember_binding(&self, session_id: &SessionId, binding: &SessionBinding) {
        self.register_known_project(&binding.project_path);
        self.inner
            .session_bindings
            .lock()
            .unwrap()
            .insert(session_id.clone(), binding.clone());
    }

    fn shell_binding(&self) -> SessionBinding {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        self.register_known_project(&project_path);
        SessionBinding {
            project_path,
            config: self.inner.config.lock().unwrap().clone(),
            session_store: self.inner.session_store.lock().unwrap().clone(),
        }
    }

    fn load_binding_for_project(&self, path: impl AsRef<Path>) -> Result<SessionBinding> {
        let project_path = path.as_ref().canonicalize()?;
        let config = ConfigLoader::load(Some(&project_path))?;
        let session_store = build_session_store(&config)?;
        self.register_known_project(&project_path);
        Ok(SessionBinding {
            project_path,
            config,
            session_store,
        })
    }

    fn known_project_paths(&self) -> Vec<PathBuf> {
        let shell = self.inner.project_path.lock().unwrap().clone();
        let known_projects = self.inner.known_projects.lock().unwrap().clone();
        let session_bindings = self.inner.session_bindings.lock().unwrap().clone();
        collect_known_project_paths(&shell, &known_projects, &session_bindings)
    }

    fn resolve_session_binding(
        &self,
        session_query: Option<&str>,
    ) -> Result<Option<(SessionId, SessionBinding)>> {
        let current_session = self.inner.current_session.lock().unwrap().clone();
        let owned_query = session_query
            .map(ToOwned::to_owned)
            .or_else(|| current_session.map(|id| id.as_str().to_owned()));
        let Some(query) = owned_query.as_deref() else {
            return Ok(None);
        };

        let project_paths = self.known_project_paths();
        let mut bindings = self.inner.session_bindings.lock().unwrap().clone();
        let resolved = resolve_session_binding_for_query(
            query,
            project_paths,
            &mut bindings,
            |project_path| self.load_binding_for_project(project_path),
        )?;
        *self.inner.session_bindings.lock().unwrap() = bindings;
        if let Some((session_id, binding)) = &resolved {
            self.register_known_project(&binding.project_path);
            self.remember_binding(session_id, binding);
        }
        Ok(resolved)
    }

    fn require_session_binding(
        &self,
        session_query: Option<&str>,
    ) -> Result<(SessionId, SessionBinding)> {
        self.resolve_session_binding(session_query)?
            .ok_or_else(|| anyhow::anyhow!("no active session"))
    }

    fn binding_for_scope(
        &self,
        session_query: Option<&str>,
    ) -> Result<(Option<SessionId>, SessionBinding)> {
        if let Some((session_id, binding)) = self.resolve_session_binding(session_query)? {
            return Ok((Some(session_id), binding));
        }
        Ok((None, self.shell_binding()))
    }

    fn refresh_binding_after_config_write(
        &self,
        session_id: Option<&SessionId>,
        project_path: &Path,
    ) -> Result<()> {
        let binding = self.load_binding_for_project(project_path)?;
        if let Some(session_id) = session_id {
            self.remember_binding(session_id, &binding);
        }
        let shell_project = self.inner.project_path.lock().unwrap().clone();
        if shell_project == binding.project_path {
            *self.inner.config.lock().unwrap() = binding.config.clone();
            *self.inner.session_store.lock().unwrap() = binding.session_store.clone();
        }
        Ok(())
    }

    fn permission_engine_for_binding(
        &self,
        binding: &SessionBinding,
        session_id: &SessionId,
    ) -> Arc<dyn PermissionEngine> {
        self.inner.permission_hub.set_session_policy(
            session_id.as_str(),
            binding.config.permissions.mode,
            binding.config.permissions.authorization_level,
        );
        Arc::new(DesktopPermissionEngine::for_session(
            self.inner.permission_hub.clone(),
            session_id.as_str().to_owned(),
            binding.project_path.display().to_string(),
            binding.config.permissions.mode,
            binding.config.permissions.authorization_level,
            binding.config.permissions.auto_allow.clone(),
            binding.config.permissions.rules.clone(),
        ))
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
            let startup_state = state.clone();
            tauri::async_runtime::spawn(async move {
                startup_state.interrupt_unfinished_runs_on_startup().await;
            });
            app.manage(state);
            if let Some(window) = app.get_webview_window("main") {
                let url = window.url().ok().map(|u| u.to_string());
                eprintln!(
                    "[opend-desktop] window=main url={}",
                    url.unwrap_or("<unknown>".into())
                );
            } else {
                eprintln!("[opend-desktop] window=main not found at setup()");
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
                if let Some(state) = window.try_state::<DesktopState>() {
                    state.cancel_all_active_runs("window close requested");
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_app_state,
            open_project,
            list_sessions,
            list_project_sessions,
            new_session,
            resume_session,
            delete_session,
            list_capabilities,
            inspect_capability,
            validate_capabilities,
            promote_capability,
            block_capability,
            delete_capability_draft,
            get_run_capability_summary,
            get_runtime_surface,
            send_message,
            stop_generation,
            respond_permission,
            get_session_snapshot,
            get_session_history,
            compact_session_events,
            list_checkpoints,
            list_files,
            search_project_files,
            read_file,
            read_artifact,
            preview_mutation,
            apply_mutation,
            preview_diff,
            direct_save_file,
            save_file,
            revert_checkpoint,
            get_settings,
            update_settings,
            get_provider_settings,
            get_builtin_tool_settings,
            get_dynamic_tool_settings,
            get_search_status,
            save_dynamic_tool_settings,
            validate_generated_tools_root,
            cleanup_generated_tools,
            save_provider_settings,
            save_builtin_tool_settings,
            test_provider_settings,
            set_active_model,
            get_model_diagnostics,
            apply_model_calibration,
            explain_error,
            get_task_plan,
            approve_task_plan,
            reject_task_plan,
            submit_clarification,
            resume_task_plan,
            submit_task_run_action,
            cancel_task_run,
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
        .build(tauri::generate_context!())
        .expect("failed to build OpenD desktop")
        .run(|app, event| {
            if matches!(
                event,
                tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
            ) {
                if let Some(state) = app.try_state::<DesktopState>() {
                    state.cancel_all_active_runs("app exit");
                }
            }
        });
}

#[derive(Clone, Debug, Serialize)]
pub struct DesktopAppState {
    pub app_name: String,
    pub app_version: String,
    pub app_identifier: String,
    pub project_path: String,
    pub current_session_id: Option<String>,
    pub active_run: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_run_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_run_phase: Option<AgentStatusPhase>,
    pub model: String,
    pub run_mode: RunMode,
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
pub struct ArtifactReadDto {
    pub reference: opend_protocol::ArtifactRef,
    pub bytes_base64: String,
    pub offset: u64,
    pub bytes_read: usize,
    pub eof: bool,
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
    pub plans: Vec<TaskPlanDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<TaskRun>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub event_log_diagnostics: Vec<SessionEventDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_log_repair: Option<SessionEventLogRepair>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics: Option<SnapshotMetricsDto>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SnapshotMetricsDto {
    pub total_ms: u64,
    pub stages: Vec<SnapshotStageMetricDto>,
    pub event_tail: Option<usize>,
    pub event_count: usize,
    pub message_count: usize,
    pub checkpoint_count: usize,
    pub plan_count: usize,
    pub run_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct SnapshotStageMetricDto {
    pub stage: String,
    pub elapsed_ms: u64,
    pub total_ms: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct SessionMessageDto {
    pub role: String,
    pub content: String,
    pub timestamp: String,
    pub attachments: Vec<MessageAttachment>,
    pub tool_calls: usize,
    pub engine_call_id: Option<String>,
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
    #[serde(default)]
    pub session_id: Option<String>,
    pub message: String,
    #[serde(default)]
    pub attachments: Vec<AttachmentInput>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CompactSessionEventsInput {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub dry_run: Option<bool>,
    #[serde(default)]
    pub apply: Option<bool>,
}

impl CompactSessionEventsInput {
    fn dry_run(&self) -> Result<bool> {
        if self.dry_run == Some(true) && self.apply == Some(true) {
            anyhow::bail!("dry_run and apply cannot both be true");
        }
        Ok(!self.apply.unwrap_or(false) && self.dry_run.unwrap_or(true))
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct CapabilityScopedInput {
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CapabilityIdInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub id: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PromoteCapabilityInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub id: String,
    #[serde(default)]
    pub confirm: bool,
    #[serde(default)]
    pub trusted: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct CapabilityLibraryDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    pub enabled: bool,
    pub runtime_mode: String,
    pub capabilities: Vec<CapabilitySummaryDto>,
    pub diagnostics: Vec<CapabilityDiagnosticDto>,
    pub evaluation: CapabilityEvaluationDto,
}

#[derive(Clone, Debug, Serialize)]
pub struct CapabilityInspectDto {
    pub capability: CapabilitySummaryDto,
    pub manifest: CapabilityManifest,
}

#[derive(Clone, Debug, Serialize)]
pub struct CapabilityValidationDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    pub valid: bool,
    pub diagnostics: Vec<CapabilityDiagnosticDto>,
    pub evaluation: CapabilityEvaluationDto,
}

#[derive(Clone, Debug, Serialize)]
pub struct CapabilityMutationDto {
    pub id: String,
    pub status: String,
    pub trust_level: String,
    pub library: CapabilityLibraryDto,
}

#[derive(Clone, Debug, Serialize)]
pub struct CapabilitySummaryDto {
    pub id: String,
    pub name: String,
    pub capability_type: String,
    pub source: String,
    pub status: String,
    pub trust_level: String,
    pub risk_level: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub tools: Vec<String>,
    pub permissions: Vec<String>,
    pub side_effects: Vec<String>,
    pub active_candidate: bool,
    pub diagnostics: Vec<CapabilityDiagnosticDto>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CapabilityDiagnosticDto {
    pub severity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capability_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct CapabilityEvaluationDto {
    pub total: usize,
    pub active_candidates: usize,
    pub drafts: usize,
    pub verified: usize,
    pub trusted: usize,
    pub blocked: usize,
    pub deprecated: usize,
    pub warning_count: usize,
    pub error_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct RunCapabilitySummaryDto {
    pub capabilities_enabled: bool,
    pub runtime_mode: String,
    pub configured_root: Option<String>,
    pub loaded_capability_count: usize,
    pub active_candidate_count: usize,
    pub approval_required: bool,
    pub sandboxed: bool,
    pub synthesizer_guard_enabled: bool,
    pub raw_logs_visible: bool,
    pub raw_tool_arguments_visible: bool,
    pub diagnostics: Vec<CapabilityDiagnosticDto>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RuntimeSurfaceDto {
    pub engines: Vec<RuntimeEngineDto>,
    pub tools: Vec<RuntimeToolDto>,
    pub conflicts: Vec<RuntimeToolConflictDto>,
    pub internal_actions: Vec<RuntimeInternalActionDto>,
    pub capability_summary: RunCapabilitySummaryDto,
}

#[derive(Clone, Debug, Serialize)]
pub struct RuntimeEngineDto {
    pub id: String,
    pub kind: String,
    pub display_name: String,
    pub version: String,
    pub capabilities: Vec<String>,
    pub permission_profile: Vec<String>,
    pub side_effects: Vec<String>,
    pub health: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct RuntimeToolDto {
    pub name: String,
    pub description: String,
    pub output_schema: Value,
    pub permission_level: String,
    pub visibility: String,
    pub side_effects: Vec<String>,
    pub capability_tags: Vec<String>,
    pub owner: String,
    pub owner_kind: String,
    pub owner_display_name: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct RuntimeToolConflictDto {
    pub tool_name: String,
    pub existing_owner: String,
    pub skipped_owner: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct RuntimeInternalActionDto {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_display_name: Option<String>,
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
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub run_mode: Option<RunMode>,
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
pub struct BuiltInToolSettingsSnapshot {
    pub scope: ModelSettingsScope,
    pub config_path: String,
    pub global_config_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_config_path: Option<String>,
    pub tools: Vec<BuiltInToolDraft>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DynamicToolSettingsSnapshot {
    pub scope: ModelSettingsScope,
    pub config_path: String,
    pub global_config_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_config_path: Option<String>,
    pub settings: DynamicToolSettingsDraft,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicToolSettingsDraft {
    pub enable_dynamic_tool_creation: bool,
    pub generated_tools_root_path: String,
    pub generated_tools_load_mode: GeneratedToolsLoadMode,
    pub allow_temporary_tools: bool,
    pub allow_persistent_tools: bool,
    #[serde(rename = "temporaryToolTTLHours", alias = "temporaryToolTtlHours")]
    pub temporary_tool_ttl_hours: u64,
    pub cleanup_temporary_tools_on_exit: bool,
    pub require_validation_before_load: bool,
}

impl From<&DynamicToolSettings> for DynamicToolSettingsDraft {
    fn from(settings: &DynamicToolSettings) -> Self {
        Self {
            enable_dynamic_tool_creation: settings.enable_dynamic_tool_creation,
            generated_tools_root_path: settings.generated_tools_root_path.clone(),
            generated_tools_load_mode: settings.generated_tools_load_mode,
            allow_temporary_tools: settings.allow_temporary_tools,
            allow_persistent_tools: settings.allow_persistent_tools,
            temporary_tool_ttl_hours: settings.temporary_tool_ttl_hours,
            cleanup_temporary_tools_on_exit: settings.cleanup_temporary_tools_on_exit,
            require_validation_before_load: settings.require_validation_before_load,
        }
    }
}

impl From<&DynamicToolSettingsDraft> for DynamicToolSettings {
    fn from(settings: &DynamicToolSettingsDraft) -> Self {
        Self {
            enable_dynamic_tool_creation: settings.enable_dynamic_tool_creation,
            generated_tools_root_path: settings.generated_tools_root_path.clone(),
            generated_tools_load_mode: settings.generated_tools_load_mode,
            allow_temporary_tools: settings.allow_temporary_tools,
            allow_persistent_tools: settings.allow_persistent_tools,
            temporary_tool_ttl_hours: settings.temporary_tool_ttl_hours,
            cleanup_temporary_tools_on_exit: settings.cleanup_temporary_tools_on_exit,
            require_validation_before_load: settings.require_validation_before_load,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BuiltInToolDraft {
    pub name: String,
    pub description: String,
    pub permission_level: PermissionLevel,
    pub enabled: bool,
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
    pub session_id: Option<String>,
    #[serde(default)]
    pub active_provider: Option<String>,
    #[serde(default)]
    pub active_model: Option<String>,
    #[serde(default)]
    pub context: Option<ContextSettingsInput>,
    #[serde(default)]
    pub providers: Vec<ProviderInput>,
    #[serde(default)]
    pub built_in_tools: Option<Vec<BuiltInToolInput>>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct BuiltInToolSettingsInput {
    pub scope: ModelSettingsScope,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub tools: Vec<BuiltInToolInput>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct DynamicToolSettingsInput {
    pub scope: ModelSettingsScope,
    #[serde(default)]
    pub session_id: Option<String>,
    pub settings: DynamicToolSettingsDraft,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ValidateGeneratedToolsRootInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub settings: DynamicToolSettingsDraft,
}

#[derive(Clone, Debug, Deserialize)]
pub struct BuiltInToolInput {
    pub name: String,
    pub enabled: bool,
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
    pub session_id: String,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub mode: RunMode,
    pub status: TaskPlanLifecycleStatus,
    pub goal: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub approval_required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<String>,
    pub approved_by_user: bool,
    pub revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clarification: Option<TaskPlanClarification>,
    pub updated_at: String,
    pub steps: Vec<TaskPlanStepDto>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TaskPlanStepDto {
    pub id: u64,
    pub step_id: String,
    pub title: String,
    pub status: TaskPlanStatus,
    pub kind: TaskPlanStepKind,
    pub risk: TaskPlanStepRisk,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub target_refs: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub allowed_tool_groups: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub forbidden_tool_groups: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub expected_effects: Vec<String>,
    pub checkpoint_policy: TaskPlanCheckpointPolicy,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub done_when: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ResumeTaskPlanInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub plan_id: String,
    pub revision: u64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SubmitPlanClarificationInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub plan_id: String,
    pub revision: u64,
    pub clarification_id: String,
    #[serde(default)]
    pub responses: Vec<PlanClarificationResponseItemInput>,
    pub response: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SubmitTaskRunActionInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub run_id: String,
    pub action: TaskRunActionInput,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TaskRunActionInput {
    ApprovePlan {
        plan_id: String,
        revision: u64,
        #[serde(default)]
        note: Option<String>,
    },
    RejectPlan {
        plan_id: String,
        revision: u64,
        #[serde(default)]
        note: Option<String>,
    },
    RequestChanges {
        plan_id: String,
        revision: u64,
        #[serde(default)]
        note: Option<String>,
    },
    SubmitClarification {
        plan_id: String,
        revision: u64,
        clarification_id: String,
        #[serde(default)]
        response: String,
        #[serde(default)]
        responses: Vec<PlanClarificationResponseItemInput>,
    },
    SelectOption {
        plan_id: String,
        revision: u64,
        clarification_id: String,
        #[serde(default)]
        item_id: Option<String>,
        option_label: String,
    },
    RetryFailedStep {
        plan_id: String,
        revision: u64,
        step_id: String,
        #[serde(default)]
        reason: Option<String>,
    },
    ResumePlan {
        plan_id: String,
        revision: u64,
    },
    CancelRun {
        plan_id: String,
        revision: u64,
        #[serde(default)]
        reason: Option<String>,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct TaskRunActionResultDto {
    pub session_id: String,
    pub run_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<TaskPlanDto>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PlanClarificationResponseItemInput {
    pub item_id: String,
    pub response_text: String,
}

impl PlanClarificationResponseItemInput {
    fn into_protocol(self) -> PlanClarificationResponseItem {
        PlanClarificationResponseItem {
            item_id: self.item_id.into(),
            response_text: self.response_text,
        }
    }
}

impl TaskRunActionInput {
    fn into_shared(self) -> SharedTaskRunAction {
        match self {
            TaskRunActionInput::ApprovePlan {
                plan_id,
                revision,
                note,
            } => SharedTaskRunAction::ApprovePlan {
                plan_id,
                revision,
                note,
            },
            TaskRunActionInput::RejectPlan {
                plan_id,
                revision,
                note,
            } => SharedTaskRunAction::RejectPlan {
                plan_id,
                revision,
                note,
            },
            TaskRunActionInput::RequestChanges {
                plan_id,
                revision,
                note,
            } => SharedTaskRunAction::RequestChanges {
                plan_id,
                revision,
                note,
            },
            TaskRunActionInput::SubmitClarification {
                plan_id,
                revision,
                clarification_id,
                response,
                responses,
            } => SharedTaskRunAction::SubmitClarification {
                plan_id,
                revision,
                clarification_id,
                response,
                responses: responses
                    .into_iter()
                    .map(PlanClarificationResponseItemInput::into_protocol)
                    .collect(),
            },
            TaskRunActionInput::SelectOption {
                plan_id,
                revision,
                clarification_id,
                item_id,
                option_label,
            } => SharedTaskRunAction::SelectOption {
                plan_id,
                revision,
                clarification_id,
                item_id,
                option_label,
            },
            TaskRunActionInput::RetryFailedStep {
                plan_id,
                revision,
                step_id,
                reason,
            } => SharedTaskRunAction::RetryFailedStep {
                plan_id,
                revision,
                step_id,
                reason,
            },
            TaskRunActionInput::ResumePlan { plan_id, revision } => {
                SharedTaskRunAction::ResumePlan { plan_id, revision }
            }
            TaskRunActionInput::CancelRun {
                plan_id,
                revision,
                reason,
            } => SharedTaskRunAction::CancelRun {
                plan_id,
                revision,
                reason,
            },
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct RejectTaskPlanInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub plan_id: String,
    pub revision: u64,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CancelTaskRunInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub run_id: String,
    pub plan_id: String,
    pub revision: u64,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SessionScopedMutationInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub request: MutationApplyRequest,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SessionScopedReadInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SessionScopedArtifactReadInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub uri: String,
    #[serde(default)]
    pub offset: u64,
    #[serde(default = "default_artifact_read_limit")]
    pub limit: usize,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SessionScopedSaveInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub path: String,
    pub content: String,
    #[serde(default)]
    pub expected_hash: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SessionScopedCheckpointInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub id: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SessionScopedDiffInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub path: String,
    pub content: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SessionScopedGitDiffInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub path: Option<String>,
    #[serde(default)]
    pub staged: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SessionScopedGitPathInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SessionScopedGitRestoreInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub path: String,
    #[serde(default)]
    pub staged: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SessionScopedGitMessageInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SessionScopedGitHashInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub hash: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SessionScopedGitShowFileDiffInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub hash: String,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ExplainErrorInput {
    pub text: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SetActiveModelInput {
    #[serde(default)]
    pub session_id: Option<String>,
    pub provider: String,
    pub model: String,
}

fn default_artifact_read_limit() -> usize {
    64 * 1024
}

#[tauri::command]
async fn get_app_state(
    session_id: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    let mut trace = SnapshotTrace::start("get_app_state");
    let app = state
        .snapshot_for_session_traced(session_id.as_deref(), Some(&mut trace))
        .map_err(to_error)?;
    trace.stage("end");
    Ok(app)
}

#[tauri::command]
async fn open_project(
    path: String,
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    state.open_project(path).await.map_err(to_error)
}

#[tauri::command]
async fn list_sessions(state: State<'_, DesktopState>) -> Result<Vec<SessionSummaryDto>, String> {
    eprintln!("[opend-desktop] cmd=list_sessions");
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
async fn list_capabilities(
    input: Option<CapabilityScopedInput>,
    state: State<'_, DesktopState>,
) -> Result<CapabilityLibraryDto, String> {
    state
        .list_capabilities(input.unwrap_or(CapabilityScopedInput { session_id: None }))
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn inspect_capability(
    input: CapabilityIdInput,
    state: State<'_, DesktopState>,
) -> Result<CapabilityInspectDto, String> {
    state.inspect_capability(input).await.map_err(to_error)
}

#[tauri::command]
async fn validate_capabilities(
    input: Option<CapabilityScopedInput>,
    state: State<'_, DesktopState>,
) -> Result<CapabilityValidationDto, String> {
    state
        .validate_capabilities(input.unwrap_or(CapabilityScopedInput { session_id: None }))
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn promote_capability(
    input: PromoteCapabilityInput,
    state: State<'_, DesktopState>,
) -> Result<CapabilityMutationDto, String> {
    state.promote_capability(input).await.map_err(to_error)
}

#[tauri::command]
async fn block_capability(
    input: CapabilityIdInput,
    state: State<'_, DesktopState>,
) -> Result<CapabilityMutationDto, String> {
    state.block_capability(input).await.map_err(to_error)
}

#[tauri::command]
async fn delete_capability_draft(
    input: CapabilityIdInput,
    state: State<'_, DesktopState>,
) -> Result<CapabilityLibraryDto, String> {
    state.delete_capability_draft(input).await.map_err(to_error)
}

#[tauri::command]
async fn get_run_capability_summary(
    input: Option<CapabilityScopedInput>,
    state: State<'_, DesktopState>,
) -> Result<RunCapabilitySummaryDto, String> {
    state
        .run_capability_summary(input.unwrap_or(CapabilityScopedInput { session_id: None }))
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn get_runtime_surface(
    input: Option<CapabilityScopedInput>,
    state: State<'_, DesktopState>,
) -> Result<RuntimeSurfaceDto, String> {
    state
        .runtime_surface(input.unwrap_or(CapabilityScopedInput { session_id: None }))
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn send_message(
    input: SendMessageInput,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state.send_message(input).await.map_err(to_error)
}

#[tauri::command]
async fn stop_generation(
    session_id: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state
        .stop_generation(session_id.as_deref())
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn respond_permission(
    input: PermissionResponseInput,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state
        .inner
        .permission_hub
        .respond(&input.request_id, input.allow, input.always_allow_session)
        .map_err(to_error)
}

#[tauri::command]
async fn get_session_snapshot(
    session_id: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<SessionSnapshotDto, String> {
    let mut trace = SnapshotTrace::start("get_session_snapshot");
    let result = state
        .session_snapshot_traced(session_id.as_deref(), &mut trace)
        .map_err(to_error);
    trace.stage("end");
    result
}

#[tauri::command]
async fn get_session_history(
    session_id: Option<String>,
    event_tail: Option<usize>,
    include_all_events: Option<bool>,
    state: State<'_, DesktopState>,
) -> Result<SessionSnapshotDto, String> {
    let mut trace = SnapshotTrace::start("get_session_history");
    let effective_tail = session_history_event_tail(event_tail, include_all_events);
    eprintln!(
        "[opend-desktop] cmd=get_session_history input session_id={} tail={}",
        session_id.as_deref().unwrap_or("<none>"),
        effective_tail
            .map(|tail| tail.to_string())
            .unwrap_or_else(|| "all".to_owned())
    );
    let result = state
        .session_history_traced(session_id.as_deref(), effective_tail, &mut trace)
        .map_err(to_error);
    trace.stage("end");
    result
}

fn session_history_event_tail(
    event_tail: Option<usize>,
    include_all_events: Option<bool>,
) -> Option<usize> {
    if include_all_events.unwrap_or(false) {
        None
    } else {
        Some(event_tail.unwrap_or(200))
    }
}

#[tauri::command]
fn compact_session_events(
    input: CompactSessionEventsInput,
    state: State<'_, DesktopState>,
) -> Result<SessionEventLogCompaction, String> {
    state.compact_session_events(input).map_err(to_error)
}

#[tauri::command]
async fn list_checkpoints(
    session_id: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<Vec<CheckpointDto>, String> {
    state
        .list_checkpoints(session_id.as_deref())
        .map_err(to_error)
}

#[tauri::command]
async fn list_files(
    session_id: Option<String>,
    path: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<Vec<FileEntryDto>, String> {
    eprintln!(
        "[opend-desktop] cmd=list_files path={}",
        path.as_deref().unwrap_or(".")
    );
    state
        .list_files(session_id.as_deref(), path.as_deref())
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn search_project_files(
    session_id: Option<String>,
    query: String,
    state: State<'_, DesktopState>,
) -> Result<Vec<FileEntryDto>, String> {
    state
        .search_files(session_id.as_deref(), &query)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn read_file(
    input: SessionScopedReadInput,
    state: State<'_, DesktopState>,
) -> Result<FileContentDto, ErrorEnvelope> {
    state
        .read_file(input.session_id.as_deref(), &input.path)
        .await
        .map_err(to_error_envelope)
}

#[tauri::command]
async fn read_artifact(
    input: SessionScopedArtifactReadInput,
    state: State<'_, DesktopState>,
) -> Result<ArtifactReadDto, ErrorEnvelope> {
    state
        .read_artifact(
            input.session_id.as_deref(),
            &input.uri,
            input.offset,
            input.limit,
        )
        .await
        .map_err(to_error_envelope)
}

#[tauri::command]
async fn preview_mutation(
    input: SessionScopedMutationInput,
    state: State<'_, DesktopState>,
) -> Result<MutationPreview, String> {
    state
        .preview_mutation(input.session_id.as_deref(), &input.request)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn apply_mutation(
    input: SessionScopedMutationInput,
    state: State<'_, DesktopState>,
) -> Result<MutationApplyResult, String> {
    state
        .apply_mutation(input.session_id.as_deref(), &input.request)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn preview_diff(
    input: SessionScopedDiffInput,
    state: State<'_, DesktopState>,
) -> Result<DiffPreviewDto, String> {
    state
        .preview_diff(input.session_id.as_deref(), &input.path, &input.content)
        .await
        .map_err(to_error)
}

/// Save a file from the file panel editor through the shared mutation,
/// checkpoint, and runtime event pipeline. This is a plain
// unicode trigger removed
/// file, so no permission dialog is needed.
///
/// Path safety (traversal check) and optional hash validation are
/// still enforced so that stale writes are rejected.
#[tauri::command]
async fn direct_save_file(
    input: SessionScopedSaveInput,
    state: State<'_, DesktopState>,
) -> Result<FileContentDto, String> {
    state
        .direct_save_file(
            input.session_id.as_deref(),
            &input.path,
            &input.content,
            input.expected_hash.as_deref(),
        )
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn save_file(
    input: SessionScopedSaveInput,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state
        .save_file(
            input.session_id.as_deref(),
            &input.path,
            &input.content,
            input.expected_hash.as_deref(),
        )
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn revert_checkpoint(
    input: SessionScopedCheckpointInput,
    state: State<'_, DesktopState>,
) -> Result<String, String> {
    state
        .revert_checkpoint(input.session_id.as_deref(), &input.id)
        .map_err(to_error)
}

#[tauri::command]
async fn get_settings(
    session_id: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    state
        .snapshot_for_session(session_id.as_deref())
        .map_err(to_error)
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
    session_id: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<ProviderSettingsSnapshot, String> {
    state
        .provider_settings(scope, session_id.as_deref())
        .map_err(to_error)
}

#[tauri::command]
async fn get_builtin_tool_settings(
    scope: ModelSettingsScope,
    session_id: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<BuiltInToolSettingsSnapshot, String> {
    state
        .builtin_tool_settings(scope, session_id.as_deref())
        .map_err(to_error)
}

#[tauri::command]
async fn get_dynamic_tool_settings(
    scope: ModelSettingsScope,
    session_id: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<DynamicToolSettingsSnapshot, String> {
    state
        .dynamic_tool_settings(scope, session_id.as_deref())
        .map_err(to_error)
}

#[tauri::command]
async fn get_search_status(
    session_id: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<Value, String> {
    state
        .search_status(session_id.as_deref())
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn save_dynamic_tool_settings(
    input: DynamicToolSettingsInput,
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    state
        .save_dynamic_tool_settings(input)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn validate_generated_tools_root(
    input: ValidateGeneratedToolsRootInput,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state.validate_generated_tools_root(input).map_err(to_error)
}

#[tauri::command]
async fn cleanup_generated_tools(
    session_id: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<CleanupReport, String> {
    state
        .cleanup_generated_tools(session_id.as_deref())
        .map_err(to_error)
}

#[tauri::command]
async fn save_provider_settings(
    input: ProviderSettingsInput,
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    state.save_provider_settings(input).await.map_err(to_error)
}

#[tauri::command]
async fn save_builtin_tool_settings(
    input: BuiltInToolSettingsInput,
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    state
        .save_builtin_tool_settings(input)
        .await
        .map_err(to_error)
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
async fn get_task_plan(
    session_id: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<Option<TaskPlanDto>, String> {
    state.get_task_plan(session_id.as_deref()).map_err(to_error)
}

#[tauri::command]
async fn approve_task_plan(
    session_id: Option<String>,
    plan_id: Option<String>,
    revision: Option<u64>,
    state: State<'_, DesktopState>,
) -> Result<TaskPlanDto, String> {
    state
        .approve_task_plan(session_id.as_deref(), plan_id.as_deref(), revision)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn reject_task_plan(
    input: RejectTaskPlanInput,
    state: State<'_, DesktopState>,
) -> Result<TaskPlanDto, String> {
    state.reject_task_plan(input).await.map_err(to_error)
}

#[tauri::command]
async fn submit_clarification(
    input: SubmitPlanClarificationInput,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state.submit_clarification(input).await.map_err(to_error)
}

#[tauri::command]
async fn resume_task_plan(
    input: ResumeTaskPlanInput,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state.resume_task_plan(input).await.map_err(to_error)
}

#[tauri::command]
async fn submit_task_run_action(
    input: SubmitTaskRunActionInput,
    state: State<'_, DesktopState>,
) -> Result<TaskRunActionResultDto, String> {
    state.submit_task_run_action(input).await.map_err(to_error)
}

#[tauri::command]
async fn cancel_task_run(
    input: CancelTaskRunInput,
    state: State<'_, DesktopState>,
) -> Result<TaskPlanDto, String> {
    state.cancel_task_run(input).await.map_err(to_error)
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
async fn git_status(
    session_id: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitStatus, String> {
    state
        .git_status(session_id.as_deref())
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn git_diff(
    input: SessionScopedGitDiffInput,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitDiffResult, String> {
    state
        .git_diff(
            input.session_id.as_deref(),
            input.path.as_deref(),
            input.staged,
        )
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn git_add(
    input: SessionScopedGitPathInput,
    state: State<'_, DesktopState>,
) -> Result<String, String> {
    state
        .git_add(input.session_id.as_deref(), &input.path)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn git_commit(
    input: SessionScopedGitMessageInput,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitCommitResult, String> {
    state
        .git_commit(input.session_id.as_deref(), &input.message)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn git_restore(
    input: SessionScopedGitRestoreInput,
    state: State<'_, DesktopState>,
) -> Result<String, String> {
    state
        .git_restore(input.session_id.as_deref(), &input.path, input.staged)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn git_log(
    session_id: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<String, String> {
    state.git_log(session_id.as_deref()).await.map_err(to_error)
}

#[tauri::command]
async fn git_log_entries(
    session_id: Option<String>,
    count: Option<usize>,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitLogResult, String> {
    let n = count.unwrap_or(50);
    state
        .git_log_entries(session_id.as_deref(), n)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn git_show_diff(
    input: SessionScopedGitHashInput,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitDiffResult, String> {
    state
        .git_show_diff(input.session_id.as_deref(), &input.hash)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn git_commit_files(
    input: SessionScopedGitHashInput,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitCommitDetail, String> {
    state
        .git_commit_files(input.session_id.as_deref(), &input.hash)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn git_show_file_diff(
    input: SessionScopedGitShowFileDiffInput,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitDiffResult, String> {
    state
        .git_show_file_diff(input.session_id.as_deref(), &input.hash, &input.path)
        .await
        .map_err(to_error)
}

#[tauri::command]
async fn generate_commit_message(
    session_id: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<String, String> {
    state
        .generate_commit_message(session_id.as_deref())
        .await
        .map_err(to_error)
}

impl DesktopState {
    fn snapshot(&self) -> DesktopAppState {
        self.snapshot_traced(None)
    }

    fn snapshot_traced(&self, trace: Option<&mut SnapshotTrace>) -> DesktopAppState {
        self.snapshot_from_binding(self.shell_binding(), None, trace)
    }

    fn snapshot_for_session(&self, session_query: Option<&str>) -> Result<DesktopAppState> {
        self.snapshot_for_session_traced(session_query, None)
    }

    fn snapshot_for_session_traced(
        &self,
        session_query: Option<&str>,
        trace: Option<&mut SnapshotTrace>,
    ) -> Result<DesktopAppState> {
        let (session_id, binding) = self.binding_for_scope(session_query)?;
        Ok(self.snapshot_from_binding(binding, session_id, trace))
    }

    fn snapshot_from_binding(
        &self,
        binding: SessionBinding,
        session_id: Option<SessionId>,
        trace: Option<&mut SnapshotTrace>,
    ) -> DesktopAppState {
        let mut trace = trace;
        let config = binding.config;
        if let Some(trace) = trace.as_mut() {
            trace.stage("read_config");
        }
        let resolved_model = config.model.resolved().default;
        let project_path = binding.project_path.display().to_string();
        if let Some(trace) = trace.as_mut() {
            trace.stage("read_project_path");
        }
        let current_session_id =
            session_id.or_else(|| self.inner.current_session.lock().unwrap().clone());
        if let Some(trace) = trace.as_mut() {
            trace.stage("read_current_session");
        }
        let active_lane = current_session_id
            .as_ref()
            .and_then(|session_id| self.active_run_lane(session_id));
        let active_run = active_lane.is_some();
        if let Some(trace) = trace.as_mut() {
            trace.stage("read_active_run");
        }
        DesktopAppState {
            app_name: APP_NAME.to_owned(),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            app_identifier: APP_IDENTIFIER.to_owned(),
            project_path,
            current_session_id: current_session_id.map(|id| id.as_str().to_owned()),
            active_run,
            active_run_session_id: active_lane
                .as_ref()
                .map(|lane| lane.session_id.as_str().to_owned()),
            active_run_id: active_lane
                .as_ref()
                .map(|lane| lane.run_id.as_str().to_owned()),
            active_run_phase: active_lane.as_ref().map(|lane| lane.phase),
            model: resolved_model,
            run_mode: config.agent.run_mode,
            permission_mode: config.permissions.mode,
            authorization_level: config.permissions.authorization_level,
            logs_dir: self.inner.runtime_paths.logs_dir.display().to_string(),
            crash_dir: self.inner.runtime_paths.crash_dir.display().to_string(),
        }
    }

    async fn open_project(&self, path: String) -> Result<DesktopAppState> {
        let path = PathBuf::from(path).canonicalize()?;
        if !path.is_dir() {
            anyhow::bail!("project path is not a directory: {}", path.display());
        }
        let active_run_count = self.inner.active_runs.lock().unwrap().len();
        eprintln!(
            "[opend-desktop] cmd=open_project path={} preserve_active_runs={}",
            path.display(),
            active_run_count
        );
        let binding = self.load_binding_for_project(&path)?;
        let repaired = self.interrupt_unfinished_runs_for_binding(&binding).await;
        if repaired > 0 {
            eprintln!(
                "[opend-desktop] unfinished_run_repair project={} repaired={}",
                binding.project_path.display(),
                repaired
            );
        }
        *self.inner.project_path.lock().unwrap() = binding.project_path.clone();
        *self.inner.config.lock().unwrap() = binding.config.clone();
        *self.inner.session_store.lock().unwrap() = binding.session_store.clone();
        Ok(self.snapshot())
    }

    fn active_run_lane(&self, session_id: &SessionId) -> Option<ActiveRunSnapshot> {
        self.inner
            .active_runs
            .lock()
            .unwrap()
            .get(session_id)
            .map(|lane| ActiveRunSnapshot {
                session_id: session_id.clone(),
                run_id: lane.run_id.clone(),
                phase: lane.phase,
            })
    }

    fn cancel_all_active_runs(&self, reason: &str) {
        let runs = std::mem::take(&mut *self.inner.active_runs.lock().unwrap());
        let count = runs.len();
        for (session_id, lane) in runs {
            eprintln!(
                "[opend-desktop] active_run_cleanup reason={} session={} lane_id={}",
                reason,
                session_id.as_str(),
                lane.lane_id
            );
            lane.cancel.cancel();
        }
        self.inner.permission_hub.deny_all_pending(reason);
        eprintln!(
            "[opend-desktop] active_run_cleanup reason={} cancelled_runs={}",
            reason, count
        );
    }

    async fn interrupt_unfinished_runs_on_startup(&self) {
        let mut repaired = 0usize;
        for project_path in self.known_project_paths() {
            let Ok(binding) = self.load_binding_for_project(&project_path) else {
                continue;
            };
            repaired += self.interrupt_unfinished_runs_for_binding(&binding).await;
        }
        if repaired > 0 {
            eprintln!("[opend-desktop] unfinished_run_repair repaired={repaired}");
        }
    }

    async fn interrupt_unfinished_runs_for_binding(&self, binding: &SessionBinding) -> usize {
        let Ok(sessions) = binding
            .session_store
            .list_sessions(SessionQuery {
                project_path: Some(binding.project_path.display().to_string()),
                limit: None,
            })
            .await
        else {
            return 0;
        };
        let mut repaired = 0usize;
        for session in sessions {
            if self
                .inner
                .active_runs
                .lock()
                .unwrap()
                .contains_key(&session.id)
            {
                continue;
            }
            match interrupt_unfinished_run(
                &binding.session_store,
                &session.id,
                "previous desktop process exited before the run finished",
            )
            .await
            {
                Ok(true) => repaired += 1,
                Ok(false) => {}
                Err(error) => eprintln!(
                    "[opend-desktop] unfinished_run_repair session={} error={}",
                    session.id.as_str(),
                    error
                ),
            }
        }
        repaired
    }

    async fn list_sessions(&self) -> Result<Vec<SessionSummaryDto>> {
        let mut all = Vec::new();
        let mut seen = HashSet::new();
        for project_path in self.known_project_paths() {
            let Ok(binding) = self.load_binding_for_project(&project_path) else {
                continue;
            };
            let sessions = binding
                .session_store
                .list_sessions(SessionQuery {
                    project_path: Some(binding.project_path.display().to_string()),
                    limit: Some(100),
                })
                .await?;
            for item in sessions {
                if seen.insert(item.id.as_str().to_owned()) {
                    self.remember_binding(&item.id, &binding);
                    all.push(SessionSummaryDto {
                        id: item.id.as_str().to_owned(),
                        updated_at: item.updated_at.to_rfc3339(),
                        project_path: item.project_path,
                        message_count: item.message_count,
                        model_name: item.model_name,
                        total_tokens: item.usage.total_tokens,
                        cost_usd: item.cost_usd,
                        first_message: item.first_message,
                    });
                }
            }
        }
        all.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
        Ok(all)
    }

    async fn list_project_sessions(&self, path: String) -> Result<Vec<SessionSummaryDto>> {
        let path = PathBuf::from(path).canonicalize()?;
        if !path.is_dir() {
            anyhow::bail!("project path is not a directory: {}", path.display());
        }
        let binding = self.load_binding_for_project(&path)?;
        let sessions = binding
            .session_store
            .list_sessions(SessionQuery {
                project_path: Some(binding.project_path.display().to_string()),
                limit: Some(100),
            })
            .await?;
        Ok(sessions
            .into_iter()
            .map(|item| {
                self.remember_binding(&item.id, &binding);
                SessionSummaryDto {
                    id: item.id.as_str().to_owned(),
                    updated_at: item.updated_at.to_rfc3339(),
                    project_path: item.project_path,
                    message_count: item.message_count,
                    model_name: item.model_name,
                    total_tokens: item.usage.total_tokens,
                    cost_usd: item.cost_usd,
                    first_message: item.first_message,
                }
            })
            .collect())
    }

    async fn new_session(&self) -> Result<String> {
        let binding = self.shell_binding();
        let project_path = binding.project_path.display().to_string();
        let model_name = binding.config.model.resolved().default;
        let session = binding
            .session_store
            .create_session(CreateSession {
                project_path,
                model_name,
            })
            .await?;
        let id = session.id.as_str().to_owned();
        self.remember_binding(&session.id, &binding);
        *self.inner.current_session.lock().unwrap() = Some(session.id);
        Ok(id)
    }

    fn resume_session(&self, id: &str) -> Result<String> {
        let (session_id, binding) = self
            .resolve_session_binding(Some(id))?
            .ok_or_else(|| anyhow::anyhow!("session not found: {id}"))?;
        self.remember_binding(&session_id, &binding);
        *self.inner.current_session.lock().unwrap() = Some(session_id.clone());
        Ok(session_id.as_str().to_owned())
    }

    fn delete_session(&self, id: &str) -> Result<()> {
        let session_id = opend_protocol::SessionId::from(id);
        if let Some(lane) = self.inner.active_runs.lock().unwrap().remove(&session_id) {
            lane.cancel.cancel();
        }
        {
            let current = self.inner.current_session.lock().unwrap();
            if current.as_ref().is_some_and(|s| s.as_str() == id) {
                drop(current);
                *self.inner.current_session.lock().unwrap() = None;
            }
        }
        let (_, binding) = self.require_session_binding(Some(id))?;
        self.inner
            .session_bindings
            .lock()
            .unwrap()
            .remove(&session_id);
        binding.session_store.delete_session(&session_id)?;
        Ok(())
    }

    fn compact_session_events(
        &self,
        input: CompactSessionEventsInput,
    ) -> Result<SessionEventLogCompaction> {
        let dry_run = input.dry_run()?;
        let (session_id, binding) = self.require_session_binding(input.session_id.as_deref())?;
        if !dry_run {
            self.ensure_no_active_run(&session_id)?;
        }
        binding
            .session_store
            .compact_noop_event_log(&session_id, dry_run)
            .map_err(Into::into)
    }

    fn session_snapshot_traced(
        &self,
        session_query: Option<&str>,
        trace: &mut SnapshotTrace,
    ) -> Result<SessionSnapshotDto> {
        self.session_snapshot_with_trace(session_query, Some(trace))
    }

    fn session_snapshot_with_trace(
        &self,
        session_query: Option<&str>,
        trace: Option<&mut SnapshotTrace>,
    ) -> Result<SessionSnapshotDto> {
        let mut trace = trace;
        let Some((session_id, _binding)) = self.resolve_session_binding(session_query)? else {
            if let Some(trace) = trace.as_deref_mut() {
                trace.stage("resolve_session");
            }
            return Ok(SessionSnapshotDto {
                session_id: None,
                messages: Vec::new(),
                checkpoints: Vec::new(),
                events: Vec::new(),
                plan: None,
                plans: Vec::new(),
                active_run_id: None,
                runs: Vec::new(),
                event_log_diagnostics: Vec::new(),
                event_log_repair: None,
                metrics: None,
            });
        };
        self.session_history_with_trace(Some(session_id.as_str()), Some(200), trace)
    }

    fn session_history_traced(
        &self,
        session_query: Option<&str>,
        event_tail: Option<usize>,
        trace: &mut SnapshotTrace,
    ) -> Result<SessionSnapshotDto> {
        self.session_history_with_trace(session_query, event_tail, Some(trace))
    }

    fn session_history_with_trace(
        &self,
        session_query: Option<&str>,
        event_tail: Option<usize>,
        trace: Option<&mut SnapshotTrace>,
    ) -> Result<SessionSnapshotDto> {
        let mut trace = trace;
        let Some((session_id, binding)) = self.resolve_session_binding(session_query)? else {
            if let Some(trace) = trace.as_deref_mut() {
                trace.stage("resolve_session");
            }
            return Ok(SessionSnapshotDto {
                session_id: None,
                messages: Vec::new(),
                checkpoints: Vec::new(),
                events: Vec::new(),
                plan: None,
                plans: Vec::new(),
                active_run_id: None,
                runs: Vec::new(),
                event_log_diagnostics: Vec::new(),
                event_log_repair: None,
                metrics: None,
            });
        };
        if let Some(trace) = trace.as_deref_mut() {
            trace.stage("resolve_session");
        }
        let history =
            binding
                .session_store
                .session_history(opend_session::SessionHistoryQuery {
                    session_id: session_id.clone(),
                    event_tail,
                })?;
        if let Some(trace) = trace.as_mut() {
            if event_tail.is_some() {
                trace.stage("read_event_tail");
            } else {
                trace.stage("read_events");
            }
        }
        let session = history.session;
        let plan = session
            .plan
            .as_ref()
            .map(|plan| task_plan_dto(&session_id, plan));
        let plans = history
            .plans
            .iter()
            .map(|plan| task_plan_dto(&session_id, plan))
            .collect::<Vec<_>>();
        let messages = session
            .messages
            .into_iter()
            .map(|entry| SessionMessageDto {
                role: message_role_name(&entry.message.role).to_owned(),
                content: redact_text(&entry.message.content.unwrap_or_default()),
                timestamp: entry.timestamp.to_rfc3339(),
                attachments: entry.message.attachments,
                tool_calls: entry.message.tool_calls.len(),
                engine_call_id: entry
                    .message
                    .engine_call_id
                    .map(|id| id.as_str().to_owned()),
            })
            .collect::<Vec<_>>();
        let checkpoints = history
            .checkpoints
            .into_iter()
            .map(checkpoint_dto)
            .collect::<Vec<_>>();
        let events = history
            .events
            .into_iter()
            .map(redacted_event)
            .collect::<Vec<_>>();
        let active_run_id = session
            .active_run_id
            .map(|run_id| run_id.as_str().to_owned());
        let runs = session.runs;
        if let Some(trace) = trace.as_deref_mut() {
            trace.stage("dto_redaction");
        }
        let metrics = trace.as_ref().map(|trace| {
            trace.metrics(SnapshotMetricsInput {
                event_tail,
                event_count: events.len(),
                message_count: messages.len(),
                checkpoint_count: checkpoints.len(),
                plan_count: plans.len(),
                run_count: runs.len(),
            })
        });

        Ok(SessionSnapshotDto {
            session_id: Some(session.id.as_str().to_owned()),
            messages,
            checkpoints,
            events,
            plan,
            plans,
            active_run_id,
            runs,
            event_log_diagnostics: history.event_log_diagnostics,
            event_log_repair: history.event_log_repair,
            metrics,
        })
    }

    fn list_checkpoints(&self, session_query: Option<&str>) -> Result<Vec<CheckpointDto>> {
        let Some((session_id, binding)) = self.resolve_session_binding(session_query)? else {
            return Ok(Vec::new());
        };
        Ok(binding
            .session_store
            .list_checkpoints(&session_id)?
            .into_iter()
            .map(checkpoint_dto)
            .collect())
    }

    async fn send_message(&self, input: SendMessageInput) -> Result<()> {
        let session_id = self.ensure_session(input.session_id.as_deref()).await?;
        let (_, binding) = self.require_session_binding(Some(session_id.as_str()))?;
        self.seal_orphaned_task_run_before_new_message(&binding, &session_id)
            .await?;
        let run_id = RunId::new();
        self.start_runtime_run(input, session_id, binding, run_id, true)
            .await
    }

    async fn seal_orphaned_task_run_before_new_message(
        &self,
        binding: &SessionBinding,
        session_id: &SessionId,
    ) -> Result<()> {
        if self
            .inner
            .active_runs
            .lock()
            .unwrap()
            .contains_key(session_id)
        {
            return Ok(());
        }
        let session = binding.session_store.load(session_id)?;
        if let Some(run_id) = task_run_cancel_target(&session, None) {
            self.append_task_run_cancelled(
                binding,
                session_id,
                &run_id,
                "superseded by new user message".to_owned(),
            )
            .await?;
        }
        Ok(())
    }

    async fn start_runtime_run(
        &self,
        input: SendMessageInput,
        session_id: SessionId,
        binding: SessionBinding,
        run_id: RunId,
        append_user_message: bool,
    ) -> Result<()> {
        let cancel = CancellationToken::new();
        let mut sequence = next_sequence_for_run(&binding.session_store, &session_id, &run_id);
        let started_at = Instant::now();
        let run_lane_id = {
            let mut n = self.inner.next_run_lane_id.lock().unwrap();
            *n += 1;
            *n
        };
        {
            let mut runs = self.inner.active_runs.lock().unwrap();
            if runs.contains_key(&session_id) {
                anyhow::bail!("session already has an active run");
            }
            runs.insert(
                session_id.clone(),
                ActiveRunLane {
                    lane_id: run_lane_id,
                    run_id: run_id.clone(),
                    phase: AgentStatusPhase::Queued,
                    cancel: cancel.clone(),
                },
            );
        }

        eprintln!(
            "[opend-desktop] send_message.accepted session={} run_id={} lane_id={}",
            session_id.as_str(),
            run_id.as_str(),
            run_lane_id
        );

        if let Err(error) = self
            .send_message_preflight(
                input,
                &mut sequence,
                SendMessagePreflight {
                    session_id: session_id.clone(),
                    binding,
                    run_id,
                    cancel: cancel.clone(),
                    run_lane_id,
                    started_at,
                },
                append_user_message,
            )
            .await
        {
            clear_completed_run_cancel(&self.inner, &session_id, run_lane_id, &cancel);
            return Err(error);
        }
        Ok(())
    }

    async fn list_capabilities(
        &self,
        input: CapabilityScopedInput,
    ) -> Result<CapabilityLibraryDto> {
        let binding = self.capability_binding(input.session_id.as_deref())?;
        let report = self.capability_report(&binding).await?;
        Ok(capability_library_dto(&binding.config, &report))
    }

    async fn inspect_capability(&self, input: CapabilityIdInput) -> Result<CapabilityInspectDto> {
        let binding = self.capability_binding(input.session_id.as_deref())?;
        let tools = build_engine_manager(&binding.project_path, &binding.config)
            .await?
            .list_tools();
        let registry =
            FileCapabilityRegistry::load(binding.config.capabilities.directory.as_deref(), &tools);
        let capability = registry
            .inspect(&input.id)
            .with_context(|| format!("capability not found: {}", input.id))?;
        Ok(CapabilityInspectDto {
            capability: capability_summary_dto(capability),
            manifest: capability.manifest.clone(),
        })
    }

    async fn validate_capabilities(
        &self,
        input: CapabilityScopedInput,
    ) -> Result<CapabilityValidationDto> {
        let binding = self.capability_binding(input.session_id.as_deref())?;
        let report = self.capability_report(&binding).await?;
        let diagnostics = opend_core::validate_capability_report(&report);
        Ok(CapabilityValidationDto {
            root: report.root.as_ref().map(|path| path_string(path)),
            valid: diagnostics.iter().all(|diagnostic| {
                diagnostic.severity != opend_core::CapabilityDiagnosticSeverity::Error
            }),
            diagnostics: diagnostics.iter().map(capability_diagnostic_dto).collect(),
            evaluation: capability_evaluation_dto(&report),
        })
    }

    async fn promote_capability(
        &self,
        input: PromoteCapabilityInput,
    ) -> Result<CapabilityMutationDto> {
        if !input.confirm {
            anyhow::bail!("capability promotion requires explicit confirmation");
        }
        let status = if input.trusted {
            CapabilityStatus::Trusted
        } else {
            CapabilityStatus::Verified
        };
        let trust_level = if input.trusted {
            CapabilityTrustLevel::Trusted
        } else {
            CapabilityTrustLevel::Verified
        };
        self.update_capability_manifest(
            input.session_id.as_deref(),
            &input.id,
            status,
            trust_level,
            input.confirm,
            "desktop promotion",
        )
        .await
    }

    async fn block_capability(&self, input: CapabilityIdInput) -> Result<CapabilityMutationDto> {
        self.update_capability_manifest(
            input.session_id.as_deref(),
            &input.id,
            CapabilityStatus::Blocked,
            CapabilityTrustLevel::Untrusted,
            true,
            "desktop block",
        )
        .await
    }

    async fn delete_capability_draft(
        &self,
        input: CapabilityIdInput,
    ) -> Result<CapabilityLibraryDto> {
        let binding = self.capability_binding(input.session_id.as_deref())?;
        let root = capability_root_required(&binding.config)?;
        let tools = build_engine_manager(&binding.project_path, &binding.config)
            .await?
            .list_tools();
        let registry = FileCapabilityRegistry::load(Some(&root), &tools);
        let capability = registry
            .inspect(&input.id)
            .with_context(|| format!("capability not found: {}", input.id))?;
        if capability.manifest.status != CapabilityStatus::Draft {
            anyhow::bail!("only draft capabilities can be deleted");
        }
        let root = root.canonicalize()?;
        let capability_dir = capability
            .manifest_path
            .parent()
            .context("capability manifest has no parent directory")?
            .canonicalize()?;
        if !capability_dir.starts_with(&root) {
            anyhow::bail!("capability path escapes configured capability directory");
        }
        if capability_dir == root {
            anyhow::bail!("refusing to delete the capability root directory");
        }
        fs::remove_dir_all(&capability_dir)?;
        let report = self.capability_report(&binding).await?;
        Ok(capability_library_dto(&binding.config, &report))
    }

    async fn run_capability_summary(
        &self,
        input: CapabilityScopedInput,
    ) -> Result<RunCapabilitySummaryDto> {
        let binding = self.capability_binding(input.session_id.as_deref())?;
        let report = self.capability_report(&binding).await?;
        let diagnostics = opend_core::validate_capability_report(&report);
        Ok(RunCapabilitySummaryDto {
            capabilities_enabled: binding.config.capabilities.enabled,
            runtime_mode: config_capability_runtime_mode_name(
                binding.config.capabilities.runtime_mode,
            )
            .to_owned(),
            configured_root: binding
                .config
                .capabilities
                .directory
                .as_ref()
                .map(|path| path_string(path)),
            loaded_capability_count: report.capabilities.len(),
            active_candidate_count: report
                .capabilities
                .iter()
                .filter(|capability| capability.active_candidate)
                .count(),
            approval_required: true,
            sandboxed: true,
            synthesizer_guard_enabled: true,
            raw_logs_visible: false,
            raw_tool_arguments_visible: false,
            diagnostics: diagnostics.iter().map(capability_diagnostic_dto).collect(),
        })
    }

    pub async fn runtime_surface(&self, input: CapabilityScopedInput) -> Result<RuntimeSurfaceDto> {
        let (_, binding) = self.binding_for_scope(input.session_id.as_deref())?;
        let tools = build_engine_manager(&binding.project_path, &binding.config).await?;
        let descriptors = tools.engine_descriptors();
        let descriptor_by_id = descriptors
            .iter()
            .map(|descriptor| (descriptor.id.as_str().to_owned(), descriptor.clone()))
            .collect::<HashMap<_, _>>();
        let registered_tools = tools.registered_tools();
        let conflicts = tools.engine_load_report().conflicts;
        let internal_actions = tools.list_internal_actions();
        let capability_summary = self.run_capability_summary(input).await?;

        Ok(RuntimeSurfaceDto {
            engines: descriptors.iter().map(runtime_engine_dto).collect(),
            tools: registered_tools
                .iter()
                .map(|tool| runtime_tool_dto(tool, &descriptor_by_id))
                .collect(),
            conflicts: conflicts.iter().map(runtime_tool_conflict_dto).collect(),
            internal_actions: internal_actions
                .iter()
                .map(|action| runtime_internal_action_dto(action, &descriptors))
                .collect(),
            capability_summary,
        })
    }

    fn capability_binding(&self, session_query: Option<&str>) -> Result<SessionBinding> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        Ok(binding)
    }

    async fn capability_report(&self, binding: &SessionBinding) -> Result<CapabilityLoadReport> {
        let tools = build_engine_manager(&binding.project_path, &binding.config)
            .await?
            .list_tools();
        Ok(
            FileCapabilityRegistry::load(binding.config.capabilities.directory.as_deref(), &tools)
                .report()
                .clone(),
        )
    }

    async fn update_capability_manifest(
        &self,
        session_query: Option<&str>,
        id: &str,
        status: CapabilityStatus,
        trust_level: CapabilityTrustLevel,
        confirmed: bool,
        reason: &str,
    ) -> Result<CapabilityMutationDto> {
        let binding = self.capability_binding(session_query)?;
        let root = capability_root_required(&binding.config)?;
        let tools = build_engine_manager(&binding.project_path, &binding.config)
            .await?
            .list_tools();
        let registry = FileCapabilityRegistry::load(Some(&root), &tools);
        let capability = registry
            .inspect(id)
            .with_context(|| format!("capability not found: {id}"))?;
        promotion_allowed(&CapabilityPromotionDecision {
            capability_id: id.to_owned(),
            from_status: capability.manifest.status,
            to_status: status,
            confirmed,
            reason: reason.to_owned(),
        })
        .map_err(anyhow::Error::msg)?;
        let manifest_path = safe_capability_manifest_path(&root, &capability.manifest_path)?;
        write_capability_status(&manifest_path, status, trust_level)?;
        let report = self.capability_report(&binding).await?;
        Ok(CapabilityMutationDto {
            id: id.to_owned(),
            status: capability_status_name(status).to_owned(),
            trust_level: capability_trust_level_name(trust_level).to_owned(),
            library: capability_library_dto(&binding.config, &report),
        })
    }

    async fn send_message_preflight(
        &self,
        input: SendMessageInput,
        sequence: &mut u64,
        preflight: SendMessagePreflight,
        append_user_message: bool,
    ) -> Result<()> {
        let SendMessagePreflight {
            session_id,
            binding,
            run_id,
            cancel,
            run_lane_id,
            started_at,
        } = preflight;
        let orchestrator = DesktopRunOrchestrator::new(DesktopRunOrchestratorDeps {
            project_path: binding.project_path.clone(),
            event_sink: self.inner.events.clone(),
        });
        let orchestrator_context = orchestrator.build_context(session_id.clone(), run_id.clone());
        let orchestrator_command = orchestrator.build_command(&input);
        let preflight_services = crate::runtime::PreflightServices {
            session_store: binding.session_store.clone(),
            config: binding.config.clone(),
        };
        let preflight = async {
            let _orchestrator_command = orchestrator_command;
            self.emit_agent_status(
                &binding.session_store,
                &run_id,
                &session_id,
                sequence,
                AgentStatusPhase::Queued,
                "Run queued",
                "queued",
                false,
                AgentStatusSource::Runtime,
                started_at,
                None,
            )
            .await?;
            self.set_active_run_phase(&session_id, run_lane_id, AgentStatusPhase::Preparing);
            eprintln!(
                "[opend-desktop] preflight.started session={} run_id={} lane_id={}",
                session_id.as_str(),
                run_id.as_str(),
                run_lane_id
            );

            self.emit_agent_status(
                &binding.session_store,
                &run_id,
                &session_id,
                sequence,
                AgentStatusPhase::Preparing,
                "Staging attachments",
                "staging_attachments",
                false,
                AgentStatusSource::Runtime,
                started_at,
                None,
            )
            .await?;
            let prepared_run = orchestrator
                .prepare_run(&orchestrator_context, &input, &preflight_services)
                .await?;
            let attachments = prepared_run.attachments;

            self.emit_agent_status(
                &binding.session_store,
                &run_id,
                &session_id,
                sequence,
                AgentStatusPhase::Preparing,
                "Loading tools",
                "loading_tools",
                false,
                AgentStatusSource::Runtime,
                started_at,
                None,
            )
            .await?;
            let tools =
                Arc::new(build_engine_manager(&binding.project_path, &binding.config).await?);
            let tool_definitions = tools.list_tools();

            self.emit_agent_status(
                &binding.session_store,
                &run_id,
                &session_id,
                sequence,
                AgentStatusPhase::Preparing,
                "Checking model readiness",
                "checking_model_readiness",
                false,
                AgentStatusSource::Runtime,
                started_at,
                None,
            )
            .await?;
            ensure_model_ready_for_run(&binding.project_path, &binding.config, &tool_definitions)
                .await?;

            self.emit_agent_status(
                &binding.session_store,
                &run_id,
                &session_id,
                sequence,
                AgentStatusPhase::Preparing,
                "Initializing model",
                "building_model_provider",
                false,
                AgentStatusSource::Runtime,
                started_at,
                None,
            )
            .await?;
            let model = build_model_gateway(&binding.project_path, &binding.config).await?;
            let _prepared_model_name = prepared_run.model_name;
            let _prepared_tool_count_hint = prepared_run.tool_count_hint;

            self.set_active_run_phase(&session_id, run_lane_id, AgentStatusPhase::RunStarting);
            self.emit_agent_status(
                &binding.session_store,
                &run_id,
                &session_id,
                sequence,
                AgentStatusPhase::RunStarting,
                "Starting runtime",
                "spawning_runtime",
                false,
                AgentStatusSource::Runtime,
                started_at,
                None,
            )
            .await?;

            let permission_engine = self.permission_engine_for_binding(&binding, &session_id);

            let runtime = AgentRuntime::new(
                model,
                Arc::new(binding.session_store.clone()),
                tools,
                permission_engine,
                self.inner.events.clone(),
                build_runtime_config(&binding.config),
            );

            let request = RunAgentRequest {
                session_id: session_id.clone(),
                project_root: binding.project_path.display().to_string(),
                input: input.message,
                attachments,
                run_id: Some(run_id.clone()),
                sequence_start: Some(*sequence),
            };
            let session_store = binding.session_store.clone();
            let events = self.inner.events.clone();
            let inner = self.inner.clone();
            tokio::spawn(run_agent_task(RunAgentTask {
                runtime,
                request,
                cancel,
                project_path: binding.project_path.clone(),
                config: binding.config.clone(),
                session_store,
                events,
                session_id: session_id.clone(),
                run_lane_id,
                append_user_message,
                inner,
            }));
            eprintln!(
                "[opend-desktop] runtime.spawned session={} run_id={} lane_id={} elapsed_ms={}",
                session_id.as_str(),
                run_id.as_str(),
                run_lane_id,
                started_at.elapsed().as_millis()
            );
            Ok::<(), anyhow::Error>(())
        };

        match preflight.await {
            Ok(()) => Ok(()),
            Err(error) => {
                eprintln!(
                    "[opend-desktop] preflight.failed session={} run_id={} lane_id={} error={}",
                    session_id.as_str(),
                    run_id.as_str(),
                    run_lane_id,
                    error
                );
                let details = error.to_string();
                self.emit_agent_status(
                    &binding.session_store,
                    &run_id,
                    &session_id,
                    sequence,
                    AgentStatusPhase::RecoverableInterrupted,
                    "Failed to start run; current session was preserved",
                    "preflight_failed",
                    true,
                    AgentStatusSource::Runtime,
                    started_at,
                    Some(details.clone()),
                )
                .await?;
                let error_event = self
                    .emit_runtime_event(
                        &binding.session_store,
                        &run_id,
                        &session_id,
                        sequence,
                        EventPayload::Error(ErrorPayload {
                            error: details.clone(),
                            envelope: Some(ErrorEnvelope::new(ErrorCode::Runtime, details.clone())),
                        }),
                    )
                    .await?;
                self.emit_runtime_event(
                    &binding.session_store,
                    &run_id,
                    &session_id,
                    sequence,
                    EventPayload::RunActivity(error_activity_payload(
                        &run_id,
                        RunActivityStatus::Failed,
                        "Run failed",
                        &details,
                        vec![error_event.id.clone()],
                    )),
                )
                .await?;
                Err(error)
            }
        }
    }

    async fn stop_generation(&self, session_id: Option<&str>) -> Result<()> {
        let target_session = match session_id {
            Some(raw) => Some(SessionId::from(raw)),
            None => self.inner.current_session.lock().unwrap().clone(),
        };
        let Some(sid) = target_session else {
            eprintln!("[opend-desktop] cmd=stop_generation target_session=<none>");
            return Ok(());
        };
        let target = sid.as_str().to_owned();
        let lane = self.cancel_active_run_lane(&sid);
        if let Some(lane) = lane.as_ref() {
            eprintln!(
                "[opend-desktop] cmd=stop_generation target_session={} cancelled=true lane_id={}",
                target, lane.lane_id
            );
        } else {
            eprintln!(
                "[opend-desktop] cmd=stop_generation target_session={} cancelled=false",
                target
            );
        }
        self.inner
            .permission_hub
            .deny_pending_for_session(&sid, "generation stopped");
        let (session_id, binding) = self.require_session_binding(Some(sid.as_str()))?;
        let session = binding.session_store.load(&session_id)?;
        if let Some(run_id) =
            task_run_cancel_target(&session, lane.as_ref().map(|lane| &lane.run_id))
        {
            self.append_task_run_cancelled(
                &binding,
                &session_id,
                &run_id,
                "user stopped generation".to_owned(),
            )
            .await?;
        }
        Ok(())
    }

    fn cancel_active_run_lane(&self, session_id: &SessionId) -> Option<ActiveRunLane> {
        let lane = self.inner.active_runs.lock().unwrap().remove(session_id);
        if let Some(lane) = lane.as_ref() {
            lane.cancel.cancel();
        }
        lane
    }

    async fn ensure_session(&self, session_query: Option<&str>) -> Result<SessionId> {
        if let Some((id, _binding)) = self.resolve_session_binding(session_query)? {
            return Ok(id);
        }
        let id = self.new_session().await?;
        Ok(SessionId::from(id.as_str()))
    }

    async fn list_files(
        &self,
        session_query: Option<&str>,
        path: Option<&str>,
    ) -> Result<Vec<FileEntryDto>> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let tools = build_engine_manager(&binding.project_path, &binding.config).await?;
        let entries = tools
            .list_workspace_files(path)
            .map_err(|error| anyhow::anyhow!(error))?;
        Ok(entries
            .into_iter()
            .map(|entry| FileEntryDto {
                name: entry.name,
                path: entry.path,
                directory: entry.directory,
            })
            .collect())
    }

    async fn search_files(
        &self,
        session_query: Option<&str>,
        query: &str,
    ) -> Result<Vec<FileEntryDto>> {
        if query.len() < 2 {
            return Ok(Vec::new());
        }
        let (_, binding) = self.binding_for_scope(session_query)?;
        let tools = build_engine_manager(&binding.project_path, &binding.config).await?;
        let entries = tools
            .search_workspace_entries(query)
            .map_err(|error| anyhow::anyhow!(error))?;
        Ok(entries
            .into_iter()
            .map(|entry| FileEntryDto {
                name: entry.name,
                path: entry.path,
                directory: entry.directory,
            })
            .collect())
    }

    async fn read_file(&self, session_query: Option<&str>, path: &str) -> Result<FileContentDto> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let tools = build_engine_manager(&binding.project_path, &binding.config).await?;
        let content = tools
            .read_workspace_file(path)
            .map_err(|error| anyhow::anyhow!(error))?;
        Ok(FileContentDto {
            path: content.path,
            content: content.content,
            hash: content.hash,
        })
    }

    async fn read_artifact(
        &self,
        session_query: Option<&str>,
        uri: &str,
        offset: u64,
        limit: usize,
    ) -> Result<ArtifactReadDto> {
        let (session_id, binding) = self.require_session_binding(session_query)?;
        let read = binding
            .session_store
            .read_artifact(&session_id, uri, offset, limit)?;
        Ok(artifact_read_dto(read))
    }

    async fn preview_diff(
        &self,
        session_query: Option<&str>,
        path: &str,
        content: &str,
    ) -> Result<DiffPreviewDto> {
        let request = MutationApplyRequest {
            path: path.to_owned(),
            mutation: MutationOperation::Write {
                content: content.to_owned(),
            },
            expected_hash: None,
            context_lines: Some(3),
        };
        let preview = self.preview_mutation(session_query, &request).await?;
        Ok(DiffPreviewDto {
            path: path.to_owned(),
            diff: preview.diff,
        })
    }

    async fn preview_mutation(
        &self,
        session_query: Option<&str>,
        request: &MutationApplyRequest,
    ) -> Result<MutationPreview> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let tools = build_engine_manager(&binding.project_path, &binding.config).await?;
        tools
            .preview_mutation_request(request)
            .map_err(|error| anyhow::anyhow!(error))
    }

    async fn apply_mutation(
        &self,
        session_query: Option<&str>,
        request: &MutationApplyRequest,
    ) -> Result<MutationApplyResult> {
        let (session_id, binding) = self.require_session_binding(session_query)?;
        let tools = build_engine_manager(&binding.project_path, &binding.config).await?;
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
            mode: binding.config.permissions.mode,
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
                "session_id": session_id.as_str(),
                "project_root": binding.project_path.display().to_string(),
                "mutation": &request.mutation,
                "before_hash": preview.before_hash,
                "after_hash": preview.after_hash,
            }),
        };
        let permission_engine = DesktopPermissionEngine::for_session(
            self.inner.permission_hub.clone(),
            session_id.as_str().to_owned(),
            binding.project_path.display().to_string(),
            binding.config.permissions.mode,
            binding.config.permissions.authorization_level,
            binding.config.permissions.auto_allow.clone(),
            binding.config.permissions.rules.clone(),
        );
        // Only surface the permission event to the UI when a human decision
        // is actually required. Auto-resolved permissions (full authorization,
        // mode-based auto-approve, rules, session-allow, auto-allow list) resolve
        // without emitting the event to avoid a one-frame dialog flicker.
        if permission_engine.needs_user_prompt(&permission_request) {
            self.emit_runtime_event(
                &binding.session_store,
                &run_id,
                &session_id,
                &mut sequence,
                EventPayload::PermissionRequest(permission_request.clone()),
            )
            .await?;
        }
        let resolution = permission_engine.check(permission_request.clone()).await;
        let decision = resolution.decision;
        let record =
            permission_decision_record(&permission_request, &resolution, &run_id, &session_id);
        self.emit_runtime_event(
            &binding.session_store,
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

        let session = binding.session_store.load(&session_id)?;
        let checkpoint = binding
            .session_store
            .create_checkpoint_with_workspace_snapshot(
                &session,
                "pre-file-save",
                CheckpointTrigger::PreEdit,
                format!("before saving {}", request.path),
                &binding.project_path,
                &[WorkspaceSnapshotRequest {
                    path: request.path.clone(),
                    restore_expected_hash: Some(preview.after_hash.clone()),
                    restore_expected_exists: Some(true),
                }],
            )?;
        self.emit_runtime_event(
            &binding.session_store,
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
            &binding.session_store,
            &run_id,
            &session_id,
            &mut sequence,
            EventPayload::EngineCallFinished(EngineCallFinishedPayload {
                engine_call_id: ToolCallId::new(),
                result: EngineResult::ok(result.output.clone())
                    .with_file_change(result.file_change.clone()),
            }),
        )
        .await?;
        Ok(result)
    }

    async fn save_file(
        &self,
        session_query: Option<&str>,
        path: &str,
        content: &str,
        expected_hash: Option<&str>,
    ) -> Result<()> {
        let request = MutationApplyRequest {
            path: path.to_owned(),
            mutation: MutationOperation::Write {
                content: content.to_owned(),
            },
            expected_hash: non_empty_expected_hash(expected_hash),
            context_lines: Some(3),
        };
        self.apply_mutation(session_query, &request)
            .await
            .map(|_| ())
    }

    /// Write a file from the file-panel editor through the shared mutation
    /// pipeline. The user explicitly chose to edit this file, so no
    /// confirmation dialog is required.
    ///
    /// Path safety (traversal check) and optional hash validation are
    /// still enforced so that stale or malicious writes are rejected.
    async fn direct_save_file(
        &self,
        session_query: Option<&str>,
        path: &str,
        content: &str,
        expected_hash: Option<&str>,
    ) -> Result<FileContentDto> {
        let (session_id, binding) = self.require_session_binding(session_query)?;
        let request = MutationApplyRequest {
            path: path.to_owned(),
            mutation: MutationOperation::Write {
                content: content.to_owned(),
            },
            expected_hash: non_empty_expected_hash(expected_hash),
            context_lines: Some(3),
        };

        let tools = build_engine_manager(&binding.project_path, &binding.config).await?;
        let preview = tools
            .preview_mutation_request(&request)
            .map_err(|error| anyhow::anyhow!(error))?;
        let run_id = RunId::new();
        let mut sequence = 1u64;

        let session = binding.session_store.load(&session_id)?;
        let checkpoint = binding
            .session_store
            .create_checkpoint_with_workspace_snapshot(
                &session,
                "pre-file-save",
                CheckpointTrigger::PreEdit,
                format!("before saving {}", request.path),
                &binding.project_path,
                &[WorkspaceSnapshotRequest {
                    path: request.path.clone(),
                    restore_expected_hash: Some(preview.after_hash.clone()),
                    restore_expected_exists: Some(true),
                }],
            )?;
        self.emit_runtime_event(
            &binding.session_store,
            &run_id,
            &session_id,
            &mut sequence,
            EventPayload::CheckpointCreated(CheckpointCreatedPayload {
                checkpoint_id: checkpoint.metadata.id,
            }),
        )
        .await?;

        let result = tools
            .apply_mutation_request(&request)
            .map_err(|error| anyhow::anyhow!(error))?;
        self.emit_runtime_event(
            &binding.session_store,
            &run_id,
            &session_id,
            &mut sequence,
            EventPayload::EngineCallFinished(EngineCallFinishedPayload {
                engine_call_id: ToolCallId::new(),
                result: EngineResult::ok(result.output).with_file_change(result.file_change),
            }),
        )
        .await?;
        self.read_file(Some(session_id.as_str()), path).await
    }

    async fn emit_runtime_event(
        &self,
        session_store: &ConfiguredSessionStore,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        payload: EventPayload,
    ) -> Result<RuntimeEvent> {
        let pipeline = crate::runtime::RuntimeEventPipeline::new(
            session_store.clone(),
            self.inner.events.clone(),
            redacted_event,
        );
        pipeline.emit(run_id, session_id, sequence, payload).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn emit_agent_status(
        &self,
        session_store: &ConfiguredSessionStore,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        phase: AgentStatusPhase,
        summary: &str,
        stage: &str,
        recoverable: bool,
        source: AgentStatusSource,
        started_at: Instant,
        details: Option<String>,
    ) -> Result<()> {
        self.emit_runtime_event(
            session_store,
            run_id,
            session_id,
            sequence,
            EventPayload::AgentStatus(AgentStatusPayload {
                phase,
                summary: summary.to_owned(),
                recoverable,
                source,
                stage: Some(stage.to_owned()),
                run_id: Some(run_id.clone()),
                session_id: Some(session_id.clone()),
                elapsed_ms: Some(started_at.elapsed().as_millis() as u64),
                details,
            }),
        )
        .await?;
        Ok(())
    }

    fn set_active_run_phase(
        &self,
        session_id: &SessionId,
        run_lane_id: u64,
        phase: AgentStatusPhase,
    ) {
        let mut runs = self.inner.active_runs.lock().unwrap();
        if let Some(lane) = runs.get_mut(session_id) {
            if lane.lane_id == run_lane_id {
                lane.phase = phase;
            }
        }
    }

    fn revert_checkpoint(&self, session_query: Option<&str>, id: &str) -> Result<String> {
        let (session_id, binding) = self.require_session_binding(session_query)?;
        let checkpoint_id = CheckpointId::from(id);
        let session = binding
            .session_store
            .restore_checkpoint(&session_id, &checkpoint_id)?;
        Ok(session.id.as_str().to_owned())
    }

    fn update_settings(&self, input: SettingsInput) -> Result<DesktopAppState> {
        let session_query = input.session_id.as_deref();
        let (target_session_id, binding) = self.binding_for_scope(session_query)?;
        if input.run_mode.is_some()
            || input.permission_mode.is_some()
            || input.authorization_level.is_some()
        {
            persist_project_config(&binding.project_path, &input)?;
        }
        self.refresh_binding_after_config_write(target_session_id.as_ref(), &binding.project_path)?;
        let snapshot = self.snapshot_for_session(session_query)?;
        if let Some(session_id) = target_session_id.as_ref() {
            self.inner.permission_hub.set_session_policy(
                session_id.as_str(),
                snapshot.permission_mode,
                snapshot.authorization_level,
            );
        }
        Ok(snapshot)
    }

    fn provider_settings(
        &self,
        scope: ModelSettingsScope,
        session_query: Option<&str>,
    ) -> Result<ProviderSettingsSnapshot> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let paths = ConfigLoader::paths(Some(&binding.project_path))?;
        let path = model_settings_path(&paths, scope)?;
        let config = load_scoped_config(&path)?;
        Ok(build_provider_settings_snapshot(
            scope, &paths, &path, &config,
        ))
    }

    fn builtin_tool_settings(
        &self,
        scope: ModelSettingsScope,
        session_query: Option<&str>,
    ) -> Result<BuiltInToolSettingsSnapshot> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let paths = ConfigLoader::paths(Some(&binding.project_path))?;
        let path = model_settings_path(&paths, scope)?;
        let config = load_scoped_config(&path)?;
        Ok(build_builtin_tool_settings_snapshot(
            scope, &paths, &path, &config,
        ))
    }

    fn dynamic_tool_settings(
        &self,
        scope: ModelSettingsScope,
        session_query: Option<&str>,
    ) -> Result<DynamicToolSettingsSnapshot> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let paths = ConfigLoader::paths(Some(&binding.project_path))?;
        let path = model_settings_path(&paths, scope)?;
        let config = load_scoped_config(&path)?;
        Ok(build_dynamic_tool_settings_snapshot(
            scope, &paths, &path, &config,
        ))
    }

    async fn search_status(&self, session_query: Option<&str>) -> Result<Value> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        search_status_report(&binding.project_path, &binding.config).await
    }

    async fn save_provider_settings(
        &self,
        input: ProviderSettingsInput,
    ) -> Result<DesktopAppState> {
        let session_query = input.session_id.as_deref();
        let (target_session_id, binding) = self.binding_for_scope(session_query)?;
        persist_provider_settings(&binding.project_path, &input)?;
        self.refresh_binding_after_config_write(target_session_id.as_ref(), &binding.project_path)?;
        self.snapshot_for_session(session_query)
    }

    async fn save_builtin_tool_settings(
        &self,
        input: BuiltInToolSettingsInput,
    ) -> Result<DesktopAppState> {
        let session_query = input.session_id.as_deref();
        let (target_session_id, binding) = self.binding_for_scope(session_query)?;
        persist_builtin_tool_settings(&binding.project_path, &input)?;
        self.refresh_binding_after_config_write(target_session_id.as_ref(), &binding.project_path)?;
        self.snapshot_for_session(session_query)
    }

    async fn save_dynamic_tool_settings(
        &self,
        input: DynamicToolSettingsInput,
    ) -> Result<DesktopAppState> {
        let session_query = input.session_id.as_deref();
        let (target_session_id, binding) = self.binding_for_scope(session_query)?;
        let settings = DynamicToolSettings::from(&input.settings);
        validate_dynamic_tool_settings_for_project(&binding.project_path, &settings)?;
        persist_dynamic_tool_settings(&binding.project_path, &input)?;
        self.refresh_binding_after_config_write(target_session_id.as_ref(), &binding.project_path)?;
        self.snapshot_for_session(session_query)
    }

    fn validate_generated_tools_root(&self, input: ValidateGeneratedToolsRootInput) -> Result<()> {
        let (_, binding) = self.binding_for_scope(input.session_id.as_deref())?;
        let settings = DynamicToolSettings::from(&input.settings);
        validate_dynamic_tool_settings_for_project(&binding.project_path, &settings)
    }

    fn cleanup_generated_tools(&self, session_query: Option<&str>) -> Result<CleanupReport> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let settings = binding.config.tools.dynamic;
        let validator = GeneratedToolsPathValidator::new(
            &binding.project_path,
            &settings.generated_tools_root_path,
            false,
        )?;
        Ok(cleanup_expired_temporary_tools(
            &validator,
            settings.temporary_tool_ttl_hours,
        )?)
    }

    async fn test_provider_settings(
        &self,
        input: ProviderSettingsInput,
    ) -> Result<ProviderSettingsTestResult> {
        let (_, binding) = self.binding_for_scope(input.session_id.as_deref())?;
        let project_path = binding.project_path;
        let mut config = binding.config;
        apply_provider_settings(&mut config, &input);
        let provider = build_model_gateway(&project_path, &config).await?;
        let tools = build_engine_manager(&project_path, &config)
            .await?
            .list_tools();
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
                self.save_last_error(None, &error.to_string())?;
                Err(error.into())
            }
        }
    }

    async fn set_active_model(&self, input: SetActiveModelInput) -> Result<DesktopAppState> {
        let session_query = input.session_id.as_deref();
        let (target_session_id, binding) = self.binding_for_scope(session_query)?;
        set_project_config_string(
            &binding.project_path,
            "model.active_provider",
            &input.provider,
        )?;
        set_project_config_string(&binding.project_path, "model.active_model", &input.model)?;
        self.refresh_binding_after_config_write(target_session_id.as_ref(), &binding.project_path)?;
        self.snapshot_for_session(session_query)
    }

    async fn model_diagnostics(&self) -> Result<ModelDiagnosticReport> {
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let config = self.inner.config.lock().unwrap().clone();
        let credential_source = credential_source(&project_path, &config).await;
        let tools = build_engine_manager(&project_path, &config)
            .await?
            .list_tools();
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
            *self.inner.config.lock().unwrap() = config;
        }
        self.model_diagnostics().await
    }

    fn explain_error(&self, text: &str) -> Result<ErrorDiagnostic> {
        self.save_last_error(None, text)?;
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let paths = ConfigLoader::paths(Some(&project_path))?;
        // unicode trigger removed
        Ok(explain_error_text(
            &redact_text(text),
            None,
            Some(paths.global.display().to_string()),
        ))
    }

    fn get_task_plan(&self, session_query: Option<&str>) -> Result<Option<TaskPlanDto>> {
        let Some((session_id, binding)) = self.resolve_session_binding(session_query)? else {
            return Ok(None);
        };
        Ok(binding
            .session_store
            .load(&session_id)?
            .plan
            .as_ref()
            .map(|plan| task_plan_dto(&session_id, plan)))
    }

    async fn append_plan_action(
        &self,
        binding: &SessionBinding,
        session_id: &SessionId,
        action: opend_app::plan_actions::PlanAction,
    ) -> Result<Vec<RuntimeEvent>> {
        let events = action.append(&binding.session_store, session_id).await?;
        for event in &events {
            EventTransport::publish(self.inner.events.as_ref(), event.clone()).await?;
        }
        Ok(events)
    }

    async fn append_task_run_failed(
        &self,
        binding: &SessionBinding,
        session_id: &SessionId,
        run_id: &RunId,
        message: String,
    ) -> Result<()> {
        self.append_plan_action(
            binding,
            session_id,
            opend_app::plan_actions::PlanAction {
                run_id: run_id.clone(),
                payloads: vec![EventPayload::TaskRunFailed(TaskRunTerminalPayload {
                    run_id: run_id.clone(),
                    status: TaskRunStatus::Failed,
                    message: Some(message),
                })],
            },
        )
        .await?;
        Ok(())
    }

    async fn append_task_run_cancelled(
        &self,
        binding: &SessionBinding,
        session_id: &SessionId,
        run_id: &RunId,
        message: String,
    ) -> Result<()> {
        self.append_plan_action(
            binding,
            session_id,
            opend_app::plan_actions::PlanAction {
                run_id: run_id.clone(),
                payloads: vec![EventPayload::TaskRunCancelled(TaskRunTerminalPayload {
                    run_id: run_id.clone(),
                    status: TaskRunStatus::Cancelled,
                    message: Some(message),
                })],
            },
        )
        .await?;
        Ok(())
    }

    fn ensure_no_active_run(&self, session_id: &SessionId) -> Result<()> {
        if self
            .inner
            .active_runs
            .lock()
            .unwrap()
            .contains_key(session_id)
        {
            anyhow::bail!("session already has an active run");
        }
        Ok(())
    }

    async fn run_shared_task_run_action(
        &self,
        session_query: Option<&str>,
        run_id: String,
        action: SharedTaskRunAction,
        resume_intent: Option<RuntimeResumeIntent>,
        cancel_run: bool,
    ) -> Result<TaskRunActionResultDto> {
        let (session_id, binding) = self.require_session_binding(session_query)?;
        if resume_intent.is_some() {
            self.ensure_no_active_run(&session_id)?;
        }
        let session = binding.session_store.load(&session_id)?;
        let submitted =
            submit_shared_task_run_action(&session, SharedSubmitTaskRunAction { run_id, action })?;
        self.finish_shared_task_run_action(
            binding,
            session_id,
            submitted,
            resume_intent,
            cancel_run,
        )
        .await
    }

    async fn finish_shared_task_run_action(
        &self,
        binding: SessionBinding,
        session_id: SessionId,
        submitted: SharedSubmittedTaskRunAction,
        resume_intent: Option<RuntimeResumeIntent>,
        cancel_run: bool,
    ) -> Result<TaskRunActionResultDto> {
        match submitted {
            SharedSubmittedTaskRunAction::Append(action) => {
                let run_id = action.run_id.clone();
                if cancel_run {
                    self.cancel_active_run_lane(&session_id);
                    self.inner
                        .permission_hub
                        .deny_pending_for_session(&session_id, "task run cancelled");
                }
                self.append_plan_action(&binding, &session_id, action)
                    .await?;
                let session = binding.session_store.load(&session_id)?;
                let plan = session
                    .plan
                    .as_ref()
                    .map(|plan| task_plan_dto(&session_id, plan));
                if let Some(intent) = resume_intent {
                    let plan = session.plan.as_ref().ok_or_else(|| {
                        anyhow::anyhow!("task plan projection missing after run action")
                    })?;
                    self.resume_runtime_after_action(&binding, &session_id, &run_id, intent, plan)
                        .await?;
                }
                Ok(TaskRunActionResultDto {
                    session_id: session_id.as_str().to_owned(),
                    run_id: run_id.as_str().to_owned(),
                    plan,
                })
            }
            SharedSubmittedTaskRunAction::ResumePlan { run_id, .. } => {
                let session = binding.session_store.load(&session_id)?;
                let plan = session
                    .plan
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("task plan projection missing before resume"))?;
                let plan_dto = task_plan_dto(&session_id, plan);
                let intent = resume_intent.unwrap_or(RuntimeResumeIntent::PlanGoal {
                    failure_prefix: None,
                });
                self.resume_runtime_after_action(&binding, &session_id, &run_id, intent, plan)
                    .await?;
                Ok(TaskRunActionResultDto {
                    session_id: session_id.as_str().to_owned(),
                    run_id: run_id.as_str().to_owned(),
                    plan: Some(plan_dto),
                })
            }
        }
    }

    async fn resume_runtime_after_action(
        &self,
        binding: &SessionBinding,
        session_id: &SessionId,
        run_id: &RunId,
        intent: RuntimeResumeIntent,
        plan: &TaskPlan,
    ) -> Result<()> {
        let input = SendMessageInput {
            session_id: Some(session_id.as_str().to_owned()),
            message: intent.message(plan),
            attachments: Vec::new(),
        };
        if let Err(error) = self
            .start_runtime_run(
                input,
                session_id.clone(),
                binding.clone(),
                run_id.clone(),
                false,
            )
            .await
        {
            if is_active_run_error(&error) {
                return Err(error);
            }
            if let Some(prefix) = intent.failure_prefix() {
                self.append_task_run_failed(
                    binding,
                    session_id,
                    run_id,
                    format!("{prefix}: {error}"),
                )
                .await?;
            }
            return Err(error);
        }
        Ok(())
    }

    async fn approve_task_plan(
        &self,
        session_query: Option<&str>,
        expected_plan_id: Option<&str>,
        expected_revision: Option<u64>,
    ) -> Result<TaskPlanDto> {
        let expected_plan_id =
            expected_plan_id.ok_or_else(|| anyhow::anyhow!("plan_id is required for approval"))?;
        let expected_revision = expected_revision
            .ok_or_else(|| anyhow::anyhow!("revision is required for approval"))?;
        let (session_id, binding) = self.require_session_binding(session_query)?;
        let session = binding.session_store.load(&session_id)?;
        let run_id = current_plan_run_id(&session, &session_id)?;
        let submitted = submit_shared_task_run_action(
            &session,
            SharedSubmitTaskRunAction {
                run_id,
                action: SharedTaskRunAction::ApprovePlan {
                    plan_id: expected_plan_id.to_owned(),
                    revision: expected_revision,
                    note: None,
                },
            },
        )?;
        let result = self
            .finish_shared_task_run_action(binding, session_id, submitted, None, false)
            .await?;
        result
            .plan
            .ok_or_else(|| anyhow::anyhow!("approved task plan projection missing"))
    }

    async fn reject_task_plan(&self, input: RejectTaskPlanInput) -> Result<TaskPlanDto> {
        let (session_id, binding) = self.require_session_binding(input.session_id.as_deref())?;
        let session = binding.session_store.load(&session_id)?;
        let run_id = current_plan_run_id(&session, &session_id)?;
        let submitted = submit_shared_task_run_action(
            &session,
            SharedSubmitTaskRunAction {
                run_id,
                action: SharedTaskRunAction::RejectPlan {
                    plan_id: input.plan_id,
                    revision: input.revision,
                    note: input.note,
                },
            },
        )?;
        let result = self
            .finish_shared_task_run_action(binding, session_id, submitted, None, false)
            .await?;
        result
            .plan
            .ok_or_else(|| anyhow::anyhow!("rejected task plan projection missing"))
    }

    async fn submit_clarification(&self, input: SubmitPlanClarificationInput) -> Result<()> {
        self.submit_clarification_and_resume(input, None)
            .await
            .map(|_| ())
    }

    async fn submit_clarification_and_resume(
        &self,
        input: SubmitPlanClarificationInput,
        expected_run_id: Option<&str>,
    ) -> Result<TaskRunActionResultDto> {
        let message = input.response.trim().to_owned();
        let runtime_message = if message.is_empty() {
            input
                .responses
                .iter()
                .map(|item| item.response_text.trim())
                .filter(|item| !item.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n")
        } else {
            message.clone()
        };
        let session_id = self.ensure_session(input.session_id.as_deref()).await?;
        self.ensure_no_active_run(&session_id)?;
        let (_, binding) = self.require_session_binding(Some(session_id.as_str()))?;
        let session = binding.session_store.load(&session_id)?;
        let run_id = expected_run_id
            .map(ToOwned::to_owned)
            .map(Ok)
            .unwrap_or_else(|| current_plan_run_id(&session, &session_id))?;
        let submitted = submit_shared_task_run_action(
            &session,
            SharedSubmitTaskRunAction {
                run_id,
                action: SharedTaskRunAction::SubmitClarification {
                    plan_id: input.plan_id,
                    revision: input.revision,
                    clarification_id: input.clarification_id,
                    response: message,
                    responses: input
                        .responses
                        .into_iter()
                        .map(PlanClarificationResponseItemInput::into_protocol)
                        .collect(),
                },
            },
        )?;
        self.finish_shared_task_run_action(
            binding,
            session_id,
            submitted,
            Some(RuntimeResumeIntent::Message {
                message: runtime_message,
                failure_prefix: Some("failed to resume clarified plan"),
            }),
            false,
        )
        .await
    }

    async fn submit_task_run_action(
        &self,
        input: SubmitTaskRunActionInput,
    ) -> Result<TaskRunActionResultDto> {
        let resume_intent = match &input.action {
            TaskRunActionInput::ApprovePlan { .. } => Some(RuntimeResumeIntent::PlanGoal {
                failure_prefix: Some("failed to resume approved plan"),
            }),
            TaskRunActionInput::SubmitClarification {
                response,
                responses,
                ..
            } => {
                let message = response.trim().to_owned();
                let message = if message.is_empty() {
                    responses
                        .iter()
                        .map(|item| item.response_text.trim())
                        .filter(|item| !item.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n\n")
                } else {
                    message
                };
                Some(RuntimeResumeIntent::Message {
                    message,
                    failure_prefix: Some("failed to resume clarified plan"),
                })
            }
            TaskRunActionInput::SelectOption { option_label, .. } => {
                Some(RuntimeResumeIntent::Message {
                    message: option_label.trim().to_owned(),
                    failure_prefix: Some("failed to resume clarified plan"),
                })
            }
            TaskRunActionInput::RetryFailedStep { .. } => Some(RuntimeResumeIntent::PlanGoal {
                failure_prefix: Some("failed to retry plan step"),
            }),
            TaskRunActionInput::ResumePlan { .. } => Some(RuntimeResumeIntent::PlanGoal {
                failure_prefix: None,
            }),
            TaskRunActionInput::RejectPlan { .. }
            | TaskRunActionInput::RequestChanges { .. }
            | TaskRunActionInput::CancelRun { .. } => None,
        };
        let cancel_run = matches!(&input.action, TaskRunActionInput::CancelRun { .. });
        self.run_shared_task_run_action(
            input.session_id.as_deref(),
            input.run_id,
            input.action.into_shared(),
            resume_intent,
            cancel_run,
        )
        .await
    }

    async fn resume_task_plan(&self, input: ResumeTaskPlanInput) -> Result<()> {
        let session_id = self.ensure_session(input.session_id.as_deref()).await?;
        let (_, binding) = self.require_session_binding(Some(session_id.as_str()))?;
        let session = binding.session_store.load(&session_id)?;
        let plan = session
            .plan
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("no task plan for session {}", session_id.as_str()))?;
        if plan.id.as_str() != input.plan_id {
            anyhow::bail!(
                "stale task plan resume: expected plan {}, found {}",
                input.plan_id,
                plan.id.as_str()
            );
        }
        if plan.revision != input.revision {
            anyhow::bail!(
                "stale task plan resume: expected revision {}, found {}",
                input.revision,
                plan.revision
            );
        }
        if !plan.approved_by_user || plan.status != TaskPlanLifecycleStatus::Approved {
            anyhow::bail!("task plan must be approved before execution");
        }

        let run_id = plan
            .run_id
            .clone()
            .ok_or_else(|| anyhow::anyhow!("task plan has no run_id"))?;
        let submitted = submit_shared_task_run_action(
            &session,
            SharedSubmitTaskRunAction {
                run_id: run_id.as_str().to_owned(),
                action: SharedTaskRunAction::ResumePlan {
                    plan_id: input.plan_id,
                    revision: input.revision,
                },
            },
        )?;
        self.finish_shared_task_run_action(
            binding,
            session_id,
            submitted,
            Some(RuntimeResumeIntent::PlanGoal {
                failure_prefix: None,
            }),
            false,
        )
        .await
        .map(|_| ())
    }

    async fn cancel_task_run(&self, input: CancelTaskRunInput) -> Result<TaskPlanDto> {
        let result = self
            .run_shared_task_run_action(
                input.session_id.as_deref(),
                input.run_id,
                SharedTaskRunAction::CancelRun {
                    plan_id: input.plan_id,
                    revision: input.revision,
                    reason: input.reason,
                },
                None,
                true,
            )
            .await?;
        result
            .plan
            .ok_or_else(|| anyhow::anyhow!("cancelled task plan projection missing"))
    }

    fn save_last_error(&self, session_query: Option<&str>, error: &str) -> Result<()> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        save_last_error_file(&binding.project_path, &binding.config, error)
    }

    async fn git_status(&self, session_query: Option<&str>) -> Result<opend_tools::GitStatus> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let git = GitService::new(&binding.project_path);
        git.status().await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_diff(
        &self,
        session_query: Option<&str>,
        path: Option<&str>,
        staged: bool,
    ) -> Result<opend_tools::GitDiffResult> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let git = GitService::new(&binding.project_path);
        git.diff(path, staged).await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_add(&self, session_query: Option<&str>, path: &str) -> Result<String> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let git = GitService::new(&binding.project_path);
        git.add(path).await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_commit(
        &self,
        session_query: Option<&str>,
        message: &str,
    ) -> Result<opend_tools::GitCommitResult> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let git = GitService::new(&binding.project_path);
        git.commit(message).await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_restore(
        &self,
        session_query: Option<&str>,
        path: &str,
        staged: bool,
    ) -> Result<String> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let git = GitService::new(&binding.project_path);
        git.restore(path, staged)
            .await
            .map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_log(&self, session_query: Option<&str>) -> Result<String> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let git = GitService::new(&binding.project_path);
        git.log(10).await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_log_entries(
        &self,
        session_query: Option<&str>,
        count: usize,
    ) -> Result<opend_tools::GitLogResult> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let git = GitService::new(&binding.project_path);
        git.log_entries(count).await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_show_diff(
        &self,
        session_query: Option<&str>,
        hash: &str,
    ) -> Result<opend_tools::GitDiffResult> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let git = GitService::new(&binding.project_path);
        git.show_diff(hash).await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_commit_files(
        &self,
        session_query: Option<&str>,
        hash: &str,
    ) -> Result<opend_tools::GitCommitDetail> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let git = GitService::new(&binding.project_path);
        git.commit_files(hash).await.map_err(|e| anyhow::anyhow!(e))
    }

    async fn git_show_file_diff(
        &self,
        session_query: Option<&str>,
        hash: &str,
        path: &str,
    ) -> Result<opend_tools::GitDiffResult> {
        let (_, binding) = self.binding_for_scope(session_query)?;
        let git = GitService::new(&binding.project_path);
        git.show_file_diff(hash, path)
            .await
            .map_err(|e| anyhow::anyhow!(e))
    }

    async fn generate_commit_message(&self, session_query: Option<&str>) -> Result<String> {
        let (target_session_id, binding) = self.binding_for_scope(session_query)?;
        let git = GitService::new(&binding.project_path);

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
        let model = build_model_gateway(&binding.project_path, &binding.config).await?;
        let request = ModelRequest::new(vec![opend_protocol::Message {
            role: opend_protocol::MessageRole::User,
            content: Some(prompt),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }]);

        let cancel = tokio_util::sync::CancellationToken::new();
        let session_id = target_session_id.unwrap_or_else(|| SessionId::from("desktop-git"));
        let mut stream = model
            .stream_model(
                ModelCallContext::new(
                    session_id,
                    RunId::new(),
                    "opend-desktop::generate_commit_message",
                    ModelCallPurpose::Summarization,
                ),
                request,
                cancel,
            )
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

fn non_empty_expected_hash(expected_hash: Option<&str>) -> Option<String> {
    expected_hash
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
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

fn artifact_read_dto(read: ArtifactRead) -> ArtifactReadDto {
    ArtifactReadDto {
        reference: read.reference,
        bytes_base64: read.bytes_base64,
        offset: read.offset,
        bytes_read: read.bytes_read,
        eof: read.eof,
    }
}

fn task_plan_dto(session_id: &SessionId, plan: &TaskPlan) -> TaskPlanDto {
    TaskPlanDto {
        session_id: session_id.as_str().to_owned(),
        id: plan.id.as_str().to_owned(),
        run_id: plan
            .run_id
            .as_ref()
            .map(|run_id| run_id.as_str().to_owned()),
        mode: plan.mode,
        status: plan.status,
        goal: plan.goal.clone(),
        summary: plan.summary.clone(),
        approval_required: plan.approval_required,
        approved_at: plan.approved_at.map(|value| value.to_rfc3339()),
        approved_by_user: plan.approved_by_user,
        revision: plan.revision,
        clarification: plan.clarification.clone(),
        updated_at: plan.updated_at.to_rfc3339(),
        steps: plan
            .steps
            .iter()
            .map(|step| TaskPlanStepDto {
                id: step.id,
                step_id: step.step_id.clone(),
                title: step.title.clone(),
                status: step.status,
                kind: step.kind,
                risk: step.risk,
                target_refs: step.target_refs.clone(),
                allowed_tool_groups: step.allowed_tool_groups.clone(),
                forbidden_tool_groups: step.forbidden_tool_groups.clone(),
                expected_effects: step.expected_effects.clone(),
                checkpoint_policy: step.checkpoint_policy,
                done_when: step.done_when.clone(),
                evidence: step.evidence.clone(),
            })
            .collect(),
    }
}

fn tail_lines(text: &str, tail: usize) -> Vec<&str> {
    let lines = text.lines().collect::<Vec<_>>();
    let start = lines.len().saturating_sub(tail);
    lines[start..].to_vec()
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
    let mut sequence = sequence;
    let run_id_for_activity = run_id.clone();
    let session_id_for_activity = session_id.clone();
    let event = redacted_event(RuntimeEvent::new(
        run_id.clone(),
        session_id.clone(),
        sequence,
        EventPayload::Error(ErrorPayload {
            error: message.clone(),
            envelope: Some(ErrorEnvelope::new(runtime_error_code(&error), message)),
        }),
    ));
    sequence += 1;
    session_store.append_event(event.clone()).await?;
    events.publish(event.clone()).await?;
    let activity = redacted_event(RuntimeEvent::new(
        run_id_for_activity.clone(),
        session_id_for_activity.clone(),
        sequence,
        EventPayload::RunActivity(error_activity_payload(
            &run_id_for_activity,
            RunActivityStatus::Failed,
            "Run failed",
            &event_error_detail(&event),
            vec![event.id.clone()],
        )),
    ));
    session_store.append_event(activity.clone()).await?;
    events.publish(activity).await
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
        .find(|event| event.run_id == run_id && runtime_event_is_terminal(event))
        .map(|event| event.event_type);
    Ok(Some((run_id, terminal_event)))
}

fn runtime_event_is_terminal(event: &RuntimeEvent) -> bool {
    if event.event_type.is_terminal() {
        return true;
    }
    matches!(
        &event.payload,
        EventPayload::RunActivity(payload)
            if payload.kind == RunActivityKind::FinalResponse
                && matches!(
                    payload.status,
                    RunActivityStatus::Succeeded
                        | RunActivityStatus::Failed
                        | RunActivityStatus::Blocked
                        | RunActivityStatus::Cancelled
                )
    )
}

fn task_run_cancel_target(
    session: &opend_protocol::Session,
    lane_run_id: Option<&RunId>,
) -> Option<RunId> {
    if let Some(run_id) = lane_run_id {
        if task_run_needs_cancel(session, run_id) {
            return Some(run_id.clone());
        }
    }
    if let Some(run_id) = session.active_run_id.as_ref() {
        if task_run_needs_cancel(session, run_id) {
            return Some(run_id.clone());
        }
    }
    if let Some(plan_run_id) = session.plan.as_ref().and_then(|plan| plan.run_id.as_ref()) {
        if task_run_needs_cancel(session, plan_run_id) {
            return Some(plan_run_id.clone());
        }
    }
    session
        .runs
        .iter()
        .rev()
        .find(|run| !task_run_status_is_terminal(run.status))
        .map(|run| run.id.clone())
}

fn task_run_needs_cancel(session: &opend_protocol::Session, run_id: &RunId) -> bool {
    let run_status = session
        .runs
        .iter()
        .find(|run| &run.id == run_id)
        .map(|run| run.status);
    let run_is_active = session
        .active_run_id
        .as_ref()
        .is_some_and(|active_run_id| active_run_id == run_id)
        && run_status.is_none();
    let run_is_non_terminal = run_status.is_some_and(|status| !task_run_status_is_terminal(status));
    let plan_is_non_terminal = session.plan.as_ref().is_some_and(|plan| {
        plan.run_id
            .as_ref()
            .is_some_and(|plan_run_id| plan_run_id == run_id)
            && !task_plan_status_is_terminal(plan.status)
    });
    run_is_active || run_is_non_terminal || plan_is_non_terminal
}

fn task_run_status_is_terminal(status: TaskRunStatus) -> bool {
    matches!(
        status,
        TaskRunStatus::Completed
            | TaskRunStatus::Rejected
            | TaskRunStatus::Cancelled
            | TaskRunStatus::Failed
    )
}

fn task_plan_status_is_terminal(status: TaskPlanLifecycleStatus) -> bool {
    matches!(
        status,
        TaskPlanLifecycleStatus::Done
            | TaskPlanLifecycleStatus::Rejected
            | TaskPlanLifecycleStatus::Cancelled
            | TaskPlanLifecycleStatus::Superseded
            | TaskPlanLifecycleStatus::Failed
    )
}

async fn interrupt_unfinished_run(
    session_store: &ConfiguredSessionStore,
    session_id: &SessionId,
    message: &str,
) -> Result<bool> {
    let Some((run_id, None)) = latest_run_state(session_store, session_id)? else {
        return Ok(false);
    };
    let sequence = session_store
        .session_events(SessionEventQuery {
            session_id: session_id.clone(),
            tail: None,
        })?
        .events
        .last()
        .map(|event| event.sequence + 1)
        .unwrap_or(1);
    let event = RuntimeEvent::new(
        run_id,
        session_id.clone(),
        sequence,
        EventPayload::Interrupted(InterruptedPayload {
            message: Some(message.to_owned()),
            error: None,
            envelope: None,
        }),
    );
    session_store.append_event(event).await?;
    Ok(true)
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
    run_lane_id: u64,
    append_user_message: bool,
    inner: Arc<DesktopStateInner>,
}

fn next_sequence_for_run(
    session_store: &ConfiguredSessionStore,
    session_id: &SessionId,
    run_id: &RunId,
) -> u64 {
    session_store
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
                .saturating_add(1)
        })
        .unwrap_or(1)
        .max(1)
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
        run_lane_id,
        append_user_message,
        inner,
    } = task;

    let session_for_panic = session_id.clone();
    let result = std::panic::AssertUnwindSafe(async {
        if append_user_message {
            runtime.run_agent(request, cancel.clone()).await
        } else {
            runtime.resume_approved_plan(request, cancel.clone()).await
        }
    })
    .catch_unwind()
    .await;

    match result {
        Ok(Ok(outcome)) => {
            eprintln!(
                "[opend-desktop] runtime.terminal session={} run_id={} lane_id={} cancelled={} interrupted={}",
                session_id.as_str(),
                outcome.run_id.as_str(),
                run_lane_id,
                outcome.cancelled,
                outcome.interrupted
            );
        }
        Ok(Err(error)) => {
            eprintln!(
                "[opend-desktop] runtime.terminal session={} lane_id={} error={}",
                session_id.as_str(),
                run_lane_id,
                error
            );
            let _ = save_last_error_file(&project_path, &config, &error.to_string());
            let _ =
                publish_runtime_error_fallback(&session_store, &events, session_id.clone(), error)
                    .await;
        }
        Err(panic) => {
            let message = format!("runtime task panicked: {}", panic_payload_text(&panic));
            eprintln!(
                "[opend-desktop] runtime.terminal session={} lane_id={} panic={}",
                session_id.as_str(),
                run_lane_id,
                message
            );
            let _ = save_last_error_file(&project_path, &config, &message);
            let _ =
                publish_runtime_panic_fallback(&session_store, &events, session_for_panic, message)
                    .await;
        }
    }
    clear_completed_run_cancel(&inner, &session_id, run_lane_id, &cancel);
}

fn panic_payload_text(payload: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic payload".to_owned()
    }
}

async fn publish_runtime_panic_fallback(
    session_store: &ConfiguredSessionStore,
    events: &DesktopEventTransport,
    session_id: SessionId,
    message: String,
) -> CoreResult<()> {
    if let Ok(Some((_run_id, Some(_terminal_event)))) = latest_run_state(session_store, &session_id)
    {
        return Ok(());
    }
    let (run_id, mut sequence) = session_store
        .session_events(SessionEventQuery {
            session_id: session_id.clone(),
            tail: None,
        })
        .map(|page| {
            page.events.last().map_or((RunId::new(), 1), |event| {
                (event.run_id.clone(), event.sequence + 1)
            })
        })
        .unwrap_or_else(|_| (RunId::new(), 1));
    let status = redacted_event(RuntimeEvent::new(
        run_id.clone(),
        session_id.clone(),
        sequence,
        EventPayload::AgentStatus(AgentStatusPayload {
            phase: AgentStatusPhase::RecoverableInterrupted,
            summary: "Runtime interrupted before the model loop started".to_owned(),
            recoverable: true,
            source: AgentStatusSource::Runtime,
            stage: Some("runtime_panic".to_owned()),
            run_id: Some(run_id.clone()),
            session_id: Some(session_id.clone()),
            elapsed_ms: None,
            details: Some(message.clone()),
        }),
    ));
    session_store.append_event(status.clone()).await?;
    events.publish(status).await?;
    sequence += 1;
    let run_id_for_activity = run_id.clone();
    let session_id_for_activity = session_id.clone();
    let error = redacted_event(RuntimeEvent::new(
        run_id.clone(),
        session_id.clone(),
        sequence,
        EventPayload::Error(ErrorPayload {
            error: message.clone(),
            envelope: Some(ErrorEnvelope::new(ErrorCode::Runtime, message)),
        }),
    ));
    session_store.append_event(error.clone()).await?;
    events.publish(error.clone()).await?;
    sequence += 1;
    let activity = redacted_event(RuntimeEvent::new(
        run_id_for_activity.clone(),
        session_id_for_activity.clone(),
        sequence,
        EventPayload::RunActivity(error_activity_payload(
            &run_id_for_activity,
            RunActivityStatus::Failed,
            "Run failed",
            &event_error_detail(&error),
            vec![error.id.clone()],
        )),
    ));
    session_store.append_event(activity.clone()).await?;
    events.publish(activity).await
}

fn error_activity_payload(
    run_id: &RunId,
    status: RunActivityStatus,
    title: &str,
    detail: &str,
    evidence_event_ids: Vec<opend_protocol::EventId>,
) -> RunActivityPayload {
    RunActivityPayload {
        activity_id: format!("run:{}:terminal", run_id.as_str()),
        kind: RunActivityKind::Error,
        status,
        title: title.to_owned(),
        detail: Some(trim_runtime_activity_detail(detail)),
        target: None,
        visibility: RunActivityVisibility::Summary,
        evidence_event_ids,
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: None,
    }
}

fn event_error_detail(event: &RuntimeEvent) -> String {
    match &event.payload {
        EventPayload::Error(payload) => payload.error.clone(),
        _ => "runtime failed".to_owned(),
    }
}

fn trim_runtime_activity_detail(detail: &str) -> String {
    const MAX_CHARS: usize = 120;
    if detail.chars().count() <= MAX_CHARS {
        return detail.to_owned();
    }
    let mut output = detail.chars().take(MAX_CHARS).collect::<String>();
    output.push_str("...");
    output
}

fn clear_completed_run_cancel(
    inner: &DesktopStateInner,
    session_id: &SessionId,
    run_lane_id: u64,
    _cancel: &CancellationToken,
) {
    let mut runs = inner.active_runs.lock().unwrap();
    let matches = runs
        .get(session_id)
        .is_some_and(|lane| lane.lane_id == run_lane_id);
    if matches {
        runs.remove(session_id);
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

#[async_trait::async_trait]
impl crate::runtime::RuntimeEventSink for DesktopEventTransport {
    async fn publish(&self, event: RuntimeEvent) -> Result<()> {
        if let Some(app) = self.app.lock().unwrap().as_ref() {
            let _ = app.emit("opend://runtime-event", event);
        }
        Ok(())
    }
}

struct DesktopPermissionHub {
    pending: Arc<Mutex<HashMap<String, PendingPermission>>>,
    early_responses: Arc<Mutex<HashMap<String, PermissionResponse>>>,
    session_allow: Mutex<HashMap<String, Arc<Mutex<HashSet<String>>>>>,
    session_policy: Mutex<HashMap<String, SessionPermissionPolicy>>,
}

#[derive(Clone, Copy)]
struct SessionPermissionPolicy {
    mode: PermissionMode,
    authorization_level: AuthorizationLevel,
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

impl DesktopPermissionHub {
    fn new() -> Self {
        Self {
            pending: Arc::new(Mutex::new(HashMap::new())),
            early_responses: Arc::new(Mutex::new(HashMap::new())),
            session_allow: Mutex::new(HashMap::new()),
            session_policy: Mutex::new(HashMap::new()),
        }
    }

    fn session_allow_for(&self, session_id: &str) -> Arc<Mutex<HashSet<String>>> {
        let mut all = self.session_allow.lock().unwrap();
        all.entry(session_id.to_owned())
            .or_insert_with(|| Arc::new(Mutex::new(HashSet::new())))
            .clone()
    }

    fn set_session_policy(
        &self,
        session_id: &str,
        mode: PermissionMode,
        authorization_level: AuthorizationLevel,
    ) {
        self.session_policy.lock().unwrap().insert(
            session_id.to_owned(),
            SessionPermissionPolicy {
                mode,
                authorization_level,
            },
        );
    }

    fn session_policy_for(
        &self,
        session_id: &str,
        fallback_mode: PermissionMode,
        fallback_authorization_level: AuthorizationLevel,
    ) -> SessionPermissionPolicy {
        self.session_policy
            .lock()
            .unwrap()
            .get(session_id)
            .copied()
            .unwrap_or(SessionPermissionPolicy {
                mode: fallback_mode,
                authorization_level: fallback_authorization_level,
            })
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
            let session_id = permission_context_session_id(request);
            self.session_allow_for(&session_id)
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

    fn deny_all_pending(&self, reason: &str) {
        self.early_responses.lock().unwrap().clear();
        let pending = std::mem::take(&mut *self.pending.lock().unwrap());
        for (_, pending) in pending {
            let _ = pending
                .sender
                .send(PermissionResolution::deny().with_reason(reason));
        }
    }

    fn deny_pending_for_session(&self, session_id: &SessionId, reason: &str) {
        let mut pending = self.pending.lock().unwrap();
        let request_ids = pending
            .iter()
            .filter(|(_, pending)| {
                permission_context_session_id(&pending.request) == session_id.as_str()
            })
            .map(|(request_id, _)| request_id.clone())
            .collect::<Vec<_>>();
        for request_id in request_ids {
            if let Some(pending) = pending.remove(&request_id) {
                let _ = pending
                    .sender
                    .send(PermissionResolution::deny().with_reason(reason));
            }
        }
    }
}

struct DesktopPermissionEngine {
    mode: PermissionMode,
    authorization_level: AuthorizationLevel,
    auto_allow: HashSet<String>,
    rules: Vec<PermissionRule>,
    pending: Arc<Mutex<HashMap<String, PendingPermission>>>,
    early_responses: Arc<Mutex<HashMap<String, PermissionResponse>>>,
    session_allow: Arc<Mutex<HashSet<String>>>,
    hub: Arc<DesktopPermissionHub>,
    session_id: String,
    project_root: String,
}

impl DesktopPermissionEngine {
    fn current_policy(&self) -> SessionPermissionPolicy {
        self.hub
            .session_policy_for(&self.session_id, self.mode, self.authorization_level)
    }

    #[cfg(test)]
    fn new(
        mode: PermissionMode,
        authorization_level: AuthorizationLevel,
        auto_allow: Vec<String>,
        rules: Vec<PermissionRule>,
    ) -> Self {
        let hub = Arc::new(DesktopPermissionHub::new());
        Self::for_session(
            hub,
            "test-session",
            ".",
            mode,
            authorization_level,
            auto_allow,
            rules,
        )
    }

    fn for_session(
        hub: Arc<DesktopPermissionHub>,
        session_id: impl Into<String>,
        project_root: impl Into<String>,
        mode: PermissionMode,
        authorization_level: AuthorizationLevel,
        auto_allow: Vec<String>,
        rules: Vec<PermissionRule>,
    ) -> Self {
        let session_id = session_id.into();
        let pending = hub.pending.clone();
        let early_responses = hub.early_responses.clone();
        let session_allow = hub.session_allow_for(&session_id);
        Self {
            mode,
            authorization_level,
            auto_allow: auto_allow.into_iter().collect(),
            rules,
            pending,
            early_responses,
            session_allow,
            hub,
            session_id,
            project_root: project_root.into(),
        }
    }

    #[cfg(test)]
    fn respond(&self, request_id: &str, allow: bool, always_allow_session: bool) -> Result<()> {
        self.hub.respond(request_id, allow, always_allow_session)
    }

    fn take_early_response(&self, request_id: &str) -> Option<PermissionResponse> {
        self.hub.take_early_response(request_id)
    }

    fn resolve_pending(&self, pending: PendingPermission, response: PermissionResponse) {
        self.hub.resolve_pending(pending, response);
    }

    fn resolution_from_response(
        &self,
        request: &PermissionRequest,
        response: PermissionResponse,
    ) -> PermissionResolution {
        self.hub.resolution_from_response(request, response)
    }

    fn augment_request(&self, mut request: PermissionRequest) -> PermissionRequest {
        request.mode = self.mode;
        let mut context = request.context.as_object().cloned().unwrap_or_default();
        context.insert("session_id".into(), json!(self.session_id));
        context.insert("project_root".into(), json!(self.project_root));
        request.context = Value::Object(context);
        request
    }

    #[cfg(test)]
    fn deny_all_pending(&self) {
        self.hub.deny_all_pending("generation stopped");
    }
}

#[async_trait::async_trait]
impl PermissionEngine for DesktopPermissionEngine {
    fn needs_user_prompt(&self, request: &PermissionRequest) -> bool {
        let request = self.augment_request(request.clone());
        let policy = self.current_policy();
        let mode = policy.mode;
        let authorization_level = policy.authorization_level;
        if authorization_level == AuthorizationLevel::Full {
            return false;
        }
        if evaluate_permission_rules(&request, &self.rules, chrono::Utc::now()).is_some() {
            return false;
        }
        if authorization_level != AuthorizationLevel::Strict {
            match mode {
                PermissionMode::Auto if !request.dangerous => return false,
                PermissionMode::Plan if request.risk == PermissionRisk::Read => return false,
                _ => {}
            }
        }
        if !request.dangerous && self.auto_allow.contains(&tool_name(&request)) {
            return false;
        }
        if self
            .session_allow
            .lock()
            .unwrap()
            .contains(&permission_key(&request))
        {
            return false;
        }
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

    async fn check(&self, request: PermissionRequest) -> PermissionResolution {
        let request = self.augment_request(request);
        let policy = self.current_policy();
        let mode = policy.mode;
        let authorization_level = policy.authorization_level;
        if let Some(matched) = evaluate_permission_rules(&request, &self.rules, chrono::Utc::now())
        {
            return PermissionResolution::new(matched.decision)
                .with_scope(matched.scope)
                .with_matched_rule(matched.rule_id.clone())
                .with_reason(format!("matched permission rule {}", matched.rule_id));
        }
        if authorization_level == AuthorizationLevel::Full {
            return PermissionResolution::allow()
                .with_scope(PermissionRuleScope::Global)
                .with_reason("allowed by full authorization");
        }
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
        if !request.dangerous && self.auto_allow.contains(&tool_name(&request)) {
            return PermissionResolution::allow()
                .with_scope(PermissionRuleScope::Global)
                .with_reason("allowed by configured auto-allow tool list");
        }
        if self
            .session_allow
            .lock()
            .unwrap()
            .contains(&permission_key(&request))
        {
            return PermissionResolution::allow()
                .with_scope(PermissionRuleScope::Session)
                .with_reason("allowed by session permission");
        }
        let id = request.id.as_str().to_owned();
        if let Some(response) = self.take_early_response(&id) {
            return self.resolution_from_response(&request, response);
        }
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().unwrap().insert(
            id.clone(),
            PendingPermission {
                request: request.clone(),
                sender,
            },
        );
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

fn permission_context_session_id(request: &PermissionRequest) -> String {
    request
        .context
        .get("session_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("default-session")
        .to_owned()
}

fn tool_name(request: &PermissionRequest) -> String {
    request
        .context
        .get("tool_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

async fn build_model_gateway(
    project_path: &Path,
    config: &AppConfig,
) -> Result<Arc<dyn ModelGateway>> {
    build_shared_model_gateway(project_path, config, CredentialScopeMode::Global, || {}).await
}

async fn ensure_model_ready_for_run(
    project_path: &Path,
    config: &AppConfig,
    tools: &[EngineActionDefinition],
) -> Result<()> {
    let credential_source = credential_source(project_path, config).await;
    let report = diagnose_model_config(config, credential_source, tools);
    let errors = report
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
        .collect::<Vec<_>>();
    if errors.is_empty() {
        return Ok(());
    }

    let provider = report
        .active_provider
        .as_deref()
        .unwrap_or_else(|| report.provider.credential_provider_name());
    let details = errors
        .iter()
        .map(|diagnostic| {
            format!(
                "{}: {}; fix: {}",
                diagnostic.code, diagnostic.summary, diagnostic.recommended_fix
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    anyhow::bail!(
        "model readiness failed for provider `{provider}` model `{}`: {details}",
        report.resolved_model
    )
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

fn build_builtin_tool_settings_snapshot(
    scope: ModelSettingsScope,
    paths: &opend_config::ConfigPaths,
    config_path: &Path,
    config: &AppConfig,
) -> BuiltInToolSettingsSnapshot {
    BuiltInToolSettingsSnapshot {
        scope,
        config_path: config_path.display().to_string(),
        global_config_path: paths.global.display().to_string(),
        project_config_path: paths
            .project
            .as_ref()
            .map(|path| path.display().to_string()),
        tools: opend_tools::core_built_in_tool_definitions()
            .into_iter()
            .map(|definition| BuiltInToolDraft {
                enabled: config
                    .tools
                    .builtins
                    .get(&definition.name)
                    .map(|tool| tool.enabled)
                    .unwrap_or(true),
                name: definition.name,
                description: definition.description,
                permission_level: definition.permission_level,
            })
            .collect(),
    }
}

fn build_dynamic_tool_settings_snapshot(
    scope: ModelSettingsScope,
    paths: &opend_config::ConfigPaths,
    config_path: &Path,
    config: &AppConfig,
) -> DynamicToolSettingsSnapshot {
    DynamicToolSettingsSnapshot {
        scope,
        config_path: config_path.display().to_string(),
        global_config_path: paths.global.display().to_string(),
        project_config_path: paths
            .project
            .as_ref()
            .map(|path| path.display().to_string()),
        settings: DynamicToolSettingsDraft::from(&config.tools.dynamic),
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
    if let Some(tools) = &input.built_in_tools {
        apply_builtin_tool_settings(config, tools);
    }
}

fn validate_dynamic_tool_settings_for_project(
    project_path: &Path,
    settings: &DynamicToolSettings,
) -> Result<()> {
    if settings.temporary_tool_ttl_hours == 0 {
        anyhow::bail!("temporaryToolTTLHours must be greater than zero");
    }
    if settings.enable_dynamic_tool_creation
        && !settings.allow_temporary_tools
        && !settings.allow_persistent_tools
    {
        anyhow::bail!("at least one dynamic tool kind must be enabled");
    }
    let requires_root = settings.enable_dynamic_tool_creation
        || settings.allow_persistent_tools
        || !settings.generated_tools_root_path.trim().is_empty();
    if requires_root {
        GeneratedToolsPathValidator::new(project_path, &settings.generated_tools_root_path, true)?;
    }
    Ok(())
}

fn apply_builtin_tool_settings(config: &mut AppConfig, tools: &[BuiltInToolInput]) {
    let valid_tools = opend_tools::core_built_in_tool_definitions()
        .into_iter()
        .map(|definition| definition.name)
        .collect::<HashSet<_>>();
    config.tools.builtins = tools
        .iter()
        .filter_map(|tool| {
            let name = tool.name.trim();
            if name.is_empty() || !valid_tools.contains(name) {
                return None;
            }
            Some((
                name.to_owned(),
                opend_config::BuiltInToolConfig {
                    enabled: tool.enabled,
                },
            ))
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

fn set_project_config_string(project_path: &Path, key: &str, value: &str) -> Result<()> {
    let path = project_path.join(".opend").join("config.yaml");
    let mut config_value = read_config_value(&path)?;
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
    if let Some(tools) = &input.built_in_tools {
        set_nested_value(
            &mut value,
            "tools.builtins",
            builtin_tools_to_json_value(tools),
        );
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

fn persist_builtin_tool_settings(
    project_path: &Path,
    input: &BuiltInToolSettingsInput,
) -> Result<()> {
    let paths = ConfigLoader::paths(Some(project_path))?;
    let path = model_settings_path(&paths, input.scope)?;
    let mut value = read_config_value(&path)?;
    set_nested_value(
        &mut value,
        "tools.builtins",
        builtin_tools_to_json_value(&input.tools),
    );
    write_config_value(&path, &value)
}

fn persist_dynamic_tool_settings(
    project_path: &Path,
    input: &DynamicToolSettingsInput,
) -> Result<()> {
    let paths = ConfigLoader::paths(Some(project_path))?;
    let path = model_settings_path(&paths, input.scope)?;
    let mut value = read_config_value(&path)?;
    set_nested_value(
        &mut value,
        "tools.dynamic",
        serde_json::to_value(DynamicToolSettings::from(&input.settings))?,
    );
    write_config_value(&path, &value)
}

fn builtin_tools_to_json_value(tools: &[BuiltInToolInput]) -> Value {
    let valid_tools = opend_tools::core_built_in_tool_definitions()
        .into_iter()
        .map(|definition| definition.name)
        .collect::<HashSet<_>>();
    let mut tools_map = Map::new();
    for tool in tools {
        let name = tool.name.trim();
        if name.is_empty() || !valid_tools.contains(name) {
            continue;
        }
        let mut tool_value = Map::new();
        tool_value.insert("enabled".to_owned(), json!(tool.enabled));
        tools_map.insert(name.to_owned(), Value::Object(tool_value));
    }
    Value::Object(tools_map)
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
    if let Some(run_mode) = input.run_mode {
        set_nested_value(&mut value, "agent.run_mode", json!(run_mode));
        updated = true;
    }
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
    // unicode trigger removed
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

fn capability_library_dto(
    config: &AppConfig,
    report: &CapabilityLoadReport,
) -> CapabilityLibraryDto {
    let diagnostics = opend_core::validate_capability_report(report);
    CapabilityLibraryDto {
        root: report.root.as_ref().map(|path| path_string(path)),
        enabled: config.capabilities.enabled,
        runtime_mode: config_capability_runtime_mode_name(config.capabilities.runtime_mode)
            .to_owned(),
        capabilities: report
            .capabilities
            .iter()
            .map(capability_summary_dto)
            .collect(),
        diagnostics: diagnostics.iter().map(capability_diagnostic_dto).collect(),
        evaluation: capability_evaluation_dto(report),
    }
}

fn capability_summary_dto(capability: &opend_core::LoadedCapability) -> CapabilitySummaryDto {
    CapabilitySummaryDto {
        id: capability.manifest.id.clone(),
        name: capability.manifest.name.clone(),
        capability_type: capability_type_name(capability.manifest.capability_type).to_owned(),
        source: path_string(&capability.manifest_path),
        status: capability_status_name(capability.manifest.status).to_owned(),
        trust_level: capability_trust_level_name(capability.manifest.trust_level).to_owned(),
        risk_level: capability_risk_level_name(capability.manifest.risk_level).to_owned(),
        version: capability.manifest.version.clone(),
        description: capability.manifest.description.clone(),
        tags: capability.manifest.tags.clone(),
        tools: capability.manifest.permissions.tools.clone(),
        permissions: capability.manifest.permissions.permissions.clone(),
        side_effects: capability
            .side_effects
            .iter()
            .map(|side_effect| engine_action_side_effect_name(*side_effect).to_owned())
            .collect(),
        active_candidate: capability.active_candidate,
        diagnostics: capability
            .diagnostics
            .iter()
            .map(capability_diagnostic_dto)
            .collect(),
    }
}

fn capability_evaluation_dto(report: &CapabilityLoadReport) -> CapabilityEvaluationDto {
    let evaluation = evaluate_capabilities(report);
    CapabilityEvaluationDto {
        total: evaluation.total,
        active_candidates: evaluation.active_candidates,
        drafts: evaluation.drafts,
        verified: evaluation.verified,
        trusted: evaluation.trusted,
        blocked: evaluation.blocked,
        deprecated: evaluation.deprecated,
        warning_count: evaluation.warning_count,
        error_count: evaluation.error_count,
    }
}

fn capability_diagnostic_dto(diagnostic: &CapabilityDiagnostic) -> CapabilityDiagnosticDto {
    CapabilityDiagnosticDto {
        severity: match diagnostic.severity {
            opend_core::CapabilityDiagnosticSeverity::Warning => "warning",
            opend_core::CapabilityDiagnosticSeverity::Error => "error",
        }
        .to_owned(),
        capability_id: diagnostic.capability_id.clone(),
        source: diagnostic
            .path
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .map(ToOwned::to_owned),
        message: diagnostic.message.clone(),
    }
}

fn runtime_engine_dto(descriptor: &EngineDescriptor) -> RuntimeEngineDto {
    RuntimeEngineDto {
        id: descriptor.id.as_str().to_owned(),
        kind: engine_kind_name(descriptor.kind).to_owned(),
        display_name: descriptor.display_name.clone(),
        version: descriptor.version.clone(),
        capabilities: descriptor.capabilities.clone(),
        permission_profile: descriptor
            .permission_profile
            .iter()
            .map(|level| permission_level_name(level).to_owned())
            .collect(),
        side_effects: descriptor
            .side_effects
            .iter()
            .map(|side_effect| engine_side_effect_name(*side_effect).to_owned())
            .collect(),
        health: engine_health_name(descriptor.health).to_owned(),
    }
}

fn runtime_tool_dto(
    tool: &RegisteredTool,
    descriptor_by_id: &HashMap<String, EngineDescriptor>,
) -> RuntimeToolDto {
    let owner = tool.owner.as_str();
    let owner_descriptor = descriptor_by_id.get(owner);
    RuntimeToolDto {
        name: tool.definition.name.clone(),
        description: tool.definition.description.clone(),
        output_schema: tool.definition.output_schema.clone(),
        permission_level: permission_level_name(&tool.definition.permission_level).to_owned(),
        visibility: engine_action_visibility_name(tool.definition.visibility).to_owned(),
        side_effects: tool
            .definition
            .side_effects
            .iter()
            .map(|side_effect| engine_action_side_effect_name(*side_effect).to_owned())
            .collect(),
        capability_tags: tool.definition.capability_tags.clone(),
        owner: owner.to_owned(),
        owner_kind: owner_descriptor
            .map(|descriptor| engine_kind_name(descriptor.kind).to_owned())
            .unwrap_or_else(|| "unknown".to_owned()),
        owner_display_name: owner_descriptor
            .map(|descriptor| descriptor.display_name.clone())
            .unwrap_or_else(|| owner.to_owned()),
    }
}

fn runtime_tool_conflict_dto(conflict: &ToolConflict) -> RuntimeToolConflictDto {
    RuntimeToolConflictDto {
        tool_name: conflict.tool_name.clone(),
        existing_owner: conflict.existing_owner.as_str().to_owned(),
        skipped_owner: conflict.skipped_owner.as_str().to_owned(),
    }
}

fn runtime_internal_action_dto(
    action: &str,
    descriptors: &[EngineDescriptor],
) -> RuntimeInternalActionDto {
    let owner = infer_internal_action_owner(action, descriptors);
    RuntimeInternalActionDto {
        name: action.to_owned(),
        owner: owner.map(|descriptor| descriptor.id.as_str().to_owned()),
        owner_kind: owner.map(|descriptor| engine_kind_name(descriptor.kind).to_owned()),
        owner_display_name: owner.map(|descriptor| descriptor.display_name.clone()),
    }
}

fn infer_internal_action_owner<'a>(
    action: &str,
    descriptors: &'a [EngineDescriptor],
) -> Option<&'a EngineDescriptor> {
    descriptors.iter().find(|descriptor| {
        let id = descriptor.id.as_str();
        action == id
            || action
                .strip_prefix(id)
                .is_some_and(|suffix| suffix.starts_with('.'))
    })
}

fn engine_kind_name(kind: EngineKind) -> &'static str {
    match kind {
        EngineKind::File => "file",
        EngineKind::Code => "code",
        EngineKind::Data => "data",
        EngineKind::Search => "search",
        EngineKind::Tool => "tool",
        EngineKind::Command => "command",
        EngineKind::Document => "document",
        EngineKind::PluginMcp => "plugin_mcp",
    }
}

fn engine_health_name(health: EngineHealth) -> &'static str {
    match health {
        EngineHealth::Healthy => "healthy",
        EngineHealth::Degraded => "degraded",
        EngineHealth::Unavailable => "unavailable",
    }
}

fn engine_side_effect_name(side_effect: EngineSideEffect) -> &'static str {
    match side_effect {
        EngineSideEffect::Read => "read",
        EngineSideEffect::Write => "write",
        EngineSideEffect::Execute => "execute",
        EngineSideEffect::Network => "network",
    }
}

fn permission_level_name(level: &PermissionLevel) -> &'static str {
    match level {
        PermissionLevel::Read => "read",
        PermissionLevel::Write => "write",
        PermissionLevel::Execute => "execute",
    }
}

fn engine_action_visibility_name(
    visibility: opend_protocol::EngineActionVisibility,
) -> &'static str {
    match visibility {
        opend_protocol::EngineActionVisibility::User => "user",
        opend_protocol::EngineActionVisibility::Summary => "summary",
        opend_protocol::EngineActionVisibility::Debug => "debug",
    }
}

fn engine_action_side_effect_name(
    side_effect: opend_protocol::EngineActionSideEffect,
) -> &'static str {
    match side_effect {
        opend_protocol::EngineActionSideEffect::Read => "read",
        opend_protocol::EngineActionSideEffect::Write => "write",
        opend_protocol::EngineActionSideEffect::Execute => "execute",
        opend_protocol::EngineActionSideEffect::Network => "network",
    }
}

fn capability_root_required(config: &AppConfig) -> Result<PathBuf> {
    let root = config
        .capabilities
        .directory
        .as_ref()
        .context("capability directory is not configured")?;
    if !root.exists() {
        anyhow::bail!("capability directory does not exist: {}", root.display());
    }
    if !root.is_dir() {
        anyhow::bail!(
            "capability directory path is not a directory: {}",
            root.display()
        );
    }
    Ok(root.clone())
}

fn safe_capability_manifest_path(root: &Path, manifest_path: &Path) -> Result<PathBuf> {
    let root = root.canonicalize()?;
    let manifest_path = manifest_path.canonicalize()?;
    if !manifest_path.starts_with(&root) {
        anyhow::bail!("capability manifest escapes configured capability directory");
    }
    let file_name = manifest_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if file_name != "capability.yaml" && file_name != "capability.json" {
        anyhow::bail!("capability manifest file name is not supported");
    }
    Ok(manifest_path)
}

fn write_capability_status(
    manifest_path: &Path,
    status: CapabilityStatus,
    trust_level: CapabilityTrustLevel,
) -> Result<()> {
    let text = fs::read_to_string(manifest_path)?;
    let mut value: Value = if manifest_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        serde_json::from_str(&text)?
    } else {
        serde_yaml::from_str(&text)?
    };
    let object = value
        .as_object_mut()
        .context("capability manifest must be a mapping")?;
    object.insert(
        "status".to_owned(),
        Value::String(capability_status_name(status).to_owned()),
    );
    object.insert(
        "trust_level".to_owned(),
        Value::String(capability_trust_level_name(trust_level).to_owned()),
    );

    let next_text = if manifest_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        serde_json::to_string_pretty(&value)?
    } else {
        serde_yaml::to_string(&value)?
    };
    fs::write(manifest_path, next_text)?;
    Ok(())
}

fn capability_status_name(status: CapabilityStatus) -> &'static str {
    match status {
        CapabilityStatus::Draft => "draft",
        CapabilityStatus::Verified => "verified",
        CapabilityStatus::Trusted => "trusted",
        CapabilityStatus::Blocked => "blocked",
        CapabilityStatus::Deprecated => "deprecated",
    }
}

fn capability_trust_level_name(trust_level: CapabilityTrustLevel) -> &'static str {
    match trust_level {
        CapabilityTrustLevel::Untrusted => "untrusted",
        CapabilityTrustLevel::Verified => "verified",
        CapabilityTrustLevel::Trusted => "trusted",
    }
}

fn capability_type_name(kind: opend_core::CapabilityType) -> &'static str {
    match kind {
        opend_core::CapabilityType::Skill => "skill",
        opend_core::CapabilityType::Agent => "agent",
        opend_core::CapabilityType::Tool => "tool",
        opend_core::CapabilityType::Connector => "connector",
        opend_core::CapabilityType::McpServer => "mcp_server",
        opend_core::CapabilityType::Template => "template",
        opend_core::CapabilityType::Script => "script",
        opend_core::CapabilityType::KnowledgePack => "knowledge_pack",
        opend_core::CapabilityType::ExternalService => "external_service",
    }
}

fn capability_risk_level_name(risk_level: opend_core::CapabilityRiskLevel) -> &'static str {
    match risk_level {
        opend_core::CapabilityRiskLevel::Low => "low",
        opend_core::CapabilityRiskLevel::Medium => "medium",
        opend_core::CapabilityRiskLevel::High => "high",
        opend_core::CapabilityRiskLevel::Critical => "critical",
    }
}

fn config_capability_runtime_mode_name(mode: ConfigCapabilityRuntimeMode) -> &'static str {
    match mode {
        ConfigCapabilityRuntimeMode::Off => "off",
        ConfigCapabilityRuntimeMode::Observe => "observe",
        ConfigCapabilityRuntimeMode::Assist => "assist",
        ConfigCapabilityRuntimeMode::Orchestrate => "orchestrate",
    }
}

fn path_string(path: &Path) -> String {
    path.display().to_string()
}

#[cfg(test)]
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

fn is_active_run_error(error: &anyhow::Error) -> bool {
    error
        .to_string()
        .contains("session already has an active run")
}

fn current_plan_run_id(
    session: &opend_protocol::Session,
    session_id: &SessionId,
) -> Result<String> {
    let plan = session
        .plan
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("no task plan for session {}", session_id.as_str()))?;
    let run_id = plan
        .run_id
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("task plan has no run_id"))?;
    Ok(run_id.as_str().to_owned())
}

enum RuntimeResumeIntent {
    PlanGoal {
        failure_prefix: Option<&'static str>,
    },
    Message {
        message: String,
        failure_prefix: Option<&'static str>,
    },
}

impl RuntimeResumeIntent {
    fn message(&self, plan: &TaskPlan) -> String {
        match self {
            RuntimeResumeIntent::PlanGoal { .. } => plan.goal.clone(),
            RuntimeResumeIntent::Message { message, .. } => message.clone(),
        }
    }

    fn failure_prefix(&self) -> Option<&'static str> {
        match self {
            RuntimeResumeIntent::PlanGoal { failure_prefix }
            | RuntimeResumeIntent::Message { failure_prefix, .. } => *failure_prefix,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use opend_protocol::{
        Action, ErrorCode, Message, PermissionRuleAction, PermissionRuleEffect, RunStartedPayload,
        SessionMessage,
    };
    use std::collections::BTreeMap;
    use tempfile::tempdir;

    fn test_state(
        config: AppConfig,
        project_path: PathBuf,
        session_store: ConfiguredSessionStore,
        current_session: Option<SessionId>,
        runtime_path: &Path,
    ) -> DesktopState {
        let mut known_projects = HashSet::new();
        known_projects.insert(project_path.clone());
        DesktopState {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project_path),
                session_store: Mutex::new(session_store),
                current_session: Mutex::new(current_session),
                session_bindings: Mutex::new(HashMap::new()),
                known_projects: Mutex::new(known_projects),
                active_runs: Mutex::new(HashMap::new()),
                next_run_lane_id: Mutex::new(0),
                permission_hub: Arc::new(DesktopPermissionHub::new()),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime_path),
            }),
        }
    }

    fn user_message(content: &str) -> SessionMessage {
        SessionMessage {
            message: Message {
                role: MessageRole::User,
                content: Some(content.to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            },
            timestamp: Utc::now(),
            metadata: Value::Null,
        }
    }

    fn persist_running_plan_session(
        store: &ConfiguredSessionStore,
        session_id: &SessionId,
        run_id: &RunId,
    ) {
        let now = Utc::now();
        let mut session = store.load(session_id).unwrap();
        session.active_run_id = Some(run_id.clone());
        session.runs.push(TaskRun {
            id: run_id.clone(),
            session_id: session.id.clone(),
            mode: RunMode::Plan,
            status: TaskRunStatus::Executing,
            source: opend_protocol::TaskRunSource::Runtime,
            active_plan_id: Some(opend_protocol::PlanId::from("plan-stop")),
            approvals: Vec::new(),
            created_at: now,
            updated_at: now,
            last_event_at: Some(now),
            deadline_at: None,
            budget_summary: None,
            worker_graph: None,
            cancel_requested_at: None,
            cancel_completed_at: None,
            cancel_latency_ms: None,
        });
        session.plan = Some(TaskPlan {
            id: opend_protocol::PlanId::from("plan-stop"),
            run_id: Some(run_id.clone()),
            mode: RunMode::Plan,
            status: TaskPlanLifecycleStatus::Running,
            goal: "Ship diagnostics".to_owned(),
            summary: None,
            steps: vec![opend_protocol::TaskPlanStep::new(
                1,
                "Apply changes",
                TaskPlanStatus::Running,
            )],
            approval_required: false,
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: false,
            replans: Vec::new(),
            approved_at: Some(now),
            approved_by_user: true,
            approvals: Vec::new(),
            revision: 1,
            clarification: None,
            updated_at: now,
        });
        store.save_session(&session).unwrap();
    }

    fn persist_plan_session(
        store: &ConfiguredSessionStore,
        session_id: &SessionId,
        run_id: &RunId,
        status: TaskPlanLifecycleStatus,
    ) {
        let now = Utc::now();
        let run_status = match status {
            TaskPlanLifecycleStatus::AwaitingApproval => TaskRunStatus::AwaitingPlanApproval,
            TaskPlanLifecycleStatus::Approved => TaskRunStatus::ReadyToExecute,
            TaskPlanLifecycleStatus::Running => TaskRunStatus::Executing,
            TaskPlanLifecycleStatus::Done => TaskRunStatus::Completed,
            TaskPlanLifecycleStatus::Cancelled => TaskRunStatus::Cancelled,
            TaskPlanLifecycleStatus::Failed => TaskRunStatus::Failed,
            TaskPlanLifecycleStatus::Blocked => TaskRunStatus::BlockedOnClarification,
            TaskPlanLifecycleStatus::Rejected | TaskPlanLifecycleStatus::Superseded => {
                TaskRunStatus::Rejected
            }
            TaskPlanLifecycleStatus::Draft => TaskRunStatus::Planning,
        };
        let mut session = store.load(session_id).unwrap();
        session.active_run_id = Some(run_id.clone());
        session.runs.push(TaskRun {
            id: run_id.clone(),
            session_id: session.id.clone(),
            mode: RunMode::Plan,
            status: run_status,
            source: opend_protocol::TaskRunSource::Runtime,
            active_plan_id: Some(opend_protocol::PlanId::from("plan-1")),
            approvals: Vec::new(),
            created_at: now,
            updated_at: now,
            last_event_at: Some(now),
            deadline_at: None,
            budget_summary: None,
            worker_graph: None,
            cancel_requested_at: None,
            cancel_completed_at: None,
            cancel_latency_ms: None,
        });
        session.plan = Some(TaskPlan {
            id: opend_protocol::PlanId::from("plan-1"),
            run_id: Some(run_id.clone()),
            mode: RunMode::Plan,
            status,
            goal: "Ship diagnostics".to_owned(),
            summary: None,
            steps: vec![opend_protocol::TaskPlanStep::new(
                1,
                "Apply changes",
                TaskPlanStatus::Pending,
            )],
            approval_required: matches!(status, TaskPlanLifecycleStatus::AwaitingApproval),
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: false,
            replans: Vec::new(),
            approved_at: matches!(status, TaskPlanLifecycleStatus::Approved).then_some(now),
            approved_by_user: matches!(status, TaskPlanLifecycleStatus::Approved),
            approvals: Vec::new(),
            revision: 1,
            clarification: None,
            updated_at: now,
        });
        store.save_session(&session).unwrap();
    }

    fn bind_test_session(
        state: &DesktopState,
        session_id: &SessionId,
        project_path: PathBuf,
        config: AppConfig,
        session_store: ConfiguredSessionStore,
    ) {
        state.inner.session_bindings.lock().unwrap().insert(
            session_id.clone(),
            SessionBinding {
                project_path,
                config,
                session_store,
            },
        );
    }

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

    #[test]
    fn capability_library_dto_redacts_absolute_diagnostic_paths() {
        let root = tempdir().unwrap();
        let cap = root.path().join("cap-a");
        fs::create_dir_all(&cap).unwrap();
        fs::write(
            cap.join("capability.yaml"),
            "id: cap-a\ntype: skill\nname: Cap A\nstatus: draft\npermissions:\n  tools:\n    - missing_tool\n  permissions:\n    - project.read\n    - web.fetch\n",
        )
        .unwrap();
        let mut config = AppConfig::default();
        config.capabilities.directory = Some(root.path().to_path_buf());
        let report = opend_core::load_capabilities(Some(root.path()), &[]);

        let dto = capability_library_dto(&config, &report);

        assert_eq!(dto.capabilities.len(), 1);
        assert_eq!(dto.capabilities[0].status, "draft");
        assert!(dto.capabilities[0].source.ends_with("capability.yaml"));
        assert_eq!(
            dto.capabilities[0].permissions,
            vec!["project.read".to_owned(), "web.fetch".to_owned()]
        );
        assert_eq!(
            dto.capabilities[0].side_effects,
            vec!["read".to_owned(), "network".to_owned()]
        );
        assert_eq!(dto.evaluation.drafts, 1);
        assert_eq!(dto.evaluation.error_count, 1);
        assert!(dto
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.source.as_deref() == Some("capability.yaml")));
    }

    #[test]
    fn capability_manifest_status_write_updates_status_and_trust_level() {
        let root = tempdir().unwrap();
        let cap = root.path().join("cap-a");
        fs::create_dir_all(&cap).unwrap();
        let manifest = cap.join("capability.yaml");
        fs::write(
            &manifest,
            "id: cap-a\ntype: skill\nname: Cap A\nstatus: draft\ntrust_level: untrusted\n",
        )
        .unwrap();

        let path = safe_capability_manifest_path(root.path(), &manifest).unwrap();
        write_capability_status(
            &path,
            CapabilityStatus::Verified,
            CapabilityTrustLevel::Verified,
        )
        .unwrap();
        let text = fs::read_to_string(&manifest).unwrap();

        assert!(text.contains("status: verified"));
        assert!(text.contains("trust_level: verified"));
    }

    #[tokio::test]
    async fn capability_promote_blocks_direct_draft_to_trusted() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let root = tempdir().unwrap();
        let cap = root.path().join("cap-a");
        fs::create_dir_all(&cap).unwrap();
        let manifest = cap.join("capability.yaml");
        fs::write(
            &manifest,
            "id: cap-a\ntype: skill\nname: Cap A\nstatus: draft\ntrust_level: untrusted\n",
        )
        .unwrap();
        let mut config = AppConfig::default();
        config.capabilities.directory = Some(root.path().to_path_buf());
        config.session.save_dir = sessions.path().display().to_string();
        let session_store = ConfiguredSessionStore::json(&config.session.save_dir).unwrap();
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            session_store,
            None,
            runtime.path(),
        );

        let blocked = state
            .promote_capability(PromoteCapabilityInput {
                session_id: None,
                id: "cap-a".to_owned(),
                confirm: true,
                trusted: true,
            })
            .await;

        assert!(blocked.is_err());
        let text = fs::read_to_string(&manifest).unwrap();
        assert!(text.contains("status: draft"));
        assert!(text.contains("trust_level: untrusted"));
    }

    #[test]
    fn capability_manifest_path_must_stay_under_root() {
        let root = tempdir().unwrap();
        let outside = tempdir().unwrap();
        let manifest = outside.path().join("capability.yaml");
        fs::write(&manifest, "id: outside\ntype: skill\nname: Outside\n").unwrap();

        let blocked = safe_capability_manifest_path(root.path(), &manifest);

        assert!(blocked.is_err());
    }

    #[tokio::test]
    async fn save_file_uses_engine_result_file_change_artifact() {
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
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            session_store,
            Some(session.id.clone()),
            runtime.path(),
        );

        state
            .save_file(None, "nested/a.txt", "hello\n", None)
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
        assert!(event_log.contains("\"type\":\"engine_call_finished\""));
        assert!(event_log.contains("\"kind\":\"file_change\""));
        assert!(event_log.contains("\"kind\":\"write_file\""));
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
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            session_store,
            Some(session.id.clone()),
            runtime.path(),
        );

        let result = state.save_file(None, ".env", "secret", None).await;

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
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            session_store,
            Some(session.id.clone()),
            runtime.path(),
        );

        let result = state
            .save_file(
                None,
                "a.txt",
                "updated",
                Some("definitely-not-the-current-hash"),
            )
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
    async fn direct_save_file_ignores_blank_expected_hash() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        fs::write(project.path().join("a.txt"), "").unwrap();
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
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            session_store,
            Some(session.id.clone()),
            runtime.path(),
        );

        let result = state
            .direct_save_file(None, "a.txt", "updated", Some(""))
            .await;

        assert!(result.is_ok());
        assert_eq!(
            std::fs::read_to_string(project.path().join("a.txt")).unwrap(),
            "updated"
        );
        let checkpoints = state
            .inner
            .session_store
            .lock()
            .unwrap()
            .list_checkpoints(&session.id)
            .unwrap();
        assert_eq!(checkpoints.len(), 2);
    }

    #[tokio::test]
    async fn save_file_checkpoint_restores_workspace_file() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        fs::write(project.path().join("a.txt"), "before").unwrap();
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
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            session_store,
            Some(session.id.clone()),
            runtime.path(),
        );

        state.save_file(None, "a.txt", "after", None).await.unwrap();
        let checkpoint = state
            .inner
            .session_store
            .lock()
            .unwrap()
            .list_checkpoints(&session.id)
            .unwrap()
            .into_iter()
            .find(|checkpoint| checkpoint.label == "pre-file-save")
            .unwrap();

        state
            .revert_checkpoint(None, checkpoint.id.as_str())
            .unwrap();

        assert_eq!(
            std::fs::read_to_string(project.path().join("a.txt")).unwrap(),
            "before"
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
        let mut active_runs_a = HashMap::new();
        active_runs_a.insert(
            session.id.clone(),
            test_active_run_lane(1, CancellationToken::new()),
        );
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            session_store,
            Some(session.id.clone()),
            runtime.path(),
        );
        *state.inner.active_runs.lock().unwrap() = active_runs_a;
        *state.inner.next_run_lane_id.lock().unwrap() = 1;

        let result = state
            .send_message(SendMessageInput {
                session_id: Some(session.id.as_str().to_owned()),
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

    #[tokio::test]
    async fn compact_session_events_defaults_to_dry_run_and_apply_requires_idle_session() {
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
        session_store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                1,
                EventPayload::EngineCallDelta(opend_protocol::EngineCallDeltaPayload {
                    index: 0,
                    id: Some("pending".to_owned()),
                    name_delta: None,
                    arguments_delta: Some(String::new()),
                }),
            ))
            .await
            .unwrap();
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            session_store.clone(),
            Some(session.id.clone()),
            runtime.path(),
        );

        let dry_run = state
            .compact_session_events(CompactSessionEventsInput {
                session_id: Some(session.id.as_str().to_owned()),
                dry_run: None,
                apply: None,
            })
            .unwrap();

        assert!(dry_run.dry_run);
        assert_eq!(dry_run.pruned_noop_event_count, 1);
        assert!(dry_run.backup_path.is_none());
        assert_eq!(
            session_store
                .session_events(SessionEventQuery {
                    session_id: session.id.clone(),
                    tail: None,
                })
                .unwrap()
                .events
                .len(),
            1
        );

        state.inner.active_runs.lock().unwrap().insert(
            session.id.clone(),
            test_active_run_lane(1, CancellationToken::new()),
        );
        let active_error = state
            .compact_session_events(CompactSessionEventsInput {
                session_id: Some(session.id.as_str().to_owned()),
                dry_run: None,
                apply: Some(true),
            })
            .unwrap_err();
        assert!(active_error
            .to_string()
            .contains("session already has an active run"));
        state.inner.active_runs.lock().unwrap().remove(&session.id);

        let applied = state
            .compact_session_events(CompactSessionEventsInput {
                session_id: Some(session.id.as_str().to_owned()),
                dry_run: None,
                apply: Some(true),
            })
            .unwrap();

        assert!(!applied.dry_run);
        assert_eq!(applied.pruned_noop_event_count, 1);
        assert!(applied.backup_path.is_some());
        assert_eq!(
            session_store
                .session_events(SessionEventQuery {
                    session_id: session.id,
                    tail: None,
                })
                .unwrap()
                .events
                .len(),
            0
        );
    }

    #[tokio::test]
    async fn submit_task_run_action_reject_plan_uses_shared_dispatcher() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let project_path = project.path().canonicalize().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let store = ConfiguredSessionStore::json(&config.session.save_dir).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: project_path.display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let run_id = RunId::from("run-1");
        persist_plan_session(
            &store,
            &session.id,
            &run_id,
            TaskPlanLifecycleStatus::AwaitingApproval,
        );
        let state = test_state(
            config.clone(),
            project_path.clone(),
            store.clone(),
            Some(session.id.clone()),
            runtime.path(),
        );
        bind_test_session(&state, &session.id, project_path, config, store.clone());

        let result = state
            .submit_task_run_action(SubmitTaskRunActionInput {
                session_id: Some(session.id.as_str().to_owned()),
                run_id: run_id.as_str().to_owned(),
                action: TaskRunActionInput::RejectPlan {
                    plan_id: "plan-1".to_owned(),
                    revision: 1,
                    note: Some("needs revision".to_owned()),
                },
            })
            .await
            .unwrap();

        assert_eq!(result.run_id, "run-1");
        assert_eq!(
            result.plan.as_ref().map(|plan| plan.status),
            Some(TaskPlanLifecycleStatus::Rejected)
        );
        let events = store
            .session_events(SessionEventQuery {
                session_id: session.id,
                tail: None,
            })
            .unwrap()
            .events;
        assert!(events
            .iter()
            .any(|event| matches!(event.payload, EventPayload::PlanRejected(_))));
    }

    #[tokio::test]
    async fn submit_task_run_action_rejects_stale_run_identity() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let project_path = project.path().canonicalize().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let store = ConfiguredSessionStore::json(&config.session.save_dir).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: project_path.display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        persist_plan_session(
            &store,
            &session.id,
            &RunId::from("run-1"),
            TaskPlanLifecycleStatus::AwaitingApproval,
        );
        let state = test_state(
            config.clone(),
            project_path.clone(),
            store.clone(),
            Some(session.id.clone()),
            runtime.path(),
        );
        bind_test_session(&state, &session.id, project_path, config, store);

        let error = state
            .submit_task_run_action(SubmitTaskRunActionInput {
                session_id: Some(session.id.as_str().to_owned()),
                run_id: "run-2".to_owned(),
                action: TaskRunActionInput::RejectPlan {
                    plan_id: "plan-1".to_owned(),
                    revision: 1,
                    note: None,
                },
            })
            .await
            .unwrap_err();

        assert!(error.to_string().contains("expected run run-2"));
    }

    #[tokio::test]
    async fn submit_task_run_action_cancel_clears_active_lane() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let project_path = project.path().canonicalize().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let store = ConfiguredSessionStore::json(&config.session.save_dir).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: project_path.display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let run_id = RunId::from("run-1");
        persist_plan_session(
            &store,
            &session.id,
            &run_id,
            TaskPlanLifecycleStatus::Approved,
        );
        let state = test_state(
            config.clone(),
            project_path.clone(),
            store.clone(),
            Some(session.id.clone()),
            runtime.path(),
        );
        bind_test_session(&state, &session.id, project_path, config, store);
        let cancel = CancellationToken::new();
        state.inner.active_runs.lock().unwrap().insert(
            session.id.clone(),
            ActiveRunLane {
                lane_id: 1,
                run_id: run_id.clone(),
                phase: AgentStatusPhase::Queued,
                cancel: cancel.clone(),
            },
        );

        let result = state
            .submit_task_run_action(SubmitTaskRunActionInput {
                session_id: Some(session.id.as_str().to_owned()),
                run_id: run_id.as_str().to_owned(),
                action: TaskRunActionInput::CancelRun {
                    plan_id: "plan-1".to_owned(),
                    revision: 1,
                    reason: Some("stop".to_owned()),
                },
            })
            .await
            .unwrap();

        assert!(cancel.is_cancelled());
        assert!(!state
            .inner
            .active_runs
            .lock()
            .unwrap()
            .contains_key(&session.id));
        assert_eq!(
            result.plan.as_ref().map(|plan| plan.status),
            Some(TaskPlanLifecycleStatus::Cancelled)
        );
    }

    #[tokio::test]
    async fn send_message_seals_orphaned_task_run_before_starting_new_run() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let project_path = project.path().canonicalize().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let session_store = ConfiguredSessionStore::json(&config.session.save_dir).unwrap();
        let session = session_store
            .create_session(CreateSession {
                project_path: project_path.display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let old_run_id = RunId::from("run-orphan");
        persist_running_plan_session(&session_store, &session.id, &old_run_id);
        let state = test_state(
            config,
            project_path,
            session_store.clone(),
            Some(session.id.clone()),
            runtime.path(),
        );

        let result = state
            .send_message(SendMessageInput {
                session_id: Some(session.id.as_str().to_owned()),
                message: "hi".to_owned(),
                attachments: vec![AttachmentInput {
                    path: project.path().join("missing.txt").display().to_string(),
                }],
            })
            .await;

        assert!(result.is_err());
        let projected = session_store.load(&session.id).unwrap();
        assert_eq!(
            projected
                .runs
                .iter()
                .find(|run| run.id == old_run_id)
                .map(|run| run.status),
            Some(TaskRunStatus::Cancelled)
        );
        assert_eq!(
            projected.plan.as_ref().map(|plan| plan.status),
            Some(TaskPlanLifecycleStatus::Cancelled)
        );
        let events = session_store
            .session_events(SessionEventQuery {
                session_id: session.id,
                tail: None,
            })
            .unwrap()
            .events;
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::TaskRunCancelled(payload) if payload.run_id == old_run_id
            )
        }));
    }

    #[tokio::test]
    async fn send_message_preflight_failure_persists_recoverable_status_and_clears_active_run() {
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
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            session_store.clone(),
            Some(session.id.clone()),
            runtime.path(),
        );

        let result = state
            .send_message(SendMessageInput {
                session_id: Some(session.id.as_str().to_owned()),
                message: "run with missing attachment".to_owned(),
                attachments: vec![AttachmentInput {
                    path: project.path().join("missing.txt").display().to_string(),
                }],
            })
            .await;

        assert!(result.is_err());
        assert!(!state
            .inner
            .active_runs
            .lock()
            .unwrap()
            .contains_key(&session.id));
        let events = session_store
            .session_events(SessionEventQuery {
                session_id: session.id.clone(),
                tail: None,
            })
            .unwrap()
            .events;
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::AgentStatus(AgentStatusPayload {
                    phase: AgentStatusPhase::Queued,
                    ..
                })
            )
        }));
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::AgentStatus(AgentStatusPayload {
                    phase: AgentStatusPhase::RecoverableInterrupted,
                    recoverable: true,
                    ..
                })
            )
        }));
        assert!(events
            .iter()
            .any(|event| matches!(event.payload, EventPayload::Error(_))));
    }

    #[tokio::test]
    async fn send_message_preflight_rejects_model_config_errors_before_runtime_spawn() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        config.model.active_provider = Some("broken-http".to_owned());
        config.model.providers.insert(
            "broken-http".to_owned(),
            opend_config::ProviderConfig {
                kind: ModelProviderKind::CustomHttp,
                ..Default::default()
            },
        );
        let session_store = ConfiguredSessionStore::json(&config.session.save_dir).unwrap();
        let session = session_store
            .create_session(CreateSession {
                project_path: project.path().display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            session_store.clone(),
            Some(session.id.clone()),
            runtime.path(),
        );

        let result = state
            .send_message(SendMessageInput {
                session_id: Some(session.id.as_str().to_owned()),
                message: "hello".to_owned(),
                attachments: Vec::new(),
            })
            .await;

        let error = result.unwrap_err().to_string();
        assert!(error.contains("model readiness failed"));
        assert!(error.contains("custom_http_template_missing"));
        assert!(!state
            .inner
            .active_runs
            .lock()
            .unwrap()
            .contains_key(&session.id));
        let events = session_store
            .session_events(SessionEventQuery {
                session_id: session.id,
                tail: None,
            })
            .unwrap()
            .events;
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::AgentStatus(AgentStatusPayload {
                    stage: Some(stage),
                    ..
                }) if stage == "checking_model_readiness"
            )
        }));
        assert!(events
            .iter()
            .any(|event| matches!(event.payload, EventPayload::Error(_))));
        assert!(!events
            .iter()
            .any(|event| matches!(event.payload, EventPayload::RunStarted(_))));
    }

    #[test]
    fn clear_completed_run_does_not_cancel_completed_or_other_sessions() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let config = AppConfig::default();
        let old_cancel = CancellationToken::new();
        let next_cancel = CancellationToken::new();
        let session_a = SessionId::from("session-a-deadbeef");
        let session_b = SessionId::from("session-b-deadbeef");
        let inner = DesktopStateInner {
            config: Mutex::new(config),
            project_path: Mutex::new(project.path().canonicalize().unwrap()),
            session_store: Mutex::new(ConfiguredSessionStore::json(sessions.path()).unwrap()),
            current_session: Mutex::new(None),
            active_runs: Mutex::new(HashMap::from([
                (
                    session_a.clone(),
                    test_active_run_lane(1, old_cancel.clone()),
                ),
                (
                    session_b.clone(),
                    test_active_run_lane(2, next_cancel.clone()),
                ),
            ])),
            session_bindings: Mutex::new(HashMap::new()),
            known_projects: Mutex::new(HashSet::from([project.path().canonicalize().unwrap()])),
            next_run_lane_id: Mutex::new(2),
            permission_hub: Arc::new(DesktopPermissionHub::new()),
            events: Arc::new(DesktopEventTransport::default()),
            runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
        };

        clear_completed_run_cancel(&inner, &session_a, 1, &old_cancel);

        let runs = inner.active_runs.lock().unwrap();
        assert!(!runs.contains_key(&session_a));
        assert!(!old_cancel.is_cancelled());
        assert!(runs.contains_key(&session_b));
        let b = runs.get(&session_b).expect("session b still active");
        assert!(!b.cancel.is_cancelled());
    }

    #[test]
    fn cancel_active_run_lane_removes_only_requested_session() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let config = AppConfig::default();
        let cancel_a = CancellationToken::new();
        let cancel_b = CancellationToken::new();
        let session_a = SessionId::from("stop-session-a");
        let session_b = SessionId::from("stop-session-b");
        let state = DesktopState {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project.path().canonicalize().unwrap()),
                session_store: Mutex::new(ConfiguredSessionStore::json(sessions.path()).unwrap()),
                current_session: Mutex::new(Some(session_b.clone())),
                session_bindings: Mutex::new(HashMap::new()),
                known_projects: Mutex::new(HashSet::from([project.path().canonicalize().unwrap()])),
                active_runs: Mutex::new(HashMap::from([
                    (session_a.clone(), test_active_run_lane(1, cancel_a.clone())),
                    (session_b.clone(), test_active_run_lane(2, cancel_b)),
                ])),
                next_run_lane_id: Mutex::new(2),
                permission_hub: Arc::new(DesktopPermissionHub::new()),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };

        let removed = state.cancel_active_run_lane(&session_a);

        assert!(removed.is_some());
        assert!(cancel_a.is_cancelled());
        let runs = state.inner.active_runs.lock().unwrap();
        assert!(!runs.contains_key(&session_a));
        assert!(runs.contains_key(&session_b));
        let lane_b = runs.get(&session_b).expect("lane b");
        assert!(!lane_b.cancel.is_cancelled());
    }

    #[tokio::test]
    async fn stop_generation_persists_cancelled_task_run_without_active_lane() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let project_path = project.path().canonicalize().unwrap();
        let store = ConfiguredSessionStore::json(sessions.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: project_path.display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let run_id = RunId::from("run-stop");
        persist_running_plan_session(&store, &session.id, &run_id);
        let state = test_state(
            AppConfig::default(),
            project_path.clone(),
            store.clone(),
            Some(session.id.clone()),
            runtime.path(),
        );
        state.inner.session_bindings.lock().unwrap().insert(
            session.id.clone(),
            SessionBinding {
                project_path,
                config: AppConfig::default(),
                session_store: store.clone(),
            },
        );

        state
            .stop_generation(Some(session.id.as_str()))
            .await
            .unwrap();

        let projected = store.load(&session.id).unwrap();
        assert_eq!(projected.active_run_id, None);
        assert_eq!(
            projected
                .runs
                .iter()
                .find(|run| run.id == run_id)
                .map(|run| run.status),
            Some(TaskRunStatus::Cancelled)
        );
        assert_eq!(
            projected.plan.as_ref().map(|plan| plan.status),
            Some(TaskPlanLifecycleStatus::Cancelled)
        );
        let events = store
            .session_events(SessionEventQuery {
                session_id: session.id,
                tail: None,
            })
            .unwrap()
            .events;
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::TaskRunCancelled(payload) if payload.run_id == run_id
            )
        }));
    }

    #[tokio::test]
    async fn stop_generation_cancels_lane_and_persists_cancelled_task_run() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let project_path = project.path().canonicalize().unwrap();
        let store = ConfiguredSessionStore::json(sessions.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: project_path.display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let run_id = RunId::from("run-stop");
        persist_running_plan_session(&store, &session.id, &run_id);
        let cancel = CancellationToken::new();
        let state = test_state(
            AppConfig::default(),
            project_path.clone(),
            store.clone(),
            Some(session.id.clone()),
            runtime.path(),
        );
        state.inner.session_bindings.lock().unwrap().insert(
            session.id.clone(),
            SessionBinding {
                project_path,
                config: AppConfig::default(),
                session_store: store.clone(),
            },
        );
        state.inner.active_runs.lock().unwrap().insert(
            session.id.clone(),
            ActiveRunLane {
                lane_id: 1,
                run_id: run_id.clone(),
                phase: AgentStatusPhase::Queued,
                cancel: cancel.clone(),
            },
        );

        state
            .stop_generation(Some(session.id.as_str()))
            .await
            .unwrap();

        assert!(cancel.is_cancelled());
        assert!(!state
            .inner
            .active_runs
            .lock()
            .unwrap()
            .contains_key(&session.id));
        let projected = store.load(&session.id).unwrap();
        assert_eq!(projected.active_run_id, None);
        assert_eq!(
            projected.plan.as_ref().map(|plan| plan.status),
            Some(TaskPlanLifecycleStatus::Cancelled)
        );
    }

    #[tokio::test]
    async fn stop_generation_does_not_cancel_another_session_lane_or_task_run() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let project_path = project.path().canonicalize().unwrap();
        let store = ConfiguredSessionStore::json(sessions.path()).unwrap();
        let session_a = store
            .create_session(CreateSession {
                project_path: project_path.display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let session_b = store
            .create_session(CreateSession {
                project_path: project_path.display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let run_a = RunId::from("run-stop-a");
        let run_b = RunId::from("run-stop-b");
        persist_running_plan_session(&store, &session_a.id, &run_a);
        persist_running_plan_session(&store, &session_b.id, &run_b);
        let cancel_a = CancellationToken::new();
        let cancel_b = CancellationToken::new();
        let state = test_state(
            AppConfig::default(),
            project_path.clone(),
            store.clone(),
            Some(session_a.id.clone()),
            runtime.path(),
        );
        {
            let mut bindings = state.inner.session_bindings.lock().unwrap();
            bindings.insert(
                session_a.id.clone(),
                SessionBinding {
                    project_path: project_path.clone(),
                    config: AppConfig::default(),
                    session_store: store.clone(),
                },
            );
            bindings.insert(
                session_b.id.clone(),
                SessionBinding {
                    project_path,
                    config: AppConfig::default(),
                    session_store: store.clone(),
                },
            );
        }
        state.inner.active_runs.lock().unwrap().extend([
            (
                session_a.id.clone(),
                ActiveRunLane {
                    lane_id: 1,
                    run_id: run_a.clone(),
                    phase: AgentStatusPhase::Queued,
                    cancel: cancel_a.clone(),
                },
            ),
            (
                session_b.id.clone(),
                ActiveRunLane {
                    lane_id: 2,
                    run_id: run_b.clone(),
                    phase: AgentStatusPhase::Queued,
                    cancel: cancel_b.clone(),
                },
            ),
        ]);

        state
            .stop_generation(Some(session_a.id.as_str()))
            .await
            .unwrap();

        assert!(cancel_a.is_cancelled());
        assert!(!cancel_b.is_cancelled());
        let active_runs = state.inner.active_runs.lock().unwrap();
        assert!(!active_runs.contains_key(&session_a.id));
        assert!(active_runs.contains_key(&session_b.id));
        drop(active_runs);

        let projected_a = store.load(&session_a.id).unwrap();
        let projected_b = store.load(&session_b.id).unwrap();
        assert_eq!(
            projected_a
                .runs
                .iter()
                .find(|run| run.id == run_a)
                .map(|run| run.status),
            Some(TaskRunStatus::Cancelled)
        );
        assert_eq!(
            projected_b
                .runs
                .iter()
                .find(|run| run.id == run_b)
                .map(|run| run.status),
            Some(TaskRunStatus::Executing)
        );

        let events_b = store
            .session_events(SessionEventQuery {
                session_id: session_b.id,
                tail: None,
            })
            .unwrap()
            .events;
        assert!(!events_b.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::TaskRunCancelled(payload) if payload.run_id == run_b
            )
        }));
    }

    #[test]
    fn cancel_all_active_runs_cancels_and_clears_every_lane() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let config = AppConfig::default();
        let cancel_a = CancellationToken::new();
        let cancel_b = CancellationToken::new();
        let session_a = SessionId::from("shutdown-session-a");
        let session_b = SessionId::from("shutdown-session-b");
        let state = DesktopState {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project.path().canonicalize().unwrap()),
                session_store: Mutex::new(ConfiguredSessionStore::json(sessions.path()).unwrap()),
                current_session: Mutex::new(Some(session_a.clone())),
                session_bindings: Mutex::new(HashMap::new()),
                known_projects: Mutex::new(HashSet::from([project.path().canonicalize().unwrap()])),
                active_runs: Mutex::new(HashMap::from([
                    (session_a.clone(), test_active_run_lane(1, cancel_a.clone())),
                    (session_b.clone(), test_active_run_lane(2, cancel_b.clone())),
                ])),
                next_run_lane_id: Mutex::new(2),
                permission_hub: Arc::new(DesktopPermissionHub::new()),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };
        state
            .inner
            .permission_hub
            .respond("early-response", true, true)
            .unwrap();

        state.cancel_all_active_runs("test shutdown");

        assert!(state.inner.active_runs.lock().unwrap().is_empty());
        assert!(cancel_a.is_cancelled());
        assert!(cancel_b.is_cancelled());
        assert!(state
            .inner
            .permission_hub
            .early_responses
            .lock()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn snapshot_active_run_reflects_only_current_session() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let config = AppConfig::default();
        let session_a = SessionId::from("snapshot-session-a");
        let session_b = SessionId::from("snapshot-session-b");
        let state = DesktopState {
            inner: Arc::new(DesktopStateInner {
                config: Mutex::new(config),
                project_path: Mutex::new(project.path().canonicalize().unwrap()),
                session_store: Mutex::new(ConfiguredSessionStore::json(sessions.path()).unwrap()),
                current_session: Mutex::new(Some(session_b.clone())),
                session_bindings: Mutex::new(HashMap::new()),
                known_projects: Mutex::new(HashSet::from([project.path().canonicalize().unwrap()])),
                active_runs: Mutex::new(HashMap::from([(
                    session_a.clone(),
                    test_active_run_lane(1, CancellationToken::new()),
                )])),
                next_run_lane_id: Mutex::new(1),
                permission_hub: Arc::new(DesktopPermissionHub::new()),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };

        assert!(!state.snapshot().active_run);

        state.inner.active_runs.lock().unwrap().insert(
            session_b.clone(),
            test_active_run_lane(2, CancellationToken::new()),
        );

        assert!(state.snapshot().active_run);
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
        assert_eq!(events.len(), 2);
        let error_event = &events[0];
        assert!(matches!(error_event.payload, EventPayload::Error(_)));
        if let EventPayload::Error(payload) = &error_event.payload {
            assert_eq!(
                payload.envelope.as_ref().map(|envelope| envelope.code),
                Some(ErrorCode::Model)
            );
            assert!(payload.error.contains("provider unavailable"));
        }
        assert!(matches!(
            &events[1].payload,
            EventPayload::RunActivity(payload)
                if payload.kind == RunActivityKind::Error
                    && payload.status == RunActivityStatus::Failed
                    && payload.evidence_event_ids == vec![error_event.id.clone()]
        ));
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
    async fn runtime_panic_fallback_persists_recoverable_status_and_error() {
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
                EventPayload::AgentStatus(AgentStatusPayload {
                    phase: AgentStatusPhase::RunStarting,
                    summary: "Starting runtime".to_owned(),
                    recoverable: false,
                    source: AgentStatusSource::Runtime,
                    stage: Some("spawning_runtime".to_owned()),
                    run_id: Some(run_id.clone()),
                    session_id: Some(session.id.clone()),
                    elapsed_ms: Some(5),
                    details: None,
                }),
            ))
            .await
            .unwrap();

        publish_runtime_panic_fallback(
            &store,
            &DesktopEventTransport::default(),
            session.id.clone(),
            "runtime task panicked: char boundary".to_owned(),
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
        assert_eq!(events.len(), 4);
        assert!(matches!(
            &events[1].payload,
            EventPayload::AgentStatus(payload)
                if payload.phase == AgentStatusPhase::RecoverableInterrupted
                    && payload.stage.as_deref() == Some("runtime_panic")
                    && payload.recoverable
        ));
        assert!(matches!(&events[2].payload, EventPayload::Error(_)));
        assert!(matches!(
            &events[3].payload,
            EventPayload::RunActivity(payload)
                if payload.kind == RunActivityKind::Error
                    && payload.status == RunActivityStatus::Failed
                    && payload.evidence_event_ids == vec![events[2].id.clone()]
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
                    final_result: None,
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
    async fn latest_run_state_detects_blocked_final_response_run_activity() {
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
                EventPayload::RunActivity(opend_protocol::RunActivityPayload {
                    activity_id: "run:run-1:plan-approval".to_owned(),
                    kind: RunActivityKind::FinalResponse,
                    status: RunActivityStatus::Blocked,
                    title: "Waiting for approval".to_owned(),
                    detail: None,
                    target: None,
                    visibility: RunActivityVisibility::Summary,
                    evidence_event_ids: Vec::new(),
                    engine_call_id: None,
                    permission_request_id: None,
                    duration_ms: None,
                    diagnostics: None,
                }),
            ))
            .await
            .unwrap();

        let (state_run_id, terminal_event) =
            latest_run_state(&store, &session.id).unwrap().unwrap();

        assert_eq!(state_run_id, run_id);
        assert_eq!(terminal_event, Some(RuntimeEventType::RunActivity));
    }

    #[tokio::test]
    async fn interrupt_unfinished_run_appends_interrupted_terminal_event() {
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

        assert!(
            interrupt_unfinished_run(&store, &session.id, "desktop closed")
                .await
                .unwrap()
        );

        let events = store
            .session_events(SessionEventQuery {
                session_id: session.id.clone(),
                tail: None,
            })
            .unwrap()
            .events;
        assert_eq!(events.len(), 2);
        assert_eq!(events.last().unwrap().run_id, run_id);
        assert!(matches!(
            &events.last().unwrap().payload,
            EventPayload::Interrupted(_)
        ));
        let (_state_run_id, terminal_event) =
            latest_run_state(&store, &session.id).unwrap().unwrap();
        assert_eq!(terminal_event, Some(RuntimeEventType::Interrupted));
    }

    #[tokio::test]
    async fn unfinished_run_repair_skips_in_memory_active_run() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let store = ConfiguredSessionStore::json(sessions.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: project.path().display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::new(),
                session.id.clone(),
                1,
                EventPayload::RunStarted(RunStartedPayload {
                    input: None,
                    attachments: Vec::new(),
                }),
            ))
            .await
            .unwrap();
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            store.clone(),
            Some(session.id.clone()),
            runtime.path(),
        );
        state.inner.active_runs.lock().unwrap().insert(
            session.id.clone(),
            test_active_run_lane(1, CancellationToken::new()),
        );
        let binding = state.shell_binding();

        assert_eq!(
            state.interrupt_unfinished_runs_for_binding(&binding).await,
            0
        );

        let (_state_run_id, terminal_event) =
            latest_run_state(&store, &session.id).unwrap().unwrap();
        assert_eq!(terminal_event, None);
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
        let state = test_state(
            config,
            project_one.path().canonicalize().unwrap(),
            ConfiguredSessionStore::json(sessions_one.path()).unwrap(),
            None,
            runtime.path(),
        );

        state
            .open_project(project_two.path().display().to_string())
            .await
            .unwrap();
        state.new_session().await.unwrap();

        assert!(sessions_two.path().join("index.json").exists());
        assert!(!sessions_one.path().join("index.json").exists());
    }

    #[tokio::test]
    async fn open_project_keeps_background_active_runs() {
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
        let session_id = SessionId::from("session-active");
        let cancel = CancellationToken::new();
        let state = test_state(
            config,
            project_one.path().canonicalize().unwrap(),
            ConfiguredSessionStore::json(sessions_one.path()).unwrap(),
            Some(session_id.clone()),
            runtime.path(),
        );
        state
            .inner
            .active_runs
            .lock()
            .unwrap()
            .insert(session_id.clone(), test_active_run_lane(7, cancel.clone()));
        *state.inner.next_run_lane_id.lock().unwrap() = 8;

        state
            .open_project(project_two.path().display().to_string())
            .await
            .unwrap();

        let runs = state.inner.active_runs.lock().unwrap();
        assert!(runs.contains_key(&session_id));
        assert!(!cancel.is_cancelled());
        assert!(state.inner.current_session.lock().unwrap().is_none());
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
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            ConfiguredSessionStore::json(sessions.path()).unwrap(),
            None,
            runtime.path(),
        );

        let snapshot = state
            .update_settings(SettingsInput {
                session_id: None,
                run_mode: None,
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
    async fn update_settings_persists_run_mode_without_touching_permission_mode() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        fs::create_dir_all(project.path().join(".opend")).unwrap();
        fs::write(
            project.path().join(".opend").join("config.yaml"),
            format!(
                "model:\n  default: gpt-original\npermissions:\n  mode: ask\nsession:\n  save_dir: \"{}\"\n",
                sessions.path().display()
            ),
        )
        .unwrap();
        let config = ConfigLoader::load(Some(project.path())).unwrap();
        let state = test_state(
            config,
            project.path().to_path_buf(),
            ConfiguredSessionStore::json(sessions.path()).unwrap(),
            None,
            runtime.path(),
        );

        let snapshot = state
            .update_settings(SettingsInput {
                session_id: None,
                run_mode: Some(RunMode::Plan),
                permission_mode: None,
                authorization_level: None,
            })
            .unwrap();
        let persisted = serde_yaml::from_str::<serde_json::Value>(
            &fs::read_to_string(project.path().join(".opend").join("config.yaml")).unwrap(),
        )
        .unwrap();

        assert_eq!(snapshot.run_mode, RunMode::Plan);
        assert_eq!(snapshot.permission_mode, PermissionMode::Ask);
        assert_eq!(persisted["agent"]["run_mode"], "plan");
        assert_eq!(persisted["permissions"]["mode"], "ask");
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
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            ConfiguredSessionStore::json(sessions.path()).unwrap(),
            None,
            runtime.path(),
        );

        let snapshot = state
            .save_provider_settings(ProviderSettingsInput {
                scope: ModelSettingsScope::Project,
                session_id: None,
                active_provider: Some("relay".to_owned()),
                active_model: Some("gpt-profile".to_owned()),
                context: Some(ContextSettingsInput {
                    max_file_size: Some(2_000_000),
                }),
                built_in_tools: None,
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
            .provider_settings(ModelSettingsScope::Project, None)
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
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            ConfiguredSessionStore::json(sessions.path()).unwrap(),
            None,
            runtime.path(),
        );

        let snapshot = state
            .save_provider_settings(ProviderSettingsInput {
                scope: ModelSettingsScope::Project,
                session_id: None,
                active_provider: Some("missing".to_owned()),
                active_model: Some("gpt-updated".to_owned()),
                context: None,
                built_in_tools: None,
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
    async fn save_builtin_tool_settings_persists_project_scope() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            ConfiguredSessionStore::json(sessions.path()).unwrap(),
            None,
            runtime.path(),
        );

        state
            .save_builtin_tool_settings(BuiltInToolSettingsInput {
                scope: ModelSettingsScope::Project,
                session_id: None,
                tools: vec![
                    BuiltInToolInput {
                        name: "read_file".to_owned(),
                        enabled: false,
                    },
                    BuiltInToolInput {
                        name: "missing".to_owned(),
                        enabled: false,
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
            .builtin_tool_settings(ModelSettingsScope::Project, None)
            .unwrap();

        assert_eq!(
            persisted["tools"]["builtins"]["read_file"]["enabled"],
            false
        );
        assert!(persisted["tools"]["builtins"].get("missing").is_none());
        assert!(settings
            .tools
            .iter()
            .any(|tool| tool.name == "read_file" && !tool.enabled));
        assert!(settings
            .tools
            .iter()
            .any(|tool| tool.name == "run_command" && tool.enabled));
    }

    #[tokio::test]
    async fn search_status_reports_provider_diagnostics() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            ConfiguredSessionStore::json(sessions.path()).unwrap(),
            None,
            runtime.path(),
        );

        let report = state.search_status(None).await.unwrap();

        assert_eq!(report["tool"], "search_provider_status");
        assert!(report["providers"].as_array().is_some_and(|providers| {
            providers
                .iter()
                .any(|provider| provider["provider_id"] == "searxng")
        }));
        assert!(report["providers"].as_array().is_some_and(|providers| {
            providers
                .iter()
                .any(|provider| provider["provider_id"] == "bing_html" && provider["ready"] == true)
        }));
        assert!(report["diagnostics"].as_array().is_some_and(|diagnostics| {
            !diagnostics
                .iter()
                .any(|diagnostic| diagnostic["code"] == "no_general_provider_configured")
        }));
        assert!(report["local_search"]["workspace"]["enabled"]
            .as_bool()
            .unwrap_or(false));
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
        let state = test_state(
            config,
            project_one.path().canonicalize().unwrap(),
            ConfiguredSessionStore::json(sessions_one.path()).unwrap(),
            Some(SessionId::from("current-one")),
            runtime.path(),
        );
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
    async fn resolve_session_binding_routes_snapshot_to_owning_project() {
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
        let state = test_state(
            config,
            project_one.path().canonicalize().unwrap(),
            ConfiguredSessionStore::json(sessions_one.path()).unwrap(),
            None,
            runtime.path(),
        );
        let store_one = ConfiguredSessionStore::json(sessions_one.path()).unwrap();
        let session_one = store_one
            .create_session(CreateSession {
                project_path: project_one
                    .path()
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string(),
                model_name: "gpt-one".to_owned(),
            })
            .await
            .unwrap();
        store_one
            .append_session_message(&session_one.id, user_message("project one"))
            .unwrap();
        let store_two = ConfiguredSessionStore::json(sessions_two.path()).unwrap();
        let session_two = store_two
            .create_session(CreateSession {
                project_path: project_two
                    .path()
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string(),
                model_name: "gpt-two".to_owned(),
            })
            .await
            .unwrap();
        store_two
            .append_session_message(&session_two.id, user_message("project two"))
            .unwrap();
        state
            .list_project_sessions(project_two.path().display().to_string())
            .await
            .unwrap();

        let snapshot_two = state
            .session_snapshot_with_trace(Some(session_two.id.as_str()), None)
            .unwrap();
        let snapshot_one = state
            .session_snapshot_with_trace(Some(session_one.id.as_str()), None)
            .unwrap();

        assert_eq!(
            snapshot_two.session_id.as_deref(),
            Some(session_two.id.as_str())
        );
        assert_eq!(snapshot_two.messages[0].content, "project two");
        assert_eq!(
            snapshot_one.session_id.as_deref(),
            Some(session_one.id.as_str())
        );
        assert_eq!(snapshot_one.messages[0].content, "project one");
        assert_eq!(
            state.inner.project_path.lock().unwrap().as_path(),
            project_one.path().canonicalize().unwrap().as_path()
        );
    }

    #[tokio::test]
    async fn session_snapshot_includes_observability_metrics_when_traced() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let store = ConfiguredSessionStore::json(sessions.path()).unwrap();
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            store.clone(),
            None,
            runtime.path(),
        );
        let session = store
            .create_session(CreateSession {
                project_path: project.path().canonicalize().unwrap().display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        store
            .append_session_message(&session.id, user_message("hello"))
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                1,
                EventPayload::RunStarted(RunStartedPayload {
                    input: Some("hello".to_owned()),
                    attachments: Vec::new(),
                }),
            ))
            .await
            .unwrap();
        let mut trace = SnapshotTrace::start("get_session_snapshot");

        let snapshot = state
            .session_snapshot_traced(Some(session.id.as_str()), &mut trace)
            .unwrap();

        let metrics = snapshot.metrics.expect("snapshot metrics");
        assert_eq!(metrics.event_tail, Some(200));
        assert_eq!(metrics.event_count, 1);
        assert_eq!(metrics.message_count, 1);
        assert_eq!(metrics.checkpoint_count, 0);
        assert_eq!(metrics.plan_count, 0);
        assert_eq!(metrics.run_count, 0);
        assert!(metrics
            .stages
            .iter()
            .any(|stage| stage.stage == "read_event_tail"));
        assert!(metrics
            .stages
            .iter()
            .any(|stage| stage.stage == "dto_redaction"));
    }

    #[tokio::test]
    async fn session_history_snapshot_includes_plan_history() {
        let project = tempdir().unwrap();
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let store = ConfiguredSessionStore::json(sessions.path()).unwrap();
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            store.clone(),
            None,
            runtime.path(),
        );
        let session = store
            .create_session(CreateSession {
                project_path: project.path().canonicalize().unwrap().display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let run_one = RunId::from("run-1");
        let run_two = RunId::from("run-2");
        let plan_one = TaskPlan {
            id: opend_protocol::PlanId::from("plan-1"),
            run_id: Some(run_one.clone()),
            mode: RunMode::Plan,
            status: TaskPlanLifecycleStatus::Running,
            goal: "First plan".to_owned(),
            summary: None,
            steps: vec![opend_protocol::TaskPlanStep::new(
                1,
                "Inspect",
                TaskPlanStatus::Running,
            )],
            approval_required: false,
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: false,
            replans: Vec::new(),
            approved_at: None,
            approved_by_user: true,
            approvals: Vec::new(),
            revision: 1,
            clarification: None,
            updated_at: Utc::now(),
        };
        let plan_two = TaskPlan {
            id: opend_protocol::PlanId::from("plan-2"),
            run_id: Some(run_two.clone()),
            mode: RunMode::Plan,
            status: TaskPlanLifecycleStatus::Running,
            goal: "Second plan".to_owned(),
            summary: None,
            steps: vec![opend_protocol::TaskPlanStep::new(
                1,
                "Apply",
                TaskPlanStatus::Running,
            )],
            approval_required: false,
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: false,
            replans: Vec::new(),
            approved_at: None,
            approved_by_user: true,
            approvals: Vec::new(),
            revision: 1,
            clarification: None,
            updated_at: Utc::now(),
        };

        store
            .append_event(RuntimeEvent::new(
                run_one,
                session.id.clone(),
                1,
                EventPayload::TaskPlanCreated(opend_protocol::TaskPlanPayload { plan: plan_one }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                run_two,
                session.id.clone(),
                2,
                EventPayload::TaskPlanCreated(opend_protocol::TaskPlanPayload { plan: plan_two }),
            ))
            .await
            .unwrap();

        let snapshot = state
            .session_history_with_trace(Some(session.id.as_str()), None, None)
            .unwrap();

        assert_eq!(
            snapshot.plan.as_ref().map(|plan| plan.id.as_str()),
            Some("plan-2")
        );
        assert_eq!(
            snapshot
                .plans
                .iter()
                .map(|plan| plan.id.as_str())
                .collect::<Vec<_>>(),
            vec!["plan-1", "plan-2"]
        );
    }

    #[tokio::test]
    async fn explicit_session_settings_use_owning_project_config() {
        let project_one = tempdir().unwrap();
        let project_two = tempdir().unwrap();
        let sessions_one = tempdir().unwrap();
        let sessions_two = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        fs::create_dir_all(project_one.path().join(".opend")).unwrap();
        fs::create_dir_all(project_two.path().join(".opend")).unwrap();
        fs::write(
            project_one.path().join(".opend").join("config.yaml"),
            format!(
                "model:\n  active_provider: one\n  active_model: gpt-one\npermissions:\n  mode: ask\n  authorization_level: auto\nsession:\n  save_dir: \"{}\"\n",
                sessions_one
                    .path()
                    .display()
                    .to_string()
                    .replace('\\', "\\\\")
            ),
        )
        .unwrap();
        fs::write(
            project_two.path().join(".opend").join("config.yaml"),
            format!(
                "model:\n  active_provider: two\n  active_model: gpt-two\npermissions:\n  mode: plan\n  authorization_level: strict\nsession:\n  save_dir: \"{}\"\n",
                sessions_two
                    .path()
                    .display()
                    .to_string()
                    .replace('\\', "\\\\")
            ),
        )
        .unwrap();
        let config = ConfigLoader::load(Some(project_one.path())).unwrap();
        let state = test_state(
            config,
            project_one.path().canonicalize().unwrap(),
            ConfiguredSessionStore::json(sessions_one.path()).unwrap(),
            None,
            runtime.path(),
        );
        let store_two = ConfiguredSessionStore::json(sessions_two.path()).unwrap();
        let session_two = store_two
            .create_session(CreateSession {
                project_path: project_two
                    .path()
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string(),
                model_name: "gpt-two".to_owned(),
            })
            .await
            .unwrap();
        state
            .list_project_sessions(project_two.path().display().to_string())
            .await
            .unwrap();

        let session_state = state
            .snapshot_for_session(Some(session_two.id.as_str()))
            .unwrap();
        assert_eq!(session_state.model, "gpt-two");
        assert_eq!(session_state.permission_mode, PermissionMode::Plan);
        assert_eq!(
            session_state.authorization_level,
            AuthorizationLevel::Strict
        );

        state
            .update_settings(SettingsInput {
                session_id: Some(session_two.id.as_str().to_owned()),
                run_mode: None,
                permission_mode: Some(PermissionMode::Auto),
                authorization_level: Some(AuthorizationLevel::Full),
            })
            .unwrap();
        state
            .set_active_model(SetActiveModelInput {
                session_id: Some(session_two.id.as_str().to_owned()),
                provider: "two".to_owned(),
                model: "gpt-two-updated".to_owned(),
            })
            .await
            .unwrap();

        let project_one_config =
            fs::read_to_string(project_one.path().join(".opend").join("config.yaml")).unwrap();
        let project_two_config =
            fs::read_to_string(project_two.path().join(".opend").join("config.yaml")).unwrap();
        assert!(project_one_config.contains("gpt-one"));
        assert!(project_one_config.contains("mode: ask"));
        assert!(project_two_config.contains("gpt-two-updated"));
        assert!(project_two_config.contains("mode: auto"));
        assert!(project_two_config.contains("authorization_level: full"));
    }

    #[tokio::test]
    async fn list_sessions_keeps_cross_project_summaries_in_their_own_projects() {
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
        let state = test_state(
            config,
            project_one.path().canonicalize().unwrap(),
            ConfiguredSessionStore::json(sessions_one.path()).unwrap(),
            None,
            runtime.path(),
        );
        let store_one = ConfiguredSessionStore::json(sessions_one.path()).unwrap();
        let session_one = store_one
            .create_session(CreateSession {
                project_path: project_one
                    .path()
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string(),
                model_name: "gpt-one".to_owned(),
            })
            .await
            .unwrap();
        let store_two = ConfiguredSessionStore::json(sessions_two.path()).unwrap();
        let session_two = store_two
            .create_session(CreateSession {
                project_path: project_two
                    .path()
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string(),
                model_name: "gpt-two".to_owned(),
            })
            .await
            .unwrap();
        state
            .list_project_sessions(project_two.path().display().to_string())
            .await
            .unwrap();

        let listed = state.list_sessions().await.unwrap();

        let one = listed
            .iter()
            .find(|item| item.id == session_one.id.as_str())
            .expect("project one session listed");
        let two = listed
            .iter()
            .find(|item| item.id == session_two.id.as_str())
            .expect("project two session listed");
        assert_eq!(
            PathBuf::from(&one.project_path).canonicalize().unwrap(),
            project_one.path().canonicalize().unwrap()
        );
        assert_eq!(
            PathBuf::from(&two.project_path).canonicalize().unwrap(),
            project_two.path().canonicalize().unwrap()
        );
    }

    #[tokio::test]
    async fn list_sessions_skips_unloadable_known_projects() {
        let project = tempdir().unwrap();
        let missing_root = tempdir().unwrap();
        let missing_path = missing_root.path().join("missing-project");
        let sessions = tempdir().unwrap();
        let runtime = tempdir().unwrap();
        let mut config = AppConfig::default();
        config.session.save_dir = sessions.path().display().to_string();
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            ConfiguredSessionStore::json(sessions.path()).unwrap(),
            None,
            runtime.path(),
        );
        let store = ConfiguredSessionStore::json(sessions.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: project.path().canonicalize().unwrap().display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        state
            .inner
            .known_projects
            .lock()
            .unwrap()
            .insert(missing_path);

        let listed = state.list_sessions().await.unwrap();

        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, session.id.as_str());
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
        let state = test_state(
            config,
            project.path().canonicalize().unwrap(),
            ConfiguredSessionStore::json(sessions.path()).unwrap(),
            None,
            runtime.path(),
        );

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
    // unicode trigger removed
    #[tokio::test]
    async fn permission_engine_uses_latest_session_policy_mid_run() {
        let hub = Arc::new(DesktopPermissionHub::new());
        let engine = DesktopPermissionEngine::for_session(
            hub.clone(),
            "test-session",
            ".",
            PermissionMode::Ask,
            AuthorizationLevel::Strict,
            Vec::new(),
            Vec::new(),
        );
        let request = permission_test_request("request-live-policy", "src/lib.rs");

        assert!(engine.needs_user_prompt(&request));

        hub.set_session_policy(
            "test-session",
            PermissionMode::Ask,
            AuthorizationLevel::Full,
        );

        assert!(!engine.needs_user_prompt(&request));
        let resolution = engine.check(request).await;
        assert_eq!(resolution.decision, PermissionDecision::Allow);
        assert_eq!(resolution.scope, PermissionRuleScope::Global);
    }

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
        let auto_engine = DesktopPermissionEngine::new(
            PermissionMode::Auto,
            AuthorizationLevel::Auto,
            Vec::new(),
            Vec::new(),
        );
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

        assert_eq!(
            auto_engine.check(safe).await.decision,
            PermissionDecision::Allow
        );

        // Auto+dangerous: requires user input; pre-register an allow response.
        auto_engine
            .respond(dangerous.id.as_str(), true, false)
            .expect("queuing early allow response must succeed");
        let danger_resolution = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            auto_engine.check(dangerous),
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
