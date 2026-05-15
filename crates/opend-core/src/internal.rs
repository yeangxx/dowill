//! Runtime boundary traits and the first Rust agent loop.

use crate::{
    build_capability_map, compile_task, completion_decision, deterministic_compiled_intent,
    evidence_record, exposed_tools_for_task, final_guard_decision, final_guard_outcome_name,
    graph_error_code_name, guard_final_answer, is_dynamic_factory_tool_name, node_result,
    research_capability_gap, should_use_intent_compiler, tool_draft_spec,
    tool_evidence_followup_message, trigger_execution_graph, validate_compiled_intent,
    validate_execution_graph, BlockerRecord, CapabilityMap, CapabilityMapInput,
    CapabilityResearchInput, CapabilityResearchResult, CapabilityRuntimeConfig, CompletionDecision,
    CompletionEvidence, DraftRecord, DynamicToolPolicyInput, EvidenceKind, EvidenceValidity,
    ExecutionGraphPlanInput, ExecutionGraphState, ExecutionGraphStatus, ExecutionGraphTriggerInput,
    FinalGuardOutcome, GraphErrorCode, GraphNodeKind, GraphValidationInput, GraphValidationResult,
    IntentCompilationOutcome, IntentCompilerInput, NodeResultStatus, PrimaryGoal,
    StepRunnerTriggerInput, ToolExposureInput,
};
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
    AssistantMessageCompletedPayload, CancelledPayload, CheckpointCreatedPayload,
    ContextCompactedPayload, CreateSession, DonePayload, ErrorCode, ErrorEnvelope, ErrorPayload,
    EventId, EventPayload, FileChangePayload, InterruptedPayload, Message, MessageAttachment,
    MessageRole, PermissionContext, PermissionDecision, PermissionDecisionRecord, PermissionLevel,
    PermissionMode, PermissionRequest, PermissionResolvedPayload, PermissionRisk,
    PermissionRuleScope, RemoteEndpoint, RemoteEventTransportKind, RequestId, RunActivityKind,
    RunActivityPayload, RunActivityStatus, RunActivityVisibility, RunDiagnostics, RunId,
    RunStartedPayload, RuntimeEvent, Session, SessionId, SessionMessage, SessionQuery,
    SessionSummary, TextDeltaPayload, ToolCall, ToolCallCompletedPayload, ToolCallDeltaPayload,
    ToolCallId, ToolCallStartPayload, ToolContext, ToolDefinition, ToolProviderKind, ToolResult,
    ToolResultPayload, UsageUpdatedPayload,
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

    async fn create_runtime_checkpoint(
        &self,
        _id: SessionId,
        _label: String,
        _trigger: String,
        _description: String,
        _runtime_state: Value,
    ) -> CoreResult<Option<opend_protocol::CheckpointId>> {
        Ok(None)
    }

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
    pub dynamic_tool_policy: DynamicToolPolicyInput,
    pub capability_runtime: CapabilityRuntimeConfig,
    pub hooks: RuntimeHookConfig,
    pub denied_command_patterns: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeHookConfig {
    pub pre_tool_call: Vec<String>,
    pub post_tool_call: Vec<String>,
    pub pre_response: Vec<String>,
    pub post_response: Vec<String>,
}

const SYSTEM_PROMPT: &str = concat!(
    "You are OpenD, a local-first coding agent. Use the available tools to inspect and modify the workspace. ",
    "Treat core runtime events, sessions, permissions, and checkpoints as the source of truth. ",
    "Ask for permission before risky actions and continue from tool failures when useful. ",
    "For execution tasks, keep using tools until the requested work is complete, explicitly blocked, or waiting on the user. ",
    "Do not end a run by narrating the next step; call the relevant tool instead. ",
    "When you are about to call tools for a meaningful step, include one concise public progress sentence in assistant content, describing what you have established and what you will do next. ",
    "This progress sentence is for the user interface only; do not include hidden reasoning, chain-of-thought, secrets, raw tool output, or implementation-private event IDs. ",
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
const SEMANTIC_NO_PROGRESS_THRESHOLD: usize = 4;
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
            dynamic_tool_policy: DynamicToolPolicyInput::default(),
            capability_runtime: CapabilityRuntimeConfig::default(),
            hooks: RuntimeHookConfig::default(),
            denied_command_patterns: Vec::new(),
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

struct ExtendWebResearchInput<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    project_root: &'a str,
    user_request: &'a str,
    tools: &'a [ToolDefinition],
    sequence: &'a mut u64,
    cancellation: CancellationToken,
}

struct ExecutionGraphRunInput<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    project_root: &'a str,
    user_request: &'a str,
    task: &'a crate::TaskCompilation,
    tools: &'a [ToolDefinition],
    capability_map: &'a CapabilityMap,
    intent: Option<&'a crate::CompiledIntent>,
    sequence: &'a mut u64,
    cancellation: CancellationToken,
}

struct ExecutionGraphRunOutput {
    state: ExecutionGraphState,
    research: Option<CapabilityResearchResult>,
    web_research_result: Option<ToolResult>,
    validation: GraphValidationResult,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HookPhase {
    PreToolCall,
    PostToolCall,
    PreResponse,
    PostResponse,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HookRunSummary {
    phase: HookPhase,
    total: usize,
    failed: usize,
    summary: String,
}

struct RuntimeCheckpointRequest<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    sequence: &'a mut u64,
    label: &'a str,
    trigger: &'a str,
    description: &'a str,
    state: Option<&'a crate::CodeRunState>,
}

struct ToolHookRequest<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    project_root: &'a str,
    sequence: &'a mut u64,
    phase: HookPhase,
    call: &'a ToolCall,
    result: Option<&'a ToolResult>,
    cancellation: CancellationToken,
}

struct ToolExecutionRequest<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    project_root: &'a str,
    sequence: &'a mut u64,
    call: &'a ToolCall,
    cancellation: CancellationToken,
}

