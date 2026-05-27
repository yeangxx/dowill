//! Pure multi-worker orchestration contracts for OpenD.
//!
//! This crate plans and validates controlled worker graphs. It never executes
//! tools, calls models, reads or writes files, emits runtime events, or bypasses
//! permission checks.

use chrono::Utc;
use opend_decision_engine::{
    DynamicToolPolicyInput, PrimaryGoal, RuntimeDecision, TaskCompilation, TaskTargetKind,
};
use opend_engine::{EngineDescriptor, RegisteredTool};
use opend_protocol::{EngineActionDefinition, EngineActionSideEffect, PermissionLevel};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};

pub const ORCHESTRATION_SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_MAX_WORKERS_PER_RUN: u32 = 6;
pub const DEFAULT_MAX_PARALLEL_READ_WORKERS: u32 = 3;
pub const DEFAULT_MAX_WORKER_ITERATIONS: u32 = 4;
pub const DEFAULT_MAX_RETRIES_PER_WORKER: u32 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrchestrationRuntimeMode {
    Off,
    #[default]
    Observe,
    Assist,
    Orchestrate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrchestrationMode {
    Disabled,
    SingleRuntime,
    MultiWorker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerKind {
    ContextWorker,
    ResearchWorker,
    CodeAnalysisWorker,
    PatchProposalWorker,
    VerificationWorker,
    SynthesisWorker,
    ValidationGate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskNodeKind {
    Worker,
    ApplyProposals,
    ValidationGate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleParallelism {
    ParallelRead,
    Serial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrchestrationStatus {
    Draft,
    Validated,
    Running,
    Completed,
    Blocked,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeExecutionStatus {
    Pending,
    Running,
    Success,
    Failed,
    Blocked,
    Skipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerResultStatus {
    Success,
    Failed,
    Blocked,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatchProposalStatus {
    Proposed,
    Applied,
    Rejected,
    Conflict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrchestrationEvidenceKind {
    Context,
    Research,
    CodeAnalysis,
    PatchPreview,
    PatchApplied,
    Verification,
    Synthesis,
    Blocker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrchestrationBlockerCode {
    Disabled,
    InvalidPlan,
    UnknownTool,
    ForbiddenTool,
    PermissionDenied,
    ModelError,
    ToolError,
    MutationConflict,
    BudgetExceeded,
    InsufficientEvidence,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrchestrationBudgets {
    pub max_workers_per_run: u32,
    pub max_parallel_read_workers: u32,
    pub max_worker_iterations: u32,
    pub max_retries_per_worker: u32,
}

impl Default for OrchestrationBudgets {
    fn default() -> Self {
        Self {
            max_workers_per_run: DEFAULT_MAX_WORKERS_PER_RUN,
            max_parallel_read_workers: DEFAULT_MAX_PARALLEL_READ_WORKERS,
            max_worker_iterations: DEFAULT_MAX_WORKER_ITERATIONS,
            max_retries_per_worker: DEFAULT_MAX_RETRIES_PER_WORKER,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrchestrationRuntimeConfig {
    pub enabled: bool,
    pub runtime_mode: OrchestrationRuntimeMode,
    pub budgets: OrchestrationBudgets,
}

impl Default for OrchestrationRuntimeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            runtime_mode: OrchestrationRuntimeMode::Observe,
            budgets: OrchestrationBudgets::default(),
        }
    }
}

impl OrchestrationRuntimeConfig {
    pub fn enabled_for_multi_worker(self) -> bool {
        self.enabled && self.runtime_mode == OrchestrationRuntimeMode::Orchestrate
    }
}

#[derive(Clone, Debug)]
pub struct OrchestrationInput<'a> {
    pub user_request: &'a str,
    pub task: &'a TaskCompilation,
    pub runtime_decision: &'a RuntimeDecision,
    pub tools: &'a [EngineActionDefinition],
    pub engine_descriptors: &'a [EngineDescriptor],
    pub registered_tools: &'a [RegisteredTool],
    pub dynamic_policy: &'a DynamicToolPolicyInput,
    pub runtime_config: OrchestrationRuntimeConfig,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerSpec {
    pub id: String,
    pub kind: WorkerKind,
    pub title: String,
    pub goal: String,
    #[serde(default)]
    pub allowed_capability_tags: Vec<String>,
    #[serde(default)]
    pub forbidden_capability_tags: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub forbidden_tools: Vec<String>,
    pub max_iterations: u32,
    pub retry_budget: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskNode {
    pub id: String,
    pub kind: TaskNodeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<String>,
    pub requires_serial: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskEdge {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleWave {
    pub id: u32,
    pub node_ids: Vec<String>,
    pub parallelism: ScheduleParallelism,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrchestrationPlan {
    pub schema_version: u32,
    pub plan_id: String,
    pub mode: OrchestrationMode,
    pub workers: Vec<WorkerSpec>,
    pub nodes: Vec<TaskNode>,
    pub edges: Vec<TaskEdge>,
    pub schedules: Vec<ScheduleWave>,
    pub budgets: OrchestrationBudgets,
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NodeExecutionResult {
    pub node_id: String,
    pub status: NodeExecutionStatus,
    #[serde(default)]
    pub output: Value,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker: Option<OrchestrationBlocker>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkerResult {
    pub worker_id: String,
    pub kind: WorkerKind,
    pub status: WorkerResultStatus,
    pub summary: String,
    #[serde(default)]
    pub tool_results: Vec<Value>,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    pub attempts: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatchProposal {
    pub id: String,
    pub worker_id: String,
    pub engine_call_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default)]
    pub arguments: Value,
    #[serde(default)]
    pub preview: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_hash: Option<String>,
    pub status: PatchProposalStatus,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrchestrationEvidence {
    pub id: String,
    pub kind: OrchestrationEvidenceKind,
    pub source: String,
    #[serde(default)]
    pub payload: Value,
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrchestrationBlocker {
    pub code: OrchestrationBlockerCode,
    pub message: String,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrchestrationState {
    pub plan_id: String,
    pub run_id: String,
    pub status: OrchestrationStatus,
    pub node_results: Vec<NodeExecutionResult>,
    pub worker_results: Vec<WorkerResult>,
    pub patch_proposals: Vec<PatchProposal>,
    pub evidence: Vec<OrchestrationEvidence>,
    pub blockers: Vec<OrchestrationBlocker>,
    pub budgets_left: OrchestrationBudgets,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrchestrationValidationError {
    pub code: OrchestrationBlockerCode,
    pub node_id: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrchestrationValidationResult {
    pub valid: bool,
    pub errors: Vec<OrchestrationValidationError>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrchestrationFinalOutcome {
    Complete,
    Blocked,
    Incomplete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrchestrationFinalDecision {
    pub outcome: OrchestrationFinalOutcome,
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct OrchestrationEngine;

impl OrchestrationEngine {
    pub fn new() -> Self {
        Self
    }

    pub fn plan(&self, input: OrchestrationInput<'_>) -> OrchestrationPlan {
        if !input.runtime_config.enabled_for_multi_worker() {
            return disabled_plan(input.user_request, "orchestration_disabled");
        }

        let mut reasons = orchestration_reasons(&input);
        if reasons.is_empty() {
            return single_runtime_plan(input.user_request);
        }

        let tool_index = ToolIndex::new(input.tools);
        let mut workers = Vec::new();
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let mut schedules = Vec::new();
        let budgets = input.runtime_config.budgets;

        {
            let mut assembly = PlanAssembly {
                workers: &mut workers,
                nodes: &mut nodes,
                edges: &mut edges,
                schedules: &mut schedules,
            };
            match input.task.primary_goal {
                PrimaryGoal::Modify => {
                    reasons.push("modify_task_requires_managed_write_flow".to_owned());
                    push_modify_graph(
                        input.user_request,
                        input.task,
                        &tool_index,
                        budgets,
                        &mut assembly,
                    );
                }
                PrimaryGoal::Extend => {
                    reasons.push("extend_task_requires_research_or_blocker".to_owned());
                    push_research_graph(input.user_request, &tool_index, budgets, &mut assembly);
                }
                PrimaryGoal::Understand | PrimaryGoal::Answer => {
                    push_understanding_graph(
                        input.user_request,
                        input.task,
                        &tool_index,
                        budgets,
                        &mut assembly,
                    );
                }
            }
        }

        annotate_worker_capabilities(&mut workers, &tool_index);
        cap_workers(&mut workers, budgets.max_workers_per_run);
        OrchestrationPlan {
            schema_version: ORCHESTRATION_SCHEMA_VERSION,
            plan_id: stable_plan_id(input.user_request),
            mode: OrchestrationMode::MultiWorker,
            workers,
            nodes,
            edges,
            schedules,
            budgets,
            reasons,
        }
    }

    pub fn validate(
        &self,
        plan: &OrchestrationPlan,
        tools: &[EngineActionDefinition],
    ) -> OrchestrationValidationResult {
        validate_plan(plan, tools)
    }

    pub fn initial_state(
        &self,
        plan: &OrchestrationPlan,
        run_id: impl Into<String>,
    ) -> OrchestrationState {
        OrchestrationState {
            plan_id: plan.plan_id.clone(),
            run_id: run_id.into(),
            status: OrchestrationStatus::Draft,
            node_results: Vec::new(),
            worker_results: Vec::new(),
            patch_proposals: Vec::new(),
            evidence: Vec::new(),
            blockers: Vec::new(),
            budgets_left: plan.budgets,
        }
    }
}

impl OrchestrationState {
    pub fn transition(&mut self, next: OrchestrationStatus) -> Result<(), String> {
        if !can_transition(self.status, next) {
            return Err(format!(
                "invalid orchestration transition: {:?} -> {:?}",
                self.status, next
            ));
        }
        self.status = next;
        Ok(())
    }

    pub fn add_evidence(&mut self, evidence: OrchestrationEvidence) {
        self.evidence.push(evidence);
    }

    pub fn add_blocker(&mut self, blocker: OrchestrationBlocker) {
        self.blockers.push(blocker);
    }

    pub fn add_patch_proposal(&mut self, proposal: PatchProposal) {
        self.patch_proposals.push(proposal);
    }

    pub fn record_worker_result(&mut self, result: WorkerResult) {
        if self.budgets_left.max_workers_per_run > 0 {
            self.budgets_left.max_workers_per_run -= 1;
        }
        self.worker_results.push(result);
    }

    pub fn record_node_result(&mut self, result: NodeExecutionResult) {
        self.node_results.push(result);
    }
}

pub fn can_transition(from: OrchestrationStatus, to: OrchestrationStatus) -> bool {
    matches!(
        (from, to),
        (OrchestrationStatus::Draft, OrchestrationStatus::Validated)
            | (OrchestrationStatus::Validated, OrchestrationStatus::Running)
            | (OrchestrationStatus::Running, OrchestrationStatus::Completed)
            | (OrchestrationStatus::Running, OrchestrationStatus::Blocked)
            | (OrchestrationStatus::Running, OrchestrationStatus::Failed)
            | (OrchestrationStatus::Running, OrchestrationStatus::Cancelled)
    )
}

pub fn final_decision(
    task: &TaskCompilation,
    state: &OrchestrationState,
) -> OrchestrationFinalDecision {
    if !state.blockers.is_empty() {
        return OrchestrationFinalDecision {
            outcome: OrchestrationFinalOutcome::Blocked,
            reasons: vec!["unresolved orchestration blocker exists".to_owned()],
        };
    }

    let successful_kinds = state
        .worker_results
        .iter()
        .filter(|result| result.status == WorkerResultStatus::Success)
        .map(|result| result.kind)
        .collect::<BTreeSet<_>>();
    let evidence_kinds = state
        .evidence
        .iter()
        .map(|evidence| evidence.kind)
        .collect::<BTreeSet<_>>();
    let has_synthesis = successful_kinds.contains(&WorkerKind::SynthesisWorker)
        || evidence_kinds.contains(&OrchestrationEvidenceKind::Synthesis);

    match task.primary_goal {
        PrimaryGoal::Modify => {
            let has_patch = state
                .patch_proposals
                .iter()
                .any(|proposal| proposal.status == PatchProposalStatus::Applied)
                || evidence_kinds.contains(&OrchestrationEvidenceKind::PatchApplied);
            let has_verification = successful_kinds.contains(&WorkerKind::VerificationWorker)
                || evidence_kinds.contains(&OrchestrationEvidenceKind::Verification);
            if has_patch && has_verification && has_synthesis {
                return OrchestrationFinalDecision {
                    outcome: OrchestrationFinalOutcome::Complete,
                    reasons: vec![
                        "patch proposal was applied and verification evidence exists".to_owned(),
                    ],
                };
            }
            OrchestrationFinalDecision {
                outcome: OrchestrationFinalOutcome::Incomplete,
                reasons: vec![
                    "modify orchestration requires applied patch, verification, and synthesis"
                        .to_owned(),
                ],
            }
        }
        PrimaryGoal::Extend => {
            if evidence_kinds.contains(&OrchestrationEvidenceKind::Research) && has_synthesis {
                OrchestrationFinalDecision {
                    outcome: OrchestrationFinalOutcome::Complete,
                    reasons: vec!["capability gap research was synthesized".to_owned()],
                }
            } else {
                OrchestrationFinalDecision {
                    outcome: OrchestrationFinalOutcome::Incomplete,
                    reasons: vec![
                        "extend orchestration requires research evidence and synthesis".to_owned(),
                    ],
                }
            }
        }
        PrimaryGoal::Understand | PrimaryGoal::Answer => {
            let has_non_synthesis = state.worker_results.iter().any(|result| {
                result.status == WorkerResultStatus::Success
                    && result.kind != WorkerKind::SynthesisWorker
            });
            if has_non_synthesis && has_synthesis {
                OrchestrationFinalDecision {
                    outcome: OrchestrationFinalOutcome::Complete,
                    reasons: vec!["worker evidence was synthesized".to_owned()],
                }
            } else {
                OrchestrationFinalDecision {
                    outcome: OrchestrationFinalOutcome::Incomplete,
                    reasons: vec![
                        "read-only orchestration requires worker evidence and synthesis".to_owned(),
                    ],
                }
            }
        }
    }
}

pub fn evidence_record(
    id: impl Into<String>,
    kind: OrchestrationEvidenceKind,
    source: impl Into<String>,
    payload: Value,
) -> OrchestrationEvidence {
    OrchestrationEvidence {
        id: id.into(),
        kind,
        source: source.into(),
        payload,
        created_at: Utc::now().to_rfc3339(),
    }
}

pub fn blocker(
    code: OrchestrationBlockerCode,
    message: impl Into<String>,
    source: impl Into<String>,
) -> OrchestrationBlocker {
    OrchestrationBlocker {
        code,
        message: message.into(),
        source: source.into(),
    }
}

pub fn patch_proposal_from_preview(
    worker_id: &str,
    engine_call_id: &str,
    arguments: Value,
    preview: Value,
) -> PatchProposal {
    let path = preview
        .get("path")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            arguments
                .get("path")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
    PatchProposal {
        id: format!(
            "proposal-{}",
            stable_short_hash(&format!("{worker_id}:{engine_call_id}"))
        ),
        worker_id: worker_id.to_owned(),
        engine_call_id: engine_call_id.to_owned(),
        path,
        arguments,
        diff: preview
            .get("diff")
            .and_then(Value::as_str)
            .map(str::to_owned),
        before_hash: preview
            .get("before_hash")
            .and_then(Value::as_str)
            .map(str::to_owned),
        after_hash: preview
            .get("after_hash")
            .and_then(Value::as_str)
            .map(str::to_owned),
        preview,
        status: PatchProposalStatus::Proposed,
    }
}

fn disabled_plan(user_request: &str, reason: &str) -> OrchestrationPlan {
    OrchestrationPlan {
        schema_version: ORCHESTRATION_SCHEMA_VERSION,
        plan_id: stable_plan_id(user_request),
        mode: OrchestrationMode::Disabled,
        workers: Vec::new(),
        nodes: Vec::new(),
        edges: Vec::new(),
        schedules: Vec::new(),
        budgets: OrchestrationBudgets::default(),
        reasons: vec![reason.to_owned()],
    }
}

fn single_runtime_plan(user_request: &str) -> OrchestrationPlan {
    OrchestrationPlan {
        schema_version: ORCHESTRATION_SCHEMA_VERSION,
        plan_id: stable_plan_id(user_request),
        mode: OrchestrationMode::SingleRuntime,
        workers: Vec::new(),
        nodes: Vec::new(),
        edges: Vec::new(),
        schedules: Vec::new(),
        budgets: OrchestrationBudgets::default(),
        reasons: vec!["single_runtime_is_sufficient".to_owned()],
    }
}

fn orchestration_reasons(input: &OrchestrationInput<'_>) -> Vec<String> {
    let mut reasons = Vec::new();
    if input.task.primary_goal == PrimaryGoal::Modify {
        reasons.push("modify_goal".to_owned());
    }
    if input.task.primary_goal == PrimaryGoal::Extend {
        reasons.push("extend_goal".to_owned());
    }
    if input.runtime_decision.execution_graph.should_enter {
        reasons.push("decision_engine_requested_execution_graph".to_owned());
    }
    if input.runtime_decision.code_step.should_enter {
        reasons.push("decision_engine_requested_code_step".to_owned());
    }
    if heterogeneous_request(input.user_request) {
        reasons.push("heterogeneous_multistep_request".to_owned());
    }
    if input
        .engine_descriptors
        .iter()
        .filter(|descriptor| {
            descriptor.health == opend_engine::EngineHealth::Healthy
                && !descriptor.capabilities.is_empty()
        })
        .count()
        > 1
    {
        reasons.push("multiple_healthy_engines_available".to_owned());
    }
    if input.registered_tools.len() > input.tools.len() {
        reasons.push("registered_tool_metadata_available".to_owned());
    }
    if input.dynamic_policy.enable_dynamic_tool_creation
        && input.task.primary_goal == PrimaryGoal::Extend
    {
        reasons.push("dynamic_capability_policy_available".to_owned());
    }
    reasons.sort();
    reasons.dedup();
    reasons
}

struct PlanAssembly<'a> {
    workers: &'a mut Vec<WorkerSpec>,
    nodes: &'a mut Vec<TaskNode>,
    edges: &'a mut Vec<TaskEdge>,
    schedules: &'a mut Vec<ScheduleWave>,
}

fn push_understanding_graph(
    user_request: &str,
    task: &TaskCompilation,
    tool_index: &ToolIndex<'_>,
    budgets: OrchestrationBudgets,
    assembly: &mut PlanAssembly<'_>,
) {
    let context = worker(
        "context",
        WorkerKind::ContextWorker,
        "Context Worker",
        "Collect the project, tool, and capability context needed for the request.",
        tool_index.read_tools(),
        tool_index.write_or_execute_tools(),
        budgets,
    );
    let research = worker(
        "research",
        WorkerKind::ResearchWorker,
        "Research Worker",
        "Gather read-only reference, search, web, and document evidence.",
        tool_index.research_tools(),
        tool_index.write_or_execute_tools(),
        budgets,
    );
    assembly.workers.push(context);
    assembly.workers.push(research);

    push_worker_node(assembly.nodes, "context_node", "context", false);
    push_worker_node(assembly.nodes, "research_node", "research", false);
    let mut first_wave = vec!["context_node".to_owned(), "research_node".to_owned()];

    if matches!(
        task.target.kind,
        TaskTargetKind::Code | TaskTargetKind::Project
    ) || codeish_request(user_request)
    {
        assembly.workers.push(worker(
            "code_analysis",
            WorkerKind::CodeAnalysisWorker,
            "Code Analysis Worker",
            "Locate relevant code and explain the likely implementation surface without writing.",
            tool_index.code_read_tools(),
            tool_index.write_or_execute_tools(),
            budgets,
        ));
        push_worker_node(assembly.nodes, "code_analysis_node", "code_analysis", false);
        first_wave.push("code_analysis_node".to_owned());
    }

    assembly.workers.push(worker(
        "synthesis",
        WorkerKind::SynthesisWorker,
        "Synthesis Worker",
        "Merge worker results into a concise user-facing answer.",
        Vec::new(),
        tool_index.all_tool_names(),
        budgets,
    ));
    push_validation_node(assembly.nodes, "validation_node");
    push_worker_node(assembly.nodes, "synthesis_node", "synthesis", true);
    for node_id in &first_wave {
        push_edge(assembly.edges, node_id, "validation_node");
    }
    push_edge(assembly.edges, "validation_node", "synthesis_node");
    assembly.schedules.push(ScheduleWave {
        id: 1,
        node_ids: first_wave,
        parallelism: ScheduleParallelism::ParallelRead,
    });
    assembly.schedules.push(serial_wave(2, "validation_node"));
    assembly.schedules.push(serial_wave(3, "synthesis_node"));
}

fn push_modify_graph(
    user_request: &str,
    _task: &TaskCompilation,
    tool_index: &ToolIndex<'_>,
    budgets: OrchestrationBudgets,
    assembly: &mut PlanAssembly<'_>,
) {
    assembly.workers.push(worker(
        "context",
        WorkerKind::ContextWorker,
        "Context Worker",
        "Collect the project, tool, and capability context needed for the change.",
        tool_index.read_tools(),
        tool_index.write_or_execute_tools(),
        budgets,
    ));
    assembly.workers.push(worker(
        "code_analysis",
        WorkerKind::CodeAnalysisWorker,
        "Code Analysis Worker",
        "Locate affected files and propose the smallest safe change without writing.",
        tool_index.code_read_tools(),
        tool_index.write_or_execute_tools(),
        budgets,
    ));
    assembly.workers.push(worker(
        "patch_proposal",
        WorkerKind::PatchProposalWorker,
        "Patch Proposal Worker",
        "Produce a hash-aware patch proposal by previewing the mutation only.",
        tool_index.patch_proposal_tools(),
        tool_index.direct_write_tools(),
        budgets,
    ));
    assembly.workers.push(worker(
        "verification",
        WorkerKind::VerificationWorker,
        "Verification Worker",
        "Run bounded verification through the existing command/tool permission path.",
        tool_index.verification_tools(),
        tool_index.direct_write_tools(),
        budgets,
    ));
    assembly.workers.push(worker(
        "synthesis",
        WorkerKind::SynthesisWorker,
        "Synthesis Worker",
        "Merge applied patch and verification evidence into the final answer.",
        Vec::new(),
        tool_index.all_tool_names(),
        budgets,
    ));

    push_worker_node(assembly.nodes, "context_node", "context", false);
    push_worker_node(assembly.nodes, "code_analysis_node", "code_analysis", false);
    push_worker_node(
        assembly.nodes,
        "patch_proposal_node",
        "patch_proposal",
        true,
    );
    assembly.nodes.push(TaskNode {
        id: "apply_proposals_node".to_owned(),
        kind: TaskNodeKind::ApplyProposals,
        worker_id: None,
        requires_serial: true,
    });
    push_worker_node(assembly.nodes, "verification_node", "verification", true);
    push_validation_node(assembly.nodes, "validation_node");
    push_worker_node(assembly.nodes, "synthesis_node", "synthesis", true);

    push_edge(assembly.edges, "context_node", "patch_proposal_node");
    push_edge(assembly.edges, "code_analysis_node", "patch_proposal_node");
    push_edge(
        assembly.edges,
        "patch_proposal_node",
        "apply_proposals_node",
    );
    push_edge(assembly.edges, "apply_proposals_node", "verification_node");
    push_edge(assembly.edges, "verification_node", "validation_node");
    push_edge(assembly.edges, "validation_node", "synthesis_node");

    assembly.schedules.push(ScheduleWave {
        id: 1,
        node_ids: vec!["context_node".to_owned(), "code_analysis_node".to_owned()],
        parallelism: ScheduleParallelism::ParallelRead,
    });
    assembly
        .schedules
        .push(serial_wave(2, "patch_proposal_node"));
    assembly
        .schedules
        .push(serial_wave(3, "apply_proposals_node"));
    assembly.schedules.push(serial_wave(4, "verification_node"));
    assembly.schedules.push(serial_wave(5, "validation_node"));
    assembly.schedules.push(serial_wave(6, "synthesis_node"));

    if !tool_index.has_tool("preview_mutation") {
        if let Some(worker) = assembly
            .workers
            .iter_mut()
            .find(|worker| worker.id == "patch_proposal")
        {
            worker.goal = format!(
                "{} Missing preview_mutation means this worker should report a blocker for: {}",
                worker.goal, user_request
            );
        }
    }
}

fn push_research_graph(
    _user_request: &str,
    tool_index: &ToolIndex<'_>,
    budgets: OrchestrationBudgets,
    assembly: &mut PlanAssembly<'_>,
) {
    assembly.workers.push(worker(
        "context",
        WorkerKind::ContextWorker,
        "Context Worker",
        "Collect current capability and tool context.",
        tool_index.read_tools(),
        tool_index.write_or_execute_tools(),
        budgets,
    ));
    assembly.workers.push(worker(
        "research",
        WorkerKind::ResearchWorker,
        "Research Worker",
        "Research the capability gap and produce executable/non-executable evidence.",
        tool_index.research_tools(),
        tool_index.dynamic_execute_tools(),
        budgets,
    ));
    assembly.workers.push(worker(
        "synthesis",
        WorkerKind::SynthesisWorker,
        "Synthesis Worker",
        "Explain the gap, research evidence, and next viable action.",
        Vec::new(),
        tool_index.all_tool_names(),
        budgets,
    ));

    push_worker_node(assembly.nodes, "context_node", "context", false);
    push_worker_node(assembly.nodes, "research_node", "research", false);
    push_validation_node(assembly.nodes, "validation_node");
    push_worker_node(assembly.nodes, "synthesis_node", "synthesis", true);
    push_edge(assembly.edges, "context_node", "validation_node");
    push_edge(assembly.edges, "research_node", "validation_node");
    push_edge(assembly.edges, "validation_node", "synthesis_node");
    assembly.schedules.push(ScheduleWave {
        id: 1,
        node_ids: vec!["context_node".to_owned(), "research_node".to_owned()],
        parallelism: ScheduleParallelism::ParallelRead,
    });
    assembly.schedules.push(serial_wave(2, "validation_node"));
    assembly.schedules.push(serial_wave(3, "synthesis_node"));
}

fn worker(
    id: &str,
    kind: WorkerKind,
    title: &str,
    goal: &str,
    allowed_tools: Vec<String>,
    forbidden_tools: Vec<String>,
    budgets: OrchestrationBudgets,
) -> WorkerSpec {
    WorkerSpec {
        id: id.to_owned(),
        kind,
        title: title.to_owned(),
        goal: goal.to_owned(),
        allowed_capability_tags: Vec::new(),
        forbidden_capability_tags: Vec::new(),
        allowed_tools,
        forbidden_tools,
        max_iterations: budgets.max_worker_iterations,
        retry_budget: budgets.max_retries_per_worker,
    }
}

fn push_worker_node(nodes: &mut Vec<TaskNode>, id: &str, worker_id: &str, requires_serial: bool) {
    nodes.push(TaskNode {
        id: id.to_owned(),
        kind: TaskNodeKind::Worker,
        worker_id: Some(worker_id.to_owned()),
        requires_serial,
    });
}

fn push_validation_node(nodes: &mut Vec<TaskNode>, id: &str) {
    nodes.push(TaskNode {
        id: id.to_owned(),
        kind: TaskNodeKind::ValidationGate,
        worker_id: None,
        requires_serial: true,
    });
}

fn push_edge(edges: &mut Vec<TaskEdge>, from: &str, to: &str) {
    edges.push(TaskEdge {
        from: from.to_owned(),
        to: to.to_owned(),
    });
}

fn serial_wave(id: u32, node_id: &str) -> ScheduleWave {
    ScheduleWave {
        id,
        node_ids: vec![node_id.to_owned()],
        parallelism: ScheduleParallelism::Serial,
    }
}

fn cap_workers(workers: &mut Vec<WorkerSpec>, max_workers: u32) {
    if max_workers == 0 {
        workers.clear();
        return;
    }
    workers.truncate(max_workers as usize);
}

fn annotate_worker_capabilities(workers: &mut [WorkerSpec], tool_index: &ToolIndex<'_>) {
    for worker in workers {
        worker.allowed_capability_tags =
            tool_index.capability_tags_for_tools(&worker.allowed_tools);
        worker.forbidden_capability_tags =
            tool_index.capability_tags_for_tools(&worker.forbidden_tools);
    }
}

fn validate_plan(
    plan: &OrchestrationPlan,
    tools: &[EngineActionDefinition],
) -> OrchestrationValidationResult {
    if plan.mode != OrchestrationMode::MultiWorker {
        return OrchestrationValidationResult {
            valid: true,
            errors: Vec::new(),
        };
    }

    let mut errors = Vec::new();
    if plan.workers.len() as u32 > plan.budgets.max_workers_per_run {
        errors.push(validation_error(
            OrchestrationBlockerCode::BudgetExceeded,
            None,
            "worker count exceeds orchestration worker budget",
        ));
    }

    let tool_names = tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect::<BTreeSet<_>>();
    let tools_by_name = tools
        .iter()
        .map(|tool| (tool.name.as_str(), tool))
        .collect::<BTreeMap<_, _>>();
    let mut seen_workers = BTreeSet::new();
    for worker in &plan.workers {
        if worker.id.trim().is_empty() || !seen_workers.insert(worker.id.clone()) {
            errors.push(validation_error(
                OrchestrationBlockerCode::InvalidPlan,
                None,
                "worker id is empty or duplicated",
            ));
        }
        for tool in &worker.allowed_tools {
            if !tool_names.contains(tool.as_str()) {
                errors.push(validation_error(
                    OrchestrationBlockerCode::UnknownTool,
                    None,
                    format!("worker '{}' references unknown tool '{tool}'", worker.id),
                ));
            }
        }
        validate_worker_tool_policy(worker, &tools_by_name, &mut errors);
    }

    let worker_ids = plan
        .workers
        .iter()
        .map(|worker| worker.id.as_str())
        .collect::<BTreeSet<_>>();
    let mut seen_nodes = BTreeSet::new();
    for node in &plan.nodes {
        if node.id.trim().is_empty() || !seen_nodes.insert(node.id.clone()) {
            errors.push(validation_error(
                OrchestrationBlockerCode::InvalidPlan,
                Some(&node.id),
                "node id is empty or duplicated",
            ));
        }
        if node.kind == TaskNodeKind::Worker {
            match node.worker_id.as_deref() {
                Some(worker_id) if worker_ids.contains(worker_id) => {}
                _ => errors.push(validation_error(
                    OrchestrationBlockerCode::InvalidPlan,
                    Some(&node.id),
                    "worker node references an unknown worker",
                )),
            }
        }
    }

    let node_ids = plan
        .nodes
        .iter()
        .map(|node| node.id.as_str())
        .collect::<BTreeSet<_>>();
    for edge in &plan.edges {
        if !node_ids.contains(edge.from.as_str()) || !node_ids.contains(edge.to.as_str()) {
            errors.push(validation_error(
                OrchestrationBlockerCode::InvalidPlan,
                None,
                "edge references an unknown node",
            ));
        }
    }
    validate_acyclic(plan, &mut errors);
    validate_schedule(plan, &tools_by_name, &mut errors);

    OrchestrationValidationResult {
        valid: errors.is_empty(),
        errors,
    }
}

fn validate_worker_tool_policy(
    worker: &WorkerSpec,
    tools_by_name: &BTreeMap<&str, &EngineActionDefinition>,
    errors: &mut Vec<OrchestrationValidationError>,
) {
    let allowed = worker
        .allowed_tools
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let forbidden = worker
        .forbidden_tools
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    if allowed.iter().any(|tool| forbidden.contains(tool)) {
        errors.push(validation_error(
            OrchestrationBlockerCode::ForbiddenTool,
            None,
            format!("worker '{}' allows and forbids the same tool", worker.id),
        ));
    }

    match worker.kind {
        WorkerKind::ContextWorker | WorkerKind::ResearchWorker | WorkerKind::CodeAnalysisWorker => {
            for tool in &worker.allowed_tools {
                if tools_by_name
                    .get(tool.as_str())
                    .is_some_and(|definition| !is_read_only_worker_tool(definition))
                {
                    errors.push(validation_error(
                        OrchestrationBlockerCode::ForbiddenTool,
                        None,
                        format!("read-only worker '{}' cannot use '{tool}'", worker.id),
                    ));
                }
            }
        }
        WorkerKind::PatchProposalWorker => {
            for tool in &worker.allowed_tools {
                if tools_by_name
                    .get(tool.as_str())
                    .is_some_and(|definition| !is_patch_proposal_worker_tool(definition))
                {
                    errors.push(validation_error(
                        OrchestrationBlockerCode::ForbiddenTool,
                        None,
                        format!("patch proposal worker cannot directly use '{tool}'"),
                    ));
                }
            }
            let has_preview = worker.allowed_tools.iter().any(|tool| {
                tools_by_name
                    .get(tool.as_str())
                    .is_some_and(|definition| is_mutation_preview_tool(definition))
            });
            if !has_preview {
                errors.push(validation_error(
                    OrchestrationBlockerCode::UnknownTool,
                    None,
                    "patch proposal worker requires preview_mutation",
                ));
            }
        }
        WorkerKind::VerificationWorker => {
            for tool in &worker.allowed_tools {
                if tools_by_name
                    .get(tool.as_str())
                    .is_some_and(|definition| !is_verification_worker_tool(definition))
                {
                    errors.push(validation_error(
                        OrchestrationBlockerCode::ForbiddenTool,
                        None,
                        format!("verification worker '{}' cannot use '{tool}'", worker.id),
                    ));
                }
            }
        }
        WorkerKind::SynthesisWorker | WorkerKind::ValidationGate => {
            if !worker.allowed_tools.is_empty() {
                errors.push(validation_error(
                    OrchestrationBlockerCode::ForbiddenTool,
                    None,
                    format!("worker '{}' must not use tools", worker.id),
                ));
            }
        }
    }
}

fn is_read_only_worker_tool(tool: &EngineActionDefinition) -> bool {
    tool.permission_level == PermissionLevel::Read
        && !tool.side_effects.contains(&EngineActionSideEffect::Write)
        && !tool.side_effects.contains(&EngineActionSideEffect::Execute)
}

fn is_patch_proposal_worker_tool(tool: &EngineActionDefinition) -> bool {
    is_read_only_worker_tool(tool) || is_mutation_preview_tool(tool)
}

fn is_verification_worker_tool(tool: &EngineActionDefinition) -> bool {
    is_read_only_worker_tool(tool) || is_command_execute_tool(tool)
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

fn validate_acyclic(plan: &OrchestrationPlan, errors: &mut Vec<OrchestrationValidationError>) {
    let mut incoming = plan
        .nodes
        .iter()
        .map(|node| (node.id.clone(), 0usize))
        .collect::<BTreeMap<_, _>>();
    let mut outgoing: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for edge in &plan.edges {
        if let Some(count) = incoming.get_mut(&edge.to) {
            *count += 1;
        }
        outgoing
            .entry(edge.from.clone())
            .or_default()
            .push(edge.to.clone());
    }
    let mut ready = incoming
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(node, _)| node.clone())
        .collect::<Vec<_>>();
    let mut visited = 0usize;
    while let Some(node) = ready.pop() {
        visited += 1;
        if let Some(next_nodes) = outgoing.get(&node) {
            for next in next_nodes {
                if let Some(count) = incoming.get_mut(next) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        ready.push(next.clone());
                    }
                }
            }
        }
    }
    if visited != plan.nodes.len() {
        errors.push(validation_error(
            OrchestrationBlockerCode::InvalidPlan,
            None,
            "orchestration graph contains a cycle",
        ));
    }
}

fn validate_schedule(
    plan: &OrchestrationPlan,
    tools_by_name: &BTreeMap<&str, &EngineActionDefinition>,
    errors: &mut Vec<OrchestrationValidationError>,
) {
    let nodes = plan
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect::<BTreeMap<_, _>>();
    let workers = plan
        .workers
        .iter()
        .map(|worker| (worker.id.as_str(), worker))
        .collect::<BTreeMap<_, _>>();
    for wave in &plan.schedules {
        if wave.parallelism == ScheduleParallelism::ParallelRead
            && wave.node_ids.len() as u32 > plan.budgets.max_parallel_read_workers
        {
            errors.push(validation_error(
                OrchestrationBlockerCode::BudgetExceeded,
                None,
                "parallel read wave exceeds max_parallel_read_workers",
            ));
        }
        if wave.parallelism == ScheduleParallelism::ParallelRead {
            for node_id in &wave.node_ids {
                let Some(node) = nodes.get(node_id.as_str()) else {
                    continue;
                };
                if node.requires_serial || node.kind != TaskNodeKind::Worker {
                    errors.push(validation_error(
                        OrchestrationBlockerCode::ForbiddenTool,
                        Some(node_id),
                        "parallel read wave contains a serial node",
                    ));
                }
                let Some(worker) = node
                    .worker_id
                    .as_deref()
                    .and_then(|worker_id| workers.get(worker_id))
                else {
                    continue;
                };
                let has_write_or_execute = worker.allowed_tools.iter().any(|tool| {
                    tools_by_name
                        .get(tool.as_str())
                        .is_some_and(|definition| !is_read_only_worker_tool(definition))
                });
                if has_write_or_execute {
                    errors.push(validation_error(
                        OrchestrationBlockerCode::ForbiddenTool,
                        Some(node_id),
                        "parallel read wave cannot contain write or execute tools",
                    ));
                }
            }
        }
    }
}

fn validation_error(
    code: OrchestrationBlockerCode,
    node_id: Option<&str>,
    message: impl Into<String>,
) -> OrchestrationValidationError {
    OrchestrationValidationError {
        code,
        node_id: node_id.map(str::to_owned),
        message: message.into(),
    }
}

struct ToolIndex<'a> {
    tools: &'a [EngineActionDefinition],
}

impl<'a> ToolIndex<'a> {
    fn new(tools: &'a [EngineActionDefinition]) -> Self {
        Self { tools }
    }

    fn has_tool(&self, name: &str) -> bool {
        self.tools.iter().any(|tool| tool.name == name)
    }

    fn all_tool_names(&self) -> Vec<String> {
        self.tools.iter().map(|tool| tool.name.clone()).collect()
    }

    fn capability_tags_for_tools(&self, names: &[String]) -> Vec<String> {
        let requested = names.iter().map(String::as_str).collect::<BTreeSet<_>>();
        self.tools
            .iter()
            .filter(|tool| requested.contains(tool.name.as_str()))
            .flat_map(|tool| tool.capability_tags.iter().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    fn read_tools(&self) -> Vec<String> {
        self.tools
            .iter()
            .filter(|tool| tool.permission_level == PermissionLevel::Read)
            .map(|tool| tool.name.clone())
            .collect()
    }

    fn research_tools(&self) -> Vec<String> {
        let mut tools = self
            .tools
            .iter()
            .filter(|tool| {
                tool.permission_level == PermissionLevel::Read
                    && contains_any(
                        &tool.name,
                        &[
                            "web",
                            "search",
                            "read_document",
                            "tool_discovery",
                            "list",
                            "read",
                            "find",
                        ],
                    )
            })
            .map(|tool| tool.name.clone())
            .collect::<Vec<_>>();
        if tools.is_empty() {
            tools = self.read_tools();
        }
        tools
    }

    fn code_read_tools(&self) -> Vec<String> {
        let mut tools = self
            .tools
            .iter()
            .filter(|tool| {
                tool.permission_level == PermissionLevel::Read
                    && contains_any(
                        &tool.name,
                        &[
                            "read_file",
                            "list_directory",
                            "find_files",
                            "search_files",
                            "show_diff",
                        ],
                    )
            })
            .map(|tool| tool.name.clone())
            .collect::<Vec<_>>();
        if tools.is_empty() {
            tools = self.read_tools();
        }
        tools
    }

    fn patch_proposal_tools(&self) -> Vec<String> {
        let mut tools = self.code_read_tools();
        if self.has_tool("preview_mutation") {
            tools.push("preview_mutation".to_owned());
        }
        tools.sort();
        tools.dedup();
        tools
    }

    fn verification_tools(&self) -> Vec<String> {
        self.tools
            .iter()
            .filter(|tool| {
                tool.permission_level == PermissionLevel::Read
                    || tool.name == "run_command"
                    || contains_any(&tool.name, &["test", "verify", "check"])
            })
            .map(|tool| tool.name.clone())
            .collect()
    }

    fn write_or_execute_tools(&self) -> Vec<String> {
        self.tools
            .iter()
            .filter(|tool| tool.permission_level != PermissionLevel::Read)
            .map(|tool| tool.name.clone())
            .collect()
    }

    fn direct_write_tools(&self) -> Vec<String> {
        self.tools
            .iter()
            .filter(|tool| {
                matches!(
                    tool.name.as_str(),
                    "apply_mutation" | "write_file" | "edit_file" | "apply_patch"
                )
            })
            .map(|tool| tool.name.clone())
            .collect()
    }

    fn dynamic_execute_tools(&self) -> Vec<String> {
        self.tools
            .iter()
            .filter(|tool| {
                tool.permission_level == PermissionLevel::Execute
                    && contains_any(&tool.name, &["tool_factory", "tool_registry", "install"])
            })
            .map(|tool| tool.name.clone())
            .collect()
    }
}

fn contains_any(text: &str, needles: &[&str]) -> bool {
    let lower = text.to_ascii_lowercase();
    needles.iter().any(|needle| lower.contains(needle))
}

fn heterogeneous_request(user_request: &str) -> bool {
    contains_any(
        user_request,
        &[
            " and ", " then ", " after ", "同时", "然后", "并且", "以及", "复杂", "multiple",
            "workflow",
        ],
    )
}

fn codeish_request(user_request: &str) -> bool {
    contains_any(
        user_request,
        &["code", "src/", ".rs", ".ts", ".tsx", "代码", "实现", "修复"],
    )
}

fn stable_plan_id(user_request: &str) -> String {
    format!("orch-{}", stable_short_hash(user_request))
}

fn stable_short_hash(value: &str) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_decision_engine::{
        compile_task, CompletionDecision, CompletionEvidence, DecisionEngine, DecisionInput,
        DynamicToolPolicyInput,
    };
    use serde_json::json;

    fn tool(name: &str, permission_level: PermissionLevel) -> EngineActionDefinition {
        tool_with_metadata(name, permission_level, &[], Vec::new())
    }

    fn tool_with_metadata(
        name: &str,
        permission_level: PermissionLevel,
        capability_tags: &[&str],
        side_effects: Vec<EngineActionSideEffect>,
    ) -> EngineActionDefinition {
        EngineActionDefinition {
            name: name.to_owned(),
            description: String::new(),
            input_schema: json!({"type": "object"}),
            permission_level,
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects,
            capability_tags: capability_tags
                .iter()
                .map(|tag| (*tag).to_owned())
                .collect(),
            engine_id: None,
        }
    }

    fn plan_with_worker(worker: WorkerSpec) -> OrchestrationPlan {
        OrchestrationPlan {
            schema_version: ORCHESTRATION_SCHEMA_VERSION,
            plan_id: "p".to_owned(),
            mode: OrchestrationMode::MultiWorker,
            workers: vec![worker],
            nodes: vec![TaskNode {
                id: "n".to_owned(),
                kind: TaskNodeKind::Worker,
                worker_id: Some("worker".to_owned()),
                requires_serial: true,
            }],
            edges: Vec::new(),
            schedules: vec![serial_wave(1, "n")],
            budgets: OrchestrationBudgets::default(),
            reasons: Vec::new(),
        }
    }

    fn worker(kind: WorkerKind, allowed_tools: &[&str]) -> WorkerSpec {
        WorkerSpec {
            id: "worker".to_owned(),
            kind,
            title: "Worker".to_owned(),
            goal: "test".to_owned(),
            allowed_capability_tags: Vec::new(),
            forbidden_capability_tags: Vec::new(),
            allowed_tools: allowed_tools
                .iter()
                .map(|tool| (*tool).to_owned())
                .collect(),
            forbidden_tools: Vec::new(),
            max_iterations: 1,
            retry_budget: 0,
        }
    }

    fn decision<'a>(
        request: &'a str,
        task: &'a TaskCompilation,
        tools: &'a [EngineActionDefinition],
        policy: &'a DynamicToolPolicyInput,
    ) -> RuntimeDecision {
        DecisionEngine::new().decide_runtime(DecisionInput {
            user_request: request,
            task,
            tools,
            engine_descriptors: &[],
            registered_tools: &[],
            dynamic_policy: policy,
            project_root: None,
            requirement_analysis: None,
            requirement_analysis_failed: false,
            intent: None,
            evidence: &CompletionEvidence::default(),
        })
    }

    fn config() -> OrchestrationRuntimeConfig {
        OrchestrationRuntimeConfig {
            enabled: true,
            runtime_mode: OrchestrationRuntimeMode::Orchestrate,
            budgets: OrchestrationBudgets::default(),
        }
    }

    #[test]
    fn complex_understanding_task_generates_parallel_read_workers() {
        let request = "analyze the code and search docs without changing code";
        let task = compile_task(request);
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("search_files", PermissionLevel::Read),
            tool("web_research", PermissionLevel::Read),
            tool("apply_mutation", PermissionLevel::Write),
        ];
        let policy = DynamicToolPolicyInput::default();
        let runtime_decision = decision(request, &task, &tools, &policy);

        let plan = OrchestrationEngine::new().plan(OrchestrationInput {
            user_request: request,
            task: &task,
            runtime_decision: &runtime_decision,
            tools: &tools,
            engine_descriptors: &[],
            registered_tools: &[],
            dynamic_policy: &policy,
            runtime_config: config(),
        });

        assert_eq!(plan.mode, OrchestrationMode::MultiWorker);
        assert!(plan
            .schedules
            .iter()
            .any(|wave| wave.parallelism == ScheduleParallelism::ParallelRead));
        assert!(plan.workers.iter().any(|worker| {
            worker.kind == WorkerKind::ResearchWorker
                && worker
                    .allowed_tools
                    .iter()
                    .all(|tool| tool != "apply_mutation")
        }));
        assert!(OrchestrationEngine::new().validate(&plan, &tools).valid);
    }

    #[test]
    fn code_modify_task_generates_patch_apply_verify_flow() {
        let request = "fix src/main.rs and run tests";
        let mut task = compile_task(request);
        task.primary_goal = PrimaryGoal::Modify;
        task.target.kind = TaskTargetKind::Code;
        let tools = vec![
            tool_with_metadata(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            tool_with_metadata(
                "search_files",
                PermissionLevel::Read,
                &["project.read", "code.search"],
                vec![EngineActionSideEffect::Read],
            ),
            tool_with_metadata(
                "preview_mutation",
                PermissionLevel::Write,
                &["project.write.preview"],
                vec![EngineActionSideEffect::Read],
            ),
            tool_with_metadata(
                "apply_mutation",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
            tool_with_metadata(
                "run_command",
                PermissionLevel::Execute,
                &["command.execute"],
                vec![
                    EngineActionSideEffect::Read,
                    EngineActionSideEffect::Write,
                    EngineActionSideEffect::Execute,
                ],
            ),
        ];
        let policy = DynamicToolPolicyInput::default();
        let base_decision = decision(request, &task, &tools, &policy);
        let runtime_decision = RuntimeDecision {
            task: task.clone(),
            requirement_analysis: base_decision.requirement_analysis,
            requirement_analysis_failed: false,
            intent_profile: base_decision.intent_profile,
            intent_contract: base_decision.intent_contract,
            capability_map: base_decision.capability_map,
            tool_exposure: base_decision.tool_exposure,
            execution_graph: base_decision.execution_graph,
            code_step: base_decision.code_step,
            plan_visibility: base_decision.plan_visibility,
            completion: CompletionDecision::NeedsToolEvidence,
            reasons: Vec::new(),
        };

        let plan = OrchestrationEngine::new().plan(OrchestrationInput {
            user_request: request,
            task: &task,
            runtime_decision: &runtime_decision,
            tools: &tools,
            engine_descriptors: &[],
            registered_tools: &[],
            dynamic_policy: &policy,
            runtime_config: config(),
        });

        let node_ids = plan
            .nodes
            .iter()
            .map(|node| node.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            node_ids,
            vec![
                "context_node",
                "code_analysis_node",
                "patch_proposal_node",
                "apply_proposals_node",
                "verification_node",
                "validation_node",
                "synthesis_node"
            ]
        );
        assert_eq!(
            plan.nodes
                .iter()
                .find(|node| node.id == "validation_node")
                .map(|node| node.kind),
            Some(TaskNodeKind::ValidationGate)
        );
        assert!(plan
            .workers
            .iter()
            .all(|worker| worker.kind != WorkerKind::ValidationGate));
        let patch_worker = plan
            .workers
            .iter()
            .find(|worker| worker.kind == WorkerKind::PatchProposalWorker)
            .unwrap();
        assert!(patch_worker
            .allowed_tools
            .contains(&"preview_mutation".to_owned()));
        assert!(patch_worker
            .allowed_capability_tags
            .contains(&"project.write.preview".to_owned()));
        assert!(!patch_worker
            .allowed_tools
            .contains(&"apply_mutation".to_owned()));
        assert!(OrchestrationEngine::new().validate(&plan, &tools).valid);
    }

    #[test]
    fn validation_rejects_direct_mutation_in_patch_worker() {
        let tools = vec![
            tool("preview_mutation", PermissionLevel::Write),
            tool("apply_mutation", PermissionLevel::Write),
        ];
        let plan = OrchestrationPlan {
            schema_version: ORCHESTRATION_SCHEMA_VERSION,
            plan_id: "p".to_owned(),
            mode: OrchestrationMode::MultiWorker,
            workers: vec![WorkerSpec {
                id: "patch".to_owned(),
                kind: WorkerKind::PatchProposalWorker,
                title: "Patch".to_owned(),
                goal: "bad".to_owned(),
                allowed_capability_tags: Vec::new(),
                forbidden_capability_tags: Vec::new(),
                allowed_tools: vec!["preview_mutation".to_owned(), "apply_mutation".to_owned()],
                forbidden_tools: Vec::new(),
                max_iterations: 1,
                retry_budget: 0,
            }],
            nodes: vec![TaskNode {
                id: "n".to_owned(),
                kind: TaskNodeKind::Worker,
                worker_id: Some("patch".to_owned()),
                requires_serial: true,
            }],
            edges: Vec::new(),
            schedules: vec![serial_wave(1, "n")],
            budgets: OrchestrationBudgets::default(),
            reasons: Vec::new(),
        };

        let validation = OrchestrationEngine::new().validate(&plan, &tools);

        assert!(!validation.valid);
        assert!(validation
            .errors
            .iter()
            .any(|error| error.code == OrchestrationBlockerCode::ForbiddenTool));
    }

    #[test]
    fn validation_rejects_patch_worker_custom_write_capability() {
        let tools = vec![
            tool_with_metadata(
                "preview_mutation",
                PermissionLevel::Write,
                &["project.write.preview"],
                vec![EngineActionSideEffect::Read],
            ),
            tool_with_metadata(
                "custom_writer",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
        ];
        let plan = plan_with_worker(worker(
            WorkerKind::PatchProposalWorker,
            &["preview_mutation", "custom_writer"],
        ));

        let validation = OrchestrationEngine::new().validate(&plan, &tools);

        assert!(!validation.valid);
        assert!(validation
            .errors
            .iter()
            .any(|error| error.message.contains("custom_writer")));
    }

    #[test]
    fn validation_rejects_verification_worker_write_tools() {
        let tools = vec![
            tool_with_metadata(
                "read_file",
                PermissionLevel::Read,
                &["project.read"],
                vec![EngineActionSideEffect::Read],
            ),
            tool_with_metadata(
                "run_command",
                PermissionLevel::Execute,
                &["command.execute"],
                vec![
                    EngineActionSideEffect::Read,
                    EngineActionSideEffect::Write,
                    EngineActionSideEffect::Execute,
                ],
            ),
            tool_with_metadata(
                "preview_mutation",
                PermissionLevel::Write,
                &["project.write.preview"],
                vec![EngineActionSideEffect::Read],
            ),
            tool_with_metadata(
                "apply_mutation",
                PermissionLevel::Write,
                &["project.write"],
                vec![EngineActionSideEffect::Write],
            ),
        ];
        let plan = plan_with_worker(worker(
            WorkerKind::VerificationWorker,
            &[
                "read_file",
                "run_command",
                "preview_mutation",
                "apply_mutation",
            ],
        ));

        let validation = OrchestrationEngine::new().validate(&plan, &tools);

        assert!(!validation.valid);
        assert!(validation
            .errors
            .iter()
            .any(|error| error.message.contains("preview_mutation")));
        assert!(validation
            .errors
            .iter()
            .any(|error| error.message.contains("apply_mutation")));
    }

    #[test]
    fn validation_allows_read_only_discovery_for_research_worker() {
        let tools = vec![tool_with_metadata(
            "tool_discovery_analysis",
            PermissionLevel::Read,
            &["plugin.call"],
            vec![EngineActionSideEffect::Read],
        )];
        let plan = plan_with_worker(worker(
            WorkerKind::ResearchWorker,
            &["tool_discovery_analysis"],
        ));

        let validation = OrchestrationEngine::new().validate(&plan, &tools);

        assert!(validation.valid);
    }

    #[test]
    fn validation_rejects_unknown_tools_duplicate_nodes_cycles_and_parallel_writes() {
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("run_command", PermissionLevel::Execute),
        ];
        let plan = OrchestrationPlan {
            schema_version: ORCHESTRATION_SCHEMA_VERSION,
            plan_id: "p".to_owned(),
            mode: OrchestrationMode::MultiWorker,
            workers: vec![WorkerSpec {
                id: "verify".to_owned(),
                kind: WorkerKind::VerificationWorker,
                title: "Verify".to_owned(),
                goal: "run".to_owned(),
                allowed_capability_tags: Vec::new(),
                forbidden_capability_tags: Vec::new(),
                allowed_tools: vec!["run_command".to_owned(), "missing".to_owned()],
                forbidden_tools: Vec::new(),
                max_iterations: 1,
                retry_budget: 0,
            }],
            nodes: vec![
                TaskNode {
                    id: "a".to_owned(),
                    kind: TaskNodeKind::Worker,
                    worker_id: Some("verify".to_owned()),
                    requires_serial: false,
                },
                TaskNode {
                    id: "a".to_owned(),
                    kind: TaskNodeKind::Worker,
                    worker_id: Some("verify".to_owned()),
                    requires_serial: false,
                },
            ],
            edges: vec![
                TaskEdge {
                    from: "a".to_owned(),
                    to: "b".to_owned(),
                },
                TaskEdge {
                    from: "a".to_owned(),
                    to: "a".to_owned(),
                },
            ],
            schedules: vec![ScheduleWave {
                id: 1,
                node_ids: vec!["a".to_owned()],
                parallelism: ScheduleParallelism::ParallelRead,
            }],
            budgets: OrchestrationBudgets::default(),
            reasons: Vec::new(),
        };

        let validation = OrchestrationEngine::new().validate(&plan, &tools);

        assert!(!validation.valid);
        assert!(validation
            .errors
            .iter()
            .any(|error| error.code == OrchestrationBlockerCode::UnknownTool));
        assert!(validation
            .errors
            .iter()
            .any(|error| error.message.contains("duplicated")));
        assert!(validation
            .errors
            .iter()
            .any(|error| error.message.contains("cycle")));
        assert!(validation
            .errors
            .iter()
            .any(|error| error.message.contains("parallel read wave")));
    }

    #[test]
    fn dynamic_tools_disabled_generates_research_path_without_install_invoke() {
        let request = "create a tool for a not integrated external api";
        let mut task = compile_task(request);
        task.primary_goal = PrimaryGoal::Extend;
        let tools = vec![
            tool("tool_discovery_analysis", PermissionLevel::Read),
            tool("tool_factory_install", PermissionLevel::Execute),
            tool("tool_registry_invoke", PermissionLevel::Execute),
        ];
        let policy = DynamicToolPolicyInput::default();
        let runtime_decision = decision(request, &task, &tools, &policy);

        let plan = OrchestrationEngine::new().plan(OrchestrationInput {
            user_request: request,
            task: &task,
            runtime_decision: &runtime_decision,
            tools: &tools,
            engine_descriptors: &[],
            registered_tools: &[],
            dynamic_policy: &policy,
            runtime_config: config(),
        });

        let research = plan
            .workers
            .iter()
            .find(|worker| worker.kind == WorkerKind::ResearchWorker)
            .unwrap();
        assert!(research
            .allowed_tools
            .contains(&"tool_discovery_analysis".to_owned()));
        assert!(!research
            .allowed_tools
            .contains(&"tool_factory_install".to_owned()));
        assert!(!research
            .allowed_tools
            .contains(&"tool_registry_invoke".to_owned()));
    }

    #[test]
    fn final_decision_requires_modify_evidence() {
        let request = "fix src/main.rs and test";
        let mut task = compile_task(request);
        task.primary_goal = PrimaryGoal::Modify;
        let plan = OrchestrationPlan {
            schema_version: ORCHESTRATION_SCHEMA_VERSION,
            plan_id: "p".to_owned(),
            mode: OrchestrationMode::MultiWorker,
            workers: Vec::new(),
            nodes: Vec::new(),
            edges: Vec::new(),
            schedules: Vec::new(),
            budgets: OrchestrationBudgets::default(),
            reasons: Vec::new(),
        };
        let mut state = OrchestrationEngine::new().initial_state(&plan, "run");

        assert_eq!(
            final_decision(&task, &state).outcome,
            OrchestrationFinalOutcome::Incomplete
        );

        state.add_patch_proposal(PatchProposal {
            id: "p1".to_owned(),
            worker_id: "patch".to_owned(),
            engine_call_id: "call".to_owned(),
            path: Some("src/main.rs".to_owned()),
            arguments: json!({}),
            preview: json!({}),
            diff: None,
            before_hash: None,
            after_hash: None,
            status: PatchProposalStatus::Applied,
        });
        state.add_evidence(evidence_record(
            "e1",
            OrchestrationEvidenceKind::Verification,
            "verification",
            json!({}),
        ));
        state.add_evidence(evidence_record(
            "e2",
            OrchestrationEvidenceKind::Synthesis,
            "synthesis",
            json!({}),
        ));

        assert_eq!(
            final_decision(&task, &state).outcome,
            OrchestrationFinalOutcome::Complete
        );
    }
}
