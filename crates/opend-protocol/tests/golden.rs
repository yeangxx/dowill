#![recursion_limit = "256"]

use chrono::{TimeZone, Utc};
use opend_protocol::{
    AcceptanceCriterion, AcceptanceVerification, AgentStatusPayload, AgentStatusPhase,
    AgentStatusSource, ChangeId, CommandOutput, DonePayload, EngineActionDefinition,
    EngineArtifact, EngineCall, EngineCallFinishedPayload, EngineCallStartedPayload, EngineEffect,
    EngineResult, ErrorCode, ErrorEnvelope, ErrorPayload, EventId, EventPayload, EvidencePacket,
    EvidenceRef, FileChange, FinalResultContract, PermissionDecision, PermissionDecisionRecord,
    PermissionLevel, PermissionResolvedPayload, PermissionRuleScope, PlanId, RequestId,
    RunActivityKind, RunActivityPayload, RunActivityStatus, RunActivityVisibility,
    RunBudgetSummary, RunDecisionTrace, RunDiagnostics, RunId, RunMode, RuntimeEvent,
    RuntimeEventType, SessionId, TaskPlan, TaskPlanClarification, TaskPlanClarificationOption,
    TaskPlanLifecycleStatus, TaskPlanStatus, TaskPlanStep, TaskRun, TaskRunSource, TaskRunStatus,
    TextDeltaPayload, ToolCallId, VerificationResult, WorkerArtifactHandoff, WorkerGraph,
    WorkerGraphStatus, WorkerRun, WorkerRunStatus, RUNTIME_EVENT_PROTOCOL_VERSION,
};
use serde_json::json;

