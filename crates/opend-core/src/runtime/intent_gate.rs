use crate::runtime::events::{agent_status_payload, trim_activity_detail, AgentStatusPayloadInput};
#[cfg(test)]
use crate::PrimaryGoal;
use crate::{
    AllowedFinalMode, ClarificationDecisionKind, CompletionDecision, ConfigurationInteraction,
    DecisionItemAuthority, DecisionItemImportance, DecisionItemResolution,
    IntentCompilationOutcome, NextActionKind, PlanVisibility, PlanningComplexity, PlanningRisk,
    RequiredEvidenceKind, RiskTag, RuntimeDecision, TaskCompilation, TaskTargetKind, WorkKind,
};
use opend_protocol::{
    AgentStatusPhase, AgentStatusSource, EventPayload, RunActivityKind, RunActivityPayload,
    RunActivityStatus, RunActivityVisibility, RunDecisionConfigurationItemTrace, RunDecisionTrace,
    RunDiagnostics, RunId, SessionId,
};

pub(crate) fn runtime_intent_contract_status_payload(
    run_id: &RunId,
    session_id: &SessionId,
    task: &TaskCompilation,
    runtime_decision: &RuntimeDecision,
) -> EventPayload {
    let details = format!(
        "next_action={:?}; completion_gate={:?}; reasons={}",
        task.next_action.kind,
        runtime_decision.completion,
        runtime_decision.reasons.join("; ")
    );
    EventPayload::AgentStatus(agent_status_payload(AgentStatusPayloadInput {
        phase: AgentStatusPhase::Preparing,
        summary: format!(
            "Classified task as {:?} / {:?}",
            task.primary_goal, task.target.kind
        ),
        recoverable: true,
        source: AgentStatusSource::Runtime,
        stage: Some("runtime_intent_contract".to_owned()),
        run_id: Some(run_id),
        session_id: Some(session_id),
        elapsed_ms: None,
        details: Some(trim_activity_detail(&details)),
    }))
}

pub(crate) fn runtime_decision_activity_payload(
    run_id: &RunId,
    task: &TaskCompilation,
    runtime_decision: &RuntimeDecision,
    intent_outcome: &IntentCompilationOutcome,
) -> RunActivityPayload {
    let trace = run_decision_trace(task, runtime_decision, intent_outcome);
    RunActivityPayload {
        activity_id: format!("decision:{}", run_id.as_str()),
        kind: RunActivityKind::Thinking,
        status: RunActivityStatus::Succeeded,
        title: "Decision profile ready".to_owned(),
        detail: Some(format!("{} -> {}", trace.work_kind, trace.next_action)),
        target: Some(trace.target_kind.clone()),
        visibility: RunActivityVisibility::Summary,
        evidence_event_ids: Vec::new(),
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: Some(RunDiagnostics {
            stage: Some("runtime_intent_contract".to_owned()),
            status: Some("succeeded".to_owned()),
            decision_trace: Some(Box::new(trace)),
            reasons: runtime_decision.reasons.clone(),
            ..RunDiagnostics::default()
        }),
    }
}

