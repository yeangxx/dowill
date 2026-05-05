use chrono::{TimeZone, Utc};
use opend_protocol::{
    BudgetLimitExceeded, BudgetLimitExceededPayload, BudgetLimitMetric, ErrorCode, ErrorEnvelope,
    ErrorPayload, EventId, EventPayload, ExecutionMode, ExecutionTaskPlan, PermissionDecision,
    PermissionDecisionRecord, PermissionResolvedPayload, PermissionRuleScope, PlanCreatedPayload,
    RequestId, RunId, RuntimeEvent, RuntimeEventType, SessionId, TaskKind, TaskNode, TaskStatus,
    TextDeltaPayload, ToolCallCompletedPayload, ToolCallId, ToolCallInfo,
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
fn terminal_event_detection_matches_protocol() {
    assert!(RuntimeEventType::Done.is_terminal());
    assert!(RuntimeEventType::Cancelled.is_terminal());
    assert!(RuntimeEventType::Interrupted.is_terminal());
    assert!(RuntimeEventType::Error.is_terminal());
    assert!(!RuntimeEventType::TextDelta.is_terminal());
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
fn deserializes_legacy_run_started_without_profile() {
    let value = json!({
        "id": "event-legacy",
        "run_id": "run-1",
        "session_id": "session-1",
        "sequence": 1,
        "timestamp": "2026-04-30T00:00:00Z",
        "type": "run_started",
        "payload": {
            "input": "hello"
        }
    });

    let event: RuntimeEvent = serde_json::from_value(value).unwrap();
    assert_eq!(event.event_type, RuntimeEventType::RunStarted);
    assert!(matches!(event.payload, EventPayload::RunStarted(_)));
    event.validate().unwrap();
}

#[test]
fn planned_execution_event_payload_round_trips() {
    let event = RuntimeEvent {
        id: EventId::from("event-plan"),
        run_id: RunId::from("run-1"),
        session_id: SessionId::from("session-1"),
        sequence: 3,
        timestamp: Utc.with_ymd_and_hms(2026, 4, 30, 0, 0, 2).unwrap(),
        event_type: RuntimeEventType::PlanCreated,
        payload: EventPayload::PlanCreated(PlanCreatedPayload {
            plan: ExecutionTaskPlan {
                run_id: RunId::from("run-1"),
                goal: "inspect".to_owned(),
                done_criteria: vec!["done".to_owned()],
                tasks: vec![TaskNode {
                    task_id: "task-1".into(),
                    parent_task_id: None,
                    kind: TaskKind::FileAnalysis,
                    goal: "inspect a.rs".to_owned(),
                    done_criteria: vec!["done".to_owned()],
                    input_scope: Default::default(),
                    dependencies: Vec::new(),
                    assigned_capability: "model_analysis".to_owned(),
                    budget: Default::default(),
                    status: TaskStatus::Pending,
                    result: None,
                    error: None,
                }],
                dependencies: Vec::new(),
                execution_mode: ExecutionMode::Parallel,
                created_at: Utc.with_ymd_and_hms(2026, 4, 30, 0, 0, 2).unwrap(),
            },
        }),
    };

    let value = serde_json::to_value(&event).unwrap();
    assert_eq!(value["type"], "plan_created");
    let decoded: RuntimeEvent = serde_json::from_value(value).unwrap();
    assert_eq!(decoded.event_type, RuntimeEventType::PlanCreated);
    decoded.validate().unwrap();
}

#[test]
fn phase_three_budget_event_payload_round_trips() {
    let event = RuntimeEvent {
        id: EventId::from("event-budget"),
        run_id: RunId::from("run-1"),
        session_id: SessionId::from("session-1"),
        sequence: 4,
        timestamp: Utc.with_ymd_and_hms(2026, 4, 30, 0, 0, 3).unwrap(),
        event_type: RuntimeEventType::BudgetLimitExceeded,
        payload: EventPayload::BudgetLimitExceeded(BudgetLimitExceededPayload {
            limit: BudgetLimitExceeded {
                run_id: RunId::from("run-1"),
                metric: BudgetLimitMetric::ModelCalls,
                limit: 1,
                observed: 2,
                message: "model call budget exceeded".to_owned(),
            },
        }),
    };

    let value = serde_json::to_value(&event).unwrap();
    assert_eq!(value["type"], "budget_limit_exceeded");
    let decoded: RuntimeEvent = serde_json::from_value(value).unwrap();
    assert_eq!(decoded.event_type, RuntimeEventType::BudgetLimitExceeded);
    decoded.validate().unwrap();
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