#[test]
fn serializes_text_delta_event_envelope() {
    let event = RuntimeEvent {
        protocol_version: RUNTIME_EVENT_PROTOCOL_VERSION,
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
        protocol_version: RUNTIME_EVENT_PROTOCOL_VERSION,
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
        protocol_version: RUNTIME_EVENT_PROTOCOL_VERSION,
        id: EventId::from("event-3"),
        run_id: RunId::from("run-1"),
        session_id: SessionId::from("session-1"),
        sequence: 3,
        timestamp: Utc.with_ymd_and_hms(2026, 4, 30, 0, 0, 2).unwrap(),
        event_type: RuntimeEventType::RunActivity,
        payload: EventPayload::RunActivity(RunActivityPayload {
            activity_id: "engine-call-1".to_owned(),
            kind: RunActivityKind::FileRead,
            status: RunActivityStatus::Running,
            title: "Reading file".to_owned(),
            detail: Some("Inspecting source file".to_owned()),
            target: Some("src/main.rs".to_owned()),
            visibility: RunActivityVisibility::User,
            evidence_event_ids: vec![EventId::from("event-2")],
            engine_call_id: Some(ToolCallId::from("call-1")),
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
fn serializes_run_activity_decision_trace_diagnostics() {
    let payload = RunActivityPayload {
        activity_id: "decision-run-1".to_owned(),
        kind: RunActivityKind::Thinking,
        status: RunActivityStatus::Succeeded,
        title: "Decision profile ready".to_owned(),
        detail: Some("modify_workspace -> modify_workspace".to_owned()),
        target: Some("Code".to_owned()),
        visibility: RunActivityVisibility::Summary,
        evidence_event_ids: Vec::new(),
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: Some(RunDiagnostics {
            stage: Some("runtime_intent_contract".to_owned()),
            status: Some("succeeded".to_owned()),
            decision_trace: Some(Box::new(RunDecisionTrace {
                work_kind: "modify_workspace".to_owned(),
                primary_goal: "modify".to_owned(),
                target_kind: "code".to_owned(),
                artifact_kind: None,
                action_required: true,
                depends_on_prior_context: false,
                external_research_required: false,
                capability_gap: false,
                skill_draft_required: false,
                tool_draft_required: false,
                next_action: "modify_workspace".to_owned(),
                required_capability_tags: vec![
                    "project.read".to_owned(),
                    "project.write".to_owned(),
                ],
                forbidden_capability_tags: Vec::new(),
                risk: vec!["read".to_owned(), "write".to_owned()],
                missing_information: Vec::new(),
                clarification_required: false,
                clarification_kind: None,
                clarification_reason: None,
                planning_required: false,
                planning_visibility: None,
                complexity: None,
                risk_level: None,
                discovery_first: false,
                assumptions: Vec::new(),
                discovery_targets: Vec::new(),
                configuration_required_before_execution: false,
                configuration_interaction: None,
                configuration_item_count: 0,
                configuration_items: Vec::new(),
                requirement_input_packet_schema_version: None,
                requirement_input_packet_size: None,
                truncated_fields: Vec::new(),
                data_trust_summary: Vec::new(),
                confidence: 82,
                evidence: vec!["goal.modify.mutation_request".to_owned()],
                exposed_tool_count: 2,
                hidden_tool_count: 1,
                hidden_tool_reasons: vec![
                    "tool_factory_install:dynamic_tool_not_eligible".to_owned()
                ],
                model_used: true,
                model_fallback_reason: Some(
                    "policy lowered unsafe extend classification".to_owned(),
                ),
                execution_graph_triggered: false,
                execution_graph_reasons: Vec::new(),
                code_step_triggered: true,
                code_step_reasons: vec!["code_target".to_owned()],
                completion_gate: "needs_tool_evidence".to_owned(),
                allowed_final_modes: vec![
                    "tool_backed_completion".to_owned(),
                    "explicit_blocker".to_owned(),
                ],
                required_evidence_kinds: vec![
                    "project_mutation".to_owned(),
                    "verification_result".to_owned(),
                ],
                reasons: vec!["intent_contract:goal:Modify".to_owned()],
            })),
            ..RunDiagnostics::default()
        }),
    };

    assert_eq!(
        serde_json::to_value(payload).unwrap(),
        json!({
            "activity_id": "decision-run-1",
            "kind": "thinking",
            "status": "succeeded",
            "title": "Decision profile ready",
            "detail": "modify_workspace -> modify_workspace",
            "target": "Code",
            "visibility": "summary",
            "diagnostics": {
                "stage": "runtime_intent_contract",
                "status": "succeeded",
                "decision_trace": {
                    "work_kind": "modify_workspace",
                    "primary_goal": "modify",
                    "target_kind": "code",
                    "action_required": true,
                    "depends_on_prior_context": false,
                    "external_research_required": false,
                    "capability_gap": false,
                    "skill_draft_required": false,
                    "tool_draft_required": false,
                    "next_action": "modify_workspace",
                    "required_capability_tags": ["project.read", "project.write"],
                    "risk": ["read", "write"],
                    "clarification_required": false,
                    "planning_required": false,
                    "discovery_first": false,
                    "configuration_required_before_execution": false,
                    "configuration_item_count": 0,
                    "confidence": 82,
                    "evidence": ["goal.modify.mutation_request"],
                    "exposed_tool_count": 2,
                    "hidden_tool_count": 1,
                    "hidden_tool_reasons": ["tool_factory_install:dynamic_tool_not_eligible"],
                    "model_used": true,
                    "model_fallback_reason": "policy lowered unsafe extend classification",
                    "execution_graph_triggered": false,
                    "code_step_triggered": true,
                    "code_step_reasons": ["code_target"],
                    "completion_gate": "needs_tool_evidence",
                    "allowed_final_modes": ["tool_backed_completion", "explicit_blocker"],
                    "required_evidence_kinds": ["project_mutation", "verification_result"],
                    "reasons": ["intent_contract:goal:Modify"]
                }
            }
        })
    );
}

#[test]
fn serializes_engine_action_definition_with_v2_contract() {
    let definition = EngineActionDefinition::new(
        "read_file",
        "Read a UTF-8 file",
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string" }
            },
            "required": ["path"]
        }),
        PermissionLevel::Read,
    )
    .with_capability_tags(["project.read"]);

    assert_eq!(
        serde_json::to_value(definition).unwrap(),
        json!({
            "name": "read_file",
            "description": "Read a UTF-8 file",
            "input_schema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" }
                },
                "required": ["path"]
            },
            "output_schema": { "type": "object" },
            "permission_level": "read",
            "visibility": "user",
            "side_effects": ["read"],
            "capability_tags": ["project.read"],
            "engine_id": null
        })
    );
}

