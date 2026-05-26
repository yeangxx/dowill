use crate::runtime::event_budget::ToolArgumentDeltaBudget;
use crate::runtime::event_normalization::{
    is_semantic_noop_tool_call_delta, normalize_tool_call_delta,
};
use crate::runtime::planning::messages_with_plan_step_context;
use crate::CompletionEvidence;
use opend_model::{
    ModelCompletion, ModelError, ModelEvent, ModelRequest, ToolCallDelta, ToolChoice,
};
use opend_protocol::{
    EngineActionDefinition, EngineCall, EngineResult, Message, MessageRole, RunDiagnostics,
    TaskPlanStepKind, TokenUsage, ToolCallInfo,
};
use serde_json::{json, Value};

const PROGRESS_NARRATION_FOLLOWUP: &str = "The previous assistant message was progress narration only. Continue by calling the appropriate tool(s) now. Only finish with plain text when the task is complete, blocked, or needs user confirmation.";
const TEXT_STREAM_STATUS_CHARS: usize = 160;
pub(crate) const PROGRESS_NARRATION_RETRY_LIMIT: usize = 4;
pub(crate) const TRANSIENT_MODEL_RETRY_LIMIT: usize = 2;
const TOOL_ARGUMENT_REPAIR_RETRY_LIMIT: usize = 1;
const TOOL_INVALID_INPUT_REPAIR_RETRY_LIMIT: usize = 2;

#[derive(Debug, Default)]
pub(crate) struct ModelLoopRetryState {
    progress_narration_retries: usize,
    tool_argument_repair_retries: usize,
    tool_argument_repair_pending: bool,
    tool_invalid_input_repair_retries: usize,
    tool_invalid_input_repair_pending: bool,
}

impl ModelLoopRetryState {
    pub(crate) fn tool_choice(
        &self,
        tool_evidence_retries: usize,
        code_step_evidence_retries: usize,
        plan_step_requires_tool: bool,
    ) -> ToolChoice {
        if self.progress_narration_retries > 0
            || tool_evidence_retries > 0
            || code_step_evidence_retries > 0
            || self.tool_argument_repair_pending
            || self.tool_invalid_input_repair_pending
            || plan_step_requires_tool
        {
            ToolChoice::Required
        } else {
            ToolChoice::Auto
        }
    }

    pub(crate) fn begin_tool_argument_repair_retry(&mut self) -> bool {
        if self.tool_argument_repair_retries >= TOOL_ARGUMENT_REPAIR_RETRY_LIMIT {
            return false;
        }
        self.tool_argument_repair_retries += 1;
        self.tool_argument_repair_pending = true;
        true
    }

    pub(crate) fn clear_tool_argument_repair_pending(&mut self) {
        self.tool_argument_repair_pending = false;
    }

    pub(crate) fn begin_tool_invalid_input_repair_retry(&mut self) -> bool {
        if self.tool_invalid_input_repair_retries >= TOOL_INVALID_INPUT_REPAIR_RETRY_LIMIT {
            return false;
        }
        self.tool_invalid_input_repair_retries += 1;
        self.tool_invalid_input_repair_pending = true;
        true
    }

    pub(crate) fn clear_tool_invalid_input_repair_pending(&mut self) {
        self.tool_invalid_input_repair_pending = false;
    }

    pub(crate) fn begin_progress_narration_retry(&mut self) -> bool {
        if self.progress_narration_retries >= PROGRESS_NARRATION_RETRY_LIMIT {
            return false;
        }
        self.progress_narration_retries += 1;
        true
    }

