use chrono::{TimeZone, Utc};
use opend_protocol::{
    AgentStatusPayload, AgentStatusPhase, AgentStatusSource, ErrorCode, ErrorEnvelope,
    ErrorPayload, EventId, EventPayload, PermissionDecision, PermissionDecisionRecord,
    PermissionResolvedPayload, PermissionRuleScope, RequestId, RunActivityKind, RunActivityPayload,
    RunActivityStatus, RunActivityVisibility, RunDiagnostics, RunId, RuntimeEvent,
    RuntimeEventType, SessionId, TextDeltaPayload, ToolCallCompletedPayload, ToolCallId,
    ToolCallInfo,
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
fn serializes_permission_resolved_event_with_audit_record() {
    let event = RuntimeEvent {
        id: EventId::from("event-2"),
        run_id: RunId::from("run-1"),
        session_id: SessionId::from("session-1"),
        sequence: 2,
        timestamp: Utc.with_ymd_and_hms(2026, 4, 30, 0, 0, 1).unwrap(),
        event_type: RuntimeEventType::PermissionResolved,
        payload: EventPayload::PermissionResolved(PermissionResolvedPayload {
            request_id: RequestId::from("request-1"),
            decision: PermissionDecision::Allow,
            record: Some(PermissionDecisionRecord {
                request_id: RequestId::from("request-1"),
                session_id: Some("session-1".to_owned()),
                run_id: Some("run-1".to_owned()),
                decision: PermissionDecision::Allow,
                scope: PermissionRuleScope::Session,
                matched_rule: Some("allow-read".to_owned()),
                reason: Some("matched permission rule allow-read".to_owned()),
                timestamp: Utc.with_ymd_and_hms(2026, 4, 30, 0, 0, 1).unwrap(),
                redacted_request: json!({
                    "id": "request-1",
                    "mode": "ask",
                    "risk": "read",
                    "dangerous": false,
                    "context": {
                        "tool_name": "read_file",
                        "api_key": "[REDACTED]"
                    },
                    "action": {
                        "kind": "read",
                        "target": "README.md"
                    }
                }),
            }),
        }),
    };

    let golden: serde_json::Value =
        serde_json::from_str(include_str!("golden/permission_resolved_event.json")).unwrap();

    assert_eq!(serde_json::to_value(event).unwrap(), golden);
}

#[test]
fn serializes_run_activity_event() {
    let event = RuntimeEvent {
        id: EventId::from("event-3"),
        run_id: RunId::from("run-1"),
        session_id: SessionId::from("session-1"),
        sequence: 3,
        timestamp: Utc.with_ymd_and_hms(2026, 4, 30, 0, 0, 2).unwrap(),
        event_type: RuntimeEventType::RunActivity,
        payload: EventPayload::RunActivity(RunActivityPayload {
            activity_id: "tool-call-1".to_owned(),
            kind: RunActivityKind::FileRead,
            status: RunActivityStatus::Running,
            title: "Reading file".to_owned(),
            detail: Some("Inspecting source file".to_owned()),
            target: Some("src/main.rs".to_owned()),
            visibility: RunActivityVisibility::User,
            evidence_event_ids: vec![EventId::from("event-2")],
            tool_call_id: Some(ToolCallId::from("call-1")),
            permission_request_id: None,
            duration_ms: Some(42),
            diagnostics: None,
        }),
    };

    let golden: serde_json::Value =
        serde_json::from_str(include_str!("golden/run_activity_event.json")).unwrap();

    assert_eq!(serde_json::to_value(event).unwrap(), golden);
}

#[test]
fn terminal_event_detection_matches_protocol() {
    assert!(RuntimeEventType::Done.is_terminal());
    assert!(RuntimeEventType::Cancelled.is_terminal());
    assert!(RuntimeEventType::Interrupted.is_terminal());
    assert!(RuntimeEventType::Error.is_terminal());
    assert!(!RuntimeEventType::TextDelta.is_terminal());
    assert!(!RuntimeEventType::RunActivity.is_terminal());
}

#[test]
fn serializes_error_envelope_with_stable_code() {
    let payload = ErrorPayload {
        error: "permission denied for tool call run_command".to_owned(),
        envelope: Some(ErrorEnvelope::new(
            ErrorCode::PermissionDenied,
            "permission denied for tool call run_command",
        )),
    };

    assert_eq!(
        serde_json::to_value(payload).unwrap(),
        json!({
            "error": "permission denied for tool call run_command",
            "envelope": {
                "code": "permission_denied",
                "message": "permission denied for tool call run_command"
            }
        })
    );
}

#[test]
fn serializes_agent_status_with_lifecycle_metadata() {
    let payload = AgentStatusPayload {
        phase: AgentStatusPhase::Queued,
        summary: "请求已进入执行队列".to_owned(),
        recoverable: false,
        source: AgentStatusSource::Runtime,
        stage: Some("queued".to_owned()),
        run_id: Some(RunId::from("run-1")),
        session_id: Some(SessionId::from("session-1")),
        elapsed_ms: Some(12),
        details: None,
    };

    assert_eq!(
        serde_json::to_value(payload).unwrap(),
        json!({
            "phase": "queued",
            "summary": "请求已进入执行队列",
            "recoverable": false,
            "source": "runtime",
            "stage": "queued",
            "run_id": "run-1",
            "session_id": "session-1",
            "elapsed_ms": 12
        })
    );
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

#[test]
fn deserializes_run_activity_without_diagnostics() {
    let payload: RunActivityPayload = serde_json::from_value(json!({
        "activity_id": "activity-1",
        "kind": "checkpoint",
        "status": "running",
        "title": "Code StepRunner",
        "visibility": "summary"
    }))
    .unwrap();

    assert!(payload.diagnostics.is_none());
}

#[test]
fn serializes_run_activity_with_diagnostics() {
    let payload = RunActivityPayload {
        activity_id: "activity-1".to_owned(),
        kind: RunActivityKind::Checkpoint,
        status: RunActivityStatus::Blocked,
        title: "Code StepRunner".to_owned(),
        detail: Some("stage contract violation".to_owned()),
        target: Some("verify".to_owned()),
        visibility: RunActivityVisibility::Summary,
        evidence_event_ids: Vec::new(),
        tool_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: Some(RunDiagnostics {
            stage: Some("verify".to_owned()),
            status: Some("blocked".to_owned()),
            final_outcome: Some("Blocker".to_owned()),
            recoverable: Some(false),
            completed_steps: Some(3),
            evidence_count: Some(4),
            file_change_count: Some(1),
            test_result_count: Some(1),
            blocker_count: Some(1),
            continuations_left: Some(0),
            reasons: vec!["stage_contract_violation".to_owned()],
        }),
    };

    assert_eq!(
        serde_json::to_value(payload).unwrap()["diagnostics"],
        json!({
            "stage": "verify",
            "status": "blocked",
            "final_outcome": "Blocker",
            "recoverable": false,
            "completed_steps": 3,
            "evidence_count": 4,
            "file_change_count": 1,
            "test_result_count": 1,
            "blocker_count": 1,
            "continuations_left": 0,
            "reasons": ["stage_contract_violation"]
        })
    );
}

#[test]
fn deserializes_permission_resolved_payload_without_audit_record() {
    let value = json!({
        "request_id": "request-1",
        "decision": "allow"
    });

    let payload: PermissionResolvedPayload = serde_json::from_value(value).unwrap();
    assert_eq!(payload.request_id, RequestId::from("request-1"));
    assert_eq!(payload.decision, PermissionDecision::Allow);
    assert!(payload.record.is_none());
}

#[test]
fn deserializes_tool_call_completed_payload_without_start_ambiguity() {
    let value = json!({
        "id": "event-1",
        "run_id": "run-1",
        "session_id": "session-1",
        "sequence": 1,
        "timestamp": "2026-04-30T00:00:00Z",
        "type": "tool_call_completed",
        "payload": {
            "tool_call_info": {
                "id": "call-1",
                "name": "read_file",
                "arguments": "{\"path\":\"README.md\"}"
            }
        }
    });

    let event: RuntimeEvent = serde_json::from_value(value).unwrap();
    assert_eq!(event.event_type, RuntimeEventType::ToolCallCompleted);
    assert!(matches!(
        event.payload,
        EventPayload::ToolCallCompleted(ToolCallCompletedPayload {
            tool_call_info: ToolCallInfo { ref id, .. },
        }) if *id == ToolCallId::from("call-1")
    ));
    event.validate().unwrap();
}
