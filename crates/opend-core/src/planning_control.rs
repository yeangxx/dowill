use crate::{
    AllowedFinalMode, NextActionKind, PlanVisibility, PrimaryGoal, RuntimeDecision,
    RuntimeIntentContract, TaskCompilation, TaskConstraintKind, TaskTargetKind,
};
use opend_protocol::{
    ClarificationId, ClarificationItemId, RunId, RunMode, Session, TaskPlan, TaskPlanClarification,
    TaskPlanClarificationItem, TaskPlanClarificationKind, TaskPlanClarificationOption,
    TaskPlanClarificationSubmitMode, TaskPlanLifecycleStatus,
};

#[derive(Clone, Debug)]
pub(crate) struct PlanningControlInput<'a> {
    pub run_id: &'a RunId,
    pub run_mode: RunMode,
    pub session: &'a Session,
    pub user_request: &'a str,
    pub task: &'a TaskCompilation,
    pub runtime_decision: &'a RuntimeDecision,
}

#[derive(Clone, Debug)]
pub(crate) struct PlanningSubject {
    pub request: String,
    pub planning_context: Option<String>,
    pub task: TaskCompilation,
    pub revision: u64,
    pub mode: RunMode,
}

#[derive(Clone, Debug)]
pub(crate) enum PlanningControlAction {
    ContinueDirect,
    ContinueApproved(TaskPlan),
    AskClarification(PlanningSubject),
    AwaitApproval(PlanningSubject),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunGateDecision {
    DirectChat,
    DirectReadOnly,
    Clarify,
    PlanGate,
    Blocked,
}

pub(crate) struct RunGatePolicy;

impl RunGatePolicy {
    pub(crate) fn decide(
        task: &TaskCompilation,
        runtime_decision: &RuntimeDecision,
        replanning_pending_plan: bool,
    ) -> RunGateDecision {
        let intent_contract = &runtime_decision.intent_contract;
        if should_request_clarification(task, runtime_decision) {
            return RunGateDecision::Clarify;
        }
        if is_policy_blocked(task, runtime_decision) {
            return RunGateDecision::Blocked;
        }
        if replanning_pending_plan
            || runtime_decision.plan_visibility == PlanVisibility::UserVisiblePlan
        {
            return RunGateDecision::PlanGate;
        }
        if is_direct_chat_task(task, intent_contract) {
            return RunGateDecision::DirectChat;
        }
        if is_read_only_task(task, intent_contract)
            && !read_only_task_needs_plan_gate(runtime_decision, intent_contract)
        {
            return RunGateDecision::DirectReadOnly;
        }
        if is_read_only_task(task, intent_contract) {
            return RunGateDecision::DirectReadOnly;
        }
        RunGateDecision::DirectChat
    }
}

pub(crate) fn decide(input: PlanningControlInput<'_>) -> PlanningControlAction {
    if let Some(plan) = approved_plan_for_run(input.session, input.run_id) {
        return PlanningControlAction::ContinueApproved(plan.clone());
    }

    let subject = planning_subject(
        input.session,
        input.run_id,
        input.run_mode,
        input.user_request,
        input.task,
    );

    let replanning_pending_plan = subject.planning_context.is_some();

    match RunGatePolicy::decide(
        &subject.task,
        input.runtime_decision,
        replanning_pending_plan,
    ) {
        RunGateDecision::DirectChat | RunGateDecision::DirectReadOnly => {
            PlanningControlAction::ContinueDirect
        }
        RunGateDecision::Clarify => PlanningControlAction::AskClarification(subject),
        RunGateDecision::PlanGate | RunGateDecision::Blocked => {
            PlanningControlAction::AwaitApproval(subject)
        }
    }
}

pub(crate) fn build_clarification(
    _user_request: &str,
    task: &TaskCompilation,
) -> TaskPlanClarification {
    let question = if task.missing_context.is_empty() {
        task.next_action.description.clone()
    } else {
        let missing = task
            .missing_context
            .iter()
            .map(|item| item.description.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        format!("I need clarification before planning: {missing}")
    };

    let mut options = Vec::new();
    if task.primary_goal == PrimaryGoal::Modify && task.target.kind == TaskTargetKind::Unknown {
        options.push(TaskPlanClarificationOption {
            label: "Provide target".to_owned(),
            response_text: "I will provide the target file/module and expected outcome.".to_owned(),
        });
        options.push(TaskPlanClarificationOption {
            label: "Inspect first".to_owned(),
            response_text:
                "Please inspect the workspace first and infer the target before planning."
                    .to_owned(),
        });
    } else if task.next_action.kind == NextActionKind::ResearchCapabilityGap {
        options.push(TaskPlanClarificationOption {
            label: "Use existing tools".to_owned(),
            response_text: "Plan using only existing built-in tools and capabilities.".to_owned(),
        });
        options.push(TaskPlanClarificationOption {
            label: "Draft capability".to_owned(),
            response_text:
                "Plan a capability draft first, then wait for approval before creating it."
                    .to_owned(),
        });
    } else {
        options.push(TaskPlanClarificationOption {
            label: "Clarify details".to_owned(),
            response_text: "I will provide the missing details before you generate the plan."
                .to_owned(),
        });
        options.push(TaskPlanClarificationOption {
            label: "Infer from context".to_owned(),
            response_text: "Inspect available context first and infer the safest plan.".to_owned(),
        });
    }

    let item = TaskPlanClarificationItem {
        id: ClarificationItemId::new(),
        question: question.clone(),
        options: options.clone(),
        allow_free_text: true,
        required: true,
        default_response: None,
    };
    TaskPlanClarification {
        id: ClarificationId::new(),
        kind: TaskPlanClarificationKind::Clarification,
        submit_mode: TaskPlanClarificationSubmitMode::AllRequired,
        question,
        options,
        allow_free_text: true,
        items: vec![item],
    }
}

fn planning_subject(
    session: &Session,
    run_id: &RunId,
    mode: RunMode,
    user_request: &str,
    task: &TaskCompilation,
) -> PlanningSubject {
    let pending_plan = pending_plan_for_run(session, run_id);
    let request = pending_plan
        .filter(|plan| plan.status == TaskPlanLifecycleStatus::Draft)
        .map(|plan| plan.goal.trim())
        .filter(|goal| !goal.is_empty())
        .unwrap_or_else(|| user_request.trim())
        .to_owned();
    let planning_context = pending_plan_context(session, run_id, user_request);
    PlanningSubject {
        request,
        planning_context,
        task: task.clone(),
        revision: next_revision(session, run_id),
        mode,
    }
}

fn pending_plan_context(session: &Session, run_id: &RunId, user_request: &str) -> Option<String> {
    let current = user_request.trim();
    let plan = pending_plan_for_run(session, run_id)?;
    let previous = plan.goal.trim();
    if previous.is_empty() || current.is_empty() || previous == current {
        return None;
    }
    let inputs = vec![previous.to_owned(), current.to_owned()];
    Some(join_pending_plan_inputs(&inputs))
}

fn pending_plan_for_run<'a>(session: &'a Session, run_id: &RunId) -> Option<&'a TaskPlan> {
    let plan = session.plan.as_ref()?;
    if plan.approved_by_user
        || !matches!(
            plan.status,
            TaskPlanLifecycleStatus::AwaitingApproval
                | TaskPlanLifecycleStatus::Blocked
                | TaskPlanLifecycleStatus::Draft
        )
    {
        return None;
    }
    plan.run_id
        .as_ref()
        .is_some_and(|plan_run_id| plan_run_id == run_id)
        .then_some(plan)
}

