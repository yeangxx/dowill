//! Runtime boundary traits and the first Rust agent loop.

use async_trait::async_trait;
use chrono::Utc;
use futures_util::StreamExt;
use opend_context::{
    ContextAssembler, ContextAssemblerOptions, ContextAssemblyRequest, ContextTrimStrategy,
};
use opend_credentials::{redact_json, redact_text};
use opend_model::{
    ModelCompletion, ModelError, ModelEvent, ModelProvider, ModelRequest, ToolChoice,
};
use opend_protocol::{
    path_risk_reason, Action, AgentStatusPayload, AgentStatusPhase, AgentStatusSource,
    AssistantMessageCompletedPayload, CancelledPayload, ContextCompactedPayload, CreateSession,
    DonePayload, ErrorCode, ErrorEnvelope, ErrorPayload, EventId, EventPayload, FileChangePayload,
    InterruptedPayload, Message, MessageAttachment, MessageRole, PermissionContext,
    PermissionDecision, PermissionDecisionRecord, PermissionLevel, PermissionMode,
    PermissionRequest, PermissionResolvedPayload, PermissionRisk, PermissionRuleScope,
    RemoteEndpoint, RemoteEventTransportKind, RequestId, RunActivityKind, RunActivityPayload,
    RunActivityStatus, RunActivityVisibility, RunId, RunStartedPayload, RuntimeEvent, Session,
    SessionId, SessionMessage, SessionQuery, SessionSummary, TextDeltaPayload, ToolCall,
    ToolCallCompletedPayload, ToolCallDeltaPayload, ToolCallId, ToolCallStartPayload, ToolContext,
    ToolDefinition, ToolProviderKind, ToolResult, ToolResultPayload, UsageUpdatedPayload,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

pub type CoreResult<T> = Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("session not found: {0}")]
    SessionNotFound(String),
    #[error("tool not found: {0}")]
    ToolNotFound(String),
    #[error("tool execution failed: {0}")]
    ToolFailure(String),
    #[error("permission denied for tool call: {0}")]
    PermissionDenied(String),
    #[error("agent exceeded max iterations: {0}")]
    MaxIterationsExceeded(usize),
    #[error("model error: {0}")]
    Model(String),
    #[error("runtime error: {0}")]
    Runtime(String),
}

#[async_trait]
pub trait SessionStore: Send + Sync {
    async fn create_session(&self, input: CreateSession) -> CoreResult<Session>;
    async fn load_session(&self, id: SessionId) -> CoreResult<Session>;
    async fn append_message(&self, id: SessionId, message: SessionMessage) -> CoreResult<()>;
    async fn add_usage(&self, id: SessionId, usage: opend_protocol::TokenUsage) -> CoreResult<()>;
    async fn add_cost(&self, _id: SessionId, _cost_usd: f64) -> CoreResult<()> {
        Ok(())
    }
    async fn append_event(&self, event: RuntimeEvent) -> CoreResult<()>;
    async fn list_sessions(&self, query: SessionQuery) -> CoreResult<Vec<SessionSummary>>;

    fn resolve_attachment_path(&self, _storage_path: &str) -> Option<String> {
        None
    }
}

#[async_trait]
pub trait ToolRegistry: Send + Sync {
    fn list_tools(&self) -> Vec<ToolDefinition>;
    async fn execute(&self, ctx: ToolContext, call: ToolCall) -> ToolResult;

    async fn execute_cancellable(
        &self,
        ctx: ToolContext,
        call: ToolCall,
        cancellation: CancellationToken,
    ) -> ToolResult {
        tokio::select! {
            _ = cancellation.cancelled() => ToolResult::fail("tool execution cancelled"),
            result = self.execute(ctx, call) => result,
        }
    }
}

#[async_trait]
pub trait ToolProvider: Send + Sync {
    fn provider_id(&self) -> &str;
    fn provider_kind(&self) -> ToolProviderKind;
    fn list_tools(&self) -> Vec<ToolDefinition>;
    async fn execute(&self, ctx: ToolContext, call: ToolCall) -> ToolResult;
}

#[async_trait]
pub trait PermissionEngine: Send + Sync {
    async fn check(&self, request: PermissionRequest) -> PermissionResolution;

    async fn check_action(
        &self,
        request: PermissionRequest,
        _action: Action,
    ) -> PermissionResolution {
        self.check(request).await
    }

    async fn check_with_context(
        &self,
        request: PermissionRequest,
        _context: PermissionContext,
    ) -> PermissionResolution {
        self.check(request).await
    }

    /// Returns `true` when this request will block waiting for a human decision.
    /// Implementations should mirror the fast-path checks in `check()` so the
    /// agent loop can decide whether to surface the `PermissionRequest` event to
    /// the UI before calling `check_action()`.
    ///
    /// The default is conservative (`false`) - no event will be emitted.
    /// Override this in engines that can determine upfront whether user interaction
    /// is needed (e.g., `DesktopPermissionEngine`).
    fn needs_user_prompt(&self, _request: &PermissionRequest) -> bool {
        false
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionResolution {
    pub decision: PermissionDecision,
    pub scope: PermissionRuleScope,
    pub matched_rule: Option<String>,
    pub reason: Option<String>,
}

impl PermissionResolution {
    pub fn new(decision: PermissionDecision) -> Self {
        Self {
            decision,
            scope: PermissionRuleScope::Once,
            matched_rule: None,
            reason: None,
        }
    }

    pub fn allow() -> Self {
        Self::new(PermissionDecision::Allow)
    }

    pub fn deny() -> Self {
        Self::new(PermissionDecision::Deny)
    }

    pub fn with_scope(mut self, scope: PermissionRuleScope) -> Self {
        self.scope = scope;
        self
    }

    pub fn with_matched_rule(mut self, rule_id: impl Into<String>) -> Self {
        self.matched_rule = Some(rule_id.into());
        self
    }

    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }
}

#[async_trait]
pub trait EventTransport: Send + Sync {
    async fn publish(&self, event: RuntimeEvent) -> CoreResult<()>;
}

#[async_trait]
pub trait RemoteSessionStore: SessionStore {
    fn endpoint(&self) -> &RemoteEndpoint;
    async fn sync_session(&self, id: SessionId) -> CoreResult<Session>;
}

#[async_trait]
pub trait RemoteEventTransport: EventTransport {
    fn endpoint(&self) -> &RemoteEndpoint;
    fn transport_kind(&self) -> RemoteEventTransportKind;

    async fn flush(&self) -> CoreResult<()> {
        Ok(())
    }
}

pub mod mcp {
    use super::*;
    use opend_protocol::McpServerConfig;

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct McpToolProviderAdapter {
        config: McpServerConfig,
    }

    impl McpToolProviderAdapter {
        pub fn new(config: McpServerConfig) -> Self {
            Self { config }
        }

        pub fn config(&self) -> &McpServerConfig {
            &self.config
        }
    }

    #[async_trait]
    impl ToolProvider for McpToolProviderAdapter {
        fn provider_id(&self) -> &str {
            &self.config.name
        }

        fn provider_kind(&self) -> ToolProviderKind {
            ToolProviderKind::Mcp
        }

        fn list_tools(&self) -> Vec<ToolDefinition> {
            Vec::new()
        }

        async fn execute(&self, _ctx: ToolContext, call: ToolCall) -> ToolResult {
            ToolResult::fail(format!(
                "MCP adapter is reserved for M10 follow-up: {}",
                call.name
            ))
        }
    }
}

#[derive(Debug, Default)]
pub struct InProcessEventBus {
    events: std::sync::Mutex<Vec<RuntimeEvent>>,
}

impl InProcessEventBus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn events(&self) -> Vec<RuntimeEvent> {
        self.events.lock().unwrap().clone()
    }
}

