//! Runtime boundary traits and the first Rust agent loop.

use crate::requirement_input::{
    RequirementAnalysisInputAssembler, RequirementAnalysisInputAssemblerRequest,
};
use crate::runtime::acceptance::{
    attach_acceptance_verification_diagnostics, verify_engine_result_acceptance,
};
use crate::runtime::code_task::{
    advance_code_step_state_after_tool, code_stage_for_tool_call_with_definition,
    code_step_activity_payload, code_step_followup_message, code_step_restore_context_message,
    code_step_run_diagnostics, code_step_timeout_activity_payload,
    code_step_tool_allowed_with_definition, restored_code_run_state,
    restored_code_task_goal_for_run, stage_contract_violation_result,
};
use crate::runtime::control_model_policy::{
    classify_control_model_result, ControlModelPolicyDecision,
};
use crate::runtime::errors::{
    cancelled_payload, error_payload, error_payload_with_envelope_message,
    model_stream_interrupted_payload_with_envelope_message,
};
#[cfg(test)]
use crate::runtime::event_budget::ToolArgumentDeltaBudget;
use crate::runtime::event_budget::{
    budget_engine_call_arguments, budget_engine_result, insert_diagnostic_value,
    TOOL_ARGUMENT_DELTA_LIMIT,
};
use crate::runtime::events::{
    agent_status_payload, assistant_message_completed_payload, checkpoint_activity_payload,
    checkpoint_created_payload, done_payload, done_payload_with_final_result, elapsed_millis,
    engine_call_delta_payload, engine_call_finished_payload, engine_call_started_payload,
    redacted_event, redacted_message, request_activity_payload, run_started_payload,
    session_message, task_run_created_payload, task_run_status_changed_payload,
    task_run_terminal_payload, terminal_activity, terminal_activity_with_diagnostics,
    text_delta_payload, tool_activity_payload, trim_activity_detail, usage_updated_payload,
    AgentStatusPayloadInput, CheckpointActivityPayloadInput, RunEventSequencer,
    TaskRunCreatedPayloadInput,
};
use crate::runtime::evidence::{
    annotate_activity_with_evidence, attach_evidence_packet_diagnostics,
    engine_result_evidence_packet, EngineResultEvidenceInput,
};
use crate::runtime::finalization::{
    apply_structured_final_disclosures, extend_cold_path_answer, final_response_activity_payload,
    plan_verification_activity_payload, web_research_blocker_answer,
};
use crate::runtime::intake::{
    build_context_messages, resolve_message_attachment_paths, turn_intent_context_for_run,
    SUMMARY_MAX_MESSAGES, SYSTEM_PROMPT,
};
use crate::runtime::intent_gate::{
    runtime_decision_activity_payload, runtime_intent_contract_status_payload,
};
#[cfg(test)]
use crate::runtime::model_loop::looks_like_progress_narration;
use crate::runtime::model_loop::{
    append_model_stream_metrics_diagnostics, model_stream_has_user_visible_progress,
    model_tool_calls_or_repair, model_turn_request, progress_narration_followup_message,
    progress_status_summary, semantic_progress_marker, should_retry_progress_narration,
    tool_call_progress_narration_summary, tool_invalid_input_repair_followup_message,
    tool_result_is_invalid_input, ModelLoopRetryState, ModelStreamEventAction, ModelStreamMetrics,
    ModelStreamRound, ModelToolCallResult, ModelTurnRequestConfig, ModelTurnRequestInput,
    PROGRESS_NARRATION_RETRY_LIMIT, TRANSIENT_MODEL_RETRY_LIMIT,
};
use crate::runtime::orchestration_adapter::{
    apply_orchestration_final_run_application, apply_orchestration_validation_result,
    apply_orchestration_wave_cancellation, apply_orchestration_wave_completion,
    apply_proposal_tool_call, apply_proposals_execution_start,
    apply_proposals_worker_execution_from_state, apply_worker_execution_with_synthesis_decision,
    apply_worker_executions_with_synthesis_text, build_orchestration_plan,
    collect_orchestration_worker_stream, deterministic_orchestration_answer,
    initial_apply_proposal_execution_state, initial_orchestration_state,
    initial_worker_loop_execution_start, mark_orchestration_running,
    orchestration_activity_payload, orchestration_diagnostics,
    orchestration_final_response_activity_status, orchestration_node_execution_start,
    orchestration_plan_uses_multi_worker, orchestration_plan_verification_evidence,
    orchestration_runtime_config, orchestration_runtime_state,
    orchestration_schedule_execution_mode, orchestration_schedule_nodes,
    orchestration_serial_node_execution_start, orchestration_should_complete_task_plan,
    orchestration_tool_cancelled_before_execution_blocker, orchestration_worker_activity_id,
    orchestration_worker_model_turn_start, orchestration_worker_result_activity_status,
    permission_denied_orchestration_tool_blocker,
    record_apply_proposal_tool_execution_state_application,
    record_forbidden_worker_tool_call_state_application,
    record_worker_tool_execution_state_application, start_worker_state_tool_round,
    validate_orchestration_plan, worker_cancelled_execution,
    worker_iteration_budget_exceeded_execution, worker_model_request_error_application,
    worker_stream_round_application, worker_text_completion_round_execution_from_state,
    worker_tool_call_admission, worker_tool_round_blocked_execution_from_state,
    ApplyProposalExecutionStart, ApplyProposalResultApplication, ForbiddenWorkerToolApplication,
    OrchestrationActivityPayloadInput, OrchestrationNodeExecutionStart, OrchestrationPlanInput,
    OrchestrationScheduleExecutionMode, OrchestrationSerialNodeExecutionStart,
    OrchestrationValidationApplication, OrchestrationWaveCompletionApplication, WorkerExecution,
    WorkerExecutionApplication, WorkerLoopExecutionStart, WorkerModelRequestErrorApplication,
    WorkerModelTurnStart, WorkerStreamCompletionApplication, WorkerToolCallAdmission,
    WorkerToolExecutionStateApplication,
};
use crate::runtime::permissions::{
    build_permission_request, permission_activity_payload,
    permission_activity_payload_with_duration, permission_denied_orchestration_tool_message,
    permission_denied_tool_message, permission_resolution_activity_status,
    permission_resolved_payload, PermissionRequestInput,
};
#[cfg(test)]
use crate::runtime::permissions::{classify_tool_call, classify_tool_call_with_patterns};
#[cfg(test)]
use crate::runtime::planning::contains_system_delivery_detail;
use crate::runtime::planning::{
    build_task_plan, clarification_for_plan_step, executable_plan_for_run,
    parse_task_clarification_model_output, parse_task_plan_model_output,
    plan_approval_requested_payload, plan_clarification_requested_payload,
    plan_step_clarification_is_usable, plan_step_clarification_model_request,
    plan_steps_for_lifecycle, task_clarification_from_model_output,
    task_clarification_model_request, task_plan_is_current_for_run,
    task_plan_model_output_matches_request_language, task_plan_model_request, task_plan_payload,
    PlanBuildOptions, PlanModelContext, TaskPlanModelOutput,
};
use crate::runtime::run_gate::{
    attach_dynamic_factory_contract_confirmation, dynamic_factory_execution_allowed,
    plan_execution_exposed_tools_for_contract,
};
use crate::runtime::synthesis::{
    final_result_diagnostics, synthesize_final_result, ResultSynthesisInput,
};
use crate::runtime::tool_dispatch::{
    attach_tool_trace_metrics, code_step_checkpoint_reason_after_tool, engine_result_for_model,
    hook_command_call, hook_result_summary_entry, hook_run_activity_payload, hook_run_summary,
    hooks_for_phase, invalid_tool_call_dispatch, merge_hook_metadata,
    permission_level_for_tool_call, pre_response_hook_block_message, pre_tool_hook_block_result,
    requires_plan_step_checkpoint_before_tool, response_hook_call, tool_circuit_breaker_decision,
    tool_result_message_for_model, validate_tool_call_for_dispatch, HookPhase, HookRunSummary,
    ResponseHookRequest, ToolCallHistory, ToolCallValidation, ToolCallValidationInput,
    ToolExecutionRequest, ToolHookRequest,
};
use crate::runtime::web_research::{select_web_evidence_tool, web_evidence_arguments_for_schema};
use crate::{
    compile_task, completion_decision_for_contract, evidence_record, final_guard_decision,
    final_guard_outcome_name, graph_error_code_name, guard_final_answer,
    is_dynamic_tool_management_tool, missing_evidence_error_message, node_result,
    research_capability_gap, should_include_turn_context, should_use_intent_compiler,
    task_needs_web_research, tool_draft_spec, tool_evidence_followup_message,
    validate_execution_graph, BlockerRecord, CapabilityMap, CapabilityResearchInput,
    CapabilityResearchResult, CapabilityRuntimeConfig, CompletionDecision, CompletionEvidence,
    DecisionEngine, DecisionInput, DraftRecord, DynamicToolPolicyInput, EvidenceKind,
    EvidenceValidity, ExecutionGraphPlanInput, ExecutionGraphRuntimeConfig, ExecutionGraphState,
    ExecutionGraphStatus, FinalGuardOutcome, GraphErrorCode, GraphNodeKind, GraphValidationInput,
    GraphValidationResult, IntentCompilationOutcome, IntentCompilerInput, NodeResultStatus,
    PrimaryGoal,
};
use async_trait::async_trait;
#[cfg(test)]
use chrono::Utc;
use futures_util::{future::join_all, StreamExt};
use opend_context::ContextAssemblerOptions;
#[cfg(test)]
use opend_model::ToolChoice;
use opend_model::{
    ModelCallContext, ModelCallPurpose, ModelCompletion, ModelError, ModelEvent, ModelGateway,
    ModelRequest, ModelResult,
};
use opend_orchestration_engine::{
    OrchestrationBlocker, OrchestrationPlan, OrchestrationState, TaskNode, WorkerSpec,
};
use opend_protocol::{
    Action, AgentStatusPhase, AgentStatusSource, ArtifactRef, CreateSession,
    EngineActionDefinition, EngineCall, EngineContext, EngineResult, ErrorCode, EventPayload,
    Message, MessageAttachment, MessageRole, PermissionContext, PermissionDecision,
    PermissionDecisionRecord, PermissionLevel, PermissionMode, PermissionRequest,
    PermissionRuleScope, RemoteEndpoint, RemoteEventTransportKind, RunActivityPayload,
    RunActivityStatus, RunActivityVisibility, RunDiagnostics, RunId, RunMode, RuntimeEvent,
    Session, SessionId, SessionMessage, SessionQuery, SessionSummary, TaskPlan,
    TaskPlanClarification, TaskPlanLifecycleStatus, TaskPlanPayload, TaskPlanStatus, TaskPlanStep,
    TaskPlanStepKind, TaskRunSource, TaskRunStatus, ToolCallId, ToolProviderKind,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

const MODEL_UPSTREAM_UNAVAILABLE_DETAIL: &str = "\u{6A21}\u{578B}\u{4E2D}\u{8F6C}\u{4E0A}\u{6E38}\u{6682}\u{65F6}\u{4E0D}\u{53EF}\u{7528}\u{FF0C}\u{5DF2}\u{91CD}\u{8BD5}\u{591A}\u{6B21}\u{FF0C}\u{53EF}\u{7EE7}\u{7EED}\u{6216}\u{5207}\u{6362}\u{6A21}\u{578B}\u{670D}\u{52A1}";

fn user_visible_interruption_detail(message: &str, recoverable: bool) -> &str {
    if recoverable && is_model_upstream_unavailable(message) {
        MODEL_UPSTREAM_UNAVAILABLE_DETAIL
    } else {
        message
    }
}

fn is_model_upstream_unavailable(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    (lower.contains("model provider returned status 502")
        || lower.contains("502 bad gateway")
        || lower.contains("bad_gateway"))
        && (lower.contains("upstream") || lower.contains("relay_error"))
}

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

// Tool failure detection configuration
const SEMANTIC_NO_PROGRESS_THRESHOLD: usize = 4;
const EVENT_INLINE_STRING_LIMIT: usize = 64 * 1024;
const EVENT_PREVIEW_LIMIT: usize = 8 * 1024;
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
    web_research_tool_message: Option<Message>,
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
    plan: &'a OrchestrationPlan,
    label: &'a str,
    trigger: &'a str,
    description: &'a str,
    state: &'a OrchestrationState,
    tools: &'a [EngineActionDefinition],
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

struct RuntimeCheckpointRequest<'a> {
    run_id: &'a RunId,
    session_id: &'a SessionId,
    sequence: &'a mut u64,
    label: &'a str,
    trigger: &'a str,
    description: &'a str,
    state: Option<&'a crate::CodeRunState>,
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
    session: &'a Session,
    project_root: &'a str,
    user_request: &'a str,
    attachments: &'a [MessageAttachment],
    conversation_context: Option<&'a str>,
    run_mode: RunMode,
    permission_mode: PermissionMode,
    baseline: &'a crate::TaskCompilation,
    tools: &'a [EngineActionDefinition],
    sequence: &'a mut u64,
    cancellation: CancellationToken,
}

fn run_mode_name(mode: RunMode) -> &'static str {
    match mode {
        RunMode::Plan => "plan",
        RunMode::Auto => "auto",
    }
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

