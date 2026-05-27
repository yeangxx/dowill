use crate::runtime::run_controller::PlanVerificationEvidence;
use crate::{
    compile_runtime_intent_contract, guard_final_answer, CapabilityRuntimeConfig,
    CapabilityRuntimeMode, DynamicToolPolicyInput, RuntimeDecision, TaskCompilation,
};
use futures_util::StreamExt;
use opend_engine::{EngineDescriptor, RegisteredTool};
use opend_model::{
    ModelCallContext, ModelCallPurpose, ModelCompletion, ModelError, ModelEvent, ModelEventStream,
    ModelRequest, ToolChoice,
};
use opend_orchestration_engine::{
    blocker as orchestration_blocker, evidence_record as orchestration_evidence_record,
    final_decision as orchestration_final_decision, patch_proposal_from_preview,
    NodeExecutionResult, NodeExecutionStatus, OrchestrationBlocker, OrchestrationBlockerCode,
    OrchestrationBudgets, OrchestrationEngine, OrchestrationEvidence, OrchestrationEvidenceKind,
    OrchestrationFinalDecision, OrchestrationFinalOutcome, OrchestrationInput, OrchestrationPlan,
    OrchestrationRuntimeConfig, OrchestrationRuntimeMode, OrchestrationState, OrchestrationStatus,
    OrchestrationValidationError, OrchestrationValidationResult, PatchProposal,
    PatchProposalStatus, ScheduleWave, TaskNode, WorkerKind, WorkerResult, WorkerResultStatus,
    WorkerSpec,
};
use opend_protocol::{
    capability_tag, EngineActionDefinition, EngineActionSideEffect, EngineCall, EngineResult,
    EventId, Message, MessageRole, PermissionLevel, RunActivityKind, RunActivityPayload,
    RunActivityStatus, RunActivityVisibility, RunDiagnostics, RunId, SessionId, TokenUsage,
    ToolCallId,
};
use serde_json::json;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub(crate) struct WorkerExecution {
    pub(crate) worker_result: WorkerResult,
    pub(crate) node_result: NodeExecutionResult,
    pub(crate) evidence: Vec<OrchestrationEvidence>,
    pub(crate) blockers: Vec<OrchestrationBlocker>,
    pub(crate) patch_proposals: Vec<PatchProposal>,
    pub(crate) final_text: Option<String>,
}

pub(crate) struct WorkerToolResultRecord {
    pub(crate) result_value: Value,
    pub(crate) evidence_id: String,
    pub(crate) evidence: OrchestrationEvidence,
    pub(crate) patch_proposal: Option<PatchProposal>,
    pub(crate) blocker: Option<OrchestrationBlocker>,
}

#[derive(Default)]
pub(crate) struct WorkerToolResultRound {
    pub(crate) tool_results: Vec<Value>,
    pub(crate) evidence_refs: Vec<String>,
}

pub(crate) struct WorkerExecutionState {
    pub(crate) messages: Vec<Message>,
    pub(crate) evidence: Vec<OrchestrationEvidence>,
    pub(crate) blockers: Vec<OrchestrationBlocker>,
    pub(crate) patch_proposals: Vec<PatchProposal>,
}

pub(crate) struct WorkerLoopExecutionStart {
    pub(crate) allowed_tools: Vec<EngineActionDefinition>,
    pub(crate) state: WorkerExecutionState,
}

pub(crate) struct OrchestrationWorkerStreamRound {
    pub(crate) completion: Option<ModelCompletion>,
    pub(crate) text: String,
    pub(crate) usage: Option<TokenUsage>,
}

pub(crate) struct OrchestrationWorkerCompletionRound {
    pub(crate) completion: ModelCompletion,
    pub(crate) usage: Option<TokenUsage>,
    pub(crate) tool_calls: Vec<EngineCall>,
    pub(crate) call_id_lookup: HashMap<ToolCallId, Option<String>>,
    pub(crate) text: String,
}

pub(crate) struct WorkerModelTurnStart {
    pub(crate) context: ModelCallContext,
    pub(crate) request: ModelRequest,
}

pub(crate) struct ForbiddenWorkerToolAttempt {
    pub(crate) result: EngineResult,
    pub(crate) blocker: Option<OrchestrationBlocker>,
}

pub(crate) enum WorkerToolCallAdmission {
    Allowed,
    Forbidden(Box<ForbiddenWorkerToolAttempt>),
}

pub(crate) enum WorkerToolExecutionApplication {
    Continue(Box<EngineResult>),
    Complete(Box<WorkerExecution>),
}

pub(crate) enum WorkerToolExecutionStateApplication {
    Continue,
    Complete(Box<WorkerExecution>),
}

pub(crate) enum WorkerStreamCompletionApplication {
    Continue(Box<OrchestrationWorkerCompletionRound>),
    Complete(Box<WorkerExecution>),
}

pub(crate) enum ForbiddenWorkerToolApplication {
    Continue,
    Complete(Box<WorkerExecution>),
}

pub(crate) struct ApplyProposalResultRecord {
    pub(crate) result_value: Value,
    pub(crate) evidence_id: String,
    pub(crate) evidence: OrchestrationEvidence,
    pub(crate) proposal_status: PatchProposalStatus,
    pub(crate) blocker: Option<OrchestrationBlocker>,
}

pub(crate) struct WorkerTextCompletionExecutionInput<'a> {
    pub(crate) evidence: Vec<OrchestrationEvidence>,
    pub(crate) blockers: Vec<OrchestrationBlocker>,
    pub(crate) patch_proposals: Vec<PatchProposal>,
    pub(crate) attempts: u32,
    pub(crate) iteration: u32,
    pub(crate) text: &'a str,
}

pub(crate) struct WorkerTextCompletionRoundExecutionInput {
    pub(crate) evidence: Vec<OrchestrationEvidence>,
    pub(crate) blockers: Vec<OrchestrationBlocker>,
    pub(crate) patch_proposals: Vec<PatchProposal>,
    pub(crate) attempts: u32,
    pub(crate) iteration: u32,
}

pub(crate) struct WorkerBlockedToolResultsExecutionInput {
    pub(crate) evidence: Vec<OrchestrationEvidence>,
    pub(crate) blockers: Vec<OrchestrationBlocker>,
    pub(crate) patch_proposals: Vec<PatchProposal>,
    pub(crate) tool_results: Vec<Value>,
    pub(crate) evidence_refs: Vec<String>,
    pub(crate) attempts: u32,
}

pub(crate) struct WorkerToolResultApplicationInput<'a> {
    pub(crate) observation: Message,
    pub(crate) evidence: &'a mut Vec<OrchestrationEvidence>,
    pub(crate) blockers: &'a mut Vec<OrchestrationBlocker>,
    pub(crate) patch_proposals: &'a mut Vec<PatchProposal>,
    pub(crate) round: &'a mut WorkerToolResultRound,
    pub(crate) messages: &'a mut Vec<Message>,
}

pub(crate) struct OrchestrationFinalRunApplication {
    pub(crate) finish_reason: &'static str,
    pub(crate) content: String,
}

#[derive(Default)]
pub(crate) struct ApplyProposalResultRound {
    pub(crate) tool_results: Vec<Value>,
    pub(crate) evidence_refs: Vec<String>,
}

#[derive(Default)]
pub(crate) struct ApplyProposalExecutionState {
    pub(crate) evidence: Vec<OrchestrationEvidence>,
    pub(crate) blockers: Vec<OrchestrationBlocker>,
    pub(crate) round: ApplyProposalResultRound,
}

pub(crate) enum ApplyProposalExecutionStart {
    Ready {
        allowed_tools: Vec<EngineActionDefinition>,
        proposal_indices: Vec<usize>,
    },
    Blocked(Box<WorkerExecution>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ApplyProposalResultApplication {
    Continue,
    Stop,
}

pub(crate) enum ApplyProposalToolExecutionApplication {
    Continue(Box<EngineResult>),
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkerExecutionApplication {
    Continue,
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OrchestrationWaveCompletionApplication {
    Continue,
    Blocked,
    Cancelled,
}

pub(crate) enum WorkerModelRequestErrorApplication {
    Retry,
    Complete(Box<WorkerExecution>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OrchestrationValidationApplication {
    Validated,
    Blocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OrchestrationScheduleExecutionMode {
    ParallelRead,
    Serial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OrchestrationNodeExecutionKind {
    ApplyProposals,
    ValidationGate,
    Worker,
}

pub(crate) enum OrchestrationSerialNodeExecutionStart {
    ApplyProposals,
    Worker,
    Completed(Box<WorkerExecution>),
}

pub(crate) enum OrchestrationNodeExecutionStart<'a> {
    Worker(&'a WorkerSpec),
    Completed(Box<WorkerExecution>),
}

pub(crate) struct OrchestrationPlanInput<'a> {
    pub(crate) user_request: &'a str,
    pub(crate) task: &'a TaskCompilation,
    pub(crate) runtime_decision: &'a RuntimeDecision,
    pub(crate) tools: &'a [EngineActionDefinition],
    pub(crate) engine_descriptors: &'a [EngineDescriptor],
    pub(crate) registered_tools: &'a [RegisteredTool],
    pub(crate) dynamic_policy: &'a DynamicToolPolicyInput,
    pub(crate) runtime_config: OrchestrationRuntimeConfig,
}

pub(crate) fn build_orchestration_plan(input: OrchestrationPlanInput<'_>) -> OrchestrationPlan {
    OrchestrationEngine::new().plan(OrchestrationInput {
        user_request: input.user_request,
        task: input.task,
        runtime_decision: input.runtime_decision,
        tools: input.tools,
        engine_descriptors: input.engine_descriptors,
        registered_tools: input.registered_tools,
        dynamic_policy: input.dynamic_policy,
        runtime_config: input.runtime_config,
    })
}

pub(crate) fn validate_orchestration_plan(
    plan: &OrchestrationPlan,
    tools: &[EngineActionDefinition],
) -> OrchestrationValidationResult {
    OrchestrationEngine::new().validate(plan, tools)
}

pub(crate) fn initial_orchestration_state(
    plan: &OrchestrationPlan,
    run_id: impl Into<String>,
) -> OrchestrationState {
    OrchestrationEngine::new().initial_state(plan, run_id)
}

pub(crate) fn orchestration_runtime_config(
    config: &CapabilityRuntimeConfig,
) -> OrchestrationRuntimeConfig {
    let runtime_mode = match config.runtime_mode {
        CapabilityRuntimeMode::Off => OrchestrationRuntimeMode::Off,
        CapabilityRuntimeMode::Observe => OrchestrationRuntimeMode::Observe,
        CapabilityRuntimeMode::Assist => OrchestrationRuntimeMode::Assist,
        CapabilityRuntimeMode::Orchestrate => OrchestrationRuntimeMode::Orchestrate,
    };
    let max_workers_per_run = if config.max_generated_agents_per_run == 0 {
        opend_orchestration_engine::DEFAULT_MAX_WORKERS_PER_RUN
    } else {
        config.max_generated_agents_per_run
    };
    OrchestrationRuntimeConfig {
        enabled: config.enabled,
        runtime_mode,
        budgets: OrchestrationBudgets {
            max_workers_per_run,
            max_parallel_read_workers:
                opend_orchestration_engine::DEFAULT_MAX_PARALLEL_READ_WORKERS,
            max_worker_iterations: opend_orchestration_engine::DEFAULT_MAX_WORKER_ITERATIONS,
            max_retries_per_worker: opend_orchestration_engine::DEFAULT_MAX_RETRIES_PER_WORKER,
        },
    }
}

pub(crate) fn find_node<'a>(plan: &'a OrchestrationPlan, node_id: &str) -> Option<&'a TaskNode> {
    plan.nodes.iter().find(|node| node.id == node_id)
}

pub(crate) fn orchestration_schedule_nodes<'a>(
    plan: &'a OrchestrationPlan,
    wave: &ScheduleWave,
) -> Vec<&'a TaskNode> {
    wave.node_ids
        .iter()
        .filter_map(|node_id| find_node(plan, node_id))
        .collect()
}

pub(crate) fn orchestration_worker_for_node<'a>(
    plan: &'a OrchestrationPlan,
    node: &TaskNode,
) -> Option<&'a WorkerSpec> {
    node.worker_id
        .as_deref()
        .and_then(|worker_id| plan.workers.iter().find(|worker| worker.id == worker_id))
}

pub(crate) fn orchestration_node_execution_start<'a>(
    plan: &'a OrchestrationPlan,
    state: &OrchestrationState,
    node: &TaskNode,
) -> OrchestrationNodeExecutionStart<'a> {
    let Some(worker) = orchestration_worker_for_node(plan, node) else {
        return OrchestrationNodeExecutionStart::Completed(Box::new(missing_worker_execution(
            node,
        )));
    };
    if orchestration_worker_is_validation_gate(worker) {
        return OrchestrationNodeExecutionStart::Completed(Box::new(
            validation_gate_worker_execution(node, Some(worker), state),
        ));
    }
    OrchestrationNodeExecutionStart::Worker(worker)
}

