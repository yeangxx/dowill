//! Runtime boundary traits and the first Rust agent loop.

use crate::{
    compile_task, completion_decision, deterministic_compiled_intent, evidence_record,
    final_guard_decision, final_guard_outcome_name, graph_error_code_name, guard_final_answer,
    is_dynamic_factory_tool_name, node_result, research_capability_gap,
    should_include_turn_context, should_use_intent_compiler, tool_draft_spec,
    tool_evidence_followup_message, validate_compiled_intent, validate_execution_graph,
    BlockerRecord, CapabilityMap, CapabilityResearchInput, CapabilityResearchResult,
    CapabilityRuntimeConfig, CompletionDecision, CompletionEvidence, DecisionEngine, DecisionInput,
    DraftRecord, DynamicToolPolicyInput, EvidenceKind, EvidenceValidity, ExecutionGraphPlanInput,
    ExecutionGraphRuntimeConfig, ExecutionGraphState, ExecutionGraphStatus, FinalGuardOutcome,
    GraphErrorCode, GraphNodeKind, GraphValidationInput, GraphValidationResult,
    IntentCompilationOutcome, IntentCompilerInput, NodeResultStatus, PrimaryGoal,
};
use async_trait::async_trait;
use chrono::Utc;
use futures_util::{
    future::{join_all, BoxFuture},
    FutureExt, StreamExt,
};
use opend_context::{
    ContextAssembler, ContextAssemblerOptions, ContextAssemblyRequest, ContextTrimStrategy,
};
use opend_credentials::{redact_json, redact_text};
use opend_model::{
    ModelCallContext, ModelCallPurpose, ModelCompletion, ModelError, ModelEvent, ModelGateway,
    ModelRequest, ToolChoice,
};
use opend_orchestration_engine::{
    blocker as orchestration_blocker, evidence_record as orchestration_evidence_record,
    final_decision as orchestration_final_decision, patch_proposal_from_preview,
    NodeExecutionResult, NodeExecutionStatus, OrchestrationBlocker, OrchestrationBlockerCode,
    OrchestrationEngine, OrchestrationEvidenceKind, OrchestrationFinalOutcome, OrchestrationInput,
    OrchestrationMode, OrchestrationPlan, OrchestrationRuntimeConfig, OrchestrationRuntimeMode,
    OrchestrationState, OrchestrationStatus, PatchProposalStatus, ScheduleParallelism, TaskNode,
    TaskNodeKind, WorkerKind, WorkerResult, WorkerResultStatus, WorkerSpec,
};
use opend_protocol::{
    path_risk_reason, Action, AgentStatusPayload, AgentStatusPhase, AgentStatusSource, ArtifactRef,
    AssistantMessageCompletedPayload, CancelledPayload, CheckpointCreatedPayload, CommandOutput,
    ContextCompactedPayload, CreateSession, DonePayload, EngineActionDefinition, EngineArtifact,
    EngineCall, EngineCallDeltaPayload, EngineCallFinishedPayload, EngineCallStartedPayload,
    EngineContext, EngineEffect, EngineResult, ErrorCode, ErrorEnvelope, ErrorPayload, EventId,
    EventPayload, FileChange, InterruptedPayload, Message, MessageAttachment, MessageRole,
    PermissionContext, PermissionDecision, PermissionDecisionRecord, PermissionLevel,
    PermissionMode, PermissionRequest, PermissionResolvedPayload, PermissionRisk,
    PermissionRuleScope, PlanApprovalRequestedPayload, PlanClarificationRequestedPayload,
    PlanStepStatusPayload, RemoteEndpoint, RemoteEventTransportKind, RequestId, RunActivityKind,
    RunActivityPayload, RunActivityStatus, RunActivityVisibility, RunDiagnostics, RunId, RunMode,
    RunStartedPayload, RuntimeEvent, Session, SessionId, SessionMessage, SessionQuery,
    SessionSummary, TaskPlan, TaskPlanCheckpointPolicy, TaskPlanClarification,
    TaskPlanClarificationItem, TaskPlanClarificationKind, TaskPlanClarificationOption,
    TaskPlanClarificationSubmitMode, TaskPlanLifecycleStatus, TaskPlanPayload, TaskPlanStatus,
    TaskPlanStep, TaskPlanStepKind, TaskPlanStepRisk, TaskRun, TaskRunPayload, TaskRunSource,
    TaskRunStatus, TaskRunStatusChangedPayload, TaskRunTerminalPayload, TextDeltaPayload,
    ToolCallId, ToolProviderKind, UsageUpdatedPayload,
};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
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

    async fn store_artifact(
        &self,
        _session_id: SessionId,
        _bytes: Vec<u8>,
        _mime_type: String,
        _preview: Option<String>,
        _origin: Option<String>,
        _trust: Option<String>,
    ) -> CoreResult<Option<ArtifactRef>> {
        Ok(None)
    }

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

pub use opend_engine::EngineRuntime as ToolRegistry;

#[async_trait]
pub trait ToolProvider: Send + Sync {
    fn provider_id(&self) -> &str;
    fn provider_kind(&self) -> ToolProviderKind;
    fn list_tools(&self) -> Vec<EngineActionDefinition>;
    async fn execute(&self, ctx: EngineContext, call: EngineCall) -> EngineResult;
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

        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            Vec::new()
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            EngineResult::fail(format!(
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
    pub run_mode: RunMode,
    pub max_iterations: usize,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    pub cost_ledger: CostLedger,
    pub context_options: ContextAssemblerOptions,
    pub dynamic_tool_policy: DynamicToolPolicyInput,
    pub capability_runtime: CapabilityRuntimeConfig,
    pub hooks: RuntimeHookConfig,
    pub denied_command_patterns: Vec<String>,
    pub event_budget: EventBudgetConfig,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeHookConfig {
    pub pre_engine_call: Vec<String>,
    pub post_engine_call: Vec<String>,
    pub pre_response: Vec<String>,
    pub post_response: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventBudgetConfig {
    pub inline_string_threshold_bytes: usize,
    pub argument_delta_threshold_bytes: usize,
    pub preview_bytes: usize,
    pub event_jsonl_max_bytes: usize,
}

impl Default for EventBudgetConfig {
    fn default() -> Self {
        Self {
            inline_string_threshold_bytes: EVENT_INLINE_STRING_LIMIT,
            argument_delta_threshold_bytes: TOOL_ARGUMENT_DELTA_LIMIT,
            preview_bytes: EVENT_PREVIEW_LIMIT,
            event_jsonl_max_bytes: 256 * 1024,
        }
    }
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
    "For large generated files or large replacement content, split the output across bounded append_file chunks instead of placing the entire artifact in one write_file argument. ",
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
const TOOL_ARGUMENT_REPAIR_RETRY_LIMIT: usize = 1;
const ENGINE_RESULT_OBSERVATION_LIMIT: usize = 6_000;
const EVENT_INLINE_STRING_LIMIT: usize = 64 * 1024;
const EVENT_PREVIEW_LIMIT: usize = 8 * 1024;
const TOOL_ARGUMENT_DELTA_LIMIT: usize = 16 * 1024;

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
            run_mode: RunMode::Auto,
            max_iterations: 100,
            temperature: None,
            max_tokens: None,
            cost_ledger: CostLedger::default(),
            context_options: ContextAssemblerOptions::default(),
            dynamic_tool_policy: DynamicToolPolicyInput::default(),
            capability_runtime: CapabilityRuntimeConfig::default(),
            hooks: RuntimeHookConfig::default(),
            denied_command_patterns: Vec::new(),
            event_budget: EventBudgetConfig::default(),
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
    model: Arc<dyn ModelGateway>,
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
    tools: &'a [EngineActionDefinition],
    sequence: &'a mut u64,
    cancellation: CancellationToken,
}

struct ExecutionGraphRunInput<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    project_root: &'a str,
    user_request: &'a str,
    task: &'a crate::TaskCompilation,
    tools: &'a [EngineActionDefinition],
    capability_map: &'a CapabilityMap,
    intent: Option<&'a crate::CompiledIntent>,
    sequence: &'a mut u64,
    cancellation: CancellationToken,
}

struct ExecutionGraphRunOutput {
    state: ExecutionGraphState,
    research: Option<CapabilityResearchResult>,
    web_research_result: Option<EngineResult>,
    validation: GraphValidationResult,
}

struct OrchestrationRunInput<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    project_root: &'a str,
    user_request: &'a str,
    task: &'a crate::TaskCompilation,
    runtime_decision: &'a crate::RuntimeDecision,
    tools: &'a [EngineActionDefinition],
    engine_descriptors: &'a [opend_engine::EngineDescriptor],
    registered_tools: &'a [opend_engine::RegisteredTool],
    model_name: &'a str,
    sequence: &'a mut u64,
    cancellation: CancellationToken,
}

#[derive(Clone)]
struct RunEventSequencer {
    sequence: Arc<tokio::sync::Mutex<u64>>,
}

impl RunEventSequencer {
    fn new(sequence: u64) -> Self {
        Self {
            sequence: Arc::new(tokio::sync::Mutex::new(sequence)),
        }
    }

    async fn sync_back(&self, sequence: &mut u64) {
        *sequence = *self.sequence.lock().await;
    }
}

struct WorkerRunContext<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    project_root: &'a str,
    user_request: &'a str,
    task: &'a crate::TaskCompilation,
    plan: &'a OrchestrationPlan,
    tools: &'a [EngineActionDefinition],
    worker: &'a WorkerSpec,
    model_name: &'a str,
    sequencer: &'a RunEventSequencer,
    cancellation: CancellationToken,
}

struct OrchestrationToolExecutionRequest<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    project_root: &'a str,
    sequencer: &'a RunEventSequencer,
    call: &'a EngineCall,
    allowed_tools: &'a [EngineActionDefinition],
    cancellation: CancellationToken,
}

struct OrchestrationCheckpointRequest<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    sequencer: &'a RunEventSequencer,
    label: &'a str,
    trigger: &'a str,
    description: &'a str,
    state: &'a OrchestrationState,
}

struct OrchestrationActivityRequest<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    sequencer: &'a RunEventSequencer,
    activity_id: &'a str,
    status: RunActivityStatus,
    title: &'a str,
    detail: Option<String>,
    target: Option<String>,
    diagnostics: RunDiagnostics,
}

#[derive(Clone, Debug)]
struct WorkerExecution {
    worker_result: WorkerResult,
    node_result: NodeExecutionResult,
    evidence: Vec<opend_orchestration_engine::OrchestrationEvidence>,
    blockers: Vec<OrchestrationBlocker>,
    patch_proposals: Vec<opend_orchestration_engine::PatchProposal>,
    final_text: Option<String>,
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
    call: &'a EngineCall,
    result: Option<&'a EngineResult>,
    cancellation: CancellationToken,
}

struct ToolExecutionRequest<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    project_root: &'a str,
    sequence: &'a mut u64,
    call: &'a EngineCall,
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

struct RunControlInput<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    user_request: &'a str,
    session: &'a Session,
    task: &'a crate::TaskCompilation,
    runtime_decision: &'a crate::RuntimeDecision,
    sequence: &'a mut u64,
    cancellation: CancellationToken,
}

struct RuntimeIntentCompileInput<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    user_request: &'a str,
    conversation_context: Option<&'a str>,
    baseline: &'a crate::TaskCompilation,
    tools: &'a [EngineActionDefinition],
    cancellation: CancellationToken,
}

#[derive(Clone, Copy)]
struct RunAgentOptions {
    append_user_message: bool,
    include_current_plan_context: bool,
}

struct FinishBlockedControlRunInput<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    sequence: &'a mut u64,
    finish_reason: &'a str,
    activity_title: &'a str,
}

#[derive(Clone)]
struct PlanBuildOptions {
    mode: RunMode,
    status: TaskPlanLifecycleStatus,
    approval_required: bool,
    run_id: Option<RunId>,
    revision: u64,
    clarification: Option<TaskPlanClarification>,
    planning_context: Option<String>,
}

#[derive(Clone, Copy)]
struct PlanModelContext<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PlanDeliverableKind {
    Document,
    Presentation,
}

struct DocumentPlanStepSpec {
    title: String,
    kind: TaskPlanStepKind,
    risk: TaskPlanStepRisk,
    expected_effects: Vec<String>,
    done_when: Vec<String>,
    checkpoint_policy: TaskPlanCheckpointPolicy,
}

#[derive(Clone, Debug)]
struct TaskPlanModelOutput {
    goal: Option<String>,
    summary: String,
    steps: Vec<TaskPlanModelStepOutput>,
}

#[derive(Clone, Debug)]
struct TaskPlanModelStepOutput {
    title: String,
    kind: Option<TaskPlanStepKind>,
    risk: Option<TaskPlanStepRisk>,
    target_refs: Vec<String>,
    allowed_tool_groups: Vec<String>,
    forbidden_tool_groups: Vec<String>,
    expected_effects: Vec<String>,
    checkpoint_policy: Option<TaskPlanCheckpointPolicy>,
    done_when: Vec<String>,
}

#[derive(Clone, Debug)]
struct TaskClarificationModelOutput {
    kind: TaskPlanClarificationKind,
    submit_mode: TaskPlanClarificationSubmitMode,
    question: String,
    options: Vec<TaskPlanClarificationOption>,
    items: Vec<TaskPlanClarificationItem>,
}

impl AgentRuntime {
    pub fn new(
        model: Arc<dyn ModelGateway>,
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
        self.run_agent_with_options(
            request,
            cancellation,
            RunAgentOptions {
                append_user_message: true,
                include_current_plan_context: false,
            },
        )
        .await
    }

    pub async fn resume_approved_plan(
        &self,
        request: RunAgentRequest,
        cancellation: CancellationToken,
    ) -> CoreResult<RunOutcome> {
        self.run_agent_with_options(
            request,
            cancellation,
            RunAgentOptions {
                append_user_message: false,
                include_current_plan_context: true,
            },
        )
        .await
    }