#[async_trait]
impl EventTransport for InProcessEventBus {
    async fn publish(&self, event: RuntimeEvent) -> CoreResult<()> {
        self.events.lock().unwrap().push(event);
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct RuntimeConfig {
    pub permission_mode: PermissionMode,
    pub max_iterations: usize,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    pub cost_ledger: CostLedger,
    pub context_options: ContextAssemblerOptions,
}

const SYSTEM_PROMPT: &str = concat!(
    "You are OpenD, a local-first coding agent. Use the available tools to inspect and modify the workspace. ",
    "Treat core runtime events, sessions, permissions, and checkpoints as the source of truth. ",
    "Ask for permission before risky actions and continue from tool failures when useful. ",
    "For execution tasks, keep using tools until the requested work is complete, explicitly blocked, or waiting on the user. ",
    "Do not end a run by narrating the next step; call the relevant tool instead. ",
    "When a tool fails, carefully read the error message and adjust your approach before retrying. ",
    "For commands that may require interactive input (e.g., npm create, npm init), always use non-interactive flags like --yes, -y, or provide a template. ",
    "If a file or directory does not exist, create it before trying to use it. ",
    "Avoid calling the same tool with identical arguments consecutively. ",
    "If you have already run a verification command (e.g. a build or test) and it succeeded, do not run it again unless you changed something since the last run. ",
    "Once verification passes and there is nothing left to do, finish with a plain-text summary instead of looping."
);

// Tool failure detection configuration
const TOOL_FAILURE_HISTORY_SIZE: usize = 10;
const IDENTICAL_TOOL_CALL_THRESHOLD: usize = 3;
/// Stop after this many consecutive identical tool calls regardless of success/failure.
/// Repeated successful calls with identical arguments mean the model is not making progress.
const IDENTICAL_CONSECUTIVE_THRESHOLD: usize = 3;
const PROGRESS_NARRATION_RETRY_LIMIT: usize = 4;

/// Tracks tool call history to detect repetitive failed calls.
#[derive(Clone, Debug)]
struct ToolCallHistory {
    entries: VecDeque<ToolCallEntry>,
}

#[derive(Clone, Debug)]
struct ToolCallEntry {
    tool_name: String,
    arguments: Value,
    success: bool,
    #[allow(dead_code)] // stored for future query filtering by permission level
    permission_level: PermissionLevel,
}

impl ToolCallHistory {
    fn new() -> Self {
        Self {
            entries: VecDeque::with_capacity(TOOL_FAILURE_HISTORY_SIZE),
        }
    }

    fn record(
        &mut self,
        tool_name: String,
        arguments: Value,
        success: bool,
        permission_level: PermissionLevel,
    ) {
        if self.entries.len() >= TOOL_FAILURE_HISTORY_SIZE {
            self.entries.pop_front();
        }
        self.entries.push_back(ToolCallEntry {
            tool_name,
            arguments,
            success,
            permission_level,
        });
    }

    /// Count how many times the same tool with identical arguments has failed recently.
    fn count_identical_failures(&self, tool_name: &str, arguments: &Value) -> usize {
        self.entries
            .iter()
            .filter(|entry| {
                entry.tool_name == tool_name && entry.arguments == *arguments && !entry.success
            })
            .count()
    }

    /// Count how many of the most-recent consecutive entries are this exact Write/Execute
    /// tool+arguments. Read-only tools are exempt: re-reading the same path to verify
    /// state after a mutation is legitimate, not a loop.
    fn count_consecutive_identical_mutations(
        &self,
        tool_name: &str,
        arguments: &Value,
        permission_level: &PermissionLevel,
    ) -> usize {
        if *permission_level == PermissionLevel::Read {
            return 0;
        }
        self.entries
            .iter()
            .rev()
            .take_while(|entry| entry.tool_name == tool_name && entry.arguments == *arguments)
            .count()
    }
}
const PROGRESS_NARRATION_FOLLOWUP: &str = "The previous assistant message was progress narration only. Continue by calling the appropriate tool(s) now. Only finish with plain text when the task is complete, blocked, or needs user confirmation.";
const SUMMARY_MAX_MESSAGES: usize = 40;
const SUMMARY_CONTENT_LIMIT: usize = 400;
const TEXT_STREAM_STATUS_CHARS: usize = 160;

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            permission_mode: PermissionMode::Ask,
            max_iterations: 100,
            temperature: None,
            max_tokens: None,
            cost_ledger: CostLedger::default(),
            context_options: ContextAssemblerOptions::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModelPricing {
    pub input_per_million: f64,
    pub output_per_million: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CostLedger {
    pricing: BTreeMap<String, ModelPricing>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CostEstimate {
    pub cost_usd: f64,
    pub pricing_known: bool,
}

impl CostLedger {
    pub fn new(pricing: BTreeMap<String, ModelPricing>) -> Self {
        Self { pricing }
    }

    pub fn estimate(&self, model: &str, usage: &opend_protocol::TokenUsage) -> CostEstimate {
        let Some(pricing) = self.pricing.get(model) else {
            return CostEstimate {
                cost_usd: 0.0,
                pricing_known: false,
            };
        };
        let input = usage.prompt_tokens as f64 / 1_000_000.0 * pricing.input_per_million;
        let output = usage.completion_tokens as f64 / 1_000_000.0 * pricing.output_per_million;
        CostEstimate {
            cost_usd: input + output,
            pricing_known: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunAgentRequest {
    pub session_id: SessionId,
    pub project_root: String,
    pub input: String,
    pub attachments: Vec<MessageAttachment>,
    pub run_id: Option<RunId>,
    pub sequence_start: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunOutcome {
    pub run_id: RunId,
    pub session_id: SessionId,
    pub message: Option<Message>,
    pub finish_reason: Option<String>,
    pub cancelled: bool,
    pub interrupted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionCompactSummary {
    pub session_id: SessionId,
    pub message_count: usize,
    pub summary: String,
}

pub struct AgentRuntime {
    model: Arc<dyn ModelProvider>,
    sessions: Arc<dyn SessionStore>,
    tools: Arc<dyn ToolRegistry>,
    permissions: Arc<dyn PermissionEngine>,
    events: Arc<dyn EventTransport>,
    config: RuntimeConfig,
}

impl AgentRuntime {
    pub fn new(
        model: Arc<dyn ModelProvider>,
        sessions: Arc<dyn SessionStore>,
        tools: Arc<dyn ToolRegistry>,
        permissions: Arc<dyn PermissionEngine>,
        events: Arc<dyn EventTransport>,
        config: RuntimeConfig,
    ) -> Self {
        Self {
            model,
            sessions,
            tools,
            permissions,
            events,
            config,
        }
    }

    pub async fn run_agent(
        &self,
        request: RunAgentRequest,
        cancellation: CancellationToken,
    ) -> CoreResult<RunOutcome> {
        let run_id = request.run_id.clone().unwrap_or_else(RunId::new);
        let mut sequence = request.sequence_start.unwrap_or(1);
        let session = self
            .sessions
            .load_session(request.session_id.clone())
            .await?;
        let context = build_context_messages(
            &request.project_root,
            &session,
            &self.config.context_options,
        );
        let mut messages = context.messages;
        let user_message = Message {
            role: MessageRole::User,
            content: Some(request.input.clone()),
            reasoning_content: None,
            attachments: request.attachments.clone(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        };
        messages.push(user_message.clone());
        resolve_message_attachment_paths(&mut messages, self.sessions.as_ref());
        self.sessions
            .append_message(
                request.session_id.clone(),
                session_message(redacted_message(user_message)),
            )
            .await?;

        let run_started_event = self
            .emit(
                &run_id,
                &request.session_id,
                &mut sequence,
                EventPayload::RunStarted(RunStartedPayload {
                    input: Some(request.input.clone()),
                    attachments: request.attachments.clone(),
                }),
            )
            .await?;
        self.emit_run_activity(
            &run_id,
            &request.session_id,
            &mut sequence,
            RunActivityPayload {
                activity_id: run_activity_request_id(&run_id),
                kind: RunActivityKind::Request,
                status: RunActivityStatus::Running,
                title: "Request submitted".to_owned(),
                detail: Some("Runtime accepted the task".to_owned()),
                target: None,
                visibility: RunActivityVisibility::Summary,
                evidence_event_ids: vec![run_started_event.id.clone()],
                tool_call_id: None,
                permission_request_id: None,
                duration_ms: None,
            },
        )
        .await?;
        eprintln!(
            "[opend-core] runtime.started session={} run_id={}",
            request.session_id.as_str(),
            run_id.as_str()
        );

        if let Some(payload) = context.compacted {
            self.emit(
                &run_id,
                &request.session_id,
                &mut sequence,
                EventPayload::ContextCompacted(payload),
            )
            .await?;
        }

        let mut tool_call_history = ToolCallHistory::new();
        let mut progress_narration_retries = 0usize;
        // Counts only productive rounds - those that executed at least one tool call.
        // Narration retries and invalid-tool-only rounds are overhead; they do not
        // consume this budget so that the configured limit reflects real agent progress.
        let mut tool_rounds = 0usize;
        'run: loop {
            if tool_rounds >= self.config.max_iterations {
                break 'run;
            }
            if cancellation.is_cancelled() {
                let event = self
                    .emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::Cancelled(CancelledPayload {
                            message: Some("cancelled before model request".to_owned()),
                        }),
                    )
                    .await?;
                self.emit_run_activity(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    terminal_activity(
                        &run_id,
                        RunActivityStatus::Cancelled,
                        "Run cancelled",
                        "cancelled before model request",
                        vec![event.id.clone()],
                    ),
                )
                .await?;
                return Ok(RunOutcome {
                    run_id,
                    session_id: request.session_id,
                    message: None,
                    finish_reason: None,
                    cancelled: true,
                    interrupted: false,
                });
            }

            let model_request = ModelRequest {
                messages: messages.clone(),
                tools: self.tools.list_tools(),
                temperature: self.config.temperature,
                max_tokens: self.config.max_tokens,
                tool_choice: if progress_narration_retries > 0 {
                    ToolChoice::Required
                } else {
                    ToolChoice::Auto
                },
            };
            let mut stream = match self
                .model
                .stream_chat(model_request, cancellation.clone())
                .await
            {
                Ok(stream) => stream,
                Err(ModelError::Cancelled) => {
                    return self
                        .cancelled(&run_id, &request.session_id, &mut sequence)
                        .await;
                }
                Err(error) => {
                    self.emit_recoverable_status_for_model_error(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        &error,
                    )
                    .await?;
                    return self
                        .interrupted(&run_id, &request.session_id, &mut sequence, error)
                        .await;
                }
            };

            let mut completion = None;
            let mut round_usage = None;
            let mut round_text = String::new();
            let mut text_since_status = 0usize;
            while let Some(event) = stream.next().await {
                match event {
                    Ok(ModelEvent::TextDelta(text)) => {
                        if text.is_empty() {
                            continue;
                        }
                        round_text.push_str(&text);
                        text_since_status += text.chars().count();
                        self.emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::TextDelta(TextDeltaPayload { text }),
                        )
                        .await?;
                        if text_since_status >= TEXT_STREAM_STATUS_CHARS {
                            self.emit(
                                &run_id,
                                &request.session_id,
                                &mut sequence,
                                EventPayload::AgentStatus(AgentStatusPayload {
                                    phase: AgentStatusPhase::Preparing,
                                    summary: progress_status_summary(&round_text),
                                    recoverable: false,
                                    source: AgentStatusSource::Runtime,
                                    stage: Some("model_streaming".to_owned()),
                                    run_id: Some(run_id.clone()),
                                    session_id: Some(request.session_id.clone()),
                                    elapsed_ms: None,
                                    details: None,
                                }),
                            )
                            .await?;
                            text_since_status = 0;
                        }
                    }
                    Ok(ModelEvent::Usage(usage)) => {
                        round_usage = Some(usage.clone());
                        self.emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::UsageUpdated(UsageUpdatedPayload { usage }),
                        )
                        .await?;
                    }
                    Ok(ModelEvent::Done(done)) => {
                        completion = Some(done);
                        break;
                    }
                    Ok(ModelEvent::ToolCallDelta(delta)) => {
                        self.emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::ToolCallDelta(ToolCallDeltaPayload {
                                index: delta.index,
                                id: delta.id,
                                name_delta: delta.name_delta,
                                arguments_delta: delta.arguments_delta,
                            }),
                        )
                        .await?;
                    }
                    Ok(ModelEvent::ToolCallCompleted(tool_call)) => {
                        self.emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::ToolCallCompleted(ToolCallCompletedPayload {
                                tool_call_info: tool_call,
                            }),
                        )
                        .await?;
                    }
                    Err(ModelError::Cancelled) => {
                        return self
                            .cancelled(&run_id, &request.session_id, &mut sequence)
                            .await;
                    }
                    Err(error) => {
                        self.emit_recoverable_status_for_model_error(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            &error,
                        )
                        .await?;
                        return self
                            .interrupted(&run_id, &request.session_id, &mut sequence, error)
                            .await;
                    }
                }
            }

            let Some(completion) = completion else {
                return self
                    .interrupted(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        CoreError::Runtime("model stream ended without a completion".to_owned()),
                    )
                    .await;
            };

            let usage = completion.usage.clone().or(round_usage);
            if let Some(usage) = usage.clone() {
                self.sessions
                    .add_usage(request.session_id.clone(), usage.clone())
                    .await?;
                let estimate = self
                    .config
                    .cost_ledger
                    .estimate(&session.model_name, &usage);
                if estimate.cost_usd > 0.0 {
                    self.sessions
                        .add_cost(request.session_id.clone(), estimate.cost_usd)
                        .await?;
                }
            }
            let tool_calls = completion
                .tool_calls_as_calls()
                .map_err(|error| CoreError::Model(error.to_string()))?;
            // Build a lookup from ToolCallId to call_id for correlation
            let call_id_lookup: std::collections::HashMap<_, _> = completion
                .message
                .tool_calls
                .iter()
                .map(|info| (info.id.clone(), info.call_id.clone()))
                .collect();
            if tool_calls.is_empty() {
                // Narration-retry only applies before any productive tool rounds.
                // Once the agent has actually done work (tool_rounds > 0), a text-only
                // response is the final answer, not narration of intent. Without this
                // guard the loop never terminates: every completion summary triggers
                // a forced tool call, the counter resets, and the cycle repeats.
                if tool_rounds == 0 && should_retry_progress_narration(&completion) {
                    self.emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::AgentStatus(AgentStatusPayload {
                            phase: AgentStatusPhase::ProgressNarration,
                            summary: progress_status_summary(
                                completion
                                    .message
                                    .content
                                    .as_deref()
                                    .unwrap_or(round_text.as_str()),
                            ),
                            recoverable: true,
                            source: AgentStatusSource::Runtime,
                            stage: Some("progress_narration".to_owned()),
                            run_id: Some(run_id.clone()),
                            session_id: Some(request.session_id.clone()),
                            elapsed_ms: None,
                            details: None,
                        }),
                    )
                    .await?;
                    if progress_narration_retries < PROGRESS_NARRATION_RETRY_LIMIT {
                        progress_narration_retries += 1;
                        messages.push(progress_narration_followup_message());
                        continue 'run; // narration overhead - does not count against the productive budget
                    }

                    let message = format!(
                        "model returned progress narration without a tool call after {PROGRESS_NARRATION_RETRY_LIMIT} retries"
                    );
                    let error_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::Error(ErrorPayload {
                                error: message.clone(),
                                envelope: Some(ErrorEnvelope::new(
                                    ErrorCode::Runtime,
                                    message.clone(),
                                )),
                            }),
                        )
                        .await?;
                    self.emit_run_activity(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        terminal_activity(
                            &run_id,
                            RunActivityStatus::Failed,
                            "Run failed",
                            &message,
                            vec![error_event.id.clone()],
                        ),
                    )
                    .await?;
                    return Err(CoreError::Runtime(message));
                }
                if round_text.is_empty() {
                    self.emit_buffered_text_delta(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        completion.message.content.as_deref().unwrap_or_default(),
                    )
                    .await?;
                }
                messages.push(completion.message.clone());
                self.sessions
                    .append_message(
                        request.session_id.clone(),
                        session_message(redacted_message(completion.message.clone())),
                    )
                    .await?;
                self.emit_completion(&run_id, &request.session_id, &mut sequence, &completion)
                    .await?;
                let done_event = self
                    .emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::Done(DonePayload {
                            message: Some(completion.message.clone()),
                            usage: completion.usage.clone(),
                            finish_reason: completion.finish_reason.clone(),
                        }),
                    )
                    .await?;
                self.emit_run_activity(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    RunActivityPayload {
                        activity_id: run_activity_final_id(&run_id),
                        kind: RunActivityKind::FinalResponse,
                        status: RunActivityStatus::Succeeded,
                        title: "Final response ready".to_owned(),
                        detail: completion.finish_reason.clone(),
                        target: None,
                        visibility: RunActivityVisibility::Summary,
                        evidence_event_ids: vec![done_event.id.clone()],
                        tool_call_id: None,
                        permission_request_id: None,
                        duration_ms: None,
                    },
                )
                .await?;
                return Ok(RunOutcome {
                    run_id,
                    session_id: request.session_id,
                    message: Some(completion.message),
                    finish_reason: completion.finish_reason,
                    cancelled: false,
                    interrupted: false,
                });
            }
            progress_narration_retries = 0;
            messages.push(completion.message.clone());
            self.sessions
                .append_message(
                    request.session_id.clone(),
                    session_message(redacted_message(completion.message.clone())),
                )
                .await?;
            self.emit_completion(&run_id, &request.session_id, &mut sequence, &completion)
                .await?;

            // --- Tool Call Validation Layer ---
            // Validate tool calls before execution. Invalid calls get an immediate
            // error result without entering the permission/execution pipeline.
            let registered_tool_names: Vec<String> = self
                .tools
                .list_tools()
                .iter()
                .map(|t| t.name.clone())
                .collect();
            let mut validated_calls: Vec<ToolCall> = Vec::new();

            for call in tool_calls {
                if call.name.is_empty() {
                    let error_msg = format!(
                        "tool call has an empty name - the model response was malformed. \
                         Available tools: {}",
                        registered_tool_names.join(", ")
                    );
                    let start_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::ToolCallStart(ToolCallStartPayload {
                                tool_call: call.clone(),
                            }),
                        )
                        .await?;
                    self.emit_run_activity(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        tool_activity_payload(
                            &call,
                            RunActivityStatus::Running,
                            None,
                            vec![start_event.id.clone()],
                        ),
                    )
                    .await?;
                    let result = ToolResult::fail(&error_msg);
                    let result_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::ToolResult(ToolResultPayload {
                                tool_call_id: call.id.clone(),
                                result: result.clone(),
                            }),
                        )
                        .await?;
                    self.emit_run_activity(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        tool_activity_payload(
                            &call,
                            RunActivityStatus::Failed,
                            Some(&result),
                            vec![result_event.id.clone()],
                        ),
                    )
                    .await?;
                    tool_call_history.record(
                        call.name.clone(),
                        call.arguments.clone(),
                        false,
                        PermissionLevel::Read,
                    );
                    let tool_message = Message {
                        role: MessageRole::Tool,
                        content: Some(error_msg),
                        reasoning_content: None,
                        attachments: Vec::new(),
                        tool_calls: Vec::new(),
                        tool_call_id: Some(call.id.clone()),
                    };
                    messages.push(tool_message.clone());
                    self.sessions
                        .append_message(
                            request.session_id.clone(),
                            session_message(redacted_message(tool_message)),
                        )
                        .await?;
                    continue;
                }

                if !registered_tool_names.contains(&call.name) {
                    let error_msg = format!(
                        "tool '{}' does not exist. Available tools: {}",
                        call.name,
                        registered_tool_names.join(", ")
                    );
                    let start_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::ToolCallStart(ToolCallStartPayload {
                                tool_call: call.clone(),
                            }),
                        )
                        .await?;
                    self.emit_run_activity(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        tool_activity_payload(
                            &call,
                            RunActivityStatus::Running,
                            None,
                            vec![start_event.id.clone()],
                        ),
                    )
                    .await?;
                    let result = ToolResult::fail(&error_msg);
                    let result_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::ToolResult(ToolResultPayload {
                                tool_call_id: call.id.clone(),
                                result: result.clone(),
                            }),
                        )
                        .await?;
                    self.emit_run_activity(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        tool_activity_payload(
                            &call,
                            RunActivityStatus::Failed,
                            Some(&result),
                            vec![result_event.id.clone()],
                        ),
                    )
                    .await?;
                    tool_call_history.record(
                        call.name.clone(),
                        call.arguments.clone(),
                        false,
                        PermissionLevel::Read,
                    );
                    let tool_message = Message {
                        role: MessageRole::Tool,
                        content: Some(error_msg),
                        reasoning_content: None,
                        attachments: Vec::new(),
                        tool_calls: Vec::new(),
                        tool_call_id: Some(call.id.clone()),
                    };
                    messages.push(tool_message.clone());
                    self.sessions
                        .append_message(
                            request.session_id.clone(),
                            session_message(redacted_message(tool_message)),
                        )
                        .await?;
                    continue;
                }