fn run_decision_trace(
    task: &TaskCompilation,
    runtime_decision: &RuntimeDecision,
    intent_outcome: &IntentCompilationOutcome,
) -> RunDecisionTrace {
    let profile = &runtime_decision.intent_profile;
    let contract = &runtime_decision.intent_contract;
    let requirement = &runtime_decision.requirement_analysis;
    let clarification = requirement.clarification_decision.as_ref();
    let planning = requirement.planning_decision.as_ref();
    let configuration = requirement.configuration_decision.as_ref();
    let requirement_input_packet = intent_outcome.requirement_input_packet.as_ref();
    RunDecisionTrace {
        work_kind: work_kind_name(profile.work_kind).to_owned(),
        primary_goal: format!("{:?}", task.primary_goal).to_ascii_lowercase(),
        target_kind: target_kind_name(profile.target_kind).to_owned(),
        artifact_kind: profile
            .artifact_kind
            .map(target_kind_name)
            .map(ToOwned::to_owned),
        action_required: requirement.action_required,
        depends_on_prior_context: requirement.depends_on_prior_context,
        external_research_required: requirement.external_research_required,
        capability_gap: requirement.capability_gap,
        skill_draft_required: requirement.skill_draft_required,
        tool_draft_required: requirement.tool_draft_required,
        next_action: format!("{:?}", task.next_action.kind).to_ascii_lowercase(),
        required_capability_tags: profile.required_capability_tags.clone(),
        forbidden_capability_tags: profile.forbidden_capability_tags.clone(),
        risk: profile
            .risk
            .iter()
            .map(|risk| risk_tag_name(*risk).to_owned())
            .collect(),
        missing_information: profile.missing_information.clone(),
        clarification_required: requirement.needs_clarification.unwrap_or_else(|| {
            clarification
                .map(|decision| decision.required)
                .unwrap_or_else(|| {
                    task.next_action.kind == NextActionKind::AskClarification
                        || !task.missing_context.is_empty()
                })
        }),
        clarification_kind: clarification
            .map(|decision| clarification_kind_name(decision.kind).to_owned()),
        clarification_reason: requirement
            .clarification_reason
            .clone()
            .or_else(|| clarification.and_then(|decision| decision.reason.clone())),
        planning_required: requirement
            .needs_plan
            .unwrap_or(runtime_decision.plan_visibility != PlanVisibility::None),
        planning_visibility: Some(
            runtime_plan_visibility_name(runtime_decision.plan_visibility).to_owned(),
        ),
        complexity: planning
            .map(|decision| planning_complexity_name(decision.complexity).to_owned()),
        risk_level: planning.map(|decision| planning_risk_name(decision.risk).to_owned()),
        discovery_first: requirement.discovery_first,
        assumptions: requirement.assumptions.clone(),
        discovery_targets: requirement.discovery_targets.clone(),
        configuration_required_before_execution: configuration
            .map(|decision| decision.required_before_execution)
            .unwrap_or(false),
        configuration_interaction: configuration
            .map(|decision| configuration_interaction_name(decision.interaction).to_owned()),
        configuration_item_count: configuration
            .map(|decision| decision.items.len() as u64)
            .unwrap_or(0),
        configuration_items: configuration
            .map(|decision| {
                decision
                    .items
                    .iter()
                    .map(configuration_item_trace)
                    .collect()
            })
            .unwrap_or_default(),
        requirement_input_packet_schema_version: requirement_input_packet
            .map(|packet| packet.schema_version),
        requirement_input_packet_size: requirement_input_packet
            .map(|packet| packet.packet_size as u64),
        truncated_fields: requirement_input_packet
            .map(|packet| packet.truncated_fields.clone())
            .unwrap_or_default(),
        data_trust_summary: requirement_input_packet
            .map(|packet| packet.data_trust_summary.clone())
            .unwrap_or_default(),
        confidence: profile.confidence,
        evidence: profile.evidence.clone(),
        exposed_tool_count: runtime_decision.tool_exposure.tools.len() as u64,
        hidden_tool_count: runtime_decision.tool_exposure.hidden_tools.len() as u64,
        hidden_tool_reasons: runtime_decision
            .tool_exposure
            .hidden_tools
            .iter()
            .map(|tool| format!("{}:{:?}", tool.name, tool.reason).to_ascii_lowercase())
            .collect(),
        model_used: intent_outcome.used_model,
        model_fallback_reason: intent_outcome.fallback_reason.clone(),
        execution_graph_triggered: runtime_decision.execution_graph.should_enter,
        execution_graph_reasons: runtime_decision.execution_graph.reasons.clone(),
        code_step_triggered: runtime_decision.code_step.should_enter,
        code_step_reasons: runtime_decision.code_step.reasons.clone(),
        completion_gate: completion_decision_name(runtime_decision.completion).to_owned(),
        allowed_final_modes: contract
            .allowed_final_modes
            .iter()
            .map(|mode| allowed_final_mode_name(*mode).to_owned())
            .collect(),
        required_evidence_kinds: contract
            .required_evidence_kinds
            .iter()
            .map(|kind| required_evidence_kind_name(*kind).to_owned())
            .collect(),
        reasons: runtime_decision.reasons.clone(),
    }
}

fn clarification_kind_name(kind: ClarificationDecisionKind) -> &'static str {
    match kind {
        ClarificationDecisionKind::None => "none",
        ClarificationDecisionKind::HardMissing => "hard_missing",
        ClarificationDecisionKind::Contradiction => "contradiction",
        ClarificationDecisionKind::HighRisk => "high_risk",
    }
}

fn runtime_plan_visibility_name(visibility: PlanVisibility) -> &'static str {
    match visibility {
        PlanVisibility::None => "none",
        PlanVisibility::InternalGraph => "internal",
        PlanVisibility::UserVisiblePlan => "user_visible",
    }
}