    pub(crate) fn reset_progress_narration_retries(&mut self) {
        self.progress_narration_retries = 0;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ModelTurnRequestConfig {
    pub(crate) temperature: Option<f32>,
    pub(crate) max_tokens: Option<u32>,
}

pub(crate) struct ModelTurnRequestInput<'a> {
    pub(crate) messages: &'a [Message],
    pub(crate) exposed_tools: &'a [EngineActionDefinition],
    pub(crate) plan_step_context:
        Option<&'a crate::runtime::run_controller::CurrentPlanStepContext>,
    pub(crate) config: ModelTurnRequestConfig,
    pub(crate) tool_evidence_retries: usize,
    pub(crate) code_step_evidence_retries: usize,
}

pub(crate) struct ModelTurnRequest {
    pub(crate) request: ModelRequest,
    pub(crate) exposed_tools: Vec<EngineActionDefinition>,
}

pub(crate) fn model_turn_request(
    retries: &ModelLoopRetryState,
    input: ModelTurnRequestInput<'_>,
) -> ModelTurnRequest {
    let controller = crate::runtime::run_controller::RunController::default();
    let round_exposed_tools =
        controller.filter_tools_for_step(input.exposed_tools, input.plan_step_context);
    let round_messages =
        messages_with_plan_step_context(input.messages, input.plan_step_context, &controller);
    let plan_step_requires_tool = input.plan_step_context.is_some_and(|context| {
        controller.step_requires_tool_execution(context) && !round_exposed_tools.is_empty()
    });
    let request = ModelRequest {
        messages: round_messages,
        tools: round_exposed_tools.clone(),
        temperature: input.config.temperature,
        max_tokens: input.config.max_tokens,
        tool_choice: retries.tool_choice(
            input.tool_evidence_retries,
            input.code_step_evidence_retries,
            plan_step_requires_tool,
        ),
    };
    ModelTurnRequest {
        request,
        exposed_tools: round_exposed_tools,
    }
}

pub(crate) struct ModelStreamRound {
    completion: Option<ModelCompletion>,
    usage: Option<TokenUsage>,
    text: String,
    text_since_status: usize,
    suppress_text_delta: bool,
    started_tool_call: bool,
    tool_argument_delta_budget: ToolArgumentDeltaBudget,
    metrics: ModelStreamMetrics,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ModelStreamMetrics {
    pub(crate) dropped_noop_tool_call_delta_count: u64,
}

impl ModelStreamMetrics {
    pub(crate) fn record_round(&mut self, round: ModelStreamMetrics) {
        self.dropped_noop_tool_call_delta_count = self
            .dropped_noop_tool_call_delta_count
            .saturating_add(round.dropped_noop_tool_call_delta_count);
    }
}

pub(crate) fn append_model_stream_metrics_diagnostics(
    diagnostics: &mut RunDiagnostics,
    metrics: &ModelStreamMetrics,
) {
    if metrics.dropped_noop_tool_call_delta_count > 0 {
        diagnostics.reasons.push(format!(
            "dropped_noop_engine_call_delta:{}",
            metrics.dropped_noop_tool_call_delta_count
        ));
    }
}

pub(crate) fn model_stream_has_user_visible_progress(round: &ModelStreamRound) -> bool {
    !round.text().trim().is_empty() || round.has_started_tool_call()
}

pub(crate) fn tool_result_is_invalid_input(result: &EngineResult) -> bool {
    result.is_failure()
        && result
            .data_value()
            .get("error_kind")
            .and_then(Value::as_str)
            == Some("invalid_input")
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ModelStreamTextDelta {
    pub(crate) text: String,
    pub(crate) status_summary: Option<String>,
}

#[derive(Debug)]
pub(crate) enum ModelStreamEventAction {
    TextDelta(ModelStreamTextDelta),
    Usage(TokenUsage),
    Done,
    ToolCallDelta(ToolCallDelta),
    ToolCallStarted(EngineCall),
}

impl ModelStreamRound {
    pub(crate) fn new(suppress_text_delta: bool, argument_delta_limit: usize) -> Self {
        Self {
            completion: None,
            usage: None,
            text: String::new(),
            text_since_status: 0,
            suppress_text_delta,
            started_tool_call: false,
            tool_argument_delta_budget: ToolArgumentDeltaBudget::new(argument_delta_limit),
            metrics: ModelStreamMetrics::default(),
        }
    }

    pub(crate) fn for_plan_step(
        context: Option<&crate::runtime::run_controller::CurrentPlanStepContext>,
        argument_delta_limit: usize,
    ) -> Self {
        let suppress_text_delta =
            context.is_some_and(|context| context.kind == TaskPlanStepKind::Clarify);
        Self::new(suppress_text_delta, argument_delta_limit)
    }

    pub(crate) fn record_text_delta(&mut self, text: String) -> Option<ModelStreamTextDelta> {
        if text.is_empty() {
            return None;
        }
        self.text.push_str(&text);
        if self.suppress_text_delta {
            return None;
        }
        self.text_since_status += text.chars().count();
        let status_summary = if self.text_since_status >= TEXT_STREAM_STATUS_CHARS {
            self.text_since_status = 0;
            Some(progress_status_summary(&self.text))
        } else {
            None
        };
        Some(ModelStreamTextDelta {
            text,
            status_summary,
        })
    }

    pub(crate) fn record_event(&mut self, event: ModelEvent) -> Option<ModelStreamEventAction> {
        match event {
            ModelEvent::TextDelta(text) => self
                .record_text_delta(text)
                .map(ModelStreamEventAction::TextDelta),
            ModelEvent::Usage(usage) => {
                self.record_usage(&usage);
                Some(ModelStreamEventAction::Usage(usage))
            }
            ModelEvent::Done(done) => {
                self.record_completion(done);
                Some(ModelStreamEventAction::Done)
            }
            ModelEvent::ToolCallDelta(delta) => {
                let is_noop = is_semantic_noop_tool_call_delta(&delta);
                self.started_tool_call = true;
                match normalize_tool_call_delta(delta, &mut self.tool_argument_delta_budget) {
                    Some(delta) => Some(ModelStreamEventAction::ToolCallDelta(delta)),
                    None => {
                        if is_noop {
                            self.metrics.dropped_noop_tool_call_delta_count = self
                                .metrics
                                .dropped_noop_tool_call_delta_count
                                .saturating_add(1);
                        }
                        None
                    }
                }
            }
            ModelEvent::ToolCallCompleted(tool_call) => {
                self.started_tool_call = true;
                Some(ModelStreamEventAction::ToolCallStarted(
                    engine_call_from_completed_tool_call(tool_call),
                ))
            }
        }
    }

    pub(crate) fn record_usage(&mut self, usage: &TokenUsage) {
        self.usage = Some(usage.clone());
    }

    pub(crate) fn record_completion(&mut self, completion: ModelCompletion) {
        self.completion = Some(completion);
    }

    pub(crate) fn take_completion(&mut self) -> Option<ModelCompletion> {
        self.completion.take()
    }

    pub(crate) fn usage_for_completion(&self, completion: &ModelCompletion) -> Option<TokenUsage> {
        completion.usage.clone().or_else(|| self.usage.clone())
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn has_started_tool_call(&self) -> bool {
        self.started_tool_call
    }

    pub(crate) fn metrics(&self) -> ModelStreamMetrics {
        self.metrics
    }
}

pub(crate) fn engine_call_from_completed_tool_call(tool_call: ToolCallInfo) -> EngineCall {
    let arguments = if tool_call.arguments.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&tool_call.arguments)
            .unwrap_or_else(|_| json!({ "raw_arguments": tool_call.arguments.clone() }))
    };
    EngineCall {
        id: tool_call.id,
        name: tool_call.name,
        arguments,
    }
}

#[derive(Debug)]
pub(crate) enum ModelToolCallResult {
    ToolCalls(Vec<EngineCall>),
    RetryTruncatedArguments { detail: String, followup: Message },
    InvalidArguments { detail: String },
}

pub(crate) fn model_tool_calls_or_repair(
    retries: &mut ModelLoopRetryState,
    completion: &ModelCompletion,
    configured_max_tokens: Option<u32>,
) -> ModelToolCallResult {
    match completion.tool_calls_as_calls() {
        Ok(tool_calls) => {
            retries.clear_tool_argument_repair_pending();
            ModelToolCallResult::ToolCalls(tool_calls)
        }
        Err(error) => {
            let detail = model_completion_error_detail(&error, completion, configured_max_tokens);
            if tool_argument_error_is_recoverable(&error, completion, configured_max_tokens)
                && retries.begin_tool_argument_repair_retry()
            {
                ModelToolCallResult::RetryTruncatedArguments {
                    followup: tool_argument_repair_followup_message(&detail),
                    detail,
                }
            } else {
                ModelToolCallResult::InvalidArguments { detail }
            }
        }
    }
}

pub(crate) fn model_completion_error_detail(
    error: &ModelError,
    completion: &ModelCompletion,
    configured_max_tokens: Option<u32>,
) -> String {
    let mut detail = match error {
        ModelError::InvalidToolArguments { id, source }
            if model_output_was_likely_truncated(source, completion, configured_max_tokens) =>
        {
            format!(
                "model output hit max tokens before tool call {id} arguments completed; invalid JSON: {source}"
            )
        }
        _ => error.to_string(),
    };
    if let Some(reason) = completion.finish_reason.as_deref() {
        detail.push_str(&format!("; finish_reason={reason}"));
    }
    if let Some(usage) = completion.usage.as_ref() {
        detail.push_str(&format!(
            "; usage prompt_tokens={} completion_tokens={} total_tokens={}",
            usage.prompt_tokens, usage.completion_tokens, usage.total_tokens
        ));
    }
    detail
}

pub(crate) fn tool_argument_error_is_recoverable(
    error: &ModelError,
    completion: &ModelCompletion,
    configured_max_tokens: Option<u32>,
) -> bool {
    matches!(
        error,
        ModelError::InvalidToolArguments { source, .. }
            if model_output_was_likely_truncated(source, completion, configured_max_tokens)
    )
}

pub(crate) fn tool_argument_repair_followup_message(detail: &str) -> Message {
    Message {
        role: MessageRole::System,
        content: Some(format!(
            "Continue the same user request. The previous tool call could not run because its JSON arguments were truncated by the model output limit: {detail}. Do not repeat one huge tool argument. For large generated files or large code/doc/script content, write incrementally: use append_file with reset=true for the first chunk, then append_file for later chunks, keeping each content chunk bounded. For existing source files, prefer small apply_patch/edit_file calls. Return a valid tool call now instead of a final narration."
        )),
        reasoning_content: None,
        attachments: Vec::new(),
        tool_calls: Vec::new(),
        engine_call_id: None,
    }
}

pub(crate) fn tool_invalid_input_repair_followup_message(
    tool: &EngineActionDefinition,
    result_summary: &str,
) -> Message {
    let schema_summary = tool_schema_repair_summary(&tool.input_schema);
    Message {
        role: MessageRole::System,
        content: Some(format!(
            "Continue the same user request. The previous call to tool `{}` failed because its input did not match the tool contract: {}. Use the registered schema and retry with corrected arguments now. Schema summary: {}",
            tool.name,
            result_summary.trim(),
            schema_summary,
        )),
        reasoning_content: None,
        attachments: Vec::new(),
        tool_calls: Vec::new(),
        engine_call_id: None,
    }
}

fn tool_schema_repair_summary(schema: &serde_json::Value) -> String {
    let Some(properties) = schema
        .get("properties")
        .and_then(serde_json::Value::as_object)
    else {
        return "object arguments are required".to_owned();
    };
    let required = schema
        .get("required")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let keys = properties.keys().map(String::as_str).collect::<Vec<_>>();
    let mut summary = format!("properties=[{}]", keys.join(", "));
    if !required.is_empty() {
        summary.push_str(&format!(" required=[{}]", required.join(", ")));
    }
    if properties.contains_key("kind")
        && properties.contains_key("patch")
        && properties.contains_key("content")
    {
        summary.push_str(
            "; for file mutation use top-level {path, kind, patch|content|old_text+new_text, expected_hash?}",
        );
    }
    summary
}

pub(crate) fn progress_narration_followup_message() -> Message {
    Message {
        role: MessageRole::System,
        content: Some(PROGRESS_NARRATION_FOLLOWUP.to_owned()),
        reasoning_content: None,
        attachments: Vec::new(),
        tool_calls: Vec::new(),
        engine_call_id: None,
    }
}

pub(crate) fn should_retry_progress_narration(completion: &ModelCompletion) -> bool {
    if !completion.message.tool_calls.is_empty() {
        return false;
    }
    let Some(content) = completion.message.content.as_deref() else {
        return false;
    };
    looks_like_progress_narration(content)
}

pub(crate) fn tool_call_progress_narration_summary(completion: &ModelCompletion) -> Option<String> {
    if completion.message.tool_calls.is_empty() {
        return None;
    }
    let content = completion.message.content.as_deref()?;
    if !looks_like_progress_narration(content) {
        return None;
    }
    Some(progress_status_summary(content))
}

/// Detect progress narration narrowly enough that normal chat answers remain
/// terminal. The retry path is only for responses that describe an imminent
/// workspace action without calling a tool.
pub(crate) fn looks_like_progress_narration(content: &str) -> bool {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return false;
    }