                validated_calls.push(call);
            }

            // If ALL tool calls were invalid, continue to next iteration
            // (the model will see the error results and hopefully correct itself).
            // This is also overhead - not counted against the productive budget.
            if validated_calls.is_empty() {
                continue 'run;
            }

            // --- Execution Pipeline ---
            for call in validated_calls {
                let start_event = self
                    .emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::ToolCallStart(ToolCallStartPayload {
                            tool_call: call.clone(),
                        }),
                    )
                    .await?;
                self.emit_run_activity(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    tool_activity_payload(
                        &call,
                        RunActivityStatus::Running,
                        None,
                        vec![start_event.id.clone()],
                    ),
                )
                .await?;

                let permission_request = self.permission_request(&call);
                // Only surface the permission event to the UI when a human decision is
                // actually required. Auto-resolved permissions (auto mode, plan mode,
                // session-allowed, auto-allow list) resolve in nanoseconds; emitting
                // the event for them causes a one-frame dialog flicker with no user value.
                let prompt_needed = self.permissions.needs_user_prompt(&permission_request);
                if prompt_needed {
                    let permission_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::PermissionRequest(permission_request.clone()),
                        )
                        .await?;
                    self.emit_run_activity(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        permission_activity_payload(
                            &permission_request,
                            RunActivityStatus::Blocked,
                            vec![permission_event.id.clone()],
                        ),
                    )
                    .await?;
                }
                let resolution = self
                    .permissions
                    .check_action(
                        permission_request.clone(),
                        permission_request.action.clone(),
                    )
                    .await;
                let decision = resolution.decision;
                let record = permission_decision_record(
                    &permission_request,
                    &resolution,
                    &run_id,
                    &request.session_id,
                );
                let permission_resolved_event = self
                    .emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::PermissionResolved(PermissionResolvedPayload {
                            request_id: permission_request.id.clone(),
                            decision,
                            record: Some(record),
                        }),
                    )
                    .await?;
                if prompt_needed {
                    self.emit_run_activity(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        permission_activity_payload(
                            &permission_request,
                            if decision == PermissionDecision::Deny {
                                RunActivityStatus::Failed
                            } else {
                                RunActivityStatus::Succeeded
                            },
                            vec![permission_resolved_event.id.clone()],
                        ),
                    )
                    .await?;
                }

                if cancellation.is_cancelled() {
                    return self
                        .cancelled(&run_id, &request.session_id, &mut sequence)
                        .await;
                }

                if decision == PermissionDecision::Deny {
                    let reason_text = resolution.reason.as_deref().unwrap_or("no reason provided");
                    let error_msg = format!(
                        "permission denied for tool call {}: {}",
                        call.name, reason_text
                    );
                    let error_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::Error(ErrorPayload {
                                error: error_msg.clone(),
                                envelope: Some(ErrorEnvelope::new(
                                    ErrorCode::PermissionDenied,
                                    error_msg.clone(),
                                )),
                            }),
                        )
                        .await?;
                    self.emit_run_activity(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        terminal_activity(
                            &run_id,
                            RunActivityStatus::Failed,
                            "Run failed",
                            &error_msg,
                            vec![error_event.id.clone()],
                        ),
                    )
                    .await?;
                    return Err(CoreError::PermissionDenied(call.name));
                }

                let result = self
                    .tools
                    .execute_cancellable(
                        ToolContext {
                            session_id: request.session_id.clone(),
                            project_root: request.project_root.clone(),
                        },
                        call.clone(),
                        cancellation.clone(),
                    )
                    .await;
                if cancellation.is_cancelled() && !result.success {
                    return self
                        .cancelled(&run_id, &request.session_id, &mut sequence)
                        .await;
                }
                let result_event = self
                    .emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::ToolResult(ToolResultPayload {
                            tool_call_id: call.id.clone(),
                            result: result.clone(),
                        }),
                    )
                    .await?;
                self.emit_run_activity(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    tool_activity_payload(
                        &call,
                        if result.success {
                            RunActivityStatus::Succeeded
                        } else {
                            RunActivityStatus::Failed
                        },
                        Some(&result),
                        vec![result_event.id.clone()],
                    ),
                )
                .await?;
                for change in &result.file_changes {
                    self.emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::FileChange(FileChangePayload {
                            change: change.clone(),
                        }),
                    )
                    .await?;
                }

                // Record tool call in history for pattern detection
                let call_permission_level = self
                    .tools
                    .list_tools()
                    .into_iter()
                    .find(|t| t.name == call.name)
                    .map(|t| t.permission_level)
                    .unwrap_or(PermissionLevel::Write);
                tool_call_history.record(
                    call.name.clone(),
                    call.arguments.clone(),
                    result.success,
                    call_permission_level.clone(),
                );

                // Check for identical repeated failed calls - hard stop after threshold
                let identical_failures =
                    tool_call_history.count_identical_failures(&call.name, &call.arguments);
                if identical_failures >= IDENTICAL_TOOL_CALL_THRESHOLD {
                    let message = format!(
                        "tool '{}' failed {} times with identical arguments",
                        call.name, identical_failures
                    );
                    self.emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::Error(ErrorPayload {
                            error: message.clone(),
                            envelope: Some(ErrorEnvelope::new(ErrorCode::Tool, message.clone())),
                        }),
                    )
                    .await?;
                    return Err(CoreError::ToolFailure(message));
                }

                // Check for repeated Write/Execute calls with identical args - Read tools
                // (list_directory, read_file, etc.) are exempt because re-reading after
                // a mutation is normal verification behaviour, not a loop.
                let consecutive_identical = tool_call_history
                    .count_consecutive_identical_mutations(
                        &call.name,
                        &call.arguments,
                        &call_permission_level,
                    );
                if consecutive_identical >= IDENTICAL_CONSECUTIVE_THRESHOLD {
                    let message = format!(
                        "tool '{}' (write/execute) was called {} consecutive times with identical \
                         arguments; the agent appears to be looping. Stopping run.",
                        call.name, consecutive_identical
                    );
                    self.emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::Error(ErrorPayload {
                            error: message.clone(),
                            envelope: Some(ErrorEnvelope::new(ErrorCode::Runtime, message.clone())),
                        }),
                    )
                    .await?;
                    return Err(CoreError::Runtime(message));
                }

                // For Responses API: use call_id for correlation (matches function_call_output.call_id)
                // For Chat Completions API: call_id is None, so use id directly
                let correlation_id = call_id_lookup
                    .get(&call.id)
                    .cloned()
                    .flatten()
                    .unwrap_or_else(|| call.id.as_str().to_owned());
                let tool_message = Message {
                    role: MessageRole::Tool,
                    content: Some(tool_message_content(&result)),
                    reasoning_content: None,
                    attachments: Vec::new(),
                    tool_calls: Vec::new(),
                    tool_call_id: Some(ToolCallId::from(correlation_id.clone())),
                };
                messages.push(tool_message.clone());
                self.sessions
                    .append_message(
                        request.session_id.clone(),
                        session_message(redacted_message(tool_message)),
                    )
                    .await?;
            }
            // All tools in this round completed - this counts as one productive iteration.
            tool_rounds += 1;
        } // end 'run loop

        let error_message = format!(
            "Agent reached the {max}-round limit ({tool_rounds} productive rounds completed). \
             To continue, increase `agent.max_iterations` in `.opend/config.yaml` \
             (e.g. `agent: {{max_iterations: {suggested}}}`), then send a follow-up message \
             to resume where the agent left off.",
            max = self.config.max_iterations,
            suggested = self.config.max_iterations * 2,
        );
        let error_event = self
            .emit(
                &run_id,
                &request.session_id,
                &mut sequence,
                EventPayload::Error(ErrorPayload {
                    error: error_message.clone(),
                    envelope: Some(ErrorEnvelope::new(
                        ErrorCode::Runtime,
                        format!("max iterations exceeded: {}", self.config.max_iterations),
                    )),
                }),
            )
            .await?;
        self.emit_run_activity(
            &run_id,
            &request.session_id,
            &mut sequence,
            terminal_activity(
                &run_id,
                RunActivityStatus::Failed,
                "Run failed",
                &error_message,
                vec![error_event.id.clone()],
            ),
        )
        .await?;
        Err(CoreError::MaxIterationsExceeded(self.config.max_iterations))
    }

    pub async fn summarize_session(
        &self,
        session_id: SessionId,
    ) -> CoreResult<SessionCompactSummary> {
        let session = self.sessions.load_session(session_id.clone()).await?;
        Ok(compact_session_summary(&session, SUMMARY_MAX_MESSAGES))
    }

    fn permission_request(&self, call: &ToolCall) -> PermissionRequest {
        let classification = classify_tool_call(call, &self.tools.list_tools());
        PermissionRequest {
            id: RequestId::new(),
            action: classification.action,
            mode: self.config.permission_mode,
            risk: classification.risk,
            dangerous: classification.risk == PermissionRisk::Dangerous,
            reason: classification.reason,
            context: json!({
                "tool_name": &call.name,
                "summary": classification.summary,
                "permission_key": classification.permission_key,
                "arguments": &call.arguments,
            }),
        }
    }

    async fn emit_completion(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        completion: &ModelCompletion,
    ) -> CoreResult<()> {
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::AssistantMessageCompleted(AssistantMessageCompletedPayload {
                message: completion.message.clone(),
                finish_reason: completion.finish_reason.clone(),
            }),
        )
        .await?;
        Ok(())
    }

    async fn emit_buffered_text_delta(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        text: &str,
    ) -> CoreResult<()> {
        if text.is_empty() {
            return Ok(());
        }
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::TextDelta(TextDeltaPayload {
                text: text.to_owned(),
            }),
        )
        .await?;
        Ok(())
    }

    async fn emit_recoverable_status_for_model_error(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        error: &ModelError,
    ) -> CoreResult<()> {
        if !matches!(error, ModelError::Timeout) {
            return Ok(());
        }
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::AgentStatus(AgentStatusPayload {
                phase: AgentStatusPhase::RecoverableInterrupted,
                summary: "模型请求超时，已保留当前进度，可以继续执行。".to_owned(),
                recoverable: true,
                source: AgentStatusSource::ModelTimeout,
                stage: Some("model_timeout".to_owned()),
                run_id: Some(run_id.clone()),
                session_id: Some(session_id.clone()),
                elapsed_ms: None,
                details: None,
            }),
        )
        .await?;
        Ok(())
    }

    async fn cancelled(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
    ) -> CoreResult<RunOutcome> {
        let event = self
            .emit(
                run_id,
                session_id,
                sequence,
                EventPayload::Cancelled(CancelledPayload {
                    message: Some("model request cancelled".to_owned()),
                }),
            )
            .await?;
        self.emit_run_activity(
            run_id,
            session_id,
            sequence,
            terminal_activity(
                run_id,
                RunActivityStatus::Cancelled,
                "Run cancelled",
                "model request cancelled",
                vec![event.id.clone()],
            ),
        )
        .await?;
        Ok(RunOutcome {
            run_id: run_id.clone(),
            session_id: session_id.clone(),
            message: None,
            finish_reason: None,
            cancelled: true,
            interrupted: false,
        })
    }

    async fn interrupted(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        error: impl std::fmt::Display,
    ) -> CoreResult<RunOutcome> {
        let message = error.to_string();
        let event = self
            .emit(
                run_id,
                session_id,
                sequence,
                EventPayload::Interrupted(InterruptedPayload {
                    message: Some("model stream interrupted".to_owned()),
                    error: Some(message.clone()),
                    envelope: Some(ErrorEnvelope::new(ErrorCode::Model, message.clone())),
                }),
            )
            .await?;
        self.emit_run_activity(
            run_id,
            session_id,
            sequence,
            terminal_activity(
                run_id,
                RunActivityStatus::Failed,
                "Run interrupted",
                &message,
                vec![event.id.clone()],
            ),
        )
        .await?;
        Ok(RunOutcome {
            run_id: run_id.clone(),
            session_id: session_id.clone(),
            message: None,
            finish_reason: None,
            cancelled: false,
            interrupted: true,
        })
    }

    async fn emit_run_activity(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        payload: RunActivityPayload,
    ) -> CoreResult<RuntimeEvent> {
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::RunActivity(payload),
        )
        .await
    }

    async fn emit(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        payload: EventPayload,
    ) -> CoreResult<RuntimeEvent> {
        let event = RuntimeEvent::new(run_id.clone(), session_id.clone(), *sequence, payload);
        *sequence += 1;
        let event = redacted_event(event);
        self.sessions.append_event(event.clone()).await?;
        self.events.publish(event.clone()).await?;
        Ok(event)
    }
}

fn run_activity_request_id(run_id: &RunId) -> String {
    format!("run:{}:request", run_id.as_str())
}

fn run_activity_final_id(run_id: &RunId) -> String {
    format!("run:{}:final", run_id.as_str())
}

fn tool_activity_id(call: &ToolCall) -> String {
    format!("tool:{}", call.id.as_str())
}

fn permission_activity_id(request: &PermissionRequest) -> String {
    format!("permission:{}", request.id.as_str())
}

fn terminal_activity(
    run_id: &RunId,
    status: RunActivityStatus,
    title: &str,
    detail: &str,
    evidence_event_ids: Vec<EventId>,
) -> RunActivityPayload {
    RunActivityPayload {
        activity_id: format!("run:{}:terminal", run_id.as_str()),
        kind: RunActivityKind::Error,
        status,
        title: title.to_owned(),
        detail: Some(trim_activity_detail(detail)),
        target: None,
        visibility: RunActivityVisibility::Summary,
        evidence_event_ids,
        tool_call_id: None,
        permission_request_id: None,
        duration_ms: None,
    }
}

fn tool_activity_payload(
    call: &ToolCall,
    status: RunActivityStatus,
    result: Option<&ToolResult>,
    evidence_event_ids: Vec<EventId>,
) -> RunActivityPayload {
    let kind = tool_activity_kind(call);
    let target = tool_activity_target(call, result);
    let title = tool_activity_title(kind, status);
    let detail = tool_activity_detail(call, result, status);
    RunActivityPayload {
        activity_id: tool_activity_id(call),
        kind,
        status,
        title,
        detail,
        target,
        visibility: RunActivityVisibility::User,
        evidence_event_ids,
        tool_call_id: Some(call.id.clone()),
        permission_request_id: None,
        duration_ms: None,
    }
}

fn permission_activity_payload(
    request: &PermissionRequest,
    status: RunActivityStatus,
    evidence_event_ids: Vec<EventId>,
) -> RunActivityPayload {
    RunActivityPayload {
        activity_id: permission_activity_id(request),
        kind: RunActivityKind::Permission,
        status,
        title: match status {
            RunActivityStatus::Blocked => "Waiting for approval",
            RunActivityStatus::Failed => "Approval denied",
            _ => "Approval granted",
        }
        .to_owned(),
        detail: request
            .reason
            .clone()
            .or_else(|| Some(action_summary(&request.action))),
        target: Some(action_summary(&request.action)),
        visibility: RunActivityVisibility::User,
        evidence_event_ids,
        tool_call_id: None,
        permission_request_id: Some(request.id.clone()),
        duration_ms: None,
    }
}

fn tool_activity_kind(call: &ToolCall) -> RunActivityKind {
    let normalized = normalize_tool_name(&call.name);
    let command = command_argument(&call.arguments);
    if !command.is_empty() && is_verification_command(&command) {
        return RunActivityKind::Verification;
    }
    if matches!(
        normalized.as_str(),
        "web_search"
            | "search_web"
            | "search_internet"
            | "brave_search"
            | "search_query"
            | "web_search_query"
            | "browser_search"
            | "openai_search"
    ) {
        return RunActivityKind::WebSearch;
    }
    if matches!(
        normalized.as_str(),
        "web_open_page"
            | "web_extract_links"
            | "web_explore"
            | "web_extract_api_spec"
            | "fetch_url"
            | "fetch_webpage"
            | "read_url"
            | "read_webpage"
            | "get_url"
            | "open_url"
            | "open_page"
            | "browser_open"
    ) {
        return RunActivityKind::WebRead;
    }
    if matches!(
        normalized.as_str(),
        "search_files"
            | "grep_search"
            | "file_search"
            | "search_in_file"
            | "search_file"
            | "semantic_search"
            | "ripgrep"
            | "rg"
    ) {
        return RunActivityKind::CodeSearch;
    }
    if matches!(
        normalized.as_str(),
        "read_file"
            | "read_files"
            | "get_file"
            | "view_file"
            | "cat"
            | "show_diff"
            | "read_document"
    ) {
        return RunActivityKind::FileRead;
    }
    if matches!(
        normalized.as_str(),
        "list_dir"
            | "list_directory"
            | "list_files"
            | "read_directory"
            | "read_directory_tree"
            | "find_files"
            | "project_tree"
            | "scan_project"
            | "quick_scan_project_map"
    ) {
        return RunActivityKind::ProjectScan;
    }
    if matches!(
        normalized.as_str(),
        "write_file"
            | "create_file"
            | "save_file"
            | "write_to_file"
            | "overwrite_file"
            | "str_replace_in_file"
            | "str_replace"
            | "replace_in_file"
            | "patch_file"
            | "edit_file"
            | "apply_diff"
            | "apply_patch"
            | "insert_content"
            | "multi_replace"
            | "multi_replace_string_in_file"
            | "apply_mutation"
            | "preview_mutation"
    ) {
        return RunActivityKind::FileEdit;
    }
    if matches!(
        normalized.as_str(),
        "run_command"
            | "run_terminal_command"
            | "execute_command"
            | "bash"
            | "shell"
            | "run_in_terminal"
    ) {
        return RunActivityKind::Command;
    }
    RunActivityKind::Thinking
}

