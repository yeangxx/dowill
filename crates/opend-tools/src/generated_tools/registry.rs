use super::{
    cleanup_expired_temporary_tools, read_manifest, read_metadata, DynamicToolPolicy,
    DynamicToolRuntime, GeneratedToolValidator, GeneratedToolsPathValidator,
    GeneratedToolsWorkspace,
};
use crate::ToolsResult;
use opend_protocol::{
    EngineActionDefinition, GeneratedToolInstallStatus, GeneratedToolKind, GeneratedToolManifest,
    GeneratedToolValidationStatus, ValidationReport,
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct RegisteredGeneratedTool {
    pub manifest: GeneratedToolManifest,
    pub tool_dir: PathBuf,
    pub validation: ValidationReport,
}

#[derive(Clone, Debug)]
pub struct DynamicToolRegistry {
    workspace: GeneratedToolsWorkspace,
    policy: DynamicToolPolicy,
    tools: BTreeMap<String, RegisteredGeneratedTool>,
    runtime: DynamicToolRuntime,
}

#[derive(Clone, Debug)]
pub struct DynamicToolRegistryLoadOptions {
    pub auto_create: bool,
    pub cleanup_temporary_on_startup: bool,
}

impl Default for DynamicToolRegistryLoadOptions {
    fn default() -> Self {
        Self {
            auto_create: true,
            cleanup_temporary_on_startup: true,
        }
    }
}

impl DynamicToolRegistry {
    pub fn load(
        project_root: &Path,
        policy: DynamicToolPolicy,
        auto_create: bool,
    ) -> ToolsResult<Option<Self>> {
        Self::load_with_options(
            project_root,
            policy,
            DynamicToolRegistryLoadOptions {
                auto_create,
                cleanup_temporary_on_startup: true,
            },
        )
    }

    pub fn load_with_options(
        project_root: &Path,
        policy: DynamicToolPolicy,
        options: DynamicToolRegistryLoadOptions,
    ) -> ToolsResult<Option<Self>> {
        let root_path = policy.settings.generated_tools_root_path.trim();
        if root_path.is_empty() {
            return Ok(None);
        }
        let validator =
            GeneratedToolsPathValidator::new(project_root, root_path, options.auto_create)?;
        let workspace = GeneratedToolsWorkspace::new(validator.clone());
        workspace.ensure()?;
        if options.cleanup_temporary_on_startup && policy.settings.temporary_tool_ttl_hours > 0 {
            let _ = cleanup_expired_temporary_tools(
                &validator,
                policy.settings.temporary_tool_ttl_hours,
            );
        }
        let runtime = DynamicToolRuntime::new(workspace.root().to_path_buf());
        let mut registry = Self {
            workspace,
            policy,
            tools: BTreeMap::new(),
            runtime,
        };
        registry.load_persistent_tools_from_workspace()?;
        Ok(Some(registry))
    }

    pub fn workspace(&self) -> &GeneratedToolsWorkspace {
        &self.workspace
    }

    pub fn list_tools(&self) -> Vec<EngineActionDefinition> {
        self.tools
            .values()
            .map(|tool| EngineActionDefinition {
                name: tool.manifest.name.clone(),
                description: tool.manifest.description.clone(),
                input_schema: if tool.manifest.input_schema.is_null() {
                    json!({"type": "object"})
                } else {
                    tool.manifest.input_schema.clone()
                },
                permission_level: generated_permission_level(&tool.manifest),
            })
            .collect()
    }

    pub fn get(&self, name: &str) -> Option<&RegisteredGeneratedTool> {
        self.tools.get(name)
    }

    pub fn register(&mut self, tool_dir: &Path) -> ToolsResult<ValidationReport> {
        let registered = self
            .tools
            .iter()
            .map(|(name, tool)| (name.clone(), tool.manifest.version.clone()))
            .collect();
        let validator = GeneratedToolValidator::with_registered(registered);
        let report = validator.validate(tool_dir, self.workspace.validator(), &self.policy);
        if !report.passed {
            return Ok(report);
        }
        let manifest = read_manifest(tool_dir)?;
        if !self.policy.can_register(manifest.risk_level, report.passed) {
            let mut blocked = report.clone();
            blocked.passed = false;
            blocked
                .blocking_issues
                .push("settings policy blocks registration".to_owned());
            return Ok(blocked);
        }
        self.tools.insert(
            manifest.name.clone(),
            RegisteredGeneratedTool {
                manifest,
                tool_dir: tool_dir.to_path_buf(),
                validation: report.clone(),
            },
        );
        Ok(report)
    }

    pub fn unregister(&mut self, name: &str) -> bool {
        self.tools.remove(name).is_some()
    }

    pub async fn invoke(
        &self,
        name: &str,
        ctx: opend_protocol::EngineContext,
        input: serde_json::Value,
    ) -> opend_protocol::EngineResult {
        let Some(tool) = self.tools.get(name) else {
            return opend_protocol::EngineResult::fail(format!("generated tool not found: {name}"));
        };
        self.runtime
            .invoke(tool.tool_dir.clone(), tool.manifest.clone(), ctx, input)
            .await
    }

    pub fn invocation(
        &self,
        name: &str,
    ) -> Option<(DynamicToolRuntime, PathBuf, GeneratedToolManifest)> {
        self.tools.get(name).map(|tool| {
            (
                self.runtime.clone(),
                tool.tool_dir.clone(),
                tool.manifest.clone(),
            )
        })
    }

    pub fn load_persistent_tools_from_workspace(&mut self) -> ToolsResult<Vec<ValidationReport>> {
        let mut reports = Vec::new();
        let persistent_root = self.workspace.validator().persistent_root();
        if !persistent_root.exists() {
            return Ok(reports);
        }
        for tool_entry in fs::read_dir(persistent_root)? {
            let tool_entry = tool_entry?;
            let tool_root = tool_entry.path();
            if !tool_root.is_dir() {
                continue;
            }
            for version_entry in fs::read_dir(tool_root)? {
                let version_entry = version_entry?;
                let tool_dir = version_entry.path();
                if !tool_dir.is_dir() {
                    continue;
                }
                let report = self.validate_load_candidate(&tool_dir);
                let should_register = if report.passed {
                    match read_manifest(&tool_dir) {
                        Ok(manifest) => {
                            manifest.tool_kind == GeneratedToolKind::Persistent
                                && self
                                    .policy
                                    .can_auto_load(manifest.risk_level, report.passed)
                                && read_metadata(&tool_dir).is_ok_and(|metadata| {
                                    metadata.validation_status
                                        == GeneratedToolValidationStatus::Passed
                                        || metadata.install_status
                                            == GeneratedToolInstallStatus::Registered
                                })
                        }
                        Err(_) => false,
                    }
                } else {
                    false
                };
                if should_register {
                    let report = self.register(&tool_dir)?;
                    reports.push(report);
                } else {
                    reports.push(report);
                }
            }
        }
        Ok(reports)
    }

    pub fn register_temporary_tool_for_session(
        &mut self,
        session_id: &str,
        tool_name: &str,
    ) -> ToolsResult<ValidationReport> {
        let dir = self.workspace.temporary_tool_dir(session_id, tool_name)?;
        self.register(&dir)
    }

    fn validate_load_candidate(&self, tool_dir: &Path) -> ValidationReport {
        let registered = self
            .tools
            .iter()
            .map(|(name, tool)| (name.clone(), tool.manifest.version.clone()))
            .collect();
        GeneratedToolValidator::with_registered(registered).validate(
            tool_dir,
            self.workspace.validator(),
            &self.policy,
        )
    }
}

fn generated_permission_level(manifest: &GeneratedToolManifest) -> opend_protocol::PermissionLevel {
    if manifest
        .permissions
        .iter()
        .any(|permission| permission.contains("execute") || permission.contains("network"))
    {
        opend_protocol::PermissionLevel::Execute
    } else if manifest
        .permissions
        .iter()
        .any(|permission| permission.contains("write"))
    {
        opend_protocol::PermissionLevel::Write
    } else {
        opend_protocol::PermissionLevel::Read
    }
}
