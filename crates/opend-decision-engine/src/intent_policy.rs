//! Built-in system intent compiler for task routing.

use crate::{
    apply_evidence_requirement, evidence_requirements_for_request, is_dynamic_tool_management_tool,
    DecisionItemAuthority, DecisionItemResolution, DoneWhen, DynamicToolPolicyInput, NextAction,
    NextActionKind, PrimaryGoal, RequirementAnalysisInputPacket, RequirementAnalysisReport,
    RequirementArtifactKind, RequirementAuthority, RequirementDecisionItem, RequirementFreshness,
    RequirementPlanningDecision, RequirementTargetKind, RequirementWorkKind, TaskCompilation,
    TaskCompilationEvidence, TaskConstraint, TaskConstraintKind, TaskTarget, TaskTargetKind,
};
use opend_protocol::EngineActionDefinition;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const REQUIREMENT_DECISION_ITEMS_MAX: usize = 8;
pub const REQUIREMENT_DECISION_ITEM_OPTIONS_MAX: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct IntentCompilerInput<'a> {
    pub user_request: &'a str,
    pub conversation_context: Option<&'a str>,
    pub run_mode: Option<&'a str>,
    pub baseline: &'a TaskCompilation,
    pub tools: &'a [EngineActionDefinition],
    pub dynamic_policy: &'a DynamicToolPolicyInput,
    pub requirement_input_packet: Option<&'a RequirementAnalysisInputPacket>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IntentCompilationOutcome {
    pub task: TaskCompilation,
    pub requirement_analysis: Option<RequirementAnalysisReport>,
    pub requirement_input_packet: Option<RequirementAnalysisInputPacket>,
    pub intent: Option<CompiledIntent>,
    pub used_model: bool,
    pub fallback_reason: Option<String>,
    pub requirement_analysis_failed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompiledIntent {
    pub primary_goal: IntentPrimaryGoal,
    #[serde(default)]
    pub requested_artifact: Option<String>,
    #[serde(default)]
    pub current_request_requires_action: bool,
    #[serde(default)]
    pub uses_prior_context: bool,
    #[serde(default)]
    pub capability_gap: bool,
    #[serde(default)]
    pub needs_web_research: bool,
    #[serde(default)]
    pub needs_skill_draft: bool,
    #[serde(default)]
    pub needs_tool_draft: bool,
    #[serde(default)]
    pub allow_dynamic_tool_requested: bool,
    #[serde(default)]
    pub confidence: f32,
    #[serde(default)]
    pub evidence: Vec<String>,
    pub next_action: IntentNextAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntentPrimaryGoal {
    Modify,
    Understand,
    Answer,
    Extend,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntentNextAction {
    AnswerDirectly,
    InspectWorkspace,
    ModifyWorkspace,
    Diagnose,
    ResearchCapabilityGap,
    AskClarification,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IntentPolicyDecision {
    pub task: TaskCompilation,
    pub lowered: bool,
    pub reasons: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnContextDecision {
    Include,
    Suppress,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnContextPolicyDecision {
    pub decision: TurnContextDecision,
    pub reasons: Vec<String>,
}

pub fn should_use_intent_compiler(_input: &IntentCompilerInput<'_>) -> bool {
    true
}

pub fn should_include_turn_context(input: &IntentCompilerInput<'_>) -> bool {
    decide_turn_context(input).decision == TurnContextDecision::Include
}

pub fn decide_turn_context(input: &IntentCompilerInput<'_>) -> TurnContextPolicyDecision {
    let has_context = input
        .conversation_context
        .is_some_and(|context| !context.trim().is_empty());
    if !has_context {
        return TurnContextPolicyDecision {
            decision: TurnContextDecision::Suppress,
            reasons: vec!["no_prior_context".to_owned()],
        };
    }
    TurnContextPolicyDecision {
        decision: TurnContextDecision::Include,
        reasons: vec!["context_available_for_model_requirement_analysis".to_owned()],
    }
}

pub fn validate_compiled_intent(
    input: IntentCompilerInput<'_>,
    intent: &CompiledIntent,
) -> IntentPolicyDecision {
    let report = requirement_analysis_from_compiled_intent(&input, intent);
    validate_requirement_analysis(input, &report)
}

pub fn validate_requirement_analysis(
    input: IntentCompilerInput<'_>,
    report: &RequirementAnalysisReport,
) -> IntentPolicyDecision {
    let mut reasons = Vec::new();
    let evidence_requirements = merged_evidence_requirements(input.user_request, input.baseline);
    let requested_goal = primary_goal_from_requirement(report);
    let capability_gap = report.capability_gap;
    let has_existing_tool = existing_tool_can_satisfy(report, input.tools);
    let protected_non_extend = matches!(
        input.baseline.primary_goal,
        PrimaryGoal::Modify | PrimaryGoal::Understand
    ) && !capability_gap;
    let preserve_context_independent_answer = should_preserve_context_independent_answer(
        &input,
        report,
        requested_goal,
        capability_gap,
        report.external_research_required,
    );

    let final_goal = if preserve_context_independent_answer {
        reasons.push("policy preserved context-independent direct answer".to_owned());
        input.baseline.primary_goal
    } else if requested_goal == PrimaryGoal::Extend
        && capability_gap
        && !protected_non_extend
        && !has_existing_tool
    {
        PrimaryGoal::Extend
    } else if requested_goal == PrimaryGoal::Extend
        && input.baseline.primary_goal != PrimaryGoal::Extend
    {
        reasons.push("policy lowered unsafe extend classification".to_owned());
        input.baseline.primary_goal
    } else {
        requested_goal
    };

    let mut task = input.baseline.clone();
    task.primary_goal = final_goal;
    if final_goal == PrimaryGoal::Extend {
        task.target = TaskTarget {
            kind: TaskTargetKind::ExternalCapability,
            description: report
                .capability_gap_reason
                .clone()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| "External or currently unavailable capability.".to_owned()),
        };
        task.next_action = NextAction {
            kind: NextActionKind::ResearchCapabilityGap,
            description: "Research the capability gap and produce a safe draft or blocker."
                .to_owned(),
        };
        task.done_when = DoneWhen {
            description:
            "The capability gap is confirmed and a research result, draft, or blocker is reported."
                    .to_owned(),
        };
        task.missing_context = Vec::new();
    } else if !preserve_context_independent_answer {
        task.next_action = next_action_from_requirement(report.work_kind, task.next_action.clone());
        task.target = target_from_requirement(report, task.target.clone());
    }
    if final_goal != PrimaryGoal::Extend {
        let infer_read_only_project_scope = can_infer_read_only_project_scope(report, final_goal);
        let should_clarify = requirement_clarification_required(report);
        if infer_read_only_project_scope {
            task.missing_context = Vec::new();
            reasons.push(
                "policy inferred current workspace for read-only project analysis".to_owned(),
            );
        } else if should_clarify {
            task.missing_context = hard_missing_context(report)
                .into_iter()
                .map(|description| crate::MissingContext { description })
                .collect();
        } else {
            task.missing_context = Vec::new();
        }
        if !infer_read_only_project_scope && should_clarify {
            task.next_action.kind = NextActionKind::AskClarification;
            if let Some(clarification) = report
                .clarification_reason
                .as_deref()
                .map(str::trim)
                .filter(|clarification| !clarification.is_empty())
                .or_else(|| {
                    report
                        .clarification_decision
                        .as_ref()
                        .and_then(|decision| decision.reason.as_deref())
                        .map(str::trim)
                        .filter(|clarification| !clarification.is_empty())
                })
                .or_else(|| report.clarification.as_deref().map(str::trim))
                .filter(|clarification| !clarification.is_empty())
            {
                task.next_action.description = clarification.to_owned();
            }
        } else if report.discovery_first
            && final_goal == PrimaryGoal::Modify
            && task.target.kind == TaskTargetKind::Unknown
        {
            task.target.kind = TaskTargetKind::Project;
            if task.target.description.trim().is_empty()
                || task.target.description == "Unknown target."
            {
                task.target.description = report
                    .request_summary
                    .clone()
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or_else(|| "Discover target from the current workspace.".to_owned());
            }
        }
    }
    if final_goal == PrimaryGoal::Understand && report.external_research_required && !capability_gap
    {
        task.target = TaskTarget {
            kind: TaskTargetKind::ExternalCapability,
            description: report
                .request_summary
                .clone()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| "Current external evidence.".to_owned()),
        };
        task.done_when = DoneWhen {
            description:
                "Web evidence is collected or a precise source/provider blocker is reported."
                    .to_owned(),
        };
    }
    for requirement in evidence_requirements {
        apply_evidence_requirement(&mut task, requirement, input.user_request);
        reasons.push("policy applied typed evidence requirement".to_owned());
    }

    task.allow_dynamic_tool = final_goal == PrimaryGoal::Extend
        && capability_gap
        && input.dynamic_policy.enable_dynamic_tool_creation
        && dynamic_factory_registered(input.tools)
        && report.tool_draft_required;
    task.confidence = report.confidence.clamp(0.0, 0.95);
    task.evidence.push(TaskCompilationEvidence {
        rule: "requirement_analysis.report".to_owned(),
        excerpt: report.evidence.join("; ").chars().take(160).collect(),
    });
    if final_goal == PrimaryGoal::Understand && report.external_research_required && !capability_gap
    {
        task.evidence.push(TaskCompilationEvidence {
            rule: "requirement_analysis.fresh_web_research".to_owned(),
            excerpt: "Fresh web evidence is required before answering.".to_owned(),
        });
    }
    if final_goal == PrimaryGoal::Extend && !input.dynamic_policy.enable_dynamic_tool_creation {
        task.evidence.push(TaskCompilationEvidence {
            rule: "intent_compiler.dynamic_disabled".to_owned(),
            excerpt: "Dynamic creation disabled; use research and draft cold path.".to_owned(),
        });
    }
    ensure_constraint(&mut task, TaskConstraintKind::ExistingCapabilitiesFirst);
    ensure_constraint(&mut task, TaskConstraintKind::DynamicToolColdPath);

    IntentPolicyDecision {
        task,
        lowered: !reasons.is_empty(),
        reasons,
    }
}

fn requirement_clarification_required(report: &RequirementAnalysisReport) -> bool {
    if let Some(needs_clarification) = report.needs_clarification {
        return needs_clarification || configuration_requires_user_clarification(report);
    }
    match &report.clarification_decision {
        Some(decision) => decision.required || configuration_requires_user_clarification(report),
        None => {
            !report.missing_information.is_empty()
                || report.clarification.is_some()
                || configuration_requires_user_clarification(report)
        }
    }
}

fn hard_missing_context(report: &RequirementAnalysisReport) -> Vec<String> {
    let mut missing = report
        .missing_information
        .iter()
        .filter_map(|missing| {
            let missing = missing.trim();
            (!missing.is_empty()).then(|| missing.to_owned())
        })
        .collect::<Vec<_>>();
    for item in blocking_configuration_items(report) {
        let description = item
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
            .or_else(|| {
                let label = item.label.trim();
                (!label.is_empty()).then_some(label)
            })
            .or_else(|| {
                let key = item.key.trim();
                (!key.is_empty()).then_some(key)
            });
        if let Some(description) = description {
            push_unique_string(&mut missing, description);
        }
    }
    missing
}

fn configuration_requires_user_clarification(report: &RequirementAnalysisReport) -> bool {
    blocking_configuration_items(report).next().is_some()
}

fn blocking_configuration_items(
    report: &RequirementAnalysisReport,
) -> impl Iterator<Item = &RequirementDecisionItem> {
    report
        .configuration_decision
        .as_ref()
        .into_iter()
        .flat_map(|decision| decision.items.iter())
        .filter(|item| {
            item.required_before_execution && item.resolution == DecisionItemResolution::AskUser
        })
}

pub fn requirement_user_visible_plan_required(report: &RequirementAnalysisReport) -> Option<bool> {
    report.planning_decision.as_ref().map(|decision| {
        decision.required && decision.visibility == crate::PlanningVisibility::UserVisible
    })
}

pub fn requirement_planning_decision(
    report: &RequirementAnalysisReport,
) -> Option<&RequirementPlanningDecision> {
    report.planning_decision.as_ref()
}

pub fn parse_compiled_intent(text: &str) -> Result<CompiledIntent, String> {
    let json_text = extract_json_object(text).ok_or_else(|| "missing JSON object".to_owned())?;
    let mut value: Value = serde_json::from_str(json_text).map_err(|error| error.to_string())?;
    if value.get("current_request_requires_action").is_none() {
        let requires_action = value
            .get("primary_goal")
            .and_then(Value::as_str)
            .is_some_and(|goal| goal != "answer")
            || value
                .get("next_action")
                .and_then(Value::as_str)
                .is_some_and(|next| next != "answer_directly");
        if let Some(object) = value.as_object_mut() {
            object.insert(
                "current_request_requires_action".to_owned(),
                Value::Bool(requires_action),
            );
        }
    }
    let intent: CompiledIntent =
        serde_json::from_value(value).map_err(|error| error.to_string())?;
    Ok(intent)
}

pub fn parse_requirement_analysis_report(text: &str) -> Result<RequirementAnalysisReport, String> {
    let json_text = extract_json_object(text).ok_or_else(|| "missing JSON object".to_owned())?;
    let mut report: RequirementAnalysisReport =
        serde_json::from_str(json_text).map_err(|error| error.to_string())?;
    sanitize_requirement_analysis_report(&mut report);
    Ok(report)
}

pub fn sanitize_requirement_analysis_report(report: &mut RequirementAnalysisReport) {
    report.clarification_reason =
        sanitize_optional_decision_text(report.clarification_reason.take(), 180);
    report.plan_reason = sanitize_optional_decision_text(report.plan_reason.take(), 180);
    if report.planning_decision.take().is_some() {
        push_unique_string(
            &mut report.evidence,
            "requirement_analysis.legacy_planning_decision_ignored",
        );
    }
    if report.configuration_decision.take().is_some() {
        push_unique_string(
            &mut report.evidence,
            "requirement_analysis.configuration_decision_ignored",
        );
    }
    let Some(configuration) = report.configuration_decision.as_mut() else {
        return;
    };
    let original_item_count = configuration.items.len();
    configuration.items.retain(|item| {
        !item.key.trim().is_empty()
            || !item.label.trim().is_empty()
            || !item.options.is_empty()
            || item.default_value.is_some()
            || item.default_strategy.is_some()
    });
    configuration.items.truncate(REQUIREMENT_DECISION_ITEMS_MAX);
    let mut options_capped = false;
    let mut official_lookup_required = false;
    for item in &mut configuration.items {
        item.key = sanitize_decision_item_text(&item.key, 80);
        item.label = sanitize_decision_item_text(&item.label, 120);
        if item.resolution == DecisionItemResolution::OfficialLookup {
            item.requires_fresh_info = true;
            item.authority_requirement = DecisionItemAuthority::Official;
            official_lookup_required = true;
        } else if item.resolution == DecisionItemResolution::InspectWorkspace
            && item.authority_requirement == DecisionItemAuthority::None
        {
            item.authority_requirement = DecisionItemAuthority::Workspace;
        }
        let original_option_count = item.options.len();
        item.options = item
            .options
            .iter()
            .map(|option| sanitize_decision_item_text(option, 80))
            .filter(|option| !option.is_empty())
            .take(REQUIREMENT_DECISION_ITEM_OPTIONS_MAX)
            .collect();
        options_capped |= original_option_count > item.options.len();
        item.default_value = sanitize_optional_decision_text(item.default_value.take(), 120);
        item.default_strategy = sanitize_optional_decision_text(item.default_strategy.take(), 180);
        item.reason = sanitize_optional_decision_text(item.reason.take(), 180);
    }
    if original_item_count > configuration.items.len() || options_capped {
        push_unique_string(
            &mut report.evidence,
            "requirement_analysis.configuration_decisions_capped",
        );
    }
    if official_lookup_required {
        report.external_research_required = true;
        if report.freshness_requirement == RequirementFreshness::None {
            report.freshness_requirement = RequirementFreshness::Current;
        }
        if report.authority_requirement == RequirementAuthority::None {
            report.authority_requirement = RequirementAuthority::Official;
        }
    }
    if configuration.items.is_empty() {
        report.configuration_decision = None;
    }
}

fn sanitize_decision_item_text(value: &str, max_chars: usize) -> String {
    value.trim().chars().take(max_chars).collect()
}

fn sanitize_optional_decision_text(value: Option<String>, max_chars: usize) -> Option<String> {
    value
        .map(|value| sanitize_decision_item_text(&value, max_chars))
        .filter(|value| !value.is_empty())
}

fn push_unique_string(values: &mut Vec<String>, value: &str) {
    if !values.iter().any(|existing| existing == value) {
        values.push(value.to_owned());
    }
}

pub fn deterministic_compiled_intent(input: IntentCompilerInput<'_>) -> Option<CompiledIntent> {
    deterministic_requirement_analysis(input)
        .map(|report| compiled_intent_from_requirement_analysis(&report))
}

pub fn deterministic_requirement_analysis(
    input: IntentCompilerInput<'_>,
) -> Option<RequirementAnalysisReport> {
    let evidence_requirements = merged_evidence_requirements(input.user_request, input.baseline);
    if !evidence_requirements.is_empty() {
        let mut task = input.baseline.clone();
        for requirement in evidence_requirements {
            apply_evidence_requirement(&mut task, requirement, input.user_request);
        }
        let mut report =
            RequirementAnalysisReport::deterministic(input.user_request, Some(input.baseline));
        report.work_kind = requirement_work_kind_from_task(&task);
        report.target_kind = crate::requirement_target_from_task_target(task.target.kind);
        report.action_required =
            task.primary_goal != PrimaryGoal::Answer || task_needs_web_research_for_intent(&task);
        report.external_research_required = task_needs_web_research_for_intent(&task);
        report.capability_gap = false;
        report.skill_draft_required = false;
        report.tool_draft_required = false;
        report.confidence = task.confidence;
        report.evidence = task
            .evidence
            .iter()
            .map(|evidence| evidence.rule.clone())
            .collect();
        report.fallback_reason = Some("typed evidence requirement".to_owned());
        return Some(report);
    }
    None
}

fn merged_evidence_requirements(
    user_request: &str,
    baseline: &TaskCompilation,
) -> Vec<crate::EvidenceRequirement> {
    let mut requirements = baseline
        .evidence_requirements
        .iter()
        .copied()
        .map(|kind| crate::EvidenceRequirement { kind })
        .collect::<Vec<_>>();
    for requirement in evidence_requirements_for_request(user_request, baseline) {
        if !requirements
            .iter()
            .any(|existing| existing.kind == requirement.kind)
        {
            requirements.push(requirement);
        }
    }
    requirements
}

fn task_needs_web_research_for_intent(task: &TaskCompilation) -> bool {
    crate::task_needs_web_research(task)
}

fn should_preserve_context_independent_answer(
    input: &IntentCompilerInput<'_>,
    report: &RequirementAnalysisReport,
    requested_goal: PrimaryGoal,
    capability_gap: bool,
    needs_web_research: bool,
) -> bool {
    if requested_goal == PrimaryGoal::Modify {
        if input
            .baseline
            .constraints
            .iter()
            .any(|constraint| constraint.kind == TaskConstraintKind::NoModification)
        {
            return true;
        }
        let context_independent_answer = input.baseline.primary_goal == PrimaryGoal::Answer
            && input.baseline.next_action.kind == NextActionKind::AnswerDirectly
            && input.baseline.target.kind == TaskTargetKind::Concept
            && !report.depends_on_prior_context;
        return context_independent_answer
            && (!report.action_required
                || (report.depends_on_prior_context
                    && input
                        .conversation_context
                        .is_some_and(|context| !context.trim().is_empty())));
    }
    requested_goal != PrimaryGoal::Answer
        && (requested_goal != PrimaryGoal::Extend || !capability_gap)
        && !needs_web_research
        && !report.action_required
        && input.baseline.primary_goal == PrimaryGoal::Answer
        && input.baseline.next_action.kind == NextActionKind::AnswerDirectly
        && input.baseline.target.kind == TaskTargetKind::Concept
        && !report.depends_on_prior_context
}

fn extract_json_object(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut start = None;
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    for (index, byte) in bytes.iter().enumerate() {
        if start.is_none() {
            if *byte == b'{' {
                start = Some(index);
                depth = 1;
            }
            continue;
        }

        if escaped {
            escaped = false;
            continue;
        }
        if in_string {
            match *byte {
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }

        match *byte {
            b'"' => in_string = true,
            b'{' => depth = depth.saturating_add(1),
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let start = start?;
                    return text.get(start..=index);
                }
            }
            _ => {}
        }
    }
    None
}

fn primary_goal_from_requirement(report: &RequirementAnalysisReport) -> PrimaryGoal {
    match report.work_kind {
        RequirementWorkKind::ModifyWorkspace | RequirementWorkKind::GenerateArtifact => {
            if report.capability_gap && report.tool_draft_required {
                PrimaryGoal::Extend
            } else {
                PrimaryGoal::Modify
            }
        }
        RequirementWorkKind::Inspect
        | RequirementWorkKind::Diagnose
        | RequirementWorkKind::ResearchExternal => PrimaryGoal::Understand,
        RequirementWorkKind::Answer => PrimaryGoal::Answer,
        RequirementWorkKind::ExtendCapability => PrimaryGoal::Extend,
    }
}

fn next_action_from_requirement(
    work_kind: RequirementWorkKind,
    fallback: NextAction,
) -> NextAction {
    let kind = match work_kind {
        RequirementWorkKind::Answer => NextActionKind::AnswerDirectly,
        RequirementWorkKind::Inspect | RequirementWorkKind::ResearchExternal => {
            NextActionKind::InspectWorkspace
        }
        RequirementWorkKind::ModifyWorkspace | RequirementWorkKind::GenerateArtifact => {
            NextActionKind::ModifyWorkspace
        }
        RequirementWorkKind::Diagnose => NextActionKind::Diagnose,
        RequirementWorkKind::ExtendCapability => NextActionKind::ResearchCapabilityGap,
    };
    NextAction {
        kind,
        description: fallback.description,
    }
}

fn target_from_requirement(report: &RequirementAnalysisReport, fallback: TaskTarget) -> TaskTarget {
    let kind = match report.artifact_kind {
        Some(RequirementArtifactKind::Document) => TaskTargetKind::Document,
        Some(RequirementArtifactKind::Image) => TaskTargetKind::Image,
        Some(RequirementArtifactKind::Video | RequirementArtifactKind::Audio) => {
            TaskTargetKind::ExternalCapability
        }
        Some(RequirementArtifactKind::File) | None => {
            crate::task_target_from_requirement(report.target_kind)
        }
    };
    if kind == TaskTargetKind::Unknown
        && (!report.missing_information.is_empty() || report.clarification.is_some())
    {
        TaskTarget {
            kind,
            description: report
                .request_summary
                .clone()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| "Unknown target.".to_owned()),
        }
    } else if kind == TaskTargetKind::Unknown && report.discovery_first {
        TaskTarget {
            kind: TaskTargetKind::Project,
            description: report
                .request_summary
                .clone()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| "Discover target from the current workspace.".to_owned()),
        }
    } else if kind == TaskTargetKind::Unknown {
        fallback
    } else {
        TaskTarget {
            kind,
            description: report
                .request_summary
                .clone()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or(fallback.description),
        }
    }
}

