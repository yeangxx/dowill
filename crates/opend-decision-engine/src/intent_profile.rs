//! Structured intent profile between task compilation and runtime contracts.

use crate::{
    task_needs_web_research, CapabilityGroup, CapabilityMap, CompiledIntent, NextActionKind,
    PrimaryGoal, RuntimeIntentContract, TaskCompilation, TaskTargetKind,
};
use opend_protocol::capability_tag;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkKind {
    Answer,
    Inspect,
    Diagnose,
    ModifyWorkspace,
    GenerateArtifact,
    ResearchExternal,
    ExtendCapability,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RiskTag {
    Read,
    Write,
    Execute,
    Network,
    Plugin,
    Secret,
    PublicSurface,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IntentProfile {
    pub work_kind: WorkKind,
    pub target_kind: TaskTargetKind,
    pub artifact_kind: Option<TaskTargetKind>,
    pub required_capability_tags: Vec<String>,
    pub forbidden_capability_tags: Vec<String>,
    pub risk: Vec<RiskTag>,
    pub missing_information: Vec<String>,
    pub confidence: u8,
    pub evidence: Vec<String>,
}

pub fn compile_intent_profile(
    task: &TaskCompilation,
    intent: Option<&CompiledIntent>,
    capability_map: &CapabilityMap,
    contract: &RuntimeIntentContract,
) -> IntentProfile {
    let artifact_kind = artifact_kind(task);
    let work_kind = work_kind(task, artifact_kind, intent, capability_map, contract);
    let risk = risk_tags(task, work_kind, contract);
    let missing_information = missing_information(task, capability_map, contract);
    let evidence = task
        .evidence
        .iter()
        .map(|item| item.rule.clone())
        .chain(
            intent
                .into_iter()
                .flat_map(|intent| intent.evidence.iter().map(|item| format!("intent:{item}"))),
        )
        .collect();

    IntentProfile {
        work_kind,
        target_kind: task.target.kind,
        artifact_kind,
        required_capability_tags: contract.required_capability_tags.clone(),
        forbidden_capability_tags: contract.forbidden_capability_tags.clone(),
        risk,
        missing_information,
        confidence: contract.confidence,
        evidence,
    }
}

fn artifact_kind(task: &TaskCompilation) -> Option<TaskTargetKind> {
    match task.target.kind {
        TaskTargetKind::Document | TaskTargetKind::Image => Some(task.target.kind),
        _ => None,
    }
}

fn work_kind(
    task: &TaskCompilation,
    artifact_kind: Option<TaskTargetKind>,
    intent: Option<&CompiledIntent>,
    _capability_map: &CapabilityMap,
    contract: &RuntimeIntentContract,
) -> WorkKind {
    if artifact_kind.is_some() {
        return WorkKind::GenerateArtifact;
    }

    if task.primary_goal == PrimaryGoal::Extend && explicit_capability_extension(task, intent) {
        return WorkKind::ExtendCapability;
    }

    if contract.fresh_external_evidence_required || task_needs_web_research(task) {
        return WorkKind::ResearchExternal;
    }

    match task.next_action.kind {
        NextActionKind::Diagnose => WorkKind::Diagnose,
        NextActionKind::InspectWorkspace => WorkKind::Inspect,
        NextActionKind::ModifyWorkspace => WorkKind::ModifyWorkspace,
        NextActionKind::ResearchCapabilityGap => WorkKind::ExtendCapability,
        NextActionKind::AskClarification | NextActionKind::AnswerDirectly => {
            match task.primary_goal {
                PrimaryGoal::Modify => WorkKind::ModifyWorkspace,
                PrimaryGoal::Understand => WorkKind::Inspect,
                PrimaryGoal::Extend => WorkKind::ExtendCapability,
                PrimaryGoal::Answer => WorkKind::Answer,
            }
        }
    }
}

fn explicit_capability_extension(task: &TaskCompilation, intent: Option<&CompiledIntent>) -> bool {
    task.allow_dynamic_tool
        || intent.is_some_and(|intent| {
            intent.capability_gap
                || intent.needs_tool_draft
                || intent.needs_skill_draft
                || intent.allow_dynamic_tool_requested
        })
        || task.target.kind == TaskTargetKind::ExternalCapability
}

fn risk_tags(
    task: &TaskCompilation,
    work_kind: WorkKind,
    contract: &RuntimeIntentContract,
) -> Vec<RiskTag> {
    let mut risk = Vec::new();
    if matches!(
        work_kind,
        WorkKind::Inspect
            | WorkKind::Diagnose
            | WorkKind::ModifyWorkspace
            | WorkKind::ResearchExternal
    ) {
        push_risk(&mut risk, RiskTag::Read);
    }
    for tag in &contract.required_capability_tags {
        match tag.as_str() {
            capability_tag::PROJECT_READ
            | capability_tag::PROJECT_WRITE_PREVIEW
            | capability_tag::DOCUMENT_READ
            | capability_tag::SESSION_MEMORY => push_risk(&mut risk, RiskTag::Read),
            capability_tag::PROJECT_WRITE
            | capability_tag::DOCUMENT_GENERATE
            | capability_tag::IMAGE_GENERATE => push_risk(&mut risk, RiskTag::Write),
            capability_tag::COMMAND_EXECUTE => push_risk(&mut risk, RiskTag::Execute),
            capability_tag::WEB_SEARCH
            | capability_tag::WEB_FETCH
            | capability_tag::WEB_FETCH_BROWSER => push_risk(&mut risk, RiskTag::Network),
            capability_tag::PLUGIN_CALL | capability_tag::TOOL_DYNAMIC_MANAGE => {
                push_risk(&mut risk, RiskTag::Plugin)
            }
            _ => {}
        }
    }
    if work_kind == WorkKind::ExtendCapability {
        push_risk(&mut risk, RiskTag::Plugin);
        push_risk(&mut risk, RiskTag::PublicSurface);
    }
    if contract.fresh_external_evidence_required || task_needs_web_research(task) {
        push_risk(&mut risk, RiskTag::Network);
    }
    if task.target.kind == TaskTargetKind::ExternalCapability {
        push_risk(&mut risk, RiskTag::PublicSurface);
    }
    risk
}

fn missing_information(
    task: &TaskCompilation,
    capability_map: &CapabilityMap,
    contract: &RuntimeIntentContract,
) -> Vec<String> {
    let mut missing = task
        .missing_context
        .iter()
        .map(|item| item.description.clone())
        .collect::<Vec<_>>();

    for tag in &contract.required_capability_tags {
        if !capability_available(capability_map, tag) {
            push_string(&mut missing, format!("Missing required capability: {tag}"));
        }
    }
    missing
}

fn capability_available(capability_map: &CapabilityMap, required: &str) -> bool {
    capability_map
        .tools
        .iter()
        .any(|tool| tool.capability_tags.iter().any(|tag| tag == required))
        || capability_group_available(capability_map, required)
}

fn capability_group_available(capability_map: &CapabilityMap, required: &str) -> bool {
    let group = match required {
        capability_tag::PROJECT_READ | capability_tag::PROJECT_WRITE_PREVIEW => {
            CapabilityGroup::CodeUnderstand
        }
        capability_tag::PROJECT_WRITE => CapabilityGroup::CodeModify,
        capability_tag::COMMAND_EXECUTE => CapabilityGroup::CommandExecution,
        capability_tag::WEB_SEARCH
        | capability_tag::WEB_FETCH
        | capability_tag::WEB_FETCH_BROWSER => CapabilityGroup::WebRead,
        capability_tag::DATA_REFINE => CapabilityGroup::DataRefine,
        capability_tag::DOCUMENT_READ => CapabilityGroup::DocumentRead,
        capability_tag::DOCUMENT_GENERATE => CapabilityGroup::DocumentGenerate,
        capability_tag::IMAGE_GENERATE => CapabilityGroup::ImageGenerate,
        capability_tag::PLUGIN_CALL | capability_tag::TOOL_DYNAMIC_MANAGE => {
            CapabilityGroup::PluginCall
        }
        capability_tag::SESSION_MEMORY => CapabilityGroup::SessionMemory,
        _ => return false,
    };
    capability_map.groups.contains(&group)
}

fn push_risk(target: &mut Vec<RiskTag>, tag: RiskTag) {
    if !target.contains(&tag) {
        target.push(tag);
    }
}

fn push_string(target: &mut Vec<String>, value: String) {
    if !target.iter().any(|existing| existing == &value) {
        target.push(value);
    }
}
