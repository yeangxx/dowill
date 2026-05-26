use anyhow::{Context, Result};
use chrono::Utc;
use opend_credentials::redact_json;
use opend_protocol::{
    ApprovalId, EventPayload, PlanApprovedPayload, PlanClarificationReceivedPayload,
    PlanClarificationResponseItem, PlanId, PlanRejectedPayload, RunId, RunMode, RuntimeEvent,
    Session, SessionId, TaskPlan, TaskPlanApprovalDecision, TaskPlanApprovalRecord,
    TaskPlanClarification, TaskPlanClarificationSubmitMode, TaskPlanLifecycleStatus,
    TaskPlanPayload, TaskPlanStatus, TaskPlanStep, TaskRun, TaskRunPayload, TaskRunSource,
    TaskRunStatus, TaskRunStatusChangedPayload, TaskRunTerminalPayload,
};
use opend_session::{ConfiguredSessionStore, SessionEventQuery};

#[derive(Debug)]
pub struct PlanAction {
    pub run_id: RunId,
    pub payloads: Vec<EventPayload>,
}

impl PlanAction {
    pub async fn append(
        self,
        store: &ConfiguredSessionStore,
        session_id: &SessionId,
    ) -> Result<Vec<RuntimeEvent>> {
        append_plan_action_events(store, session_id, &self.run_id, self.payloads).await
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmitTaskRunAction {
    pub run_id: String,
    pub action: TaskRunAction,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskRunAction {
    ApprovePlan {
        plan_id: String,
        revision: u64,
        note: Option<String>,
    },
    RejectPlan {
        plan_id: String,
        revision: u64,
        note: Option<String>,
    },
    RequestChanges {
        plan_id: String,
        revision: u64,
        note: Option<String>,
    },
    SubmitClarification {
        plan_id: String,
        revision: u64,
        clarification_id: String,
        response: String,
        responses: Vec<PlanClarificationResponseItem>,
    },
    SelectOption {
        plan_id: String,
        revision: u64,
        clarification_id: String,
        item_id: Option<String>,
        option_label: String,
    },
    RetryFailedStep {
        plan_id: String,
        revision: u64,
        step_id: String,
        reason: Option<String>,
    },
    ResumePlan {
        plan_id: String,
        revision: u64,
    },
    CancelRun {
        plan_id: String,
        revision: u64,
        reason: Option<String>,
    },
}

#[derive(Debug)]
pub enum SubmittedTaskRunAction {
    Append(PlanAction),
    ResumePlan {
        run_id: RunId,
        plan_id: PlanId,
        revision: u64,
    },
}

pub fn submit_task_run_action(
    session: &Session,
    input: SubmitTaskRunAction,
) -> Result<SubmittedTaskRunAction> {
    match input.action {
        TaskRunAction::ApprovePlan {
            plan_id,
            revision,
            note,
        } => {
            validate_task_run_action_identity(
                session,
                &input.run_id,
                &plan_id,
                revision,
                "action",
            )?;
            Ok(SubmittedTaskRunAction::Append(approve_plan_action(
                session,
                &plan_id,
                revision,
                TaskPlanApprovalDecision::Approved,
                note,
            )?))
        }
        TaskRunAction::RejectPlan {
            plan_id,
            revision,
            note,
        } => {
            validate_task_run_action_identity(
                session,
                &input.run_id,
                &plan_id,
                revision,
                "action",
            )?;
            Ok(SubmittedTaskRunAction::Append(approve_plan_action(
                session,
                &plan_id,
                revision,
                TaskPlanApprovalDecision::Rejected,
                note,
            )?))
        }
        TaskRunAction::RequestChanges {
            plan_id,
            revision,
            note,
        } => {
            validate_task_run_action_identity(
                session,
                &input.run_id,
                &plan_id,
                revision,
                "action",
            )?;
            Ok(SubmittedTaskRunAction::Append(approve_plan_action(
                session,
                &plan_id,
                revision,
                TaskPlanApprovalDecision::RequestChanges,
                note,
            )?))
        }
        TaskRunAction::SubmitClarification {
            plan_id,
            revision,
            clarification_id,
            response,
            responses,
        } => {
            validate_task_run_action_identity(
                session,
                &input.run_id,
                &plan_id,
                revision,
                "action",
            )?;
            Ok(SubmittedTaskRunAction::Append(
                submit_clarification_action_with_responses(
                    session,
                    &plan_id,
                    revision,
                    &clarification_id,
                    response,
                    responses,
                )?,
            ))
        }
        TaskRunAction::SelectOption {
            plan_id,
            revision,
            clarification_id,
            item_id,
            option_label,
        } => {
            validate_task_run_action_identity(
                session,
                &input.run_id,
                &plan_id,
                revision,
                "action",
            )?;
            Ok(SubmittedTaskRunAction::Append(
                select_clarification_option_action(
                    session,
                    &plan_id,
                    revision,
                    &clarification_id,
                    item_id.as_deref(),
                    &option_label,
                )?,
            ))
        }
        TaskRunAction::RetryFailedStep {
            plan_id,
            revision,
            step_id,
            reason,
        } => {
            validate_task_run_action_identity(session, &input.run_id, &plan_id, revision, "retry")?;
            Ok(SubmittedTaskRunAction::Append(retry_failed_step_action(
                session,
                &input.run_id,
                &plan_id,
                revision,
                &step_id,
                reason,
            )?))
        }
        TaskRunAction::ResumePlan { plan_id, revision } => {
            let plan = validate_task_run_action_identity(
                session,
                &input.run_id,
                &plan_id,
                revision,
                "resume",
            )?;
            if !plan.approved_by_user || plan.status != TaskPlanLifecycleStatus::Approved {
                anyhow::bail!("task plan must be approved before execution");
            }
            let run_id = plan.run_id.clone().context(
                "task plan has no run_id; legacy plans must be materialized before resume",
            )?;
            Ok(SubmittedTaskRunAction::ResumePlan {
                run_id,
                plan_id: plan.id.clone(),
                revision: plan.revision,
            })
        }
        TaskRunAction::CancelRun {
            plan_id,
            revision,
            reason,
        } => {
            validate_task_run_action_identity(
                session,
                &input.run_id,
                &plan_id,
                revision,
                "action",
            )?;
            Ok(SubmittedTaskRunAction::Append(cancel_task_run_action(
                session,
                &input.run_id,
                &plan_id,
                revision,
                reason,
            )?))
        }
    }
}

pub fn retry_failed_step_action(
    session: &Session,
    run_id: &str,
    plan_id: &str,
    revision: u64,
    step_id: &str,
    reason: Option<String>,
) -> Result<PlanAction> {
    let plan = current_plan(session)?;
    validate_plan_identity(plan, plan_id, revision, "retry")?;
    let plan_run_id = plan.run_id.clone().context("task plan has no run_id")?;
    if plan_run_id.as_str() != run_id {
        anyhow::bail!(
            "stale task run retry: expected run {}, found {}",
            run_id,
            plan_run_id.as_str()
        );
    }
    let retry_index = plan
        .steps
        .iter()
        .position(|step| step.step_id == step_id)
        .with_context(|| format!("task plan step {} was not found", step_id))?;
    if plan.steps[retry_index].status != TaskPlanStatus::Failed {
        anyhow::bail!(
            "task plan step {} cannot be retried from status {:?}",
            step_id,
            plan.steps[retry_index].status
        );
    }

    let mut updated = plan.clone();
    updated.status = TaskPlanLifecycleStatus::Approved;
    updated.approval_required = false;
    updated.requires_reapproval = false;
    updated.clarification = None;
    updated.updated_at = Utc::now();
    for step in updated.steps.iter_mut().skip(retry_index) {
        if step.status != TaskPlanStatus::Done {
            step.status = TaskPlanStatus::Pending;
            step.evidence.clear();
        }
    }

    Ok(PlanAction {
        run_id: plan_run_id.clone(),
        payloads: vec![
            EventPayload::TaskRunStatusChanged(TaskRunStatusChangedPayload {
                run_id: plan_run_id,
                previous_status: task_run_status_from_plan(plan.status),
                status: TaskRunStatus::ReadyToExecute,
                reason: Some(reason.unwrap_or_else(|| "retry_failed_step".to_owned())),
            }),
            EventPayload::TaskPlanUpdated(TaskPlanPayload { plan: updated }),
        ],
    })
}

pub fn create_plan_action(session_id: &SessionId, goal: String) -> PlanAction {
    let run_id = RunId::new();
    let now = Utc::now();
    let plan = TaskPlan {
        id: PlanId::new(),
        run_id: Some(run_id.clone()),
        mode: RunMode::Plan,
        status: TaskPlanLifecycleStatus::Draft,
        goal: goal.clone(),
        summary: None,
        steps: vec![TaskPlanStep::new(1, goal, TaskPlanStatus::Pending)],
        approval_required: false,
        parent_revision: None,
        revision_reason: None,
        requires_reapproval: false,
        replans: Vec::new(),
        approved_at: None,
        approved_by_user: false,
        approvals: Vec::new(),
        revision: 1,
        clarification: None,
        updated_at: now,
    };
    PlanAction {
        run_id: run_id.clone(),
        payloads: vec![
            EventPayload::TaskRunCreated(TaskRunPayload {
                run: TaskRun {
                    id: run_id.clone(),
                    session_id: session_id.clone(),
                    mode: RunMode::Plan,
                    status: TaskRunStatus::Planning,
                    source: TaskRunSource::Runtime,
                    active_plan_id: Some(plan.id.clone()),
                    approvals: Vec::new(),
                    created_at: now,
                    updated_at: now,
                    last_event_at: None,
                    deadline_at: None,
                    budget_summary: None,
                    worker_graph: None,
                    cancel_requested_at: None,
                    cancel_completed_at: None,
                    cancel_latency_ms: None,
                },
            }),
            EventPayload::TaskPlanCreated(TaskPlanPayload { plan }),
        ],
    }
}

pub fn approve_plan_action(
    session: &Session,
    plan_id: &str,
    revision: u64,
    decision: TaskPlanApprovalDecision,
    note: Option<String>,
) -> Result<PlanAction> {
    let plan = current_plan(session)?;
    validate_plan_identity(plan, plan_id, revision, "approval")?;
    validate_approval_status(plan, decision)?;
    let run_id = plan
        .run_id
        .clone()
        .context("task plan has no run_id; legacy plans must be materialized before approval")?;
    let approval = TaskPlanApprovalRecord {
        id: ApprovalId::new(),
        run_id: run_id.clone(),
        plan_id: plan.id.clone(),
        plan_revision: plan.revision,
        decision,
        note,
        created_at: Utc::now(),
    };
    let mut updated = plan.clone();
    apply_approval_to_plan(&mut updated, &approval);
    let (status, reason, approval_payload) = match decision {
        TaskPlanApprovalDecision::Approved => (
            TaskRunStatus::ReadyToExecute,
            "plan_approved",
            EventPayload::PlanApproved(PlanApprovedPayload {
                approval: approval.clone(),
            }),
        ),
        TaskPlanApprovalDecision::Rejected | TaskPlanApprovalDecision::RequestChanges => (
            TaskRunStatus::Rejected,
            "plan_rejected",
            EventPayload::PlanRejected(PlanRejectedPayload {
                approval: approval.clone(),
            }),
        ),
    };
    Ok(PlanAction {
        run_id: run_id.clone(),
        payloads: vec![
            approval_payload,
            EventPayload::TaskRunStatusChanged(TaskRunStatusChangedPayload {
                run_id: run_id.clone(),
                previous_status: task_run_status_from_plan(plan.status),
                status,
                reason: Some(reason.to_owned()),
            }),
            EventPayload::TaskPlanUpdated(TaskPlanPayload { plan: updated }),
        ],
    })
}

pub fn submit_clarification_action(
    session: &Session,
    plan_id: &str,
    revision: u64,
    clarification_id: &str,
    response: String,
) -> Result<PlanAction> {
    submit_clarification_action_with_responses(
        session,
        plan_id,
        revision,
        clarification_id,
        response,
        Vec::new(),
    )
}

pub fn submit_clarification_action_with_responses(
    session: &Session,
    plan_id: &str,
    revision: u64,
    clarification_id: &str,
    response: String,
    responses: Vec<PlanClarificationResponseItem>,
) -> Result<PlanAction> {
    let response = response.trim().to_owned();
    let plan = current_plan(session)?;
    validate_plan_identity(plan, plan_id, revision, "clarification")?;
    if plan.status != TaskPlanLifecycleStatus::Blocked {
        anyhow::bail!(
            "task plan {} is not blocked on clarification; current status is {:?}",
            plan.id.as_str(),
            plan.status
        );
    }
    let clarification = plan
        .clarification
        .as_ref()
        .context("task plan is not waiting for clarification")?;
    if clarification.id.as_str() != clarification_id {
        anyhow::bail!(
            "stale task plan clarification: expected clarification {}, found {}",
            clarification_id,
            clarification.id.as_str()
        );
    }
    let run_id = plan.run_id.clone().context(
        "task plan has no run_id; legacy plans must be materialized before clarification",
    )?;
    let responses = normalize_clarification_responses(clarification, &response, responses)?;
    let response = if response.is_empty() {
        responses
            .iter()
            .map(|item| item.response_text.trim())
            .filter(|item| !item.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    } else {
        response
    };
    Ok(PlanAction {
        run_id: run_id.clone(),
        payloads: vec![
            EventPayload::PlanClarificationReceived(PlanClarificationReceivedPayload {
                run_id: run_id.clone(),
                plan_id: plan.id.clone(),
                plan_revision: plan.revision,
                clarification_id: clarification.id.clone(),
                responses,
                response,
            }),
            EventPayload::TaskRunStatusChanged(TaskRunStatusChangedPayload {
                run_id: run_id.clone(),
                previous_status: TaskRunStatus::BlockedOnClarification,
                status: TaskRunStatus::Planning,
                reason: Some("clarification_received".to_owned()),
            }),
        ],
    })
}

pub fn select_clarification_option_action(
    session: &Session,
    plan_id: &str,
    revision: u64,
    clarification_id: &str,
    item_id: Option<&str>,
    option_label: &str,
) -> Result<PlanAction> {
    let plan = current_plan(session)?;
    validate_plan_identity(plan, plan_id, revision, "clarification option")?;
    let clarification = plan
        .clarification
        .as_ref()
        .context("task plan is not waiting for clarification")?;
    if clarification.id.as_str() != clarification_id {
        anyhow::bail!(
            "stale task plan clarification: expected clarification {}, found {}",
            clarification_id,
            clarification.id.as_str()
        );
    }
    let response = selected_clarification_option_response(clarification, item_id, option_label)?;
    let responses = item_id
        .map(|item_id| {
            vec![PlanClarificationResponseItem {
                item_id: item_id.into(),
                response_text: response.clone(),
            }]
        })
        .unwrap_or_default();
    let response = if responses.is_empty() {
        response
    } else {
        String::new()
    };
    submit_clarification_action_with_responses(
        session,
        plan_id,
        revision,
        clarification_id,
        response,
        responses,
    )
}

fn selected_clarification_option_response(
    clarification: &TaskPlanClarification,
    item_id: Option<&str>,
    option_label: &str,
) -> Result<String> {
    let option_label = option_label.trim();
    if option_label.is_empty() {
        anyhow::bail!("clarification option label cannot be empty");
    }
    if let Some(item_id) = item_id {
        let item = clarification
            .items
            .iter()
            .find(|item| item.id.as_str() == item_id)
            .with_context(|| format!("clarification item {} was not found", item_id))?;
        let option = item
            .options
            .iter()
            .find(|option| option.label == option_label)
            .with_context(|| {
                format!(
                    "clarification option {} was not found for item {}",
                    option_label, item_id
                )
            })?;
        return Ok(option.response_text.trim().to_owned());
    }
    if !clarification.items.is_empty() {
        anyhow::bail!("clarification item_id is required to select an item option");
    }
    let option = clarification
        .options
        .iter()
        .find(|option| option.label == option_label)
        .with_context(|| format!("clarification option {} was not found", option_label))?;
    Ok(option.response_text.trim().to_owned())
}

fn normalize_clarification_responses(
    clarification: &opend_protocol::TaskPlanClarification,
    response: &str,
    responses: Vec<PlanClarificationResponseItem>,
) -> Result<Vec<PlanClarificationResponseItem>> {
    if clarification.items.is_empty() {
        if response.trim().is_empty()
            && clarification.submit_mode != TaskPlanClarificationSubmitMode::Optional
        {
            anyhow::bail!("clarification response cannot be empty");
        }
        if !responses.is_empty() {
            anyhow::bail!("structured clarification responses require clarification items");
        }
        return Ok(Vec::new());
    }
    if responses.is_empty() && !response.trim().is_empty() {
        return Ok(clarification
            .items
            .iter()
            .map(|item| PlanClarificationResponseItem {
                item_id: item.id.clone(),
                response_text: response.to_owned(),
            })
            .collect());
    }
    let mut normalized = Vec::new();
    let mut seen_items = std::collections::HashSet::new();
    for item in responses {
        let response_text = item.response_text.trim().to_owned();
        if response_text.is_empty() {
            anyhow::bail!("clarification response item cannot be empty");
        }
        if !clarification
            .items
            .iter()
            .any(|expected| expected.id == item.item_id)
        {
            anyhow::bail!("clarification response item does not belong to this clarification");
        }
        if !seen_items.insert(item.item_id.clone()) {
            anyhow::bail!("duplicate clarification response item");
        }
        normalized.push(PlanClarificationResponseItem {
            item_id: item.item_id,
            response_text,
        });
    }
    for item in &clarification.items {
        if seen_items.contains(&item.id) {
            continue;
        }
        if let Some(default_response) = item
            .default_response
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            seen_items.insert(item.id.clone());
            normalized.push(PlanClarificationResponseItem {
                item_id: item.id.clone(),
                response_text: default_response.to_owned(),
            });
        }
    }

    match clarification.submit_mode {
        TaskPlanClarificationSubmitMode::AllRequired => {
            for item in &clarification.items {
                if item.required && !seen_items.contains(&item.id) {
                    anyhow::bail!("required clarification item is missing a response");
                }
            }
        }
        TaskPlanClarificationSubmitMode::AnyOne => {
            if normalized.is_empty() {
                anyhow::bail!("at least one clarification response is required");
            }
        }
        TaskPlanClarificationSubmitMode::Optional => {}
    }

    Ok(normalized)
}

pub fn cancel_task_run_action(
    session: &Session,
    run_id: &str,
    plan_id: &str,
    revision: u64,
    reason: Option<String>,
) -> Result<PlanAction> {
    let plan = current_plan(session)?;
    validate_plan_identity(plan, plan_id, revision, "cancellation")?;
    let plan_run_id = plan.run_id.clone().context("task plan has no run_id")?;
    if plan_run_id.as_str() != run_id {
        anyhow::bail!(
            "stale task run cancellation: expected run {}, found {}",
            run_id,
            plan_run_id.as_str()
        );
    }
    Ok(PlanAction {
        run_id: plan_run_id.clone(),
        payloads: vec![EventPayload::TaskRunCancelled(TaskRunTerminalPayload {
            run_id: plan_run_id,
            status: TaskRunStatus::Cancelled,
            message: reason,
        })],
    })
}

pub fn validate_plan_identity(
    plan: &TaskPlan,
    expected_plan_id: &str,
    expected_revision: u64,
    action: &str,
) -> Result<()> {
    if plan.id.as_str() != expected_plan_id {
        anyhow::bail!(
            "stale task plan {action}: expected plan {}, found {}",
            expected_plan_id,
            plan.id.as_str()
        );
    }
    if plan.revision != expected_revision {
        anyhow::bail!(
            "stale task plan {action}: expected revision {}, found {}",
            expected_revision,
            plan.revision
        );
    }
    Ok(())
}

fn validate_task_run_action_identity<'a>(
    session: &'a Session,
    expected_run_id: &str,
    expected_plan_id: &str,
    expected_revision: u64,
    action: &str,
) -> Result<&'a TaskPlan> {
    let plan = current_plan(session)?;
    validate_plan_identity(plan, expected_plan_id, expected_revision, action)?;
    let run_id = plan
        .run_id
        .as_ref()
        .context("task plan has no run_id; legacy plans must be materialized before run action")?;
    if run_id.as_str() != expected_run_id {
        anyhow::bail!(
            "stale task run {action}: expected run {}, found {}",
            expected_run_id,
            run_id.as_str()
        );
    }
    Ok(plan)
}

pub fn append_plan_action_payloads(
    session_id: &SessionId,
    run_id: &RunId,
    sequence_start: u64,
    payloads: Vec<EventPayload>,
) -> Vec<RuntimeEvent> {
    payloads
        .into_iter()
        .enumerate()
        .map(|(offset, payload)| {
            redacted_runtime_event(RuntimeEvent::new(
                run_id.clone(),
                session_id.clone(),
                sequence_start + offset as u64,
                payload,
            ))
        })
        .collect()
}

pub fn next_sequence_for_run(
    store: &ConfiguredSessionStore,
    session_id: &SessionId,
    run_id: &RunId,
) -> u64 {
    store
        .session_events(SessionEventQuery {
            session_id: session_id.clone(),
            tail: None,
        })
        .map(|page| {
            page.events
                .iter()
                .filter(|event| &event.run_id == run_id)
                .map(|event| event.sequence)
                .max()
                .unwrap_or(0)
                .saturating_add(1)
        })
        .unwrap_or(1)
        .max(1)
}

pub async fn append_plan_action_events(
    store: &ConfiguredSessionStore,
    session_id: &SessionId,
    run_id: &RunId,
    payloads: Vec<EventPayload>,
) -> Result<Vec<RuntimeEvent>> {
    let events = append_plan_action_payloads(
        session_id,
        run_id,
        next_sequence_for_run(store, session_id, run_id),
        payloads,
    );
    for event in &events {
        store.append_event(event.clone()).await?;
    }
    Ok(events)
}

pub fn redacted_runtime_event(event: RuntimeEvent) -> RuntimeEvent {
    let Ok(mut value) = serde_json::to_value(&event) else {
        return event;
    };
    redact_json(&mut value);
    serde_json::from_value(value).unwrap_or(event)
}

fn current_plan(session: &Session) -> Result<&TaskPlan> {
    session
        .plan
        .as_ref()
        .with_context(|| format!("no task plan for session {}", session.id.as_str()))
}

fn validate_approval_status(plan: &TaskPlan, decision: TaskPlanApprovalDecision) -> Result<()> {
    let allowed = match decision {
        TaskPlanApprovalDecision::Approved => matches!(
            plan.status,
            TaskPlanLifecycleStatus::Draft | TaskPlanLifecycleStatus::AwaitingApproval
        ),
        TaskPlanApprovalDecision::Rejected | TaskPlanApprovalDecision::RequestChanges => matches!(
            plan.status,
            TaskPlanLifecycleStatus::Draft
                | TaskPlanLifecycleStatus::AwaitingApproval
                | TaskPlanLifecycleStatus::Blocked
                | TaskPlanLifecycleStatus::Approved
        ),
    };
    if !allowed {
        anyhow::bail!(
            "task plan {} cannot be changed from status {:?}",
            plan.id.as_str(),
            plan.status
        );
    }
    Ok(())
}

fn apply_approval_to_plan(plan: &mut TaskPlan, approval: &TaskPlanApprovalRecord) {
    if !plan
        .approvals
        .iter()
        .any(|existing| existing.id == approval.id)
    {
        plan.approvals.push(approval.clone());
    }
    plan.run_id = Some(approval.run_id.clone());
    match approval.decision {
        TaskPlanApprovalDecision::Approved => {
            plan.status = TaskPlanLifecycleStatus::Approved;
            plan.approval_required = false;
            plan.requires_reapproval = false;
            plan.approved_by_user = true;
            plan.approved_at = Some(approval.created_at);
        }
        TaskPlanApprovalDecision::Rejected | TaskPlanApprovalDecision::RequestChanges => {
            plan.status = TaskPlanLifecycleStatus::Rejected;
            plan.approval_required = false;
            plan.requires_reapproval = false;
            plan.approved_by_user = false;
            plan.approved_at = None;
        }
    }
    plan.clarification = None;
    plan.updated_at = Utc::now();
}

fn task_run_status_from_plan(status: TaskPlanLifecycleStatus) -> TaskRunStatus {
    match status {
        TaskPlanLifecycleStatus::Draft => TaskRunStatus::Planning,
        TaskPlanLifecycleStatus::AwaitingApproval => TaskRunStatus::AwaitingPlanApproval,
        TaskPlanLifecycleStatus::Approved => TaskRunStatus::ReadyToExecute,
        TaskPlanLifecycleStatus::Running => TaskRunStatus::Executing,
        TaskPlanLifecycleStatus::Done => TaskRunStatus::Completed,
        TaskPlanLifecycleStatus::Blocked => TaskRunStatus::BlockedOnClarification,
        TaskPlanLifecycleStatus::Rejected | TaskPlanLifecycleStatus::Superseded => {
            TaskRunStatus::Rejected
        }
        TaskPlanLifecycleStatus::Cancelled => TaskRunStatus::Cancelled,
        TaskPlanLifecycleStatus::Failed => TaskRunStatus::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use opend_protocol::{
        ClarificationId, ClarificationItemId, TaskPlanClarification, TaskPlanClarificationItem,
        TaskPlanClarificationKind, TaskPlanClarificationSubmitMode, TokenUsage,
    };
    use serde_json::Value;

    fn session_with_plan(plan: TaskPlan) -> Session {
        Session {
            id: SessionId::from("session-1"),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            project_path: ".".to_owned(),
            messages: Vec::new(),
            usage: TokenUsage::default(),
            model_name: "gpt-test".to_owned(),
            cost_usd: 0.0,
            plan: Some(plan),
            active_run_id: None,
            runs: Vec::new(),
            runtime_state: Value::Null,
        }
    }

    fn task_plan(run_id: Option<RunId>, status: TaskPlanLifecycleStatus) -> TaskPlan {
        TaskPlan {
            id: PlanId::from("plan-1"),
            run_id,
            mode: RunMode::Plan,
            status,
            goal: "ship diagnostics".to_owned(),
            summary: None,
            steps: vec![TaskPlanStep::new(
                1,
                "inspect workspace",
                TaskPlanStatus::Pending,
            )],
            approval_required: matches!(status, TaskPlanLifecycleStatus::AwaitingApproval),
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: false,
            replans: Vec::new(),
            approved_at: None,
            approved_by_user: false,
            approvals: Vec::new(),
            revision: 7,
            clarification: None,
            updated_at: Utc::now(),
        }
    }

    fn structured_clarification() -> TaskPlanClarification {
        TaskPlanClarification {
            id: ClarificationId::from("clarification-1"),
            kind: TaskPlanClarificationKind::Confirmation,
            submit_mode: TaskPlanClarificationSubmitMode::AllRequired,
            question: "Confirm document details".to_owned(),
            options: Vec::new(),
            allow_free_text: true,
            items: vec![
                TaskPlanClarificationItem {
                    id: ClarificationItemId::from("audience"),
                    question: "Who is the document for?".to_owned(),
                    options: Vec::new(),
                    allow_free_text: true,
                    required: true,
                    default_response: None,
                },
                TaskPlanClarificationItem {
                    id: ClarificationItemId::from("scope"),
                    question: "What scope should it cover?".to_owned(),
                    options: Vec::new(),
                    allow_free_text: true,
                    required: true,
                    default_response: None,
                },
            ],
        }
    }

    fn choice_clarification() -> TaskPlanClarification {
        TaskPlanClarification {
            id: ClarificationId::from("clarification-1"),
            kind: TaskPlanClarificationKind::Choice,
            submit_mode: TaskPlanClarificationSubmitMode::AnyOne,
            question: "How should the plan proceed?".to_owned(),
            options: vec![opend_protocol::TaskPlanClarificationOption {
                label: "Proceed".to_owned(),
                response_text: "Proceed with the current plan".to_owned(),
            }],
            allow_free_text: false,
            items: Vec::new(),
        }
    }

    #[test]
    fn create_plan_action_binds_run_and_plan_identity() {
        let session_id = SessionId::from("session-1");

        let action = create_plan_action(&session_id, "ship diagnostics".to_owned());

        let [EventPayload::TaskRunCreated(run_payload), EventPayload::TaskPlanCreated(plan_payload)] =
            action.payloads.as_slice()
        else {
            panic!("create plan action must emit run and plan creation events");
        };
        assert_eq!(run_payload.run.id, action.run_id);
        assert_eq!(run_payload.run.session_id, session_id);
        assert_eq!(plan_payload.plan.run_id.as_ref(), Some(&action.run_id));
        assert_eq!(plan_payload.plan.revision, 1);
    }

    #[test]
    fn approval_requires_bound_run_id() {
        let session = session_with_plan(task_plan(None, TaskPlanLifecycleStatus::AwaitingApproval));

        let error = approve_plan_action(
            &session,
            "plan-1",
            7,
            TaskPlanApprovalDecision::Approved,
            None,
        )
        .unwrap_err();

        assert!(error.to_string().contains("no run_id"));
    }

    #[test]
    fn clarification_action_requires_current_plan_revision_and_clarification() {
        let run_id = RunId::from("run-1");
        let mut plan = task_plan(Some(run_id.clone()), TaskPlanLifecycleStatus::Blocked);
        plan.clarification = Some(TaskPlanClarification {
            id: ClarificationId::from("clarification-1"),
            kind: TaskPlanClarificationKind::Clarification,
            submit_mode: TaskPlanClarificationSubmitMode::AllRequired,
            question: "Which target?".to_owned(),
            options: Vec::new(),
            allow_free_text: true,
            items: Vec::new(),
        });
        let session = session_with_plan(plan);

        let stale = submit_clarification_action(
            &session,
            "plan-1",
            6,
            "clarification-1",
            "src/main.rs".to_owned(),
        )
        .unwrap_err();
        assert!(stale.to_string().contains("expected revision"));

        let action = submit_clarification_action(
            &session,
            "plan-1",
            7,
            "clarification-1",
            "src/main.rs".to_owned(),
        )
        .unwrap();
        assert_eq!(action.run_id, run_id);
        assert!(matches!(
            action.payloads.as_slice(),
            [
                EventPayload::PlanClarificationReceived(_),
                EventPayload::TaskRunStatusChanged(_)
            ]
        ));
    }

    #[test]
    fn structured_clarification_requires_all_required_items() {
        let run_id = RunId::from("run-1");
        let mut plan = task_plan(Some(run_id), TaskPlanLifecycleStatus::Blocked);
        plan.clarification = Some(structured_clarification());
        let session = session_with_plan(plan);

        let missing = submit_clarification_action_with_responses(
            &session,
            "plan-1",
            7,
            "clarification-1",
            String::new(),
            vec![PlanClarificationResponseItem {
                item_id: ClarificationItemId::from("audience"),
                response_text: "Internal engineering team".to_owned(),
            }],
        )
        .unwrap_err();
        assert!(missing.to_string().contains("required clarification item"));

        let action = submit_clarification_action_with_responses(
            &session,
            "plan-1",
            7,
            "clarification-1",
            String::new(),
            vec![
                PlanClarificationResponseItem {
                    item_id: ClarificationItemId::from("audience"),
                    response_text: "Internal engineering team".to_owned(),
                },
                PlanClarificationResponseItem {
                    item_id: ClarificationItemId::from("scope"),
                    response_text: "Security basics".to_owned(),
                },
            ],
        )
        .unwrap();

        let EventPayload::PlanClarificationReceived(payload) = &action.payloads[0] else {
            panic!("expected clarification received payload");
        };
        assert_eq!(payload.responses.len(), 2);
        assert_eq!(
            payload.response,
            "Internal engineering team\n\nSecurity basics"
        );
    }

    #[test]
    fn structured_clarification_submit_modes_are_enforced() {
        let run_id = RunId::from("run-1");
        let mut plan = task_plan(Some(run_id), TaskPlanLifecycleStatus::Blocked);
        let mut clarification = structured_clarification();
        clarification.submit_mode = TaskPlanClarificationSubmitMode::AnyOne;
        plan.clarification = Some(clarification);
        let session = session_with_plan(plan);

        let empty = submit_clarification_action_with_responses(
            &session,
            "plan-1",
            7,
            "clarification-1",
            String::new(),
            Vec::new(),
        )
        .unwrap_err();
        assert!(empty
            .to_string()
            .contains("at least one clarification response"));

        let action = submit_clarification_action_with_responses(
            &session,
            "plan-1",
            7,
            "clarification-1",
            String::new(),
            vec![PlanClarificationResponseItem {
                item_id: ClarificationItemId::from("scope"),
                response_text: "Security basics".to_owned(),
            }],
        )
        .unwrap();
        assert!(matches!(
            action.payloads.as_slice(),
            [
                EventPayload::PlanClarificationReceived(_),
                EventPayload::TaskRunStatusChanged(_)
            ]
        ));
    }

    #[test]
    fn optional_structured_clarification_can_resume_without_response() {
        let run_id = RunId::from("run-1");
        let mut plan = task_plan(Some(run_id), TaskPlanLifecycleStatus::Blocked);
        let mut clarification = structured_clarification();
        clarification.submit_mode = TaskPlanClarificationSubmitMode::Optional;
        plan.clarification = Some(clarification);
        let session = session_with_plan(plan);

        let action = submit_clarification_action_with_responses(
            &session,
            "plan-1",
            7,
            "clarification-1",
            String::new(),
            Vec::new(),
        )
        .unwrap();

        let EventPayload::PlanClarificationReceived(payload) = &action.payloads[0] else {
            panic!("expected clarification received payload");
        };
        assert!(payload.response.is_empty());
        assert!(payload.responses.is_empty());
    }

    #[test]
    fn submit_task_run_action_routes_plan_review_decisions() {
        let session = session_with_plan(task_plan(
            Some(RunId::from("run-1")),
            TaskPlanLifecycleStatus::AwaitingApproval,
        ));

        let SubmittedTaskRunAction::Append(action) = submit_task_run_action(
            &session,
            SubmitTaskRunAction {
                run_id: "run-1".to_owned(),
                action: TaskRunAction::ApprovePlan {
                    plan_id: "plan-1".to_owned(),
                    revision: 7,
                    note: Some("looks good".to_owned()),
                },
            },
        )
        .unwrap() else {
            panic!("expected append action");
        };
        assert_eq!(action.run_id, RunId::from("run-1"));
        assert!(matches!(
            action.payloads.as_slice(),
            [
                EventPayload::PlanApproved(payload),
                EventPayload::TaskRunStatusChanged(status),
                EventPayload::TaskPlanUpdated(_)
            ] if payload.approval.decision == TaskPlanApprovalDecision::Approved
                && payload.approval.note.as_deref() == Some("looks good")
                && status.status == TaskRunStatus::ReadyToExecute
        ));

        let session = session_with_plan(task_plan(
            Some(RunId::from("run-1")),
            TaskPlanLifecycleStatus::AwaitingApproval,
        ));
        let SubmittedTaskRunAction::Append(action) = submit_task_run_action(
            &session,
            SubmitTaskRunAction {
                run_id: "run-1".to_owned(),
                action: TaskRunAction::RequestChanges {
                    plan_id: "plan-1".to_owned(),
                    revision: 7,
                    note: Some("tighten scope".to_owned()),
                },
            },
        )
        .unwrap() else {
            panic!("expected append action");
        };
        assert!(matches!(
            action.payloads.as_slice(),
            [
                EventPayload::PlanRejected(payload),
                EventPayload::TaskRunStatusChanged(status),
                EventPayload::TaskPlanUpdated(_)
            ] if payload.approval.decision == TaskPlanApprovalDecision::RequestChanges
                && payload.approval.note.as_deref() == Some("tighten scope")
                && status.status == TaskRunStatus::Rejected
        ));
    }

    #[test]
    fn submit_task_run_action_rejects_stale_run_identity() {
        let session = session_with_plan(task_plan(
            Some(RunId::from("run-1")),
            TaskPlanLifecycleStatus::AwaitingApproval,
        ));

        let error = submit_task_run_action(
            &session,
            SubmitTaskRunAction {
                run_id: "run-2".to_owned(),
                action: TaskRunAction::ApprovePlan {
                    plan_id: "plan-1".to_owned(),
                    revision: 7,
                    note: None,
                },
            },
        )
        .unwrap_err();

        assert!(error.to_string().contains("expected run run-2"));
    }

    #[test]
    fn submit_task_run_action_rejects_stale_plan_revision() {
        let session = session_with_plan(task_plan(
            Some(RunId::from("run-1")),
            TaskPlanLifecycleStatus::AwaitingApproval,
        ));

        let approval_error = submit_task_run_action(
            &session,
            SubmitTaskRunAction {
                run_id: "run-1".to_owned(),
                action: TaskRunAction::ApprovePlan {
                    plan_id: "plan-1".to_owned(),
                    revision: 6,
                    note: None,
                },
            },
        )
        .unwrap_err();
        assert!(approval_error
            .to_string()
            .contains("expected revision 6, found 7"));

        let mut approved_plan = task_plan(
            Some(RunId::from("run-1")),
            TaskPlanLifecycleStatus::Approved,
        );
        approved_plan.approved_by_user = true;
        approved_plan.approved_at = Some(Utc::now());
        let approved_session = session_with_plan(approved_plan);

        let resume_error = submit_task_run_action(
            &approved_session,
            SubmitTaskRunAction {
                run_id: "run-1".to_owned(),
                action: TaskRunAction::ResumePlan {
                    plan_id: "plan-1".to_owned(),
                    revision: 6,
                },
            },
        )
        .unwrap_err();
        assert!(resume_error
            .to_string()
            .contains("expected revision 6, found 7"));
    }

    #[test]
    fn submit_task_run_action_routes_clarification() {
        let mut plan = task_plan(Some(RunId::from("run-1")), TaskPlanLifecycleStatus::Blocked);
        plan.clarification = Some(structured_clarification());
        let session = session_with_plan(plan);

        let SubmittedTaskRunAction::Append(action) = submit_task_run_action(
            &session,
            SubmitTaskRunAction {
                run_id: "run-1".to_owned(),
                action: TaskRunAction::SubmitClarification {
                    plan_id: "plan-1".to_owned(),
                    revision: 7,
                    clarification_id: "clarification-1".to_owned(),
                    response: String::new(),
                    responses: vec![
                        PlanClarificationResponseItem {
                            item_id: ClarificationItemId::from("audience"),
                            response_text: "Internal engineering team".to_owned(),
                        },
                        PlanClarificationResponseItem {
                            item_id: ClarificationItemId::from("scope"),
                            response_text: "Security basics".to_owned(),
                        },
                    ],
                },
            },
        )
        .unwrap() else {
            panic!("expected append action");
        };

        assert_eq!(action.run_id, RunId::from("run-1"));
        assert!(matches!(
            action.payloads.as_slice(),
            [
                EventPayload::PlanClarificationReceived(payload),
                EventPayload::TaskRunStatusChanged(status)
            ] if payload.responses.len() == 2
                && payload.response == "Internal engineering team\n\nSecurity basics"
                && status.status == TaskRunStatus::Planning
        ));
    }

    #[test]
    fn submit_task_run_action_routes_selected_option() {
        let mut plan = task_plan(Some(RunId::from("run-1")), TaskPlanLifecycleStatus::Blocked);
        plan.clarification = Some(choice_clarification());
        let session = session_with_plan(plan);

        let SubmittedTaskRunAction::Append(action) = submit_task_run_action(
            &session,
            SubmitTaskRunAction {
                run_id: "run-1".to_owned(),
                action: TaskRunAction::SelectOption {
                    plan_id: "plan-1".to_owned(),
                    revision: 7,
                    clarification_id: "clarification-1".to_owned(),
                    item_id: None,
                    option_label: "Proceed".to_owned(),
                },
            },
        )
        .unwrap() else {
            panic!("expected append action");
        };

        assert_eq!(action.run_id, RunId::from("run-1"));
        assert!(matches!(
            action.payloads.as_slice(),
            [
                EventPayload::PlanClarificationReceived(payload),
                EventPayload::TaskRunStatusChanged(status)
            ] if payload.response == "Proceed with the current plan"
                && payload.responses.is_empty()
                && status.status == TaskRunStatus::Planning
        ));
    }

    #[test]
    fn submit_task_run_action_retries_failed_step() {
        let mut plan = task_plan(Some(RunId::from("run-1")), TaskPlanLifecycleStatus::Failed);
        plan.approved_by_user = true;
        plan.steps = vec![
            TaskPlanStep::new(1, "Inspect files", TaskPlanStatus::Done),
            TaskPlanStep::new(2, "Apply changes", TaskPlanStatus::Failed),
            TaskPlanStep::new(3, "Verify result", TaskPlanStatus::Skipped),
        ];
        plan.steps[1].evidence = vec!["task_run_failed".to_owned()];
        plan.steps[2].evidence = vec!["task_run_failed".to_owned()];
        let session = session_with_plan(plan);

        let SubmittedTaskRunAction::Append(action) = submit_task_run_action(
            &session,
            SubmitTaskRunAction {
                run_id: "run-1".to_owned(),
                action: TaskRunAction::RetryFailedStep {
                    plan_id: "plan-1".to_owned(),
                    revision: 7,
                    step_id: "step-2".to_owned(),
                    reason: Some("retry after fixing setup".to_owned()),
                },
            },
        )
        .unwrap() else {
            panic!("expected append action");
        };

        assert_eq!(action.run_id, RunId::from("run-1"));
        assert!(matches!(
            &action.payloads[0],
            EventPayload::TaskRunStatusChanged(payload)
                if payload.previous_status == TaskRunStatus::Failed
                    && payload.status == TaskRunStatus::ReadyToExecute
                    && payload.reason.as_deref() == Some("retry after fixing setup")
        ));
        let EventPayload::TaskPlanUpdated(payload) = &action.payloads[1] else {
            panic!("expected task plan update");
        };
        assert_eq!(payload.plan.status, TaskPlanLifecycleStatus::Approved);
        assert_eq!(payload.plan.steps[0].status, TaskPlanStatus::Done);
        assert_eq!(payload.plan.steps[1].status, TaskPlanStatus::Pending);
        assert_eq!(payload.plan.steps[2].status, TaskPlanStatus::Pending);
        assert!(payload.plan.steps[1].evidence.is_empty());
        assert!(payload.plan.steps[2].evidence.is_empty());
    }

    #[test]
    fn submit_task_run_action_validates_resume_plan() {
        let mut plan = task_plan(
            Some(RunId::from("run-1")),
            TaskPlanLifecycleStatus::Approved,
        );
        plan.approved_by_user = true;
        plan.approved_at = Some(Utc::now());
        let session = session_with_plan(plan);

        let SubmittedTaskRunAction::ResumePlan {
            run_id,
            plan_id,
            revision,
        } = submit_task_run_action(
            &session,
            SubmitTaskRunAction {
                run_id: "run-1".to_owned(),
                action: TaskRunAction::ResumePlan {
                    plan_id: "plan-1".to_owned(),
                    revision: 7,
                },
            },
        )
        .unwrap()
        else {
            panic!("expected resume action");
        };
        assert_eq!(run_id, RunId::from("run-1"));
        assert_eq!(plan_id, PlanId::from("plan-1"));
        assert_eq!(revision, 7);

        let session = session_with_plan(task_plan(
            Some(RunId::from("run-1")),
            TaskPlanLifecycleStatus::AwaitingApproval,
        ));
        let error = submit_task_run_action(
            &session,
            SubmitTaskRunAction {
                run_id: "run-1".to_owned(),
                action: TaskRunAction::ResumePlan {
                    plan_id: "plan-1".to_owned(),
                    revision: 7,
                },
            },
        )
        .unwrap_err();
        assert!(error
            .to_string()
            .contains("must be approved before execution"));
    }

    #[test]
    fn submit_task_run_action_routes_cancel_run() {
        let session = session_with_plan(task_plan(
            Some(RunId::from("run-1")),
            TaskPlanLifecycleStatus::Approved,
        ));

        let SubmittedTaskRunAction::Append(action) = submit_task_run_action(
            &session,
            SubmitTaskRunAction {
                run_id: "run-1".to_owned(),
                action: TaskRunAction::CancelRun {
                    plan_id: "plan-1".to_owned(),
                    revision: 7,
                    reason: Some("stop".to_owned()),
                },
            },
        )
        .unwrap() else {
            panic!("expected append action");
        };

        assert_eq!(action.run_id, RunId::from("run-1"));
        assert!(matches!(
            action.payloads.as_slice(),
            [EventPayload::TaskRunCancelled(payload)]
                if payload.status == TaskRunStatus::Cancelled
                    && payload.message.as_deref() == Some("stop")
        ));
    }

    #[test]
    fn cancel_action_requires_run_plan_and_revision_identity() {
        let run_id = RunId::from("run-1");
        let session = session_with_plan(task_plan(
            Some(run_id.clone()),
            TaskPlanLifecycleStatus::Approved,
        ));

        let stale = cancel_task_run_action(&session, "run-1", "plan-1", 6, Some("stop".to_owned()))
            .unwrap_err();
        assert!(stale.to_string().contains("expected revision"));

        let action =
            cancel_task_run_action(&session, "run-1", "plan-1", 7, Some("stop".to_owned()))
                .unwrap();
        assert_eq!(action.run_id, run_id);
        assert!(matches!(
            action.payloads.as_slice(),
            [EventPayload::TaskRunCancelled(payload)]
                if payload.status == TaskRunStatus::Cancelled
        ));
    }
}