fn planning_complexity_name(complexity: PlanningComplexity) -> &'static str {
    match complexity {
        PlanningComplexity::Trivial => "trivial",
        PlanningComplexity::Low => "low",
        PlanningComplexity::Medium => "medium",
        PlanningComplexity::High => "high",
    }
}

fn planning_risk_name(risk: PlanningRisk) -> &'static str {
    match risk {
        PlanningRisk::Low => "low",
        PlanningRisk::Medium => "medium",
        PlanningRisk::High => "high",
    }
}

fn configuration_item_trace(
    item: &crate::RequirementDecisionItem,
) -> RunDecisionConfigurationItemTrace {
    RunDecisionConfigurationItemTrace {
        key: item.key.clone(),
        label: item.label.clone(),
        importance: decision_item_importance_name(item.importance).to_owned(),
        resolution: decision_item_resolution_name(item.resolution).to_owned(),
        required_before_execution: item.required_before_execution,
        default_value: item.default_value.clone(),
        default_strategy: item.default_strategy.clone(),
        requires_fresh_info: item.requires_fresh_info,
        authority_requirement: decision_item_authority_name(item.authority_requirement).to_owned(),
    }
}

fn configuration_interaction_name(interaction: ConfigurationInteraction) -> &'static str {
    match interaction {
        ConfigurationInteraction::None => "none",
        ConfigurationInteraction::InlineOptional => "inline_optional",
        ConfigurationInteraction::Blocking => "blocking",
    }
}

fn decision_item_importance_name(importance: DecisionItemImportance) -> &'static str {
    match importance {
        DecisionItemImportance::HardMissing => "hard_missing",
        DecisionItemImportance::OptionalPreference => "optional_preference",
        DecisionItemImportance::CompatibilityDecision => "compatibility_decision",
        DecisionItemImportance::SafetyDecision => "safety_decision",
        DecisionItemImportance::EnvironmentDecision => "environment_decision",
    }
}

fn decision_item_resolution_name(resolution: DecisionItemResolution) -> &'static str {
    match resolution {
        DecisionItemResolution::FixedOptions => "fixed_options",
        DecisionItemResolution::InferDefault => "infer_default",
        DecisionItemResolution::InspectWorkspace => "inspect_workspace",
        DecisionItemResolution::OfficialLookup => "official_lookup",
        DecisionItemResolution::AskUser => "ask_user",
        DecisionItemResolution::ModelReasoning => "model_reasoning",
    }
}

fn decision_item_authority_name(authority: DecisionItemAuthority) -> &'static str {
    match authority {
        DecisionItemAuthority::None => "none",
        DecisionItemAuthority::Official => "official",
        DecisionItemAuthority::Workspace => "workspace",
    }
}

fn work_kind_name(kind: WorkKind) -> &'static str {
    match kind {
        WorkKind::Answer => "answer",
        WorkKind::Inspect => "inspect",
        WorkKind::Diagnose => "diagnose",
        WorkKind::ModifyWorkspace => "modify_workspace",
        WorkKind::GenerateArtifact => "generate_artifact",
        WorkKind::ResearchExternal => "research_external",
        WorkKind::ExtendCapability => "extend_capability",
    }
}

fn target_kind_name(kind: TaskTargetKind) -> &'static str {
    match kind {
        TaskTargetKind::Code => "code",
        TaskTargetKind::File => "file",
        TaskTargetKind::Document => "document",
        TaskTargetKind::Image => "image",
        TaskTargetKind::ExternalCapability => "external_capability",
        TaskTargetKind::Concept => "concept",
        TaskTargetKind::Project => "project",
        TaskTargetKind::Unknown => "unknown",
    }
}

fn risk_tag_name(kind: RiskTag) -> &'static str {
    match kind {
        RiskTag::Read => "read",
        RiskTag::Write => "write",
        RiskTag::Execute => "execute",
        RiskTag::Network => "network",
        RiskTag::Plugin => "plugin",
        RiskTag::Secret => "secret",
        RiskTag::PublicSurface => "public_surface",
    }
}

fn completion_decision_name(decision: CompletionDecision) -> &'static str {
    match decision {
        CompletionDecision::Complete => "complete",
        CompletionDecision::ExplicitBlocker => "explicit_blocker",
        CompletionDecision::NeedsToolEvidence => "needs_tool_evidence",
    }
}

