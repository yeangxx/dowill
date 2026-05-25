use crate::runtime::events::{run_activity_final_id, run_activity_verification_id};
use crate::{
    final_guard_decision, final_guard_outcome_name, graph_error_code_name,
    CapabilityResearchResult, CompiledIntent, ExecutionGraphState, GraphValidationResult,
    TaskCompilation,
};
use opend_protocol::{
    EngineResult, EventId, RunActivityKind, RunActivityPayload, RunActivityStatus,
    RunActivityVisibility, RunDiagnostics, RunId,
};
use serde_json::Value;

pub(crate) fn final_response_activity_payload(
    run_id: &RunId,
    status: RunActivityStatus,
    title: impl Into<String>,
    detail: Option<String>,
    evidence_event_ids: Vec<EventId>,
    diagnostics: Option<RunDiagnostics>,
) -> RunActivityPayload {
    RunActivityPayload {
        activity_id: run_activity_final_id(run_id),
        kind: RunActivityKind::FinalResponse,
        status,
        title: title.into(),
        detail,
        target: None,
        visibility: RunActivityVisibility::Summary,
        evidence_event_ids,
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics,
    }
}

pub(crate) fn plan_verification_activity_payload(
    run_id: &RunId,
    status: RunActivityStatus,
    title: impl Into<String>,
    detail: Option<String>,
    target: Option<String>,
) -> RunActivityPayload {
    RunActivityPayload {
        activity_id: run_activity_verification_id(run_id),
        kind: RunActivityKind::Verification,
        status,
        title: title.into(),
        detail,
        target,
        visibility: RunActivityVisibility::User,
        evidence_event_ids: Vec::new(),
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: Some(RunDiagnostics {
            stage: Some("plan_verification".to_owned()),
            status: Some(format!("{status:?}")),
            final_outcome: None,
            recoverable: Some(status == RunActivityStatus::Failed),
            completed_steps: None,
            evidence_count: None,
            file_change_count: None,
            test_result_count: None,
            blocker_count: None,
            continuations_left: None,
            reasons: Vec::new(),
            ..RunDiagnostics::default()
        }),
    }
}

