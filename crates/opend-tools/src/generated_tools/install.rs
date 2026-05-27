use super::{
    read_manifest, write_entrypoint, write_manifest, write_metadata, write_tests,
    CapabilityGapAnalyzer, DynamicToolPolicy, DynamicToolRegistry, ReuseAnalyzer,
    ToolDiscoveryEngine,
};
use crate::ToolsResult;
use chrono::Utc;
use opend_protocol::{
    EngineActionDefinition, GeneratedToolInstallStatus, GeneratedToolKind, GeneratedToolManifest,
    GeneratedToolMetadata, GeneratedToolRiskLevel, GeneratedToolSourceType, GeneratedToolStatus,
    GeneratedToolTests, GeneratedToolValidationStatus, ReuseDecisionReport, ReuseRecommendedAction,
    ToolAcquisitionStrategy, ToolProposal, ValidationReport,
};
use serde_json::{json, Value};

#[derive(Clone, Debug)]
pub struct ToolFactoryInstallRequest {
    pub task_description: String,
    pub proposal: ToolProposal,
    pub confirmed_capability_gap: bool,
    pub tool_kind: GeneratedToolKind,
    pub session_id: Option<String>,
    pub tool_name: String,
    pub version: String,
    pub source_code: String,
    pub entrypoint: String,
    pub input_schema: Value,
    pub output_schema: Value,
}

#[derive(Clone, Debug)]
pub struct ToolFactoryInstallResult {
    pub reuse: ReuseDecisionReport,
    pub validation: Option<ValidationReport>,
    pub manifest: Option<GeneratedToolManifest>,
    pub registered: bool,
}

pub struct ToolFactory<'a> {
    pub registry: &'a mut DynamicToolRegistry,
    pub policy: DynamicToolPolicy,
    pub available_tools: Vec<EngineActionDefinition>,
}

impl<'a> ToolFactory<'a> {
    pub fn install(
        &mut self,
        request: ToolFactoryInstallRequest,
    ) -> ToolsResult<ToolFactoryInstallResult> {
        if !self.policy.can_create_kind(request.tool_kind) {
            return Ok(ToolFactoryInstallResult {
                reuse: ReuseDecisionReport {
                    need_new_tool: true,
                    recommended_action: ReuseRecommendedAction::BuildFromScratch,
                    candidates: Vec::new(),
                    decision_reason: "dynamic tool creation or requested tool kind is disabled"
                        .to_owned(),
                    integration_cost: "blocked".to_owned(),
                    maintenance_tradeoff: "no tool was created".to_owned(),
                    risk_notes: vec!["settings policy blocked creation".to_owned()],
                },
                validation: None,
                manifest: None,
                registered: false,
            });
        }

        let discovery =
            ToolDiscoveryEngine::new(self.available_tools.clone(), Vec::new(), Vec::new());
        let candidates = discovery.discover(&request.task_description);
        let reuse = ReuseAnalyzer::new().analyze(&request.task_description, candidates.clone());
        let gap = CapabilityGapAnalyzer.analyze(
            &self.available_tools,
            &candidates,
            &reuse,
            request.confirmed_capability_gap,
            request.proposal.proposed_category.as_str(),
        );
        if !gap.need_new_tool
            || matches!(
                reuse.recommended_action,
                ReuseRecommendedAction::DirectReuse
                    | ReuseRecommendedAction::RegisterExternalIntegration
                    | ReuseRecommendedAction::ForkIntegrateExistingProject
            )
        {
            return Ok(ToolFactoryInstallResult {
                reuse,
                validation: None,
                manifest: None,
                registered: false,
            });
        }

        let now = Utc::now();
        let source_type = match reuse.recommended_action {
            ReuseRecommendedAction::AdapterWrapper => GeneratedToolSourceType::Adapter,
            _ => GeneratedToolSourceType::Generated,
        };
        let acquisition_strategy = match reuse.recommended_action {
            ReuseRecommendedAction::AdapterWrapper => ToolAcquisitionStrategy::AdapterWrapper,
            ReuseRecommendedAction::ExtendExistingTool => {
                ToolAcquisitionStrategy::ExtendExistingTool
            }
            _ => ToolAcquisitionStrategy::BuildFromScratch,
        };
        let manifest = GeneratedToolManifest {
            name: request.tool_name.clone(),
            version: request.version.clone(),
            description: request.proposal.reason.clone(),
            category: request.proposal.proposed_category.clone(),
            risk_level: request.proposal.estimated_risk,
            entrypoint: request.entrypoint.clone(),
            input_schema: if request.input_schema.is_null() {
                json!({"type": "object"})
            } else {
                request.input_schema.clone()
            },
            output_schema: request.output_schema.clone(),
            permissions: vec!["read".to_owned()],
            runtime: "node-json-rpc".to_owned(),
            created_at: now,
            updated_at: now,
            tool_kind: request.tool_kind,
            session_id: request.session_id.clone(),
            source_type,
            acquisition_strategy,
        };
        if manifest.risk_level == GeneratedToolRiskLevel::Critical {
            return Ok(ToolFactoryInstallResult {
                reuse,
                validation: Some(ValidationReport {
                    passed: false,
                    warnings: Vec::new(),
                    blocking_issues: vec!["critical risk tools cannot be installed".to_owned()],
                    validation_time: now,
                    tool_name: manifest.name.clone(),
                    version: manifest.version.clone(),
                    duplicate_candidates: Vec::new(),
                    risk_notes: Vec::new(),
                }),
                manifest: Some(manifest),
                registered: false,
            });
        }
        let tool_dir = self.registry.workspace().tool_dir(
            manifest.tool_kind,
            &manifest.name,
            &manifest.version,
            manifest.session_id.as_deref(),
        )?;
        let mut metadata = GeneratedToolMetadata {
            created_by: "opend-agent".to_owned(),
            created_from_task: request.task_description.clone(),
            generated_at: now,
            session_id: request.session_id.clone(),
            status: GeneratedToolStatus::Draft,
            validation_status: GeneratedToolValidationStatus::Pending,
            install_status: GeneratedToolInstallStatus::Pending,
            based_on_candidate: reuse.candidates.first().cloned(),
            discovery_report_ref: None,
        };
        write_manifest(&tool_dir, &manifest)?;
        write_metadata(&tool_dir, &metadata)?;
        write_tests(&tool_dir, &GeneratedToolTests::default())?;
        write_entrypoint(&tool_dir, &manifest.entrypoint, &request.source_code)?;
        let validation = self.registry.register(&tool_dir)?;
        let registered = validation.passed && self.registry.get(&manifest.name).is_some();
        if registered {
            metadata.status = GeneratedToolStatus::Installed;
            metadata.validation_status = GeneratedToolValidationStatus::Passed;
            metadata.install_status = GeneratedToolInstallStatus::Registered;
        } else {
            metadata.status = GeneratedToolStatus::Failed;
            metadata.validation_status = GeneratedToolValidationStatus::Failed;
            metadata.install_status = GeneratedToolInstallStatus::Failed;
        }
        write_metadata(&tool_dir, &metadata)?;
        let manifest = read_manifest(&tool_dir).ok();
        Ok(ToolFactoryInstallResult {
            reuse,
            validation: Some(validation),
            manifest,
            registered,
        })
    }
}
