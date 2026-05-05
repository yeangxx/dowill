use async_trait::async_trait;
use opend_protocol::RunTraceEvent;

#[async_trait]
pub trait RunTraceSink: Send + Sync {
    async fn record(&self, trace: &RunTraceEvent);
}

#[derive(Clone, Debug, Default)]
pub struct LoggingRunTraceSink;

#[async_trait]
impl RunTraceSink for LoggingRunTraceSink {
    async fn record(&self, trace: &RunTraceEvent) {
        tracing::info!(
            run_id = trace.run_id.as_str(),
            task_id = trace.task_id.as_ref().map(|id| id.as_str()),
            parent_task_id = trace.parent_task_id.as_ref().map(|id| id.as_str()),
            profile = ?trace.profile,
            phase = trace.phase.as_str(),
            retry_count = trace.retry_count,
            failure_reason = trace.failure_reason.as_deref(),
            "agent run trace: {}",
            trace.message
        );
    }
}
