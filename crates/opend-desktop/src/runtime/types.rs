use chrono::{DateTime, Utc};
use opend_config::AppConfig;
use opend_protocol::{MessageAttachment, RunId, SessionId};
use opend_session::ConfiguredSessionStore;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct OrchestratorContext {
    pub session_id: SessionId,
    pub run_id: RunId,
    pub project_path: PathBuf,
    pub started_at: DateTime<Utc>,
}

#[derive(Clone, Debug)]
pub struct OrchestratorCommand {
    pub message: String,
    pub attachment_count: usize,
}

#[derive(Clone)]
pub struct PreflightServices {
    pub session_store: ConfiguredSessionStore,
    pub config: AppConfig,
}

#[derive(Clone, Debug)]
pub struct PreparedRun {
    pub attachments: Vec<MessageAttachment>,
    pub model_name: String,
    pub tool_count_hint: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrchestratorStage {
    Queued,
    Preparing,
    ContextAssembly,
    ModelStreaming,
    WaitingPermission,
    RunningTool,
    Finalizing,
    Done,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct OrchestratorOutcome {
    pub final_stage: OrchestratorStage,
    pub assistant_text: String,
}

impl OrchestratorOutcome {
    pub fn empty(final_stage: OrchestratorStage) -> Self {
        Self {
            final_stage,
            assistant_text: String::new(),
        }
    }
}
