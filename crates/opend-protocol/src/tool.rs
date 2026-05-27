use chrono::{DateTime, Utc};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{json, Value};

use crate::{ChangeId, SessionId, ToolCallId};

fn is_false(value: &bool) -> bool {
    !*value
}

pub const ENGINE_RESULT_PROTOCOL_VERSION: u16 = 3;

pub mod capability_tag {
    pub const PROJECT_READ: &str = "project.read";
    pub const PROJECT_WRITE: &str = "project.write";
    pub const PROJECT_WRITE_PREVIEW: &str = "project.write.preview";
    pub const WEB_SEARCH: &str = "web.search";
    pub const WEB_SEARCH_UNAVAILABLE: &str = "web.search.unavailable";
    pub const WEB_FETCH: &str = "web.fetch";
    pub const WEB_FETCH_BROWSER: &str = "web.fetch.browser";
    pub const SEARCH_LOCAL: &str = "search.local";
    pub const COMMAND_EXECUTE: &str = "command.execute";
    pub const DATA_REFINE: &str = "data.refine";
    pub const DOCUMENT_READ: &str = "document.read";
    pub const DOCUMENT_GENERATE: &str = "document.generate";
    pub const IMAGE_GENERATE: &str = "image.generate";
    pub const VIDEO_GENERATE: &str = "video.generate";
    pub const AUDIO_GENERATE: &str = "audio.generate";
    pub const SESSION_MEMORY: &str = "session.memory";
    pub const PLUGIN_CALL: &str = "plugin.call";
    pub const TOOL_DYNAMIC_MANAGE: &str = "tool.dynamic.manage";
}

fn engine_result_protocol_version() -> u16 {
    ENGINE_RESULT_PROTOCOL_VERSION
}

