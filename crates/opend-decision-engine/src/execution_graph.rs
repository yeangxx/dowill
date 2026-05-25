//! Controlled artifact execution graph contracts and MVP validation.

use crate::{
    is_dynamic_tool_management_tool, CapabilityMap, DynamicToolPolicyInput, PrimaryGoal,
    TaskCompilation, TaskTargetKind,
};
use opend_protocol::{capability_tag, EngineActionDefinition, PermissionLevel};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};

pub const DEFAULT_GRAPH_MAX_REPLANS: u32 = 1;
pub const DEFAULT_GRAPH_MAX_DRAFTS: u32 = 1;
pub const DEFAULT_GRAPH_MAX_DEPTH: u32 = 8;
pub const DEFAULT_GRAPH_MAX_NODES: u32 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionGraphStatus {
    Draft,
    Validated,
    Running,
    Completed,
    Blocked,
    Failed,
    Replanning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphNodeKind {
    ContextCollect,
    CapabilityCheck,
    EngineCall,
    WebResearch,
    ToolDraft,
    SkillDraft,
    ArtifactVerify,
    DecisionGate,
    Replan,
    Blocker,
    Finalize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionGateOutcome {
    Continue,
    Replan,
    EmitToolDraft,
    EmitSkillDraft,
    EmitBlocker,
    FinalizeReady,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphErrorCode {
    CapabilityMissing,
    ToolNotAllowed,
    ToolNotFound,
    PermissionDenied,
    DynamicDisabled,
    ArtifactVerifyFailed,
    GraphBudgetExceeded,
    ReplanLimitExceeded,
    InvalidGraphNode,
    InsufficientEvidence,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureMode {
    #[default]
    BlockerOrDraft,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactStoragePolicy {
    #[default]
    TempThenFinalize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactOwnership {
    #[default]
    RunScoped,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactVisibility {
    #[default]
    UserDeliverable,
    InternalIntermediate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    ArtifactEvidence,
    ToolEvidence,
    DraftEvidence,
    BlockerEvidence,
    VerificationEvidence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceValidity {
    Valid,
    Invalid,
    Stale,
    Unverified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeResultStatus {
    Success,
    Failed,
    Blocked,
    Skipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinalGuardOutcome {
    FinalSuccess,
    FinalDraft,
    FinalBlocker,
    FinalIncomplete,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactContract {
    pub artifact_type: String,
    pub expected_format: String,
    pub done_when: Vec<String>,
    pub verification_rules: Vec<String>,
    pub required_evidence: Vec<EvidenceKind>,
    pub failure_mode: FailureMode,
    pub storage_policy: ArtifactStoragePolicy,
    pub ownership: ArtifactOwnership,
    pub visibility: ArtifactVisibility,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphBudgets {
    pub replans: u32,
    pub drafts: u32,
    pub depth: u32,
    pub nodes: u32,
}

impl Default for GraphBudgets {
    fn default() -> Self {
        Self {
            replans: DEFAULT_GRAPH_MAX_REPLANS,
            drafts: DEFAULT_GRAPH_MAX_DRAFTS,
            depth: DEFAULT_GRAPH_MAX_DEPTH,
            nodes: DEFAULT_GRAPH_MAX_NODES,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraphNode {
    pub id: String,
    pub kind: GraphNodeKind,
    #[serde(default)]
    pub input: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphEdge {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExecutionGraph {
    pub schema_version: u32,
    pub graph_id: String,
    pub artifact_contract: ArtifactContract,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub budgets: GraphBudgets,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvidenceRecord {
    pub id: String,
    pub kind: EvidenceKind,
    pub source_node: String,
    #[serde(default)]
    pub payload: Value,
    pub created_at: String,
    pub validity: EvidenceValidity,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDraftSpec {
    pub draft_type: String,
    pub name: String,
    pub purpose: String,
    pub required_inputs: Vec<String>,
    pub expected_outputs: Vec<String>,
    pub why_missing: String,
    pub used_by_node: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillDraftSpec {
    pub draft_type: String,
    pub name: String,
    pub purpose: String,
    pub applicable_patterns: Vec<String>,
    pub steps_summary: Vec<String>,
    pub why_reusable: String,
    pub observed_from_run: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "draft_type", rename_all = "snake_case")]
pub enum DraftRecord {
    Tool(ToolDraftSpec),
    Skill(SkillDraftSpec),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlockerRecord {
    pub code: GraphErrorCode,
    pub message: String,
    pub source_node: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NodeResult {
    pub node_id: String,
    pub status: NodeResultStatus,
    #[serde(default)]
    pub output: Value,
    pub evidence_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<GraphErrorCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    pub retryable: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExecutionGraphState {
    pub schema_version: u32,
    pub graph_id: String,
    pub run_id: String,
    pub artifact_contract: ArtifactContract,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_node: Option<String>,
    pub completed_nodes: Vec<String>,
    pub failed_nodes: Vec<String>,
    pub evidence_pool: Vec<EvidenceRecord>,
    pub drafts: Vec<DraftRecord>,
    pub blockers: Vec<BlockerRecord>,
    pub budgets_left: GraphBudgets,
    pub status: ExecutionGraphStatus,
    pub node_results: Vec<NodeResult>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraphPatch {
    pub replace_nodes: Vec<GraphNode>,
    pub append_nodes: Vec<GraphNode>,
    pub blocker: Option<BlockerRecord>,
    pub finalize: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphValidationError {
    pub code: GraphErrorCode,
    pub node_id: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedToolHandle {
    pub node_id: String,
    pub tool_name: String,
    pub permission_level: PermissionLevel,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphValidationResult {
    pub valid: bool,
    pub errors: Vec<GraphValidationError>,
    pub resolved_tools: Vec<ResolvedToolHandle>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinalGuardDecision {
    pub outcome: FinalGuardOutcome,
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionGraphTriggerDecision {
    pub should_enter: bool,
    pub reasons: Vec<String>,
}

pub struct ExecutionGraphTriggerInput<'a> {
    pub user_request: &'a str,
    pub task: &'a TaskCompilation,
    pub capability_map: &'a CapabilityMap,
    pub needs_web_research: bool,
    pub needs_draft_or_replan: bool,
}

pub struct ExecutionGraphPlanInput<'a> {
    pub user_request: &'a str,
    pub task: &'a TaskCompilation,
    pub capability_map: &'a CapabilityMap,
    pub needs_web_research: bool,
    pub needs_tool_draft: bool,
    pub needs_skill_draft: bool,
    pub runtime_config: &'a ExecutionGraphRuntimeConfig,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionGraphRuntimeConfig {
    pub max_tool_drafts_per_run: u32,
}

impl Default for ExecutionGraphRuntimeConfig {
    fn default() -> Self {
        Self {
            max_tool_drafts_per_run: DEFAULT_GRAPH_MAX_DRAFTS,
        }
    }
}

pub struct GraphValidationInput<'a> {
    pub graph: &'a ExecutionGraph,
    pub tools: &'a [EngineActionDefinition],
    pub capability_map: &'a CapabilityMap,
    pub dynamic_policy: &'a DynamicToolPolicyInput,
}

impl ExecutionGraphState {
    pub fn new(graph: &ExecutionGraph, run_id: impl Into<String>) -> Self {
        Self {
            schema_version: graph.schema_version,
            graph_id: graph.graph_id.clone(),
            run_id: run_id.into(),
            artifact_contract: graph.artifact_contract.clone(),
            current_node: None,
            completed_nodes: Vec::new(),
            failed_nodes: Vec::new(),
            evidence_pool: Vec::new(),
            drafts: Vec::new(),
            blockers: Vec::new(),
            budgets_left: graph.budgets,
            status: ExecutionGraphStatus::Draft,
            node_results: Vec::new(),
        }
    }

    pub fn transition(&mut self, next: ExecutionGraphStatus) -> Result<(), String> {
        if !can_transition(self.status, next) {
            return Err(format!(
                "invalid execution graph transition: {:?} -> {:?}",
                self.status, next
            ));
        }
        self.status = next;
        Ok(())
    }

    pub fn record_node_result(&mut self, result: NodeResult) {
        self.current_node = Some(result.node_id.clone());
        match result.status {
            NodeResultStatus::Success => self.completed_nodes.push(result.node_id.clone()),
            NodeResultStatus::Failed | NodeResultStatus::Blocked => {
                self.failed_nodes.push(result.node_id.clone())
            }
            NodeResultStatus::Skipped => {}
        }
        if self.budgets_left.nodes > 0 {
            self.budgets_left.nodes -= 1;
        }
        self.node_results.push(result);
    }

    pub fn add_evidence(&mut self, evidence: EvidenceRecord) {
        self.evidence_pool.push(evidence);
    }

    pub fn add_draft(&mut self, draft: DraftRecord) {
        if self.budgets_left.drafts > 0 {
            self.budgets_left.drafts -= 1;
        }
        self.drafts.push(draft);
    }

    pub fn add_blocker(&mut self, blocker: BlockerRecord) {
        self.blockers.push(blocker);
    }
}

pub fn can_transition(from: ExecutionGraphStatus, to: ExecutionGraphStatus) -> bool {
    matches!(
        (from, to),
        (ExecutionGraphStatus::Draft, ExecutionGraphStatus::Validated)
            | (
                ExecutionGraphStatus::Validated,
                ExecutionGraphStatus::Running
            )
            | (
                ExecutionGraphStatus::Running,
                ExecutionGraphStatus::Completed
            )
            | (ExecutionGraphStatus::Running, ExecutionGraphStatus::Blocked)
            | (ExecutionGraphStatus::Running, ExecutionGraphStatus::Failed)
            | (
                ExecutionGraphStatus::Running,
                ExecutionGraphStatus::Replanning
            )
            | (
                ExecutionGraphStatus::Replanning,
                ExecutionGraphStatus::Running
            )
            | (
                ExecutionGraphStatus::Replanning,
                ExecutionGraphStatus::Blocked
            )
    )
}

pub fn trigger_execution_graph(
    input: ExecutionGraphTriggerInput<'_>,
) -> ExecutionGraphTriggerDecision {
    let mut reasons = Vec::new();
    if explicit_artifact_request(input.user_request) {
        reasons.push("explicit_artifact_request".to_owned());
    }
    if done_when_needs_artifact_evidence(&input.task.done_when.description) {
        reasons.push("done_when_requires_artifact_evidence".to_owned());
    }
    if input.task.primary_goal == PrimaryGoal::Extend {
        reasons.push("real_capability_gap".to_owned());
    }
    if input.needs_web_research {
        reasons.push("web_research_requested".to_owned());
    }
    if input.needs_draft_or_replan
        || input.task.next_action.kind == crate::NextActionKind::ResearchCapabilityGap
    {
        reasons.push("draft_blocker_or_replan_branch".to_owned());
    }
    if heterogeneous_multistep(input.user_request) {
        reasons.push("heterogeneous_multistep_artifact_task".to_owned());
    }
    if input
        .capability_map
        .dynamic_tool_policy
        .eligible_for_current_task
    {
        reasons.push("dynamic_extend_eligible".to_owned());
    }

    ExecutionGraphTriggerDecision {
        should_enter: !reasons.is_empty(),
        reasons,
    }
}

pub fn build_execution_graph(input: ExecutionGraphPlanInput<'_>) -> ExecutionGraph {
    let contract = infer_artifact_contract(input.user_request, input.task);
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    push_node(
        &mut nodes,
        "context_collect",
        GraphNodeKind::ContextCollect,
        json!({
            "collect": ["capability_map", "project_constraints"],
        }),
    );
    push_node(
        &mut nodes,
        "capability_check",
        GraphNodeKind::CapabilityCheck,
        json!({
            "requirement": contract.artifact_type,
        }),
    );
    push_edge(&mut edges, "context_collect", "capability_check");

    let mut previous = "capability_check";
    if input.needs_web_research || explicit_artifact_request(input.user_request) {
        let read_only_web_research = input.needs_web_research
            && !input.needs_tool_draft
            && !input.needs_skill_draft
            && input.task.primary_goal != PrimaryGoal::Extend;
        push_node(
            &mut nodes,
            "web_research",
            GraphNodeKind::WebResearch,
            json!({
                "capability": capability_tag::WEB_SEARCH,
                "query": input.user_request,
                "allow_unavailable_provider": read_only_web_research,
            }),
        );
        push_edge(&mut edges, previous, "web_research");
        previous = "web_research";
    }

    push_node(
        &mut nodes,
        "decision_gate",
        GraphNodeKind::DecisionGate,
        json!({
            "allowed_decisions": [
                "continue",
                "emit_tool_draft",
                "emit_skill_draft",
                "emit_blocker",
                "finalize_ready"
            ],
        }),
    );
    push_edge(&mut edges, previous, "decision_gate");
    previous = "decision_gate";

    if input.needs_tool_draft {
        push_node(
            &mut nodes,
            "tool_draft",
            GraphNodeKind::ToolDraft,
            json!(tool_draft_spec(&contract, "tool_draft")),
        );
        push_edge(&mut edges, previous, "tool_draft");
        previous = "tool_draft";
    } else if input.needs_skill_draft {
        push_node(
            &mut nodes,
            "skill_draft",
            GraphNodeKind::SkillDraft,
            json!(skill_draft_spec(
                &contract,
                input.user_request,
                "skill_draft"
            )),
        );
        push_edge(&mut edges, previous, "skill_draft");
        previous = "skill_draft";
    }

    if (input.task.primary_goal == PrimaryGoal::Extend || input.needs_tool_draft)
        && !input
            .capability_map
            .dynamic_tool_policy
            .eligible_for_current_task
    {
        let code = if input.capability_map.dynamic_tool_policy.enabled {
            GraphErrorCode::CapabilityMissing
        } else {
            GraphErrorCode::DynamicDisabled
        };
        push_node(
            &mut nodes,
            "blocker",
            GraphNodeKind::Blocker,
            json!({
                "error_code": code,
                "reason": "Required artifact capability is not executable in the current runtime.",
            }),
        );
        push_edge(&mut edges, previous, "blocker");
        previous = "blocker";
    }

    push_node(
        &mut nodes,
        "artifact_verify",
        GraphNodeKind::ArtifactVerify,
        json!({
            "verification_rules": contract.verification_rules,
        }),
    );
    push_edge(&mut edges, previous, "artifact_verify");
    push_node(&mut nodes, "finalize", GraphNodeKind::Finalize, json!({}));
    push_edge(&mut edges, "artifact_verify", "finalize");

    ExecutionGraph {
        schema_version: 1,
        graph_id: stable_graph_id(input.user_request),
        artifact_contract: contract,
        nodes,
        edges,
        budgets: GraphBudgets {
            drafts: input
                .runtime_config
                .max_tool_drafts_per_run
                .max(DEFAULT_GRAPH_MAX_DRAFTS),
            ..GraphBudgets::default()
        },
    }
}

pub fn validate_execution_graph(input: GraphValidationInput<'_>) -> GraphValidationResult {
    let mut errors = Vec::new();
    let mut resolved_tools = Vec::new();
    let tools_by_name = input
        .tools
        .iter()
        .map(|tool| (tool.name.as_str(), tool))
        .collect::<BTreeMap<_, _>>();

    if input.graph.nodes.len() as u32 > input.graph.budgets.nodes
        || input.graph.nodes.len() as u32 > input.graph.budgets.depth
    {
        errors.push(validation_error(
            GraphErrorCode::GraphBudgetExceeded,
            None,
            "graph node count exceeds node/depth budget",
        ));
    }
    if input.graph.budgets.replans > DEFAULT_GRAPH_MAX_REPLANS {
        errors.push(validation_error(
            GraphErrorCode::ReplanLimitExceeded,
            None,
            "graph replan budget exceeds MVP limit",
        ));
    }

    let mut seen = BTreeSet::new();
    for node in &input.graph.nodes {
        if node.id.trim().is_empty() || !seen.insert(node.id.clone()) {
            errors.push(validation_error(
                GraphErrorCode::InvalidGraphNode,
                Some(&node.id),
                "node id is empty or duplicated",
            ));
            continue;
        }
        validate_node(
            node,
            &tools_by_name,
            input.capability_map,
            input.dynamic_policy,
            &mut resolved_tools,
            &mut errors,
        );
    }

    let node_ids = input
        .graph
        .nodes
        .iter()
        .map(|node| node.id.as_str())
        .collect::<BTreeSet<_>>();
    for edge in &input.graph.edges {
        if !node_ids.contains(edge.from.as_str()) || !node_ids.contains(edge.to.as_str()) {
            errors.push(validation_error(
                GraphErrorCode::InvalidGraphNode,
                None,
                "edge references an unknown node",
            ));
        }
    }

    GraphValidationResult {
        valid: errors.is_empty(),
        errors,
        resolved_tools,
    }
}

pub fn final_guard_decision(state: &ExecutionGraphState) -> FinalGuardDecision {
    let evidence_kinds = state
        .evidence_pool
        .iter()
        .filter(|record| record.validity == EvidenceValidity::Valid)
        .map(|record| record.kind)
        .collect::<BTreeSet<_>>();
    let has_required = state
        .artifact_contract
        .required_evidence
        .iter()
        .all(|kind| evidence_kinds.contains(kind));
    let has_verification = evidence_kinds.contains(&EvidenceKind::VerificationEvidence);
    let has_artifact = evidence_kinds.contains(&EvidenceKind::ArtifactEvidence);
    let has_draft =
        !state.drafts.is_empty() || evidence_kinds.contains(&EvidenceKind::DraftEvidence);
    let has_blocker =
        !state.blockers.is_empty() || evidence_kinds.contains(&EvidenceKind::BlockerEvidence);

    if has_required && has_artifact && has_verification && !has_blocker {
        return FinalGuardDecision {
            outcome: FinalGuardOutcome::FinalSuccess,
            reasons: vec!["required artifact evidence and verification are valid".to_owned()],
        };
    }
    if has_blocker {
        return FinalGuardDecision {
            outcome: FinalGuardOutcome::FinalBlocker,
            reasons: vec!["unresolved blocker evidence exists".to_owned()],
        };
    }
    if has_draft {
        return FinalGuardDecision {
            outcome: FinalGuardOutcome::FinalDraft,
            reasons: vec!["draft evidence exists for the missing capability".to_owned()],
        };
    }
    FinalGuardDecision {
        outcome: FinalGuardOutcome::FinalIncomplete,
        reasons: vec!["required evidence is incomplete".to_owned()],
    }
}

pub fn evidence_record(
    id: impl Into<String>,
    kind: EvidenceKind,
    source_node: impl Into<String>,
    payload: Value,
    validity: EvidenceValidity,
) -> EvidenceRecord {
    EvidenceRecord {
        id: id.into(),
        kind,
        source_node: source_node.into(),
        payload,
        created_at: chrono::Utc::now().to_rfc3339(),
        validity,
    }
}

pub fn node_result(
    node_id: impl Into<String>,
    status: NodeResultStatus,
    output: Value,
    evidence_refs: Vec<String>,
    error_code: Option<GraphErrorCode>,
    error_message: Option<String>,
    retryable: bool,
) -> NodeResult {
    NodeResult {
        node_id: node_id.into(),
        status,
        output,
        evidence_refs,
        error_code,
        error_message,
        retryable,
    }
}

pub fn tool_draft_spec(contract: &ArtifactContract, used_by_node: &str) -> ToolDraftSpec {
    ToolDraftSpec {
        draft_type: "tool".to_owned(),
        name: format!("{}_tool_draft", contract.artifact_type),
        purpose: format!(
            "Provide real execution capability for {} artifacts.",
            contract.artifact_type
        ),
        required_inputs: vec![
            "prompt".to_owned(),
            "artifact_contract".to_owned(),
            "references".to_owned(),
        ],
        expected_outputs: vec![
            "artifact_path".to_owned(),
            "engine_result".to_owned(),
            "verification_result".to_owned(),
        ],
        why_missing: "No registered tool can produce the requested artifact.".to_owned(),
        used_by_node: used_by_node.to_owned(),
    }
}

pub fn skill_draft_spec(
    contract: &ArtifactContract,
    user_request: &str,
    observed_from_run: &str,
) -> SkillDraftSpec {
    SkillDraftSpec {
        draft_type: "skill".to_owned(),
        name: format!("{}_workflow_skill_draft", contract.artifact_type),
        purpose: format!(
            "Capture reusable workflow knowledge for {} artifact tasks.",
            contract.artifact_type
        ),
        applicable_patterns: vec![contract.artifact_type.clone()],
        steps_summary: vec![
            "Collect minimal context and capability evidence.".to_owned(),
            "Use existing tools before proposing drafts.".to_owned(),
            "Verify artifact evidence before final response.".to_owned(),
        ],
        why_reusable: "The request pattern can recur across runs.".to_owned(),
        observed_from_run: format!("{observed_from_run}: {user_request}"),
    }
}

pub fn graph_error_code_name(code: GraphErrorCode) -> &'static str {
    match code {
        GraphErrorCode::CapabilityMissing => "CAPABILITY_MISSING",
        GraphErrorCode::ToolNotAllowed => "TOOL_NOT_ALLOWED",
        GraphErrorCode::ToolNotFound => "TOOL_NOT_FOUND",
        GraphErrorCode::PermissionDenied => "PERMISSION_DENIED",
        GraphErrorCode::DynamicDisabled => "DYNAMIC_DISABLED",
        GraphErrorCode::ArtifactVerifyFailed => "ARTIFACT_VERIFY_FAILED",
        GraphErrorCode::GraphBudgetExceeded => "GRAPH_BUDGET_EXCEEDED",
        GraphErrorCode::ReplanLimitExceeded => "REPLAN_LIMIT_EXCEEDED",
        GraphErrorCode::InvalidGraphNode => "INVALID_GRAPH_NODE",
        GraphErrorCode::InsufficientEvidence => "INSUFFICIENT_EVIDENCE",
    }
}

pub fn final_guard_outcome_name(outcome: FinalGuardOutcome) -> &'static str {
    match outcome {
        FinalGuardOutcome::FinalSuccess => "final_success",
        FinalGuardOutcome::FinalDraft => "final_draft",
        FinalGuardOutcome::FinalBlocker => "final_blocker",
        FinalGuardOutcome::FinalIncomplete => "final_incomplete",
    }
}

fn push_node(nodes: &mut Vec<GraphNode>, id: &str, kind: GraphNodeKind, input: Value) {
    nodes.push(GraphNode {
        id: id.to_owned(),
        kind,
        input,
    });
}

fn push_edge(edges: &mut Vec<GraphEdge>, from: &str, to: &str) {
    edges.push(GraphEdge {
        from: from.to_owned(),
        to: to.to_owned(),
    });
}

fn infer_artifact_contract(user_request: &str, task: &TaskCompilation) -> ArtifactContract {
    let text = normalize(user_request);
    let (artifact_type, expected_format) = if contains_any(&text, &["视频", "video"]) {
        ("video", "mp4")
    } else if contains_any(&text, &["ppt", "powerpoint", "slide", "slides"]) {
        ("presentation", "pptx")
    } else if contains_any(&text, &["表格", "xlsx", "excel", "spreadsheet"]) {
        ("spreadsheet", "xlsx")
    } else if contains_any(&text, &["pdf"]) {
        ("document", "pdf")
    } else if contains_any(&text, &["word", "docx", "文档"]) {
        ("document", "docx")
    } else if contains_any(&text, &["图片", "图像", "image", "poster", "海报"]) {
        ("image", "png")
    } else if task.target.kind == TaskTargetKind::ExternalCapability {
        ("external_artifact", "json")
    } else {
        ("artifact", "unknown")
    };

    ArtifactContract {
        artifact_type: artifact_type.to_owned(),
        expected_format: expected_format.to_owned(),
        done_when: vec![
            "artifact_path_exists".to_owned(),
            "verification_passed".to_owned(),
        ],
        verification_rules: vec![
            "file_exists".to_owned(),
            "extension_matches".to_owned(),
            "non_zero_size".to_owned(),
        ],
        required_evidence: vec![EvidenceKind::ArtifactEvidence, EvidenceKind::ToolEvidence],
        failure_mode: FailureMode::BlockerOrDraft,
        storage_policy: ArtifactStoragePolicy::TempThenFinalize,
        ownership: ArtifactOwnership::RunScoped,
        visibility: ArtifactVisibility::UserDeliverable,
    }
}

fn validate_node(
    node: &GraphNode,
    tools: &BTreeMap<&str, &EngineActionDefinition>,
    capability_map: &CapabilityMap,
    dynamic_policy: &DynamicToolPolicyInput,
    resolved_tools: &mut Vec<ResolvedToolHandle>,
    errors: &mut Vec<GraphValidationError>,
) {
    match node.kind {
        GraphNodeKind::CapabilityCheck => {
            if node
                .input
                .get("requirement")
                .and_then(Value::as_str)
                .is_none()
            {
                errors.push(validation_error(
                    GraphErrorCode::InvalidGraphNode,
                    Some(&node.id),
                    "capability_check requires a requirement string",
                ));
            }
        }
        GraphNodeKind::EngineCall => {
            validate_tool_ref(
                node,
                tools,
                capability_map,
                dynamic_policy,
                resolved_tools,
                errors,
            );
        }
        GraphNodeKind::WebResearch => {
            let Some(tool) = find_read_only_web_evidence_tool(tools) else {
                errors.push(validation_error(
                    GraphErrorCode::ToolNotFound,
                    Some(&node.id),
                    "web research requires a registered read-only web evidence capability",
                ));
                return;
            };
            let allow_unavailable_provider = node
                .input
                .get("allow_unavailable_provider")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if broad_web_search_unavailable(tool) && !allow_unavailable_provider {
                errors.push(validation_error(
                    GraphErrorCode::ToolNotAllowed,
                    Some(&node.id),
                    "web.search provider is not ready; provide a URL, use local docs, or enable a general provider",
                ));
                return;
            }
            if tool.permission_level != PermissionLevel::Read {
                errors.push(validation_error(
                    GraphErrorCode::ToolNotAllowed,
                    Some(&node.id),
                    "web evidence capability must be read-only for web research nodes",
                ));
            } else {
                resolved_tools.push(ResolvedToolHandle {
                    node_id: node.id.clone(),
                    tool_name: tool.name.clone(),
                    permission_level: tool.permission_level.clone(),
                });
            }
        }
        GraphNodeKind::ToolDraft | GraphNodeKind::SkillDraft => {
            if node.input.get("name").and_then(Value::as_str).is_none() {
                errors.push(validation_error(
                    GraphErrorCode::InvalidGraphNode,
                    Some(&node.id),
                    "draft node requires a name",
                ));
            }
        }
        GraphNodeKind::ArtifactVerify => {
            if node
                .input
                .get("verification_rules")
                .and_then(Value::as_array)
                .map_or(true, Vec::is_empty)
            {
                errors.push(validation_error(
                    GraphErrorCode::InvalidGraphNode,
                    Some(&node.id),
                    "artifact_verify requires verification_rules",
                ));
            }
        }
        GraphNodeKind::DecisionGate => {
            let Some(decisions) = node
                .input
                .get("allowed_decisions")
                .and_then(Value::as_array)
            else {
                errors.push(validation_error(
                    GraphErrorCode::InvalidGraphNode,
                    Some(&node.id),
                    "decision_gate requires allowed_decisions",
                ));
                return;
            };
            for decision in decisions {
                let Some(decision) = decision.as_str() else {
                    errors.push(validation_error(
                        GraphErrorCode::InvalidGraphNode,
                        Some(&node.id),
                        "decision_gate decision must be a string",
                    ));
                    continue;
                };
                if !matches!(
                    decision,
                    "continue"
                        | "replan"
                        | "emit_tool_draft"
                        | "emit_skill_draft"
                        | "emit_blocker"
                        | "finalize_ready"
                ) {
                    errors.push(validation_error(
                        GraphErrorCode::InvalidGraphNode,
                        Some(&node.id),
                        "decision_gate contains unsupported decision",
                    ));
                }
            }
        }
        GraphNodeKind::Blocker => {
            if node.input.get("error_code").is_none()
                || node.input.get("reason").and_then(Value::as_str).is_none()
            {
                errors.push(validation_error(
                    GraphErrorCode::InvalidGraphNode,
                    Some(&node.id),
                    "blocker requires error_code and reason",
                ));
            }
        }
        GraphNodeKind::ContextCollect | GraphNodeKind::Replan | GraphNodeKind::Finalize => {}
    }
}

fn find_read_only_web_evidence_tool<'a>(
    tools: &'a BTreeMap<&str, &'a EngineActionDefinition>,
) -> Option<&'a EngineActionDefinition> {
    tools
        .values()
        .copied()
        .filter(|tool| {
            tool.permission_level == PermissionLevel::Read
                && tool.capability_tags.iter().any(|tag| {
                    matches!(
                        tag.as_str(),
                        capability_tag::WEB_SEARCH
                            | capability_tag::WEB_FETCH
                            | capability_tag::WEB_FETCH_BROWSER
                    )
                })
        })
        .max_by_key(|tool| web_evidence_tool_rank(tool))
}

fn web_evidence_tool_rank(tool: &EngineActionDefinition) -> u8 {
    let capability_rank = if tool
        .capability_tags
        .iter()
        .any(|tag| tag == capability_tag::WEB_SEARCH)
    {
        20
    } else if tool
        .capability_tags
        .iter()
        .any(|tag| tag == capability_tag::WEB_FETCH_BROWSER)
    {
        10
    } else {
        5
    };
    let schema_rank = if schema_has_property(&tool.input_schema, "task")
        && schema_has_property(&tool.input_schema, "max_sources")
    {
        2
    } else if schema_has_property(&tool.input_schema, "task") {
        1
    } else {
        0
    };
    capability_rank + schema_rank
}

fn schema_has_property(schema: &Value, property: &str) -> bool {
    schema
        .get("properties")
        .and_then(Value::as_object)
        .is_some_and(|properties| properties.contains_key(property))
}

fn broad_web_search_unavailable(tool: &EngineActionDefinition) -> bool {
    tool.capability_tags
        .iter()
        .any(|tag| tag == capability_tag::WEB_SEARCH_UNAVAILABLE)
}

fn validate_tool_ref(
    node: &GraphNode,
    tools: &BTreeMap<&str, &EngineActionDefinition>,
    capability_map: &CapabilityMap,
    dynamic_policy: &DynamicToolPolicyInput,
    resolved_tools: &mut Vec<ResolvedToolHandle>,
    errors: &mut Vec<GraphValidationError>,
) {
    let Some(tool_name) = node.input.get("tool").and_then(Value::as_str) else {
        errors.push(validation_error(
            GraphErrorCode::InvalidGraphNode,
            Some(&node.id),
            "tool_call requires tool",
        ));
        return;
    };
    let Some(tool) = tools.get(tool_name) else {
        errors.push(validation_error(
            GraphErrorCode::ToolNotFound,
            Some(&node.id),
            format!("tool is not registered: {tool_name}"),
        ));
        return;
    };
    if is_dynamic_tool_management_tool(tool)
        && (!dynamic_policy.enable_dynamic_tool_creation
            || !capability_map.dynamic_tool_policy.eligible_for_current_task)
    {
        errors.push(validation_error(
            GraphErrorCode::ToolNotAllowed,
            Some(&node.id),
            "dynamic factory tool is not eligible for this graph",
        ));
        return;
    }
    resolved_tools.push(ResolvedToolHandle {
        node_id: node.id.clone(),
        tool_name: tool.name.clone(),
        permission_level: tool.permission_level.clone(),
    });
}

fn validation_error(
    code: GraphErrorCode,
    node_id: Option<&str>,
    message: impl Into<String>,
) -> GraphValidationError {
    GraphValidationError {
        code,
        node_id: node_id.map(ToOwned::to_owned),
        message: message.into(),
    }
}

fn explicit_artifact_request(text: &str) -> bool {
    let text = normalize(text);
    contains_any(
        &text,
        &[
            "视频",
            "video",
            "ppt",
            "powerpoint",
            "slides",
            "pdf",
            "docx",
            "word",
            "表格",
            "xlsx",
            "excel",
            "spreadsheet",
            "图片",
            "图像",
            "image",
            "海报",
            "外部服务产物",
            "external artifact",
        ],
    )
}

fn done_when_needs_artifact_evidence(done_when: &str) -> bool {
    let text = normalize(done_when);
    contains_any(
        &text,
        &[
            "artifact",
            "artifact_path",
            "file exists",
            "verification",
            "产物",
        ],
    )
}

fn heterogeneous_multistep(text: &str) -> bool {
    let text = normalize(text);
    let research = contains_any(&text, &["搜索", "联网", "查找", "research", "search"]);
    let produce = contains_any(
        &text,
        &[
            "生成", "导出", "制作", "create", "generate", "export", "make",
        ],
    );
    let artifact = explicit_artifact_request(&text);
    research && produce && artifact
}

fn contains_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

fn normalize(input: &str) -> String {
    input
        .replace("\r\n", "\n")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn stable_graph_id(input: &str) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    input.hash(&mut hasher);
    format!("graph-{:016x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{build_capability_map, compile_task, CapabilityMapInput, DynamicToolPolicyInput};

    fn tool(name: &str, level: PermissionLevel) -> EngineActionDefinition {
        EngineActionDefinition {
            name: name.to_owned(),
            description: String::new(),
            input_schema: json!({"type": "object"}),
            permission_level: level,
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
        }
    }

    fn tagged_tool(name: &str, level: PermissionLevel, tags: &[&str]) -> EngineActionDefinition {
        tool(name, level).with_capability_tags(tags.iter().copied())
    }

    fn dynamic_tool(name: &str, level: PermissionLevel) -> EngineActionDefinition {
        tagged_tool(name, level, &["plugin.call", "tool.dynamic.manage"])
    }

    fn capability_map_for<'a>(
        tools: &'a [EngineActionDefinition],
        policy: &'a DynamicToolPolicyInput,
        task: &'a TaskCompilation,
    ) -> CapabilityMap {
        build_capability_map(CapabilityMapInput {
            tools,
            dynamic_policy: policy,
            project_root: None,
            task,
        })
    }

    #[test]
    fn execution_graph_schema_state_transitions_are_explicit() {
        assert!(can_transition(
            ExecutionGraphStatus::Draft,
            ExecutionGraphStatus::Validated
        ));
        assert!(can_transition(
            ExecutionGraphStatus::Running,
            ExecutionGraphStatus::Replanning
        ));
        assert!(!can_transition(
            ExecutionGraphStatus::Completed,
            ExecutionGraphStatus::Running
        ));
    }

    #[test]
    fn trigger_policy_enters_for_video_but_not_code_edit_or_complexity_only() {
        let policy = DynamicToolPolicyInput::default();
        let tools = vec![tool("read_file", PermissionLevel::Read)];

        let video = compile_task("我需要一个科比扣篮的视频，尽可能真实");
        let video_map = capability_map_for(&tools, &policy, &video);
        let decision = trigger_execution_graph(ExecutionGraphTriggerInput {
            user_request: "I need a video",
            task: &video,
            capability_map: &video_map,
            needs_web_research: false,
            needs_draft_or_replan: true,
        });
        assert!(decision.should_enter);

        let edit = compile_task("fix parser bug across many files and search broadly");
        let edit_map = capability_map_for(&tools, &policy, &edit);
        let decision = trigger_execution_graph(ExecutionGraphTriggerInput {
            user_request: "fix parser bug across many files and search broadly",
            task: &edit,
            capability_map: &edit_map,
            needs_web_research: false,
            needs_draft_or_replan: false,
        });
        assert!(!decision.should_enter);
    }

    #[test]
    fn trigger_policy_enters_for_explicit_web_research_request() {
        let request = "search the latest official commercial terms";
        let task = compile_task(request);
        let policy = DynamicToolPolicyInput::default();
        let tools = vec![tagged_tool(
            "web_research",
            PermissionLevel::Read,
            &["web.search"],
        )];
        let map = capability_map_for(&tools, &policy, &task);

        let decision = trigger_execution_graph(ExecutionGraphTriggerInput {
            user_request: request,
            task: &task,
            capability_map: &map,
            needs_web_research: true,
            needs_draft_or_replan: false,
        });

        assert!(decision.should_enter);
        assert!(decision
            .reasons
            .iter()
            .any(|reason| reason == "web_research_requested"));
    }

    #[test]
    fn graph_policy_validator_resolves_web_research_and_rejects_missing_tool() {
        let task = compile_task("I need a video");
        let policy = DynamicToolPolicyInput::default();
        let tools = vec![tagged_tool(
            "web_research",
            PermissionLevel::Read,
            &["web.search"],
        )];
        let map = capability_map_for(&tools, &policy, &task);
        let graph = build_execution_graph(ExecutionGraphPlanInput {
            user_request: "I need a video",
            task: &task,
            capability_map: &map,
            needs_web_research: true,
            needs_tool_draft: true,
            needs_skill_draft: false,
            runtime_config: &ExecutionGraphRuntimeConfig::default(),
        });

        let valid = validate_execution_graph(GraphValidationInput {
            graph: &graph,
            tools: &tools,
            capability_map: &map,
            dynamic_policy: &policy,
        });
        assert!(valid.valid);
        assert!(valid
            .resolved_tools
            .iter()
            .any(|tool| tool.tool_name == "web_research"));

        let invalid = validate_execution_graph(GraphValidationInput {
            graph: &graph,
            tools: &[],
            capability_map: &map,
            dynamic_policy: &policy,
        });
        assert!(!invalid.valid);
        assert!(invalid
            .errors
            .iter()
            .any(|error| error.code == GraphErrorCode::ToolNotFound));
    }

    #[test]
    fn graph_policy_validator_rejects_unavailable_broad_web_search() {
        let request = "I need a realistic basketball dunk video";
        let task = compile_task(request);
        let policy = DynamicToolPolicyInput::default();
        let tools = vec![tagged_tool(
            "web_research",
            PermissionLevel::Read,
            &["web.search", "web.search.unavailable"],
        )];
        let map = capability_map_for(&tools, &policy, &task);
        let graph = build_execution_graph(ExecutionGraphPlanInput {
            user_request: request,
            task: &task,
            capability_map: &map,
            needs_web_research: true,
            needs_tool_draft: true,
            needs_skill_draft: false,
            runtime_config: &ExecutionGraphRuntimeConfig::default(),
        });

        let validation = validate_execution_graph(GraphValidationInput {
            graph: &graph,
            tools: &tools,
            capability_map: &map,
            dynamic_policy: &policy,
        });

        assert!(!validation.valid);
        assert!(validation.errors.iter().any(|error| {
            error.code == GraphErrorCode::ToolNotAllowed
                && error.message.contains("web.search provider is not ready")
        }));
        assert!(validation.resolved_tools.is_empty());
    }

    #[test]
    fn graph_policy_validator_allows_unavailable_broad_search_for_read_only_web_evidence() {
        let request = "看下某厂商 coding service 的官方计费方式";
        let task = compile_task(request);
        let policy = DynamicToolPolicyInput::default();
        let tools = vec![tagged_tool(
            "web_research",
            PermissionLevel::Read,
            &["web.search", "web.search.unavailable"],
        )];
        let map = capability_map_for(&tools, &policy, &task);
        let graph = build_execution_graph(ExecutionGraphPlanInput {
            user_request: request,
            task: &task,
            capability_map: &map,
            needs_web_research: true,
            needs_tool_draft: false,
            needs_skill_draft: false,
            runtime_config: &ExecutionGraphRuntimeConfig::default(),
        });

        let validation = validate_execution_graph(GraphValidationInput {
            graph: &graph,
            tools: &tools,
            capability_map: &map,
            dynamic_policy: &policy,
        });

        assert!(validation.valid, "{validation:?}");
        assert!(validation
            .resolved_tools
            .iter()
            .any(|tool| tool.tool_name == "web_research"));
    }

    #[test]
    fn graph_policy_resolves_registered_tools_before_runner() {
        graph_policy_validator_resolves_web_research_and_rejects_missing_tool();
    }

    #[test]
    fn graph_policy_validator_resolves_tagged_compat_web_search() {
        let request = "I need a realistic basketball dunk video";
        let task = compile_task(request);
        let policy = DynamicToolPolicyInput::default();
        let tools = vec![tagged_tool(
            "web_search",
            PermissionLevel::Read,
            &["web.search"],
        )];
        let map = capability_map_for(&tools, &policy, &task);
        let graph = build_execution_graph(ExecutionGraphPlanInput {
            user_request: request,
            task: &task,
            capability_map: &map,
            needs_web_research: true,
            needs_tool_draft: true,
            needs_skill_draft: false,
            runtime_config: &ExecutionGraphRuntimeConfig::default(),
        });

        let valid = validate_execution_graph(GraphValidationInput {
            graph: &graph,
            tools: &tools,
            capability_map: &map,
            dynamic_policy: &policy,
        });

        assert!(valid.valid);
        assert!(valid
            .resolved_tools
            .iter()
            .any(|tool| tool.tool_name == "web_search"));
    }

    #[test]
    fn graph_policy_validator_resolves_fetch_when_broad_search_is_absent() {
        let request = "search the latest public documentation";
        let task = compile_task(request);
        let policy = DynamicToolPolicyInput::default();
        let tools = vec![tagged_tool(
            "web_open_page",
            PermissionLevel::Read,
            &["web.fetch"],
        )];
        let map = capability_map_for(&tools, &policy, &task);
        let graph = build_execution_graph(ExecutionGraphPlanInput {
            user_request: request,
            task: &task,
            capability_map: &map,
            needs_web_research: true,
            needs_tool_draft: false,
            needs_skill_draft: false,
            runtime_config: &ExecutionGraphRuntimeConfig::default(),
        });

        let valid = validate_execution_graph(GraphValidationInput {
            graph: &graph,
            tools: &tools,
            capability_map: &map,
            dynamic_policy: &policy,
        });

        assert!(valid.valid, "{valid:?}");
        assert!(valid
            .resolved_tools
            .iter()
            .any(|tool| tool.tool_name == "web_open_page"));
    }

    #[test]
    fn graph_policy_validator_rejects_dynamic_factory_when_disabled() {
        let task = compile_task("create a tool for a not integrated external api");
        let policy = DynamicToolPolicyInput::default();
        let tools = vec![dynamic_tool(
            "tool_factory_install",
            PermissionLevel::Execute,
        )];
        let map = capability_map_for(&tools, &policy, &task);
        let mut graph = build_execution_graph(ExecutionGraphPlanInput {
            user_request: "create a tool for a not integrated external api",
            task: &task,
            capability_map: &map,
            needs_web_research: false,
            needs_tool_draft: true,
            needs_skill_draft: false,
            runtime_config: &ExecutionGraphRuntimeConfig::default(),
        });
        graph.nodes.push(GraphNode {
            id: "install".to_owned(),
            kind: GraphNodeKind::EngineCall,
            input: json!({"tool": "tool_factory_install"}),
        });

        let result = validate_execution_graph(GraphValidationInput {
            graph: &graph,
            tools: &tools,
            capability_map: &map,
            dynamic_policy: &policy,
        });

        assert!(!result.valid);
        assert!(result
            .errors
            .iter()
            .any(|error| error.code == GraphErrorCode::ToolNotAllowed));
    }

    #[test]
    fn graph_policy_validator_rejects_invalid_decision_gate_and_budget() {
        let task = compile_task("I need a video");
        let policy = DynamicToolPolicyInput::default();
        let tools = vec![tool("web_search", PermissionLevel::Read)];
        let map = capability_map_for(&tools, &policy, &task);
        let graph = ExecutionGraph {
            schema_version: 1,
            graph_id: "g".to_owned(),
            artifact_contract: infer_artifact_contract("I need a video", &task),
            nodes: vec![GraphNode {
                id: "gate".to_owned(),
                kind: GraphNodeKind::DecisionGate,
                input: json!({"allowed_decisions": ["invent_plan"]}),
            }],
            edges: Vec::new(),
            budgets: GraphBudgets {
                replans: 2,
                ..GraphBudgets::default()
            },
        };

        let result = validate_execution_graph(GraphValidationInput {
            graph: &graph,
            tools: &tools,
            capability_map: &map,
            dynamic_policy: &policy,
        });

        assert!(!result.valid);
        assert!(result
            .errors
            .iter()
            .any(|error| error.code == GraphErrorCode::InvalidGraphNode));
        assert!(result
            .errors
            .iter()
            .any(|error| error.code == GraphErrorCode::ReplanLimitExceeded));
    }

    #[test]
    fn graph_runner_default_video_graph_contains_cold_path_nodes() {
        let task = compile_task("I need a video");
        let policy = DynamicToolPolicyInput::default();
        let tools = vec![tool("web_search", PermissionLevel::Read)];
        let map = capability_map_for(&tools, &policy, &task);
        let graph = build_execution_graph(ExecutionGraphPlanInput {
            user_request: "I need a video",
            task: &task,
            capability_map: &map,
            needs_web_research: true,
            needs_tool_draft: true,
            needs_skill_draft: false,
            runtime_config: &ExecutionGraphRuntimeConfig::default(),
        });
        let kinds = graph.nodes.iter().map(|node| node.kind).collect::<Vec<_>>();

        assert!(kinds.contains(&GraphNodeKind::WebResearch));
        assert!(kinds.contains(&GraphNodeKind::CapabilityCheck));
        assert!(kinds.contains(&GraphNodeKind::ToolDraft));
        assert!(kinds.contains(&GraphNodeKind::Blocker));
    }

    #[test]
    fn graph_runner_video_missing_tool_uses_draft_and_blocker_path() {
        graph_runner_default_video_graph_contains_cold_path_nodes();
    }

    #[test]
    fn final_guard_uses_evidence_pool_not_text_claims() {
        let task = compile_task("I need a video");
        let policy = DynamicToolPolicyInput::default();
        let tools = Vec::new();
        let map = capability_map_for(&tools, &policy, &task);
        let graph = build_execution_graph(ExecutionGraphPlanInput {
            user_request: "I need a video",
            task: &task,
            capability_map: &map,
            needs_web_research: false,
            needs_tool_draft: true,
            needs_skill_draft: false,
            runtime_config: &ExecutionGraphRuntimeConfig::default(),
        });
        let mut state = ExecutionGraphState::new(&graph, "run-1");

        assert_eq!(
            final_guard_decision(&state).outcome,
            FinalGuardOutcome::FinalIncomplete
        );

        state.add_draft(DraftRecord::Tool(tool_draft_spec(
            &graph.artifact_contract,
            "tool_draft",
        )));
        state.add_evidence(evidence_record(
            "e-draft",
            EvidenceKind::DraftEvidence,
            "tool_draft",
            json!({}),
            EvidenceValidity::Valid,
        ));
        assert_eq!(
            final_guard_decision(&state).outcome,
            FinalGuardOutcome::FinalDraft
        );

        state.add_blocker(BlockerRecord {
            code: GraphErrorCode::CapabilityMissing,
            message: "missing video tool".to_owned(),
            source_node: "blocker".to_owned(),
        });
        state.add_evidence(evidence_record(
            "e-blocker",
            EvidenceKind::BlockerEvidence,
            "blocker",
            json!({}),
            EvidenceValidity::Valid,
        ));
        assert_eq!(
            final_guard_decision(&state).outcome,
            FinalGuardOutcome::FinalBlocker
        );
    }

    #[test]
    fn final_guard_requires_structured_evidence() {
        final_guard_uses_evidence_pool_not_text_claims();
    }
}
