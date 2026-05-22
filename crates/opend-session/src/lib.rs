//! Local session storage, checkpoint, restore, undo, and legacy Python migration.

use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use chrono::{DateTime, NaiveDateTime, Utc};
use opend_core::{CoreError, CoreResult, SessionStore};
#[cfg(feature = "sqlite")]
use opend_protocol::RuntimeEventType;
use opend_protocol::{
    ArtifactRef, CheckpointId, CheckpointSummary, CreateSession, EventPayload, Message,
    MessageAttachment, MessageAttachmentKind, MessageRole, PlanId, RunId, RunMode, RuntimeEvent,
    Session, SessionId, SessionMessage, SessionQuery, SessionSummary, TaskPlan,
    TaskPlanApprovalDecision, TaskPlanApprovalRecord, TaskPlanLifecycleStatus,
    TaskPlanReplanRecord, TaskPlanStatus, TaskPlanStepKind, TaskRun, TaskRunSource, TaskRunStatus,
    TokenUsage, ToolCallId, ToolCallInfo,
};
#[cfg(feature = "sqlite")]
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
use thiserror::Error;
use uuid::Uuid;

pub type SessionResult<T> = Result<T, SessionError>;

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("session not found: {0}")]
    SessionNotFound(String),
    #[error("checkpoint not found: {0}")]
    CheckpointNotFound(String),
    #[error("session already exists: {0}")]
    SessionAlreadyExists(String),
    #[error("unsupported session bundle schema version: {0}")]
    UnsupportedBundleSchema(u32),
    #[error("io error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("json error at {path}: {source}")]
    Json {
        path: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("legacy session is invalid: {0}")]
    InvalidLegacy(String),
    #[error("attachment is invalid: {0}")]
    InvalidAttachment(String),
    #[error("artifact quota exceeded for {scope}: requested {requested} bytes exceeds limit {limit} bytes")]
    ArtifactQuotaExceeded {
        scope: String,
        requested: u64,
        limit: u64,
    },
    #[error("workspace snapshot conflict: {0}")]
    WorkspaceSnapshotConflict(String),
    #[error(
        "sqlite session storage is not enabled; rebuild with the opend-session/sqlite feature"
    )]
    SqliteUnavailable,
    #[cfg(feature = "sqlite")]
    #[error("sqlite error at {path}: {source}")]
    Sqlite {
        path: String,
        #[source]
        source: rusqlite::Error,
    },
}

