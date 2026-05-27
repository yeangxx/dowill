//! Pure runtime decision contracts for OpenD.
//!
//! The decision engine evaluates intent, available capabilities, tool exposure,
//! workflow triggers, code-run triggers, and completion evidence. It does not
//! execute tools, call models, read files, write files, emit events, or bypass
//! permission checks.

mod capability_map;
mod code_step_runner;
mod completion_evidence;
mod evidence_policy;
mod execution_graph;
mod intent_policy;
mod intent_profile;
mod requirement_analysis;
mod requirement_input;
mod task_compilation;
mod tool_exposure;

pub use capability_map::*;
pub use code_step_runner::*;
pub use completion_evidence::*;
pub use evidence_policy::*;
pub use execution_graph::*;
pub use intent_policy::*;
pub use intent_profile::*;
pub use requirement_analysis::*;
pub use requirement_input::*;
pub use task_compilation::*;
pub use tool_exposure::*;

use opend_engine::{EngineDescriptor, RegisteredTool};
use opend_protocol::{capability_tag, EngineActionDefinition};
use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub struct DecisionInput<'a> {
    pub user_request: &'a str,
    pub task: &'a TaskCompilation,
    pub tools: &'a [EngineActionDefinition],
    pub engine_descriptors: &'a [EngineDescriptor],
    pub registered_tools: &'a [RegisteredTool],
    pub dynamic_policy: &'a DynamicToolPolicyInput,
    pub project_root: Option<&'a Path>,
    pub requirement_analysis: Option<&'a RequirementAnalysisReport>,
    pub requirement_analysis_failed: bool,
    pub intent: Option<&'a CompiledIntent>,
    pub evidence: &'a CompletionEvidence,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeDecision {
    pub task: TaskCompilation,
    pub requirement_analysis: RequirementAnalysisReport,
    pub requirement_analysis_failed: bool,
    pub intent_profile: IntentProfile,
    pub intent_contract: RuntimeIntentContract,
    pub capability_map: CapabilityMap,
    pub tool_exposure: ToolExposure,
    pub execution_graph: ExecutionGraphTriggerDecision,
    pub code_step: StepRunnerTriggerDecision,
    pub plan_visibility: PlanVisibility,
    pub completion: CompletionDecision,
    pub reasons: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanVisibility {
    None,
    InternalGraph,
    UserVisiblePlan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequiredEvidenceKind {
    ProjectRead,
    ProjectMutation,
    CommandResult,
    WebEvidence,
    DataRefinement,
    DocumentArtifact,
    ImageArtifact,
    WorkerOutput,
    VerificationResult,
    ExplicitBlocker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllowedFinalMode {
    DirectAnswerWithoutTool,
    ToolBackedCompletion,
    ExplicitBlocker,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeIntentContract {
    pub primary_goal: PrimaryGoal,
    pub artifact_kind: TaskTargetKind,
    pub required_capability_tags: Vec<String>,
    pub forbidden_capability_tags: Vec<String>,
    pub required_evidence_kinds: Vec<RequiredEvidenceKind>,
    pub requires_plan_gate: bool,
    pub requires_user_approval: bool,
    pub fresh_external_evidence_required: bool,
    pub capability_gap: bool,
    pub allowed_final_modes: Vec<AllowedFinalMode>,
    pub confidence: u8,
    pub reasons: Vec<String>,
}

pub fn compile_runtime_intent_contract(
    task: &TaskCompilation,
    intent: Option<&CompiledIntent>,
) -> RuntimeIntentContract {
    compile_runtime_intent_contract_with_analysis(task, intent, None)
}

fn analysis_requires_official_configuration_lookup(analysis: &RequirementAnalysisReport) -> bool {
    analysis
        .configuration_decision
        .as_ref()
        .is_some_and(|decision| {
            decision.items.iter().any(|item| {
                item.resolution == DecisionItemResolution::OfficialLookup
                    || item.requires_fresh_info
                    || item.authority_requirement == DecisionItemAuthority::Official
            })
        })
}

pub fn compile_runtime_intent_contract_with_analysis(
    task: &TaskCompilation,
    intent: Option<&CompiledIntent>,
    requirement_analysis: Option<&RequirementAnalysisReport>,
) -> RuntimeIntentContract {
    let no_modification = task
        .constraints
        .iter()
        .any(|constraint| constraint.kind == TaskConstraintKind::NoModification)
        || requirement_analysis.is_some_and(|analysis| analysis.no_modification_requested);
    let fresh_external_evidence_required = task_needs_web_research(task)
        || intent.is_some_and(|intent| intent.needs_web_research)
        || requirement_analysis.is_some_and(|analysis| {
            analysis.external_research_required
                || analysis_requires_official_configuration_lookup(analysis)
        });
    let requirement_capability_gap = requirement_analysis.is_some_and(|analysis| {
        analysis.capability_gap && analysis.work_kind == RequirementWorkKind::ExtendCapability
    });
    let planning_decision =
        requirement_analysis.and_then(|analysis| analysis.planning_decision.as_ref());
    let explicit_user_visible_plan = planning_decision.is_some_and(|decision| {
        decision.required && decision.visibility == PlanningVisibility::UserVisible
    });
    let has_explicit_planning_decision = planning_decision.is_some();
    let capability_gap = (task.primary_goal == PrimaryGoal::Extend
        && task.target.kind == TaskTargetKind::ExternalCapability)
        || intent.is_some_and(|intent| intent.capability_gap)
        || requirement_capability_gap;

    let mut required_capability_tags = Vec::<String>::new();
    let mut forbidden_capability_tags = Vec::<String>::new();
    let mut required_evidence_kinds = Vec::<RequiredEvidenceKind>::new();
    let mut allowed_final_modes = Vec::<AllowedFinalMode>::new();
    let mut reasons = vec![
        format!("goal:{:?}", task.primary_goal),
        format!("target:{:?}", task.target.kind),
    ];

    match task.primary_goal {
        PrimaryGoal::Modify => {
            push_tag(&mut required_capability_tags, capability_tag::PROJECT_READ);
            if fresh_external_evidence_required {
                push_tag(&mut required_capability_tags, capability_tag::WEB_SEARCH);
                push_tag(&mut required_capability_tags, capability_tag::WEB_FETCH);
                push_tag(
                    &mut required_capability_tags,
                    capability_tag::WEB_FETCH_BROWSER,
                );
                push_tag(&mut required_capability_tags, capability_tag::DATA_REFINE);
                required_evidence_kinds.push(RequiredEvidenceKind::WebEvidence);
                required_evidence_kinds.push(RequiredEvidenceKind::DataRefinement);
                reasons.push("requires_fresh_external_web".to_owned());
            }
            match task.target.kind {
                TaskTargetKind::Document => {
                    push_tag(
                        &mut required_capability_tags,
                        capability_tag::DOCUMENT_GENERATE,
                    );
                    required_evidence_kinds.push(RequiredEvidenceKind::DocumentArtifact);
                    reasons.push("requires_document_artifact".to_owned());
                }
                TaskTargetKind::Image => {
                    push_tag(
                        &mut required_capability_tags,
                        capability_tag::IMAGE_GENERATE,
                    );
                    required_evidence_kinds.push(RequiredEvidenceKind::ImageArtifact);
                    reasons.push("requires_image_artifact".to_owned());
                }
                _ => {
                    push_tag(&mut required_capability_tags, capability_tag::PROJECT_WRITE);
                    required_evidence_kinds.push(RequiredEvidenceKind::ProjectMutation);
                    if task.target.kind == TaskTargetKind::Code {
                        push_tag(
                            &mut required_capability_tags,
                            capability_tag::COMMAND_EXECUTE,
                        );
                        required_evidence_kinds.push(RequiredEvidenceKind::CommandResult);
                        reasons.push("requires_command_result".to_owned());
                    }
                    reasons.push("requires_project_mutation".to_owned());
                }
            }
            required_evidence_kinds.push(RequiredEvidenceKind::VerificationResult);
            allowed_final_modes.push(AllowedFinalMode::ToolBackedCompletion);
            allowed_final_modes.push(AllowedFinalMode::ExplicitBlocker);
        }
        PrimaryGoal::Understand => {
            if fresh_external_evidence_required {
                push_tag(&mut required_capability_tags, capability_tag::WEB_SEARCH);
                push_tag(&mut required_capability_tags, capability_tag::WEB_FETCH);
                push_tag(
                    &mut required_capability_tags,
                    capability_tag::WEB_FETCH_BROWSER,
                );
                push_tag(&mut required_capability_tags, capability_tag::DATA_REFINE);
                required_evidence_kinds.push(RequiredEvidenceKind::WebEvidence);
                required_evidence_kinds.push(RequiredEvidenceKind::DataRefinement);
                required_evidence_kinds.push(RequiredEvidenceKind::VerificationResult);
                reasons.push("requires_fresh_external_web".to_owned());
            } else if matches!(
                task.next_action.kind,
                NextActionKind::InspectWorkspace | NextActionKind::Diagnose
            ) {
                push_tag(&mut required_capability_tags, capability_tag::PROJECT_READ);
                required_evidence_kinds.push(RequiredEvidenceKind::ProjectRead);
                required_evidence_kinds.push(RequiredEvidenceKind::VerificationResult);
                reasons.push("requires_project_read".to_owned());
            }
            if required_evidence_kinds.is_empty() {
                allowed_final_modes.push(AllowedFinalMode::DirectAnswerWithoutTool);
            } else {
                allowed_final_modes.push(AllowedFinalMode::ToolBackedCompletion);
            }
            allowed_final_modes.push(AllowedFinalMode::ExplicitBlocker);
        }
        PrimaryGoal::Answer => {
            if fresh_external_evidence_required {
                push_tag(&mut required_capability_tags, capability_tag::WEB_SEARCH);
                push_tag(&mut required_capability_tags, capability_tag::WEB_FETCH);
                push_tag(
                    &mut required_capability_tags,
                    capability_tag::WEB_FETCH_BROWSER,
                );
                push_tag(&mut required_capability_tags, capability_tag::DATA_REFINE);
                required_evidence_kinds.push(RequiredEvidenceKind::WebEvidence);
                required_evidence_kinds.push(RequiredEvidenceKind::DataRefinement);
                required_evidence_kinds.push(RequiredEvidenceKind::VerificationResult);
                allowed_final_modes.push(AllowedFinalMode::ToolBackedCompletion);
                allowed_final_modes.push(AllowedFinalMode::ExplicitBlocker);
                reasons.push("requires_fresh_external_web".to_owned());
            } else {
                allowed_final_modes.push(AllowedFinalMode::DirectAnswerWithoutTool);
                allowed_final_modes.push(AllowedFinalMode::ExplicitBlocker);
                reasons.push("allows_direct_answer".to_owned());
            }
        }
        PrimaryGoal::Extend if task.target.kind == TaskTargetKind::ExternalCapability => {
            if capability_gap && task.allow_dynamic_tool {
                push_tag(
                    &mut required_capability_tags,
                    capability_tag::TOOL_DYNAMIC_MANAGE,
                );
                push_tag(&mut required_capability_tags, capability_tag::PLUGIN_CALL);
                reasons.push("requires_dynamic_capability_management".to_owned());
            }
            if fresh_external_evidence_required {
                push_tag(&mut required_capability_tags, capability_tag::WEB_SEARCH);
                push_tag(&mut required_capability_tags, capability_tag::WEB_FETCH);
            }
            required_evidence_kinds.push(RequiredEvidenceKind::VerificationResult);
            allowed_final_modes.push(AllowedFinalMode::ToolBackedCompletion);
            allowed_final_modes.push(AllowedFinalMode::ExplicitBlocker);
            reasons.push("capability_gap_path".to_owned());
        }
        PrimaryGoal::Extend => {
            match task.target.kind {
                TaskTargetKind::Document => {
                    push_tag(
                        &mut required_capability_tags,
                        capability_tag::DOCUMENT_GENERATE,
                    );
                    required_evidence_kinds.push(RequiredEvidenceKind::DocumentArtifact);
                    required_evidence_kinds.push(RequiredEvidenceKind::VerificationResult);
                    reasons.push("requires_document_artifact".to_owned());
                }
                TaskTargetKind::Image => {
                    push_tag(
                        &mut required_capability_tags,
                        capability_tag::IMAGE_GENERATE,
                    );
                    required_evidence_kinds.push(RequiredEvidenceKind::ImageArtifact);
                    required_evidence_kinds.push(RequiredEvidenceKind::VerificationResult);
                    reasons.push("requires_image_artifact".to_owned());
                }
                _ => {
                    required_evidence_kinds.push(RequiredEvidenceKind::VerificationResult);
                }
            }
            allowed_final_modes.push(AllowedFinalMode::ToolBackedCompletion);
            allowed_final_modes.push(AllowedFinalMode::ExplicitBlocker);
            reasons.push("artifact_generation_path".to_owned());
        }
    }

    if no_modification {
        push_tag(
            &mut forbidden_capability_tags,
            capability_tag::PROJECT_WRITE,
        );
        push_tag(
            &mut forbidden_capability_tags,
            capability_tag::DOCUMENT_GENERATE,
        );
        push_tag(
            &mut forbidden_capability_tags,
            capability_tag::IMAGE_GENERATE,
        );
        push_tag(&mut forbidden_capability_tags, capability_tag::PLUGIN_CALL);
        push_tag(
            &mut forbidden_capability_tags,
            capability_tag::COMMAND_EXECUTE,
        );
        reasons.push("constraint:no_modification".to_owned());
    }

    if matches!(
        task.primary_goal,
        PrimaryGoal::Understand | PrimaryGoal::Answer
    ) {
        push_tag(
            &mut forbidden_capability_tags,
            capability_tag::PROJECT_WRITE,
        );
        push_tag(
            &mut forbidden_capability_tags,
            capability_tag::DOCUMENT_GENERATE,
        );
        push_tag(
            &mut forbidden_capability_tags,
            capability_tag::IMAGE_GENERATE,
        );
    }

    if required_evidence_kinds.contains(&RequiredEvidenceKind::ProjectRead)
        || required_evidence_kinds.contains(&RequiredEvidenceKind::ProjectMutation)
        || required_evidence_kinds.contains(&RequiredEvidenceKind::CommandResult)
        || required_evidence_kinds.contains(&RequiredEvidenceKind::WebEvidence)
        || required_evidence_kinds.contains(&RequiredEvidenceKind::DataRefinement)
        || required_evidence_kinds.contains(&RequiredEvidenceKind::DocumentArtifact)
        || required_evidence_kinds.contains(&RequiredEvidenceKind::ImageArtifact)
        || required_evidence_kinds.contains(&RequiredEvidenceKind::WorkerOutput)
        || required_evidence_kinds.contains(&RequiredEvidenceKind::VerificationResult)
    {
        required_evidence_kinds.push(RequiredEvidenceKind::ExplicitBlocker);
    }

    RuntimeIntentContract {
        primary_goal: task.primary_goal,
        artifact_kind: task.target.kind,
        required_capability_tags,
        forbidden_capability_tags,
        required_evidence_kinds,
        requires_plan_gate: if has_explicit_planning_decision {
            explicit_user_visible_plan
        } else {
            matches!(task.primary_goal, PrimaryGoal::Modify | PrimaryGoal::Extend)
        },
        requires_user_approval: if has_explicit_planning_decision {
            explicit_user_visible_plan
        } else {
            task.primary_goal == PrimaryGoal::Modify
                || matches!(
                    requirement_analysis.map(|analysis| analysis.work_kind),
                    Some(RequirementWorkKind::GenerateArtifact)
                )
        },
        fresh_external_evidence_required,
        capability_gap,
        allowed_final_modes,
        confidence: (requirement_analysis
            .map(|analysis| analysis.confidence)
            .unwrap_or(task.confidence)
            .clamp(0.0, 0.99)
            * 100.0)
            .round() as u8,
        reasons,
    }
}

#[derive(Clone, Debug, Default)]
pub struct DecisionEngine;

impl DecisionEngine {
    pub fn new() -> Self {
        Self
    }

    pub fn decide_runtime(&self, input: DecisionInput<'_>) -> RuntimeDecision {
        let capability_map = build_capability_map_with_engine_metadata(
            CapabilityMapInput {
                tools: input.tools,
                dynamic_policy: input.dynamic_policy,
                project_root: input.project_root,
                task: input.task,
            },
            CapabilityMapEngineMetadata {
                descriptors: input.engine_descriptors,
                registered_tools: input.registered_tools,
            },
        );
        let needs_draft_or_replan = input.intent.is_some_and(|intent| {
            intent.needs_tool_draft || intent.needs_skill_draft || intent.capability_gap
        });
        let requirement_analysis = input.requirement_analysis.cloned().unwrap_or_else(|| {
            RequirementAnalysisReport::deterministic(input.user_request, Some(input.task))
        });
        let needs_web_research = input.intent.is_some_and(|intent| intent.needs_web_research)
            || task_needs_web_research(input.task)
            || requirement_analysis.external_research_required
            || analysis_requires_official_configuration_lookup(&requirement_analysis);
        let intent_contract = compile_runtime_intent_contract_with_analysis(
            input.task,
            input.intent,
            Some(&requirement_analysis),
        );
        let intent_profile =
            compile_intent_profile(input.task, input.intent, &capability_map, &intent_contract);
        let tool_exposure = exposed_tools_for_contract(
            ToolExposureInput {
                tools: input.tools,
                task: input.task,
                capability_map: &capability_map,
                needs_web_research,
            },
            &intent_contract,
        );
        let execution_graph = trigger_execution_graph(ExecutionGraphTriggerInput {
            user_request: input.user_request,
            task: input.task,
            capability_map: &capability_map,
            needs_web_research,
            needs_draft_or_replan,
        });
        let code_step = trigger_code_step_runner(StepRunnerTriggerInput {
            user_request: input.user_request,
            task: input.task,
            tools: input.tools,
            execution_graph_triggered: execution_graph.should_enter,
        });
        let plan_visibility = decide_plan_visibility(
            input.requirement_analysis_failed,
            input.task,
            &requirement_analysis,
            &intent_contract,
            &execution_graph,
            &code_step,
        );
        let completion = completion_decision_for_contract(&intent_contract, input.evidence, None);
        let reasons = runtime_reasons(RuntimeReasonInput {
            requirement_analysis_failed: input.requirement_analysis_failed,
            intent_contract: &intent_contract,
            capability_map: &capability_map,
            tool_exposure: &tool_exposure,
            execution_graph: &execution_graph,
            code_step: &code_step,
            plan_visibility,
            completion,
        });

        RuntimeDecision {
            task: input.task.clone(),
            requirement_analysis,
            requirement_analysis_failed: input.requirement_analysis_failed,
            intent_profile,
            intent_contract,
            capability_map,
            tool_exposure,
            execution_graph,
            code_step,
            plan_visibility,
            completion,
            reasons,
        }
    }
}

fn decide_plan_visibility(
    requirement_analysis_failed: bool,
    task: &TaskCompilation,
    requirement_analysis: &RequirementAnalysisReport,
    intent_contract: &RuntimeIntentContract,
    execution_graph: &ExecutionGraphTriggerDecision,
    code_step: &StepRunnerTriggerDecision,
) -> PlanVisibility {
    if requirement_analysis_failed {
        return PlanVisibility::None;
    }
    if !task.missing_context.is_empty() || task.next_action.kind == NextActionKind::AskClarification
    {
        return PlanVisibility::UserVisiblePlan;
    }
    if let Some(decision) = requirement_analysis.planning_decision.as_ref() {
        return match decision.visibility {
            PlanningVisibility::UserVisible if decision.required => PlanVisibility::UserVisiblePlan,
            PlanningVisibility::Internal if decision.required => PlanVisibility::InternalGraph,
            _ => PlanVisibility::None,
        };
    }
    if intent_contract.requires_user_approval || intent_contract.requires_plan_gate {
        return PlanVisibility::UserVisiblePlan;
    }
    if execution_graph.should_enter
        || code_step.should_enter
        || !intent_contract.required_evidence_kinds.is_empty()
        || requirement_analysis.action_required
    {
        return PlanVisibility::InternalGraph;
    }
    PlanVisibility::None
}

struct RuntimeReasonInput<'a> {
    requirement_analysis_failed: bool,
    intent_contract: &'a RuntimeIntentContract,
    capability_map: &'a CapabilityMap,
    tool_exposure: &'a ToolExposure,
    execution_graph: &'a ExecutionGraphTriggerDecision,
    code_step: &'a StepRunnerTriggerDecision,
    plan_visibility: PlanVisibility,
    completion: CompletionDecision,
}

fn runtime_reasons(input: RuntimeReasonInput<'_>) -> Vec<String> {
    let mut reasons = input
        .intent_contract
        .reasons
        .iter()
        .map(|reason| format!("intent_contract:{reason}"))
        .collect::<Vec<_>>();
    if input.requirement_analysis_failed {
        reasons.push("requirement_analysis_failed".to_owned());
    }
    if !input.capability_map.unknowns.is_empty() {
        reasons.push("capability_map_has_unknowns".to_owned());
    }
    if !input.tool_exposure.hidden_tools.is_empty() {
        reasons.push("tools_hidden_by_exposure_policy".to_owned());
    }
    reasons.extend(
        input
            .execution_graph
            .reasons
            .iter()
            .map(|reason| format!("execution_graph:{reason}")),
    );
    reasons.extend(
        input
            .code_step
            .reasons
            .iter()
            .map(|reason| format!("code_step:{reason}")),
    );
    if input.completion != CompletionDecision::Complete {
        reasons.push(format!("completion:{:?}", input.completion));
    }
    reasons.push(format!("plan_visibility:{:?}", input.plan_visibility));
    reasons
}

fn push_tag(target: &mut Vec<String>, tag: &str) {
    if !target.iter().any(|existing| existing == tag) {
        target.push(tag.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_engine::{
        EngineDescriptor, EngineHealth, EngineId, EngineKind, EngineSideEffect, RegisteredTool,
    };
    use opend_protocol::{capability_tag, PermissionLevel};
    use serde_json::json;

    fn tool(name: &str, permission_level: PermissionLevel) -> EngineActionDefinition {
        EngineActionDefinition {
            name: name.to_owned(),
            description: String::new(),
            input_schema: json!({"type": "object"}),
            permission_level,
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
        }
    }

    fn dynamic_tool(name: &str, permission_level: PermissionLevel) -> EngineActionDefinition {
        tool(name, permission_level).with_capability_tags(["plugin.call", "tool.dynamic.manage"])
    }

    fn descriptor(id: &str, kind: EngineKind) -> EngineDescriptor {
        EngineDescriptor {
            id: EngineId::from(id),
            kind,
            display_name: id.to_owned(),
            version: "test".to_owned(),
            capabilities: Vec::new(),
            permission_profile: vec![PermissionLevel::Read],
            side_effects: vec![EngineSideEffect::Read],
            health: EngineHealth::Healthy,
        }
    }

    fn registered_tool(
        name: &str,
        owner: &str,
        permission_level: PermissionLevel,
    ) -> RegisteredTool {
        RegisteredTool {
            definition: tool(name, permission_level),
            owner: EngineId::from(owner),
        }
    }

    fn decide<'a>(
        user_request: &'a str,
        task: &'a TaskCompilation,
        tools: &'a [EngineActionDefinition],
        policy: &'a DynamicToolPolicyInput,
        intent: Option<&'a CompiledIntent>,
        evidence: &'a CompletionEvidence,
    ) -> RuntimeDecision {
        DecisionEngine::new().decide_runtime(DecisionInput {
            user_request,
            task,
            tools,
            engine_descriptors: &[],
            registered_tools: &[],
            dynamic_policy: policy,
            project_root: None,
            requirement_analysis: None,
            requirement_analysis_failed: false,
            intent,
            evidence,
        })
    }

    fn decide_with_analysis<'a>(
        user_request: &'a str,
        task: &'a TaskCompilation,
        tools: &'a [EngineActionDefinition],
        policy: &'a DynamicToolPolicyInput,
        analysis: &'a RequirementAnalysisReport,
        evidence: &'a CompletionEvidence,
    ) -> RuntimeDecision {
        DecisionEngine::new().decide_runtime(DecisionInput {
            user_request,
            task,
            tools,
            engine_descriptors: &[],
            registered_tools: &[],
            dynamic_policy: policy,
            project_root: None,
            requirement_analysis: Some(analysis),
            requirement_analysis_failed: false,
            intent: None,
            evidence,
        })
    }

    fn inspect_task() -> TaskCompilation {
        let mut task = compile_task("opaque user request");
        task.primary_goal = PrimaryGoal::Understand;
        task.target.kind = TaskTargetKind::Project;
        task.next_action.kind = NextActionKind::InspectWorkspace;
        task
    }

    fn diagnose_read_only_task() -> TaskCompilation {
        let mut task = compile_task("opaque user request");
        task.primary_goal = PrimaryGoal::Understand;
        task.target.kind = TaskTargetKind::Code;
        task.next_action.kind = NextActionKind::Diagnose;
        task.constraints.push(TaskConstraint {
            kind: TaskConstraintKind::NoModification,
            description: "Do not modify workspace files.".to_owned(),
        });
        task
    }

    fn modify_task(target: TaskTargetKind) -> TaskCompilation {
        let mut task = compile_task("opaque user request");
        task.primary_goal = PrimaryGoal::Modify;
        task.target.kind = target;
        task.next_action.kind = NextActionKind::ModifyWorkspace;
        task
    }

    fn fresh_web_task() -> TaskCompilation {
        let mut task = compile_task("opaque user request");
        apply_evidence_requirement(
            &mut task,
            EvidenceRequirement {
                kind: EvidenceRequirementKind::FreshExternalWeb,
            },
            "opaque user request",
        );
        task
    }

    fn image_task() -> TaskCompilation {
        modify_task(TaskTargetKind::Image)
    }

    fn extend_task() -> TaskCompilation {
        let mut task = compile_task("opaque user request");
        task.primary_goal = PrimaryGoal::Extend;
        task.target.kind = TaskTargetKind::ExternalCapability;
        task.next_action.kind = NextActionKind::ResearchCapabilityGap;
        task
    }

    #[test]
    fn analysis_task_exposes_read_tools_and_skips_code_step() {
        let request = "analyze the project without changing code";
        let task = inspect_task();
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("write_file", PermissionLevel::Write),
        ];
        let decision = decide(
            request,
            &task,
            &tools,
            &DynamicToolPolicyInput::default(),
            None,
            &CompletionEvidence::default(),
        );

        assert!(!decision.code_step.should_enter);
        assert!(decision
            .tool_exposure
            .tools
            .iter()
            .any(|tool| tool.name == "read_file"));
    }

    #[test]
    fn modify_code_task_enters_code_step_and_requires_evidence() {
        let request = "fix src/main.rs bug and run tests";
        let mut task = compile_task(request);
        task.primary_goal = PrimaryGoal::Modify;
        task.target.kind = TaskTargetKind::Code;
        let tools = vec![tool("run_command", PermissionLevel::Execute)];
        let decision = decide(
            request,
            &task,
            &tools,
            &DynamicToolPolicyInput::default(),
            None,
            &CompletionEvidence::default(),
        );

        assert!(decision.code_step.should_enter);
        assert_eq!(decision.completion, CompletionDecision::NeedsToolEvidence);
    }

    #[test]
    fn style_transform_request_exposes_workspace_tools() {
        let request = "把个人日程改为google风格";
        let baseline = compile_task(request);
        let intent = CompiledIntent {
            primary_goal: IntentPrimaryGoal::Modify,
            requested_artifact: Some("workspace style change".to_owned()),
            current_request_requires_action: true,
            uses_prior_context: false,
            capability_gap: false,
            needs_web_research: false,
            needs_skill_draft: false,
            needs_tool_draft: false,
            allow_dynamic_tool_requested: false,
            confidence: 0.84,
            evidence: vec!["current request asks for a workspace style change".to_owned()],
            next_action: IntentNextAction::ModifyWorkspace,
        };
        let task = validate_compiled_intent(
            IntentCompilerInput {
                user_request: request,
                conversation_context: None,
                run_mode: Some("auto"),
                baseline: &baseline,
                tools: &[],
                dynamic_policy: &DynamicToolPolicyInput::default(),
                requirement_input_packet: None,
            },
            &intent,
        )
        .task;
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("write_file", PermissionLevel::Write),
        ];
        let decision = decide(
            request,
            &task,
            &tools,
            &DynamicToolPolicyInput::default(),
            Some(&intent),
            &CompletionEvidence::default(),
        );

        assert_eq!(decision.task.primary_goal, PrimaryGoal::Modify);
        assert!(decision
            .tool_exposure
            .tools
            .iter()
            .any(|tool| tool.name == "read_file"));
        assert!(decision
            .tool_exposure
            .tools
            .iter()
            .any(|tool| tool.name == "write_file"));
        assert_eq!(decision.completion, CompletionDecision::NeedsToolEvidence);
    }

    #[test]
    fn low_complexity_modify_can_skip_user_visible_plan() {
        let request = "Update one label in the settings page";
        let mut task = compile_task(request);
        task.primary_goal = PrimaryGoal::Modify;
        task.target.kind = TaskTargetKind::Code;
        task.next_action.kind = NextActionKind::ModifyWorkspace;
        let mut analysis = RequirementAnalysisReport::default();
        analysis.work_kind = RequirementWorkKind::ModifyWorkspace;
        analysis.target_kind = RequirementTargetKind::Code;
        analysis.action_required = true;
        analysis.confidence = 0.86;
        analysis.planning_decision = Some(RequirementPlanningDecision {
            required: false,
            visibility: PlanningVisibility::None,
            complexity: PlanningComplexity::Low,
            risk: PlanningRisk::Low,
            reason: Some("single low-risk edit".to_owned()),
        });

        let decision = decide_with_analysis(
            request,
            &task,
            &[tool("write_file", PermissionLevel::Write)],
            &DynamicToolPolicyInput::default(),
            &analysis,
            &CompletionEvidence::default(),
        );

        assert_eq!(decision.plan_visibility, PlanVisibility::None);
        assert!(!decision.intent_contract.requires_plan_gate);
    }

    #[test]
    fn high_complexity_auto_task_enters_user_visible_plan() {
        let request = "Redesign the workflow designer to Google style and verify it";
        let mut task = compile_task(request);
        task.primary_goal = PrimaryGoal::Modify;
        task.target.kind = TaskTargetKind::Code;
        task.next_action.kind = NextActionKind::ModifyWorkspace;
        let mut analysis = RequirementAnalysisReport::default();
        analysis.work_kind = RequirementWorkKind::ModifyWorkspace;
        analysis.target_kind = RequirementTargetKind::Code;
        analysis.action_required = true;
        analysis.confidence = 0.88;
        analysis.planning_decision = Some(RequirementPlanningDecision {
            required: true,
            visibility: PlanningVisibility::UserVisible,
            complexity: PlanningComplexity::High,
            risk: PlanningRisk::Medium,
            reason: Some("multi-step UI redesign requires acceptance".to_owned()),
        });

        let decision = decide_with_analysis(
            request,
            &task,
            &[tool("write_file", PermissionLevel::Write)],
            &DynamicToolPolicyInput::default(),
            &analysis,
            &CompletionEvidence::default(),
        );

        assert_eq!(decision.plan_visibility, PlanVisibility::UserVisiblePlan);
        assert!(decision.intent_contract.requires_plan_gate);
    }

    #[test]
    fn external_capability_gap_enters_graph_without_dynamic_invoke() {
        let request = "create a tool for a not integrated external api to generate video";
        let mut task = compile_task(request);
        task.primary_goal = PrimaryGoal::Extend;
        task.allow_dynamic_tool = false;
        let intent = CompiledIntent {
            primary_goal: IntentPrimaryGoal::Extend,
            requested_artifact: Some("video".to_owned()),
            current_request_requires_action: true,
            uses_prior_context: false,
            capability_gap: true,
            needs_web_research: true,
            needs_skill_draft: true,
            needs_tool_draft: true,
            allow_dynamic_tool_requested: true,
            confidence: 0.8,
            evidence: vec!["external video capability".to_owned()],
            next_action: IntentNextAction::ResearchCapabilityGap,
        };
        let tools = vec![
            dynamic_tool("tool_registry_invoke", PermissionLevel::Execute),
            dynamic_tool("tool_factory_install", PermissionLevel::Execute),
        ];
        let decision = decide(
            request,
            &task,
            &tools,
            &DynamicToolPolicyInput::default(),
            Some(&intent),
            &CompletionEvidence::default(),
        );

        assert!(decision.execution_graph.should_enter);
        assert!(decision
            .tool_exposure
            .hidden_tools
            .iter()
            .any(|tool| tool.name == "tool_registry_invoke"));
    }

    #[test]
    fn disabled_dynamic_tools_allow_research_but_not_install_or_invoke() {
        let request = "create a tool for a not integrated external api";
        let mut task = compile_task(request);
        task.primary_goal = PrimaryGoal::Extend;
        task.allow_dynamic_tool = true;
        let tools = vec![
            dynamic_tool("tool_discovery_analysis", PermissionLevel::Read),
            dynamic_tool("tool_factory_install", PermissionLevel::Execute),
            dynamic_tool("tool_registry_invoke", PermissionLevel::Execute),
        ];
        let decision = decide(
            request,
            &task,
            &tools,
            &DynamicToolPolicyInput::default(),
            None,
            &CompletionEvidence::default(),
        );

        assert!(decision.execution_graph.should_enter);
        assert_eq!(decision.tool_exposure.tools.len(), 0);
        assert_eq!(decision.tool_exposure.hidden_tools.len(), 3);
    }

    #[test]
    fn engine_metadata_maps_core_engine_capabilities() {
        let request = "research docs and modify code";
        let task = compile_task(request);
        let tools = vec![
            tool("lookup_reference", PermissionLevel::Read),
            tool("run_project_tests", PermissionLevel::Execute),
            tool("edit_workspace", PermissionLevel::Write),
            tool("read_document", PermissionLevel::Read),
        ];
        let descriptors = vec![
            descriptor("search", EngineKind::Search),
            descriptor("command", EngineKind::Command),
            descriptor("file", EngineKind::File),
            descriptor("document", EngineKind::Document),
        ];
        let registered = vec![
            registered_tool("lookup_reference", "search", PermissionLevel::Read),
            registered_tool("run_project_tests", "command", PermissionLevel::Execute),
            registered_tool("edit_workspace", "file", PermissionLevel::Write),
            registered_tool("read_document", "document", PermissionLevel::Read),
        ];

        let decision = DecisionEngine::new().decide_runtime(DecisionInput {
            user_request: request,
            task: &task,
            tools: &tools,
            engine_descriptors: &descriptors,
            registered_tools: &registered,
            dynamic_policy: &DynamicToolPolicyInput::default(),
            project_root: None,
            requirement_analysis: None,
            requirement_analysis_failed: false,
            intent: None,
            evidence: &CompletionEvidence::default(),
        });

        assert!(decision
            .capability_map
            .groups
            .contains(&CapabilityGroup::WebRead));
        assert!(decision
            .capability_map
            .groups
            .contains(&CapabilityGroup::CommandExecution));
        assert!(decision
            .capability_map
            .groups
            .contains(&CapabilityGroup::CodeModify));
        assert!(decision
            .capability_map
            .groups
            .contains(&CapabilityGroup::DocumentRead));
    }

    #[test]
    fn runtime_intent_contract_for_modify_requires_mutation_and_forbids_direct_answer() {
        let task = modify_task(TaskTargetKind::Code);

        let contract = compile_runtime_intent_contract(&task, None);

        assert!(contract
            .required_capability_tags
            .contains(&capability_tag::PROJECT_WRITE.to_owned()));
        assert!(contract
            .required_evidence_kinds
            .contains(&RequiredEvidenceKind::ProjectMutation));
        assert!(contract
            .required_evidence_kinds
            .contains(&RequiredEvidenceKind::CommandResult));
        assert!(contract
            .required_capability_tags
            .contains(&capability_tag::COMMAND_EXECUTE.to_owned()));
        assert!(contract
            .required_evidence_kinds
            .contains(&RequiredEvidenceKind::VerificationResult));
        assert!(!contract
            .allowed_final_modes
            .contains(&AllowedFinalMode::DirectAnswerWithoutTool));
        assert!(contract.requires_plan_gate);
    }

    #[test]
    fn runtime_intent_contract_for_fresh_external_query_requires_web_evidence() {
        let task = fresh_web_task();

        let contract = compile_runtime_intent_contract(&task, None);

        assert!(contract.fresh_external_evidence_required);
        assert!(contract
            .required_capability_tags
            .contains(&capability_tag::WEB_SEARCH.to_owned()));
        assert!(contract
            .required_evidence_kinds
            .contains(&RequiredEvidenceKind::WebEvidence));
        assert!(contract
            .required_evidence_kinds
            .contains(&RequiredEvidenceKind::DataRefinement));
        assert!(contract
            .required_evidence_kinds
            .contains(&RequiredEvidenceKind::VerificationResult));
        assert!(!contract
            .allowed_final_modes
            .contains(&AllowedFinalMode::DirectAnswerWithoutTool));
    }

    #[test]
    fn runtime_intent_contract_respects_model_fresh_web_requirement_for_answer_baseline() {
        let task = compile_task("explain what capability tags are");
        let intent = CompiledIntent {
            primary_goal: IntentPrimaryGoal::Answer,
            requested_artifact: None,
            current_request_requires_action: true,
            uses_prior_context: false,
            capability_gap: false,
            needs_web_research: true,
            needs_skill_draft: false,
            needs_tool_draft: false,
            allow_dynamic_tool_requested: false,
            confidence: 0.82,
            evidence: vec!["model says current external evidence is required".to_owned()],
            next_action: IntentNextAction::AnswerDirectly,
        };

        let contract = compile_runtime_intent_contract(&task, Some(&intent));

        assert_eq!(contract.primary_goal, PrimaryGoal::Answer);
        assert!(contract.fresh_external_evidence_required);
        assert!(contract
            .required_capability_tags
            .contains(&capability_tag::WEB_SEARCH.to_owned()));
        assert!(contract
            .required_capability_tags
            .contains(&capability_tag::DATA_REFINE.to_owned()));
        assert!(contract
            .required_evidence_kinds
            .contains(&RequiredEvidenceKind::WebEvidence));
        assert!(contract
            .required_evidence_kinds
            .contains(&RequiredEvidenceKind::DataRefinement));
        assert!(!contract
            .allowed_final_modes
            .contains(&AllowedFinalMode::DirectAnswerWithoutTool));
    }

    #[test]
    fn runtime_intent_contract_for_chinese_no_modification_forbids_side_effects() {
        let task = diagnose_read_only_task();

        let contract = compile_runtime_intent_contract(&task, None);

        assert!(contract
            .forbidden_capability_tags
            .contains(&capability_tag::PROJECT_WRITE.to_owned()));
        assert!(contract
            .forbidden_capability_tags
            .contains(&capability_tag::COMMAND_EXECUTE.to_owned()));
        assert!(contract
            .forbidden_capability_tags
            .contains(&capability_tag::PLUGIN_CALL.to_owned()));
        assert!(contract
            .required_capability_tags
            .contains(&capability_tag::PROJECT_READ.to_owned()));
        assert!(!contract
            .allowed_final_modes
            .contains(&AllowedFinalMode::DirectAnswerWithoutTool));
    }

    #[test]
    fn runtime_intent_contract_for_project_artifact_location_requires_project_read() {
        let task = inspect_task();

        let contract = compile_runtime_intent_contract(&task, None);

        assert_eq!(contract.primary_goal, PrimaryGoal::Understand);
        assert_eq!(contract.artifact_kind, TaskTargetKind::Project);
        assert!(contract
            .required_capability_tags
            .contains(&capability_tag::PROJECT_READ.to_owned()));
        assert!(contract
            .required_evidence_kinds
            .contains(&RequiredEvidenceKind::ProjectRead));
        assert!(contract
            .required_evidence_kinds
            .contains(&RequiredEvidenceKind::VerificationResult));
        assert!(contract
            .allowed_final_modes
            .contains(&AllowedFinalMode::ToolBackedCompletion));
        assert!(!contract
            .allowed_final_modes
            .contains(&AllowedFinalMode::DirectAnswerWithoutTool));
    }

    #[test]
    fn runtime_intent_contract_for_image_generation_requires_artifact_evidence() {
        let task = image_task();

        let contract = compile_runtime_intent_contract(&task, None);

        assert_eq!(contract.artifact_kind, TaskTargetKind::Image);
        assert!(contract
            .required_capability_tags
            .contains(&capability_tag::IMAGE_GENERATE.to_owned()));
        assert!(contract
            .required_evidence_kinds
            .contains(&RequiredEvidenceKind::ImageArtifact));
        assert!(contract
            .required_evidence_kinds
            .contains(&RequiredEvidenceKind::VerificationResult));
        assert!(contract
            .required_evidence_kinds
            .contains(&RequiredEvidenceKind::ExplicitBlocker));
        assert!(!contract
            .allowed_final_modes
            .contains(&AllowedFinalMode::DirectAnswerWithoutTool));
    }

    #[test]
    fn intent_profile_separates_available_image_generation_from_capability_extension() {
        let request = "generate a product hero image for the landing page";
        let task = image_task();
        let tools = vec![tool("generate_image", PermissionLevel::Write)
            .with_capability_tags([capability_tag::IMAGE_GENERATE])];

        let decision = decide(
            request,
            &task,
            &tools,
            &DynamicToolPolicyInput::default(),
            None,
            &CompletionEvidence::default(),
        );

        assert_eq!(
            decision.intent_profile.work_kind,
            WorkKind::GenerateArtifact
        );
        assert_eq!(
            decision.intent_profile.artifact_kind,
            Some(TaskTargetKind::Image)
        );
        assert!(decision
            .intent_profile
            .required_capability_tags
            .contains(&capability_tag::IMAGE_GENERATE.to_owned()));
    }

    #[test]
    fn intent_profile_keeps_unavailable_external_api_as_extend_capability() {
        let request = "create a tool for a not integrated external api to generate video";
        let task = extend_task();

        let decision = decide(
            request,
            &task,
            &[],
            &DynamicToolPolicyInput::default(),
            None,
            &CompletionEvidence::default(),
        );

        assert_eq!(
            decision.intent_profile.work_kind,
            WorkKind::ExtendCapability
        );
        assert!(decision.intent_profile.risk.contains(&RiskTag::Plugin));
        assert!(decision
            .intent_profile
            .risk
            .contains(&RiskTag::PublicSurface));
    }

    #[test]
    fn intent_profile_does_not_extend_for_current_public_web_lookup() {
        let request = "look up the latest official pricing";
        let task = fresh_web_task();
        let tools = vec![
            tool("web_research", PermissionLevel::Read)
                .with_capability_tags([capability_tag::WEB_SEARCH]),
            tool("web_open_page", PermissionLevel::Read)
                .with_capability_tags([capability_tag::WEB_FETCH]),
            tool("refine_data", PermissionLevel::Read)
                .with_capability_tags([capability_tag::DATA_REFINE]),
        ];

        let decision = decide(
            request,
            &task,
            &tools,
            &DynamicToolPolicyInput::default(),
            None,
            &CompletionEvidence::default(),
        );

        assert_eq!(
            decision.intent_profile.work_kind,
            WorkKind::ResearchExternal
        );
        assert_ne!(
            decision.intent_profile.work_kind,
            WorkKind::ExtendCapability
        );
        assert!(decision.intent_profile.risk.contains(&RiskTag::Network));
    }

    #[test]
    fn intent_profile_routes_current_public_inventory_to_research_external() {
        let request = "现在最新的大模型都有哪些？";
        let task = fresh_web_task();

        let decision = decide(
            request,
            &task,
            &[tool("web_search", PermissionLevel::Read)
                .with_capability_tags([capability_tag::WEB_SEARCH])],
            &DynamicToolPolicyInput::default(),
            None,
            &CompletionEvidence::default(),
        );

        assert_eq!(
            decision.intent_profile.work_kind,
            WorkKind::ResearchExternal
        );
        assert_ne!(
            decision.intent_profile.work_kind,
            WorkKind::ExtendCapability
        );
        assert!(decision
            .intent_profile
            .required_capability_tags
            .iter()
            .any(|tag| tag == capability_tag::WEB_SEARCH));
    }
}
