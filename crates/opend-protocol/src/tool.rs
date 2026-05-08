use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ChangeId, SessionId, ToolCallId};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionLevel {
    Read,
    Write,
    Execute,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters_schema: Value,
    pub permission_level: PermissionLevel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeneratedToolsLoadMode {
    #[default]
    Manual,
    ValidatedOnly,
    AutoLowRisk,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeneratedToolRiskLevel {
    #[default]
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeneratedToolKind {
    #[default]
    Temporary,
    Persistent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeneratedToolSourceType {
    BuiltIn,
    #[default]
    Generated,
    External,
    Adapter,
    Wrapper,
    Integration,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolAcquisitionStrategy {
    DirectReuse,
    AdapterWrapper,
    ExtendExistingTool,
    RegisterExternalIntegration,
    ForkIntegrateExistingProject,
    #[default]
    BuildFromScratch,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeneratedToolManifest {
    pub name: String,
    pub version: String,
    pub description: String,
    pub category: String,
    pub risk_level: GeneratedToolRiskLevel,
    pub entrypoint: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub input_schema: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub output_schema: Value,
    #[serde(default)]
    pub permissions: Vec<String>,
    pub runtime: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub tool_kind: GeneratedToolKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub source_type: GeneratedToolSourceType,
    pub acquisition_strategy: ToolAcquisitionStrategy,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeneratedToolStatus {
    #[default]
    Draft,
    Validated,
    Installed,
    Failed,
    Quarantined,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeneratedToolValidationStatus {
    #[default]
    Pending,
    Passed,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeneratedToolInstallStatus {
    #[default]
    Pending,
    Registered,
    Skipped,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeneratedToolMetadata {
    pub created_by: String,
    pub created_from_task: String,
    pub generated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub status: GeneratedToolStatus,
    pub validation_status: GeneratedToolValidationStatus,
    pub install_status: GeneratedToolInstallStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub based_on_candidate: Option<ToolDiscoveryCandidate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery_report_ref: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GeneratedToolTestCase {
    pub name: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub input: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub expected_shape: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GeneratedToolTests {
    #[serde(default)]
    pub smoke_tests: Vec<GeneratedToolTestCase>,
    #[serde(default)]
    pub example_inputs: Vec<Value>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub expected_shape: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ValidationReport {
    pub passed: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub blocking_issues: Vec<String>,
    pub validation_time: DateTime<Utc>,
    pub tool_name: String,
    pub version: String,
    #[serde(default)]
    pub duplicate_candidates: Vec<String>,
    #[serde(default)]
    pub risk_notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupReport {
    pub scanned_count: usize,
    pub deleted_count: usize,
    pub skipped_count: usize,
    #[serde(default)]
    pub deleted_paths: Vec<String>,
    #[serde(default)]
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolProposal {
    pub reason: String,
    pub expected_benefit: String,
    pub why_existing_tools_are_insufficient: String,
    pub expected_reusability: String,
    pub estimated_risk: GeneratedToolRiskLevel,
    pub proposed_category: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolDiscoverySource {
    BuiltIn,
    Generated,
    Mcp,
    Sdk,
    Github,
    #[default]
    External,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolDiscoveryCandidateType {
    Tool,
    #[default]
    Library,
    Sdk,
    McpServer,
    Integration,
    Project,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolDiscoveryCandidate {
    pub name: String,
    pub source: ToolDiscoverySource,
    #[serde(rename = "type")]
    pub candidate_type: ToolDiscoveryCandidateType,
    pub description: String,
    pub integration_method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    pub maintenance_signal: String,
    pub fit_score: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReuseRecommendedAction {
    DirectReuse,
    AdapterWrapper,
    ExtendExistingTool,
    RegisterExternalIntegration,
    ForkIntegrateExistingProject,
    #[default]
    BuildFromScratch,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReuseDecisionReport {
    pub need_new_tool: bool,
    pub recommended_action: ReuseRecommendedAction,
    #[serde(default)]
    pub candidates: Vec<ToolDiscoveryCandidate>,
    pub decision_reason: String,
    pub integration_cost: String,
    pub maintenance_tradeoff: String,
    #[serde(default)]
    pub risk_notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CapabilityGapReport {
    pub can_solve_with_existing_tools: bool,
    pub need_new_tool: bool,
    pub gap_reason: String,
    pub recommended_strategy: ReuseRecommendedAction,
    pub suggested_category: String,
    pub confidence: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: ToolCallId,
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolContext {
    pub session_id: SessionId,
    pub project_root: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolResult {
    pub success: bool,
    #[serde(default)]
    pub output: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub metadata: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<CommandOutput>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_changes: Vec<FileChange>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub id: ChangeId,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MutationOperation {
    Write {
        content: String,
    },
    Replace {
        old_text: String,
        new_text: String,
        #[serde(default)]
        replace_all: bool,
    },
    Patch {
        patch: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutationApplyRequest {
    pub path: String,
    pub mutation: MutationOperation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_lines: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutationPreview {
    pub path: String,
    pub changed: bool,
    pub before_hash: String,
    pub after_hash: String,
    pub diff: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutationApplyResult {
    pub output: String,
    pub preview: MutationPreview,
    pub file_change: FileChange,
}

impl ToolResult {
    pub fn ok(output: impl Into<String>) -> Self {
        Self {
            success: true,
            output: output.into(),
            error: None,
            metadata: Value::Null,
            command: None,
            file_changes: Vec::new(),
        }
    }

    pub fn fail(error: impl Into<String>) -> Self {
        Self {
            success: false,
            output: String::new(),
            error: Some(error.into()),
            metadata: Value::Null,
            command: None,
            file_changes: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn generated_tool_manifest_has_stable_json_shape() {
        let now = Utc::now();
        let manifest = GeneratedToolManifest {
            name: "json_shape".to_owned(),
            version: "0.1.0".to_owned(),
            description: "Inspect JSON shape".to_owned(),
            category: "data_processing".to_owned(),
            risk_level: GeneratedToolRiskLevel::Low,
            entrypoint: "index.js".to_owned(),
            input_schema: json!({"type": "object"}),
            output_schema: json!({"type": "object"}),
            permissions: vec!["read".to_owned()],
            runtime: "node-json-rpc".to_owned(),
            created_at: now,
            updated_at: now,
            tool_kind: GeneratedToolKind::Persistent,
            session_id: None,
            source_type: GeneratedToolSourceType::Generated,
            acquisition_strategy: ToolAcquisitionStrategy::BuildFromScratch,
        };

        let value = serde_json::to_value(&manifest).unwrap();
        assert_eq!(value["risk_level"], "low");
        assert_eq!(value["tool_kind"], "persistent");
        assert_eq!(value["source_type"], "generated");
        assert_eq!(value["acquisition_strategy"], "build_from_scratch");
    }

    #[test]
    fn generated_tools_load_mode_defaults_to_manual() {
        let mode: GeneratedToolsLoadMode = serde_json::from_value(json!(null)).unwrap_or_default();
        assert_eq!(mode, GeneratedToolsLoadMode::Manual);
    }
}