impl From<SessionError> for CoreError {
    fn from(value: SessionError) -> Self {
        match value {
            SessionError::SessionNotFound(id) => CoreError::SessionNotFound(id),
            other => CoreError::Runtime(other.to_string()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckpointTrigger {
    Auto,
    Manual,
    Timed,
    PreEdit,
    PreCommand,
    SessionStart,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LocalCheckpointMetadata {
    pub id: CheckpointId,
    pub session_id: SessionId,
    pub label: String,
    pub created_at: DateTime<Utc>,
    pub message_count: u64,
    pub total_tokens: u64,
    pub trigger: CheckpointTrigger,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LocalCheckpoint {
    pub metadata: LocalCheckpointMetadata,
    pub messages: Vec<SessionMessage>,
    pub usage: TokenUsage,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub runtime_state: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_snapshot: Option<WorkspaceFileSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileSnapshot {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<WorkspaceFileSnapshotEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFileSnapshotEntry {
    pub path: String,
    pub existed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default)]
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_base64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_expected_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_expected_exists: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceSnapshotRequest {
    pub path: String,
    pub restore_expected_hash: Option<String>,
    pub restore_expected_exists: Option<bool>,
}

pub const SESSION_BUNDLE_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionHistoryQuery {
    pub session_id: SessionId,
    #[serde(default)]
    pub event_tail: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionHistory {
    pub session: Session,
    pub checkpoints: Vec<LocalCheckpointMetadata>,
    pub events: Vec<RuntimeEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plans: Vec<TaskPlan>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub event_log_diagnostics: Vec<SessionEventDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_log_repair: Option<SessionEventLogRepair>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionEventQuery {
    pub session_id: SessionId,
    #[serde(default)]
    pub tail: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionEventPage {
    pub session_id: SessionId,
    pub events: Vec<RuntimeEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<SessionEventDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<SessionEventLogRepair>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionEventDiagnostic {
    pub path: String,
    pub line: usize,
    pub column: usize,
    pub error: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionEventLogRepair {
    pub path: String,
    pub backup_path: String,
    pub original_line_count: usize,
    pub retained_event_count: usize,
    pub invalid_line_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionEventLogCompaction {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_path: Option<String>,
    pub original_event_count: usize,
    pub retained_event_count: usize,
    pub pruned_noop_event_count: usize,
    #[serde(default)]
    pub invalid_line_count: usize,
    #[serde(default)]
    pub original_log_bytes: usize,
    #[serde(default)]
    pub retained_log_bytes: usize,
    pub dry_run: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionBundle {
    pub schema_version: u32,
    pub session: Session,
    #[serde(default)]
    pub checkpoints: Vec<LocalCheckpoint>,
    #[serde(default)]
    pub events: Vec<RuntimeEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<SessionBundleAttachment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<SessionBundleArtifact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_manifest: Option<ArtifactManifest>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionBundleAttachment {
    pub storage_path: String,
    pub data_base64: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionBundleArtifact {
    pub reference: ArtifactRef,
    pub data_base64: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRead {
    pub reference: ArtifactRef,
    pub bytes_base64: String,
    pub offset: u64,
    pub bytes_read: usize,
    pub eof: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactManifest {
    pub schema_version: u32,
    pub session_id: SessionId,
    #[serde(default)]
    pub artifacts: Vec<ArtifactManifestEntry>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactManifestEntry {
    pub reference: ArtifactRef,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactStoreConfig {
    pub read_chunk_max_bytes: usize,
    pub single_artifact_max_bytes: u64,
    pub per_session_quota_bytes: u64,
    pub total_quota_bytes: u64,
}

impl Default for ArtifactStoreConfig {
    fn default() -> Self {
        Self {
            read_chunk_max_bytes: 1024 * 1024,
            single_artifact_max_bytes: 50 * 1024 * 1024,
            per_session_quota_bytes: 256 * 1024 * 1024,
            total_quota_bytes: 2 * 1024 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageAttachmentInput {
    pub path: PathBuf,
}

pub const MAX_ATTACHMENTS_PER_MESSAGE: usize = 10;
const MAX_WORKSPACE_SNAPSHOT_FILE_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportBundleOptions {
    pub overwrite: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionStorageBackend {
    Json,
    Sqlite,
}

impl LocalCheckpoint {
    pub fn summary(&self) -> CheckpointSummary {
        CheckpointSummary {
            id: self.metadata.id.clone(),
            session_id: self.metadata.session_id.clone(),
            created_at: self.metadata.created_at,
            label: self.metadata.label.clone(),
            message_count: self.metadata.message_count,
        }
    }
}

#[derive(Clone, Debug)]
pub struct LocalSessionStore {
    root: PathBuf,
    max_checkpoints: usize,
    artifact_config: ArtifactStoreConfig,
}

impl LocalSessionStore {
    pub fn new(root: impl AsRef<Path>) -> SessionResult<Self> {
        let store = Self {
            root: root.as_ref().to_path_buf(),
            max_checkpoints: 10,
            artifact_config: ArtifactStoreConfig::default(),
        };
        store.ensure_dirs()?;
        Ok(store)
    }

    pub fn with_max_checkpoints(mut self, max_checkpoints: usize) -> Self {
        self.max_checkpoints = max_checkpoints;
        self
    }

    pub fn with_artifact_config(mut self, artifact_config: ArtifactStoreConfig) -> Self {
        self.artifact_config = artifact_config;
        self
    }

    pub fn save_session(&self, session: &Session) -> SessionResult<()> {
        self.ensure_dirs()?;
        write_json(&self.session_path(&session.id), session)?;
        self.update_index(session)?;
        Ok(())
    }

    pub fn append_session_message(
        &self,
        id: &SessionId,
        message: SessionMessage,
    ) -> SessionResult<()> {
        let mut session = self.load(id)?;
        session.messages.push(message);
        session.updated_at = Utc::now();
        self.save_session(&session)
    }

    pub fn add_session_usage(&self, id: &SessionId, usage: &TokenUsage) -> SessionResult<()> {
        let mut session = self.load(id)?;
        session.usage.add_assign(usage);
        session.updated_at = Utc::now();
        self.save_session(&session)
    }

    pub fn add_session_cost(&self, id: &SessionId, cost_usd: f64) -> SessionResult<()> {
        let mut session = self.load(id)?;
        session.cost_usd += cost_usd;
        session.updated_at = Utc::now();
        self.save_session(&session)
    }

    pub fn set_task_plan_legacy_snapshot(
        &self,
        id: &SessionId,
        mut plan: TaskPlan,
    ) -> SessionResult<TaskPlan> {
        let mut session = self.load(id)?;
        plan.updated_at = Utc::now();
        session.plan = Some(plan.clone());
        session.updated_at = Utc::now();
        self.save_session(&session)?;
        Ok(plan)
    }

    pub fn update_task_plan_step_legacy_snapshot(
        &self,
        id: &SessionId,
        step_id: u64,
        status: TaskPlanStatus,
    ) -> SessionResult<TaskPlan> {
        let mut session = self.load(id)?;
        let Some(plan) = session.plan.as_mut() else {
            return Err(SessionError::InvalidLegacy(
                "session plan is missing".to_owned(),
            ));
        };
        let Some(step) = plan.steps.iter_mut().find(|step| step.id == step_id) else {
            return Err(SessionError::InvalidLegacy(format!(
                "plan step not found: {step_id}"
            )));
        };
        step.status = status;
        plan.updated_at = Utc::now();
        let plan = plan.clone();
        session.updated_at = Utc::now();
        self.save_session(&session)?;
        Ok(plan)
    }

    pub fn clear_task_plan_legacy_snapshot(&self, id: &SessionId) -> SessionResult<()> {
        let mut session = self.load(id)?;
        session.plan = None;
        session.updated_at = Utc::now();
        self.save_session(&session)
    }

    fn project_task_plan_event(&self, event: &RuntimeEvent) -> SessionResult<()> {
        if !matches!(
            event.payload,
            EventPayload::TaskRunCreated(_)
                | EventPayload::TaskRunStatusChanged(_)
                | EventPayload::TaskPlanCreated(_)
                | EventPayload::TaskPlanUpdated(_)
                | EventPayload::PlanApproved(_)
                | EventPayload::PlanRejected(_)
                | EventPayload::PlanClarificationRequested(_)
                | EventPayload::PlanClarificationReceived(_)
                | EventPayload::PlanStepStarted(_)
                | EventPayload::PlanStepCompleted(_)
                | EventPayload::PlanStepFailed(_)
                | EventPayload::ReplanRequested(_)
                | EventPayload::TaskRunCompleted(_)
                | EventPayload::TaskRunFailed(_)
                | EventPayload::TaskRunCancelled(_)
        ) {
            return Ok(());
        }

        let Ok(mut session) = self.load(&event.session_id) else {
            return Ok(());
        };
        let mut changed = false;

        match &event.payload {
            EventPayload::TaskRunCreated(payload) => {
                let mut run = payload.run.clone();
                run.updated_at = event.timestamp;
                run.last_event_at = Some(event.timestamp);
                changed |= project_task_run(&mut session, run);
            }
            EventPayload::TaskRunStatusChanged(payload) => {
                changed |= project_task_run_status(
                    &mut session,
                    &payload.run_id,
                    payload.status,
                    event.timestamp,
                );
            }
            EventPayload::TaskPlanCreated(payload) | EventPayload::TaskPlanUpdated(payload) => {
                let mut plan = payload.plan.clone();
                plan.updated_at = event.timestamp;
                if stale_plan_update_after_terminal(session.plan.as_ref(), &plan, event.timestamp) {
                    return Ok(());
                }
                if let Some(run_id) = plan.run_id.clone() {
                    let status = {
                        let run = ensure_task_run(&mut session, &run_id, event.timestamp);
                        run.mode = plan.mode;
                        run.active_plan_id = Some(plan.id.clone());
                        run.updated_at = event.timestamp;
                        run.status
                    };
                    update_active_run(&mut session, &run_id, status);
                }
                session.plan = Some(plan);
                changed = true;
            }
            EventPayload::PlanApproved(payload) => {
                if let Some(plan) = session.plan.as_mut() {
                    changed |= project_plan_approval(plan, &payload.approval, event.timestamp);
                }
                changed |= project_task_run_approval(
                    &mut session,
                    &payload.approval,
                    TaskRunStatus::ReadyToExecute,
                    event.timestamp,
                );
            }
            EventPayload::PlanRejected(payload) => {
                if let Some(plan) = session.plan.as_mut() {
                    changed |= project_plan_approval(plan, &payload.approval, event.timestamp);
                }
                changed |= project_task_run_approval(
                    &mut session,
                    &payload.approval,
                    TaskRunStatus::Rejected,
                    event.timestamp,
                );
            }
            EventPayload::PlanClarificationRequested(payload) => {
                if let Some(plan) = session.plan.as_mut() {
                    if plan.id == payload.plan_id && plan.revision == payload.plan_revision {
                        plan.run_id = Some(payload.run_id.clone());
                        plan.status = TaskPlanLifecycleStatus::Blocked;
                        plan.approval_required = false;
                        plan.clarification = Some(payload.clarification.clone());
                        mark_plan_blocked_step(plan);
                        plan.updated_at = event.timestamp;
                        changed = true;
                    }
                }
                changed |= project_task_run_status(
                    &mut session,
                    &payload.run_id,
                    TaskRunStatus::BlockedOnClarification,
                    event.timestamp,
                );
            }
            EventPayload::PlanClarificationReceived(payload) => {
                if let Some(plan) = session.plan.as_mut() {
                    if plan.id == payload.plan_id && plan.revision == payload.plan_revision {
                        plan.clarification = None;
                        let approved_step_clarification =
                            plan.approved_by_user && complete_blocked_clarification_step(plan);
                        if approved_step_clarification {
                            plan.status = TaskPlanLifecycleStatus::Approved;
                        } else if !task_plan_lifecycle_is_terminal(plan.status) {
                            plan.status = TaskPlanLifecycleStatus::Draft;
                        }
                        plan.updated_at = event.timestamp;
                        changed = true;
                    }
                }
                changed |= project_task_run_status(
                    &mut session,
                    &payload.run_id,
                    TaskRunStatus::Planning,
                    event.timestamp,
                );
            }
            EventPayload::ReplanRequested(payload) => {
                if let Some(plan) = session.plan.as_mut() {
                    if plan.id == payload.plan_id && plan.revision == payload.from_revision {
                        if !plan.replans.iter().any(|record| {
                            record.run_id == payload.run_id
                                && record.plan_id == payload.plan_id
                                && record.from_revision == payload.from_revision
                                && record.reason == payload.reason
                        }) {
                            plan.replans.push(TaskPlanReplanRecord {
                                id: opend_protocol::ReplanId::new(),
                                run_id: payload.run_id.clone(),
                                plan_id: payload.plan_id.clone(),
                                from_revision: payload.from_revision,
                                to_revision: payload.from_revision.saturating_add(1),
                                reason: payload.reason.clone(),
                                requires_reapproval: true,
                                created_at: event.timestamp,
                            });
                        }
                        plan.status = TaskPlanLifecycleStatus::Superseded;
                        converge_plan_steps_for_terminal(plan, TaskPlanLifecycleStatus::Superseded);
                        plan.updated_at = event.timestamp;
                        changed = true;
                    }
                }
                changed |= project_task_run_status(
                    &mut session,
                    &payload.run_id,
                    TaskRunStatus::Replanning,
                    event.timestamp,
                );
            }
            EventPayload::PlanStepStarted(payload)
            | EventPayload::PlanStepCompleted(payload)
            | EventPayload::PlanStepFailed(payload) => {
                if let Some(plan) = session.plan.as_mut() {
                    if plan.id == payload.plan_id && plan.revision == payload.plan_revision {
                        if let Some(step) = plan
                            .steps
                            .iter_mut()
                            .find(|step| step.step_id == payload.step_id)
                        {
                            step.status = payload.status;
                            if !payload.evidence.is_empty() {
                                step.evidence = payload.evidence.clone();
                            }
                            if matches!(payload.status, TaskPlanStatus::Running)
                                && !task_plan_lifecycle_is_terminal(plan.status)
                            {
                                plan.status = TaskPlanLifecycleStatus::Running;
                                plan.approval_required = false;
                            }
                            plan.updated_at = event.timestamp;
                            changed = true;
                        }
                    }
                }
            }
            EventPayload::TaskRunCompleted(payload)
            | EventPayload::TaskRunFailed(payload)
            | EventPayload::TaskRunCancelled(payload) => {
                changed |= project_task_run_status(
                    &mut session,
                    &payload.run_id,
                    payload.status,
                    event.timestamp,
                );
                if matches!(payload.status, TaskRunStatus::Cancelled) {
                    if let Some(run) = session.runs.iter_mut().find(|run| run.id == payload.run_id)
                    {
                        run.cancel_completed_at = Some(event.timestamp);
                        if let Some(requested_at) = run.cancel_requested_at {
                            let latency_ms =
                                (event.timestamp - requested_at).num_milliseconds().max(0) as u64;
                            run.cancel_latency_ms = Some(latency_ms);
                        }
                        changed = true;
                    }
                }
                if let Some(plan) = session.plan.as_mut() {
                    if plan
                        .run_id
                        .as_ref()
                        .is_some_and(|run_id| run_id == &payload.run_id)
                    {
                        let terminal_plan_status = match payload.status {
                            TaskRunStatus::Completed => Some(TaskPlanLifecycleStatus::Done),
                            TaskRunStatus::Failed => Some(TaskPlanLifecycleStatus::Failed),
                            TaskRunStatus::Cancelled => Some(TaskPlanLifecycleStatus::Cancelled),
                            _ => None,
                        };
                        if let Some(status) = terminal_plan_status {
                            converge_plan_steps_for_terminal(plan, status);
                            plan.status = status;
                        }
                        plan.approval_required = false;
                        plan.requires_reapproval = false;
                        plan.updated_at = event.timestamp;
                        changed = true;
                    }
                }
            }
            _ => {}
        }

        if changed {
            session.updated_at = Utc::now();
            self.save_session(&session)?;
        }
        Ok(())
    }

    pub fn stage_attachments(
        &self,
        session_id: &SessionId,
        project_root: &Path,
        inputs: &[StageAttachmentInput],
        max_file_size: u64,
    ) -> SessionResult<Vec<MessageAttachment>> {
        if inputs.len() > MAX_ATTACHMENTS_PER_MESSAGE {
            return Err(SessionError::InvalidAttachment(format!(
                "too many attachments ({}), limit {}",
                inputs.len(),
                MAX_ATTACHMENTS_PER_MESSAGE
            )));
        }

        let mut attachments = Vec::new();
        for input in inputs {
            let source = resolve_stage_source(project_root, &input.path)?;
            let metadata = fs::metadata(&source).map_err(|source_error| SessionError::Io {
                path: source.display().to_string(),
                source: source_error,
            })?;
            if !metadata.is_file() {
                return Err(SessionError::InvalidAttachment(format!(
                    "{} is not a regular file",
                    input.path.display()
                )));
            }
            if metadata.len() > max_file_size {
                return Err(SessionError::InvalidAttachment(format!(
                    "{} is too large ({} bytes, limit {} bytes)",
                    input.path.display(),
                    metadata.len(),
                    max_file_size
                )));
            }

            let name = source
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("attachment")
                .to_owned();
            let safe_name = safe_file_name(&name);
            let id = Uuid::new_v4().to_string();
            let storage_path = attachment_storage_path(session_id, &id, &safe_name);
            let destination = self.attachment_path(&storage_path)?;
            if let Some(parent) = destination.parent() {
                create_dir_all(parent)?;
            }

            let mut file = fs::File::open(&source).map_err(|source_error| SessionError::Io {
                path: source.display().to_string(),
                source: source_error,
            })?;
            let mut bytes = Vec::with_capacity(metadata.len() as usize);
            file.read_to_end(&mut bytes)
                .map_err(|source_error| SessionError::Io {
                    path: source.display().to_string(),
                    source: source_error,
                })?;
            fs::write(&destination, &bytes).map_err(|source_error| SessionError::Io {
                path: destination.display().to_string(),
                source: source_error,
            })?;
            let sha256 = format!("{:x}", Sha256::digest(&bytes));
            let mime_type = mime_type_for_path(&source).to_owned();
            let kind = attachment_kind(&mime_type);
            attachments.push(MessageAttachment {
                id,
                name,
                mime_type,
                kind,
                size: metadata.len(),
                sha256,
                storage_path,
                local_path: Some(destination.display().to_string()),
            });
        }

        Ok(attachments)
    }

    pub fn load(&self, id: &SessionId) -> SessionResult<Session> {
        let path = self.session_path(id);
        if !path.exists() {
            return Err(SessionError::SessionNotFound(id.as_str().to_owned()));
        }
        read_session_file(&path)
    }

    pub fn find_session(&self, query: &str) -> SessionResult<Option<Session>> {
        let exact = SessionId::from(query);
        if self.session_path(&exact).exists() {
            return self.load(&exact).map(Some);
        }
        if is_full_session_id(query) {
            return Ok(None);
        }

        let matches = self
            .list_local_sessions(None, None)?
            .into_iter()
            .filter(|summary| summary.id.as_str().starts_with(query))
            .collect::<Vec<_>>();

        if matches.len() == 1 {
            return self.load(&matches[0].id).map(Some);
        }

        Ok(None)
    }

    pub fn resume_last(&self, project_path: Option<&str>) -> SessionResult<Option<Session>> {
        let mut sessions = self.list_local_sessions(project_path, Some(1))?;
        if let Some(summary) = sessions.pop() {
            return self.load(&summary.id).map(Some);
        }
        Ok(None)
    }

    pub fn list_local_sessions(
        &self,
        project_path: Option<&str>,
        limit: Option<u64>,
    ) -> SessionResult<Vec<SessionSummary>> {
        let mut sessions = self.read_index_or_scan()?;

        if let Some(project_path) = project_path {
            sessions.retain(|session| session.project_path == project_path);
        }

        sessions.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
        if let Some(limit) = limit {
            sessions.truncate(limit as usize);
        }
        Ok(sessions)
    }

    pub fn create_checkpoint(
        &self,
        session: &Session,
        label: impl Into<String>,
        trigger: CheckpointTrigger,
        description: impl Into<String>,
    ) -> SessionResult<LocalCheckpoint> {
        let checkpoint = LocalCheckpoint {
            metadata: LocalCheckpointMetadata {
                id: CheckpointId::new(),
                session_id: session.id.clone(),
                label: label.into(),
                created_at: Utc::now(),
                message_count: session.messages.len() as u64,
                total_tokens: session.usage.total_tokens,
                trigger,
                description: description.into(),
            },
            messages: session.messages.clone(),
            usage: session.usage.clone(),
            runtime_state: session.runtime_state.clone(),
            workspace_snapshot: None,
        };
        self.save_checkpoint(&checkpoint)?;
        self.cleanup_checkpoints(&session.id)?;
        Ok(checkpoint)
    }

    pub fn create_checkpoint_with_workspace_snapshot(
        &self,
        session: &Session,
        label: impl Into<String>,
        trigger: CheckpointTrigger,
        description: impl Into<String>,
        project_root: impl AsRef<Path>,
        requests: &[WorkspaceSnapshotRequest],
    ) -> SessionResult<LocalCheckpoint> {
        let mut checkpoint = self.create_checkpoint(session, label, trigger, description)?;
        let snapshot = capture_workspace_snapshot(project_root.as_ref(), requests)?;
        checkpoint.workspace_snapshot = Some(snapshot);
        self.save_checkpoint(&checkpoint)?;
        Ok(checkpoint)
    }

    pub fn create_runtime_checkpoint(
        &self,
        session_id: &SessionId,
        label: impl Into<String>,
        trigger: CheckpointTrigger,
        description: impl Into<String>,
        runtime_state: Value,
    ) -> SessionResult<LocalCheckpoint> {
        let mut session = self.load(session_id)?;
        session.runtime_state = runtime_state.clone();
        session.updated_at = Utc::now();
        self.save_session(&session)?;
        let mut checkpoint = self.create_checkpoint(&session, label, trigger, description)?;
        checkpoint.runtime_state = runtime_state;
        self.save_checkpoint(&checkpoint)?;
        Ok(checkpoint)
    }

    pub fn save_checkpoint(&self, checkpoint: &LocalCheckpoint) -> SessionResult<()> {
        let dir = self.checkpoint_dir(&checkpoint.metadata.session_id);
        create_dir_all(&dir)?;
        write_json(
            &self.checkpoint_path(&checkpoint.metadata.session_id, &checkpoint.metadata.id),
            checkpoint,
        )
    }

    pub fn load_checkpoint(
        &self,
        session_id: &SessionId,
        checkpoint_id: &CheckpointId,
    ) -> SessionResult<LocalCheckpoint> {
        let path = self.checkpoint_path(session_id, checkpoint_id);
        if !path.exists() {
            return Err(SessionError::CheckpointNotFound(
                checkpoint_id.as_str().to_owned(),
            ));
        }
        read_json(&path)
    }

    pub fn list_checkpoints(
        &self,
        session_id: &SessionId,
    ) -> SessionResult<Vec<LocalCheckpointMetadata>> {
        let dir = self.checkpoint_dir(session_id);
        if !dir.exists() {
            return Ok(Vec::new());
        }

        let mut checkpoints = Vec::new();
        for entry in read_dir(&dir)? {
            let path = entry_to_path(entry, &dir)?;
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let checkpoint = read_json::<LocalCheckpoint>(&path)?;
            checkpoints.push(checkpoint.metadata);
        }
        checkpoints.sort_by_key(|checkpoint| std::cmp::Reverse(checkpoint.created_at));
        Ok(checkpoints)
    }

    pub fn restore_checkpoint(
        &self,
        session_id: &SessionId,
        checkpoint_id: &CheckpointId,
    ) -> SessionResult<Session> {
        let mut session = self.load(session_id)?;
        let checkpoint = self.load_checkpoint(session_id, checkpoint_id)?;
        if let Some(snapshot) = checkpoint.workspace_snapshot.as_ref() {
            let backup_requests = snapshot
                .entries
                .iter()
                .map(|entry| WorkspaceSnapshotRequest {
                    path: entry.path.clone(),
                    restore_expected_hash: entry.sha256.clone(),
                    restore_expected_exists: Some(entry.existed),
                })
                .collect::<Vec<_>>();
            self.create_checkpoint_with_workspace_snapshot(
                &session,
                "pre-restore backup",
                CheckpointTrigger::Manual,
                format!("backup before restoring {}", checkpoint_id.as_str()),
                &session.project_path,
                &backup_requests,
            )?;
        } else {
            self.create_checkpoint(
                &session,
                "pre-restore backup",
                CheckpointTrigger::Manual,
                format!("backup before restoring {}", checkpoint_id.as_str()),
            )?;
        }
        if let Some(snapshot) = checkpoint.workspace_snapshot.as_ref() {
            restore_workspace_snapshot(&session, snapshot)?;
        }
        session.messages = checkpoint.messages;
        session.usage = checkpoint.usage;
        session.runtime_state = checkpoint.runtime_state;
        session.updated_at = Utc::now();
        self.save_session(&session)?;
        Ok(session)
    }

    pub fn undo(&self, session_id: &SessionId) -> SessionResult<Session> {
        let latest = self
            .list_checkpoints(session_id)?
            .into_iter()
            .next()
            .ok_or_else(|| SessionError::CheckpointNotFound("latest".to_owned()))?;
        self.restore_checkpoint(session_id, &latest.id)
    }

    pub fn session_history(&self, query: SessionHistoryQuery) -> SessionResult<SessionHistory> {
        let session = self.load(&query.session_id)?;
        let checkpoints = self.list_checkpoints(&query.session_id)?;
        let event_page = self.session_events(SessionEventQuery {
            session_id: query.session_id,
            tail: query.event_tail,
        })?;
        let plans = project_session_plan_history(session.plan.as_ref(), &event_page.events);
        Ok(SessionHistory {
            session,
            checkpoints,
            events: event_page.events,
            plans,
            event_log_diagnostics: event_page.diagnostics,
            event_log_repair: event_page.repair,
        })
    }

    pub fn session_events(&self, query: SessionEventQuery) -> SessionResult<SessionEventPage> {
        let path = self.event_log_path(&query.session_id);
        if !path.exists() {
            return Ok(SessionEventPage {
                session_id: query.session_id,
                events: Vec::new(),
                diagnostics: Vec::new(),
                repair: None,
            });
        }
        // Fast-path: when a tail is requested, avoid reading/parsing the entire JSONL file.
        // This prevents UI bootstrap from hanging on large or corrupted logs.
        //
        // Trade-off: we skip diagnostics/repair in the fast-path because that requires
        // scanning the full file; interactive tools can still read the full log later.
        let (events, diagnostics) = if let Some(tail) = query.tail {
            let events = read_event_log_tail(&path, tail, 2_000_000)?;
            (events, Vec::new())
        } else {
            let text = fs::read_to_string(&path).map_err(|source| SessionError::Io {
                path: path.display().to_string(),
                source,
            })?;
            let (events, diagnostics) = read_event_log(&path, &text)?;
            (events, diagnostics)
        };
        Ok(SessionEventPage {
            session_id: query.session_id,
            events,
            diagnostics,
            repair: None,
        })
    }

    pub fn compact_noop_event_log(
        &self,
        session_id: &SessionId,
        dry_run: bool,
    ) -> SessionResult<SessionEventLogCompaction> {
        let path = self.event_log_path(session_id);
        if !path.exists() {
            return Ok(SessionEventLogCompaction {
                path: path.display().to_string(),
                backup_path: None,
                original_event_count: 0,
                retained_event_count: 0,
                pruned_noop_event_count: 0,
                invalid_line_count: 0,
                original_log_bytes: 0,
                retained_log_bytes: 0,
                dry_run,
            });
        }
        let text = fs::read_to_string(&path).map_err(|source| SessionError::Io {
            path: path.display().to_string(),
            source,
        })?;
        let (events, diagnostics) = read_event_log(&path, &text)?;
        compact_noop_events(&path, &events, text.len(), dry_run, diagnostics.len())
    }

    pub fn export_bundle(&self, session_id: &SessionId) -> SessionResult<SessionBundle> {
        let session = self.load(session_id)?;
        let checkpoints = self
            .list_checkpoints(session_id)?
            .into_iter()
            .map(|checkpoint| self.load_checkpoint(session_id, &checkpoint.id))
            .collect::<SessionResult<Vec<_>>>()?;
        let events = self
            .session_events(SessionEventQuery {
                session_id: session_id.clone(),
                tail: None,
            })?
            .events;
        Ok(SessionBundle {
            schema_version: SESSION_BUNDLE_SCHEMA_VERSION,
            session,
            checkpoints,
            events,
            attachments: self.bundle_attachments(session_id)?,
            artifacts: self.bundle_artifacts(session_id)?,
            artifact_manifest: self.read_artifact_manifest(session_id).ok(),
        })
    }

    pub fn import_bundle(
        &self,
        bundle: SessionBundle,
        options: ImportBundleOptions,
    ) -> SessionResult<SessionId> {
        if bundle.schema_version != SESSION_BUNDLE_SCHEMA_VERSION {
            return Err(SessionError::UnsupportedBundleSchema(bundle.schema_version));
        }
        if self.session_path(&bundle.session.id).exists() && !options.overwrite {
            return Err(SessionError::SessionAlreadyExists(
                bundle.session.id.as_str().to_owned(),
            ));
        }

        let session_id = bundle.session.id.clone();
        if options.overwrite {
            self.remove_attachment_dir(&session_id)?;
            self.remove_artifact_dir(&session_id)?;
        }
        self.write_bundle_attachments(&bundle.attachments)?;
        self.write_bundle_artifacts(&session_id, &bundle.artifacts)?;
        self.save_session(&bundle.session)?;
        for checkpoint in bundle.checkpoints {
            self.save_checkpoint(&checkpoint)?;
        }
        self.write_events(&session_id, &bundle.events)?;
        Ok(session_id)
    }

    pub fn migrate_python_sessions(
        &self,
        python_save_dir: impl AsRef<Path>,
    ) -> SessionResult<Vec<SessionId>> {
        self.ensure_dirs()?;
        let mut migrated = Vec::new();
        let source = python_save_dir.as_ref();
        if !source.exists() {
            return Ok(migrated);
        }

        for entry in read_dir(source)? {
            let path = entry_to_path(entry, source)?;
            if path.file_name().and_then(|name| name.to_str()) == Some("index.json") {
                continue;
            }
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let session = parse_legacy_session(&path)?;
            self.save_session(&session)?;
            migrated.push(session.id);
        }

        Ok(migrated)
    }

    fn ensure_dirs(&self) -> SessionResult<()> {
        create_dir_all(&self.root)?;
        create_dir_all(&self.events_dir())?;
        create_dir_all(&self.checkpoints_root())?;
        create_dir_all(&self.attachments_root())?;
        create_dir_all(&self.artifacts_root())?;
        Ok(())
    }

    fn scan_sessions(&self) -> SessionResult<Vec<SessionSummary>> {
        let mut sessions = Vec::new();
        if !self.root.exists() {
            return Ok(sessions);
        }
        for entry in read_dir(&self.root)? {
            let path = entry_to_path(entry, &self.root)?;
            if path.file_name().and_then(|name| name.to_str()) == Some("index.json") {
                continue;
            }
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            match read_session_file(&path) {
                Ok(session) => sessions.push(summary_for(&session)),
                Err(SessionError::Json { .. }) | Err(SessionError::InvalidLegacy(_)) => {
                    continue;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(sessions)
    }

    fn read_index_or_scan(&self) -> SessionResult<Vec<SessionSummary>> {
        if !self.index_path().exists() {
            return self.scan_sessions();
        }
        match read_json::<Vec<SessionSummary>>(&self.index_path()) {
            Ok(index) => Ok(index),
            Err(SessionError::Json { .. }) => {
                let sessions = self.scan_sessions()?;
                write_json(&self.index_path(), &sessions)?;
                Ok(sessions)
            }
            Err(error) => Err(error),
        }
    }

    fn update_index(&self, session: &Session) -> SessionResult<()> {
        let mut index = if self.index_path().exists() {
            match read_json::<Vec<SessionSummary>>(&self.index_path()) {
                Ok(index) => index,
                Err(SessionError::Json { .. }) => self.scan_sessions()?,
                Err(error) => return Err(error),
            }
        } else {
            Vec::new()
        };

        index.retain(|summary| summary.id != session.id);
        index.push(summary_for(session));
        index.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
        write_json(&self.index_path(), &index)
    }

    fn cleanup_checkpoints(&self, session_id: &SessionId) -> SessionResult<()> {
        let checkpoints = self.list_checkpoints(session_id)?;
        if checkpoints.len() <= self.max_checkpoints {
            return Ok(());
        }
        for checkpoint in checkpoints.into_iter().skip(self.max_checkpoints) {
            let path = self.checkpoint_path(session_id, &checkpoint.id);
            if path.exists() {
                remove_file(&path)?;
            }
        }
        Ok(())
    }

    fn session_path(&self, id: &SessionId) -> PathBuf {
        self.root.join(format!("{}.json", safe_id(id.as_str())))
    }

    fn index_path(&self) -> PathBuf {
        self.root.join("index.json")
    }

    fn events_dir(&self) -> PathBuf {
        self.root.join("events")
    }

    pub fn event_log_path(&self, id: &SessionId) -> PathBuf {
        self.events_dir()
            .join(format!("{}.jsonl", safe_id(id.as_str())))
    }

    fn checkpoints_root(&self) -> PathBuf {
        self.root.join("checkpoints")
    }

    fn attachments_root(&self) -> PathBuf {
        self.root.join("attachments")
    }

    fn artifacts_root(&self) -> PathBuf {
        self.root.join("artifacts")
    }

    fn attachment_dir(&self, session_id: &SessionId) -> PathBuf {
        self.attachments_root().join(safe_id(session_id.as_str()))
    }

    fn artifact_dir(&self, session_id: &SessionId) -> PathBuf {
        self.artifacts_root().join(safe_id(session_id.as_str()))
    }

    fn artifact_blob_path(&self, session_id: &SessionId, sha256: &str) -> PathBuf {
        self.artifact_dir(session_id).join(sha256)
    }

    fn artifact_meta_path(&self, session_id: &SessionId, sha256: &str) -> PathBuf {
        self.artifact_dir(session_id)
            .join(format!("{sha256}.meta.json"))
    }

    fn artifact_manifest_path(&self, session_id: &SessionId) -> PathBuf {
        self.artifact_dir(session_id).join("manifest.json")
    }

    fn artifact_temp_path(&self, session_id: &SessionId) -> PathBuf {
        self.artifact_dir(session_id)
            .join(format!(".tmp-{}", Uuid::new_v4()))
    }

    pub fn attachment_path(&self, storage_path: &str) -> SessionResult<PathBuf> {
        let relative = storage_relative_path(storage_path)?;
        Ok(self.root.join(relative))
    }

    pub fn write_artifact(
        &self,
        session_id: &SessionId,
        bytes: &[u8],
        mime_type: impl Into<String>,
        preview: Option<String>,
        origin: Option<String>,
        trust: Option<String>,
    ) -> SessionResult<ArtifactRef> {
        self.ensure_dirs()?;
        self.check_artifact_size(bytes.len() as u64)?;
        let sha256 = format!("{:x}", Sha256::digest(bytes));
        let dir = self.artifact_dir(session_id);
        create_dir_all(&dir)?;
        let blob_path = self.artifact_blob_path(session_id, &sha256);
        let is_new_blob = !blob_path.exists();
        if is_new_blob {
            self.check_artifact_quota(session_id, bytes.len() as u64)?;
        }
        if !blob_path.exists() {
            self.write_blob_atomic(session_id, &blob_path, bytes)?;
        }
        let reference = ArtifactRef::new(
            artifact_uri(session_id, &sha256),
            mime_type,
            bytes.len() as u64,
            sha256,
            preview,
            origin,
            trust,
        );
        self.write_artifact_metadata(session_id, &reference)?;
        self.upsert_artifact_manifest(session_id, reference.clone())?;
        Ok(reference)
    }

    pub fn read_artifact(
        &self,
        session_id: &SessionId,
        uri: &str,
        offset: u64,
        limit: usize,
    ) -> SessionResult<ArtifactRead> {
        let sha256 = artifact_sha_for_session(session_id, uri)?;
        let meta_path = self.artifact_meta_path(session_id, &sha256);
        let reference = read_json::<ArtifactRef>(&meta_path)?;
        let blob_path = self.artifact_blob_path(session_id, &sha256);
        self.verify_artifact_blob(&blob_path, &reference)?;
        let mut file = fs::File::open(&blob_path).map_err(|source| SessionError::Io {
            path: blob_path.display().to_string(),
            source,
        })?;
        let total = file
            .metadata()
            .map_err(|source| SessionError::Io {
                path: blob_path.display().to_string(),
                source,
            })?
            .len();
        let offset = offset.min(total);
        file.seek(SeekFrom::Start(offset))
            .map_err(|source| SessionError::Io {
                path: blob_path.display().to_string(),
                source,
            })?;
        let mut bytes = vec![0; limit.min(self.artifact_config.read_chunk_max_bytes)];
        let bytes_read = file.read(&mut bytes).map_err(|source| SessionError::Io {
            path: blob_path.display().to_string(),
            source,
        })?;
        bytes.truncate(bytes_read);
        Ok(ArtifactRead {
            reference,
            bytes_base64: BASE64_STANDARD.encode(bytes),
            offset,
            bytes_read,
            eof: offset + bytes_read as u64 >= total,
        })
    }

    fn check_artifact_size(&self, size: u64) -> SessionResult<()> {
        if size > self.artifact_config.single_artifact_max_bytes {
            return Err(SessionError::ArtifactQuotaExceeded {
                scope: "single_artifact".to_owned(),
                limit: self.artifact_config.single_artifact_max_bytes,
                requested: size,
            });
        }
        Ok(())
    }

    fn check_artifact_quota(&self, session_id: &SessionId, new_size: u64) -> SessionResult<()> {
        let session_total = self.artifact_dir_size(&self.artifact_dir(session_id))?;
        let requested_session = session_total.saturating_add(new_size);
        if requested_session > self.artifact_config.per_session_quota_bytes {
            return Err(SessionError::ArtifactQuotaExceeded {
                scope: "session".to_owned(),
                limit: self.artifact_config.per_session_quota_bytes,
                requested: requested_session,
            });
        }

        let total = self.artifact_dir_size(&self.artifacts_root())?;
        let requested_total = total.saturating_add(new_size);
        if requested_total > self.artifact_config.total_quota_bytes {
            return Err(SessionError::ArtifactQuotaExceeded {
                scope: "total".to_owned(),
                limit: self.artifact_config.total_quota_bytes,
                requested: requested_total,
            });
        }
        Ok(())
    }

    fn artifact_dir_size(&self, path: &Path) -> SessionResult<u64> {
        if !path.exists() {
            return Ok(0);
        }
        let mut total = 0u64;
        for entry in read_dir(path)? {
            let path = entry_to_path(entry, path)?;
            if path.is_dir() {
                total = total.saturating_add(self.artifact_dir_size(&path)?);
                continue;
            }
            if is_artifact_blob_file(&path) {
                total =
                    total.saturating_add(path.metadata().map(|m| m.len()).map_err(|source| {
                        SessionError::Io {
                            path: path.display().to_string(),
                            source,
                        }
                    })?);
            }
        }
        Ok(total)
    }

    fn write_blob_atomic(
        &self,
        session_id: &SessionId,
        blob_path: &Path,
        bytes: &[u8],
    ) -> SessionResult<()> {
        let temp_path = self.artifact_temp_path(session_id);
        {
            let mut file = fs::File::create(&temp_path).map_err(|source| SessionError::Io {
                path: temp_path.display().to_string(),
                source,
            })?;
            file.write_all(bytes).map_err(|source| SessionError::Io {
                path: temp_path.display().to_string(),
                source,
            })?;
            file.sync_all().map_err(|source| SessionError::Io {
                path: temp_path.display().to_string(),
                source,
            })?;
        }
        fs::rename(&temp_path, blob_path).map_err(|source| SessionError::Io {
            path: blob_path.display().to_string(),
            source,
        })
    }

    fn write_artifact_metadata(
        &self,
        session_id: &SessionId,
        reference: &ArtifactRef,
    ) -> SessionResult<()> {
        write_json(
            &self.artifact_meta_path(session_id, &reference.sha256),
            reference,
        )
    }

    fn read_artifact_manifest(&self, session_id: &SessionId) -> SessionResult<ArtifactManifest> {
        read_json(&self.artifact_manifest_path(session_id))
    }

    fn write_artifact_manifest(
        &self,
        session_id: &SessionId,
        manifest: &ArtifactManifest,
    ) -> SessionResult<()> {
        write_json(&self.artifact_manifest_path(session_id), manifest)
    }

    fn upsert_artifact_manifest(
        &self,
        session_id: &SessionId,
        reference: ArtifactRef,
    ) -> SessionResult<()> {
        let mut manifest =
            self.read_artifact_manifest(session_id)
                .unwrap_or_else(|_| ArtifactManifest {
                    schema_version: 1,
                    session_id: session_id.clone(),
                    artifacts: Vec::new(),
                    updated_at: Utc::now(),
                });
        manifest.session_id = session_id.clone();
        manifest.updated_at = Utc::now();
        let entry = ArtifactManifestEntry {
            created_at: reference.created_at,
            reference,
        };
        if let Some(existing) = manifest
            .artifacts
            .iter_mut()
            .find(|item| item.reference.sha256 == entry.reference.sha256)
        {
            *existing = entry;
        } else {
            manifest.artifacts.push(entry);
        }
        self.write_artifact_manifest(session_id, &manifest)
    }

    fn verify_artifact_blob(&self, blob_path: &Path, reference: &ArtifactRef) -> SessionResult<()> {
        let bytes = fs::read(blob_path).map_err(|source| SessionError::Io {
            path: blob_path.display().to_string(),
            source,
        })?;
        if bytes.len() as u64 != reference.size_bytes {
            return Err(SessionError::InvalidAttachment(format!(
                "artifact size mismatch: {}",
                reference.uri
            )));
        }
        let actual = format!("{:x}", Sha256::digest(&bytes));
        if actual != reference.sha256 {
            return Err(SessionError::InvalidAttachment(format!(
                "artifact hash mismatch: {}",
                reference.uri
            )));
        }
        Ok(())
    }

    fn bundle_attachments(
        &self,
        session_id: &SessionId,
    ) -> SessionResult<Vec<SessionBundleAttachment>> {
        let session = self.load(session_id)?;
        let mut storage_paths = attachment_paths_from_session(&session);
        for checkpoint in self.list_checkpoints(session_id)? {
            let checkpoint = self.load_checkpoint(session_id, &checkpoint.id)?;
            storage_paths.extend(attachment_paths_from_messages(&checkpoint.messages));
        }

        let mut attachments = Vec::new();
        for storage_path in storage_paths {
            let path = self.attachment_path(&storage_path)?;
            if !path.exists() {
                continue;
            }
            let bytes = fs::read(&path).map_err(|source| SessionError::Io {
                path: path.display().to_string(),
                source,
            })?;
            attachments.push(SessionBundleAttachment {
                storage_path,
                data_base64: BASE64_STANDARD.encode(bytes),
            });
        }
        Ok(attachments)
    }

    fn bundle_artifacts(
        &self,
        session_id: &SessionId,
    ) -> SessionResult<Vec<SessionBundleArtifact>> {
        let dir = self.artifact_dir(session_id);
        if !dir.exists() {
            return Ok(Vec::new());
        }
        if let Ok(manifest) = self.read_artifact_manifest(session_id) {
            let mut artifacts = Vec::new();
            for entry in manifest.artifacts {
                let reference = entry.reference;
                let blob_path = self.artifact_blob_path(session_id, &reference.sha256);
                if !blob_path.exists() {
                    continue;
                }
                self.verify_artifact_blob(&blob_path, &reference)?;
                let bytes = fs::read(&blob_path).map_err(|source| SessionError::Io {
                    path: blob_path.display().to_string(),
                    source,
                })?;
                artifacts.push(SessionBundleArtifact {
                    reference,
                    data_base64: BASE64_STANDARD.encode(bytes),
                });
            }
            return Ok(artifacts);
        }
        let mut artifacts = Vec::new();
        for entry in read_dir(&dir)? {
            let path = entry_to_path(entry, &dir)?;
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if !name.ends_with(".meta.json") {
                continue;
            }
            let reference = read_json::<ArtifactRef>(&path)?;
            let blob_path = self.artifact_blob_path(session_id, &reference.sha256);
            if !blob_path.exists() {
                continue;
            }
            self.verify_artifact_blob(&blob_path, &reference)?;
            let bytes = fs::read(&blob_path).map_err(|source| SessionError::Io {
                path: blob_path.display().to_string(),
                source,
            })?;
            artifacts.push(SessionBundleArtifact {
                reference,
                data_base64: BASE64_STANDARD.encode(bytes),
            });
        }
        Ok(artifacts)
    }

    fn write_bundle_attachments(
        &self,
        attachments: &[SessionBundleAttachment],
    ) -> SessionResult<()> {
        for attachment in attachments {
            let path = self.attachment_path(&attachment.storage_path)?;
            if let Some(parent) = path.parent() {
                create_dir_all(parent)?;
            }
            let bytes = BASE64_STANDARD
                .decode(&attachment.data_base64)
                .map_err(|source| {
                    SessionError::InvalidAttachment(format!(
                        "attachment {} is not valid base64: {source}",
                        attachment.storage_path
                    ))
                })?;
            fs::write(&path, bytes).map_err(|source| SessionError::Io {
                path: path.display().to_string(),
                source,
            })?;
        }
        Ok(())
    }

    fn write_bundle_artifacts(
        &self,
        expected_session_id: &SessionId,
        artifacts: &[SessionBundleArtifact],
    ) -> SessionResult<()> {
        for artifact in artifacts {
            let session_id = session_id_from_artifact_uri(&artifact.reference.uri)?;
            if &session_id != expected_session_id {
                return Err(SessionError::InvalidAttachment(format!(
                    "artifact session mismatch: {}",
                    artifact.reference.uri
                )));
            }
            let sha256 = artifact_sha_for_session(&session_id, &artifact.reference.uri)?;
            let dir = self.artifact_dir(&session_id);
            create_dir_all(&dir)?;
            let bytes = BASE64_STANDARD
                .decode(&artifact.data_base64)
                .map_err(|source| {
                    SessionError::InvalidAttachment(format!(
                        "artifact {} is not valid base64: {source}",
                        artifact.reference.uri
                    ))
                })?;
            let actual = format!("{:x}", Sha256::digest(&bytes));
            if actual != sha256 || actual != artifact.reference.sha256 {
                return Err(SessionError::InvalidAttachment(format!(
                    "artifact hash mismatch: {}",
                    artifact.reference.uri
                )));
            }
            if bytes.len() as u64 != artifact.reference.size_bytes {
                return Err(SessionError::InvalidAttachment(format!(
                    "artifact size mismatch: {}",
                    artifact.reference.uri
                )));
            }
            let blob_path = self.artifact_blob_path(&session_id, &sha256);
            if !blob_path.exists() {
                self.check_artifact_size(bytes.len() as u64)?;
                self.check_artifact_quota(&session_id, bytes.len() as u64)?;
                self.write_blob_atomic(&session_id, &blob_path, &bytes)?;
            }
            self.write_artifact_metadata(&session_id, &artifact.reference)?;
            self.upsert_artifact_manifest(&session_id, artifact.reference.clone())?;
        }
        Ok(())
    }

    fn remove_attachment_dir(&self, session_id: &SessionId) -> SessionResult<()> {
        let path = self.attachment_dir(session_id);
        if path.exists() {
            fs::remove_dir_all(&path).map_err(|source| SessionError::Io {
                path: path.display().to_string(),
                source,
            })?;
        }
        Ok(())
    }

    fn remove_artifact_dir(&self, session_id: &SessionId) -> SessionResult<()> {
        let path = self.artifact_dir(session_id);
        if path.exists() {
            fs::remove_dir_all(&path).map_err(|source| SessionError::Io {
                path: path.display().to_string(),
                source,
            })?;
        }
        Ok(())
    }

    fn checkpoint_dir(&self, session_id: &SessionId) -> PathBuf {
        self.checkpoints_root().join(safe_id(session_id.as_str()))
    }

    fn checkpoint_path(&self, session_id: &SessionId, checkpoint_id: &CheckpointId) -> PathBuf {
        self.checkpoint_dir(session_id)
            .join(format!("{}.json", safe_id(checkpoint_id.as_str())))
    }

    fn write_events(&self, session_id: &SessionId, events: &[RuntimeEvent]) -> SessionResult<()> {
        self.ensure_dirs()?;
        let path = self.event_log_path(session_id);
        write_event_log(&path, events)
    }

    pub fn delete_session(&self, id: &SessionId) -> SessionResult<()> {
        let session_file = self.session_path(id);
        if session_file.exists() {
            remove_file(&session_file)?;
        }
        let event_file = self.event_log_path(id);
        if event_file.exists() {
            remove_file(&event_file)?;
        }
        let checkpoint_dir = self.checkpoint_dir(id);
        if checkpoint_dir.exists() {
            fs::remove_dir_all(&checkpoint_dir).map_err(|e| SessionError::Io {
                path: checkpoint_dir.display().to_string(),
                source: e,
            })?;
        }
        self.remove_attachment_dir(id)?;
        self.remove_artifact_dir(id)?;
        let mut index = self.read_index_or_scan()?;
        let before = index.len();
        index.retain(|s| &s.id != id);
        if index.len() != before {
            write_json(&self.index_path(), &index)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub enum ConfiguredSessionStore {
    Json(LocalSessionStore),
    #[cfg(feature = "sqlite")]
    Sqlite(SqliteSessionStore),
}

impl ConfiguredSessionStore {
    pub fn new(root: impl AsRef<Path>, backend: SessionStorageBackend) -> SessionResult<Self> {
        let root = root.as_ref();
        match backend {
            SessionStorageBackend::Json => Self::json(root),
            SessionStorageBackend::Sqlite => {
                #[cfg(feature = "sqlite")]
                {
                    Ok(Self::Sqlite(SqliteSessionStore::new(root)?))
                }
                #[cfg(not(feature = "sqlite"))]
                {
                    Err(SessionError::SqliteUnavailable)
                }
            }
        }
    }

    pub fn json(root: impl AsRef<Path>) -> SessionResult<Self> {
        Ok(Self::Json(LocalSessionStore::new(root)?))
    }

    pub fn with_artifact_config(self, artifact_config: ArtifactStoreConfig) -> Self {
        match self {
            Self::Json(store) => Self::Json(store.with_artifact_config(artifact_config)),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => Self::Sqlite(store.with_artifact_config(artifact_config)),
        }
    }

    pub fn backend(&self) -> SessionStorageBackend {
        match self {
            Self::Json(_) => SessionStorageBackend::Json,
            #[cfg(feature = "sqlite")]
            Self::Sqlite(_) => SessionStorageBackend::Sqlite,
        }
    }

    pub fn save_session(&self, session: &Session) -> SessionResult<()> {
        match self {
            Self::Json(store) => store.save_session(session),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.save_session(session),
        }
    }

    pub fn append_session_message(
        &self,
        id: &SessionId,
        message: SessionMessage,
    ) -> SessionResult<()> {
        match self {
            Self::Json(store) => store.append_session_message(id, message),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.append_session_message(id, message),
        }
    }

    pub fn add_session_usage(&self, id: &SessionId, usage: &TokenUsage) -> SessionResult<()> {
        match self {
            Self::Json(store) => store.add_session_usage(id, usage),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.add_session_usage(id, usage),
        }
    }

    pub fn add_session_cost(&self, id: &SessionId, cost_usd: f64) -> SessionResult<()> {
        match self {
            Self::Json(store) => store.add_session_cost(id, cost_usd),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.add_session_cost(id, cost_usd),
        }
    }

    pub fn set_task_plan_legacy_snapshot(
        &self,
        id: &SessionId,
        plan: TaskPlan,
    ) -> SessionResult<TaskPlan> {
        match self {
            Self::Json(store) => store.set_task_plan_legacy_snapshot(id, plan),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.set_task_plan_legacy_snapshot(id, plan),
        }
    }

    pub fn update_task_plan_step_legacy_snapshot(
        &self,
        id: &SessionId,
        step_id: u64,
        status: TaskPlanStatus,
    ) -> SessionResult<TaskPlan> {
        match self {
            Self::Json(store) => store.update_task_plan_step_legacy_snapshot(id, step_id, status),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.update_task_plan_step_legacy_snapshot(id, step_id, status),
        }
    }

    pub fn clear_task_plan_legacy_snapshot(&self, id: &SessionId) -> SessionResult<()> {
        match self {
            Self::Json(store) => store.clear_task_plan_legacy_snapshot(id),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.clear_task_plan_legacy_snapshot(id),
        }
    }

    pub fn load(&self, id: &SessionId) -> SessionResult<Session> {
        match self {
            Self::Json(store) => store.load(id),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.load(id),
        }
    }

    pub fn find_session(&self, query: &str) -> SessionResult<Option<Session>> {
        match self {
            Self::Json(store) => store.find_session(query),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.find_session(query),
        }
    }

    pub fn resume_last(&self, project_path: Option<&str>) -> SessionResult<Option<Session>> {
        match self {
            Self::Json(store) => store.resume_last(project_path),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.resume_last(project_path),
        }
    }

    pub fn list_local_sessions(
        &self,
        project_path: Option<&str>,
        limit: Option<u64>,
    ) -> SessionResult<Vec<SessionSummary>> {
        match self {
            Self::Json(store) => store.list_local_sessions(project_path, limit),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.list_local_sessions(project_path, limit),
        }
    }

    pub fn create_checkpoint(
        &self,
        session: &Session,
        label: impl Into<String>,
        trigger: CheckpointTrigger,
        description: impl Into<String>,
    ) -> SessionResult<LocalCheckpoint> {
        let label = label.into();
        let description = description.into();
        match self {
            Self::Json(store) => store.create_checkpoint(session, label, trigger, description),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.create_checkpoint(session, label, trigger, description),
        }
    }

    pub fn create_checkpoint_with_workspace_snapshot(
        &self,
        session: &Session,
        label: impl Into<String>,
        trigger: CheckpointTrigger,
        description: impl Into<String>,
        project_root: impl AsRef<Path>,
        requests: &[WorkspaceSnapshotRequest],
    ) -> SessionResult<LocalCheckpoint> {
        let label = label.into();
        let description = description.into();
        match self {
            Self::Json(store) => store.create_checkpoint_with_workspace_snapshot(
                session,
                label,
                trigger,
                description,
                project_root,
                requests,
            ),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.create_checkpoint_with_workspace_snapshot(
                session,
                label,
                trigger,
                description,
                project_root,
                requests,
            ),
        }
    }

    pub fn create_runtime_checkpoint(
        &self,
        session_id: &SessionId,
        label: impl Into<String>,
        trigger: CheckpointTrigger,
        description: impl Into<String>,
        runtime_state: Value,
    ) -> SessionResult<LocalCheckpoint> {
        let label = label.into();
        let description = description.into();
        match self {
            Self::Json(store) => store.create_runtime_checkpoint(
                session_id,
                label,
                trigger,
                description,
                runtime_state,
            ),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.create_runtime_checkpoint(
                session_id,
                label,
                trigger,
                description,
                runtime_state,
            ),
        }
    }

    pub fn save_checkpoint(&self, checkpoint: &LocalCheckpoint) -> SessionResult<()> {
        match self {
            Self::Json(store) => store.save_checkpoint(checkpoint),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.save_checkpoint(checkpoint),
        }
    }

    pub fn load_checkpoint(
        &self,
        session_id: &SessionId,
        checkpoint_id: &CheckpointId,
    ) -> SessionResult<LocalCheckpoint> {
        match self {
            Self::Json(store) => store.load_checkpoint(session_id, checkpoint_id),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.load_checkpoint(session_id, checkpoint_id),
        }
    }

    pub fn list_checkpoints(
        &self,
        session_id: &SessionId,
    ) -> SessionResult<Vec<LocalCheckpointMetadata>> {
        match self {
            Self::Json(store) => store.list_checkpoints(session_id),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.list_checkpoints(session_id),
        }
    }

    pub fn restore_checkpoint(
        &self,
        session_id: &SessionId,
        checkpoint_id: &CheckpointId,
    ) -> SessionResult<Session> {
        match self {
            Self::Json(store) => store.restore_checkpoint(session_id, checkpoint_id),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.restore_checkpoint(session_id, checkpoint_id),
        }
    }

    pub fn undo(&self, session_id: &SessionId) -> SessionResult<Session> {
        match self {
            Self::Json(store) => store.undo(session_id),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.undo(session_id),
        }
    }

    pub fn session_history(&self, query: SessionHistoryQuery) -> SessionResult<SessionHistory> {
        match self {
            Self::Json(store) => store.session_history(query),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.session_history(query),
        }
    }

    pub fn session_events(&self, query: SessionEventQuery) -> SessionResult<SessionEventPage> {
        match self {
            Self::Json(store) => store.session_events(query),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.session_events(query),
        }
    }

    pub fn compact_noop_event_log(
        &self,
        session_id: &SessionId,
        dry_run: bool,
    ) -> SessionResult<SessionEventLogCompaction> {
        match self {
            Self::Json(store) => store.compact_noop_event_log(session_id, dry_run),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.compact_noop_event_log(session_id, dry_run),
        }
    }

    pub fn export_bundle(&self, session_id: &SessionId) -> SessionResult<SessionBundle> {
        match self {
            Self::Json(store) => store.export_bundle(session_id),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.export_bundle(session_id),
        }
    }

    pub fn import_bundle(
        &self,
        bundle: SessionBundle,
        options: ImportBundleOptions,
    ) -> SessionResult<SessionId> {
        match self {
            Self::Json(store) => store.import_bundle(bundle, options),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.import_bundle(bundle, options),
        }
    }

    pub fn migrate_python_sessions(
        &self,
        python_save_dir: impl AsRef<Path>,
    ) -> SessionResult<Vec<SessionId>> {
        match self {
            Self::Json(store) => store.migrate_python_sessions(python_save_dir),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.migrate_python_sessions(python_save_dir),
        }
    }

    pub fn event_log_path(&self, id: &SessionId) -> PathBuf {
        match self {
            Self::Json(store) => store.event_log_path(id),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.event_log_path(id),
        }
    }

    pub async fn create_session(&self, input: CreateSession) -> CoreResult<Session> {
        match self {
            Self::Json(store) => store.create_session(input).await,
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.create_session(input).await,
        }
    }

    pub async fn append_event(&self, event: RuntimeEvent) -> CoreResult<()> {
        match self {
            Self::Json(store) => store.append_event(event).await,
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.append_event(event).await,
        }
    }

    pub async fn list_sessions(&self, query: SessionQuery) -> CoreResult<Vec<SessionSummary>> {
        match self {
            Self::Json(store) => store.list_sessions(query).await,
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.list_sessions(query).await,
        }
    }

    pub fn delete_session(&self, id: &SessionId) -> SessionResult<()> {
        match self {
            Self::Json(store) => store.delete_session(id),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.delete_session(id),
        }
    }

    pub fn stage_attachments(
        &self,
        session_id: &SessionId,
        project_root: &Path,
        inputs: &[StageAttachmentInput],
        max_file_size: u64,
    ) -> SessionResult<Vec<MessageAttachment>> {
        match self {
            Self::Json(store) => {
                store.stage_attachments(session_id, project_root, inputs, max_file_size)
            }
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => {
                store.stage_attachments(session_id, project_root, inputs, max_file_size)
            }
        }
    }

    pub fn resolve_attachment_path(&self, storage_path: &str) -> Option<String> {
        match self {
            Self::Json(store) => store
                .attachment_path(storage_path)
                .ok()
                .map(|path| path.display().to_string()),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.resolve_attachment_path(storage_path),
        }
    }

    pub fn write_artifact(
        &self,
        session_id: &SessionId,
        bytes: &[u8],
        mime_type: impl Into<String>,
        preview: Option<String>,
        origin: Option<String>,
        trust: Option<String>,
    ) -> SessionResult<ArtifactRef> {
        match self {
            Self::Json(store) => {
                store.write_artifact(session_id, bytes, mime_type, preview, origin, trust)
            }
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store
                .json
                .write_artifact(session_id, bytes, mime_type, preview, origin, trust),
        }
    }

    pub fn read_artifact(
        &self,
        session_id: &SessionId,
        uri: &str,
        offset: u64,
        limit: usize,
    ) -> SessionResult<ArtifactRead> {
        match self {
            Self::Json(store) => store.read_artifact(session_id, uri, offset, limit),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(store) => store.json.read_artifact(session_id, uri, offset, limit),
        }
    }
}

#[async_trait]
impl SessionStore for ConfiguredSessionStore {
    async fn create_session(&self, input: CreateSession) -> CoreResult<Session> {
        ConfiguredSessionStore::create_session(self, input).await
    }

    async fn load_session(&self, id: SessionId) -> CoreResult<Session> {
        self.load(&id).map_err(CoreError::from)
    }

    async fn append_message(&self, id: SessionId, message: SessionMessage) -> CoreResult<()> {
        self.append_session_message(&id, message)
            .map_err(CoreError::from)
    }

    async fn add_usage(&self, id: SessionId, usage: TokenUsage) -> CoreResult<()> {
        self.add_session_usage(&id, &usage).map_err(CoreError::from)
    }

    async fn add_cost(&self, id: SessionId, cost_usd: f64) -> CoreResult<()> {
        self.add_session_cost(&id, cost_usd)
            .map_err(CoreError::from)
    }

    async fn append_event(&self, event: RuntimeEvent) -> CoreResult<()> {
        ConfiguredSessionStore::append_event(self, event).await
    }

    async fn list_sessions(&self, query: SessionQuery) -> CoreResult<Vec<SessionSummary>> {
        ConfiguredSessionStore::list_sessions(self, query).await
    }

    async fn store_artifact(
        &self,
        session_id: SessionId,
        bytes: Vec<u8>,
        mime_type: String,
        preview: Option<String>,
        origin: Option<String>,
        trust: Option<String>,
    ) -> CoreResult<Option<ArtifactRef>> {
        self.write_artifact(&session_id, &bytes, mime_type, preview, origin, trust)
            .map(Some)
            .map_err(CoreError::from)
    }

    async fn create_runtime_checkpoint(
        &self,
        id: SessionId,
        label: String,
        trigger: String,
        description: String,
        runtime_state: Value,
    ) -> CoreResult<Option<CheckpointId>> {
        let trigger = checkpoint_trigger_from_runtime(&trigger);
        let checkpoint = self
            .create_runtime_checkpoint(&id, label, trigger, description, runtime_state)
            .map_err(CoreError::from)?;
        Ok(Some(checkpoint.metadata.id))
    }

    fn resolve_attachment_path(&self, storage_path: &str) -> Option<String> {
        ConfiguredSessionStore::resolve_attachment_path(self, storage_path)
    }
}

#[cfg(feature = "sqlite")]
#[derive(Clone, Debug)]
pub struct SqliteSessionStore {
    json: LocalSessionStore,
    db_path: PathBuf,
}

#[cfg(feature = "sqlite")]
impl SqliteSessionStore {
    pub fn new(root: impl AsRef<Path>) -> SessionResult<Self> {
        let json = LocalSessionStore::new(root)?;
        let store = Self {
            db_path: json.root.join("sessions.sqlite3"),
            json,
        };
        store.ensure_schema()?;
        store.import_existing_json()?;
        Ok(store)
    }

    pub fn with_artifact_config(mut self, artifact_config: ArtifactStoreConfig) -> Self {
        self.json = self.json.with_artifact_config(artifact_config);
        self
    }

    pub fn save_session(&self, session: &Session) -> SessionResult<()> {
        self.json.save_session(session)?;
        self.upsert_session(session)
    }

    pub fn append_session_message(
        &self,
        id: &SessionId,
        message: SessionMessage,
    ) -> SessionResult<()> {
        let mut session = self.load(id)?;
        session.messages.push(message);
        session.updated_at = Utc::now();
        self.save_session(&session)
    }

    pub fn add_session_usage(&self, id: &SessionId, usage: &TokenUsage) -> SessionResult<()> {
        let mut session = self.load(id)?;
        session.usage.add_assign(usage);
        session.updated_at = Utc::now();
        self.save_session(&session)
    }

    pub fn add_session_cost(&self, id: &SessionId, cost_usd: f64) -> SessionResult<()> {
        let mut session = self.load(id)?;
        session.cost_usd += cost_usd;
        session.updated_at = Utc::now();
        self.save_session(&session)
    }

    pub fn set_task_plan_legacy_snapshot(
        &self,
        id: &SessionId,
        plan: TaskPlan,
    ) -> SessionResult<TaskPlan> {
        let plan = self.json.set_task_plan_legacy_snapshot(id, plan)?;
        let session = self.json.load(id)?;
        self.upsert_session(&session)?;
        Ok(plan)
    }

    pub fn update_task_plan_step_legacy_snapshot(
        &self,
        id: &SessionId,
        step_id: u64,
        status: TaskPlanStatus,
    ) -> SessionResult<TaskPlan> {
        let plan = self
            .json
            .update_task_plan_step_legacy_snapshot(id, step_id, status)?;
        let session = self.json.load(id)?;
        self.upsert_session(&session)?;
        Ok(plan)
    }

    pub fn clear_task_plan_legacy_snapshot(&self, id: &SessionId) -> SessionResult<()> {
        self.json.clear_task_plan_legacy_snapshot(id)?;
        let session = self.json.load(id)?;
        self.upsert_session(&session)
    }

    pub fn stage_attachments(
        &self,
        session_id: &SessionId,
        project_root: &Path,
        inputs: &[StageAttachmentInput],
        max_file_size: u64,
    ) -> SessionResult<Vec<MessageAttachment>> {
        self.json
            .stage_attachments(session_id, project_root, inputs, max_file_size)
    }

    pub fn resolve_attachment_path(&self, storage_path: &str) -> Option<String> {
        self.json
            .attachment_path(storage_path)
            .ok()
            .map(|path| path.display().to_string())
    }

    pub fn load(&self, id: &SessionId) -> SessionResult<Session> {
        let conn = self.connection()?;
        let json = conn
            .query_row(
                "SELECT json FROM sessions WHERE id = ?1",
                rusqlite::params![id.as_str()],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|source| self.sqlite_error(source))?;
        if let Some(json) = json {
            return serde_json::from_str(&json).map_err(|source| SessionError::Json {
                path: self.db_path.display().to_string(),
                source,
            });
        }

        let session = self.json.load(id)?;
        self.upsert_session(&session)?;
        Ok(session)
    }

    pub fn find_session(&self, query: &str) -> SessionResult<Option<Session>> {
        let exact = SessionId::from(query);
        if self.session_exists(&exact)? {
            return self.load(&exact).map(Some);
        }
        if is_full_session_id(query) {
            return Ok(None);
        }

        let matches = self
            .list_local_sessions(None, None)?
            .into_iter()
            .filter(|summary| summary.id.as_str().starts_with(query))
            .collect::<Vec<_>>();

        if matches.len() == 1 {
            return self.load(&matches[0].id).map(Some);
        }
        Ok(None)
    }

    pub fn resume_last(&self, project_path: Option<&str>) -> SessionResult<Option<Session>> {
        let mut sessions = self.list_local_sessions(project_path, Some(1))?;
        if let Some(summary) = sessions.pop() {
            return self.load(&summary.id).map(Some);
        }
        Ok(None)
    }

    pub fn list_local_sessions(
        &self,
        project_path: Option<&str>,
        limit: Option<u64>,
    ) -> SessionResult<Vec<SessionSummary>> {
        let conn = self.connection()?;
        let mut sessions = if let Some(project_path) = project_path {
            let mut stmt = conn
                .prepare(
                    "SELECT json FROM sessions WHERE project_path = ?1 ORDER BY updated_at DESC",
                )
                .map_err(|source| self.sqlite_error(source))?;
            let rows = stmt
                .query_map(rusqlite::params![project_path], |row| {
                    row.get::<_, String>(0)
                })
                .map_err(|source| self.sqlite_error(source))?;
            collect_session_summaries(rows, &self.db_path)?
        } else {
            let mut stmt = conn
                .prepare("SELECT json FROM sessions ORDER BY updated_at DESC")
                .map_err(|source| self.sqlite_error(source))?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(|source| self.sqlite_error(source))?;
            collect_session_summaries(rows, &self.db_path)?
        };

        if let Some(limit) = limit {
            sessions.truncate(limit as usize);
        }
        Ok(sessions)
    }

    pub fn create_checkpoint(
        &self,
        session: &Session,
        label: impl Into<String>,
        trigger: CheckpointTrigger,
        description: impl Into<String>,
    ) -> SessionResult<LocalCheckpoint> {
        let checkpoint = self
            .json
            .create_checkpoint(session, label, trigger, description)?;
        self.sync_checkpoints(&session.id)?;
        Ok(checkpoint)
    }

    pub fn create_checkpoint_with_workspace_snapshot(
        &self,
        session: &Session,
        label: impl Into<String>,
        trigger: CheckpointTrigger,
        description: impl Into<String>,
        project_root: impl AsRef<Path>,
        requests: &[WorkspaceSnapshotRequest],
    ) -> SessionResult<LocalCheckpoint> {
        let checkpoint = self.json.create_checkpoint_with_workspace_snapshot(
            session,
            label,
            trigger,
            description,
            project_root,
            requests,
        )?;
        self.upsert_checkpoint(&checkpoint)?;
        Ok(checkpoint)
    }

    pub fn create_runtime_checkpoint(
        &self,
        session_id: &SessionId,
        label: impl Into<String>,
        trigger: CheckpointTrigger,
        description: impl Into<String>,
        runtime_state: Value,
    ) -> SessionResult<LocalCheckpoint> {
        let checkpoint = self.json.create_runtime_checkpoint(
            session_id,
            label,
            trigger,
            description,
            runtime_state,
        )?;
        let session = self.json.load(session_id)?;
        self.upsert_session(&session)?;
        self.upsert_checkpoint(&checkpoint)?;
        Ok(checkpoint)
    }

    pub fn save_checkpoint(&self, checkpoint: &LocalCheckpoint) -> SessionResult<()> {
        self.json.save_checkpoint(checkpoint)?;
        self.upsert_checkpoint(checkpoint)
    }

    pub fn load_checkpoint(
        &self,
        session_id: &SessionId,
        checkpoint_id: &CheckpointId,
    ) -> SessionResult<LocalCheckpoint> {
        let conn = self.connection()?;
        let json = conn
            .query_row(
                "SELECT json FROM checkpoints WHERE session_id = ?1 AND id = ?2",
                rusqlite::params![session_id.as_str(), checkpoint_id.as_str()],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|source| self.sqlite_error(source))?;
        if let Some(json) = json {
            return serde_json::from_str(&json).map_err(|source| SessionError::Json {
                path: self.db_path.display().to_string(),
                source,
            });
        }

        let checkpoint = self.json.load_checkpoint(session_id, checkpoint_id)?;
        self.upsert_checkpoint(&checkpoint)?;
        Ok(checkpoint)
    }

    pub fn list_checkpoints(
        &self,
        session_id: &SessionId,
    ) -> SessionResult<Vec<LocalCheckpointMetadata>> {
        let conn = self.connection()?;
        let mut stmt = conn
            .prepare("SELECT json FROM checkpoints WHERE session_id = ?1 ORDER BY created_at DESC")
            .map_err(|source| self.sqlite_error(source))?;
        let rows = stmt
            .query_map(rusqlite::params![session_id.as_str()], |row| {
                row.get::<_, String>(0)
            })
            .map_err(|source| self.sqlite_error(source))?;
        let mut checkpoints = Vec::new();
        for row in rows {
            let json = row.map_err(|source| self.sqlite_error(source))?;
            let checkpoint = serde_json::from_str::<LocalCheckpoint>(&json).map_err(|source| {
                SessionError::Json {
                    path: self.db_path.display().to_string(),
                    source,
                }
            })?;
            checkpoints.push(checkpoint.metadata);
        }
        Ok(checkpoints)
    }

    pub fn restore_checkpoint(
        &self,
        session_id: &SessionId,
        checkpoint_id: &CheckpointId,
    ) -> SessionResult<Session> {
        let session = self.json.restore_checkpoint(session_id, checkpoint_id)?;
        self.upsert_session(&session)?;
        self.sync_checkpoints(session_id)?;
        Ok(session)
    }

    pub fn undo(&self, session_id: &SessionId) -> SessionResult<Session> {
        let session = self.json.undo(session_id)?;
        self.upsert_session(&session)?;
        self.sync_checkpoints(session_id)?;
        Ok(session)
    }

    pub fn session_history(&self, query: SessionHistoryQuery) -> SessionResult<SessionHistory> {
        let session = self.load(&query.session_id)?;
        let checkpoints = self.list_checkpoints(&query.session_id)?;
        let event_page = self.session_events(SessionEventQuery {
            session_id: query.session_id,
            tail: query.event_tail,
        })?;
        let plans = project_session_plan_history(session.plan.as_ref(), &event_page.events);
        Ok(SessionHistory {
            session,
            checkpoints,
            events: event_page.events,
            plans,
            event_log_diagnostics: event_page.diagnostics,
            event_log_repair: event_page.repair,
        })
    }

    pub fn session_events(&self, query: SessionEventQuery) -> SessionResult<SessionEventPage> {
        if let Some(tail) = query.tail {
            let mut events = self.read_events_tail_from_sqlite(&query.session_id, tail)?;
            if events.is_empty() && self.json.event_log_path(&query.session_id).exists() {
                events = self
                    .json
                    .session_events(SessionEventQuery {
                        session_id: query.session_id.clone(),
                        tail: Some(tail),
                    })?
                    .events;
            }
            return Ok(SessionEventPage {
                session_id: query.session_id,
                events,
                diagnostics: Vec::new(),
                repair: None,
            });
        }

        let mut events = self.read_events_from_sqlite(&query.session_id)?;
        let mut diagnostics = Vec::new();
        let mut repair = None;
        if events.is_empty() && self.json.event_log_path(&query.session_id).exists() {
            let page = self.sync_events(&query.session_id)?;
            diagnostics = page.diagnostics;
            repair = page.repair;
            events = self.read_events_from_sqlite(&query.session_id)?;
        }
        Ok(SessionEventPage {
            session_id: query.session_id,
            events,
            diagnostics,
            repair,
        })
    }

    pub fn compact_noop_event_log(
        &self,
        session_id: &SessionId,
        dry_run: bool,
    ) -> SessionResult<SessionEventLogCompaction> {
        let compaction = self.json.compact_noop_event_log(session_id, dry_run)?;
        if !dry_run && (compaction.pruned_noop_event_count > 0 || compaction.invalid_line_count > 0)
        {
            let _ = self.sync_events(session_id)?;
        }
        Ok(compaction)
    }

    pub fn export_bundle(&self, session_id: &SessionId) -> SessionResult<SessionBundle> {
        let session = self.load(session_id)?;
        let checkpoints = self
            .list_checkpoints(session_id)?
            .into_iter()
            .map(|checkpoint| self.load_checkpoint(session_id, &checkpoint.id))
            .collect::<SessionResult<Vec<_>>>()?;
        let events = self
            .session_events(SessionEventQuery {
                session_id: session_id.clone(),
                tail: None,
            })?
            .events;
        Ok(SessionBundle {
            schema_version: SESSION_BUNDLE_SCHEMA_VERSION,
            session,
            checkpoints,
            events,
            attachments: self.json.bundle_attachments(session_id)?,
            artifacts: self.json.bundle_artifacts(session_id)?,
            artifact_manifest: self.json.read_artifact_manifest(session_id).ok(),
        })
    }

    pub fn import_bundle(
        &self,
        bundle: SessionBundle,
        options: ImportBundleOptions,
    ) -> SessionResult<SessionId> {
        if bundle.schema_version != SESSION_BUNDLE_SCHEMA_VERSION {
            return Err(SessionError::UnsupportedBundleSchema(bundle.schema_version));
        }
        if self.session_exists(&bundle.session.id)? && !options.overwrite {
            return Err(SessionError::SessionAlreadyExists(
                bundle.session.id.as_str().to_owned(),
            ));
        }

        let session_id = bundle.session.id.clone();
        let sqlite_bundle = bundle.clone();
        let imported = self.json.import_bundle(bundle, options)?;
        self.upsert_session(&sqlite_bundle.session)?;
        self.replace_checkpoints(&session_id, &sqlite_bundle.checkpoints)?;
        self.replace_events(&session_id, &sqlite_bundle.events)?;
        Ok(imported)
    }

    pub fn migrate_python_sessions(
        &self,
        python_save_dir: impl AsRef<Path>,
    ) -> SessionResult<Vec<SessionId>> {
        let migrated = self.json.migrate_python_sessions(python_save_dir)?;
        for session_id in &migrated {
            let session = self.json.load(session_id)?;
            self.upsert_session(&session)?;
            self.sync_checkpoints(session_id)?;
            let _ = self.sync_events(session_id)?;
        }
        Ok(migrated)
    }

    pub fn event_log_path(&self, id: &SessionId) -> PathBuf {
        self.json.event_log_path(id)
    }

    fn connection(&self) -> SessionResult<rusqlite::Connection> {
        rusqlite::Connection::open(&self.db_path).map_err(|source| self.sqlite_error(source))
    }

    fn sqlite_error(&self, source: rusqlite::Error) -> SessionError {
        SessionError::Sqlite {
            path: self.db_path.display().to_string(),
            source,
        }
    }

    fn ensure_schema(&self) -> SessionResult<()> {
        let conn = self.connection()?;
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                project_path TEXT NOT NULL,
                message_count INTEGER NOT NULL,
                prompt_tokens INTEGER NOT NULL,
                completion_tokens INTEGER NOT NULL,
                total_tokens INTEGER NOT NULL,
                model_name TEXT NOT NULL,
                cost_usd REAL NOT NULL,
                first_message TEXT,
                json TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS sessions_project_updated_idx
                ON sessions(project_path, updated_at DESC);
            CREATE TABLE IF NOT EXISTS messages (
                session_id TEXT NOT NULL,
                message_index INTEGER NOT NULL,
                timestamp TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT,
                json TEXT NOT NULL,
                PRIMARY KEY(session_id, message_index)
            );
            CREATE TABLE IF NOT EXISTS events (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                run_id TEXT NOT NULL,
                sequence INTEGER NOT NULL,
                timestamp TEXT NOT NULL,
                event_type TEXT NOT NULL,
                json TEXT NOT NULL,
                UNIQUE(session_id, run_id, sequence)
            );
            CREATE INDEX IF NOT EXISTS events_session_sequence_idx
                ON events(session_id, sequence);
            CREATE INDEX IF NOT EXISTS events_session_timestamp_idx
                ON events(session_id, timestamp);
            CREATE TABLE IF NOT EXISTS checkpoints (
                id TEXT NOT NULL,
                session_id TEXT NOT NULL,
                created_at TEXT NOT NULL,
                label TEXT NOT NULL,
                message_count INTEGER NOT NULL,
                total_tokens INTEGER NOT NULL,
                trigger TEXT NOT NULL,
                json TEXT NOT NULL,
                PRIMARY KEY(session_id, id)
            );
            CREATE INDEX IF NOT EXISTS checkpoints_session_created_idx
                ON checkpoints(session_id, created_at DESC);
            "#,
        )
        .map_err(|source| self.sqlite_error(source))?;
        Ok(())
    }

    fn import_existing_json(&self) -> SessionResult<()> {
        for summary in self.json.scan_sessions()? {
            let session = self.json.load(&summary.id)?;
            self.upsert_session(&session)?;
            self.sync_checkpoints(&session.id)?;
        }
        Ok(())
    }

    fn upsert_session(&self, session: &Session) -> SessionResult<()> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction()
            .map_err(|source| self.sqlite_error(source))?;
        let summary = summary_for(session);
        let json = serialize_for_store(&self.db_path, session)?;
        tx.execute(
            r#"
            INSERT OR REPLACE INTO sessions (
                id, created_at, updated_at, project_path, message_count,
                prompt_tokens, completion_tokens, total_tokens, model_name,
                cost_usd, first_message, json
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            "#,
            rusqlite::params![
                session.id.as_str(),
                session.created_at.to_rfc3339(),
                session.updated_at.to_rfc3339(),
                session.project_path.as_str(),
                u64_to_i64(summary.message_count),
                u64_to_i64(session.usage.prompt_tokens),
                u64_to_i64(session.usage.completion_tokens),
                u64_to_i64(session.usage.total_tokens),
                session.model_name.as_str(),
                session.cost_usd,
                summary.first_message.as_deref(),
                json,
            ],
        )
        .map_err(|source| self.sqlite_error(source))?;
        tx.execute(
            "DELETE FROM messages WHERE session_id = ?1",
            rusqlite::params![session.id.as_str()],
        )
        .map_err(|source| self.sqlite_error(source))?;
        for (index, message) in session.messages.iter().enumerate() {
            tx.execute(
                r#"
                INSERT INTO messages (
                    session_id, message_index, timestamp, role, content, json
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                "#,
                rusqlite::params![
                    session.id.as_str(),
                    u64_to_i64(index as u64),
                    message.timestamp.to_rfc3339(),
                    message_role_name(&message.message.role),
                    message.message.content.as_deref(),
                    serialize_for_store(&self.db_path, message)?,
                ],
            )
            .map_err(|source| self.sqlite_error(source))?;
        }
        tx.commit().map_err(|source| self.sqlite_error(source))
    }

    fn upsert_checkpoint(&self, checkpoint: &LocalCheckpoint) -> SessionResult<()> {
        let conn = self.connection()?;
        conn.execute(
            r#"
            INSERT OR REPLACE INTO checkpoints (
                id, session_id, created_at, label, message_count,
                total_tokens, trigger, json
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            "#,
            rusqlite::params![
                checkpoint.metadata.id.as_str(),
                checkpoint.metadata.session_id.as_str(),
                checkpoint.metadata.created_at.to_rfc3339(),
                checkpoint.metadata.label.as_str(),
                u64_to_i64(checkpoint.metadata.message_count),
                u64_to_i64(checkpoint.metadata.total_tokens),
                checkpoint_trigger_name(checkpoint.metadata.trigger),
                serialize_for_store(&self.db_path, checkpoint)?,
            ],
        )
        .map_err(|source| self.sqlite_error(source))?;
        Ok(())
    }

    fn sync_checkpoints(&self, session_id: &SessionId) -> SessionResult<()> {
        let checkpoints = self
            .json
            .list_checkpoints(session_id)?
            .into_iter()
            .map(|checkpoint| self.json.load_checkpoint(session_id, &checkpoint.id))
            .collect::<SessionResult<Vec<_>>>()?;
        self.replace_checkpoints(session_id, &checkpoints)
    }

    fn replace_checkpoints(
        &self,
        session_id: &SessionId,
        checkpoints: &[LocalCheckpoint],
    ) -> SessionResult<()> {
        let conn = self.connection()?;
        conn.execute(
            "DELETE FROM checkpoints WHERE session_id = ?1",
            rusqlite::params![session_id.as_str()],
        )
        .map_err(|source| self.sqlite_error(source))?;
        for checkpoint in checkpoints {
            self.upsert_checkpoint(checkpoint)?;
        }
        Ok(())
    }

    fn insert_event(&self, event: &RuntimeEvent) -> SessionResult<()> {
        let conn = self.connection()?;
        conn.execute(
            r#"
            INSERT OR REPLACE INTO events (
                id, session_id, run_id, sequence, timestamp, event_type, json
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
            rusqlite::params![
                event.id.as_str(),
                event.session_id.as_str(),
                event.run_id.as_str(),
                u64_to_i64(event.sequence),
                event.timestamp.to_rfc3339(),
                event_type_name(event.event_type),
                serialize_for_store(&self.db_path, event)?,
            ],
        )
        .map_err(|source| self.sqlite_error(source))?;
        Ok(())
    }

    fn replace_events(&self, session_id: &SessionId, events: &[RuntimeEvent]) -> SessionResult<()> {
        let conn = self.connection()?;
        conn.execute(
            "DELETE FROM events WHERE session_id = ?1",
            rusqlite::params![session_id.as_str()],
        )
        .map_err(|source| self.sqlite_error(source))?;
        for event in events {
            self.insert_event(event)?;
        }
        Ok(())
    }

    fn sync_events(&self, session_id: &SessionId) -> SessionResult<SessionEventPage> {
        let page = self.json.session_events(SessionEventQuery {
            session_id: session_id.clone(),
            tail: None,
        })?;
        self.replace_events(session_id, &page.events)?;
        Ok(page)
    }

    fn read_events_from_sqlite(&self, session_id: &SessionId) -> SessionResult<Vec<RuntimeEvent>> {
        let conn = self.connection()?;
        let mut stmt = conn
            .prepare(
                "SELECT json FROM events WHERE session_id = ?1 ORDER BY timestamp ASC, rowid ASC",
            )
            .map_err(|source| self.sqlite_error(source))?;
        let rows = stmt
            .query_map(rusqlite::params![session_id.as_str()], |row| {
                row.get::<_, String>(0)
            })
            .map_err(|source| self.sqlite_error(source))?;
        let mut events = Vec::new();
        for row in rows {
            let json = row.map_err(|source| self.sqlite_error(source))?;
            events.push(
                serde_json::from_str::<RuntimeEvent>(&json).map_err(|source| {
                    SessionError::Json {
                        path: self.db_path.display().to_string(),
                        source,
                    }
                })?,
            );
        }
        Ok(events)
    }

    fn read_events_tail_from_sqlite(
        &self,
        session_id: &SessionId,
        tail: usize,
    ) -> SessionResult<Vec<RuntimeEvent>> {
        if tail == 0 {
            return Ok(Vec::new());
        }
        let conn = self.connection()?;
        let mut stmt = conn
            .prepare(
                "SELECT json FROM events WHERE session_id = ?1 ORDER BY timestamp DESC, rowid DESC LIMIT ?2",
            )
            .map_err(|source| self.sqlite_error(source))?;
        let limit = i64::try_from(tail).unwrap_or(i64::MAX);
        let rows = stmt
            .query_map(rusqlite::params![session_id.as_str(), limit], |row| {
                row.get::<_, String>(0)
            })
            .map_err(|source| self.sqlite_error(source))?;
        let mut events = Vec::new();
        for row in rows {
            let json = row.map_err(|source| self.sqlite_error(source))?;
            events.push(
                serde_json::from_str::<RuntimeEvent>(&json).map_err(|source| {
                    SessionError::Json {
                        path: self.db_path.display().to_string(),
                        source,
                    }
                })?,
            );
        }
        events.reverse();
        Ok(events)
    }

    fn session_exists(&self, id: &SessionId) -> SessionResult<bool> {
        let conn = self.connection()?;
        let exists = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ?1)",
                rusqlite::params![id.as_str()],
                |row| row.get::<_, i64>(0),
            )
            .map_err(|source| self.sqlite_error(source))?;
        Ok(exists != 0 || self.json.session_path(id).exists())
    }

    pub fn delete_session(&self, id: &SessionId) -> SessionResult<()> {
        self.json.delete_session(id)?;
        let conn = self.connection()?;
        conn.execute(
            "DELETE FROM sessions WHERE id = ?1",
            rusqlite::params![id.as_str()],
        )
        .map_err(|source| self.sqlite_error(source))?;
        conn.execute(
            "DELETE FROM events WHERE session_id = ?1",
            rusqlite::params![id.as_str()],
        )
        .map_err(|source| self.sqlite_error(source))?;
        conn.execute(
            "DELETE FROM checkpoints WHERE session_id = ?1",
            rusqlite::params![id.as_str()],
        )
        .map_err(|source| self.sqlite_error(source))?;
        Ok(())
    }
}

#[cfg(feature = "sqlite")]
#[async_trait]
impl SessionStore for SqliteSessionStore {
    async fn create_session(&self, input: CreateSession) -> CoreResult<Session> {
        let now = Utc::now();
        let session = Session {
            id: SessionId::new(),
            created_at: now,
            updated_at: now,
            project_path: input.project_path,
            messages: Vec::new(),
            usage: TokenUsage::default(),
            model_name: input.model_name,
            cost_usd: 0.0,
            plan: None,
            active_run_id: None,
            runs: Vec::new(),
            runtime_state: Value::Null,
        };
        self.save_session(&session).map_err(CoreError::from)?;
        let _ = self.create_checkpoint(
            &session,
            "session start",
            CheckpointTrigger::SessionStart,
            "new session",
        );
        Ok(session)
    }

    async fn load_session(&self, id: SessionId) -> CoreResult<Session> {
        self.load(&id).map_err(CoreError::from)
    }

    async fn append_message(&self, id: SessionId, message: SessionMessage) -> CoreResult<()> {
        self.append_session_message(&id, message)
            .map_err(CoreError::from)
    }

    async fn add_usage(&self, id: SessionId, usage: TokenUsage) -> CoreResult<()> {
        self.add_session_usage(&id, &usage).map_err(CoreError::from)
    }

    async fn add_cost(&self, id: SessionId, cost_usd: f64) -> CoreResult<()> {
        self.add_session_cost(&id, cost_usd)
            .map_err(CoreError::from)
    }

    async fn append_event(&self, event: RuntimeEvent) -> CoreResult<()> {
        self.json.append_event(event.clone()).await?;
        self.insert_event(&event).map_err(CoreError::from)
    }

    async fn list_sessions(&self, query: SessionQuery) -> CoreResult<Vec<SessionSummary>> {
        self.list_local_sessions(query.project_path.as_deref(), query.limit)
            .map_err(CoreError::from)
    }

    async fn store_artifact(
        &self,
        session_id: SessionId,
        bytes: Vec<u8>,
        mime_type: String,
        preview: Option<String>,
        origin: Option<String>,
        trust: Option<String>,
    ) -> CoreResult<Option<ArtifactRef>> {
        self.json
            .write_artifact(&session_id, &bytes, mime_type, preview, origin, trust)
            .map(Some)
            .map_err(CoreError::from)
    }

    async fn create_runtime_checkpoint(
        &self,
        id: SessionId,
        label: String,
        trigger: String,
        description: String,
        runtime_state: Value,
    ) -> CoreResult<Option<CheckpointId>> {
        let trigger = checkpoint_trigger_from_runtime(&trigger);
        let checkpoint = self
            .create_runtime_checkpoint(&id, label, trigger, description, runtime_state)
            .map_err(CoreError::from)?;
        Ok(Some(checkpoint.metadata.id))
    }

    fn resolve_attachment_path(&self, storage_path: &str) -> Option<String> {
        SqliteSessionStore::resolve_attachment_path(self, storage_path)
    }
}

fn project_task_run(session: &mut Session, run: TaskRun) -> bool {
    let run_id = run.id.clone();
    let status = run.status;
    if let Some(existing) = session
        .runs
        .iter_mut()
        .find(|existing| existing.id == run_id)
    {
        *existing = run;
    } else {
        session.runs.push(run);
    }
    update_active_run(session, &run_id, status);
    true
}

fn project_session_plan_history(
    snapshot_plan: Option<&TaskPlan>,
    events: &[RuntimeEvent],
) -> Vec<TaskPlan> {
    let mut plans = Vec::new();
    for event in events {
        match &event.payload {
            EventPayload::TaskPlanCreated(payload) | EventPayload::TaskPlanUpdated(payload) => {
                let mut plan = payload.plan.clone();
                plan.updated_at = event.timestamp;
                upsert_session_plan_history(&mut plans, plan);
            }
            EventPayload::PlanApproved(payload) => {
                if let Some(plan) = find_session_plan_history_mut(
                    &mut plans,
                    &payload.approval.plan_id,
                    payload.approval.plan_revision,
                ) {
                    project_plan_approval(plan, &payload.approval, event.timestamp);
                }
            }
            EventPayload::PlanRejected(payload) => {
                if let Some(plan) = find_session_plan_history_mut(
                    &mut plans,
                    &payload.approval.plan_id,
                    payload.approval.plan_revision,
                ) {
                    project_plan_approval(plan, &payload.approval, event.timestamp);
                }
            }
            EventPayload::PlanClarificationRequested(payload) => {
                if let Some(plan) = find_session_plan_history_mut(
                    &mut plans,
                    &payload.plan_id,
                    payload.plan_revision,
                ) {
                    plan.run_id = Some(payload.run_id.clone());
                    plan.status = TaskPlanLifecycleStatus::Blocked;
                    plan.approval_required = false;
                    plan.clarification = Some(payload.clarification.clone());
                    mark_plan_blocked_step(plan);
                    plan.updated_at = event.timestamp;
                }
            }
            EventPayload::PlanClarificationReceived(payload) => {
                if let Some(plan) = find_session_plan_history_mut(
                    &mut plans,
                    &payload.plan_id,
                    payload.plan_revision,
                ) {
                    plan.clarification = None;
                    let approved_step_clarification =
                        plan.approved_by_user && complete_blocked_clarification_step(plan);
                    if approved_step_clarification {
                        plan.status = TaskPlanLifecycleStatus::Approved;
                    } else if !task_plan_lifecycle_is_terminal(plan.status) {
                        plan.status = TaskPlanLifecycleStatus::Draft;
                    }
                    plan.updated_at = event.timestamp;
                }
            }
            EventPayload::ReplanRequested(payload) => {
                if let Some(plan) = find_session_plan_history_mut(
                    &mut plans,
                    &payload.plan_id,
                    payload.from_revision,
                ) {
                    if !plan.replans.iter().any(|record| {
                        record.run_id == payload.run_id
                            && record.plan_id == payload.plan_id
                            && record.from_revision == payload.from_revision
                            && record.reason == payload.reason
                    }) {
                        plan.replans.push(TaskPlanReplanRecord {
                            id: opend_protocol::ReplanId::new(),
                            run_id: payload.run_id.clone(),
                            plan_id: payload.plan_id.clone(),
                            from_revision: payload.from_revision,
                            to_revision: payload.from_revision.saturating_add(1),
                            reason: payload.reason.clone(),
                            requires_reapproval: true,
                            created_at: event.timestamp,
                        });
                    }
                    plan.status = TaskPlanLifecycleStatus::Superseded;
                    converge_plan_steps_for_terminal(plan, TaskPlanLifecycleStatus::Superseded);
                    plan.updated_at = event.timestamp;
                }
            }
            EventPayload::PlanStepStarted(payload)
            | EventPayload::PlanStepCompleted(payload)
            | EventPayload::PlanStepFailed(payload) => {
                if let Some(plan) = find_session_plan_history_mut(
                    &mut plans,
                    &payload.plan_id,
                    payload.plan_revision,
                ) {
                    if let Some(step) = plan
                        .steps
                        .iter_mut()
                        .find(|step| step.step_id == payload.step_id)
                    {
                        step.status = payload.status;
                        if !payload.evidence.is_empty() {
                            step.evidence = payload.evidence.clone();
                        }
                        if matches!(payload.status, TaskPlanStatus::Running)
                            && !task_plan_lifecycle_is_terminal(plan.status)
                        {
                            plan.status = TaskPlanLifecycleStatus::Running;
                            plan.approval_required = false;
                        }
                        plan.updated_at = event.timestamp;
                    }
                }
            }
            EventPayload::TaskRunCompleted(payload)
            | EventPayload::TaskRunFailed(payload)
            | EventPayload::TaskRunCancelled(payload) => {
                for plan in plans.iter_mut().filter(|plan| {
                    plan.run_id
                        .as_ref()
                        .is_some_and(|run_id| run_id == &payload.run_id)
                        && !task_plan_lifecycle_is_terminal(plan.status)
                }) {
                    let terminal_plan_status = match payload.status {
                        TaskRunStatus::Completed => Some(TaskPlanLifecycleStatus::Done),
                        TaskRunStatus::Failed => Some(TaskPlanLifecycleStatus::Failed),
                        TaskRunStatus::Cancelled => Some(TaskPlanLifecycleStatus::Cancelled),
                        _ => None,
                    };
                    if let Some(status) = terminal_plan_status {
                        converge_plan_steps_for_terminal(plan, status);
                        plan.status = status;
                    }
                    plan.approval_required = false;
                    plan.requires_reapproval = false;
                    plan.updated_at = event.timestamp;
                }
            }
            _ => {}
        }
    }
    if let Some(plan) = snapshot_plan {
        upsert_session_plan_history(&mut plans, plan.clone());
    }
    plans
}

fn upsert_session_plan_history(plans: &mut Vec<TaskPlan>, plan: TaskPlan) -> bool {
    if let Some(index) = plans.iter().position(|existing| existing.id == plan.id) {
        if stale_plan_update_after_terminal(Some(&plans[index]), &plan, plan.updated_at) {
            return false;
        }
        plans[index] = plan;
    } else {
        plans.push(plan);
    }
    true
}

fn find_session_plan_history_mut<'a>(
    plans: &'a mut [TaskPlan],
    plan_id: &PlanId,
    revision: u64,
) -> Option<&'a mut TaskPlan> {
    plans
        .iter_mut()
        .find(|plan| &plan.id == plan_id && plan.revision == revision)
}

fn project_task_run_status(
    session: &mut Session,
    run_id: &RunId,
    status: TaskRunStatus,
    timestamp: DateTime<Utc>,
) -> bool {
    let run = ensure_task_run(session, run_id, timestamp);
    run.status = status;
    run.updated_at = timestamp;
    run.last_event_at = Some(timestamp);
    update_active_run(session, run_id, status);
    true
}

fn project_task_run_approval(
    session: &mut Session,
    approval: &TaskPlanApprovalRecord,
    status: TaskRunStatus,
    timestamp: DateTime<Utc>,
) -> bool {
    let run = ensure_task_run(session, &approval.run_id, timestamp);
    if !run
        .approvals
        .iter()
        .any(|existing| existing.id == approval.id)
    {
        run.approvals.push(approval.clone());
    }
    run.active_plan_id = Some(approval.plan_id.clone());
    run.status = status;
    run.updated_at = timestamp;
    update_active_run(session, &approval.run_id, status);
    true
}

fn ensure_task_run<'a>(
    session: &'a mut Session,
    run_id: &RunId,
    timestamp: DateTime<Utc>,
) -> &'a mut TaskRun {
    if let Some(index) = session.runs.iter().position(|run| &run.id == run_id) {
        return &mut session.runs[index];
    }
    session.runs.push(TaskRun {
        id: run_id.clone(),
        session_id: session.id.clone(),
        mode: session
            .plan
            .as_ref()
            .map(|plan| plan.mode)
            .unwrap_or(RunMode::Auto),
        status: TaskRunStatus::Intake,
        source: TaskRunSource::Runtime,
        active_plan_id: session.plan.as_ref().map(|plan| plan.id.clone()),
        approvals: Vec::new(),
        created_at: timestamp,
        updated_at: timestamp,
        last_event_at: Some(timestamp),
        deadline_at: None,
        budget_summary: None,
        worker_graph: None,
        cancel_requested_at: None,
        cancel_completed_at: None,
        cancel_latency_ms: None,
    });
    session.runs.last_mut().expect("task run just inserted")
}

fn update_active_run(session: &mut Session, run_id: &RunId, status: TaskRunStatus) {
    if task_run_status_is_terminal(status) {
        if session
            .active_run_id
            .as_ref()
            .is_some_and(|active| active == run_id)
        {
            session.active_run_id = None;
        }
    } else {
        session.active_run_id = Some(run_id.clone());
    }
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

fn task_plan_lifecycle_is_terminal(status: TaskPlanLifecycleStatus) -> bool {
    matches!(
        status,
        TaskPlanLifecycleStatus::Done
            | TaskPlanLifecycleStatus::Rejected
            | TaskPlanLifecycleStatus::Cancelled
            | TaskPlanLifecycleStatus::Superseded
            | TaskPlanLifecycleStatus::Failed
    )
}

fn task_plan_step_is_terminal(status: TaskPlanStatus) -> bool {
    matches!(
        status,
        TaskPlanStatus::Done
            | TaskPlanStatus::Blocked
            | TaskPlanStatus::Skipped
            | TaskPlanStatus::Superseded
            | TaskPlanStatus::Cancelled
            | TaskPlanStatus::Failed
    )
}

fn stale_plan_update_after_terminal(
    existing: Option<&TaskPlan>,
    candidate: &TaskPlan,
    timestamp: DateTime<Utc>,
) -> bool {
    let Some(existing) = existing else {
        return false;
    };
    let same_identity = existing.id == candidate.id
        && existing.run_id == candidate.run_id
        && existing.revision >= candidate.revision;
    same_identity
        && task_plan_lifecycle_is_terminal(existing.status)
        && !task_plan_lifecycle_is_terminal(candidate.status)
        && timestamp <= existing.updated_at
}

fn mark_plan_blocked_step(plan: &mut TaskPlan) {
    let index = plan
        .steps
        .iter()
        .position(|step| matches!(step.status, TaskPlanStatus::Running))
        .or_else(|| {
            plan.steps
                .iter()
                .position(|step| matches!(step.status, TaskPlanStatus::Pending))
        });
    if let Some(index) = index {
        let step = &mut plan.steps[index];
        step.status = TaskPlanStatus::Blocked;
        if step.evidence.is_empty() {
            step.evidence.push("clarification_required".to_owned());
        }
    }
}

fn complete_blocked_clarification_step(plan: &mut TaskPlan) -> bool {
    let Some(step) = plan.steps.iter_mut().find(|step| {
        matches!(
            step.status,
            TaskPlanStatus::Blocked | TaskPlanStatus::Running
        ) && step.kind == TaskPlanStepKind::Clarify
    }) else {
        return false;
    };
    step.status = TaskPlanStatus::Done;
    if step.evidence.is_empty() {
        step.evidence
            .push("clarification_response_recorded".to_owned());
    }
    true
}

fn converge_plan_steps_for_terminal(plan: &mut TaskPlan, status: TaskPlanLifecycleStatus) {
    for step in &mut plan.steps {
        if task_plan_step_is_terminal(step.status) {
            continue;
        }
        match status {
            TaskPlanLifecycleStatus::Done => {
                step.status = TaskPlanStatus::Done;
                if step.evidence.is_empty() {
                    step.evidence.push("task_run_completed".to_owned());
                }
            }
            TaskPlanLifecycleStatus::Failed => {
                step.status = if matches!(step.status, TaskPlanStatus::Running) {
                    TaskPlanStatus::Failed
                } else {
                    TaskPlanStatus::Skipped
                };
                if step.evidence.is_empty() {
                    step.evidence.push("task_run_failed".to_owned());
                }
            }
            TaskPlanLifecycleStatus::Cancelled => {
                step.status = if matches!(step.status, TaskPlanStatus::Running) {
                    TaskPlanStatus::Cancelled
                } else {
                    TaskPlanStatus::Skipped
                };
                if step.evidence.is_empty() {
                    step.evidence.push("task_run_cancelled".to_owned());
                }
            }
            TaskPlanLifecycleStatus::Superseded => {
                step.status = TaskPlanStatus::Superseded;
                if step.evidence.is_empty() {
                    step.evidence.push("plan_superseded".to_owned());
                }
            }
            _ => {}
        }
    }
}

fn materialize_legacy_task_run_projection(mut session: Session) -> Session {
    let Some(plan) = session.plan.as_mut() else {
        return session;
    };
    if plan.run_id.is_some() {
        return session;
    }
    let run_id = RunId::from(format!(
        "legacy-{}-rev-{}",
        session.id.as_str(),
        plan.revision.max(1)
    ));
    plan.run_id = Some(run_id.clone());
    let status = task_run_status_from_plan(plan.status);
    let run = TaskRun {
        id: run_id.clone(),
        session_id: session.id.clone(),
        mode: plan.mode,
        status,
        source: TaskRunSource::LegacyProjection,
        active_plan_id: Some(plan.id.clone()),
        approvals: plan.approvals.clone(),
        created_at: session.created_at,
        updated_at: plan.updated_at,
        last_event_at: Some(plan.updated_at),
        deadline_at: None,
        budget_summary: None,
        worker_graph: None,
        cancel_requested_at: None,
        cancel_completed_at: None,
        cancel_latency_ms: None,
    };
    project_task_run(&mut session, run);
    session
}

fn task_run_status_from_plan(status: TaskPlanLifecycleStatus) -> TaskRunStatus {
    match status {
        TaskPlanLifecycleStatus::Draft => TaskRunStatus::Planning,
        TaskPlanLifecycleStatus::AwaitingApproval => TaskRunStatus::AwaitingPlanApproval,
        TaskPlanLifecycleStatus::Approved => TaskRunStatus::ReadyToExecute,
        TaskPlanLifecycleStatus::Running => TaskRunStatus::Executing,
        TaskPlanLifecycleStatus::Done => TaskRunStatus::Completed,
        TaskPlanLifecycleStatus::Blocked => TaskRunStatus::BlockedOnClarification,
        TaskPlanLifecycleStatus::Rejected | TaskPlanLifecycleStatus::Superseded => {
            TaskRunStatus::Rejected
        }
        TaskPlanLifecycleStatus::Cancelled => TaskRunStatus::Cancelled,
        TaskPlanLifecycleStatus::Failed => TaskRunStatus::Failed,
    }
}

fn project_plan_approval(
    plan: &mut TaskPlan,
    approval: &TaskPlanApprovalRecord,
    timestamp: DateTime<Utc>,
) -> bool {
    if plan.id != approval.plan_id || plan.revision != approval.plan_revision {
        return false;
    }
    plan.run_id = Some(approval.run_id.clone());
    if !plan
        .approvals
        .iter()
        .any(|existing| existing.id == approval.id)
    {
        plan.approvals.push(approval.clone());
    }
    match approval.decision {
        TaskPlanApprovalDecision::Approved => {
            plan.status = TaskPlanLifecycleStatus::Approved;
            plan.approval_required = false;
            plan.requires_reapproval = false;
            plan.approved_by_user = true;
            plan.approved_at = Some(approval.created_at);
            plan.clarification = None;
        }
        TaskPlanApprovalDecision::Rejected | TaskPlanApprovalDecision::RequestChanges => {
            plan.status = TaskPlanLifecycleStatus::Rejected;
            plan.approval_required = false;
            plan.requires_reapproval = false;
            plan.approved_by_user = false;
            plan.approved_at = None;
            plan.clarification = None;
        }
    }
    plan.updated_at = timestamp;
    true
}

#[async_trait]
impl SessionStore for LocalSessionStore {
    async fn create_session(&self, input: CreateSession) -> CoreResult<Session> {
        let now = Utc::now();
        let session = Session {
            id: SessionId::new(),
            created_at: now,
            updated_at: now,
            project_path: input.project_path,
            messages: Vec::new(),
            usage: TokenUsage::default(),
            model_name: input.model_name,
            cost_usd: 0.0,
            plan: None,
            active_run_id: None,
            runs: Vec::new(),
            runtime_state: Value::Null,
        };
        self.save_session(&session).map_err(CoreError::from)?;
        let _ = self.create_checkpoint(
            &session,
            "session start",
            CheckpointTrigger::SessionStart,
            "new session",
        );
        Ok(session)
    }

    async fn load_session(&self, id: SessionId) -> CoreResult<Session> {
        self.load(&id).map_err(CoreError::from)
    }

    async fn append_message(&self, id: SessionId, message: SessionMessage) -> CoreResult<()> {
        self.append_session_message(&id, message)
            .map_err(CoreError::from)
    }

    async fn add_usage(&self, id: SessionId, usage: TokenUsage) -> CoreResult<()> {
        self.add_session_usage(&id, &usage).map_err(CoreError::from)
    }

    async fn add_cost(&self, id: SessionId, cost_usd: f64) -> CoreResult<()> {
        self.add_session_cost(&id, cost_usd)
            .map_err(CoreError::from)
    }

    async fn append_event(&self, event: RuntimeEvent) -> CoreResult<()> {
        self.ensure_dirs().map_err(CoreError::from)?;
        let path = self.event_log_path(&event.session_id);
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|source| {
                CoreError::Runtime(
                    SessionError::Io {
                        path: path.display().to_string(),
                        source,
                    }
                    .to_string(),
                )
            })?;
        let line = serde_json::to_string(&event).map_err(|source| {
            CoreError::Runtime(
                SessionError::Json {
                    path: path.display().to_string(),
                    source,
                }
                .to_string(),
            )
        })?;
        writeln!(file, "{line}").map_err(|source| {
            CoreError::Runtime(
                SessionError::Io {
                    path: path.display().to_string(),
                    source,
                }
                .to_string(),
            )
        })?;
        self.project_task_plan_event(&event)
            .map_err(CoreError::from)?;
        Ok(())
    }

    async fn list_sessions(&self, query: SessionQuery) -> CoreResult<Vec<SessionSummary>> {
        self.list_local_sessions(query.project_path.as_deref(), query.limit)
            .map_err(CoreError::from)
    }

    async fn store_artifact(
        &self,
        session_id: SessionId,
        bytes: Vec<u8>,
        mime_type: String,
        preview: Option<String>,
        origin: Option<String>,
        trust: Option<String>,
    ) -> CoreResult<Option<ArtifactRef>> {
        self.write_artifact(&session_id, &bytes, mime_type, preview, origin, trust)
            .map(Some)
            .map_err(CoreError::from)
    }

    async fn create_runtime_checkpoint(
        &self,
        id: SessionId,
        label: String,
        trigger: String,
        description: String,
        runtime_state: Value,
    ) -> CoreResult<Option<CheckpointId>> {
        let trigger = checkpoint_trigger_from_runtime(&trigger);
        let checkpoint = self
            .create_runtime_checkpoint(&id, label, trigger, description, runtime_state)
            .map_err(CoreError::from)?;
        Ok(Some(checkpoint.metadata.id))
    }

    fn resolve_attachment_path(&self, storage_path: &str) -> Option<String> {
        self.attachment_path(storage_path)
            .ok()
            .map(|path| path.display().to_string())
    }
}

fn summary_for(session: &Session) -> SessionSummary {
    SessionSummary {
        id: session.id.clone(),
        created_at: session.created_at,
        updated_at: session.updated_at,
        project_path: session.project_path.clone(),
        message_count: session.messages.len() as u64,
        usage: session.usage.clone(),
        model_name: session.model_name.clone(),
        cost_usd: session.cost_usd,
        first_message: session
            .messages
            .iter()
            .find(|m| m.message.role == MessageRole::User)
            .and_then(|m| m.message.content.clone())
            .map(|content| truncate_first_message(&content)),
    }
}

fn checkpoint_trigger_from_runtime(trigger: &str) -> CheckpointTrigger {
    match trigger {
        "timed" | "model_timeout" | "timeout" | "cancelled" => CheckpointTrigger::Timed,
        "pre_edit" | "mutation" | "post_mutation" => CheckpointTrigger::PreEdit,
        "pre_command" | "verify_before" | "verify_after" | "permission_denied" => {
            CheckpointTrigger::PreCommand
        }
        "session_start" => CheckpointTrigger::SessionStart,
        _ => CheckpointTrigger::Auto,
    }
}

fn truncate_first_message(content: &str) -> String {
    const MAX_CHARS: usize = 80;
    let mut chars = content.chars();
    let summary = chars.by_ref().take(MAX_CHARS).collect::<String>();
    if chars.next().is_some() {
        format!("{summary}...")
    } else {
        summary
    }
}

fn safe_id(id: &str) -> String {
    id.replace(['/', '\\'], "_").replace("..", "_")
}

fn is_full_session_id(query: &str) -> bool {
    Uuid::parse_str(query).is_ok()
}

fn safe_file_name(name: &str) -> String {
    let sanitized = name
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            ch if ch.is_control() => '_',
            ch => ch,
        })
        .collect::<String>()
        .replace("..", "_");
    if sanitized.trim().is_empty() {
        "attachment".to_owned()
    } else {
        sanitized
    }
}

fn attachment_storage_path(session_id: &SessionId, attachment_id: &str, name: &str) -> String {
    format!(
        "attachments/{}/{}/{}",
        safe_id(session_id.as_str()),
        safe_id(attachment_id),
        safe_file_name(name)
    )
}

fn artifact_uri(session_id: &SessionId, sha256: &str) -> String {
    format!("opend-artifact://session/{}/{sha256}", session_id.as_str())
}

fn session_id_from_artifact_uri(uri: &str) -> SessionResult<SessionId> {
    let rest = uri
        .strip_prefix("opend-artifact://session/")
        .ok_or_else(|| SessionError::InvalidAttachment(format!("invalid artifact uri: {uri}")))?;
    let Some((session_id, _sha256)) = rest.rsplit_once('/') else {
        return Err(SessionError::InvalidAttachment(format!(
            "invalid artifact uri: {uri}"
        )));
    };
    if session_id.trim().is_empty() {
        return Err(SessionError::InvalidAttachment(format!(
            "invalid artifact uri: {uri}"
        )));
    }
    Ok(SessionId::from(session_id.to_owned()))
}

fn artifact_sha_for_session(session_id: &SessionId, uri: &str) -> SessionResult<String> {
    let rest = uri
        .strip_prefix("opend-artifact://session/")
        .ok_or_else(|| SessionError::InvalidAttachment(format!("invalid artifact uri: {uri}")))?;
    let Some((uri_session_id, sha256)) = rest.rsplit_once('/') else {
        return Err(SessionError::InvalidAttachment(format!(
            "invalid artifact uri: {uri}"
        )));
    };
    if uri_session_id != session_id.as_str() || !is_sha256_hex(sha256) {
        return Err(SessionError::InvalidAttachment(format!(
            "invalid artifact uri for session: {uri}"
        )));
    }
    Ok(sha256.to_owned())
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_artifact_blob_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_sha256_hex)
}

fn storage_relative_path(storage_path: &str) -> SessionResult<PathBuf> {
    let path = Path::new(storage_path);
    if path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(SessionError::InvalidAttachment(format!(
            "attachment storage path escapes session root: {storage_path}"
        )));
    }
    Ok(path.to_path_buf())
}

fn resolve_stage_source(project_root: &Path, input: &Path) -> SessionResult<PathBuf> {
    let source = if input.is_absolute() {
        input.to_path_buf()
    } else {
        project_root.join(input)
    };
    let source = source
        .canonicalize()
        .map_err(|source_error| SessionError::Io {
            path: source.display().to_string(),
            source: source_error,
        })?;
    if !input.is_absolute() {
        let root = project_root
            .canonicalize()
            .map_err(|source_error| SessionError::Io {
                path: project_root.display().to_string(),
                source: source_error,
            })?;
        if !source.starts_with(root) {
            return Err(SessionError::InvalidAttachment(format!(
                "relative attachment path escapes project root: {}",
                input.display()
            )));
        }
    }
    Ok(source)
}

fn mime_type_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
        .as_deref()
    {
        Some(
            "txt" | "md" | "markdown" | "rs" | "toml" | "json" | "yaml" | "yml" | "js" | "jsx"
            | "ts" | "tsx" | "css" | "html" | "xml" | "csv" | "tsv" | "py" | "java" | "c" | "cc"
            | "cpp" | "h" | "hpp" | "cs" | "go" | "rb" | "php" | "swift" | "kt" | "kts" | "sh"
            | "ps1" | "sql" | "lock" | "log",
        ) => "text/plain",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("pdf") => "application/pdf",
        Some("doc") => "application/msword",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("ppt") => "application/vnd.ms-powerpoint",
        Some("pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        Some("xls") => "application/vnd.ms-excel",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("zip") => "application/zip",
        Some("gz") => "application/gzip",
        Some("tar") => "application/x-tar",
        _ => "application/octet-stream",
    }
}

fn attachment_kind(mime_type: &str) -> MessageAttachmentKind {
    if mime_type.starts_with("image/") {
        MessageAttachmentKind::Image
    } else if mime_type.starts_with("text/") {
        MessageAttachmentKind::Text
    } else {
        MessageAttachmentKind::Binary
    }
}

fn attachment_paths_from_session(session: &Session) -> BTreeSet<String> {
    attachment_paths_from_messages(&session.messages)
}

fn attachment_paths_from_messages(messages: &[SessionMessage]) -> BTreeSet<String> {
    let mut paths = BTreeSet::new();
    for message in messages {
        for attachment in &message.message.attachments {
            paths.insert(attachment.storage_path.clone());
        }
    }
    paths
}

fn capture_workspace_snapshot(
    project_root: &Path,
    requests: &[WorkspaceSnapshotRequest],
) -> SessionResult<WorkspaceFileSnapshot> {
    let root = canonicalize_existing(project_root)?;
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();

    for request in requests {
        let target = normalize_workspace_target(&root, &request.path)?;
        let display_path = workspace_display_path(&root, &target);
        if !seen.insert(display_path.clone()) {
            continue;
        }
        let restore_expected_exists = request
            .restore_expected_exists
            .or_else(|| request.restore_expected_hash.as_ref().map(|_| true));

        if !target.exists() {
            entries.push(WorkspaceFileSnapshotEntry {
                path: display_path,
                existed: false,
                sha256: None,
                size: 0,
                content_base64: None,
                restore_expected_hash: request.restore_expected_hash.clone(),
                restore_expected_exists,
            });
            continue;
        }
        if !target.is_file() {
            return Err(SessionError::WorkspaceSnapshotConflict(format!(
                "snapshot target is not a file: {}",
                display_path
            )));
        }

        let metadata = fs::metadata(&target).map_err(|source| SessionError::Io {
            path: target.display().to_string(),
            source,
        })?;
        if metadata.len() > MAX_WORKSPACE_SNAPSHOT_FILE_BYTES {
            return Err(SessionError::WorkspaceSnapshotConflict(format!(
                "snapshot target is too large: {} ({} bytes)",
                display_path,
                metadata.len()
            )));
        }
        let bytes = fs::read(&target).map_err(|source| SessionError::Io {
            path: target.display().to_string(),
            source,
        })?;
        let sha256 = format!("{:x}", Sha256::digest(&bytes));
        entries.push(WorkspaceFileSnapshotEntry {
            path: display_path,
            existed: true,
            sha256: Some(sha256),
            size: metadata.len(),
            content_base64: Some(BASE64_STANDARD.encode(bytes)),
            restore_expected_hash: request.restore_expected_hash.clone(),
            restore_expected_exists,
        });
    }

    Ok(WorkspaceFileSnapshot { entries })
}

fn restore_workspace_snapshot(
    session: &Session,
    snapshot: &WorkspaceFileSnapshot,
) -> SessionResult<()> {
    if snapshot.entries.is_empty() {
        return Ok(());
    }
    let root = canonicalize_existing(Path::new(&session.project_path))?;

    for entry in &snapshot.entries {
        let target = normalize_workspace_target(&root, &entry.path)?;
        if entry.restore_expected_exists == Some(false) {
            if target.exists() {
                return Err(SessionError::WorkspaceSnapshotConflict(format!(
                    "restore target should be absent: {}",
                    entry.path
                )));
            }
            continue;
        }
        if entry.restore_expected_exists == Some(true) && !target.exists() {
            return Err(SessionError::WorkspaceSnapshotConflict(format!(
                "restore target is missing: {}",
                entry.path
            )));
        }
        if let Some(expected_hash) = entry.restore_expected_hash.as_deref() {
            if target.exists() {
                if !target.is_file() {
                    return Err(SessionError::WorkspaceSnapshotConflict(format!(
                        "restore target is not a file: {}",
                        entry.path
                    )));
                }
                let current_hash = file_sha256_hex(&target)?;
                if current_hash != expected_hash {
                    return Err(SessionError::WorkspaceSnapshotConflict(format!(
                        "restore target changed since checkpoint: {}",
                        entry.path
                    )));
                }
            } else if entry.existed {
                return Err(SessionError::WorkspaceSnapshotConflict(format!(
                    "restore target is missing: {}",
                    entry.path
                )));
            }
        }
    }

    for entry in &snapshot.entries {
        let target = normalize_workspace_target(&root, &entry.path)?;
        if entry.existed {
            let encoded = entry.content_base64.as_deref().ok_or_else(|| {
                SessionError::WorkspaceSnapshotConflict(format!(
                    "snapshot content is missing for {}",
                    entry.path
                ))
            })?;
            let bytes = BASE64_STANDARD.decode(encoded).map_err(|source| {
                SessionError::WorkspaceSnapshotConflict(format!(
                    "snapshot content is not valid base64 for {}: {source}",
                    entry.path
                ))
            })?;
            atomic_write_bytes(&target, &bytes)?;
        } else if target.exists() {
            if target.is_file() {
                remove_file(&target)?;
            } else {
                return Err(SessionError::WorkspaceSnapshotConflict(format!(
                    "restore target is not a file: {}",
                    entry.path
                )));
            }
        }
    }

    Ok(())
}

fn canonicalize_existing(path: &Path) -> SessionResult<PathBuf> {
    path.canonicalize().map_err(|source| SessionError::Io {
        path: path.display().to_string(),
        source,
    })
}

fn normalize_workspace_target(root: &Path, path: &str) -> SessionResult<PathBuf> {
    let raw = Path::new(path);
    let candidate = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        root.join(raw)
    };
    let target = if candidate.exists() {
        candidate
            .canonicalize()
            .map_err(|source| SessionError::Io {
                path: candidate.display().to_string(),
                source,
            })?
    } else {
        let mut ancestor = candidate.parent().ok_or_else(|| {
            SessionError::WorkspaceSnapshotConflict(format!("workspace path has no parent: {path}"))
        })?;
        while !ancestor.exists() {
            ancestor = ancestor.parent().ok_or_else(|| {
                SessionError::WorkspaceSnapshotConflict(format!(
                    "workspace path has no existing ancestor: {path}"
                ))
            })?;
        }
        let ancestor = ancestor.canonicalize().map_err(|source| SessionError::Io {
            path: candidate.display().to_string(),
            source,
        })?;
        let relative = candidate.strip_prefix(&ancestor).map_err(|_| {
            SessionError::WorkspaceSnapshotConflict(format!(
                "workspace path cannot be normalized: {path}"
            ))
        })?;
        ancestor.join(relative)
    };
    if !target.starts_with(root) {
        return Err(SessionError::WorkspaceSnapshotConflict(format!(
            "workspace path escapes project root: {}",
            target.display()
        )));
    }
    Ok(target)
}

fn workspace_display_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn file_sha256_hex(path: &Path) -> SessionResult<String> {
    let bytes = fs::read(path).map_err(|source| SessionError::Io {
        path: path.display().to_string(),
        source,
    })?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> SessionResult<()> {
    if let Some(parent) = path.parent() {
        create_dir_all(parent)?;
    }
    let tmp_path = path.with_file_name(format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("workspace"),
        Uuid::new_v4()
    ));
    fs::write(&tmp_path, bytes).map_err(|source| SessionError::Io {
        path: tmp_path.display().to_string(),
        source,
    })?;
    fs::rename(&tmp_path, path).map_err(|source| {
        let _ = fs::remove_file(&tmp_path);
        SessionError::Io {
            path: path.display().to_string(),
            source,
        }
    })
}

fn create_dir_all(path: &Path) -> SessionResult<()> {
    fs::create_dir_all(path).map_err(|source| SessionError::Io {
        path: path.display().to_string(),
        source,
    })
}

fn read_dir(path: &Path) -> SessionResult<fs::ReadDir> {
    fs::read_dir(path).map_err(|source| SessionError::Io {
        path: path.display().to_string(),
        source,
    })
}

fn entry_to_path(
    entry: Result<fs::DirEntry, std::io::Error>,
    dir: &Path,
) -> SessionResult<PathBuf> {
    entry
        .map(|entry| entry.path())
        .map_err(|source| SessionError::Io {
            path: dir.display().to_string(),
            source,
        })
}

fn remove_file(path: &Path) -> SessionResult<()> {
    fs::remove_file(path).map_err(|source| SessionError::Io {
        path: path.display().to_string(),
        source,
    })
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> SessionResult<T> {
    let text = fs::read_to_string(path).map_err(|source| SessionError::Io {
        path: path.display().to_string(),
        source,
    })?;
    serde_json::from_str(&text).map_err(|source| SessionError::Json {
        path: path.display().to_string(),
        source,
    })
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> SessionResult<()> {
    if let Some(parent) = path.parent() {
        create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|source| SessionError::Json {
        path: path.display().to_string(),
        source,
    })?;
    let tmp_path = path.with_file_name(format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("store"),
        Uuid::new_v4()
    ));
    fs::write(&tmp_path, text).map_err(|source| SessionError::Io {
        path: tmp_path.display().to_string(),
        source,
    })?;
    fs::rename(&tmp_path, path).map_err(|source| {
        let _ = fs::remove_file(&tmp_path);
        SessionError::Io {
            path: path.display().to_string(),
            source,
        }
    })
}

fn read_event_log(
    path: &Path,
    text: &str,
) -> SessionResult<(Vec<RuntimeEvent>, Vec<SessionEventDiagnostic>)> {
    let mut events = Vec::new();
    let mut diagnostics = Vec::new();
    for (index, line) in text.lines().enumerate() {
        match serde_json::from_str::<RuntimeEvent>(line) {
            Ok(event) => events.push(event),
            Err(source) => diagnostics.push(SessionEventDiagnostic {
                path: path.display().to_string(),
                line: index + 1,
                column: source.column().max(1),
                error: source.to_string(),
            }),
        }
    }
    Ok((events, diagnostics))
}

fn read_event_log_tail(
    path: &Path,
    tail: usize,
    max_bytes: u64,
) -> SessionResult<Vec<RuntimeEvent>> {
    use std::io::{Read, Seek, SeekFrom};
    if tail == 0 {
        return Ok(Vec::new());
    }
    let mut file = fs::File::open(path).map_err(|source| SessionError::Io {
        path: path.display().to_string(),
        source,
    })?;
    let len = file
        .metadata()
        .map_err(|source| SessionError::Io {
            path: path.display().to_string(),
            source,
        })?
        .len();
    let start = len.saturating_sub(max_bytes);
    file.seek(SeekFrom::Start(start))
        .map_err(|source| SessionError::Io {
            path: path.display().to_string(),
            source,
        })?;
    let mut buf = String::new();
    file.read_to_string(&mut buf)
        .map_err(|source| SessionError::Io {
            path: path.display().to_string(),
            source,
        })?;
    // Drop the first partial line when reading from the middle of the file.
    if start > 0 {
        if let Some(idx) = buf.find('\n') {
            buf = buf[idx + 1..].to_owned();
        } else {
            return Ok(Vec::new());
        }
    }
    let mut events = Vec::new();
    for line in buf.lines() {
        if let Ok(event) = serde_json::from_str::<RuntimeEvent>(line) {
            events.push(event);
        }
    }
    let start = events.len().saturating_sub(tail);
    Ok(events[start..].to_vec())
}

fn compact_noop_events(
    path: &Path,
    events: &[RuntimeEvent],
    original_log_bytes: usize,
    dry_run: bool,
    invalid_line_count: usize,
) -> SessionResult<SessionEventLogCompaction> {
    let retained = events
        .iter()
        .filter(|event| !is_noop_engine_call_delta(event))
        .cloned()
        .collect::<Vec<_>>();
    let retained_log = event_log_text(path, &retained)?;
    let retained_log_bytes = retained_log.len();
    let pruned_noop_event_count = events.len().saturating_sub(retained.len());
    let backup_path = if (pruned_noop_event_count > 0 || invalid_line_count > 0) && !dry_run {
        let reason = match (invalid_line_count > 0, pruned_noop_event_count > 0) {
            (true, true) => "repair-noop",
            (true, false) => "corrupt",
            (false, true) => "noop",
            (false, false) => unreachable!(),
        };
        let backup_path = event_log_backup_path(path, reason);
        fs::copy(path, &backup_path).map_err(|source| SessionError::Io {
            path: backup_path.display().to_string(),
            source,
        })?;
        write_event_log_text(path, &retained_log)?;
        Some(backup_path.display().to_string())
    } else {
        None
    };

    Ok(SessionEventLogCompaction {
        path: path.display().to_string(),
        backup_path,
        original_event_count: events.len(),
        retained_event_count: retained.len(),
        pruned_noop_event_count,
        invalid_line_count,
        original_log_bytes,
        retained_log_bytes,
        dry_run,
    })
}

fn is_noop_engine_call_delta(event: &RuntimeEvent) -> bool {
    matches!(
        &event.payload,
        EventPayload::EngineCallDelta(payload)
            if is_empty_optional_delta(payload.name_delta.as_deref())
                && is_empty_optional_delta(payload.arguments_delta.as_deref())
    )
}

fn is_empty_optional_delta(value: Option<&str>) -> bool {
    match value {
        Some(value) => value.is_empty(),
        None => true,
    }
}

fn event_log_backup_path(path: &Path, reason: &str) -> PathBuf {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_else(|| "events.jsonl".into());
    let suffix = Utc::now()
        .timestamp_nanos_opt()
        .map(|value| value.to_string())
        .unwrap_or_else(|| Utc::now().timestamp_millis().to_string());
    path.with_file_name(format!("{file_name}.{reason}-{suffix}.bak"))
}

fn write_event_log(path: &Path, events: &[RuntimeEvent]) -> SessionResult<()> {
    let text = event_log_text(path, events)?;
    write_event_log_text(path, &text)
}

fn event_log_text(path: &Path, events: &[RuntimeEvent]) -> SessionResult<String> {
    let mut text = String::new();
    for event in events {
        let line = serde_json::to_string(event).map_err(|source| SessionError::Json {
            path: path.display().to_string(),
            source,
        })?;
        text.push_str(&line);
        text.push('\n');
    }
    Ok(text)
}

fn write_event_log_text(path: &Path, text: &str) -> SessionResult<()> {
    if let Some(parent) = path.parent() {
        create_dir_all(parent)?;
    }
    fs::write(path, text).map_err(|source| SessionError::Io {
        path: path.display().to_string(),
        source,
    })
}

fn read_session_file(path: &Path) -> SessionResult<Session> {
    match read_json::<Session>(path) {
        Ok(session) => Ok(materialize_legacy_task_run_projection(session)),
        Err(SessionError::Json { .. }) => parse_legacy_session(path),
        Err(error) => Err(error),
    }
}

fn parse_legacy_session(path: &Path) -> SessionResult<Session> {
    let data = read_json::<Value>(path)?;
    let id = data
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| SessionError::InvalidLegacy("missing id".to_owned()))?;
    let created_at = parse_legacy_datetime(data.get("created_at")).unwrap_or_else(Utc::now);
    let updated_at = parse_legacy_datetime(data.get("updated_at")).unwrap_or(created_at);
    let messages = data
        .get("messages")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(parse_legacy_message)
                .collect::<SessionResult<Vec<_>>>()
        })
        .transpose()?
        .unwrap_or_default();

    Ok(Session {
        id: SessionId::from(id),
        created_at,
        updated_at,
        project_path: data
            .get("project_path")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        messages,
        usage: parse_legacy_usage(&data),
        model_name: data
            .get("model_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        cost_usd: data.get("cost_usd").and_then(Value::as_f64).unwrap_or(0.0),
        plan: None,
        active_run_id: None,
        runs: Vec::new(),
        runtime_state: Value::Null,
    })
}

fn parse_legacy_usage(data: &Value) -> TokenUsage {
    if let Some(usage) = data.get("usage") {
        return TokenUsage {
            prompt_tokens: usage
                .get("prompt_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            completion_tokens: usage
                .get("completion_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            total_tokens: usage
                .get("total_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        };
    }
    TokenUsage {
        total_tokens: data
            .get("total_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        ..TokenUsage::default()
    }
}

fn parse_legacy_message(data: &Value) -> SessionResult<SessionMessage> {
    let role = match data.get("role").and_then(Value::as_str).unwrap_or("user") {
        "system" => MessageRole::System,
        "user" => MessageRole::User,
        "assistant" => MessageRole::Assistant,
        "tool" => MessageRole::Tool,
        other => {
            return Err(SessionError::InvalidLegacy(format!(
                "unknown message role: {other}"
            )))
        }
    };
    let tool_calls = data
        .get("tool_calls")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    Ok(ToolCallInfo {
                        id: ToolCallId::from(
                            item.get("id").and_then(Value::as_str).unwrap_or_default(),
                        ),
                        call_id: item
                            .get("call_id")
                            .and_then(Value::as_str)
                            .map(|s| s.to_owned()),
                        name: item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        arguments: item
                            .get("arguments")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    })
                })
                .collect::<SessionResult<Vec<_>>>()
        })
        .transpose()?
        .unwrap_or_default();

    Ok(SessionMessage {
        message: Message {
            role,
            content: data
                .get("content")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            reasoning_content: data
                .get("reasoning_content")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            attachments: Vec::new(),
            tool_calls,
            engine_call_id: data
                .get("engine_call_id")
                .and_then(Value::as_str)
                .map(ToolCallId::from),
        },
        timestamp: parse_legacy_datetime(data.get("timestamp")).unwrap_or_else(Utc::now),
        metadata: data.get("metadata").cloned().unwrap_or(Value::Null),
    })
}

fn parse_legacy_datetime(value: Option<&Value>) -> Option<DateTime<Utc>> {
    let text = value?.as_str()?;
    if let Ok(datetime) = DateTime::parse_from_rfc3339(text) {
        return Some(datetime.with_timezone(&Utc));
    }
    if let Ok(naive) = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f") {
        return Some(DateTime::<Utc>::from_naive_utc_and_offset(naive, Utc));
    }
    None
}

#[cfg(feature = "sqlite")]
fn collect_session_summaries<F>(
    rows: rusqlite::MappedRows<'_, F>,
    db_path: &Path,
) -> SessionResult<Vec<SessionSummary>>
where
    F: FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<String>,
{
    let mut sessions = Vec::new();
    for row in rows {
        let json = row.map_err(|source| SessionError::Sqlite {
            path: db_path.display().to_string(),
            source,
        })?;
        let session =
            serde_json::from_str::<Session>(&json).map_err(|source| SessionError::Json {
                path: db_path.display().to_string(),
                source,
            })?;
        sessions.push(summary_for(&session));
    }
    Ok(sessions)
}

#[cfg(feature = "sqlite")]
fn serialize_for_store<T: Serialize>(path: &Path, value: &T) -> SessionResult<String> {
    serde_json::to_string(value).map_err(|source| SessionError::Json {
        path: path.display().to_string(),
        source,
    })
}

#[cfg(feature = "sqlite")]
fn u64_to_i64(value: u64) -> i64 {
    value.try_into().unwrap_or(i64::MAX)
}

#[cfg(feature = "sqlite")]
fn message_role_name(role: &MessageRole) -> &'static str {
    match role {
        MessageRole::System => "system",
        MessageRole::User => "user",
        MessageRole::Assistant => "assistant",
        MessageRole::Tool => "tool",
    }
}

#[cfg(feature = "sqlite")]
fn checkpoint_trigger_name(trigger: CheckpointTrigger) -> &'static str {
    match trigger {
        CheckpointTrigger::Auto => "auto",
        CheckpointTrigger::Manual => "manual",
        CheckpointTrigger::Timed => "timed",
        CheckpointTrigger::PreEdit => "pre_edit",
        CheckpointTrigger::PreCommand => "pre_command",
        CheckpointTrigger::SessionStart => "session_start",
    }
}

#[cfg(feature = "sqlite")]
fn event_type_name(event_type: RuntimeEventType) -> &'static str {
    match event_type {
        RuntimeEventType::RunStarted => "run_started",
        RuntimeEventType::TaskRunCreated => "task_run_created",
        RuntimeEventType::TaskRunStatusChanged => "task_run_status_changed",
        RuntimeEventType::TaskPlanCreated => "task_plan_created",
        RuntimeEventType::TaskPlanUpdated => "task_plan_updated",
        RuntimeEventType::PlanApprovalRequested => "plan_approval_requested",
        RuntimeEventType::PlanApproved => "plan_approved",
        RuntimeEventType::PlanRejected => "plan_rejected",
        RuntimeEventType::PlanClarificationRequested => "plan_clarification_requested",
        RuntimeEventType::PlanClarificationReceived => "plan_clarification_received",
        RuntimeEventType::PlanStepStarted => "plan_step_started",
        RuntimeEventType::PlanStepCompleted => "plan_step_completed",
        RuntimeEventType::PlanStepFailed => "plan_step_failed",
        RuntimeEventType::ReplanRequested => "replan_requested",
        RuntimeEventType::TaskRunCompleted => "task_run_completed",
        RuntimeEventType::TaskRunFailed => "task_run_failed",
        RuntimeEventType::TaskRunCancelled => "task_run_cancelled",
        RuntimeEventType::AgentStatus => "agent_status",
        RuntimeEventType::TextDelta => "text_delta",
        RuntimeEventType::AssistantMessageCompleted => "assistant_message_completed",
        RuntimeEventType::RunActivity => "run_activity",
        RuntimeEventType::EngineCallStarted => "engine_call_started",
        RuntimeEventType::EngineCallDelta => "engine_call_delta",
        RuntimeEventType::EngineCallFinished => "engine_call_finished",
        RuntimeEventType::PermissionRequest => "permission_request",
        RuntimeEventType::PermissionResolved => "permission_resolved",
        RuntimeEventType::CheckpointCreated => "checkpoint_created",
        RuntimeEventType::ContextCompacted => "context_compacted",
        RuntimeEventType::UsageUpdated => "usage_updated",
        RuntimeEventType::Done => "done",
        RuntimeEventType::Cancelled => "cancelled",
        RuntimeEventType::Interrupted => "interrupted",
        RuntimeEventType::Error => "error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_core::SessionStore;
    use opend_protocol::{
        EngineCall, EngineCallDeltaPayload, EngineCallFinishedPayload, EngineCallStartedPayload,
        EngineResult, EventPayload, PlanApprovedPayload, PlanStepStatusPayload,
        ReplanRequestedPayload, RunActivityKind, RunActivityPayload, RunActivityStatus,
        RunActivityVisibility, RunDiagnostics, RunId, RuntimeEvent, TaskPlanApprovalRecord,
        TaskPlanPayload, TaskPlanStep, TaskRunTerminalPayload, TextDeltaPayload, ToolCallId,
        WorkerArtifactHandoff, WorkerGraph, WorkerGraphStatus, WorkerRun, WorkerRunStatus,
    };
    use serde_json::json;
    use tempfile::tempdir;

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

    #[tokio::test]
    async fn creates_saves_loads_and_lists_sessions() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let mut session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        session.messages.push(user_message("hello"));
        store.save_session(&session).unwrap();

        let loaded = store.load(&session.id).unwrap();
        assert_eq!(loaded.messages.len(), 1);

        let listed = store
            .list_sessions(SessionQuery {
                project_path: Some("project-a".to_owned()),
                limit: Some(10),
            })
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].message_count, 1);
    }

    #[tokio::test]
    async fn create_session_recovers_from_corrupt_index_and_skips_bad_session_files() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        fs::write(dir.path().join("index.json"), vec![0; 128]).unwrap();
        fs::write(dir.path().join("bad-session.json"), vec![0; 128]).unwrap();

        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let listed = store
            .list_sessions(SessionQuery {
                project_path: Some("project-a".to_owned()),
                limit: Some(10),
            })
            .await
            .unwrap();

        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, session.id);
        let rebuilt = read_json::<Vec<SessionSummary>>(&store.index_path()).unwrap();
        assert_eq!(rebuilt.len(), 1);
        assert_eq!(rebuilt[0].id, session.id);
    }

    #[tokio::test]
    async fn session_summary_truncates_multibyte_first_message_on_char_boundary() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let mut session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let content = "x".repeat(100);
        session.messages.push(user_message(&content));
        store.save_session(&session).unwrap();

        let listed = store
            .list_sessions(SessionQuery {
                project_path: Some("project-a".to_owned()),
                limit: Some(10),
            })
            .await
            .unwrap();

        let first_message = listed[0].first_message.as_deref().unwrap();
        assert!(first_message.ends_with("..."));
        assert_eq!(first_message.trim_end_matches("...").chars().count(), 80);
    }

    #[tokio::test]
    async fn append_event_writes_jsonl() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                1,
                EventPayload::TextDelta(TextDeltaPayload {
                    text: "hello".to_owned(),
                }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                2,
                EventPayload::EngineCallStarted(EngineCallStartedPayload {
                    engine_call: EngineCall {
                        id: ToolCallId::from("call-1"),
                        name: "search_files".to_owned(),
                        arguments: json!({ "pattern": "needle" }),
                    },
                }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                3,
                EventPayload::EngineCallFinished(EngineCallFinishedPayload {
                    engine_call_id: ToolCallId::from("call-1"),
                    result: EngineResult::ok("found 1 match"),
                }),
            ))
            .await
            .unwrap();

        let log = fs::read_to_string(store.event_log_path(&session.id)).unwrap();
        assert!(log.contains("engine_call_finished"));
        let page = store
            .session_events(SessionEventQuery {
                session_id: session.id.clone(),
                tail: Some(10),
            })
            .unwrap();
        assert_eq!(page.events.len(), 3);
        assert!(page.diagnostics.is_empty());
        assert!(matches!(
            &page.events[2].payload,
            EventPayload::EngineCallFinished(EngineCallFinishedPayload { result, .. })
                if result.output_text() == "found 1 match"
        ));
    }

    #[tokio::test]
    async fn noop_engine_call_delta_compaction_prunes_with_backup() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();

        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                1,
                EventPayload::EngineCallDelta(EngineCallDeltaPayload {
                    index: 0,
                    id: Some("pending".to_owned()),
                    name_delta: None,
                    arguments_delta: Some(String::new()),
                }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                2,
                EventPayload::EngineCallDelta(EngineCallDeltaPayload {
                    index: 0,
                    id: None,
                    name_delta: None,
                    arguments_delta: None,
                }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                3,
                EventPayload::EngineCallDelta(EngineCallDeltaPayload {
                    index: 0,
                    id: Some("call-empty".to_owned()),
                    name_delta: None,
                    arguments_delta: None,
                }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                4,
                EventPayload::EngineCallDelta(EngineCallDeltaPayload {
                    index: 0,
                    id: Some("call-1".to_owned()),
                    name_delta: None,
                    arguments_delta: Some("{\"path\":".to_owned()),
                }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                5,
                EventPayload::TextDelta(TextDeltaPayload {
                    text: "done".to_owned(),
                }),
            ))
            .await
            .unwrap();

        let dry_run = store.compact_noop_event_log(&session.id, true).unwrap();
        assert_eq!(dry_run.original_event_count, 5);
        assert_eq!(dry_run.retained_event_count, 2);
        assert_eq!(dry_run.pruned_noop_event_count, 3);
        assert_eq!(dry_run.invalid_line_count, 0);
        assert!(dry_run.original_log_bytes > dry_run.retained_log_bytes);
        assert!(dry_run.retained_log_bytes > 0);
        assert!(dry_run.backup_path.is_none());
        assert!(dry_run.dry_run);
        assert_eq!(
            store
                .session_events(SessionEventQuery {
                    session_id: session.id.clone(),
                    tail: None,
                })
                .unwrap()
                .events
                .len(),
            5
        );

        let compaction = store.compact_noop_event_log(&session.id, false).unwrap();
        assert_eq!(compaction.original_event_count, 5);
        assert_eq!(compaction.retained_event_count, 2);
        assert_eq!(compaction.pruned_noop_event_count, 3);
        assert_eq!(compaction.invalid_line_count, 0);
        assert_eq!(compaction.original_log_bytes, dry_run.original_log_bytes);
        assert_eq!(compaction.retained_log_bytes, dry_run.retained_log_bytes);
        let backup_path = compaction.backup_path.expect("backup path");
        assert!(Path::new(&backup_path).exists());

        let page = store
            .session_events(SessionEventQuery {
                session_id: session.id.clone(),
                tail: None,
            })
            .unwrap();
        assert_eq!(page.events.len(), 2);
        assert_eq!(page.events[0].sequence, 4);
        assert_eq!(page.events[1].sequence, 5);
        assert!(!fs::read_to_string(store.event_log_path(&session.id))
            .unwrap()
            .contains("\"arguments_delta\":\"\""));
    }

    #[tokio::test]
    async fn noop_engine_call_delta_compaction_handles_incident_scale_event_storm() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();

        for sequence in 1..=12_000 {
            store
                .append_event(RuntimeEvent::new(
                    RunId::from("run-1"),
                    session.id.clone(),
                    sequence,
                    EventPayload::EngineCallDelta(EngineCallDeltaPayload {
                        index: 0,
                        id: Some("pending".to_owned()),
                        name_delta: None,
                        arguments_delta: Some(String::new()),
                    }),
                ))
                .await
                .unwrap();
        }
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                12_001,
                EventPayload::Done(opend_protocol::DonePayload {
                    message: None,
                    usage: None,
                    finish_reason: Some("stop".to_owned()),
                    final_result: None,
                }),
            ))
            .await
            .unwrap();

        let dry_run = store.compact_noop_event_log(&session.id, true).unwrap();
        assert_eq!(dry_run.original_event_count, 12_001);
        assert_eq!(dry_run.retained_event_count, 1);
        assert_eq!(dry_run.pruned_noop_event_count, 12_000);
        assert_eq!(dry_run.invalid_line_count, 0);
        assert!(dry_run.original_log_bytes > dry_run.retained_log_bytes);
        assert!(dry_run.retained_log_bytes > 0);
        assert!(dry_run.backup_path.is_none());

        let compaction = store.compact_noop_event_log(&session.id, false).unwrap();
        assert_eq!(compaction.original_event_count, 12_001);
        assert_eq!(compaction.retained_event_count, 1);
        assert_eq!(compaction.pruned_noop_event_count, 12_000);
        assert_eq!(compaction.invalid_line_count, 0);
        assert_eq!(compaction.original_log_bytes, dry_run.original_log_bytes);
        assert_eq!(compaction.retained_log_bytes, dry_run.retained_log_bytes);
        assert!(compaction.backup_path.is_some());
        let page = store
            .session_events(SessionEventQuery {
                session_id: session.id.clone(),
                tail: None,
            })
            .unwrap();
        assert_eq!(page.events.len(), 1);
        assert!(matches!(&page.events[0].payload, EventPayload::Done(_)));
    }

    #[tokio::test]
    async fn event_log_round_trips_engine_events_as_utf8_jsonl() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();

        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                1,
                EventPayload::EngineCallDelta(EngineCallDeltaPayload {
                    index: 0,
                    id: Some("call-1".to_owned()),
                    name_delta: Some("search_files".to_owned()),
                    arguments_delta: Some("{\"pattern\":\"needle\"}".to_owned()),
                }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                2,
                EventPayload::EngineCallStarted(EngineCallStartedPayload {
                    engine_call: EngineCall {
                        id: ToolCallId::from("call-1"),
                        name: "search_files".to_owned(),
                        arguments: json!({ "pattern": "needle" }),
                    },
                }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                3,
                EventPayload::EngineCallFinished(EngineCallFinishedPayload {
                    engine_call_id: ToolCallId::from("call-1"),
                    result: EngineResult::ok("found 1 match"),
                }),
            ))
            .await
            .unwrap();

        let log = fs::read_to_string(store.event_log_path(&session.id)).unwrap();
        assert!(log.contains("engine_call_delta"));
        assert!(log.contains("engine_call_started"));
        assert!(log.contains("engine_call_finished"));
        let page = store
            .session_events(SessionEventQuery {
                session_id: session.id.clone(),
                tail: Some(10),
            })
            .unwrap();
        assert_eq!(page.events.len(), 3);
        assert!(page.diagnostics.is_empty());
        assert!(matches!(
            &page.events[2].payload,
            EventPayload::EngineCallFinished(EngineCallFinishedPayload { result, .. })
                if result.output_text() == "found 1 match"
        ));
    }
    #[tokio::test]
    async fn session_events_report_corrupt_jsonl_without_repair() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                1,
                EventPayload::TextDelta(TextDeltaPayload {
                    text: "first".to_owned(),
                }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                2,
                EventPayload::TextDelta(TextDeltaPayload {
                    text: "second".to_owned(),
                }),
            ))
            .await
            .unwrap();

        let path = store.event_log_path(&session.id);
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "{{\"type\":").unwrap();

        let history = store
            .session_history(SessionHistoryQuery {
                session_id: session.id.clone(),
                event_tail: None,
            })
            .unwrap();
        assert_eq!(history.events.len(), 2);
        assert_eq!(history.events[0].sequence, 1);
        assert_eq!(history.events[1].sequence, 2);
        assert_eq!(history.event_log_diagnostics.len(), 1);
        assert_eq!(history.event_log_diagnostics[0].line, 3);
        assert!(!history.event_log_diagnostics[0].error.is_empty());
        assert!(history.event_log_repair.is_none());

        let unchanged_log = fs::read_to_string(&path).unwrap();
        assert!(unchanged_log.lines().any(|line| line == "{\"type\":"));
        assert!(unchanged_log.contains("\"first\""));
        assert!(unchanged_log.contains("\"second\""));

        let tail = store
            .session_events(SessionEventQuery {
                session_id: session.id.clone(),
                tail: Some(1),
            })
            .unwrap();
        assert_eq!(tail.events.len(), 1);
        assert_eq!(tail.events[0].sequence, 2);

        let bundle = store.export_bundle(&session.id).unwrap();
        assert_eq!(bundle.events.len(), 2);
    }

    #[tokio::test]
    async fn noop_compaction_dry_run_reports_corrupt_jsonl_without_writing() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                1,
                EventPayload::EngineCallDelta(EngineCallDeltaPayload {
                    index: 0,
                    id: Some("pending".to_owned()),
                    name_delta: None,
                    arguments_delta: Some(String::new()),
                }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                2,
                EventPayload::TextDelta(TextDeltaPayload {
                    text: "done".to_owned(),
                }),
            ))
            .await
            .unwrap();

        let path = store.event_log_path(&session.id);
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "{{\"type\":").unwrap();
        let original_log = fs::read_to_string(&path).unwrap();

        let dry_run = store.compact_noop_event_log(&session.id, true).unwrap();
        assert!(dry_run.dry_run);
        assert_eq!(dry_run.original_event_count, 2);
        assert_eq!(dry_run.retained_event_count, 1);
        assert_eq!(dry_run.pruned_noop_event_count, 1);
        assert_eq!(dry_run.invalid_line_count, 1);
        assert_eq!(dry_run.original_log_bytes, original_log.len());
        assert!(dry_run.original_log_bytes > dry_run.retained_log_bytes);
        assert!(dry_run.backup_path.is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), original_log);

        let applied = store.compact_noop_event_log(&session.id, false).unwrap();
        assert!(!applied.dry_run);
        assert_eq!(applied.retained_event_count, 1);
        assert_eq!(applied.pruned_noop_event_count, 1);
        assert_eq!(applied.invalid_line_count, 1);
        assert_eq!(applied.original_log_bytes, original_log.len());
        assert_eq!(applied.retained_log_bytes, dry_run.retained_log_bytes);
        assert!(applied.backup_path.is_some());
        let repaired_log = fs::read_to_string(&path).unwrap();
        assert!(!repaired_log.lines().any(|line| line == "{\"type\":"));
        assert!(!repaired_log.contains("\"arguments_delta\":\"\""));
        assert!(repaired_log.contains("\"done\""));
    }

    #[tokio::test]
    async fn session_events_tail_reads_large_corrupt_jsonl_without_repair() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let large_text = "x".repeat(900);
        for sequence in 1..=2500_u64 {
            store
                .append_event(RuntimeEvent::new(
                    RunId::from("run-1"),
                    session.id.clone(),
                    sequence,
                    EventPayload::TextDelta(TextDeltaPayload {
                        text: large_text.clone(),
                    }),
                ))
                .await
                .unwrap();
        }

        let path = store.event_log_path(&session.id);
        assert!(fs::metadata(&path).unwrap().len() > 2_000_000);
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "{{\"type\":").unwrap();

