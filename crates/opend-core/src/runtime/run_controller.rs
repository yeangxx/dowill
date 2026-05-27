use crate::{
    AllowedFinalMode, RequiredEvidenceKind, RuntimeIntentContract, TaskCompilation, TaskTargetKind,
};
use opend_protocol::{
    capability_tag, EngineActionDefinition, EngineCall, EngineResult, EventPayload,
    PermissionLevel, PlanApprovalRequestedPayload, PlanClarificationRequestedPayload, PlanId,
    PlanStepStatusPayload, ReplanRequestedPayload, RunId, Session, TaskPlan,
    TaskPlanCheckpointPolicy, TaskPlanClarification, TaskPlanLifecycleStatus, TaskPlanPayload,
    TaskPlanReplanRecord, TaskPlanStatus, TaskPlanStep, TaskPlanStepKind, TaskPlanStepRisk,
    TaskRunStatus, TaskRunStatusChangedPayload, TaskRunTerminalPayload,
};

pub(crate) use crate::planning_control::{
    build_clarification, PlanningControlAction, PlanningControlInput,
};

const DEFAULT_MAX_REPLAN_REVISIONS_PER_RUN: usize = 3;

#[derive(Clone, Debug)]
pub(crate) struct RunController {
    max_replan_revisions_per_run: usize,
}