fn normalize_tool_name(name: &str) -> String {
    name.trim()
        .to_ascii_lowercase()
        .replace([' ', '.', '-'], "_")
}

fn is_verification_command(command: &str) -> bool {
    let lowered = command.to_ascii_lowercase();
    lowered.contains("cargo test")
        || lowered.contains("cargo check")
        || lowered.contains("npm run test")
        || lowered.contains("npm run build")
        || lowered.contains("pnpm test")
        || lowered.contains("pnpm build")
        || lowered.contains("yarn test")
        || lowered.contains("yarn build")
        || lowered.contains("tauri build")
}

fn tool_activity_target(call: &ToolCall, result: Option<&ToolResult>) -> Option<String> {
    result
        .and_then(|next| next.file_changes.first().map(|change| change.path.clone()))
        .or_else(|| path_argument(&call.arguments))
        .or_else(|| web_target_argument(&call.arguments))
        .or_else(|| {
            let command = command_argument(&call.arguments);
            if command.is_empty() {
                None
            } else {
                Some(command)
            }
        })
        .or_else(|| Some(call.name.clone()))
        .map(|text| trim_activity_detail(&text))
}

fn tool_activity_detail(
    call: &ToolCall,
    result: Option<&ToolResult>,
    status: RunActivityStatus,
) -> Option<String> {
    if status == RunActivityStatus::Running {
        return tool_activity_target(call, None);
    }
    if let Some(result) = result {
        if !result.success {
            if let Some(error) = &result.error {
                return Some(trim_activity_detail(error));
            }
            if !result.output.is_empty() {
                return Some("Tool failed; see execution details".to_owned());
            }
            return Some("Tool failed".to_owned());
        }
        if let Some(command) = &result.command {
            return Some(match command.exit_code {
                Some(code) => format!("exit code {code}"),
                None if command.timed_out => "timed out".to_owned(),
                _ => "completed".to_owned(),
            });
        }
        if !result.file_changes.is_empty() {
            return Some(format!("{} file(s) changed", result.file_changes.len()));
        }
    }
    tool_activity_target(call, result)
}

fn tool_activity_title(kind: RunActivityKind, status: RunActivityStatus) -> String {
    let running = status == RunActivityStatus::Running;
    let failed = status == RunActivityStatus::Failed;
    match kind {
        RunActivityKind::ProjectScan => {
            if running {
                "Inspecting project"
            } else {
                "Inspected project"
            }
        }
        RunActivityKind::FileRead => {
            if running {
                "Reading file"
            } else {
                "Read file"
            }
        }
        RunActivityKind::CodeSearch => {
            if running {
                "Searching code"
            } else {
                "Searched code"
            }
        }
        RunActivityKind::WebSearch => {
            if running {
                "Searching web"
            } else {
                "Searched web"
            }
        }
        RunActivityKind::WebRead => {
            if running {
                "Reading web page"
            } else {
                "Read web page"
            }
        }
        RunActivityKind::FileEdit => {
            if running {
                "Editing file"
            } else if failed {
                "File edit failed"
            } else {
                "Edited file"
            }
        }
        RunActivityKind::Verification => {
            if running {
                "Verifying result"
            } else if failed {
                "Verification failed"
            } else {
                "Verification passed"
            }
        }
        RunActivityKind::Command => {
            if running {
                "Running command"
            } else if failed {
                "Command failed"
            } else {
                "Command completed"
            }
        }
        _ => {
            if running {
                "Working"
            } else if failed {
                "Step failed"
            } else {
                "Step completed"
            }
        }
    }
    .to_owned()
}

fn trim_activity_detail(detail: &str) -> String {
    const MAX_CHARS: usize = 120;
    if detail.chars().count() <= MAX_CHARS {
        return detail.to_owned();
    }
    let mut output = detail.chars().take(MAX_CHARS).collect::<String>();
    output.push_str("...");
    output
}

fn redacted_message(mut message: Message) -> Message {
    if let Some(content) = message.content {
        message.content = Some(redact_text(&content));
    }
    if let Some(reasoning_content) = message.reasoning_content {
        message.reasoning_content = Some(redact_text(&reasoning_content));
    }
    for call in &mut message.tool_calls {
        call.arguments = redact_text(&call.arguments);
    }
    message
}

fn redacted_event(event: RuntimeEvent) -> RuntimeEvent {
    let Ok(mut value) = serde_json::to_value(&event) else {
        return event;
    };
    redact_json(&mut value);
    serde_json::from_value(value).unwrap_or(event)
}

pub fn permission_decision_record(
    request: &PermissionRequest,
    resolution: &PermissionResolution,
    run_id: &RunId,
    session_id: &SessionId,
) -> PermissionDecisionRecord {
    let mut redacted_request = serde_json::to_value(request).unwrap_or(Value::Null);
    redact_json(&mut redacted_request);
    PermissionDecisionRecord {
        request_id: request.id.clone(),
        session_id: Some(session_id.as_str().to_owned()),
        run_id: Some(run_id.as_str().to_owned()),
        decision: resolution.decision,
        scope: resolution.scope,
        matched_rule: resolution.matched_rule.clone(),
        reason: resolution.reason.clone(),
        timestamp: Utc::now(),
        redacted_request,
    }
}

fn session_message(message: Message) -> SessionMessage {
    SessionMessage {
        message,
        timestamp: Utc::now(),
        metadata: serde_json::Value::Null,
    }
}

struct ContextBuildOutcome {
    messages: Vec<Message>,
    compacted: Option<ContextCompactedPayload>,
}

fn build_context_messages(
    project_root: &str,
    session: &Session,
    options: &ContextAssemblerOptions,
) -> ContextBuildOutcome {
    let history_limit = history_window_size(options.trim_strategy);
    let session_summary = if session.messages.len() > history_limit {
        Some(compact_session_summary(session, history_limit))
    } else {
        None
    };
    let compact_summary = session_summary
        .as_ref()
        .map(|summary| summary.summary.clone());
    let context = system_context(project_root, compact_summary.as_deref(), options);

    let mut messages = Vec::new();
    messages.push(Message {
        role: MessageRole::System,
        content: Some(context.prompt.clone()),
        reasoning_content: None,
        attachments: Vec::new(),
        tool_calls: Vec::new(),
        tool_call_id: None,
    });
    if let Some(plan) = &session.plan {
        messages.push(Message {
            role: MessageRole::System,
            content: Some(task_plan_context(plan)),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        });
    }

    let history = recent_context_history(session, history_limit);
    messages.extend(history.clone());

    let compacted = if context.budget.trimmed || session_summary.is_some() {
        Some(ContextCompactedPayload {
            strategy: match options.trim_strategy {
                ContextTrimStrategy::SlidingWindow => "sliding_window".to_owned(),
                ContextTrimStrategy::Summary => "summary".to_owned(),
            },
            message_count: session.messages.len() as u64,
            retained_message_count: history.len() as u64,
            available_tokens: context.budget.available_tokens,
            estimated_tokens: context.budget.estimated_tokens,
            budget_trimmed: context.budget.trimmed,
            summary: compact_summary
                .unwrap_or_else(|| "Context trimmed to fit the model budget.".to_owned()),
        })
    } else {
        None
    };

    ContextBuildOutcome {
        messages,
        compacted,
    }
}

fn recent_context_history(session: &Session, max_messages: usize) -> Vec<Message> {
    if session.messages.len() <= max_messages {
        return valid_context_history(&session.messages);
    }

    let start = session.messages.len().saturating_sub(max_messages);
    let mut slice = &session.messages[start..];

    // Skip leading Tool messages whose Assistant tool_call was truncated away.
    // These orphaned Tool results have no matching function_call and cause
    // a 400 error from the model provider ("No tool call found for function
    // call output with call_id ...").
    while matches!(slice.first(), Some(entry) if entry.message.role == MessageRole::Tool) {
        slice = &slice[1..];
    }

    // If the slice now starts with an Assistant message that has tool_calls,
    // some of those tool_calls may be missing their Tool result messages
    // (the results were truncated or skipped above). Remove any tool_call
    // entries whose corresponding Tool result is absent from the slice.
    //
    // Without this cleanup the API request would contain a function_call
    // item without a matching function_call_output, also a 400 error.
    if let Some(entry) = slice.first() {
        if entry.message.role == MessageRole::Assistant && !entry.message.tool_calls.is_empty() {
            let rest = &slice[1..];
            let mut filtered = entry.message.clone();
            filtered.tool_calls.retain(|call| {
                rest.iter().take(entry.message.tool_calls.len()).any(|e| {
                    e.message.role == MessageRole::Tool
                        && (e.message.tool_call_id.as_ref() == Some(&call.id)
                            || call.call_id.as_ref().is_some_and(|cid| {
                                e.message.tool_call_id.as_ref().map(|id| id.as_str())
                                    == Some(cid.as_str())
                            }))
                })
            });
            // If all tool_calls lost their results, drop the empty assistant too.
            if filtered.tool_calls.is_empty() && filtered.content.as_deref() == Some("") {
                slice = &slice[1..];
            } else {
                // Rebuild with the filtered first message.
                let mut rebuilt = Vec::with_capacity(slice.len());
                rebuilt.push(SessionMessage {
                    message: filtered,
                    timestamp: entry.timestamp,
                    metadata: entry.metadata.clone(),
                });
                rebuilt.extend(slice[1..].to_vec());
                return valid_context_history(&rebuilt);
            }
        }
    }

    valid_context_history(slice)
}

fn valid_context_history(messages: &[SessionMessage]) -> Vec<Message> {
    let mut history = Vec::new();
    let mut index = 0;
    while index < messages.len() {
        let message = messages[index].message.clone();
        if message.role == MessageRole::Assistant && !message.tool_calls.is_empty() {
            let end = index + 1 + message.tool_calls.len();
            let has_outputs = messages.get(index + 1..end).is_some_and(|items| {
                message.tool_calls.iter().all(|call| {
                    items.iter().any(|entry| {
                        entry.message.role == MessageRole::Tool
                            && (entry.message.tool_call_id.as_ref() == Some(&call.id)
                                || call.call_id.as_ref().is_some_and(|cid| {
                                    entry.message.tool_call_id.as_ref().map(|id| id.as_str())
                                        == Some(cid.as_str())
                                }))
                    })
                })
            });
            if has_outputs {
                history.push(message);
                history.extend(
                    messages[index + 1..end]
                        .iter()
                        .map(|entry| entry.message.clone()),
                );
                index = end;
                continue;
            }
            // Not all tool_calls have matching outputs.
            // Skip the assistant message AND any following Tool results that
            // belong to its tool_calls, so they don't appear as orphans.
            let dropped_tool_calls = message.tool_calls;
            index += 1;
            while index < messages.len() && messages[index].message.role == MessageRole::Tool {
                let belongs_to_dropped = dropped_tool_calls.iter().any(|call| {
                    messages[index].message.tool_call_id.as_ref() == Some(&call.id)
                        || call.call_id.as_ref().is_some_and(|cid| {
                            messages[index]
                                .message
                                .tool_call_id
                                .as_ref()
                                .map(|id| id.as_str())
                                == Some(cid.as_str())
                        })
                });
                if belongs_to_dropped {
                    index += 1;
                } else {
                    break;
                }
            }
            continue;
        }
        history.push(message);
        index += 1;
    }
    // Safety net: strip any Tool message whose tool_call_id does not
    // match any Assistant tool_call in the history.  This catches edge
    // cases such as Tool messages at the start of the history, or Tool
    // messages that appear between non-tool-call messages.
    let known_call_ids: std::collections::HashSet<String> = history
        .iter()
        .filter(|m| m.role == MessageRole::Assistant)
        .flat_map(|m| m.tool_calls.iter())
        .flat_map(|call| {
            let mut ids = vec![call.id.as_str().to_owned()];
            if let Some(cid) = &call.call_id {
                ids.push(cid.clone());
            }
            ids
        })
        .collect();
    history.retain(|m| {
        if m.role != MessageRole::Tool {
            return true;
        }
        m.tool_call_id
            .as_ref()
            .map(|id| known_call_ids.contains(id.as_str()))
            .unwrap_or(false)
    });
    history
}

fn task_plan_context(plan: &opend_protocol::TaskPlan) -> String {
    let mut lines = vec![format!(
        "Current task plan for this session. Goal: {}",
        plan.goal
    )];
    for step in &plan.steps {
        lines.push(format!("{}. {:?}: {}", step.id, step.status, step.title));
    }
    lines.join("\n")
}

fn system_context(
    project_root: &str,
    session_summary: Option<&str>,
    options: &ContextAssemblerOptions,
) -> opend_context::ContextAssemblyOutput {
    let assembler = ContextAssembler::new(options.clone());
    match assembler.assemble(
        project_root,
        ContextAssemblyRequest {
            base_prompt: SYSTEM_PROMPT.to_owned(),
            session_summary: session_summary.map(ToOwned::to_owned),
            selected_files: Vec::new(),
        },
    ) {
        Ok(context) => context,
        Err(_) => opend_context::ContextAssemblyOutput {
            prompt: SYSTEM_PROMPT.to_owned(),
            project_context: opend_context::ProjectContext {
                root: project_root.to_owned(),
                instructions: None,
                ignore_patterns: Vec::new(),
                project_map: Vec::new(),
            },
            budget: opend_context::ContextBudgetReport {
                available_tokens: options.budget.available_tokens(),
                estimated_tokens: estimate_tokens(SYSTEM_PROMPT),
                trimmed: false,
            },
        },
    }
}

fn progress_narration_followup_message() -> Message {
    Message {
        role: MessageRole::System,
        content: Some(PROGRESS_NARRATION_FOLLOWUP.to_owned()),
        reasoning_content: None,
        attachments: Vec::new(),
        tool_calls: Vec::new(),
        tool_call_id: None,
    }
}

fn resolve_message_attachment_paths(messages: &mut [Message], store: &dyn SessionStore) {
    for message in messages {
        for attachment in &mut message.attachments {
            if attachment.local_path.is_none() {
                attachment.local_path = store.resolve_attachment_path(&attachment.storage_path);
            }
        }
    }
}

fn should_retry_progress_narration(completion: &ModelCompletion) -> bool {
    if !completion.message.tool_calls.is_empty() {
        return false;
    }
    let Some(content) = completion.message.content.as_deref() else {
        return false;
    };
    looks_like_progress_narration(content)
}