#[test]
fn deserializes_legacy_engine_action_definition_with_v2_defaults() {
    let definition: EngineActionDefinition = serde_json::from_value(json!({
        "name": "run_command",
        "description": "Run a command",
        "input_schema": { "type": "object" },
        "permission_level": "execute"
    }))
    .unwrap();

    assert_eq!(definition.output_schema, json!({ "type": "object" }));
    assert_eq!(
        definition.visibility,
        opend_protocol::EngineActionVisibility::User
    );
    assert_eq!(
        definition.side_effects,
        vec![opend_protocol::EngineActionSideEffect::Execute]
    );
    assert!(definition.capability_tags.is_empty());
    assert_eq!(definition.engine_id, None);
}

#[test]
fn serializes_engine_call_started_event() {
    let event = RuntimeEvent {
        protocol_version: RUNTIME_EVENT_PROTOCOL_VERSION,
        id: EventId::from("event-4"),
        run_id: RunId::from("run-1"),
        session_id: SessionId::from("session-1"),
        sequence: 4,
        timestamp: Utc.with_ymd_and_hms(2026, 4, 30, 0, 0, 3).unwrap(),
        event_type: RuntimeEventType::EngineCallStarted,
        payload: EventPayload::EngineCallStarted(EngineCallStartedPayload {
            engine_call: EngineCall {
                id: ToolCallId::from("call-1"),
                name: "read_file".to_owned(),
                arguments: json!({ "path": "README.md" }),
            },
        }),
    };

    assert_eq!(
        serde_json::to_value(event).unwrap(),
        json!({
            "protocol_version": 3,
            "id": "event-4",
            "run_id": "run-1",
            "session_id": "session-1",
            "sequence": 4,
            "timestamp": "2026-04-30T00:00:03Z",
            "type": "engine_call_started",
            "payload": {
                "engine_call": {
                    "id": "call-1",
                    "name": "read_file",
                    "arguments": { "path": "README.md" }
                }
            }
        })
    );
}

#[test]
fn serializes_engine_call_finished_with_artifacts_and_effects() {
    let change = FileChange {
        id: ChangeId::from("change-1"),
        path: "src/main.rs".to_owned(),
        before_hash: Some("old".to_owned()),
        after_hash: Some("new".to_owned()),
        diff: Some("@@ -1 +1 @@\n-old\n+new".to_owned()),
        diff_ref: None,
        diff_truncated: false,
    };
    let result = EngineResult::ok("Applied src/main.rs")
        .with_command(CommandOutput {
            stdout: "ok\n".to_owned(),
            stderr: String::new(),
            stdout_ref: None,
            stderr_ref: None,
            exit_code: Some(0),
            timed_out: false,
            truncated: false,
        })
        .with_file_change(change.clone())
        .with_effect(EngineEffect::ExecuteCommand {
            command: String::new(),
            exit_code: Some(0),
            timed_out: false,
        })
        .with_data(json!({ "path": "src/main.rs", "after_hash": "new" }));

    let payload = EngineCallFinishedPayload {
        engine_call_id: ToolCallId::from("call-1"),
        result,
    };

    assert_eq!(
        serde_json::to_value(payload).unwrap(),
        json!({
            "engine_call_id": "call-1",
            "result": {
                "protocol_version": 3,
                "status": "ok",
                "summary": "Applied src/main.rs",
                "data": { "path": "src/main.rs", "after_hash": "new" },
                "artifacts": [
                    {
                        "kind": "text",
                        "text": "Applied src/main.rs",
                        "label": "summary"
                    },
                    {
                        "kind": "command",
                        "output": {
                            "stdout": "ok\n",
                            "stderr": "",
                            "exit_code": 0,
                            "timed_out": false,
                            "truncated": false
                        }
                    },
                    {
                        "kind": "file_change",
                        "change": {
                            "id": "change-1",
                            "path": "src/main.rs",
                            "before_hash": "old",
                            "after_hash": "new",
                            "diff": "@@ -1 +1 @@\n-old\n+new"
                        }
                    }
                ],
                "effects": [
                    {
                        "kind": "write_file",
                        "change": {
                            "id": "change-1",
                            "path": "src/main.rs",
                            "before_hash": "old",
                            "after_hash": "new",
                            "diff": "@@ -1 +1 @@\n-old\n+new"
                        }
                    },
                    {
                        "kind": "execute_command",
                        "command": "",
                        "exit_code": 0,
                        "timed_out": false
                    }
                ]
            }
        })
    );
}

