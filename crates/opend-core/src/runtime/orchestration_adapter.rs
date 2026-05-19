use crate::guard_final_answer;
use opend_orchestration_engine::{
    NodeExecutionResult, NodeExecutionStatus, OrchestrationBlocker, OrchestrationBlockerCode,
    OrchestrationEvidence, OrchestrationEvidenceKind, OrchestrationPlan, OrchestrationState,
    OrchestrationStatus, PatchProposal, PatchProposalStatus, TaskNode, WorkerKind, WorkerResult,
    WorkerResultStatus, WorkerSpec,
};
use opend_protocol::{
    EngineActionDefinition, EventId, RunActivityKind, RunActivityPayload, RunActivityStatus,
    RunActivityVisibility, RunDiagnostics, RunId,
};
use serde_json::json;

#[derive(Clone, Debug)]
pub(crate) struct WorkerExecution {
    pub(crate) worker_result: WorkerResult,
    pub(crate) node_result: NodeExecutionResult,
    pub(crate) evidence: Vec<OrchestrationEvidence>,
    pub(crate) blockers: Vec<OrchestrationBlocker>,
    pub(crate) patch_proposals: Vec<PatchProposal>,
    pub(crate) final_text: Option<String>,
}

pub(crate) fn find_node<'a>(plan: &'a OrchestrationPlan, node_id: &str) -> Option<&'a TaskNode> {
    plan.nodes.iter().find(|node| node.id == node_id)
}

pub(crate) fn apply_worker_execution(state: &mut OrchestrationState, execution: WorkerExecution) {
    for evidence in execution.evidence {
        state.add_evidence(evidence);
    }
    for proposal in execution.patch_proposals {
        state.add_patch_proposal(proposal);
    }
    for blocker in execution.blockers {
        state.add_blocker(blocker);
    }
    state.record_worker_result(execution.worker_result);
    state.record_node_result(execution.node_result);
}

pub(crate) fn worker_allowed_tool_definitions(
    worker: &WorkerSpec,
    tools: &[EngineActionDefinition],
) -> Vec<EngineActionDefinition> {
    let allowed = worker
        .allowed_tools
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    tools
        .iter()
        .filter(|tool| allowed.contains(tool.name.as_str()))
        .cloned()
        .collect()
}

pub(crate) fn orchestration_worker_prompt(
    worker: &WorkerSpec,
    task: &crate::TaskCompilation,
    plan: &OrchestrationPlan,
    state: &OrchestrationState,
) -> String {
    let special = match worker.kind {
        WorkerKind::PatchProposalWorker => {
            "You may preview a mutation, but you must not directly apply or write it. Return a blocker if preview_mutation is unavailable."
        }
        WorkerKind::VerificationWorker => {
            "Run only bounded verification that is relevant to the applied proposal. Respect command permissions and timeouts."
        }
        WorkerKind::SynthesisWorker => {
            "Synthesize only from the provided worker results, patch proposals, evidence, and blockers. Do not invent hidden work."
        }
        WorkerKind::ContextWorker | WorkerKind::ResearchWorker | WorkerKind::CodeAnalysisWorker => {
            "This is a read-only worker. Do not request write, shell mutation, install, or dynamic invoke tools."
        }
        WorkerKind::ValidationGate => "Validate evidence using rules only; do not call tools.",
    };
    format!(
        "You are {} in a manager-controlled orchestration run.\n\
         Goal: {}\n\
         Task goal: {:?}; target: {:?}.\n\
         Done when: {}\n\
         Allowed tools: {}\n\
         Forbidden tools: {}\n\
         Plan id: {}; plan mode: {:?}.\n\
         Current orchestration state: {}\n\
         {}",
        worker.title,
        worker.goal,
        task.primary_goal,
        task.target.kind,
        task.done_when.description,
        worker.allowed_tools.join(", "),
        worker.forbidden_tools.join(", "),
        plan.plan_id,
        plan.mode,
        orchestration_state_summary(state),
        special
    )
}

fn orchestration_state_summary(state: &OrchestrationState) -> String {
    serde_json::to_string(&json!({
        "status": format!("{:?}", state.status),
        "worker_results": state.worker_results.iter().map(|result| {
            json!({
                "worker_id": result.worker_id,
                "kind": format!("{:?}", result.kind),
                "status": format!("{:?}", result.status),
                "summary": result.summary,
            })
        }).collect::<Vec<_>>(),
        "patch_proposals": state.patch_proposals.iter().map(|proposal| {
            json!({
                "id": proposal.id,
                "path": proposal.path,
                "status": format!("{:?}", proposal.status),
                "diff": proposal.diff,
            })
        }).collect::<Vec<_>>(),
        "blockers": state.blockers.iter().map(|blocker| {
            json!({
                "code": format!("{:?}", blocker.code),
                "message": blocker.message,
                "source": blocker.source,
            })
        }).collect::<Vec<_>>(),
    }))
    .unwrap_or_else(|_| "{}".to_owned())
}

