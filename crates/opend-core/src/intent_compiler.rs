//! Model-backed adapter for the pure decision-engine intent policy.

use opend_decision_engine::{
    compiled_intent_from_requirement_analysis, parse_compiled_intent,
    parse_requirement_analysis_report, should_use_intent_compiler, validate_compiled_intent,
    validate_requirement_analysis, IntentCompilationOutcome, IntentCompilerInput,
    RequirementAnalysisReport,
};
use opend_model::{
    ModelCallContext, ModelError, ModelEvent, ModelGateway, ModelRequest, ModelResult, ToolChoice,
};
use opend_protocol::{Message, MessageRole};
use serde_json::json;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const INTENT_COMPILER_MIN_CONFIDENCE: f32 = 0.55;
const INTENT_COMPILER_REPAIR_MAX_OUTPUT_CHARS: usize = 1800;

pub async fn compile_intent_with_model(
    model: Arc<dyn ModelGateway>,
    context: ModelCallContext,
    input: IntentCompilerInput<'_>,
    cancellation: CancellationToken,
) -> IntentCompilationOutcome {
    match try_compile_intent_with_model(model, context, input.clone(), cancellation).await {
        Ok(outcome) => outcome,
        Err(error) => requirement_analysis_failed(
            input.baseline,
            format!("requirement analysis model error: {error}"),
        ),
    }
}

pub async fn try_compile_intent_with_model(
    model: Arc<dyn ModelGateway>,
    context: ModelCallContext,
    input: IntentCompilerInput<'_>,
    cancellation: CancellationToken,
) -> ModelResult<IntentCompilationOutcome> {
    if !should_use_intent_compiler(&input) {
        return Ok(IntentCompilationOutcome {
            task: input.baseline.clone(),
            requirement_analysis: None,
            requirement_input_packet: input.requirement_input_packet.cloned(),
            intent: None,
            used_model: false,
            fallback_reason: None,
            requirement_analysis_failed: false,
        });
    }

    let request = intent_model_request(&input);
    let text = collect_intent_model_text(
        model.clone(),
        context.clone(),
        request,
        cancellation.clone(),
    )
    .await?;

    let report = match parse_requirement_analysis_report(&text) {
        Ok(report) => report,
        Err(report_error) => match parse_compiled_intent(&text) {
            Ok(intent) => {
                let decision = validate_compiled_intent(IntentCompilerInput { ..input }, &intent);
                return Ok(IntentCompilationOutcome {
                    task: decision.task,
                    requirement_analysis: None,
                    requirement_input_packet: input.requirement_input_packet.cloned(),
                    intent: Some(intent),
                    used_model: true,
                    fallback_reason: decision.reasons.into_iter().next(),
                    requirement_analysis_failed: false,
                });
            }
            Err(intent_error) => {
                let reason = format!(
                    "requirement analysis parse error: {report_error}; legacy intent parse error: {intent_error}"
                );
                match repair_requirement_analysis(
                    model,
                    context,
                    &input,
                    &text,
                    &reason,
                    cancellation,
                )
                .await?
                {
                    Some(report) => report,
                    None => return Ok(requirement_analysis_failed(input.baseline, reason)),
                }
            }
        },
    };
    if report.confidence < INTENT_COMPILER_MIN_CONFIDENCE {
        return Ok(requirement_analysis_failed(
            input.baseline,
            format!(
                "requirement analysis confidence {:.2} below threshold",
                report.confidence
            ),
        ));
    }

    let decision = validate_requirement_analysis(IntentCompilerInput { ..input }, &report);
    let intent = compiled_intent_from_requirement_analysis(&report);
    Ok(IntentCompilationOutcome {
        task: decision.task,
        requirement_analysis: Some(report),
        requirement_input_packet: input.requirement_input_packet.cloned(),
        intent: Some(intent),
        used_model: true,
        fallback_reason: decision.reasons.into_iter().next(),
        requirement_analysis_failed: false,
    })
}