#[test]
fn serializes_engine_result_error_blocked_cancelled_and_web_evidence() {
    let error = EngineResult::fail("search failed")
        .with_diagnostics(json!({ "timeout": true }))
        .with_artifact(EngineArtifact::WebSource {
            source_id: "source-1".to_owned(),
            url: "https://example.test".to_owned(),
            title: Some("Example".to_owned()),
            untrusted: true,
        })
        .with_effect(EngineEffect::Network {
            url: "https://example.test".to_owned(),
        });

    assert_eq!(
        serde_json::to_value(error).unwrap(),
        json!({
            "protocol_version": 3,
            "status": "error",
            "summary": "search failed",
            "artifacts": [
                {
                    "kind": "web_source",
                    "source_id": "source-1",
                    "url": "https://example.test",
                    "title": "Example",
                    "untrusted": true
                }
            ],
            "effects": [
                {
                    "kind": "network",
                    "url": "https://example.test"
                }
            ],
            "diagnostics": { "timeout": true },
            "error": {
                "message": "search failed"
            }
        })
    );

    assert_eq!(
        serde_json::to_value(EngineResult::blocked("approval required")).unwrap()["status"],
        "blocked"
    );
    assert_eq!(
        serde_json::to_value(EngineResult::cancelled("cancelled by user")).unwrap()["status"],
        "cancelled"
    );
}

#[test]
fn serializes_task_plan_run_control_fields() {
    let plan = TaskPlan {
        id: PlanId::from("plan-1"),
        run_id: Some(RunId::from("run-1")),
        mode: RunMode::Plan,
        status: TaskPlanLifecycleStatus::AwaitingApproval,
        goal: "update README".to_owned(),
        summary: Some("Plan before workspace mutation.".to_owned()),
        steps: {
            let mut step = TaskPlanStep::new(1, "Inspect README", TaskPlanStatus::Pending);
            step.allowed_capability_tags = vec!["project.read".to_owned()];
            step.forbidden_capability_tags = vec!["project.write".to_owned()];
            vec![step]
        },
        approval_required: true,
        parent_revision: Some(1),
        revision_reason: Some("user_clarification".to_owned()),
        requires_reapproval: true,
        replans: Vec::new(),
        approved_at: None,
        approved_by_user: false,
        approvals: Vec::new(),
        revision: 2,
        clarification: Some(TaskPlanClarification {
            id: opend_protocol::ClarificationId::from("clarification-1"),
            kind: opend_protocol::TaskPlanClarificationKind::Clarification,
            submit_mode: opend_protocol::TaskPlanClarificationSubmitMode::AllRequired,
            question: "Which README should be updated?".to_owned(),
            options: vec![TaskPlanClarificationOption {
                label: "Root README".to_owned(),
                response_text: "Update the root README.md.".to_owned(),
            }],
            allow_free_text: true,
            items: Vec::new(),
        }),
        updated_at: Utc.with_ymd_and_hms(2026, 5, 16, 0, 0, 0).unwrap(),
    };

    assert_eq!(
        serde_json::to_value(plan).unwrap(),
        json!({
            "id": "plan-1",
            "run_id": "run-1",
            "mode": "plan",
            "status": "awaiting_approval",
            "goal": "update README",
            "summary": "Plan before workspace mutation.",
            "steps": [
                {
                    "id": 1,
                    "step_id": "step-1",
                    "title": "Inspect README",
                    "status": "pending",
                    "kind": "other",
                    "risk": "unknown",
                    "allowed_capability_tags": ["project.read"],
                    "forbidden_capability_tags": ["project.write"],
                    "checkpoint_policy": "inherit"
                }
            ],
            "approval_required": true,
            "parent_revision": 1,
            "revision_reason": "user_clarification",
            "requires_reapproval": true,
            "approved_by_user": false,
            "revision": 2,
            "clarification": {
                "id": "clarification-1",
                "kind": "clarification",
                "submit_mode": "all_required",
                "question": "Which README should be updated?",
                "options": [
                    {
                        "label": "Root README",
                        "response_text": "Update the root README.md."
                    }
                ],
                "allow_free_text": true
            },
            "updated_at": "2026-05-16T00:00:00Z"
        })
    );
}