    async fn run_agent_with_options(
        &self,
        request: RunAgentRequest,
        cancellation: CancellationToken,
        options: RunAgentOptions,
    ) -> CoreResult<RunOutcome> {
        let run_id = request.run_id.clone().unwrap_or_default();
        let mut sequence = request.sequence_start.unwrap_or(1);
        let session = self
            .sessions
            .load_session(request.session_id.clone())
            .await?;
        let explicit_execution_plan = executable_plan_for_run(&session, &run_id).cloned();
        let current_context_run_id = options.include_current_plan_context.then_some(&run_id);
        let context = build_context_messages(
            &request.project_root,
            &session,
            &self.config.context_options,
            current_context_run_id,
        );
        let mut messages = context.messages;
        let user_message = Message {
            role: MessageRole::User,
            content: Some(request.input.clone()),
            reasoning_content: None,
            attachments: request.attachments.clone(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        };
        messages.push(user_message.clone());
        resolve_message_attachment_paths(&mut messages, self.sessions.as_ref());
        if options.append_user_message {
            self.sessions
                .append_message(
                    request.session_id.clone(),
                    session_message(redacted_message(user_message)),
                )
                .await?;
        }
        let restored_code_task_goal = restored_code_task_goal_for_run(&session, &run_id);
        let continued_task_goal = continuation_task_goal_for_run(&session, &run_id, &request.input);
        let task_request = restored_code_task_goal
            .or(continued_task_goal.as_deref())
            .unwrap_or(&request.input);
        let baseline_task_compilation = compile_task(task_request);
        let available_tools = self.tools.list_tools();
        let intent_user_request =
            if restored_code_task_goal.is_some() || continued_task_goal.is_some() {
                task_request
            } else {
                request.input.as_str()
            };
        let turn_context_candidate = if options.include_current_plan_context {
            None
        } else {
            turn_intent_context_for_run(&session, &run_id)
        };
        let turn_context = turn_context_candidate.filter(|context| {
            should_include_turn_context(&IntentCompilerInput {
                user_request: intent_user_request,
                conversation_context: Some(context.as_str()),
                baseline: &baseline_task_compilation,
                tools: &available_tools,
                dynamic_policy: &self.config.dynamic_tool_policy,
            })
        });
        let intent_outcome = self
            .compile_runtime_intent(RuntimeIntentCompileInput {
                run_id: &run_id,
                session_id: &request.session_id,
                user_request: intent_user_request,
                conversation_context: turn_context.as_deref(),
                baseline: &baseline_task_compilation,
                tools: &available_tools,
                cancellation: cancellation.clone(),
            })
            .await;
        let task_compilation = intent_outcome.task;
        let engine_descriptors = self.tools.engine_descriptors();
        let registered_tools = self.tools.registered_tools();
        let mut completion_evidence = CompletionEvidence::default();
        let runtime_decision = DecisionEngine::new().decide_runtime(DecisionInput {
            user_request: task_request,
            task: &task_compilation,
            tools: &available_tools,
            engine_descriptors: &engine_descriptors,
            registered_tools: &registered_tools,
            dynamic_policy: &self.config.dynamic_tool_policy,
            project_root: Some(std::path::Path::new(&request.project_root)),
            intent: intent_outcome.intent.as_ref(),
            evidence: &completion_evidence,
        });
        let capability_map = runtime_decision.capability_map.clone();
        let tool_exposure = runtime_decision.tool_exposure.clone();
        let exposed_tools = if explicit_execution_plan.is_some()
            && task_compilation.primary_goal == PrimaryGoal::Extend
        {
            tool_exposure.tools
        } else if explicit_execution_plan.is_some() || restored_code_task_goal.is_some() {
            plan_execution_exposed_tools(&available_tools)
        } else {
            tool_exposure.tools
        };
        let mut tool_evidence_retries = 0usize;
        let mut code_step_evidence_retries = 0usize;
        let mut code_step_state: Option<crate::CodeRunState> = None;
        let restored_code_step_state = restored_code_run_state(&session, &run_id, &request.input);
        let current_run_plan = explicit_execution_plan.as_ref().or_else(|| {
            session.plan.as_ref().filter(|plan| {
                current_context_run_id.is_some_and(|context_run_id| {
                    task_plan_is_current_for_run(plan, context_run_id)
                })
            })
        });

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
        self.emit(
            &run_id,
            &request.session_id,
            &mut sequence,
            EventPayload::TaskRunCreated(TaskRunPayload {
                run: TaskRun {
                    id: run_id.clone(),
                    session_id: request.session_id.clone(),
                    mode: self.config.run_mode,
                    status: TaskRunStatus::Classifying,
                    source: TaskRunSource::Runtime,
                    active_plan_id: current_run_plan.map(|plan| plan.id.clone()),
                    approvals: current_run_plan
                        .map(|plan| plan.approvals.clone())
                        .unwrap_or_default(),
                    created_at: Utc::now(),
                    updated_at: Utc::now(),
                },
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
                engine_call_id: None,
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

        if let Some(outcome) = self
            .apply_run_control(RunControlInput {
                run_id: &run_id,
                session_id: &request.session_id,
                user_request: task_request,
                session: &session,
                task: &task_compilation,
                runtime_decision: &runtime_decision,
                sequence: &mut sequence,
                cancellation: cancellation.clone(),
            })
            .await?
        {
            return Ok(outcome);
        }

        let orchestration_config = self.orchestration_runtime_config();
        if orchestration_config.enabled_for_multi_worker() {
            let orchestration_plan = OrchestrationEngine::new().plan(OrchestrationInput {
                user_request: task_request,
                task: &task_compilation,
                runtime_decision: &runtime_decision,
                tools: &available_tools,
                engine_descriptors: &engine_descriptors,
                registered_tools: &registered_tools,
                dynamic_policy: &self.config.dynamic_tool_policy,
                runtime_config: orchestration_config,
            });
            if orchestration_plan.mode == OrchestrationMode::MultiWorker {
                return self
                    .run_orchestration_graph(OrchestrationRunInput {
                        run_id: &run_id,
                        session_id: &request.session_id,
                        project_root: &request.project_root,
                        user_request: task_request,
                        task: &task_compilation,
                        runtime_decision: &runtime_decision,
                        tools: &available_tools,
                        engine_descriptors: &engine_descriptors,
                        registered_tools: &registered_tools,
                        model_name: &session.model_name,
                        sequence: &mut sequence,
                        cancellation: cancellation.clone(),
                    })
                    .await;
            }
        }

        let graph_trigger = runtime_decision.execution_graph;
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
                    user_request: task_request,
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
                engine_call_id: None,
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
                    engine_call_id: None,
                    permission_request_id: None,
                    duration_ms: None,
                    diagnostics: None,
                },
            )
            .await?;
            self.complete_task_plan_if_running(
                &run_id,
                &request.session_id,
                &mut sequence,
                crate::run_control::PlanVerificationEvidence {
                    has_tool_evidence: true,
                    has_mutation_evidence: true,
                    final_response: Some(content.clone()),
                    notes: vec!["capability_gap_path_completed".to_owned()],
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

        let step_trigger = runtime_decision.code_step;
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
            let mut state = crate::CodeRunState::new(run_id.as_str(), task_request);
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
        let mut tool_argument_repair_retries = 0usize;
        let mut tool_argument_repair_pending = false;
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
                self.cancel_task_run_if_active(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    "cancelled before model request",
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

            let plan_step_context = self
                .current_plan_step_context(&run_id, &request.session_id)
                .await?;
            let controller = crate::run_control::RunController::default();
            if let Some(outcome) = self
                .block_current_plan_clarification_step_if_needed(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    plan_step_context.as_ref(),
                    cancellation.clone(),
                )
                .await?
            {
                return Ok(outcome);
            }
            let round_exposed_tools =
                controller.filter_tools_for_step(&exposed_tools, plan_step_context.as_ref());
            let round_messages =
                messages_with_plan_step_context(&messages, plan_step_context.as_ref(), &controller);
            let plan_step_requires_tool = plan_step_context.as_ref().is_some_and(|context| {
                controller.step_requires_tool_execution(context) && !round_exposed_tools.is_empty()
            });
            let model_request = ModelRequest {
                messages: round_messages,
                tools: round_exposed_tools.clone(),
                temperature: self.config.temperature,
                max_tokens: self.config.max_tokens,
                tool_choice: if progress_narration_retries > 0
                    || tool_evidence_retries > 0
                    || code_step_evidence_retries > 0
                    || tool_argument_repair_pending
                    || plan_step_requires_tool
                {
                    ToolChoice::Required
                } else {
                    ToolChoice::Auto
                },
            };
            let mut stream = match self
                .model
                .stream_model(
                    ModelCallContext::new(
                        request.session_id.clone(),
                        run_id.clone(),
                        "opend-core::agent_runtime",
                        ModelCallPurpose::AgentTurn,
                    ),
                    model_request,
                    cancellation.clone(),
                )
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
            let suppress_text_delta_for_plan_clarification = plan_step_context
                .as_ref()
                .is_some_and(|context| context.kind == TaskPlanStepKind::Clarify);
            let mut tool_argument_delta_budget = ToolArgumentDeltaBudget::new(
                self.config.event_budget.argument_delta_threshold_bytes,
            );
            while let Some(event) = stream.next().await {
                match event {
                    Ok(ModelEvent::TextDelta(text)) => {
                        if text.is_empty() {
                            continue;
                        }
                        round_text.push_str(&text);
                        if suppress_text_delta_for_plan_clarification {
                            continue;
                        }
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
                        let arguments_delta =
                            tool_argument_delta_budget.filter(delta.index, delta.arguments_delta);
                        self.emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::EngineCallDelta(EngineCallDeltaPayload {
                                index: delta.index,
                                id: delta.id,
                                name_delta: delta.name_delta,
                                arguments_delta,
                            }),
                        )
                        .await?;
                    }
                    Ok(ModelEvent::ToolCallCompleted(tool_call)) => {
                        let arguments = if tool_call.arguments.trim().is_empty() {
                            json!({})
                        } else {
                            serde_json::from_str(&tool_call.arguments).unwrap_or_else(
                                |_| json!({ "raw_arguments": tool_call.arguments.clone() }),
                            )
                        };
                        self.emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::EngineCallStarted(EngineCallStartedPayload {
                                engine_call: EngineCall {
                                    id: tool_call.id,
                                    name: tool_call.name,
                                    arguments,
                                },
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
            let tool_calls = match completion.tool_calls_as_calls() {
                Ok(tool_calls) => tool_calls,
                Err(error) => {
                    let detail =
                        model_completion_error_detail(&error, &completion, self.config.max_tokens);
                    if tool_argument_error_is_recoverable(
                        &error,
                        &completion,
                        self.config.max_tokens,
                    ) && tool_argument_repair_retries < TOOL_ARGUMENT_REPAIR_RETRY_LIMIT
                    {
                        tool_argument_repair_retries += 1;
                        tool_argument_repair_pending = true;
                        self.emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::AgentStatus(AgentStatusPayload {
                                phase: AgentStatusPhase::RecoverableInterrupted,
                                summary: "Model tool arguments were truncated; retrying with chunked file writes."
                                    .to_owned(),
                                recoverable: true,
                                source: AgentStatusSource::Runtime,
                                stage: Some("tool_argument_repair".to_owned()),
                                run_id: Some(run_id.clone()),
                                session_id: Some(request.session_id.clone()),
                                elapsed_ms: None,
                                details: Some(trim_activity_detail(&detail)),
                            }),
                        )
                        .await?;
                        messages.push(tool_argument_repair_followup_message(&detail));
                        continue 'run;
                    }
                    let message = CoreError::Model(detail.clone()).to_string();
                    let error_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::Error(ErrorPayload {
                                error: message.clone(),
                                envelope: Some(ErrorEnvelope::new(
                                    ErrorCode::Model,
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
                    return Err(CoreError::Model(detail));
                }
            };
            tool_argument_repair_pending = false;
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
                            engine_call_id: None,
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
                                engine_call_id: None,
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
                if let Some(outcome) = self
                    .block_plan_clarification_response_if_needed(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        plan_step_context.as_ref(),
                        &final_message,
                        &round_text,
                    )
                    .await?
                {
                    return Ok(outcome);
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
                        engine_call_id: None,
                        permission_request_id: None,
                        duration_ms: None,
                        diagnostics: None,
                    },
                )
                .await?;
                self.complete_task_plan_if_running(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    crate::run_control::PlanVerificationEvidence {
                        has_tool_evidence: completion_evidence.successful_tool_calls > 0,
                        has_mutation_evidence: completion_evidence.has_modify_evidence(),
                        final_response: final_message.content.clone(),
                        notes: vec!["final_response_ready".to_owned()],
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
                round_exposed_tools.iter().map(|t| t.name.clone()).collect();
            let mut validated_calls: Vec<EngineCall> = Vec::new();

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
                            EventPayload::EngineCallStarted(EngineCallStartedPayload {
                                engine_call: call.clone(),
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
                    let result = EngineResult::fail(&error_msg);
                    let result_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::EngineCallFinished(EngineCallFinishedPayload {
                                engine_call_id: call.id.clone(),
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
                        engine_call_id: Some(call.id.clone()),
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
                            EventPayload::EngineCallStarted(EngineCallStartedPayload {
                                engine_call: call.clone(),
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
                    let result = EngineResult::fail(&error_msg);
                    let result_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::EngineCallFinished(EngineCallFinishedPayload {
                                engine_call_id: call.id.clone(),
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
                        engine_call_id: Some(call.id.clone()),
                    };
                    messages.push(tool_message.clone());
                    self.sessions
                        .append_message(
                            request.session_id.clone(),
                            session_message(redacted_message(tool_message)),
                        )
                        .await?;
                    if plan_step_context.is_some()
                        && exposed_tools.iter().any(|tool| tool.name == call.name)
                    {
                        let message =
                            format!("tool '{}' is not allowed for current plan step", call.name);
                        self.fail_task_run_if_active(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            message,
                        )
                        .await?;
                        return Err(CoreError::ToolNotFound(call.name));
                    }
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
                            EventPayload::EngineCallStarted(EngineCallStartedPayload {
                                engine_call: call.clone(),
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
                    let result = EngineResult::fail(&error_msg);
                    let result_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::EngineCallFinished(EngineCallFinishedPayload {
                                engine_call_id: call.id.clone(),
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
                        engine_call_id: Some(call.id.clone()),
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
                        EventPayload::EngineCallStarted(EngineCallStartedPayload {
                            engine_call: call.clone(),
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

                let plan_step_context = self
                    .current_plan_step_context(&run_id, &request.session_id)
                    .await?;
                let permission_request = self.permission_request(
                    &call,
                    &round_exposed_tools,
                    plan_step_context.as_ref(),
                );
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
                    self.fail_task_run_if_active(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        error_msg,
                    )
                    .await?;
                    return Err(CoreError::PermissionDenied(call.name));
                }

                let call_permission_level = round_exposed_tools
                    .iter()
                    .find(|t| t.name == call.name)
                    .map(|t| t.permission_level.clone())
                    .unwrap_or(PermissionLevel::Write);
                if let Some(step) = plan_step_context.as_ref() {
                    if step.checkpoint_policy == TaskPlanCheckpointPolicy::RequiredBefore
                        && call_permission_level != PermissionLevel::Read
                    {
                        self.create_runtime_checkpoint(RuntimeCheckpointRequest {
                            run_id: &run_id,
                            session_id: &request.session_id,
                            sequence: &mut sequence,
                            label: "plan step checkpoint",
                            trigger: "plan_step_required_before",
                            description: "before mutation in checkpoint-required plan step",
                            state: code_step_state.as_ref(),
                        })
                        .await?;
                    }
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
                if cancellation.is_cancelled() && result.is_failure() {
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
                        EventPayload::EngineCallFinished(EngineCallFinishedPayload {
                            engine_call_id: call.id.clone(),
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
                        if result.is_success() {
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
                    let tool_definition = round_exposed_tools
                        .iter()
                        .find(|tool| tool.name == call.name);
                    let stage = code_stage_for_tool_call(&call);
                    if !stage_contract_blocked {
                        state.record_tool_result(stage, &call.name, tool_definition, &result);
                        self.advance_code_step_state_after_tool(state, &call, &result)?;
                    }
                    let (label, trigger, description) = if !result.file_changes().is_empty() {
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
                // Record tool call in history for pattern detection
                tool_call_history.record(
                    call.name.clone(),
                    call.arguments.clone(),
                    result.is_success(),
                    call_permission_level.clone(),
                );
                completion_evidence.record_tool_result(&call, &round_exposed_tools, &result);
                if result.is_success() {
                    self.advance_plan_step_after_tool(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        &call,
                        &call_permission_level,
                        &result,
                    )
                    .await?;
                }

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
                    content: Some(engine_result_for_model(&result)),
                    reasoning_content: None,
                    attachments: Vec::new(),
                    tool_calls: Vec::new(),
                    engine_call_id: Some(ToolCallId::from(correlation_id.clone())),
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
        self.fail_task_run_if_active(
            &run_id,
            &request.session_id,
            &mut sequence,
            error_message.clone(),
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

    async fn apply_run_control(
        &self,
        input: RunControlInput<'_>,
    ) -> CoreResult<Option<RunOutcome>> {
        let controller = crate::run_control::RunController::default();
        match controller.decide(crate::run_control::PlanningControlInput {
            run_mode: self.config.run_mode,
            run_id: input.run_id,
            session: input.session,
            user_request: input.user_request,
            task: input.task,
            runtime_decision: input.runtime_decision,
        }) {
            crate::run_control::PlanningControlAction::ContinueDirect => Ok(None),
            crate::run_control::PlanningControlAction::ContinueApproved(plan) => {
                let (_running, payloads) =
                    controller.approved_execution_payloads(input.run_id, plan);
                for payload in payloads {
                    self.emit(input.run_id, input.session_id, input.sequence, payload)
                        .await?;
                }
                Ok(None)
            }
            crate::run_control::PlanningControlAction::AskClarification(subject) => {
                match controller.replan_readiness(input.session, input.run_id, subject.revision) {
                    crate::run_control::ReplanReadiness::BudgetExhausted { message } => {
                        self.emit(
                            input.run_id,
                            input.session_id,
                            input.sequence,
                            EventPayload::TaskRunStatusChanged(TaskRunStatusChangedPayload {
                                run_id: input.run_id.clone(),
                                previous_status: TaskRunStatus::Planning,
                                status: TaskRunStatus::Blocked,
                                reason: Some(message.clone()),
                            }),
                        )
                        .await?;
                        return self
                            .finish_blocked_control_run(FinishBlockedControlRunInput {
                                run_id: input.run_id,
                                session_id: input.session_id,
                                sequence: input.sequence,
                                finish_reason: "replan_budget_exhausted",
                                activity_title: "Replan budget exhausted",
                            })
                            .await
                            .map(Some);
                    }
                    crate::run_control::ReplanReadiness::Allowed { .. }
                    | crate::run_control::ReplanReadiness::NotReplan => {}
                }
                let clarification = self
                    .generate_task_clarification_with_model(
                        PlanModelContext {
                            run_id: input.run_id,
                            session_id: input.session_id,
                        },
                        &subject.request,
                        subject.planning_context.as_deref(),
                        &subject.task,
                        input.runtime_decision,
                        input.cancellation.clone(),
                    )
                    .await
                    .unwrap_or_else(|| {
                        crate::run_control::build_clarification(&subject.request, &subject.task)
                    });
                let plan = build_task_plan(
                    &subject.request,
                    &subject.task,
                    input.runtime_decision,
                    PlanBuildOptions {
                        mode: subject.mode,
                        status: TaskPlanLifecycleStatus::Blocked,
                        approval_required: false,
                        run_id: Some(input.run_id.clone()),
                        revision: subject.revision,
                        clarification: Some(clarification),
                        planning_context: None,
                    },
                );
                let mut plan = plan;
                if let Some(payload) = controller.prepare_replan_revision(
                    input.session,
                    input.run_id,
                    &mut plan,
                    "clarification_requested",
                ) {
                    self.emit(input.run_id, input.session_id, input.sequence, payload)
                        .await?;
                }
                self.emit(
                    input.run_id,
                    input.session_id,
                    input.sequence,
                    EventPayload::TaskRunStatusChanged(TaskRunStatusChangedPayload {
                        run_id: input.run_id.clone(),
                        previous_status: TaskRunStatus::Planning,
                        status: TaskRunStatus::BlockedOnClarification,
                        reason: Some("clarification_required".to_owned()),
                    }),
                )
                .await?;
                self.emit(
                    input.run_id,
                    input.session_id,
                    input.sequence,
                    EventPayload::TaskPlanCreated(TaskPlanPayload { plan: plan.clone() }),
                )
                .await?;
                if let Some(clarification) = plan.clarification.clone() {
                    self.emit(
                        input.run_id,
                        input.session_id,
                        input.sequence,
                        EventPayload::PlanClarificationRequested(
                            PlanClarificationRequestedPayload {
                                run_id: input.run_id.clone(),
                                plan_id: plan.id.clone(),
                                plan_revision: plan.revision,
                                clarification,
                            },
                        ),
                    )
                    .await?;
                }
                self.finish_blocked_control_run(FinishBlockedControlRunInput {
                    run_id: input.run_id,
                    session_id: input.session_id,
                    sequence: input.sequence,
                    finish_reason: "clarification_required",
                    activity_title: "Clarification required",
                })
                .await
                .map(Some)
            }
            crate::run_control::PlanningControlAction::AwaitApproval(subject) => {
                let replan_reason = match controller.replan_readiness(
                    input.session,
                    input.run_id,
                    subject.revision,
                ) {
                    crate::run_control::ReplanReadiness::BudgetExhausted { message } => {
                        self.emit(
                            input.run_id,
                            input.session_id,
                            input.sequence,
                            EventPayload::TaskRunStatusChanged(TaskRunStatusChangedPayload {
                                run_id: input.run_id.clone(),
                                previous_status: TaskRunStatus::Planning,
                                status: TaskRunStatus::Blocked,
                                reason: Some(message.clone()),
                            }),
                        )
                        .await?;
                        return self
                            .finish_blocked_control_run(FinishBlockedControlRunInput {
                                run_id: input.run_id,
                                session_id: input.session_id,
                                sequence: input.sequence,
                                finish_reason: "replan_budget_exhausted",
                                activity_title: "Replan budget exhausted",
                            })
                            .await
                            .map(Some);
                    }
                    crate::run_control::ReplanReadiness::Allowed { reason } => Some(reason),
                    crate::run_control::ReplanReadiness::NotReplan => None,
                };
                let plan = self
                    .build_model_task_plan(
                        PlanModelContext {
                            run_id: input.run_id,
                            session_id: input.session_id,
                        },
                        &subject.request,
                        &subject.task,
                        input.runtime_decision,
                        PlanBuildOptions {
                            mode: subject.mode,
                            status: TaskPlanLifecycleStatus::AwaitingApproval,
                            approval_required: true,
                            run_id: Some(input.run_id.clone()),
                            revision: subject.revision,
                            clarification: None,
                            planning_context: subject.planning_context.clone(),
                        },
                        input.cancellation.clone(),
                    )
                    .await;
                let mut plan = plan;
                if let Some(reason) = replan_reason {
                    if let Some(payload) = controller.prepare_replan_revision(
                        input.session,
                        input.run_id,
                        &mut plan,
                        reason,
                    ) {
                        self.emit(input.run_id, input.session_id, input.sequence, payload)
                            .await?;
                    }
                }
                self.emit(
                    input.run_id,
                    input.session_id,
                    input.sequence,
                    EventPayload::TaskRunStatusChanged(TaskRunStatusChangedPayload {
                        run_id: input.run_id.clone(),
                        previous_status: TaskRunStatus::Planning,
                        status: TaskRunStatus::AwaitingPlanApproval,
                        reason: Some("plan_awaiting_approval".to_owned()),
                    }),
                )
                .await?;
                self.emit(
                    input.run_id,
                    input.session_id,
                    input.sequence,
                    EventPayload::TaskPlanCreated(TaskPlanPayload { plan: plan.clone() }),
                )
                .await?;
                self.emit(
                    input.run_id,
                    input.session_id,
                    input.sequence,
                    EventPayload::PlanApprovalRequested(PlanApprovalRequestedPayload {
                        run_id: input.run_id.clone(),
                        plan_id: plan.id.clone(),
                        plan_revision: plan.revision,
                    }),
                )
                .await?;
                self.finish_blocked_control_run(FinishBlockedControlRunInput {
                    run_id: input.run_id,
                    session_id: input.session_id,
                    sequence: input.sequence,
                    finish_reason: "plan_awaiting_approval",
                    activity_title: "Plan awaiting approval",
                })
                .await
                .map(Some)
            }
        }
    }

    async fn finish_blocked_control_run(
        &self,
        input: FinishBlockedControlRunInput<'_>,
    ) -> CoreResult<RunOutcome> {
        let FinishBlockedControlRunInput {
            run_id,
            session_id,
            sequence,
            finish_reason,
            activity_title,
        } = input;
        self.emit_run_activity(
            run_id,
            session_id,
            sequence,
            RunActivityPayload {
                activity_id: run_activity_final_id(run_id),
                kind: RunActivityKind::FinalResponse,
                status: RunActivityStatus::Blocked,
                title: activity_title.to_owned(),
                detail: Some(finish_reason.to_owned()),
                target: None,
                visibility: RunActivityVisibility::Summary,
                evidence_event_ids: Vec::new(),
                engine_call_id: None,
                permission_request_id: None,
                duration_ms: None,
                diagnostics: None,
            },
        )
        .await?;
        Ok(RunOutcome {
            run_id: run_id.clone(),
            session_id: session_id.clone(),
            message: None,
            finish_reason: Some(finish_reason.to_owned()),
            cancelled: false,
            interrupted: false,
        })
    }

    async fn build_model_task_plan(
        &self,
        context: PlanModelContext<'_>,
        user_request: &str,
        task: &crate::TaskCompilation,
        runtime_decision: &crate::RuntimeDecision,
        options: PlanBuildOptions,
        cancellation: CancellationToken,
    ) -> TaskPlan {
        let fallback = build_task_plan(user_request, task, runtime_decision, options.clone());
        let Some(model_plan) = self
            .generate_task_plan_with_model(
                context,
                user_request,
                options.planning_context.as_deref(),
                task,
                runtime_decision,
                cancellation,
            )
            .await
        else {
            return fallback;
        };
        let steps = model_plan
            .steps
            .into_iter()
            .enumerate()
            .map(|(index, model_step)| {
                let mut step =
                    TaskPlanStep::new(index as u64 + 1, model_step.title, TaskPlanStatus::Pending);
                if let Some(kind) = model_step.kind {
                    step.kind = kind;
                }
                if let Some(risk) = model_step.risk {
                    step.risk = risk;
                }
                step.target_refs = model_step.target_refs;
                step.allowed_tool_groups = model_step.allowed_tool_groups;
                step.forbidden_tool_groups = model_step.forbidden_tool_groups;
                step.expected_effects = model_step.expected_effects;
                if let Some(policy) = model_step.checkpoint_policy {
                    step.checkpoint_policy = policy;
                }
                step.done_when = model_step.done_when;
                crate::run_control::RunController::default().enrich_step(
                    step,
                    task,
                    runtime_decision,
                )
            })
            .collect::<Vec<_>>();
        let steps = plan_steps_for_lifecycle(steps, options.status, user_request);
        if steps.is_empty() {
            return fallback;
        }
        let goal = model_plan
            .goal
            .filter(|goal| !goal.trim().is_empty())
            .unwrap_or_else(|| fallback.goal.clone());
        TaskPlan {
            goal,
            summary: Some(model_plan.summary),
            steps,
            ..fallback
        }
    }

    async fn generate_task_plan_with_model(
        &self,
        context: PlanModelContext<'_>,
        user_request: &str,
        planning_context: Option<&str>,
        task: &crate::TaskCompilation,
        runtime_decision: &crate::RuntimeDecision,
        cancellation: CancellationToken,
    ) -> Option<TaskPlanModelOutput> {
        let request =
            task_plan_model_request(user_request, planning_context, task, runtime_decision);
        let context = ModelCallContext::new(
            context.session_id.clone(),
            context.run_id.clone(),
            "opend-core::task_plan",
            ModelCallPurpose::Summarization,
        );
        let mut stream = self
            .model
            .stream_model(context, request, cancellation)
            .await
            .ok()?;
        let mut text = String::new();
        while let Some(event) = stream.next().await {
            match event.ok()? {
                ModelEvent::TextDelta(delta) => text.push_str(&delta),
                ModelEvent::Done(done) => {
                    if let Some(content) = done.message.content {
                        text.push_str(&content);
                    }
                    break;
                }
                ModelEvent::Usage(_)
                | ModelEvent::ToolCallDelta(_)
                | ModelEvent::ToolCallCompleted(_) => {}
            }
        }
        parse_task_plan_model_output(&text)
    }

    async fn generate_task_clarification_with_model(
        &self,
        context: PlanModelContext<'_>,
        user_request: &str,
        planning_context: Option<&str>,
        task: &crate::TaskCompilation,
        runtime_decision: &crate::RuntimeDecision,
        cancellation: CancellationToken,
    ) -> Option<TaskPlanClarification> {
        let request = task_clarification_model_request(
            user_request,
            planning_context,
            task,
            runtime_decision,
        );
        let context = ModelCallContext::new(
            context.session_id.clone(),
            context.run_id.clone(),
            "opend-core::task_clarification",
            ModelCallPurpose::Summarization,
        );
        let mut stream = self
            .model
            .stream_model(context, request, cancellation)
            .await
            .ok()?;
        let mut text = String::new();
        while let Some(event) = stream.next().await {
            match event.ok()? {
                ModelEvent::TextDelta(delta) => text.push_str(&delta),
                ModelEvent::Done(done) => {
                    if let Some(content) = done.message.content {
                        text.push_str(&content);
                    }
                    break;
                }
                ModelEvent::Usage(_)
                | ModelEvent::ToolCallDelta(_)
                | ModelEvent::ToolCallCompleted(_) => {}
            }
        }
        parse_task_clarification_model_output(&text).map(task_clarification_from_model_output)
    }

    async fn generate_plan_step_clarification_with_model(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        context: &crate::run_control::CurrentPlanStepContext,
        cancellation: CancellationToken,
    ) -> Option<TaskPlanClarification> {
        let request = plan_step_clarification_model_request(context);
        let model_context = ModelCallContext::new(
            session_id.clone(),
            run_id.clone(),
            "opend-core::plan_step_clarification",
            ModelCallPurpose::Summarization,
        );
        let mut stream = self
            .model
            .stream_model(model_context, request, cancellation)
            .await
            .ok()?;
        let mut text = String::new();
        while let Some(event) = stream.next().await {
            match event.ok()? {
                ModelEvent::TextDelta(delta) => text.push_str(&delta),
                ModelEvent::Done(done) => {
                    if let Some(content) = done.message.content {
                        text.push_str(&content);
                    }
                    break;
                }
                ModelEvent::Usage(_)
                | ModelEvent::ToolCallDelta(_)
                | ModelEvent::ToolCallCompleted(_) => {}
            }
        }
        let output = parse_task_clarification_model_output(&text)?;
        let mut clarification = task_clarification_from_model_output(output);
        clarification.items.truncate(4);
        clarification.allow_free_text = true;
        for item in &mut clarification.items {
            item.allow_free_text = true;
        }
        plan_step_clarification_is_usable(&clarification).then_some(clarification)
    }

    async fn block_plan_clarification_response_if_needed(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        context: Option<&crate::run_control::CurrentPlanStepContext>,
        message: &Message,
        streamed_text: &str,
    ) -> CoreResult<Option<RunOutcome>> {
        let Some(context) = context else {
            return Ok(None);
        };
        if context.kind != TaskPlanStepKind::Clarify {
            return Ok(None);
        }
        let Some(question) = message
            .content
            .as_deref()
            .or_else(|| {
                let text = streamed_text.trim();
                (!text.is_empty()).then_some(text)
            })
            .map(str::trim)
            .filter(|content| !content.is_empty())
        else {
            return Ok(None);
        };
        let clarification = clarification_for_plan_step(context, Some(question));
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::TaskRunStatusChanged(TaskRunStatusChangedPayload {
                run_id: run_id.clone(),
                previous_status: TaskRunStatus::Executing,
                status: TaskRunStatus::BlockedOnClarification,
                reason: Some("clarification_required".to_owned()),
            }),
        )
        .await?;
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::PlanClarificationRequested(PlanClarificationRequestedPayload {
                run_id: run_id.clone(),
                plan_id: context.plan_id.clone(),
                plan_revision: context.plan_revision,
                clarification,
            }),
        )
        .await?;
        self.finish_blocked_control_run(FinishBlockedControlRunInput {
            run_id,
            session_id,
            sequence,
            finish_reason: "clarification_required",
            activity_title: "Clarification required",
        })
        .await
        .map(Some)
    }

    async fn block_current_plan_clarification_step_if_needed(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        context: Option<&crate::run_control::CurrentPlanStepContext>,
        cancellation: CancellationToken,
    ) -> CoreResult<Option<RunOutcome>> {
        let Some(context) = context else {
            return Ok(None);
        };
        if context.kind != TaskPlanStepKind::Clarify {
            return Ok(None);
        }
        let clarification = self
            .generate_plan_step_clarification_with_model(run_id, session_id, context, cancellation)
            .await
            .unwrap_or_else(|| clarification_for_plan_step(context, None));
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::TaskRunStatusChanged(TaskRunStatusChangedPayload {
                run_id: run_id.clone(),
                previous_status: TaskRunStatus::Executing,
                status: TaskRunStatus::BlockedOnClarification,
                reason: Some("clarification_required".to_owned()),
            }),
        )
        .await?;
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::PlanClarificationRequested(PlanClarificationRequestedPayload {
                run_id: run_id.clone(),
                plan_id: context.plan_id.clone(),
                plan_revision: context.plan_revision,
                clarification,
            }),
        )
        .await?;
        self.finish_blocked_control_run(FinishBlockedControlRunInput {
            run_id,
            session_id,
            sequence,
            finish_reason: "clarification_required",
            activity_title: "Clarification required",
        })
        .await
        .map(Some)
    }

    async fn complete_task_plan_if_running(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        evidence: crate::run_control::PlanVerificationEvidence,
    ) -> CoreResult<()> {
        let session = self.sessions.load_session(session_id.clone()).await?;
        let Some(active_plan) = session.plan.as_ref() else {
            return Ok(());
        };
        if active_plan.status != TaskPlanLifecycleStatus::Running
            || !active_plan
                .run_id
                .as_ref()
                .is_some_and(|plan_run_id| plan_run_id == run_id)
        {
            return Ok(());
        }
        let active_plan_goal = active_plan.goal.clone();
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::TaskRunStatusChanged(TaskRunStatusChangedPayload {
                run_id: run_id.clone(),
                previous_status: TaskRunStatus::Executing,
                status: TaskRunStatus::Verifying,
                reason: Some("verification_started".to_owned()),
            }),
        )
        .await?;
        self.emit_run_activity(
            run_id,
            session_id,
            sequence,
            plan_verification_activity_payload(
                run_id,
                RunActivityStatus::Running,
                "Verifying result",
                Some("checking_plan_completion".to_owned()),
                Some(active_plan_goal.clone()),
            ),
        )
        .await?;
        let controller = crate::run_control::RunController::default();
        let verification_evidence = match controller.verify_completion(&session, run_id, &evidence)
        {
            crate::run_control::PlanVerificationDecision::NotActive => return Ok(()),
            crate::run_control::PlanVerificationDecision::Verified { evidence } => evidence,
            crate::run_control::PlanVerificationDecision::Failed { reason } => {
                self.emit_run_activity(
                    run_id,
                    session_id,
                    sequence,
                    plan_verification_activity_payload(
                        run_id,
                        RunActivityStatus::Failed,
                        "Verification needs more evidence",
                        Some(reason.clone()),
                        Some(active_plan_goal.clone()),
                    ),
                )
                .await?;
                match controller.resolve_verification_failure(&session, run_id, reason) {
                    crate::run_control::VerificationFailureResolution::Replan { payloads } => {
                        for payload in payloads {
                            self.emit(run_id, session_id, sequence, payload).await?;
                        }
                    }
                    crate::run_control::VerificationFailureResolution::BudgetExhausted {
                        message,
                    }
                    | crate::run_control::VerificationFailureResolution::Fail { message } => {
                        self.emit(
                            run_id,
                            session_id,
                            sequence,
                            EventPayload::TaskRunFailed(TaskRunTerminalPayload {
                                run_id: run_id.clone(),
                                status: TaskRunStatus::Failed,
                                message: Some(message),
                            }),
                        )
                        .await?;
                    }
                }
                return Ok(());
            }
        };
        let session = self.sessions.load_session(session_id.clone()).await?;
        let Some(plan) = session.plan else {
            return Ok(());
        };
        if let Some(step) = plan
            .steps
            .iter()
            .find(|step| {
                matches!(step.status, TaskPlanStatus::Running)
                    && matches!(
                        step.kind,
                        TaskPlanStepKind::Verify | TaskPlanStepKind::Report
                    )
            })
            .or_else(|| {
                plan.steps.iter().find(|step| {
                    matches!(step.status, TaskPlanStatus::Pending)
                        && matches!(
                            step.kind,
                            TaskPlanStepKind::Verify | TaskPlanStepKind::Report
                        )
                })
            })
        {
            if matches!(step.status, TaskPlanStatus::Pending) {
                self.emit(
                    run_id,
                    session_id,
                    sequence,
                    controller.step_started_payload(
                        run_id,
                        &plan,
                        step,
                        vec!["verification_step_started".to_owned()],
                    ),
                )
                .await?;
            }
            self.emit(
                run_id,
                session_id,
                sequence,
                controller.step_completed_payload(run_id, &plan, step, verification_evidence),
            )
            .await?;
        }
        self.emit_run_activity(
            run_id,
            session_id,
            sequence,
            plan_verification_activity_payload(
                run_id,
                RunActivityStatus::Succeeded,
                "Verification passed",
                Some("plan_completion_verified".to_owned()),
                Some(plan.goal.clone()),
            ),
        )
        .await?;
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::TaskRunCompleted(TaskRunTerminalPayload {
                run_id: run_id.clone(),
                status: TaskRunStatus::Completed,
                message: Some("task run completed".to_owned()),
            }),
        )
        .await?;
        Ok(())
    }

    async fn current_plan_step_context(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
    ) -> CoreResult<Option<crate::run_control::CurrentPlanStepContext>> {
        let session = self.sessions.load_session(session_id.clone()).await?;
        Ok(crate::run_control::RunController::default().current_step_context(&session, run_id))
    }

    async fn advance_plan_step_after_tool(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        call: &EngineCall,
        permission_level: &PermissionLevel,
        result: &EngineResult,
    ) -> CoreResult<()> {
        let session = self.sessions.load_session(session_id.clone()).await?;
        let Some(plan) = session.plan.as_ref() else {
            return Ok(());
        };
        if plan.status != TaskPlanLifecycleStatus::Running
            || !plan
                .run_id
                .as_ref()
                .is_some_and(|plan_run_id| plan_run_id == run_id)
        {
            return Ok(());
        }
        let Some(step) = plan
            .steps
            .iter()
            .find(|step| matches!(step.status, TaskPlanStatus::Running))
            .or_else(|| {
                plan.steps
                    .iter()
                    .find(|step| matches!(step.status, TaskPlanStatus::Pending))
            })
            .cloned()
        else {
            return Ok(());
        };
        let controller = crate::run_control::RunController::default();
        let transition =
            controller.step_transition_after_tool(&step, call, permission_level, result);
        if matches!(step.status, TaskPlanStatus::Pending) {
            self.emit(
                run_id,
                session_id,
                sequence,
                controller.step_started_payload(
                    run_id,
                    plan,
                    &step,
                    vec![format!("tool:{}:step_started", call.name)],
                ),
            )
            .await?;
        }
        if let crate::run_control::PlanStepTransition::Complete { evidence } = transition {
            self.emit(
                run_id,
                session_id,
                sequence,
                controller.step_completed_payload(run_id, plan, &step, evidence),
            )
            .await?;
            if let Some(next_step) = plan
                .steps
                .iter()
                .find(|candidate| {
                    candidate.id > step.id && matches!(candidate.status, TaskPlanStatus::Pending)
                })
                .cloned()
            {
                self.emit(
                    run_id,
                    session_id,
                    sequence,
                    controller.step_started_payload(
                        run_id,
                        plan,
                        &next_step,
                        vec![format!("previous_step_completed:{}", step.step_id)],
                    ),
                )
                .await?;
            }
        }
        Ok(())
    }

    async fn fail_task_run_if_active(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        message: impl Into<String>,
    ) -> CoreResult<()> {
        let session = self.sessions.load_session(session_id.clone()).await?;
        if let Some(plan) = session.plan.as_ref() {
            if plan
                .run_id
                .as_ref()
                .is_some_and(|plan_run_id| plan_run_id == run_id)
                && matches!(plan.status, TaskPlanLifecycleStatus::Running)
            {
                for step in plan
                    .steps
                    .iter()
                    .filter(|step| matches!(step.status, TaskPlanStatus::Running))
                {
                    self.emit(
                        run_id,
                        session_id,
                        sequence,
                        EventPayload::PlanStepFailed(PlanStepStatusPayload {
                            run_id: run_id.clone(),
                            plan_id: plan.id.clone(),
                            plan_revision: plan.revision,
                            step_id: step.step_id.clone(),
                            status: TaskPlanStatus::Failed,
                            evidence: vec!["task_run_failed".to_owned()],
                        }),
                    )
                    .await?;
                }
            }
        }
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::TaskRunFailed(TaskRunTerminalPayload {
                run_id: run_id.clone(),
                status: TaskRunStatus::Failed,
                message: Some(message.into()),
            }),
        )
        .await?;
        Ok(())
    }

    async fn cancel_task_run_if_active(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        message: impl Into<String>,
    ) -> CoreResult<()> {
        let session = self.sessions.load_session(session_id.clone()).await?;
        let run_is_active = session
            .active_run_id
            .as_ref()
            .is_some_and(|active_run_id| active_run_id == run_id);
        let run_is_non_terminal = session.runs.iter().any(|run| {
            &run.id == run_id
                && !matches!(
                    run.status,
                    TaskRunStatus::Completed
                        | TaskRunStatus::Rejected
                        | TaskRunStatus::Cancelled
                        | TaskRunStatus::Failed
                )
        });
        let plan_is_active = session.plan.as_ref().is_some_and(|plan| {
            plan.run_id
                .as_ref()
                .is_some_and(|plan_run_id| plan_run_id == run_id)
                && matches!(
                    plan.status,
                    TaskPlanLifecycleStatus::Approved | TaskPlanLifecycleStatus::Running
                )
        });
        if run_is_active || run_is_non_terminal || plan_is_active {
            self.emit(
                run_id,
                session_id,
                sequence,
                EventPayload::TaskRunCancelled(TaskRunTerminalPayload {
                    run_id: run_id.clone(),
                    status: TaskRunStatus::Cancelled,
                    message: Some(message.into()),
                }),
            )
            .await?;
        }
        Ok(())
    }

    async fn compile_runtime_intent(
        &self,
        compile: RuntimeIntentCompileInput<'_>,
    ) -> IntentCompilationOutcome {
        let input = IntentCompilerInput {
            user_request: compile.user_request,
            conversation_context: compile.conversation_context,
            baseline: compile.baseline,
            tools: compile.tools,
            dynamic_policy: &self.config.dynamic_tool_policy,
        };
        if should_use_intent_compiler(&input) {
            let model_outcome = crate::compile_intent_with_model(
                self.model.clone(),
                ModelCallContext::new(
                    compile.session_id.clone(),
                    compile.run_id.clone(),
                    "opend-core::intent_compiler",
                    ModelCallPurpose::IntentCompile,
                ),
                input.clone(),
                compile.cancellation.clone(),
            )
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
        crate::compile_intent_with_model(
            self.model.clone(),
            ModelCallContext::new(
                compile.session_id.clone(),
                compile.run_id.clone(),
                "opend-core::intent_compiler",
                ModelCallPurpose::IntentCompile,
            ),
            input,
            compile.cancellation,
        )
        .await
    }

    fn orchestration_runtime_config(&self) -> OrchestrationRuntimeConfig {
        let runtime_mode = match self.config.capability_runtime.runtime_mode {
            crate::CapabilityRuntimeMode::Off => OrchestrationRuntimeMode::Off,
            crate::CapabilityRuntimeMode::Observe => OrchestrationRuntimeMode::Observe,
            crate::CapabilityRuntimeMode::Assist => OrchestrationRuntimeMode::Assist,
            crate::CapabilityRuntimeMode::Orchestrate => OrchestrationRuntimeMode::Orchestrate,
        };
        let max_workers_per_run =
            if self.config.capability_runtime.max_generated_agents_per_run == 0 {
                opend_orchestration_engine::DEFAULT_MAX_WORKERS_PER_RUN
            } else {
                self.config.capability_runtime.max_generated_agents_per_run
            };
        OrchestrationRuntimeConfig {
            enabled: self.config.capability_runtime.enabled,
            runtime_mode,
            budgets: opend_orchestration_engine::OrchestrationBudgets {
                max_workers_per_run,
                max_parallel_read_workers:
                    opend_orchestration_engine::DEFAULT_MAX_PARALLEL_READ_WORKERS,
                max_worker_iterations: opend_orchestration_engine::DEFAULT_MAX_WORKER_ITERATIONS,
                max_retries_per_worker: opend_orchestration_engine::DEFAULT_MAX_RETRIES_PER_WORKER,
            },
        }
    }

    async fn run_extend_web_research(
        &self,
        input: ExtendWebResearchInput<'_>,
    ) -> CoreResult<Option<EngineResult>> {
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
            return Ok(Some(EngineResult::fail(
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
        let call = EngineCall {
            id: ToolCallId::new(),
            name: tool.name.clone(),
            arguments,
        };
        let start_event = self
            .emit(
                run_id,
                session_id,
                sequence,
                EventPayload::EngineCallStarted(EngineCallStartedPayload {
                    engine_call: call.clone(),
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
                EngineContext {
                    session_id: session_id.clone(),
                    project_root: project_root.to_owned(),
                },
                call.clone(),
                cancellation.clone(),
            )
            .await;
        if cancellation.is_cancelled() && result.is_failure() {
            return Ok(Some(result));
        }
        let result_event = self
            .emit(
                run_id,
                session_id,
                sequence,
                EventPayload::EngineCallFinished(EngineCallFinishedPayload {
                    engine_call_id: call.id.clone(),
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
                if result.is_success() {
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
            content: Some(engine_result_for_model(&result)),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: Some(call.id.clone()),
        };
        self.sessions
            .append_message(
                session_id.clone(),
                session_message(redacted_message(tool_message)),
            )
            .await?;

        Ok(Some(result))
    }

    async fn run_orchestration_graph(
        &self,
        input: OrchestrationRunInput<'_>,
    ) -> CoreResult<RunOutcome> {
        let engine = OrchestrationEngine::new();
        let runtime_config = self.orchestration_runtime_config();
        let plan = engine.plan(OrchestrationInput {
            user_request: input.user_request,
            task: input.task,
            runtime_decision: input.runtime_decision,
            tools: input.tools,
            engine_descriptors: input.engine_descriptors,
            registered_tools: input.registered_tools,
            dynamic_policy: &self.config.dynamic_tool_policy,
            runtime_config,
        });
        let validation = engine.validate(&plan, input.tools);
        let mut state = engine.initial_state(&plan, input.run_id.as_str().to_owned());
        let sequencer = RunEventSequencer::new(*input.sequence);

        self.emit_orchestration_activity(OrchestrationActivityRequest {
            run_id: input.run_id,
            session_id: input.session_id,
            sequencer: &sequencer,
            activity_id: "orchestration:plan",
            status: RunActivityStatus::Running,
            title: "Orchestration plan created",
            detail: Some(plan.reasons.join(",")),
            target: None,
            diagnostics: orchestration_diagnostics(&state, &plan.reasons),
        })
        .await?;

        if validation.valid {
            state
                .transition(OrchestrationStatus::Validated)
                .map_err(CoreError::Runtime)?;
        } else {
            for error in validation.errors {
                state.add_blocker(orchestration_blocker(
                    error.code,
                    error.message,
                    error.node_id.unwrap_or_else(|| "validator".to_owned()),
                ));
            }
            state.status = OrchestrationStatus::Blocked;
            self.create_orchestration_checkpoint(OrchestrationCheckpointRequest {
                run_id: input.run_id,
                session_id: input.session_id,
                sequencer: &sequencer,
                label: "orchestration blocked",
                trigger: "orchestration_validation",
                description: "orchestration plan failed validation",
                state: &state,
            })
            .await?;
            sequencer.sync_back(input.sequence).await;
            let content = deterministic_orchestration_answer(input.task, &plan, &state, None);
            return self
                .finish_orchestration_run(input, state, "orchestration_blocked", content)
                .await;
        }

        state
            .transition(OrchestrationStatus::Running)
            .map_err(CoreError::Runtime)?;
        self.create_orchestration_checkpoint(OrchestrationCheckpointRequest {
            run_id: input.run_id,
            session_id: input.session_id,
            sequencer: &sequencer,
            label: "orchestration entered",
            trigger: "auto",
            description: "entered controlled multi-worker orchestration",
            state: &state,
        })
        .await?;

        let mut synthesis_text = None;
        for wave in &plan.schedules {
            if input.cancellation.is_cancelled() {
                state.status = OrchestrationStatus::Cancelled;
                state.add_blocker(orchestration_blocker(
                    OrchestrationBlockerCode::Cancelled,
                    "orchestration cancelled",
                    format!("wave-{}", wave.id),
                ));
                self.create_orchestration_checkpoint(OrchestrationCheckpointRequest {
                    run_id: input.run_id,
                    session_id: input.session_id,
                    sequencer: &sequencer,
                    label: "orchestration cancelled",
                    trigger: "cancelled",
                    description: "cancelled during orchestration",
                    state: &state,
                })
                .await?;
                sequencer.sync_back(input.sequence).await;
                return self
                    .cancelled(input.run_id, input.session_id, input.sequence)
                    .await;
            }

            match wave.parallelism {
                ScheduleParallelism::ParallelRead => {
                    let futures = wave
                        .node_ids
                        .iter()
                        .filter_map(|node_id| find_node(&plan, node_id))
                        .map(|node| {
                            self.run_orchestration_node(&input, &plan, &state, node, &sequencer)
                        })
                        .collect::<Vec<_>>();
                    let results = join_all(futures).await;
                    for result in results {
                        let execution = result?;
                        if let Some(text) = execution.final_text.clone() {
                            synthesis_text = Some(text);
                        }
                        apply_worker_execution(&mut state, execution);
                    }
                }
                ScheduleParallelism::Serial => {
                    for node_id in &wave.node_ids {
                        let Some(node) = find_node(&plan, node_id) else {
                            continue;
                        };
                        let execution = match node.kind {
                            TaskNodeKind::ApplyProposals => {
                                self.apply_orchestration_patch_proposals(
                                    &input, &mut state, node, &sequencer,
                                )
                                .await?
                            }
                            TaskNodeKind::Worker | TaskNodeKind::ValidationGate => {
                                self.run_orchestration_node(&input, &plan, &state, node, &sequencer)
                                    .await?
                            }
                        };
                        if let Some(text) = execution.final_text.clone() {
                            synthesis_text = Some(text);
                        }
                        apply_worker_execution(&mut state, execution);
                        if !state.blockers.is_empty() {
                            break;
                        }
                    }
                }
            }
            if orchestration_has_cancelled(&state) {
                state.status = OrchestrationStatus::Cancelled;
                self.create_orchestration_checkpoint(OrchestrationCheckpointRequest {
                    run_id: input.run_id,
                    session_id: input.session_id,
                    sequencer: &sequencer,
                    label: "orchestration cancelled",
                    trigger: "cancelled",
                    description: "cancelled during orchestration",
                    state: &state,
                })
                .await?;
                sequencer.sync_back(input.sequence).await;
                return self
                    .cancelled(input.run_id, input.session_id, input.sequence)
                    .await;
            }
            self.create_orchestration_checkpoint(OrchestrationCheckpointRequest {
                run_id: input.run_id,
                session_id: input.session_id,
                sequencer: &sequencer,
                label: "orchestration progress",
                trigger: "auto",
                description: "after orchestration schedule wave",
                state: &state,
            })
            .await?;
            if !state.blockers.is_empty() {
                break;
            }
        }

        let final_decision = orchestration_final_decision(input.task, &state);
        state.status = match final_decision.outcome {
            OrchestrationFinalOutcome::Complete => OrchestrationStatus::Completed,
            OrchestrationFinalOutcome::Blocked => OrchestrationStatus::Blocked,
            OrchestrationFinalOutcome::Incomplete => OrchestrationStatus::Failed,
        };
        self.create_orchestration_checkpoint(OrchestrationCheckpointRequest {
            run_id: input.run_id,
            session_id: input.session_id,
            sequencer: &sequencer,
            label: "orchestration completed",
            trigger: "auto",
            description: "orchestration reached final guard",
            state: &state,
        })
        .await?;
        sequencer.sync_back(input.sequence).await;

        let finish_reason = match final_decision.outcome {
            OrchestrationFinalOutcome::Complete => "orchestrated",
            OrchestrationFinalOutcome::Blocked => "orchestration_blocked",
            OrchestrationFinalOutcome::Incomplete => "orchestration_incomplete",
        };
        let content = deterministic_orchestration_answer(
            input.task,
            &plan,
            &state,
            synthesis_text.as_deref(),
        );
        self.finish_orchestration_run(input, state, finish_reason, content)
            .await
    }

    async fn run_orchestration_node(
        &self,
        input: &OrchestrationRunInput<'_>,
        plan: &OrchestrationPlan,
        state: &OrchestrationState,
        node: &TaskNode,
        sequencer: &RunEventSequencer,
    ) -> CoreResult<WorkerExecution> {
        let Some(worker) = node
            .worker_id
            .as_deref()
            .and_then(|worker_id| plan.workers.iter().find(|worker| worker.id == worker_id))
        else {
            let blocker = orchestration_blocker(
                OrchestrationBlockerCode::InvalidPlan,
                format!("node '{}' has no worker", node.id),
                node.id.clone(),
            );
            return Ok(blocked_worker_execution(node, None, blocker));
        };

        if worker.kind == WorkerKind::ValidationGate {
            return Ok(self.run_orchestration_validation_gate(node, worker, state));
        }

        let activity_id = format!("orchestration:worker:{}", worker.id);
        self.emit_orchestration_activity(OrchestrationActivityRequest {
            run_id: input.run_id,
            session_id: input.session_id,
            sequencer,
            activity_id: &activity_id,
            status: RunActivityStatus::Running,
            title: &worker.title,
            detail: Some(worker.goal.clone()),
            target: Some(worker.id.clone()),
            diagnostics: orchestration_diagnostics(state, std::slice::from_ref(&worker.goal)),
        })
        .await?;

        let ctx = WorkerRunContext {
            run_id: input.run_id,
            session_id: input.session_id,
            project_root: input.project_root,
            user_request: input.user_request,
            task: input.task,
            plan,
            tools: input.tools,
            worker,
            model_name: input.model_name,
            sequencer,
            cancellation: input.cancellation.clone(),
        };
        let execution = self.run_orchestration_worker_loop(ctx, state, node).await?;
        let status = if execution.worker_result.status == WorkerResultStatus::Success {
            RunActivityStatus::Succeeded
        } else {
            RunActivityStatus::Blocked
        };
        self.emit_orchestration_activity(OrchestrationActivityRequest {
            run_id: input.run_id,
            session_id: input.session_id,
            sequencer,
            activity_id: &activity_id,
            status,
            title: &worker.title,
            detail: Some(execution.worker_result.summary.clone()),
            target: Some(worker.id.clone()),
            diagnostics: orchestration_diagnostics(state, &execution.worker_result.evidence_refs),
        })
        .await?;
        Ok(execution)
    }

    async fn run_orchestration_worker_loop(
        &self,
        ctx: WorkerRunContext<'_>,
        state: &OrchestrationState,
        node: &TaskNode,
    ) -> CoreResult<WorkerExecution> {
        let allowed_tools = worker_allowed_tool_definitions(ctx.worker, ctx.tools);
        let mut messages = vec![
            Message {
                role: MessageRole::System,
                content: Some(SYSTEM_PROMPT.to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            },
            Message {
                role: MessageRole::System,
                content: Some(orchestration_worker_prompt(
                    ctx.worker, ctx.task, ctx.plan, state,
                )),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            },
            Message {
                role: MessageRole::User,
                content: Some(ctx.user_request.to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            },
        ];
        let mut worker_results = Vec::new();
        let mut evidence = Vec::new();
        let mut blockers = Vec::new();
        let mut patch_proposals = Vec::new();
        let mut attempts = 0u32;
        let mut forbidden_failures = 0u32;
        let mut final_text = None;

        while attempts <= ctx.worker.retry_budget {
            attempts += 1;
            for iteration in 0..ctx.worker.max_iterations {
                if ctx.cancellation.is_cancelled() {
                    let blocker = orchestration_blocker(
                        OrchestrationBlockerCode::Cancelled,
                        "worker cancelled",
                        ctx.worker.id.clone(),
                    );
                    return Ok(blocked_worker_execution(node, Some(ctx.worker), blocker));
                }

                let request = ModelRequest {
                    messages: messages.clone(),
                    tools: allowed_tools.clone(),
                    temperature: self.config.temperature,
                    max_tokens: self.config.max_tokens,
                    tool_choice: ToolChoice::Auto,
                };
                let mut stream = match self
                    .model
                    .stream_model(
                        ModelCallContext::new(
                            ctx.session_id.clone(),
                            ctx.run_id.clone(),
                            format!("opend-core::orchestration_worker:{}", ctx.worker.id),
                            ModelCallPurpose::Evaluation,
                        ),
                        request,
                        ctx.cancellation.clone(),
                    )
                    .await
                {
                    Ok(stream) => stream,
                    Err(ModelError::Cancelled) => {
                        let blocker = orchestration_blocker(
                            OrchestrationBlockerCode::Cancelled,
                            "worker model request was cancelled",
                            ctx.worker.id.clone(),
                        );
                        return Ok(blocked_worker_execution(node, Some(ctx.worker), blocker));
                    }
                    Err(error) if error.is_transient() && attempts <= ctx.worker.retry_budget => {
                        continue;
                    }
                    Err(error) => {
                        let blocker = orchestration_blocker(
                            OrchestrationBlockerCode::ModelError,
                            error.to_string(),
                            ctx.worker.id.clone(),
                        );
                        return Ok(blocked_worker_execution(node, Some(ctx.worker), blocker));
                    }
                };

                let mut completion = None;
                let mut round_text = String::new();
                let mut round_usage = None;
                while let Some(event) = stream.next().await {
                    match event {
                        Ok(ModelEvent::TextDelta(text)) => round_text.push_str(&text),
                        Ok(ModelEvent::Usage(usage)) => {
                            round_usage = Some(usage);
                        }
                        Ok(ModelEvent::Done(done)) => {
                            completion = Some(done);
                            break;
                        }
                        Ok(ModelEvent::ToolCallDelta(_)) | Ok(ModelEvent::ToolCallCompleted(_)) => {
                        }
                        Err(ModelError::Cancelled) => {
                            let blocker = orchestration_blocker(
                                OrchestrationBlockerCode::Cancelled,
                                "worker model stream was cancelled",
                                ctx.worker.id.clone(),
                            );
                            return Ok(blocked_worker_execution(node, Some(ctx.worker), blocker));
                        }
                        Err(error)
                            if error.is_transient() && attempts <= ctx.worker.retry_budget =>
                        {
                            continue;
                        }
                        Err(error) => {
                            let blocker = orchestration_blocker(
                                OrchestrationBlockerCode::ModelError,
                                error.to_string(),
                                ctx.worker.id.clone(),
                            );
                            return Ok(blocked_worker_execution(node, Some(ctx.worker), blocker));
                        }
                    }
                }

                let Some(completion) = completion else {
                    let blocker = orchestration_blocker(
                        OrchestrationBlockerCode::ModelError,
                        "worker model stream ended without completion",
                        ctx.worker.id.clone(),
                    );
                    return Ok(blocked_worker_execution(node, Some(ctx.worker), blocker));
                };
                if let Some(usage) = completion.usage.clone().or(round_usage) {
                    self.record_orchestration_usage(
                        ctx.run_id,
                        ctx.session_id,
                        ctx.model_name,
                        ctx.sequencer,
                        usage,
                    )
                    .await?;
                }

                let tool_calls = completion
                    .tool_calls_as_calls()
                    .map_err(|error| CoreError::Model(error.to_string()))?;
                let call_id_lookup: std::collections::HashMap<_, _> = completion
                    .message
                    .tool_calls
                    .iter()
                    .map(|info| (info.id.clone(), info.call_id.clone()))
                    .collect();

                if tool_calls.is_empty() {
                    let text = completion
                        .message
                        .content
                        .as_deref()
                        .filter(|content| !content.trim().is_empty())
                        .unwrap_or(round_text.as_str());
                    let guarded = guard_final_answer(text);
                    final_text = Some(guarded.answer.clone());
                    let kind = orchestration_evidence_kind(ctx.worker.kind);
                    let evidence_id =
                        format!("orch-evidence-{}-{}", ctx.worker.id, evidence.len() + 1);
                    evidence.push(orchestration_evidence_record(
                        evidence_id.clone(),
                        kind,
                        ctx.worker.id.clone(),
                        json!({
                            "summary": guarded.answer,
                            "iteration": iteration,
                        }),
                    ));
                    if ctx.worker.kind == WorkerKind::PatchProposalWorker
                        && patch_proposals.is_empty()
                    {
                        blockers.push(orchestration_blocker(
                            OrchestrationBlockerCode::InsufficientEvidence,
                            "patch proposal worker completed without preview_mutation evidence",
                            ctx.worker.id.clone(),
                        ));
                    }
                    worker_results.push(WorkerResult {
                        worker_id: ctx.worker.id.clone(),
                        kind: ctx.worker.kind,
                        status: if blockers.is_empty() {
                            WorkerResultStatus::Success
                        } else {
                            WorkerResultStatus::Blocked
                        },
                        summary: final_text.clone().unwrap_or_default(),
                        tool_results: Vec::new(),
                        evidence_refs: vec![evidence_id],
                        attempts,
                    });
                    return Ok(worker_execution_from_parts(
                        node,
                        ctx.worker,
                        worker_results,
                        evidence,
                        blockers,
                        patch_proposals,
                        final_text,
                    ));
                }

                messages.push(completion.message.clone());
                let allowed_tool_names = allowed_tools
                    .iter()
                    .map(|tool| tool.name.as_str())
                    .collect::<BTreeSet<_>>();
                let mut tool_values = Vec::new();
                let mut evidence_refs = Vec::new();
                for call in tool_calls {
                    if !allowed_tool_names.contains(call.name.as_str()) {
                        forbidden_failures += 1;
                        let error_msg = format!(
                            "worker '{}' attempted forbidden tool '{}'",
                            ctx.worker.id, call.name
                        );
                        let result = EngineResult::fail(&error_msg);
                        messages.push(Message {
                            role: MessageRole::Tool,
                            content: Some(engine_result_for_model(&result)),
                            reasoning_content: None,
                            attachments: Vec::new(),
                            tool_calls: Vec::new(),
                            engine_call_id: Some(call.id.clone()),
                        });
                        if forbidden_failures > ctx.worker.retry_budget {
                            let blocker = orchestration_blocker(
                                OrchestrationBlockerCode::ForbiddenTool,
                                error_msg,
                                ctx.worker.id.clone(),
                            );
                            return Ok(blocked_worker_execution(node, Some(ctx.worker), blocker));
                        }
                        continue;
                    }

                    let result = match self
                        .execute_orchestration_tool_call(OrchestrationToolExecutionRequest {
                            run_id: ctx.run_id,
                            session_id: ctx.session_id,
                            project_root: ctx.project_root,
                            sequencer: ctx.sequencer,
                            call: &call,
                            allowed_tools: &allowed_tools,
                            cancellation: ctx.cancellation.clone(),
                        })
                        .await?
                    {
                        Ok(result) => result,
                        Err(blocker) => {
                            return Ok(blocked_worker_execution(node, Some(ctx.worker), blocker));
                        }
                    };
                    let result_value = serde_json::to_value(&result).unwrap_or(Value::Null);
                    tool_values.push(result_value.clone());
                    let evidence_id =
                        format!("orch-evidence-{}-{}", ctx.worker.id, evidence.len() + 1);
                    let kind = if ctx.worker.kind == WorkerKind::PatchProposalWorker
                        && call.name == "preview_mutation"
                        && result.is_success()
                    {
                        OrchestrationEvidenceKind::PatchPreview
                    } else {
                        orchestration_evidence_kind(ctx.worker.kind)
                    };
                    evidence.push(orchestration_evidence_record(
                        evidence_id.clone(),
                        kind,
                        ctx.worker.id.clone(),
                        json!({
                            "tool": call.name,
                            "success": result.is_success(),
                            "result": result_value,
                        }),
                    ));
                    evidence_refs.push(evidence_id);
                    if ctx.worker.kind == WorkerKind::PatchProposalWorker
                        && call.name == "preview_mutation"
                        && result.is_success()
                    {
                        patch_proposals.push(patch_proposal_from_preview(
                            &ctx.worker.id,
                            call.id.as_str(),
                            call.arguments.clone(),
                            result.data.clone(),
                        ));
                    }
                    if result.is_failure() {
                        blockers.push(orchestration_blocker(
                            OrchestrationBlockerCode::ToolError,
                            result
                                .error_message()
                                .map(ToOwned::to_owned)
                                .unwrap_or_else(|| format!("tool '{}' failed", call.name)),
                            ctx.worker.id.clone(),
                        ));
                    }
                    let correlation_id = call_id_lookup
                        .get(&call.id)
                        .cloned()
                        .flatten()
                        .unwrap_or_else(|| call.id.as_str().to_owned());
                    messages.push(Message {
                        role: MessageRole::Tool,
                        content: Some(engine_result_for_model(&result)),
                        reasoning_content: None,
                        attachments: Vec::new(),
                        tool_calls: Vec::new(),
                        engine_call_id: Some(ToolCallId::from(correlation_id)),
                    });
                }

                if !blockers.is_empty() {
                    return Ok(worker_execution_from_parts(
                        node,
                        ctx.worker,
                        vec![WorkerResult {
                            worker_id: ctx.worker.id.clone(),
                            kind: ctx.worker.kind,
                            status: WorkerResultStatus::Blocked,
                            summary: blockers
                                .iter()
                                .map(|blocker| blocker.message.clone())
                                .collect::<Vec<_>>()
                                .join("; "),
                            tool_results: tool_values,
                            evidence_refs,
                            attempts,
                        }],
                        evidence,
                        blockers,
                        patch_proposals,
                        final_text,
                    ));
                }
            }
        }

        let blocker = orchestration_blocker(
            OrchestrationBlockerCode::BudgetExceeded,
            format!(
                "worker '{}' exceeded iteration budget {}",
                ctx.worker.id, ctx.worker.max_iterations
            ),
            ctx.worker.id.clone(),
        );
        Ok(blocked_worker_execution(node, Some(ctx.worker), blocker))
    }

    fn run_orchestration_validation_gate(
        &self,
        node: &TaskNode,
        worker: &WorkerSpec,
        state: &OrchestrationState,
    ) -> WorkerExecution {
        if let Some(blocker) = state.blockers.first().cloned() {
            return blocked_worker_execution(node, Some(worker), blocker);
        }
        let evidence_id = format!("orch-evidence-{}-validation", worker.id);
        let evidence = orchestration_evidence_record(
            evidence_id.clone(),
            OrchestrationEvidenceKind::Verification,
            worker.id.clone(),
            json!({
                "worker_results": state.worker_results.len(),
                "patch_proposals": state.patch_proposals.len(),
                "blockers": state.blockers.len(),
            }),
        );
        WorkerExecution {
            worker_result: WorkerResult {
                worker_id: worker.id.clone(),
                kind: worker.kind,
                status: WorkerResultStatus::Success,
                summary: "orchestration evidence passed validation gate".to_owned(),
                tool_results: Vec::new(),
                evidence_refs: vec![evidence_id.clone()],
                attempts: 1,
            },
            node_result: NodeExecutionResult {
                node_id: node.id.clone(),
                status: NodeExecutionStatus::Success,
                output: json!({"validation": "passed"}),
                evidence_refs: vec![evidence_id],
                blocker: None,
            },
            evidence: vec![evidence],
            blockers: Vec::new(),
            patch_proposals: Vec::new(),
            final_text: None,
        }
    }

    async fn apply_orchestration_patch_proposals(
        &self,
        input: &OrchestrationRunInput<'_>,
        state: &mut OrchestrationState,
        node: &TaskNode,
        sequencer: &RunEventSequencer,
    ) -> CoreResult<WorkerExecution> {
        let Some(apply_tool) = input
            .tools
            .iter()
            .find(|tool| tool.name == "apply_mutation")
        else {
            let blocker = orchestration_blocker(
                OrchestrationBlockerCode::UnknownTool,
                "apply_mutation is required to apply orchestration patch proposals",
                node.id.clone(),
            );
            return Ok(blocked_worker_execution(node, None, blocker));
        };
        let allowed_tools = vec![apply_tool.clone()];
        let mut evidence = Vec::new();
        let mut blockers = Vec::new();
        let mut tool_results = Vec::new();
        let mut evidence_refs = Vec::new();
        let proposal_indices = state
            .patch_proposals
            .iter()
            .enumerate()
            .filter_map(|(index, proposal)| {
                (proposal.status == PatchProposalStatus::Proposed).then_some(index)
            })
            .collect::<Vec<_>>();

        if proposal_indices.is_empty() {
            let blocker = orchestration_blocker(
                OrchestrationBlockerCode::InsufficientEvidence,
                "no patch proposals were available to apply",
                node.id.clone(),
            );
            return Ok(blocked_worker_execution(node, None, blocker));
        }

        for index in proposal_indices {
            let arguments = state.patch_proposals[index].arguments.clone();
            let call = EngineCall {
                id: ToolCallId::new(),
                name: "apply_mutation".to_owned(),
                arguments,
            };
            let result = match self
                .execute_orchestration_tool_call(OrchestrationToolExecutionRequest {
                    run_id: input.run_id,
                    session_id: input.session_id,
                    project_root: input.project_root,
                    sequencer,
                    call: &call,
                    allowed_tools: &allowed_tools,
                    cancellation: input.cancellation.clone(),
                })
                .await?
            {
                Ok(result) => result,
                Err(blocker) => {
                    blockers.push(blocker);
                    break;
                }
            };
            let result_value = serde_json::to_value(&result).unwrap_or(Value::Null);
            tool_results.push(result_value.clone());
            let evidence_id = format!("orch-evidence-apply-{}", evidence.len() + 1);
            if result.is_success() {
                state.patch_proposals[index].status = PatchProposalStatus::Applied;
                evidence.push(orchestration_evidence_record(
                    evidence_id.clone(),
                    OrchestrationEvidenceKind::PatchApplied,
                    node.id.clone(),
                    json!({
                        "proposal_id": state.patch_proposals[index].id,
                        "result": result_value,
                    }),
                ));
            } else {
                state.patch_proposals[index].status = PatchProposalStatus::Conflict;
                evidence.push(orchestration_evidence_record(
                    evidence_id.clone(),
                    OrchestrationEvidenceKind::Blocker,
                    node.id.clone(),
                    json!({
                        "proposal_id": state.patch_proposals[index].id,
                        "result": result_value,
                    }),
                ));
                blockers.push(orchestration_blocker(
                    OrchestrationBlockerCode::MutationConflict,
                    result
                        .error_message()
                        .map(ToOwned::to_owned)
                        .unwrap_or_else(|| "patch proposal failed to apply".to_owned()),
                    node.id.clone(),
                ));
            }
            evidence_refs.push(evidence_id);
            if !blockers.is_empty() {
                break;
            }
        }

        let status = if blockers.is_empty() {
            WorkerResultStatus::Success
        } else {
            WorkerResultStatus::Blocked
        };
        let summary = if blockers.is_empty() {
            "patch proposals applied through the main runtime".to_owned()
        } else {
            blockers
                .iter()
                .map(|blocker| blocker.message.clone())
                .collect::<Vec<_>>()
                .join("; ")
        };
        Ok(WorkerExecution {
            worker_result: WorkerResult {
                worker_id: "apply_proposals".to_owned(),
                kind: WorkerKind::PatchProposalWorker,
                status,
                summary: summary.clone(),
                tool_results,
                evidence_refs: evidence_refs.clone(),
                attempts: 1,
            },
            node_result: NodeExecutionResult {
                node_id: node.id.clone(),
                status: if blockers.is_empty() {
                    NodeExecutionStatus::Success
                } else {
                    NodeExecutionStatus::Blocked
                },
                output: json!({"summary": summary}),
                evidence_refs,
                blocker: blockers.first().cloned(),
            },
            evidence,
            blockers,
            patch_proposals: Vec::new(),
            final_text: None,
        })
    }

    async fn execute_orchestration_tool_call(
        &self,
        request: OrchestrationToolExecutionRequest<'_>,
    ) -> CoreResult<Result<EngineResult, OrchestrationBlocker>> {
        let run_id = request.run_id;
        let session_id = request.session_id;
        let project_root = request.project_root;
        let sequencer = request.sequencer;
        let call = request.call;
        let allowed_tools = request.allowed_tools;
        let cancellation = request.cancellation;

        let start_event = {
            let mut sequence = sequencer.sequence.lock().await;
            self.emit(
                run_id,
                session_id,
                &mut sequence,
                EventPayload::EngineCallStarted(EngineCallStartedPayload {
                    engine_call: call.clone(),
                }),
            )
            .await?
        };
        {
            let mut sequence = sequencer.sequence.lock().await;
            self.emit_run_activity(
                run_id,
                session_id,
                &mut sequence,
                tool_activity_payload(
                    call,
                    RunActivityStatus::Running,
                    None,
                    vec![start_event.id.clone()],
                ),
            )
            .await?;
        }

        let permission_request = self.permission_request(call, allowed_tools, None);
        let prompt_needed = self.permissions.needs_user_prompt(&permission_request);
        if prompt_needed {
            let permission_event = {
                let mut sequence = sequencer.sequence.lock().await;
                self.emit(
                    run_id,
                    session_id,
                    &mut sequence,
                    EventPayload::PermissionRequest(permission_request.clone()),
                )
                .await?
            };
            let mut sequence = sequencer.sequence.lock().await;
            self.emit_run_activity(
                run_id,
                session_id,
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
        let record =
            permission_decision_record(&permission_request, &resolution, run_id, session_id);
        let permission_resolved_event = {
            let mut sequence = sequencer.sequence.lock().await;
            self.emit(
                run_id,
                session_id,
                &mut sequence,
                EventPayload::PermissionResolved(PermissionResolvedPayload {
                    request_id: permission_request.id.clone(),
                    decision,
                    record: Some(record),
                }),
            )
            .await?
        };
        if prompt_needed {
            let mut sequence = sequencer.sequence.lock().await;
            self.emit_run_activity(
                run_id,
                session_id,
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

        if decision == PermissionDecision::Deny {
            let reason_text = resolution
                .reason
                .unwrap_or_else(|| "no reason provided".to_owned());
            let message = format!(
                "permission denied for orchestration tool {}: {reason_text}",
                call.name
            );
            let error_event = {
                let mut sequence = sequencer.sequence.lock().await;
                self.emit(
                    run_id,
                    session_id,
                    &mut sequence,
                    EventPayload::Error(ErrorPayload {
                        error: message.clone(),
                        envelope: Some(ErrorEnvelope::new(
                            ErrorCode::PermissionDenied,
                            message.clone(),
                        )),
                    }),
                )
                .await?
            };
            let mut sequence = sequencer.sequence.lock().await;
            self.emit_run_activity(
                run_id,
                session_id,
                &mut sequence,
                terminal_activity(
                    run_id,
                    RunActivityStatus::Blocked,
                    "Orchestration blocked",
                    &message,
                    vec![error_event.id.clone()],
                ),
            )
            .await?;
            return Ok(Err(orchestration_blocker(
                OrchestrationBlockerCode::PermissionDenied,
                message,
                call.name.clone(),
            )));
        }

        if cancellation.is_cancelled() {
            return Ok(Err(orchestration_blocker(
                OrchestrationBlockerCode::Cancelled,
                "orchestration cancelled before tool execution",
                call.name.clone(),
            )));
        }

        let result = {
            let mut sequence = sequencer.sequence.lock().await;
            self.execute_tool_call_with_hooks(ToolExecutionRequest {
                run_id,
                session_id,
                project_root,
                sequence: &mut sequence,
                call,
                cancellation,
            })
            .await?
        };

        let result_event = {
            let mut sequence = sequencer.sequence.lock().await;
            self.emit(
                run_id,
                session_id,
                &mut sequence,
                EventPayload::EngineCallFinished(EngineCallFinishedPayload {
                    engine_call_id: call.id.clone(),
                    result: result.clone(),
                }),
            )
            .await?
        };
        let mut sequence = sequencer.sequence.lock().await;
        self.emit_run_activity(
            run_id,
            session_id,
            &mut sequence,
            tool_activity_payload(
                call,
                if result.is_success() {
                    RunActivityStatus::Succeeded
                } else {
                    RunActivityStatus::Failed
                },
                Some(&result),
                vec![result_event.id.clone()],
            ),
        )
        .await?;
        Ok(Ok(result))
    }

    async fn record_orchestration_usage(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        model_name: &str,
        sequencer: &RunEventSequencer,
        usage: opend_protocol::TokenUsage,
    ) -> CoreResult<()> {
        self.sessions
            .add_usage(session_id.clone(), usage.clone())
            .await?;
        let estimate = self.config.cost_ledger.estimate(model_name, &usage);
        if estimate.cost_usd > 0.0 {
            self.sessions
                .add_cost(session_id.clone(), estimate.cost_usd)
                .await?;
        }
        let mut sequence = sequencer.sequence.lock().await;
        self.emit(
            run_id,
            session_id,
            &mut sequence,
            EventPayload::UsageUpdated(UsageUpdatedPayload { usage }),
        )
        .await?;
        Ok(())
    }

    async fn create_orchestration_checkpoint(
        &self,
        request: OrchestrationCheckpointRequest<'_>,
    ) -> CoreResult<Option<RuntimeEvent>> {
        let run_id = request.run_id;
        let session_id = request.session_id;
        let sequencer = request.sequencer;
        let label = request.label;
        let trigger = request.trigger;
        let description = request.description;
        let state = request.state;

        let runtime_state = json!({
            "run_id": run_id.as_str(),
            "orchestration": state,
        });
        let checkpoint_id = self
            .sessions
            .create_runtime_checkpoint(
                session_id.clone(),
                label.to_owned(),
                trigger.to_owned(),
                description.to_owned(),
                runtime_state,
            )
            .await?;
        let Some(checkpoint_id) = checkpoint_id else {
            return Ok(None);
        };
        let event = {
            let mut sequence = sequencer.sequence.lock().await;
            self.emit(
                run_id,
                session_id,
                &mut sequence,
                EventPayload::CheckpointCreated(CheckpointCreatedPayload { checkpoint_id }),
            )
            .await?
        };
        let mut sequence = sequencer.sequence.lock().await;
        self.emit_run_activity(
            run_id,
            session_id,
            &mut sequence,
            RunActivityPayload {
                activity_id: format!(
                    "run:{}:orchestration-checkpoint:{}",
                    run_id.as_str(),
                    event.sequence
                ),
                kind: RunActivityKind::Checkpoint,
                status: RunActivityStatus::Succeeded,
                title: "Orchestration checkpoint saved".to_owned(),
                detail: Some(description.to_owned()),
                target: Some(label.to_owned()),
                visibility: RunActivityVisibility::Debug,
                evidence_event_ids: vec![event.id.clone()],
                engine_call_id: None,
                permission_request_id: None,
                duration_ms: None,
                diagnostics: Some(orchestration_diagnostics(state, &[trigger.to_owned()])),
            },
        )
        .await?;
        Ok(Some(event))
    }

    async fn emit_orchestration_activity(
        &self,
        request: OrchestrationActivityRequest<'_>,
    ) -> CoreResult<RuntimeEvent> {
        let run_id = request.run_id;
        let session_id = request.session_id;
        let sequencer = request.sequencer;

        let mut sequence = sequencer.sequence.lock().await;
        self.emit_run_activity(
            run_id,
            session_id,
            &mut sequence,
            RunActivityPayload {
                activity_id: format!("run:{}:{}", run_id.as_str(), request.activity_id),
                kind: RunActivityKind::Thinking,
                status: request.status,
                title: request.title.to_owned(),
                detail: request.detail,
                target: request.target,
                visibility: RunActivityVisibility::Summary,
                evidence_event_ids: Vec::new(),
                engine_call_id: None,
                permission_request_id: None,
                duration_ms: None,
                diagnostics: Some(request.diagnostics),
            },
        )
        .await
    }

    async fn finish_orchestration_run(
        &self,
        input: OrchestrationRunInput<'_>,
        state: OrchestrationState,
        finish_reason: &str,
        content: String,
    ) -> CoreResult<RunOutcome> {
        let final_message = Message {
            role: MessageRole::Assistant,
            content: Some(content.clone()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        };
        self.emit_buffered_text_delta(input.run_id, input.session_id, input.sequence, &content)
            .await?;
        self.run_pre_response_hooks(ResponseHookRequest {
            run_id: input.run_id,
            session_id: input.session_id,
            project_root: input.project_root,
            sequence: input.sequence,
            message: &final_message,
            finish_reason: Some(finish_reason),
            cancellation: input.cancellation.clone(),
        })
        .await?;
        self.sessions
            .append_message(
                input.session_id.clone(),
                session_message(redacted_message(final_message.clone())),
            )
            .await?;
        let completion = ModelCompletion {
            message: final_message.clone(),
            finish_reason: Some(finish_reason.to_owned()),
            usage: None,
        };
        self.emit_completion(input.run_id, input.session_id, input.sequence, &completion)
            .await?;
        let mut hook_request = ResponseHookRequest {
            run_id: input.run_id,
            session_id: input.session_id,
            project_root: input.project_root,
            sequence: input.sequence,
            message: &final_message,
            finish_reason: Some(finish_reason),
            cancellation: input.cancellation,
        };
        self.run_response_hooks(HookPhase::PostResponse, &mut hook_request)
            .await?;
        let done_event = self
            .emit(
                input.run_id,
                input.session_id,
                input.sequence,
                EventPayload::Done(DonePayload {
                    message: Some(final_message.clone()),
                    usage: None,
                    finish_reason: Some(finish_reason.to_owned()),
                }),
            )
            .await?;
        self.emit_run_activity(
            input.run_id,
            input.session_id,
            input.sequence,
            RunActivityPayload {
                activity_id: run_activity_final_id(input.run_id),
                kind: RunActivityKind::FinalResponse,
                status: if state.status == OrchestrationStatus::Completed {
                    RunActivityStatus::Succeeded
                } else {
                    RunActivityStatus::Blocked
                },
                title: "Orchestrated response ready".to_owned(),
                detail: Some(finish_reason.to_owned()),
                target: None,
                visibility: RunActivityVisibility::Summary,
                evidence_event_ids: vec![done_event.id.clone()],
                engine_call_id: None,
                permission_request_id: None,
                duration_ms: None,
                diagnostics: Some(orchestration_diagnostics(
                    &state,
                    &[finish_reason.to_owned()],
                )),
            },
        )
        .await?;
        if state.status == OrchestrationStatus::Completed {
            self.complete_task_plan_if_running(
                input.run_id,
                input.session_id,
                input.sequence,
                crate::run_control::PlanVerificationEvidence {
                    has_tool_evidence: true,
                    has_mutation_evidence: true,
                    final_response: Some(content.clone()),
                    notes: vec!["orchestration_completed".to_owned()],
                },
            )
            .await?;
        }
        Ok(RunOutcome {
            run_id: input.run_id.clone(),
            session_id: input.session_id.clone(),
            message: Some(final_message),
            finish_reason: Some(finish_reason.to_owned()),
            cancelled: false,
            interrupted: false,
        })
    }

    async fn run_execution_graph_mvp(
        &self,
        input: ExecutionGraphRunInput<'_>,
    ) -> CoreResult<ExecutionGraphRunOutput> {
        let needs_web_research = input.intent.is_some_and(|intent| intent.needs_web_research);
        let needs_tool_draft = input.intent.is_some_and(|intent| intent.needs_tool_draft);
        let needs_skill_draft = input.intent.is_some_and(|intent| intent.needs_skill_draft);
        let graph_runtime_config = ExecutionGraphRuntimeConfig {
            max_tool_drafts_per_run: self.config.capability_runtime.max_tool_drafts_per_run,
        };
        let graph = crate::build_execution_graph(ExecutionGraphPlanInput {
            user_request: input.user_request,
            task: input.task,
            capability_map: input.capability_map,
            needs_web_research,
            needs_tool_draft,
            needs_skill_draft,
            runtime_config: &graph_runtime_config,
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
                        .unwrap_or_else(|| EngineResult::fail("web research did not run"));
                    let evidence_id = format!("evidence-{}", state.evidence_pool.len() + 1);
                    let status = if result.is_success() {
                        NodeResultStatus::Success
                    } else {
                        NodeResultStatus::Blocked
                    };
                    let error = result.error_message().map(ToOwned::to_owned);
                    state.add_evidence(evidence_record(
                        evidence_id.clone(),
                        if result.is_success() {
                            EvidenceKind::ToolEvidence
                        } else {
                            EvidenceKind::BlockerEvidence
                        },
                        node.id.clone(),
                        json!({
                            "success": result.is_success(),
                            "output": result.output_text(),
                            "error": error,
                        }),
                        EvidenceValidity::Valid,
                    ));
                    if result.is_failure() {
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
                            "success": result.is_success(),
                            "output": result.output_text(),
                            "error": error,
                        }),
                        vec![evidence_id],
                        if result.is_success() {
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
                GraphNodeKind::EngineCall | GraphNodeKind::Replan => {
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

    fn permission_request(
        &self,
        call: &EngineCall,
        tools: &[EngineActionDefinition],
        plan_step_context: Option<&crate::run_control::CurrentPlanStepContext>,
    ) -> PermissionRequest {
        let classification =
            classify_tool_call_with_patterns(call, tools, &self.config.denied_command_patterns);
        let mut context = json!({
            "tool_name": &call.name,
            "summary": classification.summary,
            "permission_key": classification.permission_key,
            "arguments": &call.arguments,
        });
        if let Some(step) = plan_step_context {
            context["task_run_step"] = json!({
                "plan_id": step.plan_id.as_str(),
                "plan_revision": step.plan_revision,
                "step_id": &step.step_id,
                "title": &step.title,
                "kind": step.kind,
                "risk": step.risk,
                "target_refs": &step.target_refs,
                "checkpoint_policy": step.checkpoint_policy,
                "expected_effects": &step.expected_effects,
                "done_when": &step.done_when,
                "allowed_tool_groups": &step.allowed_tool_groups,
                "forbidden_tool_groups": &step.forbidden_tool_groups,
            });
        }
        PermissionRequest {
            id: RequestId::new(),
            action: classification.action,
            mode: self.config.permission_mode,
            risk: classification.risk,
            dangerous: classification.risk == PermissionRisk::Dangerous,
            reason: classification.reason,
            context,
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
                engine_call_id: None,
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
                engine_call_id: None,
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
    ) -> CoreResult<EngineResult> {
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
            EngineResult::fail(format!(
                "pre_tool_call hook blocked tool '{}': {}",
                request.call.name, pre_hook.summary
            ))
        } else {
            self.tools
                .execute_cancellable(
                    EngineContext {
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
            HookPhase::PreToolCall => &self.config.hooks.pre_engine_call,
            HookPhase::PostToolCall => &self.config.hooks.post_engine_call,
            HookPhase::PreResponse => &self.config.hooks.pre_response,
            HookPhase::PostResponse => &self.config.hooks.post_response,
        };
        if hooks.is_empty() {
            return Ok(None);
        }

        let mut summaries = Vec::new();
        let mut failed = 0usize;
        for (index, hook) in hooks.iter().enumerate() {
            let hook_call = EngineCall {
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
                    EventPayload::EngineCallStarted(EngineCallStartedPayload {
                        engine_call: hook_call.clone(),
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
                    engine_call_id: Some(hook_call.id.clone()),
                    permission_request_id: None,
                    duration_ms: None,
                    diagnostics: None,
                },
            )
            .await?;
            let hook_result = self
                .tools
                .execute_cancellable(
                    EngineContext {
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
                    EventPayload::EngineCallFinished(EngineCallFinishedPayload {
                        engine_call_id: hook_call.id.clone(),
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
                    status: if hook_result.is_success() {
                        RunActivityStatus::Succeeded
                    } else {
                        RunActivityStatus::Failed
                    },
                    title: hook_activity_title(
                        request.phase,
                        if hook_result.is_success() {
                            RunActivityStatus::Succeeded
                        } else {
                            RunActivityStatus::Failed
                        },
                    )
                    .to_owned(),
                    detail: Some(trim_activity_detail(
                        hook_result
                            .error_message()
                            .unwrap_or_else(|| hook_result.output_text()),
                    )),
                    target: Some(hook.clone()),
                    visibility: RunActivityVisibility::Debug,
                    evidence_event_ids: vec![result_event.id.clone()],
                    engine_call_id: Some(hook_call.id.clone()),
                    permission_request_id: None,
                    duration_ms: None,
                    diagnostics: None,
                },
            )
            .await?;
            if hook_result.is_failure() {
                failed += 1;
            }
            summaries.push(format!(
                "{}:{}",
                hook,
                if hook_result.is_success() {
                    "ok"
                } else {
                    "failed"
                }
            ));
        }

        let summary = format!(
            "{} hooks for {} completed: {}",
            hook_phase_name(request.phase),
            request.call.name,
            summaries.join(", ")
        );
        let summary = if let Some(result) = request.result {
            format!("{}; tool_success={}", summary, result.is_success())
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
        call: &EngineCall,
        result: &EngineResult,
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
        if result.is_failure() {
            if matches!(stage, crate::CodeRunStage::Verify) {
                state.remaining_budget.max_verify_retries =
                    state.remaining_budget.max_verify_retries.saturating_sub(1);
                if state.remaining_budget.max_verify_retries == 0 {
                    state.status = crate::CodeRunStatus::Blocked;
                }
            }
            return Ok(());
        }
        if !result.file_changes().is_empty() {
            state.remaining_budget.max_edit_rounds =
                state.remaining_budget.max_edit_rounds.saturating_sub(1);
        }
        let next = if !result.file_changes().is_empty() {
            crate::CodeRunStage::Verify
        } else if result.command_output().is_some() {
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
            ("unicode trigger", "model_timeout")
        } else {
            ("unicode trigger", "model_transient_error")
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
        self.cancel_task_run_if_active(run_id, session_id, sequence, "model request cancelled")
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
        let event = self.budget_runtime_event(event).await?;
        self.sessions.append_event(event.clone()).await?;
        self.events.publish(event.clone()).await?;
        Ok(event)
    }

    async fn budget_runtime_event(&self, mut event: RuntimeEvent) -> CoreResult<RuntimeEvent> {
        match &mut event.payload {
            EventPayload::EngineCallStarted(payload) => {
                budget_engine_call_arguments(
                    self.sessions.as_ref(),
                    &event.session_id,
                    &mut payload.engine_call.arguments,
                    &self.config.event_budget,
                )
                .await?;
            }
            EventPayload::EngineCallFinished(payload) => {
                budget_engine_result(
                    self.sessions.as_ref(),
                    &event.session_id,
                    &mut payload.result,
                    &self.config.event_budget,
                )
                .await?;
            }
            _ => {}
        }
        let event_json_bytes = if matches!(event.payload, EventPayload::EngineCallFinished(_)) {
            serde_json::to_vec(&event).ok().map(|bytes| bytes.len())
        } else {
            None
        };
        if let (Some(serialized_bytes), EventPayload::EngineCallFinished(payload)) =
            (event_json_bytes, &mut event.payload)
        {
            if serialized_bytes > self.config.event_budget.event_jsonl_max_bytes {
                insert_diagnostic_value(
                    &mut payload.result.diagnostics,
                    "event_jsonl_budget",
                    json!({
                        "truncated": true,
                        "serialized_bytes": serialized_bytes,
                        "limit_bytes": self.config.event_budget.event_jsonl_max_bytes,
                    }),
                );
            }
        }
        Ok(event)
    }
}

struct ToolArgumentDeltaBudget {
    seen: HashMap<u64, usize>,
    omitted: BTreeSet<u64>,
    limit: usize,
}

impl ToolArgumentDeltaBudget {
    fn new(limit: usize) -> Self {
        Self {
            seen: HashMap::new(),
            omitted: BTreeSet::new(),
            limit,
        }
    }

    fn filter(&mut self, index: u64, delta: Option<String>) -> Option<String> {
        let delta = delta?;
        let seen = self.seen.entry(index).or_default();
        if *seen >= self.limit {
            if self.omitted.insert(index) {
                return Some(format!(
                    "... arguments_delta omitted after {} bytes ...",
                    self.limit
                ));
            }
            return None;
        }

        let remaining = self.limit - *seen;
        if delta.len() <= remaining {
            *seen += delta.len();
            return Some(delta);
        }

        *seen = self.limit;
        let mut preview = take_utf8_prefix(&delta, remaining);
        if self.omitted.insert(index) {
            preview.push_str(&format!(
                "\n... arguments_delta omitted after {} bytes ...",
                self.limit
            ));
        }
        Some(preview)
    }
}

impl Default for ToolArgumentDeltaBudget {
    fn default() -> Self {
        Self::new(TOOL_ARGUMENT_DELTA_LIMIT)
    }
}

fn budget_json_value<'a>(
    store: &'a dyn SessionStore,
    session_id: &'a SessionId,
    value: &'a mut Value,
    origin: &'a str,
    budget: &'a EventBudgetConfig,
) -> BoxFuture<'a, CoreResult<()>> {
    async move {
        match value {
            Value::Object(map) => {
                let keys = map.keys().cloned().collect::<Vec<_>>();
                for key in keys {
                    let large_text = map
                        .get(&key)
                        .and_then(Value::as_str)
                        .filter(|text| text.len() > budget.inline_string_threshold_bytes)
                        .map(ToOwned::to_owned);
                    if let Some(text) = large_text {
                        let preview = truncate_chars(&text, budget.preview_bytes);
                        if let Some(reference) = store_text_artifact(
                            store,
                            session_id,
                            &text,
                            "text/plain",
                            origin,
                            Some(preview.clone()),
                        )
                        .await?
                        {
                            map.remove(&key);
                            map.insert(format!("{key}_ref"), artifact_ref_json(&reference));
                            map.insert(format!("{key}_preview"), Value::String(preview));
                        } else if let Some(entry) = map.get_mut(&key) {
                            *entry = Value::String(preview);
                        }
                        continue;
                    }
                    let Some(entry) = map.get_mut(&key) else {
                        continue;
                    };
                    budget_json_value(store, session_id, entry, origin, budget).await?;
                }
            }
            Value::Array(items) => {
                for item in items {
                    budget_json_value(store, session_id, item, origin, budget).await?;
                }
            }
            Value::String(text) if text.len() > budget.inline_string_threshold_bytes => {
                let original = text.clone();
                let preview = truncate_chars(&original, budget.preview_bytes);
                if let Some(reference) = store_text_artifact(
                    store,
                    session_id,
                    &original,
                    "text/plain",
                    origin,
                    Some(preview.clone()),
                )
                .await?
                {
                    *value = artifact_ref_json(&reference);
                } else {
                    *text = preview;
                }
            }
            _ => {}
        }
        Ok(())
    }
    .boxed()
}

async fn budget_engine_call_arguments(
    store: &dyn SessionStore,
    session_id: &SessionId,
    arguments: &mut Value,
    budget: &EventBudgetConfig,
) -> CoreResult<()> {
    budget_json_value(store, session_id, arguments, "tool_argument", budget).await
}

async fn budget_engine_result(
    store: &dyn SessionStore,
    session_id: &SessionId,
    result: &mut EngineResult,
    budget: &EventBudgetConfig,
) -> CoreResult<()> {
    if result.summary.len() > budget.inline_string_threshold_bytes {
        let original = result.summary.clone();
        let preview = truncate_chars(&original, budget.preview_bytes);
        if let Some(reference) = store_text_artifact(
            store,
            session_id,
            &original,
            "text/plain",
            "engine_result_summary",
            Some(preview.clone()),
        )
        .await?
        {
            result.summary = preview;
            insert_diagnostic_ref(&mut result.diagnostics, "summary_ref", reference);
        } else {
            result.summary = preview;
        }
    }

    budget_json_value(
        store,
        session_id,
        &mut result.data,
        "engine_result_data",
        budget,
    )
    .await?;

    let mut additional_artifacts = Vec::new();
    for artifact in &mut result.artifacts {
        budget_engine_artifact(
            store,
            session_id,
            artifact,
            &mut additional_artifacts,
            budget,
        )
        .await?;
    }
    result.artifacts.extend(additional_artifacts);

    for effect in &mut result.effects {
        if let EngineEffect::WriteFile { change } = effect {
            budget_file_change(store, session_id, change, budget).await?;
        }
    }

    Ok(())
}

async fn budget_engine_artifact(
    store: &dyn SessionStore,
    session_id: &SessionId,
    artifact: &mut EngineArtifact,
    additional_artifacts: &mut Vec<EngineArtifact>,
    budget: &EventBudgetConfig,
) -> CoreResult<()> {
    match artifact {
        EngineArtifact::ArtifactRef { .. } => {}
        EngineArtifact::Text { text, .. } if text.len() > budget.inline_string_threshold_bytes => {
            let original = text.clone();
            let preview = truncate_chars(&original, budget.preview_bytes);
            if let Some(reference) = store_text_artifact(
                store,
                session_id,
                &original,
                "text/plain",
                "engine_text_artifact",
                Some(preview.clone()),
            )
            .await?
            {
                *text = preview;
                additional_artifacts.push(EngineArtifact::ArtifactRef { reference });
            } else {
                *text = preview;
            }
        }
        EngineArtifact::Text { .. } => {}
        EngineArtifact::Json { value, .. } => {
            budget_json_value(store, session_id, value, "engine_json_artifact", budget).await?;
        }
        EngineArtifact::Command { output } => {
            budget_command_output(store, session_id, output, budget).await?;
        }
        EngineArtifact::FileChange { change } => {
            budget_file_change(store, session_id, change, budget).await?;
        }
        EngineArtifact::Diff {
            diff,
            diff_ref,
            diff_truncated,
            ..
        } => {
            budget_diff_string(store, session_id, diff, diff_ref, diff_truncated, budget).await?;
        }
        EngineArtifact::WebSource { .. } | EngineArtifact::Table { .. } => {}
    }
    Ok(())
}

async fn budget_command_output(
    store: &dyn SessionStore,
    session_id: &SessionId,
    output: &mut CommandOutput,
    budget: &EventBudgetConfig,
) -> CoreResult<()> {
    budget_string_with_ref(
        store,
        session_id,
        &mut output.stdout,
        &mut output.stdout_ref,
        "text/plain",
        "command_stdout",
        budget,
    )
    .await?;
    budget_string_with_ref(
        store,
        session_id,
        &mut output.stderr,
        &mut output.stderr_ref,
        "text/plain",
        "command_stderr",
        budget,
    )
    .await?;
    if output.stdout_ref.is_some() || output.stderr_ref.is_some() {
        output.truncated = true;
    }
    Ok(())
}

async fn budget_file_change(
    store: &dyn SessionStore,
    session_id: &SessionId,
    change: &mut FileChange,
    budget: &EventBudgetConfig,
) -> CoreResult<()> {
    let Some(diff) = &mut change.diff else {
        return Ok(());
    };
    budget_diff_string(
        store,
        session_id,
        diff,
        &mut change.diff_ref,
        &mut change.diff_truncated,
        budget,
    )
    .await
}

async fn budget_diff_string(
    store: &dyn SessionStore,
    session_id: &SessionId,
    diff: &mut String,
    diff_ref: &mut Option<ArtifactRef>,
    diff_truncated: &mut bool,
    budget: &EventBudgetConfig,
) -> CoreResult<()> {
    budget_string_with_ref(
        store,
        session_id,
        diff,
        diff_ref,
        "text/x-diff",
        "diff",
        budget,
    )
    .await?;
    if diff_ref.is_some() {
        *diff_truncated = true;
    }
    Ok(())
}

async fn budget_string_with_ref(
    store: &dyn SessionStore,
    session_id: &SessionId,
    value: &mut String,
    reference_slot: &mut Option<ArtifactRef>,
    mime_type: &str,
    origin: &str,
    budget: &EventBudgetConfig,
) -> CoreResult<()> {
    if value.len() <= budget.inline_string_threshold_bytes || reference_slot.is_some() {
        return Ok(());
    }
    let original = value.clone();
    let preview = truncate_chars(&original, budget.preview_bytes);
    if let Some(reference) = store_text_artifact(
        store,
        session_id,
        &original,
        mime_type,
        origin,
        Some(preview.clone()),
    )
    .await?
    {
        *value = preview;
        *reference_slot = Some(reference);
    } else {
        *value = preview;
    }
    Ok(())
}

async fn store_text_artifact(
    store: &dyn SessionStore,
    session_id: &SessionId,
    text: &str,
    mime_type: &str,
    origin: &str,
    preview: Option<String>,
) -> CoreResult<Option<ArtifactRef>> {
    store
        .store_artifact(
            session_id.clone(),
            text.as_bytes().to_vec(),
            mime_type.to_owned(),
            preview,
            Some(origin.to_owned()),
            Some("trusted".to_owned()),
        )
        .await
}

fn artifact_ref_json(reference: &ArtifactRef) -> Value {
    serde_json::to_value(reference).unwrap_or(Value::Null)
}

fn insert_diagnostic_ref(diagnostics: &mut Value, key: &str, reference: ArtifactRef) {
    insert_diagnostic_value(diagnostics, key, artifact_ref_json(&reference));
}

fn insert_diagnostic_value(diagnostics: &mut Value, key: &str, value: Value) {
    if !diagnostics.is_object() {
        *diagnostics = Value::Object(Map::new());
    }
    if let Some(map) = diagnostics.as_object_mut() {
        map.insert(key.to_owned(), value);
    }
}

fn take_utf8_prefix(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn find_node<'a>(plan: &'a OrchestrationPlan, node_id: &str) -> Option<&'a TaskNode> {
    plan.nodes.iter().find(|node| node.id == node_id)
}

fn apply_worker_execution(state: &mut OrchestrationState, execution: WorkerExecution) {
    for evidence in execution.evidence {
        state.add_evidence(evidence);
    }
    for proposal in execution.patch_proposals {
        state.add_patch_proposal(proposal);
    }
    for blocker in execution.blockers {
        state.add_blocker(blocker);
    }
    state.record_worker_result(execution.worker_result);
    state.record_node_result(execution.node_result);
}

fn worker_allowed_tool_definitions(
    worker: &WorkerSpec,
    tools: &[EngineActionDefinition],
) -> Vec<EngineActionDefinition> {
    let allowed = worker
        .allowed_tools
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    tools
        .iter()
        .filter(|tool| allowed.contains(tool.name.as_str()))
        .cloned()
        .collect()
}

fn orchestration_worker_prompt(
    worker: &WorkerSpec,
    task: &crate::TaskCompilation,
    plan: &OrchestrationPlan,
    state: &OrchestrationState,
) -> String {
    let special = match worker.kind {
        WorkerKind::PatchProposalWorker => {
            "You may preview a mutation, but you must not directly apply or write it. Return a blocker if preview_mutation is unavailable."
        }
        WorkerKind::VerificationWorker => {
            "Run only bounded verification that is relevant to the applied proposal. Respect command permissions and timeouts."
        }
        WorkerKind::SynthesisWorker => {
            "Synthesize only from the provided worker results, patch proposals, evidence, and blockers. Do not invent hidden work."
        }
        WorkerKind::ContextWorker | WorkerKind::ResearchWorker | WorkerKind::CodeAnalysisWorker => {
            "This is a read-only worker. Do not request write, shell mutation, install, or dynamic invoke tools."
        }
        WorkerKind::ValidationGate => "Validate evidence using rules only; do not call tools.",
    };
    format!(
        "You are {} in a manager-controlled orchestration run.\n\
         Goal: {}\n\
         Task goal: {:?}; target: {:?}.\n\
         Done when: {}\n\
         Allowed tools: {}\n\
         Forbidden tools: {}\n\
         Plan id: {}; plan mode: {:?}.\n\
         Current orchestration state: {}\n\
         {}",
        worker.title,
        worker.goal,
        task.primary_goal,
        task.target.kind,
        task.done_when.description,
        worker.allowed_tools.join(", "),
        worker.forbidden_tools.join(", "),
        plan.plan_id,
        plan.mode,
        orchestration_state_summary(state),
        special
    )
}

fn orchestration_state_summary(state: &OrchestrationState) -> String {
    serde_json::to_string(&json!({
        "status": format!("{:?}", state.status),
        "worker_results": state.worker_results.iter().map(|result| {
            json!({
                "worker_id": result.worker_id,
                "kind": format!("{:?}", result.kind),
                "status": format!("{:?}", result.status),
                "summary": result.summary,
            })
        }).collect::<Vec<_>>(),
        "patch_proposals": state.patch_proposals.iter().map(|proposal| {
            json!({
                "id": proposal.id,
                "path": proposal.path,
                "status": format!("{:?}", proposal.status),
                "diff": proposal.diff,
            })
        }).collect::<Vec<_>>(),
        "blockers": state.blockers.iter().map(|blocker| {
            json!({
                "code": format!("{:?}", blocker.code),
                "message": blocker.message,
                "source": blocker.source,
            })
        }).collect::<Vec<_>>(),
    }))
    .unwrap_or_else(|_| "{}".to_owned())
}

fn orchestration_evidence_kind(kind: WorkerKind) -> OrchestrationEvidenceKind {
    match kind {
        WorkerKind::ContextWorker => OrchestrationEvidenceKind::Context,
        WorkerKind::ResearchWorker => OrchestrationEvidenceKind::Research,
        WorkerKind::CodeAnalysisWorker => OrchestrationEvidenceKind::CodeAnalysis,
        WorkerKind::PatchProposalWorker => OrchestrationEvidenceKind::PatchPreview,
        WorkerKind::VerificationWorker | WorkerKind::ValidationGate => {
            OrchestrationEvidenceKind::Verification
        }
        WorkerKind::SynthesisWorker => OrchestrationEvidenceKind::Synthesis,
    }
}

fn orchestration_has_cancelled(state: &OrchestrationState) -> bool {
    state
        .blockers
        .iter()
        .any(|blocker| blocker.code == OrchestrationBlockerCode::Cancelled)
}

fn blocked_worker_execution(
    node: &TaskNode,
    worker: Option<&WorkerSpec>,
    blocker: OrchestrationBlocker,
) -> WorkerExecution {
    let worker_id = worker
        .map(|worker| worker.id.clone())
        .unwrap_or_else(|| node.id.clone());
    let kind = worker
        .map(|worker| worker.kind)
        .unwrap_or(WorkerKind::ValidationGate);
    let status = if blocker.code == OrchestrationBlockerCode::Cancelled {
        WorkerResultStatus::Cancelled
    } else {
        WorkerResultStatus::Blocked
    };
    WorkerExecution {
        worker_result: WorkerResult {
            worker_id,
            kind,
            status,
            summary: blocker.message.clone(),
            tool_results: Vec::new(),
            evidence_refs: Vec::new(),
            attempts: 1,
        },
        node_result: NodeExecutionResult {
            node_id: node.id.clone(),
            status: NodeExecutionStatus::Blocked,
            output: json!({}),
            evidence_refs: Vec::new(),
            blocker: Some(blocker.clone()),
        },
        evidence: Vec::new(),
        blockers: vec![blocker],
        patch_proposals: Vec::new(),
        final_text: None,
    }
}

fn worker_execution_from_parts(
    node: &TaskNode,
    worker: &WorkerSpec,
    mut worker_results: Vec<WorkerResult>,
    evidence: Vec<opend_orchestration_engine::OrchestrationEvidence>,
    blockers: Vec<OrchestrationBlocker>,
    patch_proposals: Vec<opend_orchestration_engine::PatchProposal>,
    final_text: Option<String>,
) -> WorkerExecution {
    let worker_result = worker_results.pop().unwrap_or_else(|| WorkerResult {
        worker_id: worker.id.clone(),
        kind: worker.kind,
        status: if blockers.is_empty() {
            WorkerResultStatus::Success
        } else {
            WorkerResultStatus::Blocked
        },
        summary: final_text.clone().unwrap_or_default(),
        tool_results: Vec::new(),
        evidence_refs: evidence.iter().map(|record| record.id.clone()).collect(),
        attempts: 1,
    });
    let node_status = match worker_result.status {
        WorkerResultStatus::Success => NodeExecutionStatus::Success,
        WorkerResultStatus::Failed => NodeExecutionStatus::Failed,
        WorkerResultStatus::Blocked => NodeExecutionStatus::Blocked,
        WorkerResultStatus::Cancelled => NodeExecutionStatus::Blocked,
    };
    WorkerExecution {
        worker_result,
        node_result: NodeExecutionResult {
            node_id: node.id.clone(),
            status: node_status,
            output: json!({
                "worker_id": worker.id,
                "kind": format!("{:?}", worker.kind),
                "final_text": final_text,
            }),
            evidence_refs: evidence.iter().map(|record| record.id.clone()).collect(),
            blocker: blockers.first().cloned(),
        },
        evidence,
        blockers,
        patch_proposals,
        final_text,
    }
}

fn deterministic_orchestration_answer(
    task: &crate::TaskCompilation,
    plan: &OrchestrationPlan,
    state: &OrchestrationState,
    synthesis_text: Option<&str>,
) -> String {
    if let Some(text) = synthesis_text.filter(|text| !text.trim().is_empty()) {
        return guard_final_answer(text).answer;
    }
    if !state.blockers.is_empty() {
        let blockers = state
            .blockers
            .iter()
            .map(|blocker| format!("{:?}: {}", blocker.code, blocker.message))
            .collect::<Vec<_>>()
            .join("; ");
        return format!(
            "Blocked by orchestration guardrails. Plan {} could not complete: {}",
            plan.plan_id, blockers
        );
    }
    let worker_summaries = state
        .worker_results
        .iter()
        .filter(|result| !result.summary.trim().is_empty())
        .map(|result| format!("{}: {}", result.worker_id, result.summary))
        .collect::<Vec<_>>()
        .join("\n");
    if worker_summaries.is_empty() {
        format!(
            "Orchestration finished for {:?}, but no worker summary was produced.",
            task.primary_goal
        )
    } else {
        worker_summaries
    }
}

fn orchestration_diagnostics(state: &OrchestrationState, reasons: &[String]) -> RunDiagnostics {
    RunDiagnostics {
        stage: Some("orchestration".to_owned()),
        status: Some(format!("{:?}", state.status)),
        final_outcome: None,
        recoverable: Some(matches!(
            state.status,
            OrchestrationStatus::Blocked | OrchestrationStatus::Cancelled
        )),
        completed_steps: Some(state.node_results.len() as u64),
        evidence_count: Some(state.evidence.len() as u64),
        file_change_count: Some(
            state
                .patch_proposals
                .iter()
                .filter(|proposal| proposal.status == PatchProposalStatus::Applied)
                .count() as u64,
        ),
        test_result_count: Some(
            state
                .evidence
                .iter()
                .filter(|evidence| evidence.kind == OrchestrationEvidenceKind::Verification)
                .count() as u64,
        ),
        blocker_count: Some(state.blockers.len() as u64),
        continuations_left: None,
        reasons: reasons.to_vec(),
    }
}

fn run_activity_request_id(run_id: &RunId) -> String {
    format!("run:{}:request", run_id.as_str())
}

fn run_activity_final_id(run_id: &RunId) -> String {
    format!("run:{}:final", run_id.as_str())
}

fn run_activity_verification_id(run_id: &RunId) -> String {
    format!("run:{}:verification", run_id.as_str())
}

fn code_step_activity_id(run_id: &RunId) -> String {
    format!("run:{}:code_step_runner", run_id.as_str())
}

fn tool_activity_id(call: &EngineCall) -> String {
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
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: None,
    }
}

fn model_completion_error_detail(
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

fn tool_argument_error_is_recoverable(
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

fn tool_argument_repair_followup_message(detail: &str) -> Message {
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

fn messages_with_plan_step_context(
    messages: &[Message],
    context: Option<&crate::run_control::CurrentPlanStepContext>,
    controller: &crate::run_control::RunController,
) -> Vec<Message> {
    let mut round_messages = messages.to_vec();
    if let Some(context) = context {
        round_messages.push(Message {
            role: MessageRole::System,
            content: Some(controller.step_instruction(context)),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        });
    }
    round_messages
}

fn clarification_for_plan_step(
    context: &crate::run_control::CurrentPlanStepContext,
    question_override: Option<&str>,
) -> TaskPlanClarification {
    let text = plan_step_context_text(context);
    let cjk = contains_cjk(&text);
    let question = question_override
        .map(str::trim)
        .filter(|question| !question.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| context.title.clone())
        .chars()
        .take(500)
        .collect::<String>();
    TaskPlanClarification {
        id: opend_protocol::ClarificationId::new(),
        kind: TaskPlanClarificationKind::Clarification,
        submit_mode: TaskPlanClarificationSubmitMode::AllRequired,
        question: question.clone(),
        options: Vec::new(),
        allow_free_text: true,
        items: generic_clarification_items(&question, cjk),
    }
}

fn plan_step_context_text(context: &crate::run_control::CurrentPlanStepContext) -> String {
    let mut parts = vec![context.plan_goal.clone(), context.title.clone()];
    parts.push(context.target_refs.join("; "));
    parts.push(context.expected_effects.join("; "));
    parts.push(context.done_when.join("; "));
    parts.join("\n")
}

fn generic_clarification_items(question: &str, cjk: bool) -> Vec<TaskPlanClarificationItem> {
    let options = if cjk {
        vec![
            clarification_option(
                "沿用计划默认值",
                "请基于已批准计划和已有上下文，按最安全的执行假设处理这一项。",
            ),
            clarification_option("我来补充", "我会补充这个澄清项的具体执行要求。"),
        ]
    } else {
        vec![
            clarification_option(
                "Use plan defaults",
                "Use the approved plan and the safest available execution assumptions for this item.",
            ),
            clarification_option(
                "I'll specify",
                "I will provide the specific execution requirement for this item.",
            ),
        ]
    };
    vec![clarification_item("details", question, options)]
}

fn clarification_item(
    id: &str,
    question: impl Into<String>,
    options: Vec<TaskPlanClarificationOption>,
) -> TaskPlanClarificationItem {
    TaskPlanClarificationItem {
        id: opend_protocol::ClarificationItemId::from(id.to_owned()),
        question: question.into(),
        options,
        allow_free_text: true,
        required: true,
        default_response: None,
    }
}

fn clarification_option(
    label: impl Into<String>,
    response_text: impl Into<String>,
) -> TaskPlanClarificationOption {
    TaskPlanClarificationOption {
        label: label.into(),
        response_text: response_text.into(),
    }
}

fn plan_step_clarification_is_usable(clarification: &TaskPlanClarification) -> bool {
    !contains_system_delivery_detail(&clarification.question)
        && (2..=4).contains(&clarification.items.len())
        && clarification.items.iter().all(|item| {
            !item.question.trim().is_empty()
                && item.options.len() >= 2
                && !contains_system_delivery_detail(&item.question)
                && item.options.iter().all(|option| {
                    !option.label.trim().is_empty()
                        && !option.response_text.trim().is_empty()
                        && !contains_system_delivery_detail(&option.label)
                        && !contains_system_delivery_detail(&option.response_text)
                })
        })
}

fn contains_system_delivery_detail(value: &str) -> bool {
    let lowered = value.to_ascii_lowercase();
    [
        "output path",
        "delivery path",
        "file path",
        "save path",
        "where to save",
        "editable format",
        "editable file format",
        "file format",
    ]
    .iter()
    .any(|needle| lowered.contains(needle))
        || [
            "输出路径",
            "交付路径",
            "保存路径",
            "文件路径",
            "存放位置",
            "可编辑格式",
            "编辑格式",
            "文件格式",
        ]
        .iter()
        .any(|needle| value.contains(needle))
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

fn plan_verification_activity_payload(
    run_id: &RunId,
    status: RunActivityStatus,
    title: impl Into<String>,
    detail: Option<String>,
    target: Option<String>,
) -> RunActivityPayload {
    RunActivityPayload {
        activity_id: run_activity_verification_id(run_id),
        kind: RunActivityKind::Verification,
        status,
        title: title.into(),
        detail,
        target,
        visibility: RunActivityVisibility::User,
        evidence_event_ids: Vec::new(),
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: Some(RunDiagnostics {
            stage: Some("plan_verification".to_owned()),
            status: Some(format!("{status:?}")),
            final_outcome: None,
            recoverable: Some(status == RunActivityStatus::Failed),
            completed_steps: None,
            evidence_count: None,
            file_change_count: None,
            test_result_count: None,
            blocker_count: None,
            continuations_left: None,
            reasons: Vec::new(),
        }),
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
        engine_call_id: None,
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
    call: &EngineCall,
    status: RunActivityStatus,
    result: Option<&EngineResult>,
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
        engine_call_id: Some(call.id.clone()),
        permission_request_id: None,
        duration_ms: None,
        diagnostics: None,
    }
}

fn code_stage_for_tool_call(call: &EngineCall) -> crate::CodeRunStage {
    let normalized = normalize_tool_name(&call.name);
    let command = command_argument(&call.arguments);
    if !command.is_empty() || normalized.contains("run") || normalized.contains("command") {
        return crate::CodeRunStage::Verify;
    }
    if normalized.contains("write")
        || normalized.contains("edit")
        || normalized.contains("patch")
        || normalized.contains("apply")
        || normalized.contains("append")
    {
        return crate::CodeRunStage::Edit;
    }
    crate::CodeRunStage::Inspect
}

fn code_step_tool_allowed(stage: crate::CodeRunStage, call: &EngineCall) -> bool {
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

fn stage_contract_violation_result(
    state: &mut crate::CodeRunState,
    call: &EngineCall,
) -> EngineResult {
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
    EngineResult::fail(message)
        .with_error_code("stage_contract_violation")
        .with_data(json!({"error_kind": "stage_contract_violation"}))
}

fn hook_phase_name(phase: HookPhase) -> &'static str {
    match phase {
        HookPhase::PreToolCall => "pre_tool_call",
        HookPhase::PostToolCall => "post_tool_call",
        HookPhase::PreResponse => "pre_response",
        HookPhase::PostResponse => "post_response",
    }
}

fn response_hook_call(message: &Message, finish_reason: Option<&str>) -> EngineCall {
    EngineCall {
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
        "OPEND_HOOK_engine_call_id".to_owned(),
        json!(request.call.id.as_str()),
    );
    env.insert(
        "OPEND_HOOK_TOOL_CALL".to_owned(),
        json!(redacted_json_string(request.call)),
    );
    if let Some(result) = request.result {
        env.insert(
            "OPEND_HOOK_TOOL_SUCCESS".to_owned(),
            json!(result.is_success().to_string()),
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

fn merge_hook_metadata(mut result: EngineResult, hook: Option<HookRunSummary>) -> EngineResult {
    let Some(hook) = hook else {
        return result;
    };
    let hook_json = json!({
        "phase": hook_phase_name(hook.phase),
        "total": hook.total,
        "failed": hook.failed,
        "summary": hook.summary,
    });
    if let Some(metadata) = result.data.as_object_mut() {
        metadata.insert("hook".to_owned(), hook_json);
    } else {
        result.data = json!({ "hook": hook_json });
    }
    if hook.failed > 0 && result.is_success() {
        result.set_error_message(format!("post_tool_call hook failed: {}", hook.summary));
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
    let checkpoint_run_id = session.runtime_state.get("run_id")?.as_str()?;
    if checkpoint_run_id != run_id.as_str() {
        return None;
    }
    if !session
        .active_run_id
        .as_ref()
        .is_some_and(|active_run_id| active_run_id.as_str() == checkpoint_run_id)
    {
        return None;
    }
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

fn restored_code_task_goal_for_run<'a>(session: &'a Session, run_id: &RunId) -> Option<&'a str> {
    let checkpoint_run_id = session.runtime_state.get("run_id")?.as_str()?;
    if checkpoint_run_id != run_id.as_str() {
        return None;
    }
    if !session
        .active_run_id
        .as_ref()
        .is_some_and(|active_run_id| active_run_id.as_str() == checkpoint_run_id)
    {
        return None;
    }
    session
        .runtime_state
        .get("code_run")?
        .get("user_goal")?
        .as_str()
        .map(str::trim)
        .filter(|goal| !goal.is_empty())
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
        engine_call_id: None,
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
        engine_call_id: None,
        permission_request_id: Some(request.id.clone()),
        duration_ms: None,
        diagnostics: None,
    }
}

fn tool_activity_kind(call: &EngineCall) -> RunActivityKind {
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
            | "append_file"
            | "append_to_file"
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

fn tool_activity_target(call: &EngineCall, result: Option<&EngineResult>) -> Option<String> {
    let kind = tool_activity_kind(call);
    let target = match kind {
        RunActivityKind::FileRead | RunActivityKind::ProjectScan => path_argument(&call.arguments)
            .or_else(|| line_range_argument(&call.arguments))
            .map(|path| append_line_range(path, &call.arguments)),
        RunActivityKind::CodeSearch => search_target_argument(&call.arguments),
        RunActivityKind::FileEdit => result
            .and_then(|next| {
                next.file_changes()
                    .first()
                    .map(|change| change.path.clone())
            })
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
    call: &EngineCall,
    result: Option<&EngineResult>,
    status: RunActivityStatus,
) -> Option<String> {
    if status == RunActivityStatus::Running {
        return tool_activity_target(call, None);
    }
    if let Some(result) = result {
        if let Some(command) = result.command_output() {
            return Some(trim_activity_detail(&command_activity_detail(
                &call.arguments,
                result,
                command,
            )));
        }
        if result.is_failure() {
            if let Some(error) = result.error_message() {
                return Some(trim_activity_detail(error));
            }
            if !result.output_text().is_empty() {
                return Some("Tool failed; see execution details".to_owned());
            }
            return Some("Tool failed".to_owned());
        }
        let file_changes = result.file_changes();
        if !file_changes.is_empty() {
            let paths = file_changes
                .iter()
                .take(3)
                .map(|change| change.path.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Some(trim_activity_detail(&format!(
                "{} file(s) changed{}",
                file_changes.len(),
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
    result: &EngineResult,
    command: &opend_protocol::CommandOutput,
) -> String {
    let mut parts = Vec::new();
    if let Some(cwd) = arguments
        .get("cwd")
        .and_then(Value::as_str)
        .or_else(|| result.data.get("cwd").and_then(Value::as_str))
    {
        parts.push(format!("cwd {cwd}"));
    }
    if let Some(code) = command.exit_code {
        parts.push(format!("exit {code}"));
    } else if command.timed_out {
        parts.push("timed out".to_owned());
    } else if result.is_success() {
        parts.push("completed".to_owned());
    } else {
        parts.push("failed".to_owned());
    }
    if let Some(timeout) = result.data.get("timeout_secs").and_then(Value::as_u64) {
        parts.push(format!("timeout {timeout}s"));
    }
    if let Some(error) = result
        .error_message()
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
    current_context_run_id: Option<&RunId>,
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
        engine_call_id: None,
    });
    if let Some(plan) = session.plan.as_ref().filter(|plan| {
        current_context_run_id.is_some_and(|run_id| task_plan_is_current_for_run(plan, run_id))
    }) {
        messages.push(Message {
            role: MessageRole::System,
            content: Some(task_plan_context(plan)),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        });
    }
    if let Some(context) = code_task_runtime_context(session, current_context_run_id) {
        messages.push(Message {
            role: MessageRole::System,
            content: Some(context),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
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

fn turn_intent_context(session: &Session) -> Option<String> {
    let mut lines = Vec::new();
    if let Some(plan) = session.plan.as_ref() {
        lines.push(format!(
            "Latest task plan: status={:?}; goal={}; run_id={}",
            plan.status,
            truncate_chars(&plan.goal, 160),
            plan.run_id
                .as_ref()
                .map(|run_id| run_id.as_str())
                .unwrap_or("none"),
        ));
    }
    if let Some(run_id) = session.active_run_id.as_ref() {
        lines.push(format!("Session active_run_id: {}", run_id.as_str()));
    }

    let mut recent = session
        .messages
        .iter()
        .rev()
        .filter_map(|entry| match entry.message.role {
            MessageRole::User | MessageRole::Assistant => entry
                .message
                .content
                .as_deref()
                .map(str::trim)
                .filter(|content| !content.is_empty())
                .map(|content| {
                    format!("{:?}: {}", entry.message.role, truncate_chars(content, 180))
                }),
            MessageRole::Tool => None,
            MessageRole::System => None,
        })
        .take(6)
        .collect::<Vec<_>>();
    recent.reverse();
    if !recent.is_empty() {
        lines.push(format!("Recent conversation:\n{}", recent.join("\n")));
    }

    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn turn_intent_context_for_run(session: &Session, run_id: &RunId) -> Option<String> {
    if session
        .active_run_id
        .as_ref()
        .is_some_and(|active_run_id| active_run_id == run_id)
    {
        return None;
    }
    if session.plan.as_ref().is_some_and(|plan| {
        plan.run_id
            .as_ref()
            .is_some_and(|plan_run_id| plan_run_id == run_id)
            && task_plan_is_current(plan)
    }) {
        return None;
    }
    turn_intent_context(session)
}

fn continuation_task_goal_for_run(
    session: &Session,
    run_id: &RunId,
    user_request: &str,
) -> Option<String> {
    if !is_bare_continue_request(user_request) {
        return None;
    }
    if session
        .active_run_id
        .as_ref()
        .is_some_and(|active_run_id| active_run_id == run_id)
    {
        return None;
    }
    let plan = session.plan.as_ref()?;
    if plan
        .run_id
        .as_ref()
        .is_some_and(|plan_run_id| plan_run_id == run_id)
    {
        return None;
    }
    if !matches!(
        plan.status,
        TaskPlanLifecycleStatus::Cancelled
            | TaskPlanLifecycleStatus::Failed
            | TaskPlanLifecycleStatus::Superseded
    ) {
        return None;
    }
    let goal = plan.goal.trim();
    (!goal.is_empty()).then(|| goal.to_owned())
}

fn is_bare_continue_request(user_request: &str) -> bool {
    let normalized = user_request
        .trim()
        .trim_matches(|ch: char| ch.is_whitespace() || matches!(ch, '.' | '。' | '!' | '！'))
        .to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "continue" | "resume" | "go on" | "keep going" | "carry on"
    ) || matches!(user_request.trim(), "继续" | "接着" | "继续吧" | "接着来")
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
                        && (e.message.engine_call_id.as_ref() == Some(&call.id)
                            || call.call_id.as_ref().is_some_and(|cid| {
                                e.message.engine_call_id.as_ref().map(|id| id.as_str())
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
                            && (entry.message.engine_call_id.as_ref() == Some(&call.id)
                                || call.call_id.as_ref().is_some_and(|cid| {
                                    entry.message.engine_call_id.as_ref().map(|id| id.as_str())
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
                    messages[index].message.engine_call_id.as_ref() == Some(&call.id)
                        || call.call_id.as_ref().is_some_and(|cid| {
                            messages[index]
                                .message
                                .engine_call_id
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
    // Safety net: strip any Tool message whose engine_call_id does not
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
        m.engine_call_id
            .as_ref()
            .map(|id| known_call_ids.contains(id.as_str()))
            .unwrap_or(false)
    });
    history
}

fn task_plan_context(plan: &opend_protocol::TaskPlan) -> String {
    let mut lines = vec![format!(
        "Current task plan for this session. Mode: {:?}. Status: {:?}. Goal: {}",
        plan.mode, plan.status, plan.goal
    )];
    if plan.approval_required {
        lines.push(
            "Approval is required before executing write, command, or mutation steps.".to_owned(),
        );
    }
    for step in &plan.steps {
        lines.push(format!("{}. {:?}: {}", step.id, step.status, step.title));
    }
    lines.join("\n")
}

fn task_plan_is_current(plan: &opend_protocol::TaskPlan) -> bool {
    !matches!(
        plan.status,
        TaskPlanLifecycleStatus::Done
            | TaskPlanLifecycleStatus::Rejected
            | TaskPlanLifecycleStatus::Cancelled
            | TaskPlanLifecycleStatus::Superseded
            | TaskPlanLifecycleStatus::Failed
    )
}

fn task_plan_is_current_for_run(plan: &opend_protocol::TaskPlan, run_id: &RunId) -> bool {
    task_plan_is_current(plan)
        && plan
            .run_id
            .as_ref()
            .is_some_and(|plan_run_id| plan_run_id == run_id)
}

fn executable_plan_for_run<'a>(
    session: &'a Session,
    run_id: &RunId,
) -> Option<&'a opend_protocol::TaskPlan> {
    let plan = session.plan.as_ref()?;
    if !matches!(
        plan.status,
        TaskPlanLifecycleStatus::Approved | TaskPlanLifecycleStatus::Running
    ) {
        return None;
    }
    plan.run_id
        .as_ref()
        .is_some_and(|plan_run_id| plan_run_id == run_id)
        .then_some(plan)
}

fn plan_execution_exposed_tools(tools: &[EngineActionDefinition]) -> Vec<EngineActionDefinition> {
    tools
        .iter()
        .filter(|tool| !is_dynamic_factory_tool_name(&tool.name))
        .cloned()
        .collect()
}

fn build_task_plan(
    user_request: &str,
    task: &crate::TaskCompilation,
    runtime_decision: &crate::RuntimeDecision,
    options: PlanBuildOptions,
) -> TaskPlan {
    let steps = plan_steps_for_lifecycle(
        task_plan_steps(user_request, task, runtime_decision),
        options.status,
        user_request,
    );
    TaskPlan {
        id: opend_protocol::PlanId::new(),
        run_id: options.run_id,
        mode: options.mode,
        status: options.status,
        goal: user_request.trim().to_owned(),
        summary: Some(task_plan_summary(user_request, task, runtime_decision)),
        steps,
        approval_required: options.approval_required,
        parent_revision: if options.revision > 1 {
            Some(options.revision - 1)
        } else {
            None
        },
        revision_reason: options
            .planning_context
            .as_ref()
            .map(|_| "user_clarification".to_owned()),
        requires_reapproval: options.approval_required,
        replans: Vec::new(),
        approved_at: None,
        approved_by_user: false,
        approvals: Vec::new(),
        revision: options.revision,
        clarification: options.clarification,
        updated_at: Utc::now(),
    }
}

fn plan_steps_for_lifecycle(
    steps: Vec<TaskPlanStep>,
    status: TaskPlanLifecycleStatus,
    user_request: &str,
) -> Vec<TaskPlanStep> {
    if status != TaskPlanLifecycleStatus::AwaitingApproval {
        return steps;
    }
    let had_steps = !steps.is_empty();
    let mut executable_steps = steps
        .into_iter()
        .filter(|step| step.kind != TaskPlanStepKind::Clarify)
        .collect::<Vec<_>>();
    if executable_steps.is_empty() && had_steps {
        executable_steps.push(non_blocking_assumption_step(user_request));
    }
    renumber_plan_steps(&mut executable_steps);
    executable_steps
}

fn non_blocking_assumption_step(user_request: &str) -> TaskPlanStep {
    let cjk = contains_cjk(user_request);
    let mut step = TaskPlanStep::new(
        1,
        if cjk {
            "梳理已知需求并记录执行假设"
        } else {
            "Resolve known requirements and execution assumptions"
        },
        TaskPlanStatus::Pending,
    );
    step.kind = TaskPlanStepKind::Inspect;
    step.risk = TaskPlanStepRisk::Low;
    step.expected_effects = vec![if cjk {
        "已基于当前请求记录可执行假设".to_owned()
    } else {
        "execution assumptions are recorded from the current request".to_owned()
    }];
    step.done_when = vec![if cjk {
        "可在不追加用户确认的情况下继续执行".to_owned()
    } else {
        "execution can continue without another user confirmation".to_owned()
    }];
    step.checkpoint_policy = TaskPlanCheckpointPolicy::NotNeeded;
    step
}

fn renumber_plan_steps(steps: &mut [TaskPlanStep]) {
    for (index, step) in steps.iter_mut().enumerate() {
        let id = index as u64 + 1;
        step.id = id;
        step.step_id = format!("step-{id}");
    }
}

fn task_plan_summary(
    user_request: &str,
    task: &crate::TaskCompilation,
    _runtime_decision: &crate::RuntimeDecision,
) -> String {
    if task.primary_goal == PrimaryGoal::Modify
        && task.target.kind == crate::TaskTargetKind::Document
    {
        return document_plan_summary(user_request, task);
    }
    let request = user_request.trim();
    match task.primary_goal {
        PrimaryGoal::Modify => {
            format!("Plan the requested workspace change before execution: {request}.")
        }
        PrimaryGoal::Understand => {
            format!("Inspect the relevant project context and report findings for: {request}.")
        }
        PrimaryGoal::Answer => {
            format!("Prepare a direct answer from available context: {request}.")
        }
        PrimaryGoal::Extend => {
            format!("Research the requested capability path and approval boundary: {request}.")
        }
    }
}

fn task_plan_steps(
    user_request: &str,
    task: &crate::TaskCompilation,
    runtime_decision: &crate::RuntimeDecision,
) -> Vec<TaskPlanStep> {
    if task.primary_goal == PrimaryGoal::Modify
        && task.target.kind == crate::TaskTargetKind::Document
    {
        return document_plan_steps(user_request, task, runtime_decision);
    }
    let mut titles = Vec::new();
    if !task.missing_context.is_empty()
        || task.next_action.kind == crate::NextActionKind::AskClarification
    {
        titles.push("Clarify missing target or acceptance criteria".to_owned());
    } else {
        titles.push("Collect the minimum required context".to_owned());
    }
    match task.primary_goal {
        PrimaryGoal::Modify => titles.push("Apply the requested workspace change".to_owned()),
        PrimaryGoal::Understand => {
            titles.push("Inspect and diagnose the relevant context".to_owned())
        }
        PrimaryGoal::Answer => titles.push("Prepare the answer from available context".to_owned()),
        PrimaryGoal::Extend => {
            titles.push("Research the capability gap before dynamic creation".to_owned())
        }
    }
    if runtime_decision.execution_graph.should_enter {
        titles.push("Validate the multi-step capability path".to_owned());
    } else if runtime_decision.code_step.should_enter || task.primary_goal == PrimaryGoal::Modify {
        titles.push("Verify the result with focused checks where possible".to_owned());
    } else {
        titles.push("Summarize the result and any remaining blocker".to_owned());
    }
    titles
        .into_iter()
        .enumerate()
        .map(|(index, title)| {
            crate::run_control::RunController::default().enrich_step(
                TaskPlanStep::new(index as u64 + 1, title, TaskPlanStatus::Pending),
                task,
                runtime_decision,
            )
        })
        .collect()
}

fn document_plan_summary(user_request: &str, task: &crate::TaskCompilation) -> String {
    let topic = document_topic_label(user_request);
    let format_label = document_format_label(user_request, task);
    if contains_cjk(user_request) {
        format!("生成可编辑的 {format_label} 文档，围绕{topic}完成结构规划、正文撰写、格式检查和交付验证。")
    } else {
        format!(
            "Create an editable {format_label} document for {topic}, covering structure, drafting, formatting, and delivery verification."
        )
    }
}

fn document_plan_steps(
    user_request: &str,
    task: &crate::TaskCompilation,
    runtime_decision: &crate::RuntimeDecision,
) -> Vec<TaskPlanStep> {
    document_plan_step_specs(user_request, task)
        .into_iter()
        .enumerate()
        .map(|(index, spec)| {
            let mut step = TaskPlanStep::new(index as u64 + 1, spec.title, TaskPlanStatus::Pending);
            step.kind = spec.kind;
            step.risk = spec.risk;
            step.target_refs = vec![task.target.description.clone()];
            step.expected_effects = spec.expected_effects;
            step.done_when = spec.done_when;
            step.checkpoint_policy = spec.checkpoint_policy;
            crate::run_control::RunController::default().enrich_step(step, task, runtime_decision)
        })
        .collect()
}

fn document_plan_step_specs(
    user_request: &str,
    task: &crate::TaskCompilation,
) -> Vec<DocumentPlanStepSpec> {
    let topic = document_topic_label(user_request);
    let format_label = document_format_label(user_request, task);
    let needs_clarification = !task.missing_context.is_empty()
        || task.next_action.kind == crate::NextActionKind::AskClarification;
    let cjk = contains_cjk(user_request);
    if plan_deliverable_kind(user_request, task) == Some(PlanDeliverableKind::Presentation) && cjk {
        return cjk_presentation_plan_step_specs(&topic, format_label, needs_clarification);
    }
    if plan_deliverable_kind(user_request, task) == Some(PlanDeliverableKind::Presentation) {
        if contains_cjk(user_request) {
            let first = if needs_clarification {
                format!("补充{format_label}演示文稿的受众、页数和重点")
            } else {
                format!("确认{format_label}演示文稿的受众、页数和重点")
            };
            return vec![
                document_step(
                    first,
                    TaskPlanStepKind::Clarify,
                    TaskPlanStepRisk::Low,
                    "记录可执行的演示内容偏好",
                    "受众、页数和重点已明确",
                    TaskPlanCheckpointPolicy::NotNeeded,
                ),
                document_step(
                    format!("梳理{topic}的资料、参考口径和内容边界"),
                    TaskPlanStepKind::Inspect,
                    TaskPlanStepRisk::Low,
                    "收集生成演示所需的上下文",
                    "已获得足够资料来确定页面内容和结构",
                    TaskPlanCheckpointPolicy::NotNeeded,
                ),
                document_step(
                    format!("设计{topic}的页面结构、章节顺序和视觉重点"),
                    TaskPlanStepKind::Plan,
                    TaskPlanStepRisk::Medium,
                    "形成可审计的页面大纲和视觉策略",
                    "页面顺序、每页重点和版式方向已确定",
                    TaskPlanCheckpointPolicy::Optional,
                ),
                document_step(
                    format!("撰写可编辑的 {format_label} 页面文案和讲述逻辑"),
                    TaskPlanStepKind::Modify,
                    TaskPlanStepRisk::High,
                    "生成演示文稿正文内容",
                    "每页标题、要点和叙事逻辑已完成",
                    TaskPlanCheckpointPolicy::RequiredBefore,
                ),
                document_step(
                    format!("排版并生成可编辑的 {format_label} 文件"),
                    TaskPlanStepKind::Modify,
                    TaskPlanStepRisk::High,
                    "创建或更新可交付文件",
                    "文件已按目标格式生成并可编辑",
                    TaskPlanCheckpointPolicy::RequiredBefore,
                ),
                document_step(
                    "检查版式一致性、内容完整性和交付文件".to_owned(),
                    TaskPlanStepKind::Verify,
                    TaskPlanStepRisk::Medium,
                    "记录交付验证证据",
                    "已检查页面完整性、格式一致性和文件可编辑性",
                    TaskPlanCheckpointPolicy::Optional,
                ),
            ];
        }
        let first = if needs_clarification {
            format!("Clarify the {format_label} deck audience, slide count, and emphasis")
        } else {
            format!("Confirm the {format_label} deck audience, slide count, and emphasis")
        };
        return vec![
            document_step(
                first,
                TaskPlanStepKind::Clarify,
                TaskPlanStepRisk::Low,
                "presentation content preferences recorded",
                "audience, slide count, and emphasis are clear",
                TaskPlanCheckpointPolicy::NotNeeded,
            ),
            document_step(
                format!("Review source material and content boundaries for {topic}"),
                TaskPlanStepKind::Inspect,
                TaskPlanStepRisk::Low,
                "presentation context collected",
                "enough source context is available for slide structure",
                TaskPlanCheckpointPolicy::NotNeeded,
            ),
            document_step(
                format!(
                    "Design the slide structure, section order, and visual emphasis for {topic}"
                ),
                TaskPlanStepKind::Plan,
                TaskPlanStepRisk::Medium,
                "auditable deck outline created",
                "slide order, key point per slide, and visual direction are defined",
                TaskPlanCheckpointPolicy::Optional,
            ),
            document_step(
                format!("Draft the editable {format_label} slide copy and narrative"),
                TaskPlanStepKind::Modify,
                TaskPlanStepRisk::High,
                "presentation content created",
                "slide titles, bullets, and narrative flow are drafted",
                TaskPlanCheckpointPolicy::RequiredBefore,
            ),
            document_step(
                format!("Format and generate the editable {format_label} file"),
                TaskPlanStepKind::Modify,
                TaskPlanStepRisk::High,
                "delivery file created or updated",
                "the delivery file exists and can be edited",
                TaskPlanCheckpointPolicy::RequiredBefore,
            ),
            document_step(
                "Review layout consistency, completeness, and delivery file".to_owned(),
                TaskPlanStepKind::Verify,
                TaskPlanStepRisk::Medium,
                "delivery verification recorded",
                "layout, completeness, and file editability are checked",
                TaskPlanCheckpointPolicy::Optional,
            ),
        ];
    }

    if cjk {
        return cjk_document_plan_step_specs(&topic, format_label, needs_clarification);
    }

    if contains_cjk(user_request) {
        let first = if needs_clarification {
            format!("补充{format_label}文档的受众、范围和用途")
        } else {
            format!("确认{format_label}文档的受众、范围和用途")
        };
        return vec![
            document_step(
                first,
                TaskPlanStepKind::Clarify,
                TaskPlanStepRisk::Low,
                "记录可执行的文档内容偏好",
                "受众、范围和用途已明确",
                TaskPlanCheckpointPolicy::NotNeeded,
            ),
            document_step(
                format!("梳理{topic}的资料来源、章节边界和写作口径"),
                TaskPlanStepKind::Inspect,
                TaskPlanStepRisk::Low,
                "收集文档正文所需上下文",
                "已获得足够资料来确定章节和内容范围",
                TaskPlanCheckpointPolicy::NotNeeded,
            ),
            document_step(
                format!("设计{topic}的章节结构、重点内容和检查清单"),
                TaskPlanStepKind::Plan,
                TaskPlanStepRisk::Medium,
                "形成文档大纲和验收清单",
                "章节、关键要点和交付检查项已确定",
                TaskPlanCheckpointPolicy::Optional,
            ),
            document_step(
                format!("撰写可编辑的 {format_label} 正文内容"),
                TaskPlanStepKind::Modify,
                TaskPlanStepRisk::High,
                "生成文档正文",
                "正文覆盖计划章节和重点内容",
                TaskPlanCheckpointPolicy::RequiredBefore,
            ),
            document_step(
                format!("排版并生成可编辑的 {format_label} 文档"),
                TaskPlanStepKind::Modify,
                TaskPlanStepRisk::High,
                "创建或更新可交付文档文件",
                "文件已按目标格式生成并可编辑",
                TaskPlanCheckpointPolicy::RequiredBefore,
            ),
            document_step(
                "检查格式、内容完整性和交付文档".to_owned(),
                TaskPlanStepKind::Verify,
                TaskPlanStepRisk::Medium,
                "记录交付验证证据",
                "已检查格式、内容完整性和文件可编辑性",
                TaskPlanCheckpointPolicy::Optional,
            ),
        ];
    }

    let first = if needs_clarification {
        format!("Clarify the {format_label} document audience, scope, and purpose")
    } else {
        format!("Confirm the {format_label} document audience, scope, and purpose")
    };
    vec![
        document_step(
            first,
            TaskPlanStepKind::Clarify,
            TaskPlanStepRisk::Low,
            "document content preferences recorded",
            "audience, scope, and purpose are clear",
            TaskPlanCheckpointPolicy::NotNeeded,
        ),
        document_step(
            format!("Review source material, section boundaries, and writing criteria for {topic}"),
            TaskPlanStepKind::Inspect,
            TaskPlanStepRisk::Low,
            "document context collected",
            "enough source context is available for the outline and draft",
            TaskPlanCheckpointPolicy::NotNeeded,
        ),
        document_step(
            format!("Outline the sections, key points, and acceptance checklist for {topic}"),
            TaskPlanStepKind::Plan,
            TaskPlanStepRisk::Medium,
            "document outline and checklist created",
            "sections, key points, and delivery checks are defined",
            TaskPlanCheckpointPolicy::Optional,
        ),
        document_step(
            format!("Draft the editable {format_label} document content"),
            TaskPlanStepKind::Modify,
            TaskPlanStepRisk::High,
            "document body created",
            "the body covers the planned sections and key points",
            TaskPlanCheckpointPolicy::RequiredBefore,
        ),
        document_step(
            format!("Format and generate the editable {format_label} document"),
            TaskPlanStepKind::Modify,
            TaskPlanStepRisk::High,
            "delivery document created or updated",
            "the delivery document exists and can be edited",
            TaskPlanCheckpointPolicy::RequiredBefore,
        ),
        document_step(
            "Review formatting, completeness, and delivery document".to_owned(),
            TaskPlanStepKind::Verify,
            TaskPlanStepRisk::Medium,
            "delivery verification recorded",
            "formatting, completeness, and file editability are checked",
            TaskPlanCheckpointPolicy::Optional,
        ),
    ]
}

fn cjk_presentation_plan_step_specs(
    topic: &str,
    format_label: &str,
    needs_clarification: bool,
) -> Vec<DocumentPlanStepSpec> {
    let first = if needs_clarification {
        format!("补充{format_label}演示文稿的受众、页数和重点")
    } else {
        format!("确认{format_label}演示文稿的受众、页数和重点")
    };
    vec![
        document_step(
            first,
            TaskPlanStepKind::Clarify,
            TaskPlanStepRisk::Low,
            "记录可执行的演示内容偏好",
            "受众、页数和重点已明确",
            TaskPlanCheckpointPolicy::NotNeeded,
        ),
        document_step(
            format!("梳理{topic}的资料来源、参考入口和内容边界"),
            TaskPlanStepKind::Inspect,
            TaskPlanStepRisk::Low,
            "收集生成演示所需的上下文",
            "已获得足够资料来确定页面内容和结构",
            TaskPlanCheckpointPolicy::NotNeeded,
        ),
        document_step(
            format!("设计{topic}的页面结构、章节顺序和视觉重点"),
            TaskPlanStepKind::Plan,
            TaskPlanStepRisk::Medium,
            "形成可审计的页面大纲和视觉策略",
            "页面顺序、每页重点和版式方向已确定",
            TaskPlanCheckpointPolicy::Optional,
        ),
        document_step(
            format!("撰写可编辑的 {format_label} 页面文案和讲述逻辑"),
            TaskPlanStepKind::Modify,
            TaskPlanStepRisk::High,
            "生成演示正文内容",
            "每页标题、要点和叙事逻辑已完成",
            TaskPlanCheckpointPolicy::RequiredBefore,
        ),
        document_step(
            format!("排版并生成可编辑的 {format_label} 文件"),
            TaskPlanStepKind::Modify,
            TaskPlanStepRisk::High,
            "创建或更新可交付文件",
            "交付文件已生成并可编辑",
            TaskPlanCheckpointPolicy::RequiredBefore,
        ),
        document_step(
            "检查版式一致性、内容完整性和交付文件".to_owned(),
            TaskPlanStepKind::Verify,
            TaskPlanStepRisk::Medium,
            "记录交付验证证据",
            "已检查页面完整性、格式一致性和文件可编辑性",
            TaskPlanCheckpointPolicy::Optional,
        ),
    ]
}

fn cjk_document_plan_step_specs(
    topic: &str,
    format_label: &str,
    needs_clarification: bool,
) -> Vec<DocumentPlanStepSpec> {
    let first = if needs_clarification {
        format!("补充{format_label}文档的受众、范围和用途")
    } else {
        format!("确认{format_label}文档的受众、范围和用途")
    };
    vec![
        document_step(
            first,
            TaskPlanStepKind::Clarify,
            TaskPlanStepRisk::Low,
            "记录可执行的文档内容偏好",
            "受众、范围和用途已明确",
            TaskPlanCheckpointPolicy::NotNeeded,
        ),
        document_step(
            format!("梳理{topic}的资料来源、章节边界和写作口径"),
            TaskPlanStepKind::Inspect,
            TaskPlanStepRisk::Low,
            "收集文档正文所需上下文",
            "已获得足够资料来确定章节和内容范围",
            TaskPlanCheckpointPolicy::NotNeeded,
        ),
        document_step(
            format!("设计{topic}的章节结构、重点内容和检查清单"),
            TaskPlanStepKind::Plan,
            TaskPlanStepRisk::Medium,
            "形成文档大纲和验收清单",
            "章节、关键要点和交付检查项已确定",
            TaskPlanCheckpointPolicy::Optional,
        ),
        document_step(
            format!("撰写可编辑的 {format_label} 正文内容"),
            TaskPlanStepKind::Modify,
            TaskPlanStepRisk::High,
            "生成文档正文",
            "正文覆盖计划章节和重点内容",
            TaskPlanCheckpointPolicy::RequiredBefore,
        ),
        document_step(
            format!("排版并生成可编辑的 {format_label} 文档"),
            TaskPlanStepKind::Modify,
            TaskPlanStepRisk::High,
            "创建或更新可交付文档文件",
            "交付文档已生成并可编辑",
            TaskPlanCheckpointPolicy::RequiredBefore,
        ),
        document_step(
            "检查格式、内容完整性和交付文档".to_owned(),
            TaskPlanStepKind::Verify,
            TaskPlanStepRisk::Medium,
            "记录交付验证证据",
            "已检查格式、内容完整性和文件可编辑性",
            TaskPlanCheckpointPolicy::Optional,
        ),
    ]
}

fn document_step(
    title: String,
    kind: TaskPlanStepKind,
    risk: TaskPlanStepRisk,
    expected_effect: &str,
    done_when: &str,
    checkpoint_policy: TaskPlanCheckpointPolicy,
) -> DocumentPlanStepSpec {
    DocumentPlanStepSpec {
        title,
        kind,
        risk,
        expected_effects: vec![expected_effect.to_owned()],
        done_when: vec![done_when.to_owned()],
        checkpoint_policy,
    }
}

fn document_format_label(user_request: &str, task: &crate::TaskCompilation) -> &'static str {
    let text = user_request.to_ascii_lowercase();
    let target = task.target.description.to_ascii_lowercase();
    if contains_any(
        &text,
        &[
            "ppt",
            "pptx",
            "powerpoint",
            "slide deck",
            "slides",
            "presentation",
        ],
    ) || target.contains("presentation")
    {
        "PowerPoint"
    } else if contains_any(&text, &["word", "docx", ".docx"]) || target.contains("document") {
        "Word"
    } else {
        "document"
    }
}

fn document_topic_label(user_request: &str) -> String {
    let request = user_request.trim();
    let lowered = request.to_ascii_lowercase();
    let markers = [
        "主要内容是",
        "内容是",
        "主题是",
        "关于",
        "针对",
        "about ",
        "regarding ",
        "for ",
    ];
    let mut topic = request;
    for marker in markers {
        let search = marker.to_ascii_lowercase();
        if let Some(index) = lowered.find(&search) {
            let start = index + marker.len();
            topic = request[start..].trim();
            break;
        }
    }
    let topic = topic
        .trim_matches(|ch: char| {
            ch.is_whitespace() || matches!(ch, ':' | '：' | ',' | '，' | '.' | '。' | ';' | '；')
        })
        .strip_prefix("针对")
        .unwrap_or(topic)
        .trim();
    if topic.is_empty() {
        "the requested content".to_owned()
    } else {
        truncate_chars(topic, 90)
    }
}

fn contains_cjk(value: &str) -> bool {
    value.chars().any(|ch| {
        let code = ch as u32;
        (0x4E00..=0x9FFF).contains(&code)
            || (0x3400..=0x4DBF).contains(&code)
            || (0xF900..=0xFAFF).contains(&code)
    })
}

fn plan_deliverable_kind(
    user_request: &str,
    task: &crate::TaskCompilation,
) -> Option<PlanDeliverableKind> {
    if task.primary_goal != PrimaryGoal::Modify
        || task.target.kind != crate::TaskTargetKind::Document
    {
        return None;
    }
    let text = user_request.to_ascii_lowercase();
    let target = task.target.description.to_ascii_lowercase();
    if target.contains("presentation")
        || contains_any(
            &text,
            &[
                "ppt",
                "pptx",
                "powerpoint",
                "slide deck",
                "slides",
                "presentation",
                "slide",
            ],
        )
    {
        Some(PlanDeliverableKind::Presentation)
    } else {
        Some(PlanDeliverableKind::Document)
    }
}

fn task_plan_model_request(
    user_request: &str,
    planning_context: Option<&str>,
    task: &crate::TaskCompilation,
    runtime_decision: &crate::RuntimeDecision,
) -> ModelRequest {
    let planning_context = planning_context
        .map(str::trim)
        .filter(|context| !context.is_empty())
        .map(|context| {
            format!("\nPending-plan conversation context for resolving references:\n{context}\n")
        })
        .unwrap_or_default();
    let prompt = format!(
        concat!(
            "You are OpenD's planning assistant. Return exactly one JSON object and no markdown. ",
            "Create a concrete execution plan for the user request before any work starts. ",
            "Do not answer the request, do not claim work is complete, and do not call tools. ",
            "The latest user message is the new request for this turn. ",
            "If conversation context is provided, use it only to resolve references and changed requirements. ",
            "Later user messages are authoritative when they refine or replace earlier details. ",
            "Return a clean user-visible goal that restates the latest resolved intent, not the source log. ",
            "The plan must show that you understood the requirement, current environment, deliverable, execution boundary, and verification path. ",
            "Make the steps specific to the requested deliverable. ",
            "Return 5 to 8 steps for non-trivial work, with each step carrying a concrete target, expected effect, allowed tool groups, and observable completion condition. ",
            "Avoid generic steps such as collect context, prepare answer, or validate path unless they name the concrete target. ",
            "Do not include user clarification, user confirmation, or preference-collection steps in an approval plan. ",
            "If the request lacks critical information, ask clarification before planning; otherwise record safe assumptions in the summary and continue with executable inspect/plan/modify/verify steps. ",
            "Write every user-visible value in the user's own wording and language style; preserve mixed-language terms exactly when they matter. ",
            "For document tasks, include research/outline/drafting/review steps as appropriate. ",
            "For code tasks, include inspect/change/verify steps as appropriate.\n",
            "Latest user message: {user_request}\n",
            "{planning_context}",
            "Primary goal: {primary_goal:?}\n",
            "Target: {target}\n",
            "Next action: {next_action}\n",
            "Runtime reasons: {reasons}\n",
            "Schema: {{\"goal\":\"one clean revised user-visible goal\",",
            "\"summary\":\"one concise sentence\",",
            "\"steps\":[{{\"title\":\"short imperative step title\",",
            "\"kind\":\"clarify|inspect|plan|modify|command|verify|report|other\",",
            "\"risk\":\"low|medium|high|unknown\",",
            "\"target_refs\":[\"optional concrete file/module/area\"],",
            "\"allowed_tool_groups\":[\"file_read|search|file_write|command|git|plugin\"],",
            "\"forbidden_tool_groups\":[\"optional groups\"],",
            "\"expected_effects\":[\"auditable expected effect\"],",
            "\"checkpoint_policy\":\"inherit|required_before|optional|not_needed\",",
            "\"done_when\":[\"observable completion condition\"]}}]}}"
        ),
        user_request = user_request,
        planning_context = planning_context,
        primary_goal = task.primary_goal,
        target = task.target.description,
        next_action = task.next_action.description,
        reasons = runtime_decision.reasons.join("; "),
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
        temperature: Some(0.2),
        max_tokens: Some(2200),
        tool_choice: ToolChoice::Auto,
    }
}

fn task_clarification_model_request(
    user_request: &str,
    planning_context: Option<&str>,
    task: &crate::TaskCompilation,
    runtime_decision: &crate::RuntimeDecision,
) -> ModelRequest {
    let planning_context = planning_context
        .map(str::trim)
        .filter(|context| !context.is_empty())
        .map(|context| {
            format!("\nPending-plan conversation context for resolving references:\n{context}\n")
        })
        .unwrap_or_default();
    let missing_context = task
        .missing_context
        .iter()
        .map(|item| item.description.as_str())
        .collect::<Vec<_>>()
        .join("; ");
    let prompt = format!(
        concat!(
            "You are OpenD's planning clarification assistant. Return exactly one JSON object and no markdown. ",
            "Ask one narrow clarification question before planning. ",
            "Do not answer the request, do not claim work is complete, and do not call tools. ",
            "The latest user message is the new request for this turn. ",
            "If conversation context is provided, use it only to resolve references and changed requirements. ",
            "Write every user-visible value in the user's own wording and language style; preserve mixed-language terms exactly when they matter. ",
            "Options must be short, mutually exclusive actions the user can click. ",
            "Each response_text must be a complete message that can be sent back as the next user turn and cause a fresh plan. ",
            "Latest user message: {user_request}\n",
            "{planning_context}",
            "Primary goal: {primary_goal:?}\n",
            "Target: {target}\n",
            "Next action: {next_action}\n",
            "Missing context: {missing_context}\n",
            "Runtime reasons: {reasons}\n",
            "Schema: {{\"kind\":\"clarification|confirmation|choice|review\",",
            "\"submit_mode\":\"all_required|any_one|optional\",",
            "\"question\":\"one concise fallback question\",",
            "\"options\":[{{\"label\":\"short label\",\"response_text\":\"full user response\"}}],",
            "\"items\":[{{\"id\":\"stable-slug\",",
            "\"question\":\"one concise question\",",
            "\"options\":[{{\"label\":\"short label\",\"response_text\":\"full user response\"}}],",
            "\"allow_free_text\":true,\"required\":true,\"default_response\":null}}],",
            "\"allow_free_text\":true}}"
        ),
        user_request = user_request,
        planning_context = planning_context,
        primary_goal = task.primary_goal,
        target = task.target.description,
        next_action = task.next_action.description,
        missing_context = missing_context,
        reasons = runtime_decision.reasons.join("; "),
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
        temperature: Some(0.2),
        max_tokens: Some(500),
        tool_choice: ToolChoice::Auto,
    }
}

fn plan_step_clarification_model_request(
    context: &crate::run_control::CurrentPlanStepContext,
) -> ModelRequest {
    let targets = context.target_refs.join("; ");
    let expected_effects = context.expected_effects.join("; ");
    let done_when = context.done_when.join("; ");
    let prompt = format!(
        concat!(
            "You are OpenD's approved-plan clarification assistant. Return exactly one JSON object and no markdown. ",
            "The approved plan is paused on a Clarify step. Ask only for user intent or acceptance details that materially change execution. ",
            "Prefer 2 to 4 separate items instead of one combined question. ",
            "Every item must have one concise question, 2 or 3 mutually exclusive click options, allow_free_text=true, and required=true. ",
            "Do not ask for output path, delivery path, save path, file path, editable file format, or where to save unless the user explicitly asked to choose those. ",
            "The system will infer editable document formats and default delivery paths. ",
            "Write every user-visible value in the user's own language style from the plan goal and step wording. ",
            "Each response_text must be a complete answer that can be stored as the user's clarification. ",
            "Plan goal: {plan_goal}\n",
            "Current step: {step_title}\n",
            "Step kind: {step_kind:?}\n",
            "Targets: {targets}\n",
            "Expected effects: {expected_effects}\n",
            "Done when: {done_when}\n",
            "Schema: {{\"kind\":\"clarification|confirmation|choice|review\",",
            "\"submit_mode\":\"all_required|any_one|optional\",",
            "\"question\":\"short fallback heading\",",
            "\"options\":[{{\"label\":\"short label\",\"response_text\":\"full user response\"}}],",
            "\"items\":[{{\"id\":\"stable-slug\",",
            "\"question\":\"one concise question\",",
            "\"options\":[{{\"label\":\"short label\",\"response_text\":\"full user response\"}}],",
            "\"allow_free_text\":true,\"required\":true,\"default_response\":null}}],",
            "\"allow_free_text\":true}}"
        ),
        plan_goal = context.plan_goal.as_str(),
        step_title = context.title.as_str(),
        step_kind = context.kind,
        targets = targets,
        expected_effects = expected_effects,
        done_when = done_when,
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
        temperature: Some(0.2),
        max_tokens: Some(900),
        tool_choice: ToolChoice::Auto,
    }
}

fn parse_task_plan_model_output(text: &str) -> Option<TaskPlanModelOutput> {
    let value = serde_json::from_str::<Value>(text.trim())
        .ok()
        .or_else(|| extract_json_object(text).and_then(|json| serde_json::from_str(&json).ok()));
    if let Some(value) = value {
        return parse_task_plan_json_output(value);
    }
    parse_task_plan_text_output(text)
}

fn parse_task_plan_json_output(value: Value) -> Option<TaskPlanModelOutput> {
    let goal = value
        .get("goal")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|goal| !goal.is_empty())
        .map(|goal| goal.chars().take(280).collect::<String>());
    let summary = value
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|summary| !summary.is_empty())
        .unwrap_or("Plan the requested work before execution.")
        .chars()
        .take(240)
        .collect::<String>();
    let steps = value
        .get("steps")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(parse_task_plan_model_step_json)
        .take(8)
        .collect::<Vec<_>>();
    if steps.is_empty() {
        None
    } else {
        Some(TaskPlanModelOutput {
            goal,
            summary,
            steps,
        })
    }
}

fn parse_task_plan_model_step_json(value: &Value) -> Option<TaskPlanModelStepOutput> {
    if let Some(title) = value
        .as_str()
        .map(str::trim)
        .filter(|title| !title.is_empty())
    {
        return Some(TaskPlanModelStepOutput {
            title: title.chars().take(140).collect(),
            kind: None,
            risk: None,
            target_refs: Vec::new(),
            allowed_tool_groups: Vec::new(),
            forbidden_tool_groups: Vec::new(),
            expected_effects: Vec::new(),
            checkpoint_policy: None,
            done_when: Vec::new(),
        });
    }
    let object = value.as_object()?;
    let title = object
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())?;
    Some(TaskPlanModelStepOutput {
        title: title.chars().take(140).collect(),
        kind: object
            .get("kind")
            .and_then(Value::as_str)
            .and_then(parse_task_plan_step_kind),
        risk: object
            .get("risk")
            .and_then(Value::as_str)
            .and_then(parse_task_plan_step_risk),
        target_refs: parse_string_list(object.get("target_refs"), 8, 160),
        allowed_tool_groups: parse_string_list(object.get("allowed_tool_groups"), 8, 80),
        forbidden_tool_groups: parse_string_list(object.get("forbidden_tool_groups"), 8, 80),
        expected_effects: parse_string_list(object.get("expected_effects"), 8, 160),
        checkpoint_policy: object
            .get("checkpoint_policy")
            .and_then(Value::as_str)
            .and_then(parse_task_plan_checkpoint_policy),
        done_when: parse_string_list(object.get("done_when"), 8, 160),
    })
}

fn parse_task_plan_step_kind(value: &str) -> Option<TaskPlanStepKind> {
    match value.trim().to_ascii_lowercase().as_str() {
        "clarify" => Some(TaskPlanStepKind::Clarify),
        "inspect" => Some(TaskPlanStepKind::Inspect),
        "plan" => Some(TaskPlanStepKind::Plan),
        "modify" => Some(TaskPlanStepKind::Modify),
        "command" => Some(TaskPlanStepKind::Command),
        "verify" => Some(TaskPlanStepKind::Verify),
        "report" => Some(TaskPlanStepKind::Report),
        "other" => Some(TaskPlanStepKind::Other),
        _ => None,
    }
}

fn parse_task_plan_step_risk(value: &str) -> Option<TaskPlanStepRisk> {
    match value.trim().to_ascii_lowercase().as_str() {
        "low" => Some(TaskPlanStepRisk::Low),
        "medium" => Some(TaskPlanStepRisk::Medium),
        "high" => Some(TaskPlanStepRisk::High),
        "unknown" => Some(TaskPlanStepRisk::Unknown),
        _ => None,
    }
}

fn parse_task_plan_checkpoint_policy(value: &str) -> Option<TaskPlanCheckpointPolicy> {
    match value.trim().to_ascii_lowercase().as_str() {
        "inherit" => Some(TaskPlanCheckpointPolicy::Inherit),
        "required_before" => Some(TaskPlanCheckpointPolicy::RequiredBefore),
        "optional" => Some(TaskPlanCheckpointPolicy::Optional),
        "not_needed" => Some(TaskPlanCheckpointPolicy::NotNeeded),
        _ => None,
    }
}

fn parse_string_list(value: Option<&Value>, limit: usize, max_chars: usize) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .take(limit)
                .map(|item| item.chars().take(max_chars).collect())
                .collect()
        })
        .unwrap_or_default()
}

fn parse_task_plan_text_output(text: &str) -> Option<TaskPlanModelOutput> {
    let mut summary_parts = Vec::new();
    let mut steps = Vec::new();
    for raw_line in text.lines() {
        let line = normalize_plan_text_line(raw_line);
        if line.is_empty() || is_plan_text_heading(&line) {
            continue;
        }
        if let Some(step) = strip_plan_step_marker(&line) {
            let step = clean_plan_text(&step);
            if !step.is_empty() {
                steps.push(step.chars().take(140).collect::<String>());
            }
            continue;
        }
        if steps.is_empty() {
            let summary = strip_plan_summary_marker(&line);
            let summary = clean_plan_text(&summary);
            if !summary.is_empty() {
                summary_parts.push(summary);
            }
        }
    }
    if steps.is_empty() {
        return None;
    }
    let summary = if summary_parts.is_empty() {
        "Plan the requested work before execution.".to_owned()
    } else {
        summary_parts
            .join(" ")
            .chars()
            .take(240)
            .collect::<String>()
    };
    Some(TaskPlanModelOutput {
        goal: None,
        summary,
        steps: steps
            .into_iter()
            .take(6)
            .map(|title| TaskPlanModelStepOutput {
                title,
                kind: None,
                risk: None,
                target_refs: Vec::new(),
                allowed_tool_groups: Vec::new(),
                forbidden_tool_groups: Vec::new(),
                expected_effects: Vec::new(),
                checkpoint_policy: None,
                done_when: Vec::new(),
            })
            .collect(),
    })
}

fn parse_task_clarification_model_output(text: &str) -> Option<TaskClarificationModelOutput> {
    let value = serde_json::from_str::<Value>(text.trim())
        .ok()
        .or_else(|| extract_json_object(text).and_then(|json| serde_json::from_str(&json).ok()))?;
    let question = value
        .get("question")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|question| !question.is_empty())?
        .chars()
        .take(240)
        .collect::<String>();
    let options = value
        .get("options")
        .and_then(Value::as_array)
        .map(|options| {
            options
                .iter()
                .filter_map(parse_task_clarification_option_json)
                .take(3)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(parse_task_clarification_item_json)
                .take(8)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if options.is_empty() && items.is_empty() {
        None
    } else {
        Some(TaskClarificationModelOutput {
            kind: task_clarification_kind_from_value(value.get("kind")),
            submit_mode: task_clarification_submit_mode_from_value(value.get("submit_mode")),
            question,
            options,
            items,
        })
    }
}

fn task_clarification_from_model_output(
    output: TaskClarificationModelOutput,
) -> TaskPlanClarification {
    let items = if output.items.is_empty() {
        vec![TaskPlanClarificationItem {
            id: opend_protocol::ClarificationItemId::new(),
            question: output.question.clone(),
            options: output.options.clone(),
            allow_free_text: true,
            required: true,
            default_response: None,
        }]
    } else {
        output.items
    };
    TaskPlanClarification {
        id: opend_protocol::ClarificationId::new(),
        kind: output.kind,
        submit_mode: output.submit_mode,
        question: output.question,
        options: output.options,
        allow_free_text: true,
        items,
    }
}

fn parse_task_clarification_item_json(value: &Value) -> Option<TaskPlanClarificationItem> {
    let question = value
        .get("question")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|question| !question.is_empty())?
        .chars()
        .take(240)
        .collect::<String>();
    let options = value
        .get("options")
        .and_then(Value::as_array)
        .map(|options| {
            options
                .iter()
                .filter_map(parse_task_clarification_option_json)
                .take(3)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Some(TaskPlanClarificationItem {
        id: value
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(|id| {
                opend_protocol::ClarificationItemId::from(id.chars().take(80).collect::<String>())
            })
            .unwrap_or_default(),
        question,
        options,
        allow_free_text: value
            .get("allow_free_text")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        required: value
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        default_response: value
            .get("default_response")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|response| !response.is_empty())
            .map(|response| response.chars().take(240).collect()),
    })
}

fn parse_task_clarification_option_json(value: &Value) -> Option<TaskPlanClarificationOption> {
    let label = value
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|label| !label.is_empty())?;
    let response_text = value
        .get("response_text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|response| !response.is_empty())?;
    Some(TaskPlanClarificationOption {
        label: label.chars().take(60).collect(),
        response_text: response_text.chars().take(240).collect(),
    })
}

fn task_clarification_kind_from_value(value: Option<&Value>) -> TaskPlanClarificationKind {
    match value.and_then(Value::as_str).unwrap_or_default() {
        "confirmation" => TaskPlanClarificationKind::Confirmation,
        "choice" => TaskPlanClarificationKind::Choice,
        "review" => TaskPlanClarificationKind::Review,
        _ => TaskPlanClarificationKind::Clarification,
    }
}

fn task_clarification_submit_mode_from_value(
    value: Option<&Value>,
) -> TaskPlanClarificationSubmitMode {
    match value.and_then(Value::as_str).unwrap_or_default() {
        "any_one" => TaskPlanClarificationSubmitMode::AnyOne,
        "optional" => TaskPlanClarificationSubmitMode::Optional,
        _ => TaskPlanClarificationSubmitMode::AllRequired,
    }
}

fn normalize_plan_text_line(line: &str) -> String {
    line.trim()
        .trim_matches('`')
        .trim_matches('*')
        .trim()
        .to_owned()
}

fn is_plan_text_heading(line: &str) -> bool {
    let normalized = line.trim().trim_end_matches(':').trim();
    matches!(
        normalized.to_ascii_lowercase().as_str(),
        "json" | "steps" | "step" | "plan" | "execution plan"
    )
}

fn strip_plan_summary_marker(line: &str) -> String {
    for marker in ["summary:", "summary"] {
        if line
            .to_ascii_lowercase()
            .starts_with(&marker.to_ascii_lowercase())
        {
            return line[marker.len()..].trim().to_owned();
        }
    }
    line.to_owned()
}

fn strip_plan_step_marker(line: &str) -> Option<String> {
    let line = line.trim();
    for marker in ["- ", "* "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return Some(rest.trim().to_owned());
        }
    }
    if let Some(rest) = line.strip_prefix("Step ") {
        return strip_after_step_separator(rest);
    }
    if let Some(rest) = line.strip_prefix("step ") {
        return strip_after_step_separator(rest);
    }
    let digit_count = line.chars().take_while(|ch| ch.is_ascii_digit()).count();
    if digit_count > 0 {
        let rest = &line[digit_count..];
        if let Some(separator) = rest.chars().next() {
            if matches!(separator, '.' | ')' | ':') {
                return Some(rest[separator.len_utf8()..].trim().to_owned());
            }
        }
    }
    None
}

fn strip_after_step_separator(text: &str) -> Option<String> {
    let trimmed = text.trim_start();
    let split_index = trimmed
        .char_indices()
        .find_map(|(index, ch)| matches!(ch, '.' | ')' | ':').then_some(index))?;
    Some(
        trimmed[split_index + trimmed[split_index..].chars().next()?.len_utf8()..]
            .trim()
            .to_owned(),
    )
}
fn clean_plan_text(text: &str) -> String {
    text.trim()
        .trim_matches('-')
        .trim_matches('*')
        .trim()
        .to_owned()
}

fn extract_json_object(text: &str) -> Option<String> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    (start <= end).then(|| text[start..=end].to_owned())
}

fn code_task_runtime_context(
    session: &Session,
    current_context_run_id: Option<&RunId>,
) -> Option<String> {
    let checkpoint_run_id = session.runtime_state.get("run_id")?.as_str()?;
    if !current_context_run_id.is_some_and(|run_id| run_id.as_str() == checkpoint_run_id) {
        return None;
    }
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
        engine_call_id: None,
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

fn progress_status_summary(content: &str) -> String {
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
        let engine_call_id = entry
            .message
            .engine_call_id
            .as_ref()
            .map(|id| format!(" engine_call_id={}", id.as_str()))
            .unwrap_or_default();
        lines.push(format!("{role}{tool_calls}{engine_call_id}: {content}"));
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

fn engine_result_for_model(result: &EngineResult) -> String {
    let observation = result.model_observation();
    let bounded = truncate_chars(&observation, ENGINE_RESULT_OBSERVATION_LIMIT);
    let redacted = redact_text(&bounded);
    if result.is_success() {
        return redacted;
    }
    format!(
        "{redacted}\n\n[ERROR] The engine call failed. Analyze the bounded observation above, correct the inputs or approach, and retry only if the failure is recoverable."
    )
}

struct PermissionClassification {
    action: Action,
    risk: PermissionRisk,
    reason: Option<String>,
    summary: String,
    permission_key: String,
}

#[cfg(test)]
fn classify_tool_call(
    call: &EngineCall,
    tools: &[EngineActionDefinition],
) -> PermissionClassification {
    classify_tool_call_with_patterns(call, tools, &[])
}

fn classify_tool_call_with_patterns(
    call: &EngineCall,
    tools: &[EngineActionDefinition],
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
        "write_file" | "append_file" | "edit_file" => {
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
        _ => Action::EngineCall { call: call.clone() },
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
        Action::EngineCall { call } => format!("tool {} {}", call.name, call.arguments),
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
    web_research_result: Option<&EngineResult>,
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

    let mut lines = Vec::<String>::new();
    lines.push("Capability gap detected.".to_owned());
    lines.push(format!("Target: {}", task.target.description));
    lines.push(format!("Missing capability: {required_capability}"));
    lines.push(format!("Support status: {support_status}"));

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
        lines.push("Web research required.".to_owned());
        match web_research_result {
            Some(result) if result.is_success() => {
                let tool_name = result
                    .data
                    .get("tool")
                    .and_then(Value::as_str)
                    .unwrap_or("web_search");
                lines.push(format!("Web research result available from {tool_name}."));
            }
            Some(result) => {
                let reason = result
                    .error_message()
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or("web research failed");
                lines.push(format!("Web research blocker: {reason}"));
            }
            None => {}
        }
    }
    if intent.is_some_and(|intent| intent.needs_skill_draft) {
        lines.push("Skill draft required.".to_owned());
    }
    if intent.is_some_and(|intent| intent.needs_tool_draft) {
        lines.push("Tool draft required.".to_owned());
    }
    if let Some(research) = research {
        if let Some(artifact) = &research.fallback_artifact {
            lines.push(format!("Fallback artifact: {artifact}"));
        }
        if !research.available_options.is_empty() {
            lines.push("Available options:".to_owned());
            for option in &research.available_options {
                lines.push(format!(
                    "- {} ({:?}): {}",
                    option.name, option.option_type, option.description
                ));
            }
        }
        if !research.risks.is_empty() {
            lines.push(format!("Risks: {}", research.risks.join("; ")));
        }
    } else {
        lines.push(format!("Fallback artifact: {fallback_capability} report"));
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
    lines.push("Do not claim execution; provide the fallback artifact and ask for approval before creating new capability files.".to_owned());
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
    use chrono::DateTime;
    use futures_util::stream;
    use opend_model::{ModelCompletion, ModelEventStream, ModelProvider, ToolCallDelta};
    use opend_protocol::{
        ChangeId, CheckpointId, CommandOutput, EngineResult, FileChange, RuntimeEventType,
        TaskPlanApprovalDecision, TaskPlanApprovalRecord, TextDeltaPayload, ToolCallId,
        ToolCallInfo,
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

    struct RecordingGateway {
        runs: Mutex<Vec<Vec<ModelEvent>>>,
        contexts: Arc<Mutex<Vec<ModelCallContext>>>,
    }

    #[async_trait]
    impl ModelGateway for RecordingGateway {
        async fn stream_model(
            &self,
            context: ModelCallContext,
            _request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> opend_model::ModelResult<ModelEventStream> {
            self.contexts.lock().unwrap().push(context);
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

    struct CancelledModel;

    #[async_trait]
    impl ModelProvider for CancelledModel {
        async fn stream_chat(
            &self,
            _request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> opend_model::ModelResult<ModelEventStream> {
            Err(ModelError::Cancelled)
        }
    }

    #[derive(Default)]
    struct MockSessionStore {
        session: Mutex<Option<Session>>,
        events: Mutex<Vec<RuntimeEvent>>,
        runtime_checkpoints: Mutex<Vec<Value>>,
        artifacts: Mutex<Vec<ArtifactRef>>,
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
            {
                let mut guard = self.session.lock().unwrap();
                let session = guard
                    .get_or_insert_with(|| session(event.session_id.as_str(), ".", "gpt-test"));
                project_mock_session_event(session, &event);
            }
            self.events.lock().unwrap().push(event);
            Ok(())
        }

        async fn list_sessions(&self, _query: SessionQuery) -> CoreResult<Vec<SessionSummary>> {
            Ok(Vec::new())
        }

        async fn store_artifact(
            &self,
            session_id: SessionId,
            bytes: Vec<u8>,
            mime_type: String,
            preview: Option<String>,
            origin: Option<String>,
            trust: Option<String>,
        ) -> CoreResult<Option<ArtifactRef>> {
            let mut artifacts = self.artifacts.lock().unwrap();
            let sha256 = format!("{:064x}", artifacts.len() + 1);
            let reference = ArtifactRef::new(
                format!("opend-artifact://session/{}/{sha256}", session_id.as_str()),
                mime_type,
                bytes.len() as u64,
                sha256,
                preview,
                origin,
                trust,
            );
            artifacts.push(reference.clone());
            Ok(Some(reference))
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

    fn project_mock_session_event(session: &mut Session, event: &RuntimeEvent) {
        match &event.payload {
            EventPayload::TaskRunCreated(payload) => {
                session.active_run_id = Some(payload.run.id.clone());
                if let Some(existing) = session
                    .runs
                    .iter_mut()
                    .find(|existing| existing.id == payload.run.id)
                {
                    *existing = payload.run.clone();
                } else {
                    session.runs.push(payload.run.clone());
                }
            }
            EventPayload::TaskRunStatusChanged(payload) => {
                project_mock_run_status(session, &payload.run_id, payload.status, event.timestamp);
            }
            EventPayload::TaskPlanCreated(payload) | EventPayload::TaskPlanUpdated(payload) => {
                session.plan = Some(payload.plan.clone());
            }
            EventPayload::PlanApproved(payload) => {
                if let Some(plan) = session.plan.as_mut() {
                    project_mock_plan_approval(plan, &payload.approval);
                }
                project_mock_run_status(
                    session,
                    &payload.approval.run_id,
                    TaskRunStatus::ReadyToExecute,
                    event.timestamp,
                );
            }
            EventPayload::PlanRejected(payload) => {
                if let Some(plan) = session.plan.as_mut() {
                    project_mock_plan_approval(plan, &payload.approval);
                }
                project_mock_run_status(
                    session,
                    &payload.approval.run_id,
                    TaskRunStatus::Rejected,
                    event.timestamp,
                );
            }
            EventPayload::PlanClarificationRequested(payload) => {
                if let Some(plan) = session.plan.as_mut() {
                    if plan.id == payload.plan_id && plan.revision == payload.plan_revision {
                        plan.status = TaskPlanLifecycleStatus::Blocked;
                        plan.clarification = Some(payload.clarification.clone());
                        mark_mock_plan_blocked_step(plan);
                    }
                }
                project_mock_run_status(
                    session,
                    &payload.run_id,
                    TaskRunStatus::BlockedOnClarification,
                    event.timestamp,
                );
            }
            EventPayload::PlanClarificationReceived(payload) => {
                if let Some(plan) = session.plan.as_mut() {
                    if plan.id == payload.plan_id && plan.revision == payload.plan_revision {
                        plan.clarification = None;
                        if plan.approved_by_user && complete_mock_blocked_clarification_step(plan) {
                            plan.status = TaskPlanLifecycleStatus::Approved;
                        } else {
                            plan.status = TaskPlanLifecycleStatus::Draft;
                        }
                    }
                }
                project_mock_run_status(
                    session,
                    &payload.run_id,
                    TaskRunStatus::Planning,
                    event.timestamp,
                );
            }
            EventPayload::ReplanRequested(payload) => {
                if let Some(plan) = session.plan.as_mut() {
                    if plan.id == payload.plan_id && plan.revision == payload.from_revision {
                        plan.replans.push(opend_protocol::TaskPlanReplanRecord {
                            id: opend_protocol::ReplanId::new(),
                            run_id: payload.run_id.clone(),
                            plan_id: payload.plan_id.clone(),
                            from_revision: payload.from_revision,
                            to_revision: payload.from_revision.saturating_add(1),
                            reason: payload.reason.clone(),
                            requires_reapproval: true,
                            created_at: event.timestamp,
                        });
                        plan.status = TaskPlanLifecycleStatus::Superseded;
                    }
                }
                project_mock_run_status(
                    session,
                    &payload.run_id,
                    TaskRunStatus::Replanning,
                    event.timestamp,
                );
            }
            EventPayload::PlanStepStarted(payload)
            | EventPayload::PlanStepCompleted(payload)
            | EventPayload::PlanStepFailed(payload) => {
                if let Some(plan) = session.plan.as_mut() {
                    if plan.id == payload.plan_id && plan.revision == payload.plan_revision {
                        if let Some(step) = plan
                            .steps
                            .iter_mut()
                            .find(|step| step.step_id == payload.step_id)
                        {
                            step.status = payload.status;
                            if !payload.evidence.is_empty() {
                                step.evidence = payload.evidence.clone();
                            }
                        }
                    }
                }
            }
            EventPayload::TaskRunCompleted(payload)
            | EventPayload::TaskRunFailed(payload)
            | EventPayload::TaskRunCancelled(payload) => {
                project_mock_run_status(session, &payload.run_id, payload.status, event.timestamp);
                if let Some(plan) = session.plan.as_mut() {
                    if plan
                        .run_id
                        .as_ref()
                        .is_some_and(|plan_run_id| plan_run_id == &payload.run_id)
                    {
                        plan.status =
                            match payload.status {
                                TaskRunStatus::Completed => TaskPlanLifecycleStatus::Done,
                                TaskRunStatus::Failed => TaskPlanLifecycleStatus::Failed,
                                TaskRunStatus::Cancelled => {
                                    for step in plan.steps.iter_mut().filter(|step| {
                                        matches!(step.status, TaskPlanStatus::Running)
                                    }) {
                                        step.status = TaskPlanStatus::Cancelled;
                                        if step.evidence.is_empty() {
                                            step.evidence.push("task_run_cancelled".to_owned());
                                        }
                                    }
                                    TaskPlanLifecycleStatus::Cancelled
                                }
                                _ => plan.status,
                            };
                        plan.approval_required = false;
                        plan.requires_reapproval = false;
                    }
                }
            }
            _ => {}
        }
        session.updated_at = event.timestamp;
    }

    fn mark_mock_plan_blocked_step(plan: &mut TaskPlan) {
        let index = plan
            .steps
            .iter()
            .position(|step| matches!(step.status, TaskPlanStatus::Running))
            .or_else(|| {
                plan.steps
                    .iter()
                    .position(|step| matches!(step.status, TaskPlanStatus::Pending))
            });
        if let Some(index) = index {
            let step = &mut plan.steps[index];
            step.status = TaskPlanStatus::Blocked;
            if step.evidence.is_empty() {
                step.evidence.push("clarification_required".to_owned());
            }
        }
    }

    fn complete_mock_blocked_clarification_step(plan: &mut TaskPlan) -> bool {
        let Some(step) = plan.steps.iter_mut().find(|step| {
            matches!(
                step.status,
                TaskPlanStatus::Blocked | TaskPlanStatus::Running
            ) && step.kind == TaskPlanStepKind::Clarify
        }) else {
            return false;
        };
        step.status = TaskPlanStatus::Done;
        if step.evidence.is_empty() {
            step.evidence
                .push("clarification_response_recorded".to_owned());
        }
        true
    }

    fn project_mock_plan_approval(plan: &mut TaskPlan, approval: &TaskPlanApprovalRecord) {
        if plan.id != approval.plan_id || plan.revision != approval.plan_revision {
            return;
        }
        plan.run_id = Some(approval.run_id.clone());
        if !plan
            .approvals
            .iter()
            .any(|existing| existing.id == approval.id)
        {
            plan.approvals.push(approval.clone());
        }
        match approval.decision {
            TaskPlanApprovalDecision::Approved => {
                plan.status = TaskPlanLifecycleStatus::Approved;
                plan.approval_required = false;
                plan.requires_reapproval = false;
                plan.approved_by_user = true;
                plan.approved_at = Some(approval.created_at);
                plan.clarification = None;
            }
            TaskPlanApprovalDecision::Rejected | TaskPlanApprovalDecision::RequestChanges => {
                plan.status = TaskPlanLifecycleStatus::Rejected;
                plan.approval_required = false;
                plan.requires_reapproval = false;
                plan.approved_by_user = false;
                plan.approved_at = None;
                plan.clarification = None;
            }
        }
    }

    fn project_mock_run_status(
        session: &mut Session,
        run_id: &RunId,
        status: TaskRunStatus,
        timestamp: DateTime<Utc>,
    ) {
        if let Some(run) = session.runs.iter_mut().find(|run| &run.id == run_id) {
            run.status = status;
            run.updated_at = timestamp;
        }
        if matches!(
            status,
            TaskRunStatus::Completed
                | TaskRunStatus::Rejected
                | TaskRunStatus::Cancelled
                | TaskRunStatus::Failed
        ) {
            if session
                .active_run_id
                .as_ref()
                .is_some_and(|active| active == run_id)
            {
                session.active_run_id = None;
            }
        } else {
            session.active_run_id = Some(run_id.clone());
        }
    }

    #[tokio::test]
    async fn event_budget_externalizes_large_arguments_outputs_and_diffs() {
        let store = MockSessionStore::default();
        let session_id = SessionId::from("session-1");
        let budget = EventBudgetConfig::default();
        let large = "x".repeat(EVENT_INLINE_STRING_LIMIT + 1024);
        let mut arguments = json!({
            "path": "scripts/build_ppt.py",
            "content": large,
        });

        budget_engine_call_arguments(&store, &session_id, &mut arguments, &budget)
            .await
            .unwrap();

        assert!(arguments.get("content").is_none());
        assert!(arguments["content_ref"]["uri"]
            .as_str()
            .is_some_and(|uri| uri.starts_with("opend-artifact://session/session-1/")));
        assert!(arguments["content_preview"].as_str().unwrap().len() <= EVENT_PREVIEW_LIMIT + 20);

        let large_stdout = "o".repeat(EVENT_INLINE_STRING_LIMIT + 1);
        let large_diff = "d".repeat(EVENT_INLINE_STRING_LIMIT + 1);
        let mut result = EngineResult::ok("done")
            .with_command(CommandOutput {
                stdout: large_stdout,
                stderr: String::new(),
                stdout_ref: None,
                stderr_ref: None,
                exit_code: Some(0),
                timed_out: false,
                truncated: false,
            })
            .with_artifact(EngineArtifact::Diff {
                path: "scripts/build_ppt.py".to_owned(),
                diff: large_diff,
                before_hash: None,
                after_hash: None,
                diff_ref: None,
                diff_truncated: false,
            });

        budget_engine_result(&store, &session_id, &mut result, &budget)
            .await
            .unwrap();

        let output = result.command_output().unwrap();
        assert!(output.stdout.len() <= EVENT_PREVIEW_LIMIT + 20);
        assert!(output.stdout_ref.is_some());
        assert!(output.truncated);

        let diff_artifact = result
            .artifacts
            .iter()
            .find_map(|artifact| match artifact {
                EngineArtifact::Diff {
                    diff,
                    diff_ref,
                    diff_truncated,
                    ..
                } => Some((diff, diff_ref, diff_truncated)),
                _ => None,
            })
            .unwrap();
        assert!(diff_artifact.0.len() <= EVENT_PREVIEW_LIMIT + 20);
        assert!(diff_artifact.1.is_some());
        assert!(*diff_artifact.2);
        assert_eq!(store.artifacts.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn event_budget_uses_configured_thresholds() {
        let store = MockSessionStore::default();
        let session_id = SessionId::from("session-1");
        let budget = EventBudgetConfig {
            inline_string_threshold_bytes: 8,
            argument_delta_threshold_bytes: 4,
            preview_bytes: 4,
            event_jsonl_max_bytes: 128,
        };
        let mut arguments = json!({ "content": "0123456789" });

        budget_engine_call_arguments(&store, &session_id, &mut arguments, &budget)
            .await
            .unwrap();

        assert!(arguments.get("content").is_none());
        assert_eq!(
            arguments["content_preview"],
            json!("0123\n... truncated ...")
        );
        assert!(arguments["content_ref"]["uri"]
            .as_str()
            .is_some_and(|uri| uri.starts_with("opend-artifact://session/session-1/")));
    }

    #[test]
    fn tool_argument_delta_budget_emits_single_omission_marker() {
        let mut budget = ToolArgumentDeltaBudget::default();
        let first = budget
            .filter(0, Some("x".repeat(TOOL_ARGUMENT_DELTA_LIMIT + 10)))
            .unwrap();
        assert!(first.len() <= TOOL_ARGUMENT_DELTA_LIMIT + 80);
        assert!(first.contains("arguments_delta omitted"));
        assert_eq!(budget.filter(0, Some("more".to_owned())), None);

        let mut exact_budget = ToolArgumentDeltaBudget::default();
        assert_eq!(
            exact_budget
                .filter(1, Some("x".repeat(TOOL_ARGUMENT_DELTA_LIMIT)))
                .unwrap()
                .len(),
            TOOL_ARGUMENT_DELTA_LIMIT
        );
        let second = exact_budget.filter(1, Some("more".to_owned())).unwrap();
        assert_eq!(
            second,
            format!("... arguments_delta omitted after {TOOL_ARGUMENT_DELTA_LIMIT} bytes ...")
        );
        assert_eq!(exact_budget.filter(1, Some("again".to_owned())), None);
    }

    struct MockTools;

    #[async_trait]
    impl ToolRegistry for MockTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![EngineActionDefinition {
                name: "read_file".to_owned(),
                description: "Read a file".to_owned(),
                input_schema: json!({"type": "object"}),
                permission_level: opend_protocol::PermissionLevel::Read,
            }]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            assert_eq!(call.name, "read_file");
            EngineResult::ok("file contents")
        }
    }

    struct WebSearchTools;

    #[async_trait]
    impl ToolRegistry for WebSearchTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![EngineActionDefinition {
                name: "web_research".to_owned(),
                description: "Research the web".to_owned(),
                input_schema: json!({"type": "object"}),
                permission_level: opend_protocol::PermissionLevel::Read,
            }]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            assert_eq!(call.name, "web_research");
            assert!(call.arguments.get("task").is_some());
            EngineResult::ok(
                "web research selected 1 source(s), 1 evidence item(s), stop_reason=completed",
            )
            .with_data(json!({
                "tool": "web_research",
                "sources": [
                    {
                        "source_id": "S1",
                        "title": "candidate",
                        "url": "https://example.com",
                        "evidence": [{"kind": "quote", "text": "example"}]
                    }
                ]
            }))
        }
    }

    struct FailingTools;

    #[async_trait]
    impl ToolRegistry for FailingTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![EngineActionDefinition {
                name: "read_file".to_owned(),
                description: "Read a file".to_owned(),
                input_schema: json!({"type": "object"}),
                permission_level: opend_protocol::PermissionLevel::Read,
            }]
        }

        async fn execute(&self, _ctx: EngineContext, _call: EngineCall) -> EngineResult {
            EngineResult::fail("simulated tool failure")
        }
    }

    struct WritingTools;

    #[async_trait]
    impl ToolRegistry for WritingTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![EngineActionDefinition {
                name: "write_file".to_owned(),
                description: "Write a file".to_owned(),
                input_schema: json!({"type": "object"}),
                permission_level: opend_protocol::PermissionLevel::Write,
            }]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            assert_eq!(call.name, "write_file");
            EngineResult::ok("wrote file")
                .with_data(json!({"path": "src/main.rs"}))
                .with_file_change(FileChange {
                    id: ChangeId::from("change-1"),
                    path: "src/main.rs".to_owned(),
                    before_hash: Some("before".to_owned()),
                    after_hash: Some("after".to_owned()),
                    diff: Some("@@ -1 +1 @@\n-old\n+new".to_owned()),
                    diff_ref: None,
                    diff_truncated: false,
                })
        }
    }

    struct LargeArtifactTools {
        calls: Arc<Mutex<Vec<EngineCall>>>,
    }

    #[async_trait]
    impl ToolRegistry for LargeArtifactTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![
                EngineActionDefinition {
                    name: "write_file".to_owned(),
                    description: "Write a file".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Write,
                },
                EngineActionDefinition {
                    name: "append_file".to_owned(),
                    description: "Append to a file".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Write,
                },
            ]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            self.calls.lock().unwrap().push(call.clone());
            match call.name.as_str() {
                "append_file" => EngineResult::ok("appended file")
                    .with_data(json!({
                        "path": "training.md",
                        "changed": true,
                        "before_hash": "before",
                        "after_hash": "after",
                        "appended_bytes": 12,
                    }))
                    .with_file_change(FileChange {
                        id: ChangeId::from("large-change-1"),
                        path: "training.md".to_owned(),
                        before_hash: Some("before".to_owned()),
                        after_hash: Some("after".to_owned()),
                        diff: Some("@@ -0,0 +1 @@\n+chunk".to_owned()),
                        diff_ref: None,
                        diff_truncated: false,
                    }),
                name => EngineResult::fail(format!("unexpected tool: {name}")),
            }
        }
    }

    struct ReadOnlyTools;

    #[async_trait]
    impl ToolRegistry for ReadOnlyTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![EngineActionDefinition {
                name: "read_file".to_owned(),
                description: "Read a file".to_owned(),
                input_schema: json!({"type": "object"}),
                permission_level: opend_protocol::PermissionLevel::Read,
            }]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            assert_eq!(call.name, "read_file");
            EngineResult::ok("file contents")
        }
    }

    struct CodeWorkflowTools;

    #[async_trait]
    impl ToolRegistry for CodeWorkflowTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![
                EngineActionDefinition {
                    name: "read_file".to_owned(),
                    description: "Read a file".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Read,
                },
                EngineActionDefinition {
                    name: "write_file".to_owned(),
                    description: "Write a file".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Write,
                },
                EngineActionDefinition {
                    name: "run_command".to_owned(),
                    description: "Run a command".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Execute,
                },
            ]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            match call.name.as_str() {
                "read_file" => EngineResult::ok("fn main() {}"),
                "write_file" => EngineResult::ok("wrote file")
                    .with_data(json!({"path": "src/main.rs"}))
                    .with_file_change(FileChange {
                        id: ChangeId::from("change-1"),
                        path: "src/main.rs".to_owned(),
                        before_hash: Some("before".to_owned()),
                        after_hash: Some("after".to_owned()),
                        diff: Some("@@ -1 +1 @@\n-old\n+new".to_owned()),
                        diff_ref: None,
                        diff_truncated: false,
                    }),
                "run_command" => EngineResult::ok("test passed").with_command(CommandOutput {
                    stdout: "test passed".to_owned(),
                    stderr: String::new(),
                    stdout_ref: None,
                    stderr_ref: None,
                    exit_code: Some(0),
                    timed_out: false,
                    truncated: false,
                }),
                name => EngineResult::fail(format!("unexpected tool: {name}")),
            }
        }
    }

    struct OrchestrationWorkflowTools {
        calls: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait]
    impl ToolRegistry for OrchestrationWorkflowTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![
                EngineActionDefinition {
                    name: "read_file".to_owned(),
                    description: "Read a file".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Read,
                },
                EngineActionDefinition {
                    name: "search_files".to_owned(),
                    description: "Search files".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Read,
                },
                EngineActionDefinition {
                    name: "web_research".to_owned(),
                    description: "Research the web".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Read,
                },
                EngineActionDefinition {
                    name: "preview_mutation".to_owned(),
                    description: "Preview a mutation".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Write,
                },
                EngineActionDefinition {
                    name: "apply_mutation".to_owned(),
                    description: "Apply a mutation".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Write,
                },
                EngineActionDefinition {
                    name: "run_command".to_owned(),
                    description: "Run a command".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Execute,
                },
            ]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            self.calls.lock().unwrap().push(call.name.clone());
            match call.name.as_str() {
                "read_file" => EngineResult::ok("fn main() {}"),
                "search_files" => EngineResult::ok("src/main.rs"),
                "web_research" => EngineResult::ok("web evidence"),
                "preview_mutation" => {
                    EngineResult::ok("@@ -1 +1 @@\n-old\n+new").with_data(json!({
                        "path": "src/main.rs",
                        "changed": true,
                        "before_hash": "before",
                        "after_hash": "after",
                        "diff": "@@ -1 +1 @@\n-old\n+new",
                    }))
                }
                "apply_mutation" => EngineResult::ok("applied")
                    .with_data(json!({
                        "path": "src/main.rs",
                        "changed": true,
                        "before_hash": "before",
                        "after_hash": "after",
                        "diff": "@@ -1 +1 @@\n-old\n+new",
                    }))
                    .with_file_change(FileChange {
                        id: ChangeId::from("orch-change-1"),
                        path: "src/main.rs".to_owned(),
                        before_hash: Some("before".to_owned()),
                        after_hash: Some("after".to_owned()),
                        diff: Some("@@ -1 +1 @@\n-old\n+new".to_owned()),
                        diff_ref: None,
                        diff_truncated: false,
                    }),
                "run_command" => EngineResult::ok("tests passed").with_command(CommandOutput {
                    stdout: "tests passed".to_owned(),
                    stderr: String::new(),
                    stdout_ref: None,
                    stderr_ref: None,
                    exit_code: Some(0),
                    timed_out: false,
                    truncated: false,
                }),
                name => EngineResult::fail(format!("unexpected tool: {name}")),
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
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![
                EngineActionDefinition {
                    name: "read_file".to_owned(),
                    description: "Read a file".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Read,
                },
                EngineActionDefinition {
                    name: "write_file".to_owned(),
                    description: "Write a file".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Write,
                },
                EngineActionDefinition {
                    name: "run_command".to_owned(),
                    description: "Run hook".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Execute,
                },
            ]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            match call.name.as_str() {
                "run_command" if self.hook_success => EngineResult::ok("hook ok"),
                "run_command" => EngineResult::fail("hook failed"),
                "read_file" => {
                    *self.read_calls.lock().unwrap() += 1;
                    EngineResult::ok("file contents")
                }
                "write_file" => {
                    *self.write_calls.lock().unwrap() += 1;
                    EngineResult::ok("wrote file").with_file_change(FileChange {
                        id: ChangeId::from("change-1"),
                        path: "src/main.rs".to_owned(),
                        before_hash: Some("before".to_owned()),
                        after_hash: Some("after".to_owned()),
                        diff: Some("@@ -1 +1 @@\n-old\n+new".to_owned()),
                        diff_ref: None,
                        diff_truncated: false,
                    })
                }
                name => EngineResult::fail(format!("unexpected tool: {name}")),
            }
        }
    }

    struct RunCommandTools {
        calls: Arc<Mutex<Vec<EngineCall>>>,
    }

    #[async_trait]
    impl ToolRegistry for RunCommandTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![EngineActionDefinition {
                name: "run_command".to_owned(),
                description: "Run a command".to_owned(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "command": {"type": "string"}
                    },
                    "required": ["command"]
                }),
                permission_level: opend_protocol::PermissionLevel::Execute,
            }]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            assert_eq!(call.name, "run_command");
            self.calls.lock().unwrap().push(call);
            EngineResult::ok("10.0.0")
        }
    }

    struct DynamicFactoryTools;

    #[async_trait]
    impl ToolRegistry for DynamicFactoryTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![
                EngineActionDefinition {
                    name: "read_file".to_owned(),
                    description: "Read a file".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Read,
                },
                EngineActionDefinition {
                    name: "tool_discovery_analysis".to_owned(),
                    description: "Analyze tools".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Read,
                },
                EngineActionDefinition {
                    name: "tool_factory_install".to_owned(),
                    description: "Install a generated tool".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Execute,
                },
                EngineActionDefinition {
                    name: "tool_registry_invoke".to_owned(),
                    description: "Invoke a generated tool".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Execute,
                },
            ]
        }

        async fn execute(&self, _ctx: EngineContext, _call: EngineCall) -> EngineResult {
            EngineResult::ok("ok")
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

    struct DenyPermissions;

    #[async_trait]
    impl PermissionEngine for DenyPermissions {
        async fn check(&self, _request: PermissionRequest) -> PermissionResolution {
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
    async fn agent_turn_model_call_uses_gateway_context() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let contexts = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingGateway {
                runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                    "done",
                    "stop",
                    Vec::new(),
                ))]]),
                contexts: contexts.clone(),
            }),
            session_store,
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport,
            RuntimeConfig::default(),
        );

        runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        let contexts = contexts.lock().unwrap();
        assert!(contexts.iter().any(|context| {
            context.session_id == SessionId::from("session-1")
                && context.caller == "opend-core::agent_runtime"
                && context.purpose == ModelCallPurpose::AgentTurn
        }));
    }

    #[tokio::test]
    async fn intent_compiler_model_call_uses_gateway_context() {
        let contexts = Arc::new(Mutex::new(Vec::new()));
        let baseline = compile_task("create a realistic training video");
        let tools = vec![EngineActionDefinition {
            name: "read_file".to_owned(),
            description: "Read a file".to_owned(),
            input_schema: json!({"type": "object"}),
            permission_level: PermissionLevel::Read,
        }];
        let dynamic_policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };
        let input = IntentCompilerInput {
            user_request: "create a realistic training video",
            conversation_context: None,
            baseline: &baseline,
            tools: &tools,
            dynamic_policy: &dynamic_policy,
        };
        let gateway = Arc::new(RecordingGateway {
            runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                r#"{"primary_goal":"extend","requested_artifact":"video generation","capability_gap":true,"needs_web_research":true,"needs_skill_draft":true,"needs_tool_draft":true,"allow_dynamic_tool_requested":true,"confidence":0.86,"evidence":["video generation needs unavailable capability"],"next_action":"research_capability_gap"}"#,
                "stop",
                Vec::new(),
            ))]]),
            contexts: contexts.clone(),
        });

        let outcome = crate::compile_intent_with_model(
            gateway,
            ModelCallContext::new(
                SessionId::from("session-1"),
                RunId::from("run-1"),
                "opend-core::intent_compiler",
                ModelCallPurpose::IntentCompile,
            ),
            input,
            CancellationToken::new(),
        )
        .await;

        assert!(outcome.used_model);
        let contexts = contexts.lock().unwrap();
        assert_eq!(contexts[0].purpose, ModelCallPurpose::IntentCompile);
        assert_eq!(contexts[0].caller, "opend-core::intent_compiler");
    }

    #[tokio::test]
    async fn run_agent_hides_dynamic_factory_tools_for_modify_requests() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        approve_auto_plan(&session_store, "implement a small code change");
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
    async fn run_agent_does_not_continue_cancelled_plan_for_direct_chat_turn() {
        let session_store = Arc::new(MockSessionStore::default());
        seed_cancelled_document_history(&session_store);
        let transport = Arc::new(CapturingTransport::default());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                    "Hello. What would you like to work on next?",
                    "stop",
                    Vec::new(),
                ))]]),
                requests: requests.clone(),
            }),
            session_store,
            Arc::new(CodeWorkflowTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        runtime
            .run_agent(
                RunAgentRequest {
                    input: "hello".to_owned(),
                    run_id: Some(RunId::from("new-run")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1);

        let agent_request = &requests[0];
        assert!(agent_request.tools.is_empty());
        assert!(agent_request.messages.iter().all(|message| {
            !message
                .content
                .as_deref()
                .is_some_and(|content| content.contains("Current task plan"))
        }));
        assert!(transport
            .events
            .lock()
            .unwrap()
            .iter()
            .all(|event| { !matches!(event.payload, EventPayload::EngineCallStarted(_)) }));
    }

    #[tokio::test]
    async fn run_agent_uses_model_intent_to_start_fresh_plan_for_continuation_turn() {
        let session_store = Arc::new(MockSessionStore::default());
        seed_cancelled_document_history(&session_store);
        let transport = Arc::new(CapturingTransport::default());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        r#"{"primary_goal":"modify","requested_artifact":"editable Word document","capability_gap":false,"needs_web_research":false,"needs_skill_draft":false,"needs_tool_draft":false,"allow_dynamic_tool_requested":false,"confidence":0.89,"evidence":["current request explicitly asks to continue the prior document task"],"next_action":"modify_workspace"}"#,
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        r#"{"goal":"Continue the editable Word document task as a new run","summary":"Create a fresh plan from the explicit continuation request and prior context.","steps":["Confirm the latest document scope","Draft the editable Word document content","Review the generated document"]}"#,
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: requests.clone(),
            }),
            session_store.clone(),
            Arc::new(CodeWorkflowTools),
            Arc::new(AllowPermissions),
            transport,
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "continue the prior document task".to_owned(),
                    run_id: Some(RunId::from("new-run")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("plan_awaiting_approval")
        );
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("fresh continuation plan");
        assert_eq!(plan.run_id.as_ref().map(|id| id.as_str()), Some("new-run"));
        assert_eq!(plan.status, TaskPlanLifecycleStatus::AwaitingApproval);
        assert_eq!(plan.revision, 1);
        assert_eq!(plan.parent_revision, None);
        assert!(!plan.approved_by_user);
        assert!(plan.goal.contains("new run"));

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        let intent_prompt = requests[0]
            .messages
            .first()
            .and_then(|message| message.content.as_deref())
            .unwrap();
        assert!(intent_prompt.contains("Latest task plan: status=Cancelled"));
        let plan_prompt = requests[1]
            .messages
            .first()
            .and_then(|message| message.content.as_deref())
            .unwrap();
        assert!(plan_prompt.contains("Latest user message: continue the prior document task"));
    }

    #[tokio::test]
    async fn bare_continue_after_cancelled_plan_creates_fresh_plan_from_prior_goal() {
        let session_store = Arc::new(MockSessionStore::default());
        seed_cancelled_document_history(&session_store);
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(TimeoutModel),
            session_store.clone(),
            Arc::new(CodeWorkflowTools),
            Arc::new(AllowPermissions),
            transport,
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "继续".to_owned(),
                    run_id: Some(RunId::from("new-run")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("plan_awaiting_approval")
        );
        assert!(outcome.message.is_none());
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("fresh continuation plan");
        assert_eq!(plan.run_id.as_ref().map(|id| id.as_str()), Some("new-run"));
        assert_eq!(plan.status, TaskPlanLifecycleStatus::AwaitingApproval);
        assert!(plan
            .goal
            .contains("Create an editable Word document about network security"));
        assert!(plan
            .steps
            .iter()
            .all(|step| step.kind != TaskPlanStepKind::Clarify));
    }

    #[tokio::test]
    async fn bare_continue_after_cancelled_plan_routes_intent_from_prior_goal() {
        let session_store = Arc::new(MockSessionStore::default());
        seed_cancelled_document_history(&session_store);
        let transport = Arc::new(CapturingTransport::default());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                    r#"{"goal":"Create an editable Word document about network security","summary":"Continue the stopped document work as a fresh approval plan.","steps":["Review source material for the network security document","Outline the network security guide","Draft the editable Word document","Review formatting and completeness"]}"#,
                    "stop",
                    Vec::new(),
                ))]]),
                requests: requests.clone(),
            }),
            session_store.clone(),
            Arc::new(CodeWorkflowTools),
            Arc::new(AllowPermissions),
            transport,
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "继续".to_owned(),
                    run_id: Some(RunId::from("new-run")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("plan_awaiting_approval")
        );
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("fresh continuation plan");
        assert_eq!(plan.run_id.as_ref().map(|id| id.as_str()), Some("new-run"));
        assert_eq!(plan.status, TaskPlanLifecycleStatus::AwaitingApproval);
        assert!(plan
            .steps
            .iter()
            .all(|step| step.kind != TaskPlanStepKind::Clarify));

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let prompt = requests[0]
            .messages
            .first()
            .and_then(|message| message.content.as_deref())
            .unwrap();
        assert!(prompt.contains("OpenD's planning assistant"));
        assert!(prompt.contains(
            "Latest user message: Create an editable Word document about network security"
        ));
        assert!(!prompt.contains("Intent Compiler"));
    }

    #[tokio::test]
    async fn run_agent_rejects_spoofed_dynamic_factory_call_for_modify_requests() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        approve_auto_plan(&session_store, "implement a small code change");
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
            EventPayload::EngineCallFinished(payload) => Some(&payload.result),
            _ => None,
        });
        assert!(failed_tool_result.is_some_and(|result| {
            !result.is_success()
                && result
                    .error_message()
                    .is_some_and(|error| error.contains("does not exist"))
        }));
    }

    #[tokio::test]
    async fn run_agent_exposes_and_executes_dynamic_install_only_for_extend() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        approve_auto_plan(
            &session_store,
            "create a tool for a not integrated external api",
        );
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
                    EventPayload::EngineCallFinished(payload) => Some(payload.result.clone()),
                    _ => None,
                });
        assert!(tool_result.is_some_and(|result| result.is_success()));
    }

    #[tokio::test]
    async fn run_agent_handles_video_generation_as_cold_path_when_dynamic_disabled() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        approve_auto_plan(
            &session_store,
            "create a realistic basketball training video",
        );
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
                    input: "create a realistic basketball training video".to_owned(),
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
        assert!(content.contains("Capability gap detected"));
        assert!(content.contains("video_generation"));
        assert!(content.contains("Fallback artifact"));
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
        let request = "create a realistic Kobe dunk video with current references";
        approve_auto_plan(&session_store, request);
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
                    input: request.to_owned(),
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
        assert!(content.contains("Capability gap detected"));
        let saw_web_result = {
            let events = transport.events.lock().unwrap();
            events.iter().any(|event| {
                matches!(
                    &event.payload,
                    EventPayload::EngineCallFinished(payload)
                        if payload.result.is_success()
                            && payload.result.output_text().contains("web research selected")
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
        approve_auto_plan(&session_store, "implement a small code change");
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
        approve_auto_plan(&session_store, "implement a small code change");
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
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::EngineCallFinished(payload)
                if payload
                    .result
                    .file_changes()
                    .iter()
                    .any(|change| change.path == "src/main.rs")
        )));
        assert!(event_types.contains(&RuntimeEventType::Done));
        assert_eq!(
            event_types.last(),
            Some(&RuntimeEventType::TaskRunCompleted)
        );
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
    async fn run_agent_orchestration_disabled_keeps_single_runtime_path() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                    "Single runtime answer.",
                    "stop",
                    Vec::new(),
                ))]]),
                requests: requests.clone(),
            }),
            session_store.clone(),
            Arc::new(OrchestrationWorkflowTools { calls }),
            Arc::new(AllowPermissions),
            transport,
            RuntimeConfig::default(),
        );

        runtime
            .run_agent(
                RunAgentRequest {
                    input: "analyze README and search docs without changing code".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(requests.lock().unwrap().len(), 1);
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert!(persisted.runtime_state.get("orchestration").is_none());
    }

    #[tokio::test]
    async fn run_agent_orchestration_enabled_runs_restricted_workers_without_persisting_worker_messages(
    ) {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        "context ready",
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "research ready",
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "code surface ready",
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "Synthesized worker evidence.",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: requests.clone(),
            }),
            session_store.clone(),
            Arc::new(OrchestrationWorkflowTools { calls }),
            Arc::new(AllowPermissions),
            transport,
            orchestrate_config(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "analyze the code and search docs without changing code".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("orchestrated"));
        {
            let requests = requests.lock().unwrap();
            assert_eq!(requests.len(), 4);
            assert!(requests.iter().take(3).all(|request| {
                request
                    .tools
                    .iter()
                    .all(|tool| tool.permission_level == PermissionLevel::Read)
            }));
            assert!(requests.last().unwrap().tools.is_empty());
        }

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(persisted.messages.len(), 2);
        assert!(persisted.runtime_state.get("orchestration").is_some());
    }

    #[tokio::test]
    async fn run_agent_orchestration_applies_patch_proposal_through_main_runtime() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        approve_auto_plan(&session_store, "fix src/main.rs and run tests");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion("context ready", "stop", Vec::new()))],
                    vec![ModelEvent::Done(completion("analysis ready", "stop", Vec::new()))],
                    vec![ModelEvent::Done(completion(
                        "",
                        "tool_calls",
                        vec![ToolCallInfo {
                            id: ToolCallId::from("preview-call"),
                            call_id: None,
                            name: "preview_mutation".to_owned(),
                            arguments: r#"{"path":"src/main.rs","mutation":{"kind":"replace","old":"old","new":"new"}}"#.to_owned(),
                        }],
                    ))],
                    vec![ModelEvent::Done(completion("patch proposal ready", "stop", Vec::new()))],
                    vec![ModelEvent::Done(completion(
                        "",
                        "tool_calls",
                        vec![ToolCallInfo {
                            id: ToolCallId::from("verify-call"),
                            call_id: None,
                            name: "run_command".to_owned(),
                            arguments: r#"{"command":"cargo test -p opend-core"}"#.to_owned(),
                        }],
                    ))],
                    vec![ModelEvent::Done(completion("verification passed", "stop", Vec::new()))],
                    vec![ModelEvent::Done(completion(
                        "Applied src/main.rs and verification passed.",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: requests.clone(),
            }),
            session_store.clone(),
            Arc::new(OrchestrationWorkflowTools {
                calls: calls.clone(),
            }),
            Arc::new(AllowPermissions),
            transport.clone(),
            orchestrate_config(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "fix src/main.rs and run tests".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("orchestrated"));
        let calls = calls.lock().unwrap().clone();
        assert!(calls.contains(&"preview_mutation".to_owned()));
        assert!(calls.contains(&"apply_mutation".to_owned()));
        assert!(calls.contains(&"run_command".to_owned()));

        let patch_request = requests
            .lock()
            .unwrap()
            .iter()
            .find(|request| {
                request.messages.iter().any(|message| {
                    message
                        .content
                        .as_deref()
                        .is_some_and(|content| content.contains("Patch Proposal Worker"))
                })
            })
            .cloned()
            .expect("patch worker request");
        let patch_tools = patch_request
            .tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>();
        assert!(patch_tools.contains(&"preview_mutation"));
        assert!(!patch_tools.contains(&"apply_mutation"));

        let checkpoints = session_store.runtime_checkpoints.lock().unwrap();
        assert!(checkpoints.iter().any(|checkpoint| {
            checkpoint["orchestration"]["patch_proposals"]
                .as_array()
                .is_some_and(|proposals| {
                    proposals
                        .iter()
                        .any(|proposal| proposal["status"] == json!("applied"))
                })
        }));
        let events = transport.events.lock().unwrap();
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::EngineCallFinished(payload)
                if payload
                    .result
                    .file_changes()
                    .iter()
                    .any(|change| change.path == "src/main.rs")
        )));
    }

    #[tokio::test]
    async fn run_agent_orchestration_blocks_worker_forbidden_tool_spoofing() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        approve_auto_plan(&session_store, "fix src/main.rs and run tests");
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(MockModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion("context ready", "stop", Vec::new()))],
                    vec![ModelEvent::Done(completion("analysis ready", "stop", Vec::new()))],
                    vec![ModelEvent::Done(completion(
                        "",
                        "tool_calls",
                        vec![ToolCallInfo {
                            id: ToolCallId::from("bad-apply-1"),
                            call_id: None,
                            name: "apply_mutation".to_owned(),
                            arguments: r#"{"path":"src/main.rs","mutation":{"kind":"write","content":"bad"}}"#.to_owned(),
                        }],
                    ))],
                    vec![ModelEvent::Done(completion(
                        "",
                        "tool_calls",
                        vec![ToolCallInfo {
                            id: ToolCallId::from("bad-apply-2"),
                            call_id: None,
                            name: "apply_mutation".to_owned(),
                            arguments: r#"{"path":"src/main.rs","mutation":{"kind":"write","content":"bad"}}"#.to_owned(),
                        }],
                    ))],
                ]),
            }),
            session_store.clone(),
            Arc::new(OrchestrationWorkflowTools {
                calls: calls.clone(),
            }),
            Arc::new(AllowPermissions),
            transport,
            orchestrate_config(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "fix src/main.rs and run tests".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("orchestration_blocked")
        );
        assert!(!calls.lock().unwrap().contains(&"apply_mutation".to_owned()));
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert!(persisted.runtime_state["orchestration"]["blockers"]
            .as_array()
            .is_some_and(|blockers| !blockers.is_empty()));
    }

    #[tokio::test]
    async fn run_agent_orchestration_cancelled_worker_returns_cancelled_outcome() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(CancelledModel),
            session_store.clone(),
            Arc::new(OrchestrationWorkflowTools { calls }),
            Arc::new(AllowPermissions),
            transport.clone(),
            orchestrate_config(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "analyze the code and search docs without changing code".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert!(outcome.cancelled);
        assert_eq!(outcome.finish_reason, None);
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(
            persisted.runtime_state["orchestration"]["status"],
            json!("cancelled")
        );
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(event_types.contains(&RuntimeEventType::CheckpointCreated));
        assert!(event_types.contains(&RuntimeEventType::Cancelled));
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
        approve_auto_plan(&session_store, "fix src/main.rs and run cargo test");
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
                    pre_engine_call: vec!["check policy".to_owned()],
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
                EventPayload::EngineCallFinished(payload)
                    if !payload.result.is_success()
                        && payload.result
                            .error_message()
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
                    pre_engine_call: vec!["check policy".to_owned()],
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
                EventPayload::EngineCallStarted(payload)
                    if payload.engine_call.name == "run_command"
                        && payload.engine_call.arguments["env"]["OPEND_HOOK_PHASE"]
                            == json!("pre_response")
                        && payload.engine_call.arguments["env"]["OPEND_HOOK_TOOL_NAME"]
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
                EventPayload::EngineCallStarted(payload)
                    if payload.engine_call.name == "run_command"
                        && payload.engine_call.arguments["env"]["OPEND_HOOK_PHASE"]
                            == json!("post_response") =>
                {
                    Some(payload.engine_call.clone())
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
    async fn restored_code_step_state_does_not_cross_run_boundary() {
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
        restored.active_run_id = Some(RunId::from("old-run"));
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
        assert!(!events.iter().any(|event| {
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
    }

    #[tokio::test]
    async fn run_agent_emits_code_step_continuation_checkpoint_on_model_timeout() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        approve_auto_plan(&session_store, "implement a small code change");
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
                    input: "implement a small code change".to_owned(),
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
    async fn plan_run_mode_creates_awaiting_plan_without_tool_execution() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_tools(
            vec![vec![ModelEvent::Done(completion(
                r#"{"summary":"Update the requested Rust entrypoint after checking context.","steps":["Inspect src/main.rs","Apply the requested edit","Review the change before execution"]}"#,
                "stop",
                Vec::new(),
            ))]],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
            Arc::new(WritingTools),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "edit src/main.rs".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("plan_awaiting_approval")
        );
        assert!(outcome.message.is_none());
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("task plan");
        assert_eq!(plan.mode, RunMode::Plan);
        assert_eq!(plan.status, TaskPlanLifecycleStatus::AwaitingApproval);
        assert!(plan.approval_required);
        assert_eq!(
            plan.summary.as_deref(),
            Some("Update the requested Rust entrypoint after checking context.")
        );
        assert_eq!(
            plan.steps
                .iter()
                .map(|step| step.title.as_str())
                .collect::<Vec<_>>(),
            vec![
                "Inspect src/main.rs",
                "Apply the requested edit",
                "Review the change before execution",
            ]
        );
        assert_eq!(persisted.messages.len(), 1);

        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert_eq!(
            event_types,
            vec![
                RuntimeEventType::RunStarted,
                RuntimeEventType::TaskRunCreated,
                RuntimeEventType::TaskRunStatusChanged,
                RuntimeEventType::TaskPlanCreated,
                RuntimeEventType::PlanApprovalRequested,
            ]
        );
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::RunActivity(payload)
                if payload.kind == RunActivityKind::FinalResponse
                    && payload.status == RunActivityStatus::Blocked
                    && payload.detail.as_deref() == Some("plan_awaiting_approval")
        )));
        assert!(!event_types.contains(&RuntimeEventType::EngineCallStarted));
    }

    #[tokio::test]
    async fn plan_run_mode_directly_answers_chat_tasks() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion(
                "Hello. How can I help?",
                "stop",
                Vec::new(),
            ))]],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "nihao".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        assert_eq!(
            outcome
                .message
                .as_ref()
                .and_then(|message| message.content.as_deref()),
            Some("Hello. How can I help?")
        );
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert!(persisted.plan.is_none());
        assert_eq!(persisted.messages.len(), 2);

        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(event_types.contains(&RuntimeEventType::Done));
        assert!(!event_types.contains(&RuntimeEventType::TaskPlanCreated));
        assert!(!event_types.contains(&RuntimeEventType::PlanApprovalRequested));
    }

