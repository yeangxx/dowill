//! Structured requirement analysis contract.
//!
//! This module owns the typed report shape and safe fallback reports. It
//! intentionally does not parse natural-language user text or infer routing from
//! compatibility task fields. Semantic classification belongs to the
//! model-backed Requirement Analysis skill and is validated by policy before
//! runtime use.

use crate::{TaskCompilation, TaskConstraintKind, TaskTargetKind};
use serde::{Deserialize, Serialize};

const BASELINE_ANALYSIS_MAX_CONFIDENCE: f32 = 0.35;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementWorkKind {
    #[default]
    Answer,
    Inspect,
    Diagnose,
    ModifyWorkspace,
    GenerateArtifact,
    ResearchExternal,
    ExtendCapability,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementTargetKind {
    Code,
    File,
    Document,
    Image,
    Video,
    Audio,
    ExternalCapability,
    Concept,
    Project,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementArtifactKind {
    Document,
    Image,
    Video,
    Audio,
    File,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementFreshness {
    #[default]
    None,
    Current,
    Latest,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementAuthority {
    #[default]
    None,
    Official,
    PublicSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementRiskTag {
    Read,
    Write,
    Execute,
    Network,
    Plugin,
    Secret,
    PublicSurface,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClarificationDecisionKind {
    #[default]
    None,
    HardMissing,
    Contradiction,
    HighRisk,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementClarificationDecision {
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub kind: ClarificationDecisionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanningVisibility {
    #[default]
    None,
    Internal,
    UserVisible,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanningComplexity {
    Trivial,
    #[default]
    Low,
    Medium,
    High,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanningRisk {
    #[default]
    Low,
    Medium,
    High,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementPlanningDecision {
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub visibility: PlanningVisibility,
    #[serde(default)]
    pub complexity: PlanningComplexity,
    #[serde(default)]
    pub risk: PlanningRisk,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigurationInteraction {
    #[default]
    None,
    InlineOptional,
    Blocking,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionItemImportance {
    HardMissing,
    #[default]
    OptionalPreference,
    CompatibilityDecision,
    SafetyDecision,
    EnvironmentDecision,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionItemResolution {
    FixedOptions,
    #[default]
    InferDefault,
    InspectWorkspace,
    OfficialLookup,
    AskUser,
    ModelReasoning,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionItemAuthority {
    #[default]
    None,
    Official,
    Workspace,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementDecisionItem {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub importance: DecisionItemImportance,
    #[serde(default)]
    pub resolution: DecisionItemResolution,
    #[serde(default)]
    pub required_before_execution: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_strategy: Option<String>,
    #[serde(default)]
    pub requires_fresh_info: bool,
    #[serde(default)]
    pub authority_requirement: DecisionItemAuthority,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementConfigurationDecision {
    #[serde(default)]
    pub required_before_execution: bool,
    #[serde(default)]
    pub interaction: ConfigurationInteraction,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<RequirementDecisionItem>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequirementAnalysisReport {
    #[serde(default = "default_schema_version")]
    pub schema_version: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_summary: Option<String>,
    #[serde(default)]
    pub action_required: bool,
    #[serde(default)]
    pub no_modification_requested: bool,
    #[serde(default)]
    pub work_kind: RequirementWorkKind,
    #[serde(default)]
    pub depends_on_prior_context: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior_context_reference: Option<String>,
    #[serde(default)]
    pub target_kind: RequirementTargetKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_kind: Option<RequirementArtifactKind>,
    #[serde(default)]
    pub freshness_requirement: RequirementFreshness,
    #[serde(default)]
    pub authority_requirement: RequirementAuthority,
    #[serde(default)]
    pub external_research_required: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capability_requirements: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbidden_capability_tags: Vec<String>,
    #[serde(default)]
    pub capability_gap: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability_gap_reason: Option<String>,
    #[serde(default)]
    pub skill_draft_required: bool,
    #[serde(default)]
    pub tool_draft_required: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub risk_tags: Vec<RequirementRiskTag>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_information: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clarification: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clarification_decision: Option<RequirementClarificationDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_clarification: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clarification_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_plan: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planning_decision: Option<RequirementPlanningDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration_decision: Option<RequirementConfigurationDecision>,
    #[serde(default)]
    pub discovery_first: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub discovery_targets: Vec<String>,
    #[serde(default)]
    pub confidence: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contradictions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
}

fn default_schema_version() -> u16 {
    1
}

impl RequirementAnalysisReport {
    pub(crate) fn deterministic(user_request: &str, baseline: Option<&TaskCompilation>) -> Self {
        match baseline {
            Some(task) => Self::from_task_compilation(user_request, task),
            None => Self::unknown_baseline(user_request),
        }
    }

    pub(crate) fn from_task_compilation(user_request: &str, task: &TaskCompilation) -> Self {
        let no_modification_requested = task
            .constraints
            .iter()
            .any(|constraint| constraint.kind == TaskConstraintKind::NoModification);

        Self {
            schema_version: default_schema_version(),
            request_summary: Some(user_request.chars().take(160).collect()),
            action_required: false,
            no_modification_requested,
            work_kind: RequirementWorkKind::Answer,
            depends_on_prior_context: false,
            prior_context_reference: None,
            target_kind: RequirementTargetKind::Unknown,
            target_refs: Vec::new(),
            artifact_kind: None,
            freshness_requirement: RequirementFreshness::None,
            authority_requirement: RequirementAuthority::None,
            external_research_required: false,
            capability_requirements: Vec::new(),
            forbidden_capability_tags: Vec::new(),
            capability_gap: false,
            capability_gap_reason: None,
            skill_draft_required: false,
            tool_draft_required: false,
            risk_tags: Vec::new(),
            missing_information: task
                .missing_context
                .iter()
                .map(|missing| missing.description.clone())
                .collect(),
            clarification: None,
            clarification_decision: None,
            needs_clarification: None,
            clarification_reason: None,
            needs_plan: None,
            plan_reason: None,
            planning_decision: None,
            configuration_decision: None,
            discovery_first: false,
            assumptions: Vec::new(),
            discovery_targets: Vec::new(),
            confidence: task.confidence.min(BASELINE_ANALYSIS_MAX_CONFIDENCE),
            evidence: task
                .evidence
                .iter()
                .map(|evidence| evidence.rule.clone())
                .collect(),
            contradictions: Vec::new(),
            fallback_reason: Some("safe fallback without requirement analysis".to_owned()),
        }
    }

    fn unknown_baseline(user_request: &str) -> Self {
        Self {
            schema_version: default_schema_version(),
            request_summary: Some(user_request.chars().take(160).collect()),
            action_required: false,
            no_modification_requested: false,
            work_kind: RequirementWorkKind::Answer,
            depends_on_prior_context: false,
            prior_context_reference: None,
            target_kind: RequirementTargetKind::Unknown,
            target_refs: Vec::new(),
            artifact_kind: None,
            freshness_requirement: RequirementFreshness::None,
            authority_requirement: RequirementAuthority::None,
            external_research_required: false,
            capability_requirements: Vec::new(),
            forbidden_capability_tags: Vec::new(),
            capability_gap: false,
            capability_gap_reason: None,
            skill_draft_required: false,
            tool_draft_required: false,
            risk_tags: Vec::new(),
            missing_information: Vec::new(),
            clarification: None,
            clarification_decision: None,
            needs_clarification: None,
            clarification_reason: None,
            needs_plan: None,
            plan_reason: None,
            planning_decision: None,
            configuration_decision: None,
            discovery_first: false,
            assumptions: Vec::new(),
            discovery_targets: Vec::new(),
            confidence: 0.25,
            evidence: vec!["baseline.no_semantic_analysis".to_owned()],
            contradictions: Vec::new(),
            fallback_reason: Some("no task-compilation baseline".to_owned()),
        }
    }
}

pub(crate) fn requirement_target_from_task_target(kind: TaskTargetKind) -> RequirementTargetKind {
    match kind {
        TaskTargetKind::Code => RequirementTargetKind::Code,
        TaskTargetKind::File => RequirementTargetKind::File,
        TaskTargetKind::Document => RequirementTargetKind::Document,
        TaskTargetKind::Image => RequirementTargetKind::Image,
        TaskTargetKind::ExternalCapability => RequirementTargetKind::ExternalCapability,
        TaskTargetKind::Concept => RequirementTargetKind::Concept,
        TaskTargetKind::Project => RequirementTargetKind::Project,
        TaskTargetKind::Unknown => RequirementTargetKind::Unknown,
    }
}

pub(crate) fn task_target_from_requirement(kind: RequirementTargetKind) -> TaskTargetKind {
    match kind {
        RequirementTargetKind::Code => TaskTargetKind::Code,
        RequirementTargetKind::File => TaskTargetKind::File,
        RequirementTargetKind::Document => TaskTargetKind::Document,
        RequirementTargetKind::Image => TaskTargetKind::Image,
        RequirementTargetKind::ExternalCapability
        | RequirementTargetKind::Video
        | RequirementTargetKind::Audio => TaskTargetKind::ExternalCapability,
        RequirementTargetKind::Concept => TaskTargetKind::Concept,
        RequirementTargetKind::Project => TaskTargetKind::Project,
        RequirementTargetKind::Unknown => TaskTargetKind::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        DoneWhen, MissingContext, NextAction, NextActionKind, PrimaryGoal, TaskCompilationEvidence,
        TaskConstraint, TaskTarget,
    };

    fn task(
        primary_goal: PrimaryGoal,
        target_kind: TaskTargetKind,
        next_action_kind: NextActionKind,
    ) -> TaskCompilation {
        TaskCompilation {
            primary_goal,
            target: TaskTarget {
                kind: target_kind,
                description: "test target".to_owned(),
            },
            constraints: Vec::new(),
            missing_context: Vec::new(),
            evidence_requirements: Vec::new(),
            next_action: NextAction {
                kind: next_action_kind,
                description: "test action".to_owned(),
            },
            allow_dynamic_tool: false,
            done_when: DoneWhen {
                description: "test done".to_owned(),
            },
            confidence: 0.95,
            evidence: vec![TaskCompilationEvidence {
                rule: "test.baseline".to_owned(),
                excerpt: "test".to_owned(),
            }],
        }
    }

    #[test]
    fn fallback_report_preserves_no_modification_without_routing() {
        let mut task = task(
            PrimaryGoal::Understand,
            TaskTargetKind::Project,
            NextActionKind::Diagnose,
        );
        task.constraints.push(TaskConstraint {
            kind: TaskConstraintKind::NoModification,
            description: "read only".to_owned(),
        });

        let report = RequirementAnalysisReport::deterministic(
            "opaque user text that is not parsed",
            Some(&task),
        );

        assert_eq!(report.work_kind, RequirementWorkKind::Answer);
        assert_eq!(report.target_kind, RequirementTargetKind::Unknown);
        assert!(report.no_modification_requested);
        assert!(report.forbidden_capability_tags.is_empty());
        assert!(report.risk_tags.is_empty());
    }

    #[test]
    fn fallback_report_does_not_infer_artifact_generation_from_task_target() {
        let task = task(
            PrimaryGoal::Modify,
            TaskTargetKind::Image,
            NextActionKind::ModifyWorkspace,
        );

        let report = RequirementAnalysisReport::deterministic("opaque user text", Some(&task));

        assert_eq!(report.work_kind, RequirementWorkKind::Answer);
        assert_eq!(report.target_kind, RequirementTargetKind::Unknown);
        assert_eq!(report.artifact_kind, None);
        assert!(report.capability_requirements.is_empty());
        assert!(!report.capability_gap);
        assert!(!report.skill_draft_required);
        assert!(!report.tool_draft_required);
    }

    #[test]
    fn fallback_report_does_not_infer_capability_gap_from_task_target() {
        let task = task(
            PrimaryGoal::Extend,
            TaskTargetKind::ExternalCapability,
            NextActionKind::ResearchCapabilityGap,
        );

        let report = RequirementAnalysisReport::deterministic("opaque user text", Some(&task));

        assert_eq!(report.work_kind, RequirementWorkKind::Answer);
        assert_eq!(report.target_kind, RequirementTargetKind::Unknown);
        assert!(!report.capability_gap);
        assert!(report.capability_requirements.is_empty());
    }

    #[test]
    fn fallback_report_carries_missing_context_without_routing() {
        let mut task = task(
            PrimaryGoal::Modify,
            TaskTargetKind::Unknown,
            NextActionKind::AskClarification,
        );
        task.missing_context.push(MissingContext {
            description: "target missing".to_owned(),
        });

        let report = RequirementAnalysisReport::deterministic("opaque user text", Some(&task));

        assert_eq!(report.work_kind, RequirementWorkKind::Answer);
        assert_eq!(report.target_kind, RequirementTargetKind::Unknown);
        assert_eq!(report.missing_information, vec!["target missing"]);
        assert!(!report.action_required);
    }

    #[test]
    fn no_baseline_does_not_semantically_classify_user_text() {
        let report = RequirementAnalysisReport::deterministic(
            "generate image and create a new external API tool",
            None,
        );

        assert_eq!(report.work_kind, RequirementWorkKind::Answer);
        assert_eq!(report.target_kind, RequirementTargetKind::Unknown);
        assert!(!report.capability_gap);
        assert!(!report.external_research_required);
        assert!(report.confidence < 0.3);
    }
}