async fn collect_intent_model_text(
    model: Arc<dyn ModelGateway>,
    context: ModelCallContext,
    request: ModelRequest,
    cancellation: CancellationToken,
) -> ModelResult<String> {
    let mut stream = model.stream_model(context, request, cancellation).await?;
    let mut text = String::new();
    while let Some(event) = futures_util::StreamExt::next(&mut stream).await {
        match event {
            Ok(ModelEvent::TextDelta(delta)) => text.push_str(&delta),
            Ok(ModelEvent::Done(done)) => {
                if text.is_empty() {
                    if let Some(content) = done.message.content {
                        text.push_str(&content);
                    }
                }
                return Ok(text);
            }
            Ok(ModelEvent::Usage(_))
            | Ok(ModelEvent::ToolCallDelta(_))
            | Ok(ModelEvent::ToolCallCompleted(_)) => {}
            Err(error) => return Err(error),
        }
    }
    Err(ModelError::Provider(
        "intent compiler model stream ended without a completion".to_owned(),
    ))
}

async fn repair_requirement_analysis(
    model: Arc<dyn ModelGateway>,
    context: ModelCallContext,
    input: &IntentCompilerInput<'_>,
    model_output: &str,
    parse_error: &str,
    cancellation: CancellationToken,
) -> ModelResult<Option<RequirementAnalysisReport>> {
    let request = intent_repair_model_request(input, model_output, parse_error);
    let repaired = collect_intent_model_text(model, context, request, cancellation).await?;
    Ok(parse_requirement_analysis_report(&repaired).ok())
}

fn requirement_analysis_failed(
    baseline: &opend_decision_engine::TaskCompilation,
    reason: String,
) -> IntentCompilationOutcome {
    IntentCompilationOutcome {
        task: baseline.clone(),
        requirement_analysis: None,
        requirement_input_packet: None,
        intent: None,
        used_model: true,
        fallback_reason: Some(format!("requirement_analysis_failed: {reason}")),
        requirement_analysis_failed: true,
    }
}

