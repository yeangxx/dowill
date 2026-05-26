//! Built-in system intent compiler for task routing.

use crate::{
    apply_evidence_requirement, evidence_requirements_for_request,
    intent_signals::{normalize, RequestSignals},
    is_dynamic_tool_management_tool, DoneWhen, DynamicToolPolicyInput, NextAction, NextActionKind,
    PrimaryGoal, TaskCompilation, TaskCompilationEvidence, TaskConstraint, TaskConstraintKind,
    TaskTarget, TaskTargetKind,
};
use opend_protocol::EngineActionDefinition;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq)]
pub struct IntentCompilerInput<'a> {
    pub user_request: &'a str,
    pub conversation_context: Option<&'a str>,
    pub baseline: &'a TaskCompilation,
    pub tools: &'a [EngineActionDefinition],
    pub dynamic_policy: &'a DynamicToolPolicyInput,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IntentCompilationOutcome {
    pub task: TaskCompilation,
    pub intent: Option<CompiledIntent>,
    pub used_model: bool,
    pub fallback_reason: Option<String>,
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

pub fn should_use_intent_compiler(input: &IntentCompilerInput<'_>) -> bool {
    if input.baseline.primary_goal == PrimaryGoal::Extend {
        return false;
    }
    should_include_turn_context(input)
        || request_should_bypass_intent_compiler(input.user_request, input.baseline, input.tools)
            == IntentCompilerBypassDecision::UseCompiler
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
    if turn_references_prior_context(input.user_request) {
        return TurnContextPolicyDecision {
            decision: TurnContextDecision::Include,
            reasons: vec!["current_turn_references_prior_context".to_owned()],
        };
    }
    if input.baseline.primary_goal == PrimaryGoal::Answer
        && input.baseline.next_action.kind == NextActionKind::AnswerDirectly
    {
        return TurnContextPolicyDecision {
            decision: TurnContextDecision::Suppress,
            reasons: vec!["current_turn_is_context_independent_direct_answer".to_owned()],
        };
    }
    if !input.baseline.missing_context.is_empty()
        || input.baseline.target.kind == TaskTargetKind::Unknown
    {
        return TurnContextPolicyDecision {
            decision: TurnContextDecision::Include,
            reasons: vec!["current_turn_needs_context_resolution".to_owned()],
        };
    }
    TurnContextPolicyDecision {
        decision: TurnContextDecision::Suppress,
        reasons: vec!["current_turn_is_self_contained".to_owned()],
    }
}