enum ControlModelResult<T> {
    Value(T),
    RunFinished(Box<RunOutcome>),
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
        Box::pin(self.run_agent_with_options(
            request,
            cancellation,
            RunAgentOptions {
                append_user_message: true,
                include_current_plan_context: false,
            },
        ))
        .await
    }

    pub async fn resume_approved_plan(
        &self,
        request: RunAgentRequest,
        cancellation: CancellationToken,
    ) -> CoreResult<RunOutcome> {
        Box::pin(self.run_agent_with_options(
            request,
            cancellation,
            RunAgentOptions {
                append_user_message: false,
                include_current_plan_context: true,
            },
        ))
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
        let explicit_plan_goal = explicit_execution_plan
            .as_ref()
            .map(|plan| plan.goal.as_str());
        let current_plan_goal = options
            .include_current_plan_context
            .then(|| {
                session
                    .plan
                    .as_ref()
                    .filter(|plan| task_plan_is_current_for_run(plan, &run_id))
                    .map(|plan| plan.goal.as_str())
            })
            .flatten();
        let initial_task_request = restored_code_task_goal
            .or(explicit_plan_goal)
            .or(current_plan_goal)
            .unwrap_or(&request.input);
        let baseline_task_compilation = compile_task(initial_task_request);
        let available_tools = self.tools.list_tools();
        let intent_user_request = if restored_code_task_goal.is_some()
            || explicit_plan_goal.is_some()
            || current_plan_goal.is_some()
        {
            initial_task_request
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
                run_mode: Some(run_mode_name(self.config.run_mode)),
                baseline: &baseline_task_compilation,
                tools: &available_tools,
                dynamic_policy: &self.config.dynamic_tool_policy,
                requirement_input_packet: None,
            })
        });
        let intent_outcome = self
            .compile_runtime_intent(RuntimeIntentCompileInput {
                run_id: &run_id,
                session_id: &request.session_id,
                session: &session,
                project_root: &request.project_root,
                user_request: intent_user_request,
                attachments: &request.attachments,
                conversation_context: turn_context.as_deref(),
                run_mode: self.config.run_mode,
                permission_mode: self.config.permission_mode,
                baseline: &baseline_task_compilation,
                tools: &available_tools,
                sequence: &mut sequence,
                cancellation: cancellation.clone(),
            })
            .await?;
        let intent_outcome = match intent_outcome {
            ControlModelResult::Value(outcome) => outcome,
            ControlModelResult::RunFinished(outcome) => return Ok(*outcome),
        };
        let continued_task_goal = crate::runtime::intake::continuation_task_goal_for_run(
            &session,
            &run_id,
            intent_outcome
                .requirement_analysis
                .as_ref()
                .is_some_and(|analysis| analysis.depends_on_prior_context),
        );
        let task_request = continued_task_goal
            .as_deref()
            .unwrap_or(initial_task_request);
        let run_control_user_request = current_plan_goal
            .filter(|goal| {
                let input = request.input.trim();
                !input.is_empty() && input != goal.trim()
            })
            .map(|_| request.input.as_str())
            .unwrap_or(task_request);
        let task_compilation = intent_outcome.task.clone();
        let engine_descriptors = self.tools.engine_descriptors();
        let registered_tools = self.tools.registered_tools();
        let mut completion_evidence = CompletionEvidence::default();
        let mut evidence_packet_ids = Vec::<String>::new();
        let mut verification_results = Vec::new();
        let runtime_decision = Box::new(DecisionEngine::new().decide_runtime(DecisionInput {
            user_request: task_request,
            task: &task_compilation,
            tools: &available_tools,
            engine_descriptors: &engine_descriptors,
            registered_tools: &registered_tools,
            dynamic_policy: &self.config.dynamic_tool_policy,
            project_root: Some(std::path::Path::new(&request.project_root)),
            requirement_analysis: intent_outcome.requirement_analysis.as_ref(),
            requirement_analysis_failed: intent_outcome.requirement_analysis_failed,
            intent: intent_outcome.intent.as_ref(),
            evidence: &completion_evidence,
        }));
        let capability_map = runtime_decision.capability_map.clone();
        let tool_exposure = runtime_decision.tool_exposure.clone();
        let exposed_tools = if explicit_execution_plan.is_some()
            && task_compilation.primary_goal == PrimaryGoal::Extend
        {
            tool_exposure.tools
        } else if explicit_execution_plan.is_some() || restored_code_task_goal.is_some() {
            plan_execution_exposed_tools_for_contract(
                &available_tools,
                &runtime_decision.intent_contract,
            )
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
                EventPayload::RunStarted(run_started_payload(
                    Some(request.input.clone()),
                    request.attachments.clone(),
                )),
            )
            .await?;
        self.emit(
            &run_id,
            &request.session_id,
            &mut sequence,
            EventPayload::TaskRunCreated(task_run_created_payload(TaskRunCreatedPayloadInput {
                run_id: run_id.clone(),
                session_id: request.session_id.clone(),
                mode: self.config.run_mode,
                status: TaskRunStatus::Classifying,
                source: TaskRunSource::Runtime,
                active_plan_id: current_run_plan.map(|plan| plan.id.clone()),
                approvals: current_run_plan
                    .map(|plan| plan.approvals.clone())
                    .unwrap_or_default(),
            })),
        )
        .await?;
        self.emit_run_activity(
            &run_id,
            &request.session_id,
            &mut sequence,
            request_activity_payload(&run_id, vec![run_started_event.id.clone()]),
        )
        .await?;
        self.emit(
            &run_id,
            &request.session_id,
            &mut sequence,
            runtime_intent_contract_status_payload(
                &run_id,
                &request.session_id,
                &task_compilation,
                &runtime_decision,
            ),
        )
        .await?;
        let compiled_intent = intent_outcome.intent.clone();
        let decision_activity = runtime_decision_activity_payload(
            &run_id,
            &task_compilation,
            &runtime_decision,
            &intent_outcome,
        );
        drop(intent_outcome);
        self.emit_run_activity(
            &run_id,
            &request.session_id,
            &mut sequence,
            decision_activity,
        )
        .await?;
        if let Some(outcome) = self
            .block_failed_requirement_analysis(
                &run_id,
                &request.session_id,
                &mut sequence,
                &runtime_decision,
            )
            .await?
        {
            return Ok(outcome);
        }
        if let Some(outcome) = self
            .apply_run_control(RunControlInput {
                run_id: &run_id,
                session_id: &request.session_id,
                user_request: run_control_user_request,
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

        let orchestration_config = orchestration_runtime_config(&self.config.capability_runtime);
        if orchestration_config.enabled_for_multi_worker() {
            let orchestration_plan = build_orchestration_plan(OrchestrationPlanInput {
                user_request: task_request,
                task: &task_compilation,
                runtime_decision: &runtime_decision,
                tools: &available_tools,
                engine_descriptors: &engine_descriptors,
                registered_tools: &registered_tools,
                dynamic_policy: &self.config.dynamic_tool_policy,
                runtime_config: orchestration_config,
            });
            if orchestration_plan_uses_multi_worker(&orchestration_plan) {
                return Box::pin(self.run_orchestration_graph(OrchestrationRunInput {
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
                }))
                .await;
            }
        }

        let graph_trigger = runtime_decision.execution_graph;
        let needs_web_research = compiled_intent
            .as_ref()
            .is_some_and(|intent| intent.needs_web_research)
            || task_needs_web_research(&task_compilation);
        let intent_requires_draft_or_gap = compiled_intent.as_ref().is_some_and(|intent| {
            intent.needs_tool_draft || intent.needs_skill_draft || intent.capability_gap
        });
        if graph_trigger.should_enter
            && (task_compilation.primary_goal == PrimaryGoal::Extend
                || intent_requires_draft_or_gap
                || needs_web_research)
            && !capability_map.dynamic_tool_policy.eligible_for_current_task
        {
            let finish_reason = if needs_web_research && !intent_requires_draft_or_gap {
                "web_research"
            } else {
                "capability_gap"
            };
            let graph_output = self
                .run_execution_graph_mvp(ExecutionGraphRunInput {
                    run_id: &run_id,
                    session_id: &request.session_id,
                    project_root: &request.project_root,
                    user_request: task_request,
                    task: &task_compilation,
                    tools: &available_tools,
                    capability_map: &capability_map,
                    intent: compiled_intent.as_ref(),
                    sequence: &mut sequence,
                    cancellation: cancellation.clone(),
                })
                .await?;
            if finish_reason == "web_research" {
                if let Some(result) = graph_output.web_research_result.as_ref() {
                    let web_research_call = EngineCall {
                        id: opend_protocol::ToolCallId::from("call-web-research-cold-path"),
                        name: result
                            .data
                            .get("tool")
                            .and_then(Value::as_str)
                            .unwrap_or("web_research")
                            .to_owned(),
                        arguments: json!({ "task": task_request }),
                    };
                    let evidence_packet =
                        engine_result_evidence_packet(EngineResultEvidenceInput {
                            run_id: &run_id,
                            plan_id: None,
                            step_id: None,
                            engine_id: None,
                            call: &web_research_call,
                            result,
                            event_id: None,
                        });
                    let verification =
                        verify_engine_result_acceptance(&evidence_packet, &PermissionLevel::Read);
                    completion_evidence.record_verification(&verification);
                    completion_evidence.record_tool_result(
                        &web_research_call,
                        &available_tools,
                        result,
                    );
                    evidence_packet_ids.push(evidence_packet.id.clone());
                    verification_results.push(verification);
                    if result.is_failure() {
                        let content = web_research_blocker_answer(task_request, result);
                        let final_message = Message {
                            role: MessageRole::Assistant,
                            content: Some(content.clone()),
                            reasoning_content: None,
                            attachments: Vec::new(),
                            tool_calls: Vec::new(),
                            engine_call_id: None,
                        };
                        self.emit_buffered_text_delta(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            &content,
                        )
                        .await?;
                        self.run_pre_response_hooks(ResponseHookRequest {
                            run_id: &run_id,
                            session_id: &request.session_id,
                            project_root: &request.project_root,
                            sequence: &mut sequence,
                            message: &final_message,
                            finish_reason: Some(finish_reason),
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
                            finish_reason: Some(finish_reason.to_owned()),
                            usage: None,
                        };
                        self.emit_completion(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            &completion,
                        )
                        .await?;
                        {
                            let mut hook_request = ResponseHookRequest {
                                run_id: &run_id,
                                session_id: &request.session_id,
                                project_root: &request.project_root,
                                sequence: &mut sequence,
                                message: &final_message,
                                finish_reason: Some(finish_reason),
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
                                EventPayload::Done(done_payload(
                                    Some(final_message.clone()),
                                    None,
                                    Some(finish_reason.to_owned()),
                                )),
                            )
                            .await?;
                        self.emit_run_activity(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            final_response_activity_payload(
                                &run_id,
                                RunActivityStatus::Blocked,
                                "Web research unavailable",
                                Some("web_research_provider_blocker".to_owned()),
                                vec![done_event.id.clone()],
                                None,
                            ),
                        )
                        .await?;
                        self.complete_task_plan_if_running(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            crate::runtime::run_controller::PlanVerificationEvidence {
                                has_tool_evidence: completion_evidence.successful_tool_calls > 0,
                                has_mutation_evidence: false,
                                completed_tool_calls: completion_evidence.completed_tool_calls,
                                satisfied_criteria: completion_evidence.satisfied_criteria.clone(),
                                intent_contract: Some(runtime_decision.intent_contract.clone()),
                                is_explicit_blocker: true,
                                final_response: Some(content.clone()),
                                notes: vec!["web_research_provider_blocker".to_owned()],
                            },
                        )
                        .await?;
                        return Ok(RunOutcome {
                            run_id,
                            session_id: request.session_id,
                            message: Some(final_message),
                            finish_reason: Some(finish_reason.to_owned()),
                            cancelled: false,
                            interrupted: false,
                        });
                    }
                }
                if let Some(tool_message) = graph_output.web_research_tool_message {
                    messages.push(tool_message);
                } else {
                    let content = extend_cold_path_answer(
                        &task_compilation,
                        graph_output.research.as_ref(),
                        compiled_intent.as_ref(),
                        graph_output.web_research_result.as_ref(),
                        Some(&graph_output.state),
                        Some(&graph_output.validation),
                    );
                    messages.push(Message {
                        role: MessageRole::System,
                        content: Some(content),
                        reasoning_content: None,
                        attachments: Vec::new(),
                        tool_calls: Vec::new(),
                        engine_call_id: None,
                    });
                }
            } else {
                let content = extend_cold_path_answer(
                    &task_compilation,
                    graph_output.research.as_ref(),
                    compiled_intent.as_ref(),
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
                self.emit_buffered_text_delta(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    &content,
                )
                .await?;
                self.run_pre_response_hooks(ResponseHookRequest {
                    run_id: &run_id,
                    session_id: &request.session_id,
                    project_root: &request.project_root,
                    sequence: &mut sequence,
                    message: &final_message,
                    finish_reason: Some(finish_reason),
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
                    finish_reason: Some(finish_reason.to_owned()),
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
                        finish_reason: Some(finish_reason),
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
                        EventPayload::Done(done_payload(
                            Some(final_message.clone()),
                            None,
                            Some(finish_reason.to_owned()),
                        )),
                    )
                    .await?;
                self.emit_run_activity(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    final_response_activity_payload(
                        &run_id,
                        RunActivityStatus::Blocked,
                        "Capability gap reported",
                        Some(
                            if finish_reason == "web_research" {
                                "web_research_evidence_path"
                            } else {
                                "research_and_draft_cold_path"
                            }
                            .to_owned(),
                        ),
                        vec![done_event.id.clone()],
                        None,
                    ),
                )
                .await?;
                self.complete_task_plan_if_running(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    crate::runtime::run_controller::PlanVerificationEvidence {
                        has_tool_evidence: completion_evidence.successful_tool_calls > 0,
                        has_mutation_evidence: false,
                        completed_tool_calls: completion_evidence.completed_tool_calls,
                        satisfied_criteria: completion_evidence.satisfied_criteria.clone(),
                        intent_contract: Some(runtime_decision.intent_contract.clone()),
                        is_explicit_blocker: true,
                        final_response: Some(content.clone()),
                        notes: vec!["capability_gap_path_reported".to_owned()],
                    },
                )
                .await?;
                return Ok(RunOutcome {
                    run_id,
                    session_id: request.session_id,
                    message: Some(final_message),
                    finish_reason: Some(finish_reason.to_owned()),
                    cancelled: false,
                    interrupted: false,
                });
            }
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
        let mut model_loop_retries = ModelLoopRetryState::default();
        // Counts only productive rounds - those that executed at least one tool call.
        // Narration retries and invalid-tool-only rounds are overhead; they do not
        // consume this budget so that the configured limit reflects real agent progress.
        let mut tool_rounds = 0usize;
        let mut semantic_no_progress_rounds = 0usize;
        let mut model_stream_metrics = ModelStreamMetrics::default();
        let mut transient_model_retries = 0usize;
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
                        EventPayload::Cancelled(cancelled_payload(
                            "cancelled before model request",
                        )),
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
            let prepared_model_turn = model_turn_request(
                &model_loop_retries,
                ModelTurnRequestInput {
                    messages: &messages,
                    exposed_tools: &exposed_tools,
                    plan_step_context: plan_step_context.as_ref(),
                    config: ModelTurnRequestConfig {
                        temperature: self.config.temperature,
                        max_tokens: self.config.max_tokens,
                    },
                    tool_evidence_retries,
                    code_step_evidence_retries,
                },
            );
            let round_exposed_tools = prepared_model_turn.exposed_tools;
            let model_request = prepared_model_turn.request;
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
                    if self
                        .retry_transient_model_turn(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            &mut transient_model_retries,
                            &error,
                        )
                        .await?
                    {
                        continue 'run;
                    }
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

            let mut model_stream_round = ModelStreamRound::for_plan_step(
                plan_step_context.as_ref(),
                self.config.event_budget.argument_delta_threshold_bytes,
            );
            while let Some(event) = stream.next().await {
                match event {
                    Ok(event) => {
                        let Some(action) = model_stream_round.record_event(event) else {
                            continue;
                        };
                        match action {
                            ModelStreamEventAction::TextDelta(text_delta) => {
                                self.emit(
                                    &run_id,
                                    &request.session_id,
                                    &mut sequence,
                                    EventPayload::TextDelta(text_delta_payload(text_delta.text)),
                                )
                                .await?;
                                if let Some(summary) = text_delta.status_summary {
                                    self.emit(
                                        &run_id,
                                        &request.session_id,
                                        &mut sequence,
                                        EventPayload::AgentStatus(agent_status_payload(
                                            AgentStatusPayloadInput {
                                                phase: AgentStatusPhase::Preparing,
                                                summary,
                                                recoverable: false,
                                                source: AgentStatusSource::Runtime,
                                                stage: Some("model_streaming".to_owned()),
                                                run_id: Some(&run_id),
                                                session_id: Some(&request.session_id),
                                                elapsed_ms: None,
                                                details: None,
                                            },
                                        )),
                                    )
                                    .await?;
                                }
                            }
                            ModelStreamEventAction::Usage(usage) => {
                                self.emit(
                                    &run_id,
                                    &request.session_id,
                                    &mut sequence,
                                    EventPayload::UsageUpdated(usage_updated_payload(usage)),
                                )
                                .await?;
                            }
                            ModelStreamEventAction::Done => {
                                break;
                            }
                            ModelStreamEventAction::ToolCallDelta(delta) => {
                                self.emit(
                                    &run_id,
                                    &request.session_id,
                                    &mut sequence,
                                    EventPayload::EngineCallDelta(engine_call_delta_payload(
                                        delta.index,
                                        delta.id,
                                        delta.name_delta,
                                        delta.arguments_delta,
                                    )),
                                )
                                .await?;
                            }
                            ModelStreamEventAction::ToolCallStarted(engine_call) => {
                                self.emit(
                                    &run_id,
                                    &request.session_id,
                                    &mut sequence,
                                    EventPayload::EngineCallStarted(engine_call_started_payload(
                                        engine_call,
                                    )),
                                )
                                .await?;
                            }
                        }
                    }
                    Err(ModelError::Cancelled) => {
                        return self
                            .cancelled(&run_id, &request.session_id, &mut sequence)
                            .await;
                    }
                    Err(error) => {
                        if !model_stream_has_user_visible_progress(&model_stream_round)
                            && self
                                .retry_transient_model_turn(
                                    &run_id,
                                    &request.session_id,
                                    &mut sequence,
                                    &mut transient_model_retries,
                                    &error,
                                )
                                .await?
                        {
                            continue 'run;
                        }
                        self.emit_recoverable_status_for_model_error(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            &error,
                        )
                        .await?;
                        if let Some(state) = code_step_state.as_mut() {
                            state.last_model_partial =
                                if model_stream_round.text().trim().is_empty() {
                                    state.last_model_partial.clone()
                                } else {
                                    Some(model_stream_round.text().to_owned())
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

            model_stream_metrics.record_round(model_stream_round.metrics());
            let Some(completion) = model_stream_round.take_completion() else {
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

            let usage = model_stream_round.usage_for_completion(&completion);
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
            let tool_calls = match model_tool_calls_or_repair(
                &mut model_loop_retries,
                &completion,
                self.config.max_tokens,
            ) {
                ModelToolCallResult::ToolCalls(tool_calls) => tool_calls,
                ModelToolCallResult::RetryTruncatedArguments { detail, followup } => {
                    self.emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::AgentStatus(agent_status_payload(AgentStatusPayloadInput {
                            phase: AgentStatusPhase::RecoverableInterrupted,
                            summary: "Model tool arguments were truncated; retrying with chunked file writes."
                                .to_owned(),
                            recoverable: true,
                            source: AgentStatusSource::Runtime,
                            stage: Some("tool_argument_repair".to_owned()),
                            run_id: Some(&run_id),
                            session_id: Some(&request.session_id),
                            elapsed_ms: None,
                            details: Some(trim_activity_detail(&detail)),
                        })),
                    )
                    .await?;
                    messages.push(followup);
                    continue 'run;
                }
                ModelToolCallResult::InvalidArguments { detail } => {
                    let message = CoreError::Model(detail.clone()).to_string();
                    let error_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::Error(error_payload(ErrorCode::Model, message.clone())),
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
                // Narration-retry applies before evidence finalization so
                // progress text still surfaces as a recoverable status instead
                // of being treated as a failed text-only completion.
                if tool_rounds == 0 && should_retry_progress_narration(&completion) {
                    self.emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::AgentStatus(agent_status_payload(AgentStatusPayloadInput {
                            phase: AgentStatusPhase::ProgressNarration,
                            summary: progress_status_summary(
                                completion
                                    .message
                                    .content
                                    .as_deref()
                                    .unwrap_or(model_stream_round.text()),
                            ),
                            recoverable: true,
                            source: AgentStatusSource::Runtime,
                            stage: Some("progress_narration".to_owned()),
                            run_id: Some(&run_id),
                            session_id: Some(&request.session_id),
                            elapsed_ms: None,
                            details: None,
                        })),
                    )
                    .await?;
                    if model_loop_retries.begin_progress_narration_retry() {
                        messages.push(progress_narration_followup_message());
                        continue 'run;
                    }

                    let message = format!(
                        "model returned progress narration without a tool call after {PROGRESS_NARRATION_RETRY_LIMIT} retries"
                    );
                    let error_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::Error(error_payload(ErrorCode::Runtime, message.clone())),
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
                let completion_decision = completion_decision_for_contract(
                    &runtime_decision.intent_contract,
                    &completion_evidence,
                    final_message.content.as_deref(),
                );
                match completion_decision {
                    CompletionDecision::Complete | CompletionDecision::ExplicitBlocker => {}
                    CompletionDecision::NeedsToolEvidence if tool_evidence_retries == 0 => {
                        tool_evidence_retries += 1;
                        messages.push(Message {
                            role: MessageRole::System,
                            content: Some(tool_evidence_followup_message(&task_compilation)),
                            reasoning_content: None,
                            attachments: Vec::new(),
                            tool_calls: Vec::new(),
                            engine_call_id: None,
                        });
                        continue 'run;
                    }
                    CompletionDecision::NeedsToolEvidence => {
                        if plan_step_context.is_some() {
                            self.complete_task_plan_if_running(
                                &run_id,
                                &request.session_id,
                                &mut sequence,
                                crate::runtime::run_controller::PlanVerificationEvidence {
                                    has_tool_evidence: completion_evidence.successful_tool_calls
                                        > 0,
                                    has_mutation_evidence: completion_evidence
                                        .has_modify_evidence(),
                                    completed_tool_calls: completion_evidence.completed_tool_calls,
                                    satisfied_criteria: completion_evidence
                                        .satisfied_criteria
                                        .clone(),
                                    intent_contract: Some(runtime_decision.intent_contract.clone()),
                                    is_explicit_blocker: false,
                                    final_response: final_message.content.clone(),
                                    notes: vec!["missing_final_evidence".to_owned()],
                                },
                            )
                            .await?;
                            return Ok(RunOutcome {
                                run_id,
                                session_id: request.session_id,
                                message: None,
                                finish_reason: Some("missing_evidence".to_owned()),
                                cancelled: false,
                                interrupted: false,
                            });
                        }
                        let message = missing_evidence_error_message(&task_compilation);
                        let error_event = self
                            .emit(
                                &run_id,
                                &request.session_id,
                                &mut sequence,
                                EventPayload::Error(error_payload(
                                    ErrorCode::Runtime,
                                    message.clone(),
                                )),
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
                                    EventPayload::Error(error_payload(
                                        ErrorCode::Runtime,
                                        message.clone(),
                                    )),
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
                if let Some(outcome) = self
                    .block_plan_clarification_response_if_needed(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        plan_step_context.as_ref(),
                        &final_message,
                        model_stream_round.text(),
                    )
                    .await?
                {
                    return Ok(outcome);
                }
                final_message.content = apply_structured_final_disclosures(
                    final_message.content.clone(),
                    &mut verification_results,
                );
                if model_stream_round.text().is_empty() {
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
                let final_status =
                    if matches!(completion_decision, CompletionDecision::ExplicitBlocker) {
                        "blocked"
                    } else {
                        "completed"
                    };
                let final_result = synthesize_final_result(ResultSynthesisInput {
                    run_id: &run_id,
                    plan_id: plan_step_context.as_ref().map(|context| &context.plan_id),
                    task: Some(&task_compilation),
                    status: final_status,
                    final_answer: final_message.content.as_deref(),
                    evidence_packet_ids: &evidence_packet_ids,
                    verifications: &verification_results,
                    finish_reason: completion.finish_reason.as_deref(),
                });
                let done_event = self
                    .emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::Done(done_payload_with_final_result(
                            Some(final_message.clone()),
                            completion.usage.clone(),
                            completion.finish_reason.clone(),
                            Some(final_result.clone()),
                        )),
                    )
                    .await?;
                let final_verification = final_result.verification.as_ref();
                let final_verification_passed =
                    final_verification.is_some_and(|verification| verification.status == "passed");
                let final_activity_status =
                    if matches!(completion_decision, CompletionDecision::ExplicitBlocker) {
                        RunActivityStatus::Blocked
                    } else if final_verification_passed {
                        RunActivityStatus::Succeeded
                    } else {
                        RunActivityStatus::Failed
                    };
                let has_verified_mutation_evidence =
                    final_verification.is_some_and(|verification| {
                        verification
                            .satisfied_criteria
                            .iter()
                            .any(|id| id == "run_mutation_evidence_traceable")
                    });
                let mut final_diagnostics = final_result_diagnostics(&final_result);
                append_model_stream_metrics_diagnostics(
                    &mut final_diagnostics,
                    &model_stream_metrics,
                );
                self.emit_run_activity(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    final_response_activity_payload(
                        &run_id,
                        final_activity_status,
                        "Final response ready",
                        completion.finish_reason.clone(),
                        vec![done_event.id.clone()],
                        Some(final_diagnostics),
                    ),
                )
                .await?;
                self.complete_task_plan_if_running(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    crate::runtime::run_controller::PlanVerificationEvidence {
                        has_tool_evidence: completion_evidence.successful_tool_calls > 0,
                        has_mutation_evidence: has_verified_mutation_evidence,
                        completed_tool_calls: completion_evidence.completed_tool_calls,
                        satisfied_criteria: final_verification
                            .map(|verification| verification.satisfied_criteria.clone())
                            .unwrap_or_default(),
                        intent_contract: Some(runtime_decision.intent_contract.clone()),
                        is_explicit_blocker: matches!(
                            completion_decision,
                            CompletionDecision::ExplicitBlocker
                        ),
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
            model_loop_retries.reset_progress_narration_retries();
            tool_evidence_retries = 0;
            code_step_evidence_retries = 0;
            if let Some(summary) = tool_call_progress_narration_summary(&completion) {
                self.emit(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    EventPayload::AgentStatus(agent_status_payload(AgentStatusPayloadInput {
                        phase: AgentStatusPhase::ProgressNarration,
                        summary,
                        recoverable: true,
                        source: AgentStatusSource::Runtime,
                        stage: Some("progress_narration".to_owned()),
                        run_id: Some(&run_id),
                        session_id: Some(&request.session_id),
                        elapsed_ms: None,
                        details: None,
                    })),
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
            let mut validated_calls: Vec<EngineCall> = Vec::new();

            for call in tool_calls {
                let dynamic_tool_definition = available_tools
                    .iter()
                    .find(|tool| tool.name == call.name)
                    .or_else(|| exposed_tools.iter().find(|tool| tool.name == call.name))
                    .or_else(|| {
                        round_exposed_tools
                            .iter()
                            .find(|tool| tool.name == call.name)
                    });
                let dynamic_factory_disallowed = dynamic_tool_definition.is_some_and(|tool| {
                    is_dynamic_tool_management_tool(tool)
                        && !dynamic_factory_execution_allowed(
                            tool,
                            &task_compilation,
                            &self.config.dynamic_tool_policy,
                        )
                });

                match validate_tool_call_for_dispatch(ToolCallValidationInput {
                    call: &call,
                    round_exposed_tools: &round_exposed_tools,
                    all_exposed_tools: &available_tools,
                    has_plan_step_context: plan_step_context.is_some(),
                    dynamic_factory_disallowed,
                }) {
                    ToolCallValidation::Valid => validated_calls.push(call),
                    ToolCallValidation::Invalid(failure) => {
                        let dispatch = invalid_tool_call_dispatch(&call, failure);
                        let start_event = self
                            .emit(
                                &run_id,
                                &request.session_id,
                                &mut sequence,
                                EventPayload::EngineCallStarted(engine_call_started_payload(
                                    call.clone(),
                                )),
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
                        let result_event = self
                            .emit(
                                &run_id,
                                &request.session_id,
                                &mut sequence,
                                EventPayload::EngineCallFinished(engine_call_finished_payload(
                                    call.id.clone(),
                                    dispatch.result.clone(),
                                )),
                            )
                            .await?;
                        self.emit_run_activity(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            tool_activity_payload(
                                &call,
                                RunActivityStatus::Failed,
                                Some(&dispatch.result),
                                vec![result_event.id.clone()],
                            ),
                        )
                        .await?;
                        tool_call_history.record(
                            call.name.clone(),
                            call.arguments.clone(),
                            false,
                            dispatch.history_permission_level,
                        );
                        completion_evidence.record_tool_result(
                            &call,
                            &round_exposed_tools,
                            &dispatch.result,
                        );
                        let tool_message = dispatch.tool_message;
                        messages.push(tool_message.clone());
                        self.sessions
                            .append_message(
                                request.session_id.clone(),
                                session_message(redacted_message(tool_message)),
                            )
                            .await?;
                        if let Some(message) = dispatch.plan_step_failure_message {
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
                }
            }

            // If ALL tool calls were invalid, continue to next iteration
            // (the model will see the error results and hopefully correct itself).
            // This is also overhead - not counted against the productive budget.
            if validated_calls.is_empty() {
                continue 'run;
            }

            // --- Execution Pipeline ---
            for call in validated_calls {
                let tool_definition = round_exposed_tools
                    .iter()
                    .find(|tool| tool.name == call.name);
                let call = attach_dynamic_factory_contract_confirmation(
                    &call,
                    tool_definition,
                    &task_compilation,
                    &runtime_decision.intent_contract,
                    &self.config.dynamic_tool_policy,
                );
                let start_event = self
                    .emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::EngineCallStarted(engine_call_started_payload(call.clone())),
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
                let permission_request = build_permission_request(PermissionRequestInput {
                    call: &call,
                    tools: &round_exposed_tools,
                    denied_command_patterns: &self.config.denied_command_patterns,
                    permission_mode: self.config.permission_mode,
                    plan_step_context: plan_step_context.as_ref(),
                });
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
                let permission_wait_started = Instant::now();
                let resolution = self
                    .permissions
                    .check_action(
                        permission_request.clone(),
                        permission_request.action.clone(),
                    )
                    .await;
                let permission_wait_ms = elapsed_millis(permission_wait_started);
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
                        EventPayload::PermissionResolved(permission_resolved_payload(
                            &permission_request,
                            decision,
                            record,
                        )),
                    )
                    .await?;
                if prompt_needed {
                    self.emit_run_activity(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        permission_activity_payload_with_duration(
                            &permission_request,
                            permission_resolution_activity_status(decision),
                            vec![permission_resolved_event.id.clone()],
                            Some(permission_wait_ms),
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
                    let error_msg =
                        permission_denied_tool_message(&call.name, resolution.reason.as_deref());
                    let error_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::Error(error_payload(
                                ErrorCode::PermissionDenied,
                                error_msg.clone(),
                            )),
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

                let call_permission_level =
                    permission_level_for_tool_call(&call, &round_exposed_tools);
                if let Some(step) = plan_step_context.as_ref() {
                    if requires_plan_step_checkpoint_before_tool(
                        step.checkpoint_policy,
                        &call_permission_level,
                    ) {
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
                    if !code_step_tool_allowed_with_definition(
                        state.current_stage,
                        &call,
                        tool_definition,
                    ) {
                        stage_contract_blocked = true;
                        stage_contract_violation_result(state, &call)
                    } else {
                        if matches!(
                            code_stage_for_tool_call_with_definition(&call, tool_definition),
                            crate::CodeRunStage::Verify
                        ) {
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
                let evidence_packet = engine_result_evidence_packet(EngineResultEvidenceInput {
                    run_id: &run_id,
                    plan_id: plan_step_context.as_ref().map(|context| &context.plan_id),
                    step_id: plan_step_context
                        .as_ref()
                        .map(|context| context.step_id.as_str()),
                    engine_id: tool_definition.and_then(|tool| tool.engine_id.as_deref()),
                    call: &call,
                    result: &result,
                    event_id: None,
                });
                let result = attach_evidence_packet_diagnostics(result, &evidence_packet);
                let verification =
                    verify_engine_result_acceptance(&evidence_packet, &call_permission_level);
                completion_evidence.record_verification(&verification);
                let result = attach_acceptance_verification_diagnostics(result, &verification);
                evidence_packet_ids.push(evidence_packet.id.clone());
                verification_results.push(verification);
                let result_event = self
                    .emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::EngineCallFinished(engine_call_finished_payload(
                            call.id.clone(),
                            result.clone(),
                        )),
                    )
                    .await?;
                let tool_activity = tool_activity_payload(
                    &call,
                    if result.is_success() {
                        RunActivityStatus::Succeeded
                    } else {
                        RunActivityStatus::Failed
                    },
                    Some(&result),
                    vec![result_event.id.clone()],
                );
                self.emit_run_activity(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    if result.is_success() {
                        annotate_activity_with_evidence(tool_activity, &evidence_packet)
                    } else {
                        tool_activity
                    },
                )
                .await?;
                if let Some(state) = code_step_state.as_mut() {
                    let stage = code_stage_for_tool_call_with_definition(&call, tool_definition);
                    if !stage_contract_blocked {
                        state.record_tool_result(stage, &call.name, tool_definition, &result);
                        advance_code_step_state_after_tool(state, &call, tool_definition, &result)
                            .map_err(CoreError::Runtime)?;
                    }
                    let checkpoint_reason = code_step_checkpoint_reason_after_tool(
                        &result,
                        stage_contract_blocked,
                        matches!(stage, crate::CodeRunStage::Verify),
                    );
                    self.create_runtime_checkpoint(RuntimeCheckpointRequest {
                        run_id: &run_id,
                        session_id: &request.session_id,
                        sequence: &mut sequence,
                        label: checkpoint_reason.label,
                        trigger: checkpoint_reason.trigger,
                        description: checkpoint_reason.description,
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
                    model_loop_retries.clear_tool_invalid_input_repair_pending();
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

                if tool_result_is_invalid_input(&result)
                    && model_loop_retries.begin_tool_invalid_input_repair_retry()
                {
                    let summary = result.error_message().unwrap_or(result.output_text());
                    self.emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::AgentStatus(agent_status_payload(AgentStatusPayloadInput {
                            phase: AgentStatusPhase::RecoverableInterrupted,
                            summary: format!(
                                "Tool `{}` rejected its arguments; retrying with schema guidance.",
                                call.name
                            ),
                            recoverable: true,
                            source: AgentStatusSource::Runtime,
                            stage: Some("tool_input_repair".to_owned()),
                            run_id: Some(&run_id),
                            session_id: Some(&request.session_id),
                            elapsed_ms: None,
                            details: Some(trim_activity_detail(summary)),
                        })),
                    )
                    .await?;
                    let repair_message = tool_invalid_input_repair_followup_message(
                        tool_definition
                            .expect("validated tool call should have an exposed definition"),
                        summary,
                    );
                    messages.push(repair_message.clone());
                    self.sessions
                        .append_message(
                            request.session_id.clone(),
                            session_message(redacted_message(repair_message)),
                        )
                        .await?;
                    continue 'run;
                }

                if let Some(circuit_breaker) =
                    tool_circuit_breaker_decision(&tool_call_history, &call, &call_permission_level)
                {
                    let error_event = self
                        .emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::Error(error_payload(
                                circuit_breaker.error_code,
                                circuit_breaker.message.clone(),
                            )),
                        )
                        .await?;
                    self.emit_run_activity(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        terminal_activity_with_diagnostics(
                            &run_id,
                            RunActivityStatus::Blocked,
                            "Run blocked",
                            &circuit_breaker.message,
                            vec![error_event.id.clone()],
                            circuit_breaker.diagnostics,
                        ),
                    )
                    .await?;
                    self.block_task_run_if_active(&run_id, &request.session_id, &mut sequence)
                        .await?;
                    return Ok(RunOutcome {
                        run_id,
                        session_id: request.session_id,
                        message: None,
                        finish_reason: Some(circuit_breaker.finish_reason.to_owned()),
                        cancelled: false,
                        interrupted: false,
                    });
                }

                let tool_message = tool_result_message_for_model(&call, &result, &call_id_lookup);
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
                        EventPayload::Error(error_payload(ErrorCode::Runtime, message.clone())),
                    )
                    .await?;
                self.emit_run_activity(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    terminal_activity_with_diagnostics(
                        &run_id,
                        RunActivityStatus::Blocked,
                        "Run blocked",
                        &message,
                        vec![error_event.id.clone()],
                        RunDiagnostics {
                            stage: Some("model_loop".to_owned()),
                            status: Some("blocked".to_owned()),
                            final_outcome: Some("CircuitBreaker".to_owned()),
                            recoverable: Some(true),
                            failure_kind: Some("no_progress_loop".to_owned()),
                            circuit_breaker: Some("semantic_no_progress".to_owned()),
                            recovery_action: Some("revise_plan_or_add_context".to_owned()),
                            reasons: vec![format!(
                                "no_progress_rounds:{semantic_no_progress_rounds}"
                            )],
                            ..RunDiagnostics::default()
                        },
                    ),
                )
                .await?;
                self.block_task_run_if_active(&run_id, &request.session_id, &mut sequence)
                    .await?;
                return Ok(RunOutcome {
                    run_id,
                    session_id: request.session_id,
                    message: None,
                    finish_reason: Some("circuit_breaker_no_progress".to_owned()),
                    cancelled: false,
                    interrupted: false,
                });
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
                EventPayload::Error(error_payload_with_envelope_message(
                    ErrorCode::Runtime,
                    error_message.clone(),
                    format!("max iterations exceeded: {}", self.config.max_iterations),
                )),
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
        let controller = crate::runtime::run_controller::RunController::default();
        match controller.decide(crate::runtime::run_controller::PlanningControlInput {
            run_mode: self.config.run_mode,
            run_id: input.run_id,
            session: input.session,
            user_request: input.user_request,
            task: input.task,
            runtime_decision: input.runtime_decision,
        }) {
            crate::runtime::run_controller::PlanningControlAction::ContinueDirect => Ok(None),
            crate::runtime::run_controller::PlanningControlAction::ContinueApproved(plan) => {
                let (_running, payloads) =
                    controller.approved_execution_payloads(input.run_id, plan);
                for payload in payloads {
                    self.emit(input.run_id, input.session_id, input.sequence, payload)
                        .await?;
                }
                Ok(None)
            }
            crate::runtime::run_controller::PlanningControlAction::AskClarification(subject) => {
                match controller.replan_readiness(input.session, input.run_id, subject.revision) {
                    crate::runtime::run_controller::ReplanReadiness::BudgetExhausted {
                        message,
                    } => {
                        self.emit(
                            input.run_id,
                            input.session_id,
                            input.sequence,
                            EventPayload::TaskRunStatusChanged(task_run_status_changed_payload(
                                input.run_id,
                                TaskRunStatus::Planning,
                                TaskRunStatus::Blocked,
                                Some(message.clone()),
                            )),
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
                    crate::runtime::run_controller::ReplanReadiness::Allowed { .. }
                    | crate::runtime::run_controller::ReplanReadiness::NotReplan => {}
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
                    .map(|clarification| {
                        clarification.unwrap_or_else(|| {
                            crate::runtime::run_controller::build_clarification(
                                &subject.request,
                                &subject.task,
                            )
                        })
                    });
                let clarification = match self
                    .resolve_control_model_result(
                        input.run_id,
                        input.session_id,
                        input.sequence,
                        clarification,
                    )
                    .await?
                {
                    ControlModelResult::Value(clarification) => clarification,
                    ControlModelResult::RunFinished(outcome) => return Ok(Some(*outcome)),
                };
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
                    EventPayload::TaskRunStatusChanged(task_run_status_changed_payload(
                        input.run_id,
                        TaskRunStatus::Planning,
                        TaskRunStatus::BlockedOnClarification,
                        Some("clarification_required".to_owned()),
                    )),
                )
                .await?;
                self.emit(
                    input.run_id,
                    input.session_id,
                    input.sequence,
                    EventPayload::TaskPlanCreated(task_plan_payload(plan.clone())),
                )
                .await?;
                if let Some(clarification) = plan.clarification.clone() {
                    self.emit(
                        input.run_id,
                        input.session_id,
                        input.sequence,
                        EventPayload::PlanClarificationRequested(
                            plan_clarification_requested_payload(
                                input.run_id,
                                plan.id.clone(),
                                plan.revision,
                                clarification,
                            ),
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
            crate::runtime::run_controller::PlanningControlAction::AwaitApproval(subject) => {
                let replan_reason = match controller.replan_readiness(
                    input.session,
                    input.run_id,
                    subject.revision,
                ) {
                    crate::runtime::run_controller::ReplanReadiness::BudgetExhausted {
                        message,
                    } => {
                        self.emit(
                            input.run_id,
                            input.session_id,
                            input.sequence,
                            EventPayload::TaskRunStatusChanged(task_run_status_changed_payload(
                                input.run_id,
                                TaskRunStatus::Planning,
                                TaskRunStatus::Blocked,
                                Some(message.clone()),
                            )),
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
                    crate::runtime::run_controller::ReplanReadiness::Allowed { reason } => {
                        Some(reason)
                    }
                    crate::runtime::run_controller::ReplanReadiness::NotReplan => None,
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
                let plan = match self
                    .resolve_control_model_result(
                        input.run_id,
                        input.session_id,
                        input.sequence,
                        plan,
                    )
                    .await?
                {
                    ControlModelResult::Value(plan) => plan,
                    ControlModelResult::RunFinished(outcome) => return Ok(Some(*outcome)),
                };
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
                    EventPayload::TaskRunStatusChanged(task_run_status_changed_payload(
                        input.run_id,
                        TaskRunStatus::Planning,
                        TaskRunStatus::AwaitingPlanApproval,
                        Some("plan_awaiting_approval".to_owned()),
                    )),
                )
                .await?;
                self.emit(
                    input.run_id,
                    input.session_id,
                    input.sequence,
                    EventPayload::TaskPlanCreated(task_plan_payload(plan.clone())),
                )
                .await?;
                self.emit(
                    input.run_id,
                    input.session_id,
                    input.sequence,
                    EventPayload::PlanApprovalRequested(plan_approval_requested_payload(
                        input.run_id,
                        &plan,
                    )),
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

    async fn resolve_control_model_result<T>(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        result: ModelResult<T>,
    ) -> CoreResult<ControlModelResult<T>> {
        match classify_control_model_result(result) {
            ControlModelPolicyDecision::Value(value) => Ok(ControlModelResult::Value(value)),
            ControlModelPolicyDecision::Cancelled => self
                .cancelled(run_id, session_id, sequence)
                .await
                .map(|outcome| ControlModelResult::RunFinished(Box::new(outcome))),
            ControlModelPolicyDecision::ProviderFailure(error) => self
                .interrupt_for_model_error(run_id, session_id, sequence, error)
                .await
                .map(|outcome| ControlModelResult::RunFinished(Box::new(outcome))),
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
            final_response_activity_payload(
                run_id,
                RunActivityStatus::Blocked,
                activity_title,
                Some(finish_reason.to_owned()),
                Vec::new(),
                None,
            ),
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
    ) -> ModelResult<TaskPlan> {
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
            .await?
        else {
            return Ok(fallback);
        };
        if !task_plan_model_output_matches_request_language(user_request, &model_plan) {
            return Ok(fallback);
        }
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
                step.allowed_capability_tags = model_step.allowed_capability_tags;
                step.forbidden_capability_tags = model_step.forbidden_capability_tags;
                step.expected_effects = model_step.expected_effects;
                if let Some(policy) = model_step.checkpoint_policy {
                    step.checkpoint_policy = policy;
                }
                step.done_when = model_step.done_when;
                crate::runtime::run_controller::RunController::default().enrich_step(
                    step,
                    task,
                    runtime_decision,
                )
            })
            .collect::<Vec<_>>();
        let steps = plan_steps_for_lifecycle(steps, options.status, user_request);
        if steps.is_empty() {
            return Ok(fallback);
        }
        let goal = model_plan
            .goal
            .filter(|goal| !goal.trim().is_empty())
            .unwrap_or_else(|| fallback.goal.clone());
        Ok(TaskPlan {
            goal,
            summary: Some(model_plan.summary),
            steps,
            ..fallback
        })
    }

    async fn generate_task_plan_with_model(
        &self,
        context: PlanModelContext<'_>,
        user_request: &str,
        planning_context: Option<&str>,
        task: &crate::TaskCompilation,
        runtime_decision: &crate::RuntimeDecision,
        cancellation: CancellationToken,
    ) -> ModelResult<Option<TaskPlanModelOutput>> {
        let request =
            task_plan_model_request(user_request, planning_context, task, runtime_decision);
        let context = ModelCallContext::new(
            context.session_id.clone(),
            context.run_id.clone(),
            "opend-core::task_plan",
            ModelCallPurpose::Summarization,
        );
        let text = self
            .collect_model_text_completion(context, request, cancellation)
            .await?;
        Ok(parse_task_plan_model_output(&text))
    }

    async fn generate_task_clarification_with_model(
        &self,
        context: PlanModelContext<'_>,
        user_request: &str,
        planning_context: Option<&str>,
        task: &crate::TaskCompilation,
        runtime_decision: &crate::RuntimeDecision,
        cancellation: CancellationToken,
    ) -> ModelResult<Option<TaskPlanClarification>> {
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
        let text = self
            .collect_model_text_completion(context, request, cancellation)
            .await?;
        Ok(parse_task_clarification_model_output(&text).map(task_clarification_from_model_output))
    }

    async fn generate_plan_step_clarification_with_model(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        context: &crate::runtime::run_controller::CurrentPlanStepContext,
        cancellation: CancellationToken,
    ) -> ModelResult<Option<TaskPlanClarification>> {
        let request = plan_step_clarification_model_request(context);
        let model_context = ModelCallContext::new(
            session_id.clone(),
            run_id.clone(),
            "opend-core::plan_step_clarification",
            ModelCallPurpose::Summarization,
        );
        let text = self
            .collect_model_text_completion(model_context, request, cancellation)
            .await?;
        let Some(output) = parse_task_clarification_model_output(&text) else {
            return Ok(None);
        };
        let mut clarification = task_clarification_from_model_output(output);
        clarification.items.truncate(4);
        clarification.allow_free_text = true;
        for item in &mut clarification.items {
            item.allow_free_text = true;
        }
        Ok(plan_step_clarification_is_usable(&clarification).then_some(clarification))
    }

    async fn collect_model_text_completion(
        &self,
        context: ModelCallContext,
        request: ModelRequest,
        cancellation: CancellationToken,
    ) -> ModelResult<String> {
        let mut stream = self
            .model
            .stream_model(context, request, cancellation)
            .await?;
        let mut text = String::new();
        while let Some(event) = stream.next().await {
            match event? {
                ModelEvent::TextDelta(delta) => text.push_str(&delta),
                ModelEvent::Done(done) => {
                    if let Some(content) = done.message.content {
                        text.push_str(&content);
                    }
                    return Ok(text);
                }
                ModelEvent::Usage(_)
                | ModelEvent::ToolCallDelta(_)
                | ModelEvent::ToolCallCompleted(_) => {}
            }
        }
        Err(ModelError::Provider(
            "model stream ended without a completion".to_owned(),
        ))
    }

    async fn block_plan_clarification_response_if_needed(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        context: Option<&crate::runtime::run_controller::CurrentPlanStepContext>,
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
        let controller = crate::runtime::run_controller::RunController::default();
        for payload in controller.clarification_block_payloads(run_id, context, clarification) {
            self.emit(run_id, session_id, sequence, payload).await?;
        }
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
        context: Option<&crate::runtime::run_controller::CurrentPlanStepContext>,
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
            .map(|clarification| {
                clarification.unwrap_or_else(|| clarification_for_plan_step(context, None))
            });
        let clarification = match self
            .resolve_control_model_result(run_id, session_id, sequence, clarification)
            .await?
        {
            ControlModelResult::Value(clarification) => clarification,
            ControlModelResult::RunFinished(outcome) => return Ok(Some(*outcome)),
        };
        let controller = crate::runtime::run_controller::RunController::default();
        for payload in controller.clarification_block_payloads(run_id, context, clarification) {
            self.emit(run_id, session_id, sequence, payload).await?;
        }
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
        evidence: crate::runtime::run_controller::PlanVerificationEvidence,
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
            EventPayload::TaskRunStatusChanged(task_run_status_changed_payload(
                run_id,
                TaskRunStatus::Executing,
                TaskRunStatus::Verifying,
                Some("verification_started".to_owned()),
            )),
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
        let controller = crate::runtime::run_controller::RunController::default();
        let verification_evidence = match controller.verify_completion(&session, run_id, &evidence)
        {
            crate::runtime::run_controller::PlanVerificationDecision::NotActive => return Ok(()),
            crate::runtime::run_controller::PlanVerificationDecision::Verified { evidence } => {
                evidence
            }
            crate::runtime::run_controller::PlanVerificationDecision::Failed { reason } => {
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
                    crate::runtime::run_controller::VerificationFailureResolution::Replan { payloads } => {
                        for payload in payloads {
                            self.emit(run_id, session_id, sequence, payload).await?;
                        }
                    }
                    crate::runtime::run_controller::VerificationFailureResolution::BudgetExhausted {
                        message,
                    }
                    | crate::runtime::run_controller::VerificationFailureResolution::Fail { message } => {
                        self.emit(
                            run_id,
                            session_id,
                            sequence,
                            EventPayload::TaskRunFailed(task_run_terminal_payload(
                                run_id,
                                TaskRunStatus::Failed,
                                Some(message),
                            )),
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
        for payload in
            controller.verified_completion_step_payloads(run_id, &plan, verification_evidence)
        {
            self.emit(run_id, session_id, sequence, payload).await?;
        }
        let session = self.sessions.load_session(session_id.clone()).await?;
        let Some(plan) = session.plan else {
            return Ok(());
        };
        if evidence.is_explicit_blocker {
            let mut blocked_plan = plan.clone();
            blocked_plan.status = TaskPlanLifecycleStatus::Blocked;
            self.emit(
                run_id,
                session_id,
                sequence,
                EventPayload::TaskPlanUpdated(TaskPlanPayload { plan: blocked_plan }),
            )
            .await?;
            self.emit_run_activity(
                run_id,
                session_id,
                sequence,
                plan_verification_activity_payload(
                    run_id,
                    RunActivityStatus::Blocked,
                    "Verification found blocker",
                    Some("plan_completion_blocked".to_owned()),
                    Some(plan.goal.clone()),
                ),
            )
            .await?;
            self.emit(
                run_id,
                session_id,
                sequence,
                EventPayload::TaskRunStatusChanged(task_run_status_changed_payload(
                    run_id,
                    TaskRunStatus::Verifying,
                    TaskRunStatus::Blocked,
                    Some("explicit_blocker".to_owned()),
                )),
            )
            .await?;
            return Ok(());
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
            EventPayload::TaskRunCompleted(task_run_terminal_payload(
                run_id,
                TaskRunStatus::Completed,
                Some("task run completed".to_owned()),
            )),
        )
        .await?;
        Ok(())
    }

    async fn current_plan_step_context(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
    ) -> CoreResult<Option<crate::runtime::run_controller::CurrentPlanStepContext>> {
        let session = self.sessions.load_session(session_id.clone()).await?;
        Ok(crate::runtime::run_controller::RunController::default()
            .current_step_context(&session, run_id))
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
        let controller = crate::runtime::run_controller::RunController::default();
        for payload in
            controller.step_payloads_after_tool(&session, run_id, call, permission_level, result)
        {
            self.emit(run_id, session_id, sequence, payload).await?;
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
        let controller = crate::runtime::run_controller::RunController::default();
        for payload in controller.fail_task_run_payloads(&session, run_id, message.into()) {
            self.emit(run_id, session_id, sequence, payload).await?;
        }
        Ok(())
    }

    async fn block_task_run_if_active(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
    ) -> CoreResult<()> {
        let session = self.sessions.load_session(session_id.clone()).await?;
        let controller = crate::runtime::run_controller::RunController::default();
        if let Some(payload) = controller.block_task_run_payload(&session, run_id) {
            self.emit(run_id, session_id, sequence, payload).await?;
        }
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
        let controller = crate::runtime::run_controller::RunController::default();
        if let Some(payload) = controller.cancel_task_run_payload(&session, run_id, message.into())
        {
            self.emit(run_id, session_id, sequence, payload).await?;
        }
        Ok(())
    }

    async fn block_failed_requirement_analysis(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        runtime_decision: &crate::RuntimeDecision,
    ) -> CoreResult<Option<RunOutcome>> {
        let Some(reason) = runtime_decision
            .requirement_analysis_failed
            .then_some("requirement_analysis_failed")
        else {
            return Ok(None);
        };
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::TaskRunStatusChanged(task_run_status_changed_payload(
                run_id,
                TaskRunStatus::Classifying,
                TaskRunStatus::Blocked,
                Some(reason.to_owned()),
            )),
        )
        .await?;
        self.finish_blocked_control_run(FinishBlockedControlRunInput {
            run_id,
            session_id,
            sequence,
            finish_reason: reason,
            activity_title: "Requirement analysis failed",
        })
        .await
        .map(Some)
    }

    async fn compile_runtime_intent(
        &self,
        compile: RuntimeIntentCompileInput<'_>,
    ) -> CoreResult<ControlModelResult<IntentCompilationOutcome>> {
        let requirement_input_packet =
            RequirementAnalysisInputAssembler::assemble(RequirementAnalysisInputAssemblerRequest {
                run_id: compile.run_id,
                session: compile.session,
                project_root: compile.project_root,
                user_request: compile.user_request,
                attachments: compile.attachments,
                conversation_context: compile.conversation_context,
                run_mode: run_mode_name(compile.run_mode),
                permission_mode: compile.permission_mode,
                baseline: compile.baseline,
                tools: compile.tools,
                dynamic_policy: &self.config.dynamic_tool_policy,
            });
        let input = IntentCompilerInput {
            user_request: compile.user_request,
            conversation_context: compile.conversation_context,
            run_mode: Some(run_mode_name(compile.run_mode)),
            baseline: compile.baseline,
            tools: compile.tools,
            dynamic_policy: &self.config.dynamic_tool_policy,
            requirement_input_packet: Some(&requirement_input_packet),
        };
        debug_assert!(should_use_intent_compiler(&input));
        let model_result = crate::try_compile_intent_with_model(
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
        match model_result {
            Ok(outcome) => Ok(ControlModelResult::Value(outcome)),
            Err(ModelError::Cancelled) => self
                .cancelled(compile.run_id, compile.session_id, compile.sequence)
                .await
                .map(|outcome| ControlModelResult::RunFinished(Box::new(outcome))),
            Err(error) => {
                self.emit_recoverable_status_for_model_error(
                    compile.run_id,
                    compile.session_id,
                    compile.sequence,
                    &error,
                )
                .await?;
                Ok(ControlModelResult::Value(IntentCompilationOutcome {
                    task: input.baseline.clone(),
                    requirement_analysis: None,
                    requirement_input_packet: input.requirement_input_packet.cloned(),
                    intent: None,
                    used_model: true,
                    fallback_reason: Some(format!("requirement analysis model error: {error}")),
                    requirement_analysis_failed: true,
                }))
            }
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
        let Some(tool) = select_web_evidence_tool(tools) else {
            return Ok(Some(EngineResult::fail(
                "needs_web_research=true but no read-only web evidence capability is registered",
            )));
        };
        let arguments = web_evidence_arguments_for_schema(tool, user_request);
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
                EventPayload::EngineCallStarted(engine_call_started_payload(call.clone())),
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
            .execute_tool_call_timed(session_id, project_root, &call, cancellation.clone())
            .await;
        if cancellation.is_cancelled() && result.is_failure() {
            return Ok(Some(result));
        }
        let result_event = self
            .emit(
                run_id,
                session_id,
                sequence,
                EventPayload::EngineCallFinished(engine_call_finished_payload(
                    call.id.clone(),
                    result.clone(),
                )),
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
        let runtime_config = orchestration_runtime_config(&self.config.capability_runtime);
        let plan = build_orchestration_plan(OrchestrationPlanInput {
            user_request: input.user_request,
            task: input.task,
            runtime_decision: input.runtime_decision,
            tools: input.tools,
            engine_descriptors: input.engine_descriptors,
            registered_tools: input.registered_tools,
            dynamic_policy: &self.config.dynamic_tool_policy,
            runtime_config,
        });
        let validation = validate_orchestration_plan(&plan, input.tools);
        let mut state = initial_orchestration_state(&plan, input.run_id.as_str().to_owned());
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

        if matches!(
            apply_orchestration_validation_result(&mut state, validation)
                .map_err(CoreError::Runtime)?,
            OrchestrationValidationApplication::Blocked
        ) {
            self.create_orchestration_checkpoint(OrchestrationCheckpointRequest {
                run_id: input.run_id,
                session_id: input.session_id,
                sequencer: &sequencer,
                plan: &plan,
                label: "orchestration blocked",
                trigger: "orchestration_validation",
                description: "orchestration plan failed validation",
                state: &state,
                tools: input.tools,
            })
            .await?;
            sequencer.sync_back(input.sequence).await;
            let content = deterministic_orchestration_answer(input.task, &plan, &state, None);
            return self
                .finish_orchestration_run(input, state, "orchestration_blocked", content)
                .await;
        }

        mark_orchestration_running(&mut state).map_err(CoreError::Runtime)?;
        self.create_orchestration_checkpoint(OrchestrationCheckpointRequest {
            run_id: input.run_id,
            session_id: input.session_id,
            sequencer: &sequencer,
            plan: &plan,
            label: "orchestration entered",
            trigger: "auto",
            description: "entered controlled multi-worker orchestration",
            state: &state,
            tools: input.tools,
        })
        .await?;

        let mut synthesis_text = None;
        for wave in &plan.schedules {
            if apply_orchestration_wave_cancellation(
                &mut state,
                wave,
                input.cancellation.is_cancelled(),
            ) {
                self.create_orchestration_checkpoint(OrchestrationCheckpointRequest {
                    run_id: input.run_id,
                    session_id: input.session_id,
                    sequencer: &sequencer,
                    plan: &plan,
                    label: "orchestration cancelled",
                    trigger: "cancelled",
                    description: "cancelled during orchestration",
                    state: &state,
                    tools: input.tools,
                })
                .await?;
                sequencer.sync_back(input.sequence).await;
                return self
                    .cancelled(input.run_id, input.session_id, input.sequence)
                    .await;
            }

            match orchestration_schedule_execution_mode(wave) {
                OrchestrationScheduleExecutionMode::ParallelRead => {
                    let futures =
                        orchestration_schedule_nodes(&plan, wave)
                            .into_iter()
                            .map(|node| {
                                Box::pin(self.run_orchestration_node(
                                    &input, &plan, &state, node, &sequencer,
                                ))
                            })
                            .collect::<Vec<_>>();
                    let results = join_all(futures).await;
                    let mut executions = Vec::with_capacity(results.len());
                    for result in results {
                        executions.push(result?);
                    }
                    apply_worker_executions_with_synthesis_text(
                        &mut state,
                        &mut synthesis_text,
                        executions,
                    );
                }
                OrchestrationScheduleExecutionMode::Serial => {
                    for node in orchestration_schedule_nodes(&plan, wave) {
                        let execution =
                            match orchestration_serial_node_execution_start(node, &state) {
                                OrchestrationSerialNodeExecutionStart::ApplyProposals => {
                                    Box::pin(self.apply_orchestration_patch_proposals(
                                        &input, &mut state, node, &sequencer,
                                    ))
                                    .await?
                                }
                                OrchestrationSerialNodeExecutionStart::Completed(execution) => {
                                    *execution
                                }
                                OrchestrationSerialNodeExecutionStart::Worker => {
                                    Box::pin(self.run_orchestration_node(
                                        &input, &plan, &state, node, &sequencer,
                                    ))
                                    .await?
                                }
                            };
                        if apply_worker_execution_with_synthesis_decision(
                            &mut state,
                            &mut synthesis_text,
                            execution,
                        ) == WorkerExecutionApplication::Stop
                        {
                            break;
                        }
                    }
                }
            }
            let wave_completion = apply_orchestration_wave_completion(&mut state);
            if wave_completion == OrchestrationWaveCompletionApplication::Cancelled {
                self.create_orchestration_checkpoint(OrchestrationCheckpointRequest {
                    run_id: input.run_id,
                    session_id: input.session_id,
                    sequencer: &sequencer,
                    plan: &plan,
                    label: "orchestration cancelled",
                    trigger: "cancelled",
                    description: "cancelled during orchestration",
                    state: &state,
                    tools: input.tools,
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
                plan: &plan,
                label: "orchestration progress",
                trigger: "auto",
                description: "after orchestration schedule wave",
                state: &state,
                tools: input.tools,
            })
            .await?;
            if wave_completion == OrchestrationWaveCompletionApplication::Blocked {
                break;
            }
        }

        let final_application = apply_orchestration_final_run_application(
            input.task,
            &plan,
            &mut state,
            synthesis_text.as_deref(),
        );
        self.create_orchestration_checkpoint(OrchestrationCheckpointRequest {
            run_id: input.run_id,
            session_id: input.session_id,
            sequencer: &sequencer,
            plan: &plan,
            label: "orchestration completed",
            trigger: "auto",
            description: "orchestration reached final guard",
            state: &state,
            tools: input.tools,
        })
        .await?;
        sequencer.sync_back(input.sequence).await;

        self.finish_orchestration_run(
            input,
            state,
            final_application.finish_reason,
            final_application.content,
        )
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
        let worker = match orchestration_node_execution_start(plan, state, node) {
            OrchestrationNodeExecutionStart::Worker(worker) => worker,
            OrchestrationNodeExecutionStart::Completed(execution) => return Ok(*execution),
        };

        let activity_id = orchestration_worker_activity_id(worker);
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
        let execution = Box::pin(self.run_orchestration_worker_loop(ctx, state, node)).await?;
        let status = orchestration_worker_result_activity_status(execution.worker_result.status);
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
        let WorkerLoopExecutionStart {
            allowed_tools,
            state: mut worker_state,
        } = initial_worker_loop_execution_start(
            SYSTEM_PROMPT,
            ctx.worker,
            ctx.task,
            ctx.plan,
            state,
            ctx.tools,
            ctx.user_request,
        );
        let mut attempts = 0u32;
        let mut forbidden_failures = 0u32;

        while attempts <= ctx.worker.retry_budget {
            attempts += 1;
            for iteration in 0..ctx.worker.max_iterations {
                if ctx.cancellation.is_cancelled() {
                    return Ok(worker_cancelled_execution(node, ctx.worker));
                }

                let WorkerModelTurnStart { context, request } =
                    orchestration_worker_model_turn_start(
                        ctx.session_id,
                        ctx.run_id,
                        ctx.worker,
                        &worker_state.messages,
                        &allowed_tools,
                        self.config.temperature,
                        self.config.max_tokens,
                    );
                let stream = match self
                    .model
                    .stream_model(context, request, ctx.cancellation.clone())
                    .await
                {
                    Ok(stream) => stream,
                    Err(error) => {
                        match worker_model_request_error_application(
                            node,
                            ctx.worker,
                            &error,
                            attempts,
                            ctx.worker.retry_budget,
                        ) {
                            WorkerModelRequestErrorApplication::Retry => continue,
                            WorkerModelRequestErrorApplication::Complete(execution) => {
                                return Ok(*execution);
                            }
                        }
                    }
                };

                let stream_round =
                    collect_orchestration_worker_stream(stream, attempts, ctx.worker.retry_budget)
                        .await;

                let completion_round =
                    match worker_stream_round_application(node, ctx.worker, stream_round)
                        .map_err(|error| CoreError::Model(error.to_string()))?
                    {
                        WorkerStreamCompletionApplication::Continue(completion_round) => {
                            *completion_round
                        }
                        WorkerStreamCompletionApplication::Complete(execution) => {
                            return Ok(*execution);
                        }
                    };
                if let Some(usage) = completion_round.usage.clone() {
                    self.record_orchestration_usage(
                        ctx.run_id,
                        ctx.session_id,
                        ctx.model_name,
                        ctx.sequencer,
                        usage,
                    )
                    .await?;
                }

                if completion_round.tool_calls.is_empty() {
                    return Ok(worker_text_completion_round_execution_from_state(
                        node,
                        ctx.worker,
                        &completion_round,
                        worker_state,
                        attempts,
                        iteration,
                    ));
                }

                let mut tool_round =
                    start_worker_state_tool_round(&completion_round, &mut worker_state);
                for call in completion_round.tool_calls {
                    match worker_tool_call_admission(
                        ctx.worker,
                        &allowed_tools,
                        &call,
                        &mut forbidden_failures,
                    ) {
                        WorkerToolCallAdmission::Allowed => {}
                        WorkerToolCallAdmission::Forbidden(attempt) => {
                            match record_forbidden_worker_tool_call_state_application(
                                node,
                                ctx.worker,
                                &call,
                                *attempt,
                                engine_result_for_model,
                                &mut worker_state.messages,
                            ) {
                                ForbiddenWorkerToolApplication::Continue => continue,
                                ForbiddenWorkerToolApplication::Complete(execution) => {
                                    return Ok(*execution);
                                }
                            }
                        }
                    }

                    let tool_execution_result = Box::pin(self.execute_orchestration_tool_call(
                        OrchestrationToolExecutionRequest {
                            run_id: ctx.run_id,
                            session_id: ctx.session_id,
                            project_root: ctx.project_root,
                            sequencer: ctx.sequencer,
                            call: &call,
                            allowed_tools: &allowed_tools,
                            cancellation: ctx.cancellation.clone(),
                        },
                    ))
                    .await?;
                    match record_worker_tool_execution_state_application(
                        node,
                        ctx.worker,
                        &call,
                        tool_execution_result,
                        |result| {
                            tool_result_message_for_model(
                                &call,
                                result,
                                &completion_round.call_id_lookup,
                            )
                        },
                        &mut worker_state,
                        &mut tool_round,
                    ) {
                        WorkerToolExecutionStateApplication::Continue => {}
                        WorkerToolExecutionStateApplication::Complete(execution) => {
                            return Ok(*execution);
                        }
                    }
                }

                if let Some(execution) = worker_tool_round_blocked_execution_from_state(
                    node,
                    ctx.worker,
                    &mut worker_state,
                    tool_round,
                    attempts,
                ) {
                    return Ok(execution);
                }
            }
        }

        Ok(worker_iteration_budget_exceeded_execution(node, ctx.worker))
    }

    async fn apply_orchestration_patch_proposals(
        &self,
        input: &OrchestrationRunInput<'_>,
        state: &mut OrchestrationState,
        node: &TaskNode,
        sequencer: &RunEventSequencer,
    ) -> CoreResult<WorkerExecution> {
        let (allowed_tools, proposal_indices) =
            match apply_proposals_execution_start(node, input.tools, &state.patch_proposals) {
                ApplyProposalExecutionStart::Ready {
                    allowed_tools,
                    proposal_indices,
                } => (allowed_tools, proposal_indices),
                ApplyProposalExecutionStart::Blocked(execution) => return Ok(*execution),
            };
        let mut apply_state = initial_apply_proposal_execution_state();

        for index in proposal_indices {
            let call = apply_proposal_tool_call(&state.patch_proposals[index]);
            let tool_execution_result = Box::pin(self.execute_orchestration_tool_call(
                OrchestrationToolExecutionRequest {
                    run_id: input.run_id,
                    session_id: input.session_id,
                    project_root: input.project_root,
                    sequencer,
                    call: &call,
                    allowed_tools: &allowed_tools,
                    cancellation: input.cancellation.clone(),
                },
            ))
            .await?;
            if record_apply_proposal_tool_execution_state_application(
                node,
                &mut state.patch_proposals[index],
                tool_execution_result,
                &mut apply_state,
            ) == ApplyProposalResultApplication::Stop
            {
                break;
            }
        }

        Ok(apply_proposals_worker_execution_from_state(
            node,
            apply_state,
        ))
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
            let mut sequence = sequencer.lock().await;
            self.emit(
                run_id,
                session_id,
                &mut sequence,
                EventPayload::EngineCallStarted(engine_call_started_payload(call.clone())),
            )
            .await?
        };
        {
            let mut sequence = sequencer.lock().await;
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

        let permission_request = build_permission_request(PermissionRequestInput {
            call,
            tools: allowed_tools,
            denied_command_patterns: &self.config.denied_command_patterns,
            permission_mode: self.config.permission_mode,
            plan_step_context: None,
        });
        let prompt_needed = self.permissions.needs_user_prompt(&permission_request);
        if prompt_needed {
            let permission_event = {
                let mut sequence = sequencer.lock().await;
                self.emit(
                    run_id,
                    session_id,
                    &mut sequence,
                    EventPayload::PermissionRequest(permission_request.clone()),
                )
                .await?
            };
            let mut sequence = sequencer.lock().await;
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

        let permission_wait_started = Instant::now();
        let resolution = self
            .permissions
            .check_action(
                permission_request.clone(),
                permission_request.action.clone(),
            )
            .await;
        let permission_wait_ms = elapsed_millis(permission_wait_started);
        let decision = resolution.decision;
        let record =
            permission_decision_record(&permission_request, &resolution, run_id, session_id);
        let permission_resolved_event = {
            let mut sequence = sequencer.lock().await;
            self.emit(
                run_id,
                session_id,
                &mut sequence,
                EventPayload::PermissionResolved(permission_resolved_payload(
                    &permission_request,
                    decision,
                    record,
                )),
            )
            .await?
        };
        if prompt_needed {
            let mut sequence = sequencer.lock().await;
            self.emit_run_activity(
                run_id,
                session_id,
                &mut sequence,
                permission_activity_payload_with_duration(
                    &permission_request,
                    permission_resolution_activity_status(decision),
                    vec![permission_resolved_event.id.clone()],
                    Some(permission_wait_ms),
                ),
            )
            .await?;
        }

        if decision == PermissionDecision::Deny {
            let message = permission_denied_orchestration_tool_message(
                &call.name,
                resolution.reason.as_deref(),
            );
            let error_event = {
                let mut sequence = sequencer.lock().await;
                self.emit(
                    run_id,
                    session_id,
                    &mut sequence,
                    EventPayload::Error(error_payload(
                        ErrorCode::PermissionDenied,
                        message.clone(),
                    )),
                )
                .await?
            };
            let mut sequence = sequencer.lock().await;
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
            return Ok(Err(permission_denied_orchestration_tool_blocker(
                call, message,
            )));
        }

        if cancellation.is_cancelled() {
            return Ok(Err(orchestration_tool_cancelled_before_execution_blocker(
                call,
            )));
        }

        let result = {
            let mut sequence = sequencer.lock().await;
            Box::pin(self.execute_tool_call_with_hooks(ToolExecutionRequest {
                run_id,
                session_id,
                project_root,
                sequence: &mut sequence,
                call,
                cancellation,
            }))
            .await?
        };

        let result_event = {
            let mut sequence = sequencer.lock().await;
            self.emit(
                run_id,
                session_id,
                &mut sequence,
                EventPayload::EngineCallFinished(engine_call_finished_payload(
                    call.id.clone(),
                    result.clone(),
                )),
            )
            .await?
        };
        let mut sequence = sequencer.lock().await;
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
        let mut sequence = sequencer.lock().await;
        self.emit(
            run_id,
            session_id,
            &mut sequence,
            EventPayload::UsageUpdated(usage_updated_payload(usage)),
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

        let runtime_state = orchestration_runtime_state(run_id, request.plan, state, request.tools);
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
            let mut sequence = sequencer.lock().await;
            self.emit(
                run_id,
                session_id,
                &mut sequence,
                EventPayload::CheckpointCreated(checkpoint_created_payload(checkpoint_id)),
            )
            .await?
        };
        let mut sequence = sequencer.lock().await;
        self.emit_run_activity(
            run_id,
            session_id,
            &mut sequence,
            checkpoint_activity_payload(CheckpointActivityPayloadInput {
                run_id,
                sequence: event.sequence,
                activity_segment: "orchestration-checkpoint",
                title: "Orchestration checkpoint saved",
                description,
                label,
                visibility: RunActivityVisibility::Debug,
                evidence_event_ids: vec![event.id.clone()],
                diagnostics: Some(orchestration_diagnostics(state, &[trigger.to_owned()])),
            }),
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

        let mut sequence = sequencer.lock().await;
        self.emit_run_activity(
            run_id,
            session_id,
            &mut sequence,
            orchestration_activity_payload(OrchestrationActivityPayloadInput {
                run_id,
                activity_id: request.activity_id,
                status: request.status,
                title: request.title,
                detail: request.detail,
                target: request.target,
                diagnostics: request.diagnostics,
            }),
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
                EventPayload::Done(done_payload(
                    Some(final_message.clone()),
                    None,
                    Some(finish_reason.to_owned()),
                )),
            )
            .await?;
        self.emit_run_activity(
            input.run_id,
            input.session_id,
            input.sequence,
            final_response_activity_payload(
                input.run_id,
                orchestration_final_response_activity_status(input.task, &state),
                "Orchestrated response ready",
                Some(finish_reason.to_owned()),
                vec![done_event.id.clone()],
                Some(orchestration_diagnostics(
                    &state,
                    &[finish_reason.to_owned()],
                )),
            ),
        )
        .await?;
        if orchestration_should_complete_task_plan(&state) {
            self.complete_task_plan_if_running(
                input.run_id,
                input.session_id,
                input.sequence,
                orchestration_plan_verification_evidence(input.task, &state, content.clone()),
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
        let needs_web_research = input.intent.is_some_and(|intent| intent.needs_web_research)
            || task_needs_web_research(input.task);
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
                web_research_tool_message: None,
                validation,
            });
        }

        state
            .transition(ExecutionGraphStatus::Running)
            .map_err(CoreError::Runtime)?;
        let mut research = None;
        let mut web_research_result = None;
        let mut web_research_tool_message = None;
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
                    web_research_tool_message = Some(Message {
                        role: MessageRole::System,
                        content: Some(engine_result_for_model(&result)),
                        reasoning_content: None,
                        attachments: Vec::new(),
                        tool_calls: Vec::new(),
                        engine_call_id: None,
                    });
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
            web_research_tool_message,
            validation,
        })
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
            EventPayload::AssistantMessageCompleted(assistant_message_completed_payload(
                completion.message.clone(),
                completion.finish_reason.clone(),
            )),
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
            EventPayload::TextDelta(text_delta_payload(text)),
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
        self.emit_run_activity(
            run_id,
            session_id,
            sequence,
            code_step_timeout_activity_payload(run_id, state, why_timeout),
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
                EventPayload::CheckpointCreated(checkpoint_created_payload(checkpoint_id)),
            )
            .await?;
        self.emit_run_activity(
            request.run_id,
            request.session_id,
            request.sequence,
            checkpoint_activity_payload(CheckpointActivityPayloadInput {
                run_id: request.run_id,
                sequence: event.sequence,
                activity_segment: "checkpoint",
                title: "Checkpoint saved",
                description: request.description,
                label: request.label,
                visibility: RunActivityVisibility::Debug,
                evidence_event_ids: vec![event.id.clone()],
                diagnostics: request
                    .state
                    .map(|state| code_step_run_diagnostics(state, &[request.trigger.to_owned()])),
            }),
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

        let result =
            if let Some(blocked) = pre_tool_hook_block_result(request.call, pre_hook.as_ref()) {
                blocked
            } else {
                self.execute_tool_call_timed(
                    request.session_id,
                    request.project_root,
                    request.call,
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

    async fn execute_tool_call_timed(
        &self,
        session_id: &SessionId,
        project_root: &str,
        call: &EngineCall,
        cancellation: CancellationToken,
    ) -> EngineResult {
        let started = Instant::now();
        let result = self
            .tools
            .execute_cancellable(
                EngineContext {
                    session_id: session_id.clone(),
                    project_root: project_root.to_owned(),
                },
                call.clone(),
                cancellation,
            )
            .await;
        attach_tool_trace_metrics(result, elapsed_millis(started))
    }

    async fn run_pre_response_hooks(&self, mut request: ResponseHookRequest<'_>) -> CoreResult<()> {
        let summary = self
            .run_response_hooks(HookPhase::PreResponse, &mut request)
            .await?;
        if let Some(message) = pre_response_hook_block_message(summary.as_ref()) {
            let error_event = self
                .emit(
                    request.run_id,
                    request.session_id,
                    request.sequence,
                    EventPayload::Error(error_payload(ErrorCode::Runtime, message.clone())),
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
        let hooks = hooks_for_phase(
            request.phase,
            &self.config.hooks.pre_engine_call,
            &self.config.hooks.post_engine_call,
            &self.config.hooks.pre_response,
            &self.config.hooks.post_response,
        );
        if hooks.is_empty() {
            return Ok(None);
        }

        let mut summaries = Vec::new();
        let mut failed = 0usize;
        for (index, hook) in hooks.iter().enumerate() {
            let hook_call = hook_command_call(hook, &request);
            let start_event = self
                .emit(
                    request.run_id,
                    request.session_id,
                    request.sequence,
                    EventPayload::EngineCallStarted(engine_call_started_payload(hook_call.clone())),
                )
                .await?;
            self.emit_run_activity(
                request.run_id,
                request.session_id,
                request.sequence,
                hook_run_activity_payload(
                    &request,
                    &hook_call,
                    hook,
                    index,
                    RunActivityStatus::Running,
                    vec![start_event.id.clone()],
                    None,
                ),
            )
            .await?;
            let hook_result = self
                .execute_tool_call_timed(
                    request.session_id,
                    request.project_root,
                    &hook_call,
                    request.cancellation.clone(),
                )
                .await;
            let result_event = self
                .emit(
                    request.run_id,
                    request.session_id,
                    request.sequence,
                    EventPayload::EngineCallFinished(engine_call_finished_payload(
                        hook_call.id.clone(),
                        hook_result.clone(),
                    )),
                )
                .await?;
            self.emit_run_activity(
                request.run_id,
                request.session_id,
                request.sequence,
                hook_run_activity_payload(
                    &request,
                    &hook_call,
                    hook,
                    index,
                    if hook_result.is_success() {
                        RunActivityStatus::Succeeded
                    } else {
                        RunActivityStatus::Failed
                    },
                    vec![result_event.id.clone()],
                    Some(&hook_result),
                ),
            )
            .await?;
            if hook_result.is_failure() {
                failed += 1;
            }
            summaries.push(hook_result_summary_entry(hook, &hook_result));
        }

        Ok(Some(hook_run_summary(
            request.phase,
            request.call,
            hooks.len(),
            failed,
            summaries,
            request.result,
        )))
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
            ("Model request timed out", "model_timeout")
        } else {
            (
                "Model provider temporarily unavailable",
                "model_transient_error",
            )
        };
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::AgentStatus(agent_status_payload(AgentStatusPayloadInput {
                phase: AgentStatusPhase::RecoverableInterrupted,
                summary: summary.to_owned(),
                recoverable: true,
                source: AgentStatusSource::ModelTimeout,
                stage: Some(stage.to_owned()),
                run_id: Some(run_id),
                session_id: Some(session_id),
                elapsed_ms: None,
                details: None,
            })),
        )
        .await?;
        Ok(())
    }

    async fn retry_transient_model_turn(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        retries: &mut usize,
        error: &ModelError,
    ) -> CoreResult<bool> {
        if !error.is_transient() || *retries >= TRANSIENT_MODEL_RETRY_LIMIT {
            return Ok(false);
        }
        *retries += 1;
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::AgentStatus(agent_status_payload(AgentStatusPayloadInput {
                phase: AgentStatusPhase::RecoverableInterrupted,
                summary: format!(
                    "Model provider temporarily unavailable; retrying ({}/{})",
                    *retries, TRANSIENT_MODEL_RETRY_LIMIT
                ),
                recoverable: true,
                source: AgentStatusSource::ModelTimeout,
                stage: Some("model_transient_retry".to_owned()),
                run_id: Some(run_id),
                session_id: Some(session_id),
                elapsed_ms: None,
                details: Some(trim_activity_detail(&error.to_string())),
            })),
        )
        .await?;
        Ok(true)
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
                EventPayload::Cancelled(cancelled_payload("model request cancelled")),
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

    async fn interrupt_for_model_error(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        error: ModelError,
    ) -> CoreResult<RunOutcome> {
        self.emit_recoverable_status_for_model_error(run_id, session_id, sequence, &error)
            .await?;
        let recoverable = error.is_transient();
        let message = error.to_string();
        let outcome = self
            .interrupted(run_id, session_id, sequence, message.clone(), recoverable)
            .await?;
        self.fail_task_run_if_active(run_id, session_id, sequence, message)
            .await?;
        Ok(outcome)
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
        let user_message = user_visible_interruption_detail(&message, recoverable).to_owned();
        let event = self
            .emit(
                run_id,
                session_id,
                sequence,
                EventPayload::Interrupted(model_stream_interrupted_payload_with_envelope_message(
                    user_message.clone(),
                    message.clone(),
                )),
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
                &user_message,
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

pub fn permission_decision_record(
    request: &PermissionRequest,
    resolution: &PermissionResolution,
    run_id: &RunId,
    session_id: &SessionId,
) -> PermissionDecisionRecord {
    crate::runtime::permissions::permission_decision_record(request, resolution, run_id, session_id)
}

pub fn compact_session_summary(session: &Session, max_messages: usize) -> SessionCompactSummary {
    crate::runtime::intake::compact_session_summary(session, max_messages)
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
        capability_tag, ChangeId, CheckpointId, CommandOutput, EngineActionSideEffect,
        EngineArtifact, EngineResult, FileChange, RunActivityKind, RuntimeEventType,
        TaskPlanApprovalDecision, TaskPlanApprovalRecord, TaskPlanCheckpointPolicy,
        TaskPlanClarificationKind, TaskPlanClarificationSubmitMode, TaskPlanStepRisk,
        TextDeltaPayload, ToolCallId, ToolCallInfo,
    };
    use std::{
        fs,
        future::Future,
        sync::{Arc, Mutex},
    };

    #[test]
    fn user_visible_interruption_detail_summarizes_retry_exhausted_upstream_502() {
        let raw = r#"model provider returned status 502 Bad Gateway: {"error":{"message":"Upstream request failed","type":"upstream_error","param":"","code":null}}"#;

        assert_eq!(
            user_visible_interruption_detail(raw, true),
            MODEL_UPSTREAM_UNAVAILABLE_DETAIL
        );
        assert_eq!(user_visible_interruption_detail(raw, false), raw);
    }

    struct MockModel {
        runs: Mutex<Vec<Vec<ModelEvent>>>,
    }

    #[async_trait]
    impl ModelProvider for MockModel {
        async fn stream_chat(
            &self,
            request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> opend_model::ModelResult<ModelEventStream> {
            if is_intent_compiler_request(&request) {
                if is_requirement_analysis_repair_request(&request) {
                    let events = self.runs.lock().unwrap().remove(0);
                    return Ok(Box::pin(stream::iter(events.into_iter().map(Ok))));
                }
                if queued_run_contains_intent_payload(&self.runs)
                    || queued_run_is_invalid_requirement_analysis_sentinel(&self.runs)
                {
                    let events = self.runs.lock().unwrap().remove(0);
                    return Ok(Box::pin(stream::iter(events.into_iter().map(Ok))));
                }
                return Ok(synthesized_requirement_analysis_stream(
                    &request, &self.runs,
                ));
            }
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
            if is_intent_compiler_request(&request) {
                return Ok(Box::pin(stream::iter(vec![Ok(ModelEvent::Done(
                    completion(
                        &requirement_analysis_json(
                            "extend_capability",
                            "external_capability",
                            Some("video generation"),
                            true,
                            false,
                            true,
                            None,
                            true,
                            true,
                            &["video generation needs unavailable capability"],
                        ),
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
            if is_intent_compiler_request(&request) {
                return Ok(Box::pin(stream::iter(vec![Ok(ModelEvent::Done(
                    completion(
                        &requirement_analysis_json(
                            "answer",
                            "concept",
                            Some("test fixture direct answer"),
                            false,
                            false,
                            false,
                            None,
                            false,
                            false,
                            &["capturing model intent fixture"],
                        ),
                        "stop",
                        Vec::new(),
                    ),
                ))])));
            }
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
            if is_intent_compiler_request(&request)
                && !queued_run_contains_intent_payload(&self.runs)
            {
                if queued_run_is_invalid_requirement_analysis_sentinel(&self.runs) {
                    self.requests.lock().unwrap().push(request);
                    let events = self.runs.lock().unwrap().remove(0);
                    return Ok(Box::pin(stream::iter(events.into_iter().map(Ok))));
                }
                return Ok(synthesized_requirement_analysis_stream(
                    &request, &self.runs,
                ));
            }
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
            if context.purpose == ModelCallPurpose::IntentCompile
                && !queued_run_contains_intent_payload(&self.runs)
            {
                if queued_run_is_invalid_requirement_analysis_sentinel(&self.runs) {
                    self.contexts.lock().unwrap().push(context);
                    let events = self.runs.lock().unwrap().remove(0);
                    return Ok(Box::pin(stream::iter(events.into_iter().map(Ok))));
                }
                return Ok(synthesized_requirement_analysis_stream_from_runs(
                    &self.runs,
                ));
            }
            self.contexts.lock().unwrap().push(context);
            let events = self.runs.lock().unwrap().remove(0);
            Ok(Box::pin(stream::iter(events.into_iter().map(Ok))))
        }
    }

    fn is_intent_compiler_request(request: &ModelRequest) -> bool {
        request.tools.is_empty()
            && (request.max_tokens == Some(700)
                || request.max_tokens == Some(1000)
                || request
                    .messages
                    .iter()
                    .filter_map(|message| message.content.as_deref())
                    .any(|content| {
                        content.contains("Intent Compiler")
                            || content.contains("Requirement Analysis skill")
                    }))
    }

    fn is_requirement_analysis_repair_request(request: &ModelRequest) -> bool {
        request.messages.iter().any(|message| {
            message
                .content
                .as_deref()
                .is_some_and(|content| content.contains("Repair this Requirement Analysis output"))
        })
    }

    fn queued_run_contains_intent_payload(runs: &Mutex<Vec<Vec<ModelEvent>>>) -> bool {
        runs.lock()
            .unwrap()
            .first()
            .is_some_and(|events| events_contain_intent_payload(events))
    }

    fn queued_run_is_invalid_requirement_analysis_sentinel(
        runs: &Mutex<Vec<Vec<ModelEvent>>>,
    ) -> bool {
        runs.lock().unwrap().first().is_some_and(|events| {
            events.iter().any(|event| match event {
                ModelEvent::Done(done) => done
                    .message
                    .content
                    .as_deref()
                    .is_some_and(|content| content == "not parseable requirement analysis"),
                _ => false,
            })
        })
    }

    fn events_contain_intent_payload(events: &[ModelEvent]) -> bool {
        events.iter().any(|event| match event {
            ModelEvent::Done(done) => done.message.content.as_deref().is_some_and(|content| {
                opend_decision_engine::parse_requirement_analysis_report(content).is_ok()
                    || opend_decision_engine::parse_compiled_intent(content).is_ok()
            }),
            _ => false,
        })
    }

    fn synthesized_requirement_analysis_stream(
        request: &ModelRequest,
        runs: &Mutex<Vec<Vec<ModelEvent>>>,
    ) -> ModelEventStream {
        let events = runs.lock().unwrap().clone();
        synthesized_requirement_analysis_stream_for_events(request, &events)
    }

    fn synthesized_requirement_analysis_stream_from_runs(
        runs: &Mutex<Vec<Vec<ModelEvent>>>,
    ) -> ModelEventStream {
        let events = runs.lock().unwrap().clone();
        synthesized_requirement_analysis_stream_for_events_without_request(&events)
    }

    fn synthesized_requirement_analysis_stream_for_events(
        _request: &ModelRequest,
        events: &[Vec<ModelEvent>],
    ) -> ModelEventStream {
        synthesized_requirement_analysis_stream_for_events_without_request(events)
    }

    fn synthesized_requirement_analysis_stream_for_events_without_request(
        events: &[Vec<ModelEvent>],
    ) -> ModelEventStream {
        let analysis = synthesized_requirement_analysis_for_events(events);
        Box::pin(stream::iter(vec![Ok(ModelEvent::Done(completion(
            &analysis,
            "stop",
            Vec::new(),
        )))]))
    }

    fn synthesized_requirement_analysis_for_events(events: &[Vec<ModelEvent>]) -> String {
        let tool_names = events
            .iter()
            .flat_map(|events| events.iter())
            .filter_map(|event| match event {
                ModelEvent::Done(done) => Some(
                    done.message
                        .tool_calls
                        .iter()
                        .map(|call| call.name.as_str())
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>();

        if tool_names.iter().any(|name| {
            matches!(
                *name,
                "tool_factory_install" | "tool_registry_invoke" | "tool_discovery_analysis"
            )
        }) {
            return requirement_analysis_json(
                "extend_capability",
                "external_capability",
                Some("test fixture requires dynamic capability handling"),
                true,
                false,
                false,
                None,
                true,
                true,
                &["test model script calls dynamic capability tooling"],
            );
        }
        if tool_names.iter().any(|name| {
            matches!(
                *name,
                "write_file"
                    | "append_file"
                    | "apply_mutation"
                    | "preview_mutation"
                    | "apply_patch"
            )
        }) {
            let target_kind = if tool_names.iter().any(|name| matches!(*name, "run_command")) {
                "code"
            } else {
                "file"
            };
            return requirement_analysis_json(
                "modify_workspace",
                target_kind,
                Some("test fixture requires workspace mutation"),
                true,
                false,
                false,
                None,
                false,
                false,
                &["test model script calls workspace mutation tooling"],
            );
        }
        if tool_names
            .iter()
            .any(|name| matches!(*name, "web_research" | "web_search" | "web_open_page"))
        {
            return requirement_analysis_json(
                "research_external",
                "external_capability",
                Some("test fixture requires external research"),
                true,
                false,
                true,
                None,
                false,
                false,
                &["test model script calls web research tooling"],
            );
        }
        if tool_names.iter().any(|name| matches!(*name, "run_command")) {
            return requirement_analysis_json(
                "diagnose",
                "code",
                Some("test fixture requires command-backed diagnosis"),
                true,
                false,
                false,
                None,
                false,
                false,
                &["test model script calls command tooling"],
            );
        }
        if tool_names
            .iter()
            .any(|name| matches!(*name, "read_file" | "search_files" | "list_files"))
        {
            return requirement_analysis_json(
                "inspect",
                "project",
                Some("test fixture requires workspace inspection"),
                true,
                false,
                false,
                None,
                false,
                false,
                &["test model script calls read-only workspace tooling"],
            );
        }

        requirement_analysis_json(
            "answer",
            "concept",
            Some("test fixture direct answer"),
            false,
            false,
            false,
            None,
            false,
            false,
            &["test model script has no tool call"],
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn requirement_analysis_json(
        work_kind: &str,
        target_kind: &str,
        request_summary: Option<&str>,
        action_required: bool,
        depends_on_prior_context: bool,
        external_research_required: bool,
        artifact_kind: Option<&str>,
        capability_gap: bool,
        tool_draft_required: bool,
        evidence: &[&str],
    ) -> String {
        json!({
            "schema_version": 1,
            "request_summary": request_summary,
            "action_required": action_required,
            "no_modification_requested": false,
            "work_kind": work_kind,
            "depends_on_prior_context": depends_on_prior_context,
            "prior_context_reference": if depends_on_prior_context { Some("latest task plan") } else { None },
            "target_kind": target_kind,
            "target_refs": [],
            "artifact_kind": artifact_kind,
            "freshness_requirement": if external_research_required { "current" } else { "none" },
            "authority_requirement": if external_research_required { "official" } else { "none" },
            "external_research_required": external_research_required,
            "capability_requirements": [],
            "forbidden_capability_tags": [],
            "capability_gap": capability_gap,
            "capability_gap_reason": if capability_gap { request_summary } else { None },
            "skill_draft_required": false,
            "tool_draft_required": tool_draft_required,
            "risk_tags": [],
            "missing_information": [],
            "clarification": null,
            "confidence": 0.88,
            "evidence": evidence,
            "contradictions": [],
            "fallback_reason": null
        })
        .to_string()
    }

    fn requirement_analysis_with_missing_info_json(
        work_kind: &str,
        target_kind: &str,
        request_summary: Option<&str>,
        missing_information: &[&str],
        evidence: &[&str],
    ) -> String {
        json!({
            "schema_version": 1,
            "request_summary": request_summary,
            "action_required": true,
            "no_modification_requested": false,
            "work_kind": work_kind,
            "depends_on_prior_context": false,
            "prior_context_reference": null,
            "target_kind": target_kind,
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
            "missing_information": missing_information,
            "clarification": "Clarify the target before planning.",
            "needs_clarification": true,
            "clarification_reason": "Clarify the target before planning.",
            "needs_plan": false,
            "plan_reason": null,
            "confidence": 0.88,
            "evidence": evidence,
            "contradictions": [],
            "fallback_reason": null
        })
        .to_string()
    }

    fn ui_style_requirement_analysis_json(summary: &str) -> String {
        json!({
            "schema_version": 1,
            "request_summary": summary,
            "action_required": true,
            "no_modification_requested": false,
            "work_kind": "modify_workspace",
            "depends_on_prior_context": false,
            "prior_context_reference": null,
            "target_kind": "code",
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
            "risk_tags": ["read", "write"],
            "missing_information": [],
            "clarification": null,
            "clarification_decision": {
                "required": false,
                "kind": "none",
                "reason": null
            },
            "needs_clarification": false,
            "clarification_reason": null,
            "needs_plan": true,
            "plan_reason": "UI style change needs inspection, edit, and verification.",
            "discovery_first": true,
            "assumptions": [
                "Treat Google style as Material Design / Google product visual language."
            ],
            "discovery_targets": ["workflow designer UI route and components"],
            "confidence": 0.88,
            "evidence": ["request asks for a workspace UI style change"],
            "contradictions": [],
            "fallback_reason": null
        })
        .to_string()
    }

    fn spring_boot_requirement_analysis_json(summary: &str) -> String {
        json!({
            "schema_version": 1,
            "request_summary": summary,
            "action_required": true,
            "no_modification_requested": false,
            "work_kind": "modify_workspace",
            "depends_on_prior_context": false,
            "prior_context_reference": null,
            "target_kind": "project",
            "target_refs": [],
            "artifact_kind": null,
            "freshness_requirement": "current",
            "authority_requirement": "official",
            "external_research_required": true,
            "capability_requirements": [],
            "forbidden_capability_tags": [],
            "capability_gap": false,
            "capability_gap_reason": null,
            "skill_draft_required": false,
            "tool_draft_required": false,
            "risk_tags": ["read", "write", "network"],
            "missing_information": [],
            "clarification": null,
            "clarification_decision": {
                "required": false,
                "kind": "none",
                "reason": null
            },
            "needs_clarification": false,
            "clarification_reason": null,
            "needs_plan": true,
            "plan_reason": "Project initialization needs creation, lookup, and verification.",
            "discovery_first": true,
            "assumptions": ["Infer safe defaults during execution after inspecting the workspace and official metadata."],
            "discovery_targets": ["current workspace project location"],
            "confidence": 0.88,
            "evidence": ["request asks to initialize a Spring Boot project"],
            "contradictions": [],
            "fallback_reason": null
        })
        .to_string()
    }

    fn requirement_analysis_event(content: String) -> Vec<ModelEvent> {
        vec![ModelEvent::Done(completion(&content, "stop", Vec::new()))]
    }

    fn modify_requirement_analysis_event(summary: &str) -> Vec<ModelEvent> {
        requirement_analysis_event(requirement_analysis_json(
            "modify_workspace",
            "code",
            Some(summary),
            true,
            false,
            false,
            None,
            false,
            false,
            &["test explicitly routes request to workspace modification"],
        ))
    }

    fn inspect_requirement_analysis_event(summary: &str) -> Vec<ModelEvent> {
        requirement_analysis_event(requirement_analysis_json(
            "inspect",
            "project",
            Some(summary),
            true,
            false,
            false,
            None,
            false,
            false,
            &["test explicitly routes request to workspace inspection"],
        ))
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

    struct AgentTimeoutAfterIntentFallbackModel;

    #[async_trait]
    impl ModelProvider for AgentTimeoutAfterIntentFallbackModel {
        async fn stream_chat(
            &self,
            request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> opend_model::ModelResult<ModelEventStream> {
            if is_intent_compiler_request(&request) {
                return Ok(Box::pin(stream::iter(vec![Ok(ModelEvent::Done(
                    completion(
                        &requirement_analysis_json(
                            "modify_workspace",
                            "code",
                            Some("test fixture requires code modification"),
                            true,
                            false,
                            false,
                            None,
                            false,
                            false,
                            &["timeout model fixture is for agent-turn timeout"],
                        ),
                        "stop",
                        Vec::new(),
                    ),
                ))])));
            }
            Err(ModelError::Timeout)
        }
    }

    struct TimeoutThenAnswerModel {
        timed_out: Mutex<bool>,
    }

    #[async_trait]
    impl ModelProvider for TimeoutThenAnswerModel {
        async fn stream_chat(
            &self,
            request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> opend_model::ModelResult<ModelEventStream> {
            if is_intent_compiler_request(&request) {
                return Ok(Box::pin(stream::iter(vec![Ok(ModelEvent::Done(
                    completion(
                        &requirement_analysis_json(
                            "answer",
                            "concept",
                            Some("test fixture direct answer"),
                            false,
                            false,
                            false,
                            None,
                            false,
                            false,
                            &["timeout retry fixture is for agent turn"],
                        ),
                        "stop",
                        Vec::new(),
                    ),
                ))])));
            }
            let mut timed_out = self.timed_out.lock().unwrap();
            if !*timed_out {
                *timed_out = true;
                return Err(ModelError::Timeout);
            }
            Ok(Box::pin(stream::iter(vec![Ok(ModelEvent::Done(
                completion("Recovered after retry.", "stop", Vec::new()),
            ))])))
        }
    }

    struct IntentTimeoutThenAnswerModel;

    #[async_trait]
    impl ModelProvider for IntentTimeoutThenAnswerModel {
        async fn stream_chat(
            &self,
            request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> opend_model::ModelResult<ModelEventStream> {
            if is_intent_compiler_request(&request) {
                return Err(ModelError::Timeout);
            }
            Ok(Box::pin(stream::iter(vec![Ok(ModelEvent::Done(
                completion("已根据网页证据整理近期招聘信息。", "stop", Vec::new()),
            ))])))
        }
    }

    struct RequirementAnalysisThenReleaseAnswerModel;

    #[async_trait]
    impl ModelProvider for RequirementAnalysisThenReleaseAnswerModel {
        async fn stream_chat(
            &self,
            request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> opend_model::ModelResult<ModelEventStream> {
            if is_intent_compiler_request(&request) {
                return Ok(Box::pin(stream::iter(vec![Ok(ModelEvent::Done(
                    completion(
                        &requirement_analysis_json(
                            "research_external",
                            "external_capability",
                            Some("latest released song"),
                            true,
                            false,
                            true,
                            None,
                            false,
                            false,
                            &["latest released item requires external evidence"],
                        ),
                        "stop",
                        Vec::new(),
                    ),
                ))])));
            }
            Ok(Box::pin(stream::iter(vec![Ok(ModelEvent::Done(
                completion(
                    "The retrieved source reports release evidence for the requested latest item.",
                    "stop",
                    Vec::new(),
                ),
            ))])))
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

    struct AgentCancelledAfterIntentFallbackModel;

    #[async_trait]
    impl ModelProvider for AgentCancelledAfterIntentFallbackModel {
        async fn stream_chat(
            &self,
            request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> opend_model::ModelResult<ModelEventStream> {
            if is_intent_compiler_request(&request) {
                return Ok(Box::pin(stream::iter(vec![Ok(ModelEvent::Done(
                    completion(
                        &requirement_analysis_json(
                            "diagnose",
                            "project",
                            Some("analyze code and search docs without changing code"),
                            true,
                            false,
                            false,
                            None,
                            false,
                            false,
                            &["cancel model fixture is for read-only orchestration cancellation"],
                        ),
                        "stop",
                        Vec::new(),
                    ),
                ))])));
            }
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
                        plan.status = match payload.status {
                            TaskRunStatus::Completed => TaskPlanLifecycleStatus::Done,
                            TaskRunStatus::Failed => TaskPlanLifecycleStatus::Failed,
                            TaskRunStatus::Cancelled => {
                                for step in plan.steps.iter_mut().filter(|step| {
                                    matches!(
                                        step.status,
                                        TaskPlanStatus::Pending | TaskPlanStatus::Running
                                    )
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
    async fn event_budget_bounds_artifact_ref_previews_and_diagnostics() {
        let store = MockSessionStore::default();
        let session_id = SessionId::from("session-1");
        let budget = EventBudgetConfig::default();
        let large_preview = "p".repeat(EVENT_PREVIEW_LIMIT + 1024);
        let reference = ArtifactRef::new(
            "opend-artifact://session/session-1/presentation",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            42,
            "presentation",
            Some(large_preview),
            Some("generated_tool".to_owned()),
            Some("trusted".to_owned()),
        );
        let mut result = EngineResult::ok("done")
            .with_data(json!({ "artifact_ref": reference.clone() }))
            .with_artifact(EngineArtifact::ArtifactRef { reference })
            .with_diagnostics(json!({
                "debug": "d".repeat(EVENT_INLINE_STRING_LIMIT + 1),
            }));

        budget_engine_result(&store, &session_id, &mut result, &budget)
            .await
            .unwrap();

        let data_preview = result.data["artifact_ref"]["preview"].as_str().unwrap();
        assert!(data_preview.len() <= EVENT_PREVIEW_LIMIT + 20);
        assert!(result.data["artifact_ref"].get("preview_ref").is_none());

        let typed_preview = result
            .artifacts
            .iter()
            .find_map(|artifact| match artifact {
                EngineArtifact::ArtifactRef { reference } => reference.preview.as_deref(),
                _ => None,
            })
            .unwrap();
        assert!(typed_preview.len() <= EVENT_PREVIEW_LIMIT + 20);

        assert!(result.diagnostics.get("debug").is_none());
        assert!(result.diagnostics["debug_ref"]["uri"]
            .as_str()
            .is_some_and(|uri| uri.starts_with("opend-artifact://session/session-1/")));
        assert!(result.diagnostics["debug_preview"]
            .as_str()
            .is_some_and(|preview| preview.len() <= EVENT_PREVIEW_LIMIT + 20));
        assert_eq!(store.artifacts.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn event_budget_adds_content_ref_for_large_web_open_text() {
        for (tool, source_state) in [
            ("web_source_open", "fetched"),
            ("search_open_source", "fetched"),
            ("web_open_page_browser", "browser_fetched"),
            ("search_browser_open_source", "browser_fetched"),
        ] {
            let store = MockSessionStore::default();
            let session_id = SessionId::from(format!("session-{tool}"));
            let budget = EventBudgetConfig {
                inline_string_threshold_bytes: 32,
                argument_delta_threshold_bytes: 4,
                preview_bytes: 8,
                event_jsonl_max_bytes: 128,
            };
            let mut result = EngineResult::ok("opened source").with_data(json!({
                "tool": tool,
                "source_type": "web_page",
                "source_state": source_state,
                "trust": "untrusted_web_source",
                "url": "https://example.com/large",
                "text": "0123456789".repeat(8)
            }));

            budget_engine_result(&store, &session_id, &mut result, &budget)
                .await
                .unwrap();

            assert!(result.data.get("text").is_none(), "{tool}");
            assert_eq!(result.data["text_preview"], result.data["content_preview"]);
            assert_eq!(
                result.data["text_ref"]["uri"], result.data["content_ref"]["uri"],
                "{tool}"
            );
            assert_eq!(result.data["content_ref"]["origin"], tool);
            assert_eq!(result.data["content_ref"]["trust"], "untrusted_web_source");
            assert_eq!(store.artifacts.lock().unwrap().len(), 1, "{tool}");
        }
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
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: vec![capability_tag::PROJECT_READ.to_owned()],
                engine_id: None,
            }]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            assert_eq!(call.name, "read_file");
            EngineResult::ok("file contents")
        }
    }

    struct FailingReadTools;

    #[async_trait]
    impl ToolRegistry for FailingReadTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![EngineActionDefinition {
                name: "read_file".to_owned(),
                description: "Read a file".to_owned(),
                input_schema: json!({"type": "object"}),
                permission_level: opend_protocol::PermissionLevel::Read,
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: Vec::new(),
                engine_id: None,
            }]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            assert_eq!(call.name, "read_file");
            EngineResult::fail("simulated read failure")
        }
    }

    struct WebSearchTools;

    #[async_trait]
    impl ToolRegistry for WebSearchTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![EngineActionDefinition {
                name: "web_research".to_owned(),
                description: "Research the web".to_owned(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "task": {"type": "string"},
                        "query": {"type": "string"},
                        "max_sources": {"type": "integer"},
                        "max_pages": {"type": "integer"}
                    },
                    "required": ["task"]
                }),
                permission_level: opend_protocol::PermissionLevel::Read,
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: vec![opend_protocol::capability_tag::WEB_SEARCH.to_owned()],
                engine_id: None,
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
                ],
                "data_engine": {
                    "applied": true,
                    "action": "data.refine"
                },
                "data_packet": {
                    "input_kind": "research_result",
                    "source_refs": [{
                        "source_id": "S1",
                        "uri": "https://example.com",
                        "source_type": "web_page",
                        "trust": "untrusted_web",
                        "source_state": "fetched"
                    }],
                    "citations": [{"source_id": "S1"}],
                    "evidence": [{"source_id": "S1"}],
                    "truncated": false
                }
            }))
        }
    }

    struct CountingWebSearchTools {
        calls: Arc<Mutex<Vec<Value>>>,
    }

    #[async_trait]
    impl ToolRegistry for CountingWebSearchTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            WebSearchTools.list_tools()
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            assert_eq!(call.name, "web_research");
            self.calls.lock().unwrap().push(call.arguments.clone());
            EngineResult::ok(
                "web research selected 1 source(s), 1 evidence item(s), stop_reason=completed",
            )
            .with_data(json!({
                "tool": "web_research",
                "sources": [
                    {
                        "source_id": "S1",
                        "title": "official commercial terms",
                        "url": "https://example.com/commercial",
                        "source_state": "fetched",
                        "freshness": "verified",
                        "evidence": [{"kind": "quote", "text": "commercial evidence"}]
                    }
                ],
                "data_engine": {
                    "applied": true,
                    "action": "data.refine"
                },
                "data_packet": {
                    "input_kind": "research_result",
                    "source_refs": [{
                        "source_id": "S1",
                        "uri": "https://example.com/commercial",
                        "source_type": "web_page",
                        "trust": "untrusted_web",
                        "source_state": "fetched"
                    }],
                    "citations": [{"source_id": "S1"}],
                    "evidence": [{"source_id": "S1"}],
                    "truncated": false
                }
            }))
        }
    }

    struct FreshnessLimitedWebSearchTools {
        calls: Arc<Mutex<Vec<Value>>>,
    }

    #[async_trait]
    impl ToolRegistry for FreshnessLimitedWebSearchTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            WebSearchTools.list_tools()
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            assert_eq!(call.name, "web_research");
            self.calls.lock().unwrap().push(call.arguments.clone());
            EngineResult::ok(
                "web research selected 1 source(s): fetched=1, candidate_only=0, stale=0, failed=1, freshness=unverified, evidence item(s)=1, stop_reason=partial_success.",
            )
            .with_data(json!({
                "tool": "web_research",
                "error_kind": "partial_success",
                "partial_success": true,
                "sources": [
                    {
                        "source_id": "S1",
                        "title": "official release note",
                        "url": "https://example.com/release",
                        "source_state": "fetched",
                        "freshness": "unverified",
                        "signals": ["freshness_unverified", "requires_freshness_disclosure"],
                        "needs_verification": false,
                        "evidence": [{"kind": "quote", "text": "release evidence"}]
                    }
                ],
                "failures": [
                    {
                        "error_kind": "freshness_unverified",
                        "message": "freshness hint was requested but no freshness-capable provider verified recency"
                    }
                ],
                "telemetry": {
                    "stop_reason": "partial_success"
                },
                "data_engine": {
                    "applied": true,
                    "action": "data.refine"
                },
                "data_packet": {
                    "input_kind": "research_result",
                    "source_refs": [{
                        "source_id": "S1",
                        "uri": "https://example.com/release",
                        "source_type": "web_page",
                        "trust": "untrusted_web",
                        "source_state": "fetched"
                    }],
                    "citations": [{"source_id": "S1"}],
                    "evidence": [{"source_id": "S1"}],
                    "truncated": false
                }
            }))
        }
    }

    struct FailingWebSearchTools {
        calls: Arc<Mutex<Vec<Value>>>,
    }

    #[async_trait]
    impl ToolRegistry for FailingWebSearchTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            WebSearchTools.list_tools()
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            assert_eq!(call.name, "web_research");
            self.calls.lock().unwrap().push(call.arguments.clone());
            EngineResult::fail("all enabled general search providers failed").with_data(json!({
                "tool": "web_research",
                "error_kind": "all_providers_failed",
                "telemetry": {
                    "stop_reason": "all_providers_failed"
                }
            }))
        }
    }

    struct FetchOnlyWebTools {
        calls: Arc<Mutex<Vec<Value>>>,
    }

    #[async_trait]
    impl ToolRegistry for FetchOnlyWebTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![EngineActionDefinition {
                name: "web_fetch_evidence".to_owned(),
                description: "Read-only web evidence fetch".to_owned(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "query": {"type": "string"}
                    },
                    "required": ["query"]
                }),
                permission_level: opend_protocol::PermissionLevel::Read,
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: vec![opend_protocol::capability_tag::WEB_FETCH.to_owned()],
                engine_id: None,
            }]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            assert_eq!(call.name, "web_fetch_evidence");
            self.calls.lock().unwrap().push(call.arguments.clone());
            EngineResult::fail(
                "general search provider is not configured; direct fetch needs a URL",
            )
            .with_data(json!({
                "tool": "web_fetch_evidence",
                "error_kind": "provider_limitation"
            }))
        }
    }

    struct UnavailableWebWithLocalSearchTools {
        calls: Arc<Mutex<Vec<Value>>>,
    }

    #[async_trait]
    impl ToolRegistry for UnavailableWebWithLocalSearchTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![
                EngineActionDefinition {
                    name: "web_research".to_owned(),
                    description: "Unavailable broad web research".to_owned(),
                    input_schema: json!({
                        "type": "object",
                        "properties": {
                            "task": {"type": "string"},
                            "max_sources": {"type": "integer"}
                        },
                        "required": ["task"]
                    }),
                    permission_level: opend_protocol::PermissionLevel::Read,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: Vec::new(),
                    capability_tags: vec![
                        opend_protocol::capability_tag::WEB_SEARCH.to_owned(),
                        opend_protocol::capability_tag::WEB_SEARCH_UNAVAILABLE.to_owned(),
                    ],
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "search_local_index".to_owned(),
                    description: "Local index search".to_owned(),
                    input_schema: json!({
                        "type": "object",
                        "properties": {
                            "query": {"type": "string"},
                            "max_results": {"type": "integer"}
                        },
                        "required": ["query"]
                    }),
                    permission_level: opend_protocol::PermissionLevel::Read,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: Vec::new(),
                    capability_tags: vec![
                        opend_protocol::capability_tag::PROJECT_READ.to_owned(),
                        opend_protocol::capability_tag::SEARCH_LOCAL.to_owned(),
                    ],
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "web_open_page".to_owned(),
                    description: "URL-only page fetch".to_owned(),
                    input_schema: json!({
                        "type": "object",
                        "properties": {
                            "url": {"type": "string"}
                        },
                        "required": ["url"]
                    }),
                    permission_level: opend_protocol::PermissionLevel::Read,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: Vec::new(),
                    capability_tags: vec![opend_protocol::capability_tag::WEB_FETCH.to_owned()],
                    engine_id: None,
                },
            ]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            self.calls.lock().unwrap().push(call.arguments.clone());
            match call.name.as_str() {
                "web_research" => EngineResult::fail(
                    "no general web search provider is configured",
                )
                .with_data(json!({
                    "tool": "web_research",
                    "error_kind": "no_general_provider_configured",
                    "failures": [{
                        "error_kind": "no_general_provider_configured",
                        "message": "no general web search provider is configured"
                    }],
                    "telemetry": {
                        "stop_reason": "no_general_provider_configured"
                    }
                })),
                "search_local_index" => EngineResult::blocked(
                    "local index found no matching local sources for the query",
                )
                .with_data(json!({
                    "tool": "search_local_index",
                    "error_kind": "no_matching_local_sources",
                    "sources": [],
                    "telemetry": {
                        "returned_sources": 0,
                        "indexed_sources": 0
                    }
                })),
                other => panic!("unexpected tool call: {other}"),
            }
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
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: Vec::new(),
                engine_id: None,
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
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: Vec::new(),
                engine_id: None,
            }]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            assert_eq!(call.name, "write_file");
            let path = call
                .arguments
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("src/main.rs")
                .to_owned();
            EngineResult::ok("wrote file")
                .with_data(json!({"path": path}))
                .with_file_change(FileChange {
                    id: ChangeId::from("change-1"),
                    path,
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
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: Vec::new(),
                    capability_tags: Vec::new(),
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "append_file".to_owned(),
                    description: "Append to a file".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Write,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: Vec::new(),
                    capability_tags: Vec::new(),
                    engine_id: None,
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
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: Vec::new(),
                engine_id: None,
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
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: vec![EngineActionSideEffect::Read],
                    capability_tags: vec![capability_tag::PROJECT_READ.to_owned()],
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "write_file".to_owned(),
                    description: "Write a file".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Write,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: vec![EngineActionSideEffect::Write],
                    capability_tags: vec![capability_tag::PROJECT_WRITE.to_owned()],
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "run_command".to_owned(),
                    description: "Run a command".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Execute,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: vec![EngineActionSideEffect::Execute],
                    capability_tags: vec![capability_tag::COMMAND_EXECUTE.to_owned()],
                    engine_id: None,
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
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: vec![EngineActionSideEffect::Read],
                    capability_tags: vec![capability_tag::PROJECT_READ.to_owned()],
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "search_files".to_owned(),
                    description: "Search files".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Read,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: vec![EngineActionSideEffect::Read],
                    capability_tags: vec![capability_tag::PROJECT_READ.to_owned()],
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "web_research".to_owned(),
                    description: "Research the web".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Read,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: vec![EngineActionSideEffect::Read],
                    capability_tags: vec![
                        capability_tag::WEB_SEARCH.to_owned(),
                        capability_tag::WEB_FETCH.to_owned(),
                    ],
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "preview_mutation".to_owned(),
                    description: "Preview a mutation".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Write,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: vec![EngineActionSideEffect::Read],
                    capability_tags: vec![capability_tag::PROJECT_WRITE_PREVIEW.to_owned()],
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "apply_mutation".to_owned(),
                    description: "Apply a mutation".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Write,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: vec![EngineActionSideEffect::Write],
                    capability_tags: vec![capability_tag::PROJECT_WRITE.to_owned()],
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "run_command".to_owned(),
                    description: "Run a command".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Execute,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: vec![EngineActionSideEffect::Execute],
                    capability_tags: vec![capability_tag::COMMAND_EXECUTE.to_owned()],
                    engine_id: None,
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
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: Vec::new(),
                    capability_tags: Vec::new(),
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "write_file".to_owned(),
                    description: "Write a file".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Write,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: Vec::new(),
                    capability_tags: Vec::new(),
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "run_command".to_owned(),
                    description: "Run hook".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Execute,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: Vec::new(),
                    capability_tags: Vec::new(),
                    engine_id: None,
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
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: Vec::new(),
                engine_id: None,
            }]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            assert_eq!(call.name, "run_command");
            self.calls.lock().unwrap().push(call);
            EngineResult::ok("10.0.0")
        }
    }

    struct ReadFileTools {
        calls: Arc<Mutex<Vec<EngineCall>>>,
    }

    #[async_trait]
    impl ToolRegistry for ReadFileTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![EngineActionDefinition {
                name: "read_file".to_owned(),
                description: "Read a file".to_owned(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "path": {"type": "string"}
                    },
                    "required": ["path"]
                }),
                permission_level: opend_protocol::PermissionLevel::Read,
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: vec![opend_protocol::capability_tag::PROJECT_READ.to_owned()],
                engine_id: None,
            }]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            assert_eq!(call.name, "read_file");
            self.calls.lock().unwrap().push(call);
            EngineResult::ok("README contents")
        }
    }

    struct InvalidThenValidMutationTools {
        calls: Arc<Mutex<Vec<EngineCall>>>,
    }

    #[async_trait]
    impl ToolRegistry for InvalidThenValidMutationTools {
        fn list_tools(&self) -> Vec<EngineActionDefinition> {
            vec![EngineActionDefinition {
                name: "apply_mutation".to_owned(),
                description: "Apply a mutation".to_owned(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "path": {"type": "string"},
                        "kind": {"type": "string"},
                        "patch": {"type": "string"},
                        "content": {"type": "string"},
                        "old_text": {"type": "string"},
                        "new_text": {"type": "string"},
                        "expected_hash": {"type": "string"}
                    },
                    "required": ["path", "kind"]
                }),
                permission_level: opend_protocol::PermissionLevel::Write,
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: vec![opend_protocol::capability_tag::PROJECT_WRITE.to_owned()],
                engine_id: None,
            }]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            self.calls.lock().unwrap().push(call.clone());
            if call.arguments.get("kind").and_then(Value::as_str).is_none() {
                return EngineResult::fail("invalid mutation request: missing field `kind`")
                    .with_data(json!({"error_kind": "invalid_input"}));
            }
            if call.arguments.get("kind").and_then(Value::as_str) == Some("patch")
                && call
                    .arguments
                    .get("patch")
                    .and_then(Value::as_str)
                    .is_none()
            {
                return EngineResult::fail(
                    "invalid mutation request: missing field `patch` for patch mutation",
                )
                .with_data(json!({"error_kind": "invalid_input"}));
            }
            EngineResult::ok("applied").with_file_change(FileChange {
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
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: Vec::new(),
                    capability_tags: Vec::new(),
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "tool_discovery_analysis".to_owned(),
                    description: "Analyze tools".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Read,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: Vec::new(),
                    capability_tags: vec![
                        opend_protocol::capability_tag::PLUGIN_CALL.to_owned(),
                        opend_protocol::capability_tag::TOOL_DYNAMIC_MANAGE.to_owned(),
                    ],
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "tool_factory_install".to_owned(),
                    description: "Install a generated tool".to_owned(),
                    input_schema: json!({
                        "type": "object",
                        "properties": {
                            "confirmed_capability_gap": {"type": "boolean"}
                        }
                    }),
                    permission_level: opend_protocol::PermissionLevel::Execute,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: Vec::new(),
                    capability_tags: vec![
                        opend_protocol::capability_tag::PLUGIN_CALL.to_owned(),
                        opend_protocol::capability_tag::TOOL_DYNAMIC_MANAGE.to_owned(),
                    ],
                    engine_id: None,
                },
                EngineActionDefinition {
                    name: "tool_registry_invoke".to_owned(),
                    description: "Invoke a generated tool".to_owned(),
                    input_schema: json!({"type": "object"}),
                    permission_level: opend_protocol::PermissionLevel::Execute,
                    output_schema: serde_json::json!({"type": "object"}),
                    visibility: opend_protocol::EngineActionVisibility::User,
                    side_effects: Vec::new(),
                    capability_tags: vec![
                        opend_protocol::capability_tag::PLUGIN_CALL.to_owned(),
                        opend_protocol::capability_tag::TOOL_DYNAMIC_MANAGE.to_owned(),
                    ],
                    engine_id: None,
                },
            ]
        }

        async fn execute(&self, _ctx: EngineContext, call: EngineCall) -> EngineResult {
            if call.name == "read_file" {
                return EngineResult::fail("no target file was provided");
            }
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
        let baseline = compile_task("update src/main.rs to log startup details");
        let tools = vec![EngineActionDefinition {
            name: "read_file".to_owned(),
            description: "Read a file".to_owned(),
            input_schema: json!({"type": "object"}),
            permission_level: PermissionLevel::Read,
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
        }];
        let dynamic_policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };
        let input = IntentCompilerInput {
            user_request: "update src/main.rs to log startup details",
            conversation_context: None,
            run_mode: Some("auto"),
            baseline: &baseline,
            tools: &tools,
            dynamic_policy: &dynamic_policy,
            requirement_input_packet: None,
        };
        let gateway = Arc::new(RecordingGateway {
            runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                r#"{"primary_goal":"modify","requested_artifact":"workspace file","capability_gap":false,"needs_web_research":false,"needs_skill_draft":false,"needs_tool_draft":false,"allow_dynamic_tool_requested":false,"confidence":0.90,"evidence":["user asked to update a workspace file"],"next_action":"modify_workspace"}"#,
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
        approve_dynamic_tool_plan(&session_store, "implement a small code change");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        r#"{"primary_goal":"modify","requested_artifact":"workspace file","capability_gap":false,"needs_web_research":false,"needs_skill_draft":false,"needs_tool_draft":false,"allow_dynamic_tool_requested":false,"confidence":0.9,"evidence":["user asked to update a workspace file"],"next_action":"modify_workspace"}"#,
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "Blocked: no target file was provided.",
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "Blocked: no target file was provided.",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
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

        assert_eq!(outcome.finish_reason.as_deref(), Some("missing_evidence"));
        assert!(outcome.message.is_none());

        let agent_request = requests
            .lock()
            .unwrap()
            .iter()
            .find(|request| !request.tools.is_empty())
            .cloned()
            .unwrap();
        let tool_names = agent_request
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
                        &requirement_analysis_json(
                            "generate_artifact",
                            "document",
                            Some("continue the editable Word document task"),
                            true,
                            true,
                            false,
                            Some("document"),
                            false,
                            false,
                            &["current request explicitly asks to continue the prior document task"],
                        ),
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
        assert!(plan_prompt.contains(
            "Latest user message: Create an editable Word document about network security"
        ));
    }

    #[tokio::test]
    async fn bare_continue_after_cancelled_plan_requires_model_requirement_analysis() {
        let session_store = Arc::new(MockSessionStore::default());
        seed_cancelled_document_history(&session_store);
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_tools(
            vec![
                vec![ModelEvent::Done(completion(
                    "not parseable requirement analysis",
                    "stop",
                    Vec::new(),
                ))],
                vec![ModelEvent::Done(completion(
                    "not a parseable task plan",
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
            Some("requirement_analysis_failed")
        );
        assert!(outcome.message.is_none());
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        let plan = persisted.plan.expect("existing cancelled plan remains");
        assert_eq!(plan.run_id.as_ref().map(|id| id.as_str()), Some("old-run"));
        assert_eq!(plan.status, TaskPlanLifecycleStatus::Cancelled);
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(!event_types.contains(&RuntimeEventType::TaskPlanCreated));
        assert!(!event_types.contains(&RuntimeEventType::PlanApprovalRequested));
    }

    #[tokio::test]
    async fn model_requirement_analysis_routes_bare_continue_from_prior_goal() {
        let session_store = Arc::new(MockSessionStore::default());
        seed_cancelled_document_history(&session_store);
        let transport = Arc::new(CapturingTransport::default());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        &requirement_analysis_json(
                            "generate_artifact",
                            "document",
                            Some("continue the editable Word document task"),
                            true,
                            true,
                            false,
                            Some("document"),
                            false,
                            false,
                            &["current request depends on the latest cancelled document plan"],
                        ),
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        r#"{"goal":"Create an editable Word document about network security","summary":"Continue the stopped document work as a fresh approval plan.","steps":["Review source material for the network security document","Outline the network security guide","Draft the editable Word document","Review formatting and completeness"]}"#,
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
        assert_eq!(requests.len(), 2);
        let prompt = requests[1]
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
                    modify_requirement_analysis_event("implement a small code change"),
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
                    .is_some_and(|error| error.contains("not eligible"))
        }));
    }

    #[tokio::test]
    async fn run_agent_exposes_and_executes_dynamic_install_only_for_extend() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        approve_dynamic_tool_plan(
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
        let agent_request = requests
            .lock()
            .unwrap()
            .iter()
            .find(|request| !request.tools.is_empty())
            .cloned()
            .unwrap();
        let tool_names = agent_request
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
        let install_call = transport
            .events
            .lock()
            .unwrap()
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::EngineCallStarted(payload)
                    if payload.engine_call.name == "tool_factory_install" =>
                {
                    Some(payload.engine_call.clone())
                }
                _ => None,
            })
            .expect("install call");
        assert_eq!(install_call.arguments["confirmed_capability_gap"], true);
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
            transport.clone(),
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
        let events = transport.events.lock().unwrap();
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::RunActivity(payload)
                if payload.kind == RunActivityKind::FinalResponse
                    && payload.status == RunActivityStatus::Blocked
                    && payload.title == "Capability gap reported"
                    && payload.detail.as_deref() == Some("research_and_draft_cold_path")
        )));
    }

    #[tokio::test]
    async fn run_agent_performs_web_research_for_extend_cold_path_when_available() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let request = "create a realistic basketball dunk video with current references";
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
    async fn run_agent_performs_web_research_when_requirement_analysis_requests_external_research()
    {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let request = "帮我看下某厂商 coding service 的官方计费方式";
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        &requirement_analysis_json(
                            "research_external",
                            "external_capability",
                            Some("official coding service billing"),
                            true,
                            false,
                            true,
                            None,
                            false,
                            false,
                            &["current official pricing requires external evidence"],
                        ),
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "已根据网页证据整理价格信息。",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: Arc::new(Mutex::new(Vec::new())),
            }),
            session_store.clone(),
            Arc::new(CountingWebSearchTools {
                calls: calls.clone(),
            }),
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

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert_eq!(calls.lock().unwrap()[0]["task"], json!(request));
        let events = transport.events.lock().unwrap();
        assert!(
            !non_activity_event_types(&events).contains(&RuntimeEventType::TaskPlanCreated),
            "fresh read-only web evidence must not require plan approval"
        );
        let saw_web_result = events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::EngineCallFinished(payload)
                    if payload.result.is_success()
                        && payload.result.output_text().contains("web research selected")
            )
        });
        assert!(saw_web_result);
    }

    #[tokio::test]
    async fn run_agent_does_not_block_when_web_research_has_sources_with_freshness_limitation() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let request = "look up the latest released song";
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RequirementAnalysisThenReleaseAnswerModel),
            session_store,
            Arc::new(FreshnessLimitedWebSearchTools {
                calls: calls.clone(),
            }),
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

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        assert_eq!(calls.lock().unwrap().len(), 1);
        let content = outcome
            .message
            .as_ref()
            .and_then(|message| message.content.as_deref())
            .unwrap_or_default();
        assert!(content.contains("Freshness limitation:"));
        assert!(content.contains("The retrieved source reports release evidence"));
        assert!(!content.contains("Web research is unavailable"));
        let events = transport.events.lock().unwrap();
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::EngineCallFinished(payload)
                    if payload.result.is_success()
                        && payload.result.data_value()["error_kind"] == json!("partial_success")
            )
        }));
        assert!(!events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::RunActivity(payload)
                    if payload.kind == RunActivityKind::FinalResponse
                        && payload.status == RunActivityStatus::Blocked
                        && payload.title == "Web research unavailable"
            )
        }));
    }

    #[tokio::test]
    async fn run_agent_blocks_when_requirement_analysis_times_out_without_guessing_route() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let request = "帮我看下某公司最近招聘信息";
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(IntentTimeoutThenAnswerModel),
            session_store,
            Arc::new(CountingWebSearchTools {
                calls: calls.clone(),
            }),
            Arc::new(AllowPermissions),
            transport,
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

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("requirement_analysis_failed")
        );
        assert!(!outcome.interrupted);
        assert!(outcome.message.is_none());
        assert_eq!(calls.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn failed_requirement_analysis_blocks_plain_chat_without_guessing_text() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![
                vec![ModelEvent::Done(completion(
                    "not parseable requirement analysis",
                    "stop",
                    Vec::new(),
                ))],
                vec![ModelEvent::Done(completion(
                    "not parseable requirement analysis",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "你几岁了？".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("requirement_analysis_failed")
        );
        assert!(outcome.message.is_none());
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(event_types.contains(&RuntimeEventType::TaskRunStatusChanged));
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::RunActivity(payload)
                    if payload.status == RunActivityStatus::Blocked
                        && payload.detail.as_deref() == Some("requirement_analysis_failed")
            )
        }));
    }

    #[tokio::test]
    async fn successful_requirement_analysis_allows_plain_chat_direct_answer() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![
                vec![ModelEvent::Done(completion(
                    &requirement_analysis_json(
                        "answer",
                        "concept",
                        Some("plain conversational answer"),
                        false,
                        false,
                        false,
                        None,
                        false,
                        false,
                        &["model classified current request as direct answer"],
                    ),
                    "stop",
                    Vec::new(),
                ))],
                vec![ModelEvent::Done(completion(
                    "我没有年龄。",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "你几岁了？".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        assert_eq!(
            outcome.message.and_then(|message| message.content),
            Some("我没有年龄。".to_owned())
        );
        let events = transport.events.lock().unwrap();
        assert!(!events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::RunActivity(payload)
                    if payload.status == RunActivityStatus::Blocked
                        && payload.detail.as_deref() == Some("requirement_analysis_failed")
            )
        }));
    }

    #[tokio::test]
    async fn run_agent_uses_fresh_web_route_when_requirement_analysis_requests_current_public_inventory(
    ) {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let request = "现在最新的大模型都有哪些？";
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        &requirement_analysis_json(
                            "research_external",
                            "external_capability",
                            Some("current public inventory"),
                            true,
                            false,
                            true,
                            None,
                            false,
                            false,
                            &["current public inventory requires external evidence"],
                        ),
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "Collected current public inventory evidence.",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: Arc::new(Mutex::new(Vec::new())),
            }),
            session_store,
            Arc::new(CountingWebSearchTools {
                calls: calls.clone(),
            }),
            Arc::new(AllowPermissions),
            transport,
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

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        assert!(!outcome.interrupted);
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert_eq!(calls.lock().unwrap()[0]["task"], json!(request));
    }

    #[tokio::test]
    async fn run_agent_attempts_registered_web_fetch_before_reporting_provider_blocker() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let request = "look up the latest official pricing";
        let calls = Arc::new(Mutex::new(Vec::new()));
        let model_requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        &requirement_analysis_json(
                            "research_external",
                            "external_capability",
                            Some("latest official pricing"),
                            true,
                            false,
                            true,
                            None,
                            false,
                            false,
                            &["latest official pricing requires external evidence"],
                        ),
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "Blocked: general search provider is not configured, and direct fetch requires a URL.",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: model_requests.clone(),
            }),
            session_store,
            Arc::new(FetchOnlyWebTools {
                calls: calls.clone(),
            }),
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

        assert_eq!(outcome.finish_reason.as_deref(), Some("web_research"));
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert_eq!(calls.lock().unwrap()[0]["query"], json!(request));
        let events = transport.events.lock().unwrap();
        assert!(
            !non_activity_event_types(&events).contains(&RuntimeEventType::TaskPlanCreated),
            "fresh read-only provider limitation must be reported without plan approval"
        );
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::EngineCallFinished(payload)
                    if payload.result.is_failure()
                        && payload.result.data_value()["error_kind"] == json!("provider_limitation")
            )
        }));
        let content = outcome
            .message
            .as_ref()
            .and_then(|message| message.content.as_deref())
            .unwrap_or_default();
        assert!(content.contains("general search provider is not configured"));
        assert_eq!(model_requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn run_agent_uses_unavailable_broad_web_search_for_provider_diagnostics() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let request = "look up the latest official pricing";
        let calls = Arc::new(Mutex::new(Vec::new()));
        let model_requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                    &requirement_analysis_json(
                        "research_external",
                        "external_capability",
                        Some("latest official pricing"),
                        true,
                        false,
                        true,
                        None,
                        false,
                        false,
                        &["latest official pricing requires external evidence"],
                    ),
                    "stop",
                    Vec::new(),
                ))]]),
                requests: model_requests.clone(),
            }),
            session_store,
            Arc::new(UnavailableWebWithLocalSearchTools {
                calls: calls.clone(),
            }),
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

        assert_eq!(outcome.finish_reason.as_deref(), Some("web_research"));
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert_eq!(calls.lock().unwrap()[0]["task"], json!(request));
        assert_eq!(calls.lock().unwrap()[0]["max_sources"], json!(5));
        assert_eq!(model_requests.lock().unwrap().len(), 1);
        let content = outcome
            .message
            .as_ref()
            .and_then(|message| message.content.as_deref())
            .unwrap_or_default();
        assert!(content.contains("no general web search provider is configured"));
        assert!(content.contains("no_general_provider_configured"));
        assert!(!content.contains("no read-only web evidence capability is registered"));
        let events = transport.events.lock().unwrap();
        assert!(
            !non_activity_event_types(&events).contains(&RuntimeEventType::TaskPlanCreated),
            "fresh read-only provider diagnostics must not require plan approval"
        );
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::EngineCallFinished(payload)
                    if payload.result.is_failure()
                        && payload.result.data_value()["tool"] == json!("web_research")
                        && payload.result.data_value()["error_kind"]
                            == json!("no_general_provider_configured")
            )
        }));
    }

    #[tokio::test]
    async fn run_agent_reports_web_research_failure_without_second_model_round() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let request = "look up the latest released song";
        let calls = Arc::new(Mutex::new(Vec::new()));
        let model_requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![vec![ModelEvent::Done(completion(
                    &requirement_analysis_json(
                        "research_external",
                        "external_capability",
                        Some("latest released song"),
                        true,
                        false,
                        true,
                        None,
                        false,
                        false,
                        &["latest released item requires external evidence"],
                    ),
                    "stop",
                    Vec::new(),
                ))]]),
                requests: model_requests.clone(),
            }),
            session_store,
            Arc::new(FailingWebSearchTools {
                calls: calls.clone(),
            }),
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

        assert_eq!(outcome.finish_reason.as_deref(), Some("web_research"));
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert_eq!(model_requests.lock().unwrap().len(), 1);
        let content = outcome
            .message
            .as_ref()
            .and_then(|message| message.content.as_deref())
            .unwrap_or_default();
        assert!(content.contains("Web research is unavailable"));
        assert!(content.contains("all enabled general search providers failed"));
        assert!(!content.contains("Capability gap detected"));
        assert!(!content.contains("Available options"));
        let events = transport.events.lock().unwrap();
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::RunActivity(payload)
                    if payload.kind == RunActivityKind::FinalResponse
                        && payload.status == RunActivityStatus::Blocked
                        && payload.title == "Web research unavailable"
            )
        }));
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
                    modify_requirement_analysis_event("implement a small code change"),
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

        assert_eq!(outcome.finish_reason.as_deref(), Some("missing_evidence"));
        let requests = requests.lock().unwrap();
        let agent_requests = requests
            .iter()
            .filter(|request| !is_intent_compiler_request(request))
            .collect::<Vec<_>>();
        assert_eq!(agent_requests.len(), 2);
        assert_eq!(agent_requests[0].tool_choice, ToolChoice::Required);
        assert_eq!(agent_requests[1].tool_choice, ToolChoice::Required);
        let events = transport.events.lock().unwrap();
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::AgentStatus(payload)
                    if payload.stage.as_deref() == Some("runtime_intent_contract")
                        && payload
                            .details
                            .as_deref()
                            .is_some_and(|details| {
                                details.contains("completion_gate=NeedsToolEvidence")
                                    && details.contains("intent_contract:goal:Modify")
                            })
            )
        }));
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::RunActivity(payload)
                    if payload.kind == RunActivityKind::Verification
                        && payload.status == RunActivityStatus::Failed
                        && payload
                            .diagnostics
                            .as_ref()
                            .and_then(|diagnostics| diagnostics.recoverable)
                            == Some(true)
            )
        }));
    }

    #[tokio::test]
    async fn run_agent_rejects_project_artifact_location_completion_without_read_evidence() {
        let user_request = "这个功能那个页面是哪个";
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    inspect_requirement_analysis_event(user_request),
                    vec![ModelEvent::Done(completion(
                        "大概率是 app/src/controllers/FeatureController.java。",
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "大概率是 app/src/controllers/FeatureController.java。",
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
                    input: user_request.to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap_err();

        assert!(matches!(
            error,
            CoreError::Runtime(message)
                if message.contains("without structured read evidence")
        ));
        let requests = requests.lock().unwrap();
        let agent_requests = requests
            .iter()
            .filter(|request| !is_intent_compiler_request(request))
            .collect::<Vec<_>>();
        assert_eq!(agent_requests.len(), 2);
        assert_eq!(agent_requests[0].tool_choice, ToolChoice::Auto);
        assert_eq!(agent_requests[1].tool_choice, ToolChoice::Required);
        assert!(agent_requests[1]
            .tools
            .iter()
            .any(|tool| tool.name == "read_file"));
        let events = transport.events.lock().unwrap();
        assert_eq!(
            non_activity_event_types(&events).last(),
            Some(&RuntimeEventType::Error)
        );
        assert!(!non_activity_event_types(&events).contains(&RuntimeEventType::Done));
    }

    #[tokio::test]
    async fn run_agent_rejects_style_transform_completion_without_tool_evidence() {
        let user_request = "你可以帮我把用户管理界面改成google样式吗";
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        approve_auto_plan(&session_store, user_request);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        r#"{"primary_goal":"modify","requested_artifact":"workspace UI style change","current_request_requires_action":true,"uses_prior_context":false,"capability_gap":false,"needs_web_research":false,"needs_skill_draft":false,"needs_tool_draft":false,"allow_dynamic_tool_requested":false,"confidence":0.86,"evidence":["request asks the agent to change a workspace interface style"],"next_action":"modify_workspace"}"#,
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "请把相关文件或路径发给我。",
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "请把相关文件或路径发给我。",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: requests.clone(),
            }),
            session_store,
            Arc::new(CodeWorkflowTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: user_request.to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("missing_evidence"));
        assert!(outcome.message.is_none());
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0].tool_choice, ToolChoice::Auto);
        assert!(requests[0].tools.is_empty());
        assert_eq!(requests[1].tool_choice, ToolChoice::Required);
        assert_eq!(requests[2].tool_choice, ToolChoice::Required);
        assert!(requests[1]
            .tools
            .iter()
            .any(|tool| tool.name == "read_file"));
        assert!(requests[1]
            .tools
            .iter()
            .any(|tool| tool.name == "write_file"));
        let events = transport.events.lock().unwrap();
        assert!(!non_activity_event_types(&events).contains(&RuntimeEventType::Error));
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::RunActivity(payload)
                    if payload.kind == RunActivityKind::Verification
                        && payload.status == RunActivityStatus::Failed
            )
        }));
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
        assert!(activities.iter().any(|activity| {
            activity.kind == RunActivityKind::FinalResponse
                && activity.status == RunActivityStatus::Succeeded
                && activity.diagnostics.as_ref().is_some_and(|diagnostics| {
                    diagnostics
                        .reasons
                        .contains(&"verification:passed".to_owned())
                })
        }));
    }

    #[tokio::test]
    async fn run_agent_rejects_diagnose_completion_without_read_evidence() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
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
                    vec![ModelEvent::Done(completion(
                        "npm version: 10.0.0. Anything else?",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: Arc::new(Mutex::new(Vec::new())),
            }),
            session_store,
            Arc::new(RunCommandTools {
                calls: calls.clone(),
            }),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let error = runtime
            .run_agent(
                RunAgentRequest {
                    input: "diagnose why npm version is unavailable".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap_err();

        assert!(matches!(
            error,
            CoreError::Runtime(message)
                if message.contains("without structured read evidence")
        ));
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].arguments["command"], "npm --version");
        let events = transport.events.lock().unwrap();
        assert_eq!(
            non_activity_event_types(&events).last(),
            Some(&RuntimeEventType::Error)
        );
    }

    #[tokio::test]
    async fn run_agent_orchestration_disabled_keeps_single_runtime_path() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        approve_auto_plan(
            &session_store,
            "analyze README and search docs without changing code",
        );
        let requests = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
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
                    vec![ModelEvent::Done(completion(
                        "Single runtime answer.",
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

        assert_eq!(requests.lock().unwrap().len(), 2);
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert!(persisted.runtime_state.get("orchestration").is_none());
    }

    #[test]
    fn run_agent_orchestration_enabled_runs_restricted_workers_without_persisting_worker_messages()
    {
        run_orchestration_integration_test(|| async {
            let session_store = Arc::new(MockSessionStore::default());
            let transport = Arc::new(CapturingTransport::default());
            approve_auto_plan(
                &session_store,
                "analyze the code and search docs without changing code",
            );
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
            assert!(persisted
                .runtime_state
                .get("orchestration_worker_graph")
                .is_some());
        });
    }

    #[test]
    fn run_agent_orchestration_applies_patch_proposal_through_main_runtime() {
        run_orchestration_integration_test(|| async {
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
                        vec![ModelEvent::Done(completion(
                            "patch proposal ready",
                            "stop",
                            Vec::new(),
                        ))],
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
                        vec![ModelEvent::Done(completion(
                            "verification passed",
                            "stop",
                            Vec::new(),
                        ))],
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
        });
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
            Arc::new(AgentCancelledAfterIntentFallbackModel),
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
            .run_agent(read_request(), CancellationToken::new())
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
            Arc::new(AgentTimeoutAfterIntentFallbackModel),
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
            vec![
                vec![ModelEvent::Done(completion(
                    &requirement_analysis_json(
                        "modify_workspace",
                        "code",
                        Some("edit src/main.rs"),
                        true,
                        false,
                        false,
                        None,
                        false,
                        false,
                        &["test explicitly routes edit request to workspace modification"],
                    ),
                    "stop",
                    Vec::new(),
                ))],
                vec![ModelEvent::Done(completion(
                    r#"{"summary":"Update the requested Rust entrypoint after checking context.","steps":["Inspect src/main.rs","Apply the requested edit","Review the change before execution"]}"#,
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
                RuntimeEventType::AgentStatus,
                RuntimeEventType::TaskRunStatusChanged,
                RuntimeEventType::TaskPlanCreated,
                RuntimeEventType::PlanApprovalRequested,
            ]
        );
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::AgentStatus(payload)
                if payload.stage.as_deref() == Some("runtime_intent_contract")
        )));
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
                runs: Mutex::new(vec![
                    requirement_analysis_event(requirement_analysis_json(
                        "generate_artifact",
                        "document",
                        Some("editable Word document"),
                        true,
                        true,
                        false,
                        Some("document"),
                        false,
                        false,
                        &["current request revises the pending plan language and checklist"],
                    )),
                    vec![ModelEvent::Done(completion(
                        r#"{"goal":"Create a Word guide about software security in English with a checklist","summary":"Revise the Word guide plan for English output.","steps":["Research software security guide sections","Draft the editable Word content in English","Review the checklist and formatting"]}"#,
                        "stop",
                        Vec::new(),
                    ))],
                ]),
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
        let intent_prompt = requests[0]
            .messages
            .first()
            .and_then(|message| message.content.as_deref())
            .unwrap();
        assert!(intent_prompt.contains("\"run_context\""));
        assert!(intent_prompt.contains("\"has_pending_approval\": true"));
        let prompt = requests[1]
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
        assert!(intent_prompt.contains("\"run_context\""));
        assert!(intent_prompt.contains("\"raw_text\": \"Change it to PPT\""));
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
        let runtime = runtime_with_model(
            vec![
                requirement_analysis_event(requirement_analysis_json(
                    "generate_artifact",
                    "document",
                    Some("editable Word document"),
                    true,
                    false,
                    false,
                    Some("document"),
                    false,
                    false,
                    &["test explicitly routes request to document artifact generation"],
                )),
                vec![ModelEvent::Done(completion(
                    "not a parseable task plan",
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
        let runtime = runtime_with_model(
            vec![
                requirement_analysis_event(requirement_analysis_with_missing_info_json(
                    "modify_workspace",
                    "unknown",
                    Some("fix it"),
                    &["target file/module is missing"],
                    &["test explicitly routes fix request to clarification"],
                )),
                vec![ModelEvent::Done(completion(
                    "not a parseable clarification",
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
            vec![
                requirement_analysis_event(requirement_analysis_with_missing_info_json(
                    "modify_workspace",
                    "unknown",
                    Some("fix it"),
                    &["target file/module is missing"],
                    &["test explicitly routes fix request to clarification"],
                )),
                vec![ModelEvent::Done(completion(
                    r#"{"question":"Which file should I change before planning?","options":[{"label":"Root README","response_text":"Update README.md"},{"label":"Inspect first","response_text":"Inspect the workspace and infer the target"}],"allow_free_text":true}"#,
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
        let input = "Create an editable security guide document";
        let runtime = runtime_with_model(
            vec![
                vec![ModelEvent::Done(completion(
                    &requirement_analysis_json(
                        "generate_artifact",
                        "document",
                        Some(input),
                        true,
                        false,
                        false,
                        Some("document"),
                        false,
                        false,
                        &["test explicitly routes request to document artifact generation"],
                    ),
                    "stop",
                    Vec::new(),
                ))],
                vec![ModelEvent::Done(completion(
                    "not a parseable task plan",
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
        );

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
    async fn plan_run_mode_fails_without_plan_when_model_request_fails() {
        let session_store = Arc::new(MockSessionStore::default());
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
            Some("requirement_analysis_failed")
        );
        assert!(!outcome.interrupted);
        assert!(outcome.message.is_none());
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert!(persisted.plan.is_none());
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(!event_types.contains(&RuntimeEventType::Interrupted));
        assert!(!event_types.contains(&RuntimeEventType::TaskRunFailed));
        assert!(event_types.contains(&RuntimeEventType::TaskRunStatusChanged));
        assert!(!event_types.contains(&RuntimeEventType::TaskPlanCreated));
        assert!(!event_types.contains(&RuntimeEventType::PlanApprovalRequested));
    }

    #[tokio::test]
    async fn intent_compiler_provider_failure_blocks_without_guessing_or_plan() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(IntentTimeoutThenAnswerModel),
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
            Some("requirement_analysis_failed")
        );
        assert!(!outcome.interrupted);
        assert!(outcome.message.is_none());
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert!(persisted.plan.is_none());
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(!event_types.contains(&RuntimeEventType::Interrupted));
        assert!(!event_types.contains(&RuntimeEventType::TaskRunFailed));
        assert!(event_types.contains(&RuntimeEventType::TaskRunStatusChanged));
        assert!(!event_types.contains(&RuntimeEventType::TaskPlanCreated));
        assert!(!event_types.contains(&RuntimeEventType::PlanApprovalRequested));
        assert!(!event_types.contains(&RuntimeEventType::PlanClarificationRequested));
    }

    #[tokio::test]
    async fn plan_run_mode_keeps_model_wording_for_mixed_language_request() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![
                requirement_analysis_event(requirement_analysis_json(
                    "generate_artifact",
                    "document",
                    Some("Generate a bilingual editable Word document"),
                    true,
                    false,
                    false,
                    Some("document"),
                    false,
                    false,
                    &["test explicitly routes request to document artifact generation"],
                )),
                vec![ModelEvent::Done(completion(
                    r#"{"goal":"Generate a bilingual editable Word document","summary":"Keep the model wording for a mixed-language document deliverable.","steps":["Outline the bilingual document structure","Draft editable Word document content","Review formatting and coverage"]}"#,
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

    #[tokio::test]
    async fn plan_run_mode_rejects_wrong_language_model_plan_for_chinese_request() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![
                modify_requirement_analysis_event("personal schedule Google style change"),
                vec![ModelEvent::Done(completion(
                    r#"{"goal":"Make the personal schedule Google style","summary":"Plan the requested workspace change before execution.","steps":["Collect project context","Apply the requested workspace change","Verify the result"]}"#,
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
        );

        runtime
            .run_agent(
                RunAgentRequest {
                    input: "修改项目个人日程为google风格".to_owned(),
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
        let plan = persisted.plan.expect("fallback plan");
        assert!(plan
            .summary
            .as_deref()
            .is_some_and(|summary| summary.contains("执行前先规划本次工作区修改")));
        assert!(plan
            .steps
            .iter()
            .any(|step| step.title.contains("修改工作区")));
        assert!(!plan
            .steps
            .iter()
            .any(|step| step.title.contains("Collect project context")));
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
                    "approved run executed with read evidence",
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
        assert_eq!(outcome.run_id, RunId::from("run-1"));
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(
            persisted.plan.as_ref().map(|plan| plan.status),
            Some(TaskPlanLifecycleStatus::Done)
        );
        assert!(persisted.runs.iter().any(|run| {
            run.id == RunId::from("run-1") && run.status == TaskRunStatus::Completed
        }));
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(event_types.contains(&RuntimeEventType::Done));
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::TaskRunStatusChanged(payload)
                if payload.run_id == RunId::from("run-1")
                    && payload.status == TaskRunStatus::Executing
        )));
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::TaskRunCompleted(payload) if payload.run_id == RunId::from("run-1")
        )));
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
        let context = crate::runtime::run_controller::CurrentPlanStepContext {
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
            allowed_capability_tags: Vec::new(),
            forbidden_capability_tags: Vec::new(),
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
                goal: "Inspect README after clarification".to_owned(),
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
                        response: "Scope: README. Output: concise inspection notes.".to_owned(),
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
    async fn clarified_draft_plan_resume_classifies_original_goal() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::from("plan-1"),
                run_id: Some(RunId::from("run-1")),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::Draft,
                goal: "Analyze this project in detail".to_owned(),
                summary: None,
                steps: vec![TaskPlanStep::new(
                    1,
                    "Clarify analysis scope".to_owned(),
                    TaskPlanStatus::Done,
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
            *guard = Some(session);
        }
        let requests = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    inspect_requirement_analysis_event("Analyze this project in detail"),
                    vec![ModelEvent::Done(completion(
                        r#"{"goal":"Analyze this project in detail","summary":"Inspect the current project and produce a concrete analysis plan.","steps":["Map repository structure","Identify core runtime and UI boundaries","Review relevant tests","Summarize findings and next actions"]}"#,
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

        let outcome = runtime
            .resume_approved_plan(
                RunAgentRequest {
                    input: "Inspect available context first and infer the safest plan.".to_owned(),
                    run_id: Some(RunId::from("run-1")),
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
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        let intent_prompt = requests[0]
            .messages
            .first()
            .and_then(|message| message.content.as_deref())
            .unwrap();
        assert!(intent_prompt.contains("\"raw_text\": \"Analyze this project in detail\""));
        assert!(!intent_prompt.contains(
            "\"raw_text\": \"Inspect available context first and infer the safest plan.\""
        ));
        let plan_prompt = requests[1]
            .messages
            .first()
            .and_then(|message| message.content.as_deref())
            .unwrap();
        assert!(plan_prompt.contains("Latest user message: Analyze this project in detail"));
        assert!(plan_prompt.contains("Pending-plan conversation context"));
        assert!(plan_prompt.contains("Inspect available context first and infer the safest plan."));

        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(!event_types.contains(&RuntimeEventType::PlanClarificationRequested));
        assert!(event_types.contains(&RuntimeEventType::PlanApprovalRequested));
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
            vec![
                vec![ModelEvent::Done(completion(
                    "approved run executed",
                    "stop",
                    Vec::new(),
                ))],
                vec![ModelEvent::Done(completion(
                    "approved run still has no tool evidence",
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
                vec![ModelEvent::Done(completion(
                    "I still have not changed the file.",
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
                if payload.reason.contains("required mutation evidence")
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
    async fn cancel_after_terminal_run_does_not_emit_cancelled_event() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let run_id = RunId::from("run-1");
        let now = Utc::now();
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            session.active_run_id = Some(run_id.clone());
            session.runs.push(opend_protocol::TaskRun {
                id: run_id.clone(),
                session_id: SessionId::from("session-1"),
                mode: RunMode::Plan,
                status: TaskRunStatus::Completed,
                source: TaskRunSource::Runtime,
                active_plan_id: None,
                approvals: Vec::new(),
                created_at: now,
                updated_at: now,
                last_event_at: Some(now),
                deadline_at: None,
                budget_summary: None,
                worker_graph: None,
                cancel_requested_at: None,
                cancel_completed_at: None,
                cancel_latency_ms: None,
            });
            *guard = Some(session);
        }
        let runtime = runtime_with_model(
            Vec::new(),
            session_store.clone(),
            transport.clone(),
            RuntimeConfig::default(),
        );
        let mut sequence = 1;

        runtime
            .cancel_task_run_if_active(
                &run_id,
                &SessionId::from("session-1"),
                &mut sequence,
                "late cancel",
            )
            .await
            .unwrap();

        let emitted_cancelled = {
            let events = transport.events.lock().unwrap();
            events
                .iter()
                .any(|event| matches!(event.payload, EventPayload::TaskRunCancelled(_)))
        };
        assert!(!emitted_cancelled);
        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(
            persisted
                .runs
                .iter()
                .find(|run| run.id == run_id)
                .map(|run| run.status),
            Some(TaskRunStatus::Completed)
        );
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
                crate::runtime::run_controller::PlanVerificationEvidence {
                    has_tool_evidence: false,
                    has_mutation_evidence: false,
                    completed_tool_calls: 0,
                    satisfied_criteria: Vec::new(),
                    intent_contract: None,
                    is_explicit_blocker: false,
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
    async fn explicit_blocker_verification_marks_run_and_plan_blocked() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let run_id = RunId::from("run-1");
        let session_id = SessionId::from("session-1");
        let now = Utc::now();
        {
            let mut guard = session_store.session.lock().unwrap();
            let mut session = session("session-1", ".", "gpt-test");
            session.active_run_id = Some(run_id.clone());
            session.runs.push(opend_protocol::TaskRun {
                id: run_id.clone(),
                session_id: session_id.clone(),
                mode: RunMode::Plan,
                status: TaskRunStatus::Executing,
                source: TaskRunSource::Runtime,
                active_plan_id: None,
                approvals: Vec::new(),
                created_at: now,
                updated_at: now,
                last_event_at: Some(now),
                deadline_at: None,
                budget_summary: None,
                worker_graph: None,
                cancel_requested_at: None,
                cancel_completed_at: None,
                cancel_latency_ms: None,
            });
            let mut verify = TaskPlanStep::new(2, "Verify result", TaskPlanStatus::Running);
            verify.kind = TaskPlanStepKind::Verify;
            session.plan = Some(TaskPlan {
                id: opend_protocol::PlanId::from("plan-1"),
                run_id: Some(run_id.clone()),
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::Running,
                goal: "modify workspace".to_owned(),
                summary: None,
                steps: vec![
                    TaskPlanStep::new(1, "Modify workspace", TaskPlanStatus::Done),
                    verify,
                ],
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
        let task = crate::compile_task("implement a small code change");

        runtime
            .complete_task_plan_if_running(
                &run_id,
                &session_id,
                &mut sequence,
                crate::runtime::run_controller::PlanVerificationEvidence {
                    has_tool_evidence: false,
                    has_mutation_evidence: false,
                    completed_tool_calls: 0,
                    satisfied_criteria: Vec::new(),
                    intent_contract: Some(crate::compile_runtime_intent_contract(&task, None)),
                    is_explicit_blocker: true,
                    final_response: Some(
                        "Blocked: cannot modify because the target file is missing.".to_owned(),
                    ),
                    notes: Vec::new(),
                },
            )
            .await
            .unwrap();

        let persisted = session_store.load_session(session_id).await.unwrap();
        assert_eq!(
            persisted.plan.as_ref().map(|plan| plan.status),
            Some(TaskPlanLifecycleStatus::Blocked)
        );
        assert_eq!(
            persisted
                .runs
                .iter()
                .find(|run| run.id == run_id)
                .map(|run| run.status),
            Some(TaskRunStatus::Blocked)
        );

        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(!event_types.contains(&RuntimeEventType::TaskRunCompleted));
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::TaskRunStatusChanged(payload)
                if payload.run_id == run_id && payload.status == TaskRunStatus::Blocked
        )));
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::RunActivity(payload)
                if payload.kind == RunActivityKind::Verification
                    && payload.status == RunActivityStatus::Blocked
                    && payload.detail.as_deref() == Some("plan_completion_blocked")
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
                    "approved auto run executed with read evidence",
                    "stop",
                    Vec::new(),
                ))],
            ],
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
                    "approved run executed with read evidence",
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
        let runtime = runtime_with_model(
            vec![
                requirement_analysis_event(requirement_analysis_with_missing_info_json(
                    "modify_workspace",
                    "unknown",
                    Some("fix it"),
                    &["target file/module is missing"],
                    &["test explicitly routes fix request to clarification"],
                )),
                vec![ModelEvent::Done(completion(
                    "not a parseable clarification",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store.clone(),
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
    async fn project_analysis_current_workspace_default_does_not_clarify_or_plan() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![
                requirement_analysis_event(requirement_analysis_with_missing_info_json(
                    "inspect",
                    "project",
                    Some("Analyze the current project in detail"),
                    &["specific project path is missing; default to current workspace"],
                    &["request asks to analyze the current project"],
                )),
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
                    "Current project analysis is complete.",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store,
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "Analyze the current project in detail".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(!event_types.contains(&RuntimeEventType::TaskPlanCreated));
        assert!(!event_types.contains(&RuntimeEventType::PlanClarificationRequested));
        assert!(!event_types.contains(&RuntimeEventType::PlanApprovalRequested));
        assert!(event_types.contains(&RuntimeEventType::EngineCallStarted));
    }

    #[tokio::test]
    async fn google_style_ui_change_plans_without_clarification() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![
                requirement_analysis_event(ui_style_requirement_analysis_json(
                    "Make the workflow designer Google style",
                )),
                vec![ModelEvent::Done(completion(
                    r#"{"goal":"Make the workflow designer Google style","summary":"Plan the requested UI style change before editing.","steps":["Locate the workflow designer UI","Apply Google style visual updates","Verify the changed interface"]}"#,
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "Make the workflow designer Google style".to_owned(),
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
        let plan = persisted.plan.expect("ui style plan");
        assert_eq!(plan.status, TaskPlanLifecycleStatus::AwaitingApproval);
        assert!(plan.clarification.is_none());
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(!event_types.contains(&RuntimeEventType::PlanClarificationRequested));
        assert!(event_types.contains(&RuntimeEventType::PlanApprovalRequested));
    }

    #[tokio::test]
    async fn spring_boot_initialization_does_not_use_initial_configuration_review() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![
                requirement_analysis_event(spring_boot_requirement_analysis_json(
                    "Initialize a Spring Boot project",
                )),
                vec![ModelEvent::Done(completion(
                    r#"{"goal":"Initialize a Spring Boot project","summary":"Plan project initialization with configurable Spring Boot defaults.","steps":["Inspect the workspace location","Look up official Spring Boot metadata","Create the project with approved defaults","Verify the generated project"]}"#,
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "Initialize a Spring Boot project".to_owned(),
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
        let plan = persisted.plan.expect("spring boot plan");
        assert_eq!(plan.status, TaskPlanLifecycleStatus::AwaitingApproval);
        assert!(plan.clarification.is_none());
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(!event_types.contains(&RuntimeEventType::PlanClarificationRequested));
        assert!(event_types.contains(&RuntimeEventType::PlanApprovalRequested));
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
        let runtime = runtime_with_model(
            vec![
                vec![ModelEvent::Done(completion(
                    &requirement_analysis_json(
                        "generate_artifact",
                        "document",
                        Some("editable Word document"),
                        true,
                        false,
                        false,
                        Some("document"),
                        false,
                        false,
                        &["test explicitly routes request to document artifact generation"],
                    ),
                    "stop",
                    Vec::new(),
                ))],
                vec![ModelEvent::Done(completion(
                    "not a parseable task plan",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store.clone(),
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
                    RuntimeEventType::AgentStatus,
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
    async fn run_agent_retries_transient_model_request_before_interrupting() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(TimeoutThenAnswerModel {
                timed_out: Mutex::new(false),
            }),
            session_store.clone(),
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        assert!(!outcome.interrupted);
        assert_eq!(
            outcome.message.and_then(|message| message.content),
            Some("Recovered after retry.".to_owned())
        );
        let events = transport.events.lock().unwrap();
        assert!(events.iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::AgentStatus(payload)
                    if payload.stage.as_deref() == Some("model_transient_retry")
            )
        }));
        assert!(!non_activity_event_types(&events).contains(&RuntimeEventType::Interrupted));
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
                RuntimeEventType::AgentStatus,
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
        approve_auto_plan(&session_store, "write workspace file");
        let runtime = runtime_with_tools(
            vec![
                modify_requirement_analysis_event("write file with truncated arguments"),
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
            Arc::new(WritingTools),
        );

        let error = runtime
            .run_agent(
                RunAgentRequest {
                    input: "write workspace file".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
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
            "create a large software security training file",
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
                    input: "create a large software security training file".to_owned(),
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
        assert_eq!(requests[0].tool_choice, ToolChoice::Required);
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

    fn progress_narration_tool_request() -> RunAgentRequest {
        RunAgentRequest {
            input: "inspect README.md to understand the npm setup".to_owned(),
            ..run_request()
        }
    }

    #[tokio::test]
    async fn run_agent_retries_progress_narration_without_tool_call() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = runtime_with_tools(
            vec![
                vec![ModelEvent::Done(completion(
                    "I'll inspect README.md first.",
                    "stop",
                    Vec::new(),
                ))],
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
                    "README.md documents the npm setup. Anything else?",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store,
            transport.clone(),
            RuntimeConfig::default(),
            Arc::new(ReadFileTools {
                calls: calls.clone(),
            }),
        );

        let outcome = runtime
            .run_agent(progress_narration_tool_request(), CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        {
            let calls = calls.lock().unwrap();
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].arguments["path"], "README.md");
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
    async fn run_agent_continues_after_valid_mutation_in_approved_plan() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        approve_auto_plan(&session_store, "update workspace file");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = AgentRuntime::new(
            Arc::new(RecordingModel {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        r#"{"primary_goal":"modify","requested_artifact":"workspace file","capability_gap":false,"needs_web_research":false,"needs_skill_draft":false,"needs_tool_draft":false,"allow_dynamic_tool_requested":false,"confidence":0.9,"evidence":["user asked to update a workspace file"],"next_action":"modify_workspace"}"#,
                        "stop",
                        Vec::new(),
                    ))],
                    vec![ModelEvent::Done(completion(
                        "",
                        "tool_calls",
                        vec![ToolCallInfo {
                            id: ToolCallId::from("call-3"),
                            call_id: None,
                            name: "apply_mutation".to_owned(),
                            arguments: r#"{"path":"src/main.rs","kind":"patch","patch":"@@ -1 +1 @@\n-old\n+new"}"#.to_owned(),
                        }],
                    ))],
                    vec![ModelEvent::Done(completion("Done", "stop", Vec::new()))],
                ]),
                requests: requests.clone(),
            }),
            session_store,
            Arc::new(InvalidThenValidMutationTools {
                calls: calls.clone(),
            }),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    input: "update workspace file".to_owned(),
                    ..run_request()
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.message.and_then(|message| message.content),
            Some("Done".to_owned())
        );
        let requests = requests.lock().unwrap();
        let agent_requests = requests
            .iter()
            .filter(|request| {
                request
                    .tools
                    .iter()
                    .any(|tool| tool.name == "apply_mutation")
            })
            .collect::<Vec<_>>();
        let calls = calls.lock().unwrap();
        assert_eq!(agent_requests.len(), 2);
        assert_eq!(agent_requests[0].tool_choice, ToolChoice::Required);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].arguments["kind"], "patch");
        assert!(calls[0].arguments.get("patch").is_some());
    }

    #[tokio::test]
    async fn run_agent_publishes_tool_call_progress_narration_as_status() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let runtime = runtime_with_tools(
            vec![
                vec![ModelEvent::Done(completion(
                    "I have confirmed the project layout, next I will inspect README.md.",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-1"),
                        call_id: None,
                        name: "read_file".to_owned(),
                        arguments: r#"{"path":"README.md"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "README.md documents the npm setup.",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store,
            transport.clone(),
            RuntimeConfig::default(),
            Arc::new(ReadFileTools {
                calls: calls.clone(),
            }),
        );

        runtime
            .run_agent(progress_narration_tool_request(), CancellationToken::new())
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
            "I have confirmed the project layout, next I will inspect README.md."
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
                        "I'll inspect README.md first.",
                        "stop",
                        Vec::new(),
                    ))],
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
                        "README.md documents the npm setup. Anything else?",
                        "stop",
                        Vec::new(),
                    ))],
                ]),
                requests: requests.clone(),
            }),
            session_store,
            Arc::new(ReadFileTools {
                calls: calls.clone(),
            }),
            Arc::new(AllowPermissions),
            transport,
            RuntimeConfig::default(),
        );

        runtime
            .run_agent(progress_narration_tool_request(), CancellationToken::new())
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
                RuntimeEventType::AgentStatus,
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
            .run_agent(read_request(), CancellationToken::new())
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
            assert!(!event_types.contains(&RuntimeEventType::TaskPlanCreated));
            assert!(!event_types.contains(&RuntimeEventType::PlanApprovalRequested));
            assert_eq!(event_types.last(), Some(&RuntimeEventType::Done));
        }

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert!(persisted.plan.is_none());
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
        assert!(read_activity.duration_ms.is_some());
        assert!(!read_activity.evidence_event_ids.is_empty());
        let diagnostics = read_activity
            .diagnostics
            .as_ref()
            .expect("activity diagnostics");
        assert_eq!(diagnostics.evidence_count, Some(1));
        assert_eq!(
            diagnostics.evidence_refs,
            vec!["evidence:approved-run:call-1".to_owned()]
        );
        let read_result = persisted_events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::EngineCallFinished(payload)
                    if payload.engine_call_id == ToolCallId::from("call-1") =>
                {
                    Some(&payload.result)
                }
                _ => None,
            })
            .expect("read result");
        assert!(read_result.diagnostics["trace"]["duration_ms"].is_u64());
        assert_eq!(read_result.diagnostics["trace"]["artifact_count"], json!(1));
        assert!(read_result.diagnostics["trace"]["artifact_size_bytes"].is_u64());
        assert_eq!(
            read_result.diagnostics["evidence_packet"]["id"],
            json!("evidence:approved-run:call-1")
        );
        assert_eq!(
            read_result.diagnostics["evidence_packet"]["action_name"],
            json!("read_file")
        );
        assert_eq!(
            read_result.diagnostics["evidence_packet"]["refs"][0]["engine_call_id"],
            json!("call-1")
        );
        assert_eq!(
            read_result.diagnostics["acceptance_verification"]["status"],
            json!("passed")
        );
        assert_eq!(
            read_result.diagnostics["acceptance_verification"]["evidence_packet_ids"],
            json!(["evidence:approved-run:call-1"])
        );
        let final_activity = persisted_events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::RunActivity(payload)
                    if payload.kind == RunActivityKind::FinalResponse =>
                {
                    Some(payload)
                }
                _ => None,
            })
            .expect("final response activity");
        let final_diagnostics = final_activity
            .diagnostics
            .as_ref()
            .expect("final response diagnostics");
        assert_eq!(final_diagnostics.stage.as_deref(), Some("result_synthesis"));
        assert_eq!(final_diagnostics.status.as_deref(), Some("completed"));
        assert_eq!(final_diagnostics.evidence_count, Some(1));
        assert_eq!(
            final_diagnostics.evidence_refs,
            vec!["evidence:approved-run:call-1".to_owned()]
        );
        assert!(final_diagnostics
            .reasons
            .contains(&"verification:passed".to_owned()));
        assert!(final_diagnostics
            .reasons
            .iter()
            .any(|reason| reason.starts_with("acceptance_criteria:")));
        let done_final_result = persisted_events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::Done(payload) => payload.final_result.as_ref(),
                _ => None,
            })
            .expect("done final result");
        assert_eq!(done_final_result.run_id, outcome.run_id);
        assert_eq!(done_final_result.status, "completed");
        assert_eq!(
            done_final_result.evidence_packet_ids,
            vec!["evidence:approved-run:call-1".to_owned()]
        );
        assert!(done_final_result
            .verification
            .as_ref()
            .is_some_and(|verification| verification.status == "passed"));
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
            .run_agent(read_request(), CancellationToken::new())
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
        let resolved_permission_activity = events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::RunActivity(payload)
                    if payload.kind == RunActivityKind::Permission
                        && payload.status == RunActivityStatus::Succeeded =>
                {
                    Some(payload)
                }
                _ => None,
            })
            .expect("resolved permission activity");
        assert!(resolved_permission_activity.duration_ms.is_some());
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
                goal: "write generated report".to_owned(),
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
                        arguments: r##"{"path":"reports/output.md","content":"# Report"}"##
                            .to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "Updated reports/output.md.",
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
                    .any(|change| change.path == "reports/output.md")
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
        assert_eq!(edit_activity.target.as_deref(), Some("reports/output.md"));
        assert!(edit_activity
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("reports/output.md")));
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
            .run_agent(read_request(), cancellation)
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
    async fn run_agent_drops_incident_scale_empty_tool_call_delta_storm() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let mut stream_events = (0..12_000)
            .map(|_| {
                ModelEvent::ToolCallDelta(ToolCallDelta {
                    index: 0,
                    id: Some("pending".to_owned()),
                    name_delta: None,
                    arguments_delta: Some(String::new()),
                })
            })
            .collect::<Vec<_>>();
        stream_events.push(ModelEvent::Done(completion("Done.", "stop", Vec::new())));
        let runtime = runtime_with_model(
            vec![stream_events],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        assert_eq!(
            transport
                .events
                .lock()
                .unwrap()
                .iter()
                .filter(|event| event.event_type == RuntimeEventType::EngineCallDelta)
                .count(),
            0
        );
        assert!(transport.events.lock().unwrap().iter().any(|event| {
            matches!(
                &event.payload,
                EventPayload::RunActivity(RunActivityPayload {
                    diagnostics: Some(diagnostics),
                    ..
                }) if diagnostics
                    .reasons
                    .iter()
                    .any(|reason| reason == "dropped_noop_engine_call_delta:12000")
            )
        }));
        assert_eq!(
            session_store
                .events
                .lock()
                .unwrap()
                .iter()
                .filter(|event| matches!(event.payload, EventPayload::EngineCallDelta(_)))
                .count(),
            0
        );
        let projected = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert!(projected.messages.iter().any(|message| {
            message.message.role == MessageRole::Assistant
                && message.message.content.as_deref() == Some("Done.")
        }));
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
                    "Blocked: simulated tool failure.",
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
            .run_agent(read_request(), CancellationToken::new())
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
            Some("Blocked: simulated tool failure.")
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
            vec![
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-compact-read"),
                        call_id: None,
                        name: "read_file".to_owned(),
                        arguments: r#"{"path":"README.md"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "done after reading README",
                    "stop",
                    Vec::new(),
                ))],
            ],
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
    fn context_messages_drop_duplicate_tool_result_for_same_call() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = session("session-1", dir.path().display().to_string(), "gpt-test");
        session.messages.push(session_message(Message {
            role: MessageRole::Assistant,
            content: None,
            reasoning_content: None,
            tool_calls: vec![ToolCallInfo {
                id: ToolCallId::from("fc_123"),
                call_id: Some("call_123".to_owned()),
                name: "read_file".to_owned(),
                arguments: r#"{"path":"README.md"}"#.to_owned(),
            }],
            engine_call_id: None,
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::Tool,
            content: Some("first result".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            engine_call_id: Some(ToolCallId::from("call_123")),
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::Tool,
            content: Some("duplicate result".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            engine_call_id: Some(ToolCallId::from("call_123")),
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
        let tool_results = messages
            .iter()
            .filter(|message| message.role == MessageRole::Tool)
            .collect::<Vec<_>>();

        assert_eq!(tool_results.len(), 1);
        assert_eq!(tool_results[0].content.as_deref(), Some("first result"));
        assert_eq!(messages.last().unwrap().role, MessageRole::User);
    }

    #[test]
    fn context_messages_drop_non_adjacent_tool_result() {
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
            role: MessageRole::User,
            content: Some("unrelated interruption".to_owned()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            engine_call_id: None,
            attachments: Vec::new(),
        }));
        session.messages.push(session_message(Message {
            role: MessageRole::Tool,
            content: Some("late result".to_owned()),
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

        assert!(messages
            .iter()
            .all(|message| message.role != MessageRole::Tool));
        assert!(
            messages
                .iter()
                .all(|message| message.role != MessageRole::Assistant
                    || message.tool_calls.is_empty())
        );
        assert_eq!(
            messages.last().unwrap().content.as_deref(),
            Some("unrelated interruption")
        );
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
            .run_agent(read_request(), CancellationToken::new())
            .await
            .unwrap_err();

        assert!(matches!(error, CoreError::MaxIterationsExceeded(1)));
        let events = transport.events.lock().unwrap();
        let event_types = non_activity_event_types(&events);
        assert!(event_types.contains(&RuntimeEventType::Error));
        assert_eq!(event_types.last(), Some(&RuntimeEventType::TaskRunFailed));
    }

    #[tokio::test]
    async fn repeated_tool_failure_enters_recoverable_blocked_state() {
        let tool_call = || ToolCallInfo {
            id: ToolCallId::from("call-1"),
            call_id: None,
            name: "read_file".to_owned(),
            arguments: r#"{"path":"missing.txt"}"#.to_owned(),
        };
        let transport = Arc::new(CapturingTransport::default());
        let runtime = AgentRuntime::new(
            Arc::new(RecordingGateway {
                runs: Mutex::new(vec![
                    vec![ModelEvent::Done(completion(
                        "",
                        "tool_calls",
                        vec![tool_call()],
                    ))],
                    vec![ModelEvent::Done(completion(
                        "",
                        "tool_calls",
                        vec![tool_call()],
                    ))],
                    vec![ModelEvent::Done(completion(
                        "",
                        "tool_calls",
                        vec![tool_call()],
                    ))],
                ]),
                contexts: Arc::new(Mutex::new(Vec::new())),
            }),
            Arc::new(MockSessionStore::default()),
            Arc::new(FailingReadTools),
            Arc::new(AllowPermissions),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(read_request(), CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(
            outcome.finish_reason.as_deref(),
            Some("circuit_breaker_repeated_tool_failure")
        );
        let events = transport.events.lock().unwrap();
        assert!(events.iter().any(|event| matches!(
            &event.payload,
            EventPayload::TaskRunStatusChanged(payload)
                if payload.status == TaskRunStatus::Blocked
        )));
        let diagnostics = events
            .iter()
            .find_map(|event| match &event.payload {
                EventPayload::RunActivity(payload) => payload
                    .diagnostics
                    .as_ref()
                    .filter(|diagnostics| diagnostics.circuit_breaker.is_some()),
                _ => None,
            })
            .expect("run activity diagnostics");
        assert_eq!(
            diagnostics.circuit_breaker.as_deref(),
            Some("identical_tool_failure")
        );
        assert_eq!(diagnostics.recoverable, Some(true));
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
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: Vec::new(),
                engine_id: None,
            },
            EngineActionDefinition {
                name: "run_command".to_owned(),
                description: "Run".to_owned(),
                input_schema: json!({}),
                permission_level: opend_protocol::PermissionLevel::Execute,
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: Vec::new(),
                engine_id: None,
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
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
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
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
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
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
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
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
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
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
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

        assert!(code_step_tool_allowed_with_definition(
            crate::CodeRunStage::Inspect,
            &read_call,
            None
        ));
        assert!(!code_step_tool_allowed_with_definition(
            crate::CodeRunStage::Inspect,
            &write_call,
            None
        ));
        assert!(!code_step_tool_allowed_with_definition(
            crate::CodeRunStage::Verify,
            &write_call,
            None
        ));
        assert!(code_step_tool_allowed_with_definition(
            crate::CodeRunStage::Verify,
            &verify_call,
            None
        ));
        assert!(!code_step_tool_allowed_with_definition(
            crate::CodeRunStage::Completed,
            &read_call,
            None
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

    fn run_orchestration_integration_test<F, Fut>(test: F)
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        std::thread::Builder::new()
            .name("opend-orchestration-integration-test".to_owned())
            .stack_size(32 * 1024 * 1024)
            .spawn(move || {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .enable_all()
                    .build()
                    .expect("orchestration integration test runtime")
                    .block_on(test());
            })
            .expect("spawn orchestration integration test thread")
            .join()
            .expect("orchestration integration test panicked");
    }

    fn approve_auto_plan(session_store: &Arc<MockSessionStore>, goal: impl Into<String>) {
        approve_auto_plan_with_step(
            session_store,
            goal,
            TaskPlanStepKind::Modify,
            vec![
                "file_read".to_owned(),
                "search".to_owned(),
                "file_write".to_owned(),
                "git".to_owned(),
            ],
            vec![
                capability_tag::PROJECT_READ.to_owned(),
                capability_tag::WEB_SEARCH.to_owned(),
                capability_tag::WEB_FETCH.to_owned(),
                capability_tag::WEB_FETCH_BROWSER.to_owned(),
                capability_tag::DOCUMENT_READ.to_owned(),
                capability_tag::DATA_REFINE.to_owned(),
                capability_tag::PROJECT_WRITE_PREVIEW.to_owned(),
                capability_tag::PROJECT_WRITE.to_owned(),
            ],
        );
    }

    fn approve_dynamic_tool_plan(session_store: &Arc<MockSessionStore>, goal: impl Into<String>) {
        approve_auto_plan_with_step(
            session_store,
            goal,
            TaskPlanStepKind::Plan,
            vec![
                "file_read".to_owned(),
                "search".to_owned(),
                "plugin".to_owned(),
            ],
            vec![
                capability_tag::PROJECT_READ.to_owned(),
                capability_tag::PLUGIN_CALL.to_owned(),
                capability_tag::TOOL_DYNAMIC_MANAGE.to_owned(),
            ],
        );
    }

    fn approve_auto_plan_with_step(
        session_store: &Arc<MockSessionStore>,
        goal: impl Into<String>,
        step_kind: TaskPlanStepKind,
        allowed_tool_groups: Vec<String>,
        allowed_capability_tags: Vec<String>,
    ) {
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
            steps: vec![{
                let mut step = TaskPlanStep::new(
                    1,
                    "Execute approved task".to_owned(),
                    TaskPlanStatus::Pending,
                );
                step.kind = step_kind;
                step.risk = TaskPlanStepRisk::Medium;
                step.allowed_tool_groups = allowed_tool_groups;
                step.allowed_capability_tags = allowed_capability_tags;
                step.done_when = vec!["approved task evidence is recorded".to_owned()];
                step
            }],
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
            input: "hello".to_owned(),
            attachments: Vec::new(),
            run_id: Some(RunId::from("approved-run")),
            sequence_start: None,
        }
    }

    fn read_request() -> RunAgentRequest {
        RunAgentRequest {
            input: "inspect README".to_owned(),
            ..run_request()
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
