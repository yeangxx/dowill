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

pub(crate) fn model_stream_interrupted_payload_with_envelope_message(
    user_error: impl Into<String>,
    envelope_message: impl Into<String>,
) -> InterruptedPayload {
    let user_error = user_error.into();
    InterruptedPayload {
        message: Some("model stream interrupted".to_owned()),
        error: Some(user_error),
        envelope: Some(ErrorEnvelope::new(
            ErrorCode::Model,
            envelope_message.into(),
        )),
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

        let interrupted =
            model_stream_interrupted_payload_with_envelope_message("timeout", "timeout");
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

    #[test]
    fn interrupted_payload_can_keep_raw_provider_message_in_envelope() {
        let display = "\u{6A21}\u{578B}\u{4E2D}\u{8F6C}\u{4E0A}\u{6E38}\u{6682}\u{65F6}\u{4E0D}\u{53EF}\u{7528}\u{FF0C}\u{5DF2}\u{91CD}\u{8BD5}\u{591A}\u{6B21}\u{FF0C}\u{53EF}\u{7EE7}\u{7EED}\u{6216}\u{5207}\u{6362}\u{6A21}\u{578B}\u{670D}\u{52A1}";
        let interrupted = model_stream_interrupted_payload_with_envelope_message(
            display,
            r#"model provider returned status 502 Bad Gateway: {"error":{"message":"Upstream request failed","type":"upstream_error"}}"#,
        );

        assert_eq!(interrupted.error.as_deref(), Some(display));
        assert!(interrupted
            .envelope
            .as_ref()
            .unwrap()
            .message
            .contains("Upstream request failed"));
    }
}