fn artifact_created_at_default() -> DateTime<Utc> {
    Utc::now()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionLevel {
    Read,
    Write,
    Execute,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineActionVisibility {
    #[default]
    User,
    Summary,
    Debug,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineActionSideEffect {
    Read,
    Write,
    Execute,
    Network,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EngineActionDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub output_schema: Value,
    pub permission_level: PermissionLevel,
    pub visibility: EngineActionVisibility,
    pub side_effects: Vec<EngineActionSideEffect>,
    pub capability_tags: Vec<String>,
    pub engine_id: Option<String>,
}

impl EngineActionDefinition {
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        input_schema: Value,
        permission_level: PermissionLevel,
    ) -> Self {
        let side_effects = default_side_effects(&permission_level);
        Self {
            name: name.into(),
            description: description.into(),
            input_schema,
            output_schema: default_object_schema(),
            permission_level,
            visibility: EngineActionVisibility::User,
            side_effects,
            capability_tags: Vec::new(),
            engine_id: None,
        }
    }

    pub fn with_output_schema(mut self, output_schema: Value) -> Self {
        self.output_schema = output_schema;
        self
    }

    pub fn with_visibility(mut self, visibility: EngineActionVisibility) -> Self {
        self.visibility = visibility;
        self
    }

    pub fn with_side_effects(mut self, side_effects: Vec<EngineActionSideEffect>) -> Self {
        self.side_effects = side_effects;
        self
    }

    pub fn with_capability_tags<I, S>(mut self, capability_tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.capability_tags = capability_tags.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_engine_id(mut self, engine_id: impl Into<String>) -> Self {
        self.engine_id = Some(engine_id.into());
        self
    }
}

impl Serialize for EngineActionDefinition {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let side_effects = if self.side_effects.is_empty() {
            default_side_effects(&self.permission_level)
        } else {
            self.side_effects.clone()
        };
        let mut state = serializer.serialize_struct("EngineActionDefinition", 10)?;
        state.serialize_field("name", &self.name)?;
        state.serialize_field("description", &self.description)?;
        state.serialize_field("input_schema", &self.input_schema)?;
        state.serialize_field("output_schema", &self.output_schema)?;
        state.serialize_field("permission_level", &self.permission_level)?;
        state.serialize_field("visibility", &self.visibility)?;
        state.serialize_field("side_effects", &side_effects)?;
        state.serialize_field("capability_tags", &self.capability_tags)?;
        state.serialize_field("engine_id", &self.engine_id)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for EngineActionDefinition {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Wire {
            name: String,
            description: String,
            #[serde(alias = "input_schema", default = "default_object_schema")]
            input_schema: Value,
            #[serde(default = "default_object_schema")]
            output_schema: Value,
            permission_level: PermissionLevel,
            #[serde(default)]
            visibility: EngineActionVisibility,
            #[serde(default)]
            side_effects: Option<Vec<EngineActionSideEffect>>,
            #[serde(default)]
            capability_tags: Vec<String>,
            #[serde(default)]
            engine_id: Option<String>,
        }

        let wire = Wire::deserialize(deserializer)?;
        let side_effects = wire
            .side_effects
            .filter(|side_effects| !side_effects.is_empty())
            .unwrap_or_else(|| default_side_effects(&wire.permission_level));
        Ok(Self {
            name: wire.name,
            description: wire.description,
            input_schema: wire.input_schema,
            output_schema: wire.output_schema,
            permission_level: wire.permission_level,
            visibility: wire.visibility,
            side_effects,
            capability_tags: wire.capability_tags,
            engine_id: wire.engine_id,
        })
    }
}

fn default_object_schema() -> Value {
    json!({"type": "object"})
}

fn default_side_effects(permission_level: &PermissionLevel) -> Vec<EngineActionSideEffect> {
    match permission_level {
        PermissionLevel::Read => vec![EngineActionSideEffect::Read],
        PermissionLevel::Write => vec![EngineActionSideEffect::Write],
        PermissionLevel::Execute => vec![EngineActionSideEffect::Execute],
    }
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
    Disabled,
    Expired,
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
pub struct EngineCall {
    pub id: ToolCallId,
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineContext {
    pub session_id: SessionId,
    pub project_root: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineResultStatus {
    #[default]
    Ok,
    Error,
    Blocked,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EngineResultError {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub details: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRef {
    pub uri: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<String>,
    #[serde(default = "artifact_created_at_default")]
    pub created_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
}

impl ArtifactRef {
    pub fn new(
        uri: impl Into<String>,
        mime_type: impl Into<String>,
        size_bytes: u64,
        sha256: impl Into<String>,
        preview: Option<String>,
        origin: Option<String>,
        trust: Option<String>,
    ) -> Self {
        Self {
            uri: uri.into(),
            mime_type: mime_type.into(),
            size_bytes,
            sha256: sha256.into(),
            preview,
            origin,
            trust,
            created_at: Utc::now(),
            expires_at: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EngineArtifact {
    ArtifactRef {
        #[serde(flatten)]
        reference: ArtifactRef,
    },
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    Json {
        value: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    Command {
        output: CommandOutput,
    },
    FileChange {
        change: FileChange,
    },
    Diff {
        path: String,
        diff: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before_hash: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_hash: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diff_ref: Option<ArtifactRef>,
        #[serde(default, skip_serializing_if = "is_false")]
        diff_truncated: bool,
    },
    WebSource {
        source_id: String,
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default)]
        untrusted: bool,
    },
    Table {
        rows: Vec<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caption: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum EngineEffect {
    ReadPath {
        path: String,
    },
    WriteFile {
        change: FileChange,
    },
    ExecuteCommand {
        command: String,
        exit_code: Option<i32>,
        timed_out: bool,
    },
    Network {
        url: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EngineResult {
    #[serde(default = "engine_result_protocol_version")]
    pub protocol_version: u16,
    pub status: EngineResultStatus,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub data: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<EngineArtifact>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<EngineEffect>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub diagnostics: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<EngineResultError>,
}

impl Default for EngineResult {
    fn default() -> Self {
        Self {
            protocol_version: ENGINE_RESULT_PROTOCOL_VERSION,
            status: EngineResultStatus::default(),
            summary: String::new(),
            data: Value::Null,
            artifacts: Vec::new(),
            effects: Vec::new(),
            diagnostics: Value::Null,
            error: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandOutput {
    pub stdout: String,
    pub stderr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdout_ref: Option<ArtifactRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr_ref: Option<ArtifactRef>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_ref: Option<ArtifactRef>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub diff_truncated: bool,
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

impl EngineResult {
    pub fn ok(summary: impl Into<String>) -> Self {
        let summary = summary.into();
        let mut result = Self {
            protocol_version: ENGINE_RESULT_PROTOCOL_VERSION,
            status: EngineResultStatus::Ok,
            summary: summary.clone(),
            data: Value::Null,
            artifacts: Vec::new(),
            effects: Vec::new(),
            diagnostics: Value::Null,
            error: None,
        };
        if !summary.is_empty() {
            result.artifacts.push(EngineArtifact::Text {
                text: summary,
                label: Some("summary".to_owned()),
            });
        }
        result
    }

    pub fn fail(error: impl Into<String>) -> Self {
        let message = error.into();
        Self {
            protocol_version: ENGINE_RESULT_PROTOCOL_VERSION,
            status: EngineResultStatus::Error,
            summary: message.clone(),
            data: Value::Null,
            artifacts: Vec::new(),
            effects: Vec::new(),
            diagnostics: Value::Null,
            error: Some(EngineResultError {
                message,
                code: None,
                details: Value::Null,
            }),
        }
    }

    pub fn blocked(error: impl Into<String>) -> Self {
        let mut result = Self::fail(error);
        result.status = EngineResultStatus::Blocked;
        result
    }

    pub fn cancelled(error: impl Into<String>) -> Self {
        let mut result = Self::fail(error);
        result.status = EngineResultStatus::Cancelled;
        result
    }

    pub fn is_success(&self) -> bool {
        self.status == EngineResultStatus::Ok
    }

    pub fn is_failure(&self) -> bool {
        !self.is_success()
    }

    pub fn error_message(&self) -> Option<&str> {
        self.error.as_ref().map(|error| error.message.as_str())
    }

    pub fn output_text(&self) -> &str {
        self.text_artifact().unwrap_or(self.summary.as_str())
    }

    pub fn data_value(&self) -> &Value {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut Value {
        &mut self.data
    }

    pub fn with_error_code(mut self, code: impl Into<String>) -> Self {
        if let Some(error) = &mut self.error {
            error.code = Some(code.into());
        }
        self
    }

    pub fn with_error_details(mut self, details: Value) -> Self {
        if let Some(error) = &mut self.error {
            error.details = details;
        }
        self
    }

    pub fn set_error_message(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.status = EngineResultStatus::Error;
        self.summary = message.clone();
        self.error = Some(EngineResultError {
            message,
            code: self.error.as_ref().and_then(|error| error.code.clone()),
            details: self
                .error
                .as_ref()
                .map(|error| error.details.clone())
                .unwrap_or(Value::Null),
        });
    }

    pub fn with_data(mut self, data: Value) -> Self {
        self.data = data;
        self
    }

    pub fn with_diagnostics(mut self, diagnostics: Value) -> Self {
        self.diagnostics = diagnostics;
        self
    }

    pub fn with_artifact(mut self, artifact: EngineArtifact) -> Self {
        if self.summary.is_empty() {
            if let EngineArtifact::Text { text, .. } = &artifact {
                self.summary = text.clone();
            }
        }
        self.artifacts.push(artifact);
        self
    }

    pub fn with_effect(mut self, effect: EngineEffect) -> Self {
        self.effects.push(effect);
        self
    }

    pub fn with_command(mut self, command: CommandOutput) -> Self {
        self.artifacts
            .push(EngineArtifact::Command { output: command });
        self
    }

    pub fn with_file_change(mut self, change: FileChange) -> Self {
        self.artifacts.push(EngineArtifact::FileChange {
            change: change.clone(),
        });
        self.effects.push(EngineEffect::WriteFile { change });
        self
    }

    pub fn command_output(&self) -> Option<&CommandOutput> {
        self.artifacts.iter().find_map(|artifact| match artifact {
            EngineArtifact::Command { output } => Some(output),
            _ => None,
        })
    }

    pub fn file_changes(&self) -> Vec<&FileChange> {
        let effect_changes = self
            .effects
            .iter()
            .filter_map(|effect| match effect {
                EngineEffect::WriteFile { change } => Some(change),
                _ => None,
            })
            .collect::<Vec<_>>();
        if !effect_changes.is_empty() {
            return effect_changes;
        }
        self.artifacts
            .iter()
            .filter_map(|artifact| match artifact {
                EngineArtifact::FileChange { change } => Some(change),
                _ => None,
            })
            .collect()
    }

    pub fn text_artifact(&self) -> Option<&str> {
        self.artifacts.iter().find_map(|artifact| match artifact {
            EngineArtifact::Text { text, .. } if !text.trim().is_empty() => Some(text.as_str()),
            _ => None,
        })
    }

    pub fn model_observation(&self) -> String {
        if self.is_success() {
            self.text_artifact()
                .filter(|text| !text.trim().is_empty())
                .unwrap_or(self.summary.as_str())
                .to_owned()
        } else {
            let error = self.error_message().unwrap_or(self.summary.as_str());
            if let Some(text) = self.text_artifact().filter(|text| !text.trim().is_empty()) {
                format!("{text}\n\n{error}")
            } else {
                error.to_owned()
            }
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
