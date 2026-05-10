use anyhow::Result;
use async_trait::async_trait;
use opend_protocol::{EventPayload, RunId, RuntimeEvent, SessionId};
use opend_session::ConfiguredSessionStore;
use std::sync::Arc;

#[async_trait]
pub trait RuntimeEventSink: Send + Sync {
    async fn publish(&self, event: RuntimeEvent) -> Result<()>;
}

pub type EventRedactor = fn(RuntimeEvent) -> RuntimeEvent;

#[derive(Clone)]
pub struct RuntimeEventPipeline {
    session_store: ConfiguredSessionStore,
    sink: Arc<dyn RuntimeEventSink>,
    redactor: EventRedactor,
}

impl RuntimeEventPipeline {
    pub fn new(
        session_store: ConfiguredSessionStore,
        sink: Arc<dyn RuntimeEventSink>,
        redactor: EventRedactor,
    ) -> Self {
        Self {
            session_store,
            sink,
            redactor,
        }
    }

    pub async fn emit(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        payload: EventPayload,
    ) -> Result<RuntimeEvent> {
        let event = RuntimeEvent::new(run_id.clone(), session_id.clone(), *sequence, payload);
        *sequence += 1;
        let event = (self.redactor)(event);
        self.session_store.append_event(event.clone()).await?;
        self.sink.publish(event.clone()).await?;
        Ok(event)
    }
}