fn intent_model_request(input: &IntentCompilerInput<'_>) -> ModelRequest {
    let requirement_input = requirement_input_json(input);
    let prompt = format!(
        concat!(
            "You are OpenD's built-in Requirement Analysis skill. ",
            "Return exactly one JSON object and no markdown. ",
            "Analyze the RequirementAnalysisInput JSON for routing, not for final answering. ",
            "Use the request.raw_text as the current user request. ",
            "Use run_context.conversation_summary only to resolve explicit references, continuations, or pronouns. ",
            "Do not continue a prior task unless the current request clearly asks to continue or modify that task. ",
            "Use work_kind answer, inspect, diagnose, modify_workspace, generate_artifact, research_external, or extend_capability. ",
            "Set action_required=true only when the current request itself asks the agent to inspect, modify, generate, fetch, execute, draft, or otherwise act. ",
            "Set depends_on_prior_context=true only when current classification depends on prior conversation context. ",
            "Set external_research_required=true when current/latest/official/time-sensitive/public external evidence is needed before answering. ",
            "Use generate_artifact for requested documents or images when the requested output is an artifact. ",
            "Use extend_capability only when the user explicitly asks to add/connect/create a missing system skill/tool/API/capability. ",
            "Do not use extend_capability for ordinary code edits, diagnostics, explanations, complexity, many files, broad search, or document/image generation alone. ",
            "Classify uncertainty before requesting clarification: soft preferences and discoverable project targets are not blockers. ",
            "Set clarification_decision.required=true only for hard missing information, contradictions, or high-risk operations that cannot proceed safely. ",
            "Put soft preferences in assumptions and project facts to discover in discovery_targets. ",
            "Set discovery_first=true when the safe next step is to inspect the workspace before choosing concrete files or implementation details. ",
            "Extract lightweight configuration_decision items when the request contains parameters the task must decide or expose for review. ",
            "Use fixed_options for stable closed choices such as build_tool=Maven|Gradle; infer_default for safe defaults; inspect_workspace for current project facts; official_lookup for current versions, compatibility matrices, or official recommendations; ask_user only when execution is blocked without the user's own choice. ",
            "For official_lookup, set requires_fresh_info=true and authority_requirement=official, but do not include raw official metadata, webpages, or large dependency lists. ",
            "Use inline_optional for configurable defaults that the user may adjust from the plan card, blocking only for ask_user items required before execution. ",
            "Limit configuration_decision.items to 8 and each item.options to 6. ",
            "Plan visibility is a task decision, not a run-mode command: use user_visible only for medium/high complexity, high risk, multi-step persistent changes, or work requiring explicit acceptance. ",
            "Use internal for tool-backed work that should proceed without a user approval plan, and none for direct answers or trivial work. ",
            "Evidence must be short classification evidence only; do not include raw prompt, file content, secrets, or long excerpts.\n",
            "RequirementAnalysisInput JSON:\n{requirement_input}\n",
            "RequirementAnalysisReport schema: {{\"schema_version\":1,\"request_summary\":string|null,",
            "\"action_required\":boolean,\"no_modification_requested\":boolean,",
            "\"work_kind\":\"answer|inspect|diagnose|modify_workspace|generate_artifact|research_external|extend_capability\",",
            "\"depends_on_prior_context\":boolean,\"prior_context_reference\":string|null,",
            "\"target_kind\":\"code|file|document|image|video|audio|external_capability|concept|project|unknown\",",
            "\"target_refs\":[string],\"artifact_kind\":\"document|image|video|audio|file\"|null,",
            "\"freshness_requirement\":\"none|current|latest\",",
            "\"authority_requirement\":\"none|official|public_source\",",
            "\"external_research_required\":boolean,\"capability_requirements\":[string],",
            "\"forbidden_capability_tags\":[string],\"capability_gap\":boolean,",
            "\"capability_gap_reason\":string|null,\"skill_draft_required\":boolean,",
            "\"tool_draft_required\":boolean,\"risk_tags\":[\"read|write|execute|network|plugin|secret|public_surface\"],",
            "\"missing_information\":[string],\"clarification\":string|null,",
            "\"clarification_decision\":{{\"required\":boolean,\"kind\":\"none|hard_missing|contradiction|high_risk\",\"reason\":string|null}}|null,",
            "\"planning_decision\":{{\"required\":boolean,\"visibility\":\"none|internal|user_visible\",\"complexity\":\"trivial|low|medium|high\",\"risk\":\"low|medium|high\",\"reason\":string|null}}|null,",
            "\"configuration_decision\":{{\"required_before_execution\":boolean,\"interaction\":\"none|inline_optional|blocking\",\"items\":[{{\"key\":string,\"label\":string,\"importance\":\"hard_missing|optional_preference|compatibility_decision|safety_decision|environment_decision\",\"resolution\":\"fixed_options|infer_default|inspect_workspace|official_lookup|ask_user|model_reasoning\",\"required_before_execution\":boolean,\"options\":[string],\"default_value\":string|null,\"default_strategy\":string|null,\"requires_fresh_info\":boolean,\"authority_requirement\":\"none|official|workspace\",\"reason\":string|null}}]}}|null,",
            "\"discovery_first\":boolean,\"assumptions\":[string],\"discovery_targets\":[string],",
            "\"confidence\":number,\"evidence\":[string],\"contradictions\":[string],",
            "\"fallback_reason\":string|null}}"
        ),
        requirement_input = requirement_input,
    );
    ModelRequest {
        messages: vec![Message {
            role: MessageRole::User,
            content: Some(prompt),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }],
        tools: Vec::new(),
        temperature: Some(0.0),
        max_tokens: Some(1400),
        tool_choice: ToolChoice::Auto,
    }
}