/// Detect progress narration narrowly enough that normal chat answers remain
/// terminal. The retry path is only for responses that describe an imminent
/// workspace action without calling a tool.
fn looks_like_progress_narration(content: &str) -> bool {
    let trimmed = content.trim();
    if trimmed.is_empty() || trimmed.contains('?') || trimmed.contains('？') {
        return false;
    }

    let lower = trimmed.to_ascii_lowercase();
    let english_intent = contains_any(
        &lower,
        &[
            "i'll",
            "i will",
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
            "edit", "write", "create", "update", "test", "build", "look at",
        ],
    );

    let chinese_intent = contains_any(
        trimmed,
        &[
            "我将",
            "我先",
            "先",
            "首先",
            "接下来",
            "让我",
            "现在我",
            "我来",
            "开始",
            "继续",
        ],
    );
    let chinese_action = contains_any(
        trimmed,
        &[
            "检查", "检测", "查看", "读取", "打开", "搜索", "查找", "运行", "执行", "修改", "编辑",
            "写入", "创建", "更新", "测试", "构建", "定位",
        ],
    );

    (english_intent && english_action) || (chinese_intent && chinese_action)
}

fn progress_status_summary(content: &str) -> String {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return "正在准备执行".to_owned();
    }
    let first_line = trimmed
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or(trimmed)
        .trim();
    first_line.chars().take(80).collect()
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

fn history_window_size(strategy: ContextTrimStrategy) -> usize {
    match strategy {
        ContextTrimStrategy::SlidingWindow => SUMMARY_MAX_MESSAGES,
        ContextTrimStrategy::Summary => (SUMMARY_MAX_MESSAGES / 2).max(8),
    }
}

fn estimate_tokens(text: &str) -> u32 {
    text.chars()
        .count()
        .div_ceil(4)
        .try_into()
        .unwrap_or(u32::MAX)
}

pub fn compact_session_summary(session: &Session, max_messages: usize) -> SessionCompactSummary {
    let total = session.messages.len();
    let start = total.saturating_sub(max_messages);
    let mut lines = Vec::new();
    lines.push(format!(
        "Session {}: {} message(s), total_tokens={}",
        session.id.as_str(),
        total,
        session.usage.total_tokens
    ));
    if start > 0 {
        lines.push(format!("Omitted {} older message(s).", start));
    }

    for entry in session.messages.iter().skip(start) {
        let role = match entry.message.role {
            MessageRole::System => "system",
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
            MessageRole::Tool => "tool",
        };
        let content = entry
            .message
            .content
            .as_deref()
            .map(|content| truncate_chars(content, SUMMARY_CONTENT_LIMIT))
            .unwrap_or_default();
        let tool_calls = if entry.message.tool_calls.is_empty() {
            String::new()
        } else {
            format!(" tool_calls={}", entry.message.tool_calls.len())
        };
        let tool_call_id = entry
            .message
            .tool_call_id
            .as_ref()
            .map(|id| format!(" tool_call_id={}", id.as_str()))
            .unwrap_or_default();
        lines.push(format!("{role}{tool_calls}{tool_call_id}: {content}"));
    }

    SessionCompactSummary {
        session_id: session.id.clone(),
        message_count: total,
        summary: lines.join("\n"),
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut output = text.chars().take(max_chars).collect::<String>();
    output.push_str("\n... truncated ...");
    output
}

fn tool_message_content(result: &ToolResult) -> String {
    if result.success {
        result.output.clone()
    } else if !result.output.is_empty() {
        let base = match result.error.as_deref() {
            Some(error) if !error.is_empty() => format!("{}\n\n{error}", result.output),
            _ => result.output.clone(),
        };
        format!("{base}\n\n[ERROR] The tool execution failed. Please carefully analyze the error output above. Common fixes:\n- If the command requires interactive input, add non-interactive flags (e.g., --yes, -y, --template, --force)\n- If a file or directory is missing, create it first\n- If the path is wrong, check the correct relative path from the project root\n- If the command is not found, check if dependencies are installed\nAdjust your approach and retry with corrected parameters.")
    } else {
        result
            .error
            .clone()
            .unwrap_or_else(|| "tool execution failed".to_owned())
    }
}

struct PermissionClassification {
    action: Action,
    risk: PermissionRisk,
    reason: Option<String>,
    summary: String,
    permission_key: String,
}

fn classify_tool_call(call: &ToolCall, tools: &[ToolDefinition]) -> PermissionClassification {
    let level = tools
        .iter()
        .find(|tool| tool.name == call.name)
        .map(|tool| tool.permission_level.clone())
        .unwrap_or(PermissionLevel::Execute);

    let mut risk = match level {
        PermissionLevel::Read => PermissionRisk::Read,
        PermissionLevel::Write => PermissionRisk::Write,
        PermissionLevel::Execute => PermissionRisk::Execute,
    };
    let mut reason = None;
    let action = match call.name.as_str() {
        "read_file" | "list_directory" | "find_files" | "search_files" | "show_diff" => {
            let target = path_argument(&call.arguments).unwrap_or_else(|| ".".to_owned());
            if let Some(risk_reason) = path_risk_reason("access", &target) {
                risk = PermissionRisk::Dangerous;
                reason = Some(risk_reason);
            }
            Action::Read { target }
        }
        name if name.starts_with("web_") => {
            let target = web_target_argument(&call.arguments).unwrap_or_else(|| name.to_owned());
            Action::Read { target }
        }
        "write_file" | "edit_file" => {
            let path = path_argument(&call.arguments).unwrap_or_default();
            if let Some(risk_reason) = path_risk_reason("write", &path) {
                risk = PermissionRisk::Dangerous;
                reason = Some(risk_reason);
            }
            Action::Write { path }
        }
        "apply_patch" => {
            let path = path_argument(&call.arguments).unwrap_or_default();
            if let Some(risk_reason) = path_risk_reason("patch", &path) {
                risk = PermissionRisk::Dangerous;
                reason = Some(risk_reason);
            }
            Action::Patch { path }
        }
        "run_command" => {
            let command = command_argument(&call.arguments);
            let shell = call
                .arguments
                .get("shell")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if shell {
                risk = PermissionRisk::Dangerous;
                reason =
                    Some("shell execution can run compound or destructive commands".to_owned());
                Action::Shell { command }
            } else {
                if is_dangerous_command(&command) {
                    risk = PermissionRisk::Dangerous;
                    reason = Some(format!("dangerous command pattern: {command}"));
                }
                Action::Command {
                    command: split_command(&command),
                    shell: false,
                }
            }
        }
        _ if call.name.starts_with("mcp.") => {
            if let Some(risk_reason) = external_tool_risk_reason(&call.arguments) {
                risk = PermissionRisk::Dangerous;
                reason = Some(risk_reason);
            } else {
                reason = Some("external MCP tool provider".to_owned());
            }
            Action::Plugin {
                name: call.name.clone(),
            }
        }
        _ if call.name.contains('.') => {
            if let Some(risk_reason) = external_tool_risk_reason(&call.arguments) {
                risk = PermissionRisk::Dangerous;
                reason = Some(risk_reason);
            } else {
                reason = Some("external plugin tool provider".to_owned());
            }
            Action::Plugin {
                name: call.name.clone(),
            }
        }
        _ => Action::ToolCall { call: call.clone() },
    };

    let summary = action_summary(&action);
    let permission_key = permission_key(&action, risk);
    PermissionClassification {
        action,
        risk,
        reason,
        summary,
        permission_key,
    }
}

fn action_summary(action: &Action) -> String {
    match action {
        Action::Read { target } => format!("read {target}"),
        Action::Write { path } => format!("write {path}"),
        Action::Patch { path } => format!("patch {path}"),
        Action::Shell { command } => format!("shell {command}"),
        Action::Plugin { name } => format!("plugin {name}"),
        Action::ToolCall { call } => format!("tool {} {}", call.name, call.arguments),
        Action::FileWrite { path } => format!("write {path}"),
        Action::Command { command, shell } => {
            format!("command shell={shell} {}", command.join(" "))
        }
    }
}

fn permission_key(action: &Action, risk: PermissionRisk) -> String {
    format!("{risk:?}:{}", action_summary(action))
}

fn path_argument(arguments: &Value) -> Option<String> {
    arguments
        .get("path")
        .and_then(Value::as_str)
        .or_else(|| arguments.get("cwd").and_then(Value::as_str))
        .map(ToOwned::to_owned)
}

fn web_target_argument(arguments: &Value) -> Option<String> {
    arguments
        .get("url")
        .and_then(Value::as_str)
        .or_else(|| arguments.get("start_url").and_then(Value::as_str))
        .or_else(|| arguments.get("query").and_then(Value::as_str))
        .or_else(|| arguments.get("task").and_then(Value::as_str))
        .map(ToOwned::to_owned)
}

fn external_tool_risk_reason(arguments: &Value) -> Option<String> {
    if arguments
        .get("dangerous")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Some("external tool marked request as dangerous".to_owned());
    }
    if let Some(path) = path_argument(arguments) {
        if let Some(reason) = path_risk_reason("external tool access", &path) {
            return Some(reason);
        }
    }
    let command = command_argument(arguments);
    if !command.is_empty() && is_dangerous_command(&command) {
        return Some(format!(
            "external tool dangerous command pattern: {command}"
        ));
    }
    if arguments
        .get("shell")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Some("external tool requested shell execution".to_owned());
    }
    None
}

fn command_argument(arguments: &Value) -> String {
    let Some(command) = arguments.get("command") else {
        return String::new();
    };
    if let Some(text) = command.as_str() {
        return text.to_owned();
    }
    if let Some(items) = command.as_array() {
        return items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ");
    }
    String::new()
}

fn split_command(command: &str) -> Vec<String> {
    command
        .split_whitespace()
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>()
}

fn is_dangerous_command(command: &str) -> bool {
    let lowered = command.to_ascii_lowercase();
    [
        "rm -rf",
        "del /f",
        "rmdir /s",
        "format ",
        "mkfs",
        "dd if=",
        "git reset --hard",
        "git clean -fd",
        "shutdown",
    ]
    .iter()
    .any(|pattern| lowered.contains(pattern))
}

