use serde::{Deserialize, Serialize};
use serde_json::Value;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Config,
    Credential,
    InvalidInput,
    Io,
    Model,
    NotFound,
    PermissionDenied,
    Runtime,
    Session,
    Tool,
    Internal,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorEnvelope {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

impl ErrorEnvelope {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
        }
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }
}