fn allowed_final_mode_name(mode: AllowedFinalMode) -> &'static str {
    match mode {
        AllowedFinalMode::DirectAnswerWithoutTool => "direct_answer_without_tool",
        AllowedFinalMode::ToolBackedCompletion => "tool_backed_completion",
        AllowedFinalMode::ExplicitBlocker => "explicit_blocker",
    }
}

fn required_evidence_kind_name(kind: RequiredEvidenceKind) -> &'static str {
    match kind {
        RequiredEvidenceKind::ProjectRead => "project_read",
        RequiredEvidenceKind::ProjectMutation => "project_mutation",
        RequiredEvidenceKind::CommandResult => "command_result",
        RequiredEvidenceKind::WebEvidence => "web_evidence",
        RequiredEvidenceKind::DataRefinement => "data_refinement",
        RequiredEvidenceKind::DocumentArtifact => "document_artifact",
        RequiredEvidenceKind::ImageArtifact => "image_artifact",
        RequiredEvidenceKind::WorkerOutput => "worker_output",
        RequiredEvidenceKind::VerificationResult => "verification_result",
        RequiredEvidenceKind::ExplicitBlocker => "explicit_blocker",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compile_task, CompletionDecision, DecisionEngine, DecisionInput};
    use opend_decision_engine::{CompletionEvidence, DynamicToolPolicyInput};

    #[test]
    fn runtime_intent_contract_status_keeps_stage_and_reason_details() {
        let mut task = compile_task("opaque user request");
        task.primary_goal = PrimaryGoal::Modify;
        task.target.kind = TaskTargetKind::Code;
        task.next_action.kind = NextActionKind::ModifyWorkspace;
        let runtime_decision = DecisionEngine::new().decide_runtime(DecisionInput {
            user_request: "implement a small code change",
            task: &task,
            tools: &[],
            engine_descriptors: &[],
            registered_tools: &[],
            dynamic_policy: &DynamicToolPolicyInput::default(),
            project_root: None,
            requirement_analysis: None,
            requirement_analysis_failed: false,
            intent: None,
            evidence: &CompletionEvidence::default(),
        });

        let payload = runtime_intent_contract_status_payload(
            &RunId::from("run-1"),
            &SessionId::from("session-1"),
            &task,
            &runtime_decision,
        );

        let EventPayload::AgentStatus(payload) = payload else {
            panic!("expected agent status payload");
        };
        assert_eq!(payload.stage.as_deref(), Some("runtime_intent_contract"));
        assert_eq!(payload.phase, AgentStatusPhase::Preparing);
        assert!(payload.details.as_deref().is_some_and(|details| {
            details.contains("completion_gate=NeedsToolEvidence")
                && details.contains("intent_contract:goal:Modify")
        }));
        assert_eq!(
            runtime_decision.completion,
            CompletionDecision::NeedsToolEvidence
        );
    }

    #[test]
    fn runtime_decision_activity_carries_structured_trace_without_prompt_content() {
        let mut task = compile_task("opaque user request");
        task.primary_goal = PrimaryGoal::Modify;
        task.target.kind = TaskTargetKind::Code;
        task.next_action.kind = NextActionKind::ModifyWorkspace;
        let runtime_decision = DecisionEngine::new().decide_runtime(DecisionInput {
            user_request: "implement a small code change",
            task: &task,
            tools: &[],
            engine_descriptors: &[],
            registered_tools: &[],
            dynamic_policy: &DynamicToolPolicyInput::default(),
            project_root: None,
            requirement_analysis: None,
            requirement_analysis_failed: false,
            intent: None,
            evidence: &CompletionEvidence::default(),
        });
        let outcome = IntentCompilationOutcome {
            task: task.clone(),
            requirement_analysis: None,
            requirement_input_packet: None,
            intent: None,
            used_model: false,
            fallback_reason: None,
            requirement_analysis_failed: false,
        };

        let payload = runtime_decision_activity_payload(
            &RunId::from("run-1"),
            &task,
            &runtime_decision,
            &outcome,
        );

        let trace = payload
            .diagnostics
            .and_then(|diagnostics| diagnostics.decision_trace)
            .expect("decision trace");
        assert_eq!(trace.work_kind, "modify_workspace");
        assert_eq!(trace.primary_goal, "modify");
        assert_eq!(trace.completion_gate, "needs_tool_evidence");
        assert!(!trace
            .reasons
            .iter()
            .any(|reason| reason.contains("implement a small code change")));
    }
}
