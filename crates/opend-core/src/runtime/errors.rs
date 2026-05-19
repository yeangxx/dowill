use opend_protocol::{
    CancelledPayload, ErrorCode, ErrorEnvelope, ErrorPayload, InterruptedPayload,
};

pub(crate) fn error_payload(code: ErrorCode, message: impl Into<String>) -> ErrorPayload {
    let message = message.into();
    error_payload_with_envelope_message(code, message.clone(), message)
}

pub(crate) fn error_payload_with_envelope_message(
    code: ErrorCode,
    error: impl Into<String>,
    envelope_message: impl Into<String>,
) -> ErrorPayload {
    ErrorPayload {
        error: error.into(),
        envelope: Some(ErrorEnvelope::new(code, envelope_message.into())),
    }
}

pub(crate) fn cancelled_payload(message: impl Into<String>) -> CancelledPayload {
    CancelledPayload {
        message: Some(message.into()),
    }
}

pub(crate) fn model_stream_interrupted_payload(error: impl Into<String>) -> InterruptedPayload {
    let error = error.into();
    InterruptedPayload {
        message: Some("model stream interrupted".to_owned()),
        error: Some(error.clone()),
        envelope: Some(ErrorEnvelope::new(ErrorCode::Model, error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_payloads_keep_envelope_contract() {
        let payload = error_payload(ErrorCode::Runtime, "loop stopped");
        assert_eq!(payload.error, "loop stopped");
        assert_eq!(payload.envelope.as_ref().unwrap().code, ErrorCode::Runtime);
        assert_eq!(payload.envelope.as_ref().unwrap().message, "loop stopped");

        let payload = error_payload_with_envelope_message(
            ErrorCode::Runtime,
            "Agent reached the limit",
            "max iterations exceeded: 4",
        );
        assert_eq!(payload.error, "Agent reached the limit");
        assert_eq!(
            payload.envelope.as_ref().unwrap().message,
            "max iterations exceeded: 4"
        );
    }

    #[test]
    fn terminal_interrupt_payloads_keep_user_messages() {
        let cancelled = cancelled_payload("cancelled before model request");
        assert_eq!(
            cancelled.message.as_deref(),
            Some("cancelled before model request")
        );

        let interrupted = model_stream_interrupted_payload("timeout");
        assert_eq!(
            interrupted.message.as_deref(),
            Some("model stream interrupted")
        );
        assert_eq!(interrupted.error.as_deref(), Some("timeout"));
        assert_eq!(
            interrupted.envelope.as_ref().unwrap().code,
            ErrorCode::Model
        );
    }
}