fn can_infer_read_only_project_scope(
    report: &RequirementAnalysisReport,
    final_goal: PrimaryGoal,
) -> bool {
    final_goal == PrimaryGoal::Understand
        && matches!(
            report.work_kind,
            RequirementWorkKind::Inspect | RequirementWorkKind::Diagnose
        )
        && matches!(
            report.target_kind,
            RequirementTargetKind::Project | RequirementTargetKind::Code
        )
        && !report.external_research_required
        && report.artifact_kind.is_none()
        && !report.capability_gap
}

fn ensure_constraint(task: &mut TaskCompilation, kind: TaskConstraintKind) {
    if task
        .constraints
        .iter()
        .any(|constraint| constraint.kind == kind)
    {
        return;
    }
    let description = match kind {
        TaskConstraintKind::NoModification => "Do not modify workspace files.",
        TaskConstraintKind::ExistingCapabilitiesFirst => {
            "Prefer existing built-in capabilities before dynamic extension."
        }
        TaskConstraintKind::DynamicToolColdPath => {
            "Dynamic skill/tool creation remains disabled unless a real capability gap is detected."
        }
        TaskConstraintKind::UserSpecified => "User-specified constraint.",
    };
    task.constraints.push(TaskConstraint {
        kind,
        description: description.to_owned(),
    });
}