    let lower = trimmed.to_ascii_lowercase();
    let english_intent = contains_any(
        &lower,
        &[
            "i'll",
            "i will",
            "i've",
            "i have",
            "i found",
            "i confirmed",
            "i'm going to",
            "i am going to",
            "let me",
            "starting",
            "first,",
            "next,",
        ],
    );
    let english_action = contains_any(
        &lower,
        &[
            "inspect", "check", "read", "open", "list", "search", "run", "execute", "modify",
            "edit", "write", "create", "update", "test", "build", "look at", "patch", "fix", "add",
            "verify", "review",
        ],
    );

    english_intent && english_action
}

pub(crate) fn progress_status_summary(content: &str) -> String {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return "Progress update pending.".to_owned();
    }
    let first_line = trimmed
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or(trimmed)
        .trim();
    first_line.chars().take(180).collect()
}

pub(crate) fn semantic_progress_marker(
    evidence: &CompletionEvidence,
    code_step_state: &Option<crate::CodeRunState>,
) -> (usize, usize, usize, usize, usize, usize, usize, usize) {
    let state = code_step_state.as_ref();
    (
        evidence.completed_tool_calls,
        evidence.successful_tool_calls,
        evidence.failed_tool_calls,
        evidence.file_changes,
        state
            .map(|state| state.file_changes.len())
            .unwrap_or_default(),
        state
            .map(|state| state.test_results.len())
            .unwrap_or_default(),
        state
            .map(|state| state.tool_evidence.len())
            .unwrap_or_default(),
        state.map(|state| state.blockers.len()).unwrap_or_default(),
    )
}