impl Default for RunController {
    fn default() -> Self {
        Self {
            max_replan_revisions_per_run: DEFAULT_MAX_REPLAN_REVISIONS_PER_RUN,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct PlanExecutionCursor {
    pub plan_id: PlanId,
    pub plan_revision: u64,
    pub plan_goal: String,
    pub step: TaskPlanStep,
}

#[derive(Clone, Debug)]
pub(crate) struct CurrentPlanStepContext {
    pub plan_id: PlanId,
    pub plan_revision: u64,
    pub plan_goal: String,
    pub step_id: String,
    pub title: String,
    pub kind: TaskPlanStepKind,
    pub risk: TaskPlanStepRisk,
    pub target_refs: Vec<String>,
    pub allowed_tool_groups: Vec<String>,
    pub forbidden_tool_groups: Vec<String>,
    pub allowed_capability_tags: Vec<String>,
    pub forbidden_capability_tags: Vec<String>,
    pub expected_effects: Vec<String>,
    pub checkpoint_policy: TaskPlanCheckpointPolicy,
    pub done_when: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PlanStepTransition {
    StayRunning,
    Complete { evidence: Vec<String> },
}

#[derive(Clone, Debug)]
pub(crate) struct PlanVerificationEvidence {
    pub has_tool_evidence: bool,
    pub has_mutation_evidence: bool,
    pub completed_tool_calls: usize,
    pub satisfied_criteria: Vec<String>,
    pub intent_contract: Option<RuntimeIntentContract>,
    pub is_explicit_blocker: bool,
    pub final_response: Option<String>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PlanVerificationDecision {
    NotActive,
    Verified { evidence: Vec<String> },
    Failed { reason: String },
}

#[derive(Clone, Debug)]
pub(crate) enum VerificationFailureResolution {
    Replan { payloads: Vec<EventPayload> },
    BudgetExhausted { message: String },
    Fail { message: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReplanReadiness {
    NotReplan,
    Allowed { reason: String },
    BudgetExhausted { message: String },
}

pub(crate) fn task_run_status_is_terminal(status: TaskRunStatus) -> bool {
    matches!(
        status,
        TaskRunStatus::Completed
            | TaskRunStatus::Rejected
            | TaskRunStatus::Cancelled
            | TaskRunStatus::Failed
    )
}

impl RunController {
    pub(crate) fn decide(&self, input: PlanningControlInput<'_>) -> PlanningControlAction {
        crate::planning_control::decide(input)
    }

    pub(crate) fn run_can_receive_cancel(&self, session: &Session, run_id: &RunId) -> bool {
        let run_status = session
            .runs
            .iter()
            .find(|run| &run.id == run_id)
            .map(|run| run.status);
        if run_status.is_some_and(task_run_status_is_terminal) {
            return false;
        }
        run_status.is_some()
            || session
                .active_run_id
                .as_ref()
                .is_some_and(|active_run_id| active_run_id == run_id)
    }

    pub(crate) fn run_blockable_status(
        &self,
        session: &Session,
        run_id: &RunId,
    ) -> Option<TaskRunStatus> {
        let status = session
            .runs
            .iter()
            .find(|run| &run.id == run_id)
            .map(|run| run.status)?;
        if task_run_status_is_terminal(status) || status == TaskRunStatus::Blocked {
            None
        } else {
            Some(status)
        }
    }

    pub(crate) fn plan_can_receive_cancel(&self, session: &Session, run_id: &RunId) -> bool {
        session.plan.as_ref().is_some_and(|plan| {
            plan.run_id
                .as_ref()
                .is_some_and(|plan_run_id| plan_run_id == run_id)
                && matches!(
                    plan.status,
                    TaskPlanLifecycleStatus::Approved | TaskPlanLifecycleStatus::Running
                )
        })
    }

    pub(crate) fn block_task_run_payload(
        &self,
        session: &Session,
        run_id: &RunId,
    ) -> Option<EventPayload> {
        let previous_status = self.run_blockable_status(session, run_id)?;
        Some(EventPayload::TaskRunStatusChanged(
            TaskRunStatusChangedPayload {
                run_id: run_id.clone(),
                previous_status,
                status: TaskRunStatus::Blocked,
                reason: Some("circuit_breaker".to_owned()),
            },
        ))
    }

    pub(crate) fn cancel_task_run_payload(
        &self,
        session: &Session,
        run_id: &RunId,
        message: String,
    ) -> Option<EventPayload> {
        (self.run_can_receive_cancel(session, run_id)
            || self.plan_can_receive_cancel(session, run_id))
        .then(|| {
            EventPayload::TaskRunCancelled(TaskRunTerminalPayload {
                run_id: run_id.clone(),
                status: TaskRunStatus::Cancelled,
                message: Some(message),
            })
        })
    }

    pub(crate) fn fail_task_run_payloads(
        &self,
        session: &Session,
        run_id: &RunId,
        message: String,
    ) -> Vec<EventPayload> {
        let mut payloads = Vec::new();
        if let Some(plan) = active_plan_for_run(session, run_id) {
            if plan.status == TaskPlanLifecycleStatus::Running {
                payloads.extend(
                    plan.steps
                        .iter()
                        .filter(|step| matches!(step.status, TaskPlanStatus::Running))
                        .map(|step| {
                            EventPayload::PlanStepFailed(PlanStepStatusPayload {
                                run_id: run_id.clone(),
                                plan_id: plan.id.clone(),
                                plan_revision: plan.revision,
                                step_id: step.step_id.clone(),
                                status: TaskPlanStatus::Failed,
                                evidence: vec!["task_run_failed".to_owned()],
                            })
                        }),
                );
            }
        }
        payloads.push(EventPayload::TaskRunFailed(TaskRunTerminalPayload {
            run_id: run_id.clone(),
            status: TaskRunStatus::Failed,
            message: Some(message),
        }));
        payloads
    }

    pub(crate) fn clarification_block_payloads(
        &self,
        run_id: &RunId,
        context: &CurrentPlanStepContext,
        clarification: TaskPlanClarification,
    ) -> Vec<EventPayload> {
        vec![
            EventPayload::TaskRunStatusChanged(TaskRunStatusChangedPayload {
                run_id: run_id.clone(),
                previous_status: TaskRunStatus::Executing,
                status: TaskRunStatus::BlockedOnClarification,
                reason: Some("clarification_required".to_owned()),
            }),
            EventPayload::PlanClarificationRequested(PlanClarificationRequestedPayload {
                run_id: run_id.clone(),
                plan_id: context.plan_id.clone(),
                plan_revision: context.plan_revision,
                clarification,
            }),
        ]
    }

    pub(crate) fn approved_execution_payloads(
        &self,
        run_id: &RunId,
        mut plan: TaskPlan,
    ) -> (TaskPlan, Vec<EventPayload>) {
        plan.steps.retain(is_material_execution_step);
        plan.status = TaskPlanLifecycleStatus::Running;
        plan.approval_required = false;
        plan.clarification = None;
        plan.updated_at = chrono::Utc::now();
        let mut payloads = vec![
            EventPayload::TaskRunStatusChanged(TaskRunStatusChangedPayload {
                run_id: run_id.clone(),
                previous_status: TaskRunStatus::ReadyToExecute,
                status: TaskRunStatus::Executing,
                reason: Some("approved_plan_resume".to_owned()),
            }),
            EventPayload::TaskPlanUpdated(opend_protocol::TaskPlanPayload { plan: plan.clone() }),
        ];
        if let Some(step) = first_pending_step(&plan) {
            payloads.push(EventPayload::PlanStepStarted(PlanStepStatusPayload {
                run_id: run_id.clone(),
                plan_id: plan.id.clone(),
                plan_revision: plan.revision,
                step_id: step.step_id.clone(),
                status: TaskPlanStatus::Running,
                evidence: vec!["approved_plan_execution_started".to_owned()],
            }));
        }
        (plan, payloads)
    }

    pub(crate) fn current_step_context(
        &self,
        session: &Session,
        run_id: &RunId,
    ) -> Option<CurrentPlanStepContext> {
        let cursor = self.current_execution_cursor(session, run_id)?;
        let step = cursor.step;
        Some(CurrentPlanStepContext {
            plan_id: cursor.plan_id,
            plan_revision: cursor.plan_revision,
            plan_goal: cursor.plan_goal,
            step_id: step.step_id,
            title: step.title,
            kind: step.kind,
            risk: step.risk,
            target_refs: step.target_refs,
            allowed_tool_groups: step.allowed_tool_groups,
            forbidden_tool_groups: step.forbidden_tool_groups,
            allowed_capability_tags: step.allowed_capability_tags,
            forbidden_capability_tags: step.forbidden_capability_tags,
            expected_effects: step.expected_effects,
            checkpoint_policy: step.checkpoint_policy,
            done_when: step.done_when,
        })
    }

    pub(crate) fn current_execution_cursor(
        &self,
        session: &Session,
        run_id: &RunId,
    ) -> Option<PlanExecutionCursor> {
        let plan = active_plan_for_run(session, run_id)?;
        let step = plan
            .steps
            .iter()
            .find(|step| {
                matches!(step.status, TaskPlanStatus::Running) && is_material_execution_step(step)
            })
            .or_else(|| {
                plan.steps.iter().find(|step| {
                    matches!(step.status, TaskPlanStatus::Pending)
                        && is_material_execution_step(step)
                })
            })?;
        Some(PlanExecutionCursor {
            plan_id: plan.id.clone(),
            plan_revision: plan.revision,
            plan_goal: plan.goal.clone(),
            step: step.clone(),
        })
    }

    pub(crate) fn filter_tools_for_step(
        &self,
        tools: &[EngineActionDefinition],
        context: Option<&CurrentPlanStepContext>,
    ) -> Vec<EngineActionDefinition> {
        let Some(context) = context else {
            return tools.to_vec();
        };
        if context.allowed_tool_groups.is_empty()
            && context.forbidden_tool_groups.is_empty()
            && context.allowed_capability_tags.is_empty()
            && context.forbidden_capability_tags.is_empty()
        {
            return tools.to_vec();
        }
        tools
            .iter()
            .filter(|tool| {
                let has_capability_tags = !tool.capability_tags.is_empty();
                let capability_constraints_active = !context.allowed_capability_tags.is_empty()
                    || !context.forbidden_capability_tags.is_empty();
                let explicit_legacy_allow = !context.allowed_tool_groups.is_empty();
                if capability_constraints_active && !has_capability_tags && !explicit_legacy_allow {
                    return false;
                }
                let capability_policy_active = has_capability_tags && capability_constraints_active;
                let capability_allowed = context.allowed_capability_tags.is_empty()
                    || (!has_capability_tags && explicit_legacy_allow)
                    || tool.capability_tags.iter().any(|tag| {
                        context
                            .allowed_capability_tags
                            .iter()
                            .any(|allowed| allowed == tag)
                    });
                let capability_forbidden = has_capability_tags
                    && tool.capability_tags.iter().any(|tag| {
                        context
                            .forbidden_capability_tags
                            .iter()
                            .any(|forbidden| forbidden == tag)
                    });
                let legacy_group_allowed = if capability_policy_active {
                    true
                } else {
                    let group = legacy_tool_group(tool);
                    context.allowed_tool_groups.is_empty()
                        || context
                            .allowed_tool_groups
                            .iter()
                            .any(|allowed| allowed == group)
                };
                let legacy_group_forbidden = if capability_policy_active {
                    false
                } else {
                    let group = legacy_tool_group(tool);
                    context
                        .forbidden_tool_groups
                        .iter()
                        .any(|forbidden| forbidden == group)
                };
                capability_allowed
                    && legacy_group_allowed
                    && !capability_forbidden
                    && !legacy_group_forbidden
            })
            .cloned()
            .collect()
    }

    pub(crate) fn step_requires_tool_execution(&self, context: &CurrentPlanStepContext) -> bool {
        !matches!(
            context.kind,
            TaskPlanStepKind::Clarify | TaskPlanStepKind::Report
        )
    }

    pub(crate) fn enrich_step(
        &self,
        mut step: TaskPlanStep,
        task: &TaskCompilation,
        runtime_decision: &crate::RuntimeDecision,
    ) -> TaskPlanStep {
        if matches!(step.kind, TaskPlanStepKind::Other) {
            step.kind = infer_step_kind(&step.title, task, runtime_decision);
        }
        if matches!(step.risk, TaskPlanStepRisk::Unknown) {
            step.risk = infer_step_risk(step.kind, task, runtime_decision);
        }
        if step.target_refs.is_empty() && task.target.kind != TaskTargetKind::Unknown {
            step.target_refs.push(task.target.description.clone());
        }
        if step.allowed_tool_groups.is_empty() {
            step.allowed_tool_groups = default_allowed_tool_groups(step.kind);
        }
        if step.forbidden_tool_groups.is_empty() {
            step.forbidden_tool_groups = default_forbidden_tool_groups(step.kind);
        }
        if step.allowed_capability_tags.is_empty() {
            step.allowed_capability_tags = default_allowed_capability_tags(step.kind);
        }
        if step.forbidden_capability_tags.is_empty() {
            step.forbidden_capability_tags = default_forbidden_capability_tags(step.kind);
        }
        if step.expected_effects.is_empty() {
            step.expected_effects = default_expected_effects(step.kind, task);
        }
        if matches!(step.checkpoint_policy, TaskPlanCheckpointPolicy::Inherit) {
            step.checkpoint_policy = default_checkpoint_policy(step.kind, step.risk);
        }
        if step.done_when.is_empty() {
            step.done_when = default_done_when(step.kind, task);
        }
        step
    }

    pub(crate) fn replan_readiness(
        &self,
        session: &Session,
        run_id: &RunId,
        revision: u64,
    ) -> ReplanReadiness {
        let Some(previous) = active_or_pending_plan_for_run(session, run_id) else {
            return ReplanReadiness::NotReplan;
        };
        if revision <= previous.revision {
            return ReplanReadiness::NotReplan;
        }
        if previous.replans.len() >= self.max_replan_revisions_per_run {
            return ReplanReadiness::BudgetExhausted {
                message: format!(
                    "replan budget exhausted for run {} after {} revision(s)",
                    run_id.as_str(),
                    previous.replans.len()
                ),
            };
        }
        ReplanReadiness::Allowed {
            reason: "material_revision".to_owned(),
        }
    }

    pub(crate) fn prepare_replan_revision(
        &self,
        session: &Session,
        run_id: &RunId,
        plan: &mut TaskPlan,
        reason: impl Into<String>,
    ) -> Option<EventPayload> {
        let previous = active_or_pending_plan_for_run(session, run_id)?;
        if plan.revision <= previous.revision {
            return None;
        }
        let reason = reason.into();
        plan.id = previous.id.clone();
        plan.parent_revision = Some(previous.revision);
        plan.revision_reason = Some(reason.clone());
        plan.requires_reapproval = plan.approval_required;
        plan.replans = previous.replans.clone();
        plan.replans.push(TaskPlanReplanRecord {
            id: opend_protocol::ReplanId::new(),
            run_id: run_id.clone(),
            plan_id: plan.id.clone(),
            from_revision: previous.revision,
            to_revision: plan.revision,
            reason: reason.clone(),
            requires_reapproval: plan.requires_reapproval,
            created_at: chrono::Utc::now(),
        });
        Some(EventPayload::ReplanRequested(ReplanRequestedPayload {
            run_id: run_id.clone(),
            plan_id: plan.id.clone(),
            from_revision: previous.revision,
            reason,
        }))
    }

    pub(crate) fn step_started_payload(
        &self,
        run_id: &RunId,
        plan: &TaskPlan,
        step: &TaskPlanStep,
        evidence: Vec<String>,
    ) -> EventPayload {
        EventPayload::PlanStepStarted(PlanStepStatusPayload {
            run_id: run_id.clone(),
            plan_id: plan.id.clone(),
            plan_revision: plan.revision,
            step_id: step.step_id.clone(),
            status: TaskPlanStatus::Running,
            evidence,
        })
    }

    pub(crate) fn step_completed_payload(
        &self,
        run_id: &RunId,
        plan: &TaskPlan,
        step: &TaskPlanStep,
        evidence: Vec<String>,
    ) -> EventPayload {
        EventPayload::PlanStepCompleted(PlanStepStatusPayload {
            run_id: run_id.clone(),
            plan_id: plan.id.clone(),
            plan_revision: plan.revision,
            step_id: step.step_id.clone(),
            status: TaskPlanStatus::Done,
            evidence,
        })
    }

    pub(crate) fn step_instruction(&self, context: &CurrentPlanStepContext) -> String {
        let mut lines = vec![
            "You are executing an approved task plan one step at a time.".to_owned(),
            format!(
                "Current step: {} ({:?}, {:?}) - {}",
                context.step_id, context.kind, context.risk, context.title
            ),
        ];
        if !context.target_refs.is_empty() {
            lines.push(format!("Targets: {}", context.target_refs.join(", ")));
        }
        if !context.expected_effects.is_empty() {
            lines.push(format!(
                "Expected effects: {}",
                context.expected_effects.join("; ")
            ));
        }
        if !context.done_when.is_empty() {
            lines.push(format!("Done when: {}", context.done_when.join("; ")));
        }
        if !context.allowed_tool_groups.is_empty() {
            lines.push(format!(
                "Allowed tool groups for this step: {}",
                context.allowed_tool_groups.join(", ")
            ));
        }
        if !context.allowed_capability_tags.is_empty() {
            lines.push(format!(
                "Allowed capability tags for this step: {}",
                context.allowed_capability_tags.join(", ")
            ));
        }
        if !context.forbidden_tool_groups.is_empty() {
            lines.push(format!(
                "Forbidden tool groups for this step: {}",
                context.forbidden_tool_groups.join(", ")
            ));
        }
        if !context.forbidden_capability_tags.is_empty() {
            lines.push(format!(
                "Forbidden capability tags for this step: {}",
                context.forbidden_capability_tags.join(", ")
            ));
        }
        lines.push(format!(
            "Checkpoint policy: {:?}. Focus only on this step and do not claim later steps are complete.",
            context.checkpoint_policy
        ));
        lines.join("\n")
    }

    pub(crate) fn step_transition_after_tool(
        &self,
        step: &TaskPlanStep,
        call: &EngineCall,
        permission_level: &PermissionLevel,
        result: &EngineResult,
    ) -> PlanStepTransition {
        if !result.is_success() {
            return PlanStepTransition::StayRunning;
        }

        let evidence = tool_result_evidence(call, permission_level, result);
        let has_read_evidence =
            *permission_level == PermissionLevel::Read && !result.output_text().trim().is_empty();
        let has_mutation_evidence = !result.file_changes().is_empty();
        let has_command_evidence = result.command_output().is_some_and(command_succeeded);

        let complete = match step.kind {
            TaskPlanStepKind::Clarify => false,
            TaskPlanStepKind::Inspect | TaskPlanStepKind::Plan => has_read_evidence,
            TaskPlanStepKind::Modify => has_mutation_evidence,
            TaskPlanStepKind::Command => {
                *permission_level == PermissionLevel::Execute && has_command_evidence
            }
            TaskPlanStepKind::Verify => {
                has_command_evidence || has_read_evidence || has_mutation_evidence
            }
            TaskPlanStepKind::Report => false,
            TaskPlanStepKind::Other => {
                has_read_evidence || has_mutation_evidence || has_command_evidence
            }
        };

        if complete {
            PlanStepTransition::Complete { evidence }
        } else {
            PlanStepTransition::StayRunning
        }
    }

    pub(crate) fn step_payloads_after_tool(
        &self,
        session: &Session,
        run_id: &RunId,
        call: &EngineCall,
        permission_level: &PermissionLevel,
        result: &EngineResult,
    ) -> Vec<EventPayload> {
        let Some(plan) = active_plan_for_run(session, run_id) else {
            return Vec::new();
        };
        if plan.status != TaskPlanLifecycleStatus::Running {
            return Vec::new();
        }
        let Some(step) = plan
            .steps
            .iter()
            .find(|step| matches!(step.status, TaskPlanStatus::Running))
            .or_else(|| {
                plan.steps
                    .iter()
                    .find(|step| matches!(step.status, TaskPlanStatus::Pending))
            })
            .cloned()
        else {
            return Vec::new();
        };

        let transition = self.step_transition_after_tool(&step, call, permission_level, result);
        let mut payloads = Vec::new();
        if matches!(step.status, TaskPlanStatus::Pending) {
            payloads.push(self.step_started_payload(
                run_id,
                plan,
                &step,
                vec![format!("tool:{}:step_started", call.name)],
            ));
        }
        if let PlanStepTransition::Complete { evidence } = transition {
            payloads.push(self.step_completed_payload(run_id, plan, &step, evidence));
            if let Some(next_step) = plan
                .steps
                .iter()
                .find(|candidate| {
                    candidate.id > step.id && matches!(candidate.status, TaskPlanStatus::Pending)
                })
                .cloned()
            {
                payloads.push(self.step_started_payload(
                    run_id,
                    plan,
                    &next_step,
                    vec![format!("previous_step_completed:{}", step.step_id)],
                ));
            }
        }
        payloads
    }

    pub(crate) fn verified_completion_step_payloads(
        &self,
        run_id: &RunId,
        plan: &TaskPlan,
        evidence: Vec<String>,
    ) -> Vec<EventPayload> {
        let Some(step) = plan
            .steps
            .iter()
            .find(|step| {
                matches!(step.status, TaskPlanStatus::Running)
                    && matches!(
                        step.kind,
                        TaskPlanStepKind::Verify | TaskPlanStepKind::Report
                    )
            })
            .or_else(|| {
                plan.steps.iter().find(|step| {
                    matches!(step.status, TaskPlanStatus::Pending)
                        && matches!(
                            step.kind,
                            TaskPlanStepKind::Verify | TaskPlanStepKind::Report
                        )
                })
            })
        else {
            return Vec::new();
        };

        let mut payloads = Vec::new();
        if matches!(step.status, TaskPlanStatus::Pending) {
            payloads.push(self.step_started_payload(
                run_id,
                plan,
                step,
                vec!["verification_step_started".to_owned()],
            ));
        }
        payloads.push(self.step_completed_payload(run_id, plan, step, evidence));
        payloads
    }

    pub(crate) fn verify_completion(
        &self,
        session: &Session,
        run_id: &RunId,
        evidence: &PlanVerificationEvidence,
    ) -> PlanVerificationDecision {
        let Some(plan) = active_plan_for_run(session, run_id) else {
            return PlanVerificationDecision::NotActive;
        };
        if plan.status != TaskPlanLifecycleStatus::Running {
            return PlanVerificationDecision::NotActive;
        }
        let has_required_evidence = has_required_verification_evidence(evidence);
        if !has_required_evidence {
            return PlanVerificationDecision::Failed {
                reason: missing_verification_evidence_reason(evidence),
            };
        }
        if let Some(reason) = unresolved_step_reason(plan, evidence) {
            return PlanVerificationDecision::Failed { reason };
        }
        let mut verification_evidence = evidence.notes.clone();
        if evidence.is_explicit_blocker {
            verification_evidence.push("explicit_blocker_verified".to_owned());
        } else if evidence_has_mutation_acceptance(evidence) {
            verification_evidence.push("mutation_evidence_present".to_owned());
        } else if evidence_has_artifact_acceptance(evidence) {
            verification_evidence.push("artifact_ref_present".to_owned());
        } else if evidence_has_worker_output_acceptance(evidence) {
            verification_evidence.push("worker_output_present".to_owned());
        } else if evidence_has_web_acceptance(evidence) {
            verification_evidence.push("web_evidence_present".to_owned());
        } else if evidence_has_read_acceptance(evidence) {
            verification_evidence.push("read_evidence_present".to_owned());
        } else if evidence.has_tool_evidence {
            verification_evidence.push("tool_evidence_present".to_owned());
        }
        if verification_evidence.is_empty() {
            verification_evidence.push("final_response_verified".to_owned());
        }
        PlanVerificationDecision::Verified {
            evidence: verification_evidence,
        }
    }

    pub(crate) fn resolve_verification_failure(
        &self,
        session: &Session,
        run_id: &RunId,
        reason: impl Into<String>,
    ) -> VerificationFailureResolution {
        let reason = reason.into();
        let Some(previous) = active_plan_for_run(session, run_id) else {
            return VerificationFailureResolution::Fail { message: reason };
        };
        let next_revision = previous.revision.saturating_add(1);
        if next_revision <= previous.revision {
            return VerificationFailureResolution::BudgetExhausted {
                message: format!(
                    "replan revision budget exhausted for run {} at revision {}",
                    run_id.as_str(),
                    previous.revision
                ),
            };
        }
        match self.replan_readiness(session, run_id, next_revision) {
            ReplanReadiness::BudgetExhausted { message } => {
                VerificationFailureResolution::BudgetExhausted { message }
            }
            ReplanReadiness::NotReplan => VerificationFailureResolution::Fail { message: reason },
            ReplanReadiness::Allowed { .. } => {
                let mut plan = verification_replan(previous, next_revision, &reason);
                let Some(replan_payload) =
                    self.prepare_replan_revision(session, run_id, &mut plan, reason.clone())
                else {
                    return VerificationFailureResolution::Fail { message: reason };
                };
                let payloads = vec![
                    EventPayload::TaskRunStatusChanged(TaskRunStatusChangedPayload {
                        run_id: run_id.clone(),
                        previous_status: TaskRunStatus::Verifying,
                        status: TaskRunStatus::Replanning,
                        reason: Some(reason.clone()),
                    }),
                    replan_payload,
                    EventPayload::TaskPlanCreated(TaskPlanPayload { plan: plan.clone() }),
                    EventPayload::TaskRunStatusChanged(TaskRunStatusChangedPayload {
                        run_id: run_id.clone(),
                        previous_status: TaskRunStatus::Replanning,
                        status: TaskRunStatus::AwaitingPlanApproval,
                        reason: Some("verification_replan_requires_approval".to_owned()),
                    }),
                    EventPayload::PlanApprovalRequested(PlanApprovalRequestedPayload {
                        run_id: run_id.clone(),
                        plan_id: plan.id.clone(),
                        plan_revision: plan.revision,
                    }),
                ];
                VerificationFailureResolution::Replan { payloads }
            }
        }
    }
}

fn active_plan_for_run<'a>(session: &'a Session, run_id: &RunId) -> Option<&'a TaskPlan> {
    let plan = session.plan.as_ref()?;
    plan.run_id
        .as_ref()
        .is_some_and(|plan_run_id| plan_run_id == run_id)
        .then_some(plan)
}

fn active_or_pending_plan_for_run<'a>(
    session: &'a Session,
    run_id: &RunId,
) -> Option<&'a TaskPlan> {
    let plan = session.plan.as_ref()?;
    match plan.run_id.as_ref() {
        Some(plan_run_id) if plan_run_id == run_id => Some(plan),
        None if matches!(
            plan.status,
            TaskPlanLifecycleStatus::AwaitingApproval | TaskPlanLifecycleStatus::Blocked
        ) =>
        {
            Some(plan)
        }
        _ => None,
    }
}

fn first_pending_step(plan: &TaskPlan) -> Option<&TaskPlanStep> {
    plan.steps.iter().find(|step| {
        matches!(step.status, TaskPlanStatus::Pending) && is_material_execution_step(step)
    })
}

fn is_material_execution_step(step: &TaskPlanStep) -> bool {
    step.kind != TaskPlanStepKind::Clarify
}

fn command_succeeded(command: &opend_protocol::CommandOutput) -> bool {
    !command.timed_out && matches!(command.exit_code, None | Some(0))
}

fn tool_result_evidence(
    call: &EngineCall,
    permission_level: &PermissionLevel,
    result: &EngineResult,
) -> Vec<String> {
    let mut evidence = vec![format!("tool:{}:success", call.name)];
    match permission_level {
        PermissionLevel::Read => evidence.push("read_evidence_recorded".to_owned()),
        PermissionLevel::Write => evidence.push("write_tool_executed".to_owned()),
        PermissionLevel::Execute => evidence.push("execute_tool_executed".to_owned()),
    }
    let file_changes = result.file_changes();
    if !file_changes.is_empty() {
        let paths = file_changes
            .iter()
            .map(|change| change.path.as_str())
            .take(4)
            .collect::<Vec<_>>()
            .join(", ");
        evidence.push(format!("file_changes:{}:{paths}", file_changes.len()));
    }
    if let Some(command) = result.command_output() {
        evidence.push(format!(
            "command_exit:{}",
            command
                .exit_code
                .map(|code| code.to_string())
                .unwrap_or_else(|| "unknown".to_owned())
        ));
        if command.timed_out {
            evidence.push("command_timed_out".to_owned());
        }
    }
    evidence
}

fn unresolved_step_reason(plan: &TaskPlan, evidence: &PlanVerificationEvidence) -> Option<String> {
    let final_response_present = evidence
        .final_response
        .as_deref()
        .is_some_and(|content| !content.trim().is_empty());
    for step in plan.steps.iter().filter(|step| {
        matches!(
            step.status,
            TaskPlanStatus::Pending | TaskPlanStatus::Running
        ) && is_material_execution_step(step)
    }) {
        match step.kind {
            TaskPlanStepKind::Report if final_response_present => continue,
            TaskPlanStepKind::Verify if verify_step_is_satisfied(evidence) => continue,
            TaskPlanStepKind::Modify
                if !evidence.has_mutation_evidence
                    && !evidence_has_mutation_acceptance(evidence)
                    && !evidence.is_explicit_blocker =>
            {
                return Some(format!(
                    "plan step {} ({}) is still {:?} without required mutation evidence",
                    step.step_id, step.title, step.status
                ));
            }
            _ => {
                return Some(format!(
                    "plan step {} ({}) is still {:?} without required evidence",
                    step.step_id, step.title, step.status
                ));
            }
        }
    }
    None
}

fn has_required_verification_evidence(evidence: &PlanVerificationEvidence) -> bool {
    if let Some(contract) = evidence.intent_contract.as_ref() {
        let required_evidence = contract
            .required_evidence_kinds
            .iter()
            .copied()
            .filter(|kind| *kind != RequiredEvidenceKind::ExplicitBlocker)
            .collect::<Vec<_>>();
        if required_evidence.is_empty() {
            return direct_answer_allowed(contract)
                || (tool_backed_completion_allowed(contract) && evidence.has_tool_evidence)
                || (evidence.is_explicit_blocker && explicit_blocker_allowed(contract));
        }
        if required_evidence
            .iter()
            .all(|kind| evidence_satisfies_requirement(evidence, *kind))
        {
            return true;
        }
        return evidence.is_explicit_blocker
            && explicit_blocker_allowed(contract)
            && required_evidence
                .iter()
                .all(|kind| blocker_can_satisfy_requirement(evidence, *kind));
    }
    evidence.has_tool_evidence
        || evidence.has_mutation_evidence
        || evidence
            .final_response
            .as_deref()
            .is_some_and(|content| !content.trim().is_empty())
}

fn missing_verification_evidence_reason(evidence: &PlanVerificationEvidence) -> String {
    evidence
        .intent_contract
        .as_ref()
        .map(|contract| {
            let required = contract
                .required_evidence_kinds
                .iter()
                .filter_map(|kind| match kind {
                    RequiredEvidenceKind::ProjectRead => Some("read evidence"),
                    RequiredEvidenceKind::ProjectMutation => Some("mutation evidence"),
                    RequiredEvidenceKind::CommandResult => Some("command result evidence"),
                    RequiredEvidenceKind::WebEvidence => Some("web evidence"),
                    RequiredEvidenceKind::DataRefinement => Some("data refinement evidence"),
                    RequiredEvidenceKind::DocumentArtifact => Some("document artifact evidence"),
                    RequiredEvidenceKind::ImageArtifact => Some("image artifact evidence"),
                    RequiredEvidenceKind::WorkerOutput => Some("worker output evidence"),
                    RequiredEvidenceKind::VerificationResult => Some("verification result"),
                    RequiredEvidenceKind::ExplicitBlocker => None,
                })
                .collect::<Vec<_>>();
            if required.is_empty() {
                "verification did not find final response or required contract evidence".to_owned()
            } else {
                format!(
                    "verification did not find final response or required {}",
                    required.join(", ")
                )
            }
        })
        .unwrap_or_else(|| "verification did not find final response or tool evidence".to_owned())
}

fn verify_step_is_satisfied(evidence: &PlanVerificationEvidence) -> bool {
    if let Some(contract) = evidence.intent_contract.as_ref() {
        let required_evidence = contract
            .required_evidence_kinds
            .iter()
            .copied()
            .filter(|kind| *kind != RequiredEvidenceKind::ExplicitBlocker)
            .collect::<Vec<_>>();
        if required_evidence.is_empty() {
            return direct_answer_allowed(contract)
                || (tool_backed_completion_allowed(contract) && evidence.has_tool_evidence)
                || (evidence.is_explicit_blocker && explicit_blocker_allowed(contract));
        }
        if required_evidence
            .iter()
            .all(|kind| evidence_satisfies_requirement(evidence, *kind))
        {
            return true;
        }
        return evidence.is_explicit_blocker
            && explicit_blocker_allowed(contract)
            && required_evidence
                .iter()
                .all(|kind| blocker_can_satisfy_requirement(evidence, *kind));
    }
    evidence.has_tool_evidence || evidence.has_mutation_evidence
}

fn evidence_satisfies_requirement(
    evidence: &PlanVerificationEvidence,
    requirement: RequiredEvidenceKind,
) -> bool {
    match requirement {
        RequiredEvidenceKind::ProjectRead => evidence_has_read_acceptance(evidence),
        RequiredEvidenceKind::ProjectMutation => {
            evidence_has_mutation_acceptance(evidence) || evidence.has_mutation_evidence
        }
        RequiredEvidenceKind::CommandResult => evidence_has_command_acceptance(evidence),
        RequiredEvidenceKind::WebEvidence => evidence_has_web_acceptance(evidence),
        RequiredEvidenceKind::DataRefinement => evidence_has_data_refinement_acceptance(evidence),
        RequiredEvidenceKind::DocumentArtifact | RequiredEvidenceKind::ImageArtifact => {
            evidence_has_artifact_acceptance(evidence)
        }
        RequiredEvidenceKind::WorkerOutput => evidence_has_worker_output_acceptance(evidence),
        RequiredEvidenceKind::VerificationResult => evidence_has_verification_result(evidence),
        RequiredEvidenceKind::ExplicitBlocker => evidence.is_explicit_blocker,
    }
}

fn blocker_can_satisfy_requirement(
    evidence: &PlanVerificationEvidence,
    requirement: RequiredEvidenceKind,
) -> bool {
    match requirement {
        RequiredEvidenceKind::ProjectRead
        | RequiredEvidenceKind::WebEvidence
        | RequiredEvidenceKind::DataRefinement
        | RequiredEvidenceKind::DocumentArtifact
        | RequiredEvidenceKind::ImageArtifact => {
            evidence.completed_tool_calls > 0 || evidence.has_tool_evidence
        }
        RequiredEvidenceKind::WorkerOutput => true,
        RequiredEvidenceKind::CommandResult | RequiredEvidenceKind::VerificationResult => true,
        RequiredEvidenceKind::ProjectMutation | RequiredEvidenceKind::ExplicitBlocker => true,
    }
}

fn tool_backed_completion_allowed(contract: &RuntimeIntentContract) -> bool {
    contract
        .allowed_final_modes
        .contains(&AllowedFinalMode::ToolBackedCompletion)
}

fn evidence_has_read_acceptance(evidence: &PlanVerificationEvidence) -> bool {
    evidence
        .satisfied_criteria
        .iter()
        .any(|criterion| criterion == "read_evidence_present")
}

fn evidence_has_web_acceptance(evidence: &PlanVerificationEvidence) -> bool {
    evidence
        .satisfied_criteria
        .iter()
        .any(|criterion| criterion == "web_citable_source_present")
}

fn evidence_has_data_refinement_acceptance(evidence: &PlanVerificationEvidence) -> bool {
    evidence
        .satisfied_criteria
        .iter()
        .any(|criterion| criterion == "data_refinement_present")
}

fn evidence_has_mutation_acceptance(evidence: &PlanVerificationEvidence) -> bool {
    evidence.satisfied_criteria.iter().any(|criterion| {
        criterion == "run_mutation_evidence_traceable"
            || criterion == "file_change_evidence_present"
    })
}

fn evidence_has_command_acceptance(evidence: &PlanVerificationEvidence) -> bool {
    evidence
        .satisfied_criteria
        .iter()
        .any(|criterion| criterion == "command_output_exit_code_present")
}

fn evidence_has_artifact_acceptance(evidence: &PlanVerificationEvidence) -> bool {
    evidence
        .satisfied_criteria
        .iter()
        .any(|criterion| criterion == "artifact_ref_present")
}

fn evidence_has_worker_output_acceptance(evidence: &PlanVerificationEvidence) -> bool {
    evidence
        .satisfied_criteria
        .iter()
        .any(|criterion| criterion == "worker_output_present")
}

fn evidence_has_verification_result(evidence: &PlanVerificationEvidence) -> bool {
    !evidence.satisfied_criteria.is_empty()
}

fn direct_answer_allowed(contract: &RuntimeIntentContract) -> bool {
    contract
        .allowed_final_modes
        .contains(&AllowedFinalMode::DirectAnswerWithoutTool)
}

fn explicit_blocker_allowed(contract: &RuntimeIntentContract) -> bool {
    contract
        .allowed_final_modes
        .contains(&AllowedFinalMode::ExplicitBlocker)
}

fn verification_replan(previous: &TaskPlan, revision: u64, reason: &str) -> TaskPlan {
    let mut plan = previous.clone();
    plan.revision = revision;
    plan.status = TaskPlanLifecycleStatus::AwaitingApproval;
    plan.approval_required = true;
    plan.requires_reapproval = true;
    plan.approved_by_user = false;
    plan.approved_at = None;
    plan.clarification = None;
    plan.updated_at = chrono::Utc::now();
    for step in &mut plan.steps {
        if !matches!(step.status, TaskPlanStatus::Done) {
            step.status = TaskPlanStatus::Pending;
        }
    }
    let has_pending_verification = plan.steps.iter().any(|step| {
        matches!(step.status, TaskPlanStatus::Pending)
            && matches!(step.kind, TaskPlanStepKind::Verify)
    });
    if !has_pending_verification {
        let step_id = plan
            .steps
            .iter()
            .map(|step| step.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        plan.steps.push(verification_replan_step(step_id, reason));
    }
    plan
}

fn verification_replan_step(id: u64, reason: &str) -> TaskPlanStep {
    let mut step = TaskPlanStep::new(
        id,
        "Gather missing verification evidence",
        TaskPlanStatus::Pending,
    );
    step.kind = TaskPlanStepKind::Verify;
    step.risk = TaskPlanStepRisk::Medium;
    step.allowed_tool_groups = vec![
        "file_read".to_owned(),
        "search".to_owned(),
        "command".to_owned(),
        "git".to_owned(),
    ];
    step.forbidden_tool_groups = vec!["file_write".to_owned(), "plugin".to_owned()];
    step.allowed_capability_tags = vec![
        "project.read".to_owned(),
        "web.search".to_owned(),
        "web.fetch".to_owned(),
        "command.execute".to_owned(),
    ];
    step.forbidden_capability_tags = vec!["project.write".to_owned(), "plugin.call".to_owned()];
    step.expected_effects = vec!["verification_evidence_recorded".to_owned()];
    step.checkpoint_policy = TaskPlanCheckpointPolicy::Optional;
    step.done_when = vec![
        format!("verification blocker is resolved: {reason}"),
        "required completion evidence is recorded".to_owned(),
    ];
    step
}

fn infer_step_kind(
    title: &str,
    task: &TaskCompilation,
    runtime_decision: &crate::RuntimeDecision,
) -> TaskPlanStepKind {
    let title = title.to_ascii_lowercase();
    if title.contains("clarif")
        || title.contains("ask user")
        || title.contains("user confirmation")
        || title.contains("confirm with user")
        || title.contains("向用户确认")
        || title.contains("用户确认")
        || title.contains("补充确认")
    {
        return TaskPlanStepKind::Clarify;
    }
    if title.contains("inspect")
        || title.contains("diagnos")
        || title.contains("research")
        || title.contains("collect")
        || title.contains("read")
        || title.contains("confirm")
        || title.contains("确认")
    {
        return TaskPlanStepKind::Inspect;
    }
    if title.contains("verify")
        || title.contains("test")
        || title.contains("check")
        || title.contains("review")
    {
        return TaskPlanStepKind::Verify;
    }
    if title.contains("summar") || title.contains("report") || title.contains("answer") {
        return TaskPlanStepKind::Report;
    }
    if title.contains("draft")
        || title.contains("apply")
        || title.contains("edit")
        || title.contains("implement")
        || title.contains("create")
        || task.primary_goal == crate::PrimaryGoal::Modify
    {
        return TaskPlanStepKind::Modify;
    }
    if runtime_decision.execution_graph.should_enter {
        return TaskPlanStepKind::Plan;
    }
    TaskPlanStepKind::Other
}

fn infer_step_risk(
    kind: TaskPlanStepKind,
    task: &TaskCompilation,
    runtime_decision: &crate::RuntimeDecision,
) -> TaskPlanStepRisk {
    match kind {
        TaskPlanStepKind::Modify | TaskPlanStepKind::Command => TaskPlanStepRisk::High,
        TaskPlanStepKind::Plan if runtime_decision.execution_graph.should_enter => {
            TaskPlanStepRisk::Medium
        }
        TaskPlanStepKind::Verify if task.primary_goal == crate::PrimaryGoal::Modify => {
            TaskPlanStepRisk::Medium
        }
        TaskPlanStepKind::Clarify
        | TaskPlanStepKind::Inspect
        | TaskPlanStepKind::Report
        | TaskPlanStepKind::Verify => TaskPlanStepRisk::Low,
        TaskPlanStepKind::Plan | TaskPlanStepKind::Other => TaskPlanStepRisk::Unknown,
    }
}

fn default_allowed_tool_groups(kind: TaskPlanStepKind) -> Vec<String> {
    match kind {
        TaskPlanStepKind::Clarify | TaskPlanStepKind::Report => Vec::new(),
        TaskPlanStepKind::Inspect | TaskPlanStepKind::Plan => {
            vec!["file_read".to_owned(), "search".to_owned()]
        }
        TaskPlanStepKind::Modify => vec![
            "file_read".to_owned(),
            "search".to_owned(),
            "file_write".to_owned(),
            "git".to_owned(),
        ],
        TaskPlanStepKind::Command | TaskPlanStepKind::Verify => vec![
            "file_read".to_owned(),
            "search".to_owned(),
            "command".to_owned(),
            "git".to_owned(),
        ],
        TaskPlanStepKind::Other => Vec::new(),
    }
}

fn default_forbidden_tool_groups(kind: TaskPlanStepKind) -> Vec<String> {
    match kind {
        TaskPlanStepKind::Clarify | TaskPlanStepKind::Report | TaskPlanStepKind::Inspect => {
            vec![
                "file_write".to_owned(),
                "command".to_owned(),
                "plugin".to_owned(),
            ]
        }
        _ => Vec::new(),
    }
}

fn default_allowed_capability_tags(kind: TaskPlanStepKind) -> Vec<String> {
    match kind {
        TaskPlanStepKind::Clarify | TaskPlanStepKind::Report => Vec::new(),
        TaskPlanStepKind::Inspect => {
            vec![
                capability_tag::PROJECT_READ.to_owned(),
                capability_tag::WEB_SEARCH.to_owned(),
                capability_tag::WEB_FETCH.to_owned(),
                capability_tag::WEB_FETCH_BROWSER.to_owned(),
                capability_tag::DOCUMENT_READ.to_owned(),
                capability_tag::DATA_REFINE.to_owned(),
            ]
        }
        TaskPlanStepKind::Plan => {
            vec![
                capability_tag::PROJECT_READ.to_owned(),
                capability_tag::WEB_SEARCH.to_owned(),
                capability_tag::WEB_FETCH.to_owned(),
                capability_tag::WEB_FETCH_BROWSER.to_owned(),
                capability_tag::DOCUMENT_READ.to_owned(),
                capability_tag::DATA_REFINE.to_owned(),
                capability_tag::PLUGIN_CALL.to_owned(),
                capability_tag::TOOL_DYNAMIC_MANAGE.to_owned(),
            ]
        }
        TaskPlanStepKind::Modify => vec![
            capability_tag::PROJECT_READ.to_owned(),
            capability_tag::WEB_SEARCH.to_owned(),
            capability_tag::WEB_FETCH.to_owned(),
            capability_tag::WEB_FETCH_BROWSER.to_owned(),
            capability_tag::DOCUMENT_READ.to_owned(),
            capability_tag::DATA_REFINE.to_owned(),
            capability_tag::PROJECT_WRITE_PREVIEW.to_owned(),
            capability_tag::PROJECT_WRITE.to_owned(),
        ],
        TaskPlanStepKind::Command | TaskPlanStepKind::Verify => vec![
            capability_tag::PROJECT_READ.to_owned(),
            capability_tag::WEB_SEARCH.to_owned(),
            capability_tag::WEB_FETCH.to_owned(),
            capability_tag::WEB_FETCH_BROWSER.to_owned(),
            capability_tag::DOCUMENT_READ.to_owned(),
            capability_tag::DATA_REFINE.to_owned(),
            capability_tag::COMMAND_EXECUTE.to_owned(),
        ],
        TaskPlanStepKind::Other => Vec::new(),
    }
}

fn default_forbidden_capability_tags(kind: TaskPlanStepKind) -> Vec<String> {
    match kind {
        TaskPlanStepKind::Clarify | TaskPlanStepKind::Report | TaskPlanStepKind::Inspect => {
            vec![
                capability_tag::PROJECT_WRITE.to_owned(),
                capability_tag::COMMAND_EXECUTE.to_owned(),
                capability_tag::PLUGIN_CALL.to_owned(),
            ]
        }
        _ => Vec::new(),
    }
}

fn default_expected_effects(kind: TaskPlanStepKind, task: &TaskCompilation) -> Vec<String> {
    match kind {
        TaskPlanStepKind::Clarify => vec!["collect_missing_user_input".to_owned()],
        TaskPlanStepKind::Inspect => vec!["workspace_context_collected".to_owned()],
        TaskPlanStepKind::Plan => vec!["execution_path_selected".to_owned()],
        TaskPlanStepKind::Modify => vec![format!("change_target:{}", task.target.description)],
        TaskPlanStepKind::Command => vec!["command_result_recorded".to_owned()],
        TaskPlanStepKind::Verify => vec!["verification_evidence_recorded".to_owned()],
        TaskPlanStepKind::Report => vec!["final_response_ready".to_owned()],
        TaskPlanStepKind::Other => Vec::new(),
    }
}

fn default_checkpoint_policy(
    kind: TaskPlanStepKind,
    risk: TaskPlanStepRisk,
) -> TaskPlanCheckpointPolicy {
    match (kind, risk) {
        (TaskPlanStepKind::Modify | TaskPlanStepKind::Command, TaskPlanStepRisk::High) => {
            TaskPlanCheckpointPolicy::RequiredBefore
        }
        (TaskPlanStepKind::Verify, _) => TaskPlanCheckpointPolicy::Optional,
        (TaskPlanStepKind::Clarify | TaskPlanStepKind::Inspect | TaskPlanStepKind::Report, _) => {
            TaskPlanCheckpointPolicy::NotNeeded
        }
        _ => TaskPlanCheckpointPolicy::Inherit,
    }
}

fn default_done_when(kind: TaskPlanStepKind, task: &TaskCompilation) -> Vec<String> {
    match kind {
        TaskPlanStepKind::Clarify => vec!["clarification response is recorded".to_owned()],
        TaskPlanStepKind::Inspect => vec!["relevant context is available to the run".to_owned()],
        TaskPlanStepKind::Plan => vec!["next executable path is auditable".to_owned()],
        TaskPlanStepKind::Modify => vec![task.done_when.description.clone()],
        TaskPlanStepKind::Command => vec!["command result is captured".to_owned()],
        TaskPlanStepKind::Verify => vec!["verification result is captured".to_owned()],
        TaskPlanStepKind::Report => vec!["user-facing final response is emitted".to_owned()],
        TaskPlanStepKind::Other => Vec::new(),
    }
}

// COMPAT(U1 Phase 2): legacy groups are only a fallback for untagged or
// group-only plan steps. Tagged tools should be governed by capability tags.
fn legacy_tool_group(tool: &EngineActionDefinition) -> &'static str {
    let name = tool.name.to_ascii_lowercase();
    if name.contains("git") {
        return "git";
    }
    if name.contains("search") || name.contains("grep") || name.contains("rg") {
        return "search";
    }
    if name.contains("shell") || name.contains("command") || name.contains("terminal") {
        return "command";
    }
    if name.contains("plugin") || name.contains("mcp") {
        return "plugin";
    }
    match tool.permission_level {
        PermissionLevel::Read => "file_read",
        PermissionLevel::Write => "file_write",
        PermissionLevel::Execute => "command",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        compile_runtime_intent_contract, DoneWhen, NextAction, NextActionKind, PrimaryGoal,
        TaskTarget,
    };
    use serde_json::json;

    fn tool(
        name: &str,
        permission_level: PermissionLevel,
        tags: &[&str],
    ) -> EngineActionDefinition {
        EngineActionDefinition::new(name, "", json!({"type": "object"}), permission_level)
            .with_capability_tags(tags.iter().copied())
    }

    fn context() -> CurrentPlanStepContext {
        CurrentPlanStepContext {
            plan_id: PlanId::from("plan-1"),
            plan_revision: 1,
            plan_goal: "test".to_owned(),
            step_id: "step-1".to_owned(),
            title: "test".to_owned(),
            kind: TaskPlanStepKind::Inspect,
            risk: TaskPlanStepRisk::Low,
            target_refs: Vec::new(),
            allowed_tool_groups: Vec::new(),
            forbidden_tool_groups: Vec::new(),
            allowed_capability_tags: Vec::new(),
            forbidden_capability_tags: Vec::new(),
            expected_effects: Vec::new(),
            checkpoint_policy: TaskPlanCheckpointPolicy::NotNeeded,
            done_when: Vec::new(),
        }
    }

    fn apply_default_constraints(context: &mut CurrentPlanStepContext) {
        context.allowed_tool_groups = default_allowed_tool_groups(context.kind);
        context.forbidden_tool_groups = default_forbidden_tool_groups(context.kind);
        context.allowed_capability_tags = default_allowed_capability_tags(context.kind);
        context.forbidden_capability_tags = default_forbidden_capability_tags(context.kind);
    }

    fn session_with_plan(plan: TaskPlan) -> Session {
        Session {
            id: opend_protocol::SessionId::from("session-1"),
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
            project_path: ".".to_owned(),
            messages: Vec::new(),
            usage: opend_protocol::TokenUsage::default(),
            model_name: "gpt-test".to_owned(),
            cost_usd: 0.0,
            plan: Some(plan),
            active_run_id: None,
            runs: Vec::new(),
            runtime_state: serde_json::Value::Null,
        }
    }

    fn empty_session(active_run_id: Option<RunId>) -> Session {
        Session {
            id: opend_protocol::SessionId::from("session-1"),
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
            project_path: ".".to_owned(),
            messages: Vec::new(),
            usage: opend_protocol::TokenUsage::default(),
            model_name: "gpt-test".to_owned(),
            cost_usd: 0.0,
            plan: None,
            active_run_id,
            runs: Vec::new(),
            runtime_state: serde_json::Value::Null,
        }
    }

    fn task_run(run_id: RunId, status: TaskRunStatus) -> opend_protocol::TaskRun {
        let now = chrono::Utc::now();
        opend_protocol::TaskRun {
            id: run_id,
            session_id: opend_protocol::SessionId::from("session-1"),
            mode: opend_protocol::RunMode::Plan,
            status,
            source: opend_protocol::TaskRunSource::Runtime,
            active_plan_id: None,
            approvals: Vec::new(),
            created_at: now,
            updated_at: now,
            last_event_at: Some(now),
            deadline_at: None,
            budget_summary: None,
            worker_graph: None,
            cancel_requested_at: None,
            cancel_completed_at: None,
            cancel_latency_ms: None,
        }
    }

    fn running_plan_with_replans(run_id: RunId, replan_count: usize) -> TaskPlan {
        let now = chrono::Utc::now();
        let plan_id = PlanId::from("plan-1");
        TaskPlan {
            id: plan_id.clone(),
            run_id: Some(run_id.clone()),
            mode: opend_protocol::RunMode::Plan,
            status: TaskPlanLifecycleStatus::Running,
            goal: "verify completion".to_owned(),
            summary: None,
            steps: vec![TaskPlanStep::new(
                1,
                "Verify completion",
                TaskPlanStatus::Running,
            )],
            approval_required: false,
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: false,
            replans: (0..replan_count)
                .map(|index| TaskPlanReplanRecord {
                    id: opend_protocol::ReplanId::from(format!("replan-{index}")),
                    run_id: run_id.clone(),
                    plan_id: plan_id.clone(),
                    from_revision: index as u64 + 1,
                    to_revision: index as u64 + 2,
                    reason: "verification_failed".to_owned(),
                    requires_reapproval: true,
                    created_at: now,
                })
                .collect(),
            approved_at: Some(now),
            approved_by_user: true,
            approvals: Vec::new(),
            revision: 1,
            clarification: None,
            updated_at: now,
        }
    }

    fn plan_for_run(run_id: RunId, status: TaskPlanLifecycleStatus) -> TaskPlan {
        let now = chrono::Utc::now();
        TaskPlan {
            id: PlanId::from("plan-1"),
            run_id: Some(run_id),
            mode: opend_protocol::RunMode::Plan,
            status,
            goal: "inspect README".to_owned(),
            summary: None,
            steps: vec![TaskPlanStep::new(
                1,
                "Inspect README",
                TaskPlanStatus::Pending,
            )],
            approval_required: matches!(status, TaskPlanLifecycleStatus::AwaitingApproval),
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: false,
            replans: Vec::new(),
            approved_at: None,
            approved_by_user: matches!(
                status,
                TaskPlanLifecycleStatus::Approved | TaskPlanLifecycleStatus::Running
            ),
            approvals: Vec::new(),
            revision: 1,
            clarification: None,
            updated_at: now,
        }
    }

    fn task(
        primary_goal: PrimaryGoal,
        next_action_kind: NextActionKind,
        target_kind: TaskTargetKind,
    ) -> TaskCompilation {
        TaskCompilation {
            primary_goal,
            target: TaskTarget {
                kind: target_kind,
                description: "workspace".to_owned(),
            },
            constraints: Vec::new(),
            missing_context: Vec::new(),
            evidence_requirements: Vec::new(),
            next_action: NextAction {
                kind: next_action_kind,
                description: "runtime verification".to_owned(),
            },
            allow_dynamic_tool: false,
            done_when: DoneWhen {
                description: "Verification evidence is traceable.".to_owned(),
            },
            confidence: 0.9,
            evidence: Vec::new(),
        }
    }

    fn running_verification_plan(run_id: RunId) -> TaskPlan {
        let now = chrono::Utc::now();
        let mut verify = TaskPlanStep::new(1, "Verify result", TaskPlanStatus::Running);
        verify.kind = TaskPlanStepKind::Verify;
        let mut report = TaskPlanStep::new(2, "Report result", TaskPlanStatus::Pending);
        report.kind = TaskPlanStepKind::Report;
        TaskPlan {
            id: PlanId::from("plan-1"),
            run_id: Some(run_id),
            mode: opend_protocol::RunMode::Plan,
            status: TaskPlanLifecycleStatus::Running,
            goal: "verify completion".to_owned(),
            summary: None,
            steps: vec![verify, report],
            approval_required: false,
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: false,
            replans: Vec::new(),
            approved_at: Some(now),
            approved_by_user: true,
            approvals: Vec::new(),
            revision: 1,
            clarification: None,
            updated_at: now,
        }
    }

    #[test]
    fn filter_tools_for_step_prefers_capability_tags() {
        let controller = RunController::default();
        let mut context = context();
        context.allowed_capability_tags = vec!["project.read".to_owned()];
        context.forbidden_capability_tags = vec!["project.write".to_owned()];
        let tools = vec![
            tool("custom_read", PermissionLevel::Read, &["project.read"]),
            tool("custom_write", PermissionLevel::Write, &["project.write"]),
            tool(
                "custom_command",
                PermissionLevel::Execute,
                &["command.execute"],
            ),
        ];

        let filtered = controller.filter_tools_for_step(&tools, Some(&context));

        assert_eq!(
            filtered
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["custom_read"]
        );
    }

    #[test]
    fn filter_tools_for_step_falls_back_to_group_for_untagged_tools() {
        let controller = RunController::default();
        let mut context = context();
        context.allowed_tool_groups = vec!["file_read".to_owned()];
        context.allowed_capability_tags = vec!["project.read".to_owned()];
        let tools = vec![
            EngineActionDefinition::new(
                "legacy_read",
                "",
                json!({"type": "object"}),
                PermissionLevel::Read,
            ),
            EngineActionDefinition::new(
                "legacy_write",
                "",
                json!({"type": "object"}),
                PermissionLevel::Write,
            ),
        ];

        let filtered = controller.filter_tools_for_step(&tools, Some(&context));

        assert_eq!(
            filtered
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["legacy_read"]
        );
    }

    #[test]
    fn filter_tools_for_step_blocks_untagged_tools_for_capability_only_context() {
        let controller = RunController::default();
        let mut context = context();
        context.allowed_capability_tags = vec!["project.read".to_owned()];
        let tools = vec![
            EngineActionDefinition::new(
                "legacy_read",
                "",
                json!({"type": "object"}),
                PermissionLevel::Read,
            ),
            tool("tagged_read", PermissionLevel::Read, &["project.read"]),
        ];

        let filtered = controller.filter_tools_for_step(&tools, Some(&context));

        assert_eq!(
            filtered
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["tagged_read"]
        );
    }

    #[test]
    fn filter_tools_for_step_does_not_legacy_block_tagged_read_capabilities() {
        let controller = RunController::default();
        let mut context = context();
        context.kind = TaskPlanStepKind::Inspect;
        apply_default_constraints(&mut context);
        let tools = vec![
            tool("network_fetch", PermissionLevel::Execute, &["web.fetch"]),
            EngineActionDefinition::new(
                "legacy_command",
                "",
                json!({"type": "object"}),
                PermissionLevel::Execute,
            ),
        ];

        let filtered = controller.filter_tools_for_step(&tools, Some(&context));

        assert_eq!(
            filtered
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["network_fetch"]
        );
    }

    #[test]
    fn inspect_defaults_allow_phase3_read_capabilities() {
        let controller = RunController::default();
        let mut context = context();
        context.kind = TaskPlanStepKind::Inspect;
        apply_default_constraints(&mut context);
        let tools = vec![
            tool("read_file", PermissionLevel::Read, &["project.read"]),
            tool("read_document", PermissionLevel::Read, &["document.read"]),
            tool("refine_data", PermissionLevel::Read, &["data.refine"]),
            tool(
                "preview_mutation",
                PermissionLevel::Write,
                &["project.write.preview"],
            ),
            tool("plugin_call", PermissionLevel::Execute, &["plugin.call"]),
        ];

        let filtered = controller.filter_tools_for_step(&tools, Some(&context));

        assert_eq!(
            filtered
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read_file", "read_document", "refine_data"]
        );
    }

    #[test]
    fn modify_defaults_allow_mutation_preview_capability() {
        let controller = RunController::default();
        let mut context = context();
        context.kind = TaskPlanStepKind::Modify;
        apply_default_constraints(&mut context);
        let tools = vec![
            tool(
                "preview_mutation",
                PermissionLevel::Write,
                &["project.write.preview"],
            ),
            tool("apply_mutation", PermissionLevel::Write, &["project.write"]),
            tool(
                "run_command",
                PermissionLevel::Execute,
                &["command.execute"],
            ),
        ];

        let filtered = controller.filter_tools_for_step(&tools, Some(&context));

        assert_eq!(
            filtered
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["preview_mutation", "apply_mutation"]
        );
    }

    #[test]
    fn task_run_terminal_status_predicate_keeps_blocked_cancellable() {
        assert!(task_run_status_is_terminal(TaskRunStatus::Completed));
        assert!(task_run_status_is_terminal(TaskRunStatus::Rejected));
        assert!(task_run_status_is_terminal(TaskRunStatus::Cancelled));
        assert!(task_run_status_is_terminal(TaskRunStatus::Failed));
        assert!(!task_run_status_is_terminal(TaskRunStatus::Blocked));
        assert!(!task_run_status_is_terminal(TaskRunStatus::Executing));
    }

    #[test]
    fn run_can_receive_cancel_ignores_terminal_stale_active_run() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let mut terminal_session = empty_session(Some(run_id.clone()));
        terminal_session
            .runs
            .push(task_run(run_id.clone(), TaskRunStatus::Completed));
        assert!(!controller.run_can_receive_cancel(&terminal_session, &run_id));

        let mut blocked_session = empty_session(None);
        blocked_session
            .runs
            .push(task_run(run_id.clone(), TaskRunStatus::Blocked));
        assert!(controller.run_can_receive_cancel(&blocked_session, &run_id));

        let active_without_run = empty_session(Some(run_id.clone()));
        assert!(controller.run_can_receive_cancel(&active_without_run, &run_id));
    }

    #[test]
    fn run_blockable_status_excludes_terminal_blocked_and_missing_runs() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");

        let mut executing_session = empty_session(None);
        executing_session
            .runs
            .push(task_run(run_id.clone(), TaskRunStatus::Executing));
        assert_eq!(
            controller.run_blockable_status(&executing_session, &run_id),
            Some(TaskRunStatus::Executing)
        );

        let mut blocked_session = empty_session(None);
        blocked_session
            .runs
            .push(task_run(run_id.clone(), TaskRunStatus::Blocked));
        assert_eq!(
            controller.run_blockable_status(&blocked_session, &run_id),
            None
        );

        let mut terminal_session = empty_session(None);
        terminal_session
            .runs
            .push(task_run(run_id.clone(), TaskRunStatus::Completed));
        assert_eq!(
            controller.run_blockable_status(&terminal_session, &run_id),
            None
        );

        assert_eq!(
            controller.run_blockable_status(&empty_session(None), &run_id),
            None
        );
    }

    #[test]
    fn block_task_run_payload_uses_previous_status_and_skips_terminal() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let mut executing_session = empty_session(None);
        executing_session
            .runs
            .push(task_run(run_id.clone(), TaskRunStatus::Executing));

        let payload = controller
            .block_task_run_payload(&executing_session, &run_id)
            .expect("block payload");

        assert!(matches!(
            payload,
            EventPayload::TaskRunStatusChanged(payload)
                if payload.run_id == run_id
                    && payload.previous_status == TaskRunStatus::Executing
                    && payload.status == TaskRunStatus::Blocked
                    && payload.reason.as_deref() == Some("circuit_breaker")
        ));

        let mut terminal_session = empty_session(None);
        terminal_session
            .runs
            .push(task_run(run_id.clone(), TaskRunStatus::Completed));
        assert!(controller
            .block_task_run_payload(&terminal_session, &run_id)
            .is_none());
    }