    #[tokio::test]
    async fn plan_run_mode_replans_same_run_pending_plan_action() {
        let session_store = Arc::new(MockSessionStore::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::new(),
                run_id: Some(RunId::from("approved-run")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::AwaitingApproval,
                goal: "Create a Word guide about software security".to_owned(),
                summary: None,
                steps: vec![TaskPlanStep::new(
                    1,
                    "Draft the guide".to_owned(),
                    TaskPlanStatus::Pending,
                )],
                approval_required: true,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: true,
                replans: Vec::new(),
                approved_at: None,
                approved_by_user: false,
                approvals: Vec::new(),
                revision: 1,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
        let requests = Arc::new(Mutex::new(Vec::new()));
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                    r#"{"goal":"Create a Word guide about software security in English with a checklist","summary":"Revise the Word guide plan for English output.","steps":["Research software security guide sections","Draft the editable Word content in English","Review the checklist and formatting"]}"#,
                    "stop",
                    Vec::new(),
                ))]]),
                requests: requests.clone(),
            }),
            session_store.clone(),
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport,
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "Use English and include a checklist".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("plan_awaiting_approval")
        );
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("revised task plan");
        assert_eq!(
            plan.run_id.as_ref().map(|id| id.as_str()),
            Some("approved-run")
        );
        assert_eq!(plan.revision, 2);
        assert_eq!(plan.parent_revision, Some(1));
        assert_eq!(plan.revision_reason.as_deref(), Some("material_revision"));
        assert_eq!(
            plan.goal,
            "Create a Word guide about software security in English with a checklist"
        );
        assert_eq!(
            plan.steps
                .iter()
                .map(|step| step.title.as_str())
                .collect::<Vec<_>>(),
            vec![
                "Research software security guide sections",
                "Draft the editable Word content in English",
                "Review the checklist and formatting",
            ]
        );
        let requests = requests.lock().unwrap();
        let prompt = requests[0]
            .messages
            .first()
            .and_then(|message| message.content.as_deref())
            .unwrap();
        assert!(prompt.contains("Create a Word guide about software security"));
        assert!(prompt.contains("Latest user message: Use English and include a checklist"));
        assert!(prompt.contains("Pending-plan conversation context"));
    }

    #[tokio::test]
    async fn normal_message_after_unapproved_plan_starts_fresh_plan() {
        let session_store = Arc::new(MockSessionStore::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            session.messages.push(session_message(Message {
                role: MessageRole::User,
                content: Some("Create an editable Word guide about network security".to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            }));
            session.messages.push(session_message(Message {
                role: MessageRole::User,
                content: Some("It must cover 2026".to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            }));
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::new(),
                run_id: Some(RunId::from("old-run")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::AwaitingApproval,
                goal: "Original request: Original request: Create an editable Word guide about network security Latest user clarification before approval: It must cover 2026 Plan the revised combined task.".to_owned(),
                summary: None,
                steps: vec![TaskPlanStep::new(1, "Old Word plan", TaskPlanStatus::Pending)],
                approval_required: true,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: true,
                replans: Vec::new(),
                approved_at: None,
                approved_by_user: false,
                approvals: Vec::new(),
                revision: 2,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
        let requests = Arc::new(Mutex::new(Vec::new()));
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        r#"{"primary_goal":"modify","requested_artifact":"editable PPT deck","capability_gap":false,"needs_web_research":false,"needs_skill_draft":false,"needs_tool_draft":false,"allow_dynamic_tool_requested":false,"confidence":0.88,"evidence":["current request asks to change the pending artifact to PPT"],"next_action":"modify_workspace"}"#,
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        r#"{"goal":"Change the new request to an editable PPT deck","summary":"Create a fresh plan for the latest request only.","steps":["Confirm the PPT scope","Design the PPT outline","Draft editable PPT content","Review coverage and formatting"]}"#,
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: requests.clone(),
            }),
            session_store.clone(),
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        runtime
            .run_agent(
                RunAgentRequest {
                    input: "Change it to PPT".to_owned(),
                    run_id: Some(RunId::from("new-run")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("fresh task plan");
        assert_eq!(plan.run_id.as_ref().map(|id| id.as_str()), Some("new-run"));
        assert_eq!(plan.revision, 1);
        assert_eq!(plan.parent_revision, None);
        assert!(plan.replans.is_empty());
        assert!(!plan.goal.contains("Original request"));
        assert!(!plan.goal.contains("Latest user clarification"));
        assert!(plan.goal.contains("PPT"));
        let titles = plan
            .steps
            .iter()
            .map(|step| step.title.as_str())
            .collect::<Vec<_>>();
        assert!(titles.iter().any(|title| title.contains("PPT")));
        let requests = requests.lock().unwrap();
        let intent_prompt = requests[0]
            .messages
            .first()
            .and_then(|message| message.content.as_deref())
            .unwrap();
        assert!(intent_prompt.contains("Prior conversation context"));
        let prompt = requests[1]
            .messages
            .first()
            .and_then(|message| message.content.as_deref())
            .unwrap();
        assert!(prompt.contains("Latest user message: Change it to PPT"));
        assert!(!prompt.contains("Pending-plan conversation context"));
        assert!(!prompt.contains("Original request: Original request"));
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(!event_types.contains(&RuntimeEventType::ReplanRequested));
    }

    #[tokio::test]
    async fn repeated_normal_message_after_unapproved_plan_keeps_revision_one() {
        let session_store = Arc::new(MockSessionStore::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::new(),
                run_id: Some(RunId::from("old-run")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::AwaitingApproval,
                goal: "给我生成一个word要精精美可编辑主要内容是针对网络全软件安全的指南说明"
                    .to_owned(),
                summary: Some("Old Word plan".to_owned()),
                steps: vec![TaskPlanStep::new(
                    1,
                    "Draft Word content",
                    TaskPlanStatus::Pending,
                )],
                approval_required: true,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: true,
                replans: Vec::new(),
                approved_at: None,
                approved_by_user: false,
                approvals: Vec::new(),
                revision: 2,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(TimeoutModel),
            session_store.clone(),
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        runtime
            .run_agent(
                RunAgentRequest {
                    input: "给我生成一个word要精精美可编辑主要内容是针对网络全软件安全的指南说明"
                        .to_owned(),
                    run_id: Some(RunId::from("new-run")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("fresh fallback plan");
        assert_eq!(plan.run_id.as_ref().map(|id| id.as_str()), Some("new-run"));
        assert_eq!(plan.revision, 1);
        assert_eq!(plan.parent_revision, None);
        assert!(plan.replans.is_empty());
        assert!(plan
            .summary
            .as_deref()
            .is_some_and(|summary| summary.contains("可编辑的 Word 文档")));
        assert!(plan
            .summary
            .as_deref()
            .is_some_and(|summary| summary.contains("网络全软件安全")));
        assert!(!plan
            .summary
            .as_deref()
            .is_some_and(|summary| summary.contains("Detected goal")));
        assert!(plan
            .steps
            .iter()
            .any(|step| step.title.contains("章节结构")));
        assert!(plan
            .steps
            .iter()
            .any(|step| step.title.contains("Word 正文内容")));
        assert!(plan
            .steps
            .iter()
            .all(|step| step.kind != TaskPlanStepKind::Clarify));
        assert!(!plan
            .steps
            .iter()
            .any(|step| step.title.contains("Confirm document scope")));
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(!event_types.contains(&RuntimeEventType::ReplanRequested));
    }

    #[tokio::test]
    async fn plan_run_mode_clarifies_unknown_modify_target_before_plan() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(TimeoutModel),
            session_store.clone(),
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport,
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "fix it".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("clarification_required")
        );
        assert!(outcome.message.is_none());
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("clarification plan");
        assert_eq!(plan.status, TaskPlanLifecycleStatus::Blocked);
        let clarification = plan.clarification.expect("clarification");
        assert!(clarification
            .question
            .contains("I need clarification before planning"));
        assert!(clarification
            .options
            .iter()
            .any(|option| option.label == "Provide target"));
        assert_eq!(persisted.messages.len(), 1);
    }

    #[tokio::test]
    async fn plan_run_mode_uses_model_clarification_wording_before_plan() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion(
                r#"{"question":"Which file should I change before planning?","options":[{"label":"Root README","response_text":"Update README.md"},{"label":"Inspect first","response_text":"Inspect the workspace and infer the target"}],"allow_free_text":true}"#,
                "stop",
                Vec::new(),
            ))]],
            session_store.clone(),
            transport,
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "fix it".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("clarification_required")
        );
        assert!(outcome.message.is_none());
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let clarification = persisted
            .plan
            .and_then(|plan| plan.clarification)
            .expect("clarification");
        assert!(clarification
            .question
            .contains("Which file should I change before planning?"));
        assert!(clarification
            .options
            .iter()
            .any(|option| option.label == "Root README"));
    }

    #[tokio::test]
    async fn plan_run_mode_uses_safe_fallback_when_model_plan_fails() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(TimeoutModel),
            session_store.clone(),
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport,
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        let input = "Create an editable security guide document";
        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: input.to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("plan_awaiting_approval")
        );
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("document fallback plan");
        assert_eq!(plan.goal, input);
        assert_eq!(
            plan.steps
                .iter()
                .map(|step| step.title.as_str())
            .collect::<Vec<_>>(),
            vec![
                "Review source material, section boundaries, and writing criteria for Create an editable security guide document",
                "Outline the sections, key points, and acceptance checklist for Create an editable security guide document",
                "Draft the editable Word document content",
                "Format and generate the editable Word document",
                "Review formatting, completeness, and delivery document",
            ]
        );
        assert!(plan
            .steps
            .iter()
            .all(|step| step.kind != TaskPlanStepKind::Clarify));
        assert!(plan.steps.iter().all(|step| {
            !step.title.contains("output path")
                && !step.title.contains("editable format")
                && step.done_when.iter().all(|done_when| {
                    !done_when.contains("output path") && !done_when.contains("editable format")
                })
        }));
        assert_eq!(plan.steps.len(), 5);
        assert!(plan.steps.iter().any(|step| {
            step.kind == TaskPlanStepKind::Modify
                && step.risk == TaskPlanStepRisk::High
                && step.checkpoint_policy == TaskPlanCheckpointPolicy::RequiredBefore
                && !step.expected_effects.is_empty()
                && !step.done_when.is_empty()
        }));
        assert!(plan
            .summary
            .as_deref()
            .is_some_and(|summary| summary.contains("editable Word document")));
        assert!(!plan
            .summary
            .as_deref()
            .is_some_and(|summary| summary.contains("Detected goal")));
    }

    #[tokio::test]
    async fn plan_run_mode_keeps_model_wording_for_mixed_language_request() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion(
                r#"{"goal":"Generate a bilingual editable Word document","summary":"Keep the model wording for a mixed-language document deliverable.","steps":["Outline the bilingual document structure","Draft editable Word document content","Review formatting and coverage"]}"#,
                "stop",
                Vec::new(),
            ))]],
            session_store.clone(),
            transport,
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        runtime
            .run_agent(
                RunAgentRequest {
                    input: "Generate a bilingual editable Word document".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("model plan");
        assert_eq!(plan.goal, "Generate a bilingual editable Word document");
        assert_eq!(
            plan.summary.as_deref(),
            Some("Keep the model wording for a mixed-language document deliverable.")
        );
        assert!(plan
            .steps
            .iter()
            .any(|step| step.title == "Outline the bilingual document structure"));
    }

    #[test]
    fn task_plan_parser_accepts_markdown_step_lists() {
        let parsed = parse_task_plan_model_output(
            "Plan: Draft the requested editable Word security guide.\n\
             Steps:\n\
             1. Research the software security guide structure\n\
             2. Draft the editable Word content\n\
             3. Review formatting and checklist coverage",
        )
        .expect("markdown plan should parse");

        assert!(parsed
            .summary
            .contains("Draft the requested editable Word security guide"));
        assert_eq!(
            parsed
                .steps
                .iter()
                .map(|step| step.title.as_str())
                .collect::<Vec<_>>(),
            vec![
                "Research the software security guide structure",
                "Draft the editable Word content",
                "Review formatting and checklist coverage",
            ]
        );
    }

    #[test]
    fn task_plan_parser_accepts_structured_step_ir() {
        let parsed = parse_task_plan_model_output(
            r#"{
              "goal": "Update parser safely",
              "summary": "Inspect, modify, and verify the parser.",
              "steps": [
                {
                  "title": "Patch parser module",
                  "kind": "modify",
                  "risk": "high",
                  "target_refs": ["src/parser.rs"],
                  "allowed_tool_groups": ["file_read", "file_write"],
                  "forbidden_tool_groups": ["command"],
                  "expected_effects": ["parser handles nested input"],
                  "checkpoint_policy": "required_before",
                  "done_when": ["parser file changed with reviewable diff"]
                }
              ]
            }"#,
        )
        .expect("structured plan should parse");

        let step = parsed.steps.first().expect("step");
        assert_eq!(step.title, "Patch parser module");
        assert_eq!(step.kind, Some(TaskPlanStepKind::Modify));
        assert_eq!(step.risk, Some(TaskPlanStepRisk::High));
        assert_eq!(step.target_refs, vec!["src/parser.rs"]);
        assert_eq!(
            step.checkpoint_policy,
            Some(TaskPlanCheckpointPolicy::RequiredBefore)
        );
    }

    #[test]
    fn task_plan_parser_keeps_up_to_eight_model_steps() {
        let parsed = parse_task_plan_model_output(
            r#"{
              "goal": "Build the complete feature",
              "summary": "Inspect, implement, and verify the complete feature.",
              "steps": [
                "Inspect current behavior",
                "Map affected interfaces",
                "Design the execution path",
                "Implement protocol changes",
                "Implement runtime changes",
                "Implement UI changes",
                "Run focused verification",
                "Report final status"
              ]
            }"#,
        )
        .expect("eight-step plan should parse");

        assert_eq!(parsed.steps.len(), 8);
    }

    #[tokio::test]
    async fn approved_plan_run_mode_continues_to_execution() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::new(),
                run_id: Some(RunId::from("run-1")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::Approved,
                goal: "inspect README".to_owned(),
                summary: None,
                steps: vec![],
                approval_required: false,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: false,
                replans: Vec::new(),
                approved_at: Some(Utc::now()),
                approved_by_user: true,
                approvals: Vec::new(),
                revision: 1,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion(
                "approved run executed",
                "stop",
                Vec::new(),
            ))]],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    run_id: Some(RunId::from("run-1")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(
            persisted.plan.as_ref().map(|plan| plan.status),
            Some(TaskPlanLifecycleStatus::Done)
        );
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(event_types.contains(&RuntimeEventType::Done));
    }

    #[tokio::test]
    async fn approved_plan_execution_skips_legacy_clarify_steps() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            let mut clarify = TaskPlanStep::new(
                1,
                "Confirm README inspection scope".to_owned(),
                TaskPlanStatus::Pending,
            );
            clarify.kind = TaskPlanStepKind::Clarify;
            clarify.target_refs = vec!["README.md".to_owned()];
            let mut inspect =
                TaskPlanStep::new(2, "Inspect README.md".to_owned(), TaskPlanStatus::Pending);
            inspect.kind = TaskPlanStepKind::Inspect;
            inspect.target_refs = vec!["README.md".to_owned()];
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::from("plan-1"),
                run_id: Some(RunId::from("run-1")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::Approved,
                goal: "inspect README".to_owned(),
                summary: None,
                steps: vec![clarify, inspect],
                approval_required: false,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: false,
                replans: Vec::new(),
                approved_at: Some(Utc::now()),
                approved_by_user: true,
                approvals: Vec::new(),
                revision: 1,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
        let runtime = runtime_with_model(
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
                    "Inspected the README.",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        let outcome = runtime
            .resume_approved_plan(
                RunAgentRequest {
                    input: "inspect README".to_owned(),
                    run_id: Some(RunId::from("run-1")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("completed plan");
        assert!(plan
            .steps
            .iter()
            .all(|step| step.kind != TaskPlanStepKind::Clarify));

        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(!event_types.contains(&RuntimeEventType::PlanClarificationRequested));
        assert!(event_types.contains(&RuntimeEventType::Done));
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::PlanStepStarted(payload) if payload.step_id == "step-2"
            )
        }));
    }

    #[test]
    fn document_plan_step_clarification_fallback_omits_delivery_system_details() {
        let context = crate::run_control::CurrentPlanStepContext {
            plan_id: opend_protocol::PlanId::from("plan-1"),
            plan_revision: 1,
            plan_goal: "Create an editable Word document about security".to_owned(),
            step_id: "step-1".to_owned(),
            title: "Confirm document content preferences".to_owned(),
            kind: TaskPlanStepKind::Clarify,
            risk: TaskPlanStepRisk::Low,
            target_refs: vec!["Word document".to_owned()],
            allowed_tool_groups: Vec::new(),
            forbidden_tool_groups: Vec::new(),
            expected_effects: vec!["document content preferences recorded".to_owned()],
            checkpoint_policy: TaskPlanCheckpointPolicy::NotNeeded,
            done_when: vec!["audience, scope, and purpose are clear".to_owned()],
        };

        let clarification = clarification_for_plan_step(&context, None);

        assert_eq!(
            clarification.question,
            "Confirm document content preferences"
        );
        assert_eq!(clarification.items.len(), 1);
        assert!(clarification.items.iter().all(|item| {
            item.allow_free_text
                && item.options.len() >= 2
                && !contains_system_delivery_detail(&item.question)
        }));
    }

    #[tokio::test]
    async fn approved_plan_clarification_response_resumes_next_step() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let clarification_id = opend_protocol::ClarificationId::from("clarification-1");
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            let mut clarify = TaskPlanStep::new(
                1,
                "Confirm document constraints".to_owned(),
                TaskPlanStatus::Blocked,
            );
            clarify.kind = TaskPlanStepKind::Clarify;
            let mut inspect =
                TaskPlanStep::new(2, "Inspect source material", TaskPlanStatus::Pending);
            inspect.kind = TaskPlanStepKind::Inspect;
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::from("plan-1"),
                run_id: Some(RunId::from("run-1")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::Blocked,
                goal: "Create an editable document".to_owned(),
                summary: None,
                steps: vec![clarify, inspect],
                approval_required: false,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: false,
                replans: Vec::new(),
                approved_at: Some(Utc::now()),
                approved_by_user: true,
                approvals: Vec::new(),
                revision: 1,
                clarification: Some(TaskPlanClarification {
                    id: clarification_id.clone(),
                    kind: TaskPlanClarificationKind::Clarification,
                    submit_mode: TaskPlanClarificationSubmitMode::AllRequired,
                    question: "Confirm document constraints".to_owned(),
                    options: Vec::new(),
                    allow_free_text: true,
                    items: Vec::new(),
                }),
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
        session_store
            .append_event(RuntimeEvent::new(
                RunId::from("run-1"),
                SessionId::from("session-1"),
                1,
                EventPayload::PlanClarificationReceived(
                    opend_protocol::PlanClarificationReceivedPayload {
                        run_id: RunId::from("run-1"),
                        plan_id: opend_protocol::PlanId::from("plan-1"),
                        plan_revision: 1,
                        clarification_id,
                        responses: Vec::new(),
                        response: "Audience: engineers. Output: security-guide.docx.".to_owned(),
                    },
                ),
            ))
            .await
            .unwrap();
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
                    "inspection complete",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store.clone(),
            transport,
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
            Arc::new(CodeWorkflowTools),
        );

        runtime
            .resume_approved_plan(
                RunAgentRequest {
                    run_id: Some(RunId::from("run-1")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("plan");
        assert_eq!(plan.status, TaskPlanLifecycleStatus::Done);
        assert!(plan
            .steps
            .iter()
            .all(|step| step.kind != TaskPlanStepKind::Clarify));
        assert_eq!(plan.steps[0].status, TaskPlanStatus::Done);
    }

    #[tokio::test]
    async fn approved_plan_completion_replans_when_material_steps_lack_evidence() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::from("plan-1"),
                run_id: Some(RunId::from("run-1")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::Approved,
                goal: "inspect README".to_owned(),
                summary: None,
                steps: vec![
                    TaskPlanStep::new(1, "Inspect README", TaskPlanStatus::Pending),
                    TaskPlanStep::new(2, "Verify result", TaskPlanStatus::Pending),
                ],
                approval_required: false,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: false,
                replans: Vec::new(),
                approved_at: Some(Utc::now()),
                approved_by_user: true,
                approvals: Vec::new(),
                revision: 1,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion(
                "approved run executed",
                "stop",
                Vec::new(),
            ))]],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        runtime
            .run_agent(
                RunAgentRequest {
                    run_id: Some(RunId::from("run-1")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("plan projection");
        assert_eq!(plan.status, TaskPlanLifecycleStatus::AwaitingApproval);
        assert_eq!(plan.revision, 2);
        assert_eq!(plan.steps[0].status, TaskPlanStatus::Pending);
        assert_eq!(plan.steps[1].status, TaskPlanStatus::Pending);

        let events = transport.events.lock().unwrap();
        let verifying = events
            .iter()
            .position(|event| {
                matches!(
                    &event.payload,
                    EventPayload::TaskRunStatusChanged(payload)
                        if payload.status == TaskRunStatus::Verifying
                )
            })
            .expect("verifying status event");
        let replanned = events
            .iter()
            .position(|event| matches!(event.payload, EventPayload::ReplanRequested(_)))
            .expect("replan event");
        let verification_failed = events
            .iter()
            .position(|event| {
                matches!(
                    &event.payload,
                    EventPayload::RunActivity(payload)
                        if payload.kind == RunActivityKind::Verification
                            && payload.status == RunActivityStatus::Failed
                )
            })
            .expect("verification failed activity");
        assert!(verifying < replanned);
        assert!(verifying < verification_failed);
        assert!(verification_failed < replanned);
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event.payload, EventPayload::PlanStepCompleted(_)))
                .count(),
            0
        );
    }

    #[tokio::test]
    async fn approved_plan_advances_steps_from_matching_tool_evidence() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            let mut inspect = TaskPlanStep::new(1, "Inspect files", TaskPlanStatus::Pending);
            inspect.kind = TaskPlanStepKind::Inspect;
            let mut modify = TaskPlanStep::new(2, "Apply changes", TaskPlanStatus::Pending);
            modify.kind = TaskPlanStepKind::Modify;
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::from("plan-1"),
                run_id: Some(RunId::from("run-1")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::Approved,
                goal: "implement a planned change".to_owned(),
                summary: None,
                steps: vec![inspect, modify],
                approval_required: false,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: false,
                replans: Vec::new(),
                approved_at: Some(Utc::now()),
                approved_by_user: true,
                approvals: Vec::new(),
                revision: 1,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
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
                    "planned change complete",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
            Arc::new(CodeWorkflowTools),
        );

        runtime
            .resume_approved_plan(
                RunAgentRequest {
                    run_id: Some(RunId::from("run-1")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let steps = persisted.plan.as_ref().expect("plan").steps.clone();
        assert_eq!(steps[0].status, TaskPlanStatus::Done);
        assert_eq!(steps[1].status, TaskPlanStatus::Done);

        let events = transport.events.lock().unwrap();
        let step_events = events
            .iter()
            .filter_map(|event| match &event.payload {
                EventPayload::PlanStepStarted(payload) => {
                    Some(("started", payload.step_id.as_str()))
                }
                EventPayload::PlanStepCompleted(payload) => {
                    Some(("completed", payload.step_id.as_str()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            step_events,
            vec![
                ("started", "step-1"),
                ("completed", "step-1"),
                ("started", "step-2"),
                ("completed", "step-2"),
            ]
        );
        let verification_activity_statuses = events
            .iter()
            .filter_map(|event| match &event.payload {
                EventPayload::RunActivity(payload)
                    if payload.kind == RunActivityKind::Verification =>
                {
                    Some(payload.status)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            verification_activity_statuses,
            vec![RunActivityStatus::Running, RunActivityStatus::Succeeded]
        );
    }

    #[tokio::test]
    async fn approved_material_plan_step_requires_tool_choice_until_step_evidence() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            let mut inspect = TaskPlanStep::new(1, "Inspect files", TaskPlanStatus::Pending);
            inspect.kind = TaskPlanStepKind::Inspect;
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::from("plan-1"),
                run_id: Some(RunId::from("run-1")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::Approved,
                goal: "inspect before changing files".to_owned(),
                summary: None,
                steps: vec![inspect],
                approval_required: false,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: false,
                replans: Vec::new(),
                approved_at: Some(Utc::now()),
                approved_by_user: true,
                approvals: Vec::new(),
                revision: 1,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
        let requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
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
                        "inspection complete",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: requests.clone(),
            }),
            session_store.clone(),
            Arc::new(CodeWorkflowTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        runtime
            .resume_approved_plan(
                RunAgentRequest {
                    run_id: Some(RunId::from("run-1")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        {
            let requests = requests.lock().unwrap();
            assert_eq!(requests.len(), 2);
            assert_eq!(requests[0].tool_choice, ToolChoice::Required);
            assert_eq!(requests[1].tool_choice, ToolChoice::Auto);
            assert!(requests[0].messages.iter().any(|message| {
                message.role == MessageRole::System
                    && message
                        .content
                        .as_deref()
                        .is_some_and(|content| content.contains("Current step: step-1"))
            }));
        }

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(
            persisted.plan.as_ref().map(|plan| plan.status),
            Some(TaskPlanLifecycleStatus::Done)
        );
        let events = transport.events.lock().unwrap();
        assert!(!events
            .iter()
            .any(|event| matches!(event.payload, EventPayload::PlanApprovalRequested(_))));
    }

    #[tokio::test]
    async fn modify_plan_step_does_not_complete_from_read_only_evidence() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            let mut modify = TaskPlanStep::new(1, "Apply changes", TaskPlanStatus::Pending);
            modify.kind = TaskPlanStepKind::Modify;
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::from("plan-1"),
                run_id: Some(RunId::from("run-1")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::Approved,
                goal: "implement a planned change".to_owned(),
                summary: None,
                steps: vec![modify],
                approval_required: false,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: false,
                replans: Vec::new(),
                approved_at: Some(Utc::now()),
                approved_by_user: true,
                approvals: Vec::new(),
                revision: 1,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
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
                    "I inspected the file but did not change it.",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
            Arc::new(CodeWorkflowTools),
        );

        runtime
            .resume_approved_plan(
                RunAgentRequest {
                    run_id: Some(RunId::from("run-1")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let events = transport.events.lock().unwrap();
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::PlanStepStarted(payload) if payload.step_id == "step-1"
        )));
        assert!(!events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::PlanStepCompleted(payload) if payload.step_id == "step-1"
        )));
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::ReplanRequested(payload)
                if payload.reason.contains("without required evidence")
        )));
    }

    #[tokio::test]
    async fn forbidden_plan_step_tool_fails_current_step() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            let mut inspect = TaskPlanStep::new(1, "Inspect files", TaskPlanStatus::Pending);
            inspect.kind = TaskPlanStepKind::Inspect;
            inspect.allowed_tool_groups = vec!["file_read".to_owned(), "search".to_owned()];
            inspect.forbidden_tool_groups = vec!["file_write".to_owned()];
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::from("plan-1"),
                run_id: Some(RunId::from("run-1")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::Approved,
                goal: "inspect before changing files".to_owned(),
                summary: None,
                steps: vec![inspect],
                approval_required: false,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: false,
                replans: Vec::new(),
                approved_at: Some(Utc::now()),
                approved_by_user: true,
                approvals: Vec::new(),
                revision: 1,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
        let runtime = runtime_with_tools(
            vec![vec![ModelEvent::Done(completion(
                "",
                "tool_calls",
                vec![ToolCallInfo {
                    id: ToolCallId::from("call-write"),
                    call_id: None,
                    name: "write_file".to_owned(),
                    arguments: r#"{"path":"src/main.rs","content":"fn main() {}"}"#.to_owned(),
                }],
            ))]],
            session_store,
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
            Arc::new(CodeWorkflowTools),
        );

        let result = runtime
            .resume_approved_plan(
                RunAgentRequest {
                    run_id: Some(RunId::from("run-1")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await;

        assert!(matches!(result, Err(CoreError::ToolNotFound(tool)) if tool == "write_file"));
        let events = transport.events.lock().unwrap();
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::PlanStepFailed(payload) if payload.step_id == "step-1"
        )));
        assert!(events
            .iter()
            .any(|event| matches!(event.payload, EventPayload::TaskRunFailed(_))));
    }

    #[tokio::test]
    async fn permission_denied_fails_current_plan_step() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            let mut modify = TaskPlanStep::new(1, "Apply changes", TaskPlanStatus::Pending);
            modify.kind = TaskPlanStepKind::Modify;
            modify.allowed_tool_groups = vec!["file_write".to_owned()];
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::from("plan-1"),
                run_id: Some(RunId::from("run-1")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::Approved,
                goal: "modify a file".to_owned(),
                summary: None,
                steps: vec![modify],
                approval_required: false,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: false,
                replans: Vec::new(),
                approved_at: Some(Utc::now()),
                approved_by_user: true,
                approvals: Vec::new(),
                revision: 1,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
        let runtime = AgentRuntime::new(
            Arc::new(MockModel {
                runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-write"),
                        call_id: None,
                        name: "write_file".to_owned(),
                        arguments: r#"{"path":"src/main.rs","content":"fn main() {}"}"#.to_owned(),
                    }],
                ))]]),
            }),
            session_store,
            Arc::new(CodeWorkflowTools),
            Arc::new(DenyPermissions),
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        let result = runtime
            .resume_approved_plan(
                RunAgentRequest {
                    run_id: Some(RunId::from("run-1")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await;

        assert!(matches!(result, Err(CoreError::PermissionDenied(tool)) if tool == "write_file"));
        let events = transport.events.lock().unwrap();
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::PlanStepFailed(payload) if payload.step_id == "step-1"
        )));
        assert!(events
            .iter()
            .any(|event| matches!(event.payload, EventPayload::TaskRunFailed(_))));
    }

    #[tokio::test]
    async fn model_request_cancellation_cancels_active_plan_run() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::from("plan-1"),
                run_id: Some(RunId::from("run-1")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::Approved,
                goal: "inspect before changing files".to_owned(),
                summary: None,
                steps: vec![TaskPlanStep::new(
                    1,
                    "Inspect files",
                    TaskPlanStatus::Pending,
                )],
                approval_required: false,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: false,
                replans: Vec::new(),
                approved_at: Some(Utc::now()),
                approved_by_user: true,
                approvals: Vec::new(),
                revision: 1,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
        let runtime = AgentRuntime::new(
            Arc::new(CancelledModel),
            session_store.clone(),
            Arc::new(CodeWorkflowTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        let outcome = runtime
            .resume_approved_plan(
                RunAgentRequest {
                    run_id: Some(RunId::from("run-1")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert!(outcome.cancelled);
        {
            let events = transport.events.lock().unwrap();
            assert!(events
                .iter()
                .any(|event| matches!(event.payload, EventPayload::Cancelled(_))));
            assert!(events
                .iter()
                .any(|event| matches!(event.payload, EventPayload::TaskRunCancelled(_))));
            assert!(!events
                .iter()
                .any(|event| matches!(event.payload, EventPayload::TaskRunFailed(_))));
        }
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.unwrap();
        assert_eq!(plan.status, TaskPlanLifecycleStatus::Cancelled);
        assert_eq!(plan.steps[0].status, TaskPlanStatus::Cancelled);
        assert_eq!(persisted.active_run_id, None);
    }

    #[tokio::test]
    async fn verification_failure_creates_bounded_replan_revision() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::from("plan-1"),
                run_id: Some(RunId::from("run-1")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::Running,
                goal: "inspect README".to_owned(),
                summary: None,
                steps: vec![
                    TaskPlanStep::new(1, "Inspect README", TaskPlanStatus::Done),
                    TaskPlanStep::new(2, "Verify result", TaskPlanStatus::Running),
                ],
                approval_required: false,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: false,
                replans: Vec::new(),
                approved_at: Some(Utc::now()),
                approved_by_user: true,
                approvals: Vec::new(),
                revision: 1,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
        let runtime = runtime_with_model(
            Vec::new(),
            session_store.clone(),
            transport.clone(),
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );
        let mut sequence = 1;

        runtime
            .complete_task_plan_if_running(
                &RunId::from("run-1"),
                &SessionId::from("session-1"),
                &mut sequence,
                crate::run_control::PlanVerificationEvidence {
                    has_tool_evidence: false,
                    has_mutation_evidence: false,
                    final_response: None,
                    notes: Vec::new(),
                },
            )
            .await
            .unwrap();

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("replanned task plan");
        assert_eq!(plan.status, TaskPlanLifecycleStatus::AwaitingApproval);
        assert_eq!(plan.revision, 2);
        assert_eq!(plan.parent_revision, Some(1));
        assert!(plan.requires_reapproval);
        assert_eq!(plan.replans.len(), 1);
        assert!(plan.steps.iter().any(|step| {
            matches!(step.kind, TaskPlanStepKind::Verify)
                && matches!(step.status, TaskPlanStatus::Pending)
        }));

        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(event_types.contains(&RuntimeEventType::ReplanRequested));
        assert!(event_types.contains(&RuntimeEventType::PlanApprovalRequested));
        assert!(!event_types.contains(&RuntimeEventType::TaskRunFailed));
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::TaskRunStatusChanged(payload)
                if payload.status == TaskRunStatus::Verifying
        )));
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::TaskRunStatusChanged(payload)
                if payload.status == TaskRunStatus::Replanning
        )));
    }

    #[tokio::test]
    async fn approved_auto_plan_continues_to_execution() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::new(),
                run_id: Some(RunId::from("run-1")),
                mode: RunMode::Auto,
                status: TaskPlanLifecycleStatus::Approved,
                goal: "inspect README".to_owned(),
                summary: None,
                steps: vec![],
                approval_required: false,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: false,
                replans: Vec::new(),
                approved_at: Some(Utc::now()),
                approved_by_user: true,
                approvals: Vec::new(),
                revision: 1,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion(
                "approved auto run executed",
                "stop",
                Vec::new(),
            ))]],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    run_id: Some(RunId::from("run-1")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(
            persisted.plan.as_ref().map(|plan| plan.status),
            Some(TaskPlanLifecycleStatus::Done)
        );
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(event_types.contains(&RuntimeEventType::Done));
    }

    #[tokio::test]
    async fn resume_approved_plan_does_not_append_duplicate_user_message() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            session.messages.push(session_message(Message {
                role: MessageRole::User,
                content: Some("inspect README".to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            }));
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::new(),
                run_id: Some(RunId::from("run-1")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::Approved,
                goal: "inspect README".to_owned(),
                summary: None,
                steps: vec![],
                approval_required: false,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: false,
                replans: Vec::new(),
                approved_at: Some(Utc::now()),
                approved_by_user: true,
                approvals: Vec::new(),
                revision: 1,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion(
                "approved run executed",
                "stop",
                Vec::new(),
            ))]],
            session_store.clone(),
            transport,
            RuntimeConfig {
                run_mode: RunMode::Plan,
                ..RuntimeConfig::default()
            },
        );

        let outcome = runtime
            .resume_approved_plan(
                RunAgentRequest {
                    run_id: Some(RunId::from("run-1")),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let user_message_count = persisted
            .messages
            .iter()
            .filter(|message| message.message.role == MessageRole::User)
            .count();
        assert_eq!(user_message_count, 1);
        assert_eq!(
            persisted.plan.as_ref().map(|plan| plan.status),
            Some(TaskPlanLifecycleStatus::Done)
        );
    }

    #[tokio::test]
    async fn auto_run_mode_clarifies_unknown_modify_target() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(TimeoutModel),
            session_store.clone(),
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "fix it".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("clarification_required")
        );
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("clarification plan");
        assert_eq!(plan.mode, RunMode::Auto);
        assert_eq!(plan.status, TaskPlanLifecycleStatus::Blocked);
        assert!(plan.clarification.is_some());
        assert_eq!(persisted.messages.len(), 1);
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(!event_types.contains(&RuntimeEventType::EngineCallStarted));
    }

    #[tokio::test]
    async fn auto_run_mode_directly_answers_simple_question() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion(
                "OpenD is a local agent runtime.",
                "stop",
                Vec::new(),
            ))]],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "what is OpenD?".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert!(persisted.plan.is_none());
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(event_types.contains(&RuntimeEventType::Done));
    }

    #[tokio::test]
    async fn auto_run_mode_awaits_approval_for_document_task() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(TimeoutModel),
            session_store.clone(),
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "Create an editable security guide document".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("plan_awaiting_approval")
        );
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("document task plan");
        assert_eq!(plan.mode, RunMode::Auto);
        assert_eq!(plan.status, TaskPlanLifecycleStatus::AwaitingApproval);
        assert!(plan.approval_required);
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(!event_types.contains(&RuntimeEventType::EngineCallStarted));
    }

    #[tokio::test]
    async fn auto_run_mode_awaits_approval_for_complex_code_task() {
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
                        id: ToolCallId::from("call-verify"),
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

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "fix src/main.rs and run cargo test".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("plan_awaiting_approval")
        );
        assert!(outcome.message.is_none());
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("task plan");
        assert_eq!(plan.mode, RunMode::Auto);
        assert_eq!(plan.status, TaskPlanLifecycleStatus::AwaitingApproval);
        assert!(plan.approval_required);
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(!event_types.contains(&RuntimeEventType::EngineCallStarted));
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
                    RuntimeEventType::TaskRunCreated,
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
                RuntimeEventType::TaskRunCreated,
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
    async fn run_agent_emits_specific_error_when_tool_arguments_are_truncated() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![
                vec![ModelEvent::Done(completion_with_usage(
                    "",
                    "length",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-1"),
                        call_id: None,
                        name: "write_file".to_owned(),
                        arguments: r#"{"content":"unterminated"#.to_owned(),
                    }],
                    Some(opend_protocol::TokenUsage {
                        prompt_tokens: 10,
                        completion_tokens: 4096,
                        total_tokens: 4106,
                    }),
                ))],
                vec![ModelEvent::Done(completion_with_usage(
                    "",
                    "length",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-2"),
                        call_id: None,
                        name: "write_file".to_owned(),
                        arguments: r#"{"content":"still unterminated"#.to_owned(),
                    }],
                    Some(opend_protocol::TokenUsage {
                        prompt_tokens: 20,
                        completion_tokens: 4096,
                        total_tokens: 4116,
                    }),
                ))],
            ],
            session_store,
            transport.clone(),
            RuntimeConfig {
                max_tokens: Some(4096),
                ..RuntimeConfig::default()
            },
        );

        let error = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap_err();
        let error_text = error.to_string();
        assert!(error_text.contains("model output hit max tokens"));
        assert!(error_text.contains("tool call call-2"));

        let events = transport.events.lock().unwrap();
        let event_types = events
            .iter()
            .map(|event| event.event_type)
            .collect::<Vec<_>>();
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::AgentStatus(payload)
                    if payload.phase == AgentStatusPhase::RecoverableInterrupted
                        && payload.stage.as_deref() == Some("tool_argument_repair")
            )
        }));
        let error_payload = events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::Error(payload) => Some(payload),
                _ => None,
            })
            .unwrap_or_else(|| panic!("expected error event; got {event_types:?}"));
        assert!(error_payload.error.contains("model output hit max tokens"));

        let activity = events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::RunActivity(payload)
                    if payload.status == RunActivityStatus::Failed =>
                {
                    Some(payload)
                }
                _ => None,
            })
            .expect("expected failed run activity");
        assert!(activity
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("model output hit max tokens"));
    }

    #[tokio::test]
    async fn run_agent_retries_truncated_tool_arguments_with_append_file_guidance() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        approve_auto_plan(
            &session_store,
            "create a large software security training document",
        );
        let requests = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion_with_usage(
                        "",
                        "length",
                        vec![ToolCallInfo {
                            id: ToolCallId::from("call-too-large"),
                            call_id: None,
                            name: "write_file".to_owned(),
                            arguments: r#"{"path":"training.md","content":"unterminated"#
                                .to_owned(),
                        }],
                        Some(opend_protocol::TokenUsage {
                            prompt_tokens: 10,
                            completion_tokens: 4096,
                            total_tokens: 4106,
                        }),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "",
                        "tool_calls",
                        vec![ToolCallInfo {
                            id: ToolCallId::from("call-append"),
                            call_id: None,
                            name: "append_file".to_owned(),
                            arguments: r#"{"path":"training.md","content":"chunk\n","reset":true}"#
                                .to_owned(),
                        }],
                    ))],
                    vec![ModelEvent::Done(completion(
                        "Created training.md.",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: requests.clone(),
            }),
            session_store,
            Arc::new(LargeArtifactTools {
                calls: calls.clone(),
            }),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig {
                max_tokens: Some(4096),
                ..RuntimeConfig::default()
            },
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "create a large software security training document".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.message.and_then(|message| message.content),
            Some("Created training.md.".to_owned())
        );
        assert_eq!(
            calls
                .lock()
                .unwrap()
                .iter()
                .map(|call| call.name.as_str())
                .collect::<Vec<_>>(),
            vec!["append_file"]
        );
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0].tool_choice, ToolChoice::Auto);
        assert_eq!(requests[1].tool_choice, ToolChoice::Required);
        assert_eq!(requests[2].tool_choice, ToolChoice::Auto);
        assert!(requests[1].messages.iter().any(|message| {
            message.role == MessageRole::System
                && message.content.as_deref().is_some_and(|content| {
                    content.contains("append_file") && content.contains("truncated")
                })
        }));

        let events = transport.events.lock().unwrap();
        assert!(!events
            .iter()
            .any(|event| matches!(event.payload, EventPayload::Error(_))));
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::AgentStatus(payload)
                    if payload.phase == AgentStatusPhase::RecoverableInterrupted
                        && payload.stage.as_deref() == Some("tool_argument_repair")
            )
        }));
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
            "The project already looks healthy."
        ));
        assert!(looks_like_progress_narration(
            "I'll inspect the README first."
        ));
        assert!(looks_like_progress_narration("I will run the tests next."));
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
        assert!(event_types.contains(&RuntimeEventType::EngineCallStarted));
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
            .position(|event| event.event_type == RuntimeEventType::EngineCallStarted)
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
                "Please confirm whether I should continue.",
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
                RuntimeEventType::TaskRunCreated,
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
            assert!(event_types.contains(&RuntimeEventType::EngineCallStarted));
            assert!(!event_types.contains(&RuntimeEventType::PermissionRequest));
            assert!(event_types.contains(&RuntimeEventType::PermissionResolved));
            assert!(event_types.contains(&RuntimeEventType::EngineCallFinished));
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
            persisted.messages[2].message.engine_call_id,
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
            read_activity.engine_call_id.as_ref(),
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
    async fn run_agent_emits_file_change_artifacts_from_engine_results() {
        let session_store = Arc::new(MockSessionStore::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            let mut modify = TaskPlanStep::new(1, "Apply file change", TaskPlanStatus::Pending);
            modify.kind = TaskPlanStepKind::Modify;
            modify.allowed_tool_groups = vec!["file_write".to_owned()];
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::from("plan-1"),
                run_id: Some(RunId::from("approved-run")),
                mode: RunMode::Auto,
                status: TaskPlanLifecycleStatus::Approved,
                goal: "write src/main.rs".to_owned(),
                summary: None,
                steps: vec![modify],
                approval_required: false,
                parent_revision: None,
                revision_reason: None,
                requires_reapproval: false,
                replans: Vec::new(),
                approved_at: Some(Utc::now()),
                approved_by_user: true,
                approvals: Vec::new(),
                revision: 1,
                clarification: None,
                updated_at: Utc::now(),
            });
            *guard = Some(session);
        }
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
                vec![ModelEvent::Done(completion(
                    "Updated src/main.rs.",
                    "stop",
                    Vec::new(),
                ))],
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
        assert!(event_types.contains(&RuntimeEventType::EngineCallFinished));
        let result_index = event_types
            .iter()
            .position(|kind| *kind == RuntimeEventType::EngineCallFinished)
            .unwrap();
        let file_edit_activity_index = events
            .iter()
            .position(|event| {
                matches!(
                    &event.payload,
                    EventPayload::RunActivity(payload)
                        if payload.kind == RunActivityKind::FileEdit
                            && payload.status == RunActivityStatus::Succeeded
                )
            })
            .unwrap();
        assert!(result_index < file_edit_activity_index);
        assert!(matches!(
            &events[result_index].payload,
            EventPayload::EngineCallFinished(payload)
                if payload
                    .result
                    .file_changes()
                    .iter()
                    .any(|change| change.path == "src/main.rs")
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
        assert!(event_types.contains(&RuntimeEventType::EngineCallDelta));
        assert!(event_types.contains(&RuntimeEventType::EngineCallStarted));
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
        let failure_observation = persisted.messages[2]
            .message
            .content
            .as_deref()
            .unwrap_or_default();
        assert!(failure_observation.contains("simulated tool failure"));
        assert!(failure_observation.contains("[ERROR] The engine call failed"));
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
                engine_call_id: None,
                attachments: Vec::new(),
            }));
        }
        *session_store.session.lock().unwrap() = Some(stored);
        approve_auto_plan(&session_store, "inspect README");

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
            engine_call_id: None,
            attachments: Vec::new(),
        }));

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
            None,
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
            engine_call_id: None,
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("continue".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            engine_call_id: None,
            attachments: Vec::new(),
        }));

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
            None,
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
            engine_call_id: None,
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::Tool,
            content: Some("ok".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            engine_call_id: Some(ToolCallId::from("call-1")),
            attachments: Vec::new(),
        }));

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
            None,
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
                engine_call_id: None,
                attachments: Vec::new(),
            }));
        }

        // Add a tool round whose Assistant message will be outside the truncation window.
        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("do something".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            engine_call_id: None,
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
            engine_call_id: None,
            attachments: Vec::new(),
        }));
        // This Tool result will be first in the truncated slice.
        session.messages.push(session_message(Message {
            role: MessageRole::Tool,
            content: Some("file content".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            engine_call_id: Some(ToolCallId::from("call_yjLbyWXT3NtxZerNaiNRD2oQ")),
            attachments: Vec::new(),
        }));
        // A follow-up user message.
        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("continue".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            engine_call_id: None,
            attachments: Vec::new(),
        }));

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
            None,
        );
        let messages = outcome.messages;

        // No Tool message without a matching Assistant tool_call should appear.
        for msg in &messages {
            if msg.role == MessageRole::Tool {
                let has_matching_assistant = messages.iter().any(|m| {
                    m.role == MessageRole::Assistant
                        && m.tool_calls.iter().any(|tc| {
                            tc.id == msg.engine_call_id.clone().unwrap_or_default()
                                || tc.call_id.as_deref()
                                    == msg.engine_call_id.as_ref().map(|id| id.as_str())
                        })
                });
                assert!(
                    has_matching_assistant,
                    "Tool message with engine_call_id {:?} must have a matching Assistant tool_call",
                    msg.engine_call_id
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
                engine_call_id: None,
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
            engine_call_id: None,
            attachments: Vec::new(),
        }));
        // Only one tool result - the second was truncated away.
        session.messages.push(session_message(Message {
            role: MessageRole::Tool,
            content: Some("readme content".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            engine_call_id: Some(ToolCallId::from("call-kept")),
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("continue".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            engine_call_id: None,
            attachments: Vec::new(),
        }));

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
            None,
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
            engine_call_id: Some(ToolCallId::from("call_yjLbyWXT3NtxZerNaiNRD2oQ")),
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("continue".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            engine_call_id: None,
            attachments: Vec::new(),
        }));

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
            None,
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
            engine_call_id: None,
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
            engine_call_id: None,
            attachments: Vec::new(),
        }));
        // Only result for call-A, call-B result is missing
        session.messages.push(session_message(Message {
            role: MessageRole::Tool,
            content: Some("a content".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            engine_call_id: Some(ToolCallId::from("call-A")),
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("continue".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            engine_call_id: None,
            attachments: Vec::new(),
        }));

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
            None,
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
                engine_call_id: None,
                attachments: Vec::new(),
            }));
        }

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
            None,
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
    fn context_messages_include_task_plan_for_matching_run_context() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");
        let run_id = RunId::from("run-plan");
        session.plan = Some(opend_protocol::TaskPlan {
            id: opend_protocol::PlanId::new(),
            run_id: Some(run_id.clone()),
            mode: RunMode::Plan,
            status: TaskPlanLifecycleStatus::Draft,
            goal: "Fix model config".to_owned(),
            summary: None,
            steps: vec![opend_protocol::TaskPlanStep::new(
                1,
                "Run model doctor".to_owned(),
                opend_protocol::TaskPlanStatus::Pending,
            )],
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
            updated_at: Utc::now(),
        });

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
            Some(&run_id),
        );
        let messages = outcome.messages;

        assert!(messages[1]
            .content
            .as_deref()
            .unwrap()
            .contains("Current task plan"));
    }

    #[test]
    fn context_messages_skip_task_plan_without_matching_run_context() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");
        session.plan = Some(opend_protocol::TaskPlan {
            id: opend_protocol::PlanId::new(),
            run_id: Some(RunId::from("old-run")),
            mode: RunMode::Plan,
            status: TaskPlanLifecycleStatus::Running,
            goal: "Fix model config".to_owned(),
            summary: None,
            steps: vec![opend_protocol::TaskPlanStep::new(
                1,
                "Run model doctor".to_owned(),
                opend_protocol::TaskPlanStatus::Running,
            )],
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
            updated_at: Utc::now(),
        });

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
            None,
        );

        assert!(outcome.messages.iter().all(|message| {
            !message
                .content
                .as_deref()
                .is_some_and(|content| content.contains("Current task plan"))
        }));
    }

    #[test]
    fn context_messages_skip_cancelled_task_plan() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");
        session.plan = Some(opend_protocol::TaskPlan {
            id: opend_protocol::PlanId::new(),
            run_id: Some(RunId::from("cancelled-run")),
            mode: RunMode::Plan,
            status: TaskPlanLifecycleStatus::Cancelled,
            goal: "Fix model config".to_owned(),
            summary: None,
            steps: vec![opend_protocol::TaskPlanStep::new(
                1,
                "Run model doctor".to_owned(),
                opend_protocol::TaskPlanStatus::Cancelled,
            )],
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
            updated_at: Utc::now(),
        });

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
            None,
        );

        assert!(outcome.messages.iter().all(|message| {
            !message
                .content
                .as_deref()
                .is_some_and(|content| content.contains("Current task plan"))
        }));
    }

    #[test]
    fn context_messages_include_code_task_runtime_state() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");
        let run_id = RunId::from("run-1");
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
            Some(&run_id),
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

    #[test]
    fn context_messages_skip_code_task_runtime_state_without_run_context() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");
        let state = crate::CodeRunState::new("run-1", "fix src/main.rs");
        session.runtime_state = json!({
            "run_id": "run-1",
            "code_run": state,
        });

        let outcome = build_context_messages(
            &dir.path().display().to_string(),
            &session,
            &ContextAssemblerOptions::default(),
            None,
        );

        assert!(outcome.messages.iter().all(|message| {
            !message
                .content
                .as_deref()
                .is_some_and(|content| content.contains("Current code-task runtime state"))
        }));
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
        let event_types = non_activity_event_types(&events);
        assert!(event_types.contains(&RuntimeEventType::Error));
        assert_eq!(event_types.last(), Some(&RuntimeEventType::TaskRunFailed));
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
            EngineActionDefinition {
                name: "write_file".to_owned(),
                description: "Write".to_owned(),
                input_schema: json!({}),
                permission_level: opend_protocol::PermissionLevel::Write,
            },
            EngineActionDefinition {
                name: "run_command".to_owned(),
                description: "Run".to_owned(),
                input_schema: json!({}),
                permission_level: opend_protocol::PermissionLevel::Execute,
            },
        ];

        let write = classify_tool_call(
            &EngineCall {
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
            &EngineCall {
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
        let tools = vec![EngineActionDefinition {
            name: "run_command".to_owned(),
            description: "Run".to_owned(),
            input_schema: json!({}),
            permission_level: opend_protocol::PermissionLevel::Execute,
        }];
        let call = EngineCall {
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
        let tools = vec![EngineActionDefinition {
            name: "write_file".to_owned(),
            description: "Write".to_owned(),
            input_schema: json!({}),
            permission_level: opend_protocol::PermissionLevel::Write,
        }];

        let secret = classify_tool_call(
            &EngineCall {
                id: ToolCallId::from("call-secret"),
                name: "write_file".to_owned(),
                arguments: json!({"path": ".env", "content": "secret"}),
            },
            &tools,
        );
        assert_eq!(secret.risk, opend_protocol::PermissionRisk::Dangerous);
        assert!(secret.reason.unwrap().contains("sensitive"));

        let escaping = classify_tool_call(
            &EngineCall {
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
        let tools = vec![EngineActionDefinition {
            name: "mcp.filesystem.read_file".to_owned(),
            description: "MCP read".to_owned(),
            input_schema: json!({}),
            permission_level: opend_protocol::PermissionLevel::Execute,
        }];

        let mcp = classify_tool_call(
            &EngineCall {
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
        let tools = vec![EngineActionDefinition {
            name: "web_explore".to_owned(),
            description: "Explore web".to_owned(),
            input_schema: json!({}),
            permission_level: opend_protocol::PermissionLevel::Read,
        }];

        let classification = classify_tool_call(
            &EngineCall {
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
        let tools = vec![EngineActionDefinition {
            name: "plugin.shell.run".to_owned(),
            description: "Plugin shell".to_owned(),
            input_schema: json!({}),
            permission_level: opend_protocol::PermissionLevel::Execute,
        }];

        let classification = classify_tool_call(
            &EngineCall {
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
        let read_call = EngineCall {
            id: ToolCallId::from("call-read"),
            name: "read_file".to_owned(),
            arguments: json!({"path": "src/main.rs"}),
        };
        let write_call = EngineCall {
            id: ToolCallId::from("call-write"),
            name: "write_file".to_owned(),
            arguments: json!({"path": "src/main.rs", "content": ""}),
        };
        let verify_call = EngineCall {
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
                EngineContext {
                    session_id: SessionId::from("session-1"),
                    project_root: ".".to_owned(),
                },
                EngineCall {
                    id: ToolCallId::from("call-1"),
                    name: "read_file".to_owned(),
                    arguments: json!({"path": "README.md"}),
                },
            )
            .await;

        assert!(!result.is_success());
        assert!(result
            .error_message()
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

    fn orchestrate_config() -> RuntimeConfig {
        RuntimeConfig {
            capability_runtime: CapabilityRuntimeConfig {
                enabled: true,
                runtime_mode: crate::CapabilityRuntimeMode::Orchestrate,
                ..CapabilityRuntimeConfig::default()
            },
            ..RuntimeConfig::default()
        }
    }

    fn approve_auto_plan(session_store: &Arc<MockSessionStore>, goal: impl Into<String>) {
        let now = Utc::now();
        let run_id = RunId::from("approved-run");
        let mut guard = session_store.session.lock().unwrap();
        let mut current = guard
            .take()
            .unwrap_or_else(|| session("session-1", ".", "gpt-test"));
        current.plan = Some(TaskPlan {
            id: opend_protocol::PlanId::new(),
            run_id: Some(run_id.clone()),
            mode: RunMode::Auto,
            status: TaskPlanLifecycleStatus::Approved,
            goal: goal.into(),
            summary: None,
            steps: Vec::new(),
            approval_required: false,
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: false,
            replans: Vec::new(),
            approved_at: Some(now),
            approved_by_user: true,
            approvals: Vec::new(),
            revision: 1,
            clarification: None,
            updated_at: now,
        });
        current.active_run_id = Some(run_id);
        *guard = Some(current);
    }

    fn seed_cancelled_document_history(session_store: &Arc<MockSessionStore>) {
        let now = Utc::now();
        let old_run_id = RunId::from("old-run");
        let old_call_id = ToolCallId::from("old-call");
        let mut session = session("session-1", ".", "gpt-test");
        session.messages.push(session_message(Message {
            role: MessageRole::User,
            content: Some("Create an editable Word document about network security".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::Assistant,
            content: Some("I will create the requested document.".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: vec![ToolCallInfo {
                id: old_call_id.clone(),
                call_id: None,
                name: "run_command".to_owned(),
                arguments: r#"{"command":"python -c \"import docx\""}"#.to_owned(),
            }],
            engine_call_id: None,
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::Tool,
            content: Some("python-docx generated the draft document".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: Some(old_call_id),
        }));
        session.plan = Some(TaskPlan {
            id: opend_protocol::PlanId::new(),
            run_id: Some(old_run_id),
            mode: RunMode::Plan,
            status: TaskPlanLifecycleStatus::Cancelled,
            goal: "Create an editable Word document about network security".to_owned(),
            summary: Some("Stopped by the user before completion.".to_owned()),
            steps: vec![TaskPlanStep::new(
                1,
                "Draft the editable Word document".to_owned(),
                TaskPlanStatus::Cancelled,
            )],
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
        });
        session.active_run_id = None;
        *session_store.session.lock().unwrap() = Some(session);
    }

    fn run_request() -> RunAgentRequest {
        RunAgentRequest {
            session_id: SessionId::from("session-1"),
            project_root: ".".to_owned(),
            input: "inspect README".to_owned(),
            attachments: Vec::new(),
            run_id: Some(RunId::from("approved-run")),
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
                engine_call_id: None,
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
            active_run_id: None,
            runs: Vec::new(),
            runtime_state: Value::Null,
        }
    }
}
