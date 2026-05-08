mod cleanup;
mod discovery;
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
        GeneratedToolInstallStatus, GeneratedToolKind, GeneratedToolManifest,
        GeneratedToolMetadata, GeneratedToolRiskLevel, GeneratedToolSourceType,
        GeneratedToolStatus, GeneratedToolTests, GeneratedToolValidationStatus,
        GeneratedToolsLoadMode, ToolAcquisitionStrategy, ToolContext,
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
                ToolContext {
                    session_id: opend_protocol::SessionId::from("s1"),
                    project_root: project.path().display().to_string(),
                },
                json!({"value": 1}),
            )
            .await;
        assert!(result.success);
        assert_eq!(result.output, "ok");
    }

    #[test]
    fn reuse_analyzer_prefers_direct_reuse() {
        let tools = vec![opend_protocol::ToolDefinition {
            name: "read_file".to_owned(),
            description: "Read a file from the workspace".to_owned(),
            parameters_schema: json!({"type": "object"}),
            permission_level: opend_protocol::PermissionLevel::Read,
        }];
        let candidates =
            ToolDiscoveryEngine::new(tools, Vec::new(), Vec::new()).discover("read file workspace");
        let report = ReuseAnalyzer::new().analyze("read file workspace", candidates);
        assert!(!report.need_new_tool);
    }
}