    #[test]
    fn plan_can_receive_cancel_only_allows_approved_or_running_current_plan() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");

        assert!(controller.plan_can_receive_cancel(
            &session_with_plan(plan_for_run(
                run_id.clone(),
                TaskPlanLifecycleStatus::Approved,
            )),
            &run_id,
        ));
        assert!(controller.plan_can_receive_cancel(
            &session_with_plan(plan_for_run(
                run_id.clone(),
                TaskPlanLifecycleStatus::Running,
            )),
            &run_id,
        ));
        assert!(!controller.plan_can_receive_cancel(
            &session_with_plan(plan_for_run(
                run_id.clone(),
                TaskPlanLifecycleStatus::AwaitingApproval,
            )),
            &run_id,
        ));
        assert!(!controller.plan_can_receive_cancel(
            &session_with_plan(plan_for_run(run_id.clone(), TaskPlanLifecycleStatus::Done,)),
            &run_id,
        ));
        assert!(!controller.plan_can_receive_cancel(
            &session_with_plan(plan_for_run(
                RunId::from("other-run"),
                TaskPlanLifecycleStatus::Running,
            )),
            &run_id,
        ));
        assert!(!controller.plan_can_receive_cancel(&empty_session(None), &run_id));
    }

    #[test]
    fn cancel_task_run_payload_allows_active_run_and_skips_terminal_stale_active() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");

        let payload = controller
            .cancel_task_run_payload(
                &empty_session(Some(run_id.clone())),
                &run_id,
                "stop".to_owned(),
            )
            .expect("cancel payload");
        assert!(matches!(
            payload,
            EventPayload::TaskRunCancelled(payload)
                if payload.run_id == run_id
                    && payload.status == TaskRunStatus::Cancelled
                    && payload.message.as_deref() == Some("stop")
        ));

        let mut terminal_session = empty_session(Some(run_id.clone()));
        terminal_session
            .runs
            .push(task_run(run_id.clone(), TaskRunStatus::Completed));
        assert!(controller
            .cancel_task_run_payload(&terminal_session, &run_id, "late".to_owned())
            .is_none());
    }

    #[test]
    fn fail_task_run_payloads_fail_running_steps_and_terminal_run() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let mut plan = plan_for_run(run_id.clone(), TaskPlanLifecycleStatus::Running);
        plan.steps = vec![
            TaskPlanStep::new(1, "Running step", TaskPlanStatus::Running),
            TaskPlanStep::new(2, "Pending step", TaskPlanStatus::Pending),
        ];
        let session = session_with_plan(plan);

        let payloads = controller.fail_task_run_payloads(&session, &run_id, "boom".to_owned());

        let failed_steps = payloads
            .iter()
            .filter_map(|payload| match payload {
                EventPayload::PlanStepFailed(payload) => Some(payload.step_id.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(failed_steps, vec!["step-1"]);
        assert!(matches!(
            payloads.last(),
            Some(EventPayload::TaskRunFailed(payload))
                if payload.run_id == run_id
                    && payload.status == TaskRunStatus::Failed
                    && payload.message.as_deref() == Some("boom")
        ));
    }

    #[test]
    fn clarification_block_payloads_keep_run_and_plan_context() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let mut context = context();
        context.plan_id = PlanId::from("plan-9");
        context.plan_revision = 7;
        let clarification = TaskPlanClarification {
            id: opend_protocol::ClarificationId::from("clarification-1"),
            kind: opend_protocol::TaskPlanClarificationKind::Clarification,
            submit_mode: opend_protocol::TaskPlanClarificationSubmitMode::AllRequired,
            question: "Which file?".to_owned(),
            options: Vec::new(),
            allow_free_text: true,
            items: Vec::new(),
        };

        let payloads =
            controller.clarification_block_payloads(&run_id, &context, clarification.clone());

        assert!(matches!(
            &payloads[0],
            EventPayload::TaskRunStatusChanged(payload)
                if payload.run_id == run_id
                    && payload.previous_status == TaskRunStatus::Executing
                    && payload.status == TaskRunStatus::BlockedOnClarification
                    && payload.reason.as_deref() == Some("clarification_required")
        ));
        assert!(matches!(
            &payloads[1],
            EventPayload::PlanClarificationRequested(payload)
                if payload.run_id == run_id
                    && payload.plan_id == PlanId::from("plan-9")
                    && payload.plan_revision == 7
                    && payload.clarification == clarification
        ));
    }

    #[test]
    fn step_payloads_after_tool_completes_current_step_and_starts_next() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let mut plan = plan_for_run(run_id.clone(), TaskPlanLifecycleStatus::Running);
        let mut inspect = TaskPlanStep::new(1, "Inspect README", TaskPlanStatus::Pending);
        inspect.kind = TaskPlanStepKind::Inspect;
        let mut modify = TaskPlanStep::new(2, "Apply changes", TaskPlanStatus::Pending);
        modify.kind = TaskPlanStepKind::Modify;
        plan.steps = vec![inspect, modify];
        let session = session_with_plan(plan);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-1"),
            name: "read_file".to_owned(),
            arguments: json!({"path": "README.md"}),
        };

        let payloads = controller.step_payloads_after_tool(
            &session,
            &run_id,
            &call,
            &PermissionLevel::Read,
            &EngineResult::ok("README contents"),
        );

        let step_events = payloads
            .iter()
            .filter_map(|payload| match payload {
                EventPayload::PlanStepStarted(payload) => {
                    Some(("started", payload.step_id.as_str()))
                }
                EventPayload::PlanStepCompleted(payload) => {
                    Some(("completed", payload.step_id.as_str()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            step_events,
            vec![
                ("started", "step-1"),
                ("completed", "step-1"),
                ("started", "step-2"),
            ]
        );
        assert!(matches!(
            &payloads[1],
            EventPayload::PlanStepCompleted(payload)
                if payload.evidence.contains(&"tool:read_file:success".to_owned())
                    && payload.evidence.contains(&"read_evidence_recorded".to_owned())
        ));
    }

    #[test]
    fn verified_completion_step_payloads_start_and_complete_pending_verify_step() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let mut plan = plan_for_run(run_id.clone(), TaskPlanLifecycleStatus::Running);
        let mut verify = TaskPlanStep::new(1, "Verify result", TaskPlanStatus::Pending);
        verify.kind = TaskPlanStepKind::Verify;
        plan.steps = vec![verify];

        let payloads = controller.verified_completion_step_payloads(
            &run_id,
            &plan,
            vec!["final_response_verified".to_owned()],
        );

        let step_events = payloads
            .iter()
            .filter_map(|payload| match payload {
                EventPayload::PlanStepStarted(payload) => Some((
                    "started",
                    payload.step_id.as_str(),
                    payload.evidence.clone(),
                )),
                EventPayload::PlanStepCompleted(payload) => Some((
                    "completed",
                    payload.step_id.as_str(),
                    payload.evidence.clone(),
                )),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            step_events,
            vec![
                (
                    "started",
                    "step-1",
                    vec!["verification_step_started".to_owned()]
                ),
                (
                    "completed",
                    "step-1",
                    vec!["final_response_verified".to_owned()]
                ),
            ]
        );
    }

    #[test]
    fn verify_completion_rejects_modify_without_mutation_acceptance() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let session = session_with_plan(running_verification_plan(run_id.clone()));
        let task = task(
            PrimaryGoal::Modify,
            NextActionKind::ModifyWorkspace,
            TaskTargetKind::File,
        );

        let decision = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: true,
                has_mutation_evidence: false,
                completed_tool_calls: 1,
                satisfied_criteria: vec!["read_evidence_present".to_owned()],
                intent_contract: Some(compile_runtime_intent_contract(&task, None)),
                is_explicit_blocker: false,
                final_response: Some("I inspected the repo and found the issue.".to_owned()),
                notes: Vec::new(),
            },
        );

        assert!(matches!(
            decision,
            PlanVerificationDecision::Failed { reason }
                if reason.contains("mutation evidence")
        ));
    }

    #[test]
    fn verify_completion_requires_command_acceptance_for_code_modify() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let session = session_with_plan(running_verification_plan(run_id.clone()));
        let task = task(
            PrimaryGoal::Modify,
            NextActionKind::ModifyWorkspace,
            TaskTargetKind::Code,
        );

        let missing_command = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: true,
                has_mutation_evidence: true,
                completed_tool_calls: 1,
                satisfied_criteria: vec!["file_change_evidence_present".to_owned()],
                intent_contract: Some(compile_runtime_intent_contract(&task, None)),
                is_explicit_blocker: false,
                final_response: Some("I updated the code.".to_owned()),
                notes: Vec::new(),
            },
        );
        assert!(matches!(
            missing_command,
            PlanVerificationDecision::Failed { reason }
                if reason.contains("command result evidence")
        ));

        let with_command = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: true,
                has_mutation_evidence: true,
                completed_tool_calls: 2,
                satisfied_criteria: vec![
                    "file_change_evidence_present".to_owned(),
                    "command_output_exit_code_present".to_owned(),
                ],
                intent_contract: Some(compile_runtime_intent_contract(&task, None)),
                is_explicit_blocker: false,
                final_response: Some("I updated the code and verification passed.".to_owned()),
                notes: Vec::new(),
            },
        );
        assert!(matches!(
            with_command,
            PlanVerificationDecision::Verified { evidence }
                if evidence.contains(&"mutation_evidence_present".to_owned())
        ));
    }

    #[test]
    fn verify_completion_requires_worker_output_when_contract_requires_it() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let session = session_with_plan(running_verification_plan(run_id.clone()));
        let task = task(
            PrimaryGoal::Understand,
            NextActionKind::Diagnose,
            TaskTargetKind::Project,
        );
        let mut contract = compile_runtime_intent_contract(&task, None);
        contract.required_evidence_kinds = vec![
            RequiredEvidenceKind::WorkerOutput,
            RequiredEvidenceKind::VerificationResult,
            RequiredEvidenceKind::ExplicitBlocker,
        ];
        contract.allowed_final_modes = vec![
            AllowedFinalMode::ToolBackedCompletion,
            AllowedFinalMode::ExplicitBlocker,
        ];

        let missing_worker = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: true,
                has_mutation_evidence: false,
                completed_tool_calls: 1,
                satisfied_criteria: vec!["engine_result_status_ok".to_owned()],
                intent_contract: Some(contract.clone()),
                is_explicit_blocker: false,
                final_response: Some("Worker analysis is ready.".to_owned()),
                notes: Vec::new(),
            },
        );
        assert!(matches!(
            missing_worker,
            PlanVerificationDecision::Failed { reason }
                if reason.contains("worker output evidence")
        ));

        let with_worker = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: true,
                has_mutation_evidence: false,
                completed_tool_calls: 1,
                satisfied_criteria: vec![
                    "worker_output_present".to_owned(),
                    "engine_result_status_ok".to_owned(),
                ],
                intent_contract: Some(contract),
                is_explicit_blocker: false,
                final_response: Some("Worker analysis is ready.".to_owned()),
                notes: Vec::new(),
            },
        );
        assert!(matches!(
            with_worker,
            PlanVerificationDecision::Verified { evidence }
                if evidence.contains(&"worker_output_present".to_owned())
        ));
    }

    #[test]
    fn verify_completion_requires_web_acceptance_for_fresh_external_queries() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let session = session_with_plan(running_verification_plan(run_id.clone()));
        let task = task(
            PrimaryGoal::Understand,
            NextActionKind::InspectWorkspace,
            TaskTargetKind::ExternalCapability,
        );

        let decision = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: true,
                has_mutation_evidence: false,
                completed_tool_calls: 1,
                satisfied_criteria: vec!["read_evidence_present".to_owned()],
                intent_contract: Some(compile_runtime_intent_contract(&task, None)),
                is_explicit_blocker: false,
                final_response: Some(
                    "I found a source, but it was not a citable web fetch.".to_owned(),
                ),
                notes: Vec::new(),
            },
        );

        assert!(matches!(
            decision,
            PlanVerificationDecision::Failed { reason }
                if reason.contains("web evidence")
        ));
    }

    #[test]
    fn verify_completion_requires_data_refinement_for_fresh_external_queries() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let session = session_with_plan(running_verification_plan(run_id.clone()));
        let task = task(
            PrimaryGoal::Understand,
            NextActionKind::InspectWorkspace,
            TaskTargetKind::ExternalCapability,
        );

        let decision = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: true,
                has_mutation_evidence: false,
                completed_tool_calls: 1,
                satisfied_criteria: vec![
                    "read_evidence_present".to_owned(),
                    "web_citable_source_present".to_owned(),
                    "engine_result_status_ok".to_owned(),
                ],
                intent_contract: Some(compile_runtime_intent_contract(&task, None)),
                is_explicit_blocker: false,
                final_response: Some("I found current pricing.".to_owned()),
                notes: Vec::new(),
            },
        );

        assert!(matches!(
            decision,
            PlanVerificationDecision::Failed { reason }
                if reason.contains("data refinement evidence")
        ));
    }

    #[test]
    fn verify_completion_requires_read_acceptance_for_project_diagnosis() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let session = session_with_plan(running_verification_plan(run_id.clone()));
        let task = task(
            PrimaryGoal::Understand,
            NextActionKind::Diagnose,
            TaskTargetKind::Code,
        );

        let decision = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: true,
                has_mutation_evidence: false,
                completed_tool_calls: 1,
                satisfied_criteria: Vec::new(),
                intent_contract: Some(compile_runtime_intent_contract(&task, None)),
                is_explicit_blocker: false,
                final_response: Some(
                    "I ran a command, but did not inspect the project.".to_owned(),
                ),
                notes: Vec::new(),
            },
        );

        assert!(matches!(
            decision,
            PlanVerificationDecision::Failed { reason }
                if reason.contains("read evidence")
        ));
    }

    #[test]
    fn verify_completion_accepts_read_acceptance_for_project_diagnosis() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let session = session_with_plan(running_verification_plan(run_id.clone()));
        let task = task(
            PrimaryGoal::Understand,
            NextActionKind::Diagnose,
            TaskTargetKind::Code,
        );

        let decision = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: true,
                has_mutation_evidence: false,
                completed_tool_calls: 1,
                satisfied_criteria: vec!["read_evidence_present".to_owned()],
                intent_contract: Some(compile_runtime_intent_contract(&task, None)),
                is_explicit_blocker: false,
                final_response: Some("I inspected the relevant project files.".to_owned()),
                notes: Vec::new(),
            },
        );

        assert!(matches!(
            decision,
            PlanVerificationDecision::Verified { evidence }
                if evidence.contains(&"read_evidence_present".to_owned())
        ));
    }

    #[test]
    fn verify_completion_accepts_explicit_blocker_when_contract_allows_it() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let session = session_with_plan(running_verification_plan(run_id.clone()));
        let task = task(
            PrimaryGoal::Modify,
            NextActionKind::ModifyWorkspace,
            TaskTargetKind::File,
        );

        let decision = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: false,
                has_mutation_evidence: false,
                completed_tool_calls: 0,
                satisfied_criteria: Vec::new(),
                intent_contract: Some(compile_runtime_intent_contract(&task, None)),
                is_explicit_blocker: true,
                final_response: Some(
                    "Blocked: cannot modify because the target file is missing.".to_owned(),
                ),
                notes: Vec::new(),
            },
        );

        assert!(matches!(
            decision,
            PlanVerificationDecision::Verified { evidence }
                if evidence.contains(&"explicit_blocker_verified".to_owned())
        ));
    }

    #[test]
    fn verify_completion_rejects_extend_text_without_explicit_blocker_or_direct_answer_mode() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let session = session_with_plan(running_verification_plan(run_id.clone()));
        let task = task(
            PrimaryGoal::Extend,
            NextActionKind::ResearchCapabilityGap,
            TaskTargetKind::ExternalCapability,
        );

        let decision = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: false,
                has_mutation_evidence: false,
                completed_tool_calls: 0,
                satisfied_criteria: Vec::new(),
                intent_contract: Some(compile_runtime_intent_contract(&task, None)),
                is_explicit_blocker: false,
                final_response: Some("Capability research summary.".to_owned()),
                notes: Vec::new(),
            },
        );

        assert!(matches!(
            decision,
            PlanVerificationDecision::Failed { reason }
                if reason.contains("verification result")
        ));
    }

    #[test]
    fn verify_completion_requires_artifact_acceptance_for_image_generation() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let session = session_with_plan(running_verification_plan(run_id.clone()));
        let task = task(
            PrimaryGoal::Extend,
            NextActionKind::ResearchCapabilityGap,
            TaskTargetKind::Image,
        );

        let decision = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: true,
                has_mutation_evidence: false,
                completed_tool_calls: 1,
                satisfied_criteria: Vec::new(),
                intent_contract: Some(compile_runtime_intent_contract(&task, None)),
                is_explicit_blocker: false,
                final_response: Some("Generated the image.".to_owned()),
                notes: Vec::new(),
            },
        );

        assert!(matches!(
            decision,
            PlanVerificationDecision::Failed { reason }
                if reason.contains("image artifact evidence")
        ));
    }

    #[test]
    fn verify_completion_accepts_artifact_acceptance_for_image_generation() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let session = session_with_plan(running_verification_plan(run_id.clone()));
        let task = task(
            PrimaryGoal::Extend,
            NextActionKind::ResearchCapabilityGap,
            TaskTargetKind::Image,
        );

        let decision = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: true,
                has_mutation_evidence: false,
                completed_tool_calls: 1,
                satisfied_criteria: vec!["artifact_ref_present".to_owned()],
                intent_contract: Some(compile_runtime_intent_contract(&task, None)),
                is_explicit_blocker: false,
                final_response: Some("Generated the image.".to_owned()),
                notes: Vec::new(),
            },
        );

        assert!(matches!(
            decision,
            PlanVerificationDecision::Verified { evidence }
                if evidence.contains(&"artifact_ref_present".to_owned())
        ));
    }

    #[test]
    fn verify_completion_accepts_tool_evidence_for_generic_extend() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let session = session_with_plan(running_verification_plan(run_id.clone()));
        let task = task(
            PrimaryGoal::Extend,
            NextActionKind::ResearchCapabilityGap,
            TaskTargetKind::ExternalCapability,
        );

        let decision = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: true,
                has_mutation_evidence: false,
                completed_tool_calls: 1,
                satisfied_criteria: vec!["engine_result_status_ok".to_owned()],
                intent_contract: Some(compile_runtime_intent_contract(&task, None)),
                is_explicit_blocker: false,
                final_response: Some(
                    "Dynamic tool draft was handled by the controlled path.".to_owned(),
                ),
                notes: Vec::new(),
            },
        );

        assert!(matches!(
            decision,
            PlanVerificationDecision::Verified { evidence }
                if evidence.contains(&"tool_evidence_present".to_owned())
        ));
    }

    #[test]
    fn verify_completion_requires_verification_result_for_generic_extend() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let session = session_with_plan(running_verification_plan(run_id.clone()));
        let task = task(
            PrimaryGoal::Extend,
            NextActionKind::ResearchCapabilityGap,
            TaskTargetKind::ExternalCapability,
        );

        let decision = controller.verify_completion(
            &session,
            &run_id,
            &PlanVerificationEvidence {
                has_tool_evidence: true,
                has_mutation_evidence: false,
                completed_tool_calls: 1,
                satisfied_criteria: Vec::new(),
                intent_contract: Some(compile_runtime_intent_contract(&task, None)),
                is_explicit_blocker: false,
                final_response: Some(
                    "Dynamic tool draft was handled by the controlled path.".to_owned(),
                ),
                notes: Vec::new(),
            },
        );

        assert!(matches!(
            decision,
            PlanVerificationDecision::Failed { reason }
                if reason.contains("verification result")
        ));
    }

    #[test]
    fn verification_failure_respects_replan_budget() {
        let controller = RunController::default();
        let run_id = RunId::from("run-1");
        let session = session_with_plan(running_plan_with_replans(
            run_id.clone(),
            DEFAULT_MAX_REPLAN_REVISIONS_PER_RUN,
        ));

        let resolution =
            controller.resolve_verification_failure(&session, &run_id, "missing evidence");

        assert!(matches!(
            resolution,
            VerificationFailureResolution::BudgetExhausted { message }
                if message.contains("replan budget exhausted for run run-1")
        ));
    }
}
