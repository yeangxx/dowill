//! Structured capability gap research for safe fallback behavior.

use crate::{CapabilityRuntimeConfig, FileCapabilityRegistry, PrimaryGoal, TaskCompilation};
use opend_protocol::EngineActionDefinition;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportStatus {
    Supported,
    PartiallySupported,
    MissingTool,
    MissingConnector,
    MissingCredential,
    BlockedByPolicy,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityOptionType {
    ExistingTool,
    ToolDraft,
    Connector,
    ManualFallback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchRiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityOption {
    pub name: String,
    pub option_type: CapabilityOptionType,
    pub description: String,
    pub required_permissions: Vec<String>,
    pub setup_steps: Vec<String>,
    pub risk_level: ResearchRiskLevel,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityResearchResult {
    pub required_capability: String,
    pub current_support: SupportStatus,
    pub available_options: Vec<CapabilityOption>,
    pub recommended_next_step: String,
    pub can_continue_without_tool: bool,
    pub fallback_artifact: Option<String>,
    pub risks: Vec<String>,
}

pub struct CapabilityResearchInput<'a> {
    pub task: &'a TaskCompilation,
    pub tools: &'a [EngineActionDefinition],
    pub registry: &'a FileCapabilityRegistry,
    pub config: &'a CapabilityRuntimeConfig,
}

pub fn research_capability_gap(input: CapabilityResearchInput<'_>) -> CapabilityResearchResult {
    let target = input.task.target.description.to_ascii_lowercase();
    let tool_names = input
        .tools
        .iter()
        .map(|tool| tool.name.to_ascii_lowercase())
        .collect::<Vec<_>>();
    if input.task.primary_goal != PrimaryGoal::Extend {
        return CapabilityResearchResult {
            required_capability: "none".to_owned(),
            current_support: SupportStatus::Supported,
            available_options: existing_tool_options(input.tools),
            recommended_next_step:
                "Use existing task flow; dynamic capability creation is not needed.".to_owned(),
            can_continue_without_tool: true,
            fallback_artifact: None,
            risks: Vec::new(),
        };
    }

    if target.contains("credential") || target.contains("api key") || target.contains("密钥") {
        return missing_credential_result(input.config.max_tool_drafts_per_run > 0);
    }
    if target.contains("connector") || target.contains("外部系统") {
        return missing_connector_result(input.config.max_tool_drafts_per_run > 0);
    }
    let video_requested = target.contains("video")
        || target.contains("视频")
        || input.task.evidence.iter().any(|evidence| {
            evidence.excerpt.contains("视频") || evidence.excerpt.contains("video")
        });
    if video_requested && !tool_names.iter().any(|name| name.contains("video")) {
        return missing_video_result(input.config.max_tool_drafts_per_run > 0);
    }
    if input.registry.active_candidates().is_empty() && input.tools.is_empty() {
        return CapabilityResearchResult {
            required_capability: "unknown_external_capability".to_owned(),
            current_support: SupportStatus::Unknown,
            available_options: vec![manual_fallback_option()],
            recommended_next_step:
                "Ask for clarification or provide a fallback artifact without claiming execution."
                    .to_owned(),
            can_continue_without_tool: true,
            fallback_artifact: Some("capability gap report".to_owned()),
            risks: vec!["Cannot verify capability availability from current registry.".to_owned()],
        };
    }

    CapabilityResearchResult {
        required_capability: "external_capability".to_owned(),
        current_support: SupportStatus::MissingTool,
        available_options: options_with_tool_draft(
            input.config.max_tool_drafts_per_run > 0,
            "external capability tool draft",
            "Create a reviewed draft for the missing external capability.",
        ),
        recommended_next_step:
            "Produce a capability gap report and wait for user approval before creating a draft."
                .to_owned(),
        can_continue_without_tool: true,
        fallback_artifact: Some("capability gap report".to_owned()),
        risks: vec!["External capability may require credentials or network access.".to_owned()],
    }
}

fn missing_video_result(allow_tool_draft: bool) -> CapabilityResearchResult {
    CapabilityResearchResult {
        required_capability: "video_generation".to_owned(),
        current_support: SupportStatus::MissingTool,
        available_options: options_with_tool_draft(
            allow_tool_draft,
            "video generation tool draft",
            "Draft a candidate video-generation connector or local pipeline for user review.",
        ),
        recommended_next_step:
            "Return storyboard, shot prompts, asset list, and setup options instead of claiming a video file was generated."
                .to_owned(),
        can_continue_without_tool: true,
        fallback_artifact: Some("storyboard and shot prompt plan".to_owned()),
        risks: vec![
            "Video generation usually needs network access, credentials, and file writes.".to_owned(),
        ],
    }
}

fn missing_connector_result(allow_tool_draft: bool) -> CapabilityResearchResult {
    CapabilityResearchResult {
        required_capability: "external_connector".to_owned(),
        current_support: SupportStatus::MissingConnector,
        available_options: options_with_tool_draft(
            allow_tool_draft,
            "connector draft",
            "Draft connector requirements and permission boundaries for user review.",
        ),
        recommended_next_step: "Explain the missing connector and ask for setup approval."
            .to_owned(),
        can_continue_without_tool: false,
        fallback_artifact: None,
        risks: vec!["Connector setup may require credentials and write access.".to_owned()],
    }
}

fn missing_credential_result(allow_tool_draft: bool) -> CapabilityResearchResult {
    CapabilityResearchResult {
        required_capability: "credential".to_owned(),
        current_support: SupportStatus::MissingCredential,
        available_options: options_with_tool_draft(
            allow_tool_draft,
            "credential-aware tool draft",
            "Draft a tool that declares required credential names without storing secret values.",
        ),
        recommended_next_step: "Request credential setup through the existing credential flow."
            .to_owned(),
        can_continue_without_tool: false,
        fallback_artifact: None,
        risks: vec!["Never include secret values in research output or drafts.".to_owned()],
    }
}

fn options_with_tool_draft(
    allow_tool_draft: bool,
    tool_draft_name: &str,
    description: &str,
) -> Vec<CapabilityOption> {
    let mut options = vec![manual_fallback_option()];
    if allow_tool_draft {
        options.push(CapabilityOption {
            name: tool_draft_name.to_owned(),
            option_type: CapabilityOptionType::ToolDraft,
            description: description.to_owned(),
            required_permissions: vec!["user_approval".to_owned(), "sandbox_test".to_owned()],
            setup_steps: vec![
                "Create draft files under the capability draft directory.".to_owned(),
                "Run static validation and sandbox test before promotion.".to_owned(),
            ],
            risk_level: ResearchRiskLevel::Medium,
        });
    }
    options
}

fn manual_fallback_option() -> CapabilityOption {
    CapabilityOption {
        name: "manual fallback artifact".to_owned(),
        option_type: CapabilityOptionType::ManualFallback,
        description: "Provide a useful artifact without claiming real external execution."
            .to_owned(),
        required_permissions: Vec::new(),
        setup_steps: Vec::new(),
        risk_level: ResearchRiskLevel::Low,
    }
}

fn existing_tool_options(tools: &[EngineActionDefinition]) -> Vec<CapabilityOption> {
    tools
        .iter()
        .map(|tool| CapabilityOption {
            name: tool.name.clone(),
            option_type: CapabilityOptionType::ExistingTool,
            description: tool.description.clone(),
            required_permissions: vec![format!("{:?}", tool.permission_level)],
            setup_steps: Vec::new(),
            risk_level: ResearchRiskLevel::Low,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compile_task, CapabilityRuntimeConfig};

    fn extend_task(description: &str) -> TaskCompilation {
        let mut task = compile_task(description);
        task.primary_goal = PrimaryGoal::Extend;
        task.target.kind = crate::TaskTargetKind::ExternalCapability;
        task.target.description = description.to_owned();
        task
    }

    #[test]
    fn capability_research_reports_missing_video_tool_with_fallback() {
        let task = extend_task("missing video generation capability");
        let config = CapabilityRuntimeConfig {
            max_tool_drafts_per_run: 1,
            ..CapabilityRuntimeConfig::default()
        };
        let registry = FileCapabilityRegistry::from_report(Default::default());

        let result = research_capability_gap(CapabilityResearchInput {
            task: &task,
            tools: &[],
            registry: &registry,
            config: &config,
        });

        assert_eq!(result.current_support, SupportStatus::MissingTool);
        assert_eq!(result.required_capability, "video_generation");
        assert!(result.can_continue_without_tool);
        assert!(result.fallback_artifact.is_some());
        assert!(result
            .available_options
            .iter()
            .any(|option| option.option_type == CapabilityOptionType::ToolDraft));
    }

    #[test]
    fn capability_research_does_not_offer_draft_when_limit_disabled() {
        let task = extend_task("missing video generation capability");
        let registry = FileCapabilityRegistry::from_report(Default::default());

        let result = research_capability_gap(CapabilityResearchInput {
            task: &task,
            tools: &[],
            registry: &registry,
            config: &CapabilityRuntimeConfig::default(),
        });

        assert!(!result
            .available_options
            .iter()
            .any(|option| option.option_type == CapabilityOptionType::ToolDraft));
    }

    #[test]
    fn capability_research_non_extend_uses_existing_flow() {
        let task = compile_task("unicode task");
        let registry = FileCapabilityRegistry::from_report(Default::default());

        let result = research_capability_gap(CapabilityResearchInput {
            task: &task,
            tools: &[],
            registry: &registry,
            config: &CapabilityRuntimeConfig::default(),
        });

        assert_eq!(result.current_support, SupportStatus::Supported);
        assert_eq!(result.required_capability, "none");
    }
}
