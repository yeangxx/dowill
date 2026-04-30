use thiserror::Error;

pub type ProtocolResult<T> = Result<T, ProtocolError>;

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("event type {event_type:?} does not match payload {payload_name}")]
    EventPayloadMismatch {
        event_type: crate::RuntimeEventType,
        payload_name: &'static str,
    },
    #[error("invalid protocol json: {0}")]
    InvalidJson(String),
}