pub(crate) fn extend_cold_path_answer(
    task: &TaskCompilation,
    research: Option<&CapabilityResearchResult>,
    intent: Option<&CompiledIntent>,
    web_research_result: Option<&EngineResult>,
    graph_state: Option<&ExecutionGraphState>,
    validation: Option<&GraphValidationResult>,
) -> String {
    let fallback_capability = intent
        .and_then(|intent| intent.requested_artifact.as_deref())
        .map(|artifact| artifact.replace(' ', "_"))
        .unwrap_or_else(|| {
            graph_state
                .map(|state| state.artifact_contract.artifact_type.clone())
                .unwrap_or_else(|| "unknown".to_owned())
        });
    let required_capability = research
        .map(|research| research.required_capability.as_str())
        .unwrap_or(fallback_capability.as_str());
    let support_status = research
        .map(|research| format!("{:?}", research.current_support))
        .unwrap_or_else(|| "Unknown".to_owned());

    let mut lines = Vec::<String>::new();
    lines.push("Capability gap detected.".to_owned());
    lines.push(format!("Target: {}", task.target.description));
    lines.push(format!("Missing capability: {required_capability}"));
    lines.push(format!("Support status: {support_status}"));

    if let Some(state) = graph_state {
        lines.push(format!(
            "ExecutionGraph: status={:?}, current_node={}, completed={}, failed={}, evidence={}, drafts={}, blockers={}",
            state.status,
            state.current_node.as_deref().unwrap_or("none"),
            state.completed_nodes.len(),
            state.failed_nodes.len(),
            state.evidence_pool.len(),
            state.drafts.len(),
            state.blockers.len()
        ));
        lines.push(format!(
            "FinalGuard: {}",
            final_guard_outcome_name(final_guard_decision(state).outcome)
        ));
    }
    if let Some(validation) = validation {
        lines.push(format!(
            "GraphPolicyValidator: valid={}, resolved_tools={}, errors={}",
            validation.valid,
            validation.resolved_tools.len(),
            validation.errors.len()
        ));
    }
    if intent.is_some_and(|intent| intent.needs_web_research)
        || crate::task_needs_web_research(task)
    {
        lines.push("Web research required.".to_owned());
        match web_research_result {
            Some(result) if result.is_success() => {
                let tool_name = result
                    .data
                    .get("tool")
                    .and_then(Value::as_str)
                    .unwrap_or("web_search");
                lines.push(format!("Web research result available from {tool_name}."));
            }
            Some(result) => {
                let reason = result
                    .error_message()
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or("web research failed");
                lines.push(format!("Web research blocker: {reason}"));
            }
            None => {}
        }
    }
    if intent.is_some_and(|intent| intent.needs_skill_draft) {
        lines.push("Skill draft required.".to_owned());
    }
    if intent.is_some_and(|intent| intent.needs_tool_draft) {
        lines.push("Tool draft required.".to_owned());
    }
    if let Some(research) = research {
        if let Some(artifact) = &research.fallback_artifact {
            lines.push(format!("Fallback artifact: {artifact}"));
        }
        if !research.available_options.is_empty() {
            lines.push("Available options:".to_owned());
            for option in &research.available_options {
                lines.push(format!(
                    "- {} ({:?}): {}",
                    option.name, option.option_type, option.description
                ));
            }
        }
        if !research.risks.is_empty() {
            lines.push(format!("Risks: {}", research.risks.join("; ")));
        }
    } else {
        lines.push(format!("Fallback artifact: {fallback_capability} report"));
    }
    if let Some(state) = graph_state {
        if !state.blockers.is_empty() {
            lines.push("Blocker:".to_owned());
            for blocker in &state.blockers {
                lines.push(format!(
                    "- {}: {}",
                    graph_error_code_name(blocker.code),
                    blocker.message
                ));
            }
        }
    }
    lines.push("Do not claim execution; provide the fallback artifact and ask for approval before creating new capability files.".to_owned());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        DoneWhen, IntentNextAction, IntentPrimaryGoal, NextAction, NextActionKind, PrimaryGoal,
        TaskTarget, TaskTargetKind,
    };

    #[test]
    fn final_response_activity_payload_uses_stable_final_activity_id() {
        let run_id = RunId::from("run-1");
        let event_id = EventId::from("event-1");

        let payload = final_response_activity_payload(
            &run_id,
            RunActivityStatus::Succeeded,
            "Final response ready",
            Some("stop".to_owned()),
            vec![event_id.clone()],
            None,
        );

        assert_eq!(payload.activity_id, "run:run-1:final");
        assert_eq!(payload.kind, RunActivityKind::FinalResponse);
        assert_eq!(payload.status, RunActivityStatus::Succeeded);
        assert_eq!(payload.title, "Final response ready");
        assert_eq!(payload.detail.as_deref(), Some("stop"));
        assert_eq!(payload.evidence_event_ids, vec![event_id]);
        assert!(payload.diagnostics.is_none());
    }

    #[test]
    fn plan_verification_activity_payload_keeps_verification_diagnostics() {
        let payload = plan_verification_activity_payload(
            &RunId::from("run-1"),
            RunActivityStatus::Failed,
            "Plan verification failed",
            Some("missing evidence".to_owned()),
            None,
        );

        assert_eq!(payload.kind, RunActivityKind::Verification);
        assert_eq!(
            payload
                .diagnostics
                .as_ref()
                .and_then(|diag| diag.stage.as_deref()),
            Some("plan_verification")
        );
        assert_eq!(
            payload
                .diagnostics
                .as_ref()
                .and_then(|diag| diag.recoverable),
            Some(true)
        );
    }

    #[test]
    fn extend_cold_path_answer_reports_requested_artifact_without_claiming_execution() {
        let task = TaskCompilation {
            primary_goal: PrimaryGoal::Extend,
            target: TaskTarget {
                kind: TaskTargetKind::ExternalCapability,
                description: "video generation".to_owned(),
            },
            constraints: Vec::new(),
            missing_context: Vec::new(),
            evidence_requirements: Vec::new(),
            next_action: NextAction {
                kind: NextActionKind::ResearchCapabilityGap,
                description: "research gap".to_owned(),
            },
            allow_dynamic_tool: false,
            done_when: DoneWhen {
                description: "gap reported".to_owned(),
            },
            confidence: 0.8,
            evidence: Vec::new(),
        };
        let intent = CompiledIntent {
            primary_goal: IntentPrimaryGoal::Extend,
            requested_artifact: Some("video generator".to_owned()),
            capability_gap: true,
            needs_web_research: false,
            needs_skill_draft: false,
            needs_tool_draft: true,
            allow_dynamic_tool_requested: false,
            confidence: 0.9,
            evidence: vec!["user requested missing artifact".to_owned()],
            next_action: IntentNextAction::ResearchCapabilityGap,
        };

        let answer = extend_cold_path_answer(&task, None, Some(&intent), None, None, None);

        assert!(answer.contains("Capability gap detected."));
        assert!(answer.contains("Target: video generation"));
        assert!(answer.contains("Missing capability: video_generator"));
        assert!(answer.contains("Tool draft required."));
        assert!(answer.contains("Do not claim execution"));
    }
}
