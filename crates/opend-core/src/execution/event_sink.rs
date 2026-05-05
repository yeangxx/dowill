use crate::{CoreResult, EventTransport, SessionStore};
use opend_credentials::redact_json;
use opend_protocol::{EventPayload, RunId, RuntimeEvent, SessionId};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct RunEventSink {
    sessions: Arc<dyn SessionStore>,
    events: Arc<dyn EventTransport>,
    run_id: RunId,
    session_id: SessionId,
    sequence: Arc<Mutex<u64>>,
}

impl RunEventSink {
    pub fn new(
        sessions: Arc<dyn SessionStore>,
        events: Arc<dyn EventTransport>,
        run_id: RunId,
        session_id: SessionId,
        sequence: u64,
    ) -> Self {
        Self {
            sessions,
            events,
            run_id,
            session_id,
            sequence: Arc::new(Mutex::new(sequence)),
        }
    }

    pub async fn emit(&self, payload: EventPayload) -> CoreResult<()> {
        let sequence = {
            let mut guard = self
                .sequence
                .lock()
                .expect("run event sequence lock poisoned");
            let sequence = *guard;
            *guard += 1;
            sequence
        };
        let event = RuntimeEvent::new(
            self.run_id.clone(),
            self.session_id.clone(),
            sequence,
            payload,
        );
        let event = redacted_event(event);
        self.sessions.append_event(event.clone()).await?;
        self.events.publish(event).await
    }
}

fn redacted_event(event: RuntimeEvent) -> RuntimeEvent {
    let Ok(mut value) = serde_json::to_value(&event) else {
        return event;
    };
    redact_json(&mut value);
    serde_json::from_value(value).unwrap_or(event)
}
