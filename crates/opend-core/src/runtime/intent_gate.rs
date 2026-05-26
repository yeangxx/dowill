use crate::runtime::events::{agent_status_payload, trim_activity_detail, AgentStatusPayloadInput};
use crate::{RuntimeDecision, TaskCompilation};
use opend_protocol::{AgentStatusPhase, AgentStatusSource, EventPayload, RunId, SessionId};

pub(crate) fn runtime_intent_contract_status_payload(
    run_id: &RunId,
    session_id: &SessionId,
    task: &TaskCompilation,
    runtime_decision: &RuntimeDecision,
) -> EventPayload {
    let details = format!(
        "next_action={:?}; completion_gate={:?}; reasons={}",
        task.next_action.kind,
        runtime_decision.completion,
        runtime_decision.reasons.join("; ")
    );
    EventPayload::AgentStatus(agent_status_payload(AgentStatusPayloadInput {
        phase: AgentStatusPhase::Preparing,
        summary: format!(
            "Classified task as {:?} / {:?}",
            task.primary_goal, task.target.kind
        ),
        recoverable: true,
        source: AgentStatusSource::Runtime,
        stage: Some("runtime_intent_contract".to_owned()),
        run_id: Some(run_id),
        session_id: Some(session_id),
        elapsed_ms: None,
        details: Some(trim_activity_detail(&details)),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compile_task, CompletionDecision, DecisionEngine, DecisionInput};
    use opend_decision_engine::{CompletionEvidence, DynamicToolPolicyInput};

    #[test]
    fn runtime_intent_contract_status_keeps_stage_and_reason_details() {
        let task = compile_task("implement a small code change");
        let runtime_decision = DecisionEngine::new().decide_runtime(DecisionInput {
            user_request: "implement a small code change",
            task: &task,
            tools: &[],
            engine_descriptors: &[],
            registered_tools: &[],
            dynamic_policy: &DynamicToolPolicyInput::default(),
            project_root: None,
            intent: None,
            evidence: &CompletionEvidence::default(),
        });

        let payload = runtime_intent_contract_status_payload(
            &RunId::from("run-1"),
            &SessionId::from("session-1"),
            &task,
            &runtime_decision,
        );

        let EventPayload::AgentStatus(payload) = payload else {
            panic!("expected agent status payload");
        };
        assert_eq!(payload.stage.as_deref(), Some("runtime_intent_contract"));
        assert_eq!(payload.phase, AgentStatusPhase::Preparing);
        assert!(payload.details.as_deref().is_some_and(|details| {
            details.contains("completion_gate=NeedsToolEvidence")
                && details.contains("intent_contract:goal:Modify")
        }));
        assert_eq!(
            runtime_decision.completion,
            CompletionDecision::NeedsToolEvidence
        );
    }
}