pub(crate) fn apply_worker_execution(state: &mut OrchestrationState, execution: WorkerExecution) {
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

pub(crate) fn apply_worker_execution_with_synthesis_text(
    state: &mut OrchestrationState,
    synthesis_text: &mut Option<String>,
    execution: WorkerExecution,
) {
    if let Some(text) = execution.final_text.clone() {
        *synthesis_text = Some(text);
    }
    apply_worker_execution(state, execution);
}

pub(crate) fn apply_worker_executions_with_synthesis_text(
    state: &mut OrchestrationState,
    synthesis_text: &mut Option<String>,
    executions: impl IntoIterator<Item = WorkerExecution>,
) {
    for execution in executions {
        apply_worker_execution_with_synthesis_text(state, synthesis_text, execution);
    }
}

pub(crate) fn apply_worker_execution_with_synthesis_decision(
    state: &mut OrchestrationState,
    synthesis_text: &mut Option<String>,
    execution: WorkerExecution,
) -> WorkerExecutionApplication {
    apply_worker_execution_with_synthesis_text(state, synthesis_text, execution);
    if orchestration_has_blockers(state) {
        WorkerExecutionApplication::Stop
    } else {
        WorkerExecutionApplication::Continue
    }
}

pub(crate) fn apply_orchestration_validation_errors(
    state: &mut OrchestrationState,
    errors: Vec<OrchestrationValidationError>,
) {
    for error in errors {
        state.add_blocker(orchestration_blocker(
            error.code,
            error.message,
            error.node_id.unwrap_or_else(|| "validator".to_owned()),
        ));
    }
    state.status = OrchestrationStatus::Blocked;
}

pub(crate) fn apply_orchestration_validation_result(
    state: &mut OrchestrationState,
    validation: OrchestrationValidationResult,
) -> Result<OrchestrationValidationApplication, String> {
    if validation.valid {
        mark_orchestration_validated(state)?;
        Ok(OrchestrationValidationApplication::Validated)
    } else {
        apply_orchestration_validation_errors(state, validation.errors);
        Ok(OrchestrationValidationApplication::Blocked)
    }
}

pub(crate) fn orchestration_runtime_state(
    run_id: &RunId,
    plan: &OrchestrationPlan,
    state: &OrchestrationState,
    tools: &[EngineActionDefinition],
) -> Value {
    json!({
        "run_id": run_id.as_str(),
        "orchestration": state,
        "orchestration_worker_graph": orchestration_worker_graph_projection(plan, state, tools),
    })
}

fn orchestration_worker_graph_projection(
    plan: &OrchestrationPlan,
    state: &OrchestrationState,
    tools: &[EngineActionDefinition],
) -> Value {
    json!({
        "schema_version": plan.schema_version,
        "plan_id": plan.plan_id,
        "mode": plan.mode,
        "workers": plan.workers.iter().map(|worker| {
            let result = state
                .worker_results
                .iter()
                .rev()
                .find(|result| result.worker_id == worker.id);
            let blockers = state
                .blockers
                .iter()
                .filter(|blocker| blocker.source == worker.id)
                .collect::<Vec<_>>();
            json!({
                "id": worker.id,
                "kind": worker.kind,
                "title": worker.title,
                "goal": worker.goal,
                "status": result
                    .map(|result| json!(result.status))
                    .unwrap_or_else(|| json!("pending")),
                "summary": result.map(|result| result.summary.clone()).unwrap_or_default(),
                "allowed_capability_tags": worker.allowed_capability_tags,
                "forbidden_capability_tags": worker.forbidden_capability_tags,
                "allowed_tools": worker.allowed_tools,
                "forbidden_tools": worker.forbidden_tools,
                "effective_tools": worker_allowed_tool_definitions(worker, tools)
                    .iter()
                    .map(orchestration_tool_projection)
                    .collect::<Vec<_>>(),
                "evidence_refs": result
                    .map(|result| result.evidence_refs.clone())
                    .unwrap_or_default(),
                "blockers": blockers,
                "max_iterations": worker.max_iterations,
                "retry_budget": worker.retry_budget,
            })
        }).collect::<Vec<_>>(),
        "nodes": plan.nodes,
        "edges": plan.edges,
        "schedules": plan.schedules,
    })
}

fn orchestration_tool_projection(tool: &EngineActionDefinition) -> Value {
    json!({
        "name": tool.name,
        "permission_level": tool.permission_level,
        "side_effects": tool.side_effects,
        "capability_tags": tool.capability_tags,
        "engine_id": tool.engine_id,
    })
}

pub(crate) fn worker_allowed_tool_definitions(
    worker: &WorkerSpec,
    tools: &[EngineActionDefinition],
) -> Vec<EngineActionDefinition> {
    let allowed = worker
        .allowed_tools
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    let forbidden = worker
        .forbidden_tools
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    tools
        .iter()
        .filter(|tool| allowed.contains(tool.name.as_str()))
        .filter(|tool| !forbidden.contains(tool.name.as_str()))
        .filter(|tool| worker_tool_allowed_by_capability_tags(worker, tool))
        .filter(|tool| worker_tool_allowed_by_kind(worker.kind, tool))
        .cloned()
        .collect()
}

fn worker_tool_allowed_by_capability_tags(
    worker: &WorkerSpec,
    tool: &EngineActionDefinition,
) -> bool {
    if !worker.forbidden_capability_tags.is_empty()
        && tool.capability_tags.iter().any(|tag| {
            worker
                .forbidden_capability_tags
                .iter()
                .any(|forbidden| forbidden == tag)
        })
    {
        return false;
    }

    if worker.allowed_capability_tags.is_empty() {
        return true;
    }

    !tool.capability_tags.is_empty()
        && tool.capability_tags.iter().any(|tag| {
            worker
                .allowed_capability_tags
                .iter()
                .any(|allowed| allowed == tag)
        })
}

pub(crate) fn worker_call_uses_allowed_tool(
    allowed_tools: &[EngineActionDefinition],
    call: &EngineCall,
) -> bool {
    allowed_tools.iter().any(|tool| tool.name == call.name)
}

pub(crate) fn worker_tool_call_admission(
    worker: &WorkerSpec,
    allowed_tools: &[EngineActionDefinition],
    call: &EngineCall,
    forbidden_failures: &mut u32,
) -> WorkerToolCallAdmission {
    if worker_call_uses_allowed_tool(allowed_tools, call) {
        return WorkerToolCallAdmission::Allowed;
    }
    *forbidden_failures += 1;
    WorkerToolCallAdmission::Forbidden(Box::new(forbidden_worker_tool_attempt(
        worker,
        call,
        *forbidden_failures,
    )))
}

pub(crate) fn orchestration_worker_initial_messages(
    system_prompt: &str,
    worker: &WorkerSpec,
    task: &crate::TaskCompilation,
    plan: &OrchestrationPlan,
    state: &OrchestrationState,
    allowed_tools: &[EngineActionDefinition],
    user_request: &str,
) -> Vec<Message> {
    vec![
        Message {
            role: MessageRole::System,
            content: Some(system_prompt.to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        },
        Message {
            role: MessageRole::System,
            content: Some(orchestration_worker_prompt(
                worker,
                task,
                plan,
                state,
                allowed_tools,
            )),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        },
        Message {
            role: MessageRole::User,
            content: Some(user_request.to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        },
    ]
}

pub(crate) fn orchestration_worker_model_request(
    messages: &[Message],
    allowed_tools: &[EngineActionDefinition],
    temperature: Option<f32>,
    max_tokens: Option<u32>,
) -> ModelRequest {
    ModelRequest {
        messages: messages.to_vec(),
        tools: allowed_tools.to_vec(),
        temperature,
        max_tokens,
        tool_choice: ToolChoice::Auto,
    }
}

pub(crate) fn orchestration_worker_model_context(
    session_id: &SessionId,
    run_id: &RunId,
    worker: &WorkerSpec,
) -> ModelCallContext {
    ModelCallContext::new(
        session_id.clone(),
        run_id.clone(),
        format!("opend-core::orchestration_worker:{}", worker.id),
        ModelCallPurpose::Evaluation,
    )
}

pub(crate) fn orchestration_worker_model_turn_start(
    session_id: &SessionId,
    run_id: &RunId,
    worker: &WorkerSpec,
    messages: &[Message],
    allowed_tools: &[EngineActionDefinition],
    temperature: Option<f32>,
    max_tokens: Option<u32>,
) -> WorkerModelTurnStart {
    WorkerModelTurnStart {
        context: orchestration_worker_model_context(session_id, run_id, worker),
        request: orchestration_worker_model_request(
            messages,
            allowed_tools,
            temperature,
            max_tokens,
        ),
    }
}

pub(crate) fn orchestration_worker_call_id_lookup(
    message: &Message,
) -> HashMap<ToolCallId, Option<String>> {
    message
        .tool_calls
        .iter()
        .map(|info| (info.id.clone(), info.call_id.clone()))
        .collect()
}

pub(crate) fn orchestration_worker_completion_round(
    stream_round: OrchestrationWorkerStreamRound,
) -> Result<Option<OrchestrationWorkerCompletionRound>, ModelError> {
    let Some(completion) = stream_round.completion else {
        return Ok(None);
    };
    let usage = completion.usage.clone().or(stream_round.usage);
    let tool_calls = completion.tool_calls_as_calls()?;
    let call_id_lookup = orchestration_worker_call_id_lookup(&completion.message);
    Ok(Some(OrchestrationWorkerCompletionRound {
        completion,
        usage,
        tool_calls,
        call_id_lookup,
        text: stream_round.text,
    }))
}

pub(crate) fn worker_stream_completion_application(
    node: &TaskNode,
    worker: &WorkerSpec,
    stream_round: OrchestrationWorkerStreamRound,
) -> Result<WorkerStreamCompletionApplication, ModelError> {
    match orchestration_worker_completion_round(stream_round)? {
        Some(completion_round) => Ok(WorkerStreamCompletionApplication::Continue(Box::new(
            completion_round,
        ))),
        None => Ok(WorkerStreamCompletionApplication::Complete(Box::new(
            worker_model_stream_missing_completion_execution(node, worker),
        ))),
    }
}

pub(crate) fn worker_stream_round_application(
    node: &TaskNode,
    worker: &WorkerSpec,
    stream_round: Result<OrchestrationWorkerStreamRound, ModelError>,
) -> Result<WorkerStreamCompletionApplication, ModelError> {
    match stream_round {
        Ok(stream_round) => worker_stream_completion_application(node, worker, stream_round),
        Err(error) => Ok(WorkerStreamCompletionApplication::Complete(Box::new(
            worker_model_stream_error_execution(node, worker, &error),
        ))),
    }
}

pub(crate) fn orchestration_worker_completion_text<'a>(
    message: &'a Message,
    round_text: &'a str,
) -> &'a str {
    message
        .content
        .as_deref()
        .filter(|content| !content.trim().is_empty())
        .unwrap_or(round_text)
}

fn worker_tool_allowed_by_kind(kind: WorkerKind, tool: &EngineActionDefinition) -> bool {
    match kind {
        WorkerKind::ContextWorker | WorkerKind::ResearchWorker | WorkerKind::CodeAnalysisWorker => {
            is_read_only_tool(tool)
        }
        WorkerKind::PatchProposalWorker => {
            is_read_only_tool(tool) || is_mutation_preview_tool(tool)
        }
        WorkerKind::VerificationWorker => is_read_only_tool(tool) || is_command_execute_tool(tool),
        WorkerKind::SynthesisWorker | WorkerKind::ValidationGate => false,
    }
}

fn is_read_only_tool(tool: &EngineActionDefinition) -> bool {
    tool.permission_level == PermissionLevel::Read
        && !tool.side_effects.contains(&EngineActionSideEffect::Write)
        && !tool.side_effects.contains(&EngineActionSideEffect::Execute)
}

fn is_mutation_preview_tool(tool: &EngineActionDefinition) -> bool {
    has_capability_tag(tool, "project.write.preview")
        || (tool.name == "preview_mutation" && tool.permission_level == PermissionLevel::Write)
}

fn is_command_execute_tool(tool: &EngineActionDefinition) -> bool {
    has_capability_tag(tool, "command.execute")
        || (tool.name == "run_command" && tool.permission_level == PermissionLevel::Execute)
}

fn has_capability_tag(tool: &EngineActionDefinition, tag: &str) -> bool {
    tool.capability_tags
        .iter()
        .any(|candidate| candidate == tag)
}

pub(crate) fn orchestration_worker_prompt(
    worker: &WorkerSpec,
    task: &crate::TaskCompilation,
    plan: &OrchestrationPlan,
    state: &OrchestrationState,
    allowed_tools: &[EngineActionDefinition],
) -> String {
    let allowed_tool_names = allowed_tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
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
         Allowed capability tags: {}\n\
         Forbidden tools: {}\n\
         Plan id: {}; plan mode: {:?}.\n\
         Current orchestration state: {}\n\
         {}",
        worker.title,
        worker.goal,
        task.primary_goal,
        task.target.kind,
        task.done_when.description,
        allowed_tool_names,
        worker.allowed_capability_tags.join(", "),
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

pub(crate) fn orchestration_evidence_kind(kind: WorkerKind) -> OrchestrationEvidenceKind {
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

pub(crate) fn orchestration_has_cancelled(state: &OrchestrationState) -> bool {
    state
        .blockers
        .iter()
        .any(|blocker| blocker.code == OrchestrationBlockerCode::Cancelled)
}

pub(crate) fn orchestration_has_blockers(state: &OrchestrationState) -> bool {
    !state.blockers.is_empty()
}

pub(crate) fn cancel_orchestration_with_blocker(
    state: &mut OrchestrationState,
    source: impl Into<String>,
) {
    state.status = OrchestrationStatus::Cancelled;
    state.add_blocker(orchestration_blocker(
        OrchestrationBlockerCode::Cancelled,
        "orchestration cancelled",
        source.into(),
    ));
}

pub(crate) fn apply_orchestration_wave_cancellation(
    state: &mut OrchestrationState,
    wave: &ScheduleWave,
    is_cancelled: bool,
) -> bool {
    if is_cancelled {
        cancel_orchestration_with_blocker(state, format!("wave-{}", wave.id));
        true
    } else {
        false
    }
}

pub(crate) fn mark_orchestration_cancelled(state: &mut OrchestrationState) {
    state.status = OrchestrationStatus::Cancelled;
}

pub(crate) fn apply_orchestration_cancelled_status(state: &mut OrchestrationState) -> bool {
    if orchestration_has_cancelled(state) {
        mark_orchestration_cancelled(state);
        true
    } else {
        false
    }
}

pub(crate) fn apply_orchestration_wave_completion(
    state: &mut OrchestrationState,
) -> OrchestrationWaveCompletionApplication {
    if apply_orchestration_cancelled_status(state) {
        OrchestrationWaveCompletionApplication::Cancelled
    } else if orchestration_has_blockers(state) {
        OrchestrationWaveCompletionApplication::Blocked
    } else {
        OrchestrationWaveCompletionApplication::Continue
    }
}

pub(crate) fn mark_orchestration_validated(state: &mut OrchestrationState) -> Result<(), String> {
    state.transition(OrchestrationStatus::Validated)
}

pub(crate) fn mark_orchestration_running(state: &mut OrchestrationState) -> Result<(), String> {
    state.transition(OrchestrationStatus::Running)
}

pub(crate) fn orchestration_status_for_final_outcome(
    outcome: OrchestrationFinalOutcome,
) -> OrchestrationStatus {
    match outcome {
        OrchestrationFinalOutcome::Complete => OrchestrationStatus::Completed,
        OrchestrationFinalOutcome::Blocked => OrchestrationStatus::Blocked,
        OrchestrationFinalOutcome::Incomplete => OrchestrationStatus::Failed,
    }
}

pub(crate) fn apply_orchestration_final_decision(
    task: &crate::TaskCompilation,
    state: &mut OrchestrationState,
) -> OrchestrationFinalDecision {
    let decision = orchestration_final_decision(task, state);
    state.status = orchestration_status_for_final_outcome(decision.outcome);
    decision
}

pub(crate) fn orchestration_finish_reason(outcome: OrchestrationFinalOutcome) -> &'static str {
    match outcome {
        OrchestrationFinalOutcome::Complete => "orchestrated",
        OrchestrationFinalOutcome::Blocked => "orchestration_blocked",
        OrchestrationFinalOutcome::Incomplete => "orchestration_incomplete",
    }
}

pub(crate) fn apply_orchestration_final_run_application(
    task: &crate::TaskCompilation,
    plan: &OrchestrationPlan,
    state: &mut OrchestrationState,
    synthesis_text: Option<&str>,
) -> OrchestrationFinalRunApplication {
    let decision = apply_orchestration_final_decision(task, state);
    OrchestrationFinalRunApplication {
        finish_reason: orchestration_finish_reason(decision.outcome),
        content: deterministic_orchestration_answer(task, plan, state, synthesis_text),
    }
}

pub(crate) fn orchestration_final_response_activity_status(
    task: &crate::TaskCompilation,
    state: &OrchestrationState,
) -> RunActivityStatus {
    if state.status == OrchestrationStatus::Completed
        && task.primary_goal != crate::PrimaryGoal::Extend
    {
        RunActivityStatus::Succeeded
    } else {
        RunActivityStatus::Blocked
    }
}

pub(crate) fn orchestration_should_complete_task_plan(state: &OrchestrationState) -> bool {
    state.status == OrchestrationStatus::Completed
}

pub(crate) fn orchestration_plan_verification_evidence(
    task: &crate::TaskCompilation,
    state: &OrchestrationState,
    content: impl Into<String>,
) -> PlanVerificationEvidence {
    let is_extend_blocker = task.primary_goal == crate::PrimaryGoal::Extend;
    let satisfied_criteria = if state.worker_results.is_empty() {
        Vec::new()
    } else {
        vec!["worker_output_present".to_owned()]
    };
    PlanVerificationEvidence {
        has_tool_evidence: !state.worker_results.is_empty() || !state.evidence.is_empty(),
        has_mutation_evidence: !is_extend_blocker,
        completed_tool_calls: state.worker_results.len(),
        satisfied_criteria,
        intent_contract: is_extend_blocker.then(|| compile_runtime_intent_contract(task, None)),
        is_explicit_blocker: is_extend_blocker,
        final_response: Some(content.into()),
        notes: vec![if is_extend_blocker {
            "orchestration_capability_gap_reported".to_owned()
        } else {
            "orchestration_completed".to_owned()
        }],
    }
}

pub(crate) fn orchestration_worker_activity_id(worker: &WorkerSpec) -> String {
    format!("orchestration:worker:{}", worker.id)
}

pub(crate) fn orchestration_worker_result_activity_status(
    status: WorkerResultStatus,
) -> RunActivityStatus {
    if status == WorkerResultStatus::Success {
        RunActivityStatus::Succeeded
    } else {
        RunActivityStatus::Blocked
    }
}

pub(crate) fn permission_denied_orchestration_tool_blocker(
    call: &EngineCall,
    message: impl Into<String>,
) -> OrchestrationBlocker {
    orchestration_blocker(
        OrchestrationBlockerCode::PermissionDenied,
        message.into(),
        call.name.clone(),
    )
}

pub(crate) fn orchestration_tool_cancelled_before_execution_blocker(
    call: &EngineCall,
) -> OrchestrationBlocker {
    orchestration_blocker(
        OrchestrationBlockerCode::Cancelled,
        "orchestration cancelled before tool execution",
        call.name.clone(),
    )
}

pub(crate) struct OrchestrationActivityPayloadInput<'a> {
    pub(crate) run_id: &'a RunId,
    pub(crate) activity_id: &'a str,
    pub(crate) status: RunActivityStatus,
    pub(crate) title: &'a str,
    pub(crate) detail: Option<String>,
    pub(crate) target: Option<String>,
    pub(crate) diagnostics: RunDiagnostics,
}

pub(crate) fn orchestration_activity_payload(
    input: OrchestrationActivityPayloadInput<'_>,
) -> RunActivityPayload {
    RunActivityPayload {
        activity_id: format!("run:{}:{}", input.run_id.as_str(), input.activity_id),
        kind: RunActivityKind::Thinking,
        status: input.status,
        title: input.title.to_owned(),
        detail: input.detail,
        target: input.target,
        visibility: RunActivityVisibility::Summary,
        evidence_event_ids: Vec::<EventId>::new(),
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: Some(input.diagnostics),
    }
}

pub(crate) fn blocked_worker_execution(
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

pub(crate) fn worker_blocked_execution(
    node: &TaskNode,
    worker: &WorkerSpec,
    code: OrchestrationBlockerCode,
    message: impl Into<String>,
) -> WorkerExecution {
    let blocker = orchestration_blocker(code, message.into(), worker.id.clone());
    blocked_worker_execution(node, Some(worker), blocker)
}

pub(crate) fn missing_worker_execution(node: &TaskNode) -> WorkerExecution {
    let blocker = orchestration_blocker(
        OrchestrationBlockerCode::InvalidPlan,
        format!("node '{}' has no worker", node.id),
        node.id.clone(),
    );
    blocked_worker_execution(node, None, blocker)
}

pub(crate) fn worker_cancelled_execution(node: &TaskNode, worker: &WorkerSpec) -> WorkerExecution {
    worker_blocked_execution(
        node,
        worker,
        OrchestrationBlockerCode::Cancelled,
        "worker cancelled",
    )
}

pub(crate) fn worker_model_error_execution(
    node: &TaskNode,
    worker: &WorkerSpec,
    error: &ModelError,
    cancelled_message: impl Into<String>,
) -> WorkerExecution {
    match error {
        ModelError::Cancelled => worker_blocked_execution(
            node,
            worker,
            OrchestrationBlockerCode::Cancelled,
            cancelled_message,
        ),
        _ => worker_blocked_execution(
            node,
            worker,
            OrchestrationBlockerCode::ModelError,
            error.to_string(),
        ),
    }
}

pub(crate) fn worker_model_error_allows_retry(
    error: &ModelError,
    attempts: u32,
    retry_budget: u32,
) -> bool {
    error.is_transient() && attempts <= retry_budget
}

pub(crate) fn worker_model_request_error_application(
    node: &TaskNode,
    worker: &WorkerSpec,
    error: &ModelError,
    attempts: u32,
    retry_budget: u32,
) -> WorkerModelRequestErrorApplication {
    if worker_model_error_allows_retry(error, attempts, retry_budget) {
        WorkerModelRequestErrorApplication::Retry
    } else {
        WorkerModelRequestErrorApplication::Complete(Box::new(worker_model_error_execution(
            node,
            worker,
            error,
            "worker model request was cancelled",
        )))
    }
}

pub(crate) fn worker_model_stream_error_execution(
    node: &TaskNode,
    worker: &WorkerSpec,
    error: &ModelError,
) -> WorkerExecution {
    worker_model_error_execution(node, worker, error, "worker model stream was cancelled")
}

pub(crate) fn worker_model_stream_missing_completion_execution(
    node: &TaskNode,
    worker: &WorkerSpec,
) -> WorkerExecution {
    worker_blocked_execution(
        node,
        worker,
        OrchestrationBlockerCode::ModelError,
        "worker model stream ended without completion",
    )
}

pub(crate) async fn collect_orchestration_worker_stream(
    mut stream: ModelEventStream,
    attempts: u32,
    retry_budget: u32,
) -> Result<OrchestrationWorkerStreamRound, ModelError> {
    let mut completion = None;
    let mut text = String::new();
    let mut usage = None;
    while let Some(event) = stream.next().await {
        match event {
            Ok(ModelEvent::TextDelta(delta)) => text.push_str(&delta),
            Ok(ModelEvent::Usage(round_usage)) => {
                usage = Some(round_usage);
            }
            Ok(ModelEvent::Done(done)) => {
                completion = Some(done);
                break;
            }
            Ok(ModelEvent::ToolCallDelta(_)) | Ok(ModelEvent::ToolCallCompleted(_)) => {}
            Err(error) if worker_model_error_allows_retry(&error, attempts, retry_budget) => {
                continue;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(OrchestrationWorkerStreamRound {
        completion,
        text,
        usage,
    })
}

pub(crate) fn worker_iteration_budget_exceeded_execution(
    node: &TaskNode,
    worker: &WorkerSpec,
) -> WorkerExecution {
    worker_blocked_execution(
        node,
        worker,
        OrchestrationBlockerCode::BudgetExceeded,
        format!(
            "worker '{}' exceeded iteration budget {}",
            worker.id, worker.max_iterations
        ),
    )
}

pub(crate) fn validation_gate_worker_execution(
    node: &TaskNode,
    worker: Option<&WorkerSpec>,
    state: &OrchestrationState,
) -> WorkerExecution {
    let worker_id = worker
        .map(|worker| worker.id.clone())
        .unwrap_or_else(|| node.id.clone());
    let worker_kind = worker
        .map(|worker| worker.kind)
        .unwrap_or(WorkerKind::ValidationGate);
    if let Some(blocker) = state.blockers.first().cloned() {
        return blocked_worker_execution(node, worker, blocker);
    }
    let evidence_id = format!("orch-evidence-{}-validation", worker_id);
    let evidence = orchestration_evidence_record(
        evidence_id.clone(),
        OrchestrationEvidenceKind::Verification,
        worker_id.clone(),
        json!({
            "worker_results": state.worker_results.len(),
            "patch_proposals": state.patch_proposals.len(),
            "blockers": state.blockers.len(),
        }),
    );
    WorkerExecution {
        worker_result: WorkerResult {
            worker_id,
            kind: worker_kind,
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

pub(crate) fn apply_proposals_worker_execution(
    node: &TaskNode,
    evidence: Vec<OrchestrationEvidence>,
    blockers: Vec<OrchestrationBlocker>,
    tool_results: Vec<Value>,
    evidence_refs: Vec<String>,
) -> WorkerExecution {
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
    WorkerExecution {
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
    }
}

pub(crate) fn apply_proposals_missing_tool_execution(node: &TaskNode) -> WorkerExecution {
    let blocker = orchestration_blocker(
        OrchestrationBlockerCode::UnknownTool,
        "apply_mutation is required to apply orchestration patch proposals",
        node.id.clone(),
    );
    blocked_worker_execution(node, None, blocker)
}

pub(crate) fn apply_proposals_empty_execution(node: &TaskNode) -> WorkerExecution {
    let blocker = orchestration_blocker(
        OrchestrationBlockerCode::InsufficientEvidence,
        "no patch proposals were available to apply",
        node.id.clone(),
    );
    blocked_worker_execution(node, None, blocker)
}

pub(crate) fn apply_proposals_allowed_tool_definitions(
    tools: &[EngineActionDefinition],
) -> Option<Vec<EngineActionDefinition>> {
    tools
        .iter()
        .find(|tool| {
            tool.name == "apply_mutation"
                && tool.permission_level == PermissionLevel::Write
                && has_capability_tag(tool, capability_tag::PROJECT_WRITE)
        })
        .map(|tool| vec![tool.clone()])
}

pub(crate) fn apply_proposals_execution_start(
    node: &TaskNode,
    tools: &[EngineActionDefinition],
    proposals: &[PatchProposal],
) -> ApplyProposalExecutionStart {
    let Some(allowed_tools) = apply_proposals_allowed_tool_definitions(tools) else {
        return ApplyProposalExecutionStart::Blocked(Box::new(
            apply_proposals_missing_tool_execution(node),
        ));
    };
    let proposal_indices = proposed_patch_proposal_indices(proposals);
    if proposal_indices.is_empty() {
        return ApplyProposalExecutionStart::Blocked(Box::new(apply_proposals_empty_execution(
            node,
        )));
    }
    ApplyProposalExecutionStart::Ready {
        allowed_tools,
        proposal_indices,
    }
}

pub(crate) fn initial_apply_proposal_execution_state() -> ApplyProposalExecutionState {
    ApplyProposalExecutionState::default()
}

pub(crate) fn proposed_patch_proposal_indices(proposals: &[PatchProposal]) -> Vec<usize> {
    proposals
        .iter()
        .enumerate()
        .filter_map(|(index, proposal)| {
            (proposal.status == PatchProposalStatus::Proposed).then_some(index)
        })
        .collect()
}

pub(crate) fn apply_proposal_tool_call(proposal: &PatchProposal) -> EngineCall {
    EngineCall {
        id: ToolCallId::new(),
        name: "apply_mutation".to_owned(),
        arguments: proposal.arguments.clone(),
    }
}

pub(crate) fn apply_proposal_result_record(
    node: &TaskNode,
    proposal_id: &str,
    result: &EngineResult,
    evidence_count: usize,
) -> ApplyProposalResultRecord {
    let result_value = serde_json::to_value(result).unwrap_or(Value::Null);
    let evidence_id = format!("orch-evidence-apply-{}", evidence_count + 1);
    let (proposal_status, evidence_kind, blocker) = if result.is_success() {
        (
            PatchProposalStatus::Applied,
            OrchestrationEvidenceKind::PatchApplied,
            None,
        )
    } else {
        let blocker = orchestration_blocker(
            OrchestrationBlockerCode::MutationConflict,
            result
                .error_message()
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| "patch proposal failed to apply".to_owned()),
            node.id.clone(),
        );
        (
            PatchProposalStatus::Conflict,
            OrchestrationEvidenceKind::Blocker,
            Some(blocker),
        )
    };
    let evidence = orchestration_evidence_record(
        evidence_id.clone(),
        evidence_kind,
        node.id.clone(),
        json!({
            "proposal_id": proposal_id,
            "result": result_value,
        }),
    );
    ApplyProposalResultRecord {
        result_value,
        evidence_id,
        evidence,
        proposal_status,
        blocker,
    }
}

pub(crate) fn record_apply_proposal_result(
    node: &TaskNode,
    proposal_id: &str,
    result: &EngineResult,
    evidence: &mut Vec<OrchestrationEvidence>,
    blockers: &mut Vec<OrchestrationBlocker>,
    round: &mut ApplyProposalResultRound,
) -> PatchProposalStatus {
    let record = apply_proposal_result_record(node, proposal_id, result, evidence.len());
    round.tool_results.push(record.result_value);
    let proposal_status = record.proposal_status;
    evidence.push(record.evidence);
    if let Some(blocker) = record.blocker {
        blockers.push(blocker);
    }
    round.evidence_refs.push(record.evidence_id);
    proposal_status
}

pub(crate) fn record_apply_proposal_status_result(
    node: &TaskNode,
    proposal: &mut PatchProposal,
    result: &EngineResult,
    evidence: &mut Vec<OrchestrationEvidence>,
    blockers: &mut Vec<OrchestrationBlocker>,
    round: &mut ApplyProposalResultRound,
) -> PatchProposalStatus {
    let proposal_status =
        record_apply_proposal_result(node, &proposal.id, result, evidence, blockers, round);
    proposal.status = proposal_status;
    proposal_status
}

pub(crate) fn record_apply_proposal_result_application(
    node: &TaskNode,
    proposal: &mut PatchProposal,
    result: &EngineResult,
    evidence: &mut Vec<OrchestrationEvidence>,
    blockers: &mut Vec<OrchestrationBlocker>,
    round: &mut ApplyProposalResultRound,
) -> ApplyProposalResultApplication {
    let proposal_status =
        record_apply_proposal_status_result(node, proposal, result, evidence, blockers, round);
    if proposal_status == PatchProposalStatus::Applied {
        ApplyProposalResultApplication::Continue
    } else {
        ApplyProposalResultApplication::Stop
    }
}

pub(crate) fn record_apply_proposal_result_state_application(
    node: &TaskNode,
    proposal: &mut PatchProposal,
    result: &EngineResult,
    state: &mut ApplyProposalExecutionState,
) -> ApplyProposalResultApplication {
    record_apply_proposal_result_application(
        node,
        proposal,
        result,
        &mut state.evidence,
        &mut state.blockers,
        &mut state.round,
    )
}

pub(crate) fn record_apply_proposal_tool_blocker_application(
    blocker: OrchestrationBlocker,
    blockers: &mut Vec<OrchestrationBlocker>,
) -> ApplyProposalResultApplication {
    blockers.push(blocker);
    ApplyProposalResultApplication::Stop
}

pub(crate) fn apply_proposal_tool_execution_application(
    result: Result<EngineResult, OrchestrationBlocker>,
    state: &mut ApplyProposalExecutionState,
) -> ApplyProposalToolExecutionApplication {
    match result {
        Ok(result) => ApplyProposalToolExecutionApplication::Continue(Box::new(result)),
        Err(blocker) => {
            record_apply_proposal_tool_blocker_application(blocker, &mut state.blockers);
            ApplyProposalToolExecutionApplication::Stop
        }
    }
}

pub(crate) fn record_apply_proposal_tool_execution_state_application(
    node: &TaskNode,
    proposal: &mut PatchProposal,
    result: Result<EngineResult, OrchestrationBlocker>,
    state: &mut ApplyProposalExecutionState,
) -> ApplyProposalResultApplication {
    let result = match apply_proposal_tool_execution_application(result, state) {
        ApplyProposalToolExecutionApplication::Continue(result) => *result,
        ApplyProposalToolExecutionApplication::Stop => return ApplyProposalResultApplication::Stop,
    };
    record_apply_proposal_result_state_application(node, proposal, &result, state)
}

pub(crate) fn apply_proposals_worker_execution_from_state(
    node: &TaskNode,
    state: ApplyProposalExecutionState,
) -> WorkerExecution {
    apply_proposals_worker_execution(
        node,
        state.evidence,
        state.blockers,
        state.round.tool_results,
        state.round.evidence_refs,
    )
}

pub(crate) fn worker_text_completion_execution(
    node: &TaskNode,
    worker: &WorkerSpec,
    input: WorkerTextCompletionExecutionInput<'_>,
) -> WorkerExecution {
    let WorkerTextCompletionExecutionInput {
        mut evidence,
        mut blockers,
        patch_proposals,
        attempts,
        iteration,
        text,
    } = input;
    let guarded = guard_final_answer(text);
    let final_text = Some(guarded.answer.clone());
    let kind = orchestration_evidence_kind(worker.kind);
    let evidence_id = format!("orch-evidence-{}-{}", worker.id, evidence.len() + 1);
    evidence.push(orchestration_evidence_record(
        evidence_id.clone(),
        kind,
        worker.id.clone(),
        json!({
            "summary": guarded.answer,
            "iteration": iteration,
        }),
    ));
    if worker.kind == WorkerKind::PatchProposalWorker && patch_proposals.is_empty() {
        blockers.push(orchestration_blocker(
            OrchestrationBlockerCode::InsufficientEvidence,
            "patch proposal worker completed without preview_mutation evidence",
            worker.id.clone(),
        ));
    }
    worker_execution_from_parts(
        node,
        worker,
        vec![WorkerResult {
            worker_id: worker.id.clone(),
            kind: worker.kind,
            status: if blockers.is_empty() {
                WorkerResultStatus::Success
            } else {
                WorkerResultStatus::Blocked
            },
            summary: final_text.clone().unwrap_or_default(),
            tool_results: Vec::new(),
            evidence_refs: vec![evidence_id],
            attempts,
        }],
        evidence,
        blockers,
        patch_proposals,
        final_text,
    )
}

pub(crate) fn worker_text_completion_round_execution(
    node: &TaskNode,
    worker: &WorkerSpec,
    completion_round: &OrchestrationWorkerCompletionRound,
    input: WorkerTextCompletionRoundExecutionInput,
) -> WorkerExecution {
    let WorkerTextCompletionRoundExecutionInput {
        evidence,
        blockers,
        patch_proposals,
        attempts,
        iteration,
    } = input;
    let text = orchestration_worker_completion_text(
        &completion_round.completion.message,
        completion_round.text.as_str(),
    );
    worker_text_completion_execution(
        node,
        worker,
        WorkerTextCompletionExecutionInput {
            evidence,
            blockers,
            patch_proposals,
            attempts,
            iteration,
            text,
        },
    )
}

pub(crate) fn initial_worker_execution_state(messages: Vec<Message>) -> WorkerExecutionState {
    WorkerExecutionState {
        messages,
        evidence: Vec::new(),
        blockers: Vec::new(),
        patch_proposals: Vec::new(),
    }
}

pub(crate) fn initial_worker_loop_execution_start(
    system_prompt: &str,
    worker: &WorkerSpec,
    task: &crate::TaskCompilation,
    plan: &OrchestrationPlan,
    state: &OrchestrationState,
    tools: &[EngineActionDefinition],
    user_request: &str,
) -> WorkerLoopExecutionStart {
    let allowed_tools = worker_allowed_tool_definitions(worker, tools);
    let state = initial_worker_execution_state(orchestration_worker_initial_messages(
        system_prompt,
        worker,
        task,
        plan,
        state,
        &allowed_tools,
        user_request,
    ));
    WorkerLoopExecutionStart {
        allowed_tools,
        state,
    }
}

pub(crate) fn worker_text_completion_round_execution_from_state(
    node: &TaskNode,
    worker: &WorkerSpec,
    completion_round: &OrchestrationWorkerCompletionRound,
    state: WorkerExecutionState,
    attempts: u32,
    iteration: u32,
) -> WorkerExecution {
    worker_text_completion_round_execution(
        node,
        worker,
        completion_round,
        WorkerTextCompletionRoundExecutionInput {
            evidence: state.evidence,
            blockers: state.blockers,
            patch_proposals: state.patch_proposals,
            attempts,
            iteration,
        },
    )
}

pub(crate) fn start_worker_tool_round(
    completion_round: &OrchestrationWorkerCompletionRound,
    messages: &mut Vec<Message>,
) -> WorkerToolResultRound {
    messages.push(completion_round.completion.message.clone());
    WorkerToolResultRound::default()
}

pub(crate) fn start_worker_state_tool_round(
    completion_round: &OrchestrationWorkerCompletionRound,
    state: &mut WorkerExecutionState,
) -> WorkerToolResultRound {
    start_worker_tool_round(completion_round, &mut state.messages)
}

pub(crate) fn worker_tool_execution_application(
    node: &TaskNode,
    worker: &WorkerSpec,
    result: Result<EngineResult, OrchestrationBlocker>,
) -> WorkerToolExecutionApplication {
    match result {
        Ok(result) => WorkerToolExecutionApplication::Continue(Box::new(result)),
        Err(blocker) => WorkerToolExecutionApplication::Complete(Box::new(
            blocked_worker_execution(node, Some(worker), blocker),
        )),
    }
}

pub(crate) fn worker_tool_result_record(
    worker: &WorkerSpec,
    call: &EngineCall,
    result: &EngineResult,
    evidence_count: usize,
) -> WorkerToolResultRecord {
    let result_value = serde_json::to_value(result).unwrap_or(Value::Null);
    let evidence_id = format!("orch-evidence-{}-{}", worker.id, evidence_count + 1);
    let kind = if worker.kind == WorkerKind::PatchProposalWorker
        && call.name == "preview_mutation"
        && result.is_success()
    {
        OrchestrationEvidenceKind::PatchPreview
    } else {
        orchestration_evidence_kind(worker.kind)
    };
    let evidence = orchestration_evidence_record(
        evidence_id.clone(),
        kind,
        worker.id.clone(),
        json!({
            "tool": call.name,
            "success": result.is_success(),
            "result": result_value,
        }),
    );
    let patch_proposal = if worker.kind == WorkerKind::PatchProposalWorker
        && call.name == "preview_mutation"
        && result.is_success()
    {
        Some(patch_proposal_from_preview(
            &worker.id,
            call.id.as_str(),
            call.arguments.clone(),
            result.data.clone(),
        ))
    } else {
        None
    };
    let blocker = result.is_failure().then(|| {
        orchestration_blocker(
            OrchestrationBlockerCode::ToolError,
            result
                .error_message()
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| format!("tool '{}' failed", call.name)),
            worker.id.clone(),
        )
    });
    WorkerToolResultRecord {
        result_value,
        evidence_id,
        evidence,
        patch_proposal,
        blocker,
    }
}

pub(crate) fn record_worker_tool_result(
    worker: &WorkerSpec,
    call: &EngineCall,
    result: &EngineResult,
    evidence: &mut Vec<OrchestrationEvidence>,
    blockers: &mut Vec<OrchestrationBlocker>,
    patch_proposals: &mut Vec<PatchProposal>,
    round: &mut WorkerToolResultRound,
) {
    let record = worker_tool_result_record(worker, call, result, evidence.len());
    round.tool_results.push(record.result_value);
    evidence.push(record.evidence);
    round.evidence_refs.push(record.evidence_id);
    if let Some(patch_proposal) = record.patch_proposal {
        patch_proposals.push(patch_proposal);
    }
    if let Some(blocker) = record.blocker {
        blockers.push(blocker);
    }
}

pub(crate) fn record_worker_tool_result_and_message(
    worker: &WorkerSpec,
    call: &EngineCall,
    result: &EngineResult,
    input: WorkerToolResultApplicationInput<'_>,
) {
    let WorkerToolResultApplicationInput {
        observation,
        evidence,
        blockers,
        patch_proposals,
        round,
        messages,
    } = input;
    record_worker_tool_result(
        worker,
        call,
        result,
        evidence,
        blockers,
        patch_proposals,
        round,
    );
    messages.push(observation);
}

pub(crate) fn record_worker_tool_result_state_and_message(
    worker: &WorkerSpec,
    call: &EngineCall,
    result: &EngineResult,
    observation: Message,
    state: &mut WorkerExecutionState,
    round: &mut WorkerToolResultRound,
) {
    record_worker_tool_result_and_message(
        worker,
        call,
        result,
        WorkerToolResultApplicationInput {
            observation,
            evidence: &mut state.evidence,
            blockers: &mut state.blockers,
            patch_proposals: &mut state.patch_proposals,
            round,
            messages: &mut state.messages,
        },
    );
}

pub(crate) fn record_worker_tool_execution_state_application(
    node: &TaskNode,
    worker: &WorkerSpec,
    call: &EngineCall,
    result: Result<EngineResult, OrchestrationBlocker>,
    observation: impl FnOnce(&EngineResult) -> Message,
    state: &mut WorkerExecutionState,
    round: &mut WorkerToolResultRound,
) -> WorkerToolExecutionStateApplication {
    let result = match worker_tool_execution_application(node, worker, result) {
        WorkerToolExecutionApplication::Continue(result) => *result,
        WorkerToolExecutionApplication::Complete(execution) => {
            return WorkerToolExecutionStateApplication::Complete(execution);
        }
    };
    let observation = observation(&result);
    record_worker_tool_result_state_and_message(worker, call, &result, observation, state, round);
    WorkerToolExecutionStateApplication::Continue
}

pub(crate) fn forbidden_worker_tool_attempt(
    worker: &WorkerSpec,
    call: &EngineCall,
    forbidden_failures: u32,
) -> ForbiddenWorkerToolAttempt {
    let error_msg = format!(
        "worker '{}' attempted forbidden tool '{}'",
        worker.id, call.name
    );
    let result = EngineResult::fail(&error_msg);
    let blocker = (forbidden_failures > worker.retry_budget).then(|| {
        orchestration_blocker(
            OrchestrationBlockerCode::ForbiddenTool,
            error_msg,
            worker.id.clone(),
        )
    });
    ForbiddenWorkerToolAttempt { result, blocker }
}

pub(crate) fn forbidden_worker_tool_result_message(
    call: &EngineCall,
    content: impl Into<String>,
) -> Message {
    Message {
        role: MessageRole::Tool,
        content: Some(content.into()),
        reasoning_content: None,
        attachments: Vec::new(),
        tool_calls: Vec::new(),
        engine_call_id: Some(call.id.clone()),
    }
}

pub(crate) fn record_forbidden_worker_tool_call(
    node: &TaskNode,
    worker: &WorkerSpec,
    call: &EngineCall,
    attempt: ForbiddenWorkerToolAttempt,
    observation: impl Into<String>,
    messages: &mut Vec<Message>,
) -> Option<WorkerExecution> {
    messages.push(forbidden_worker_tool_result_message(call, observation));
    attempt
        .blocker
        .map(|blocker| blocked_worker_execution(node, Some(worker), blocker))
}

pub(crate) fn record_forbidden_worker_tool_call_application(
    node: &TaskNode,
    worker: &WorkerSpec,
    call: &EngineCall,
    attempt: ForbiddenWorkerToolAttempt,
    observation: impl Into<String>,
    messages: &mut Vec<Message>,
) -> ForbiddenWorkerToolApplication {
    record_forbidden_worker_tool_call(node, worker, call, attempt, observation, messages)
        .map(|execution| ForbiddenWorkerToolApplication::Complete(Box::new(execution)))
        .unwrap_or(ForbiddenWorkerToolApplication::Continue)
}

pub(crate) fn record_forbidden_worker_tool_call_state_application(
    node: &TaskNode,
    worker: &WorkerSpec,
    call: &EngineCall,
    attempt: ForbiddenWorkerToolAttempt,
    observation: impl FnOnce(&EngineResult) -> String,
    messages: &mut Vec<Message>,
) -> ForbiddenWorkerToolApplication {
    let observation = observation(&attempt.result);
    record_forbidden_worker_tool_call_application(
        node,
        worker,
        call,
        attempt,
        observation,
        messages,
    )
}

pub(crate) fn worker_blocked_tool_results_execution(
    node: &TaskNode,
    worker: &WorkerSpec,
    input: WorkerBlockedToolResultsExecutionInput,
) -> WorkerExecution {
    let WorkerBlockedToolResultsExecutionInput {
        evidence,
        blockers,
        patch_proposals,
        tool_results,
        evidence_refs,
        attempts,
    } = input;
    worker_execution_from_parts(
        node,
        worker,
        vec![WorkerResult {
            worker_id: worker.id.clone(),
            kind: worker.kind,
            status: WorkerResultStatus::Blocked,
            summary: blockers
                .iter()
                .map(|blocker| blocker.message.clone())
                .collect::<Vec<_>>()
                .join("; "),
            tool_results,
            evidence_refs,
            attempts,
        }],
        evidence,
        blockers,
        patch_proposals,
        None,
    )
}

pub(crate) fn worker_tool_round_blocked_execution(
    node: &TaskNode,
    worker: &WorkerSpec,
    evidence: &mut Vec<OrchestrationEvidence>,
    blockers: &mut Vec<OrchestrationBlocker>,
    patch_proposals: &mut Vec<PatchProposal>,
    tool_round: WorkerToolResultRound,
    attempts: u32,
) -> Option<WorkerExecution> {
    if blockers.is_empty() {
        return None;
    }

    Some(worker_blocked_tool_results_execution(
        node,
        worker,
        WorkerBlockedToolResultsExecutionInput {
            evidence: std::mem::take(evidence),
            blockers: std::mem::take(blockers),
            patch_proposals: std::mem::take(patch_proposals),
            tool_results: tool_round.tool_results,
            evidence_refs: tool_round.evidence_refs,
            attempts,
        },
    ))
}

pub(crate) fn worker_tool_round_blocked_execution_from_state(
    node: &TaskNode,
    worker: &WorkerSpec,
    state: &mut WorkerExecutionState,
    tool_round: WorkerToolResultRound,
    attempts: u32,
) -> Option<WorkerExecution> {
    worker_tool_round_blocked_execution(
        node,
        worker,
        &mut state.evidence,
        &mut state.blockers,
        &mut state.patch_proposals,
        tool_round,
        attempts,
    )
}

pub(crate) fn worker_execution_from_parts(
    node: &TaskNode,
    worker: &WorkerSpec,
    mut worker_results: Vec<WorkerResult>,
    evidence: Vec<OrchestrationEvidence>,
    blockers: Vec<OrchestrationBlocker>,
    patch_proposals: Vec<PatchProposal>,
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

pub(crate) fn orchestration_plan_uses_multi_worker(plan: &OrchestrationPlan) -> bool {
    plan.mode == opend_orchestration_engine::OrchestrationMode::MultiWorker
}

pub(crate) fn orchestration_schedule_execution_mode(
    wave: &ScheduleWave,
) -> OrchestrationScheduleExecutionMode {
    match wave.parallelism {
        opend_orchestration_engine::ScheduleParallelism::ParallelRead => {
            OrchestrationScheduleExecutionMode::ParallelRead
        }
        opend_orchestration_engine::ScheduleParallelism::Serial => {
            OrchestrationScheduleExecutionMode::Serial
        }
    }
}

pub(crate) fn orchestration_node_execution_kind(node: &TaskNode) -> OrchestrationNodeExecutionKind {
    match node.kind {
        opend_orchestration_engine::TaskNodeKind::ApplyProposals => {
            OrchestrationNodeExecutionKind::ApplyProposals
        }
        opend_orchestration_engine::TaskNodeKind::ValidationGate => {
            OrchestrationNodeExecutionKind::ValidationGate
        }
        opend_orchestration_engine::TaskNodeKind::Worker => OrchestrationNodeExecutionKind::Worker,
    }
}

pub(crate) fn orchestration_serial_node_execution_start(
    node: &TaskNode,
    state: &OrchestrationState,
) -> OrchestrationSerialNodeExecutionStart {
    match orchestration_node_execution_kind(node) {
        OrchestrationNodeExecutionKind::ApplyProposals => {
            OrchestrationSerialNodeExecutionStart::ApplyProposals
        }
        OrchestrationNodeExecutionKind::ValidationGate => {
            OrchestrationSerialNodeExecutionStart::Completed(Box::new(
                validation_gate_worker_execution(node, None, state),
            ))
        }
        OrchestrationNodeExecutionKind::Worker => OrchestrationSerialNodeExecutionStart::Worker,
    }
}

pub(crate) fn orchestration_worker_is_validation_gate(worker: &WorkerSpec) -> bool {
    worker.kind == WorkerKind::ValidationGate
}

pub(crate) fn deterministic_orchestration_answer(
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

pub(crate) fn orchestration_diagnostics(
    state: &OrchestrationState,
    reasons: &[String],
) -> RunDiagnostics {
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
        failure_kind: state
            .blockers
            .last()
            .map(|blocker| format!("{:?}", blocker.code)),
        circuit_breaker: state.blockers.last().and_then(|blocker| {
            if matches!(blocker.code, OrchestrationBlockerCode::ForbiddenTool) {
                Some("worker_forbidden_tool".to_owned())
            } else {
                None
            }
        }),
        recovery_action: state
            .blockers
            .last()
            .map(|_| "review_worker_plan".to_owned()),
        evidence_refs: state
            .evidence
            .iter()
            .map(|evidence| evidence.id.clone())
            .collect(),
        reasons: reasons.to_vec(),
        ..RunDiagnostics::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;

    fn test_tool(
        name: &str,
        permission_level: PermissionLevel,
        capability_tags: &[&str],
        side_effects: Vec<EngineActionSideEffect>,
    ) -> EngineActionDefinition {
        EngineActionDefinition::new(
            name,
            format!("{name} test tool"),
            json!({"type": "object"}),
            permission_level,
        )
        .with_capability_tags(capability_tags.iter().copied())
        .with_side_effects(side_effects)
    }

    fn test_worker(
        kind: WorkerKind,
        allowed_tools: &[&str],
        forbidden_tools: &[&str],
    ) -> WorkerSpec {
        WorkerSpec {
            id: "worker-1".to_owned(),
            kind,
            title: "Test Worker".to_owned(),
            goal: "test worker policy".to_owned(),
            allowed_capability_tags: Vec::new(),
            forbidden_capability_tags: Vec::new(),
            allowed_tools: allowed_tools
                .iter()
                .map(|tool| (*tool).to_owned())
                .collect(),
            forbidden_tools: forbidden_tools
                .iter()
                .map(|tool| (*tool).to_owned())
                .collect(),
            max_iterations: 1,
            retry_budget: 0,
        }
    }

    fn allowed_tool_names(worker: &WorkerSpec, tools: &[EngineActionDefinition]) -> Vec<String> {
        worker_allowed_tool_definitions(worker, tools)
            .into_iter()
            .map(|tool| tool.name)
            .collect()
    }

    fn test_validation_node() -> TaskNode {
        TaskNode {
            id: "validate_node".to_owned(),
            kind: opend_orchestration_engine::TaskNodeKind::ValidationGate,
            worker_id: None,
            requires_serial: true,
        }
    }

    fn test_apply_proposals_node() -> TaskNode {
        TaskNode {
            id: "apply_node".to_owned(),
            kind: opend_orchestration_engine::TaskNodeKind::ApplyProposals,
            worker_id: None,
            requires_serial: true,
        }
    }

    fn test_patch_proposal(id: &str, status: PatchProposalStatus) -> PatchProposal {
        PatchProposal {
            id: id.to_owned(),
            worker_id: "worker-1".to_owned(),
            engine_call_id: format!("call-{id}"),
            path: None,
            arguments: json!({"proposal": id}),
            preview: json!({}),
            diff: None,
            before_hash: None,
            after_hash: None,
            status,
        }
    }

    fn test_schedule_wave(
        parallelism: opend_orchestration_engine::ScheduleParallelism,
    ) -> ScheduleWave {
        ScheduleWave {
            id: 1,
            node_ids: vec!["node-1".to_owned()],
            parallelism,
        }
    }

    fn test_worker_node(worker: &WorkerSpec) -> TaskNode {
        TaskNode {
            id: "worker_node".to_owned(),
            kind: opend_orchestration_engine::TaskNodeKind::Worker,
            worker_id: Some(worker.id.clone()),
            requires_serial: false,
        }
    }

    fn test_orchestration_state() -> OrchestrationState {
        OrchestrationState {
            plan_id: "plan-1".to_owned(),
            run_id: "run-1".to_owned(),
            status: OrchestrationStatus::Running,
            node_results: Vec::new(),
            worker_results: Vec::new(),
            patch_proposals: Vec::new(),
            evidence: Vec::new(),
            blockers: Vec::new(),
            budgets_left: OrchestrationBudgets::default(),
        }
    }

    fn test_plan_with_mode(
        mode: opend_orchestration_engine::OrchestrationMode,
    ) -> OrchestrationPlan {
        OrchestrationPlan {
            schema_version: 1,
            plan_id: "plan-1".to_owned(),
            mode,
            workers: Vec::new(),
            nodes: Vec::new(),
            edges: Vec::new(),
            schedules: Vec::new(),
            budgets: OrchestrationBudgets::default(),
            reasons: Vec::new(),
        }
    }

    fn test_plan_with_worker(worker: WorkerSpec) -> OrchestrationPlan {
        let node = test_worker_node(&worker);
        OrchestrationPlan {
            schema_version: 1,
            plan_id: "plan-1".to_owned(),
            mode: opend_orchestration_engine::OrchestrationMode::MultiWorker,
            workers: vec![worker],
            nodes: vec![node],
            edges: Vec::new(),
            schedules: Vec::new(),
            budgets: OrchestrationBudgets::default(),
            reasons: Vec::new(),
        }
    }

    fn test_runtime_decision(
        request: &str,
        task: &TaskCompilation,
        tools: &[EngineActionDefinition],
        dynamic_policy: &DynamicToolPolicyInput,
    ) -> RuntimeDecision {
        let evidence = crate::CompletionEvidence::default();
        crate::DecisionEngine::new().decide_runtime(crate::DecisionInput {
            user_request: request,
            task,
            tools,
            engine_descriptors: &[],
            registered_tools: &[],
            dynamic_policy,
            project_root: None,
            requirement_analysis: None,
            requirement_analysis_failed: false,
            intent: None,
            evidence: &evidence,
        })
    }

    fn test_orchestration_runtime_config(enabled: bool) -> OrchestrationRuntimeConfig {
        OrchestrationRuntimeConfig {
            enabled,
            runtime_mode: OrchestrationRuntimeMode::Orchestrate,
            budgets: OrchestrationBudgets::default(),
        }
    }

    fn test_model_completion(content: Option<&str>, usage: Option<TokenUsage>) -> ModelCompletion {
        ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: content.map(ToOwned::to_owned),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            },
            finish_reason: Some("stop".to_owned()),
            usage,
        }
    }

    #[test]
    fn orchestration_plan_mode_predicate_only_accepts_multi_worker() {
        let multi_worker =
            test_plan_with_mode(opend_orchestration_engine::OrchestrationMode::MultiWorker);
        let single_runtime =
            test_plan_with_mode(opend_orchestration_engine::OrchestrationMode::SingleRuntime);

        assert!(orchestration_plan_uses_multi_worker(&multi_worker));
        assert!(!orchestration_plan_uses_multi_worker(&single_runtime));
    }

    #[test]
    fn orchestration_plan_helper_preserves_multi_worker_mode() {
        let request = "fix src/main.rs and run tests";
        let mut task = crate::compile_task(request);
        task.primary_goal = crate::PrimaryGoal::Modify;
        task.target.kind = crate::TaskTargetKind::Code;
        task.next_action.kind = crate::NextActionKind::ModifyWorkspace;
        task.confidence = 0.9;
        let tools = vec![
            test_tool(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "search_files",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "apply_mutation",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
            test_tool(
                "run_command",
                PermissionLevel::Execute,
                &["command.execute"],
                vec![EngineActionSideEffect::Execute],
            ),
        ];
        let dynamic_policy = DynamicToolPolicyInput::default();
        let runtime_decision = test_runtime_decision(request, &task, &tools, &dynamic_policy);

        let plan = build_orchestration_plan(OrchestrationPlanInput {
            user_request: request,
            task: &task,
            runtime_decision: &runtime_decision,
            tools: &tools,
            engine_descriptors: &[],
            registered_tools: &[],
            dynamic_policy: &dynamic_policy,
            runtime_config: test_orchestration_runtime_config(true),
        });

        assert!(orchestration_plan_uses_multi_worker(&plan));
        assert!(plan.reasons.iter().any(|reason| reason == "modify_goal"));
        assert!(plan
            .workers
            .iter()
            .any(|worker| worker.kind == WorkerKind::PatchProposalWorker));
    }

    #[test]
    fn orchestration_plan_helper_returns_disabled_plan_when_runtime_is_disabled() {
        let request = "fix src/main.rs and run tests";
        let task = crate::compile_task(request);
        let tools = vec![test_tool(
            "read_file",
            PermissionLevel::Read,
            &["project.read"],
            vec![EngineActionSideEffect::Read],
        )];
        let dynamic_policy = DynamicToolPolicyInput::default();
        let runtime_decision = test_runtime_decision(request, &task, &tools, &dynamic_policy);

        let plan = build_orchestration_plan(OrchestrationPlanInput {
            user_request: request,
            task: &task,
            runtime_decision: &runtime_decision,
            tools: &tools,
            engine_descriptors: &[],
            registered_tools: &[],
            dynamic_policy: &dynamic_policy,
            runtime_config: test_orchestration_runtime_config(false),
        });

        assert_eq!(
            plan.mode,
            opend_orchestration_engine::OrchestrationMode::Disabled
        );
        assert_eq!(plan.reasons, vec!["orchestration_disabled"]);
        assert!(plan.workers.is_empty());
    }

    #[test]
    fn orchestration_lifecycle_helper_validates_unknown_worker_tool() {
        let worker = test_worker(WorkerKind::ContextWorker, &["missing_tool"], &[]);
        let plan = test_plan_with_worker(worker);

        let validation = validate_orchestration_plan(&plan, &[]);

        assert!(!validation.valid);
        assert!(validation
            .errors
            .iter()
            .any(|error| error.code == OrchestrationBlockerCode::UnknownTool));
    }

    #[test]
    fn orchestration_lifecycle_helper_initializes_draft_state() {
        let plan = test_plan_with_mode(opend_orchestration_engine::OrchestrationMode::MultiWorker);

        let state = initial_orchestration_state(&plan, "run-42");

        assert_eq!(state.plan_id, plan.plan_id);
        assert_eq!(state.run_id, "run-42");
        assert_eq!(state.status, OrchestrationStatus::Draft);
        assert_eq!(state.budgets_left, plan.budgets);
        assert!(state.node_results.is_empty());
        assert!(state.worker_results.is_empty());
        assert!(state.blockers.is_empty());
    }

    #[test]
    fn orchestration_worker_for_node_finds_matching_worker() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let plan = test_plan_with_worker(worker);

        let found = orchestration_worker_for_node(&plan, &node).expect("worker");

        assert_eq!(found.id, "worker-1");
        assert_eq!(found.kind, WorkerKind::ContextWorker);
    }

    #[test]
    fn orchestration_worker_for_node_returns_none_without_worker_id() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_apply_proposals_node();
        let plan = test_plan_with_worker(worker);

        assert!(orchestration_worker_for_node(&plan, &node).is_none());
    }

    #[test]
    fn orchestration_worker_for_node_returns_none_for_missing_worker() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let mut node = test_worker_node(&worker);
        node.worker_id = Some("missing-worker".to_owned());
        let plan = test_plan_with_worker(worker);

        assert!(orchestration_worker_for_node(&plan, &node).is_none());
    }

    #[test]
    fn orchestration_node_execution_start_returns_worker_for_runnable_node() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let plan = test_plan_with_worker(worker);
        let state = test_orchestration_state();

        let start = orchestration_node_execution_start(&plan, &state, &node);

        let OrchestrationNodeExecutionStart::Worker(found) = start else {
            panic!("expected runnable worker");
        };
        assert_eq!(found.id, "worker-1");
        assert_eq!(found.kind, WorkerKind::ContextWorker);
    }

    #[test]
    fn orchestration_node_execution_start_completes_missing_worker_node() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let mut node = test_worker_node(&worker);
        node.worker_id = Some("missing-worker".to_owned());
        let plan = test_plan_with_worker(worker);
        let state = test_orchestration_state();

        let start = orchestration_node_execution_start(&plan, &state, &node);

        let OrchestrationNodeExecutionStart::Completed(execution) = start else {
            panic!("expected completed missing worker execution");
        };
        assert_eq!(execution.worker_result.worker_id, "worker_node");
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
        let blocker = execution
            .node_result
            .blocker
            .expect("missing worker blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::InvalidPlan);
        assert_eq!(blocker.source, "worker_node");
    }

    #[test]
    fn orchestration_node_execution_start_completes_validation_gate_worker() {
        let worker = test_worker(WorkerKind::ValidationGate, &[], &[]);
        let node = test_worker_node(&worker);
        let plan = test_plan_with_worker(worker);
        let state = test_orchestration_state();

        let start = orchestration_node_execution_start(&plan, &state, &node);

        let OrchestrationNodeExecutionStart::Completed(execution) = start else {
            panic!("expected completed validation gate execution");
        };
        assert_eq!(execution.worker_result.worker_id, "worker-1");
        assert_eq!(execution.worker_result.kind, WorkerKind::ValidationGate);
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Success);
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Success);
        assert_eq!(execution.evidence.len(), 1);
    }

    #[test]
    fn orchestration_schedule_execution_mode_preserves_wave_parallelism() {
        let parallel_read =
            test_schedule_wave(opend_orchestration_engine::ScheduleParallelism::ParallelRead);
        let serial = test_schedule_wave(opend_orchestration_engine::ScheduleParallelism::Serial);

        assert_eq!(
            orchestration_schedule_execution_mode(&parallel_read),
            OrchestrationScheduleExecutionMode::ParallelRead
        );
        assert_eq!(
            orchestration_schedule_execution_mode(&serial),
            OrchestrationScheduleExecutionMode::Serial
        );
    }

    #[test]
    fn orchestration_schedule_nodes_preserves_order_and_skips_missing_nodes() {
        let mut plan =
            test_plan_with_mode(opend_orchestration_engine::OrchestrationMode::MultiWorker);
        plan.nodes = vec![
            TaskNode {
                id: "node-1".to_owned(),
                kind: opend_orchestration_engine::TaskNodeKind::Worker,
                worker_id: Some("worker-1".to_owned()),
                requires_serial: false,
            },
            TaskNode {
                id: "node-2".to_owned(),
                kind: opend_orchestration_engine::TaskNodeKind::ValidationGate,
                worker_id: None,
                requires_serial: true,
            },
        ];
        let wave = ScheduleWave {
            id: 1,
            node_ids: vec![
                "node-2".to_owned(),
                "missing-node".to_owned(),
                "node-1".to_owned(),
            ],
            parallelism: opend_orchestration_engine::ScheduleParallelism::Serial,
        };

        let nodes = orchestration_schedule_nodes(&plan, &wave);

        assert_eq!(
            nodes
                .iter()
                .map(|node| node.id.as_str())
                .collect::<Vec<_>>(),
            vec!["node-2", "node-1"]
        );
    }

    #[test]
    fn orchestration_node_execution_kind_preserves_task_node_kind() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);

        assert_eq!(
            orchestration_node_execution_kind(&test_apply_proposals_node()),
            OrchestrationNodeExecutionKind::ApplyProposals
        );
        assert_eq!(
            orchestration_node_execution_kind(&test_validation_node()),
            OrchestrationNodeExecutionKind::ValidationGate
        );
        assert_eq!(
            orchestration_node_execution_kind(&test_worker_node(&worker)),
            OrchestrationNodeExecutionKind::Worker
        );
    }

    #[test]
    fn orchestration_serial_node_execution_start_returns_apply_proposals() {
        let state = test_orchestration_state();

        let start = orchestration_serial_node_execution_start(&test_apply_proposals_node(), &state);

        match start {
            OrchestrationSerialNodeExecutionStart::ApplyProposals => {}
            OrchestrationSerialNodeExecutionStart::Worker
            | OrchestrationSerialNodeExecutionStart::Completed(_) => {
                panic!("expected apply proposals serial node execution")
            }
        }
    }

    #[test]
    fn orchestration_serial_node_execution_start_returns_worker() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let state = test_orchestration_state();

        let start = orchestration_serial_node_execution_start(&node, &state);

        match start {
            OrchestrationSerialNodeExecutionStart::Worker => {}
            OrchestrationSerialNodeExecutionStart::ApplyProposals
            | OrchestrationSerialNodeExecutionStart::Completed(_) => {
                panic!("expected worker serial node execution")
            }
        }
    }

    #[test]
    fn orchestration_serial_node_execution_start_completes_validation_gate() {
        let node = test_validation_node();
        let state = test_orchestration_state();

        let start = orchestration_serial_node_execution_start(&node, &state);

        match start {
            OrchestrationSerialNodeExecutionStart::Completed(execution) => {
                assert_eq!(execution.worker_result.worker_id, "validate_node");
                assert_eq!(execution.worker_result.kind, WorkerKind::ValidationGate);
                assert_eq!(execution.worker_result.status, WorkerResultStatus::Success);
                assert_eq!(execution.node_result.status, NodeExecutionStatus::Success);
            }
            OrchestrationSerialNodeExecutionStart::ApplyProposals
            | OrchestrationSerialNodeExecutionStart::Worker => {
                panic!("expected validation gate execution")
            }
        }
    }

    #[test]
    fn orchestration_worker_validation_gate_predicate_checks_worker_kind() {
        let validation_worker = test_worker(WorkerKind::ValidationGate, &[], &[]);
        let context_worker = test_worker(WorkerKind::ContextWorker, &[], &[]);

        assert!(orchestration_worker_is_validation_gate(&validation_worker));
        assert!(!orchestration_worker_is_validation_gate(&context_worker));
    }

    #[test]
    fn orchestration_worker_initial_messages_preserve_prompt_order() {
        let tools = vec![test_tool(
            "read_file",
            PermissionLevel::Read,
            &["project.read"],
            vec![EngineActionSideEffect::Read],
        )];
        let worker = test_worker(WorkerKind::ContextWorker, &["read_file"], &[]);
        let task = crate::compile_task("inspect the project");
        let plan = OrchestrationPlan {
            schema_version: 1,
            plan_id: "plan-1".to_owned(),
            mode: opend_orchestration_engine::OrchestrationMode::MultiWorker,
            workers: vec![worker.clone()],
            nodes: vec![test_worker_node(&worker)],
            edges: Vec::new(),
            schedules: Vec::new(),
            budgets: OrchestrationBudgets::default(),
            reasons: Vec::new(),
        };
        let state = test_orchestration_state();
        let allowed_tools = worker_allowed_tool_definitions(&worker, &tools);

        let messages = orchestration_worker_initial_messages(
            "core system prompt",
            &worker,
            &task,
            &plan,
            &state,
            &allowed_tools,
            "inspect the project",
        );

        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0].role, MessageRole::System);
        assert_eq!(messages[0].content.as_deref(), Some("core system prompt"));
        assert_eq!(messages[1].role, MessageRole::System);
        let worker_prompt = messages[1].content.as_deref().expect("worker prompt");
        assert!(
            worker_prompt.contains("You are Test Worker in a manager-controlled orchestration run")
        );
        assert!(worker_prompt.contains("Allowed tools: read_file"));
        assert_eq!(messages[2].role, MessageRole::User);
        assert_eq!(messages[2].content.as_deref(), Some("inspect the project"));
        for message in messages {
            assert!(message.reasoning_content.is_none());
            assert!(message.attachments.is_empty());
            assert!(message.tool_calls.is_empty());
            assert!(message.engine_call_id.is_none());
        }
    }

    #[test]
    fn orchestration_worker_model_request_preserves_request_shape() {
        let messages = vec![Message {
            role: MessageRole::User,
            content: Some("inspect the project".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }];
        let tools = vec![test_tool(
            "read_file",
            PermissionLevel::Read,
            &["project.read"],
            vec![EngineActionSideEffect::Read],
        )];

        let request = orchestration_worker_model_request(&messages, &tools, Some(0.2), Some(512));

        assert_eq!(request.messages, messages);
        assert_eq!(request.tools, tools);
        assert_eq!(request.temperature, Some(0.2));
        assert_eq!(request.max_tokens, Some(512));
        assert_eq!(request.tool_choice, ToolChoice::Auto);
    }

    #[test]
    fn orchestration_worker_model_context_preserves_worker_caller() {
        let worker = test_worker(WorkerKind::ResearchWorker, &[], &[]);
        let session_id = SessionId::from("session-1");
        let run_id = RunId::from("run-1");

        let context = orchestration_worker_model_context(&session_id, &run_id, &worker);

        assert_eq!(context.session_id, session_id);
        assert_eq!(context.run_id, run_id);
        assert_eq!(context.caller, "opend-core::orchestration_worker:worker-1");
        assert_eq!(context.purpose, ModelCallPurpose::Evaluation);
    }

    #[test]
    fn orchestration_worker_model_turn_start_preserves_context_and_request() {
        let worker = test_worker(WorkerKind::ResearchWorker, &["read_file"], &[]);
        let session_id = SessionId::from("session-1");
        let run_id = RunId::from("run-1");
        let messages = vec![Message {
            role: MessageRole::User,
            content: Some("inspect the project".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }];
        let tools = vec![test_tool(
            "read_file",
            PermissionLevel::Read,
            &["project.read"],
            vec![EngineActionSideEffect::Read],
        )];

        let start = orchestration_worker_model_turn_start(
            &session_id,
            &run_id,
            &worker,
            &messages,
            &tools,
            Some(0.2),
            Some(512),
        );

        assert_eq!(start.context.session_id, session_id);
        assert_eq!(start.context.run_id, run_id);
        assert_eq!(
            start.context.caller,
            "opend-core::orchestration_worker:worker-1"
        );
        assert_eq!(start.context.purpose, ModelCallPurpose::Evaluation);
        assert_eq!(start.request.messages, messages);
        assert_eq!(start.request.tools, tools);
        assert_eq!(start.request.temperature, Some(0.2));
        assert_eq!(start.request.max_tokens, Some(512));
        assert_eq!(start.request.tool_choice, ToolChoice::Auto);
    }

    #[tokio::test]
    async fn collect_orchestration_worker_stream_collects_text_usage_and_completion() {
        let usage = TokenUsage {
            prompt_tokens: 1,
            completion_tokens: 2,
            total_tokens: 3,
        };
        let completion = test_model_completion(Some("done"), None);
        let stream = Box::pin(stream::iter(vec![
            Ok(ModelEvent::TextDelta("hello ".to_owned())),
            Ok(ModelEvent::Usage(usage.clone())),
            Ok(ModelEvent::TextDelta("worker".to_owned())),
            Ok(ModelEvent::Done(completion.clone())),
        ]));

        let round = collect_orchestration_worker_stream(stream, 1, 0)
            .await
            .expect("stream round");

        assert_eq!(round.text, "hello worker");
        assert_eq!(round.usage, Some(usage));
        assert_eq!(round.completion, Some(completion));
    }

    #[tokio::test]
    async fn collect_orchestration_worker_stream_continues_after_transient_error_with_budget() {
        let completion = test_model_completion(Some("done"), None);
        let stream = Box::pin(stream::iter(vec![
            Ok(ModelEvent::TextDelta("before ".to_owned())),
            Err(ModelError::Timeout),
            Ok(ModelEvent::TextDelta("after".to_owned())),
            Ok(ModelEvent::Done(completion.clone())),
        ]));

        let round = collect_orchestration_worker_stream(stream, 1, 1)
            .await
            .expect("stream round");

        assert_eq!(round.text, "before after");
        assert_eq!(round.completion, Some(completion));
    }

    #[tokio::test]
    async fn collect_orchestration_worker_stream_returns_non_transient_error() {
        let stream = Box::pin(stream::iter(vec![
            Ok(ModelEvent::TextDelta("before".to_owned())),
            Err(ModelError::Provider("provider unavailable".to_owned())),
        ]));

        let result = collect_orchestration_worker_stream(stream, 1, 1).await;

        match result {
            Err(ModelError::Provider(message)) => assert_eq!(message, "provider unavailable"),
            _ => panic!("expected provider error"),
        }
    }

    #[test]
    fn orchestration_worker_call_id_lookup_preserves_optional_call_ids() {
        let message = Message {
            role: MessageRole::Assistant,
            content: None,
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: vec![
                opend_protocol::ToolCallInfo {
                    id: ToolCallId::from("item-1"),
                    call_id: Some("response-call-1".to_owned()),
                    name: "read_file".to_owned(),
                    arguments: "{}".to_owned(),
                },
                opend_protocol::ToolCallInfo {
                    id: ToolCallId::from("item-2"),
                    call_id: None,
                    name: "read_file".to_owned(),
                    arguments: "{}".to_owned(),
                },
            ],
            engine_call_id: None,
        };

        let lookup = orchestration_worker_call_id_lookup(&message);

        assert_eq!(
            lookup.get(&ToolCallId::from("item-1")),
            Some(&Some("response-call-1".to_owned()))
        );
        assert_eq!(lookup.get(&ToolCallId::from("item-2")), Some(&None));
    }

    #[test]
    fn orchestration_worker_completion_round_returns_none_without_completion() {
        let stream_round = OrchestrationWorkerStreamRound {
            completion: None,
            text: "partial text".to_owned(),
            usage: Some(TokenUsage {
                prompt_tokens: 1,
                completion_tokens: 2,
                total_tokens: 3,
            }),
        };

        let round =
            orchestration_worker_completion_round(stream_round).expect("completion round result");

        assert!(round.is_none());
    }

    #[test]
    fn orchestration_worker_completion_round_extracts_usage_tools_and_call_lookup() {
        let completion_usage = TokenUsage {
            prompt_tokens: 3,
            completion_tokens: 4,
            total_tokens: 7,
        };
        let stream_usage = TokenUsage {
            prompt_tokens: 1,
            completion_tokens: 2,
            total_tokens: 3,
        };
        let completion = ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: None,
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: vec![opend_protocol::ToolCallInfo {
                    id: ToolCallId::from("item-1"),
                    call_id: Some("response-call-1".to_owned()),
                    name: "read_file".to_owned(),
                    arguments: "{\"path\":\"README.md\"}".to_owned(),
                }],
                engine_call_id: None,
            },
            finish_reason: Some("tool_calls".to_owned()),
            usage: Some(completion_usage.clone()),
        };
        let stream_round = OrchestrationWorkerStreamRound {
            completion: Some(completion.clone()),
            text: "stream text".to_owned(),
            usage: Some(stream_usage),
        };

        let round = orchestration_worker_completion_round(stream_round)
            .expect("completion round result")
            .expect("completion round");

        assert_eq!(round.completion, completion);
        assert_eq!(round.usage, Some(completion_usage));
        assert_eq!(round.text, "stream text");
        assert_eq!(round.tool_calls.len(), 1);
        assert_eq!(round.tool_calls[0].id, ToolCallId::from("item-1"));
        assert_eq!(round.tool_calls[0].name, "read_file");
        assert_eq!(round.tool_calls[0].arguments, json!({"path": "README.md"}));
        assert_eq!(
            round.call_id_lookup.get(&ToolCallId::from("item-1")),
            Some(&Some("response-call-1".to_owned()))
        );
    }

    #[test]
    fn worker_stream_completion_application_continues_with_completion_round() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let completion_usage = TokenUsage {
            prompt_tokens: 3,
            completion_tokens: 4,
            total_tokens: 7,
        };
        let stream_usage = TokenUsage {
            prompt_tokens: 1,
            completion_tokens: 2,
            total_tokens: 3,
        };
        let completion = ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: None,
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: vec![opend_protocol::ToolCallInfo {
                    id: ToolCallId::from("item-1"),
                    call_id: Some("response-call-1".to_owned()),
                    name: "read_file".to_owned(),
                    arguments: "{\"path\":\"README.md\"}".to_owned(),
                }],
                engine_call_id: None,
            },
            finish_reason: Some("tool_calls".to_owned()),
            usage: Some(completion_usage.clone()),
        };
        let stream_round = OrchestrationWorkerStreamRound {
            completion: Some(completion.clone()),
            text: "stream text".to_owned(),
            usage: Some(stream_usage),
        };

        let application = worker_stream_completion_application(&node, &worker, stream_round)
            .expect("stream completion application");

        match application {
            WorkerStreamCompletionApplication::Continue(round) => {
                assert_eq!(round.completion, completion);
                assert_eq!(round.usage, Some(completion_usage));
                assert_eq!(round.text, "stream text");
                assert_eq!(round.tool_calls.len(), 1);
                assert_eq!(round.tool_calls[0].id, ToolCallId::from("item-1"));
                assert_eq!(round.tool_calls[0].name, "read_file");
                assert_eq!(round.tool_calls[0].arguments, json!({"path": "README.md"}));
                assert_eq!(
                    round.call_id_lookup.get(&ToolCallId::from("item-1")),
                    Some(&Some("response-call-1".to_owned()))
                );
            }
            WorkerStreamCompletionApplication::Complete(_) => {
                panic!("expected completion round continuation");
            }
        }
    }

    #[test]
    fn worker_stream_completion_application_completes_without_completion() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let stream_round = OrchestrationWorkerStreamRound {
            completion: None,
            text: "partial text".to_owned(),
            usage: Some(TokenUsage {
                prompt_tokens: 1,
                completion_tokens: 2,
                total_tokens: 3,
            }),
        };

        let application = worker_stream_completion_application(&node, &worker, stream_round)
            .expect("stream completion application");

        match application {
            WorkerStreamCompletionApplication::Complete(execution) => {
                assert_eq!(execution.worker_result.worker_id, "worker-1");
                assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
                assert_eq!(
                    execution.worker_result.summary,
                    "worker model stream ended without completion"
                );
                assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
                let blocker = execution.node_result.blocker.expect("model blocker");
                assert_eq!(blocker.code, OrchestrationBlockerCode::ModelError);
                assert_eq!(
                    blocker.message,
                    "worker model stream ended without completion"
                );
                assert_eq!(blocker.source, "worker-1");
                assert_eq!(execution.blockers, vec![blocker]);
            }
            WorkerStreamCompletionApplication::Continue(_) => {
                panic!("expected missing completion execution");
            }
        }
    }

    #[test]
    fn worker_stream_round_application_completes_on_stream_error() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);

        let application = worker_stream_round_application(
            &node,
            &worker,
            Err(ModelError::Provider("provider unavailable".to_owned())),
        )
        .expect("stream round application");

        match application {
            WorkerStreamCompletionApplication::Complete(execution) => {
                assert_eq!(execution.worker_result.worker_id, "worker-1");
                assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
                assert_eq!(
                    execution.worker_result.summary,
                    "model provider error: provider unavailable"
                );
                assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
                let blocker = execution.node_result.blocker.expect("model blocker");
                assert_eq!(blocker.code, OrchestrationBlockerCode::ModelError);
                assert_eq!(
                    blocker.message,
                    "model provider error: provider unavailable"
                );
                assert_eq!(blocker.source, "worker-1");
                assert_eq!(execution.blockers, vec![blocker]);
            }
            WorkerStreamCompletionApplication::Continue(_) => {
                panic!("expected stream error execution");
            }
        }
    }

    #[test]
    fn orchestration_worker_completion_text_prefers_non_empty_message_content() {
        let message = Message {
            role: MessageRole::Assistant,
            content: Some("final worker summary".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        };

        assert_eq!(
            orchestration_worker_completion_text(&message, "stream summary"),
            "final worker summary"
        );
    }

    #[test]
    fn orchestration_worker_completion_text_falls_back_for_blank_message_content() {
        let message = Message {
            role: MessageRole::Assistant,
            content: Some("  \n\t ".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        };

        assert_eq!(
            orchestration_worker_completion_text(&message, "stream summary"),
            "stream summary"
        );
    }

    #[test]
    fn worker_blocked_execution_records_cancelled_status() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);

        let execution = worker_blocked_execution(
            &node,
            &worker,
            OrchestrationBlockerCode::Cancelled,
            "worker cancelled",
        );

        assert_eq!(execution.worker_result.worker_id, "worker-1");
        assert_eq!(execution.worker_result.kind, WorkerKind::ContextWorker);
        assert_eq!(
            execution.worker_result.status,
            WorkerResultStatus::Cancelled
        );
        assert_eq!(execution.worker_result.summary, "worker cancelled");
        assert_eq!(execution.node_result.node_id, "worker_node");
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
        let blocker = execution.node_result.blocker.expect("cancelled blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::Cancelled);
        assert_eq!(blocker.message, "worker cancelled");
        assert_eq!(blocker.source, "worker-1");
        assert!(execution.evidence.is_empty());
        assert_eq!(execution.blockers, vec![blocker]);
        assert!(execution.patch_proposals.is_empty());
        assert!(execution.final_text.is_none());
    }

    #[test]
    fn missing_worker_execution_records_invalid_plan_blocker() {
        let node = TaskNode {
            id: "missing-worker-node".to_owned(),
            kind: opend_orchestration_engine::TaskNodeKind::Worker,
            worker_id: Some("unknown-worker".to_owned()),
            requires_serial: false,
        };

        let execution = missing_worker_execution(&node);

        assert_eq!(execution.worker_result.worker_id, "missing-worker-node");
        assert_eq!(execution.worker_result.kind, WorkerKind::ValidationGate);
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(
            execution.worker_result.summary,
            "node 'missing-worker-node' has no worker"
        );
        assert_eq!(execution.node_result.node_id, "missing-worker-node");
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
        let blocker = execution.node_result.blocker.expect("invalid plan blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::InvalidPlan);
        assert_eq!(blocker.message, "node 'missing-worker-node' has no worker");
        assert_eq!(blocker.source, "missing-worker-node");
        assert_eq!(execution.blockers, vec![blocker]);
        assert!(execution.evidence.is_empty());
        assert!(execution.patch_proposals.is_empty());
        assert!(execution.final_text.is_none());
    }

    #[test]
    fn worker_cancelled_execution_records_fixed_cancelled_message() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);

        let execution = worker_cancelled_execution(&node, &worker);

        assert_eq!(execution.worker_result.worker_id, "worker-1");
        assert_eq!(
            execution.worker_result.status,
            WorkerResultStatus::Cancelled
        );
        assert_eq!(execution.worker_result.summary, "worker cancelled");
        let blocker = execution.node_result.blocker.expect("cancelled blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::Cancelled);
        assert_eq!(blocker.message, "worker cancelled");
        assert_eq!(blocker.source, "worker-1");
        assert_eq!(execution.blockers, vec![blocker]);
    }

    #[test]
    fn worker_model_error_execution_records_cancelled_stage_message() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);

        let execution = worker_model_error_execution(
            &node,
            &worker,
            &ModelError::Cancelled,
            "worker model stream was cancelled",
        );

        assert_eq!(execution.worker_result.worker_id, "worker-1");
        assert_eq!(
            execution.worker_result.status,
            WorkerResultStatus::Cancelled
        );
        assert_eq!(
            execution.worker_result.summary,
            "worker model stream was cancelled"
        );
        let blocker = execution.node_result.blocker.expect("cancelled blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::Cancelled);
        assert_eq!(blocker.message, "worker model stream was cancelled");
        assert_eq!(blocker.source, "worker-1");
        assert_eq!(execution.blockers, vec![blocker]);
    }

    #[test]
    fn worker_model_error_execution_records_provider_error_message() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let error = ModelError::Provider("provider unavailable".to_owned());

        let execution =
            worker_model_error_execution(&node, &worker, &error, "worker model was cancelled");

        assert_eq!(execution.worker_result.worker_id, "worker-1");
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(
            execution.worker_result.summary,
            "model provider error: provider unavailable"
        );
        let blocker = execution.node_result.blocker.expect("model blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::ModelError);
        assert_eq!(
            blocker.message,
            "model provider error: provider unavailable"
        );
        assert_eq!(blocker.source, "worker-1");
        assert_eq!(execution.blockers, vec![blocker]);
    }

    #[test]
    fn worker_model_error_allows_retry_for_transient_error_with_budget() {
        assert!(worker_model_error_allows_retry(&ModelError::Timeout, 1, 1));
    }

    #[test]
    fn worker_model_error_allows_retry_rejects_exhausted_budget() {
        assert!(!worker_model_error_allows_retry(&ModelError::Timeout, 2, 1));
    }

    #[test]
    fn worker_model_error_allows_retry_rejects_non_transient_error() {
        let error = ModelError::Provider("provider unavailable".to_owned());

        assert!(!worker_model_error_allows_retry(&error, 1, 1));
    }

    #[test]
    fn worker_model_request_error_application_retries_transient_error_with_budget() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);

        let application =
            worker_model_request_error_application(&node, &worker, &ModelError::Timeout, 1, 1);

        assert!(matches!(
            application,
            WorkerModelRequestErrorApplication::Retry
        ));
    }

    #[test]
    fn worker_model_request_error_application_completes_provider_error() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let error = ModelError::Provider("provider unavailable".to_owned());

        let application = worker_model_request_error_application(&node, &worker, &error, 1, 1);

        let WorkerModelRequestErrorApplication::Complete(execution) = application else {
            panic!("expected completed provider error execution");
        };
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(
            execution.worker_result.summary,
            "model provider error: provider unavailable"
        );
        let blocker = execution.node_result.blocker.expect("model blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::ModelError);
    }

    #[test]
    fn worker_model_request_error_application_completes_cancelled_error() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);

        let application =
            worker_model_request_error_application(&node, &worker, &ModelError::Cancelled, 1, 1);

        let WorkerModelRequestErrorApplication::Complete(execution) = application else {
            panic!("expected completed cancelled error execution");
        };
        assert_eq!(
            execution.worker_result.status,
            WorkerResultStatus::Cancelled
        );
        assert_eq!(
            execution.worker_result.summary,
            "worker model request was cancelled"
        );
        let blocker = execution.node_result.blocker.expect("cancelled blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::Cancelled);
    }

    #[test]
    fn worker_model_stream_error_execution_records_cancelled_stage_message() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);

        let execution = worker_model_stream_error_execution(&node, &worker, &ModelError::Cancelled);

        assert_eq!(
            execution.worker_result.status,
            WorkerResultStatus::Cancelled
        );
        assert_eq!(
            execution.worker_result.summary,
            "worker model stream was cancelled"
        );
        let blocker = execution.node_result.blocker.expect("cancelled blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::Cancelled);
        assert_eq!(blocker.message, "worker model stream was cancelled");
    }

    #[test]
    fn worker_model_stream_error_execution_records_provider_error() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let error = ModelError::Provider("provider unavailable".to_owned());

        let execution = worker_model_stream_error_execution(&node, &worker, &error);

        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(
            execution.worker_result.summary,
            "model provider error: provider unavailable"
        );
        let blocker = execution.node_result.blocker.expect("model blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::ModelError);
    }

    #[test]
    fn worker_model_stream_missing_completion_execution_records_model_error() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);

        let execution = worker_model_stream_missing_completion_execution(&node, &worker);

        assert_eq!(execution.worker_result.worker_id, "worker-1");
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(
            execution.worker_result.summary,
            "worker model stream ended without completion"
        );
        let blocker = execution.node_result.blocker.expect("model blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::ModelError);
        assert_eq!(
            blocker.message,
            "worker model stream ended without completion"
        );
        assert_eq!(blocker.source, "worker-1");
        assert_eq!(execution.blockers, vec![blocker]);
    }

    #[test]
    fn worker_iteration_budget_exceeded_execution_records_budget_blocker() {
        let mut worker = test_worker(WorkerKind::VerificationWorker, &[], &[]);
        worker.max_iterations = 3;
        let node = test_worker_node(&worker);

        let execution = worker_iteration_budget_exceeded_execution(&node, &worker);

        assert_eq!(execution.worker_result.worker_id, "worker-1");
        assert_eq!(execution.worker_result.kind, WorkerKind::VerificationWorker);
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(
            execution.worker_result.summary,
            "worker 'worker-1' exceeded iteration budget 3"
        );
        let blocker = execution.node_result.blocker.expect("budget blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::BudgetExceeded);
        assert_eq!(
            blocker.message,
            "worker 'worker-1' exceeded iteration budget 3"
        );
        assert_eq!(blocker.source, "worker-1");
        assert_eq!(execution.blockers, vec![blocker]);
    }

    #[test]
    fn worker_blocked_tool_results_execution_preserves_tool_round_records() {
        let worker = test_worker(WorkerKind::VerificationWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let evidence = vec![orchestration_evidence_record(
            "orch-evidence-worker-1-1",
            OrchestrationEvidenceKind::Verification,
            "worker-1",
            json!({"tool": "run_command"}),
        )];
        let blockers = vec![
            opend_orchestration_engine::blocker(
                OrchestrationBlockerCode::ToolError,
                "tests failed",
                "worker-1",
            ),
            opend_orchestration_engine::blocker(
                OrchestrationBlockerCode::InsufficientEvidence,
                "missing verification evidence",
                "worker-1",
            ),
        ];
        let patch_proposals = vec![PatchProposal {
            id: "proposal-1".to_owned(),
            worker_id: "worker-1".to_owned(),
            engine_call_id: "call-1".to_owned(),
            path: Some("src/lib.rs".to_owned()),
            arguments: json!({"path": "src/lib.rs"}),
            preview: json!({}),
            diff: Some("diff".to_owned()),
            before_hash: None,
            after_hash: None,
            status: PatchProposalStatus::Proposed,
        }];
        let tool_results = vec![json!({"summary": "tests failed"})];
        let evidence_refs = vec!["orch-evidence-worker-1-1".to_owned()];

        let execution = worker_blocked_tool_results_execution(
            &node,
            &worker,
            WorkerBlockedToolResultsExecutionInput {
                evidence: evidence.clone(),
                blockers: blockers.clone(),
                patch_proposals: patch_proposals.clone(),
                tool_results: tool_results.clone(),
                evidence_refs: evidence_refs.clone(),
                attempts: 2,
            },
        );

        assert_eq!(execution.worker_result.worker_id, "worker-1");
        assert_eq!(execution.worker_result.kind, WorkerKind::VerificationWorker);
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(
            execution.worker_result.summary,
            "tests failed; missing verification evidence"
        );
        assert_eq!(execution.worker_result.tool_results, tool_results);
        assert_eq!(execution.worker_result.evidence_refs, evidence_refs);
        assert_eq!(execution.worker_result.attempts, 2);
        assert_eq!(execution.node_result.node_id, "worker_node");
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
        assert_eq!(execution.node_result.blocker, blockers.first().cloned());
        assert_eq!(execution.evidence, evidence);
        assert_eq!(execution.blockers, blockers);
        assert_eq!(execution.patch_proposals, patch_proposals);
        assert!(execution.final_text.is_none());
    }

    #[test]
    fn worker_tool_round_blocked_execution_continues_without_draining_when_no_blockers() {
        let worker = test_worker(WorkerKind::VerificationWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let mut evidence = vec![orchestration_evidence_record(
            "orch-evidence-worker-1-1",
            OrchestrationEvidenceKind::Verification,
            "worker-1",
            json!({"tool": "run_command"}),
        )];
        let expected_evidence = evidence.clone();
        let mut blockers = Vec::new();
        let mut patch_proposals = vec![test_patch_proposal(
            "proposal-1",
            PatchProposalStatus::Proposed,
        )];
        let expected_patch_proposals = patch_proposals.clone();

        let execution = worker_tool_round_blocked_execution(
            &node,
            &worker,
            &mut evidence,
            &mut blockers,
            &mut patch_proposals,
            WorkerToolResultRound::default(),
            1,
        );

        assert!(execution.is_none());
        assert_eq!(evidence, expected_evidence);
        assert!(blockers.is_empty());
        assert_eq!(patch_proposals, expected_patch_proposals);
    }

    #[test]
    fn worker_tool_round_blocked_execution_transfers_accumulated_tool_round_records() {
        let worker = test_worker(WorkerKind::VerificationWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let mut evidence = vec![orchestration_evidence_record(
            "orch-evidence-worker-1-1",
            OrchestrationEvidenceKind::Verification,
            "worker-1",
            json!({"tool": "run_command"}),
        )];
        let expected_evidence = evidence.clone();
        let mut blockers = vec![opend_orchestration_engine::blocker(
            OrchestrationBlockerCode::ToolError,
            "tests failed",
            "worker-1",
        )];
        let expected_blockers = blockers.clone();
        let mut patch_proposals = vec![test_patch_proposal(
            "proposal-1",
            PatchProposalStatus::Proposed,
        )];
        let expected_patch_proposals = patch_proposals.clone();
        let tool_results = vec![json!({"summary": "tests failed"})];
        let evidence_refs = vec!["orch-evidence-worker-1-1".to_owned()];

        let execution = worker_tool_round_blocked_execution(
            &node,
            &worker,
            &mut evidence,
            &mut blockers,
            &mut patch_proposals,
            WorkerToolResultRound {
                tool_results: tool_results.clone(),
                evidence_refs: evidence_refs.clone(),
            },
            2,
        )
        .expect("blocked worker execution");

        assert!(evidence.is_empty());
        assert!(blockers.is_empty());
        assert!(patch_proposals.is_empty());
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(execution.worker_result.tool_results, tool_results);
        assert_eq!(execution.worker_result.evidence_refs, evidence_refs);
        assert_eq!(execution.worker_result.attempts, 2);
        assert_eq!(execution.evidence, expected_evidence);
        assert_eq!(execution.blockers, expected_blockers);
        assert_eq!(execution.patch_proposals, expected_patch_proposals);
    }

    #[test]
    fn orchestration_runtime_state_includes_worker_graph_effective_tools() {
        let tools = vec![
            test_tool(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "preview_mutation",
                PermissionLevel::Write,
                &["project.write.preview"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "apply_mutation",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
        ];
        let worker = test_worker(
            WorkerKind::PatchProposalWorker,
            &["read_file", "preview_mutation", "apply_mutation"],
            &[],
        );
        let plan = OrchestrationPlan {
            schema_version: 1,
            plan_id: "plan-1".to_owned(),
            mode: opend_orchestration_engine::OrchestrationMode::MultiWorker,
            workers: vec![worker.clone()],
            nodes: vec![TaskNode {
                id: "patch_node".to_owned(),
                kind: opend_orchestration_engine::TaskNodeKind::Worker,
                worker_id: Some(worker.id.clone()),
                requires_serial: true,
            }],
            edges: Vec::new(),
            schedules: Vec::new(),
            budgets: opend_orchestration_engine::OrchestrationBudgets::default(),
            reasons: vec!["modify_task_requires_managed_write_flow".to_owned()],
        };
        let mut state =
            opend_orchestration_engine::OrchestrationEngine::new().initial_state(&plan, "run-1");
        state.status = OrchestrationStatus::Running;
        state.record_worker_result(WorkerResult {
            worker_id: worker.id.clone(),
            kind: worker.kind,
            status: WorkerResultStatus::Success,
            summary: "preview ready".to_owned(),
            tool_results: Vec::new(),
            evidence_refs: vec!["evidence-1".to_owned()],
            attempts: 1,
        });

        let value = orchestration_runtime_state(&RunId::from("run-1"), &plan, &state, &tools);

        assert_eq!(value["run_id"], json!("run-1"));
        assert_eq!(
            value["orchestration_worker_graph"]["plan_id"],
            json!("plan-1")
        );
        let workers = value["orchestration_worker_graph"]["workers"]
            .as_array()
            .expect("worker graph workers");
        let projected = &workers[0];
        assert_eq!(projected["status"], json!("success"));
        assert_eq!(projected["summary"], json!("preview ready"));
        let effective_tools = projected["effective_tools"]
            .as_array()
            .expect("effective tools");
        let effective_names = effective_tools
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect::<Vec<_>>();
        assert_eq!(effective_names, vec!["read_file", "preview_mutation"]);
    }

    #[test]
    fn read_only_worker_receives_only_read_safe_tools() {
        let tools = vec![
            test_tool(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "write_file",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
            test_tool(
                "run_command",
                PermissionLevel::Execute,
                &["command.execute"],
                vec![
                    EngineActionSideEffect::Read,
                    EngineActionSideEffect::Write,
                    EngineActionSideEffect::Execute,
                ],
            ),
            test_tool(
                "tool_registry_invoke",
                PermissionLevel::Execute,
                &["plugin.call"],
                vec![EngineActionSideEffect::Execute],
            ),
        ];
        let worker = test_worker(
            WorkerKind::CodeAnalysisWorker,
            &[
                "read_file",
                "write_file",
                "run_command",
                "tool_registry_invoke",
            ],
            &[],
        );

        assert_eq!(allowed_tool_names(&worker, &tools), vec!["read_file"]);
    }

    #[test]
    fn worker_allowed_tools_enforce_allowed_capability_tags() {
        let tools = vec![
            test_tool(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "run_command",
                PermissionLevel::Execute,
                &["command.execute"],
                vec![EngineActionSideEffect::Execute],
            ),
        ];
        let mut worker = test_worker(
            WorkerKind::VerificationWorker,
            &["read_file", "run_command"],
            &[],
        );
        worker.allowed_capability_tags = vec![capability_tag::PROJECT_READ.to_owned()];

        assert_eq!(allowed_tool_names(&worker, &tools), vec!["read_file"]);
    }

    #[test]
    fn worker_allowed_tools_enforce_forbidden_capability_tags() {
        let tools = vec![test_tool(
            "plugin_reader",
            PermissionLevel::Read,
            &["plugin.call"],
            vec![EngineActionSideEffect::Read],
        )];
        let mut worker = test_worker(WorkerKind::ContextWorker, &["plugin_reader"], &[]);
        worker.forbidden_capability_tags = vec![capability_tag::PLUGIN_CALL.to_owned()];

        assert!(allowed_tool_names(&worker, &tools).is_empty());
    }

    #[test]
    fn worker_call_uses_allowed_tool_checks_effective_tool_names() {
        let allowed_tools = vec![test_tool(
            "read_file",
            PermissionLevel::Read,
            &["project.read"],
            vec![EngineActionSideEffect::Read],
        )];
        let allowed_call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-read"),
            name: "read_file".to_owned(),
            arguments: json!({}),
        };
        let forbidden_call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-apply"),
            name: "apply_mutation".to_owned(),
            arguments: json!({}),
        };

        assert!(worker_call_uses_allowed_tool(&allowed_tools, &allowed_call));
        assert!(!worker_call_uses_allowed_tool(
            &allowed_tools,
            &forbidden_call
        ));
    }

    #[test]
    fn worker_tool_call_admission_allows_known_tool_without_incrementing_failures() {
        let worker = test_worker(WorkerKind::ContextWorker, &["read_file"], &[]);
        let allowed_tools = vec![test_tool(
            "read_file",
            PermissionLevel::Read,
            &["project.read"],
            vec![EngineActionSideEffect::Read],
        )];
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-read"),
            name: "read_file".to_owned(),
            arguments: json!({}),
        };
        let mut forbidden_failures = 0;

        let admission =
            worker_tool_call_admission(&worker, &allowed_tools, &call, &mut forbidden_failures);

        assert!(matches!(admission, WorkerToolCallAdmission::Allowed));
        assert_eq!(forbidden_failures, 0);
    }

    #[test]
    fn worker_tool_call_admission_records_retryable_forbidden_attempt() {
        let mut worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        worker.retry_budget = 1;
        let allowed_tools = vec![test_tool(
            "read_file",
            PermissionLevel::Read,
            &["project.read"],
            vec![EngineActionSideEffect::Read],
        )];
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-forbidden"),
            name: "apply_mutation".to_owned(),
            arguments: json!({}),
        };
        let mut forbidden_failures = 0;

        let admission =
            worker_tool_call_admission(&worker, &allowed_tools, &call, &mut forbidden_failures);

        let WorkerToolCallAdmission::Forbidden(attempt) = admission else {
            panic!("expected forbidden admission");
        };
        assert_eq!(forbidden_failures, 1);
        assert!(attempt.result.is_failure());
        assert!(attempt.blocker.is_none());
    }

    #[test]
    fn worker_tool_call_admission_blocks_after_retry_budget() {
        let mut worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        worker.retry_budget = 1;
        let allowed_tools = Vec::new();
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-forbidden"),
            name: "apply_mutation".to_owned(),
            arguments: json!({}),
        };
        let mut forbidden_failures = 1;

        let admission =
            worker_tool_call_admission(&worker, &allowed_tools, &call, &mut forbidden_failures);

        let WorkerToolCallAdmission::Forbidden(attempt) = admission else {
            panic!("expected forbidden admission");
        };
        assert_eq!(forbidden_failures, 2);
        let blocker = attempt.blocker.expect("forbidden blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::ForbiddenTool);
        assert_eq!(blocker.source, "worker-1");
    }

    #[test]
    fn patch_proposal_worker_receives_preview_but_not_direct_write_tools() {
        let tools = vec![
            test_tool(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "preview_mutation",
                PermissionLevel::Write,
                &["project.write.preview"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "apply_mutation",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
            test_tool(
                "custom_writer",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
        ];
        let worker = test_worker(
            WorkerKind::PatchProposalWorker,
            &[
                "read_file",
                "preview_mutation",
                "apply_mutation",
                "custom_writer",
            ],
            &[],
        );

        assert_eq!(
            allowed_tool_names(&worker, &tools),
            vec!["read_file", "preview_mutation"]
        );
    }

    #[test]
    fn verification_worker_receives_read_and_command_execute_tools_only() {
        let tools = vec![
            test_tool(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "run_command",
                PermissionLevel::Execute,
                &["command.execute"],
                vec![
                    EngineActionSideEffect::Read,
                    EngineActionSideEffect::Write,
                    EngineActionSideEffect::Execute,
                ],
            ),
            test_tool(
                "preview_mutation",
                PermissionLevel::Write,
                &["project.write.preview"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "apply_mutation",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
            test_tool(
                "tool_registry_invoke",
                PermissionLevel::Execute,
                &["plugin.call"],
                vec![EngineActionSideEffect::Execute],
            ),
        ];
        let worker = test_worker(
            WorkerKind::VerificationWorker,
            &[
                "read_file",
                "run_command",
                "preview_mutation",
                "apply_mutation",
                "tool_registry_invoke",
            ],
            &[],
        );

        assert_eq!(
            allowed_tool_names(&worker, &tools),
            vec!["read_file", "run_command"]
        );
    }

    #[test]
    fn orchestration_runtime_config_maps_capability_runtime_defaults() {
        let config = CapabilityRuntimeConfig {
            enabled: true,
            runtime_mode: CapabilityRuntimeMode::Orchestrate,
            max_generated_agents_per_run: 0,
            ..CapabilityRuntimeConfig::default()
        };

        let runtime = orchestration_runtime_config(&config);

        assert!(runtime.enabled);
        assert_eq!(runtime.runtime_mode, OrchestrationRuntimeMode::Orchestrate);
        assert_eq!(
            runtime.budgets.max_workers_per_run,
            opend_orchestration_engine::DEFAULT_MAX_WORKERS_PER_RUN
        );
        assert_eq!(
            runtime.budgets.max_parallel_read_workers,
            opend_orchestration_engine::DEFAULT_MAX_PARALLEL_READ_WORKERS
        );
        assert_eq!(
            runtime.budgets.max_worker_iterations,
            opend_orchestration_engine::DEFAULT_MAX_WORKER_ITERATIONS
        );
        assert_eq!(
            runtime.budgets.max_retries_per_worker,
            opend_orchestration_engine::DEFAULT_MAX_RETRIES_PER_WORKER
        );
    }

    #[test]
    fn orchestration_runtime_config_preserves_explicit_worker_budget() {
        let config = CapabilityRuntimeConfig {
            enabled: true,
            runtime_mode: CapabilityRuntimeMode::Assist,
            max_generated_agents_per_run: 7,
            ..CapabilityRuntimeConfig::default()
        };

        let runtime = orchestration_runtime_config(&config);

        assert_eq!(runtime.runtime_mode, OrchestrationRuntimeMode::Assist);
        assert_eq!(runtime.budgets.max_workers_per_run, 7);
    }

    #[test]
    fn apply_orchestration_validation_errors_blocks_state_and_preserves_sources() {
        let mut state = test_orchestration_state();
        let errors = vec![
            OrchestrationValidationError {
                code: OrchestrationBlockerCode::UnknownTool,
                node_id: Some("node-1".to_owned()),
                message: "missing required tool".to_owned(),
            },
            OrchestrationValidationError {
                code: OrchestrationBlockerCode::InvalidPlan,
                node_id: None,
                message: "invalid schedule".to_owned(),
            },
        ];

        apply_orchestration_validation_errors(&mut state, errors);

        assert_eq!(state.status, OrchestrationStatus::Blocked);
        assert_eq!(state.blockers.len(), 2);
        assert_eq!(
            state.blockers[0].code,
            OrchestrationBlockerCode::UnknownTool
        );
        assert_eq!(state.blockers[0].message, "missing required tool");
        assert_eq!(state.blockers[0].source, "node-1");
        assert_eq!(
            state.blockers[1].code,
            OrchestrationBlockerCode::InvalidPlan
        );
        assert_eq!(state.blockers[1].message, "invalid schedule");
        assert_eq!(state.blockers[1].source, "validator");
    }

    #[test]
    fn orchestration_validation_result_validates_draft_state() {
        let mut state = test_orchestration_state();
        state.status = OrchestrationStatus::Draft;
        let validation = OrchestrationValidationResult {
            valid: true,
            errors: Vec::new(),
        };

        let application =
            apply_orchestration_validation_result(&mut state, validation).expect("validation");

        assert_eq!(application, OrchestrationValidationApplication::Validated);
        assert_eq!(state.status, OrchestrationStatus::Validated);
        assert!(state.blockers.is_empty());
    }

    #[test]
    fn orchestration_validation_result_blocks_with_validation_errors() {
        let mut state = test_orchestration_state();
        state.status = OrchestrationStatus::Draft;
        let validation = OrchestrationValidationResult {
            valid: false,
            errors: vec![OrchestrationValidationError {
                code: OrchestrationBlockerCode::InvalidPlan,
                node_id: Some("node-1".to_owned()),
                message: "node is invalid".to_owned(),
            }],
        };

        let application =
            apply_orchestration_validation_result(&mut state, validation).expect("validation");

        assert_eq!(application, OrchestrationValidationApplication::Blocked);
        assert_eq!(state.status, OrchestrationStatus::Blocked);
        assert_eq!(state.blockers.len(), 1);
        assert_eq!(
            state.blockers[0].code,
            OrchestrationBlockerCode::InvalidPlan
        );
        assert_eq!(state.blockers[0].message, "node is invalid");
        assert_eq!(state.blockers[0].source, "node-1");
    }

    #[test]
    fn apply_worker_execution_with_synthesis_text_records_final_text_and_state() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let execution = worker_text_completion_execution(
            &node,
            &worker,
            WorkerTextCompletionExecutionInput {
                evidence: Vec::new(),
                blockers: Vec::new(),
                patch_proposals: Vec::new(),
                attempts: 1,
                iteration: 0,
                text: "context summary",
            },
        );
        let mut state = test_orchestration_state();
        let mut synthesis_text = Some("older synthesis".to_owned());

        apply_worker_execution_with_synthesis_text(&mut state, &mut synthesis_text, execution);

        assert_eq!(synthesis_text.as_deref(), Some("context summary"));
        assert_eq!(state.evidence.len(), 1);
        assert_eq!(state.worker_results.len(), 1);
        assert_eq!(state.worker_results[0].summary, "context summary");
        assert_eq!(state.node_results.len(), 1);
        assert_eq!(state.node_results[0].node_id, "worker_node");
    }

    #[test]
    fn apply_worker_execution_with_synthesis_text_preserves_existing_without_final_text() {
        let node = test_apply_proposals_node();
        let execution = apply_proposals_missing_tool_execution(&node);
        let mut state = test_orchestration_state();
        let mut synthesis_text = Some("existing synthesis".to_owned());

        apply_worker_execution_with_synthesis_text(&mut state, &mut synthesis_text, execution);

        assert_eq!(synthesis_text.as_deref(), Some("existing synthesis"));
        assert_eq!(state.blockers.len(), 1);
        assert_eq!(state.worker_results.len(), 1);
        assert_eq!(state.node_results.len(), 1);
        assert!(state.patch_proposals.is_empty());
    }

    #[test]
    fn apply_worker_executions_with_synthesis_text_records_parallel_results_in_order() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let mut synthesis_worker = test_worker(WorkerKind::SynthesisWorker, &[], &[]);
        synthesis_worker.id = "worker-2".to_owned();
        let mut synthesis_node = test_worker_node(&synthesis_worker);
        synthesis_node.id = "worker_node_2".to_owned();
        let context_execution = worker_text_completion_execution(
            &node,
            &worker,
            WorkerTextCompletionExecutionInput {
                evidence: Vec::new(),
                blockers: Vec::new(),
                patch_proposals: Vec::new(),
                attempts: 1,
                iteration: 0,
                text: "context summary",
            },
        );
        let synthesis_execution = worker_text_completion_execution(
            &synthesis_node,
            &synthesis_worker,
            WorkerTextCompletionExecutionInput {
                evidence: Vec::new(),
                blockers: Vec::new(),
                patch_proposals: Vec::new(),
                attempts: 1,
                iteration: 0,
                text: "synthesis summary",
            },
        );
        let mut state = test_orchestration_state();
        let mut synthesis_text = Some("older synthesis".to_owned());

        apply_worker_executions_with_synthesis_text(
            &mut state,
            &mut synthesis_text,
            vec![context_execution, synthesis_execution],
        );

        assert_eq!(synthesis_text.as_deref(), Some("synthesis summary"));
        assert_eq!(
            state
                .worker_results
                .iter()
                .map(|result| result.worker_id.as_str())
                .collect::<Vec<_>>(),
            vec!["worker-1", "worker-2"]
        );
        assert_eq!(
            state
                .worker_results
                .iter()
                .map(|result| result.summary.as_str())
                .collect::<Vec<_>>(),
            vec!["context summary", "synthesis summary"]
        );
        assert_eq!(
            state
                .node_results
                .iter()
                .map(|result| result.node_id.as_str())
                .collect::<Vec<_>>(),
            vec!["worker_node", "worker_node_2"]
        );
        assert_eq!(state.evidence.len(), 2);
    }

    #[test]
    fn apply_worker_execution_with_synthesis_decision_continues_without_blockers() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let execution = worker_text_completion_execution(
            &node,
            &worker,
            WorkerTextCompletionExecutionInput {
                evidence: Vec::new(),
                blockers: Vec::new(),
                patch_proposals: Vec::new(),
                attempts: 1,
                iteration: 0,
                text: "context summary",
            },
        );
        let mut state = test_orchestration_state();
        let mut synthesis_text = None;

        let application = apply_worker_execution_with_synthesis_decision(
            &mut state,
            &mut synthesis_text,
            execution,
        );

        assert_eq!(application, WorkerExecutionApplication::Continue);
        assert_eq!(synthesis_text.as_deref(), Some("context summary"));
        assert_eq!(state.worker_results.len(), 1);
        assert!(!orchestration_has_blockers(&state));
    }

    #[test]
    fn apply_worker_execution_with_synthesis_decision_stops_with_blockers() {
        let node = test_apply_proposals_node();
        let execution = apply_proposals_missing_tool_execution(&node);
        let mut state = test_orchestration_state();
        let mut synthesis_text = Some("existing synthesis".to_owned());

        let application = apply_worker_execution_with_synthesis_decision(
            &mut state,
            &mut synthesis_text,
            execution,
        );

        assert_eq!(application, WorkerExecutionApplication::Stop);
        assert_eq!(synthesis_text.as_deref(), Some("existing synthesis"));
        assert_eq!(state.blockers.len(), 1);
        assert!(orchestration_has_blockers(&state));
    }

    #[test]
    fn orchestration_cancellation_with_blocker_marks_state_and_source() {
        let mut state = test_orchestration_state();

        cancel_orchestration_with_blocker(&mut state, "wave-7");

        assert_eq!(state.status, OrchestrationStatus::Cancelled);
        assert!(orchestration_has_blockers(&state));
        assert!(orchestration_has_cancelled(&state));
        assert_eq!(state.blockers.len(), 1);
        assert_eq!(state.blockers[0].code, OrchestrationBlockerCode::Cancelled);
        assert_eq!(state.blockers[0].message, "orchestration cancelled");
        assert_eq!(state.blockers[0].source, "wave-7");
    }

    #[test]
    fn apply_orchestration_wave_cancellation_ignores_active_wave() {
        let mut state = test_orchestration_state();
        let wave = test_schedule_wave(opend_orchestration_engine::ScheduleParallelism::Serial);

        assert!(!apply_orchestration_wave_cancellation(
            &mut state, &wave, false
        ));
        assert_eq!(state.status, OrchestrationStatus::Running);
        assert!(state.blockers.is_empty());
    }

    #[test]
    fn apply_orchestration_wave_cancellation_marks_cancelled_with_wave_source() {
        let mut state = test_orchestration_state();
        let wave = ScheduleWave {
            id: 7,
            node_ids: vec!["node-1".to_owned()],
            parallelism: opend_orchestration_engine::ScheduleParallelism::Serial,
        };

        assert!(apply_orchestration_wave_cancellation(
            &mut state, &wave, true
        ));
        assert_eq!(state.status, OrchestrationStatus::Cancelled);
        assert_eq!(state.blockers.len(), 1);
        assert_eq!(state.blockers[0].code, OrchestrationBlockerCode::Cancelled);
        assert_eq!(state.blockers[0].message, "orchestration cancelled");
        assert_eq!(state.blockers[0].source, "wave-7");
    }

    #[test]
    fn orchestration_cancellation_status_mark_keeps_existing_blockers() {
        let mut state = test_orchestration_state();
        state.add_blocker(orchestration_blocker(
            OrchestrationBlockerCode::Cancelled,
            "worker cancelled",
            "worker-1",
        ));

        mark_orchestration_cancelled(&mut state);

        assert_eq!(state.status, OrchestrationStatus::Cancelled);
        assert_eq!(state.blockers.len(), 1);
        assert_eq!(state.blockers[0].message, "worker cancelled");
        assert_eq!(state.blockers[0].source, "worker-1");
    }

    #[test]
    fn orchestration_blocker_state_detects_non_cancelled_blockers_without_cancel_status() {
        let mut state = test_orchestration_state();
        state.add_blocker(orchestration_blocker(
            OrchestrationBlockerCode::InvalidPlan,
            "invalid node",
            "node-1",
        ));

        assert!(orchestration_has_blockers(&state));
        assert!(!apply_orchestration_cancelled_status(&mut state));
        assert_eq!(state.status, OrchestrationStatus::Running);
    }

    #[test]
    fn orchestration_blocker_state_applies_cancelled_status_for_cancelled_blocker() {
        let mut state = test_orchestration_state();
        state.add_blocker(orchestration_blocker(
            OrchestrationBlockerCode::Cancelled,
            "worker cancelled",
            "worker-1",
        ));

        assert!(apply_orchestration_cancelled_status(&mut state));
        assert_eq!(state.status, OrchestrationStatus::Cancelled);
        assert_eq!(state.blockers.len(), 1);
        assert_eq!(state.blockers[0].source, "worker-1");
    }

    #[test]
    fn apply_orchestration_wave_completion_continues_without_blockers() {
        let mut state = test_orchestration_state();

        let application = apply_orchestration_wave_completion(&mut state);

        assert_eq!(
            application,
            OrchestrationWaveCompletionApplication::Continue
        );
        assert_eq!(state.status, OrchestrationStatus::Running);
        assert!(state.blockers.is_empty());
    }

    #[test]
    fn apply_orchestration_wave_completion_blocks_without_cancel_status() {
        let mut state = test_orchestration_state();
        state.add_blocker(orchestration_blocker(
            OrchestrationBlockerCode::InvalidPlan,
            "invalid node",
            "node-1",
        ));

        let application = apply_orchestration_wave_completion(&mut state);

        assert_eq!(application, OrchestrationWaveCompletionApplication::Blocked);
        assert_eq!(state.status, OrchestrationStatus::Running);
        assert_eq!(state.blockers.len(), 1);
    }

    #[test]
    fn apply_orchestration_wave_completion_marks_cancelled_for_cancelled_blocker() {
        let mut state = test_orchestration_state();
        state.add_blocker(orchestration_blocker(
            OrchestrationBlockerCode::Cancelled,
            "worker cancelled",
            "worker-1",
        ));

        let application = apply_orchestration_wave_completion(&mut state);

        assert_eq!(
            application,
            OrchestrationWaveCompletionApplication::Cancelled
        );
        assert_eq!(state.status, OrchestrationStatus::Cancelled);
        assert_eq!(state.blockers.len(), 1);
        assert_eq!(state.blockers[0].source, "worker-1");
    }

    #[test]
    fn orchestration_lifecycle_marks_validated_then_running() {
        let mut state = test_orchestration_state();
        state.status = OrchestrationStatus::Draft;

        mark_orchestration_validated(&mut state).expect("validated transition");
        assert_eq!(state.status, OrchestrationStatus::Validated);

        mark_orchestration_running(&mut state).expect("running transition");
        assert_eq!(state.status, OrchestrationStatus::Running);
    }

    #[test]
    fn orchestration_lifecycle_rejects_running_before_validated() {
        let mut state = test_orchestration_state();
        state.status = OrchestrationStatus::Draft;

        let error = mark_orchestration_running(&mut state).expect_err("invalid transition");

        assert_eq!(error, "invalid orchestration transition: Draft -> Running");
        assert_eq!(state.status, OrchestrationStatus::Draft);
    }

    #[test]
    fn orchestration_final_outcome_status_mapping_is_stable() {
        assert_eq!(
            orchestration_status_for_final_outcome(OrchestrationFinalOutcome::Complete),
            OrchestrationStatus::Completed
        );
        assert_eq!(
            orchestration_status_for_final_outcome(OrchestrationFinalOutcome::Blocked),
            OrchestrationStatus::Blocked
        );
        assert_eq!(
            orchestration_status_for_final_outcome(OrchestrationFinalOutcome::Incomplete),
            OrchestrationStatus::Failed
        );
    }

    #[test]
    fn apply_orchestration_final_decision_updates_status_from_blocked_outcome() {
        let task = crate::compile_task("inspect the project");
        let mut state = test_orchestration_state();
        state.add_blocker(orchestration_blocker(
            OrchestrationBlockerCode::InsufficientEvidence,
            "missing synthesis",
            "validator",
        ));

        let decision = apply_orchestration_final_decision(&task, &mut state);

        assert_eq!(decision.outcome, OrchestrationFinalOutcome::Blocked);
        assert_eq!(
            decision.reasons,
            vec!["unresolved orchestration blocker exists".to_owned()]
        );
        assert_eq!(state.status, OrchestrationStatus::Blocked);
    }

    #[test]
    fn orchestration_final_outcome_finish_reason_mapping_is_stable() {
        assert_eq!(
            orchestration_finish_reason(OrchestrationFinalOutcome::Complete),
            "orchestrated"
        );
        assert_eq!(
            orchestration_finish_reason(OrchestrationFinalOutcome::Blocked),
            "orchestration_blocked"
        );
        assert_eq!(
            orchestration_finish_reason(OrchestrationFinalOutcome::Incomplete),
            "orchestration_incomplete"
        );
    }

    #[test]
    fn apply_orchestration_final_run_application_reports_blocked_content() {
        let task = crate::compile_task("inspect the project");
        let plan = test_plan_with_mode(opend_orchestration_engine::OrchestrationMode::MultiWorker);
        let mut state = test_orchestration_state();
        state.add_blocker(orchestration_blocker(
            OrchestrationBlockerCode::InsufficientEvidence,
            "missing synthesis",
            "validator",
        ));

        let application = apply_orchestration_final_run_application(&task, &plan, &mut state, None);

        assert_eq!(application.finish_reason, "orchestration_blocked");
        assert_eq!(state.status, OrchestrationStatus::Blocked);
        assert!(application
            .content
            .contains("Blocked by orchestration guardrails"));
        assert!(application.content.contains("missing synthesis"));
    }

    #[test]
    fn apply_orchestration_final_run_application_prefers_synthesis_text() {
        let task = crate::compile_task("inspect the project");
        let plan = test_plan_with_mode(opend_orchestration_engine::OrchestrationMode::MultiWorker);
        let mut state = test_orchestration_state();

        let application = apply_orchestration_final_run_application(
            &task,
            &plan,
            &mut state,
            Some("synthesis summary"),
        );

        assert_eq!(application.finish_reason, "orchestration_incomplete");
        assert_eq!(state.status, OrchestrationStatus::Failed);
        assert_eq!(application.content, "synthesis summary");
    }

    #[test]
    fn orchestration_final_response_activity_status_preserves_extend_blocker_contract() {
        let task = crate::compile_task("inspect the project");
        let mut state = test_orchestration_state();
        state.status = OrchestrationStatus::Completed;

        assert_eq!(
            orchestration_final_response_activity_status(&task, &state),
            RunActivityStatus::Succeeded
        );

        let mut extend_task = task.clone();
        extend_task.primary_goal = crate::PrimaryGoal::Extend;
        assert_eq!(
            orchestration_final_response_activity_status(&extend_task, &state),
            RunActivityStatus::Blocked
        );

        state.status = OrchestrationStatus::Blocked;
        assert_eq!(
            orchestration_final_response_activity_status(&task, &state),
            RunActivityStatus::Blocked
        );
    }

    #[test]
    fn orchestration_should_complete_task_plan_only_accepts_completed_state() {
        let mut state = test_orchestration_state();

        assert!(!orchestration_should_complete_task_plan(&state));

        state.status = OrchestrationStatus::Completed;
        assert!(orchestration_should_complete_task_plan(&state));

        state.status = OrchestrationStatus::Blocked;
        assert!(!orchestration_should_complete_task_plan(&state));
    }

    #[test]
    fn orchestration_plan_verification_evidence_records_completed_worker_output() {
        let task = crate::compile_task("inspect the project");
        let mut state = test_orchestration_state();
        state.worker_results.push(WorkerResult {
            worker_id: "context-1".to_owned(),
            kind: WorkerKind::ContextWorker,
            status: WorkerResultStatus::Success,
            summary: "context collected".to_owned(),
            tool_results: Vec::new(),
            evidence_refs: Vec::new(),
            attempts: 1,
        });

        let evidence = orchestration_plan_verification_evidence(&task, &state, "final summary");

        assert!(evidence.has_tool_evidence);
        assert!(evidence.has_mutation_evidence);
        assert_eq!(evidence.completed_tool_calls, 1);
        assert_eq!(
            evidence.satisfied_criteria,
            vec!["worker_output_present".to_owned()]
        );
        assert!(evidence.intent_contract.is_none());
        assert!(!evidence.is_explicit_blocker);
        assert_eq!(evidence.final_response.as_deref(), Some("final summary"));
        assert_eq!(evidence.notes, vec!["orchestration_completed".to_owned()]);
    }

    #[test]
    fn orchestration_plan_verification_evidence_records_extend_gap_blocker() {
        let mut task = crate::compile_task("create a video generation tool");
        task.primary_goal = crate::PrimaryGoal::Extend;
        let mut state = test_orchestration_state();
        state.add_evidence(orchestration_evidence_record(
            "evidence-1",
            OrchestrationEvidenceKind::Research,
            "research-worker",
            json!({"summary": "video generation unavailable"}),
        ));

        let evidence = orchestration_plan_verification_evidence(&task, &state, "gap report");

        assert!(evidence.has_tool_evidence);
        assert!(!evidence.has_mutation_evidence);
        assert_eq!(evidence.completed_tool_calls, 0);
        assert!(evidence.satisfied_criteria.is_empty());
        let contract = evidence.intent_contract.expect("extend intent contract");
        assert_eq!(contract.primary_goal, crate::PrimaryGoal::Extend);
        assert!(evidence.is_explicit_blocker);
        assert_eq!(evidence.final_response.as_deref(), Some("gap report"));
        assert_eq!(
            evidence.notes,
            vec!["orchestration_capability_gap_reported".to_owned()]
        );
    }

    #[test]
    fn validation_gate_worker_execution_records_verification_evidence() {
        let node = test_validation_node();
        let mut state = test_orchestration_state();
        state.worker_results.push(WorkerResult {
            worker_id: "context-1".to_owned(),
            kind: WorkerKind::ContextWorker,
            status: WorkerResultStatus::Success,
            summary: "context collected".to_owned(),
            tool_results: Vec::new(),
            evidence_refs: Vec::new(),
            attempts: 1,
        });
        state.patch_proposals.push(PatchProposal {
            id: "proposal-1".to_owned(),
            worker_id: "patch-1".to_owned(),
            engine_call_id: "call-1".to_owned(),
            path: Some("src/lib.rs".to_owned()),
            arguments: json!({}),
            preview: json!({}),
            diff: Some("diff".to_owned()),
            before_hash: None,
            after_hash: None,
            status: PatchProposalStatus::Proposed,
        });

        let execution = validation_gate_worker_execution(&node, None, &state);

        assert_eq!(execution.worker_result.worker_id, "validate_node");
        assert_eq!(execution.worker_result.kind, WorkerKind::ValidationGate);
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Success);
        assert_eq!(
            execution.worker_result.summary,
            "orchestration evidence passed validation gate"
        );
        assert_eq!(execution.worker_result.tool_results, Vec::<Value>::new());
        assert_eq!(
            execution.worker_result.evidence_refs,
            vec!["orch-evidence-validate_node-validation"]
        );
        assert_eq!(execution.worker_result.attempts, 1);
        assert_eq!(execution.node_result.node_id, "validate_node");
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Success);
        assert_eq!(
            execution.node_result.output,
            json!({"validation": "passed"})
        );
        assert_eq!(
            execution.node_result.evidence_refs,
            vec!["orch-evidence-validate_node-validation"]
        );
        assert!(execution.node_result.blocker.is_none());
        assert_eq!(execution.evidence.len(), 1);
        assert_eq!(
            execution.evidence[0].id,
            "orch-evidence-validate_node-validation"
        );
        assert_eq!(
            execution.evidence[0].kind,
            OrchestrationEvidenceKind::Verification
        );
        assert_eq!(execution.evidence[0].source, "validate_node");
        assert_eq!(
            execution.evidence[0].payload,
            json!({
                "worker_results": 1,
                "patch_proposals": 1,
                "blockers": 0,
            })
        );
        assert!(execution.blockers.is_empty());
        assert!(execution.patch_proposals.is_empty());
        assert!(execution.final_text.is_none());
    }

    #[test]
    fn validation_gate_worker_execution_preserves_existing_blocker() {
        let node = test_validation_node();
        let worker = test_worker(WorkerKind::ValidationGate, &[], &[]);
        let mut state = test_orchestration_state();
        let blocker = opend_orchestration_engine::blocker(
            OrchestrationBlockerCode::InsufficientEvidence,
            "missing verification evidence",
            "validation",
        );
        state.add_blocker(blocker.clone());

        let execution = validation_gate_worker_execution(&node, Some(&worker), &state);

        assert_eq!(execution.worker_result.worker_id, "worker-1");
        assert_eq!(execution.worker_result.kind, WorkerKind::ValidationGate);
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(
            execution.worker_result.summary,
            "missing verification evidence"
        );
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
        assert_eq!(execution.node_result.blocker, Some(blocker.clone()));
        assert_eq!(execution.blockers, vec![blocker]);
        assert!(execution.evidence.is_empty());
        assert!(execution.patch_proposals.is_empty());
        assert!(execution.final_text.is_none());
    }

    #[test]
    fn apply_proposals_worker_execution_records_success_summary() {
        let node = test_apply_proposals_node();
        let evidence = vec![orchestration_evidence_record(
            "orch-evidence-apply-1",
            OrchestrationEvidenceKind::PatchApplied,
            "apply_node",
            json!({"proposal_id": "proposal-1"}),
        )];
        let tool_results = vec![json!({"status": "success"})];
        let evidence_refs = vec!["orch-evidence-apply-1".to_owned()];

        let execution = apply_proposals_worker_execution(
            &node,
            evidence.clone(),
            Vec::new(),
            tool_results.clone(),
            evidence_refs.clone(),
        );

        assert_eq!(execution.worker_result.worker_id, "apply_proposals");
        assert_eq!(
            execution.worker_result.kind,
            WorkerKind::PatchProposalWorker
        );
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Success);
        assert_eq!(
            execution.worker_result.summary,
            "patch proposals applied through the main runtime"
        );
        assert_eq!(execution.worker_result.tool_results, tool_results);
        assert_eq!(execution.worker_result.evidence_refs, evidence_refs);
        assert_eq!(execution.worker_result.attempts, 1);
        assert_eq!(execution.node_result.node_id, "apply_node");
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Success);
        assert_eq!(
            execution.node_result.output,
            json!({"summary": "patch proposals applied through the main runtime"})
        );
        assert_eq!(
            execution.node_result.evidence_refs,
            vec!["orch-evidence-apply-1"]
        );
        assert!(execution.node_result.blocker.is_none());
        assert_eq!(execution.evidence, evidence);
        assert!(execution.blockers.is_empty());
        assert!(execution.patch_proposals.is_empty());
        assert!(execution.final_text.is_none());
    }

    #[test]
    fn apply_proposals_worker_execution_records_blocker_summary() {
        let node = test_apply_proposals_node();
        let blocker = opend_orchestration_engine::blocker(
            OrchestrationBlockerCode::MutationConflict,
            "patch proposal failed to apply",
            "apply_node",
        );
        let tool_results = vec![json!({"status": "failure"})];

        let execution = apply_proposals_worker_execution(
            &node,
            Vec::new(),
            vec![blocker.clone()],
            tool_results.clone(),
            Vec::new(),
        );

        assert_eq!(execution.worker_result.worker_id, "apply_proposals");
        assert_eq!(
            execution.worker_result.kind,
            WorkerKind::PatchProposalWorker
        );
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(
            execution.worker_result.summary,
            "patch proposal failed to apply"
        );
        assert_eq!(execution.worker_result.tool_results, tool_results);
        assert!(execution.worker_result.evidence_refs.is_empty());
        assert_eq!(execution.node_result.node_id, "apply_node");
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
        assert_eq!(
            execution.node_result.output,
            json!({"summary": "patch proposal failed to apply"})
        );
        assert_eq!(execution.node_result.blocker, Some(blocker.clone()));
        assert!(execution.evidence.is_empty());
        assert_eq!(execution.blockers, vec![blocker]);
        assert!(execution.patch_proposals.is_empty());
        assert!(execution.final_text.is_none());
    }

    #[test]
    fn worker_text_completion_execution_records_summary_evidence() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);

        let execution = worker_text_completion_execution(
            &node,
            &worker,
            WorkerTextCompletionExecutionInput {
                evidence: Vec::new(),
                blockers: Vec::new(),
                patch_proposals: Vec::new(),
                attempts: 2,
                iteration: 3,
                text: "context summary",
            },
        );

        assert_eq!(execution.worker_result.worker_id, "worker-1");
        assert_eq!(execution.worker_result.kind, WorkerKind::ContextWorker);
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Success);
        assert_eq!(execution.worker_result.summary, "context summary");
        assert_eq!(
            execution.worker_result.evidence_refs,
            vec!["orch-evidence-worker-1-1"]
        );
        assert_eq!(execution.worker_result.attempts, 2);
        assert_eq!(execution.node_result.node_id, "worker_node");
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Success);
        assert_eq!(
            execution.node_result.evidence_refs,
            vec!["orch-evidence-worker-1-1"]
        );
        assert_eq!(
            execution.node_result.output,
            json!({
                "worker_id": "worker-1",
                "kind": "ContextWorker",
                "final_text": "context summary",
            })
        );
        assert_eq!(execution.evidence.len(), 1);
        assert_eq!(execution.evidence[0].id, "orch-evidence-worker-1-1");
        assert_eq!(
            execution.evidence[0].kind,
            OrchestrationEvidenceKind::Context
        );
        assert_eq!(execution.evidence[0].source, "worker-1");
        assert_eq!(
            execution.evidence[0].payload,
            json!({
                "summary": "context summary",
                "iteration": 3,
            })
        );
        assert!(execution.blockers.is_empty());
        assert!(execution.patch_proposals.is_empty());
        assert_eq!(execution.final_text.as_deref(), Some("context summary"));
    }

    #[test]
    fn worker_text_completion_round_execution_prefers_message_content_over_stream_text() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let completion_round = OrchestrationWorkerCompletionRound {
            completion: test_model_completion(Some("message summary"), None),
            usage: None,
            tool_calls: Vec::new(),
            call_id_lookup: std::collections::HashMap::new(),
            text: "stream summary".to_owned(),
        };

        let execution = worker_text_completion_round_execution(
            &node,
            &worker,
            &completion_round,
            WorkerTextCompletionRoundExecutionInput {
                evidence: Vec::new(),
                blockers: Vec::new(),
                patch_proposals: Vec::new(),
                attempts: 2,
                iteration: 3,
            },
        );

        assert_eq!(execution.worker_result.summary, "message summary");
        assert_eq!(execution.worker_result.attempts, 2);
        assert_eq!(execution.final_text.as_deref(), Some("message summary"));
        assert_eq!(
            execution.evidence[0].payload,
            json!({
                "summary": "message summary",
                "iteration": 3,
            })
        );
    }

    #[test]
    fn start_worker_tool_round_appends_assistant_message_and_starts_empty_round() {
        let completion_round = OrchestrationWorkerCompletionRound {
            completion: test_model_completion(Some("tool request"), None),
            usage: None,
            tool_calls: vec![EngineCall {
                id: ToolCallId::from("call-1"),
                name: "read_file".to_owned(),
                arguments: json!({"path": "README.md"}),
            }],
            call_id_lookup: std::collections::HashMap::new(),
            text: "tool request".to_owned(),
        };
        let mut messages = Vec::new();

        let round = start_worker_tool_round(&completion_round, &mut messages);

        assert!(round.tool_results.is_empty());
        assert!(round.evidence_refs.is_empty());
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0], completion_round.completion.message);
    }

    #[test]
    fn initial_worker_execution_state_preserves_messages_and_starts_empty_accumulators() {
        let message = Message {
            role: MessageRole::System,
            content: Some("system prompt".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        };

        let state = initial_worker_execution_state(vec![message.clone()]);

        assert_eq!(state.messages, vec![message]);
        assert!(state.evidence.is_empty());
        assert!(state.blockers.is_empty());
        assert!(state.patch_proposals.is_empty());
    }

    #[test]
    fn initial_worker_loop_execution_start_filters_tools_and_initializes_state() {
        let worker = test_worker(
            WorkerKind::ContextWorker,
            &["read_file", "apply_mutation"],
            &[],
        );
        let plan = test_plan_with_worker(worker.clone());
        let state = test_orchestration_state();
        let task = crate::compile_task("inspect README.md");
        let tools = vec![
            test_tool(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "apply_mutation",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
        ];

        let start = initial_worker_loop_execution_start(
            "core system prompt",
            &worker,
            &task,
            &plan,
            &state,
            &tools,
            "inspect README.md",
        );

        assert_eq!(
            start
                .allowed_tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["read_file"]
        );
        assert_eq!(start.state.messages.len(), 3);
        assert_eq!(start.state.messages[0].role, MessageRole::System);
        assert_eq!(
            start.state.messages[0].content.as_deref(),
            Some("core system prompt")
        );
        assert_eq!(start.state.messages[1].role, MessageRole::System);
        assert!(start.state.messages[1]
            .content
            .as_deref()
            .is_some_and(|content| content.contains("test worker policy")));
        assert_eq!(start.state.messages[2].role, MessageRole::User);
        assert_eq!(
            start.state.messages[2].content.as_deref(),
            Some("inspect README.md")
        );
        assert!(start.state.evidence.is_empty());
        assert!(start.state.blockers.is_empty());
        assert!(start.state.patch_proposals.is_empty());
    }

    #[test]
    fn worker_text_completion_round_execution_from_state_preserves_accumulated_records() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let completion_round = OrchestrationWorkerCompletionRound {
            completion: test_model_completion(Some("message summary"), None),
            usage: None,
            tool_calls: Vec::new(),
            call_id_lookup: std::collections::HashMap::new(),
            text: "stream summary".to_owned(),
        };
        let mut state = initial_worker_execution_state(Vec::new());
        state.evidence.push(orchestration_evidence_record(
            "orch-evidence-worker-1-1",
            OrchestrationEvidenceKind::Context,
            "worker-1",
            json!({"tool": "read_file"}),
        ));

        let execution = worker_text_completion_round_execution_from_state(
            &node,
            &worker,
            &completion_round,
            state,
            2,
            3,
        );

        assert_eq!(execution.worker_result.summary, "message summary");
        assert_eq!(execution.worker_result.attempts, 2);
        assert_eq!(execution.evidence.len(), 2);
        assert_eq!(execution.evidence[0].id, "orch-evidence-worker-1-1");
        assert_eq!(execution.evidence[1].id, "orch-evidence-worker-1-2");
        assert!(execution.blockers.is_empty());
        assert!(execution.patch_proposals.is_empty());
    }

    #[test]
    fn record_worker_tool_result_state_and_message_appends_model_observation() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-read"),
            name: "read_file".to_owned(),
            arguments: json!({"path": "README.md"}),
        };
        let result = EngineResult::ok("read complete");
        let observation = Message {
            role: MessageRole::Tool,
            content: Some("model observation".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: Some(call.id.clone()),
        };
        let mut state = initial_worker_execution_state(Vec::new());
        let mut round = WorkerToolResultRound::default();

        record_worker_tool_result_state_and_message(
            &worker,
            &call,
            &result,
            observation,
            &mut state,
            &mut round,
        );

        assert_eq!(state.evidence.len(), 1);
        assert_eq!(
            round.evidence_refs,
            vec!["orch-evidence-worker-1-1".to_owned()]
        );
        assert!(state.blockers.is_empty());
        assert!(state.patch_proposals.is_empty());
        assert_eq!(state.messages.len(), 1);
        assert_eq!(state.messages[0].role, MessageRole::Tool);
        assert_eq!(
            state.messages[0].content.as_deref(),
            Some("model observation")
        );
        assert_eq!(state.messages[0].engine_call_id.as_ref(), Some(&call.id));
    }

    #[test]
    fn record_worker_tool_execution_state_application_records_success_result() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-read"),
            name: "read_file".to_owned(),
            arguments: json!({"path": "README.md"}),
        };
        let result = EngineResult::ok("read complete");
        let mut state = initial_worker_execution_state(Vec::new());
        let mut round = WorkerToolResultRound::default();

        let application = record_worker_tool_execution_state_application(
            &node,
            &worker,
            &call,
            Ok(result),
            |result| Message {
                role: MessageRole::Tool,
                content: Some(result.summary.clone()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: Some(call.id.clone()),
            },
            &mut state,
            &mut round,
        );

        match application {
            WorkerToolExecutionStateApplication::Continue => {}
            WorkerToolExecutionStateApplication::Complete(_) => {
                panic!("expected worker tool execution state application to continue")
            }
        }
        assert_eq!(state.evidence.len(), 1);
        assert_eq!(state.evidence[0].kind, OrchestrationEvidenceKind::Context);
        assert!(state.blockers.is_empty());
        assert_eq!(state.messages.len(), 1);
        assert_eq!(state.messages[0].content.as_deref(), Some("read complete"));
        assert_eq!(round.tool_results.len(), 1);
        assert_eq!(round.evidence_refs, vec!["orch-evidence-worker-1-1"]);
    }

    #[test]
    fn record_worker_tool_execution_state_application_completes_on_blocker_without_observation() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-read"),
            name: "read_file".to_owned(),
            arguments: json!({"path": "README.md"}),
        };
        let blocker = opend_orchestration_engine::blocker(
            OrchestrationBlockerCode::PermissionDenied,
            "permission denied",
            "read_file",
        );
        let mut state = initial_worker_execution_state(Vec::new());
        let mut round = WorkerToolResultRound::default();

        let application = record_worker_tool_execution_state_application(
            &node,
            &worker,
            &call,
            Err(blocker.clone()),
            |_| panic!("observation should not be built for blocked tool execution"),
            &mut state,
            &mut round,
        );

        match application {
            WorkerToolExecutionStateApplication::Complete(execution) => {
                assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
                assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
                assert_eq!(
                    execution
                        .node_result
                        .blocker
                        .as_ref()
                        .map(|actual| actual.code),
                    Some(OrchestrationBlockerCode::PermissionDenied)
                );
            }
            WorkerToolExecutionStateApplication::Continue => {
                panic!("expected worker tool execution state application to complete")
            }
        }
        assert!(state.messages.is_empty());
        assert!(state.evidence.is_empty());
        assert!(state.blockers.is_empty());
        assert!(round.tool_results.is_empty());
        assert!(round.evidence_refs.is_empty());
    }

    #[test]
    fn worker_tool_round_blocked_execution_from_state_transfers_accumulated_records() {
        let worker = test_worker(WorkerKind::VerificationWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let expected_evidence = vec![orchestration_evidence_record(
            "orch-evidence-worker-1-1",
            OrchestrationEvidenceKind::Verification,
            "worker-1",
            json!({"tool": "run_command"}),
        )];
        let expected_blockers = vec![opend_orchestration_engine::blocker(
            OrchestrationBlockerCode::ToolError,
            "tests failed",
            "worker-1",
        )];
        let expected_patch_proposals = vec![test_patch_proposal(
            "proposal-1",
            PatchProposalStatus::Proposed,
        )];
        let mut state = WorkerExecutionState {
            messages: Vec::new(),
            evidence: expected_evidence.clone(),
            blockers: expected_blockers.clone(),
            patch_proposals: expected_patch_proposals.clone(),
        };
        let tool_results = vec![json!({"summary": "tests failed"})];
        let evidence_refs = vec!["orch-evidence-worker-1-1".to_owned()];

        let execution = worker_tool_round_blocked_execution_from_state(
            &node,
            &worker,
            &mut state,
            WorkerToolResultRound {
                tool_results: tool_results.clone(),
                evidence_refs: evidence_refs.clone(),
            },
            2,
        )
        .expect("blocked worker execution");

        assert!(state.evidence.is_empty());
        assert!(state.blockers.is_empty());
        assert!(state.patch_proposals.is_empty());
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(execution.worker_result.tool_results, tool_results);
        assert_eq!(execution.worker_result.evidence_refs, evidence_refs);
        assert_eq!(execution.worker_result.attempts, 2);
        assert_eq!(execution.evidence, expected_evidence);
        assert_eq!(execution.blockers, expected_blockers);
        assert_eq!(execution.patch_proposals, expected_patch_proposals);
    }

    #[test]
    fn worker_tool_execution_application_continues_with_engine_result() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let result = EngineResult::ok("read complete");

        let application = worker_tool_execution_application(&node, &worker, Ok(result.clone()));

        match application {
            WorkerToolExecutionApplication::Continue(actual) => assert_eq!(*actual, result),
            WorkerToolExecutionApplication::Complete(_) => {
                panic!("expected worker tool execution to continue")
            }
        }
    }

    #[test]
    fn worker_tool_execution_application_completes_with_blocked_execution() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let blocker = orchestration_blocker(
            OrchestrationBlockerCode::PermissionDenied,
            "permission denied",
            worker.id.clone(),
        );

        let application = worker_tool_execution_application(&node, &worker, Err(blocker.clone()));

        match application {
            WorkerToolExecutionApplication::Complete(execution) => {
                assert_eq!(execution.worker_result.worker_id, worker.id);
                assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
                assert_eq!(execution.worker_result.summary, blocker.message);
                assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
                assert_eq!(execution.node_result.blocker, Some(blocker));
            }
            WorkerToolExecutionApplication::Continue(_) => {
                panic!("expected worker tool execution to complete")
            }
        }
    }

    #[test]
    fn worker_text_completion_execution_blocks_patch_worker_without_preview() {
        let worker = test_worker(WorkerKind::PatchProposalWorker, &[], &[]);
        let node = test_worker_node(&worker);

        let execution = worker_text_completion_execution(
            &node,
            &worker,
            WorkerTextCompletionExecutionInput {
                evidence: Vec::new(),
                blockers: Vec::new(),
                patch_proposals: Vec::new(),
                attempts: 1,
                iteration: 0,
                text: "no patch needed",
            },
        );

        assert_eq!(execution.worker_result.worker_id, "worker-1");
        assert_eq!(
            execution.worker_result.kind,
            WorkerKind::PatchProposalWorker
        );
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(execution.worker_result.summary, "no patch needed");
        assert_eq!(
            execution.worker_result.evidence_refs,
            vec!["orch-evidence-worker-1-1"]
        );
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
        assert_eq!(
            execution
                .node_result
                .blocker
                .as_ref()
                .map(|blocker| blocker.code),
            Some(OrchestrationBlockerCode::InsufficientEvidence)
        );
        assert_eq!(
            execution
                .node_result
                .blocker
                .as_ref()
                .map(|blocker| blocker.message.as_str()),
            Some("patch proposal worker completed without preview_mutation evidence")
        );
        assert_eq!(execution.evidence.len(), 1);
        assert_eq!(
            execution.evidence[0].kind,
            OrchestrationEvidenceKind::PatchPreview
        );
        assert_eq!(execution.blockers.len(), 1);
        assert!(execution.patch_proposals.is_empty());
        assert_eq!(execution.final_text.as_deref(), Some("no patch needed"));
    }

    #[test]
    fn worker_tool_result_record_records_preview_patch_proposal() {
        let worker = test_worker(WorkerKind::PatchProposalWorker, &[], &[]);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-preview"),
            name: "preview_mutation".to_owned(),
            arguments: json!({"path": "src/lib.rs"}),
        };
        let result = EngineResult::ok("preview ready").with_data(json!({
            "path": "src/lib.rs",
            "diff": "@@ -1 +1 @@\n-old\n+new",
            "before_hash": "before",
            "after_hash": "after",
        }));

        let record = worker_tool_result_record(&worker, &call, &result, 2);

        assert_eq!(record.evidence_id, "orch-evidence-worker-1-3");
        assert_eq!(record.evidence.id, "orch-evidence-worker-1-3");
        assert_eq!(
            record.evidence.kind,
            OrchestrationEvidenceKind::PatchPreview
        );
        assert_eq!(record.evidence.source, "worker-1");
        assert_eq!(record.evidence.payload["tool"], json!("preview_mutation"));
        assert_eq!(record.evidence.payload["success"], json!(true));
        assert_eq!(record.result_value["summary"], json!("preview ready"));
        assert!(record.blocker.is_none());
        let proposal = record.patch_proposal.expect("patch proposal");
        assert_eq!(proposal.worker_id, "worker-1");
        assert_eq!(proposal.engine_call_id, "call-preview");
        assert_eq!(proposal.path.as_deref(), Some("src/lib.rs"));
        assert_eq!(proposal.status, PatchProposalStatus::Proposed);
        assert_eq!(proposal.diff.as_deref(), Some("@@ -1 +1 @@\n-old\n+new"));
        assert_eq!(proposal.before_hash.as_deref(), Some("before"));
        assert_eq!(proposal.after_hash.as_deref(), Some("after"));
    }

    #[test]
    fn record_worker_tool_result_collects_patch_preview_round_records() {
        let worker = test_worker(WorkerKind::PatchProposalWorker, &[], &[]);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-preview"),
            name: "preview_mutation".to_owned(),
            arguments: json!({"path": "src/lib.rs"}),
        };
        let result = EngineResult::ok("preview ready").with_data(json!({
            "path": "src/lib.rs",
            "diff": "@@ -1 +1 @@\n-old\n+new",
        }));
        let mut evidence = Vec::new();
        let mut blockers = Vec::new();
        let mut patch_proposals = Vec::new();
        let mut round = WorkerToolResultRound::default();

        record_worker_tool_result(
            &worker,
            &call,
            &result,
            &mut evidence,
            &mut blockers,
            &mut patch_proposals,
            &mut round,
        );

        assert_eq!(round.tool_results.len(), 1);
        assert_eq!(round.tool_results[0]["summary"], json!("preview ready"));
        assert_eq!(
            round.evidence_refs,
            vec!["orch-evidence-worker-1-1".to_owned()]
        );
        assert_eq!(evidence.len(), 1);
        assert_eq!(evidence[0].id, "orch-evidence-worker-1-1");
        assert_eq!(evidence[0].kind, OrchestrationEvidenceKind::PatchPreview);
        assert!(blockers.is_empty());
        assert_eq!(patch_proposals.len(), 1);
        assert_eq!(patch_proposals[0].status, PatchProposalStatus::Proposed);
        assert_eq!(patch_proposals[0].path.as_deref(), Some("src/lib.rs"));
    }

    #[test]
    fn record_worker_tool_result_and_message_appends_model_observation() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-read"),
            name: "read_file".to_owned(),
            arguments: json!({"path": "README.md"}),
        };
        let result = EngineResult::ok("read complete");
        let observation = Message {
            role: MessageRole::Tool,
            content: Some("model observation".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: Some(call.id.clone()),
        };
        let mut evidence = Vec::new();
        let mut blockers = Vec::new();
        let mut patch_proposals = Vec::new();
        let mut round = WorkerToolResultRound::default();
        let mut messages = Vec::new();

        record_worker_tool_result_and_message(
            &worker,
            &call,
            &result,
            WorkerToolResultApplicationInput {
                observation,
                evidence: &mut evidence,
                blockers: &mut blockers,
                patch_proposals: &mut patch_proposals,
                round: &mut round,
                messages: &mut messages,
            },
        );

        assert_eq!(evidence.len(), 1);
        assert_eq!(
            round.evidence_refs,
            vec!["orch-evidence-worker-1-1".to_owned()]
        );
        assert!(blockers.is_empty());
        assert!(patch_proposals.is_empty());
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].role, MessageRole::Tool);
        assert_eq!(messages[0].content.as_deref(), Some("model observation"));
        assert_eq!(messages[0].engine_call_id.as_ref(), Some(&call.id));
    }

    #[test]
    fn worker_tool_result_record_records_failure_blocker() {
        let worker = test_worker(WorkerKind::VerificationWorker, &[], &[]);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-fail"),
            name: "run_command".to_owned(),
            arguments: json!({"command": "cargo test"}),
        };
        let result = EngineResult::fail("test command failed");

        let record = worker_tool_result_record(&worker, &call, &result, 0);

        assert_eq!(record.evidence_id, "orch-evidence-worker-1-1");
        assert_eq!(
            record.evidence.kind,
            OrchestrationEvidenceKind::Verification
        );
        assert_eq!(record.evidence.payload["tool"], json!("run_command"));
        assert_eq!(record.evidence.payload["success"], json!(false));
        assert_eq!(record.result_value["summary"], json!("test command failed"));
        assert!(record.patch_proposal.is_none());
        let blocker = record.blocker.expect("tool error blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::ToolError);
        assert_eq!(blocker.message, "test command failed");
        assert_eq!(blocker.source, "worker-1");
    }

    #[test]
    fn record_worker_tool_result_collects_failure_blocker_round_records() {
        let worker = test_worker(WorkerKind::VerificationWorker, &[], &[]);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-fail"),
            name: "run_command".to_owned(),
            arguments: json!({"command": "cargo test"}),
        };
        let result = EngineResult::fail("test command failed");
        let mut evidence = Vec::new();
        let mut blockers = Vec::new();
        let mut patch_proposals = Vec::new();
        let mut round = WorkerToolResultRound::default();

        record_worker_tool_result(
            &worker,
            &call,
            &result,
            &mut evidence,
            &mut blockers,
            &mut patch_proposals,
            &mut round,
        );

        assert_eq!(round.tool_results.len(), 1);
        assert_eq!(
            round.tool_results[0]["summary"],
            json!("test command failed")
        );
        assert_eq!(
            round.evidence_refs,
            vec!["orch-evidence-worker-1-1".to_owned()]
        );
        assert_eq!(evidence.len(), 1);
        assert_eq!(evidence[0].kind, OrchestrationEvidenceKind::Verification);
        assert!(patch_proposals.is_empty());
        assert_eq!(blockers.len(), 1);
        assert_eq!(blockers[0].code, OrchestrationBlockerCode::ToolError);
        assert_eq!(blockers[0].message, "test command failed");
    }

    #[test]
    fn forbidden_worker_tool_attempt_allows_retry_with_failure_result() {
        let mut worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        worker.retry_budget = 1;
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-forbidden"),
            name: "apply_mutation".to_owned(),
            arguments: json!({}),
        };

        let attempt = forbidden_worker_tool_attempt(&worker, &call, 1);

        assert!(attempt.result.is_failure());
        assert_eq!(
            attempt.result.error_message(),
            Some("worker 'worker-1' attempted forbidden tool 'apply_mutation'")
        );
        assert!(attempt.blocker.is_none());
    }

    #[test]
    fn forbidden_worker_tool_attempt_blocks_after_retry_budget() {
        let mut worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        worker.retry_budget = 1;
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-forbidden"),
            name: "apply_mutation".to_owned(),
            arguments: json!({}),
        };

        let attempt = forbidden_worker_tool_attempt(&worker, &call, 2);

        assert!(attempt.result.is_failure());
        let blocker = attempt.blocker.expect("forbidden blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::ForbiddenTool);
        assert_eq!(
            blocker.message,
            "worker 'worker-1' attempted forbidden tool 'apply_mutation'"
        );
        assert_eq!(blocker.source, "worker-1");
    }

    #[test]
    fn forbidden_worker_tool_result_message_preserves_tool_message_shape() {
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-forbidden"),
            name: "apply_mutation".to_owned(),
            arguments: json!({}),
        };

        let message = forbidden_worker_tool_result_message(&call, "forbidden result");

        assert_eq!(message.role, MessageRole::Tool);
        assert_eq!(message.content.as_deref(), Some("forbidden result"));
        assert!(message.reasoning_content.is_none());
        assert!(message.attachments.is_empty());
        assert!(message.tool_calls.is_empty());
        assert_eq!(message.engine_call_id, Some(call.id));
    }

    #[test]
    fn record_forbidden_worker_tool_call_records_retry_observation() {
        let mut worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        worker.retry_budget = 1;
        let node = test_worker_node(&worker);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-forbidden"),
            name: "apply_mutation".to_owned(),
            arguments: json!({}),
        };
        let attempt = forbidden_worker_tool_attempt(&worker, &call, 1);
        let mut messages = Vec::new();

        let execution = record_forbidden_worker_tool_call(
            &node,
            &worker,
            &call,
            attempt,
            "forbidden result",
            &mut messages,
        );

        assert!(execution.is_none());
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].role, MessageRole::Tool);
        assert_eq!(messages[0].content.as_deref(), Some("forbidden result"));
        assert_eq!(messages[0].engine_call_id.as_ref(), Some(&call.id));
    }

    #[test]
    fn record_forbidden_worker_tool_call_blocks_when_attempt_has_blocker() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-forbidden"),
            name: "apply_mutation".to_owned(),
            arguments: json!({}),
        };
        let attempt = forbidden_worker_tool_attempt(&worker, &call, 1);
        let mut messages = Vec::new();

        let execution = record_forbidden_worker_tool_call(
            &node,
            &worker,
            &call,
            attempt,
            "forbidden result",
            &mut messages,
        )
        .expect("blocked forbidden tool execution");

        assert_eq!(messages.len(), 1);
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
        let blocker = execution.node_result.blocker.expect("forbidden blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::ForbiddenTool);
        assert_eq!(blocker.source, "worker-1");
    }

    #[test]
    fn record_forbidden_worker_tool_call_application_continues_after_retry_observation() {
        let mut worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        worker.retry_budget = 1;
        let node = test_worker_node(&worker);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-forbidden"),
            name: "apply_mutation".to_owned(),
            arguments: json!({}),
        };
        let attempt = forbidden_worker_tool_attempt(&worker, &call, 1);
        let mut messages = Vec::new();

        let application = record_forbidden_worker_tool_call_application(
            &node,
            &worker,
            &call,
            attempt,
            "forbidden result",
            &mut messages,
        );

        match application {
            ForbiddenWorkerToolApplication::Continue => {}
            ForbiddenWorkerToolApplication::Complete(_) => {
                panic!("expected forbidden tool application to continue")
            }
        }
        assert_eq!(messages.len(), 1);
    }

    #[test]
    fn record_forbidden_worker_tool_call_application_completes_after_blocker() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-forbidden"),
            name: "apply_mutation".to_owned(),
            arguments: json!({}),
        };
        let attempt = forbidden_worker_tool_attempt(&worker, &call, 1);
        let mut messages = Vec::new();

        let application = record_forbidden_worker_tool_call_application(
            &node,
            &worker,
            &call,
            attempt,
            "forbidden result",
            &mut messages,
        );

        match application {
            ForbiddenWorkerToolApplication::Complete(execution) => {
                assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
                assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
                assert_eq!(
                    execution
                        .node_result
                        .blocker
                        .as_ref()
                        .map(|blocker| blocker.code),
                    Some(OrchestrationBlockerCode::ForbiddenTool)
                );
            }
            ForbiddenWorkerToolApplication::Continue => {
                panic!("expected forbidden tool application to complete")
            }
        }
        assert_eq!(messages.len(), 1);
    }

    #[test]
    fn record_forbidden_worker_tool_call_state_application_continues_after_retry_observation() {
        let mut worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        worker.retry_budget = 1;
        let node = test_worker_node(&worker);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-forbidden"),
            name: "apply_mutation".to_owned(),
            arguments: json!({}),
        };
        let attempt = forbidden_worker_tool_attempt(&worker, &call, 1);
        let mut messages = Vec::new();

        let application = record_forbidden_worker_tool_call_state_application(
            &node,
            &worker,
            &call,
            attempt,
            |result| result.error_message().unwrap_or_default().to_owned(),
            &mut messages,
        );

        match application {
            ForbiddenWorkerToolApplication::Continue => {}
            ForbiddenWorkerToolApplication::Complete(_) => {
                panic!("expected forbidden tool state application to continue")
            }
        }
        assert_eq!(messages.len(), 1);
        assert_eq!(
            messages[0].content.as_deref(),
            Some("worker 'worker-1' attempted forbidden tool 'apply_mutation'")
        );
    }

    #[test]
    fn record_forbidden_worker_tool_call_state_application_completes_after_blocker() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);
        let node = test_worker_node(&worker);
        let call = EngineCall {
            id: opend_protocol::ToolCallId::from("call-forbidden"),
            name: "apply_mutation".to_owned(),
            arguments: json!({}),
        };
        let attempt = forbidden_worker_tool_attempt(&worker, &call, 1);
        let mut messages = Vec::new();

        let application = record_forbidden_worker_tool_call_state_application(
            &node,
            &worker,
            &call,
            attempt,
            |result| result.error_message().unwrap_or_default().to_owned(),
            &mut messages,
        );

        match application {
            ForbiddenWorkerToolApplication::Complete(execution) => {
                assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
                assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
                assert_eq!(
                    execution
                        .node_result
                        .blocker
                        .as_ref()
                        .map(|blocker| blocker.code),
                    Some(OrchestrationBlockerCode::ForbiddenTool)
                );
            }
            ForbiddenWorkerToolApplication::Continue => {
                panic!("expected forbidden tool state application to complete")
            }
        }
        assert_eq!(messages.len(), 1);
        assert_eq!(
            messages[0].content.as_deref(),
            Some("worker 'worker-1' attempted forbidden tool 'apply_mutation'")
        );
    }

    #[test]
    fn apply_proposal_result_record_records_applied_evidence() {
        let node = test_apply_proposals_node();
        let result = EngineResult::ok("applied");

        let record = apply_proposal_result_record(&node, "proposal-1", &result, 1);

        assert_eq!(record.evidence_id, "orch-evidence-apply-2");
        assert_eq!(record.evidence.id, "orch-evidence-apply-2");
        assert_eq!(
            record.evidence.kind,
            OrchestrationEvidenceKind::PatchApplied
        );
        assert_eq!(record.evidence.source, "apply_node");
        assert_eq!(record.evidence.payload["proposal_id"], json!("proposal-1"));
        assert_eq!(
            record.evidence.payload["result"]["summary"],
            json!("applied")
        );
        assert_eq!(record.result_value["summary"], json!("applied"));
        assert_eq!(record.proposal_status, PatchProposalStatus::Applied);
        assert!(record.blocker.is_none());
    }

    #[test]
    fn record_apply_proposal_result_collects_applied_round_records() {
        let node = test_apply_proposals_node();
        let result = EngineResult::ok("applied");
        let mut evidence = Vec::new();
        let mut blockers = Vec::new();
        let mut round = ApplyProposalResultRound::default();

        let status = record_apply_proposal_result(
            &node,
            "proposal-1",
            &result,
            &mut evidence,
            &mut blockers,
            &mut round,
        );

        assert_eq!(status, PatchProposalStatus::Applied);
        assert_eq!(round.tool_results.len(), 1);
        assert_eq!(round.tool_results[0]["summary"], json!("applied"));
        assert_eq!(round.evidence_refs, vec!["orch-evidence-apply-1"]);
        assert_eq!(evidence.len(), 1);
        assert_eq!(evidence[0].id, "orch-evidence-apply-1");
        assert_eq!(evidence[0].kind, OrchestrationEvidenceKind::PatchApplied);
        assert!(blockers.is_empty());
    }

    #[test]
    fn record_apply_proposal_status_result_updates_applied_proposal() {
        let node = test_apply_proposals_node();
        let result = EngineResult::ok("applied");
        let mut proposal = test_patch_proposal("proposal-1", PatchProposalStatus::Proposed);
        let mut evidence = Vec::new();
        let mut blockers = Vec::new();
        let mut round = ApplyProposalResultRound::default();

        let status = record_apply_proposal_status_result(
            &node,
            &mut proposal,
            &result,
            &mut evidence,
            &mut blockers,
            &mut round,
        );

        assert_eq!(status, PatchProposalStatus::Applied);
        assert_eq!(proposal.status, PatchProposalStatus::Applied);
        assert_eq!(round.evidence_refs, vec!["orch-evidence-apply-1"]);
        assert_eq!(evidence.len(), 1);
        assert!(blockers.is_empty());
    }

    #[test]
    fn apply_proposal_result_record_records_conflict_blocker() {
        let node = test_apply_proposals_node();
        let result = EngineResult::fail("hash mismatch");

        let record = apply_proposal_result_record(&node, "proposal-2", &result, 0);

        assert_eq!(record.evidence_id, "orch-evidence-apply-1");
        assert_eq!(record.evidence.kind, OrchestrationEvidenceKind::Blocker);
        assert_eq!(record.evidence.source, "apply_node");
        assert_eq!(record.evidence.payload["proposal_id"], json!("proposal-2"));
        assert_eq!(
            record.evidence.payload["result"]["summary"],
            json!("hash mismatch")
        );
        assert_eq!(record.proposal_status, PatchProposalStatus::Conflict);
        let blocker = record.blocker.expect("mutation conflict blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::MutationConflict);
        assert_eq!(blocker.message, "hash mismatch");
        assert_eq!(blocker.source, "apply_node");
    }

    #[test]
    fn record_apply_proposal_result_collects_conflict_blocker_round_records() {
        let node = test_apply_proposals_node();
        let result = EngineResult::fail("hash mismatch");
        let mut evidence = Vec::new();
        let mut blockers = Vec::new();
        let mut round = ApplyProposalResultRound::default();

        let status = record_apply_proposal_result(
            &node,
            "proposal-2",
            &result,
            &mut evidence,
            &mut blockers,
            &mut round,
        );

        assert_eq!(status, PatchProposalStatus::Conflict);
        assert_eq!(round.tool_results.len(), 1);
        assert_eq!(round.tool_results[0]["summary"], json!("hash mismatch"));
        assert_eq!(round.evidence_refs, vec!["orch-evidence-apply-1"]);
        assert_eq!(evidence.len(), 1);
        assert_eq!(evidence[0].kind, OrchestrationEvidenceKind::Blocker);
        assert_eq!(blockers.len(), 1);
        assert_eq!(blockers[0].code, OrchestrationBlockerCode::MutationConflict);
        assert_eq!(blockers[0].message, "hash mismatch");
    }

    #[test]
    fn record_apply_proposal_status_result_updates_conflict_proposal() {
        let node = test_apply_proposals_node();
        let result = EngineResult::fail("hash mismatch");
        let mut proposal = test_patch_proposal("proposal-2", PatchProposalStatus::Proposed);
        let mut evidence = Vec::new();
        let mut blockers = Vec::new();
        let mut round = ApplyProposalResultRound::default();

        let status = record_apply_proposal_status_result(
            &node,
            &mut proposal,
            &result,
            &mut evidence,
            &mut blockers,
            &mut round,
        );

        assert_eq!(status, PatchProposalStatus::Conflict);
        assert_eq!(proposal.status, PatchProposalStatus::Conflict);
        assert_eq!(evidence.len(), 1);
        assert_eq!(evidence[0].kind, OrchestrationEvidenceKind::Blocker);
        assert_eq!(blockers.len(), 1);
        assert_eq!(blockers[0].code, OrchestrationBlockerCode::MutationConflict);
        assert_eq!(round.evidence_refs, vec!["orch-evidence-apply-1"]);
    }

    #[test]
    fn record_apply_proposal_result_application_continues_after_applied_result() {
        let node = test_apply_proposals_node();
        let result = EngineResult::ok("applied");
        let mut proposal = test_patch_proposal("proposal-1", PatchProposalStatus::Proposed);
        let mut evidence = Vec::new();
        let mut blockers = Vec::new();
        let mut round = ApplyProposalResultRound::default();

        let application = record_apply_proposal_result_application(
            &node,
            &mut proposal,
            &result,
            &mut evidence,
            &mut blockers,
            &mut round,
        );

        assert_eq!(application, ApplyProposalResultApplication::Continue);
        assert_eq!(proposal.status, PatchProposalStatus::Applied);
        assert_eq!(evidence.len(), 1);
        assert!(blockers.is_empty());
        assert_eq!(round.evidence_refs, vec!["orch-evidence-apply-1"]);
    }

    #[test]
    fn record_apply_proposal_result_application_stops_after_conflict_result() {
        let node = test_apply_proposals_node();
        let result = EngineResult::fail("hash mismatch");
        let mut proposal = test_patch_proposal("proposal-2", PatchProposalStatus::Proposed);
        let mut evidence = Vec::new();
        let mut blockers = Vec::new();
        let mut round = ApplyProposalResultRound::default();

        let application = record_apply_proposal_result_application(
            &node,
            &mut proposal,
            &result,
            &mut evidence,
            &mut blockers,
            &mut round,
        );

        assert_eq!(application, ApplyProposalResultApplication::Stop);
        assert_eq!(proposal.status, PatchProposalStatus::Conflict);
        assert_eq!(evidence.len(), 1);
        assert_eq!(blockers.len(), 1);
        assert_eq!(blockers[0].code, OrchestrationBlockerCode::MutationConflict);
        assert_eq!(round.evidence_refs, vec!["orch-evidence-apply-1"]);
    }

    #[test]
    fn apply_proposal_execution_state_initializes_empty_accumulators() {
        let state = initial_apply_proposal_execution_state();

        assert!(state.evidence.is_empty());
        assert!(state.blockers.is_empty());
        assert!(state.round.tool_results.is_empty());
        assert!(state.round.evidence_refs.is_empty());
    }

    #[test]
    fn record_apply_proposal_result_state_application_collects_round_records() {
        let node = test_apply_proposals_node();
        let result = EngineResult::ok("applied");
        let mut proposal = test_patch_proposal("proposal-1", PatchProposalStatus::Proposed);
        let mut state = initial_apply_proposal_execution_state();

        let application = record_apply_proposal_result_state_application(
            &node,
            &mut proposal,
            &result,
            &mut state,
        );

        assert_eq!(application, ApplyProposalResultApplication::Continue);
        assert_eq!(proposal.status, PatchProposalStatus::Applied);
        assert_eq!(state.evidence.len(), 1);
        assert!(state.blockers.is_empty());
        assert_eq!(state.round.evidence_refs, vec!["orch-evidence-apply-1"]);
        assert_eq!(state.round.tool_results[0]["summary"], json!("applied"));
    }

    #[test]
    fn record_apply_proposal_tool_blocker_application_records_blocker_and_stops() {
        let blocker = orchestration_blocker(
            OrchestrationBlockerCode::PermissionDenied,
            "permission denied",
            "apply_node",
        );
        let mut blockers = Vec::new();

        let application =
            record_apply_proposal_tool_blocker_application(blocker.clone(), &mut blockers);

        assert_eq!(application, ApplyProposalResultApplication::Stop);
        assert_eq!(blockers, vec![blocker]);
    }

    #[test]
    fn apply_proposal_tool_execution_application_continues_with_engine_result() {
        let result = EngineResult::ok("applied");
        let mut state = initial_apply_proposal_execution_state();

        let application = apply_proposal_tool_execution_application(Ok(result.clone()), &mut state);

        match application {
            ApplyProposalToolExecutionApplication::Continue(actual) => assert_eq!(*actual, result),
            ApplyProposalToolExecutionApplication::Stop => {
                panic!("expected apply proposal tool execution to continue")
            }
        }
        assert!(state.blockers.is_empty());
    }

    #[test]
    fn apply_proposal_tool_execution_application_records_blocker_and_stops() {
        let blocker = orchestration_blocker(
            OrchestrationBlockerCode::PermissionDenied,
            "permission denied",
            "apply_node",
        );
        let mut state = initial_apply_proposal_execution_state();

        let application =
            apply_proposal_tool_execution_application(Err(blocker.clone()), &mut state);

        match application {
            ApplyProposalToolExecutionApplication::Stop => {}
            ApplyProposalToolExecutionApplication::Continue(_) => {
                panic!("expected apply proposal tool execution to stop")
            }
        }
        assert_eq!(state.blockers, vec![blocker]);
    }

    #[test]
    fn record_apply_proposal_tool_execution_state_application_applies_success_result() {
        let node = test_apply_proposals_node();
        let result = EngineResult::ok("applied");
        let mut proposal = test_patch_proposal("proposal-1", PatchProposalStatus::Proposed);
        let mut state = initial_apply_proposal_execution_state();

        let application = record_apply_proposal_tool_execution_state_application(
            &node,
            &mut proposal,
            Ok(result),
            &mut state,
        );

        assert_eq!(application, ApplyProposalResultApplication::Continue);
        assert_eq!(proposal.status, PatchProposalStatus::Applied);
        assert_eq!(state.evidence.len(), 1);
        assert!(state.blockers.is_empty());
        assert_eq!(state.round.evidence_refs, vec!["orch-evidence-apply-1"]);
        assert_eq!(state.round.tool_results[0]["summary"], json!("applied"));
    }

    #[test]
    fn record_apply_proposal_tool_execution_state_application_stops_on_blocker() {
        let node = test_apply_proposals_node();
        let blocker = orchestration_blocker(
            OrchestrationBlockerCode::PermissionDenied,
            "permission denied",
            "apply_node",
        );
        let mut proposal = test_patch_proposal("proposal-1", PatchProposalStatus::Proposed);
        let mut state = initial_apply_proposal_execution_state();

        let application = record_apply_proposal_tool_execution_state_application(
            &node,
            &mut proposal,
            Err(blocker.clone()),
            &mut state,
        );

        assert_eq!(application, ApplyProposalResultApplication::Stop);
        assert_eq!(proposal.status, PatchProposalStatus::Proposed);
        assert!(state.evidence.is_empty());
        assert_eq!(state.blockers, vec![blocker]);
        assert!(state.round.evidence_refs.is_empty());
        assert!(state.round.tool_results.is_empty());
    }

    #[test]
    fn apply_proposals_worker_execution_from_state_preserves_accumulated_records() {
        let node = test_apply_proposals_node();
        let mut state = initial_apply_proposal_execution_state();
        state.evidence.push(orchestration_evidence_record(
            "orch-evidence-apply-1",
            OrchestrationEvidenceKind::PatchApplied,
            "apply_node",
            json!({"summary": "applied"}),
        ));
        state.round.tool_results.push(json!({"summary": "applied"}));
        state
            .round
            .evidence_refs
            .push("orch-evidence-apply-1".to_owned());

        let execution = apply_proposals_worker_execution_from_state(&node, state);

        assert_eq!(execution.worker_result.status, WorkerResultStatus::Success);
        assert_eq!(execution.worker_result.tool_results.len(), 1);
        assert_eq!(
            execution.worker_result.evidence_refs,
            vec!["orch-evidence-apply-1"]
        );
        assert_eq!(execution.evidence.len(), 1);
    }

    #[test]
    fn apply_proposals_missing_tool_execution_records_unknown_tool_blocker() {
        let node = test_apply_proposals_node();

        let execution = apply_proposals_missing_tool_execution(&node);

        assert_eq!(execution.worker_result.worker_id, "apply_node");
        assert_eq!(execution.worker_result.kind, WorkerKind::ValidationGate);
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(
            execution.worker_result.summary,
            "apply_mutation is required to apply orchestration patch proposals"
        );
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
        let blocker = execution.node_result.blocker.expect("unknown tool blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::UnknownTool);
        assert_eq!(
            blocker.message,
            "apply_mutation is required to apply orchestration patch proposals"
        );
        assert_eq!(blocker.source, "apply_node");
        assert!(execution.evidence.is_empty());
        assert!(execution.patch_proposals.is_empty());
        assert!(execution.final_text.is_none());
    }

    #[test]
    fn apply_proposals_empty_execution_records_insufficient_evidence_blocker() {
        let node = test_apply_proposals_node();

        let execution = apply_proposals_empty_execution(&node);

        assert_eq!(execution.worker_result.worker_id, "apply_node");
        assert_eq!(execution.worker_result.kind, WorkerKind::ValidationGate);
        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(
            execution.worker_result.summary,
            "no patch proposals were available to apply"
        );
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
        let blocker = execution
            .node_result
            .blocker
            .expect("insufficient evidence blocker");
        assert_eq!(blocker.code, OrchestrationBlockerCode::InsufficientEvidence);
        assert_eq!(
            blocker.message,
            "no patch proposals were available to apply"
        );
        assert_eq!(blocker.source, "apply_node");
        assert!(execution.evidence.is_empty());
        assert!(execution.patch_proposals.is_empty());
        assert!(execution.final_text.is_none());
    }

    #[test]
    fn apply_proposals_allowed_tool_definitions_returns_only_apply_tool() {
        let tools = vec![
            test_tool(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "apply_mutation",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
        ];

        let allowed = apply_proposals_allowed_tool_definitions(&tools).expect("apply tool");

        assert_eq!(allowed.len(), 1);
        assert_eq!(allowed[0].name, "apply_mutation");
        assert_eq!(allowed[0].permission_level, PermissionLevel::Write);
    }

    #[test]
    fn apply_proposals_allowed_tool_definitions_returns_none_without_apply_tool() {
        let tools = vec![test_tool(
            "preview_mutation",
            PermissionLevel::Write,
            &["project.write.preview"],
            vec![EngineActionSideEffect::Read],
        )];

        assert!(apply_proposals_allowed_tool_definitions(&tools).is_none());
    }

    #[test]
    fn apply_proposals_allowed_tool_definitions_rejects_spoofed_apply_tool() {
        let tools = vec![
            test_tool(
                "apply_mutation",
                PermissionLevel::Read,
                &["project.write"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "apply_mutation",
                PermissionLevel::Write,
                &["project.write.preview"],
                vec![EngineActionSideEffect::Read],
            ),
        ];

        assert!(apply_proposals_allowed_tool_definitions(&tools).is_none());
    }

    #[test]
    fn apply_proposals_execution_start_returns_ready_plan() {
        let node = test_apply_proposals_node();
        let tools = vec![
            test_tool(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            test_tool(
                "apply_mutation",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
        ];
        let proposals = vec![
            test_patch_proposal("applied", PatchProposalStatus::Applied),
            test_patch_proposal("proposed-1", PatchProposalStatus::Proposed),
            test_patch_proposal("conflict", PatchProposalStatus::Conflict),
            test_patch_proposal("proposed-2", PatchProposalStatus::Proposed),
        ];

        let ApplyProposalExecutionStart::Ready {
            allowed_tools,
            proposal_indices,
        } = apply_proposals_execution_start(&node, &tools, &proposals)
        else {
            panic!("expected ready apply proposals execution start");
        };

        assert_eq!(
            allowed_tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            vec!["apply_mutation"]
        );
        assert_eq!(proposal_indices, vec![1, 3]);
    }

    #[test]
    fn apply_proposals_execution_start_blocks_without_apply_tool() {
        let node = test_apply_proposals_node();
        let tools = vec![test_tool(
            "preview_mutation",
            PermissionLevel::Write,
            &["project.write.preview"],
            vec![EngineActionSideEffect::Read],
        )];
        let proposals = vec![test_patch_proposal(
            "proposed-1",
            PatchProposalStatus::Proposed,
        )];

        let ApplyProposalExecutionStart::Blocked(execution) =
            apply_proposals_execution_start(&node, &tools, &proposals)
        else {
            panic!("expected blocked apply proposals execution start");
        };

        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(
            execution.worker_result.summary,
            "apply_mutation is required to apply orchestration patch proposals"
        );
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
    }

    #[test]
    fn apply_proposals_execution_start_blocks_without_proposals() {
        let node = test_apply_proposals_node();
        let tools = vec![test_tool(
            "apply_mutation",
            PermissionLevel::Write,
            &["project.write"],
            vec![EngineActionSideEffect::Write],
        )];
        let proposals = vec![test_patch_proposal("applied", PatchProposalStatus::Applied)];

        let ApplyProposalExecutionStart::Blocked(execution) =
            apply_proposals_execution_start(&node, &tools, &proposals)
        else {
            panic!("expected blocked apply proposals execution start");
        };

        assert_eq!(execution.worker_result.status, WorkerResultStatus::Blocked);
        assert_eq!(
            execution.worker_result.summary,
            "no patch proposals were available to apply"
        );
        assert_eq!(execution.node_result.status, NodeExecutionStatus::Blocked);
    }

    #[test]
    fn proposed_patch_proposal_indices_returns_only_proposed_indices() {
        fn proposal(id: &str, status: PatchProposalStatus) -> PatchProposal {
            PatchProposal {
                id: id.to_owned(),
                worker_id: "worker-1".to_owned(),
                engine_call_id: format!("call-{id}"),
                path: None,
                arguments: json!({"proposal": id}),
                preview: json!({}),
                diff: None,
                before_hash: None,
                after_hash: None,
                status,
            }
        }

        let proposals = vec![
            proposal("applied", PatchProposalStatus::Applied),
            proposal("proposed-1", PatchProposalStatus::Proposed),
            proposal("conflict", PatchProposalStatus::Conflict),
            proposal("proposed-2", PatchProposalStatus::Proposed),
            proposal("rejected", PatchProposalStatus::Rejected),
        ];

        assert_eq!(proposed_patch_proposal_indices(&proposals), vec![1, 3]);
    }

    #[test]
    fn apply_proposal_tool_call_builds_apply_mutation_call_from_proposal() {
        let proposal = PatchProposal {
            id: "proposal-1".to_owned(),
            worker_id: "worker-1".to_owned(),
            engine_call_id: "call-preview".to_owned(),
            path: Some("src/lib.rs".to_owned()),
            arguments: json!({"path": "src/lib.rs", "diff": "@@ -1 +1 @@"}),
            preview: json!({"summary": "preview"}),
            diff: Some("@@ -1 +1 @@".to_owned()),
            before_hash: Some("before".to_owned()),
            after_hash: Some("after".to_owned()),
            status: PatchProposalStatus::Proposed,
        };

        let call = apply_proposal_tool_call(&proposal);

        assert_eq!(call.name, "apply_mutation");
        assert_eq!(call.arguments, proposal.arguments);
        assert!(!call.id.as_str().is_empty());
    }

    #[test]
    fn explicit_forbidden_tools_are_not_exposed_to_workers() {
        let tools = vec![test_tool(
            "read_file",
            PermissionLevel::Read,
            &["project.read"],
            vec![EngineActionSideEffect::Read],
        )];
        let worker = test_worker(WorkerKind::ContextWorker, &["read_file"], &["read_file"]);

        assert!(allowed_tool_names(&worker, &tools).is_empty());
    }

    #[test]
    fn orchestration_worker_activity_id_uses_worker_id() {
        let worker = test_worker(WorkerKind::ContextWorker, &[], &[]);

        assert_eq!(
            orchestration_worker_activity_id(&worker),
            "orchestration:worker:worker-1"
        );
    }

    #[test]
    fn orchestration_worker_activity_status_maps_success_only_to_succeeded() {
        assert_eq!(
            orchestration_worker_result_activity_status(WorkerResultStatus::Success),
            RunActivityStatus::Succeeded
        );
        assert_eq!(
            orchestration_worker_result_activity_status(WorkerResultStatus::Failed),
            RunActivityStatus::Blocked
        );
        assert_eq!(
            orchestration_worker_result_activity_status(WorkerResultStatus::Blocked),
            RunActivityStatus::Blocked
        );
        assert_eq!(
            orchestration_worker_result_activity_status(WorkerResultStatus::Cancelled),
            RunActivityStatus::Blocked
        );
    }

    #[test]
    fn permission_denied_orchestration_tool_blocker_preserves_message_and_source() {
        let call = EngineCall {
            id: ToolCallId::from("call-1"),
            name: "apply_mutation".to_owned(),
            arguments: json!({"path": "src/lib.rs"}),
        };

        let blocker = permission_denied_orchestration_tool_blocker(
            &call,
            "permission denied for orchestration tool apply_mutation: policy",
        );

        assert_eq!(blocker.code, OrchestrationBlockerCode::PermissionDenied);
        assert_eq!(
            blocker.message,
            "permission denied for orchestration tool apply_mutation: policy"
        );
        assert_eq!(blocker.source, "apply_mutation");
    }

    #[test]
    fn orchestration_tool_cancelled_before_execution_blocker_preserves_message_and_source() {
        let call = EngineCall {
            id: ToolCallId::from("call-2"),
            name: "preview_mutation".to_owned(),
            arguments: json!({"path": "src/lib.rs"}),
        };

        let blocker = orchestration_tool_cancelled_before_execution_blocker(&call);

        assert_eq!(blocker.code, OrchestrationBlockerCode::Cancelled);
        assert_eq!(
            blocker.message,
            "orchestration cancelled before tool execution"
        );
        assert_eq!(blocker.source, "preview_mutation");
    }

    #[test]
    fn orchestration_activity_payload_keeps_summary_thinking_contract() {
        let payload = orchestration_activity_payload(OrchestrationActivityPayloadInput {
            run_id: &RunId::from("run-1"),
            activity_id: "worker:ctx",
            status: RunActivityStatus::Running,
            title: "Worker running",
            detail: Some("collecting context".to_owned()),
            target: Some("ctx".to_owned()),
            diagnostics: RunDiagnostics {
                stage: Some("orchestration".to_owned()),
                status: Some("Running".to_owned()),
                final_outcome: None,
                recoverable: Some(false),
                completed_steps: Some(0),
                evidence_count: Some(0),
                file_change_count: Some(0),
                test_result_count: Some(0),
                blocker_count: Some(0),
                continuations_left: None,
                reasons: vec!["start".to_owned()],
                ..RunDiagnostics::default()
            },
        });

        assert_eq!(payload.activity_id, "run:run-1:worker:ctx");
        assert_eq!(payload.kind, RunActivityKind::Thinking);
        assert_eq!(payload.status, RunActivityStatus::Running);
        assert_eq!(payload.title, "Worker running");
        assert_eq!(payload.detail.as_deref(), Some("collecting context"));
        assert_eq!(payload.target.as_deref(), Some("ctx"));
        assert_eq!(payload.visibility, RunActivityVisibility::Summary);
        assert!(payload.evidence_event_ids.is_empty());
        assert_eq!(
            payload
                .diagnostics
                .as_ref()
                .and_then(|diag| diag.stage.as_deref()),
            Some("orchestration")
        );
    }
}
