pub mod event_pipeline;
pub mod orchestrator;
pub mod types;

pub use event_pipeline::{RuntimeEventPipeline, RuntimeEventSink};
pub use orchestrator::{DesktopRunOrchestrator, DesktopRunOrchestratorDeps};
pub use types::{
    OrchestratorCommand, OrchestratorContext, OrchestratorOutcome, OrchestratorStage,
    PreparedRun, PreflightServices,
};