impl From<ModelError> for CoreError {
    fn from(value: ModelError) -> Self {
        match value {
            ModelError::Cancelled => CoreError::Runtime("model request cancelled".to_owned()),
            other => CoreError::Model(other.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;
    use opend_model::{ModelCompletion, ModelEventStream, ToolCallDelta};
    use opend_protocol::{
        ChangeId, FileChange, RuntimeEventType, TextDeltaPayload, ToolCallId, ToolCallInfo,
        ToolResult,
    };
    use std::{
        fs,
        sync::{Arc, Mutex},
    };

    struct MockModel {
        runs: Mutex<Vec<Vec<ModelEvent>>>,
    }

    #[async_trait]
    impl ModelProvider for MockModel {
        async fn stream_chat(
            &self,
            _request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> opend_model::ModelResult<ModelEventStream> {
            let events = self.runs.lock().unwrap().remove(0);
            Ok(Box::pin(stream::iter(events.into_iter().map(Ok))))
        }
    }

    struct CapturingModel {
        request: Arc<Mutex<Option<ModelRequest>>>,
    }

    #[async_trait]
    impl ModelProvider for CapturingModel {
        async fn stream_chat(
            &self,
            request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> opend_model::ModelResult<ModelEventStream> {
            *self.request.lock().unwrap() = Some(request);
            Ok(Box::pin(stream::iter(vec![Ok(ModelEvent::Done(
                completion("done?", "stop", Vec::new()),
            ))])))
        }
    }

    struct RecordingModel {
        runs: Mutex<Vec<Vec<ModelEvent>>>,
        requests: Arc<Mutex<Vec<ModelRequest>>>,
    }

    #[async_trait]
    impl ModelProvider for RecordingModel {
        async fn stream_chat(
            &self,
            request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> opend_model::ModelResult<ModelEventStream> {
            self.requests.lock().unwrap().push(request);
            let events = self.runs.lock().unwrap().remove(0);
            Ok(Box::pin(stream::iter(events.into_iter().map(Ok))))
        }
    }

    #[derive(Default)]
    struct MockSessionStore {
        session: Mutex<Option<Session>>,
        events: Mutex<Vec<RuntimeEvent>>,
    }

    #[async_trait]
    impl SessionStore for MockSessionStore {
        async fn create_session(&self, input: CreateSession) -> CoreResult<Session> {
            let session = session("session-1", input.project_path, input.model_name);
            *self.session.lock().unwrap() = Some(session.clone());
            Ok(session)
        }

        async fn load_session(&self, id: SessionId) -> CoreResult<Session> {
            let mut guard = self.session.lock().unwrap();
            if let Some(session) = guard.as_ref() {
                return Ok(session.clone());
            }
            let session = session(id.as_str(), ".", "gpt-test");
            *guard = Some(session.clone());
            Ok(session)
        }

        async fn append_message(&self, id: SessionId, message: SessionMessage) -> CoreResult<()> {
            let mut guard = self.session.lock().unwrap();
            let session = guard.get_or_insert_with(|| session(id.as_str(), ".", "gpt-test"));
            session.messages.push(message);
            session.updated_at = Utc::now();
            Ok(())
        }

        async fn add_usage(
            &self,
            id: SessionId,
            usage: opend_protocol::TokenUsage,
        ) -> CoreResult<()> {
            let mut guard = self.session.lock().unwrap();
            let session = guard.get_or_insert_with(|| session(id.as_str(), ".", "gpt-test"));
            session.usage.add_assign(&usage);
            session.updated_at = Utc::now();
            Ok(())
        }

        async fn add_cost(&self, id: SessionId, cost_usd: f64) -> CoreResult<()> {
            let mut guard = self.session.lock().unwrap();
            let session = guard.get_or_insert_with(|| session(id.as_str(), ".", "gpt-test"));
            session.cost_usd += cost_usd;
            session.updated_at = Utc::now();
            Ok(())
        }

        async fn append_event(&self, event: RuntimeEvent) -> CoreResult<()> {
            self.events.lock().unwrap().push(event);
            Ok(())
        }

        async fn list_sessions(&self, _query: SessionQuery) -> CoreResult<Vec<SessionSummary>> {
            Ok(Vec::new())
        }
    }

    struct MockTools;

    #[async_trait]
    impl ToolRegistry for MockTools {
        fn list_tools(&self) -> Vec<ToolDefinition> {
            vec![ToolDefinition {
                name: "read_file".to_owned(),
                description: "Read a file".to_owned(),
                parameters_schema: json!({"type": "object"}),
                permission_level: opend_protocol::PermissionLevel::Read,
            }]
        }

        async fn execute(&self, _ctx: ToolContext, call: ToolCall) -> ToolResult {
            assert_eq!(call.name, "read_file");
            ToolResult::ok("file contents")
        }
    }

    struct FailingTools;

    #[async_trait]
    impl ToolRegistry for FailingTools {
        fn list_tools(&self) -> Vec<ToolDefinition> {
            vec![ToolDefinition {
                name: "read_file".to_owned(),
                description: "Read a file".to_owned(),
                parameters_schema: json!({"type": "object"}),
                permission_level: opend_protocol::PermissionLevel::Read,
            }]
        }

        async fn execute(&self, _ctx: ToolContext, _call: ToolCall) -> ToolResult {
            ToolResult::fail("simulated tool failure")
        }
    }

    struct WritingTools;

    #[async_trait]
    impl ToolRegistry for WritingTools {
        fn list_tools(&self) -> Vec<ToolDefinition> {
            vec![ToolDefinition {
                name: "write_file".to_owned(),
                description: "Write a file".to_owned(),
                parameters_schema: json!({"type": "object"}),
                permission_level: opend_protocol::PermissionLevel::Write,
            }]
        }

        async fn execute(&self, _ctx: ToolContext, call: ToolCall) -> ToolResult {
            assert_eq!(call.name, "write_file");
            ToolResult {
                success: true,
                output: "wrote file".to_owned(),
                error: None,
                metadata: json!({"path": "src/main.rs"}),
                command: None,
                file_changes: vec![FileChange {
                    id: ChangeId::from("change-1"),
                    path: "src/main.rs".to_owned(),
                    before_hash: Some("before".to_owned()),
                    after_hash: Some("after".to_owned()),
                    diff: Some("@@ -1 +1 @@\n-old\n+new".to_owned()),
                }],
            }
        }
    }

    struct RunCommandTools {
        calls: Arc<Mutex<Vec<ToolCall>>>,
    }

    #[async_trait]
    impl ToolRegistry for RunCommandTools {
        fn list_tools(&self) -> Vec<ToolDefinition> {
            vec![ToolDefinition {
                name: "run_command".to_owned(),
                description: "Run a command".to_owned(),
                parameters_schema: json!({
                    "type": "object",
                    "properties": {
                        "command": {"type": "string"}
                    },
                    "required": ["command"]
                }),
                permission_level: opend_protocol::PermissionLevel::Execute,
            }]
        }

        async fn execute(&self, _ctx: ToolContext, call: ToolCall) -> ToolResult {
            assert_eq!(call.name, "run_command");
            self.calls.lock().unwrap().push(call);
            ToolResult::ok("10.0.0")
        }
    }

    struct AllowPermissions;

    #[async_trait]
    impl PermissionEngine for AllowPermissions {
        async fn check(&self, _request: PermissionRequest) -> PermissionResolution {
            PermissionResolution::allow()
        }
    }

    /// A permission engine that requires a user prompt but still auto-approves.
    /// Used to verify that `PermissionRequest` events are emitted when
    /// `needs_user_prompt` returns `true`.
    struct AskingPermissions;

    #[async_trait]
    impl PermissionEngine for AskingPermissions {
        fn needs_user_prompt(&self, _request: &PermissionRequest) -> bool {
            true
        }

        async fn check(&self, _request: PermissionRequest) -> PermissionResolution {
            PermissionResolution::allow()
        }
    }

    struct CancelledPermissions {
        cancellation: CancellationToken,
    }

    #[async_trait]
    impl PermissionEngine for CancelledPermissions {
        async fn check(&self, _request: PermissionRequest) -> PermissionResolution {
            self.cancellation.cancel();
            PermissionResolution::deny()
        }
    }

    #[derive(Default)]
    struct CapturingTransport {
        events: Mutex<Vec<RuntimeEvent>>,
    }

    #[async_trait]
    impl EventTransport for CapturingTransport {
        async fn publish(&self, event: RuntimeEvent) -> CoreResult<()> {
            self.events.lock().unwrap().push(event);
            Ok(())
        }
    }

    fn non_activity_event_types(events: &[RuntimeEvent]) -> Vec<RuntimeEventType> {
        events
            .iter()
            .filter(|event| event.event_type != RuntimeEventType::RunActivity)
            .map(|event| event.event_type)
            .collect()
    }

    #[test]
    fn runtime_config_default_allows_longer_task_runs() {
        assert_eq!(RuntimeConfig::default().max_iterations, 100);
    }

    #[tokio::test]
    async fn runtime_config_flows_to_model_request() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let captured = Arc::new(Mutex::new(None));
        let runtime = AgentRuntime::new(
            Arc::new(CapturingModel {
                request: captured.clone(),
            }),
            session_store,
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport,
            RuntimeConfig {
                temperature: Some(0.25),
                max_tokens: Some(2048),
                ..RuntimeConfig::default()
            },
        );

        runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        let request = captured.lock().unwrap().clone().unwrap();
        assert_eq!(request.temperature, Some(0.25));
        assert_eq!(request.max_tokens, Some(2048));
        assert_eq!(request.tool_choice, ToolChoice::Auto);
    }

    #[tokio::test]
    async fn run_agent_persists_and_sends_user_attachments() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let captured = Arc::new(Mutex::new(None));
        let runtime = AgentRuntime::new(
            Arc::new(CapturingModel {
                request: captured.clone(),
            }),
            session_store.clone(),
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig::default(),
        );
        let attachment = MessageAttachment {
            id: "att-1".to_owned(),
            name: "notes.txt".to_owned(),
            mime_type: "text/plain".to_owned(),
            kind: opend_protocol::MessageAttachmentKind::Text,
            size: 5,
            sha256: "abc123".to_owned(),
            storage_path: "attachments/session-1/att-1/notes.txt".to_owned(),
            local_path: Some("F:/tmp/notes.txt".to_owned()),
        };

        runtime
            .run_agent(
                RunAgentRequest {
                    attachments: vec![attachment.clone()],
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let model_request = captured.lock().unwrap().clone().unwrap();
        let model_user_message = model_request
            .messages
            .iter()
            .find(|message| message.role == MessageRole::User)
            .expect("user message");
        assert_eq!(model_user_message.attachments, vec![attachment.clone()]);

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(
            persisted.messages[0].message.attachments,
            vec![attachment.clone()]
        );

        let events = transport.events.lock().unwrap();
        let run_started = events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::RunStarted(payload) => Some(payload),
                _ => None,
            })
            .expect("run_started event");
        assert_eq!(run_started.attachments.len(), 1);
        assert_eq!(run_started.attachments[0].id, attachment.id);
        assert!(run_started.attachments[0].local_path.is_none());
    }

    #[tokio::test]
    async fn run_agent_streams_text_and_emits_done() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![
                ModelEvent::TextDelta("hello".to_owned()),
                ModelEvent::Done(completion_with_usage(
                    "hello?",
                    "stop",
                    Vec::new(),
                    Some(opend_protocol::TokenUsage {
                        prompt_tokens: 3,
                        completion_tokens: 4,
                        total_tokens: 7,
                    }),
                )),
            ]],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        assert!(!outcome.cancelled);
        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));

        {
            let events = transport.events.lock().unwrap();
            let event_types = non_activity_event_types(&events);
            assert_eq!(
                event_types,
                vec![
                    RuntimeEventType::RunStarted,
                    RuntimeEventType::TextDelta,
                    RuntimeEventType::AssistantMessageCompleted,
                    RuntimeEventType::Done,
                ]
            );
            assert!(events
                .iter()
                .any(|event| event.event_type == RuntimeEventType::RunActivity));
            assert!(matches!(
                events
                    .iter()
                    .find(|event| event.event_type == RuntimeEventType::TextDelta)
                    .map(|event| &event.payload),
                Some(EventPayload::TextDelta(TextDeltaPayload { text })) if text == "hello"
            ));
        }

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(persisted.messages.len(), 2);
        assert_eq!(persisted.messages[0].message.role, MessageRole::User);
        assert_eq!(persisted.messages[1].message.role, MessageRole::Assistant);
        assert_eq!(persisted.usage.total_tokens, 7);
    }