#[test]
fn serializes_acceptance_evidence_and_final_result_contracts() {
    let criterion = AcceptanceCriterion {
        id: "criterion-1".to_owned(),
        description: "Focused tests pass".to_owned(),
        required: true,
        evidence_kinds: vec!["test_result".to_owned()],
        verification: AcceptanceVerification::Test,
    };

    assert_eq!(
        serde_json::to_value(&criterion).unwrap(),
        json!({
            "id": "criterion-1",
            "description": "Focused tests pass",
            "required": true,
            "evidence_kinds": ["test_result"],
            "verification": "test"
        })
    );

    let legacy: AcceptanceCriterion = serde_json::from_value(json!({
        "id": "criterion-legacy",
        "description": "Legacy criterion"
    }))
    .unwrap();
    assert!(legacy.required);
    assert_eq!(legacy.verification, AcceptanceVerification::Manual);
    assert!(legacy.evidence_kinds.is_empty());

    let packet = EvidencePacket {
        id: "evidence-1".to_owned(),
        run_id: RunId::from("run-1"),
        plan_id: Some(PlanId::from("plan-1")),
        step_id: Some("step-1".to_owned()),
        engine_id: Some("file".to_owned()),
        action_name: "read_file".to_owned(),
        status: "ok".to_owned(),
        summary: "Read README.md".to_owned(),
        refs: vec![EvidenceRef {
            event_id: Some(EventId::from("event-1")),
            engine_call_id: Some(ToolCallId::from("call-1")),
            artifact_uri: Some("artifact://session/readme".to_owned()),
            kind: "read_path".to_owned(),
            status: "ok".to_owned(),
        }],
        diagnostics: json!({ "duration_ms": 42 }),
        confidence: Some(0.9),
    };

    let verification = VerificationResult {
        status: "passed".to_owned(),
        satisfied_criteria: vec!["criterion-1".to_owned()],
        unmet_criteria: Vec::new(),
        evidence_packet_ids: vec!["evidence-1".to_owned()],
        diagnostics: json!({ "verified_by": "focused_test" }),
    };

    let final_result = FinalResultContract {
        run_id: RunId::from("run-1"),
        plan_id: Some(PlanId::from("plan-1")),
        status: "succeeded".to_owned(),
        summary: "Updated README and verified focused tests.".to_owned(),
        evidence_packet_ids: vec!["evidence-1".to_owned()],
        acceptance_criteria: vec![criterion],
        verification: Some(verification),
        diagnostics: json!({ "artifact_count": 1 }),
    };

    assert_eq!(
        serde_json::to_value(packet).unwrap(),
        json!({
            "id": "evidence-1",
            "run_id": "run-1",
            "plan_id": "plan-1",
            "step_id": "step-1",
            "engine_id": "file",
            "action_name": "read_file",
            "status": "ok",
            "summary": "Read README.md",
            "refs": [
                {
                    "event_id": "event-1",
                    "engine_call_id": "call-1",
                    "artifact_uri": "artifact://session/readme",
                    "kind": "read_path",
                    "status": "ok"
                }
            ],
            "diagnostics": { "duration_ms": 42 },
            "confidence": 0.9
        })
    );

    assert_eq!(
        serde_json::to_value(final_result).unwrap(),
        json!({
            "run_id": "run-1",
            "plan_id": "plan-1",
            "status": "succeeded",
            "summary": "Updated README and verified focused tests.",
            "evidence_packet_ids": ["evidence-1"],
            "acceptance_criteria": [
                {
                    "id": "criterion-1",
                    "description": "Focused tests pass",
                    "required": true,
                    "evidence_kinds": ["test_result"],
                    "verification": "test"
                }
            ],
            "verification": {
                "status": "passed",
                "satisfied_criteria": ["criterion-1"],
                "evidence_packet_ids": ["evidence-1"],
                "diagnostics": { "verified_by": "focused_test" }
            },
            "diagnostics": { "artifact_count": 1 }
        })
    );
}