fn approved_plan_for_run<'a>(session: &'a Session, run_id: &RunId) -> Option<&'a TaskPlan> {
    let plan = session.plan.as_ref()?;
    if !plan.approved_by_user
        || !matches!(
            plan.status,
            TaskPlanLifecycleStatus::Approved | TaskPlanLifecycleStatus::Running
        )
    {
        return None;
    }
    match plan.run_id.as_ref() {
        Some(plan_run_id) if plan_run_id == run_id => Some(plan),
        _ => None,
    }
}

fn should_request_clarification(
    task: &TaskCompilation,
    runtime_decision: &RuntimeDecision,
) -> bool {
    let analysis = &runtime_decision.requirement_analysis;
    let explicit_no_clarification = analysis
        .clarification_decision
        .as_ref()
        .is_some_and(|decision| !decision.required);
    if task.next_action.kind == NextActionKind::AskClarification {
        return true;
    }
    if !task.missing_context.is_empty() {
        return true;
    }
    if task.primary_goal == PrimaryGoal::Modify && task.target.kind == TaskTargetKind::Unknown {
        if explicit_no_clarification || analysis.discovery_first {
            return false;
        }
        return true;
    }
    runtime_decision
        .capability_map
        .dynamic_tool_policy
        .eligible_for_current_task
        && !task.allow_dynamic_tool
}

