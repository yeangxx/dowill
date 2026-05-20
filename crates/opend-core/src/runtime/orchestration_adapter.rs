use crate::guard_final_answer;
use opend_orchestration_engine::{
    NodeExecutionResult, NodeExecutionStatus, OrchestrationBlocker, OrchestrationBlockerCode,
    OrchestrationEvidence, OrchestrationEvidenceKind, OrchestrationPlan, OrchestrationState,
    OrchestrationStatus, PatchProposal, PatchProposalStatus, TaskNode, WorkerKind, WorkerResult,
    WorkerResultStatus, WorkerSpec,
};
use opend_protocol::{
    EngineActionDefinition, EngineActionSideEffect, EventId, PermissionLevel, RunActivityKind,
    RunActivityPayload, RunActivityStatus, RunActivityVisibility, RunDiagnostics, RunId,
};
use serde_json::json;
use serde_json::Value;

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

pub(crate) fn orchestration_runtime_state(
    run_id: &RunId,
    plan: &OrchestrationPlan,
    state: &OrchestrationState,
    tools: &[EngineActionDefinition],
) -> Value {
    json!({
        "run_id": run_id.as_str(),
        "orchestration": state,
        "orchestration_worker_graph": orchestration_worker_graph_projection(plan, state, tools),
    })
}

fn orchestration_worker_graph_projection(
    plan: &OrchestrationPlan,
    state: &OrchestrationState,
    tools: &[EngineActionDefinition],
) -> Value {
    json!({
        "schema_version": plan.schema_version,
        "plan_id": plan.plan_id,
        "mode": plan.mode,
        "workers": plan.workers.iter().map(|worker| {
            let result = state
                .worker_results
                .iter()
                .rev()
                .find(|result| result.worker_id == worker.id);
            let blockers = state
                .blockers
                .iter()
                .filter(|blocker| blocker.source == worker.id)
                .collect::<Vec<_>>();
            json!({
                "id": worker.id,
                "kind": worker.kind,
                "title": worker.title,
                "goal": worker.goal,
                "status": result
                    .map(|result| json!(result.status))
                    .unwrap_or_else(|| json!("pending")),
                "summary": result.map(|result| result.summary.clone()).unwrap_or_default(),
                "allowed_capability_tags": worker.allowed_capability_tags,
                "forbidden_capability_tags": worker.forbidden_capability_tags,
                "allowed_tools": worker.allowed_tools,
                "forbidden_tools": worker.forbidden_tools,
                "effective_tools": worker_allowed_tool_definitions(worker, tools)
                    .iter()
                    .map(orchestration_tool_projection)
                    .collect::<Vec<_>>(),
                "evidence_refs": result
                    .map(|result| result.evidence_refs.clone())
                    .unwrap_or_default(),
                "blockers": blockers,
                "max_iterations": worker.max_iterations,
                "retry_budget": worker.retry_budget,
            })
        }).collect::<Vec<_>>(),
        "nodes": plan.nodes,
        "edges": plan.edges,
        "schedules": plan.schedules,
    })
}

fn orchestration_tool_projection(tool: &EngineActionDefinition) -> Value {
    json!({
        "name": tool.name,
        "permission_level": tool.permission_level,
        "side_effects": tool.side_effects,
        "capability_tags": tool.capability_tags,
        "engine_id": tool.engine_id,
    })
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
    let forbidden = worker
        .forbidden_tools
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    tools
        .iter()
        .filter(|tool| allowed.contains(tool.name.as_str()))
        .filter(|tool| !forbidden.contains(tool.name.as_str()))
        .filter(|tool| worker_tool_allowed_by_kind(worker.kind, tool))
        .cloned()
        .collect()
}

fn worker_tool_allowed_by_kind(kind: WorkerKind, tool: &EngineActionDefinition) -> bool {
    match kind {
        WorkerKind::ContextWorker | WorkerKind::ResearchWorker | WorkerKind::CodeAnalysisWorker => {
            is_read_only_tool(tool)
        }
        WorkerKind::PatchProposalWorker => {
            is_read_only_tool(tool) || is_mutation_preview_tool(tool)
        }
        WorkerKind::VerificationWorker => is_read_only_tool(tool) || is_command_execute_tool(tool),
        WorkerKind::SynthesisWorker | WorkerKind::ValidationGate => false,
    }
}

fn is_read_only_tool(tool: &EngineActionDefinition) -> bool {
    tool.permission_level == PermissionLevel::Read
        && !tool.side_effects.contains(&EngineActionSideEffect::Write)
        && !tool.side_effects.contains(&EngineActionSideEffect::Execute)
}