#[test]
fn done_payload_final_result_is_optional_and_serializes_when_present() {
    let legacy: DonePayload = serde_json::from_value(json!({
        "finish_reason": "stop"
    }))
    .unwrap();

    assert_eq!(legacy.finish_reason.as_deref(), Some("stop"));
    assert!(legacy.final_result.is_none());

    let payload = DonePayload {
        message: None,
        usage: None,
        finish_reason: Some("stop".to_owned()),
        final_result: Some(FinalResultContract {
            run_id: RunId::from("run-1"),
            plan_id: None,
            status: "succeeded".to_owned(),
            summary: "Completed with traceable evidence.".to_owned(),
            evidence_packet_ids: vec!["evidence-1".to_owned()],
            acceptance_criteria: Vec::new(),
            verification: None,
            diagnostics: json!(null),
        }),
    };

    assert_eq!(
        serde_json::to_value(payload).unwrap(),
        json!({
            "finish_reason": "stop",
            "final_result": {
                "run_id": "run-1",
                "status": "succeeded",
                "summary": "Completed with traceable evidence.",
                "evidence_packet_ids": ["evidence-1"]
            }
        })
    );
}

#[test]
fn task_plan_deserializes_legacy_shape_with_defaults() {
    let plan: TaskPlan = serde_json::from_value(json!({
        "goal": "legacy plan",
        "steps": [],
        "updated_at": "2026-05-16T00:00:00Z"
    }))
    .unwrap();

    assert_eq!(plan.mode, RunMode::Auto);
    assert_eq!(plan.status, TaskPlanLifecycleStatus::Draft);
    assert_eq!(plan.summary, None);
    assert!(!plan.approval_required);
    assert_eq!(plan.parent_revision, None);
    assert_eq!(plan.revision_reason, None);
    assert!(!plan.requires_reapproval);
    assert!(plan.replans.is_empty());
    assert_eq!(plan.approved_at, None);
    assert!(!plan.approved_by_user);
    assert!(plan.approvals.is_empty());
    assert_eq!(plan.revision, 0);
    assert_eq!(plan.clarification, None);
}

#[test]
fn terminal_event_detection_matches_protocol() {
    assert!(RuntimeEventType::TaskRunCompleted.is_terminal());
    assert!(RuntimeEventType::TaskRunFailed.is_terminal());
    assert!(RuntimeEventType::TaskRunCancelled.is_terminal());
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
        error: "permission denied for engine call run_command".to_owned(),
        envelope: Some(ErrorEnvelope::new(
            ErrorCode::PermissionDenied,
            "permission denied for engine call run_command",
        )),
    };

    assert_eq!(
        serde_json::to_value(payload).unwrap(),
        json!({
            "error": "permission denied for engine call run_command",
            "envelope": {
                "code": "permission_denied",
                "message": "permission denied for engine call run_command"
            }
        })
    );
}

