//! Local session storage, checkpoint, restore, undo, and legacy Python migration.

use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, Utc};
use opend_core::{CoreError, CoreResult, SessionStore};
use opend_protocol::{
    CheckpointId, CheckpointSummary, CreateSession, Message, MessageRole, RuntimeEvent, Session,
    SessionId, SessionMessage, SessionQuery, SessionSummary, TaskPlan, TaskPlanStatus, TokenUsage,
    ToolCallId, ToolCallInfo,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};
use thiserror::Error;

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
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionBundle {
    pub schema_version: u32,
    pub session: Session,
    #[serde(default)]
    pub checkpoints: Vec<LocalCheckpoint>,
    #[serde(default)]
    pub events: Vec<RuntimeEvent>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportBundleOptions {
    pub overwrite: bool,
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
}

impl LocalSessionStore {
    pub fn new(root: impl AsRef<Path>) -> SessionResult<Self> {
        let store = Self {
            root: root.as_ref().to_path_buf(),
            max_checkpoints: 10,
        };
        store.ensure_dirs()?;
        Ok(store)
    }

    pub fn with_max_checkpoints(mut self, max_checkpoints: usize) -> Self {
        self.max_checkpoints = max_checkpoints;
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

    pub fn set_task_plan(&self, id: &SessionId, mut plan: TaskPlan) -> SessionResult<TaskPlan> {
        let mut session = self.load(id)?;
        plan.updated_at = Utc::now();
        session.plan = Some(plan.clone());
        session.updated_at = Utc::now();
        self.save_session(&session)?;
        Ok(plan)
    }

    pub fn update_task_plan_step(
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

    pub fn clear_task_plan(&self, id: &SessionId) -> SessionResult<()> {
        let mut session = self.load(id)?;
        session.plan = None;
        session.updated_at = Utc::now();
        self.save_session(&session)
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
        };
        self.save_checkpoint(&checkpoint)?;
        self.cleanup_checkpoints(&session.id)?;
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
        self.create_checkpoint(
            &session,
            "pre-restore backup",
            CheckpointTrigger::Manual,
            format!("backup before restoring {}", checkpoint_id.as_str()),
        )?;

        let checkpoint = self.load_checkpoint(session_id, checkpoint_id)?;
        session.messages = checkpoint.messages;
        session.usage = checkpoint.usage;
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
        let events = self
            .session_events(SessionEventQuery {
                session_id: query.session_id,
                tail: query.event_tail,
            })?
            .events;
        Ok(SessionHistory {
            session,
            checkpoints,
            events,
        })
    }

    pub fn session_events(&self, query: SessionEventQuery) -> SessionResult<SessionEventPage> {
        let path = self.event_log_path(&query.session_id);
        if !path.exists() {
            return Ok(SessionEventPage {
                session_id: query.session_id,
                events: Vec::new(),
            });
        }
        let text = fs::read_to_string(&path).map_err(|source| SessionError::Io {
            path: path.display().to_string(),
            source,
        })?;
        let lines = text.lines().collect::<Vec<_>>();
        let start = query
            .tail
            .map(|tail| lines.len().saturating_sub(tail))
            .unwrap_or(0);
        let mut events = Vec::new();
        for line in &lines[start..] {
            events.push(
                serde_json::from_str::<RuntimeEvent>(line).map_err(|source| {
                    SessionError::Json {
                        path: path.display().to_string(),
                        source,
                    }
                })?,
            );
        }
        Ok(SessionEventPage {
            session_id: query.session_id,
            events,
        })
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
            let session = read_session_file(&path)?;
            sessions.push(summary_for(&session));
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
        let mut text = String::new();
        for event in events {
            let line = serde_json::to_string(event).map_err(|source| SessionError::Json {
                path: path.display().to_string(),
                source,
            })?;
            text.push_str(&line);
            text.push('\n');
        }
        fs::write(&path, text).map_err(|source| SessionError::Io {
            path: path.display().to_string(),
            source,
        })
    }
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
        Ok(())
    }

    async fn list_sessions(&self, query: SessionQuery) -> CoreResult<Vec<SessionSummary>> {
        self.list_local_sessions(query.project_path.as_deref(), query.limit)
            .map_err(CoreError::from)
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
            .map(|content| {
                if content.len() > 80 {
                    format!("{}...", &content[..80])
                } else {
                    content
                }
            }),
    }
}

fn safe_id(id: &str) -> String {
    id.replace(['/', '\\'], "_").replace("..", "_")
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
    fs::write(path, text).map_err(|source| SessionError::Io {
        path: path.display().to_string(),
        source,
    })
}

fn read_session_file(path: &Path) -> SessionResult<Session> {
    match read_json::<Session>(path) {
        Ok(session) => Ok(session),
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
            tool_calls,
            tool_call_id: data
                .get("tool_call_id")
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

#[cfg(test)]
mod tests {
    use super::*;
    use opend_core::SessionStore;
    use opend_protocol::{EventPayload, RunId, RuntimeEvent, TextDeltaPayload};
    use serde_json::json;
    use tempfile::tempdir;

    fn user_message(content: &str) -> SessionMessage {
        SessionMessage {
            message: Message {
                role: MessageRole::User,
                content: Some(content.to_owned()),
                tool_calls: Vec::new(),
                tool_call_id: None,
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
                    text: "hi".to_owned(),
                }),
            ))
            .await
            .unwrap();

        let log = fs::read_to_string(store.event_log_path(&session.id)).unwrap();
        assert!(log.contains("\"type\":\"text_delta\""));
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
            goal: "Ship diagnostics".to_owned(),
            steps: vec![opend_protocol::TaskPlanStep {
                id: 1,
                title: "Run doctor".to_owned(),
                status: TaskPlanStatus::Pending,
            }],
            updated_at: Utc::now(),
        };

        store.set_task_plan(&session.id, plan).unwrap();
        let updated = store
            .update_task_plan_step(&session.id, 1, TaskPlanStatus::Done)
            .unwrap();
        assert_eq!(updated.steps[0].status, TaskPlanStatus::Done);
        assert!(store.load(&session.id).unwrap().plan.is_some());

        store.clear_task_plan(&session.id).unwrap();
        assert!(store.load(&session.id).unwrap().plan.is_none());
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
                    {"role": "user", "content": "hello", "timestamp": "2026-04-30T12:00:00.000000"}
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
        assert_eq!(loaded.usage.total_tokens, 42);
    }
}