fn is_mutation_preview_tool(tool: &EngineActionDefinition) -> bool {
    has_capability_tag(tool, "project.write.preview")
        || (tool.name == "preview_mutation" && tool.permission_level == PermissionLevel::Write)
}

fn is_command_execute_tool(tool: &EngineActionDefinition) -> bool {
    has_capability_tag(tool, "command.execute")
        || (tool.name == "run_command" && tool.permission_level == PermissionLevel::Execute)
}

fn has_capability_tag(tool: &EngineActionDefinition, tag: &str) -> bool {
    tool.capability_tags
        .iter()
        .any(|candidate| candidate == tag)
}

pub(crate) fn orchestration_worker_prompt(
    worker: &WorkerSpec,
    task: &crate::TaskCompilation,
    plan: &OrchestrationPlan,
    state: &OrchestrationState,
    allowed_tools: &[EngineActionDefinition],
) -> String {
    let allowed_tool_names = allowed_tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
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
         Allowed capability tags: {}\n\
         Forbidden tools: {}\n\
         Plan id: {}; plan mode: {:?}.\n\
         Current orchestration state: {}\n\
         {}",
        worker.title,
        worker.goal,
        task.primary_goal,
        task.target.kind,
        task.done_when.description,
        allowed_tool_names,
        worker.allowed_capability_tags.join(", "),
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
        failure_kind: state
            .blockers
            .last()
            .map(|blocker| format!("{:?}", blocker.code)),
        circuit_breaker: state.blockers.last().and_then(|blocker| {
            if matches!(blocker.code, OrchestrationBlockerCode::ForbiddenTool) {
                Some("worker_forbidden_tool".to_owned())
            } else {
                None
            }
        }),
        recovery_action: state
            .blockers
            .last()
            .map(|_| "review_worker_plan".to_owned()),
        evidence_refs: state
            .evidence
            .iter()
            .map(|evidence| evidence.id.clone())
            .collect(),
        reasons: reasons.to_vec(),
        ..RunDiagnostics::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_tool(
        name: &str,
        permission_level: PermissionLevel,
        capability_tags: &[&str],
        side_effects: Vec<EngineActionSideEffect>,
    ) -> EngineActionDefinition {
        EngineActionDefinition::new(
            name,
            format!("{name} test tool"),
            json!({"type": "object"}),
            permission_level,
        )
        .with_capability_tags(capability_tags.iter().copied())
        .with_side_effects(side_effects)
    }

    fn test_worker(
        kind: WorkerKind,
        allowed_tools: &[&str],
        forbidden_tools: &[&str],
    ) -> WorkerSpec {
        WorkerSpec {
            id: "worker-1".to_owned(),
            kind,
            title: "Test Worker".to_owned(),
            goal: "test worker policy".to_owned(),
            allowed_capability_tags: Vec::new(),
            forbidden_capability_tags: Vec::new(),
            allowed_tools: allowed_tools
                .iter()
                .map(|tool| (*tool).to_owned())
                .collect(),
            forbidden_tools: forbidden_tools
                .iter()
                .map(|tool| (*tool).to_owned())
                .collect(),
            max_iterations: 1,
            retry_budget: 0,
        }
    }

    fn allowed_tool_names(worker: &WorkerSpec, tools: &[EngineActionDefinition]) -> Vec<String> {
        worker_allowed_tool_definitions(worker, tools)
            .into_iter()
            .map(|tool| tool.name)
            .collect()
    }

    #[test]
    fn orchestration_runtime_state_includes_worker_graph_effective_tools() {
        let tools = vec![
            test_tool(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "preview_mutation",
                PermissionLevel::Write,
                &["project.write.preview"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "apply_mutation",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
        ];
        let worker = test_worker(
            WorkerKind::PatchProposalWorker,
            &["read_file", "preview_mutation", "apply_mutation"],
            &[],
        );
        let plan = OrchestrationPlan {
            schema_version: 1,
            plan_id: "plan-1".to_owned(),
            mode: opend_orchestration_engine::OrchestrationMode::MultiWorker,
            workers: vec![worker.clone()],
            nodes: vec![TaskNode {
                id: "patch_node".to_owned(),
                kind: opend_orchestration_engine::TaskNodeKind::Worker,
                worker_id: Some(worker.id.clone()),
                requires_serial: true,
            }],
            edges: Vec::new(),
            schedules: Vec::new(),
            budgets: opend_orchestration_engine::OrchestrationBudgets::default(),
            reasons: vec!["modify_task_requires_managed_write_flow".to_owned()],
        };
        let mut state =
            opend_orchestration_engine::OrchestrationEngine::new().initial_state(&plan, "run-1");
        state.status = OrchestrationStatus::Running;
        state.record_worker_result(WorkerResult {
            worker_id: worker.id.clone(),
            kind: worker.kind,
            status: WorkerResultStatus::Success,
            summary: "preview ready".to_owned(),
            tool_results: Vec::new(),
            evidence_refs: vec!["evidence-1".to_owned()],
            attempts: 1,
        });

        let value = orchestration_runtime_state(&RunId::from("run-1"), &plan, &state, &tools);

        assert_eq!(value["run_id"], json!("run-1"));
        assert_eq!(
            value["orchestration_worker_graph"]["plan_id"],
            json!("plan-1")
        );
        let workers = value["orchestration_worker_graph"]["workers"]
            .as_array()
            .expect("worker graph workers");
        let projected = &workers[0];
        assert_eq!(projected["status"], json!("success"));
        assert_eq!(projected["summary"], json!("preview ready"));
        let effective_tools = projected["effective_tools"]
            .as_array()
            .expect("effective tools");
        let effective_names = effective_tools
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect::<Vec<_>>();
        assert_eq!(effective_names, vec!["read_file", "preview_mutation"]);
    }

    #[test]
    fn read_only_worker_receives_only_read_safe_tools() {
        let tools = vec![
            test_tool(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "write_file",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
            test_tool(
                "run_command",
                PermissionLevel::Execute,
                &["command.execute"],
                vec![
                    EngineActionSideEffect::Read,
                    EngineActionSideEffect::Write,
                    EngineActionSideEffect::Execute,
                ],
            ),
            test_tool(
                "tool_registry_invoke",
                PermissionLevel::Execute,
                &["plugin.call"],
                vec![EngineActionSideEffect::Execute],
            ),
        ];
        let worker = test_worker(
            WorkerKind::CodeAnalysisWorker,
            &[
                "read_file",
                "write_file",
                "run_command",
                "tool_registry_invoke",
            ],
            &[],
        );

        assert_eq!(allowed_tool_names(&worker, &tools), vec!["read_file"]);
    }

    #[test]
    fn patch_proposal_worker_receives_preview_but_not_direct_write_tools() {
        let tools = vec![
            test_tool(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "preview_mutation",
                PermissionLevel::Write,
                &["project.write.preview"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "apply_mutation",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
            test_tool(
                "custom_writer",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
        ];
        let worker = test_worker(
            WorkerKind::PatchProposalWorker,
            &[
                "read_file",
                "preview_mutation",
                "apply_mutation",
                "custom_writer",
            ],
            &[],
        );

        assert_eq!(
            allowed_tool_names(&worker, &tools),
            vec!["read_file", "preview_mutation"]
        );
    }

    #[test]
    fn verification_worker_receives_read_and_command_execute_tools_only() {
        let tools = vec![
            test_tool(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "run_command",
                PermissionLevel::Execute,
                &["command.execute"],
                vec![
                    EngineActionSideEffect::Read,
                    EngineActionSideEffect::Write,
                    EngineActionSideEffect::Execute,
                ],
            ),
            test_tool(
                "preview_mutation",
                PermissionLevel::Write,
                &["project.write.preview"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "apply_mutation",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
            test_tool(
                "tool_registry_invoke",
                PermissionLevel::Execute,
                &["plugin.call"],
                vec![EngineActionSideEffect::Execute],
            ),
        ];
        let worker = test_worker(
            WorkerKind::VerificationWorker,
            &[
                "read_file",
                "run_command",
                "preview_mutation",
                "apply_mutation",
                "tool_registry_invoke",
            ],
            &[],
        );

        assert_eq!(
            allowed_tool_names(&worker, &tools),
            vec!["read_file", "run_command"]
        );
    }

    #[test]
    fn explicit_forbidden_tools_are_not_exposed_to_workers() {
        let tools = vec![test_tool(
            "read_file",
            PermissionLevel::Read,
            &["project.read"],
            vec![EngineActionSideEffect::Read],
        )];
        let worker = test_worker(WorkerKind::ContextWorker, &["read_file"], &["read_file"]);

        assert!(allowed_tool_names(&worker, &tools).is_empty());
    }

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
                ..RunDiagnostics::default()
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
