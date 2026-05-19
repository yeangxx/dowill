use super::{
    cleanup_expired_temporary_tools, read_manifest, read_metadata, DynamicToolPolicy,
    DynamicToolRuntime, GeneratedToolValidator, GeneratedToolsPathValidator,
    GeneratedToolsWorkspace,
};
use crate::ToolsResult;
use opend_protocol::{
    EngineActionDefinition, EngineActionSideEffect, GeneratedToolInstallStatus, GeneratedToolKind,
    GeneratedToolManifest, GeneratedToolMetadata, GeneratedToolStatus,
    GeneratedToolValidationStatus, PermissionLevel, ValidationReport,
};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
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
            .map(generated_tool_action_definition)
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
        let metadata = read_metadata(tool_dir)?;
        let lifecycle_blockers = metadata_registration_blockers(&metadata);
        if !lifecycle_blockers.is_empty() {
            let mut blocked = report.clone();
            blocked.passed = false;
            blocked
                .blocking_issues
                .extend(lifecycle_blockers.into_iter().map(ToOwned::to_owned));
            return Ok(blocked);
        }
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
                                && read_metadata(&tool_dir)
                                    .is_ok_and(|metadata| metadata_allows_auto_load(&metadata))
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

fn metadata_registration_blockers(metadata: &GeneratedToolMetadata) -> Vec<&'static str> {
    let mut blockers = Vec::new();
    match metadata.status {
        GeneratedToolStatus::Disabled => {
            blockers.push("metadata marks generated tool as disabled");
        }
        GeneratedToolStatus::Expired => {
            blockers.push("metadata marks generated tool as expired");
        }
        GeneratedToolStatus::Failed => {
            blockers.push("metadata marks generated tool status as failed");
        }
        GeneratedToolStatus::Quarantined => {
            blockers.push("metadata marks generated tool as quarantined");
        }
        GeneratedToolStatus::Draft
        | GeneratedToolStatus::Validated
        | GeneratedToolStatus::Installed => {}
    }
    match metadata.validation_status {
        GeneratedToolValidationStatus::Failed => {
            blockers.push("metadata marks validation_status as failed");
        }
        GeneratedToolValidationStatus::Pending | GeneratedToolValidationStatus::Passed => {}
    }
    match metadata.install_status {
        GeneratedToolInstallStatus::Skipped => {
            blockers.push("metadata marks install_status as skipped");
        }
        GeneratedToolInstallStatus::Failed => {
            blockers.push("metadata marks install_status as failed");
        }
        GeneratedToolInstallStatus::Pending | GeneratedToolInstallStatus::Registered => {}
    }
    blockers
}

fn metadata_allows_auto_load(metadata: &GeneratedToolMetadata) -> bool {
    matches!(
        metadata.status,
        GeneratedToolStatus::Validated | GeneratedToolStatus::Installed
    ) && metadata.validation_status == GeneratedToolValidationStatus::Passed
        && metadata.install_status == GeneratedToolInstallStatus::Registered
        && metadata_registration_blockers(metadata).is_empty()
}

fn generated_tool_action_definition(tool: &RegisteredGeneratedTool) -> EngineActionDefinition {
    let permission_level = generated_permission_level(&tool.manifest);
    EngineActionDefinition::new(
        tool.manifest.name.clone(),
        tool.manifest.description.clone(),
        schema_or_default(&tool.manifest.input_schema),
        permission_level.clone(),
    )
    .with_output_schema(schema_or_default(&tool.manifest.output_schema))
    .with_side_effects(generated_side_effects(&tool.manifest, &permission_level))
    .with_capability_tags(generated_capability_tags(&tool.manifest, &permission_level))
    .with_engine_id("tool")
}

fn schema_or_default(schema: &serde_json::Value) -> serde_json::Value {
    if schema.is_null() {
        json!({"type": "object"})
    } else {
        schema.clone()
    }
}

fn generated_permission_level(manifest: &GeneratedToolManifest) -> PermissionLevel {
    if manifest
        .permissions
        .iter()
        .map(|permission| permission.to_ascii_lowercase())
        .any(|permission| permission.contains("execute") || permission.contains("network"))
    {
        PermissionLevel::Execute
    } else if manifest
        .permissions
        .iter()
        .map(|permission| permission.to_ascii_lowercase())
        .any(|permission| permission.contains("write"))
    {
        PermissionLevel::Write
    } else {
        PermissionLevel::Read
    }
}

fn generated_side_effects(
    manifest: &GeneratedToolManifest,
    permission_level: &PermissionLevel,
) -> Vec<EngineActionSideEffect> {
    let mut effects = Vec::new();
    for permission in manifest
        .permissions
        .iter()
        .map(|value| value.to_ascii_lowercase())
    {
        if permission.contains("read") {
            push_side_effect(&mut effects, EngineActionSideEffect::Read);
        }
        if permission.contains("write") {
            push_side_effect(&mut effects, EngineActionSideEffect::Write);
        }
        if permission.contains("execute")
            || permission.contains("command")
            || permission.contains("shell")
        {
            push_side_effect(&mut effects, EngineActionSideEffect::Execute);
        }
        if permission.contains("network")
            || permission.contains("web")
            || permission.contains("http")
            || permission.contains("fetch")
        {
            push_side_effect(&mut effects, EngineActionSideEffect::Network);
        }
    }
    if effects.is_empty() {
        effects.push(match permission_level {
            PermissionLevel::Read => EngineActionSideEffect::Read,
            PermissionLevel::Write => EngineActionSideEffect::Write,
            PermissionLevel::Execute => EngineActionSideEffect::Execute,
        });
    }
    effects
}

fn push_side_effect(effects: &mut Vec<EngineActionSideEffect>, effect: EngineActionSideEffect) {
    if !effects.contains(&effect) {
        effects.push(effect);
    }
}

fn generated_capability_tags(
    manifest: &GeneratedToolManifest,
    permission_level: &PermissionLevel,
) -> Vec<String> {
    let mut tags = BTreeSet::new();
    let category = manifest.category.to_ascii_lowercase();
    for permission in manifest
        .permissions
        .iter()
        .map(|value| value.to_ascii_lowercase())
    {
        if permission.contains("read") || permission.contains("file") {
            tags.insert("project.read");
        }
        if permission.contains("write") {
            tags.insert("project.write");
        }
        if permission.contains("execute")
            || permission.contains("command")
            || permission.contains("shell")
        {
            tags.insert("command.execute");
        }
        if permission.contains("network")
            || permission.contains("web")
            || permission.contains("http")
            || permission.contains("fetch")
        {
            tags.insert("web.fetch");
        }
        if permission.contains("document") {
            tags.insert(
                if permission.contains("write") || permission.contains("generate") {
                    "document.generate"
                } else {
                    "document.read"
                },
            );
        }
        if permission.contains("image") {
            tags.insert("image.generate");
        }
        if permission.contains("data") {
            tags.insert("data.refine");
        }
    }
    if category.contains("data") || category.contains("refine") || category.contains("transform") {
        tags.insert("data.refine");
    }
    if tags.is_empty() {
        tags.insert(match permission_level {
            PermissionLevel::Read => "project.read",
            PermissionLevel::Write => "project.write",
            PermissionLevel::Execute => "command.execute",
        });
    }
    tags.into_iter().map(ToOwned::to_owned).collect()
}
