//! Model-backed adapter for the pure decision-engine intent policy.

use opend_decision_engine::{
    parse_compiled_intent, should_use_intent_compiler, validate_compiled_intent,
    IntentCompilationOutcome, IntentCompilerInput,
};
use opend_model::{
    ModelCallContext, ModelError, ModelEvent, ModelGateway, ModelRequest, ModelResult, ToolChoice,
};
use opend_protocol::{Message, MessageRole};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const INTENT_COMPILER_MIN_CONFIDENCE: f32 = 0.55;

pub async fn compile_intent_with_model(
    model: Arc<dyn ModelGateway>,
    context: ModelCallContext,
    input: IntentCompilerInput<'_>,
    cancellation: CancellationToken,
) -> IntentCompilationOutcome {
    match try_compile_intent_with_model(model, context, input.clone(), cancellation).await {
        Ok(outcome) => outcome,
        Err(error) => fallback(
            input.baseline,
            Some(format!("intent compiler model error: {error}")),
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
            intent: None,
            used_model: false,
            fallback_reason: None,
        });
    }

    let request = intent_model_request(&input);
    let stream = model.stream_model(context, request, cancellation).await?;
    let mut stream = stream;
    let mut text = String::new();
    let mut completed = false;
    while let Some(event) = futures_util::StreamExt::next(&mut stream).await {
        match event {
            Ok(ModelEvent::TextDelta(delta)) => text.push_str(&delta),
            Ok(ModelEvent::Done(done)) => {
                if let Some(content) = done.message.content {
                    text.push_str(&content);
                }
                completed = true;
                break;
            }
            Ok(ModelEvent::Usage(_))
            | Ok(ModelEvent::ToolCallDelta(_))
            | Ok(ModelEvent::ToolCallCompleted(_)) => {}
            Err(error) => return Err(error),
        }
    }
    if !completed {
        return Err(ModelError::Provider(
            "intent compiler model stream ended without a completion".to_owned(),
        ));
    }

    let intent = match parse_compiled_intent(&text) {
        Ok(intent) => intent,
        Err(error) => {
            return Ok(fallback(
                input.baseline,
                Some(format!("intent compiler parse error: {error}")),
            ));
        }
    };
    if intent.confidence < INTENT_COMPILER_MIN_CONFIDENCE {
        return Ok(fallback(
            input.baseline,
            Some(format!(
                "intent compiler confidence {:.2} below threshold",
                intent.confidence
            )),
        ));
    }

    let decision = validate_compiled_intent(IntentCompilerInput { ..input }, &intent);
    Ok(IntentCompilationOutcome {
        task: decision.task,
        intent: Some(intent),
        used_model: true,
        fallback_reason: decision.reasons.into_iter().next(),
    })
}

fn fallback(
    baseline: &opend_decision_engine::TaskCompilation,
    reason: Option<String>,
) -> IntentCompilationOutcome {
    IntentCompilationOutcome {
        task: baseline.clone(),
        intent: None,
        used_model: true,
        fallback_reason: reason,
    }
}

fn intent_model_request(input: &IntentCompilerInput<'_>) -> ModelRequest {
    let tool_names = input
        .tools
        .iter()
        .map(|tool| format!("{}:{:?}", tool.name, tool.permission_level))
        .collect::<Vec<_>>()
        .join(", ");
    let conversation_context = input
        .conversation_context
        .filter(|context| !context.trim().is_empty())
        .unwrap_or("No prior task context supplied.");
    let prompt = format!(
        concat!(
            "You are OpenD's built-in system Intent Compiler. ",
            "Return exactly one JSON object and no markdown. ",
            "Classify the user request for routing, not for final answering. ",
            "Classify the current user request first. ",
            "Use prior conversation context only to resolve explicit references, continuations, or pronouns. ",
            "Do not continue a prior task unless the current request clearly asks to continue or modify that task. ",
            "Use primary_goal modify, understand, answer, or extend. ",
            "Set current_request_requires_action=true only when the current user request itself asks the agent to inspect, modify, generate, fetch, execute, or otherwise act. ",
            "Set uses_prior_context=true when the classification depends on prior conversation context. ",
            "Use answer_directly only for purely conceptual or conversational requests that do not need current external evidence or workspace evidence. ",
            "Use understand with inspect_workspace or diagnose when the request asks to look up, verify, compare against current/public sources, inspect project files, locate code, or identify project issues. ",
            "Set needs_web_research=true when current, official, time-sensitive, or public external evidence is needed before answering. ",
            "Use extend when the user asks for an artifact or action that needs a missing capability, ",
            "such as video/audio/image generation, external APIs, connectors, messaging, or format conversion. ",
            "Do not use extend for ordinary code edits, diagnostics, explanations, complexity, many files, or broad search alone.\n",
            "Available tools: {tool_names}\n",
            "Dynamic creation enabled: {dynamic_enabled}\n",
            "Baseline primary goal: {baseline:?}\n",
            "Prior conversation context: {conversation_context}\n",
            "User request: {user_request}\n",
            "Schema: {{\"primary_goal\":\"modify|understand|answer|extend\",",
            "\"requested_artifact\":string|null,\"capability_gap\":boolean,",
            "\"current_request_requires_action\":boolean,\"uses_prior_context\":boolean,",
            "\"needs_web_research\":boolean,\"needs_skill_draft\":boolean,",
            "\"needs_tool_draft\":boolean,\"allow_dynamic_tool_requested\":boolean,",
            "\"confidence\":number,\"evidence\":[string],",
            "\"next_action\":\"answer_directly|inspect_workspace|modify_workspace|diagnose|research_capability_gap|ask_clarification\"}}"
        ),
        tool_names = tool_names,
        dynamic_enabled = input.dynamic_policy.enable_dynamic_tool_creation,
        baseline = input.baseline.primary_goal,
        conversation_context = conversation_context,
        user_request = input.user_request,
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
        max_tokens: Some(700),
        tool_choice: ToolChoice::Auto,
    }
}
