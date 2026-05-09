//! Built-in system intent compiler for task routing.

use crate::{
    DoneWhen, DynamicToolPolicyInput, NextAction, NextActionKind, PrimaryGoal, TaskCompilation,
    TaskCompilationEvidence, TaskConstraint, TaskConstraintKind, TaskTarget, TaskTargetKind,
};
use opend_model::{ModelError, ModelEvent, ModelProvider, ModelRequest, ToolChoice};
use opend_protocol::{Message, MessageRole, ToolDefinition};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const INTENT_COMPILER_MIN_CONFIDENCE: f32 = 0.55;

#[derive(Clone, Debug, PartialEq)]
pub struct IntentCompilerInput<'a> {
    pub user_request: &'a str,
    pub baseline: &'a TaskCompilation,
    pub tools: &'a [ToolDefinition],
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

pub fn should_use_intent_compiler(input: &IntentCompilerInput<'_>) -> bool {
    if input.baseline.primary_goal == PrimaryGoal::Extend {
        return false;
    }
    looks_like_key_request(input.user_request)
}

pub async fn compile_intent_with_model(
    model: Arc<dyn ModelProvider>,
    input: IntentCompilerInput<'_>,
    cancellation: CancellationToken,
) -> IntentCompilationOutcome {
    if !should_use_intent_compiler(&input) {
        return IntentCompilationOutcome {
            task: input.baseline.clone(),
            intent: None,
            used_model: false,
            fallback_reason: None,
        };
    }

    let request = intent_model_request(&input);
    let stream = match model.stream_chat(request, cancellation).await {
        Ok(stream) => stream,
        Err(error) => {
            return fallback(
                input.baseline,
                Some(format!("intent compiler model error: {error}")),
            );
        }
    };
    let mut stream = stream;
    let mut text = String::new();
    while let Some(event) = futures_util::StreamExt::next(&mut stream).await {
        match event {
            Ok(ModelEvent::TextDelta(delta)) => text.push_str(&delta),
            Ok(ModelEvent::Done(done)) => {
                if let Some(content) = done.message.content {
                    text.push_str(&content);
                }
                break;
            }
            Ok(ModelEvent::Usage(_))
            | Ok(ModelEvent::ToolCallDelta(_))
            | Ok(ModelEvent::ToolCallCompleted(_)) => {}
            Err(ModelError::Cancelled) => {
                return fallback(input.baseline, Some("intent compiler cancelled".to_owned()));
            }
            Err(error) => {
                return fallback(
                    input.baseline,
                    Some(format!("intent compiler stream error: {error}")),
                );
            }
        }
    }

    let intent = match parse_compiled_intent(&text) {
        Ok(intent) => intent,
        Err(error) => {
            return fallback(
                input.baseline,
                Some(format!("intent compiler parse error: {error}")),
            );
        }
    };
    if intent.confidence < INTENT_COMPILER_MIN_CONFIDENCE {
        return fallback(
            input.baseline,
            Some(format!(
                "intent compiler confidence {:.2} below threshold",
                intent.confidence
            )),
        );
    }

    let decision = validate_compiled_intent(IntentCompilerInput { ..input }, &intent);
    IntentCompilationOutcome {
        task: decision.task,
        intent: Some(intent),
        used_model: true,
        fallback_reason: decision.reasons.into_iter().next(),
    }
}

