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
        EngineActionSideEffect, EngineContext, GeneratedToolInstallStatus, GeneratedToolKind,
        GeneratedToolManifest, GeneratedToolMetadata, GeneratedToolRiskLevel,
        GeneratedToolSourceType, GeneratedToolStatus, GeneratedToolTests,
        GeneratedToolValidationStatus, GeneratedToolsLoadMode, PermissionLevel,
        ReuseDecisionReport, ReuseRecommendedAction, ToolAcquisitionStrategy, ToolProposal,
    };
    use serde_json::json;
    use std::{fs, path::PathBuf};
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

    fn write_persistent_tool(root: &std::path::Path, risk: GeneratedToolRiskLevel) -> PathBuf {
        write_persistent_tool_with_metadata(
            root,
            risk,
            GeneratedToolStatus::Validated,
            GeneratedToolValidationStatus::Passed,
            GeneratedToolInstallStatus::Registered,
        )
    }

    fn write_persistent_tool_with_metadata(
        root: &std::path::Path,
        risk: GeneratedToolRiskLevel,
        status: GeneratedToolStatus,
        validation_status: GeneratedToolValidationStatus,
        install_status: GeneratedToolInstallStatus,
    ) -> PathBuf {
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
                status,
                validation_status,
                install_status,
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
        tool_dir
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
    fn generated_tool_definitions_include_manifest_metadata() {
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

        let tools = registry.list_tools();
        let echo = tools
            .iter()
            .find(|tool| tool.name == "echo")
            .expect("generated echo tool is listed");

        assert_eq!(echo.permission_level, PermissionLevel::Read);
        assert_eq!(echo.engine_id.as_deref(), Some("tool"));
        assert_eq!(echo.side_effects, vec![EngineActionSideEffect::Read]);
        assert_eq!(echo.capability_tags, vec!["project.read".to_owned()]);
        assert_eq!(echo.output_schema, json!({"type": "object"}));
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

    #[test]
    fn persistent_draft_tool_is_not_auto_loaded() {
        let project = tempdir().unwrap();
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("temporary")).unwrap();
        fs::create_dir_all(root.path().join("persistent")).unwrap();
        write_persistent_tool_with_metadata(
            root.path(),
            GeneratedToolRiskLevel::Low,
            GeneratedToolStatus::Draft,
            GeneratedToolValidationStatus::Passed,
            GeneratedToolInstallStatus::Registered,
        );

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
        assert!(registry.list_tools().is_empty());
    }

    #[test]
    fn quarantined_generated_tool_is_not_registered_or_exposed() {
        let project = tempdir().unwrap();
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("temporary")).unwrap();
        fs::create_dir_all(root.path().join("persistent")).unwrap();
        write_persistent_tool_with_metadata(
            root.path(),
            GeneratedToolRiskLevel::Low,
            GeneratedToolStatus::Quarantined,
            GeneratedToolValidationStatus::Passed,
            GeneratedToolInstallStatus::Registered,
        );

        let mut registry = DynamicToolRegistry::load_with_options(
            project.path(),
            DynamicToolPolicy::new(settings(root.path())),
            DynamicToolRegistryLoadOptions {
                auto_create: true,
                cleanup_temporary_on_startup: false,
            },
        )
        .unwrap()
        .unwrap();
        let tool_dir = registry
            .workspace()
            .tool_dir(GeneratedToolKind::Persistent, "echo", "0.1.0", None)
            .unwrap();
        let report = registry.register(&tool_dir).unwrap();

        assert!(!report.passed);
        assert!(
            report
                .blocking_issues
                .iter()
                .any(|issue| issue.contains("quarantined")),
            "{:?}",
            report.blocking_issues
        );
        assert!(registry.get("echo").is_none());
        assert!(registry.list_tools().is_empty());
    }

    #[test]
    fn disabled_or_expired_generated_tool_is_not_registered_or_exposed() {
        let cases = vec![
            (GeneratedToolStatus::Disabled, "disabled"),
            (GeneratedToolStatus::Expired, "expired"),
        ];
        for (status, expected_issue) in cases {
            let project = tempdir().unwrap();
            let root = tempdir().unwrap();
            fs::create_dir_all(root.path().join("temporary")).unwrap();
            fs::create_dir_all(root.path().join("persistent")).unwrap();
            write_persistent_tool_with_metadata(
                root.path(),
                GeneratedToolRiskLevel::Low,
                status,
                GeneratedToolValidationStatus::Passed,
                GeneratedToolInstallStatus::Registered,
            );

            let mut registry = DynamicToolRegistry::load_with_options(
                project.path(),
                DynamicToolPolicy::new(settings(root.path())),
                DynamicToolRegistryLoadOptions {
                    auto_create: true,
                    cleanup_temporary_on_startup: false,
                },
            )
            .unwrap()
            .unwrap();
            let tool_dir = registry
                .workspace()
                .tool_dir(GeneratedToolKind::Persistent, "echo", "0.1.0", None)
                .unwrap();
            let report = registry.register(&tool_dir).unwrap();

            assert!(!report.passed);
            assert!(
                report
                    .blocking_issues
                    .iter()
                    .any(|issue| issue.contains(expected_issue)),
                "{:?}",
                report.blocking_issues
            );
            assert!(registry.get("echo").is_none());
            assert!(registry.list_tools().is_empty());
        }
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
        assert!(result.is_success(), "{result:?}");
        assert_eq!(result.output_text(), "ok");
    }

    #[tokio::test]
    async fn node_runtime_rejects_unsafe_entrypoint_at_execution_boundary() {
        let project = tempdir().unwrap();
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("temporary")).unwrap();
        fs::create_dir_all(root.path().join("persistent")).unwrap();
        let tool_dir = write_persistent_tool(root.path(), GeneratedToolRiskLevel::Low);
        let mut manifest = read_manifest(&tool_dir).unwrap();
        manifest.entrypoint = "../outside.js".to_owned();

        let result = DynamicToolRuntime::new(root.path().to_path_buf())
            .invoke(
                tool_dir,
                manifest,
                EngineContext {
                    session_id: opend_protocol::SessionId::from("s1"),
                    project_root: project.path().display().to_string(),
                },
                json!({"value": 1}),
            )
            .await;

        assert!(!result.is_success());
        assert!(result
            .error_message()
            .unwrap_or_default()
            .contains("safe relative path"));
    }

    #[tokio::test]
    async fn node_runtime_redacts_stderr_on_failure() {
        let project = tempdir().unwrap();
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("temporary")).unwrap();
        fs::create_dir_all(root.path().join("persistent")).unwrap();
        let tool_dir = write_persistent_tool(root.path(), GeneratedToolRiskLevel::Low);
        write_entrypoint(
            &tool_dir,
            "index.js",
            "console.error('sk-secret123456789'); process.exit(1);",
        )
        .unwrap();
        let manifest = read_manifest(&tool_dir).unwrap();

        let result = DynamicToolRuntime::new(root.path().to_path_buf())
            .invoke(
                tool_dir,
                manifest,
                EngineContext {
                    session_id: opend_protocol::SessionId::from("s1"),
                    project_root: project.path().display().to_string(),
                },
                json!({"value": 1}),
            )
            .await;

        let error = result.error_message().unwrap_or_default();
        assert!(!error.contains("sk-secret123456789"));
        assert!(error.contains("[REDACTED]"));
    }

    #[test]
    fn tool_factory_install_persists_installed_lifecycle_metadata() {
        let project = tempdir().unwrap();
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("temporary")).unwrap();
        fs::create_dir_all(root.path().join("persistent")).unwrap();
        let mut registry = DynamicToolRegistry::load_with_options(
            project.path(),
            DynamicToolPolicy::new(settings(root.path())),
            DynamicToolRegistryLoadOptions {
                auto_create: true,
                cleanup_temporary_on_startup: false,
            },
        )
        .unwrap()
        .unwrap();
        let policy = DynamicToolPolicy::new(settings(root.path()));
        let mut factory = ToolFactory {
            registry: &mut registry,
            policy,
            available_tools: Vec::new(),
        };

        let result = factory
            .install(ToolFactoryInstallRequest {
                task_description: "Create a helper for a not integrated external api".to_owned(),
                proposal: ToolProposal {
                    reason: "install helper".to_owned(),
                    expected_benefit: "reuse".to_owned(),
                    why_existing_tools_are_insufficient: "no current integration".to_owned(),
                    expected_reusability: "similar workflows".to_owned(),
                    estimated_risk: GeneratedToolRiskLevel::Low,
                    proposed_category: "general".to_owned(),
                },
                tool_kind: GeneratedToolKind::Persistent,
                session_id: None,
                tool_name: "external_api_helper".to_owned(),
                version: "0.1.0".to_owned(),
                source_code: "process.stdin.resume();".to_owned(),
                entrypoint: "index.js".to_owned(),
                input_schema: json!({"type": "object"}),
                output_schema: json!({"type": "object"}),
            })
            .unwrap();
        let metadata = read_metadata(
            &root
                .path()
                .join("persistent")
                .join("external_api_helper")
                .join("0.1.0"),
        )
        .unwrap();

        assert!(result.registered);
        assert_eq!(metadata.status, GeneratedToolStatus::Installed);
        assert_eq!(
            metadata.validation_status,
            GeneratedToolValidationStatus::Passed
        );
        assert_eq!(
            metadata.install_status,
            GeneratedToolInstallStatus::Registered
        );
    }

    #[test]
    fn reuse_analyzer_prefers_direct_reuse() {
        let tools = vec![opend_protocol::EngineActionDefinition {
            name: "read_file".to_owned(),
            description: "Read a file from the workspace".to_owned(),
            input_schema: json!({"type": "object"}),
            permission_level: opend_protocol::PermissionLevel::Read,
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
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
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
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