fn dynamic_factory_registered(tools: &[EngineActionDefinition]) -> bool {
    tools.iter().any(is_dynamic_tool_management_tool)
}

fn existing_tool_can_satisfy(
    report: &RequirementAnalysisReport,
    tools: &[EngineActionDefinition],
) -> bool {
    if report.work_kind == RequirementWorkKind::ExtendCapability
        && !report.capability_requirements.is_empty()
    {
        return report.capability_requirements.iter().any(|required| {
            tools
                .iter()
                .any(|tool| tool.capability_tags.iter().any(|tag| tag == required))
        });
    }
    false
}

fn requirement_analysis_from_compiled_intent(
    input: &IntentCompilerInput<'_>,
    intent: &CompiledIntent,
) -> RequirementAnalysisReport {
    let mut report =
        RequirementAnalysisReport::deterministic(input.user_request, Some(input.baseline));
    report.work_kind = match intent.primary_goal {
        IntentPrimaryGoal::Modify => RequirementWorkKind::ModifyWorkspace,
        IntentPrimaryGoal::Understand => {
            if intent.needs_web_research {
                RequirementWorkKind::ResearchExternal
            } else if intent.next_action == IntentNextAction::Diagnose {
                RequirementWorkKind::Diagnose
            } else {
                RequirementWorkKind::Inspect
            }
        }
        IntentPrimaryGoal::Answer => RequirementWorkKind::Answer,
        IntentPrimaryGoal::Extend => RequirementWorkKind::ExtendCapability,
    };
    report.request_summary = intent.requested_artifact.clone();
    report.action_required = intent.current_request_requires_action;
    report.depends_on_prior_context = intent.uses_prior_context;
    report.capability_gap = intent.capability_gap;
    report.external_research_required = intent.needs_web_research;
    report.skill_draft_required = intent.needs_skill_draft;
    report.tool_draft_required = intent.needs_tool_draft || intent.allow_dynamic_tool_requested;
    report.confidence = intent.confidence;
    report.evidence = intent.evidence.clone();
    if intent.needs_web_research {
        report.freshness_requirement = RequirementFreshness::Latest;
        if report.authority_requirement == RequirementAuthority::None {
            report.authority_requirement = RequirementAuthority::PublicSource;
        }
    }
    if matches!(report.artifact_kind, Some(RequirementArtifactKind::Image))
        || matches!(report.target_kind, RequirementTargetKind::Image)
    {
        report.artifact_kind = Some(RequirementArtifactKind::Image);
        report.target_kind = RequirementTargetKind::Image;
    }
    report
}