fn read_only_task_needs_plan_gate(
    runtime_decision: &RuntimeDecision,
    intent_contract: &RuntimeIntentContract,
) -> bool {
    if intent_contract.requires_plan_gate || intent_contract.requires_user_approval {
        return true;
    }
    runtime_decision.code_step.should_enter
        || runtime_decision
            .execution_graph
            .reasons
            .iter()
            .any(|reason| {
                matches!(
                    reason.as_str(),
                    "real_capability_gap"
                        | "draft_blocker_or_replan_branch"
                        | "heterogeneous_multistep_artifact_task"
                        | "dynamic_extend_eligible"
                        | "explicit_artifact_request"
                        | "done_when_requires_artifact_evidence"
                )
            })
}

fn is_policy_blocked(task: &TaskCompilation, runtime_decision: &RuntimeDecision) -> bool {
    task.primary_goal == PrimaryGoal::Extend
        && task.allow_dynamic_tool
        && !runtime_decision.capability_map.dynamic_tool_policy.enabled
}

fn is_direct_chat_task(task: &TaskCompilation, intent_contract: &RuntimeIntentContract) -> bool {
    task.primary_goal == PrimaryGoal::Answer
        && task.next_action.kind == NextActionKind::AnswerDirectly
        && intent_contract
            .allowed_final_modes
            .contains(&AllowedFinalMode::DirectAnswerWithoutTool)
}

fn is_read_only_task(task: &TaskCompilation, intent_contract: &RuntimeIntentContract) -> bool {
    matches!(
        task.primary_goal,
        PrimaryGoal::Answer | PrimaryGoal::Understand
    ) && matches!(
        task.next_action.kind,
        NextActionKind::AnswerDirectly
            | NextActionKind::InspectWorkspace
            | NextActionKind::Diagnose
    ) && task
        .constraints
        .iter()
        .all(|constraint| constraint.kind != TaskConstraintKind::UserSpecified)
        && !intent_contract.requires_plan_gate
        && !intent_contract.requires_user_approval
}

fn next_revision(session: &Session, run_id: &RunId) -> u64 {
    pending_plan_for_run(session, run_id)
        .map(|plan| plan.revision.saturating_add(1).max(1))
        .unwrap_or(1)
}

