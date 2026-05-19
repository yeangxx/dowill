use crate::{TaskCompilation, TaskTargetKind};
use opend_protocol::{
    EngineActionDefinition, EngineCall, EngineResult, EventPayload, PermissionLevel,
    PlanApprovalRequestedPayload, PlanId, PlanStepStatusPayload, ReplanRequestedPayload, RunId,
    Session, TaskPlan, TaskPlanCheckpointPolicy, TaskPlanLifecycleStatus, TaskPlanPayload,
    TaskPlanReplanRecord, TaskPlanStatus, TaskPlanStep, TaskPlanStepKind, TaskPlanStepRisk,
    TaskRunStatus, TaskRunStatusChangedPayload,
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

impl RunController {
    pub(crate) fn decide(&self, input: PlanningControlInput<'_>) -> PlanningControlAction {
        crate::planning_control::decide(input)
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
                let capability_allowed = context.allowed_capability_tags.is_empty()
                    || !has_capability_tags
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
                let group = tool_group(tool);
                let allowed = context.allowed_tool_groups.is_empty()
                    || context
                        .allowed_tool_groups
                        .iter()
                        .any(|allowed| allowed == group);
                let forbidden = context
                    .forbidden_tool_groups
                    .iter()
                    .any(|forbidden| forbidden == group);
                capability_allowed && allowed && !capability_forbidden && !forbidden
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
        let has_required_evidence = evidence.has_tool_evidence
            || evidence.has_mutation_evidence
            || evidence
                .final_response
                .as_deref()
                .is_some_and(|content| !content.trim().is_empty());
        if !has_required_evidence {
            return PlanVerificationDecision::Failed {
                reason: "verification did not find final response or tool evidence".to_owned(),
            };
        }
        if let Some(reason) = unresolved_step_reason(plan, evidence) {
            return PlanVerificationDecision::Failed { reason };
        }
        let mut verification_evidence = evidence.notes.clone();
        if evidence.has_mutation_evidence {
            verification_evidence.push("mutation_evidence_present".to_owned());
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
            TaskPlanStepKind::Verify
                if evidence.has_tool_evidence || evidence.has_mutation_evidence =>
            {
                continue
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
        TaskPlanStepKind::Inspect | TaskPlanStepKind::Plan => {
            vec![
                "project.read".to_owned(),
                "web.search".to_owned(),
                "web.fetch".to_owned(),
                "document.read".to_owned(),
                "data.refine".to_owned(),
            ]
        }
        TaskPlanStepKind::Modify => vec![
            "project.read".to_owned(),
            "web.search".to_owned(),
            "web.fetch".to_owned(),
            "document.read".to_owned(),
            "data.refine".to_owned(),
            "project.write.preview".to_owned(),
            "project.write".to_owned(),
        ],
        TaskPlanStepKind::Command | TaskPlanStepKind::Verify => vec![
            "project.read".to_owned(),
            "web.search".to_owned(),
            "web.fetch".to_owned(),
            "document.read".to_owned(),
            "data.refine".to_owned(),
            "command.execute".to_owned(),
        ],
        TaskPlanStepKind::Other => Vec::new(),
    }
}

fn default_forbidden_capability_tags(kind: TaskPlanStepKind) -> Vec<String> {
    match kind {
        TaskPlanStepKind::Clarify | TaskPlanStepKind::Report | TaskPlanStepKind::Inspect => {
            vec![
                "project.write".to_owned(),
                "command.execute".to_owned(),
                "plugin.call".to_owned(),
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

// COMPAT(U1 Phase 2): keep legacy group inference for built-in and older
// generated tools until every EngineActionDefinition carries capability tags.
fn tool_group(tool: &EngineActionDefinition) -> &'static str {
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
}