pub(crate) fn orchestration_evidence_kind(kind: WorkerKind) -> OrchestrationEvidenceKind {
    match kind {
        WorkerKind::ContextWorker => OrchestrationEvidenceKind::Context,
        WorkerKind::ResearchWorker => OrchestrationEvidenceKind::Research,
        WorkerKind::CodeAnalysisWorker => OrchestrationEvidenceKind::CodeAnalysis,
        WorkerKind::PatchProposalWorker => OrchestrationEvidenceKind::PatchPreview,
        WorkerKind::VerificationWorker | WorkerKind::ValidationGate => {
            OrchestrationEvidenceKind::Verification
        }
        WorkerKind::SynthesisWorker => OrchestrationEvidenceKind::Synthesis,
    }
}

pub(crate) fn orchestration_has_cancelled(state: &OrchestrationState) -> bool {
    state
        .blockers
        .iter()
        .any(|blocker| blocker.code == OrchestrationBlockerCode::Cancelled)
}

pub(crate) struct OrchestrationActivityPayloadInput<'a> {
    pub(crate) run_id: &'a RunId,
    pub(crate) activity_id: &'a str,
    pub(crate) status: RunActivityStatus,
    pub(crate) title: &'a str,
    pub(crate) detail: Option<String>,
    pub(crate) target: Option<String>,
    pub(crate) diagnostics: RunDiagnostics,
}

pub(crate) fn orchestration_activity_payload(
    input: OrchestrationActivityPayloadInput<'_>,
) -> RunActivityPayload {
    RunActivityPayload {
        activity_id: format!("run:{}:{}", input.run_id.as_str(), input.activity_id),
        kind: RunActivityKind::Thinking,
        status: input.status,
        title: input.title.to_owned(),
        detail: input.detail,
        target: input.target,
        visibility: RunActivityVisibility::Summary,
        evidence_event_ids: Vec::<EventId>::new(),
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: Some(input.diagnostics),
    }
}

pub(crate) fn blocked_worker_execution(
    node: &TaskNode,
    worker: Option<&WorkerSpec>,
    blocker: OrchestrationBlocker,
) -> WorkerExecution {
    let worker_id = worker
        .map(|worker| worker.id.clone())
        .unwrap_or_else(|| node.id.clone());
    let kind = worker
        .map(|worker| worker.kind)
        .unwrap_or(WorkerKind::ValidationGate);
    let status = if blocker.code == OrchestrationBlockerCode::Cancelled {
        WorkerResultStatus::Cancelled
    } else {
        WorkerResultStatus::Blocked
    };
    WorkerExecution {
        worker_result: WorkerResult {
            worker_id,
            kind,
            status,
            summary: blocker.message.clone(),
            tool_results: Vec::new(),
            evidence_refs: Vec::new(),
            attempts: 1,
        },
        node_result: NodeExecutionResult {
            node_id: node.id.clone(),
            status: NodeExecutionStatus::Blocked,
            output: json!({}),
            evidence_refs: Vec::new(),
            blocker: Some(blocker.clone()),
        },
        evidence: Vec::new(),
        blockers: vec![blocker],
        patch_proposals: Vec::new(),
        final_text: None,
    }
}

pub(crate) fn worker_execution_from_parts(
    node: &TaskNode,
    worker: &WorkerSpec,
    mut worker_results: Vec<WorkerResult>,
    evidence: Vec<OrchestrationEvidence>,
    blockers: Vec<OrchestrationBlocker>,
    patch_proposals: Vec<PatchProposal>,
    final_text: Option<String>,
) -> WorkerExecution {
    let worker_result = worker_results.pop().unwrap_or_else(|| WorkerResult {
        worker_id: worker.id.clone(),
        kind: worker.kind,
        status: if blockers.is_empty() {
            WorkerResultStatus::Success
        } else {
            WorkerResultStatus::Blocked
        },
        summary: final_text.clone().unwrap_or_default(),
        tool_results: Vec::new(),
        evidence_refs: evidence.iter().map(|record| record.id.clone()).collect(),
        attempts: 1,
    });
    let node_status = match worker_result.status {
        WorkerResultStatus::Success => NodeExecutionStatus::Success,
        WorkerResultStatus::Failed => NodeExecutionStatus::Failed,
        WorkerResultStatus::Blocked => NodeExecutionStatus::Blocked,
        WorkerResultStatus::Cancelled => NodeExecutionStatus::Blocked,
    };
    WorkerExecution {
        worker_result,
        node_result: NodeExecutionResult {
            node_id: node.id.clone(),
            status: node_status,
            output: json!({
                "worker_id": worker.id,
                "kind": format!("{:?}", worker.kind),
                "final_text": final_text,
            }),
            evidence_refs: evidence.iter().map(|record| record.id.clone()).collect(),
            blocker: blockers.first().cloned(),
        },
        evidence,
        blockers,
        patch_proposals,
        final_text,
    }
}

