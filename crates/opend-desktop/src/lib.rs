//! Tauri backend bridge for the OpenD desktop app.

use anyhow::{Context, Result};
use opend_config::{AppConfig, ConfigLoader};
use opend_core::{
    AgentRuntime, CoreResult, EventTransport, PermissionEngine, RunAgentRequest, RuntimeConfig,
    SessionStore,
};
use opend_credentials::{CredentialScope, CredentialStore, EnvCredentialStore};
use opend_model::{OpenAICompatibleConfig, OpenAICompatibleProvider};
use opend_protocol::{
    Action, CheckpointCreatedPayload, CheckpointId, CreateSession, EventPayload, FileChangePayload,
    PermissionDecision, PermissionMode, PermissionRequest, PermissionResolvedPayload,
    PermissionRisk, RequestId, RunId, RuntimeEvent, SessionId, SessionQuery,
};
use opend_session::{CheckpointTrigger, LocalSessionStore};
use opend_tools::{BuiltInToolRegistry, ToolRuntimeConfig};
use serde::{Deserialize, Serialize};
use serde_json::json;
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
    session_store: LocalSessionStore,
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
        let permissions = Arc::new(DesktopPermissionEngine::new(config.permissions.mode));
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
                session_store,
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
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let project_path = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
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
            new_session,
            resume_session,
            send_message,
            stop_generation,
            respond_permission,
            list_files,
            read_file,
            preview_diff,
            save_file,
            revert_checkpoint,
            get_settings,
            update_settings,
            list_logs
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
async fn list_files(
    path: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<Vec<FileEntryDto>, String> {
    state.list_files(path.as_deref()).map_err(to_error)
}

#[tauri::command]
async fn read_file(path: String, state: State<'_, DesktopState>) -> Result<FileContentDto, String> {
    state.read_file(&path).map_err(to_error)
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
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state.save_file(&path, &content).await.map_err(to_error)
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
async fn list_logs(state: State<'_, DesktopState>) -> Result<Vec<LogEntryDto>, String> {
    state.list_logs().map_err(to_error)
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
        self.inner.permissions.set_mode(config.permissions.mode);
        *self.inner.config.lock().unwrap() = config;
        *self.inner.current_session.lock().unwrap() = None;
        Ok(self.snapshot())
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
            .inner
            .session_store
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
            .inner
            .session_store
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
        let Some(session) = self.inner.session_store.find_session(id)? else {
            anyhow::bail!("session not found: {id}");
        };
        let id = session.id.as_str().to_owned();
        *self.inner.current_session.lock().unwrap() = Some(session.id);
        Ok(id)
    }

    async fn send_message(&self, message: String) -> Result<()> {
        let session_id = self.ensure_session().await?;
        let project_path = self.inner.project_path.lock().unwrap().clone();
        let config = self.inner.config.lock().unwrap().clone();
        let model = Arc::new(build_model_provider(&project_path, &config).await?);
        let tools = Arc::new(BuiltInToolRegistry::new(ToolRuntimeConfig::new(
            &project_path,
        ))?);
        let cancel = CancellationToken::new();
        *self.inner.current_cancel.lock().unwrap() = Some(cancel.clone());

        let runtime = AgentRuntime::new(
            model,
            Arc::new(self.inner.session_store.clone()),
            tools,
            self.inner.permissions.clone(),
            self.inner.events.clone(),
            RuntimeConfig {
                permission_mode: config.permissions.mode,
                ..RuntimeConfig::default()
            },
        );

        let request = RunAgentRequest {
            session_id,
            project_root: project_path.display().to_string(),
            input: message,
        };
        tokio::spawn(async move {
            let _ = runtime.run_agent(request, cancel).await;
        });
        Ok(())
    }

    fn stop_generation(&self) {
        if let Some(cancel) = self.inner.current_cancel.lock().unwrap().take() {
            cancel.cancel();
        }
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
        Ok(FileContentDto {
            path: path
                .strip_prefix(&root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/"),
            content,
        })
    }

    async fn preview_diff(&self, path: &str, content: &str) -> Result<DiffPreviewDto> {
        let root = self.inner.project_path.lock().unwrap().clone();
        let tools = BuiltInToolRegistry::new(ToolRuntimeConfig::new(&root))?;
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

    async fn save_file(&self, path: &str, content: &str) -> Result<()> {
        let Some(session_id) = self.inner.current_session.lock().unwrap().clone() else {
            anyhow::bail!("cannot save without an active session");
        };
        let run_id = RunId::new();
        let mut sequence = 1u64;
        let dangerous = is_sensitive_path(path) || escapes_project_root(path);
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
            reason: if is_sensitive_path(path) {
                Some(format!("sensitive file write: {path}"))
            } else if escapes_project_root(path) {
                Some(format!("write may escape project root: {path}"))
            } else {
                None
            },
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

        let session = self.inner.session_store.load(&session_id)?;
        let checkpoint = self.inner.session_store.create_checkpoint(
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
        let tools = BuiltInToolRegistry::new(ToolRuntimeConfig::new(&root))?;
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
        self.inner.session_store.append_event(event.clone()).await?;
        self.inner.events.publish(event).await?;
        Ok(())
    }

    fn revert_checkpoint(&self, id: &str) -> Result<String> {
        let Some(session_id) = self.inner.current_session.lock().unwrap().clone() else {
            anyhow::bail!("no active session");
        };
        let checkpoint_id = CheckpointId::from(id);
        let session = self
            .inner
            .session_store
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
            self.inner.permissions.set_mode(permission_mode);
        }
        drop(config);
        Ok(self.snapshot())
    }

    fn list_logs(&self) -> Result<Vec<LogEntryDto>> {
        self.inner.runtime_paths.ensure()?;
        let save_dir = PathBuf::from(&self.inner.config.lock().unwrap().session.save_dir);
        let events = save_dir.join("events");
        let mut logs = Vec::new();
        collect_logs(&mut logs, "app", &self.inner.runtime_paths.logs_dir)?;
        collect_logs(&mut logs, "crash", &self.inner.runtime_paths.crash_dir)?;
        collect_logs(&mut logs, "session", &events)?;
        logs.sort_by(|left, right| {
            left.kind
                .cmp(&right.kind)
                .then_with(|| left.name.cmp(&right.name))
        });
        Ok(logs)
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

fn collect_logs(logs: &mut Vec<LogEntryDto>, kind: &str, dir: &Path) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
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
    writeln!(file, "{} {}", current_epoch_seconds(), message)
}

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
    write_crash_report_text(paths, payload, &location)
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
            let _ = app.emit("opend://runtime-event", event);
        }
        Ok(())
    }
}

struct DesktopPermissionEngine {
    mode: Mutex<PermissionMode>,
    pending: Mutex<HashMap<String, PendingPermission>>,
    session_allow: Mutex<HashSet<String>>,
}

struct PendingPermission {
    request: PermissionRequest,
    sender: oneshot::Sender<PermissionDecision>,
}

impl DesktopPermissionEngine {
    fn new(mode: PermissionMode) -> Self {
        Self {
            mode: Mutex::new(mode),
            pending: Mutex::new(HashMap::new()),
            session_allow: Mutex::new(HashSet::new()),
        }
    }

    fn set_mode(&self, mode: PermissionMode) {
        *self.mode.lock().unwrap() = mode;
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

fn action_summary(action: &Action) -> String {
    match action {
        Action::Read { target } => format!("read {target}"),
        Action::Write { path } => format!("write {path}"),
        Action::Patch { path } => format!("patch {path}"),
        Action::Shell { command } => format!("shell {command}"),
        Action::Plugin { name } => format!("plugin {name}"),
        Action::ToolCall { call } => format!("tool {} {}", call.name, call.arguments),
        Action::FileWrite { path } => format!("write {path}"),
        Action::Command { command, shell } => {
            format!("command shell={shell} {}", command.join(" "))
        }
    }
}

fn escapes_project_root(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    normalized == ".." || normalized.starts_with("../") || normalized.contains("/../")
}

fn is_sensitive_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    let Some(name) = normalized.rsplit('/').next() else {
        return false;
    };
    matches!(
        name,
        ".env"
            | ".env.local"
            | ".env.production"
            | "id_rsa"
            | "id_ed25519"
            | "known_hosts"
            | "credentials"
            | "credentials.json"
    ) || normalized.contains(".ssh/")
        || normalized.contains("/secrets/")
}

async fn build_model_provider(
    project_path: &Path,
    config: &AppConfig,
) -> Result<OpenAICompatibleProvider> {
    let store = EnvCredentialStore;
    let scope = CredentialScope {
        project_path: Some(project_path.display().to_string()),
    };
    let api_key = store
        .get(scope, "openai-compatible")
        .await
        .map(|credential| credential.expose_secret().to_owned())
        .unwrap_or_default();
    let mut model_config = OpenAICompatibleConfig::new(api_key, config.model.default.clone());
    if let Some(api_base) = config.model.api_base.clone() {
        model_config.api_base = api_base;
    }
    OpenAICompatibleProvider::new(model_config).map_err(Into::into)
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
    use tempfile::tempdir;

    #[test]
    fn safe_project_path_blocks_escape() {
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();

        let blocked = safe_project_path(&root, "../outside.txt");

        assert!(blocked.is_err());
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
                session_store,
                current_session: Mutex::new(Some(session.id.clone())),
                current_cancel: Mutex::new(None),
                permissions: Arc::new(DesktopPermissionEngine::new(PermissionMode::Auto)),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };

        state.save_file("nested/a.txt", "hello\n").await.unwrap();

        assert_eq!(
            std::fs::read_to_string(project.path().join("nested").join("a.txt")).unwrap(),
            "hello\n"
        );
        assert_eq!(
            state
                .inner
                .session_store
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
                session_store,
                current_session: Mutex::new(Some(session.id)),
                current_cancel: Mutex::new(None),
                permissions: Arc::new(DesktopPermissionEngine::new(PermissionMode::Auto)),
                events: Arc::new(DesktopEventTransport::default()),
                runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
            }),
        };

        let result = state.save_file(".env", "secret").await;

        assert!(result.is_err());
        assert!(!project.path().join(".env").exists());
    }

    #[test]
    fn permission_response_uses_action_key_for_allow_session() {
        let engine = DesktopPermissionEngine::new(PermissionMode::Ask);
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
        let engine = DesktopPermissionEngine::new(PermissionMode::Plan);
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

        engine.set_mode(PermissionMode::Auto);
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