fn join_pending_plan_inputs(inputs: &[String]) -> String {
    let mut deduped = Vec::new();
    for input in inputs
        .iter()
        .map(|input| input.trim())
        .filter(|input| !input.is_empty())
    {
        if deduped
            .last()
            .is_some_and(|previous: &&str| *previous == input)
        {
            continue;
        }
        deduped.push(input);
    }
    if deduped.len() <= 1 {
        return deduped.first().copied().unwrap_or_default().to_owned();
    }
    deduped
        .into_iter()
        .enumerate()
        .map(|(index, input)| format!("{}. {input}", index + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CapabilityGroup, CapabilityMap, CompletionDecision, DoneWhen, DynamicToolPolicySnapshot,
        ExecutionGraphTriggerDecision, NextAction, ProjectCapabilitySnapshot,
        RequirementAnalysisReport, StepRunnerTriggerDecision, TaskTarget, ToolExposure,
    };

    fn runtime_decision_with_unknowns(task: &TaskCompilation) -> RuntimeDecision {
        let requirement_analysis = RequirementAnalysisReport {
            action_required: task.primary_goal != PrimaryGoal::Answer,
            work_kind: match task.primary_goal {
                PrimaryGoal::Modify => crate::RequirementWorkKind::ModifyWorkspace,
                PrimaryGoal::Understand => crate::RequirementWorkKind::Inspect,
                PrimaryGoal::Answer => crate::RequirementWorkKind::Answer,
                PrimaryGoal::Extend => crate::RequirementWorkKind::ExtendCapability,
            },
            target_kind: match task.target.kind {
                TaskTargetKind::Code => crate::RequirementTargetKind::Code,
                TaskTargetKind::File => crate::RequirementTargetKind::File,
                TaskTargetKind::Document => crate::RequirementTargetKind::Document,
                TaskTargetKind::Image => crate::RequirementTargetKind::Image,
                TaskTargetKind::ExternalCapability => {
                    crate::RequirementTargetKind::ExternalCapability
                }
                TaskTargetKind::Concept => crate::RequirementTargetKind::Concept,
                TaskTargetKind::Project => crate::RequirementTargetKind::Project,
                TaskTargetKind::Unknown => crate::RequirementTargetKind::Unknown,
            },
            confidence: task.confidence,
            ..RequirementAnalysisReport::default()
        };
        let intent_contract = crate::compile_runtime_intent_contract(task, None);
        let capability_map = CapabilityMap {
            groups: vec![CapabilityGroup::Answer],
            tools: Vec::new(),
            dynamic_tool_policy: DynamicToolPolicySnapshot {
                registered: false,
                enabled: false,
                eligible_for_current_task: false,
                generated_tools_load_mode: "manual".to_owned(),
                allow_temporary_tools: true,
                allow_persistent_tools: false,
                require_validation_before_load: true,
            },
            project: ProjectCapabilitySnapshot {
                root: None,
                languages: Vec::new(),
                unknowns: vec!["project shape is unknown".to_owned()],
            },
            unknowns: vec!["tool capability inventory is unknown".to_owned()],
        };
        let plan_visibility =
            if matches!(task.primary_goal, PrimaryGoal::Modify | PrimaryGoal::Extend) {
                crate::PlanVisibility::UserVisiblePlan
            } else {
                crate::PlanVisibility::None
            };

        RuntimeDecision {
            task: task.clone(),
            requirement_analysis,
            requirement_analysis_failed: false,
            intent_profile: crate::compile_intent_profile(
                task,
                None,
                &capability_map,
                &intent_contract,
            ),
            intent_contract,
            capability_map,
            tool_exposure: ToolExposure {
                tools: Vec::new(),
                hidden_tools: Vec::new(),
            },
            execution_graph: ExecutionGraphTriggerDecision {
                should_enter: false,
                reasons: Vec::new(),
            },
            code_step: StepRunnerTriggerDecision {
                should_enter: false,
                reasons: Vec::new(),
            },
            plan_visibility,
            completion: CompletionDecision::Complete,
            reasons: Vec::new(),
        }
    }

    fn test_task(
        primary_goal: PrimaryGoal,
        target_kind: TaskTargetKind,
        next_action_kind: NextActionKind,
    ) -> TaskCompilation {
        TaskCompilation {
            primary_goal,
            target: TaskTarget {
                kind: target_kind,
                description: "test target".to_owned(),
            },
            constraints: Vec::new(),
            missing_context: Vec::new(),
            evidence_requirements: Vec::new(),
            next_action: NextAction {
                kind: next_action_kind,
                description: "test action".to_owned(),
            },
            allow_dynamic_tool: false,
            done_when: DoneWhen {
                description: "test completion".to_owned(),
            },
            confidence: 0.9,
            evidence: Vec::new(),
        }
    }

    #[test]
    fn auto_run_mode_direct_answer_gate() {
        let task = test_task(
            PrimaryGoal::Answer,
            TaskTargetKind::Concept,
            NextActionKind::AnswerDirectly,
        );
        let decision = runtime_decision_with_unknowns(&task);

        assert_eq!(
            RunGatePolicy::decide(&task, &decision, false),
            RunGateDecision::DirectChat
        );
    }

    #[test]
    fn auto_run_mode_gates_structured_mutation_effects() {
        let task = test_task(
            PrimaryGoal::Modify,
            TaskTargetKind::Code,
            NextActionKind::ModifyWorkspace,
        );
        let decision = runtime_decision_with_unknowns(&task);

        assert_eq!(
            RunGatePolicy::decide(&task, &decision, false),
            RunGateDecision::PlanGate
        );

        let answer_task = test_task(
            PrimaryGoal::Answer,
            TaskTargetKind::Concept,
            NextActionKind::AnswerDirectly,
        );
        let mut code_decision = runtime_decision_with_unknowns(&answer_task);
        code_decision.code_step.should_enter = true;
        code_decision.plan_visibility = PlanVisibility::UserVisiblePlan;

        assert_eq!(
            RunGatePolicy::decide(&answer_task, &code_decision, false),
            RunGateDecision::PlanGate
        );
    }

    #[test]
    fn auto_run_mode_plans_unresolved_modify_after_target_discovery() {
        let task = test_task(
            PrimaryGoal::Modify,
            TaskTargetKind::Project,
            NextActionKind::ModifyWorkspace,
        );
        let decision = runtime_decision_with_unknowns(&task);

        assert_eq!(task.primary_goal, PrimaryGoal::Modify);
        assert_eq!(task.target.kind, TaskTargetKind::Project);
        assert!(task.missing_context.is_empty());
        assert_eq!(
            RunGatePolicy::decide(&task, &decision, false),
            RunGateDecision::PlanGate
        );
    }

    #[test]
    fn auto_run_mode_allows_read_only_evidence_graph_without_plan_gate() {
        let task = test_task(
            PrimaryGoal::Understand,
            TaskTargetKind::ExternalCapability,
            NextActionKind::InspectWorkspace,
        );
        let mut decision = runtime_decision_with_unknowns(&task);
        decision.capability_map.unknowns.clear();
        decision.capability_map.project.unknowns.clear();
        decision.execution_graph.should_enter = true;
        decision.execution_graph.reasons = vec!["web_research_requested".to_owned()];

        assert_eq!(
            RunGatePolicy::decide(&task, &decision, false),
            RunGateDecision::DirectReadOnly
        );
    }
}