    #[tokio::test]
    async fn run_agent_publishes_text_deltas_before_completion() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![
                ModelEvent::TextDelta("hello".to_owned()),
                ModelEvent::TextDelta(" world".to_owned()),
                ModelEvent::Done(completion("hello world", "stop", Vec::new())),
            ]],
            session_store,
            transport.clone(),
            RuntimeConfig::default(),
        );

        runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert_eq!(
            event_types,
            vec![
                RuntimeEventType::RunStarted,
                RuntimeEventType::TextDelta,
                RuntimeEventType::TextDelta,
                RuntimeEventType::AssistantMessageCompleted,
                RuntimeEventType::Done,
            ]
        );
        let text_deltas = events
            .iter()
            .filter_map(|event| match &event.payload {
                EventPayload::TextDelta(TextDeltaPayload { text })
                    if text == "hello" || text == " world" =>
                {
                    Some(text.as_str())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(text_deltas, vec!["hello", " world"]);
    }

    #[tokio::test]
    async fn run_agent_does_not_retry_plain_answer_without_question_mark() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                    "I do not have an age because I am an AI assistant.",
                    "stop",
                    Vec::new(),
                ))]]),
                requests: requests.clone(),
            }),
            session_store.clone(),
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport,
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(
            outcome
                .message
                .as_ref()
                .and_then(|message| message.content.as_deref()),
            Some("I do not have an age because I am an AI assistant.")
        );
        assert_eq!(requests.lock().unwrap().len(), 1);
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(persisted.messages.len(), 2);
        assert_eq!(persisted.messages[0].message.role, MessageRole::User);
        assert_eq!(persisted.messages[1].message.role, MessageRole::Assistant);
    }

    #[test]
    fn progress_narration_detection_allows_plain_answers() {
        assert!(!looks_like_progress_narration(
            "I do not have an age because I am an AI assistant."
        ));
        assert!(!looks_like_progress_narration(
            "我没有真实年龄，因为我是一个 AI 助手。"
        ));
        assert!(looks_like_progress_narration(
            "I'll inspect the README first."
        ));
        assert!(looks_like_progress_narration("我先检查项目文件。"));
        assert!(looks_like_progress_narration(
            "让我继续查找抄送服务的实现。"
        ));
        assert!(looks_like_progress_narration("现在我来修改前端配置。"));
    }

    #[tokio::test]
    async fn run_agent_retries_progress_narration_without_tool_call() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = runtime_with_tools(
            vec![
                vec![ModelEvent::Done(completion(
                    "I'll inspect the workspace first by checking npm.",
                    "stop",
                    Vec::new(),
                ))],
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-1"),
                        call_id: None,
                        name: "run_command".to_owned(),
                        arguments: r#"{"command":"npm --version"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "npm version: 10.0.0. Anything else?",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store,
            transport.clone(),
            RuntimeConfig::default(),
            Arc::new(RunCommandTools {
                calls: calls.clone(),
            }),
        );

        let outcome = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].arguments["command"], "npm --version");
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(event_types.contains(&RuntimeEventType::AgentStatus));
        assert!(event_types.contains(&RuntimeEventType::ToolCallStart));
        assert_eq!(event_types.last(), Some(&RuntimeEventType::Done));
        let persisted = runtime
            .sessions
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert!(
            !persisted.messages.iter().any(|message| {
                message
                    .message
                    .content
                    .as_deref()
                    .is_some_and(|content| content.contains("inspect the workspace"))
            }),
            "progress narration must not be persisted as assistant chat"
        );
    }

    #[tokio::test]
    async fn run_agent_requires_tool_choice_after_progress_narration_without_tool_call() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        "I'll inspect the project first by checking npm.",
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "",
                        "tool_calls",
                        vec![ToolCallInfo {
                            id: ToolCallId::from("call-1"),
                            call_id: None,
                            name: "run_command".to_owned(),
                            arguments: r#"{"command":"npm --version"}"#.to_owned(),
                        }],
                    ))],
                    vec![ModelEvent::Done(completion(
                        "npm version: 10.0.0. Anything else?",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: requests.clone(),
            }),
            session_store,
            Arc::new(RunCommandTools {
                calls: calls.clone(),
            }),
            Arc::new(AllowPermissions),
            transport,
            RuntimeConfig::default(),
        );

        runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0].tool_choice, ToolChoice::Auto);
        assert_eq!(requests[1].tool_choice, ToolChoice::Required);
        assert_eq!(requests[2].tool_choice, ToolChoice::Auto);
        assert_eq!(calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn run_agent_does_not_retry_confirmation_request_without_tool_call() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion(
                "请确认是否继续？",
                "stop",
                Vec::new(),
            ))]],
            session_store,
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert_eq!(
            event_types,
            vec![
                RuntimeEventType::RunStarted,
                RuntimeEventType::TextDelta,
                RuntimeEventType::AssistantMessageCompleted,
                RuntimeEventType::Done,
            ]
        );
    }

    #[tokio::test]
    async fn run_agent_errors_after_repeated_progress_narration_without_tool_call() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![
                vec![ModelEvent::Done(completion(
                    "I'll inspect the workspace first by checking npm.",
                    "stop",
                    Vec::new(),
                ))],
                vec![ModelEvent::Done(completion(
                    "I'll inspect the workspace first by checking npm.",
                    "stop",
                    Vec::new(),
                ))],
                vec![ModelEvent::Done(completion(
                    "I'll inspect the workspace first by checking npm.",
                    "stop",
                    Vec::new(),
                ))],
                vec![ModelEvent::Done(completion(
                    "I'll inspect the workspace first by checking npm.",
                    "stop",
                    Vec::new(),
                ))],
                vec![ModelEvent::Done(completion(
                    "I'll inspect the workspace first by checking npm.",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store,
            transport.clone(),
            RuntimeConfig::default(),
        );

        let error = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap_err();

        assert!(matches!(
            error,
            CoreError::Runtime(message) if message.contains("progress narration without a tool call")
        ));
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert_eq!(event_types.last(), Some(&RuntimeEventType::Error));
        assert!(!event_types.contains(&RuntimeEventType::Done));
    }

    #[tokio::test]
    async fn run_agent_records_cost_when_pricing_is_known() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion_with_usage(
                "priced?",
                "stop",
                Vec::new(),
                Some(opend_protocol::TokenUsage {
                    prompt_tokens: 1_000_000,
                    completion_tokens: 500_000,
                    total_tokens: 1_500_000,
                }),
            ))]],
            session_store.clone(),
            transport,
            RuntimeConfig {
                cost_ledger: CostLedger::new(BTreeMap::from([(
                    "gpt-test".to_owned(),
                    ModelPricing {
                        input_per_million: 1.0,
                        output_per_million: 2.0,
                    },
                )])),
                ..RuntimeConfig::default()
            },
        );

        runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(persisted.cost_usd, 2.0);
    }

    #[tokio::test]
    async fn run_agent_executes_tool_call_round_then_finishes() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-1"),
                        call_id: None,
                        name: "read_file".to_owned(),
                        arguments: r#"{"path":"README.md","api_key":"sk-secret123456789"}"#
                            .to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "read README?",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        {
            let events = transport.events.lock().unwrap();
            let event_types = non_activity_event_types(&events);
            // AllowPermissions never needs a user prompt, so no PermissionRequest
            // event is emitted - only the resolved record is written.
            assert!(event_types.contains(&RuntimeEventType::ToolCallStart));
            assert!(!event_types.contains(&RuntimeEventType::PermissionRequest));
            assert!(event_types.contains(&RuntimeEventType::PermissionResolved));
            assert!(event_types.contains(&RuntimeEventType::ToolResult));
            assert_eq!(event_types.last(), Some(&RuntimeEventType::Done));
        }

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(persisted.messages.len(), 4);
        assert_eq!(persisted.messages[0].message.role, MessageRole::User);
        assert_eq!(persisted.messages[1].message.role, MessageRole::Assistant);
        assert_eq!(persisted.messages[1].message.tool_calls.len(), 1);
        assert_eq!(persisted.messages[2].message.role, MessageRole::Tool);
        assert_eq!(
            persisted.messages[2].message.tool_call_id,
            Some(ToolCallId::from("call-1"))
        );
        assert_eq!(persisted.messages[3].message.role, MessageRole::Assistant);

        let persisted_events = session_store.events.lock().unwrap();
        let payload = persisted_events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::PermissionResolved(payload) => Some(payload),
                _ => None,
            })
            .expect("permission resolved event");
        let record = payload.record.as_ref().expect("permission audit record");
        assert_eq!(record.session_id.as_deref(), Some("session-1"));
        assert_eq!(record.run_id.as_deref(), Some(outcome.run_id.as_str()));
        assert_eq!(record.decision, PermissionDecision::Allow);
        assert_eq!(record.scope, PermissionRuleScope::Once);
        let redacted = record.redacted_request.to_string();
        assert!(redacted.contains("[REDACTED]"));
        assert!(!redacted.contains("sk-secret123456789"));
    }

    /// When `needs_user_prompt` returns `true` the agent loop must emit a
    /// `PermissionRequest` event so the UI can show a confirmation dialog.
    #[tokio::test]
    async fn run_agent_emits_permission_request_when_prompt_required() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(MockModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        "",
                        "tool_calls",
                        vec![ToolCallInfo {
                            id: ToolCallId::from("call-1"),
                            call_id: None,
                            name: "read_file".to_owned(),
                            arguments: r#"{"path":"README.md"}"#.to_owned(),
                        }],
                    ))],
                    // Empty content avoids the progress-narration retry path.
                    vec![ModelEvent::Done(completion("", "stop", Vec::new()))],
                ]),
            }),
            session_store,
            Arc::new(MockTools),
            Arc::new(AskingPermissions),
            transport.clone(),
            RuntimeConfig::default(),
        );

        runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        let events = transport.events.lock().unwrap();
        let event_types = events.iter().map(|e| e.event_type).collect::<Vec<_>>();
        assert!(
            event_types.contains(&RuntimeEventType::PermissionRequest),
            "PermissionRequest must be emitted when needs_user_prompt() returns true"
        );
        assert!(event_types.contains(&RuntimeEventType::PermissionResolved));
    }

    #[tokio::test]
    async fn run_agent_emits_file_change_events_from_tool_results() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_tools(
            vec![
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-1"),
                        call_id: None,
                        name: "write_file".to_owned(),
                        arguments: r#"{"path":"src/main.rs","content":"fn main() {}"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion("done?", "stop", Vec::new()))],
            ],
            session_store,
            transport.clone(),
            RuntimeConfig::default(),
            Arc::new(WritingTools),
        );

        runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        let events = transport.events.lock().unwrap();
        let event_types = events
            .iter()
            .map(|event| event.event_type)
            .collect::<Vec<_>>();
        assert!(event_types.contains(&RuntimeEventType::ToolResult));
        assert!(event_types.contains(&RuntimeEventType::FileChange));
        let tool_result_index = event_types
            .iter()
            .position(|kind| *kind == RuntimeEventType::ToolResult)
            .unwrap();
        let file_change_index = event_types
            .iter()
            .position(|kind| *kind == RuntimeEventType::FileChange)
            .unwrap();
        assert!(tool_result_index < file_change_index);
        assert!(matches!(
            &events[file_change_index].payload,
            EventPayload::FileChange(payload) if payload.change.path == "src/main.rs"
        ));
    }

    #[tokio::test]
    async fn cancellation_after_permission_wait_emits_cancelled_instead_of_permission_error() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let cancellation = CancellationToken::new();
        let runtime = AgentRuntime::new(
            Arc::new(MockModel {
                runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-1"),
                        call_id: None,
                        name: "read_file".to_owned(),
                        arguments: r#"{"path":"README.md"}"#.to_owned(),
                    }],
                ))]]),
            }),
            session_store,
            Arc::new(MockTools),
            Arc::new(CancelledPermissions {
                cancellation: cancellation.clone(),
            }),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(run_request(), cancellation)
            .await
            .unwrap();

        assert!(outcome.cancelled);
        let event_types = transport
            .events
            .lock()
            .unwrap()
            .iter()
            .map(|event| event.event_type)
            .collect::<Vec<_>>();
        assert!(event_types.contains(&RuntimeEventType::PermissionResolved));
        assert!(event_types.contains(&RuntimeEventType::Cancelled));
        assert!(!event_types.contains(&RuntimeEventType::Error));
    }

    #[tokio::test]
    async fn run_agent_emits_streaming_tool_call_events() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![
                ModelEvent::ToolCallDelta(ToolCallDelta {
                    index: 0,
                    id: Some("call-1".to_owned()),
                    name_delta: Some("read_file".to_owned()),
                    arguments_delta: Some(r#"{"path":"#.to_owned()),
                }),
                ModelEvent::ToolCallCompleted(ToolCallInfo {
                    id: ToolCallId::from("call-1"),
                    call_id: None,
                    name: "read_file".to_owned(),
                    arguments: r#"{"path":"README.md"}"#.to_owned(),
                }),
                ModelEvent::Done(completion("done?", "stop", Vec::new())),
            ]],
            session_store,
            transport.clone(),
            RuntimeConfig::default(),
        );

        runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        let events = transport.events.lock().unwrap();
        let event_types = events
            .iter()
            .map(|event| event.event_type)
            .collect::<Vec<_>>();
        assert!(event_types.contains(&RuntimeEventType::ToolCallDelta));
        assert!(event_types.contains(&RuntimeEventType::ToolCallCompleted));
    }

    #[tokio::test]
    async fn tool_failure_is_persisted_and_model_gets_next_round() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_tools(
            vec![
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-1"),
                        call_id: None,
                        name: "read_file".to_owned(),
                        arguments: r#"{"path":"README.md"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "handled failure?",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store.clone(),
            transport,
            RuntimeConfig::default(),
            Arc::new(FailingTools),
        );

        let outcome = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(persisted.messages.len(), 4);
        assert_eq!(
            persisted.messages[2].message.content.as_deref(),
            Some("simulated tool failure")
        );
        assert_eq!(
            persisted.messages[3].message.content.as_deref(),
            Some("handled failure?")
        );
    }

    #[tokio::test]
    async fn run_agent_persists_context_compacted_event() {
        let dir = tempfile::tempdir().unwrap();
        let session_store = Arc::new(MockSessionStore::default());
        let mut stored = session("session-1", dir.path().display().to_string(), "gpt-test");
        for index in 0..(SUMMARY_MAX_MESSAGES + 1) {
            stored.messages.push(session_message(Message {
                role: MessageRole::User,
                content: Some(format!("message {index}")),
                reasoning_content: None,
                tool_calls: Vec::new(),
                tool_call_id: None,
                attachments: Vec::new(),
            }));
        }
        *session_store.session.lock().unwrap() = Some(stored);

        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion(
                "done?",
                "stop",
                Vec::new(),
            ))]],
            session_store.clone(),
            transport,
            RuntimeConfig::default(),
        );

        runtime
            .run_agent(
                RunAgentRequest {
                    project_root: dir.path().display().to_string(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let events = session_store.events.lock().unwrap();
        assert!(events
            .iter()
            .any(|event| matches!(event.payload, EventPayload::ContextCompacted(_))));
    }

    #[test]
    fn context_messages_include_system_prompt_and_opend_md() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("OPEND.md"), "Use project-specific rules.").unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");
        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("hello".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
            attachments: Vec::new(),
        }));

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
        );
        let messages = outcome.messages;

        assert_eq!(messages[0].role, MessageRole::System);
        assert!(messages[0]
            .content
            .as_deref()
            .unwrap()
            .contains("Project instructions from OPEND.md"));
        assert_eq!(messages[1].content.as_deref(), Some("hello"));
    }

    #[test]
    fn context_messages_drop_unmatched_tool_calls() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");
        session.messages.push(session_message(Message {
            role: MessageRole::Assistant,
            content: None,
            reasoning_content: None,
            tool_calls: vec![ToolCallInfo {
                id: ToolCallId::from("call-missing"),
                call_id: None,
                name: "read_file".to_owned(),
                arguments: r#"{"path":"README.md"}"#.to_owned(),
            }],
            tool_call_id: None,
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("continue".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
            attachments: Vec::new(),
        }));

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
        );
        let messages = outcome.messages;

        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1].role, MessageRole::User);
        assert_eq!(messages[1].content.as_deref(), Some("continue"));
    }

    #[test]
    fn context_messages_keep_matched_tool_calls() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");
        session.messages.push(session_message(Message {
            role: MessageRole::Assistant,
            content: None,
            reasoning_content: None,
            tool_calls: vec![ToolCallInfo {
                id: ToolCallId::from("call-1"),
                call_id: None,
                name: "read_file".to_owned(),
                arguments: r#"{"path":"README.md"}"#.to_owned(),
            }],
            tool_call_id: None,
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::Tool,
            content: Some("ok".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: Some(ToolCallId::from("call-1")),
            attachments: Vec::new(),
        }));

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
        );
        let messages = outcome.messages;

        assert_eq!(messages.len(), 3);
        assert_eq!(messages[1].role, MessageRole::Assistant);
        assert_eq!(messages[2].role, MessageRole::Tool);
    }

    #[test]
    fn truncated_history_strips_orphaned_tool_results() {
        // Simulate a long session where truncation cuts mid-tool-round.
        // After truncation, a Tool result may appear first, with its
        // Assistant tool_call outside the window. The orphaned Tool result
        // must be stripped to avoid a 400 error from the model provider.
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");

        // Fill with messages to exceed the window limit.
        for index in 0..(SUMMARY_MAX_MESSAGES + 4) {
            session.messages.push(session_message(Message {
                role: MessageRole::User,
                content: Some(format!("padding {index}")),
                reasoning_content: None,
                tool_calls: Vec::new(),
                tool_call_id: None,
                attachments: Vec::new(),
            }));
        }

        // Add a tool round whose Assistant message will be outside the truncation window.
        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("do something".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::Assistant,
            content: None,
            reasoning_content: None,
            tool_calls: vec![ToolCallInfo {
                id: ToolCallId::from("call-orphan"),
                call_id: Some("call_yjLbyWXT3NtxZerNaiNRD2oQ".to_owned()),
                name: "read_file".to_owned(),
                arguments: r#"{"path":"README.md"}"#.to_owned(),
            }],
            tool_call_id: None,
            attachments: Vec::new(),
        }));
        // This Tool result will be first in the truncated slice.
        session.messages.push(session_message(Message {
            role: MessageRole::Tool,
            content: Some("file content".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: Some(ToolCallId::from("call_yjLbyWXT3NtxZerNaiNRD2oQ")),
            attachments: Vec::new(),
        }));
        // A follow-up user message.
        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("continue".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
            attachments: Vec::new(),
        }));

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
        );
        let messages = outcome.messages;

        // No Tool message without a matching Assistant tool_call should appear.
        for msg in &messages {
            if msg.role == MessageRole::Tool {
                let has_matching_assistant = messages.iter().any(|m| {
                    m.role == MessageRole::Assistant
                        && m.tool_calls.iter().any(|tc| {
                            tc.id == msg.tool_call_id.clone().unwrap_or_default()
                                || tc.call_id.as_deref()
                                    == msg.tool_call_id.as_ref().map(|id| id.as_str())
                        })
                });
                assert!(
                    has_matching_assistant,
                    "Tool message with tool_call_id {:?} must have a matching Assistant tool_call",
                    msg.tool_call_id
                );
            }
        }

        // The context should end with the user message, not the orphaned tool result.
        assert_eq!(messages.last().unwrap().role, MessageRole::User);
    }

    #[test]
    fn truncated_history_strips_partial_tool_calls_from_leading_assistant() {
        // When truncation cuts away Tool results but keeps the Assistant with tool_calls,
        // unmatched tool_calls should be stripped from the Assistant message.
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");

        // Fill with padding.
        for index in 0..(SUMMARY_MAX_MESSAGES + 2) {
            session.messages.push(session_message(Message {
                role: MessageRole::User,
                content: Some(format!("padding {index}")),
                reasoning_content: None,
                tool_calls: Vec::new(),
                tool_call_id: None,
                attachments: Vec::new(),
            }));
        }

        // Assistant with two tool_calls but only one result fits in the window.
        session.messages.push(session_message(Message {
            role: MessageRole::Assistant,
            content: Some("thinking...".to_owned()),
            reasoning_content: None,
            tool_calls: vec![
                ToolCallInfo {
                    id: ToolCallId::from("call-kept"),
                    call_id: None,
                    name: "read_file".to_owned(),
                    arguments: r#"{"path":"README.md"}"#.to_owned(),
                },
                ToolCallInfo {
                    id: ToolCallId::from("call-lost"),
                    call_id: None,
                    name: "run_command".to_owned(),
                    arguments: r#"{"command":"ls"}"#.to_owned(),
                },
            ],
            tool_call_id: None,
            attachments: Vec::new(),
        }));
        // Only one tool result - the second was truncated away.
        session.messages.push(session_message(Message {
            role: MessageRole::Tool,
            content: Some("readme content".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: Some(ToolCallId::from("call-kept")),
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("continue".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
            attachments: Vec::new(),
        }));

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
        );
        let messages = outcome.messages;

        // The Assistant should only have the matched tool_call.
        let assistant = messages
            .iter()
            .find(|m| m.role == MessageRole::Assistant && !m.tool_calls.is_empty());
        if let Some(ast) = assistant {
            assert_eq!(ast.tool_calls.len(), 1);
            assert_eq!(ast.tool_calls[0].id.as_str(), "call-kept");
        }
    }

    #[test]
    fn valid_context_history_strips_orphaned_tool_result_without_truncation() {
        // A short session (no truncation) where a Tool result appears
        // without its matching Assistant tool_call. This can happen when
        // a previous run was interrupted after persisting the tool result
        // but before persisting the assistant message, or when messages
        // are manually edited.
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");

        // Tool result with no preceding assistant tool_call
        session.messages.push(session_message(Message {
            role: MessageRole::Tool,
            content: Some("file content".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: Some(ToolCallId::from("call_yjLbyWXT3NtxZerNaiNRD2oQ")),
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("continue".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
            attachments: Vec::new(),
        }));

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
        );
        let messages = outcome.messages;

        // The orphaned Tool result must not appear in the output.
        assert!(
            messages.iter().all(|m| m.role != MessageRole::Tool),
            "Expected no Tool messages, but found: {:?}",
            messages
                .iter()
                .filter(|m| m.role == MessageRole::Tool)
                .collect::<Vec<_>>()
        );
        assert_eq!(messages.last().unwrap().role, MessageRole::User);
    }

    #[test]
    fn valid_context_history_drops_partial_tool_round() {
        // Assistant has two tool_calls but only one tool result is in the session.
        // The entire partial round (assistant + results) should be dropped.
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");

        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("do things".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::Assistant,
            content: None,
            reasoning_content: None,
            tool_calls: vec![
                ToolCallInfo {
                    id: ToolCallId::from("call-A"),
                    call_id: None,
                    name: "read_file".to_owned(),
                    arguments: r#"{"path":"a.txt"}"#.to_owned(),
                },
                ToolCallInfo {
                    id: ToolCallId::from("call-B"),
                    call_id: None,
                    name: "read_file".to_owned(),
                    arguments: r#"{"path":"b.txt"}"#.to_owned(),
                },
            ],
            tool_call_id: None,
            attachments: Vec::new(),
        }));
        // Only result for call-A, call-B result is missing
        session.messages.push(session_message(Message {
            role: MessageRole::Tool,
            content: Some("a content".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: Some(ToolCallId::from("call-A")),
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("continue".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
            attachments: Vec::new(),
        }));

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
        );
        let messages = outcome.messages;

        // The partial tool round must be completely absent.
        assert!(
            messages.iter().all(|m| m.role != MessageRole::Tool),
            "Expected no Tool messages, but found: {:?}",
            messages
                .iter()
                .filter(|m| m.role == MessageRole::Tool)
                .collect::<Vec<_>>()
        );
        // The orphaned assistant with tool_calls should also be gone.
        assert!(
            messages
                .iter()
                .all(|m| m.role != MessageRole::Assistant || m.tool_calls.is_empty()),
            "Expected no assistant tool_call messages"
        );
        assert_eq!(messages.last().unwrap().role, MessageRole::User);
    }

    #[test]
    fn context_messages_inject_compact_summary_for_long_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");
        for index in 0..(SUMMARY_MAX_MESSAGES + 1) {
            session.messages.push(session_message(Message {
                role: MessageRole::User,
                content: Some(format!("message {index}")),
                reasoning_content: None,
                tool_calls: Vec::new(),
                tool_call_id: None,
                attachments: Vec::new(),
            }));
        }

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
        );
        let messages = outcome.messages;

        assert_eq!(messages[0].role, MessageRole::System);
        assert!(messages[0]
            .content
            .as_deref()
            .unwrap()
            .contains("Conversation summary"));
        assert!(messages[0]
            .content
            .as_deref()
            .unwrap()
            .contains("Omitted 1 older message"));
        assert_eq!(messages.len(), SUMMARY_MAX_MESSAGES + 1);
        let compacted = outcome.compacted.expect("compact event");
        assert_eq!(compacted.message_count, (SUMMARY_MAX_MESSAGES + 1) as u64);
        assert_eq!(
            compacted.retained_message_count,
            SUMMARY_MAX_MESSAGES as u64
        );
    }

    #[test]
    fn context_messages_include_task_plan() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");
        session.plan = Some(opend_protocol::TaskPlan {
            goal: "Fix model config".to_owned(),
            steps: vec![opend_protocol::TaskPlanStep {
                id: 1,
                title: "Run model doctor".to_owned(),
                status: opend_protocol::TaskPlanStatus::Pending,
            }],
            updated_at: Utc::now(),
        });

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
        );
        let messages = outcome.messages;

        assert!(messages[1]
            .content
            .as_deref()
            .unwrap()
            .contains("Current task plan"));
    }

    #[tokio::test]
    async fn summarize_session_returns_compact_context_text() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion(
                "done?",
                "stop",
                Vec::new(),
            ))]],
            session_store.clone(),
            transport,
            RuntimeConfig::default(),
        );

        runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        let summary = runtime
            .summarize_session(SessionId::from("session-1"))
            .await
            .unwrap();

        assert_eq!(summary.message_count, 2);
        assert!(summary.summary.contains("Session session-1"));
        assert!(summary.summary.contains("assistant: done?"));
    }

    #[tokio::test]
    async fn run_agent_stops_at_max_iterations() {
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion(
                "",
                "tool_calls",
                vec![ToolCallInfo {
                    id: ToolCallId::from("call-1"),
                    call_id: None,
                    name: "read_file".to_owned(),
                    arguments: r#"{"path":"README.md"}"#.to_owned(),
                }],
            ))]],
            Arc::new(MockSessionStore::default()),
            transport.clone(),
            RuntimeConfig {
                max_iterations: 1,
                ..RuntimeConfig::default()
            },
        );

        let error = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap_err();

        assert!(matches!(error, CoreError::MaxIterationsExceeded(1)));
        let events = transport.events.lock().unwrap();
        assert_eq!(
            non_activity_event_types(&events).last(),
            Some(&RuntimeEventType::Error)
        );
    }

    #[tokio::test]
    async fn interrupted_event_carries_error_envelope() {
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::TextDelta("partial".to_owned())]],
            Arc::new(MockSessionStore::default()),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        assert!(outcome.interrupted);
        let events = transport.events.lock().unwrap();
        let interrupted = events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::Interrupted(payload) => Some(payload),
                _ => None,
            })
            .expect("interrupted event");
        assert_eq!(
            interrupted.envelope.as_ref().map(|envelope| envelope.code),
            Some(ErrorCode::Model)
        );
    }

    #[test]
    fn permission_request_classifies_write_and_dangerous_shell() {
        let tools = vec![
            ToolDefinition {
                name: "write_file".to_owned(),
                description: "Write".to_owned(),
                parameters_schema: json!({}),
                permission_level: opend_protocol::PermissionLevel::Write,
            },
            ToolDefinition {
                name: "run_command".to_owned(),
                description: "Run".to_owned(),
                parameters_schema: json!({}),
                permission_level: opend_protocol::PermissionLevel::Execute,
            },
        ];

        let write = classify_tool_call(
            &ToolCall {
                id: ToolCallId::from("call-write"),
                name: "write_file".to_owned(),
                arguments: json!({"path": "src/main.rs", "content": ""}),
            },
            &tools,
        );
        assert!(matches!(write.action, Action::Write { .. }));
        assert_eq!(write.risk, opend_protocol::PermissionRisk::Write);
        assert!(write.reason.is_none());

        let shell = classify_tool_call(
            &ToolCall {
                id: ToolCallId::from("call-shell"),
                name: "run_command".to_owned(),
                arguments: json!({"command": "echo hi && del /f secret", "shell": true}),
            },
            &tools,
        );
        assert!(matches!(shell.action, Action::Shell { .. }));
        assert_eq!(shell.risk, opend_protocol::PermissionRisk::Dangerous);
        assert!(shell.reason.unwrap().contains("shell execution"));
    }

    #[test]
    fn permission_request_marks_sensitive_or_escaping_paths_dangerous() {
        let tools = vec![ToolDefinition {
            name: "write_file".to_owned(),
            description: "Write".to_owned(),
            parameters_schema: json!({}),
            permission_level: opend_protocol::PermissionLevel::Write,
        }];

        let secret = classify_tool_call(
            &ToolCall {
                id: ToolCallId::from("call-secret"),
                name: "write_file".to_owned(),
                arguments: json!({"path": ".env", "content": "secret"}),
            },
            &tools,
        );
        assert_eq!(secret.risk, opend_protocol::PermissionRisk::Dangerous);
        assert!(secret.reason.unwrap().contains("sensitive"));

        let escaping = classify_tool_call(
            &ToolCall {
                id: ToolCallId::from("call-escape"),
                name: "write_file".to_owned(),
                arguments: json!({"path": "../outside.txt", "content": ""}),
            },
            &tools,
        );
        assert_eq!(escaping.risk, opend_protocol::PermissionRisk::Dangerous);
        assert!(escaping.reason.unwrap().contains("escape"));
    }

    #[test]
    fn runtime_event_redaction_removes_secrets() {
        let event = RuntimeEvent::new(
            RunId::from("run-1"),
            SessionId::from("session-1"),
            1,
            EventPayload::TextDelta(TextDeltaPayload {
                text: "api_key=sk-secret123456789".to_owned(),
            }),
        );

        let redacted = redacted_event(event);
        let text = serde_json::to_string(&redacted).unwrap();

        assert!(text.contains("[REDACTED]"));
        assert!(!text.contains("sk-secret123456789"));
    }

    #[test]
    fn permission_request_classifies_external_tools() {
        let tools = vec![ToolDefinition {
            name: "mcp.filesystem.read_file".to_owned(),
            description: "MCP read".to_owned(),
            parameters_schema: json!({}),
            permission_level: opend_protocol::PermissionLevel::Execute,
        }];

        let mcp = classify_tool_call(
            &ToolCall {
                id: ToolCallId::from("call-mcp"),
                name: "mcp.filesystem.read_file".to_owned(),
                arguments: json!({"path": "README.md"}),
            },
            &tools,
        );

        assert!(matches!(mcp.action, Action::Plugin { .. }));
        assert_eq!(mcp.risk, opend_protocol::PermissionRisk::Execute);
        assert!(mcp.reason.unwrap().contains("MCP"));
    }

    #[test]
    fn classify_web_tool_calls_as_read() {
        let tools = vec![ToolDefinition {
            name: "web_explore".to_owned(),
            description: "Explore web".to_owned(),
            parameters_schema: json!({}),
            permission_level: opend_protocol::PermissionLevel::Read,
        }];

        let classification = classify_tool_call(
            &ToolCall {
                id: ToolCallId::from("call-web"),
                name: "web_explore".to_owned(),
                arguments: json!({
                    "task": "find webhook signature docs",
                    "start_url": "https://docs.example.com"
                }),
            },
            &tools,
        );

        assert!(matches!(
            classification.action,
            Action::Read { ref target } if target == "https://docs.example.com"
        ));
        assert_eq!(classification.risk, opend_protocol::PermissionRisk::Read);
        assert!(classification.reason.is_none());
    }

    #[test]
    fn permission_request_marks_external_dangerous_parameters() {
        let tools = vec![ToolDefinition {
            name: "plugin.shell.run".to_owned(),
            description: "Plugin shell".to_owned(),
            parameters_schema: json!({}),
            permission_level: opend_protocol::PermissionLevel::Execute,
        }];

        let classification = classify_tool_call(
            &ToolCall {
                id: ToolCallId::from("call-plugin"),
                name: "plugin.shell.run".to_owned(),
                arguments: json!({"command": "rm -rf /tmp/opend-test"}),
            },
            &tools,
        );

        assert!(matches!(classification.action, Action::Plugin { .. }));
        assert_eq!(
            classification.risk,
            opend_protocol::PermissionRisk::Dangerous
        );
        assert!(classification.reason.unwrap().contains("dangerous command"));
    }

    #[tokio::test]
    async fn mcp_adapter_reserves_provider_boundary() {
        let adapter = mcp::McpToolProviderAdapter::new(opend_protocol::McpServerConfig {
            name: "filesystem".to_owned(),
            command: "mcp-server-filesystem".to_owned(),
            args: vec![".".to_owned()],
            env: Default::default(),
        });

        assert_eq!(adapter.provider_id(), "filesystem");
        assert_eq!(adapter.provider_kind(), ToolProviderKind::Mcp);
        assert!(adapter.list_tools().is_empty());

        let result = adapter
            .execute(
                ToolContext {
                    session_id: SessionId::from("session-1"),
                    project_root: ".".to_owned(),
                },
                ToolCall {
                    id: ToolCallId::from("call-1"),
                    name: "read_file".to_owned(),
                    arguments: json!({"path": "README.md"}),
                },
            )
            .await;

        assert!(!result.success);
        assert!(result
            .error
            .unwrap()
            .contains("MCP adapter is reserved for M10 follow-up"));
    }

    #[tokio::test]
    async fn remote_traits_can_wrap_core_boundaries() {
        struct MockRemoteStore {
            endpoint: RemoteEndpoint,
        }

        #[async_trait]
        impl SessionStore for MockRemoteStore {
            async fn create_session(&self, input: CreateSession) -> CoreResult<Session> {
                Ok(session(
                    "remote-session",
                    input.project_path,
                    input.model_name,
                ))
            }

            async fn load_session(&self, id: SessionId) -> CoreResult<Session> {
                Ok(session(id.as_str(), ".", "gpt-test"))
            }

            async fn append_message(
                &self,
                _id: SessionId,
                _message: SessionMessage,
            ) -> CoreResult<()> {
                Ok(())
            }

            async fn add_usage(
                &self,
                _id: SessionId,
                _usage: opend_protocol::TokenUsage,
            ) -> CoreResult<()> {
                Ok(())
            }

            async fn append_event(&self, _event: RuntimeEvent) -> CoreResult<()> {
                Ok(())
            }

            async fn list_sessions(&self, _query: SessionQuery) -> CoreResult<Vec<SessionSummary>> {
                Ok(Vec::new())
            }
        }

        #[async_trait]
        impl RemoteSessionStore for MockRemoteStore {
            fn endpoint(&self) -> &RemoteEndpoint {
                &self.endpoint
            }

            async fn sync_session(&self, id: SessionId) -> CoreResult<Session> {
                self.load_session(id).await
            }
        }

        struct MockRemoteEvents {
            endpoint: RemoteEndpoint,
        }

        #[async_trait]
        impl EventTransport for MockRemoteEvents {
            async fn publish(&self, _event: RuntimeEvent) -> CoreResult<()> {
                Ok(())
            }
        }

        #[async_trait]
        impl RemoteEventTransport for MockRemoteEvents {
            fn endpoint(&self) -> &RemoteEndpoint {
                &self.endpoint
            }

            fn transport_kind(&self) -> RemoteEventTransportKind {
                RemoteEventTransportKind::WebSocket
            }
        }

        let endpoint = RemoteEndpoint {
            url: "https://cloud.example.test".to_owned(),
            headers: Default::default(),
            auth: Some(opend_protocol::RemoteAuth::BearerEnv {
                env_var: "OPEND_CLOUD_TOKEN".to_owned(),
            }),
        };
        let store = MockRemoteStore {
            endpoint: endpoint.clone(),
        };
        let events = MockRemoteEvents { endpoint };

        assert_eq!(store.endpoint().url, "https://cloud.example.test");
        assert_eq!(events.transport_kind(), RemoteEventTransportKind::WebSocket);
        assert_eq!(
            store
                .sync_session(SessionId::from("session-1"))
                .await
                .unwrap()
                .id
                .as_str(),
            "session-1"
        );
        events.flush().await.unwrap();
    }

    fn runtime_with_model(
        runs: Vec<Vec<ModelEvent>>,
        session_store: Arc<MockSessionStore>,
        transport: Arc<CapturingTransport>,
        config: RuntimeConfig,
    ) -> AgentRuntime {
        runtime_with_tools(runs, session_store, transport, config, Arc::new(MockTools))
    }

    fn runtime_with_tools(
        runs: Vec<Vec<ModelEvent>>,
        session_store: Arc<MockSessionStore>,
        transport: Arc<CapturingTransport>,
        config: RuntimeConfig,
        tools: Arc<dyn ToolRegistry>,
    ) -> AgentRuntime {
        AgentRuntime::new(
            Arc::new(MockModel {
                runs: Mutex::new(runs),
            }),
            session_store,
            tools,
            Arc::new(AllowPermissions),
            transport,
            config,
        )
    }

    fn run_request() -> RunAgentRequest {
        RunAgentRequest {
            session_id: SessionId::from("session-1"),
            project_root: ".".to_owned(),
            input: "inspect README".to_owned(),
            attachments: Vec::new(),
            run_id: None,
            sequence_start: None,
        }
    }

    fn completion(
        content: &str,
        finish_reason: &str,
        tool_calls: Vec<ToolCallInfo>,
    ) -> ModelCompletion {
        completion_with_usage(content, finish_reason, tool_calls, None)
    }

    fn completion_with_usage(
        content: &str,
        finish_reason: &str,
        tool_calls: Vec<ToolCallInfo>,
        usage: Option<opend_protocol::TokenUsage>,
    ) -> ModelCompletion {
        ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: if content.is_empty() {
                    None
                } else {
                    Some(content.to_owned())
                },
                reasoning_content: None,
                tool_calls,
                tool_call_id: None,
                attachments: Vec::new(),
            },
            finish_reason: Some(finish_reason.to_owned()),
            usage,
        }
    }

    fn session(
        id: &str,
        project_path: impl Into<String>,
        model_name: impl Into<String>,
    ) -> Session {
        let now = Utc::now();
        Session {
            id: SessionId::from(id),
            created_at: now,
            updated_at: now,
            project_path: project_path.into(),
            messages: Vec::new(),
            usage: Default::default(),
            model_name: model_name.into(),
            cost_usd: 0.0,
            plan: None,
        }
    }
}
