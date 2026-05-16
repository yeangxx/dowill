mod cleanup;
mod discovery;
mod draft;
mod gap;
mod install;
mod manifest;
mod path;
mod registry;
mod reuse;
mod runtime;
mod settings;
mod validation;
mod workspace;

pub use cleanup::*;
pub use discovery::*;
pub use draft::*;
pub use gap::*;
pub use install::*;
pub use manifest::*;
pub use path::*;
pub use registry::*;
pub use reuse::*;
pub use runtime::*;
pub use settings::*;
pub use validation::*;
pub use workspace::*;

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use opend_config::DynamicToolSettings;
    use opend_protocol::{
        EngineContext, GeneratedToolInstallStatus, GeneratedToolKind, GeneratedToolManifest,
        GeneratedToolMetadata, GeneratedToolRiskLevel, GeneratedToolSourceType,
        GeneratedToolStatus, GeneratedToolTests, GeneratedToolValidationStatus,
        GeneratedToolsLoadMode, ReuseDecisionReport, ReuseRecommendedAction,
        ToolAcquisitionStrategy,
    };
    use serde_json::json;
    use std::fs;
    use tempfile::tempdir;

    fn settings(root: &std::path::Path) -> DynamicToolSettings {
        DynamicToolSettings {
            enable_dynamic_tool_creation: true,
            generated_tools_root_path: root.display().to_string(),
            generated_tools_load_mode: GeneratedToolsLoadMode::AutoLowRisk,
            allow_temporary_tools: true,
            allow_persistent_tools: true,
            temporary_tool_ttl_hours: 24,
            cleanup_temporary_tools_on_exit: true,
            require_validation_before_load: true,
        }
    }

    fn write_persistent_tool(root: &std::path::Path, risk: GeneratedToolRiskLevel) {
        let tool_dir = root.join("persistent").join("echo").join("0.1.0");
        fs::create_dir_all(&tool_dir).unwrap();
        let now = Utc::now();
        write_manifest(
            &tool_dir,
            &GeneratedToolManifest {
                name: "echo".to_owned(),
                version: "0.1.0".to_owned(),
                description: "Echo input".to_owned(),
                category: "general".to_owned(),
                risk_level: risk,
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
            },
        )
        .unwrap();
        write_metadata(
            &tool_dir,
            &GeneratedToolMetadata {
                created_by: "test".to_owned(),
                created_from_task: "echo".to_owned(),
                generated_at: now,
                session_id: None,
                status: GeneratedToolStatus::Validated,
                validation_status: GeneratedToolValidationStatus::Passed,
                install_status: GeneratedToolInstallStatus::Registered,
                based_on_candidate: None,
                discovery_report_ref: None,
            },
        )
        .unwrap();
        write_tests(&tool_dir, &GeneratedToolTests::default()).unwrap();
        write_entrypoint(
            &tool_dir,
            "index.js",
            "process.stdin.resume();let b='';process.stdin.on('data',d=>b+=d);process.stdin.on('end',()=>{const r=JSON.parse(b);console.log(JSON.stringify({jsonrpc:'2.0',id:r.id,result:{output:'ok'}}));});",
        )
        .unwrap();
    }

    #[test]
    fn generated_tools_path_validator_rejects_project_source_tree() {
        let project = tempdir().unwrap();
        fs::create_dir_all(project.path().join("crates")).unwrap();
        let err = GeneratedToolsPathValidator::new(
            project.path(),
            project.path().join("generated"),
            true,
        )
        .unwrap_err();
        assert!(err.to_string().contains("outside the project source tree"));
    }

    #[test]
    fn workspace_creates_stable_roots() {
        let project = tempdir().unwrap();
        let root = tempdir().unwrap();
        let validator =
            GeneratedToolsPathValidator::new(project.path(), root.path(), true).unwrap();
        let workspace = GeneratedToolsWorkspace::new(validator);
        workspace.ensure().unwrap();
        assert!(root.path().join("temporary").is_dir());
        assert!(root.path().join("persistent").is_dir());
    }

    #[test]
    fn persistent_low_risk_tool_auto_loads() {
        let project = tempdir().unwrap();
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("temporary")).unwrap();
        fs::create_dir_all(root.path().join("persistent")).unwrap();
        write_persistent_tool(root.path(), GeneratedToolRiskLevel::Low);
        let registry = DynamicToolRegistry::load_with_options(
            project.path(),
            DynamicToolPolicy::new(settings(root.path())),
            DynamicToolRegistryLoadOptions {
                auto_create: true,
                cleanup_temporary_on_startup: false,
            },
        )
        .unwrap()
        .unwrap();
        assert!(registry.get("echo").is_some());
    }

    #[test]
    fn persistent_medium_risk_tool_is_not_auto_loaded() {
        let project = tempdir().unwrap();
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("temporary")).unwrap();
        fs::create_dir_all(root.path().join("persistent")).unwrap();
        write_persistent_tool(root.path(), GeneratedToolRiskLevel::Medium);
        let registry = DynamicToolRegistry::load_with_options(
            project.path(),
            DynamicToolPolicy::new(settings(root.path())),
            DynamicToolRegistryLoadOptions {
                auto_create: true,
                cleanup_temporary_on_startup: false,
            },
        )
        .unwrap()
        .unwrap();
        assert!(registry.get("echo").is_none());
    }

    #[tokio::test]
    async fn node_runtime_invokes_registered_tool() {
        let project = tempdir().unwrap();
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("temporary")).unwrap();
        fs::create_dir_all(root.path().join("persistent")).unwrap();
        write_persistent_tool(root.path(), GeneratedToolRiskLevel::Low);
        let registry = DynamicToolRegistry::load_with_options(
            project.path(),
            DynamicToolPolicy::new(settings(root.path())),
            DynamicToolRegistryLoadOptions {
                auto_create: true,
                cleanup_temporary_on_startup: false,
            },
        )
        .unwrap()
        .unwrap();
        let result = registry
            .invoke(
                "echo",
                EngineContext {
                    session_id: opend_protocol::SessionId::from("s1"),
                    project_root: project.path().display().to_string(),
                },
                json!({"value": 1}),
            )
            .await;
        assert!(result.is_success());
        assert_eq!(result.output_text(), "ok");
    }

    #[test]
    fn reuse_analyzer_prefers_direct_reuse() {
        let tools = vec![opend_protocol::EngineActionDefinition {
            name: "read_file".to_owned(),
            description: "Read a file from the workspace".to_owned(),
            input_schema: json!({"type": "object"}),
            permission_level: opend_protocol::PermissionLevel::Read,
        }];
        let candidates =
            ToolDiscoveryEngine::new(tools, Vec::new(), Vec::new()).discover("read file workspace");
        let report = ReuseAnalyzer::new().analyze("read file workspace", candidates);
        assert!(!report.need_new_tool);
    }

    #[test]
    fn dynamic_policy_enabled_requires_explicit_creation_flag() {
        let root = tempdir().unwrap();
        let mut settings = settings(root.path());
        settings.enable_dynamic_tool_creation = false;
        settings.allow_persistent_tools = true;

        let policy = DynamicToolPolicy::new(settings);

        assert!(!policy.enabled());
        assert!(!policy.can_create_kind(GeneratedToolKind::Persistent));
        assert!(!policy.can_load_kind(GeneratedToolKind::Persistent));
        assert!(!policy.can_auto_load(GeneratedToolRiskLevel::Low, true));
        assert!(!policy.can_register(GeneratedToolRiskLevel::Low, true));
    }

    #[test]
    fn capability_gap_analyzer_reuses_existing_tools() {
        let tools = vec![opend_protocol::EngineActionDefinition {
            name: "web_fetch".to_owned(),
            description: "Fetch a web page".to_owned(),
            input_schema: json!({"type": "object"}),
            permission_level: opend_protocol::PermissionLevel::Read,
        }];
        let candidates = ToolDiscoveryEngine::new(tools.clone(), Vec::new(), Vec::new())
            .discover("fetch web page");
        let reuse = ReuseAnalyzer::new().analyze("fetch web page", candidates.clone());
        let gap = CapabilityGapAnalyzer.analyze("fetch web page", &tools, &candidates, &reuse);

        assert!(gap.can_solve_with_existing_tools);
        assert!(!gap.need_new_tool);
        assert_eq!(
            gap.recommended_strategy,
            ReuseRecommendedAction::DirectReuse
        );
    }

    #[test]
    fn capability_gap_analyzer_does_not_treat_complexity_as_gap() {
        let reuse = ReuseDecisionReport {
            need_new_tool: true,
            recommended_action: ReuseRecommendedAction::BuildFromScratch,
            candidates: Vec::new(),
            decision_reason: "no discovered capability has enough fit".to_owned(),
            integration_cost: "unknown".to_owned(),
            maintenance_tradeoff: "new generated tool requires validation".to_owned(),
            risk_notes: Vec::new(),
        };
        let gap = CapabilityGapAnalyzer.analyze(
            "this is complex and requires many files and multi-step search",
            &[],
            &[],
            &reuse,
        );

        assert!(!gap.need_new_tool);
        assert!(gap.gap_reason.contains("complexity"));
    }

    #[test]
    fn capability_gap_analyzer_reports_external_api_gap() {
        let reuse = ReuseDecisionReport {
            need_new_tool: true,
            recommended_action: ReuseRecommendedAction::BuildFromScratch,
            candidates: Vec::new(),
            decision_reason: "no discovered capability has enough fit".to_owned(),
            integration_cost: "unknown".to_owned(),
            maintenance_tradeoff: "new generated tool requires validation".to_owned(),
            risk_notes: Vec::new(),
        };
        let gap = CapabilityGapAnalyzer.analyze(
            "create a reusable helper for a not integrated external api",
            &[],
            &[],
            &reuse,
        );

        assert!(gap.need_new_tool);
        assert_eq!(
            gap.recommended_strategy,
            ReuseRecommendedAction::BuildFromScratch
        );
        assert!(gap.gap_reason.contains("no discovered capability"));
    }
}