pub(crate) fn deterministic_orchestration_answer(
    task: &crate::TaskCompilation,
    plan: &OrchestrationPlan,
    state: &OrchestrationState,
    synthesis_text: Option<&str>,
) -> String {
    if let Some(text) = synthesis_text.filter(|text| !text.trim().is_empty()) {
        return guard_final_answer(text).answer;
    }
    if !state.blockers.is_empty() {
        let blockers = state
            .blockers
            .iter()
            .map(|blocker| format!("{:?}: {}", blocker.code, blocker.message))
            .collect::<Vec<_>>()
            .join("; ");
        return format!(
            "Blocked by orchestration guardrails. Plan {} could not complete: {}",
            plan.plan_id, blockers
        );
    }
    let worker_summaries = state
        .worker_results
        .iter()
        .filter(|result| !result.summary.trim().is_empty())
        .map(|result| format!("{}: {}", result.worker_id, result.summary))
        .collect::<Vec<_>>()
        .join("\n");
    if worker_summaries.is_empty() {
        format!(
            "Orchestration finished for {:?}, but no worker summary was produced.",
            task.primary_goal
        )
    } else {
        worker_summaries
    }
}

pub(crate) fn orchestration_diagnostics(
    state: &OrchestrationState,
    reasons: &[String],
) -> RunDiagnostics {
    RunDiagnostics {
        stage: Some("orchestration".to_owned()),
        status: Some(format!("{:?}", state.status)),
        final_outcome: None,
        recoverable: Some(matches!(
            state.status,
            OrchestrationStatus::Blocked | OrchestrationStatus::Cancelled
        )),
        completed_steps: Some(state.node_results.len() as u64),
        evidence_count: Some(state.evidence.len() as u64),
        file_change_count: Some(
            state
                .patch_proposals
                .iter()
                .filter(|proposal| proposal.status == PatchProposalStatus::Applied)
                .count() as u64,
        ),
        test_result_count: Some(
            state
                .evidence
                .iter()
                .filter(|evidence| evidence.kind == OrchestrationEvidenceKind::Verification)
                .count() as u64,
        ),
        blocker_count: Some(state.blockers.len() as u64),
        continuations_left: None,
        reasons: reasons.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orchestration_activity_payload_keeps_summary_thinking_contract() {
        let payload = orchestration_activity_payload(OrchestrationActivityPayloadInput {
            run_id: &RunId::from("run-1"),
            activity_id: "worker:ctx",
            status: RunActivityStatus::Running,
            title: "Worker running",
            detail: Some("collecting context".to_owned()),
            target: Some("ctx".to_owned()),
            diagnostics: RunDiagnostics {
                stage: Some("orchestration".to_owned()),
                status: Some("Running".to_owned()),
                final_outcome: None,
                recoverable: Some(false),
                completed_steps: Some(0),
                evidence_count: Some(0),
                file_change_count: Some(0),
                test_result_count: Some(0),
                blocker_count: Some(0),
                continuations_left: None,
                reasons: vec!["start".to_owned()],
            },
        });

        assert_eq!(payload.activity_id, "run:run-1:worker:ctx");
        assert_eq!(payload.kind, RunActivityKind::Thinking);
        assert_eq!(payload.status, RunActivityStatus::Running);
        assert_eq!(payload.title, "Worker running");
        assert_eq!(payload.detail.as_deref(), Some("collecting context"));
        assert_eq!(payload.target.as_deref(), Some("ctx"));
        assert_eq!(payload.visibility, RunActivityVisibility::Summary);
        assert!(payload.evidence_event_ids.is_empty());
        assert_eq!(
            payload
                .diagnostics
                .as_ref()
                .and_then(|diag| diag.stage.as_deref()),
            Some("orchestration")
        );
    }
}