struct ResponseHookRequest<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    project_root: &'a str,
    sequence: &'a mut u64,
    message: &'a Message,
    finish_reason: Option<&'a str>,
    cancellation: CancellationToken,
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
        let run_id = request.run_id.clone().unwrap_or_default();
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
        let baseline_task_compilation = compile_task(&request.input);
        let available_tools = self.tools.list_tools();
        let intent_outcome = self
            .compile_runtime_intent(
                &request.input,
                &baseline_task_compilation,
                &available_tools,
                cancellation.clone(),
            )
            .await;
        let task_compilation = intent_outcome.task;
        let capability_map = build_capability_map(CapabilityMapInput {
            tools: &available_tools,
            dynamic_policy: &self.config.dynamic_tool_policy,
            project_root: Some(std::path::Path::new(&request.project_root)),
            task: &task_compilation,
        });
        let tool_exposure = exposed_tools_for_task(ToolExposureInput {
            tools: &available_tools,
            task: &task_compilation,
            capability_map: &capability_map,
        });
        let exposed_tools = tool_exposure.tools;
        let mut completion_evidence = CompletionEvidence::default();
        let mut tool_evidence_retries = 0usize;
        let mut code_step_evidence_retries = 0usize;
        let mut code_step_state: Option<crate::CodeRunState> = None;
        let restored_code_step_state = restored_code_run_state(&session, &run_id, &request.input);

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
                diagnostics: None,
            },
        )
        .await?;
        eprintln!(
            "[opend-core] runtime.started session={} run_id={}",
            request.session_id.as_str(),
            run_id.as_str()
        );

        let graph_trigger = trigger_execution_graph(ExecutionGraphTriggerInput {
            user_request: &request.input,
            task: &task_compilation,
            capability_map: &capability_map,
            needs_web_research: intent_outcome
                .intent
                .as_ref()
                .is_some_and(|intent| intent.needs_web_research),
            needs_draft_or_replan: intent_outcome.intent.as_ref().is_some_and(|intent| {
                intent.needs_tool_draft || intent.needs_skill_draft || intent.capability_gap
            }),
        });
        if graph_trigger.should_enter
            && (task_compilation.primary_goal == PrimaryGoal::Extend
                || intent_outcome.intent.as_ref().is_some_and(|intent| {
                    intent.needs_tool_draft || intent.needs_skill_draft || intent.needs_web_research
                }))
            && !capability_map.dynamic_tool_policy.eligible_for_current_task
        {
            let graph_output = self
                .run_execution_graph_mvp(ExecutionGraphRunInput {
                    run_id: &run_id,
                    session_id: &request.session_id,
                    project_root: &request.project_root,
                    user_request: &request.input,
                    task: &task_compilation,
                    tools: &available_tools,
                    capability_map: &capability_map,
                    intent: intent_outcome.intent.as_ref(),
                    sequence: &mut sequence,
                    cancellation: cancellation.clone(),
                })
                .await?;
            let content = extend_cold_path_answer(
                &task_compilation,
                graph_output.research.as_ref(),
                intent_outcome.intent.as_ref(),
                graph_output.web_research_result.as_ref(),
                Some(&graph_output.state),
                Some(&graph_output.validation),
            );
            let final_message = Message {
                role: MessageRole::Assistant,
                content: Some(content.clone()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                tool_call_id: None,
            };
            self.emit_buffered_text_delta(&run_id, &request.session_id, &mut sequence, &content)
                .await?;
            self.run_pre_response_hooks(ResponseHookRequest {
                run_id: &run_id,
                session_id: &request.session_id,
                project_root: &request.project_root,
                sequence: &mut sequence,
                message: &final_message,
                finish_reason: Some("capability_gap"),
                cancellation: cancellation.clone(),
            })
            .await?;
            self.sessions
                .append_message(
                    request.session_id.clone(),
                    session_message(redacted_message(final_message.clone())),
                )
                .await?;
            let completion = ModelCompletion {
                message: final_message.clone(),
                finish_reason: Some("capability_gap".to_owned()),
                usage: None,
            };
            self.emit_completion(&run_id, &request.session_id, &mut sequence, &completion)
                .await?;
            {
                let mut hook_request = ResponseHookRequest {
                    run_id: &run_id,
                    session_id: &request.session_id,
                    project_root: &request.project_root,
                    sequence: &mut sequence,
                    message: &final_message,
                    finish_reason: Some("capability_gap"),
                    cancellation: cancellation.clone(),
                };
                self.run_response_hooks(HookPhase::PostResponse, &mut hook_request)
                    .await?;
            }
            let done_event = self
                .emit(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    EventPayload::Done(DonePayload {
                        message: Some(final_message.clone()),
                        usage: None,
                        finish_reason: Some("capability_gap".to_owned()),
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
                    title: "Capability gap handled".to_owned(),
                    detail: Some("research_and_draft_cold_path".to_owned()),
                    target: None,
                    visibility: RunActivityVisibility::Summary,
                    evidence_event_ids: vec![done_event.id.clone()],
                    tool_call_id: None,
                    permission_request_id: None,
                    duration_ms: None,
                    diagnostics: None,
                },
            )
            .await?;
            return Ok(RunOutcome {
                run_id,
                session_id: request.session_id,
                message: Some(final_message),
                finish_reason: Some("capability_gap".to_owned()),
                cancelled: false,
                interrupted: false,
            });
        }

        let step_trigger = crate::trigger_code_step_runner(StepRunnerTriggerInput {
            user_request: &request.input,
            task: &task_compilation,
            tools: &available_tools,
            execution_graph_triggered: graph_trigger.should_enter,
        });
        if let Some(state) = restored_code_step_state {
            messages.push(code_step_restore_context_message(&state));
            self.emit_code_step_activity(
                &run_id,
                &request.session_id,
                &mut sequence,
                &state,
                &["checkpoint_restored".to_owned()],
            )
            .await?;
            self.create_runtime_checkpoint(RuntimeCheckpointRequest {
                run_id: &run_id,
                session_id: &request.session_id,
                sequence: &mut sequence,
                label: "code step restored",
                trigger: "restore",
                description: "restored code task execution protocol state",
                state: Some(&state),
            })
            .await?;
            code_step_state = Some(state);
        } else if step_trigger.should_enter {
            let mut state = crate::CodeRunState::new(run_id.as_str(), request.input.as_str());
            state.last_model_partial = Some(format!(
                "trigger_reasons={}",
                step_trigger.reasons.join(",")
            ));
            self.emit_code_step_activity(
                &run_id,
                &request.session_id,
                &mut sequence,
                &state,
                &step_trigger.reasons,
            )
            .await?;
            self.create_runtime_checkpoint(RuntimeCheckpointRequest {
                run_id: &run_id,
                session_id: &request.session_id,
                sequence: &mut sequence,
                label: "code step entered",
                trigger: "auto",
                description: "entered code task execution protocol",
                state: Some(&state),
            })
            .await?;
            code_step_state = Some(state);
        }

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
        let mut semantic_no_progress_rounds = 0usize;
        'run: loop {
            if tool_rounds >= self.config.max_iterations {
                break 'run;
            }
            if cancellation.is_cancelled() {
                if let Some(state) = code_step_state.as_ref() {
                    self.create_runtime_checkpoint(RuntimeCheckpointRequest {
                        run_id: &run_id,
                        session_id: &request.session_id,
                        sequence: &mut sequence,
                        label: "run cancelled",
                        trigger: "cancelled",
                        description: "cancelled before model request",
                        state: Some(state),
                    })
                    .await?;
                }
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
                tools: exposed_tools.clone(),
                temperature: self.config.temperature,
                max_tokens: self.config.max_tokens,
                tool_choice: if progress_narration_retries > 0
                    || tool_evidence_retries > 0
                    || code_step_evidence_retries > 0
                {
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
                    if let Some(state) = code_step_state.as_mut() {
                        self.emit_code_step_timeout_activity(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            state,
                            "model_request_timeout",
                        )
                        .await?;
                        self.create_runtime_checkpoint(RuntimeCheckpointRequest {
                            run_id: &run_id,
                            session_id: &request.session_id,
                            sequence: &mut sequence,
                            label: "model request interrupted",
                            trigger: "model_timeout",
                            description: "model request failed before stream completion",
                            state: Some(state),
                        })
                        .await?;
                    }
                    let recoverable = error.is_transient();
                    return self
                        .interrupted(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            error,
                            recoverable,
                        )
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
                        if let Some(state) = code_step_state.as_mut() {
                            state.last_model_partial = if round_text.trim().is_empty() {
                                state.last_model_partial.clone()
                            } else {
                                Some(round_text.clone())
                            };
                            self.emit_code_step_timeout_activity(
                                &run_id,
                                &request.session_id,
                                &mut sequence,
                                state,
                                "model_stream_timeout",
                            )
                            .await?;
                            self.create_runtime_checkpoint(RuntimeCheckpointRequest {
                                run_id: &run_id,
                                session_id: &request.session_id,
                                sequence: &mut sequence,
                                label: "model stream interrupted",
                                trigger: "model_timeout",
                                description: "model stream failed before completion",
                                state: Some(state),
                            })
                            .await?;
                        }
                        let recoverable = error.is_transient();
                        return self
                            .interrupted(
                                &run_id,
                                &request.session_id,
                                &mut sequence,
                                error,
                                recoverable,
                            )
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
                        false,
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
                let guarded_content = completion
                    .message
                    .content
                    .as_deref()
                    .map(guard_final_answer);
                let mut final_message = completion.message.clone();
                if let Some(guarded) = guarded_content.as_ref() {
                    final_message.content = Some(guarded.answer.clone());
                }
                let completion_decision = completion_decision(
                    &task_compilation,
                    &completion_evidence,
                    final_message.content.as_deref(),
                );
                match completion_decision {
                    CompletionDecision::Complete | CompletionDecision::ExplicitBlocker => {}
                    CompletionDecision::NeedsToolEvidence if tool_evidence_retries == 0 => {
                        tool_evidence_retries += 1;
                        messages.push(Message {
                            role: MessageRole::System,
                            content: Some(tool_evidence_followup_message()),
                            reasoning_content: None,
                            attachments: Vec::new(),
                            tool_calls: Vec::new(),
                            tool_call_id: None,
                        });
                        continue 'run;
                    }
                    CompletionDecision::NeedsToolEvidence => {
                        let message = "workspace modification task completed without structured tool evidence".to_owned();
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
                }
                if let Some(state) = code_step_state.as_mut() {
                    if matches!(completion_decision, CompletionDecision::ExplicitBlocker)
                        && state.blockers.is_empty()
                    {
                        state.blockers.push(crate::CodeBlocker {
                            code: "explicit_blocker".to_owned(),
                            message: final_message.content.clone().unwrap_or_else(|| {
                                "assistant reported an explicit blocker".to_owned()
                            }),
                            source_stage: state.current_stage,
                        });
                        state.status = crate::CodeRunStatus::Blocked;
                    }
                    let decision = crate::final_decision(state);
                    match decision.outcome {
                        crate::CodeFinalOutcome::Success | crate::CodeFinalOutcome::Blocker => {}
                        crate::CodeFinalOutcome::NeedsContinuation
                        | crate::CodeFinalOutcome::Incomplete
                            if code_step_evidence_retries == 0 =>
                        {
                            code_step_evidence_retries += 1;
                            messages.push(Message {
                                role: MessageRole::System,
                                content: Some(code_step_followup_message(state, &decision.reasons)),
                                reasoning_content: None,
                                attachments: Vec::new(),
                                tool_calls: Vec::new(),
                                tool_call_id: None,
                            });
                            continue 'run;
                        }
                        crate::CodeFinalOutcome::NeedsContinuation
                        | crate::CodeFinalOutcome::Incomplete => {
                            let message = format!(
                                "code task completed without required evidence: {}",
                                decision.reasons.join("; ")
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
                    }
                }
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
                        final_message.content.as_deref().unwrap_or_default(),
                    )
                    .await?;
                }
                if let Some(state) = code_step_state.as_mut() {
                    let decision = crate::final_decision(state);
                    let next = match decision.outcome {
                        crate::CodeFinalOutcome::Success => crate::CodeRunStage::Completed,
                        crate::CodeFinalOutcome::Blocker => crate::CodeRunStage::Blocked,
                        crate::CodeFinalOutcome::NeedsContinuation => {
                            crate::CodeRunStage::SummarizeOrContinue
                        }
                        crate::CodeFinalOutcome::Incomplete => crate::CodeRunStage::Failed,
                    };
                    if state.current_stage != next
                        && crate::can_code_stage_transition(state.current_stage, next)
                    {
                        state.complete_stage(next).map_err(CoreError::Runtime)?;
                    } else {
                        match next {
                            crate::CodeRunStage::Completed => {
                                state.status = crate::CodeRunStatus::Completed
                            }
                            crate::CodeRunStage::Blocked => {
                                state.status = crate::CodeRunStatus::Blocked
                            }
                            crate::CodeRunStage::Failed => {
                                state.status = crate::CodeRunStatus::Failed
                            }
                            _ => {}
                        }
                    }
                }
                self.run_pre_response_hooks(ResponseHookRequest {
                    run_id: &run_id,
                    session_id: &request.session_id,
                    project_root: &request.project_root,
                    sequence: &mut sequence,
                    message: &final_message,
                    finish_reason: completion.finish_reason.as_deref(),
                    cancellation: cancellation.clone(),
                })
                .await?;
                messages.push(final_message.clone());
                self.sessions
                    .append_message(
                        request.session_id.clone(),
                        session_message(redacted_message(final_message.clone())),
                    )
                    .await?;
                if let Some(state) = code_step_state.as_ref() {
                    self.create_runtime_checkpoint(RuntimeCheckpointRequest {
                        run_id: &run_id,
                        session_id: &request.session_id,
                        sequence: &mut sequence,
                        label: "run completed",
                        trigger: "auto",
                        description: "assistant produced final response",
                        state: Some(state),
                    })
                    .await?;
                }
                let mut final_completion = completion.clone();
                final_completion.message = final_message.clone();
                self.emit_completion(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    &final_completion,
                )
                .await?;
                {
                    let mut hook_request = ResponseHookRequest {
                        run_id: &run_id,
                        session_id: &request.session_id,
                        project_root: &request.project_root,
                        sequence: &mut sequence,
                        message: &final_message,
                        finish_reason: completion.finish_reason.as_deref(),
                        cancellation: cancellation.clone(),
                    };
                    self.run_response_hooks(HookPhase::PostResponse, &mut hook_request)
                        .await?;
                }
                let done_event = self
                    .emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::Done(DonePayload {
                            message: Some(final_message.clone()),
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
                        diagnostics: None,
                    },
                )
                .await?;
                return Ok(RunOutcome {
                    run_id,
                    session_id: request.session_id,
                    message: Some(final_message),
                    finish_reason: completion.finish_reason,
                    cancelled: false,
                    interrupted: false,
                });
            }
            progress_narration_retries = 0;
            tool_evidence_retries = 0;
            code_step_evidence_retries = 0;
            if let Some(summary) = tool_call_progress_narration_summary(&completion) {
                self.emit(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    EventPayload::AgentStatus(AgentStatusPayload {
                        phase: AgentStatusPhase::ProgressNarration,
                        summary,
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
            }
            let progress_before = semantic_progress_marker(&completion_evidence, &code_step_state);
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
            let registered_tool_names: Vec<String> =
                exposed_tools.iter().map(|t| t.name.clone()).collect();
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

                if is_dynamic_factory_tool_name(&call.name)
                    && !dynamic_factory_execution_allowed(
                        &call.name,
                        &task_compilation,
                        &self.config.dynamic_tool_policy,
                    )
                {
                    let error_msg = format!(
                        "dynamic tool call '{}' is not eligible for the current task contract",
                        call.name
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
                        PermissionLevel::Execute,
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

                let permission_request = self.permission_request(&call, &exposed_tools);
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
                    if let Some(state) = code_step_state.as_ref() {
                        self.create_runtime_checkpoint(RuntimeCheckpointRequest {
                            run_id: &run_id,
                            session_id: &request.session_id,
                            sequence: &mut sequence,
                            label: "run cancelled",
                            trigger: "cancelled",
                            description: "cancelled before tool execution",
                            state: Some(state),
                        })
                        .await?;
                    }
                    return self
                        .cancelled(&run_id, &request.session_id, &mut sequence)
                        .await;
                }

                if decision == PermissionDecision::Deny {
                    if let Some(state) = code_step_state.as_ref() {
                        self.create_runtime_checkpoint(RuntimeCheckpointRequest {
                            run_id: &run_id,
                            session_id: &request.session_id,
                            sequence: &mut sequence,
                            label: "permission blocked",
                            trigger: "permission_denied",
                            description: "permission denied before tool execution",
                            state: Some(state),
                        })
                        .await?;
                    }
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

                let mut stage_contract_blocked = false;
                let result = if let Some(state) = code_step_state.as_mut() {
                    if !code_step_tool_allowed(state.current_stage, &call) {
                        stage_contract_blocked = true;
                        stage_contract_violation_result(state, &call)
                    } else {
                        if matches!(code_stage_for_tool_call(&call), crate::CodeRunStage::Verify) {
                            self.create_runtime_checkpoint(RuntimeCheckpointRequest {
                                run_id: &run_id,
                                session_id: &request.session_id,
                                sequence: &mut sequence,
                                label: "verify before",
                                trigger: "verify_before",
                                description: "before verification tool execution",
                                state: Some(state),
                            })
                            .await?;
                        }
                        self.execute_tool_call_with_hooks(ToolExecutionRequest {
                            run_id: &run_id,
                            session_id: &request.session_id,
                            project_root: &request.project_root,
                            sequence: &mut sequence,
                            call: &call,
                            cancellation: cancellation.clone(),
                        })
                        .await?
                    }
                } else {
                    self.execute_tool_call_with_hooks(ToolExecutionRequest {
                        run_id: &run_id,
                        session_id: &request.session_id,
                        project_root: &request.project_root,
                        sequence: &mut sequence,
                        call: &call,
                        cancellation: cancellation.clone(),
                    })
                    .await?
                };
                if cancellation.is_cancelled() && !result.success {
                    if let Some(state) = code_step_state.as_ref() {
                        self.create_runtime_checkpoint(RuntimeCheckpointRequest {
                            run_id: &run_id,
                            session_id: &request.session_id,
                            sequence: &mut sequence,
                            label: "run cancelled",
                            trigger: "cancelled",
                            description: "cancelled during tool execution",
                            state: Some(state),
                        })
                        .await?;
                    }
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
                if let Some(state) = code_step_state.as_mut() {
                    let tool_definition = exposed_tools.iter().find(|tool| tool.name == call.name);
                    let stage = code_stage_for_tool_call(&call);
                    if !stage_contract_blocked {
                        state.record_tool_result(stage, &call.name, tool_definition, &result);
                        self.advance_code_step_state_after_tool(state, &call, &result)?;
                    }
                    let (label, trigger, description) = if !result.file_changes.is_empty() {
                        (
                            "mutation committed",
                            "post_mutation",
                            "after successful file mutation",
                        )
                    } else if stage_contract_blocked {
                        (
                            "stage contract violation",
                            "stage_contract_violation",
                            "tool call rejected before execution",
                        )
                    } else if matches!(stage, crate::CodeRunStage::Verify) {
                        (
                            "verify after",
                            "verify_after",
                            "after verification tool execution",
                        )
                    } else {
                        ("code step progress", "auto", "after tool execution")
                    };
                    self.create_runtime_checkpoint(RuntimeCheckpointRequest {
                        run_id: &run_id,
                        session_id: &request.session_id,
                        sequence: &mut sequence,
                        label,
                        trigger,
                        description,
                        state: Some(state),
                    })
                    .await?;
                    self.emit_code_step_activity(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        state,
                        &["checkpoint_saved".to_owned()],
                    )
                    .await?;
                }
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
                let call_permission_level = exposed_tools
                    .iter()
                    .find(|t| t.name == call.name)
                    .map(|t| t.permission_level.clone())
                    .unwrap_or(PermissionLevel::Write);
                tool_call_history.record(
                    call.name.clone(),
                    call.arguments.clone(),
                    result.success,
                    call_permission_level.clone(),
                );
                completion_evidence.record_tool_result(&call, &exposed_tools, &result);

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
            let progress_after = semantic_progress_marker(&completion_evidence, &code_step_state);
            if progress_after == progress_before {
                semantic_no_progress_rounds += 1;
            } else {
                semantic_no_progress_rounds = 0;
            }
            if semantic_no_progress_rounds >= SEMANTIC_NO_PROGRESS_THRESHOLD {
                let message = format!(
                    "agent made no semantic progress for {semantic_no_progress_rounds} consecutive productive rounds"
                );
                let error_event = self
                    .emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::Error(ErrorPayload {
                            error: message.clone(),
                            envelope: Some(ErrorEnvelope::new(ErrorCode::Runtime, message.clone())),
                        }),
                    )
                    .await?;
                self.emit_run_activity(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    terminal_activity(
                        &run_id,
                        RunActivityStatus::Blocked,
                        "Run blocked",
                        &message,
                        vec![error_event.id.clone()],
                    ),
                )
                .await?;
                return Err(CoreError::Runtime(message));
            }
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

    async fn compile_runtime_intent(
        &self,
        user_request: &str,
        baseline: &crate::TaskCompilation,
        tools: &[ToolDefinition],
        cancellation: CancellationToken,
    ) -> IntentCompilationOutcome {
        let input = IntentCompilerInput {
            user_request,
            baseline,
            tools,
            dynamic_policy: &self.config.dynamic_tool_policy,
        };
        if should_use_intent_compiler(&input) {
            let model_outcome =
                crate::compile_intent_with_model(self.model.clone(), input.clone(), cancellation)
                    .await;
            if model_outcome.intent.is_some() {
                return model_outcome;
            }
            if let Some(intent) = deterministic_compiled_intent(input.clone()) {
                let decision = validate_compiled_intent(input, &intent);
                return IntentCompilationOutcome {
                    task: decision.task,
                    intent: Some(intent),
                    used_model: model_outcome.used_model,
                    fallback_reason: model_outcome
                        .fallback_reason
                        .or_else(|| decision.reasons.into_iter().next()),
                };
            }
            return model_outcome;
        }
        if let Some(intent) = deterministic_compiled_intent(input.clone()) {
            let decision = validate_compiled_intent(input, &intent);
            return IntentCompilationOutcome {
                task: decision.task,
                intent: Some(intent),
                used_model: false,
                fallback_reason: decision.reasons.into_iter().next(),
            };
        }
        crate::compile_intent_with_model(self.model.clone(), input, cancellation).await
    }

    async fn run_extend_web_research(
        &self,
        input: ExtendWebResearchInput<'_>,
    ) -> CoreResult<Option<ToolResult>> {
        let ExtendWebResearchInput {
            run_id,
            session_id,
            project_root,
            user_request,
            tools,
            sequence,
            cancellation,
        } = input;
        let Some(tool) = tools
            .iter()
            .find(|tool| tool.name == "web_research")
            .or_else(|| tools.iter().find(|tool| tool.name == "web_search"))
        else {
            return Ok(Some(ToolResult::fail(
                "needs_web_research=true but no web_research or web_search tool is registered",
            )));
        };
        let arguments = if tool.name == "web_research" {
            json!({
                "task": user_request,
                "query": user_request,
                "max_sources": 5,
                "max_pages": 8
            })
        } else {
            json!({
                "query": user_request,
                "top_k": 5
            })
        };
        let call = ToolCall {
            id: ToolCallId::new(),
            name: tool.name.clone(),
            arguments,
        };
        let start_event = self
            .emit(
                run_id,
                session_id,
                sequence,
                EventPayload::ToolCallStart(ToolCallStartPayload {
                    tool_call: call.clone(),
                }),
            )
            .await?;
        self.emit_run_activity(
            run_id,
            session_id,
            sequence,
            tool_activity_payload(
                &call,
                RunActivityStatus::Running,
                None,
                vec![start_event.id.clone()],
            ),
        )
        .await?;

        let result = self
            .tools
            .execute_cancellable(
                ToolContext {
                    session_id: session_id.clone(),
                    project_root: project_root.to_owned(),
                },
                call.clone(),
                cancellation.clone(),
            )
            .await;
        if cancellation.is_cancelled() && !result.success {
            return Ok(Some(result));
        }
        let result_event = self
            .emit(
                run_id,
                session_id,
                sequence,
                EventPayload::ToolResult(ToolResultPayload {
                    tool_call_id: call.id.clone(),
                    result: result.clone(),
                }),
            )
            .await?;
        self.emit_run_activity(
            run_id,
            session_id,
            sequence,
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

        let tool_message = Message {
            role: MessageRole::Tool,
            content: Some(tool_message_content(&result)),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            tool_call_id: Some(call.id.clone()),
        };
        self.sessions
            .append_message(
                session_id.clone(),
                session_message(redacted_message(tool_message)),
            )
            .await?;

        Ok(Some(result))
    }

    async fn run_execution_graph_mvp(
        &self,
        input: ExecutionGraphRunInput<'_>,
    ) -> CoreResult<ExecutionGraphRunOutput> {
        let needs_web_research = input.intent.is_some_and(|intent| intent.needs_web_research);
        let needs_tool_draft = input.intent.is_some_and(|intent| intent.needs_tool_draft);
        let needs_skill_draft = input.intent.is_some_and(|intent| intent.needs_skill_draft);
        let graph = crate::build_execution_graph(ExecutionGraphPlanInput {
            user_request: input.user_request,
            task: input.task,
            capability_map: input.capability_map,
            needs_web_research,
            needs_tool_draft,
            needs_skill_draft,
            runtime_config: &self.config.capability_runtime,
        });
        let validation = validate_execution_graph(GraphValidationInput {
            graph: &graph,
            tools: input.tools,
            capability_map: input.capability_map,
            dynamic_policy: &self.config.dynamic_tool_policy,
        });
        let mut state = ExecutionGraphState::new(&graph, input.run_id.as_str().to_owned());
        if validation.valid {
            state
                .transition(ExecutionGraphStatus::Validated)
                .map_err(CoreError::Runtime)?;
        } else {
            for error in &validation.errors {
                let blocker = BlockerRecord {
                    code: error.code,
                    message: error.message.clone(),
                    source_node: error
                        .node_id
                        .clone()
                        .unwrap_or_else(|| "validator".to_owned()),
                };
                state.add_evidence(evidence_record(
                    format!("evidence-{}", state.evidence_pool.len() + 1),
                    EvidenceKind::BlockerEvidence,
                    blocker.source_node.clone(),
                    json!({
                        "code": graph_error_code_name(blocker.code),
                        "message": blocker.message,
                    }),
                    EvidenceValidity::Valid,
                ));
                state.add_blocker(blocker);
            }
            state.status = ExecutionGraphStatus::Blocked;
            return Ok(ExecutionGraphRunOutput {
                state,
                research: None,
                web_research_result: None,
                validation,
            });
        }

        state
            .transition(ExecutionGraphStatus::Running)
            .map_err(CoreError::Runtime)?;
        let mut research = None;
        let mut web_research_result = None;
        for node in &graph.nodes {
            if state.budgets_left.nodes == 0 {
                let blocker = BlockerRecord {
                    code: GraphErrorCode::GraphBudgetExceeded,
                    message: "execution graph node budget was exhausted".to_owned(),
                    source_node: node.id.clone(),
                };
                state.add_evidence(evidence_record(
                    format!("evidence-{}", state.evidence_pool.len() + 1),
                    EvidenceKind::BlockerEvidence,
                    node.id.clone(),
                    json!({
                        "code": graph_error_code_name(blocker.code),
                        "message": blocker.message,
                    }),
                    EvidenceValidity::Valid,
                ));
                state.add_blocker(blocker);
                state.record_node_result(node_result(
                    node.id.clone(),
                    NodeResultStatus::Blocked,
                    json!({}),
                    Vec::new(),
                    Some(GraphErrorCode::GraphBudgetExceeded),
                    Some("execution graph node budget was exhausted".to_owned()),
                    false,
                ));
                break;
            }
            match node.kind {
                GraphNodeKind::ContextCollect => {
                    let evidence_id = format!("evidence-{}", state.evidence_pool.len() + 1);
                    state.add_evidence(evidence_record(
                        evidence_id.clone(),
                        EvidenceKind::ToolEvidence,
                        node.id.clone(),
                        json!({
                            "capability_groups": input.capability_map.groups.iter().map(|group| format!("{group:?}")).collect::<Vec<_>>(),
                            "tools": input.tools.iter().map(|tool| tool.name.clone()).collect::<Vec<_>>(),
                        }),
                        EvidenceValidity::Valid,
                    ));
                    state.record_node_result(node_result(
                        node.id.clone(),
                        NodeResultStatus::Success,
                        json!({"collected": ["capability_map", "tool_registry"]}),
                        vec![evidence_id],
                        None,
                        None,
                        false,
                    ));
                }
                GraphNodeKind::CapabilityCheck => {
                    let mut graph_task = input.task.clone();
                    if input.intent.is_some_and(|intent| intent.capability_gap) {
                        graph_task.primary_goal = PrimaryGoal::Extend;
                    }
                    let research_result = research_capability_gap(CapabilityResearchInput {
                        task: &graph_task,
                        tools: input.tools,
                        registry: &crate::FileCapabilityRegistry::from_report(Default::default()),
                        config: &self.config.capability_runtime,
                    });
                    let evidence_id = format!("evidence-{}", state.evidence_pool.len() + 1);
                    state.add_evidence(evidence_record(
                        evidence_id.clone(),
                        EvidenceKind::ToolEvidence,
                        node.id.clone(),
                        json!({
                            "required_capability": research_result.required_capability,
                            "current_support": format!("{:?}", research_result.current_support),
                        }),
                        EvidenceValidity::Valid,
                    ));
                    state.record_node_result(node_result(
                        node.id.clone(),
                        NodeResultStatus::Success,
                        json!({
                            "required_capability": research_result.required_capability,
                            "current_support": format!("{:?}", research_result.current_support),
                        }),
                        vec![evidence_id],
                        None,
                        None,
                        false,
                    ));
                    research = Some(research_result);
                }
                GraphNodeKind::WebResearch => {
                    let result = self
                        .run_extend_web_research(ExtendWebResearchInput {
                            run_id: input.run_id,
                            session_id: input.session_id,
                            project_root: input.project_root,
                            user_request: input.user_request,
                            tools: input.tools,
                            sequence: input.sequence,
                            cancellation: input.cancellation.clone(),
                        })
                        .await?
                        .unwrap_or_else(|| ToolResult::fail("web research did not run"));
                    let evidence_id = format!("evidence-{}", state.evidence_pool.len() + 1);
                    let status = if result.success {
                        NodeResultStatus::Success
                    } else {
                        NodeResultStatus::Blocked
                    };
                    let error = result.error.clone();
                    state.add_evidence(evidence_record(
                        evidence_id.clone(),
                        if result.success {
                            EvidenceKind::ToolEvidence
                        } else {
                            EvidenceKind::BlockerEvidence
                        },
                        node.id.clone(),
                        json!({
                            "success": result.success,
                            "output": result.output,
                            "error": result.error,
                        }),
                        EvidenceValidity::Valid,
                    ));
                    if !result.success {
                        state.add_blocker(BlockerRecord {
                            code: GraphErrorCode::ToolNotFound,
                            message: error
                                .clone()
                                .unwrap_or_else(|| "web research failed".to_owned()),
                            source_node: node.id.clone(),
                        });
                    }
                    state.record_node_result(node_result(
                        node.id.clone(),
                        status,
                        json!({
                            "success": result.success,
                            "output": result.output,
                            "error": result.error,
                        }),
                        vec![evidence_id],
                        if result.success {
                            None
                        } else {
                            Some(GraphErrorCode::ToolNotFound)
                        },
                        error,
                        false,
                    ));
                    web_research_result = Some(result);
                }
                GraphNodeKind::DecisionGate => {
                    state.record_node_result(node_result(
                        node.id.clone(),
                        NodeResultStatus::Success,
                        json!({"decision": "emit_tool_draft"}),
                        Vec::new(),
                        None,
                        None,
                        false,
                    ));
                }
                GraphNodeKind::ToolDraft => {
                    let draft = tool_draft_spec(&graph.artifact_contract, &node.id);
                    let evidence_id = format!("evidence-{}", state.evidence_pool.len() + 1);
                    state.add_draft(DraftRecord::Tool(draft.clone()));
                    state.add_evidence(evidence_record(
                        evidence_id.clone(),
                        EvidenceKind::DraftEvidence,
                        node.id.clone(),
                        json!(draft),
                        EvidenceValidity::Valid,
                    ));
                    state.record_node_result(node_result(
                        node.id.clone(),
                        NodeResultStatus::Success,
                        json!({"draft_type": "tool"}),
                        vec![evidence_id],
                        None,
                        None,
                        false,
                    ));
                }
                GraphNodeKind::SkillDraft => {
                    let draft = crate::skill_draft_spec(
                        &graph.artifact_contract,
                        input.user_request,
                        &node.id,
                    );
                    let evidence_id = format!("evidence-{}", state.evidence_pool.len() + 1);
                    state.add_draft(DraftRecord::Skill(draft.clone()));
                    state.add_evidence(evidence_record(
                        evidence_id.clone(),
                        EvidenceKind::DraftEvidence,
                        node.id.clone(),
                        json!(draft),
                        EvidenceValidity::Valid,
                    ));
                    state.record_node_result(node_result(
                        node.id.clone(),
                        NodeResultStatus::Success,
                        json!({"draft_type": "skill"}),
                        vec![evidence_id],
                        None,
                        None,
                        false,
                    ));
                }
                GraphNodeKind::Blocker => {
                    let code = if input.capability_map.dynamic_tool_policy.enabled {
                        GraphErrorCode::CapabilityMissing
                    } else {
                        GraphErrorCode::DynamicDisabled
                    };
                    let blocker = BlockerRecord {
                        code,
                        message:
                            "Required artifact capability is not executable in the current runtime."
                                .to_owned(),
                        source_node: node.id.clone(),
                    };
                    let evidence_id = format!("evidence-{}", state.evidence_pool.len() + 1);
                    state.add_evidence(evidence_record(
                        evidence_id.clone(),
                        EvidenceKind::BlockerEvidence,
                        node.id.clone(),
                        json!({
                            "code": graph_error_code_name(blocker.code),
                            "message": blocker.message,
                        }),
                        EvidenceValidity::Valid,
                    ));
                    state.add_blocker(blocker);
                    state.record_node_result(node_result(
                        node.id.clone(),
                        NodeResultStatus::Blocked,
                        json!({}),
                        vec![evidence_id],
                        Some(code),
                        Some(
                            "Required artifact capability is not executable in the current runtime."
                                .to_owned(),
                        ),
                        false,
                    ));
                }
                GraphNodeKind::ArtifactVerify => {
                    let decision = final_guard_decision(&state);
                    let evidence_id = format!("evidence-{}", state.evidence_pool.len() + 1);
                    state.add_evidence(evidence_record(
                        evidence_id.clone(),
                        EvidenceKind::VerificationEvidence,
                        node.id.clone(),
                        json!({
                            "outcome": final_guard_outcome_name(decision.outcome),
                            "reasons": decision.reasons,
                        }),
                        EvidenceValidity::Valid,
                    ));
                    state.record_node_result(node_result(
                        node.id.clone(),
                        NodeResultStatus::Success,
                        json!({"guard_outcome": final_guard_outcome_name(decision.outcome)}),
                        vec![evidence_id],
                        None,
                        None,
                        false,
                    ));
                }
                GraphNodeKind::Finalize => {
                    state.record_node_result(node_result(
                        node.id.clone(),
                        NodeResultStatus::Success,
                        json!({"final_guard": final_guard_outcome_name(final_guard_decision(&state).outcome)}),
                        Vec::new(),
                        None,
                        None,
                        false,
                    ));
                }
                GraphNodeKind::ToolCall | GraphNodeKind::Replan => {
                    state.record_node_result(node_result(
                        node.id.clone(),
                        NodeResultStatus::Skipped,
                        json!({"reason": "node kind is reserved for later MVP expansion"}),
                        Vec::new(),
                        None,
                        None,
                        false,
                    ));
                }
            }
        }

        let decision = final_guard_decision(&state);
        state.status = match decision.outcome {
            FinalGuardOutcome::FinalSuccess => ExecutionGraphStatus::Completed,
            FinalGuardOutcome::FinalDraft | FinalGuardOutcome::FinalBlocker => {
                ExecutionGraphStatus::Blocked
            }
            FinalGuardOutcome::FinalIncomplete => ExecutionGraphStatus::Failed,
        };
        Ok(ExecutionGraphRunOutput {
            state,
            research,
            web_research_result,
            validation,
        })
    }

    fn permission_request(&self, call: &ToolCall, tools: &[ToolDefinition]) -> PermissionRequest {
        let classification =
            classify_tool_call_with_patterns(call, tools, &self.config.denied_command_patterns);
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

    async fn emit_code_step_activity(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        state: &crate::CodeRunState,
        reasons: &[String],
    ) -> CoreResult<RuntimeEvent> {
        self.emit_run_activity(
            run_id,
            session_id,
            sequence,
            code_step_activity_payload(run_id, state, RunActivityStatus::Running, reasons),
        )
        .await
    }

    async fn emit_code_step_timeout_activity(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        state: &mut crate::CodeRunState,
        why_timeout: &str,
    ) -> CoreResult<RuntimeEvent> {
        let checkpoint = state.checkpoint();
        let detail = match crate::continuation_request(&checkpoint, why_timeout) {
            Ok(request) => {
                if state.remaining_budget.max_continuations_per_run > 0 {
                    state.remaining_budget.max_continuations_per_run -= 1;
                }
                state.status = crate::CodeRunStatus::RecoverableInterrupted;
                format!(
                    "continuation_ready stage={} completed={} evidence={} file_changes={} tests={} reason={}",
                    crate::code_stage_name(request.current_stage),
                    request.completed_steps.len(),
                    request.tool_evidence.len(),
                    request.file_changes.len(),
                    request.test_results.len(),
                    request.why_timeout,
                )
            }
            Err(blocker) => {
                state.status = crate::CodeRunStatus::Blocked;
                state.blockers.push(blocker.clone());
                format!("continuation_blocked {}", blocker.message)
            }
        };
        let diagnostics_reasons = vec![detail.clone()];
        self.emit_run_activity(
            run_id,
            session_id,
            sequence,
            RunActivityPayload {
                activity_id: code_step_activity_id(run_id),
                kind: RunActivityKind::Checkpoint,
                status: RunActivityStatus::Blocked,
                title: "Code StepRunner checkpoint".to_owned(),
                detail: Some(detail),
                target: Some(crate::code_stage_name(state.current_stage).to_owned()),
                visibility: RunActivityVisibility::Summary,
                evidence_event_ids: Vec::new(),
                tool_call_id: None,
                permission_request_id: None,
                duration_ms: None,
                diagnostics: Some(code_step_run_diagnostics(state, &diagnostics_reasons)),
            },
        )
        .await
    }

    async fn create_runtime_checkpoint(
        &self,
        request: RuntimeCheckpointRequest<'_>,
    ) -> CoreResult<Option<RuntimeEvent>> {
        let runtime_state = json!({
            "run_id": request.run_id.as_str(),
            "code_run": request.state,
        });
        let checkpoint_id = self
            .sessions
            .create_runtime_checkpoint(
                request.session_id.clone(),
                request.label.to_owned(),
                request.trigger.to_owned(),
                request.description.to_owned(),
                runtime_state,
            )
            .await?;
        let Some(checkpoint_id) = checkpoint_id else {
            return Ok(None);
        };
        let event = self
            .emit(
                request.run_id,
                request.session_id,
                request.sequence,
                EventPayload::CheckpointCreated(CheckpointCreatedPayload { checkpoint_id }),
            )
            .await?;
        self.emit_run_activity(
            request.run_id,
            request.session_id,
            request.sequence,
            RunActivityPayload {
                activity_id: format!(
                    "run:{}:checkpoint:{}",
                    request.run_id.as_str(),
                    event.sequence
                ),
                kind: RunActivityKind::Checkpoint,
                status: RunActivityStatus::Succeeded,
                title: "Checkpoint saved".to_owned(),
                detail: Some(request.description.to_owned()),
                target: Some(request.label.to_owned()),
                visibility: RunActivityVisibility::Debug,
                evidence_event_ids: vec![event.id.clone()],
                tool_call_id: None,
                permission_request_id: None,
                duration_ms: None,
                diagnostics: request
                    .state
                    .map(|state| code_step_run_diagnostics(state, &[request.trigger.to_owned()])),
            },
        )
        .await?;
        Ok(Some(event))
    }

    async fn execute_tool_call_with_hooks(
        &self,
        request: ToolExecutionRequest<'_>,
    ) -> CoreResult<ToolResult> {
        let pre_hook = self
            .run_tool_hooks(ToolHookRequest {
                run_id: request.run_id,
                session_id: request.session_id,
                project_root: request.project_root,
                sequence: &mut *request.sequence,
                phase: HookPhase::PreToolCall,
                call: request.call,
                result: None,
                cancellation: request.cancellation.clone(),
            })
            .await?;

        let result = if let Some(pre_hook) = pre_hook.filter(|summary| summary.failed > 0) {
            ToolResult::fail(format!(
                "pre_tool_call hook blocked tool '{}': {}",
                request.call.name, pre_hook.summary
            ))
        } else {
            self.tools
                .execute_cancellable(
                    ToolContext {
                        session_id: request.session_id.clone(),
                        project_root: request.project_root.to_owned(),
                    },
                    request.call.clone(),
                    request.cancellation.clone(),
                )
                .await
        };

        let post_hook = self
            .run_tool_hooks(ToolHookRequest {
                run_id: request.run_id,
                session_id: request.session_id,
                project_root: request.project_root,
                sequence: &mut *request.sequence,
                phase: HookPhase::PostToolCall,
                call: request.call,
                result: Some(&result),
                cancellation: request.cancellation,
            })
            .await?;
        Ok(merge_hook_metadata(result, post_hook))
    }

    async fn run_pre_response_hooks(&self, mut request: ResponseHookRequest<'_>) -> CoreResult<()> {
        let summary = self
            .run_response_hooks(HookPhase::PreResponse, &mut request)
            .await?;
        if let Some(summary) = summary.filter(|summary| summary.failed > 0) {
            let message = format!(
                "pre_response hook blocked final response: {}",
                summary.summary
            );
            let error_event = self
                .emit(
                    request.run_id,
                    request.session_id,
                    request.sequence,
                    EventPayload::Error(ErrorPayload {
                        error: message.clone(),
                        envelope: Some(ErrorEnvelope::new(ErrorCode::Runtime, message.clone())),
                    }),
                )
                .await?;
            self.emit_run_activity(
                request.run_id,
                request.session_id,
                request.sequence,
                terminal_activity(
                    request.run_id,
                    RunActivityStatus::Failed,
                    "Run failed",
                    &message,
                    vec![error_event.id.clone()],
                ),
            )
            .await?;
            return Err(CoreError::Runtime(message));
        }
        Ok(())
    }

    async fn run_response_hooks(
        &self,
        phase: HookPhase,
        request: &mut ResponseHookRequest<'_>,
    ) -> CoreResult<Option<HookRunSummary>> {
        let call = response_hook_call(request.message, request.finish_reason);
        self.run_tool_hooks(ToolHookRequest {
            run_id: request.run_id,
            session_id: request.session_id,
            project_root: request.project_root,
            sequence: request.sequence,
            phase,
            call: &call,
            result: None,
            cancellation: request.cancellation.clone(),
        })
        .await
    }

    async fn run_tool_hooks(
        &self,
        request: ToolHookRequest<'_>,
    ) -> CoreResult<Option<HookRunSummary>> {
        let hooks = match request.phase {
            HookPhase::PreToolCall => &self.config.hooks.pre_tool_call,
            HookPhase::PostToolCall => &self.config.hooks.post_tool_call,
            HookPhase::PreResponse => &self.config.hooks.pre_response,
            HookPhase::PostResponse => &self.config.hooks.post_response,
        };
        if hooks.is_empty() {
            return Ok(None);
        }

        let mut summaries = Vec::new();
        let mut failed = 0usize;
        for (index, hook) in hooks.iter().enumerate() {
            let hook_call = ToolCall {
                id: ToolCallId::new(),
                name: "run_command".to_owned(),
                arguments: json!({
                    "command": hook,
                    "shell": true,
                    "timeout": 10,
                    "cwd": ".",
                    "env": tool_hook_env(&request),
                }),
            };
            let start_event = self
                .emit(
                    request.run_id,
                    request.session_id,
                    request.sequence,
                    EventPayload::ToolCallStart(ToolCallStartPayload {
                        tool_call: hook_call.clone(),
                    }),
                )
                .await?;
            self.emit_run_activity(
                request.run_id,
                request.session_id,
                request.sequence,
                RunActivityPayload {
                    activity_id: format!(
                        "hook:{phase}:{}:{index}",
                        request.call.id.as_str(),
                        phase = hook_phase_name(request.phase)
                    ),
                    kind: RunActivityKind::Command,
                    status: RunActivityStatus::Running,
                    title: hook_activity_title(request.phase, RunActivityStatus::Running)
                        .to_owned(),
                    detail: Some(format!(
                        "{} hook for {}",
                        hook_phase_name(request.phase),
                        request.call.name
                    )),
                    target: Some(hook.clone()),
                    visibility: RunActivityVisibility::Debug,
                    evidence_event_ids: vec![start_event.id.clone()],
                    tool_call_id: Some(hook_call.id.clone()),
                    permission_request_id: None,
                    duration_ms: None,
                    diagnostics: None,
                },
            )
            .await?;
            let hook_result = self
                .tools
                .execute_cancellable(
                    ToolContext {
                        session_id: request.session_id.clone(),
                        project_root: request.project_root.to_owned(),
                    },
                    hook_call.clone(),
                    request.cancellation.clone(),
                )
                .await;
            let result_event = self
                .emit(
                    request.run_id,
                    request.session_id,
                    request.sequence,
                    EventPayload::ToolResult(ToolResultPayload {
                        tool_call_id: hook_call.id.clone(),
                        result: hook_result.clone(),
                    }),
                )
                .await?;
            self.emit_run_activity(
                request.run_id,
                request.session_id,
                request.sequence,
                RunActivityPayload {
                    activity_id: format!(
                        "hook:{phase}:{}:{index}",
                        request.call.id.as_str(),
                        phase = hook_phase_name(request.phase)
                    ),
                    kind: RunActivityKind::Command,
                    status: if hook_result.success {
                        RunActivityStatus::Succeeded
                    } else {
                        RunActivityStatus::Failed
                    },
                    title: hook_activity_title(
                        request.phase,
                        if hook_result.success {
                            RunActivityStatus::Succeeded
                        } else {
                            RunActivityStatus::Failed
                        },
                    )
                    .to_owned(),
                    detail: Some(trim_activity_detail(
                        hook_result
                            .error
                            .as_deref()
                            .unwrap_or(hook_result.output.as_str()),
                    )),
                    target: Some(hook.clone()),
                    visibility: RunActivityVisibility::Debug,
                    evidence_event_ids: vec![result_event.id.clone()],
                    tool_call_id: Some(hook_call.id.clone()),
                    permission_request_id: None,
                    duration_ms: None,
                    diagnostics: None,
                },
            )
            .await?;
            if !hook_result.success {
                failed += 1;
            }
            summaries.push(format!(
                "{}:{}",
                hook,
                if hook_result.success { "ok" } else { "failed" }
            ));
        }

        let summary = format!(
            "{} hooks for {} completed: {}",
            hook_phase_name(request.phase),
            request.call.name,
            summaries.join(", ")
        );
        let summary = if let Some(result) = request.result {
            format!("{}; tool_success={}", summary, result.success)
        } else {
            summary
        };
        Ok(Some(HookRunSummary {
            phase: request.phase,
            total: hooks.len(),
            failed,
            summary,
        }))
    }

    fn advance_code_step_state_after_tool(
        &self,
        state: &mut crate::CodeRunState,
        call: &ToolCall,
        result: &ToolResult,
    ) -> CoreResult<()> {
        let stage = code_stage_for_tool_call(call);
        if !code_step_tool_allowed(state.current_stage, call) {
            state.status = crate::CodeRunStatus::Blocked;
            state.blockers.push(crate::CodeBlocker {
                code: "stage_contract_violation".to_owned(),
                message: format!(
                    "tool '{}' is not allowed during {} stage",
                    call.name,
                    crate::code_stage_name(state.current_stage)
                ),
                source_stage: state.current_stage,
            });
            state
                .complete_stage(crate::CodeRunStage::Blocked)
                .map_err(CoreError::Runtime)?;
            return Ok(());
        }
        if !result.success {
            if matches!(stage, crate::CodeRunStage::Verify) {
                state.remaining_budget.max_verify_retries =
                    state.remaining_budget.max_verify_retries.saturating_sub(1);
                if state.remaining_budget.max_verify_retries == 0 {
                    state.status = crate::CodeRunStatus::Blocked;
                }
            }
            return Ok(());
        }
        if !result.file_changes.is_empty() {
            state.remaining_budget.max_edit_rounds =
                state.remaining_budget.max_edit_rounds.saturating_sub(1);
        }
        let next = if !result.file_changes.is_empty() {
            crate::CodeRunStage::Verify
        } else if result.command.is_some() {
            crate::CodeRunStage::SummarizeOrContinue
        } else {
            crate::CodeRunStage::PlanNextStep
        };
        if crate::can_code_stage_transition(state.current_stage, next) {
            state.complete_stage(next).map_err(CoreError::Runtime)?;
        }
        Ok(())
    }

    async fn emit_recoverable_status_for_model_error(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        error: &ModelError,
    ) -> CoreResult<()> {
        if !error.is_transient() {
            return Ok(());
        }
        let (summary, stage) = if matches!(error, ModelError::Timeout) {
            (
                "模型请求超时，已保留当前进度，可以继续执行。",
                "model_timeout",
            )
        } else {
            (
                "模型服务暂时不可用，已保留当前进度，可以继续执行。",
                "model_transient_error",
            )
        };
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::AgentStatus(AgentStatusPayload {
                phase: AgentStatusPhase::RecoverableInterrupted,
                summary: summary.to_owned(),
                recoverable: true,
                source: AgentStatusSource::ModelTimeout,
                stage: Some(stage.to_owned()),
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
        recoverable: bool,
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
                if recoverable {
                    RunActivityStatus::Blocked
                } else {
                    RunActivityStatus::Failed
                },
                if recoverable {
                    "Run interrupted, ready to continue"
                } else {
                    "Run interrupted"
                },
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

fn code_step_activity_id(run_id: &RunId) -> String {
    format!("run:{}:code_step_runner", run_id.as_str())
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
        diagnostics: None,
    }
}

fn code_step_activity_payload(
    run_id: &RunId,
    state: &crate::CodeRunState,
    status: RunActivityStatus,
    reasons: &[String],
) -> RunActivityPayload {
    let decision = crate::final_decision(state);
    RunActivityPayload {
        activity_id: code_step_activity_id(run_id),
        kind: RunActivityKind::Checkpoint,
        status,
        title: "Code StepRunner".to_owned(),
        detail: Some(trim_activity_detail(&format!(
            "stage={} status={} completed={} evidence={} file_changes={} tests={} continuations_left={} final={:?} reasons={}",
            crate::code_stage_name(state.current_stage),
            crate::code_status_name(state.status),
            state.completed_steps.len(),
            state.tool_evidence.len(),
            state.file_changes.len(),
            state.test_results.len(),
            state.remaining_budget.max_continuations_per_run,
            decision.outcome,
            reasons.join(",")
        ))),
        target: Some(crate::code_stage_name(state.current_stage).to_owned()),
        visibility: RunActivityVisibility::Summary,
        evidence_event_ids: Vec::new(),
        tool_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: Some(code_step_run_diagnostics(state, reasons)),
    }
}

fn code_step_run_diagnostics(state: &crate::CodeRunState, reasons: &[String]) -> RunDiagnostics {
    let decision = crate::final_decision(state);
    RunDiagnostics {
        stage: Some(crate::code_stage_name(state.current_stage).to_owned()),
        status: Some(crate::code_status_name(state.status).to_owned()),
        final_outcome: Some(format!("{:?}", decision.outcome)),
        recoverable: Some(matches!(
            state.status,
            crate::CodeRunStatus::Running | crate::CodeRunStatus::RecoverableInterrupted
        )),
        completed_steps: Some(state.completed_steps.len() as u64),
        evidence_count: Some(state.tool_evidence.len() as u64),
        file_change_count: Some(state.file_changes.len() as u64),
        test_result_count: Some(state.test_results.len() as u64),
        blocker_count: Some(state.blockers.len() as u64),
        continuations_left: Some(state.remaining_budget.max_continuations_per_run as u64),
        reasons: reasons.to_vec(),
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
        diagnostics: None,
    }
}

fn code_stage_for_tool_call(call: &ToolCall) -> crate::CodeRunStage {
    let normalized = normalize_tool_name(&call.name);
    let command = command_argument(&call.arguments);
    if !command.is_empty() || normalized.contains("run") || normalized.contains("command") {
        return crate::CodeRunStage::Verify;
    }
    if normalized.contains("write")
        || normalized.contains("edit")
        || normalized.contains("patch")
        || normalized.contains("apply")
    {
        return crate::CodeRunStage::Edit;
    }
    crate::CodeRunStage::Inspect
}

fn code_step_tool_allowed(stage: crate::CodeRunStage, call: &ToolCall) -> bool {
    let tool_stage = code_stage_for_tool_call(call);
    match stage {
        crate::CodeRunStage::Inspect => matches!(tool_stage, crate::CodeRunStage::Inspect),
        crate::CodeRunStage::PlanNextStep => matches!(
            tool_stage,
            crate::CodeRunStage::Inspect | crate::CodeRunStage::Edit | crate::CodeRunStage::Verify
        ),
        crate::CodeRunStage::Edit => matches!(
            tool_stage,
            crate::CodeRunStage::Edit | crate::CodeRunStage::Inspect
        ),
        crate::CodeRunStage::Verify => matches!(tool_stage, crate::CodeRunStage::Verify),
        crate::CodeRunStage::SummarizeOrContinue => matches!(
            tool_stage,
            crate::CodeRunStage::Inspect | crate::CodeRunStage::Verify
        ),
        crate::CodeRunStage::Blocked
        | crate::CodeRunStage::Completed
        | crate::CodeRunStage::Failed => false,
    }
}

fn stage_contract_violation_result(state: &mut crate::CodeRunState, call: &ToolCall) -> ToolResult {
    let source_stage = state.current_stage;
    let message = format!(
        "tool '{}' is not allowed during {} stage",
        call.name,
        crate::code_stage_name(source_stage)
    );
    state.status = crate::CodeRunStatus::Blocked;
    state.blockers.push(crate::CodeBlocker {
        code: "stage_contract_violation".to_owned(),
        message: message.clone(),
        source_stage,
    });
    if crate::can_code_stage_transition(source_stage, crate::CodeRunStage::Blocked) {
        let _ = state.complete_stage(crate::CodeRunStage::Blocked);
    } else {
        state.current_stage = crate::CodeRunStage::Blocked;
    }
    ToolResult {
        success: false,
        output: String::new(),
        error: Some(message),
        metadata: json!({"error_kind": "stage_contract_violation"}),
        command: None,
        file_changes: Vec::new(),
    }
}

fn hook_phase_name(phase: HookPhase) -> &'static str {
    match phase {
        HookPhase::PreToolCall => "pre_tool_call",
        HookPhase::PostToolCall => "post_tool_call",
        HookPhase::PreResponse => "pre_response",
        HookPhase::PostResponse => "post_response",
    }
}

fn response_hook_call(message: &Message, finish_reason: Option<&str>) -> ToolCall {
    ToolCall {
        id: ToolCallId::new(),
        name: "assistant_response".to_owned(),
        arguments: json!({
            "content": message.content.as_deref().unwrap_or_default(),
            "finish_reason": finish_reason,
        }),
    }
}

fn redacted_json_string<T: serde::Serialize>(value: &T) -> String {
    let mut value = serde_json::to_value(value).unwrap_or(Value::Null);
    redact_json(&mut value);
    serde_json::to_string(&value).unwrap_or_default()
}

fn tool_hook_env(request: &ToolHookRequest<'_>) -> Value {
    let mut env = serde_json::Map::new();
    env.insert(
        "OPEND_HOOK_PHASE".to_owned(),
        json!(hook_phase_name(request.phase)),
    );
    env.insert(
        "OPEND_HOOK_TOOL_NAME".to_owned(),
        json!(request.call.name.as_str()),
    );
    env.insert(
        "OPEND_HOOK_TOOL_CALL_ID".to_owned(),
        json!(request.call.id.as_str()),
    );
    env.insert(
        "OPEND_HOOK_TOOL_CALL".to_owned(),
        json!(redacted_json_string(request.call)),
    );
    if let Some(result) = request.result {
        env.insert(
            "OPEND_HOOK_TOOL_SUCCESS".to_owned(),
            json!(result.success.to_string()),
        );
        env.insert(
            "OPEND_HOOK_TOOL_RESULT".to_owned(),
            json!(redacted_json_string(result)),
        );
    }
    Value::Object(env)
}

fn hook_activity_title(phase: HookPhase, status: RunActivityStatus) -> &'static str {
    match (phase, status) {
        (HookPhase::PreToolCall, RunActivityStatus::Running) => "Pre-tool hook running",
        (HookPhase::PreToolCall, RunActivityStatus::Succeeded) => "Pre-tool hook passed",
        (HookPhase::PreToolCall, RunActivityStatus::Failed) => "Pre-tool hook failed",
        (HookPhase::PostToolCall, RunActivityStatus::Running) => "Post-tool hook running",
        (HookPhase::PostToolCall, RunActivityStatus::Succeeded) => "Post-tool hook passed",
        (HookPhase::PostToolCall, RunActivityStatus::Failed) => "Post-tool hook failed",
        (HookPhase::PreResponse, RunActivityStatus::Running) => "Pre-response hook running",
        (HookPhase::PreResponse, RunActivityStatus::Succeeded) => "Pre-response hook passed",
        (HookPhase::PreResponse, RunActivityStatus::Failed) => "Pre-response hook failed",
        (HookPhase::PostResponse, RunActivityStatus::Running) => "Post-response hook running",
        (HookPhase::PostResponse, RunActivityStatus::Succeeded) => "Post-response hook passed",
        (HookPhase::PostResponse, RunActivityStatus::Failed) => "Post-response hook failed",
        _ => "Tool hook",
    }
}

fn merge_hook_metadata(mut result: ToolResult, hook: Option<HookRunSummary>) -> ToolResult {
    let Some(hook) = hook else {
        return result;
    };
    let hook_json = json!({
        "phase": hook_phase_name(hook.phase),
        "total": hook.total,
        "failed": hook.failed,
        "summary": hook.summary,
    });
    if let Some(metadata) = result.metadata.as_object_mut() {
        metadata.insert("hook".to_owned(), hook_json);
    } else {
        result.metadata = json!({ "hook": hook_json });
    }
    if hook.failed > 0 && result.success {
        result.error = Some(format!("post_tool_call hook failed: {}", hook.summary));
    }
    result
}

fn semantic_progress_marker(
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

fn restored_code_run_state(
    session: &Session,
    run_id: &RunId,
    user_goal: &str,
) -> Option<crate::CodeRunState> {
    let value = session.runtime_state.get("code_run")?;
    if value.is_null() {
        return None;
    }
    let mut state = serde_json::from_value::<crate::CodeRunState>(value.clone()).ok()?;
    if !matches!(
        state.status,
        crate::CodeRunStatus::Running | crate::CodeRunStatus::RecoverableInterrupted
    ) {
        return None;
    }
    if matches!(
        state.current_stage,
        crate::CodeRunStage::Blocked | crate::CodeRunStage::Completed | crate::CodeRunStage::Failed
    ) {
        return None;
    }
    state.run_id = run_id.as_str().to_owned();
    if !user_goal.trim().is_empty() {
        state.user_goal = user_goal.to_owned();
    }
    state.status = crate::CodeRunStatus::Running;
    state.last_model_partial = Some(match state.last_model_partial {
        Some(previous) => format!("restored_checkpoint; previous_partial={previous}"),
        None => "restored_checkpoint".to_owned(),
    });
    Some(state)
}

fn code_step_restore_context_message(state: &crate::CodeRunState) -> Message {
    Message {
        role: MessageRole::System,
        content: Some(format!(
            "A recoverable code-task checkpoint was restored. Continue from stage={} with file_changes={}, verification_results={}, blockers={}, continuations_left={}. Do not repeat already recorded file mutations unless a new change is required.",
            crate::code_stage_name(state.current_stage),
            state.file_changes.len(),
            state.test_results.len(),
            state.blockers.len(),
            state.remaining_budget.max_continuations_per_run,
        )),
        reasoning_content: None,
        attachments: Vec::new(),
        tool_calls: Vec::new(),
        tool_call_id: None,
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
        diagnostics: None,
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
        "web_research"
            | "web_provider_status"
            | "web_search"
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
            | "web_source_open"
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
    let kind = tool_activity_kind(call);
    let target = match kind {
        RunActivityKind::FileRead | RunActivityKind::ProjectScan => path_argument(&call.arguments)
            .or_else(|| line_range_argument(&call.arguments))
            .map(|path| append_line_range(path, &call.arguments)),
        RunActivityKind::CodeSearch => search_target_argument(&call.arguments),
        RunActivityKind::FileEdit => result
            .and_then(|next| next.file_changes.first().map(|change| change.path.clone()))
            .or_else(|| path_argument(&call.arguments))
            .or_else(|| search_target_argument(&call.arguments)),
        RunActivityKind::Command | RunActivityKind::Verification => {
            let command = command_argument(&call.arguments);
            (!command.is_empty()).then_some(command)
        }
        RunActivityKind::WebSearch | RunActivityKind::WebRead => {
            web_target_argument(&call.arguments)
        }
        _ => path_argument(&call.arguments)
            .or_else(|| web_target_argument(&call.arguments))
            .or_else(|| search_target_argument(&call.arguments)),
    };
    target
        .filter(|text| !text.trim().is_empty())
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
        if let Some(command) = &result.command {
            return Some(trim_activity_detail(&command_activity_detail(
                &call.arguments,
                result,
                command,
            )));
        }
        if !result.success {
            if let Some(error) = &result.error {
                return Some(trim_activity_detail(error));
            }
            if !result.output.is_empty() {
                return Some("Tool failed; see execution details".to_owned());
            }
            return Some("Tool failed".to_owned());
        }
        if !result.file_changes.is_empty() {
            let paths = result
                .file_changes
                .iter()
                .take(3)
                .map(|change| change.path.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Some(trim_activity_detail(&format!(
                "{} file(s) changed{}",
                result.file_changes.len(),
                if paths.is_empty() {
                    String::new()
                } else {
                    format!(": {paths}")
                }
            )));
        }
    }
    tool_activity_target(call, result)
}

fn command_activity_detail(
    arguments: &Value,
    result: &ToolResult,
    command: &opend_protocol::CommandOutput,
) -> String {
    let mut parts = Vec::new();
    if let Some(cwd) = arguments
        .get("cwd")
        .and_then(Value::as_str)
        .or_else(|| result.metadata.get("cwd").and_then(Value::as_str))
    {
        parts.push(format!("cwd {cwd}"));
    }
    if let Some(code) = command.exit_code {
        parts.push(format!("exit {code}"));
    } else if command.timed_out {
        parts.push("timed out".to_owned());
    } else if result.success {
        parts.push("completed".to_owned());
    } else {
        parts.push("failed".to_owned());
    }
    if let Some(timeout) = result.metadata.get("timeout_secs").and_then(Value::as_u64) {
        parts.push(format!("timeout {timeout}s"));
    }
    if let Some(error) = result
        .error
        .as_deref()
        .filter(|error| !error.trim().is_empty())
    {
        parts.push(error.to_owned());
    }
    parts.join(", ")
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
    if let Some(context) = code_task_runtime_context(session) {
        messages.push(Message {
            role: MessageRole::System,
            content: Some(context),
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

fn code_task_runtime_context(session: &Session) -> Option<String> {
    let value = session.runtime_state.get("code_run")?;
    if value.is_null() {
        return None;
    }
    let state = serde_json::from_value::<crate::CodeRunState>(value.clone()).ok()?;
    let mut lines = vec![
        "Current code-task runtime state from the latest checkpoint.".to_owned(),
        format!("Stage: {}", crate::code_stage_name(state.current_stage)),
        format!("Status: {}", crate::code_status_name(state.status)),
        format!(
            "Evidence: file_changes={}, verification_results={}, blockers={}, tool_evidence={}, continuations_left={}",
            state.file_changes.len(),
            state.test_results.len(),
            state.blockers.len(),
            state.tool_evidence.len(),
            state.remaining_budget.max_continuations_per_run,
        ),
    ];
    let files = state
        .file_changes
        .iter()
        .rev()
        .take(5)
        .map(|change| change.path.as_str())
        .collect::<Vec<_>>();
    if !files.is_empty() {
        lines.push(format!("Recent changed files: {}", files.join(", ")));
    }
    if let Some(test) = state.test_results.last() {
        lines.push(format!(
            "Latest verification: {:?} `{}` - {}",
            test.outcome, test.command, test.summary
        ));
    }
    if let Some(blocker) = state.blockers.last() {
        lines.push(format!(
            "Latest blocker: {} - {}",
            blocker.code, blocker.message
        ));
    }
    if let Some(partial) = state
        .last_model_partial
        .as_deref()
        .filter(|partial| !partial.trim().is_empty())
    {
        lines.push(format!(
            "Last partial model output: {}",
            truncate_chars(partial, 240)
        ));
    }
    Some(lines.join("\n"))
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

fn code_step_followup_message(state: &crate::CodeRunState, reasons: &[String]) -> String {
    let reason = if reasons.is_empty() {
        "required code-task evidence is missing".to_owned()
    } else {
        reasons.join("; ")
    };
    let file_count = state.file_changes.len();
    let verify_count = state.test_results.len();
    let blocker_count = state.blockers.len();
    let suggestion = if file_count > 0 && verify_count == 0 {
        "Run the narrowest verification command now, such as the affected crate test, typecheck, or build command."
    } else if file_count == 0 {
        "Inspect the target file and apply the smallest file mutation before attempting verification."
    } else {
        "Continue with the next repair or verification step allowed by the current stage."
    };
    let commands = crate::suggested_verification_commands(state);
    let command_hint = if commands.is_empty() {
        String::new()
    } else {
        format!(" Suggested verification: {}.", commands.join(" | "))
    };
    format!(
        "The code-task execution contract is not complete yet: {reason}. Current stage={}, file_changes={file_count}, verification_results={verify_count}, blockers={blocker_count}. {suggestion}{command_hint} Only finish with plain text after verification evidence exists or a real blocker is recorded.",
        crate::code_stage_name(state.current_stage),
    )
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

fn tool_call_progress_narration_summary(completion: &ModelCompletion) -> Option<String> {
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
    first_line.chars().take(180).collect()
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

#[cfg(test)]
fn classify_tool_call(call: &ToolCall, tools: &[ToolDefinition]) -> PermissionClassification {
    classify_tool_call_with_patterns(call, tools, &[])
}

fn classify_tool_call_with_patterns(
    call: &ToolCall,
    tools: &[ToolDefinition],
    denied_command_patterns: &[String],
) -> PermissionClassification {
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
                if let Some(pattern) =
                    command_matches_denied_pattern(&command, denied_command_patterns)
                {
                    risk = PermissionRisk::Dangerous;
                    reason = Some(format!("dangerous command pattern: {pattern}"));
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

fn line_range_argument(arguments: &Value) -> Option<String> {
    let start = arguments
        .get("line_start")
        .or_else(|| arguments.get("start_line"))
        .or_else(|| arguments.get("offset"))
        .and_then(Value::as_u64);
    let end = arguments
        .get("line_end")
        .or_else(|| arguments.get("end_line"))
        .or_else(|| arguments.get("limit"))
        .and_then(Value::as_u64);
    match (start, end) {
        (Some(start), Some(end)) => Some(format!("lines {start}-{end}")),
        (Some(start), None) => Some(format!("line {start}")),
        (None, Some(end)) => Some(format!("lines 1-{end}")),
        (None, None) => None,
    }
}

fn append_line_range(path: String, arguments: &Value) -> String {
    match line_range_argument(arguments) {
        Some(range) if !path.contains(" line") => format!("{path} {range}"),
        _ => path,
    }
}

fn search_target_argument(arguments: &Value) -> Option<String> {
    let query = arguments
        .get("query")
        .and_then(Value::as_str)
        .or_else(|| arguments.get("pattern").and_then(Value::as_str))
        .or_else(|| arguments.get("regex").and_then(Value::as_str))
        .or_else(|| arguments.get("needle").and_then(Value::as_str));
    let scope = arguments
        .get("path")
        .and_then(Value::as_str)
        .or_else(|| arguments.get("scope").and_then(Value::as_str))
        .or_else(|| arguments.get("glob").and_then(Value::as_str));
    match (query, scope) {
        (Some(query), Some(scope)) => Some(format!("{query} in {scope}")),
        (Some(query), None) => Some(query.to_owned()),
        (None, Some(scope)) => Some(scope.to_owned()),
        (None, None) => None,
    }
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
    let default_patterns = [
        "rm -rf",
        "del /f",
        "rmdir /s",
        "format ",
        "mkfs",
        "dd if=",
        "git reset --hard",
        "git clean -fd",
        "shutdown",
    ];
    default_patterns
        .iter()
        .any(|pattern| command_matches_pattern(command, pattern))
}

fn command_matches_denied_pattern<'a>(command: &str, patterns: &'a [String]) -> Option<&'a str> {
    patterns
        .iter()
        .map(String::as_str)
        .find(|pattern| command_matches_pattern(command, pattern))
}

fn command_matches_pattern(command: &str, pattern: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    command
        .to_ascii_lowercase()
        .contains(&pattern.to_ascii_lowercase())
}

fn dynamic_factory_execution_allowed(
    tool_name: &str,
    task: &crate::TaskCompilation,
    policy: &DynamicToolPolicyInput,
) -> bool {
    if task.primary_goal != PrimaryGoal::Extend
        || !task.allow_dynamic_tool
        || !policy.enable_dynamic_tool_creation
    {
        return false;
    }
    is_dynamic_factory_tool_name(tool_name)
}

fn extend_cold_path_answer(
    task: &crate::TaskCompilation,
    research: Option<&crate::CapabilityResearchResult>,
    intent: Option<&crate::CompiledIntent>,
    web_research_result: Option<&ToolResult>,
    graph_state: Option<&ExecutionGraphState>,
    validation: Option<&GraphValidationResult>,
) -> String {
    let fallback_capability = intent
        .and_then(|intent| intent.requested_artifact.as_deref())
        .map(|artifact| artifact.replace(' ', "_"))
        .unwrap_or_else(|| {
            graph_state
                .map(|state| state.artifact_contract.artifact_type.clone())
                .unwrap_or_else(|| "unknown".to_owned())
        });
    let required_capability = research
        .map(|research| research.required_capability.as_str())
        .unwrap_or(fallback_capability.as_str());
    let support_status = research
        .map(|research| format!("{:?}", research.current_support))
        .unwrap_or_else(|| "Unknown".to_owned());
    let mut lines = vec![
        "我识别到这是能力缺口任务，不能把它当成普通方案回答。".to_owned(),
        format!("目标: {}", task.target.description),
        format!("缺失能力: {required_capability}"),
        format!("当前支持状态: {support_status}"),
    ];
    if let Some(state) = graph_state {
        lines.push(format!(
            "ExecutionGraph: status={:?}, current_node={}, completed={}, failed={}, evidence={}, drafts={}, blockers={}",
            state.status,
            state.current_node.as_deref().unwrap_or("none"),
            state.completed_nodes.len(),
            state.failed_nodes.len(),
            state.evidence_pool.len(),
            state.drafts.len(),
            state.blockers.len()
        ));
        lines.push(format!(
            "FinalGuard: {}",
            final_guard_outcome_name(final_guard_decision(state).outcome)
        ));
    }
    if let Some(validation) = validation {
        lines.push(format!(
            "GraphPolicyValidator: valid={}, resolved_tools={}, errors={}",
            validation.valid,
            validation.resolved_tools.len(),
            validation.errors.len()
        ));
    }
    if intent.is_some_and(|intent| intent.needs_web_research) {
        lines.push(
            "需要网络/资料研究: 是。当前先进入受控研究与草案路径，不伪造已经生成结果。".to_owned(),
        );
        match web_research_result {
            Some(result) if result.success => {
                let tool_name = result
                    .metadata
                    .get("tool")
                    .and_then(Value::as_str)
                    .unwrap_or("web_search");
                lines.push(format!(
                    "网络研究工具: 已执行 {tool_name}，结果只作为候选资料，仍需打开来源验证。"
                ));
            }
            Some(result) => {
                let reason = result
                    .error
                    .as_deref()
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or("web research failed");
                lines.push(format!("网络研究 blocker: {reason}"));
            }
            None => lines
                .push("网络研究 blocker: 当前没有可用 web_research/web_search 工具。".to_owned()),
        }
    }
    if intent.is_some_and(|intent| intent.needs_skill_draft) {
        lines.push(
            "建议生成 Skill 草案: 是。草案只能作为 run-scoped 研究结果，不能自动安装或启用。"
                .to_owned(),
        );
    }
    if intent.is_some_and(|intent| intent.needs_tool_draft) {
        lines.push(
            "建议生成 ToolDraft 草案: 是。草案必须经过用户确认、权限检查和验证后才能进入动态创建。"
                .to_owned(),
        );
    }
    if let Some(research) = research {
        if let Some(artifact) = &research.fallback_artifact {
            lines.push(format!("可先产出: {artifact}"));
        }
        if !research.available_options.is_empty() {
            lines.push("候选处理方式:".to_owned());
            for option in &research.available_options {
                lines.push(format!(
                    "- {} ({:?}): {}",
                    option.name, option.option_type, option.description
                ));
            }
        }
        lines.push(format!("下一步: {}", research.recommended_next_step));
        if !research.risks.is_empty() {
            lines.push(format!("风险: {}", research.risks.join("; ")));
        }
    }
    if let Some(state) = graph_state {
        if !state.blockers.is_empty() {
            lines.push("Blocker:".to_owned());
            for blocker in &state.blockers {
                lines.push(format!(
                    "- {}: {}",
                    graph_error_code_name(blocker.code),
                    blocker.message
                ));
            }
        }
    }
    lines.push("动态创建当前未执行: 需要配置允许、真实工具注册、权限确认和验证通过。".to_owned());
    lines.join("\n")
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
        ChangeId, CheckpointId, CommandOutput, FileChange, RuntimeEventType, TextDeltaPayload,
        ToolCallId, ToolCallInfo, ToolResult,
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

    struct IntentAwareMockModel {
        runs: Mutex<Vec<Vec<ModelEvent>>>,
    }

    #[async_trait]
    impl ModelProvider for IntentAwareMockModel {
        async fn stream_chat(
            &self,
            request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> opend_model::ModelResult<ModelEventStream> {
            if request.tools.is_empty()
                && request
                    .messages
                    .first()
                    .and_then(|message| message.content.as_deref())
                    .is_some_and(|content| content.contains("Intent Compiler"))
            {
                return Ok(Box::pin(stream::iter(vec![Ok(ModelEvent::Done(
                    completion(
                        r#"{"primary_goal":"extend","requested_artifact":"video generation","capability_gap":true,"needs_web_research":true,"needs_skill_draft":true,"needs_tool_draft":true,"allow_dynamic_tool_requested":true,"confidence":0.86,"evidence":["video generation needs unavailable capability"],"next_action":"research_capability_gap"}"#,
                        "stop",
                        Vec::new(),
                    ),
                ))])));
            }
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

    struct TimeoutModel;

    #[async_trait]
    impl ModelProvider for TimeoutModel {
        async fn stream_chat(
            &self,
            _request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> opend_model::ModelResult<ModelEventStream> {
            Err(ModelError::Timeout)
        }
    }

    #[derive(Default)]
    struct MockSessionStore {
        session: Mutex<Option<Session>>,
        events: Mutex<Vec<RuntimeEvent>>,
        runtime_checkpoints: Mutex<Vec<Value>>,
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

        async fn create_runtime_checkpoint(
            &self,
            id: SessionId,
            _label: String,
            _trigger: String,
            _description: String,
            runtime_state: Value,
        ) -> CoreResult<Option<CheckpointId>> {
            let mut session_guard = self.session.lock().unwrap();
            let session =
                session_guard.get_or_insert_with(|| session(id.as_str(), ".", "gpt-test"));
            session.runtime_state = runtime_state.clone();
            session.updated_at = Utc::now();
            let mut checkpoints = self.runtime_checkpoints.lock().unwrap();
            checkpoints.push(runtime_state);
            Ok(Some(CheckpointId::from(format!(
                "checkpoint-{}",
                checkpoints.len()
            ))))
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

    struct WebSearchTools;

    #[async_trait]
    impl ToolRegistry for WebSearchTools {
        fn list_tools(&self) -> Vec<ToolDefinition> {
            vec![ToolDefinition {
                name: "web_research".to_owned(),
                description: "Research the web".to_owned(),
                parameters_schema: json!({"type": "object"}),
                permission_level: opend_protocol::PermissionLevel::Read,
            }]
        }

        async fn execute(&self, _ctx: ToolContext, call: ToolCall) -> ToolResult {
            assert_eq!(call.name, "web_research");
            assert!(call.arguments.get("task").is_some());
            ToolResult {
                success: true,
                output:
                    "web research selected 1 source(s), 1 evidence item(s), stop_reason=completed"
                        .to_owned(),
                error: None,
                metadata: json!({
                    "tool": "web_research",
                    "sources": [
                        {
                            "source_id": "S1",
                            "title": "candidate",
                            "url": "https://example.com",
                            "evidence": [{"kind": "quote", "text": "example"}]
                        }
                    ]
                }),
                command: None,
                file_changes: Vec::new(),
            }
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

    struct ReadOnlyTools;

    #[async_trait]
    impl ToolRegistry for ReadOnlyTools {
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

    struct CodeWorkflowTools;

    #[async_trait]
    impl ToolRegistry for CodeWorkflowTools {
        fn list_tools(&self) -> Vec<ToolDefinition> {
            vec![
                ToolDefinition {
                    name: "read_file".to_owned(),
                    description: "Read a file".to_owned(),
                    parameters_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Read,
                },
                ToolDefinition {
                    name: "write_file".to_owned(),
                    description: "Write a file".to_owned(),
                    parameters_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Write,
                },
                ToolDefinition {
                    name: "run_command".to_owned(),
                    description: "Run a command".to_owned(),
                    parameters_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Execute,
                },
            ]
        }

        async fn execute(&self, _ctx: ToolContext, call: ToolCall) -> ToolResult {
            match call.name.as_str() {
                "read_file" => ToolResult::ok("fn main() {}"),
                "write_file" => ToolResult {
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
                },
                "run_command" => ToolResult {
                    success: true,
                    output: "test passed".to_owned(),
                    error: None,
                    metadata: Value::Null,
                    command: Some(CommandOutput {
                        stdout: "test passed".to_owned(),
                        stderr: String::new(),
                        exit_code: Some(0),
                        timed_out: false,
                        truncated: false,
                    }),
                    file_changes: Vec::new(),
                },
                name => ToolResult::fail(format!("unexpected tool: {name}")),
            }
        }
    }

    struct HookedTools {
        hook_success: bool,
        read_calls: Arc<Mutex<usize>>,
        write_calls: Arc<Mutex<usize>>,
    }

    #[async_trait]
    impl ToolRegistry for HookedTools {
        fn list_tools(&self) -> Vec<ToolDefinition> {
            vec![
                ToolDefinition {
                    name: "read_file".to_owned(),
                    description: "Read a file".to_owned(),
                    parameters_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Read,
                },
                ToolDefinition {
                    name: "write_file".to_owned(),
                    description: "Write a file".to_owned(),
                    parameters_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Write,
                },
                ToolDefinition {
                    name: "run_command".to_owned(),
                    description: "Run hook".to_owned(),
                    parameters_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Execute,
                },
            ]
        }

        async fn execute(&self, _ctx: ToolContext, call: ToolCall) -> ToolResult {
            match call.name.as_str() {
                "run_command" if self.hook_success => ToolResult::ok("hook ok"),
                "run_command" => ToolResult::fail("hook failed"),
                "read_file" => {
                    *self.read_calls.lock().unwrap() += 1;
                    ToolResult::ok("file contents")
                }
                "write_file" => {
                    *self.write_calls.lock().unwrap() += 1;
                    ToolResult {
                        success: true,
                        output: "wrote file".to_owned(),
                        error: None,
                        metadata: Value::Null,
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
                name => ToolResult::fail(format!("unexpected tool: {name}")),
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

    struct DynamicFactoryTools;

    #[async_trait]
    impl ToolRegistry for DynamicFactoryTools {
        fn list_tools(&self) -> Vec<ToolDefinition> {
            vec![
                ToolDefinition {
                    name: "read_file".to_owned(),
                    description: "Read a file".to_owned(),
                    parameters_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Read,
                },
                ToolDefinition {
                    name: "tool_discovery_analysis".to_owned(),
                    description: "Analyze tools".to_owned(),
                    parameters_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Read,
                },
                ToolDefinition {
                    name: "tool_factory_install".to_owned(),
                    description: "Install a generated tool".to_owned(),
                    parameters_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Execute,
                },
                ToolDefinition {
                    name: "tool_registry_invoke".to_owned(),
                    description: "Invoke a generated tool".to_owned(),
                    parameters_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Execute,
                },
            ]
        }

        async fn execute(&self, _ctx: ToolContext, _call: ToolCall) -> ToolResult {
            ToolResult::ok("ok")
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
    async fn run_agent_hides_dynamic_factory_tools_for_modify_requests() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                    "Blocked: no target file was provided.",
                    "stop",
                    Vec::new(),
                ))]]),
                requests: requests.clone(),
            }),
            session_store,
            Arc::new(DynamicFactoryTools),
            Arc::new(AllowPermissions),
            transport,
            RuntimeConfig {
                dynamic_tool_policy: DynamicToolPolicyInput {
                    enable_dynamic_tool_creation: true,
                    ..DynamicToolPolicyInput::default()
                },
                ..RuntimeConfig::default()
            },
        );

        runtime
            .run_agent(
                RunAgentRequest {
                    input: "implement a small code change".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let first_request = requests.lock().unwrap().first().cloned().unwrap();
        let tool_names = first_request
            .tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(tool_names, vec!["read_file"]);
    }

    #[tokio::test]
    async fn run_agent_rejects_spoofed_dynamic_factory_call_for_modify_requests() {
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
                            name: "tool_factory_install".to_owned(),
                            arguments: r#"{"task_description":"fix a bug"}"#.to_owned(),
                        }],
                    ))],
                    vec![ModelEvent::Done(completion(
                        "Blocked: dynamic tools are not available for this modify task.",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
            }),
            session_store,
            Arc::new(DynamicFactoryTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig {
                dynamic_tool_policy: DynamicToolPolicyInput {
                    enable_dynamic_tool_creation: true,
                    ..DynamicToolPolicyInput::default()
                },
                ..RuntimeConfig::default()
            },
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "implement a small code change".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        let events = transport.events.lock().unwrap();
        let failed_tool_result = events.iter().find_map(|event| match &event.payload {
            EventPayload::ToolResult(payload) => Some(&payload.result),
            _ => None,
        });
        assert!(failed_tool_result.is_some_and(|result| {
            !result.success
                && result
                    .error
                    .as_deref()
                    .is_some_and(|error| error.contains("does not exist"))
        }));
    }

    #[tokio::test]
    async fn run_agent_exposes_and_executes_dynamic_install_only_for_extend() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        "",
                        "tool_calls",
                        vec![ToolCallInfo {
                            id: ToolCallId::from("call-1"),
                            call_id: None,
                            name: "tool_factory_install".to_owned(),
                            arguments: r#"{"task_description":"create a tool for a not integrated external api"}"#.to_owned(),
                        }],
                    ))],
                    vec![ModelEvent::Done(completion(
                        "Dynamic tool draft was handled by the controlled path.",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: requests.clone(),
            }),
            session_store,
            Arc::new(DynamicFactoryTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig {
                dynamic_tool_policy: DynamicToolPolicyInput {
                    enable_dynamic_tool_creation: true,
                    ..DynamicToolPolicyInput::default()
                },
                ..RuntimeConfig::default()
            },
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "create a tool for a not integrated external api".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        let first_request = requests.lock().unwrap().first().cloned().unwrap();
        let tool_names = first_request
            .tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>();
        assert!(tool_names.contains(&"tool_factory_install"));
        let tool_result =
            transport
                .events
                .lock()
                .unwrap()
                .iter()
                .find_map(|event| match &event.payload {
                    EventPayload::ToolResult(payload) => Some(payload.result.clone()),
                    _ => None,
                });
        assert!(tool_result.is_some_and(|result| result.success));
    }

    #[tokio::test]
    async fn run_agent_handles_video_generation_as_cold_path_when_dynamic_disabled() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(IntentAwareMockModel {
                runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                    "This should not be used.",
                    "stop",
                    Vec::new(),
                ))]]),
            }),
            session_store.clone(),
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport,
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "我需要一个科比扣篮的视频，尽可能在像素级控制保证生成内容尽可能真实"
                        .to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("capability_gap"));
        let content = outcome
            .message
            .as_ref()
            .and_then(|message| message.content.as_deref())
            .unwrap_or_default();
        assert!(content.contains("能力缺口"));
        assert!(content.contains("video_generation"));
        assert!(content.contains("动态创建当前未执行"));
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(persisted.messages.len(), 2);
    }

    #[tokio::test]
    async fn run_agent_performs_web_research_for_extend_cold_path_when_available() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(IntentAwareMockModel {
                runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                    "This should not be used.",
                    "stop",
                    Vec::new(),
                ))]]),
            }),
            session_store.clone(),
            Arc::new(WebSearchTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "我需要一个科比扣篮的视频，尽可能真实".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let content = outcome
            .message
            .as_ref()
            .and_then(|message| message.content.as_deref())
            .unwrap_or_default();
        assert!(content.contains("网络研究工具: 已执行 web_research"));
        let saw_web_result = {
            let events = transport.events.lock().unwrap();
            events.iter().any(|event| {
                matches!(
                    &event.payload,
                    EventPayload::ToolResult(payload)
                        if payload.result.success
                            && payload.result.output.contains("web research selected")
                )
            })
        };
        assert!(saw_web_result);
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(persisted.messages.len(), 3);
    }

    #[tokio::test]
    async fn run_agent_rejects_modify_completion_without_tool_evidence() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        "I updated the file.",
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "I updated the file.",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: requests.clone(),
            }),
            session_store,
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let error = runtime
            .run_agent(
                RunAgentRequest {
                    input: "implement a small code change".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap_err();

        assert!(matches!(
            error,
            CoreError::Runtime(message)
                if message.contains("without structured tool evidence")
        ));
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].tool_choice, ToolChoice::Auto);
        assert_eq!(requests[1].tool_choice, ToolChoice::Required);
        let events = transport.events.lock().unwrap();
        assert_eq!(
            non_activity_event_types(&events).last(),
            Some(&RuntimeEventType::Error)
        );
    }

    #[tokio::test]
    async fn run_agent_accepts_modify_completion_after_write_evidence() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_tools(
            vec![
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-inspect"),
                        call_id: None,
                        name: "read_file".to_owned(),
                        arguments: r#"{"path":"src/main.rs"}"#.to_owned(),
                    }],
                ))],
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
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-verify"),
                        call_id: None,
                        name: "run_command".to_owned(),
                        arguments: r#"{"command":"cargo check -p opend-core"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "Updated src/main.rs.",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store,
            transport.clone(),
            RuntimeConfig::default(),
            Arc::new(CodeWorkflowTools),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "implement a small code change".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(event_types.contains(&RuntimeEventType::FileChange));
        assert_eq!(event_types.last(), Some(&RuntimeEventType::Done));
        let activities = events
            .iter()
            .filter_map(|event| match &event.payload {
                EventPayload::RunActivity(payload) => Some(payload),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(activities.iter().any(|activity| {
            activity.title == "Code StepRunner"
                && activity.detail.as_deref().is_some_and(|detail| {
                    detail.contains("file_changes=1") && detail.contains("tests=1")
                })
        }));
    }

    #[tokio::test]
    async fn successful_read_rounds_count_as_semantic_progress() {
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
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-2"),
                        call_id: None,
                        name: "read_file".to_owned(),
                        arguments: r#"{"path":"Cargo.toml"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-3"),
                        call_id: None,
                        name: "read_file".to_owned(),
                        arguments: r#"{"path":"crates/opend-core/src/internal.rs"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-4"),
                        call_id: None,
                        name: "read_file".to_owned(),
                        arguments: r#"{"path":"crates/opend-core/src/code_step_runner.rs"}"#
                            .to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "Inspected the requested files.",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store,
            transport.clone(),
            RuntimeConfig::default(),
            Arc::new(ReadOnlyTools),
        );

        runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert_eq!(event_types.last(), Some(&RuntimeEventType::Done));
        assert!(!event_types.contains(&RuntimeEventType::Error));
    }

    #[tokio::test]
    async fn code_step_checkpoints_capture_runtime_state() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_tools(
            vec![
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-read"),
                        call_id: None,
                        name: "read_file".to_owned(),
                        arguments: r#"{"path":"src/main.rs"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-write"),
                        call_id: None,
                        name: "write_file".to_owned(),
                        arguments: r#"{"path":"src/main.rs","content":"fn main() {}"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-test"),
                        call_id: None,
                        name: "run_command".to_owned(),
                        arguments: r#"{"command":"cargo test"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "Updated src/main.rs and cargo test passed.",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig::default(),
            Arc::new(CodeWorkflowTools),
        );

        runtime
            .run_agent(
                RunAgentRequest {
                    input: "fix src/main.rs and run cargo test".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let checkpoints = session_store.runtime_checkpoints.lock().unwrap();
        assert!(checkpoints.iter().any(|checkpoint| {
            checkpoint["code_run"]["current_stage"] == json!("verify")
                && checkpoint["code_run"]["file_changes"]
                    .as_array()
                    .is_some_and(|changes| !changes.is_empty())
        }));
        assert!(checkpoints.iter().any(|checkpoint| {
            checkpoint["code_run"]["current_stage"] == json!("summarize_or_continue")
                && checkpoint["code_run"]["test_results"]
                    .as_array()
                    .is_some_and(|results| !results.is_empty())
        }));

        let events = transport.events.lock().unwrap();
        assert!(non_activity_event_types(&events).contains(&RuntimeEventType::CheckpointCreated));
    }

    #[tokio::test]
    async fn pre_tool_hook_failure_blocks_actual_tool() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let read_calls = Arc::new(Mutex::new(0usize));
        let write_calls = Arc::new(Mutex::new(0usize));
        let runtime = runtime_with_tools(
            vec![
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-read"),
                        call_id: None,
                        name: "read_file".to_owned(),
                        arguments: r#"{"path":"README.md"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "Blocked: pre hook failed.",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store,
            transport.clone(),
            RuntimeConfig {
                hooks: RuntimeHookConfig {
                    pre_tool_call: vec!["check policy".to_owned()],
                    ..RuntimeHookConfig::default()
                },
                ..RuntimeConfig::default()
            },
            Arc::new(HookedTools {
                hook_success: false,
                read_calls: read_calls.clone(),
                write_calls: write_calls.clone(),
            }),
        );

        runtime
            .run_agent(
                RunAgentRequest {
                    input: "inspect README".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(*read_calls.lock().unwrap(), 0);
        assert_eq!(*write_calls.lock().unwrap(), 0);
        let events = transport.events.lock().unwrap();
        let blocked = events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::ToolResult(payload)
                    if !payload.result.success
                        && payload.result
                            .error
                            .as_deref()
                            .is_some_and(|error| error.contains("pre_tool_call hook blocked"))
            )
        });
        assert!(blocked);
    }

    #[tokio::test]
    async fn successful_pre_tool_hook_allows_actual_tool() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let read_calls = Arc::new(Mutex::new(0usize));
        let write_calls = Arc::new(Mutex::new(0usize));
        let runtime = runtime_with_tools(
            vec![
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-read"),
                        call_id: None,
                        name: "read_file".to_owned(),
                        arguments: r#"{"path":"README.md"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "README inspected.",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store,
            transport,
            RuntimeConfig {
                hooks: RuntimeHookConfig {
                    pre_tool_call: vec!["check policy".to_owned()],
                    ..RuntimeHookConfig::default()
                },
                ..RuntimeConfig::default()
            },
            Arc::new(HookedTools {
                hook_success: true,
                read_calls: read_calls.clone(),
                write_calls: write_calls.clone(),
            }),
        );

        runtime
            .run_agent(
                RunAgentRequest {
                    input: "inspect README".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(*read_calls.lock().unwrap(), 1);
        assert_eq!(*write_calls.lock().unwrap(), 0);
    }

    #[tokio::test]
    async fn pre_response_hook_failure_blocks_final_response() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_tools(
            vec![vec![ModelEvent::Done(completion(
                "Done.",
                "stop",
                Vec::new(),
            ))]],
            session_store,
            transport.clone(),
            RuntimeConfig {
                hooks: RuntimeHookConfig {
                    pre_response: vec!["check final response".to_owned()],
                    ..RuntimeHookConfig::default()
                },
                ..RuntimeConfig::default()
            },
            Arc::new(HookedTools {
                hook_success: false,
                read_calls: Arc::new(Mutex::new(0)),
                write_calls: Arc::new(Mutex::new(0)),
            }),
        );

        let error = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap_err();

        assert!(error
            .to_string()
            .contains("pre_response hook blocked final response"));
        let events = transport.events.lock().unwrap();
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::ToolCallStart(payload)
                    if payload.tool_call.name == "run_command"
                        && payload.tool_call.arguments["env"]["OPEND_HOOK_PHASE"]
                            == json!("pre_response")
                        && payload.tool_call.arguments["env"]["OPEND_HOOK_TOOL_NAME"]
                            == json!("assistant_response")
            )
        }));
        assert!(!events
            .iter()
            .any(|event| event.event_type == RuntimeEventType::Done));
    }

    #[tokio::test]
    async fn response_hook_payload_is_redacted_and_post_response_runs() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_tools(
            vec![vec![ModelEvent::Done(completion(
                "api_key=sk-secret123456789",
                "stop",
                Vec::new(),
            ))]],
            session_store,
            transport.clone(),
            RuntimeConfig {
                hooks: RuntimeHookConfig {
                    post_response: vec!["audit final response".to_owned()],
                    ..RuntimeHookConfig::default()
                },
                ..RuntimeConfig::default()
            },
            Arc::new(HookedTools {
                hook_success: true,
                read_calls: Arc::new(Mutex::new(0)),
                write_calls: Arc::new(Mutex::new(0)),
            }),
        );

        runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        let events = transport.events.lock().unwrap();
        let hook_call = events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::ToolCallStart(payload)
                    if payload.tool_call.name == "run_command"
                        && payload.tool_call.arguments["env"]["OPEND_HOOK_PHASE"]
                            == json!("post_response") =>
                {
                    Some(payload.tool_call.clone())
                }
                _ => None,
            })
            .expect("post_response hook command");
        let payload = hook_call.arguments["env"]["OPEND_HOOK_TOOL_CALL"]
            .as_str()
            .unwrap();
        assert!(payload.contains("[REDACTED]"));
        assert!(!payload.contains("sk-secret123456789"));
        assert!(events
            .iter()
            .any(|event| event.event_type == RuntimeEventType::Done));
    }

    #[tokio::test]
    async fn restored_code_step_state_blocks_out_of_stage_tool_before_execution() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let write_calls = Arc::new(Mutex::new(0usize));
        let mut code_state = crate::CodeRunState::new("old-run", "fix src/main.rs");
        code_state.current_stage = crate::CodeRunStage::Verify;
        code_state.status = crate::CodeRunStatus::RecoverableInterrupted;
        code_state.file_changes.push(crate::CodeFileChangeRecord {
            path: "src/main.rs".to_owned(),
            change_id: "change-1".to_owned(),
        });
        let mut restored = session("session-1", ".", "gpt-test");
        restored.runtime_state = json!({
            "run_id": "old-run",
            "code_run": code_state,
        });
        *session_store.session.lock().unwrap() = Some(restored);

        let runtime = runtime_with_tools(
            vec![
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-write"),
                        call_id: None,
                        name: "write_file".to_owned(),
                        arguments: r#"{"path":"src/main.rs","content":"fn main() {}"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "Blocked by the restored verification stage.",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store,
            transport.clone(),
            RuntimeConfig::default(),
            Arc::new(HookedTools {
                hook_success: true,
                read_calls: Arc::new(Mutex::new(0)),
                write_calls: write_calls.clone(),
            }),
        );

        runtime
            .run_agent(
                RunAgentRequest {
                    input: "continue".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(*write_calls.lock().unwrap(), 0);
        let events = transport.events.lock().unwrap();
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::ToolResult(payload)
                    if payload.result.metadata["error_kind"] == json!("stage_contract_violation")
            )
        }));
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::RunActivity(payload)
                    if payload.title == "Code StepRunner"
                        && payload.diagnostics.as_ref().is_some_and(|diagnostics| {
                            diagnostics
                                .reasons
                                .iter()
                                .any(|reason| reason == "checkpoint_restored")
                        })
            )
        }));
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::RunActivity(payload)
                    if payload.title == "Code StepRunner"
                        && payload
                            .diagnostics
                            .as_ref()
                            .is_some_and(|diagnostics| diagnostics.stage.as_deref() == Some("blocked")
                                && diagnostics.blocker_count == Some(1))
            )
        }));
    }

    #[tokio::test]
    async fn run_agent_emits_code_step_continuation_checkpoint_on_model_timeout() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(TimeoutModel),
            session_store,
            Arc::new(WritingTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "修复 apps/desktop-ui/src/App.tsx 的 bug 并跑测试".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert!(outcome.interrupted);
        let events = transport.events.lock().unwrap();
        let activities = events
            .iter()
            .filter_map(|event| match &event.payload {
                EventPayload::RunActivity(payload) => Some(payload),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(activities.iter().any(|activity| {
            activity.title == "Code StepRunner checkpoint"
                && activity
                    .detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("continuation_ready"))
        }));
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
    async fn run_agent_final_answer_guard_filters_internal_lines() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion(
                "Done\nEvidence checked\nVerification passed",
                "stop",
                Vec::new(),
            ))]],
            session_store.clone(),
            transport,
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(
            outcome.message.and_then(|message| message.content),
            Some("Done".to_owned())
        );
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(
            persisted.messages[1].message.content.as_deref(),
            Some("Done")
        );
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
        {
            let calls = calls.lock().unwrap();
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].arguments["command"], "npm --version");
        }
        let event_types = {
            let events = transport.events.lock().unwrap();
            non_activity_event_types(&events)
        };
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
    async fn run_agent_publishes_tool_call_progress_narration_as_status() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = runtime_with_tools(
            vec![
                vec![ModelEvent::Done(completion(
                    "I have confirmed the project layout, next I will run npm --version.",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-1"),
                        call_id: None,
                        name: "run_command".to_owned(),
                        arguments: r#"{"command":"npm --version"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "npm version: 10.0.0.",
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

        runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(calls.lock().unwrap().len(), 1);
        let events = transport.events.lock().unwrap();
        let narration = events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::AgentStatus(payload)
                    if payload.phase == AgentStatusPhase::ProgressNarration =>
                {
                    Some(payload.summary.as_str())
                }
                _ => None,
            })
            .expect("progress narration status");
        assert_eq!(
            narration,
            "I have confirmed the project layout, next I will run npm --version."
        );

        let status_index = events
            .iter()
            .position(|event| {
                matches!(
                    &event.payload,
                    EventPayload::AgentStatus(payload)
                        if payload.phase == AgentStatusPhase::ProgressNarration
                )
            })
            .unwrap();
        let tool_start_index = events
            .iter()
            .position(|event| event.event_type == RuntimeEventType::ToolCallStart)
            .unwrap();
        assert!(status_index < tool_start_index);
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
        let read_activity = persisted_events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::RunActivity(payload)
                    if payload.kind == RunActivityKind::FileRead
                        && payload.status == RunActivityStatus::Succeeded =>
                {
                    Some(payload)
                }
                _ => None,
            })
            .expect("read activity");
        assert_eq!(read_activity.target.as_deref(), Some("README.md"));
        assert_eq!(
            read_activity.tool_call_id.as_ref(),
            Some(&ToolCallId::from("call-1"))
        );
        assert!(!read_activity.evidence_event_ids.is_empty());
        assert!(!persisted_events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::RunActivity(payload)
                if payload.kind == RunActivityKind::Permission
        )));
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
        let permission_activity = events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::RunActivity(payload)
                    if payload.kind == RunActivityKind::Permission
                        && payload.status == RunActivityStatus::Blocked =>
                {
                    Some(payload)
                }
                _ => None,
            })
            .expect("blocked permission activity");
        assert_eq!(
            permission_activity.target.as_deref(),
            Some("read README.md")
        );
        assert!(permission_activity.permission_request_id.is_some());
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
        let edit_activity = events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::RunActivity(payload)
                    if payload.kind == RunActivityKind::FileEdit
                        && payload.status == RunActivityStatus::Succeeded =>
                {
                    Some(payload)
                }
                _ => None,
            })
            .expect("file edit activity");
        assert_eq!(edit_activity.target.as_deref(), Some("src/main.rs"));
        assert!(edit_activity
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("src/main.rs")));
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

    #[test]
    fn context_messages_include_code_task_runtime_state() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");
        let mut state = crate::CodeRunState::new("run-1", "fix src/main.rs");
        state.current_stage = crate::CodeRunStage::Verify;
        state.file_changes.push(crate::CodeFileChangeRecord {
            path: "src/main.rs".to_owned(),
            change_id: "change-1".to_owned(),
        });
        state.test_results.push(crate::CodeTestResult {
            command: "cargo test -p opend-core".to_owned(),
            outcome: crate::VerifyOutcome::FailedNeedRepair,
            summary: "compile error".to_owned(),
        });
        state.blockers.push(crate::CodeBlocker {
            code: "compile_error".to_owned(),
            message: "missing field".to_owned(),
            source_stage: crate::CodeRunStage::Verify,
        });
        session.runtime_state = json!({
            "run_id": "run-1",
            "code_run": state,
        });

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
        );

        let runtime_context = outcome
            .messages
            .iter()
            .find(|message| {
                message
                    .content
                    .as_deref()
                    .is_some_and(|content| content.contains("Current code-task runtime state"))
            })
            .expect("runtime state context message");
        let content = runtime_context.content.as_deref().unwrap();
        assert!(content.contains("Stage: verify"));
        assert!(content.contains("Recent changed files: src/main.rs"));
        assert!(content.contains("cargo test -p opend-core"));
        assert!(content.contains("Latest blocker: compile_error"));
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
    fn permission_request_uses_runtime_denied_command_patterns() {
        let tools = vec![ToolDefinition {
            name: "run_command".to_owned(),
            description: "Run".to_owned(),
            parameters_schema: json!({}),
            permission_level: opend_protocol::PermissionLevel::Execute,
        }];
        let call = ToolCall {
            id: ToolCallId::from("call-run"),
            name: "run_command".to_owned(),
            arguments: json!({"command": "danger --target repo", "shell": false}),
        };

        let default_classification = classify_tool_call(&call, &tools);
        assert_eq!(
            default_classification.risk,
            opend_protocol::PermissionRisk::Execute
        );

        let configured_classification =
            classify_tool_call_with_patterns(&call, &tools, &["danger".to_owned()]);
        assert_eq!(
            configured_classification.risk,
            opend_protocol::PermissionRisk::Dangerous
        );
        assert!(configured_classification.reason.unwrap().contains("danger"));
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

    #[test]
    fn code_step_stage_contract_rejects_out_of_stage_tools() {
        let read_call = ToolCall {
            id: ToolCallId::from("call-read"),
            name: "read_file".to_owned(),
            arguments: json!({"path": "src/main.rs"}),
        };
        let write_call = ToolCall {
            id: ToolCallId::from("call-write"),
            name: "write_file".to_owned(),
            arguments: json!({"path": "src/main.rs", "content": ""}),
        };
        let verify_call = ToolCall {
            id: ToolCallId::from("call-test"),
            name: "run_command".to_owned(),
            arguments: json!({"command": "cargo test"}),
        };

        assert!(code_step_tool_allowed(
            crate::CodeRunStage::Inspect,
            &read_call
        ));
        assert!(!code_step_tool_allowed(
            crate::CodeRunStage::Inspect,
            &write_call
        ));
        assert!(!code_step_tool_allowed(
            crate::CodeRunStage::Verify,
            &write_call
        ));
        assert!(code_step_tool_allowed(
            crate::CodeRunStage::Verify,
            &verify_call
        ));
        assert!(!code_step_tool_allowed(
            crate::CodeRunStage::Completed,
            &read_call
        ));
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
            runtime_state: Value::Null,
        }
    }
}