        let tail = store
            .session_events(SessionEventQuery {
                session_id: session.id.clone(),
                tail: Some(200),
            })
            .unwrap();
        assert_eq!(tail.events.len(), 200);
        assert_eq!(tail.events.first().unwrap().sequence, 2301);
        assert_eq!(tail.events.last().unwrap().sequence, 2500);
        assert!(tail.diagnostics.is_empty());
        assert!(tail.repair.is_none());
        let unchanged_log = fs::read_to_string(&path).unwrap();
        assert!(unchanged_log.lines().any(|line| line == "{\"type\":"));

        let empty_tail = store
            .session_events(SessionEventQuery {
                session_id: session.id,
                tail: Some(0),
            })
            .unwrap();
        assert!(empty_tail.events.is_empty());
        assert!(empty_tail.diagnostics.is_empty());
        assert!(empty_tail.repair.is_none());
    }

    #[tokio::test]
    async fn history_events_and_bundle_round_trip() {
        let source = tempdir().unwrap();
        let target = tempdir().unwrap();
        let store = LocalSessionStore::new(source.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        store
            .append_message(session.id.clone(), user_message("hello"))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                1,
                EventPayload::TextDelta(TextDeltaPayload {
                    text: "hi".to_owned(),
                }),
            ))
            .await
            .unwrap();

        let history = store
            .session_history(SessionHistoryQuery {
                session_id: session.id.clone(),
                event_tail: Some(10),
            })
            .unwrap();
        assert_eq!(history.session.messages.len(), 1);
        assert_eq!(history.events.len(), 1);
        assert!(!history.checkpoints.is_empty());

        let bundle = store.export_bundle(&session.id).unwrap();
        assert_eq!(bundle.schema_version, SESSION_BUNDLE_SCHEMA_VERSION);

        let imported_store = LocalSessionStore::new(target.path()).unwrap();
        let imported = imported_store
            .import_bundle(bundle.clone(), ImportBundleOptions::default())
            .unwrap();
        assert_eq!(imported, session.id);
        assert!(matches!(
            imported_store.import_bundle(bundle, ImportBundleOptions::default()),
            Err(SessionError::SessionAlreadyExists(_))
        ));

        let imported_history = imported_store
            .session_history(SessionHistoryQuery {
                session_id: session.id,
                event_tail: None,
            })
            .unwrap();
        assert_eq!(imported_history.session.messages.len(), 1);
        assert_eq!(imported_history.events.len(), 1);
    }

    #[tokio::test]
    async fn worker_runtime_state_activity_and_artifact_handoff_bundle_round_trip() {
        let source = tempdir().unwrap();
        let target = tempdir().unwrap();
        let store = LocalSessionStore::new(source.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let worker_artifact = store
            .write_artifact(
                &session.id,
                b"worker evidence",
                "text/plain",
                Some("worker evidence".to_owned()),
                Some("worker:context".to_owned()),
                Some("trusted_local_file".to_owned()),
            )
            .unwrap();

        let mut session_doc = store.load(&session.id).unwrap();
        session_doc.runtime_state = json!({
            "run_id": "run-parent",
            "orchestration": {
                "parent_run_id": "run-parent",
                "worker_runs": [{
                    "parent_run_id": "run-parent",
                    "worker_run_id": "worker-context",
                    "worker_role": "context_worker",
                    "allowed_capability_tags": ["project.read", "document.read"],
                    "artifact_handoff": [worker_artifact],
                    "status": "completed"
                }],
                "graph_step_status": [{
                    "node_id": "context_node",
                    "worker_run_id": "worker-context",
                    "status": "success"
                }]
            }
        });
        let worker_handoff = WorkerArtifactHandoff {
            artifact_uri: worker_artifact.uri.clone(),
            kind: "analysis".to_owned(),
            from_worker_run_id: Some(RunId::from("worker-context")),
            to_worker_run_id: None,
            status: "ready".to_owned(),
        };
        session_doc.runs.push(TaskRun {
            id: RunId::from("run-parent"),
            session_id: session.id.clone(),
            mode: RunMode::Plan,
            status: TaskRunStatus::Executing,
            source: TaskRunSource::Runtime,
            active_plan_id: None,
            approvals: Vec::new(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            last_event_at: None,
            deadline_at: None,
            budget_summary: None,
            worker_graph: Some(WorkerGraph {
                parent_run_id: RunId::from("run-parent"),
                status: WorkerGraphStatus::Running,
                workers: vec![WorkerRun {
                    worker_run_id: RunId::from("worker-context"),
                    parent_run_id: RunId::from("run-parent"),
                    worker_role: "context_worker".to_owned(),
                    status: WorkerRunStatus::Succeeded,
                    allowed_capability_tags: vec![
                        "project.read".to_owned(),
                        "document.read".to_owned(),
                    ],
                    artifact_handoffs: vec![worker_handoff.clone()],
                    summary: Some("worker evidence handed off".to_owned()),
                }],
                artifact_handoffs: vec![worker_handoff],
            }),
            cancel_requested_at: None,
            cancel_completed_at: None,
            cancel_latency_ms: None,
        });
        store.save_session(&session_doc).unwrap();

        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-parent"),
                session.id.clone(),
                1,
                EventPayload::RunActivity(RunActivityPayload {
                    activity_id: "worker:context".to_owned(),
                    kind: RunActivityKind::Thinking,
                    status: RunActivityStatus::Succeeded,
                    title: "Context Worker completed".to_owned(),
                    detail: Some("worker evidence handed off".to_owned()),
                    target: Some("context_worker".to_owned()),
                    visibility: RunActivityVisibility::Summary,
                    evidence_event_ids: Vec::new(),
                    engine_call_id: None,
                    permission_request_id: None,
                    duration_ms: Some(12),
                    diagnostics: Some(RunDiagnostics {
                        stage: Some("orchestration".to_owned()),
                        status: Some("worker_completed".to_owned()),
                        evidence_count: Some(1),
                        reasons: vec!["artifact_handoff".to_owned()],
                        ..RunDiagnostics::default()
                    }),
                }),
            ))
            .await
            .unwrap();

        let bundle = store.export_bundle(&session.id).unwrap();
        assert_eq!(
            bundle.session.runtime_state["orchestration"]["worker_runs"][0]["worker_role"],
            "context_worker"
        );
        let bundled_graph = bundle.session.runs[0]
            .worker_graph
            .as_ref()
            .expect("worker graph");
        assert_eq!(bundled_graph.parent_run_id, RunId::from("run-parent"));
        assert_eq!(
            bundled_graph.workers[0].allowed_capability_tags,
            vec!["project.read".to_owned(), "document.read".to_owned()]
        );
        assert_eq!(bundle.artifacts.len(), 1);
        assert_eq!(bundle.events.len(), 1);

        let imported_store = LocalSessionStore::new(target.path()).unwrap();
        imported_store
            .import_bundle(bundle, ImportBundleOptions::default())
            .unwrap();
        let imported_history = imported_store
            .session_history(SessionHistoryQuery {
                session_id: session.id.clone(),
                event_tail: None,
            })
            .unwrap();
        assert_eq!(
            imported_history.session.runtime_state["orchestration"]["worker_runs"][0]
                ["worker_run_id"],
            "worker-context"
        );
        let imported_graph = imported_history.session.runs[0]
            .worker_graph
            .as_ref()
            .expect("imported worker graph");
        assert_eq!(imported_graph.workers[0].worker_role, "context_worker");
        assert_eq!(
            imported_graph.artifact_handoffs[0].artifact_uri,
            worker_artifact.uri
        );
        assert!(matches!(
            &imported_history.events[0].payload,
            EventPayload::RunActivity(payload)
                if payload.activity_id == "worker:context"
                    && payload.diagnostics.as_ref().and_then(|diagnostics| diagnostics.stage.as_deref())
                        == Some("orchestration")
        ));
        let artifact_uri = imported_history.session.runtime_state["orchestration"]["worker_runs"]
            [0]["artifact_handoff"][0]["uri"]
            .as_str()
            .unwrap();
        let read = imported_store
            .read_artifact(&session.id, artifact_uri, 0, 100)
            .unwrap();
        assert_eq!(
            read.bytes_base64,
            BASE64_STANDARD.encode(b"worker evidence")
        );
    }

    #[tokio::test]
    async fn stage_attachments_copy_metadata_and_bundle_round_trip() {
        let source = tempdir().unwrap();
        let target = tempdir().unwrap();
        let project = tempdir().unwrap();
        fs::write(project.path().join("notes.txt"), "hello").unwrap();
        let store = LocalSessionStore::new(source.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: project.path().display().to_string(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();

        let attachments = store
            .stage_attachments(
                &session.id,
                project.path(),
                &[StageAttachmentInput {
                    path: PathBuf::from("notes.txt"),
                }],
                1024,
            )
            .unwrap();

        assert_eq!(attachments.len(), 1);
        let attachment = &attachments[0];
        assert_eq!(attachment.name, "notes.txt");
        assert_eq!(attachment.mime_type, "text/plain");
        assert_eq!(attachment.kind, MessageAttachmentKind::Text);
        assert_eq!(attachment.size, 5);
        assert_eq!(attachment.sha256, format!("{:x}", Sha256::digest(b"hello")));
        assert!(attachment
            .local_path
            .as_ref()
            .is_some_and(|path| Path::new(path).exists()));
        assert_eq!(
            fs::read_to_string(store.attachment_path(&attachment.storage_path).unwrap()).unwrap(),
            "hello"
        );

        let mut message = user_message("see attached");
        message.message.attachments = attachments.clone();
        store
            .append_message(session.id.clone(), message)
            .await
            .unwrap();

        let bundle = store.export_bundle(&session.id).unwrap();
        assert_eq!(bundle.attachments.len(), 1);
        assert_eq!(bundle.attachments[0].storage_path, attachment.storage_path);
        assert_eq!(
            bundle.attachments[0].data_base64,
            BASE64_STANDARD.encode("hello")
        );

        let imported_store = LocalSessionStore::new(target.path()).unwrap();
        imported_store
            .import_bundle(bundle, ImportBundleOptions::default())
            .unwrap();
        let imported_path = imported_store
            .attachment_path(&attachment.storage_path)
            .unwrap();
        assert_eq!(fs::read_to_string(imported_path).unwrap(), "hello");
        let imported = imported_store.load(&session.id).unwrap();
        assert_eq!(
            imported.messages[0].message.attachments[0].name,
            "notes.txt"
        );
    }

    #[tokio::test]
    async fn artifacts_write_read_validate_uri_and_bundle_round_trip() {
        let source = tempdir().unwrap();
        let target = tempdir().unwrap();
        let store = LocalSessionStore::new(source.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();

        let reference = store
            .write_artifact(
                &session.id,
                b"0123456789",
                "text/plain",
                Some("0123".to_owned()),
                Some("test".to_owned()),
                Some("trusted".to_owned()),
            )
            .unwrap();
        assert_eq!(reference.size_bytes, 10);
        assert_eq!(
            reference.sha256,
            format!("{:x}", Sha256::digest(b"0123456789"))
        );

        let read = store
            .read_artifact(&session.id, &reference.uri, 4, 3)
            .unwrap();
        assert_eq!(read.reference, reference);
        assert_eq!(read.offset, 4);
        assert_eq!(read.bytes_read, 3);
        assert!(!read.eof);
        assert_eq!(read.bytes_base64, BASE64_STANDARD.encode(b"456"));

        let other_session = SessionId::from("session-other");
        assert!(matches!(
            store.read_artifact(&other_session, &reference.uri, 0, 10),
            Err(SessionError::InvalidAttachment(_))
        ));

        let bundle = store.export_bundle(&session.id).unwrap();
        assert_eq!(bundle.artifacts.len(), 1);
        assert!(bundle.artifact_manifest.is_some());
        assert_eq!(bundle.artifacts[0].reference.uri, reference.uri);
        assert_eq!(
            bundle.artifacts[0].data_base64,
            BASE64_STANDARD.encode(b"0123456789")
        );

        let mismatch_target = tempdir().unwrap();
        let mismatch_store = LocalSessionStore::new(mismatch_target.path()).unwrap();
        let mut mismatched_bundle = bundle.clone();
        mismatched_bundle.artifacts[0].reference.uri = format!(
            "opend-artifact://session/session-other/{}",
            mismatched_bundle.artifacts[0].reference.sha256
        );
        assert!(matches!(
            mismatch_store.import_bundle(mismatched_bundle, ImportBundleOptions::default()),
            Err(SessionError::InvalidAttachment(message)) if message.contains("artifact session mismatch")
        ));

        let imported_store = LocalSessionStore::new(target.path()).unwrap();
        imported_store
            .import_bundle(bundle, ImportBundleOptions::default())
            .unwrap();
        let imported = imported_store
            .read_artifact(&session.id, &reference.uri, 0, 100)
            .unwrap();
        assert_eq!(imported.bytes_base64, BASE64_STANDARD.encode(b"0123456789"));
        assert!(imported.eof);
    }

    #[tokio::test]
    async fn artifacts_enforce_single_artifact_quota() {
        let source = tempdir().unwrap();
        let store = LocalSessionStore::new(source.path())
            .unwrap()
            .with_artifact_config(ArtifactStoreConfig {
                single_artifact_max_bytes: 4,
                ..ArtifactStoreConfig::default()
            });
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();

        let result = store.write_artifact(
            &session.id,
            b"01234",
            "text/plain",
            None,
            Some("test".to_owned()),
            Some("trusted".to_owned()),
        );

        assert!(matches!(
            result,
            Err(SessionError::ArtifactQuotaExceeded {
                scope,
                limit: 4,
                requested: 5
            }) if scope == "single_artifact"
        ));
    }

    #[test]
    fn stage_attachments_classifies_office_documents() {
        let root = tempdir().unwrap();
        let project = root.path().join("project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("template.pptx"), b"pptx").unwrap();
        fs::write(project.join("brief.docx"), b"docx").unwrap();
        fs::write(project.join("sheet.xlsx"), b"xlsx").unwrap();
        let store = LocalSessionStore::new(root.path().join("sessions")).unwrap();
        let session_id = SessionId::from("session-1");

        let attachments = store
            .stage_attachments(
                &session_id,
                &project,
                &[
                    StageAttachmentInput {
                        path: PathBuf::from("template.pptx"),
                    },
                    StageAttachmentInput {
                        path: PathBuf::from("brief.docx"),
                    },
                    StageAttachmentInput {
                        path: PathBuf::from("sheet.xlsx"),
                    },
                ],
                1024,
            )
            .unwrap();

        assert_eq!(
            attachments[0].mime_type,
            "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        );
        assert_eq!(
            attachments[1].mime_type,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        );
        assert_eq!(
            attachments[2].mime_type,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        );
        assert!(attachments
            .iter()
            .all(|attachment| attachment.kind == MessageAttachmentKind::Binary));
    }

    #[test]
    fn stage_attachments_rejects_limits_size_and_relative_escape() {
        let root = tempdir().unwrap();
        let project = root.path().join("project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("big.txt"), "hello").unwrap();
        fs::write(root.path().join("outside.txt"), "outside").unwrap();
        let store = LocalSessionStore::new(root.path().join("sessions")).unwrap();
        let session_id = SessionId::from("session-1");

        let too_many = vec![
            StageAttachmentInput {
                path: PathBuf::from("big.txt"),
            };
            MAX_ATTACHMENTS_PER_MESSAGE + 1
        ];
        assert!(matches!(
            store.stage_attachments(&session_id, &project, &too_many, 1024),
            Err(SessionError::InvalidAttachment(_))
        ));

        assert!(matches!(
            store.stage_attachments(
                &session_id,
                &project,
                &[StageAttachmentInput {
                    path: PathBuf::from("big.txt"),
                }],
                4,
            ),
            Err(SessionError::InvalidAttachment(_))
        ));

        assert!(matches!(
            store.stage_attachments(
                &session_id,
                &project,
                &[StageAttachmentInput {
                    path: PathBuf::from("..").join("outside.txt"),
                }],
                1024,
            ),
            Err(SessionError::InvalidAttachment(_))
        ));
    }

    #[tokio::test]
    async fn append_message_updates_session_json_and_index() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();

        store
            .append_message(session.id.clone(), user_message("hello"))
            .await
            .unwrap();

        let loaded = store.load(&session.id).unwrap();
        assert_eq!(loaded.messages.len(), 1);
        assert_eq!(loaded.messages[0].message.content.as_deref(), Some("hello"));

        let listed = store
            .list_sessions(SessionQuery {
                project_path: Some("project-a".to_owned()),
                limit: Some(10),
            })
            .await
            .unwrap();
        assert_eq!(listed[0].message_count, 1);
    }

    #[tokio::test]
    async fn add_usage_updates_session_json_and_index() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();

        store
            .add_usage(
                session.id.clone(),
                TokenUsage {
                    prompt_tokens: 3,
                    completion_tokens: 4,
                    total_tokens: 7,
                },
            )
            .await
            .unwrap();

        let loaded = store.load(&session.id).unwrap();
        assert_eq!(loaded.usage.total_tokens, 7);

        let listed = store
            .list_sessions(SessionQuery {
                project_path: Some("project-a".to_owned()),
                limit: Some(10),
            })
            .await
            .unwrap();
        assert_eq!(listed[0].usage.total_tokens, 7);
    }

    #[tokio::test]
    async fn task_plan_create_update_and_clear_round_trips() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let plan = TaskPlan {
            id: opend_protocol::PlanId::new(),
            run_id: None,
            mode: opend_protocol::RunMode::Plan,
            status: opend_protocol::TaskPlanLifecycleStatus::Draft,
            goal: "Ship diagnostics".to_owned(),
            summary: None,
            steps: vec![opend_protocol::TaskPlanStep::new(
                1,
                "Run doctor",
                TaskPlanStatus::Pending,
            )],
            approval_required: false,
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: false,
            replans: Vec::new(),
            approved_at: None,
            approved_by_user: false,
            approvals: Vec::new(),
            revision: 1,
            clarification: None,
            updated_at: Utc::now(),
        };

        store
            .set_task_plan_legacy_snapshot(&session.id, plan)
            .unwrap();
        let updated = store
            .update_task_plan_step_legacy_snapshot(&session.id, 1, TaskPlanStatus::Done)
            .unwrap();
        assert_eq!(updated.steps[0].status, TaskPlanStatus::Done);
        assert!(store.load(&session.id).unwrap().plan.is_some());

        store.clear_task_plan_legacy_snapshot(&session.id).unwrap();
        assert!(store.load(&session.id).unwrap().plan.is_none());
    }

    #[tokio::test]
    async fn task_plan_events_update_session_projection() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let run_id = RunId::from("run-1");
        let mut plan = TaskPlan {
            id: opend_protocol::PlanId::from("plan-1"),
            run_id: Some(run_id.clone()),
            mode: opend_protocol::RunMode::Plan,
            status: TaskPlanLifecycleStatus::AwaitingApproval,
            goal: "Ship diagnostics".to_owned(),
            summary: None,
            steps: vec![opend_protocol::TaskPlanStep::new(
                1,
                "Run doctor",
                TaskPlanStatus::Pending,
            )],
            approval_required: true,
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: true,
            replans: Vec::new(),
            approved_at: None,
            approved_by_user: false,
            approvals: Vec::new(),
            revision: 1,
            clarification: None,
            updated_at: Utc::now(),
        };

        store
            .append_event(RuntimeEvent::new(
                run_id.clone(),
                session.id.clone(),
                1,
                EventPayload::TaskPlanCreated(TaskPlanPayload { plan: plan.clone() }),
            ))
            .await
            .unwrap();
        let projected = store.load(&session.id).unwrap().plan.unwrap();
        assert_eq!(projected.id, plan.id);
        assert_eq!(projected.status, TaskPlanLifecycleStatus::AwaitingApproval);

        let approval = TaskPlanApprovalRecord {
            id: opend_protocol::ApprovalId::from("approval-1"),
            run_id: run_id.clone(),
            plan_id: plan.id.clone(),
            plan_revision: plan.revision,
            decision: TaskPlanApprovalDecision::Approved,
            note: None,
            created_at: Utc::now(),
        };
        store
            .append_event(RuntimeEvent::new(
                run_id.clone(),
                session.id.clone(),
                2,
                EventPayload::PlanApproved(PlanApprovedPayload {
                    approval: approval.clone(),
                }),
            ))
            .await
            .unwrap();
        let projected = store.load(&session.id).unwrap().plan.unwrap();
        assert_eq!(projected.status, TaskPlanLifecycleStatus::Approved);
        assert_eq!(projected.approvals.len(), 1);
        assert!(projected.approved_by_user);

        plan.status = TaskPlanLifecycleStatus::Running;
        store
            .set_task_plan_legacy_snapshot(&session.id, plan.clone())
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                run_id,
                session.id.clone(),
                3,
                EventPayload::PlanStepCompleted(PlanStepStatusPayload {
                    run_id: RunId::from("run-1"),
                    plan_id: plan.id,
                    plan_revision: 1,
                    step_id: "step-1".to_owned(),
                    status: TaskPlanStatus::Done,
                    evidence: vec!["doctor passed".to_owned()],
                }),
            ))
            .await
            .unwrap();
        let projected = store.load(&session.id).unwrap().plan.unwrap();
        assert_eq!(projected.steps[0].status, TaskPlanStatus::Done);
        assert_eq!(projected.steps[0].evidence, vec!["doctor passed"]);
    }

    #[tokio::test]
    async fn session_history_projects_multiple_plan_snapshots_from_events() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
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
            goal: "First run".to_owned(),
            summary: None,
            steps: vec![
                TaskPlanStep::new(1, "Inspect files", TaskPlanStatus::Running),
                TaskPlanStep::new(2, "Verify", TaskPlanStatus::Pending),
            ],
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
            goal: "Second run".to_owned(),
            summary: None,
            steps: vec![TaskPlanStep::new(
                1,
                "Collect evidence",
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
                run_one.clone(),
                session.id.clone(),
                1,
                EventPayload::TaskPlanCreated(TaskPlanPayload {
                    plan: plan_one.clone(),
                }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                run_one.clone(),
                session.id.clone(),
                2,
                EventPayload::TaskRunCompleted(TaskRunTerminalPayload {
                    run_id: run_one.clone(),
                    status: TaskRunStatus::Completed,
                    message: Some("done".to_owned()),
                }),
            ))
            .await
            .unwrap();
        let terminal_plan = store.load(&session.id).unwrap().plan.unwrap();
        let mut stale_update = RuntimeEvent::new(
            run_one,
            session.id.clone(),
            3,
            EventPayload::TaskPlanUpdated(TaskPlanPayload { plan: plan_one }),
        );
        stale_update.timestamp = terminal_plan.updated_at - chrono::Duration::seconds(1);
        store.append_event(stale_update).await.unwrap();
        store
            .append_event(RuntimeEvent::new(
                run_two.clone(),
                session.id.clone(),
                4,
                EventPayload::TaskPlanCreated(TaskPlanPayload {
                    plan: plan_two.clone(),
                }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                run_two,
                session.id.clone(),
                5,
                EventPayload::PlanStepCompleted(PlanStepStatusPayload {
                    run_id: RunId::from("run-2"),
                    plan_id: opend_protocol::PlanId::from("plan-2"),
                    plan_revision: 1,
                    step_id: "step-1".to_owned(),
                    status: TaskPlanStatus::Done,
                    evidence: vec!["evidence:run-2:call-1".to_owned()],
                }),
            ))
            .await
            .unwrap();

        let history = store
            .session_history(SessionHistoryQuery {
                session_id: session.id,
                event_tail: None,
            })
            .unwrap();

        assert_eq!(
            history
                .plans
                .iter()
                .map(|plan| plan.id.as_str())
                .collect::<Vec<_>>(),
            vec!["plan-1", "plan-2"]
        );
        let first_plan = history
            .plans
            .iter()
            .find(|plan| plan.id.as_str() == "plan-1")
            .expect("first plan history");
        assert_eq!(first_plan.status, TaskPlanLifecycleStatus::Done);
        assert!(first_plan
            .steps
            .iter()
            .all(|step| step.status == TaskPlanStatus::Done));
        let second_plan = history
            .plans
            .iter()
            .find(|plan| plan.id.as_str() == "plan-2")
            .expect("second plan history");
        assert_eq!(second_plan.steps[0].status, TaskPlanStatus::Done);
        assert_eq!(
            second_plan.steps[0].evidence,
            vec!["evidence:run-2:call-1".to_owned()]
        );
        assert_eq!(
            history.session.plan.as_ref().map(|plan| plan.id.as_str()),
            Some("plan-2")
        );
    }

    #[tokio::test]
    async fn replan_requested_updates_run_and_plan_projection() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let run_id = RunId::from("run-1");
        let plan = TaskPlan {
            id: opend_protocol::PlanId::from("plan-1"),
            run_id: Some(run_id.clone()),
            mode: opend_protocol::RunMode::Plan,
            status: TaskPlanLifecycleStatus::AwaitingApproval,
            goal: "Ship diagnostics".to_owned(),
            summary: None,
            steps: vec![opend_protocol::TaskPlanStep::new(
                1,
                "Run doctor",
                TaskPlanStatus::Pending,
            )],
            approval_required: true,
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: true,
            replans: Vec::new(),
            approved_at: None,
            approved_by_user: false,
            approvals: Vec::new(),
            revision: 1,
            clarification: None,
            updated_at: Utc::now(),
        };

        store
            .append_event(RuntimeEvent::new(
                run_id.clone(),
                session.id.clone(),
                1,
                EventPayload::TaskPlanCreated(TaskPlanPayload { plan }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                run_id.clone(),
                session.id.clone(),
                2,
                EventPayload::ReplanRequested(ReplanRequestedPayload {
                    run_id: run_id.clone(),
                    plan_id: opend_protocol::PlanId::from("plan-1"),
                    from_revision: 1,
                    reason: "material_revision".to_owned(),
                }),
            ))
            .await
            .unwrap();

        let projected = store.load(&session.id).unwrap();
        let plan = projected.plan.unwrap();
        assert_eq!(plan.status, TaskPlanLifecycleStatus::Superseded);
        assert_eq!(plan.steps[0].status, TaskPlanStatus::Superseded);
        assert_eq!(plan.replans.len(), 1);
        assert_eq!(plan.replans[0].from_revision, 1);
        assert_eq!(plan.replans[0].to_revision, 2);
        assert_eq!(projected.active_run_id.as_ref(), Some(&run_id));
        assert_eq!(
            projected
                .runs
                .iter()
                .find(|run| run.id == run_id)
                .map(|run| run.status),
            Some(TaskRunStatus::Replanning)
        );
    }

    #[tokio::test]
    async fn task_run_cancelled_clears_active_run_and_cancels_running_plan_step() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let run_id = RunId::from("run-1");
        let mut plan = TaskPlan {
            id: opend_protocol::PlanId::from("plan-1"),
            run_id: Some(run_id.clone()),
            mode: RunMode::Plan,
            status: TaskPlanLifecycleStatus::Running,
            goal: "Ship diagnostics".to_owned(),
            summary: None,
            steps: vec![
                TaskPlanStep::new(1, "Inspect files", TaskPlanStatus::Done),
                TaskPlanStep::new(2, "Apply changes", TaskPlanStatus::Running),
                TaskPlanStep::new(3, "Verify result", TaskPlanStatus::Pending),
            ],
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
        plan.steps[1].evidence.clear();
        store
            .set_task_plan_legacy_snapshot(&session.id, plan)
            .unwrap();
        let mut session = store.load(&session.id).unwrap();
        session.active_run_id = Some(run_id.clone());
        session.runs.push(TaskRun {
            id: run_id.clone(),
            session_id: session.id.clone(),
            mode: RunMode::Plan,
            status: TaskRunStatus::Executing,
            source: TaskRunSource::Runtime,
            active_plan_id: Some(opend_protocol::PlanId::from("plan-1")),
            approvals: Vec::new(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            last_event_at: None,
            deadline_at: None,
            budget_summary: None,
            worker_graph: None,
            cancel_requested_at: None,
            cancel_completed_at: None,
            cancel_latency_ms: None,
        });
        store.save_session(&session).unwrap();

        store
            .append_event(RuntimeEvent::new(
                run_id.clone(),
                session.id.clone(),
                10,
                EventPayload::TaskRunCancelled(TaskRunTerminalPayload {
                    run_id: run_id.clone(),
                    status: TaskRunStatus::Cancelled,
                    message: Some("user stopped generation".to_owned()),
                }),
            ))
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
        let projected_plan = projected.plan.unwrap();
        assert_eq!(projected_plan.status, TaskPlanLifecycleStatus::Cancelled);
        assert_eq!(projected_plan.steps[0].status, TaskPlanStatus::Done);
        assert_eq!(projected_plan.steps[1].status, TaskPlanStatus::Cancelled);
        assert_eq!(projected_plan.steps[2].status, TaskPlanStatus::Skipped);
        assert_eq!(
            projected_plan.steps[1].evidence,
            vec!["task_run_cancelled".to_owned()]
        );
    }

    #[tokio::test]
    async fn task_run_completed_converges_pending_plan_steps_and_ignores_stale_plan_update() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        let run_id = RunId::from("run-1");
        let plan = TaskPlan {
            id: opend_protocol::PlanId::from("plan-1"),
            run_id: Some(run_id.clone()),
            mode: RunMode::Plan,
            status: TaskPlanLifecycleStatus::AwaitingApproval,
            goal: "Ship diagnostics".to_owned(),
            summary: None,
            steps: vec![
                TaskPlanStep::new(1, "Inspect files", TaskPlanStatus::Done),
                TaskPlanStep::new(2, "Apply changes", TaskPlanStatus::Running),
                TaskPlanStep::new(3, "Verify result", TaskPlanStatus::Pending),
            ],
            approval_required: true,
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: true,
            replans: Vec::new(),
            approved_at: None,
            approved_by_user: false,
            approvals: Vec::new(),
            revision: 1,
            clarification: None,
            updated_at: Utc::now(),
        };

        store
            .append_event(RuntimeEvent::new(
                run_id.clone(),
                session.id.clone(),
                1,
                EventPayload::TaskPlanCreated(TaskPlanPayload { plan: plan.clone() }),
            ))
            .await
            .unwrap();
        store
            .append_event(RuntimeEvent::new(
                run_id.clone(),
                session.id.clone(),
                2,
                EventPayload::TaskRunCompleted(TaskRunTerminalPayload {
                    run_id: run_id.clone(),
                    status: TaskRunStatus::Completed,
                    message: Some("done".to_owned()),
                }),
            ))
            .await
            .unwrap();

        let projected = store.load(&session.id).unwrap();
        assert_eq!(projected.active_run_id, None);
        let projected_plan = projected.plan.clone().unwrap();
        assert_eq!(projected_plan.status, TaskPlanLifecycleStatus::Done);
        assert!(!projected_plan.approval_required);
        assert!(projected_plan
            .steps
            .iter()
            .all(|step| step.status == TaskPlanStatus::Done));

        let mut stale_update = RuntimeEvent::new(
            run_id,
            session.id.clone(),
            3,
            EventPayload::TaskPlanUpdated(TaskPlanPayload { plan }),
        );
        stale_update.timestamp = projected_plan.updated_at - chrono::Duration::seconds(1);
        store.append_event(stale_update).await.unwrap();
        let after_stale_update = store.load(&session.id).unwrap().plan.unwrap();
        assert_eq!(after_stale_update.status, TaskPlanLifecycleStatus::Done);
        assert!(!after_stale_update.approval_required);
    }

    #[tokio::test]
    async fn list_sessions_rebuilds_legacy_index_with_naive_datetimes() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        fs::write(
            dir.path().join("legacy.json"),
            json!({
                "id": "legacy",
                "created_at": "2026-04-30T12:00:00.000000",
                "updated_at": "2026-04-30T12:01:00.000000",
                "project_path": "project-a",
                "messages": [
                    {"role": "user", "content": "hello", "timestamp": "2026-04-30T12:00:00.000000"}
                ],
                "usage": {"prompt_tokens": 1, "completion_tokens": 2, "total_tokens": 3},
                "model_name": "gpt-test",
                "cost_usd": 0.0
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("index.json"),
            r#"[{"id":"legacy","created_at":"2026-04-30T12:00:00.000000","updated_at":"2026-04-30T12:01:00.000000","project_path":"project-a","message_count":1,"usage":{"total_tokens":3},"model_name":"gpt-test","cost_usd":0.0}]"#,
        )
        .unwrap();

        let listed = store
            .list_sessions(SessionQuery {
                project_path: Some("project-a".to_owned()),
                limit: Some(10),
            })
            .await
            .unwrap();

        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id.as_str(), "legacy");
        assert_eq!(listed[0].usage.total_tokens, 3);
        let rebuilt = read_json::<Vec<SessionSummary>>(&store.index_path()).unwrap();
        assert_eq!(
            rebuilt[0].updated_at.to_rfc3339(),
            "2026-04-30T12:01:00+00:00"
        );
    }

    #[test]
    fn checkpoint_restore_and_undo_work() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let mut session = Session {
            id: SessionId::new(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            project_path: "project-a".to_owned(),
            messages: vec![user_message("one")],
            usage: TokenUsage::default(),
            model_name: "gpt-test".to_owned(),
            cost_usd: 0.0,
            plan: None,
            active_run_id: None,
            runs: Vec::new(),
            runtime_state: Value::Null,
        };
        store.save_session(&session).unwrap();
        let checkpoint = store
            .create_checkpoint(&session, "manual", CheckpointTrigger::Manual, "")
            .unwrap();

        session.messages.push(user_message("two"));
        store.save_session(&session).unwrap();
        let restored = store
            .restore_checkpoint(&session.id, &checkpoint.metadata.id)
            .unwrap();
        assert_eq!(restored.messages.len(), 1);

        let undone = store.undo(&session.id).unwrap();
        assert_eq!(undone.messages.len(), 2);
    }

    #[tokio::test]
    async fn runtime_checkpoint_persists_structured_state() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        store
            .append_message(session.id.clone(), user_message("fix src/main.rs"))
            .await
            .unwrap();

        let checkpoint_id = SessionStore::create_runtime_checkpoint(
            &store,
            session.id.clone(),
            "mutation committed".to_owned(),
            "post_mutation".to_owned(),
            "after successful file mutation".to_owned(),
            json!({
                "run_id": "run-1",
                "code_run": {
                    "current_stage": "verify",
                    "file_changes": [{"path": "src/main.rs"}]
                }
            }),
        )
        .await
        .unwrap()
        .expect("runtime checkpoint id");

        let checkpoint = store.load_checkpoint(&session.id, &checkpoint_id).unwrap();
        assert_eq!(checkpoint.metadata.label, "mutation committed");
        assert_eq!(checkpoint.metadata.trigger, CheckpointTrigger::PreEdit);
        assert_eq!(checkpoint.metadata.message_count, 1);
        assert_eq!(checkpoint.runtime_state["run_id"], json!("run-1"));
        assert_eq!(
            checkpoint.runtime_state["code_run"]["current_stage"],
            json!("verify")
        );
        let loaded = store.load(&session.id).unwrap();
        assert_eq!(
            loaded.runtime_state["code_run"]["current_stage"],
            json!("verify")
        );

        store
            .append_message(session.id.clone(), user_message("continue"))
            .await
            .unwrap();
        let restored = store
            .restore_checkpoint(&session.id, &checkpoint_id)
            .unwrap();
        assert_eq!(
            restored.runtime_state["code_run"]["current_stage"],
            json!("verify")
        );
        assert_eq!(restored.messages.len(), 1);
    }

    #[tokio::test]
    async fn workspace_snapshot_checkpoint_restores_file_content() {
        let sessions = tempdir().unwrap();
        let project = tempdir().unwrap();
        let store = LocalSessionStore::new(sessions.path()).unwrap();
        fs::write(project.path().join("a.txt"), "before").unwrap();
        let session = SessionStore::create_session(
            &store,
            CreateSession {
                project_path: project.path().display().to_string(),
                model_name: "gpt-test".to_owned(),
            },
        )
        .await
        .unwrap();
        let after_hash = format!("{:x}", Sha256::digest(b"after"));

        let checkpoint = store
            .create_checkpoint_with_workspace_snapshot(
                &session,
                "pre-file-save",
                CheckpointTrigger::PreEdit,
                "before saving a.txt",
                project.path(),
                &[WorkspaceSnapshotRequest {
                    path: "a.txt".to_owned(),
                    restore_expected_hash: Some(after_hash),
                    restore_expected_exists: Some(true),
                }],
            )
            .unwrap();
        fs::write(project.path().join("a.txt"), "after").unwrap();

        store
            .restore_checkpoint(&session.id, &checkpoint.metadata.id)
            .unwrap();

        assert_eq!(
            fs::read_to_string(project.path().join("a.txt")).unwrap(),
            "before"
        );
    }

    #[tokio::test]
    async fn workspace_snapshot_restore_rejects_conflicting_file() {
        let sessions = tempdir().unwrap();
        let project = tempdir().unwrap();
        let store = LocalSessionStore::new(sessions.path()).unwrap();
        fs::write(project.path().join("a.txt"), "before").unwrap();
        let session = SessionStore::create_session(
            &store,
            CreateSession {
                project_path: project.path().display().to_string(),
                model_name: "gpt-test".to_owned(),
            },
        )
        .await
        .unwrap();
        let after_hash = format!("{:x}", Sha256::digest(b"after"));
        let checkpoint = store
            .create_checkpoint_with_workspace_snapshot(
                &session,
                "pre-file-save",
                CheckpointTrigger::PreEdit,
                "before saving a.txt",
                project.path(),
                &[WorkspaceSnapshotRequest {
                    path: "a.txt".to_owned(),
                    restore_expected_hash: Some(after_hash),
                    restore_expected_exists: Some(true),
                }],
            )
            .unwrap();
        fs::write(project.path().join("a.txt"), "external").unwrap();

        let error = store
            .restore_checkpoint(&session.id, &checkpoint.metadata.id)
            .unwrap_err();

        assert!(matches!(error, SessionError::WorkspaceSnapshotConflict(_)));
        assert_eq!(
            fs::read_to_string(project.path().join("a.txt")).unwrap(),
            "external"
        );
    }

    #[tokio::test]
    async fn workspace_snapshot_restore_backup_restores_post_edit_content() {
        let sessions = tempdir().unwrap();
        let project = tempdir().unwrap();
        let store = LocalSessionStore::new(sessions.path()).unwrap();
        fs::write(project.path().join("a.txt"), "before").unwrap();
        let session = SessionStore::create_session(
            &store,
            CreateSession {
                project_path: project.path().display().to_string(),
                model_name: "gpt-test".to_owned(),
            },
        )
        .await
        .unwrap();
        let after_hash = format!("{:x}", Sha256::digest(b"after"));
        let checkpoint = store
            .create_checkpoint_with_workspace_snapshot(
                &session,
                "pre-file-save",
                CheckpointTrigger::PreEdit,
                "before saving a.txt",
                project.path(),
                &[WorkspaceSnapshotRequest {
                    path: "a.txt".to_owned(),
                    restore_expected_hash: Some(after_hash),
                    restore_expected_exists: Some(true),
                }],
            )
            .unwrap();
        fs::write(project.path().join("a.txt"), "after").unwrap();

        store
            .restore_checkpoint(&session.id, &checkpoint.metadata.id)
            .unwrap();
        assert_eq!(
            fs::read_to_string(project.path().join("a.txt")).unwrap(),
            "before"
        );

        store.undo(&session.id).unwrap();
        assert_eq!(
            fs::read_to_string(project.path().join("a.txt")).unwrap(),
            "after"
        );
    }

    #[tokio::test]
    async fn workspace_snapshot_restore_backup_rejects_recreated_new_file() {
        let sessions = tempdir().unwrap();
        let project = tempdir().unwrap();
        let store = LocalSessionStore::new(sessions.path()).unwrap();
        let session = SessionStore::create_session(
            &store,
            CreateSession {
                project_path: project.path().display().to_string(),
                model_name: "gpt-test".to_owned(),
            },
        )
        .await
        .unwrap();
        let after_hash = format!("{:x}", Sha256::digest(b"after"));
        let checkpoint = store
            .create_checkpoint_with_workspace_snapshot(
                &session,
                "pre-file-save",
                CheckpointTrigger::PreEdit,
                "before saving a.txt",
                project.path(),
                &[WorkspaceSnapshotRequest {
                    path: "a.txt".to_owned(),
                    restore_expected_hash: Some(after_hash),
                    restore_expected_exists: Some(true),
                }],
            )
            .unwrap();
        fs::write(project.path().join("a.txt"), "after").unwrap();

        store
            .restore_checkpoint(&session.id, &checkpoint.metadata.id)
            .unwrap();
        assert!(!project.path().join("a.txt").exists());
        fs::write(project.path().join("a.txt"), "external").unwrap();

        let error = store.undo(&session.id).unwrap_err();

        assert!(matches!(error, SessionError::WorkspaceSnapshotConflict(_)));
        assert_eq!(
            fs::read_to_string(project.path().join("a.txt")).unwrap(),
            "external"
        );
    }

    #[test]
    fn resume_last_filters_by_project() {
        let dir = tempdir().unwrap();
        let store = LocalSessionStore::new(dir.path()).unwrap();
        let first = Session {
            id: SessionId::from("first"),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            project_path: "a".to_owned(),
            messages: Vec::new(),
            usage: TokenUsage::default(),
            model_name: "m".to_owned(),
            cost_usd: 0.0,
            plan: None,
            active_run_id: None,
            runs: Vec::new(),
            runtime_state: Value::Null,
        };
        let mut second = first.clone();
        second.id = SessionId::from("second");
        second.project_path = "b".to_owned();
        second.updated_at = Utc::now();
        store.save_session(&first).unwrap();
        store.save_session(&second).unwrap();

        let resumed = store.resume_last(Some("a")).unwrap().unwrap();
        assert_eq!(resumed.id.as_str(), "first");
    }

    #[test]
    fn migrates_legacy_python_session_json() {
        let source = tempdir().unwrap();
        let target = tempdir().unwrap();
        fs::write(
            source.path().join("legacy.json"),
            json!({
                "id": "legacy",
                "created_at": "2026-04-30T12:00:00.000000",
                "updated_at": "2026-04-30T12:01:00.000000",
                "project_path": "project-a",
                "messages": [
                    {
                        "role": "assistant",
                        "content": "hello",
                        "reasoning_content": "thinking state",
                        "timestamp": "2026-04-30T12:00:00.000000"
                    }
                ],
                "total_tokens": 42,
                "model_name": "gpt-test",
                "cost_usd": 0.1
            })
            .to_string(),
        )
        .unwrap();

        let store = LocalSessionStore::new(target.path()).unwrap();
        let migrated = store.migrate_python_sessions(source.path()).unwrap();
        assert_eq!(migrated.len(), 1);

        let loaded = store.load(&SessionId::from("legacy")).unwrap();
        assert_eq!(loaded.messages.len(), 1);
        assert_eq!(
            loaded.messages[0].message.reasoning_content.as_deref(),
            Some("thinking state")
        );
        assert_eq!(loaded.usage.total_tokens, 42);
    }

    #[cfg(not(feature = "sqlite"))]
    #[test]
    fn sqlite_store_reports_clear_error_without_feature() {
        let dir = tempdir().unwrap();
        let error =
            ConfiguredSessionStore::new(dir.path(), SessionStorageBackend::Sqlite).unwrap_err();

        assert!(matches!(error, SessionError::SqliteUnavailable));
        assert!(error
            .to_string()
            .contains("sqlite session storage is not enabled"));
    }

    #[cfg(feature = "sqlite")]
    #[tokio::test]
    async fn sqlite_runtime_checkpoint_restores_runtime_state() {
        let dir = tempdir().unwrap();
        let store = ConfiguredSessionStore::new(dir.path(), SessionStorageBackend::Sqlite).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        store
            .append_message(session.id.clone(), user_message("fix src/main.rs"))
            .await
            .unwrap();

        let checkpoint_id = SessionStore::create_runtime_checkpoint(
            &store,
            session.id.clone(),
            "verify stage".to_owned(),
            "post_mutation".to_owned(),
            "after mutation".to_owned(),
            json!({
                "run_id": "run-sqlite",
                "code_run": {
                    "current_stage": "verify",
                    "file_changes": [{"path": "src/main.rs"}]
                }
            }),
        )
        .await
        .unwrap()
        .expect("runtime checkpoint id");
        store
            .append_message(session.id.clone(), user_message("continue"))
            .await
            .unwrap();

        let restored = store
            .restore_checkpoint(&session.id, &checkpoint_id)
            .unwrap();

        assert_eq!(
            restored.runtime_state["code_run"]["current_stage"],
            json!("verify")
        );
        assert_eq!(restored.messages.len(), 1);
        let reloaded = store.load(&session.id).unwrap();
        assert_eq!(
            reloaded.runtime_state["code_run"]["current_stage"],
            json!("verify")
        );
    }

    #[cfg(feature = "sqlite")]
    #[tokio::test]
    async fn sqlite_store_imports_json_files_idempotently() {
        let dir = tempdir().unwrap();
        let json_store = LocalSessionStore::new(dir.path()).unwrap();
        let session = json_store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        json_store
            .append_message(session.id.clone(), user_message("hello"))
            .await
            .unwrap();
        json_store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                1,
                EventPayload::TextDelta(TextDeltaPayload {
                    text: "hi".to_owned(),
                }),
            ))
            .await
            .unwrap();
        let loaded = json_store.load(&session.id).unwrap();
        json_store
            .create_checkpoint(&loaded, "manual", CheckpointTrigger::Manual, "manual")
            .unwrap();

        let sqlite_store =
            ConfiguredSessionStore::new(dir.path(), SessionStorageBackend::Sqlite).unwrap();
        assert!(dir.path().join("sessions.sqlite3").exists());
        let history = sqlite_store
            .session_history(SessionHistoryQuery {
                session_id: session.id.clone(),
                event_tail: None,
            })
            .unwrap();
        assert_eq!(history.session.messages.len(), 1);
        assert_eq!(history.events.len(), 1);
        assert!(history.checkpoints.len() >= 2);

        let reopened =
            ConfiguredSessionStore::new(dir.path(), SessionStorageBackend::Sqlite).unwrap();
        let listed = reopened
            .list_sessions(SessionQuery {
                project_path: Some("project-a".to_owned()),
                limit: Some(10),
            })
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].message_count, 1);
    }

    #[cfg(feature = "sqlite")]
    #[tokio::test]
    async fn sqlite_store_surfaces_jsonl_diagnostics_on_first_event_sync() {
        let dir = tempdir().unwrap();
        let json_store = LocalSessionStore::new(dir.path()).unwrap();
        let session = json_store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        json_store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                1,
                EventPayload::TextDelta(TextDeltaPayload {
                    text: "hi".to_owned(),
                }),
            ))
            .await
            .unwrap();
        let path = json_store.event_log_path(&session.id);
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "not json").unwrap();

        let sqlite_store =
            ConfiguredSessionStore::new(dir.path(), SessionStorageBackend::Sqlite).unwrap();
        let history = sqlite_store
            .session_history(SessionHistoryQuery {
                session_id: session.id.clone(),
                event_tail: None,
            })
            .unwrap();

        assert_eq!(history.events.len(), 1);
        assert_eq!(history.event_log_diagnostics.len(), 1);
        assert!(history.event_log_repair.is_none());

        let second = sqlite_store
            .session_history(SessionHistoryQuery {
                session_id: session.id,
                event_tail: None,
            })
            .unwrap();
        assert_eq!(second.events.len(), 1);
        assert!(second.event_log_diagnostics.is_empty());
    }

    #[cfg(feature = "sqlite")]
    #[tokio::test]
    async fn sqlite_store_reads_event_tail_with_limited_ordered_query() {
        let dir = tempdir().unwrap();
        let store = ConfiguredSessionStore::new(dir.path(), SessionStorageBackend::Sqlite).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        for sequence in 1..=5_u64 {
            store
                .append_event(RuntimeEvent::new(
                    RunId::from("run-1"),
                    session.id.clone(),
                    sequence,
                    EventPayload::TextDelta(TextDeltaPayload {
                        text: format!("event-{sequence}"),
                    }),
                ))
                .await
                .unwrap();
        }

        let page = store
            .session_events(SessionEventQuery {
                session_id: session.id,
                tail: Some(2),
            })
            .unwrap();

        assert_eq!(
            page.events
                .iter()
                .map(|event| event.sequence)
                .collect::<Vec<_>>(),
            vec![4, 5]
        );
        assert!(page.diagnostics.is_empty());
        assert!(page.repair.is_none());
    }

    #[cfg(feature = "sqlite")]
    #[tokio::test]
    async fn sqlite_store_reads_event_tail_by_session_chronology_across_runs() {
        let dir = tempdir().unwrap();
        let store = ConfiguredSessionStore::new(dir.path(), SessionStorageBackend::Sqlite).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();

        let mut first = RuntimeEvent::new(
            RunId::from("run-1"),
            session.id.clone(),
            99,
            EventPayload::TextDelta(TextDeltaPayload {
                text: "old high sequence".to_owned(),
            }),
        );
        first.timestamp = chrono::DateTime::parse_from_rfc3339("2026-05-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        store.append_event(first).await.unwrap();

        let mut second = RuntimeEvent::new(
            RunId::from("run-2"),
            session.id.clone(),
            1,
            EventPayload::TextDelta(TextDeltaPayload {
                text: "new low sequence".to_owned(),
            }),
        );
        second.timestamp = chrono::DateTime::parse_from_rfc3339("2026-05-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        store.append_event(second).await.unwrap();

        let page = store
            .session_events(SessionEventQuery {
                session_id: session.id,
                tail: Some(1),
            })
            .unwrap();

        assert_eq!(page.events.len(), 1);
        assert_eq!(page.events[0].run_id, RunId::from("run-2"));
        assert_eq!(page.events[0].sequence, 1);
    }

    #[cfg(feature = "sqlite")]
    #[tokio::test]
    async fn sqlite_store_persists_queries_and_bundle_round_trip() {
        let source = tempdir().unwrap();
        let target = tempdir().unwrap();
        let store =
            ConfiguredSessionStore::new(source.path(), SessionStorageBackend::Sqlite).unwrap();
        let session = store
            .create_session(CreateSession {
                project_path: "project-a".to_owned(),
                model_name: "gpt-test".to_owned(),
            })
            .await
            .unwrap();
        store
            .append_message(session.id.clone(), user_message("hello"))
            .await
            .unwrap();
        store
            .add_usage(
                session.id.clone(),
                TokenUsage {
                    prompt_tokens: 2,
                    completion_tokens: 3,
                    total_tokens: 5,
                },
            )
            .await
            .unwrap();
        store.add_cost(session.id.clone(), 0.25).await.unwrap();
        store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                session.id.clone(),
                1,
                EventPayload::TextDelta(TextDeltaPayload {
                    text: "hi".to_owned(),
                }),
            ))
            .await
            .unwrap();

        let loaded = store.load(&session.id).unwrap();
        assert_eq!(loaded.messages.len(), 1);
        assert_eq!(loaded.usage.total_tokens, 5);
        assert_eq!(loaded.cost_usd, 0.25);
        store
            .create_checkpoint(&loaded, "manual", CheckpointTrigger::Manual, "manual")
            .unwrap();
        let bundle = store.export_bundle(&session.id).unwrap();
        assert_eq!(bundle.events.len(), 1);
        assert!(bundle.checkpoints.len() >= 2);

        let conn = rusqlite::Connection::open(source.path().join("sessions.sqlite3")).unwrap();
        let message_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM messages", [], |row| row.get(0))
            .unwrap();
        let event_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
            .unwrap();
        assert_eq!(message_rows, 1);
        assert_eq!(event_rows, 1);

        let imported_store =
            ConfiguredSessionStore::new(target.path(), SessionStorageBackend::Sqlite).unwrap();
        let imported = imported_store
            .import_bundle(bundle.clone(), ImportBundleOptions::default())
            .unwrap();
        assert_eq!(imported, session.id);
        assert!(matches!(
            imported_store.import_bundle(bundle, ImportBundleOptions::default()),
            Err(SessionError::SessionAlreadyExists(_))
        ));
        let imported_history = imported_store
            .session_history(SessionHistoryQuery {
                session_id: session.id,
                event_tail: None,
            })
            .unwrap();
        assert_eq!(imported_history.session.messages.len(), 1);
        assert_eq!(imported_history.events.len(), 1);
        assert!(imported_history.checkpoints.len() >= 2);
    }
}