pub fn validate_compiled_intent(
    input: IntentCompilerInput<'_>,
    intent: &CompiledIntent,
) -> IntentPolicyDecision {
    let mut reasons = Vec::new();
    let user_text = normalize(input.user_request);
    let evidence_requirements = merged_evidence_requirements(input.user_request, input.baseline);
    let requested_goal = primary_goal_from_intent(intent.primary_goal);
    let capability_gap =
        intent.capability_gap || RequestSignals::analyze(input.user_request).external_artifact;
    let has_existing_tool = existing_tool_can_satisfy(&user_text, input.tools);
    let protected_non_extend = matches!(
        input.baseline.primary_goal,
        PrimaryGoal::Modify | PrimaryGoal::Understand
    ) && !capability_gap;
    let preserve_context_independent_answer = should_preserve_context_independent_answer(
        &input,
        intent,
        requested_goal,
        capability_gap,
        intent.needs_web_research,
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
            description: intent
                .requested_artifact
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
        task.next_action = next_action_from_intent(intent.next_action, task.next_action.clone());
    }
    if final_goal == PrimaryGoal::Understand && intent.needs_web_research && !capability_gap {
        task.target = TaskTarget {
            kind: TaskTargetKind::ExternalCapability,
            description: intent
                .requested_artifact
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
        && intent.allow_dynamic_tool_requested;
    task.confidence = intent.confidence.clamp(0.0, 0.95);
    task.evidence.push(TaskCompilationEvidence {
        rule: "intent_compiler.model".to_owned(),
        excerpt: intent.evidence.join("; ").chars().take(160).collect(),
    });
    if final_goal == PrimaryGoal::Understand && intent.needs_web_research && !capability_gap {
        task.evidence.push(TaskCompilationEvidence {
            rule: "intent_compiler.fresh_web_research".to_owned(),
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

pub fn parse_compiled_intent(text: &str) -> Result<CompiledIntent, String> {
    let json_text = extract_json_object(text).ok_or_else(|| "missing JSON object".to_owned())?;
    let intent: CompiledIntent =
        serde_json::from_str(json_text).map_err(|error| error.to_string())?;
    Ok(intent)
}

pub fn deterministic_compiled_intent(input: IntentCompilerInput<'_>) -> Option<CompiledIntent> {
    let signals = RequestSignals::analyze(input.user_request);
    let evidence_requirements = merged_evidence_requirements(input.user_request, input.baseline);
    if !evidence_requirements.is_empty() {
        let mut task = input.baseline.clone();
        for requirement in evidence_requirements {
            apply_evidence_requirement(&mut task, requirement, input.user_request);
        }
        return Some(CompiledIntent {
            primary_goal: intent_primary_goal_from_task(task.primary_goal),
            requested_artifact: Some(task.target.description.clone()),
            current_request_requires_action: task.primary_goal != PrimaryGoal::Answer
                || task_needs_web_research_for_intent(&task),
            uses_prior_context: false,
            capability_gap: false,
            needs_web_research: task_needs_web_research_for_intent(&task),
            needs_skill_draft: false,
            needs_tool_draft: false,
            allow_dynamic_tool_requested: false,
            confidence: task.confidence,
            evidence: task
                .evidence
                .iter()
                .map(|evidence| evidence.rule.clone())
                .collect(),
            next_action: intent_next_action_from_task(task.next_action.kind),
        });
    }
    if signals.external_artifact {
        return Some(CompiledIntent {
            primary_goal: IntentPrimaryGoal::Extend,
            requested_artifact: Some(external_artifact_name(&signals)),
            current_request_requires_action: true,
            uses_prior_context: false,
            capability_gap: true,
            needs_web_research: signals.web_research_request,
            needs_skill_draft: true,
            needs_tool_draft: true,
            allow_dynamic_tool_requested: true,
            confidence: 0.72,
            evidence: vec![
                "request asks for an artifact that requires an unavailable capability".to_owned(),
            ],
            next_action: IntentNextAction::ResearchCapabilityGap,
        });
    }
    None
}

fn task_has_evidence_requirements(task: &TaskCompilation) -> bool {
    !task.evidence_requirements.is_empty()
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

fn intent_primary_goal_from_task(goal: PrimaryGoal) -> IntentPrimaryGoal {
    match goal {
        PrimaryGoal::Modify => IntentPrimaryGoal::Modify,
        PrimaryGoal::Understand => IntentPrimaryGoal::Understand,
        PrimaryGoal::Answer => IntentPrimaryGoal::Answer,
        PrimaryGoal::Extend => IntentPrimaryGoal::Extend,
    }
}

fn intent_next_action_from_task(action: NextActionKind) -> IntentNextAction {
    match action {
        NextActionKind::AnswerDirectly => IntentNextAction::AnswerDirectly,
        NextActionKind::InspectWorkspace => IntentNextAction::InspectWorkspace,
        NextActionKind::ModifyWorkspace => IntentNextAction::ModifyWorkspace,
        NextActionKind::Diagnose => IntentNextAction::Diagnose,
        NextActionKind::ResearchCapabilityGap => IntentNextAction::ResearchCapabilityGap,
        NextActionKind::AskClarification => IntentNextAction::AskClarification,
    }
}

fn task_needs_web_research_for_intent(task: &TaskCompilation) -> bool {
    crate::task_needs_web_research(task)
}

fn should_preserve_context_independent_answer(
    input: &IntentCompilerInput<'_>,
    intent: &CompiledIntent,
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
            && !turn_references_prior_context(input.user_request);
        return context_independent_answer
            && (!intent.current_request_requires_action
                || (intent.uses_prior_context
                    && input
                        .conversation_context
                        .is_some_and(|context| !context.trim().is_empty())));
    }
    requested_goal != PrimaryGoal::Answer
        && (requested_goal != PrimaryGoal::Extend || !capability_gap)
        && !needs_web_research
        && input.baseline.primary_goal == PrimaryGoal::Answer
        && input.baseline.next_action.kind == NextActionKind::AnswerDirectly
        && input.baseline.target.kind == TaskTargetKind::Concept
        && !turn_references_prior_context(input.user_request)
}

fn extract_json_object(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if end < start {
        return None;
    }
    Some(&text[start..=end])
}

fn primary_goal_from_intent(goal: IntentPrimaryGoal) -> PrimaryGoal {
    match goal {
        IntentPrimaryGoal::Modify => PrimaryGoal::Modify,
        IntentPrimaryGoal::Understand => PrimaryGoal::Understand,
        IntentPrimaryGoal::Answer => PrimaryGoal::Answer,
        IntentPrimaryGoal::Extend => PrimaryGoal::Extend,
    }
}

fn next_action_from_intent(intent: IntentNextAction, fallback: NextAction) -> NextAction {
    let kind = match intent {
        IntentNextAction::AnswerDirectly => NextActionKind::AnswerDirectly,
        IntentNextAction::InspectWorkspace => NextActionKind::InspectWorkspace,
        IntentNextAction::ModifyWorkspace => NextActionKind::ModifyWorkspace,
        IntentNextAction::Diagnose => NextActionKind::Diagnose,
        IntentNextAction::ResearchCapabilityGap => NextActionKind::ResearchCapabilityGap,
        IntentNextAction::AskClarification => NextActionKind::AskClarification,
    };
    NextAction {
        kind,
        description: fallback.description,
    }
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

fn existing_tool_can_satisfy(text: &str, tools: &[EngineActionDefinition]) -> bool {
    if request_implies_video(text) {
        return tools
            .iter()
            .any(|tool| tool.name.to_ascii_lowercase().contains("video"));
    }
    false
}

fn turn_references_prior_context(input: &str) -> bool {
    RequestSignals::analyze(input).references_prior_context
}

fn request_implies_video(text: &str) -> bool {
    RequestSignals::analyze(text).video_artifact
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IntentCompilerBypassDecision {
    UseCompiler,
    BypassDirectAnswer,
}

fn request_should_bypass_intent_compiler(
    user_request: &str,
    baseline: &TaskCompilation,
    tools: &[EngineActionDefinition],
) -> IntentCompilerBypassDecision {
    if task_has_evidence_requirements(baseline)
        || !evidence_requirements_for_request(user_request, baseline).is_empty()
        || request_has_any_route_signal(user_request)
    {
        return IntentCompilerBypassDecision::UseCompiler;
    }
    let signals = RequestSignals::analyze(user_request);
    if baseline.primary_goal == PrimaryGoal::Answer
        && baseline.next_action.kind == NextActionKind::AnswerDirectly
        && baseline.target.kind == TaskTargetKind::Concept
        && !signals.substantial_user_content
    {
        if has_workspace_action_tools(tools) {
            return IntentCompilerBypassDecision::UseCompiler;
        }
        return IntentCompilerBypassDecision::BypassDirectAnswer;
    }
    IntentCompilerBypassDecision::UseCompiler
}

fn has_workspace_action_tools(tools: &[EngineActionDefinition]) -> bool {
    tools.iter().any(|tool| {
        matches!(
            tool.permission_level,
            opend_protocol::PermissionLevel::Read
                | opend_protocol::PermissionLevel::Write
                | opend_protocol::PermissionLevel::Execute
        )
    })
}

fn request_has_any_route_signal(user_request: &str) -> bool {
    let signals = RequestSignals::analyze(user_request);
    signals.action.needs_intent_resolution()
        || signals.real_capability_gap()
        || signals.web_research_request
        || signals.external_lookup_action
        || signals.freshness_or_authority
        || signals.commercial_public_fact
        || signals.public_dynamic_fact
        || signals.workspace_inspection
        || signals.diagnostic
        || signals.workspace_scope
        || signals.code_scope
        || signals.diagnosis_or_issue
        || signals.location_request
        || signals.file_target
        || signals.code_target
        || signals.project_target
        || signals.presentation_target
        || signals.document_target
        || signals.external_artifact
}

fn external_artifact_name(signals: &RequestSignals) -> String {
    if signals.video_artifact {
        "video generation".to_owned()
    } else if signals.audio_artifact {
        "audio generation".to_owned()
    } else if signals.image_artifact {
        "image generation".to_owned()
    } else {
        "external capability artifact".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile_task;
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
            baseline,
            tools,
            dynamic_policy: policy,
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
            baseline,
            tools,
            dynamic_policy: policy,
        }
    }

    #[test]
    fn intent_compiler_detects_video_generation_gap() {
        let text = "我需要一个科比扣篮的视频，尽可能真实";
        let baseline = compile_task(text);
        let tools = vec![tool("web_search", PermissionLevel::Read)];
        let policy = DynamicToolPolicyInput::default();

        let intent = deterministic_compiled_intent(input(text, &baseline, &tools, &policy))
            .expect("video request should compile");
        let decision = validate_compiled_intent(input(text, &baseline, &tools, &policy), &intent);

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Extend);
        assert!(intent.capability_gap);
        assert!(intent.needs_web_research);
        assert!(intent.needs_tool_draft);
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
    fn intent_compiler_still_skips_short_direct_answers() {
        let text = "what is rust?";
        let baseline = compile_task(text);
        let tools = Vec::new();
        let policy = DynamicToolPolicyInput::default();

        assert!(!should_use_intent_compiler(&input(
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
        let deterministic = deterministic_compiled_intent(input(text, &baseline, &tools, &policy))
            .expect("fresh external evidence policy should route without model luck");
        assert_eq!(deterministic.primary_goal, IntentPrimaryGoal::Understand);
        assert!(deterministic.needs_web_research);
        assert!(!deterministic.capability_gap);
        assert_eq!(
            deterministic.next_action,
            IntentNextAction::InspectWorkspace
        );
        let intent = CompiledIntent {
            primary_goal: IntentPrimaryGoal::Understand,
            requested_artifact: Some("current external source evidence".to_owned()),
            current_request_requires_action: true,
            uses_prior_context: false,
            capability_gap: false,
            needs_web_research: true,
            needs_skill_draft: false,
            needs_tool_draft: false,
            allow_dynamic_tool_requested: false,
            confidence: 0.86,
            evidence: vec!["current external facts require web evidence".to_owned()],
            next_action: IntentNextAction::InspectWorkspace,
        };
        let decision = validate_compiled_intent(input(text, &baseline, &tools, &policy), &intent);

        assert_eq!(intent.primary_goal, IntentPrimaryGoal::Understand);
        assert!(intent.needs_web_research);
        assert!(!intent.capability_gap);
        assert!(!intent.needs_tool_draft);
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
        let deterministic = deterministic_compiled_intent(input(text, &baseline, &tools, &policy))
            .expect("recent public facts require evidence without model luck");

        assert_eq!(deterministic.primary_goal, IntentPrimaryGoal::Understand);
        assert_eq!(
            deterministic.next_action,
            IntentNextAction::InspectWorkspace
        );
        assert!(deterministic.needs_web_research);
        assert!(!deterministic.capability_gap);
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
        let intent = CompiledIntent {
            primary_goal: IntentPrimaryGoal::Understand,
            requested_artifact: Some("project issue location".to_owned()),
            current_request_requires_action: true,
            uses_prior_context: false,
            capability_gap: false,
            needs_web_research: false,
            needs_skill_draft: false,
            needs_tool_draft: false,
            allow_dynamic_tool_requested: false,
            confidence: 0.88,
            evidence: vec!["request asks to inspect project code and locate issues".to_owned()],
            next_action: IntentNextAction::Diagnose,
        };

        assert!(should_use_intent_compiler(&input(
            text, &baseline, &tools, &policy
        )));
        let decision = validate_compiled_intent(input(text, &baseline, &tools, &policy), &intent);

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Understand);
        assert_eq!(decision.task.next_action.kind, NextActionKind::Diagnose);
        assert!(!decision.task.allow_dynamic_tool);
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
        assert_eq!(decision.decision, TurnContextDecision::Suppress);
        assert!(decision
            .reasons
            .contains(&"current_turn_is_context_independent_direct_answer".to_owned()));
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
            TurnContextDecision::Suppress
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
            uses_prior_context: true,
            capability_gap: false,
            needs_web_research: false,
            needs_skill_draft: false,
            needs_tool_draft: false,
            allow_dynamic_tool_requested: false,
            confidence: 0.91,
            evidence: vec!["prior plan exists".to_owned()],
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
        let baseline = compile_task(text);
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