fn model_output_was_likely_truncated(
    source: &serde_json::Error,
    completion: &ModelCompletion,
    configured_max_tokens: Option<u32>,
) -> bool {
    if completion
        .finish_reason
        .as_deref()
        .is_some_and(is_output_limit_finish_reason)
    {
        return true;
    }
    source.is_eof()
        && configured_max_tokens.is_some_and(|max_tokens| {
            completion
                .usage
                .as_ref()
                .is_some_and(|usage| usage.completion_tokens >= u64::from(max_tokens))
        })
}

fn is_output_limit_finish_reason(reason: &str) -> bool {
    matches!(reason, "length" | "max_tokens" | "max_output_tokens")
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::{
        PermissionLevel, PlanId, TaskPlanCheckpointPolicy, TaskPlanStepKind, TaskPlanStepRisk,
    };

    fn test_message(content: &str) -> Message {
        Message {
            role: MessageRole::User,
            content: Some(content.to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }
    }

    fn test_tool(
        name: &str,
        permission_level: PermissionLevel,
        tags: &[&str],
    ) -> EngineActionDefinition {
        EngineActionDefinition::new(name, "", json!({"type": "object"}), permission_level)
            .with_capability_tags(tags.iter().copied())
    }

    fn plan_step_context() -> crate::runtime::run_controller::CurrentPlanStepContext {
        crate::runtime::run_controller::CurrentPlanStepContext {
            plan_id: PlanId::from("plan-1"),
            plan_revision: 1,
            plan_goal: "inspect before changing files".to_owned(),
            step_id: "step-1".to_owned(),
            title: "Inspect files".to_owned(),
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

    #[test]
    fn retry_state_requires_tools_for_retry_or_plan_step() {
        let mut state = ModelLoopRetryState::default();
        assert_eq!(state.tool_choice(0, 0, false), ToolChoice::Auto);
        assert_eq!(state.tool_choice(0, 0, true), ToolChoice::Required);
        assert_eq!(state.tool_choice(1, 0, false), ToolChoice::Required);
        assert_eq!(state.tool_choice(0, 1, false), ToolChoice::Required);

        assert!(state.begin_progress_narration_retry());
        assert_eq!(state.tool_choice(0, 0, false), ToolChoice::Required);
        state.reset_progress_narration_retries();
        assert_eq!(state.tool_choice(0, 0, false), ToolChoice::Auto);
    }

    #[test]
    fn retry_state_limits_tool_argument_repair_to_one_pending_retry() {
        let mut state = ModelLoopRetryState::default();
        assert!(state.begin_tool_argument_repair_retry());
        assert_eq!(state.tool_choice(0, 0, false), ToolChoice::Required);

        state.clear_tool_argument_repair_pending();
        assert_eq!(state.tool_choice(0, 0, false), ToolChoice::Auto);
        assert!(!state.begin_tool_argument_repair_retry());
    }

    #[test]
    fn model_turn_request_preserves_config_and_defaults_to_auto() {
        let retries = ModelLoopRetryState::default();
        let messages = vec![test_message("hello")];
        let tools = vec![test_tool("read_file", PermissionLevel::Read, &[])];

        let request = model_turn_request(
            &retries,
            ModelTurnRequestInput {
                messages: &messages,
                exposed_tools: &tools,
                plan_step_context: None,
                config: ModelTurnRequestConfig {
                    temperature: Some(0.25),
                    max_tokens: Some(2048),
                },
                tool_evidence_retries: 0,
                code_step_evidence_retries: 0,
            },
        )
        .request;

        assert_eq!(request.messages, messages);
        assert_eq!(request.tools, tools);
        assert_eq!(request.temperature, Some(0.25));
        assert_eq!(request.max_tokens, Some(2048));
        assert_eq!(request.tool_choice, ToolChoice::Auto);
    }

    #[test]
    fn model_turn_request_requires_tool_choice_for_retry() {
        let retries = ModelLoopRetryState::default();
        let messages = vec![test_message("hello")];
        let tools = vec![test_tool("read_file", PermissionLevel::Read, &[])];

        let request = model_turn_request(
            &retries,
            ModelTurnRequestInput {
                messages: &messages,
                exposed_tools: &tools,
                plan_step_context: None,
                config: ModelTurnRequestConfig::default(),
                tool_evidence_retries: 1,
                code_step_evidence_retries: 0,
            },
        )
        .request;

        assert_eq!(request.tool_choice, ToolChoice::Required);
    }

    #[test]
    fn model_turn_request_applies_plan_step_context() {
        let retries = ModelLoopRetryState::default();
        let messages = vec![test_message("inspect first")];
        let tools = vec![
            test_tool("read_file", PermissionLevel::Read, &["project.read"]),
            test_tool("write_file", PermissionLevel::Write, &["project.write"]),
        ];
        let mut context = plan_step_context();
        context.allowed_capability_tags = vec!["project.read".to_owned()];

        let model_turn = model_turn_request(
            &retries,
            ModelTurnRequestInput {
                messages: &messages,
                exposed_tools: &tools,
                plan_step_context: Some(&context),
                config: ModelTurnRequestConfig::default(),
                tool_evidence_retries: 0,
                code_step_evidence_retries: 0,
            },
        );

        assert_eq!(
            model_turn
                .exposed_tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read_file"]
        );
        let request = model_turn.request;
        assert_eq!(
            request
                .tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read_file"]
        );
        assert_eq!(request.tool_choice, ToolChoice::Required);
        assert_eq!(request.messages.len(), messages.len() + 1);
        assert!(request.messages.last().is_some_and(|message| {
            message.role == MessageRole::System
                && message
                    .content
                    .as_deref()
                    .is_some_and(|content| content.contains("Current step: step-1"))
        }));
    }

    #[test]
    fn stream_round_tracks_text_status_and_suppression() {
        let mut round = ModelStreamRound::new(false, 1024);
        let first = round
            .record_text_delta("x".repeat(TEXT_STREAM_STATUS_CHARS - 1))
            .expect("text delta should be emitted");
        assert_eq!(first.status_summary, None);

        let second = round
            .record_text_delta("y".to_owned())
            .expect("text delta should be emitted");
        assert_eq!(
            second.status_summary,
            Some(progress_status_summary(round.text()))
        );
        assert_eq!(round.text().chars().count(), TEXT_STREAM_STATUS_CHARS);

        let mut suppressed = ModelStreamRound::new(true, 1024);
        assert_eq!(suppressed.record_text_delta("hidden".to_owned()), None);
        assert_eq!(suppressed.text(), "hidden");
    }

    #[test]
    fn stream_round_records_model_events_as_actions() {
        let mut round = ModelStreamRound::new(false, 4);
        let text_action = round
            .record_event(ModelEvent::TextDelta("hi".to_owned()))
            .expect("text action");
        assert!(matches!(
            text_action,
            ModelStreamEventAction::TextDelta(ModelStreamTextDelta {
                text,
                status_summary: None
            }) if text == "hi"
        ));

        let usage = TokenUsage {
            prompt_tokens: 1,
            completion_tokens: 2,
            total_tokens: 3,
        };
        let usage_action = round
            .record_event(ModelEvent::Usage(usage.clone()))
            .expect("usage action");
        assert!(matches!(
            usage_action,
            ModelStreamEventAction::Usage(recorded) if recorded == usage
        ));
        let usage_fallback_completion = ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: None,
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            },
            finish_reason: None,
            usage: None,
        };
        assert_eq!(
            round.usage_for_completion(&usage_fallback_completion),
            Some(usage.clone())
        );

        assert!(round
            .record_event(ModelEvent::ToolCallDelta(ToolCallDelta {
                index: 0,
                id: Some("pending".to_owned()),
                name_delta: None,
                arguments_delta: Some(String::new()),
            }))
            .is_none());

        let delta_action = round
            .record_event(ModelEvent::ToolCallDelta(ToolCallDelta {
                index: 0,
                id: Some("call-1".to_owned()),
                name_delta: Some("write_file".to_owned()),
                arguments_delta: Some("abcdef".to_owned()),
            }))
            .expect("tool delta action");
        let ModelStreamEventAction::ToolCallDelta(delta) = delta_action else {
            panic!("expected tool delta action");
        };
        let arguments_delta = delta.arguments_delta.expect("filtered arguments");
        assert!(arguments_delta.starts_with("abcd"));
        assert!(arguments_delta.contains("omitted after 4 bytes"));

        let done = ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: Some("done".to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            },
            finish_reason: Some("stop".to_owned()),
            usage: None,
        };
        let done_action = round
            .record_event(ModelEvent::Done(done.clone()))
            .expect("done action");
        assert!(matches!(done_action, ModelStreamEventAction::Done));
        assert_eq!(round.take_completion(), Some(done));
    }

    #[test]
    fn stream_round_uses_plan_step_suppression_and_completion_usage() {
        let mut clarify_context = plan_step_context();
        clarify_context.kind = TaskPlanStepKind::Clarify;
        let mut clarify_round = ModelStreamRound::for_plan_step(Some(&clarify_context), 1024);
        assert_eq!(clarify_round.record_text_delta("hidden".to_owned()), None);
        assert_eq!(clarify_round.text(), "hidden");

        let stream_usage = TokenUsage {
            prompt_tokens: 1,
            completion_tokens: 2,
            total_tokens: 3,
        };
        let completion_usage = TokenUsage {
            prompt_tokens: 4,
            completion_tokens: 5,
            total_tokens: 9,
        };
        clarify_round.record_usage(&stream_usage);
        let completion_with_usage = ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: Some("done".to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            },
            finish_reason: Some("stop".to_owned()),
            usage: Some(completion_usage.clone()),
        };
        assert_eq!(
            clarify_round.usage_for_completion(&completion_with_usage),
            Some(completion_usage)
        );

        let completion_without_usage = ModelCompletion {
            usage: None,
            ..completion_with_usage
        };
        assert_eq!(
            clarify_round.usage_for_completion(&completion_without_usage),
            Some(stream_usage)
        );
    }

    #[test]
    fn completed_tool_call_becomes_engine_call_with_stable_argument_fallbacks() {
        let empty = engine_call_from_completed_tool_call(ToolCallInfo {
            id: opend_protocol::ToolCallId::from("call-empty"),
            call_id: None,
            name: "read_file".to_owned(),
            arguments: "  ".to_owned(),
        });
        assert_eq!(empty.arguments, json!({}));

        let invalid = engine_call_from_completed_tool_call(ToolCallInfo {
            id: opend_protocol::ToolCallId::from("call-invalid"),
            call_id: None,
            name: "read_file".to_owned(),
            arguments: "{bad".to_owned(),
        });
        assert_eq!(invalid.arguments, json!({ "raw_arguments": "{bad" }));
    }

    #[test]
    fn stream_round_counts_dropped_noop_tool_call_deltas() {
        let mut round = ModelStreamRound::new(false, 4);
        assert!(round
            .record_event(ModelEvent::ToolCallDelta(ToolCallDelta {
                index: 0,
                id: Some("pending".to_owned()),
                name_delta: None,
                arguments_delta: Some(String::new()),
            }))
            .is_none());

        assert_eq!(round.metrics().dropped_noop_tool_call_delta_count, 1);
    }

    #[test]
    fn model_stream_metrics_diagnostics_records_dropped_noop_deltas() {
        let mut diagnostics = RunDiagnostics::default();
        let metrics = ModelStreamMetrics {
            dropped_noop_tool_call_delta_count: 12,
        };

        append_model_stream_metrics_diagnostics(&mut diagnostics, &metrics);

        assert_eq!(
            diagnostics.reasons,
            vec!["dropped_noop_engine_call_delta:12"]
        );
    }

    #[test]
    fn model_tool_calls_or_repair_returns_calls_and_clears_pending_retry() {
        let mut retries = ModelLoopRetryState::default();
        assert!(retries.begin_tool_argument_repair_retry());
        assert_eq!(retries.tool_choice(0, 0, false), ToolChoice::Required);

        let completion = ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: None,
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: vec![ToolCallInfo {
                    id: opend_protocol::ToolCallId::from("call-read"),
                    call_id: None,
                    name: "read_file".to_owned(),
                    arguments: r#"{"path":"src/main.rs"}"#.to_owned(),
                }],
                engine_call_id: None,
            },
            finish_reason: Some("tool_calls".to_owned()),
            usage: None,
        };

        let result = model_tool_calls_or_repair(&mut retries, &completion, Some(2048));
        let ModelToolCallResult::ToolCalls(calls) = result else {
            panic!("expected parsed tool calls");
        };
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "read_file");
        retries.clear_tool_invalid_input_repair_pending();
        assert_eq!(retries.tool_choice(0, 0, false), ToolChoice::Auto);
    }

    #[test]
    fn model_tool_calls_or_repair_retries_truncated_arguments_once() {
        let mut retries = ModelLoopRetryState::default();
        let completion = ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: None,
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: vec![ToolCallInfo {
                    id: opend_protocol::ToolCallId::from("call-write"),
                    call_id: None,
                    name: "write_file".to_owned(),
                    arguments: r#"{"path":"notes.md","content":"unfinished"#.to_owned(),
                }],
                engine_call_id: None,
            },
            finish_reason: Some("length".to_owned()),
            usage: Some(TokenUsage {
                prompt_tokens: 1,
                completion_tokens: 128,
                total_tokens: 129,
            }),
        };

        let first = model_tool_calls_or_repair(&mut retries, &completion, Some(128));
        let ModelToolCallResult::RetryTruncatedArguments { detail, followup } = first else {
            panic!("expected truncated argument repair retry");
        };
        assert!(detail.contains("model output hit max tokens"));
        assert!(followup
            .content
            .as_deref()
            .is_some_and(|content| content.contains("truncated")));
        assert_eq!(retries.tool_choice(0, 0, false), ToolChoice::Required);

        let second = model_tool_calls_or_repair(&mut retries, &completion, Some(128));
        assert!(matches!(
            second,
            ModelToolCallResult::InvalidArguments { detail } if detail.contains("model output hit max tokens")
        ));
    }

    #[test]
    fn retry_state_requires_tool_choice_for_invalid_input_repair() {
        let mut state = ModelLoopRetryState::default();

        assert!(state.begin_tool_invalid_input_repair_retry());
        assert_eq!(state.tool_choice(0, 0, false), ToolChoice::Required);
        state.clear_tool_invalid_input_repair_pending();
        assert!(state.begin_tool_invalid_input_repair_retry());
        assert_eq!(state.tool_choice(0, 0, false), ToolChoice::Required);
        state.clear_tool_invalid_input_repair_pending();
        assert_eq!(state.tool_choice(0, 0, false), ToolChoice::Auto);
        assert!(!state.begin_tool_invalid_input_repair_retry());
    }

    #[test]
    fn tool_result_is_invalid_input_requires_failure_and_error_kind() {
        let invalid_input =
            EngineResult::fail("invalid input").with_data(json!({"error_kind": "invalid_input"}));
        let failed_other =
            EngineResult::fail("other failure").with_data(json!({"error_kind": "timeout"}));
        let successful_invalid_kind =
            EngineResult::ok("ok").with_data(json!({"error_kind": "invalid_input"}));

        assert!(tool_result_is_invalid_input(&invalid_input));
        assert!(!tool_result_is_invalid_input(&failed_other));
        assert!(!tool_result_is_invalid_input(&successful_invalid_kind));
    }

    #[test]
    fn invalid_input_repair_followup_summarizes_mutation_schema() {
        let tool = EngineActionDefinition::new(
            "apply_mutation",
            "",
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "kind": {"type": "string"},
                    "patch": {"type": "string"},
                    "content": {"type": "string"}
                },
                "required": ["path", "kind"]
            }),
            PermissionLevel::Write,
        );

        let followup = tool_invalid_input_repair_followup_message(
            &tool,
            "invalid mutation request: missing field `kind`",
        );
        let content = followup.content.expect("followup content");

        assert!(content.contains("apply_mutation"));
        assert!(content.contains("missing field `kind`"));
        assert!(content.contains("top-level {path, kind"));
    }
}