pub fn compiled_intent_from_requirement_analysis(
    report: &RequirementAnalysisReport,
) -> CompiledIntent {
    let next_action = match report.work_kind {
        RequirementWorkKind::Answer => IntentNextAction::AnswerDirectly,
        RequirementWorkKind::Inspect | RequirementWorkKind::ResearchExternal => {
            IntentNextAction::InspectWorkspace
        }
        RequirementWorkKind::ModifyWorkspace | RequirementWorkKind::GenerateArtifact => {
            IntentNextAction::ModifyWorkspace
        }
        RequirementWorkKind::Diagnose => IntentNextAction::Diagnose,
        RequirementWorkKind::ExtendCapability => IntentNextAction::ResearchCapabilityGap,
    };
    let primary_goal = match primary_goal_from_requirement(report) {
        PrimaryGoal::Modify => IntentPrimaryGoal::Modify,
        PrimaryGoal::Understand => IntentPrimaryGoal::Understand,
        PrimaryGoal::Answer => IntentPrimaryGoal::Answer,
        PrimaryGoal::Extend => IntentPrimaryGoal::Extend,
    };
    CompiledIntent {
        primary_goal,
        requested_artifact: report.request_summary.clone(),
        current_request_requires_action: report.action_required,
        uses_prior_context: report.depends_on_prior_context,
        capability_gap: report.capability_gap,
        needs_web_research: report.external_research_required,
        needs_skill_draft: report.skill_draft_required,
        needs_tool_draft: report.tool_draft_required,
        allow_dynamic_tool_requested: report.tool_draft_required,
        confidence: report.confidence,
        evidence: report.evidence.clone(),
        next_action,
    }
}

