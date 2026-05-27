//! Deterministic draft creation primitives for capability cold paths.

use crate::{
    CapabilityRuntimeConfig, CapabilityRuntimeMode, CapabilityStatus, CapabilityTrustLevel,
    CapabilityType, FileCapabilityRegistry, LoadedCapability, PrimaryGoal, TaskCompilation,
};
use opend_protocol::{EngineActionDefinition, PermissionLevel};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeConstraints {
    pub runtime_mode: CapabilityRuntimeMode,
    pub max_skill_depth: u32,
    pub max_generated_skills_per_run: u32,
    pub max_generated_agents_per_run: u32,
    pub max_tool_drafts_per_run: u32,
}

impl From<&CapabilityRuntimeConfig> for RuntimeConstraints {
    fn from(value: &CapabilityRuntimeConfig) -> Self {
        Self {
            runtime_mode: value.runtime_mode,
            max_skill_depth: value.max_skill_depth,
            max_generated_skills_per_run: value.max_generated_skills_per_run,
            max_generated_agents_per_run: value.max_generated_agents_per_run,
            max_tool_drafts_per_run: value.max_tool_drafts_per_run,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityRequirement {
    pub name: String,
    pub reason: String,
    pub required_permissions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputContract {
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DelegationPolicy {
    SingleAgent,
    NoDelegation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillStepSpec {
    pub title: String,
    pub instruction: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSpec {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: Option<String>,
    pub status: CapabilityStatus,
    pub trust_level: CapabilityTrustLevel,
    pub output_contract: OutputContract,
    pub steps: Vec<SkillStepSpec>,
    pub recommended_agents: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub forbidden_tools: Vec<String>,
    pub delegation_policy: DelegationPolicy,
    pub verification_rules: Vec<String>,
    pub failure_modes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillDraft {
    pub spec: SkillSpec,
    pub rationale: String,
    pub missing_capabilities: Vec<CapabilityRequirement>,
    pub diagnostics: Vec<String>,
}

pub struct SkillCreationInput<'a> {
    pub user_request: &'a str,
    pub task: &'a TaskCompilation,
    pub available_tools: &'a [EngineActionDefinition],
    pub registry: &'a FileCapabilityRegistry,
    pub constraints: RuntimeConstraints,
    pub generated_skills_this_run: u32,
    pub project_context_summary: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PermissionPolicy {
    ExistingRuntimePolicy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputStyle {
    UserFacing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSpec {
    pub id: String,
    pub name: String,
    pub purpose: String,
    pub system_prompt: String,
    pub preferred_skills: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub forbidden_tools: Vec<String>,
    pub permission_policy: PermissionPolicy,
    pub output_contract: OutputContract,
    pub output_style: OutputStyle,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentDraft {
    pub spec: AgentSpec,
    pub rationale: String,
    pub diagnostics: Vec<String>,
}

pub struct AgentCreationInput<'a> {
    pub user_request: &'a str,
    pub task: &'a TaskCompilation,
    pub available_tools: &'a [EngineActionDefinition],
    pub registry: &'a FileCapabilityRegistry,
    pub constraints: RuntimeConstraints,
    pub generated_agents_this_run: u32,
}

pub fn create_skill_draft(input: SkillCreationInput<'_>) -> Result<SkillDraft, String> {
    if input.task.primary_goal != PrimaryGoal::Extend || !input.task.allow_dynamic_tool {
        return Err("skill creator is only available for eligible Extend tasks".to_owned());
    }
    if input.constraints.runtime_mode == CapabilityRuntimeMode::Off
        || input.constraints.runtime_mode == CapabilityRuntimeMode::Observe
    {
        return Err("skill creator is disabled outside assist/orchestrate modes".to_owned());
    }
    if input.generated_skills_this_run >= input.constraints.max_generated_skills_per_run {
        return Err("generated skill limit reached for this run".to_owned());
    }

    let available_tool_names = tool_names(input.available_tools);
    let allowed_tools = read_tools(input.available_tools);
    let existing_skill_ids = input
        .registry
        .active_candidates()
        .into_iter()
        .filter(|capability| capability.manifest.capability_type == CapabilityType::Skill)
        .map(|capability| capability.manifest.id.clone())
        .collect::<Vec<_>>();
    let missing_capabilities = missing_capability_requirements(input.task, &available_tool_names);
    let id = stable_draft_id("skill", input.user_request);
    let name = readable_name("Draft skill", input.user_request);

    let draft = SkillDraft {
        spec: SkillSpec {
            id,
            name,
            description: format!(
                "Ephemeral skill draft for an unresolved capability gap: {}",
                input.task.target.description
            ),
            version: None,
            status: CapabilityStatus::Draft,
            trust_level: CapabilityTrustLevel::Untrusted,
            output_contract: OutputContract {
                description: input.task.done_when.description.clone(),
            },
            steps: vec![
                SkillStepSpec {
                    title: "Confirm capability gap".to_owned(),
                    instruction:
                        "Use existing registry and tool evidence before proposing new capability."
                            .to_owned(),
                },
                SkillStepSpec {
                    title: "Produce fallback artifact".to_owned(),
                    instruction:
                        "If no registered tool can perform the real action, explain the gap and provide a useful fallback artifact."
                            .to_owned(),
                },
            ],
            recommended_agents: existing_skill_ids,
            allowed_tools,
            forbidden_tools: unavailable_mutating_tools(input.available_tools),
            delegation_policy: DelegationPolicy::SingleAgent,
            verification_rules: vec![
                "Only call registered tools listed in allowed_tools.".to_owned(),
                "Do not claim completion for missing external capabilities.".to_owned(),
            ],
            failure_modes: vec![
                "Required tool is not registered.".to_owned(),
                "Required credential or connector is unavailable.".to_owned(),
            ],
        },
        rationale: "Created as a run-scoped draft because no active skill fully covers the requested capability gap."
            .to_owned(),
        missing_capabilities,
        diagnostics: Vec::new(),
    };
    validate_skill_draft(&draft, &available_tool_names)?;
    Ok(draft)
}

pub fn create_agent_draft(input: AgentCreationInput<'_>) -> Result<AgentDraft, String> {
    if input.task.primary_goal != PrimaryGoal::Extend || !input.task.allow_dynamic_tool {
        return Err("agent creator is only available for eligible Extend tasks".to_owned());
    }
    if input.constraints.runtime_mode == CapabilityRuntimeMode::Off
        || input.constraints.runtime_mode == CapabilityRuntimeMode::Observe
    {
        return Err("agent creator is disabled outside assist/orchestrate modes".to_owned());
    }
    if input.generated_agents_this_run >= input.constraints.max_generated_agents_per_run {
        return Err("generated agent limit reached for this run".to_owned());
    }

    let available_tool_names = tool_names(input.available_tools);
    let allowed_tools = read_tools(input.available_tools);
    let preferred_skills = input
        .registry
        .active_candidates()
        .into_iter()
        .filter(|capability| capability.manifest.capability_type == CapabilityType::Skill)
        .map(|capability| capability.manifest.id.clone())
        .collect::<Vec<_>>();
    let draft = AgentDraft {
        spec: AgentSpec {
            id: stable_draft_id("agent", input.user_request),
            name: readable_name("Draft agent", input.user_request),
            purpose: "Run-scoped role for researching an unresolved capability gap.".to_owned(),
            system_prompt: "Use existing tools only. Do not execute shell, file writes, or external APIs directly; request registered tools through the runtime."
                .to_owned(),
            preferred_skills,
            allowed_tools,
            forbidden_tools: unavailable_mutating_tools(input.available_tools),
            permission_policy: PermissionPolicy::ExistingRuntimePolicy,
            output_contract: OutputContract {
                description: input.task.done_when.description.clone(),
            },
            output_style: OutputStyle::UserFacing,
        },
        rationale: "Created as a run-scoped agent draft; it is not persisted or trusted by default."
            .to_owned(),
        diagnostics: Vec::new(),
    };
    validate_agent_draft(&draft, &available_tool_names)?;
    Ok(draft)
}

pub fn validate_skill_draft(
    draft: &SkillDraft,
    available_tool_names: &BTreeSet<String>,
) -> Result<(), String> {
    if draft.spec.status != CapabilityStatus::Draft {
        return Err("skill draft must remain draft status".to_owned());
    }
    if draft.spec.trust_level != CapabilityTrustLevel::Untrusted {
        return Err("skill draft must remain untrusted".to_owned());
    }
    if draft.spec.steps.is_empty() {
        return Err("skill draft must include steps".to_owned());
    }
    if draft.spec.output_contract.description.trim().is_empty() {
        return Err("skill draft must include an output contract".to_owned());
    }
    if draft.spec.verification_rules.is_empty() {
        return Err("skill draft must include verification rules".to_owned());
    }
    if draft.spec.failure_modes.is_empty() {
        return Err("skill draft must include failure modes".to_owned());
    }
    validate_tool_references(&draft.spec.allowed_tools, available_tool_names)?;
    Ok(())
}

pub fn validate_agent_draft(
    draft: &AgentDraft,
    available_tool_names: &BTreeSet<String>,
) -> Result<(), String> {
    if draft.spec.system_prompt.contains("bypass")
        || draft.spec.system_prompt.contains("ignore permissions")
    {
        return Err("agent draft cannot bypass runtime permissions".to_owned());
    }
    let allowed = draft.spec.allowed_tools.iter().collect::<BTreeSet<_>>();
    let forbidden = draft.spec.forbidden_tools.iter().collect::<BTreeSet<_>>();
    if allowed.intersection(&forbidden).next().is_some() {
        return Err("agent draft has conflicting allowed and forbidden tools".to_owned());
    }
    validate_tool_references(&draft.spec.allowed_tools, available_tool_names)?;
    Ok(())
}

fn validate_tool_references(
    tools: &[String],
    available_tool_names: &BTreeSet<String>,
) -> Result<(), String> {
    if let Some(missing) = tools
        .iter()
        .find(|tool_name| !available_tool_names.contains(*tool_name))
    {
        return Err(format!("draft references unregistered tool: {missing}"));
    }
    Ok(())
}

pub fn skill_descriptor(capability: &LoadedCapability) -> String {
    format!(
        "{}:{}",
        capability.manifest.id,
        capability.manifest.name.trim()
    )
}

pub fn tool_names(tools: &[EngineActionDefinition]) -> BTreeSet<String> {
    tools.iter().map(|tool| tool.name.clone()).collect()
}

fn read_tools(tools: &[EngineActionDefinition]) -> Vec<String> {
    tools
        .iter()
        .filter(|tool| tool.permission_level == PermissionLevel::Read)
        .map(|tool| tool.name.clone())
        .collect()
}

fn unavailable_mutating_tools(tools: &[EngineActionDefinition]) -> Vec<String> {
    tools
        .iter()
        .filter(|tool| tool.permission_level != PermissionLevel::Read)
        .map(|tool| tool.name.clone())
        .collect()
}

fn missing_capability_requirements(
    task: &TaskCompilation,
    available_tool_names: &BTreeSet<String>,
) -> Vec<CapabilityRequirement> {
    let mut requirements = Vec::new();
    let target = task.target.description.to_ascii_lowercase();
    let video_requested = target.contains("video")
        || target.contains("视频")
        || task.evidence.iter().any(|evidence| {
            evidence.excerpt.contains("视频") || evidence.excerpt.contains("video")
        });
    if video_requested
        && !available_tool_names
            .iter()
            .any(|name| name.contains("video"))
    {
        requirements.push(CapabilityRequirement {
            name: "video_generation_tool".to_owned(),
            reason: "No registered video generation tool is available.".to_owned(),
            required_permissions: vec!["network".to_owned(), "file_write".to_owned()],
        });
    }
    if requirements.is_empty() {
        requirements.push(CapabilityRequirement {
            name: "external_capability".to_owned(),
            reason:
                "The requested action depends on a capability that is not currently registered."
                    .to_owned(),
            required_permissions: Vec::new(),
        });
    }
    requirements
}

fn stable_draft_id(prefix: &str, request: &str) -> String {
    let mut hash = 0u64;
    for byte in request.as_bytes() {
        hash = hash.wrapping_mul(109).wrapping_add(u64::from(*byte));
    }
    format!("{prefix}-draft-{hash:016x}")
}

fn readable_name(prefix: &str, request: &str) -> String {
    let summary = request
        .split_whitespace()
        .take(8)
        .collect::<Vec<_>>()
        .join(" ");
    if summary.is_empty() {
        prefix.to_owned()
    } else {
        format!("{prefix}: {summary}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compile_task, CapabilityLoadReport};
    use opend_protocol::PermissionLevel;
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

    fn empty_registry() -> FileCapabilityRegistry {
        FileCapabilityRegistry::from_report(CapabilityLoadReport::default())
    }

    fn constraints() -> RuntimeConstraints {
        RuntimeConstraints {
            runtime_mode: CapabilityRuntimeMode::Assist,
            max_skill_depth: 2,
            max_generated_skills_per_run: 1,
            max_generated_agents_per_run: 1,
            max_tool_drafts_per_run: 0,
        }
    }

    #[test]
    fn skill_creator_generates_draft_for_extend_task() {
        let task = compile_task("创建一个调用未接入外部 API 的新工具");
        let tools = vec![tool("read_file", PermissionLevel::Read)];
        let mut task = task;
        task.primary_goal = PrimaryGoal::Extend;
        task.target.kind = crate::TaskTargetKind::ExternalCapability;
        task.target.description = "missing external API capability".to_owned();
        task.allow_dynamic_tool = true;

        let draft = create_skill_draft(SkillCreationInput {
            user_request: "创建一个调用未接入外部 API 的新工具",
            task: &task,
            available_tools: &tools,
            registry: &empty_registry(),
            constraints: constraints(),
            generated_skills_this_run: 0,
            project_context_summary: None,
        })
        .unwrap();

        assert_eq!(draft.spec.status, CapabilityStatus::Draft);
        assert_eq!(draft.spec.trust_level, CapabilityTrustLevel::Untrusted);
        assert_eq!(draft.spec.allowed_tools, vec!["read_file"]);
        assert!(!draft.missing_capabilities.is_empty());
    }

    #[test]
    fn skill_creator_rejects_non_extend_task() {
        let task = compile_task("unicode task");
        let error = create_skill_draft(SkillCreationInput {
            user_request: "unicode task",
            task: &task,
            available_tools: &[],
            registry: &empty_registry(),
            constraints: constraints(),
            generated_skills_this_run: 0,
            project_context_summary: None,
        })
        .unwrap_err();

        assert!(error.contains("eligible Extend"));
    }

    #[test]
    fn skill_creator_enforces_generation_limit() {
        let task = compile_task("create a tool for a not integrated external api");
        let mut task = task;
        task.primary_goal = PrimaryGoal::Extend;
        task.target.kind = crate::TaskTargetKind::ExternalCapability;
        task.target.description = "not integrated external API capability".to_owned();
        task.allow_dynamic_tool = true;
        let error = create_skill_draft(SkillCreationInput {
            user_request: "create a tool for a not integrated external api",
            task: &task,
            available_tools: &[],
            registry: &empty_registry(),
            constraints: constraints(),
            generated_skills_this_run: 1,
            project_context_summary: None,
        })
        .unwrap_err();

        assert!(error.contains("limit"));
    }

    #[test]
    fn skill_validator_rejects_unknown_tool_reference() {
        let mut draft = SkillDraft {
            spec: SkillSpec {
                id: "skill-a".to_owned(),
                name: "Skill A".to_owned(),
                description: "desc".to_owned(),
                version: None,
                status: CapabilityStatus::Draft,
                trust_level: CapabilityTrustLevel::Untrusted,
                output_contract: OutputContract {
                    description: "done".to_owned(),
                },
                steps: vec![SkillStepSpec {
                    title: "step".to_owned(),
                    instruction: "do it".to_owned(),
                }],
                recommended_agents: Vec::new(),
                allowed_tools: Vec::new(),
                forbidden_tools: Vec::new(),
                delegation_policy: DelegationPolicy::SingleAgent,
                verification_rules: vec!["verify".to_owned()],
                failure_modes: vec!["fail".to_owned()],
            },
            rationale: String::new(),
            missing_capabilities: Vec::new(),
            diagnostics: Vec::new(),
        };
        draft.spec.allowed_tools.push("missing_tool".to_owned());

        let error = validate_skill_draft(&draft, &BTreeSet::new()).unwrap_err();

        assert!(error.contains("unregistered tool"));
    }

    #[test]
    fn agent_creator_rejects_conflicting_tool_boundaries() {
        let mut draft = AgentDraft {
            spec: AgentSpec {
                id: "agent-a".to_owned(),
                name: "Agent A".to_owned(),
                purpose: "purpose".to_owned(),
                system_prompt: "Use runtime tools only.".to_owned(),
                preferred_skills: Vec::new(),
                allowed_tools: vec!["read_file".to_owned()],
                forbidden_tools: vec!["read_file".to_owned()],
                permission_policy: PermissionPolicy::ExistingRuntimePolicy,
                output_contract: OutputContract {
                    description: "done".to_owned(),
                },
                output_style: OutputStyle::UserFacing,
            },
            rationale: String::new(),
            diagnostics: Vec::new(),
        };

        let mut tools = BTreeSet::new();
        tools.insert("read_file".to_owned());
        let error = validate_agent_draft(&draft, &tools).unwrap_err();

        assert!(error.contains("conflicting"));
        draft.spec.forbidden_tools.clear();
        validate_agent_draft(&draft, &tools).unwrap();
    }
}
