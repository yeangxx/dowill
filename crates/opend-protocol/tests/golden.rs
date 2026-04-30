use chrono::{TimeZone, Utc};
use opend_protocol::{
    EventId, EventPayload, RunId, RuntimeEvent, RuntimeEventType, SessionId, TextDeltaPayload,
};
use serde_json::json;

#[test]
fn serializes_text_delta_event_envelope() {
    let event = RuntimeEvent {
        id: EventId::from("event-1"),
        run_id: RunId::from("run-1"),
        session_id: SessionId::from("session-1"),
        sequence: 1,
        timestamp: Utc.with_ymd_and_hms(2026, 4, 30, 0, 0, 0).unwrap(),
        event_type: RuntimeEventType::TextDelta,
        payload: EventPayload::TextDelta(TextDeltaPayload {
            text: "hello".to_owned(),
        }),
    };

    let golden: serde_json::Value =
        serde_json::from_str(include_str!("golden/text_delta_event.json")).unwrap();

    assert_eq!(serde_json::to_value(event).unwrap(), golden);
}

#[test]
fn terminal_event_detection_matches_protocol() {
    assert!(RuntimeEventType::Done.is_terminal());
    assert!(RuntimeEventType::Cancelled.is_terminal());
    assert!(RuntimeEventType::Interrupted.is_terminal());
    assert!(RuntimeEventType::Error.is_terminal());
    assert!(!RuntimeEventType::TextDelta.is_terminal());
}

#[test]
fn deserializes_text_delta_payload_without_falling_back_to_run_started() {
    let value = json!({
        "id": "event-1",
        "run_id": "run-1",
        "session_id": "session-1",
        "sequence": 1,
        "timestamp": "2026-04-30T00:00:00Z",
        "type": "text_delta",
        "payload": {
            "text": "hello"
        }
    });

    let event: RuntimeEvent = serde_json::from_value(value).unwrap();
    assert_eq!(event.event_type, RuntimeEventType::TextDelta);
    assert!(matches!(event.payload, EventPayload::TextDelta(_)));
    event.validate().unwrap();
}
