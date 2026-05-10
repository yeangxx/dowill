use anyhow::Result;
use chrono::Utc;
use opend_app::tool_runtime_config;
use opend_core::ToolRegistry;
use opend_protocol::{RunId, SessionId};
use opend_session::StageAttachmentInput;
use opend_tools::ProjectToolRegistry;
use std::{path::PathBuf, sync::Arc};
use tokio_util::sync::CancellationToken;

use crate::{
    runtime::{
        event_pipeline::RuntimeEventSink,
        types::{
            OrchestratorCommand, OrchestratorContext, OrchestratorOutcome, OrchestratorStage,
            PreparedRun, PreflightServices,
        },
    },
    AttachmentInput, SendMessageInput,
};

#[derive(Clone)]
pub struct DesktopRunOrchestratorDeps {
    pub project_path: PathBuf,
    pub event_sink: Arc<dyn RuntimeEventSink>,
}

#[derive(Clone)]
pub struct DesktopRunOrchestrator {
    deps: DesktopRunOrchestratorDeps,
}

impl DesktopRunOrchestrator {
    pub fn new(deps: DesktopRunOrchestratorDeps) -> Self {
        Self { deps }
    }

    pub fn build_context(&self, session_id: SessionId, run_id: RunId) -> OrchestratorContext {
        OrchestratorContext {
            session_id,
            run_id,
            project_path: self.deps.project_path.clone(),
            started_at: Utc::now(),
        }
    }

    pub fn build_command(&self, input: &SendMessageInput) -> OrchestratorCommand {
        OrchestratorCommand {
            message: input.message.clone(),
            attachment_count: input.attachments.len(),
        }
    }

    pub async fn prepare_run(
        &self,
        context: &OrchestratorContext,
        input: &SendMessageInput,
        services: &PreflightServices,
    ) -> Result<PreparedRun> {
        let attachment_inputs = input
            .attachments
            .iter()
            .map(to_stage_attachment_input)
            .collect::<Vec<_>>();
        let attachments = services.session_store.stage_attachments(
            &context.session_id,
            &context.project_path,
            &attachment_inputs,
            services.config.context.max_file_size,
        )?;

        let tools = ProjectToolRegistry::new(tool_runtime_config(
            &context.project_path,
            &services.config,
        ))
        .await?
        .list_tools();

        Ok(PreparedRun {
            attachments,
            model_name: services.config.model.resolved().default,
            tool_count_hint: tools.len(),
        })
    }

    pub async fn run(
        &self,
        _context: OrchestratorContext,
        _command: OrchestratorCommand,
        cancellation: CancellationToken,
    ) -> Result<OrchestratorOutcome> {
        if cancellation.is_cancelled() {
            return Ok(OrchestratorOutcome::empty(OrchestratorStage::Cancelled));
        }

        Ok(OrchestratorOutcome::empty(OrchestratorStage::Queued))
    }
}

fn to_stage_attachment_input(input: &AttachmentInput) -> StageAttachmentInput {
    StageAttachmentInput {
        path: input.path.clone().into(),
    }
}
