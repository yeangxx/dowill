use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementAnalysisInput {
    pub request: RequirementRequestContext,
    pub run_context: RequirementRunContext,
    pub baseline: RequirementBaselineContext,
    pub workspace_context: RequirementWorkspaceContext,
    pub tool_context: RequirementToolContext,
    pub policy_hints: RequirementPolicyHints,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementAnalysisRequest {
    pub input: RequirementAnalysisInput,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementAnalysisInputPacket {
    #[serde(default = "default_requirement_input_schema_version")]
    pub schema_version: u16,
    pub input: RequirementAnalysisInput,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model_input_json: String,
    #[serde(default)]
    pub packet_size: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub truncated_fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data_trust_summary: Vec<String>,
}

const fn default_requirement_input_schema_version() -> u16 {
    1
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementRequestContext {
    pub raw_text: String,
    pub locale: String,
    pub turn_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<RequirementAttachmentSummary>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementAttachmentSummary {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub kind: String,
    pub size: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementRunContext {
    pub run_mode: String,
    pub permission_mode: String,
    pub has_active_plan: bool,
    pub has_pending_approval: bool,
    pub is_continuation: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_summary: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementBaselineContext {
    pub primary_goal: String,
    pub target_kind: String,
    pub target_description: String,
    pub next_action: String,
    pub confidence: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementWorkspaceContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known_stack: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub available_project_metadata: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_files: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementToolContext {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub available_tools: Vec<RequirementToolSummary>,
    pub dynamic_tool_creation_enabled: bool,
    pub permissions_mode: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementToolSummary {
    pub name: String,
    pub permission: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capability_tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementPolicyHints {
    pub clarification_rule: String,
    pub planning_rule: String,
    pub discoverable_targets_do_not_clarify: bool,
    pub soft_preferences_go_to_assumptions: bool,
}

impl Default for RequirementPolicyHints {
    fn default() -> Self {
        Self {
            clarification_rule:
                "only hard_missing, contradiction, or high_risk can require clarification"
                    .to_owned(),
            planning_rule:
                "plan visibility is decided by complexity, risk, persistent effects, and acceptance needs; run mode alone does not force a visible plan"
                    .to_owned(),
            discoverable_targets_do_not_clarify: true,
            soft_preferences_go_to_assumptions: true,
        }
    }
}