#[test]
fn serializes_agent_status_with_lifecycle_metadata() {
    let payload = AgentStatusPayload {
        phase: AgentStatusPhase::Queued,
        summary: "queued for model submission".to_owned(),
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
            "summary": "queued for model submission",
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
fn deserializes_error_event_as_error_payload() {
    let value = json!({
        "id": "event-1",
        "run_id": "run-1",
        "session_id": "session-1",
        "sequence": 1,
        "timestamp": "2026-04-30T00:00:00Z",
        "type": "error",
        "payload": {
            "error": "model error: tool call arguments are not valid JSON",
            "envelope": {
                "code": "model",
                "message": "model error: tool call arguments are not valid JSON"
            }
        }
    });

    let event: RuntimeEvent = serde_json::from_value(value).unwrap();
    assert_eq!(event.event_type, RuntimeEventType::Error);
    assert!(matches!(event.payload, EventPayload::Error(_)));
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
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: Some(RunDiagnostics {
            stage: Some("verify".to_owned()),
            status: Some("blocked".to_owned()),
            plan_id: Some(PlanId::from("plan-1")),
            step_id: Some("step-1".to_owned()),
            final_outcome: Some("Blocker".to_owned()),
            recoverable: Some(false),
            completed_steps: Some(3),
            evidence_count: Some(4),
            file_change_count: Some(1),
            test_result_count: Some(1),
            blocker_count: Some(1),
            continuations_left: Some(0),
            failure_kind: Some("circuit_breaker".to_owned()),
            remaining_budget: Some(RunBudgetSummary {
                tool_calls_remaining: Some(2),
                continuations_remaining: Some(0),
                ..RunBudgetSummary::default()
            }),
            no_event_ms: Some(120_000),
            cancel_latency_ms: Some(11_000),
            circuit_breaker: Some("no_progress".to_owned()),
            recovery_action: Some("review_plan".to_owned()),
            decision_trace: None,
            evidence_refs: vec!["event-2".to_owned()],
            reasons: vec!["stage_contract_violation".to_owned()],
        }),
    };

    assert_eq!(
        serde_json::to_value(payload).unwrap()["diagnostics"],
        json!({
            "stage": "verify",
            "status": "blocked",
            "plan_id": "plan-1",
            "step_id": "step-1",
            "final_outcome": "Blocker",
            "recoverable": false,
            "completed_steps": 3,
            "evidence_count": 4,
            "file_change_count": 1,
            "test_result_count": 1,
            "blocker_count": 1,
            "continuations_left": 0,
            "failure_kind": "circuit_breaker",
            "remaining_budget": {
                "tool_calls_remaining": 2,
                "continuations_remaining": 0
            },
            "no_event_ms": 120000,
            "cancel_latency_ms": 11000,
            "circuit_breaker": "no_progress",
            "recovery_action": "review_plan",
            "evidence_refs": ["event-2"],
            "reasons": ["stage_contract_violation"]
        })
    );
}

#[test]
fn task_run_reliability_fields_are_compatible_and_stable() {
    let legacy: TaskRun = serde_json::from_value(json!({
        "id": "run-1",
        "session_id": "session-1",
        "mode": "auto",
        "status": "executing",
        "created_at": "2026-05-16T00:00:00Z",
        "updated_at": "2026-05-16T00:00:01Z"
    }))
    .unwrap();

    assert_eq!(legacy.id, RunId::from("run-1"));
    assert_eq!(legacy.source, TaskRunSource::Runtime);
    assert!(legacy.last_event_at.is_none());
    assert!(legacy.budget_summary.is_none());
    assert!(legacy.worker_graph.is_none());
    assert!(legacy.cancel_latency_ms.is_none());

    let worker_handoff = WorkerArtifactHandoff {
        artifact_uri: "opend-artifact://session/session-1/worker-summary".to_owned(),
        kind: "analysis".to_owned(),
        from_worker_run_id: Some(RunId::from("worker-run-1")),
        to_worker_run_id: None,
        status: "ready".to_owned(),
    };
    let run = TaskRun {
        id: RunId::from("run-2"),
        session_id: SessionId::from("session-1"),
        mode: RunMode::Plan,
        status: TaskRunStatus::Cancelled,
        source: TaskRunSource::Runtime,
        active_plan_id: Some(PlanId::from("plan-1")),
        approvals: Vec::new(),
        created_at: Utc.with_ymd_and_hms(2026, 5, 16, 0, 0, 0).unwrap(),
        updated_at: Utc.with_ymd_and_hms(2026, 5, 16, 0, 0, 2).unwrap(),
        last_event_at: Some(Utc.with_ymd_and_hms(2026, 5, 16, 0, 0, 2).unwrap()),
        deadline_at: Some(Utc.with_ymd_and_hms(2026, 5, 16, 0, 5, 0).unwrap()),
        budget_summary: Some(RunBudgetSummary {
            max_runtime_ms: Some(300_000),
            elapsed_ms: Some(2_000),
            tool_calls_used: Some(4),
            tool_calls_remaining: Some(6),
            ..RunBudgetSummary::default()
        }),
        worker_graph: Some(WorkerGraph {
            parent_run_id: RunId::from("run-2"),
            status: WorkerGraphStatus::Running,
            workers: vec![WorkerRun {
                worker_run_id: RunId::from("worker-run-1"),
                parent_run_id: RunId::from("run-2"),
                worker_role: "research".to_owned(),
                status: WorkerRunStatus::Running,
                allowed_capability_tags: vec!["project.read".to_owned(), "web.search".to_owned()],
                artifact_handoffs: vec![worker_handoff.clone()],
                summary: Some("Collected source notes.".to_owned()),
            }],
            artifact_handoffs: vec![worker_handoff],
        }),
        cancel_requested_at: Some(Utc.with_ymd_and_hms(2026, 5, 16, 0, 0, 1).unwrap()),
        cancel_completed_at: Some(Utc.with_ymd_and_hms(2026, 5, 16, 0, 0, 2).unwrap()),
        cancel_latency_ms: Some(1_000),
    };

    assert_eq!(
        serde_json::to_value(run).unwrap(),
        json!({
            "id": "run-2",
            "session_id": "session-1",
            "mode": "plan",
            "status": "cancelled",
            "source": "runtime",
            "active_plan_id": "plan-1",
            "approvals": [],
            "created_at": "2026-05-16T00:00:00Z",
            "updated_at": "2026-05-16T00:00:02Z",
            "last_event_at": "2026-05-16T00:00:02Z",
            "deadline_at": "2026-05-16T00:05:00Z",
            "budget_summary": {
                "max_runtime_ms": 300000,
                "elapsed_ms": 2000,
                "tool_calls_used": 4,
                "tool_calls_remaining": 6
            },
            "worker_graph": {
                "parent_run_id": "run-2",
                "status": "running",
                "workers": [
                    {
                        "worker_run_id": "worker-run-1",
                        "parent_run_id": "run-2",
                        "worker_role": "research",
                        "status": "running",
                        "allowed_capability_tags": ["project.read", "web.search"],
                        "artifact_handoffs": [
                            {
                                "artifact_uri": "opend-artifact://session/session-1/worker-summary",
                                "kind": "analysis",
                                "from_worker_run_id": "worker-run-1",
                                "status": "ready"
                            }
                        ],
                        "summary": "Collected source notes."
                    }
                ],
                "artifact_handoffs": [
                    {
                        "artifact_uri": "opend-artifact://session/session-1/worker-summary",
                        "kind": "analysis",
                        "from_worker_run_id": "worker-run-1",
                        "status": "ready"
                    }
                ]
            },
            "cancel_requested_at": "2026-05-16T00:00:01Z",
            "cancel_completed_at": "2026-05-16T00:00:02Z",
            "cancel_latency_ms": 1000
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
fn deserializes_engine_call_started_payload_without_start_ambiguity() {
    let value = json!({
        "id": "event-1",
        "run_id": "run-1",
        "session_id": "session-1",
        "sequence": 1,
        "timestamp": "2026-04-30T00:00:00Z",
        "type": "engine_call_started",
        "payload": {
            "engine_call": {
                "id": "call-1",
                "name": "read_file",
                "arguments": {
                    "path": "README.md"
                }
            }
        }
    });

    let event: RuntimeEvent = serde_json::from_value(value).unwrap();
    assert_eq!(event.event_type, RuntimeEventType::EngineCallStarted);
    assert!(matches!(
        event.payload,
        EventPayload::EngineCallStarted(EngineCallStartedPayload {
            engine_call: EngineCall { ref id, .. },
        }) if *id == ToolCallId::from("call-1")
    ));
    event.validate().unwrap();
}