fn requirement_input_json(input: &IntentCompilerInput<'_>) -> String {
    if let Some(packet) = input.requirement_input_packet {
        if !packet.model_input_json.trim().is_empty() {
            return packet.model_input_json.clone();
        }
        return serde_json::to_string_pretty(&packet.input).unwrap_or_else(|_| "{}".to_owned());
    }
    let tools = input
        .tools
        .iter()
        .map(|tool| {
            json!({
                "name": &tool.name,
                "permission": format!("{:?}", tool.permission_level).to_ascii_lowercase(),
                "capability_tags": &tool.capability_tags,
            })
        })
        .collect::<Vec<_>>();
    serde_json::to_string_pretty(&json!({
        "request": {
            "raw_text": input.user_request,
            "locale": "unknown",
            "turn_id": "unknown",
            "attachments": []
        },
        "run_context": {
            "run_mode": input.run_mode.unwrap_or("auto"),
            "permission_mode": "unknown",
            "has_active_plan": false,
            "has_pending_approval": false,
            "is_continuation": input.conversation_context.is_some_and(|context| !context.trim().is_empty()),
            "conversation_summary": input.conversation_context
        },
        "baseline": {
            "primary_goal": format!("{:?}", input.baseline.primary_goal).to_ascii_lowercase(),
            "target_kind": format!("{:?}", input.baseline.target.kind).to_ascii_lowercase(),
            "target_description": &input.baseline.target.description,
            "next_action": format!("{:?}", input.baseline.next_action.kind).to_ascii_lowercase(),
            "confidence": (input.baseline.confidence.clamp(0.0, 1.0) * 100.0).round() as u8
        },
        "workspace_context": {
            "project_root": null,
            "project_name": null,
            "known_stack": [],
            "available_project_metadata": [],
            "selected_files": [],
            "open_files": []
        },
        "tool_context": {
            "available_tools": tools,
            "dynamic_tool_creation_enabled": input.dynamic_policy.enable_dynamic_tool_creation,
            "permissions_mode": "unknown"
        },
        "policy_hints": {
            "clarification_rule": "only hard_missing, contradiction, or high_risk can require clarification",
            "planning_rule": "plan visibility is decided by complexity, risk, persistent effects, and acceptance needs; run mode alone does not force a visible plan",
            "configuration_rule": "extract bounded decision items; fixed options and defaults are optional plan-card configuration, official lookup names evidence to collect later, and only ask_user required_before_execution blocks",
            "discoverable_targets_do_not_clarify": true,
            "soft_preferences_go_to_assumptions": true
        }
    }))
    .unwrap_or_else(|_| "{}".to_owned())
}

fn intent_repair_model_request(
    input: &IntentCompilerInput<'_>,
    model_output: &str,
    parse_error: &str,
) -> ModelRequest {
    let output = model_output
        .chars()
        .take(INTENT_COMPILER_REPAIR_MAX_OUTPUT_CHARS)
        .collect::<String>();
    let prompt = format!(
        concat!(
            "Repair this Requirement Analysis output. Return exactly one valid JSON object and no markdown. ",
            "Preserve the original classification meaning when possible. ",
            "Do not answer the user request. Do not add facts not present in the classification output.\n",
            "Parse error: {parse_error}\n",
            "User request: {user_request}\n",
            "Original output: {output}\n",
            "Required schema keys: schema_version, request_summary, action_required, no_modification_requested, ",
            "work_kind, depends_on_prior_context, prior_context_reference, target_kind, target_refs, artifact_kind, ",
            "freshness_requirement, authority_requirement, external_research_required, capability_requirements, ",
            "forbidden_capability_tags, capability_gap, capability_gap_reason, skill_draft_required, tool_draft_required, ",
            "risk_tags, missing_information, clarification, clarification_decision, planning_decision, configuration_decision, ",
            "discovery_first, assumptions, discovery_targets, confidence, evidence, contradictions, fallback_reason."
        ),
        parse_error = parse_error,
        user_request = input.user_request,
        output = output,
    );
    ModelRequest {
        messages: vec![Message {
            role: MessageRole::User,
            content: Some(prompt),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }],
        tools: Vec::new(),
        temperature: Some(0.0),
        max_tokens: Some(1200),
        tool_choice: ToolChoice::Auto,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_decision_engine::{
        compile_task, DynamicToolPolicyInput, RequirementAnalysisInputPacket,
    };

    #[test]
    fn intent_prompt_uses_cleaned_requirement_input_packet_json() {
        let baseline = compile_task("hello");
        let policy = DynamicToolPolicyInput::default();
        let tools = Vec::new();
        let packet = RequirementAnalysisInputPacket {
            schema_version: 1,
            input: Default::default(),
            model_input_json: "{\"request\":{\"raw_text\":\"packet text\"},\"policy_hints\":{}}"
                .to_owned(),
            packet_size: 64,
            truncated_fields: Vec::new(),
            data_trust_summary: vec!["trusted_local:1".to_owned()],
        };
        let input = IntentCompilerInput {
            user_request: "raw fallback should not appear",
            conversation_context: None,
            run_mode: Some("auto"),
            baseline: &baseline,
            tools: &tools,
            dynamic_policy: &policy,
            requirement_input_packet: Some(&packet),
        };

        let request = intent_model_request(&input);
        let prompt = request.messages[0].content.as_deref().unwrap_or_default();

        assert!(prompt.contains("\"packet text\""));
        assert!(!prompt.contains("raw fallback should not appear"));
    }
}