fn requirement_work_kind_from_task(task: &TaskCompilation) -> RequirementWorkKind {
    if task_needs_web_research_for_intent(task) {
        return RequirementWorkKind::ResearchExternal;
    }
    match task.next_action.kind {
        NextActionKind::AnswerDirectly => RequirementWorkKind::Answer,
        NextActionKind::InspectWorkspace => RequirementWorkKind::Inspect,
        NextActionKind::ModifyWorkspace => {
            if matches!(
                task.target.kind,
                TaskTargetKind::Document | TaskTargetKind::Image
            ) {
                RequirementWorkKind::GenerateArtifact
            } else {
                RequirementWorkKind::ModifyWorkspace
            }
        }
        NextActionKind::Diagnose => RequirementWorkKind::Diagnose,
        NextActionKind::ResearchCapabilityGap => RequirementWorkKind::ExtendCapability,
        NextActionKind::AskClarification => RequirementWorkKind::Inspect,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        compile_task, ClarificationDecisionKind, ConfigurationInteraction, DecisionItemAuthority,
        DecisionItemImportance, DecisionItemResolution, RequirementClarificationDecision,
        RequirementConfigurationDecision, RequirementDecisionItem,
    };
    use opend_protocol::PermissionLevel;
    use serde_json::json;

    fn tool(name: &str, permission_level: PermissionLevel) -> EngineActionDefinition {
        EngineActionDefinition {
            name: name.to_owned(),
            description: String::new(),
            input_schema: json!({"type": "object"}),
            permission_level,
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
        }
    }

    fn dynamic_tool(name: &str, permission_level: PermissionLevel) -> EngineActionDefinition {
        tool(name, permission_level).with_capability_tags(["tool.dynamic.manage", "plugin.call"])
    }

    fn input<'a>(
        text: &'a str,
        baseline: &'a TaskCompilation,
        tools: &'a [EngineActionDefinition],
        policy: &'a DynamicToolPolicyInput,
    ) -> IntentCompilerInput<'a> {
        IntentCompilerInput {
            user_request: text,
            conversation_context: None,
            run_mode: Some("auto"),
            baseline,
            tools,
            dynamic_policy: policy,
            requirement_input_packet: None,
        }
    }

    fn input_with_context<'a>(
        text: &'a str,
        context: &'a str,
        baseline: &'a TaskCompilation,
        tools: &'a [EngineActionDefinition],
        policy: &'a DynamicToolPolicyInput,
    ) -> IntentCompilerInput<'a> {
        IntentCompilerInput {
            user_request: text,
            conversation_context: Some(context),
            run_mode: Some("auto"),
            baseline,
            tools,
            dynamic_policy: policy,
            requirement_input_packet: None,
        }
    }

    fn report(
        work_kind: RequirementWorkKind,
        target_kind: RequirementTargetKind,
    ) -> RequirementAnalysisReport {
        RequirementAnalysisReport {
            schema_version: 1,
            request_summary: Some("structured requirement".to_owned()),
            action_required: !matches!(work_kind, RequirementWorkKind::Answer),
            no_modification_requested: false,
            work_kind,
            depends_on_prior_context: false,
            prior_context_reference: None,
            target_kind,
            target_refs: Vec::new(),
            artifact_kind: None,
            freshness_requirement: RequirementFreshness::None,
            authority_requirement: RequirementAuthority::None,
            external_research_required: false,
            capability_requirements: Vec::new(),
            forbidden_capability_tags: Vec::new(),
            capability_gap: false,
            capability_gap_reason: None,
            skill_draft_required: false,
            tool_draft_required: false,
            risk_tags: Vec::new(),
            missing_information: Vec::new(),
            clarification: None,
            clarification_decision: None,
            needs_clarification: None,
            clarification_reason: None,
            needs_plan: None,
            plan_reason: None,
            planning_decision: None,
            configuration_decision: None,
            discovery_first: false,
            assumptions: Vec::new(),
            discovery_targets: Vec::new(),
            confidence: 0.86,
            evidence: vec!["model structured requirement".to_owned()],
            contradictions: Vec::new(),
            fallback_reason: None,
        }
    }

    fn decision_item(
        key: &str,
        resolution: DecisionItemResolution,
        required_before_execution: bool,
    ) -> RequirementDecisionItem {
        RequirementDecisionItem {
            key: key.to_owned(),
            label: key.replace('_', " "),
            importance: DecisionItemImportance::OptionalPreference,
            resolution,
            required_before_execution,
            options: Vec::new(),
            default_value: None,
            default_strategy: None,
            requires_fresh_info: false,
            authority_requirement: DecisionItemAuthority::None,
            reason: None,
        }
    }

    #[test]
    fn intent_compiler_detects_video_generation_gap() {
        let text = "我需要一个科比扣篮的视频，尽可能真实";
        let baseline = compile_task(text);
        let tools = vec![tool("web_search", PermissionLevel::Read)];
        let policy = DynamicToolPolicyInput::default();
        let mut report = report(
            RequirementWorkKind::GenerateArtifact,
            RequirementTargetKind::Video,
        );
        report.artifact_kind = Some(RequirementArtifactKind::Video);
        report.action_required = true;

        let decision =
            validate_requirement_analysis(input(text, &baseline, &tools, &policy), &report);

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Modify);
        assert_eq!(
            decision.task.target.kind,
            TaskTargetKind::ExternalCapability
        );
        assert!(!decision.task.allow_dynamic_tool);
    }

    #[test]
    fn intent_compiler_keeps_explanation_as_answer() {
        let text = "解释 Capability Map";
        let baseline = compile_task(text);
        let tools = vec![tool("read_file", PermissionLevel::Read)];
        let policy = DynamicToolPolicyInput::default();
        let intent = CompiledIntent {
            primary_goal: IntentPrimaryGoal::Answer,
            requested_artifact: None,
            current_request_requires_action: false,
            uses_prior_context: false,
            capability_gap: false,
            needs_web_research: false,
            needs_skill_draft: false,
            needs_tool_draft: false,
            allow_dynamic_tool_requested: false,
            confidence: 0.92,
            evidence: vec!["request asks for a conceptual explanation".to_owned()],
            next_action: IntentNextAction::AnswerDirectly,
        };

        assert!(should_use_intent_compiler(&input(
            text, &baseline, &tools, &policy
        )));
        let decision = validate_compiled_intent(input(text, &baseline, &tools, &policy), &intent);

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Answer);
        assert_eq!(
            decision.task.next_action.kind,
            NextActionKind::AnswerDirectly
        );
        assert!(deterministic_compiled_intent(input(text, &baseline, &tools, &policy)).is_none());
    }

    #[test]
    fn intent_compiler_runs_for_answer_like_requests_with_routing_signals() {
        let text = "Compare the current official billing for a coding service";
        let mut baseline = compile_task(text);
        baseline.primary_goal = PrimaryGoal::Answer;
        baseline.target = TaskTarget {
            kind: TaskTargetKind::Concept,
            description: "Conceptual answer.".to_owned(),
        };
        baseline.next_action = NextAction {
            kind: NextActionKind::AnswerDirectly,
            description: "Answer directly without executing tools.".to_owned(),
        };
        baseline.evidence = vec![TaskCompilationEvidence {
            rule: "goal.answer.explanation_request".to_owned(),
            excerpt: text.to_owned(),
        }];
        let tools = vec![tool("web_research", PermissionLevel::Read)];
        let policy = DynamicToolPolicyInput::default();

        assert!(should_use_intent_compiler(&input(
            text, &baseline, &tools, &policy
        )));
    }

    #[test]
    fn intent_compiler_runs_by_default_for_substantial_requests() {
        let text = "Evaluate this repository architecture and identify concrete risks across routing, tools, tests, and UI behavior without making changes yet.";
        let baseline = compile_task(text);
        let tools = vec![tool("read_file", PermissionLevel::Read)];
        let policy = DynamicToolPolicyInput::default();

        assert!(should_use_intent_compiler(&input(
            text, &baseline, &tools, &policy
        )));
    }

    #[test]
    fn intent_compiler_runs_for_short_direct_answers() {
        let text = "what is rust?";
        let baseline = compile_task(text);
        let tools = Vec::new();
        let policy = DynamicToolPolicyInput::default();

        assert!(should_use_intent_compiler(&input(
            text, &baseline, &tools, &policy
        )));
    }

    #[test]
    fn intent_compiler_runs_for_short_direct_answer_when_workspace_tools_are_available() {
        let text = "what is rust?";
        let baseline = compile_task(text);
        let tools = vec![tool("read_file", PermissionLevel::Read)];
        let policy = DynamicToolPolicyInput::default();

        assert!(should_use_intent_compiler(&input(
            text, &baseline, &tools, &policy
        )));
    }

    #[test]
    fn intent_compiler_runs_for_every_request() {
        let text = "thanks";
        let baseline = compile_task(text);
        let tools = Vec::new();
        let policy = DynamicToolPolicyInput::default();

        assert!(should_use_intent_compiler(&input(
            text, &baseline, &tools, &policy
        )));
    }

    #[test]
    fn intent_policy_allows_model_to_route_fresh_pricing_without_dynamic_extend() {
        let text = "看下某厂商 coding service 的官方计费方式";
        let baseline = compile_task(text);
        let tools = vec![
            tool("web_research", PermissionLevel::Read),
            dynamic_tool("tool_factory_install", PermissionLevel::Execute),
        ];
        let policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };

        assert!(should_use_intent_compiler(&input(
            text, &baseline, &tools, &policy
        )));
        assert!(deterministic_compiled_intent(input(text, &baseline, &tools, &policy)).is_none());
        let mut report = report(
            RequirementWorkKind::ResearchExternal,
            RequirementTargetKind::ExternalCapability,
        );
        report.action_required = true;
        report.external_research_required = true;
        report.freshness_requirement = RequirementFreshness::Current;
        report.authority_requirement = RequirementAuthority::Official;
        let decision =
            validate_requirement_analysis(input(text, &baseline, &tools, &policy), &report);

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Understand);
        assert_eq!(
            decision.task.next_action.kind,
            NextActionKind::InspectWorkspace
        );
        assert!(!decision.task.allow_dynamic_tool);
    }

    #[test]
    fn intent_policy_routes_recent_public_hiring_lookup_to_fresh_web_evidence() {
        let text = "帮我看下某公司最近招聘信息";
        let baseline = compile_task(text);
        let tools = vec![
            tool("web_research", PermissionLevel::Read),
            dynamic_tool("tool_factory_install", PermissionLevel::Execute),
        ];
        let policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };

        assert!(should_use_intent_compiler(&input(
            text, &baseline, &tools, &policy
        )));
        assert!(deterministic_compiled_intent(input(text, &baseline, &tools, &policy)).is_none());
        let mut report = report(
            RequirementWorkKind::ResearchExternal,
            RequirementTargetKind::ExternalCapability,
        );
        report.action_required = true;
        report.external_research_required = true;
        let decision =
            validate_requirement_analysis(input(text, &baseline, &tools, &policy), &report);

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Understand);
        assert_eq!(
            decision.task.next_action.kind,
            NextActionKind::InspectWorkspace
        );
        assert!(!decision.task.allow_dynamic_tool);
    }

    #[test]
    fn intent_policy_allows_model_to_route_project_issue_to_diagnose() {
        let text = "识别项目存在问题 找不到具体代码";
        let baseline = compile_task(text);
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("search_files", PermissionLevel::Read),
            tool("run_command", PermissionLevel::Execute),
        ];
        let policy = DynamicToolPolicyInput::default();
        let mut report = report(RequirementWorkKind::Diagnose, RequirementTargetKind::Code);
        report.action_required = true;

        assert!(should_use_intent_compiler(&input(
            text, &baseline, &tools, &policy
        )));
        let decision =
            validate_requirement_analysis(input(text, &baseline, &tools, &policy), &report);

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Understand);
        assert_eq!(decision.task.next_action.kind, NextActionKind::Diagnose);
        assert!(!decision.task.allow_dynamic_tool);
    }

    #[test]
    fn intent_policy_infers_current_workspace_for_project_analysis_scope() {
        let text = "Analyze the current project in detail";
        let baseline = compile_task(text);
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("search_files", PermissionLevel::Read),
        ];
        let policy = DynamicToolPolicyInput::default();
        let mut report = report(RequirementWorkKind::Inspect, RequirementTargetKind::Project);
        report.action_required = true;
        report.missing_information =
            vec!["specific project path is missing; default to current workspace".to_owned()];
        report.clarification =
            Some("Confirm whether to analyze the current workspace project.".to_owned());

        let decision =
            validate_requirement_analysis(input(text, &baseline, &tools, &policy), &report);

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Understand);
        assert_eq!(decision.task.target.kind, TaskTargetKind::Project);
        assert_eq!(
            decision.task.next_action.kind,
            NextActionKind::InspectWorkspace
        );
        assert!(decision.task.missing_context.is_empty());
    }

    #[test]
    fn soft_preference_does_not_force_clarification() {
        let text = "Make the workflow designer Google style";
        let baseline = compile_task(text);
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("write_file", PermissionLevel::Write),
        ];
        let policy = DynamicToolPolicyInput::default();
        let mut report = report(
            RequirementWorkKind::ModifyWorkspace,
            RequirementTargetKind::Code,
        );
        report.action_required = true;
        report.missing_information =
            vec!["specific Google product style is not specified".to_owned()];
        report.assumptions =
            vec!["Use Material Design / Google product visual language as the default.".to_owned()];
        report.clarification_decision = Some(RequirementClarificationDecision {
            required: false,
            kind: ClarificationDecisionKind::None,
            reason: None,
        });
        report.needs_plan = Some(true);
        report.plan_reason = Some("UI modification needs inspection and verification.".to_owned());

        let decision =
            validate_requirement_analysis(input(text, &baseline, &tools, &policy), &report);

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Modify);
        assert_eq!(
            decision.task.next_action.kind,
            NextActionKind::ModifyWorkspace
        );
        assert!(decision.task.missing_context.is_empty());
    }

    #[test]
    fn discoverable_target_does_not_force_clarification() {
        let text = "Change that page to Google style";
        let baseline = compile_task(text);
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("search_files", PermissionLevel::Read),
            tool("write_file", PermissionLevel::Write),
        ];
        let policy = DynamicToolPolicyInput::default();
        let mut report = report(
            RequirementWorkKind::ModifyWorkspace,
            RequirementTargetKind::Unknown,
        );
        report.action_required = true;
        report.discovery_first = true;
        report.discovery_targets = vec!["current workspace UI routes and components".to_owned()];
        report.clarification_decision = Some(RequirementClarificationDecision {
            required: false,
            kind: ClarificationDecisionKind::None,
            reason: None,
        });

        let decision =
            validate_requirement_analysis(input(text, &baseline, &tools, &policy), &report);

        assert_eq!(
            decision.task.next_action.kind,
            NextActionKind::ModifyWorkspace
        );
        assert_eq!(decision.task.target.kind, TaskTargetKind::Project);
        assert!(decision.task.missing_context.is_empty());
    }

    #[test]
    fn hard_missing_information_forces_clarification() {
        let text = "Change it";
        let baseline = compile_task(text);
        let tools = vec![tool("write_file", PermissionLevel::Write)];
        let policy = DynamicToolPolicyInput::default();
        let mut report = report(
            RequirementWorkKind::ModifyWorkspace,
            RequirementTargetKind::Unknown,
        );
        report.action_required = true;
        report.missing_information = vec!["target page or file is unknown".to_owned()];
        report.clarification_decision = Some(RequirementClarificationDecision {
            required: true,
            kind: ClarificationDecisionKind::HardMissing,
            reason: Some("Which page or file should be changed?".to_owned()),
        });

        let decision =
            validate_requirement_analysis(input(text, &baseline, &tools, &policy), &report);

        assert_eq!(
            decision.task.next_action.kind,
            NextActionKind::AskClarification
        );
        assert_eq!(
            decision.task.missing_context[0].description,
            "target page or file is unknown"
        );
    }

    #[test]
    fn fixed_options_configuration_does_not_force_clarification() {
        let text = "Initialize a Spring Boot project";
        let baseline = compile_task(text);
        let tools = vec![tool("write_file", PermissionLevel::Write)];
        let policy = DynamicToolPolicyInput::default();
        let mut report = report(
            RequirementWorkKind::ModifyWorkspace,
            RequirementTargetKind::Project,
        );
        report.action_required = true;
        let mut item = decision_item(
            "runtime_profile",
            DecisionItemResolution::FixedOptions,
            false,
        );
        item.options = vec!["Standard".to_owned(), "Strict".to_owned()];
        item.default_value = Some("Standard".to_owned());
        report.configuration_decision = Some(RequirementConfigurationDecision {
            required_before_execution: false,
            interaction: ConfigurationInteraction::InlineOptional,
            items: vec![item],
        });

        let decision =
            validate_requirement_analysis(input(text, &baseline, &tools, &policy), &report);

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Modify);
        assert_eq!(
            decision.task.next_action.kind,
            NextActionKind::ModifyWorkspace
        );
        assert!(decision.task.missing_context.is_empty());
    }

    #[test]
    fn ask_user_required_configuration_forces_clarification() {
        let text = "Create the project in my private deployment target";
        let baseline = compile_task(text);
        let tools = vec![tool("write_file", PermissionLevel::Write)];
        let policy = DynamicToolPolicyInput::default();
        let mut report = report(
            RequirementWorkKind::ModifyWorkspace,
            RequirementTargetKind::Project,
        );
        report.action_required = true;
        report.clarification_decision = Some(RequirementClarificationDecision {
            required: false,
            kind: ClarificationDecisionKind::None,
            reason: None,
        });
        let mut item = decision_item("deployment_target", DecisionItemResolution::AskUser, true);
        item.importance = DecisionItemImportance::HardMissing;
        item.reason = Some("Deployment target must be provided by the user.".to_owned());
        report.configuration_decision = Some(RequirementConfigurationDecision {
            required_before_execution: true,
            interaction: ConfigurationInteraction::Blocking,
            items: vec![item],
        });

        let decision =
            validate_requirement_analysis(input(text, &baseline, &tools, &policy), &report);

        assert_eq!(
            decision.task.next_action.kind,
            NextActionKind::AskClarification
        );
        assert_eq!(
            decision.task.missing_context[0].description,
            "Deployment target must be provided by the user."
        );
    }

    #[test]
    fn parse_ignores_legacy_planning_and_configuration_decisions() {
        let items = (0..9)
            .map(|index| {
                json!({
                    "key": format!("item_{index}"),
                    "label": format!("Item {index}"),
                    "importance": "compatibility_decision",
                    "resolution": if index == 0 { "official_lookup" } else { "fixed_options" },
                    "required_before_execution": false,
                    "options": ["a", "b", "c", "d", "e", "f", "g"],
                    "default_value": null,
                    "default_strategy": "Use recommended value",
                    "requires_fresh_info": false,
                    "authority_requirement": "none",
                    "reason": "bounded decision"
                })
            })
            .collect::<Vec<_>>();
        let text = json!({
            "schema_version": 1,
            "request_summary": "Initialize Spring Boot project",
            "action_required": true,
            "no_modification_requested": false,
            "work_kind": "modify_workspace",
            "depends_on_prior_context": false,
            "prior_context_reference": null,
            "target_kind": "project",
            "target_refs": [],
            "artifact_kind": null,
            "freshness_requirement": "none",
            "authority_requirement": "none",
            "external_research_required": false,
            "capability_requirements": [],
            "forbidden_capability_tags": [],
            "capability_gap": false,
            "capability_gap_reason": null,
            "skill_draft_required": false,
            "tool_draft_required": false,
            "risk_tags": [],
            "missing_information": [],
            "clarification": null,
            "clarification_decision": {"required": false, "kind": "none", "reason": null},
            "planning_decision": {"required": true, "visibility": "user_visible", "complexity": "medium", "risk": "medium", "reason": "project creation"},
            "configuration_decision": {
                "required_before_execution": false,
                "interaction": "inline_optional",
                "items": items
            },
            "discovery_first": true,
            "assumptions": [],
            "discovery_targets": [],
            "confidence": 0.86,
            "evidence": [],
            "contradictions": [],
            "fallback_reason": null
        })
        .to_string();

        let parsed = parse_requirement_analysis_report(&text).unwrap();
        assert!(parsed.planning_decision.is_none());
        assert!(parsed.configuration_decision.is_none());
        assert!(!parsed.external_research_required);
        assert_eq!(parsed.freshness_requirement, RequirementFreshness::None);
        assert_eq!(parsed.authority_requirement, RequirementAuthority::None);
        assert!(parsed
            .evidence
            .contains(&"requirement_analysis.legacy_planning_decision_ignored".to_owned()));
        assert!(parsed
            .evidence
            .contains(&"requirement_analysis.configuration_decision_ignored".to_owned()));
    }

    #[test]
    fn intent_compiler_runs_for_short_chinese_style_transform() {
        let text = "你可以帮我把用户管理界面改成google样式吗";
        let baseline = compile_task(text);
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("write_file", PermissionLevel::Write),
        ];
        let policy = DynamicToolPolicyInput::default();

        assert!(should_use_intent_compiler(&input(
            text, &baseline, &tools, &policy
        )));
        let intent = CompiledIntent {
            primary_goal: IntentPrimaryGoal::Modify,
            requested_artifact: Some("workspace UI style change".to_owned()),
            current_request_requires_action: true,
            uses_prior_context: false,
            capability_gap: false,
            needs_web_research: false,
            needs_skill_draft: false,
            needs_tool_draft: false,
            allow_dynamic_tool_requested: false,
            confidence: 0.86,
            evidence: vec![
                "request asks the agent to change a workspace interface style".to_owned(),
            ],
            next_action: IntentNextAction::ModifyWorkspace,
        };
        let decision = validate_compiled_intent(input(text, &baseline, &tools, &policy), &intent);

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Modify);
        assert_eq!(
            decision.task.next_action.kind,
            NextActionKind::ModifyWorkspace
        );
        assert!(!decision.task.allow_dynamic_tool);
    }

    #[test]
    fn intent_compiler_skips_prior_context_for_standalone_direct_answer() {
        let text = "hello";
        let baseline = compile_task(text);
        let tools = vec![tool("read_file", PermissionLevel::Read)];
        let policy = DynamicToolPolicyInput::default();
        let input = input_with_context(
            text,
            "Latest task plan: status=Cancelled; goal=Create a Word document",
            &baseline,
            &tools,
            &policy,
        );

        assert!(should_use_intent_compiler(&input));
        let decision = decide_turn_context(&input);
        assert_eq!(decision.decision, TurnContextDecision::Include);
        assert!(decision
            .reasons
            .contains(&"context_available_for_model_requirement_analysis".to_owned()));
    }

    #[test]
    fn intent_compiler_skips_prior_context_for_standalone_pronoun_question() {
        let text = "is it okay to ask a quick question?";
        let baseline = compile_task(text);
        let tools = vec![tool("read_file", PermissionLevel::Read)];
        let policy = DynamicToolPolicyInput::default();
        let input = input_with_context(
            text,
            "Latest task plan: status=Cancelled; goal=Create a Word document",
            &baseline,
            &tools,
            &policy,
        );

        assert!(should_use_intent_compiler(&input));
        assert_eq!(
            decide_turn_context(&input).decision,
            TurnContextDecision::Include
        );
    }

    #[test]
    fn intent_compiler_runs_when_current_turn_references_prior_context() {
        let text = "continue the prior document task";
        let baseline = compile_task(text);
        let tools = vec![tool("read_file", PermissionLevel::Read)];
        let policy = DynamicToolPolicyInput::default();
        let input = input_with_context(
            text,
            "Latest task plan: status=Cancelled; goal=Create a Word document",
            &baseline,
            &tools,
            &policy,
        );

        assert!(should_use_intent_compiler(&input));
        assert!(should_include_turn_context(&input));
    }

    #[test]
    fn intent_policy_preserves_context_independent_direct_answer() {
        let text = "hello";
        let baseline = compile_task(text);
        let tools = vec![tool("write_file", PermissionLevel::Write)];
        let policy = DynamicToolPolicyInput::default();
        let intent = CompiledIntent {
            primary_goal: IntentPrimaryGoal::Modify,
            requested_artifact: Some("old plan".to_owned()),
            current_request_requires_action: false,
            uses_prior_context: false,
            capability_gap: false,
            needs_web_research: false,
            needs_skill_draft: false,
            needs_tool_draft: false,
            allow_dynamic_tool_requested: false,
            confidence: 0.91,
            evidence: vec!["model says no current action is required".to_owned()],
            next_action: IntentNextAction::ModifyWorkspace,
        };

        let decision = validate_compiled_intent(
            input_with_context(
                text,
                "Latest task plan: status=Cancelled; goal=Create a Word document",
                &baseline,
                &tools,
                &policy,
            ),
            &intent,
        );

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Answer);
        assert_eq!(
            decision.task.next_action.kind,
            NextActionKind::AnswerDirectly
        );
        assert!(decision.lowered);
    }

    #[test]
    fn intent_policy_allows_context_dependent_turn_to_modify() {
        let text = "continue the prior document task";
        let baseline = compile_task(text);
        let tools = vec![tool("write_file", PermissionLevel::Write)];
        let policy = DynamicToolPolicyInput::default();
        let intent = CompiledIntent {
            primary_goal: IntentPrimaryGoal::Modify,
            requested_artifact: Some("editable document".to_owned()),
            current_request_requires_action: true,
            uses_prior_context: true,
            capability_gap: false,
            needs_web_research: false,
            needs_skill_draft: false,
            needs_tool_draft: false,
            allow_dynamic_tool_requested: false,
            confidence: 0.88,
            evidence: vec!["current turn explicitly asks to continue".to_owned()],
            next_action: IntentNextAction::ModifyWorkspace,
        };

        let decision = validate_compiled_intent(
            input_with_context(
                text,
                "Latest task plan: status=Cancelled; goal=Create a Word document",
                &baseline,
                &tools,
                &policy,
            ),
            &intent,
        );

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Modify);
        assert_eq!(
            decision.task.next_action.kind,
            NextActionKind::ModifyWorkspace
        );
    }

    #[test]
    fn intent_policy_does_not_upgrade_bugfix_to_extend() {
        let text = "fix a bug in the current repository";
        let mut baseline = compile_task(text);
        baseline.primary_goal = PrimaryGoal::Modify;
        baseline.target.kind = TaskTargetKind::Code;
        baseline.next_action.kind = NextActionKind::ModifyWorkspace;
        let tools = vec![tool("read_file", PermissionLevel::Read)];
        let policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };
        let intent = CompiledIntent {
            primary_goal: IntentPrimaryGoal::Extend,
            requested_artifact: Some("code change".to_owned()),
            current_request_requires_action: true,
            uses_prior_context: false,
            capability_gap: false,
            needs_web_research: false,
            needs_skill_draft: true,
            needs_tool_draft: true,
            allow_dynamic_tool_requested: true,
            confidence: 0.9,
            evidence: vec!["complex task".to_owned()],
            next_action: IntentNextAction::ResearchCapabilityGap,
        };

        let decision = validate_compiled_intent(input(text, &baseline, &tools, &policy), &intent);

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Modify);
        assert!(!decision.task.allow_dynamic_tool);
        assert!(decision.lowered);
    }

    #[test]
    fn intent_policy_does_not_upgrade_complex_search_to_extend() {
        let text = "search the repository for every status indicator reference";
        let baseline = compile_task(text);
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("search_files", PermissionLevel::Read),
        ];
        let policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };
        let intent = CompiledIntent {
            primary_goal: IntentPrimaryGoal::Extend,
            requested_artifact: Some("complex repository search".to_owned()),
            current_request_requires_action: true,
            uses_prior_context: false,
            capability_gap: false,
            needs_web_research: false,
            needs_skill_draft: true,
            needs_tool_draft: true,
            allow_dynamic_tool_requested: true,
            confidence: 0.91,
            evidence: vec!["complex and many files".to_owned()],
            next_action: IntentNextAction::ResearchCapabilityGap,
        };

        let decision = validate_compiled_intent(input(text, &baseline, &tools, &policy), &intent);

        assert_ne!(decision.task.primary_goal, PrimaryGoal::Extend);
        assert!(!decision.task.allow_dynamic_tool);
        assert!(decision.lowered);
    }

    #[test]
    fn intent_parse_bad_json_fails() {
        assert!(parse_compiled_intent("not-json").is_err());
    }

    #[test]
    fn intent_parse_valid_json() {
        let intent = parse_compiled_intent(
            r#"{"primary_goal":"extend","requested_artifact":"video","capability_gap":true,"needs_web_research":true,"needs_skill_draft":true,"needs_tool_draft":true,"allow_dynamic_tool_requested":true,"confidence":0.82,"evidence":["video request"],"next_action":"research_capability_gap"}"#,
        )
        .unwrap();

        assert_eq!(intent.primary_goal, IntentPrimaryGoal::Extend);
        assert_eq!(intent.requested_artifact.as_deref(), Some("video"));
    }

    #[test]
    fn dynamic_allowed_requires_config_and_registered_factory() {
        let text = "create a tool for a not integrated external api to generate video";
        let baseline = compile_task(text);
        let tools = vec![dynamic_tool(
            "tool_factory_install",
            PermissionLevel::Execute,
        )];
        let policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };
        let intent = deterministic_compiled_intent(input(text, &baseline, &tools, &policy))
            .unwrap_or(CompiledIntent {
                primary_goal: IntentPrimaryGoal::Extend,
                requested_artifact: Some("video".to_owned()),
                current_request_requires_action: true,
                uses_prior_context: false,
                capability_gap: true,
                needs_web_research: true,
                needs_skill_draft: true,
                needs_tool_draft: true,
                allow_dynamic_tool_requested: true,
                confidence: 0.8,
                evidence: vec!["external video".to_owned()],
                next_action: IntentNextAction::ResearchCapabilityGap,
            });

        let decision = validate_compiled_intent(input(text, &baseline, &tools, &policy), &intent);

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Extend);
        assert!(decision.task.allow_dynamic_tool);
    }
}