pub fn validate_compiled_intent(
    input: IntentCompilerInput<'_>,
    intent: &CompiledIntent,
) -> IntentPolicyDecision {
    let mut reasons = Vec::new();
    let user_text = normalize(input.user_request);
    let requested_goal = primary_goal_from_intent(intent.primary_goal);
    let capability_gap = intent.capability_gap || request_implies_external_artifact(&user_text);
    let has_existing_tool = existing_tool_can_satisfy(&user_text, input.tools);
    let protected_non_extend = matches!(
        input.baseline.primary_goal,
        PrimaryGoal::Modify | PrimaryGoal::Understand
    ) && !capability_gap;

    let final_goal = if requested_goal == PrimaryGoal::Extend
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
    } else {
        task.next_action = next_action_from_intent(intent.next_action, task.next_action.clone());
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
    if !looks_like_key_request(input.user_request) {
        return None;
    }
    let normalized = normalize(input.user_request);
    if request_implies_external_artifact(&normalized) {
        return Some(CompiledIntent {
            primary_goal: IntentPrimaryGoal::Extend,
            requested_artifact: Some(external_artifact_name(&normalized)),
            capability_gap: true,
            needs_web_research: web_research_useful(&normalized),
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

fn fallback(baseline: &TaskCompilation, reason: Option<String>) -> IntentCompilationOutcome {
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
    let prompt = format!(
        concat!(
            "You are OpenD's built-in system Intent Compiler. ",
            "Return exactly one JSON object and no markdown. ",
            "Classify the user request for routing, not for final answering. ",
            "Use primary_goal modify, understand, answer, or extend. ",
            "Use extend when the user asks for an artifact or action that needs a missing capability, ",
            "such as video/audio/image generation, external APIs, connectors, messaging, or format conversion. ",
            "Do not use extend for ordinary code edits, diagnostics, explanations, complexity, many files, or broad search alone.\n",
            "Available tools: {tool_names}\n",
            "Dynamic creation enabled: {dynamic_enabled}\n",
            "Baseline primary goal: {baseline:?}\n",
            "User request: {user_request}\n",
            "Schema: {{\"primary_goal\":\"modify|understand|answer|extend\",",
            "\"requested_artifact\":string|null,\"capability_gap\":boolean,",
            "\"needs_web_research\":boolean,\"needs_skill_draft\":boolean,",
            "\"needs_tool_draft\":boolean,\"allow_dynamic_tool_requested\":boolean,",
            "\"confidence\":number,\"evidence\":[string],",
            "\"next_action\":\"answer_directly|inspect_workspace|modify_workspace|diagnose|research_capability_gap|ask_clarification\"}}"
        ),
        tool_names = tool_names,
        dynamic_enabled = input.dynamic_policy.enable_dynamic_tool_creation,
        baseline = input.baseline.primary_goal,
        user_request = input.user_request,
    );
    ModelRequest {
        messages: vec![Message {
            role: MessageRole::User,
            content: Some(prompt),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        }],
        tools: Vec::new(),
        temperature: Some(0.0),
        max_tokens: Some(700),
        tool_choice: ToolChoice::Auto,
    }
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

fn dynamic_factory_registered(tools: &[ToolDefinition]) -> bool {
    tools.iter().any(|tool| {
        matches!(
            tool.name.as_str(),
            "tool_factory_install" | "tool_registry_invoke" | "tool_discovery_analysis"
        )
    })
}

fn existing_tool_can_satisfy(text: &str, tools: &[ToolDefinition]) -> bool {
    if request_implies_video(text) {
        return tools
            .iter()
            .any(|tool| tool.name.to_ascii_lowercase().contains("video"));
    }
    false
}

fn looks_like_key_request(input: &str) -> bool {
    let text = normalize(input);
    request_implies_external_artifact(&text)
        || contains_any(
            &text,
            &[
                "创建工具",
                "创建一个工具",
                "专用工具",
                "skill",
                "tool draft",
                "tooldraft",
                "未接入",
                "外部 api",
                "外部服务",
                "当前系统没有",
                "current system does not",
                "external api",
                "external service",
            ],
        )
}

fn request_implies_external_artifact(text: &str) -> bool {
    request_implies_video(text)
        || contains_any(
            text,
            &[
                "生成音频",
                "制作音频",
                "生成图片",
                "生成图像",
                "生成海报",
                "调用外部",
                "发送邮件",
                "发送消息",
                "接入",
                "make audio",
                "generate audio",
                "generate image",
                "external api",
                "send email",
                "send message",
            ],
        )
}

fn request_implies_video(text: &str) -> bool {
    contains_any(
        text,
        &[
            "生成视频",
            "制作视频",
            "视频",
            "video",
            "make a video",
            "generate a video",
        ],
    )
}

fn web_research_useful(text: &str) -> bool {
    request_implies_external_artifact(text)
        || contains_any(text, &["搜索", "联网", "查找", "web", "search", "research"])
}

fn external_artifact_name(text: &str) -> String {
    if request_implies_video(text) {
        "video generation".to_owned()
    } else if contains_any(text, &["音频", "audio"]) {
        "audio generation".to_owned()
    } else if contains_any(text, &["图片", "图像", "image"]) {
        "image generation".to_owned()
    } else {
        "external capability artifact".to_owned()
    }
}

fn normalize(input: &str) -> String {
    input
        .replace("\r\n", "\n")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn contains_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile_task;
    use opend_protocol::PermissionLevel;
    use serde_json::json;

    fn tool(name: &str, permission_level: PermissionLevel) -> ToolDefinition {
        ToolDefinition {
            name: name.to_owned(),
            description: String::new(),
            parameters_schema: json!({"type": "object"}),
            permission_level,
        }
    }

    fn input<'a>(
        text: &'a str,
        baseline: &'a TaskCompilation,
        tools: &'a [ToolDefinition],
        policy: &'a DynamicToolPolicyInput,
    ) -> IntentCompilerInput<'a> {
        IntentCompilerInput {
            user_request: text,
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

        assert!(!should_use_intent_compiler(&input(
            text, &baseline, &tools, &policy
        )));
        assert!(deterministic_compiled_intent(input(text, &baseline, &tools, &policy)).is_none());
    }

    #[test]
    fn intent_policy_does_not_upgrade_bugfix_to_extend() {
        let text = "修 bug / 改代码 / 补测试";
        let baseline = compile_task(text);
        let tools = vec![tool("read_file", PermissionLevel::Read)];
        let policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };
        let intent = CompiledIntent {
            primary_goal: IntentPrimaryGoal::Extend,
            requested_artifact: Some("code change".to_owned()),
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
        let text = "这个任务很复杂，文件很多，需要搜索很多位置，先分析项目结构";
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
        let tools = vec![tool("tool_factory_install", PermissionLevel::Execute)];
        let policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };
        let intent = deterministic_compiled_intent(input(text, &baseline, &tools, &policy))
            .unwrap_or(CompiledIntent {
                primary_goal: IntentPrimaryGoal::Extend,
                requested_artifact: Some("video".to_owned()),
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
