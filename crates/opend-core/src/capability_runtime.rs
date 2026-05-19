//! Observe-only capability manifest loading and validation.

use opend_protocol::{EngineActionDefinition, EngineActionSideEffect, PermissionLevel};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityRuntimeMode {
    Off,
    #[default]
    Observe,
    Assist,
    Orchestrate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityRuntimeConfig {
    pub enabled: bool,
    pub directory: Option<PathBuf>,
    pub runtime_mode: CapabilityRuntimeMode,
    pub max_skill_depth: u32,
    pub max_generated_skills_per_run: u32,
    pub max_generated_agents_per_run: u32,
    pub max_tool_drafts_per_run: u32,
}

impl Default for CapabilityRuntimeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            directory: None,
            runtime_mode: CapabilityRuntimeMode::Observe,
            max_skill_depth: 2,
            max_generated_skills_per_run: 0,
            max_generated_agents_per_run: 0,
            max_tool_drafts_per_run: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityType {
    #[default]
    Skill,
    Agent,
    Tool,
    Connector,
    McpServer,
    Template,
    Script,
    KnowledgePack,
    ExternalService,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityStatus {
    Draft,
    #[default]
    Verified,
    Trusted,
    Blocked,
    Deprecated,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityTrustLevel {
    #[default]
    Untrusted,
    Verified,
    Trusted,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityRiskLevel {
    #[default]
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityPermissions {
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityManifest {
    pub id: String,
    #[serde(rename = "type")]
    pub capability_type: CapabilityType,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub status: CapabilityStatus,
    #[serde(default)]
    pub trust_level: CapabilityTrustLevel,
    #[serde(default)]
    pub risk_level: CapabilityRiskLevel,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub permissions: CapabilityPermissions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityDiagnosticSeverity {
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CapabilityDiagnostic {
    pub severity: CapabilityDiagnosticSeverity,
    pub path: Option<PathBuf>,
    pub capability_id: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LoadedCapability {
    pub manifest: CapabilityManifest,
    pub manifest_path: PathBuf,
    pub side_effects: Vec<EngineActionSideEffect>,
    pub active_candidate: bool,
    pub diagnostics: Vec<CapabilityDiagnostic>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CapabilityLoadReport {
    pub root: Option<PathBuf>,
    pub capabilities: Vec<LoadedCapability>,
    pub diagnostics: Vec<CapabilityDiagnostic>,
}

pub fn load_capabilities(
    root: Option<&Path>,
    tools: &[EngineActionDefinition],
) -> CapabilityLoadReport {
    let Some(root) = root else {
        return CapabilityLoadReport {
            root: None,
            capabilities: Vec::new(),
            diagnostics: vec![CapabilityDiagnostic {
                severity: CapabilityDiagnosticSeverity::Warning,
                path: None,
                capability_id: None,
                message: "capability directory is not configured".to_owned(),
            }],
        };
    };
    if !root.exists() {
        return CapabilityLoadReport {
            root: Some(root.to_path_buf()),
            capabilities: Vec::new(),
            diagnostics: vec![CapabilityDiagnostic {
                severity: CapabilityDiagnosticSeverity::Warning,
                path: Some(root.to_path_buf()),
                capability_id: None,
                message: "capability directory does not exist".to_owned(),
            }],
        };
    }
    if !root.is_dir() {
        return CapabilityLoadReport {
            root: Some(root.to_path_buf()),
            capabilities: Vec::new(),
            diagnostics: vec![CapabilityDiagnostic {
                severity: CapabilityDiagnosticSeverity::Error,
                path: Some(root.to_path_buf()),
                capability_id: None,
                message: "capability directory path is not a directory".to_owned(),
            }],
        };
    }

    let mut report = CapabilityLoadReport {
        root: Some(root.to_path_buf()),
        capabilities: Vec::new(),
        diagnostics: Vec::new(),
    };
    let manifest_paths = match collect_manifest_paths(root) {
        Ok(paths) => paths,
        Err(error) => {
            report.diagnostics.push(CapabilityDiagnostic {
                severity: CapabilityDiagnosticSeverity::Error,
                path: Some(root.to_path_buf()),
                capability_id: None,
                message: format!("failed to scan capability directory: {error}"),
            });
            return report;
        }
    };

    let tool_names = tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect::<BTreeSet<_>>();
    let tools_by_name = tools
        .iter()
        .map(|tool| (tool.name.as_str(), tool))
        .collect::<BTreeMap<_, _>>();
    for manifest_path in manifest_paths {
        match load_manifest(&manifest_path) {
            Ok(manifest) => {
                let diagnostics = validate_manifest(&manifest_path, &manifest, &tool_names);
                let side_effects = capability_side_effects(&manifest, &tools_by_name);
                let active_candidate = diagnostics
                    .iter()
                    .all(|diag| diag.severity != CapabilityDiagnosticSeverity::Error)
                    && !matches!(
                        manifest.status,
                        CapabilityStatus::Blocked | CapabilityStatus::Deprecated
                    );
                report.capabilities.push(LoadedCapability {
                    manifest,
                    manifest_path,
                    side_effects,
                    active_candidate,
                    diagnostics,
                });
            }
            Err(message) => report.diagnostics.push(CapabilityDiagnostic {
                severity: CapabilityDiagnosticSeverity::Error,
                path: Some(manifest_path),
                capability_id: None,
                message,
            }),
        }
    }
    report
}

pub fn validate_capability_report(report: &CapabilityLoadReport) -> Vec<CapabilityDiagnostic> {
    let mut diagnostics = report.diagnostics.clone();
    let mut seen = BTreeMap::<String, PathBuf>::new();
    for capability in &report.capabilities {
        diagnostics.extend(capability.diagnostics.clone());
        if let Some(previous) = seen.insert(
            capability.manifest.id.clone(),
            capability.manifest_path.clone(),
        ) {
            diagnostics.push(CapabilityDiagnostic {
                severity: CapabilityDiagnosticSeverity::Error,
                path: Some(capability.manifest_path.clone()),
                capability_id: Some(capability.manifest.id.clone()),
                message: format!(
                    "duplicate capability id also defined at {}",
                    previous.display()
                ),
            });
        }
    }
    diagnostics
}

pub struct FileCapabilityRegistry {
    report: CapabilityLoadReport,
}

impl FileCapabilityRegistry {
    pub fn from_report(report: CapabilityLoadReport) -> Self {
        Self { report }
    }

    pub fn load(root: Option<&Path>, tools: &[EngineActionDefinition]) -> Self {
        Self {
            report: load_capabilities(root, tools),
        }
    }

    pub fn report(&self) -> &CapabilityLoadReport {
        &self.report
    }

    pub fn list(&self) -> Vec<&LoadedCapability> {
        self.report.capabilities.iter().collect()
    }

    pub fn active_candidates(&self) -> Vec<&LoadedCapability> {
        self.report
            .capabilities
            .iter()
            .filter(|capability| capability.active_candidate)
            .collect()
    }

    pub fn inspect(&self, id: &str) -> Option<&LoadedCapability> {
        self.report
            .capabilities
            .iter()
            .find(|capability| capability.manifest.id == id)
    }
}

fn capability_side_effects(
    manifest: &CapabilityManifest,
    tools_by_name: &BTreeMap<&str, &EngineActionDefinition>,
) -> Vec<EngineActionSideEffect> {
    let mut side_effects = Vec::new();
    for tool_name in &manifest.permissions.tools {
        if let Some(tool) = tools_by_name.get(tool_name.as_str()) {
            if tool.side_effects.is_empty() {
                push_side_effect(
                    &mut side_effects,
                    default_side_effect_for_permission(&tool.permission_level),
                );
            } else {
                for side_effect in &tool.side_effects {
                    push_side_effect(&mut side_effects, *side_effect);
                }
            }
        }
    }
    for permission in &manifest.permissions.permissions {
        let permission = permission.to_ascii_lowercase();
        if permission.contains("read") {
            push_side_effect(&mut side_effects, EngineActionSideEffect::Read);
        }
        if permission.contains("write") {
            push_side_effect(&mut side_effects, EngineActionSideEffect::Write);
        }
        if permission.contains("execute")
            || permission.contains("command")
            || permission.contains("shell")
        {
            push_side_effect(&mut side_effects, EngineActionSideEffect::Execute);
        }
        if permission.contains("network")
            || permission.contains("web")
            || permission.contains("http")
            || permission.contains("fetch")
        {
            push_side_effect(&mut side_effects, EngineActionSideEffect::Network);
        }
    }
    side_effects
}

fn default_side_effect_for_permission(
    permission_level: &PermissionLevel,
) -> EngineActionSideEffect {
    match permission_level {
        PermissionLevel::Read => EngineActionSideEffect::Read,
        PermissionLevel::Write => EngineActionSideEffect::Write,
        PermissionLevel::Execute => EngineActionSideEffect::Execute,
    }
}

fn push_side_effect(
    side_effects: &mut Vec<EngineActionSideEffect>,
    side_effect: EngineActionSideEffect,
) {
    if !side_effects.contains(&side_effect) {
        side_effects.push(side_effect);
    }
}

fn collect_manifest_paths(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    collect_manifest_paths_inner(root, &mut paths)?;
    paths.sort();
    Ok(paths)
}

fn collect_manifest_paths_inner(dir: &Path, paths: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_manifest_paths_inner(&path, paths)?;
        } else if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == "capability.yaml" || name == "capability.json")
        {
            paths.push(path);
        }
    }
    Ok(())
}

fn load_manifest(path: &Path) -> Result<CapabilityManifest, String> {
    let text =
        fs::read_to_string(path).map_err(|error| format!("failed to read manifest: {error}"))?;
    let value: serde_json::Value = if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        serde_json::from_str(&text).map_err(|error| format!("failed to parse manifest: {error}"))?
    } else {
        serde_yaml::from_str(&text).map_err(|error| format!("failed to parse manifest: {error}"))?
    };
    serde_json::from_value(value)
        .map_err(|error| format!("failed to decode capability manifest: {error}"))
}

fn validate_manifest(
    manifest_path: &Path,
    manifest: &CapabilityManifest,
    tool_names: &BTreeSet<&str>,
) -> Vec<CapabilityDiagnostic> {
    let mut diagnostics = Vec::new();
    if manifest.id.trim().is_empty() {
        diagnostics.push(error(
            manifest_path,
            Some(&manifest.id),
            "manifest.id is required",
        ));
    }
    if manifest.name.trim().is_empty() {
        diagnostics.push(error(
            manifest_path,
            Some(&manifest.id),
            "manifest.name is required",
        ));
    }
    for schema in [
        manifest.input_schema.as_ref(),
        manifest.output_schema.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        let resolved = manifest_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(schema);
        if !resolved.is_file() {
            diagnostics.push(error(
                manifest_path,
                Some(&manifest.id),
                format!("schema path does not exist: {}", schema.display()),
            ));
        }
    }
    for tool_name in &manifest.permissions.tools {
        if !tool_names.contains(tool_name.as_str()) {
            diagnostics.push(error(
                manifest_path,
                Some(&manifest.id),
                format!("referenced tool is not registered: {tool_name}"),
            ));
        }
    }
    if matches!(
        manifest.status,
        CapabilityStatus::Blocked | CapabilityStatus::Deprecated
    ) {
        diagnostics.push(CapabilityDiagnostic {
            severity: CapabilityDiagnosticSeverity::Warning,
            path: Some(manifest_path.to_path_buf()),
            capability_id: Some(manifest.id.clone()),
            message: "capability is visible but not an active candidate".to_owned(),
        });
    }
    if matches!(manifest.risk_level, CapabilityRiskLevel::Critical) {
        diagnostics.push(error(
            manifest_path,
            Some(&manifest.id),
            "critical risk capability cannot become an active candidate",
        ));
    }
    diagnostics
}

fn error(
    path: &Path,
    capability_id: Option<&str>,
    message: impl Into<String>,
) -> CapabilityDiagnostic {
    CapabilityDiagnostic {
        severity: CapabilityDiagnosticSeverity::Error,
        path: Some(path.to_path_buf()),
        capability_id: capability_id.map(ToOwned::to_owned),
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::PermissionLevel;
    use serde_json::json;
    use tempfile::tempdir;

    fn tool(name: &str) -> EngineActionDefinition {
        EngineActionDefinition {
            name: name.to_owned(),
            description: String::new(),
            input_schema: json!({"type": "object"}),
            permission_level: PermissionLevel::Read,
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
        }
    }

    #[test]
    fn capability_loader_missing_directory_reports_warning() {
        let root = tempdir().unwrap().path().join("missing");
        let report = load_capabilities(Some(&root), &[]);

        assert!(report.capabilities.is_empty());
        assert_eq!(report.diagnostics.len(), 1);
        assert_eq!(
            report.diagnostics[0].severity,
            CapabilityDiagnosticSeverity::Warning
        );
    }

    #[test]
    fn capability_loader_ignores_directories_without_manifest() {
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("skill-a")).unwrap();

        let report = load_capabilities(Some(root.path()), &[]);

        assert!(report.capabilities.is_empty());
        assert!(report.diagnostics.is_empty());
    }

    #[test]
    fn capability_loader_loads_valid_manifest() {
        let root = tempdir().unwrap();
        let cap = root.path().join("skill-a");
        fs::create_dir_all(&cap).unwrap();
        fs::write(
            cap.join("capability.yaml"),
            "id: skill-a\ntype: skill\nname: Skill A\npermissions:\n  tools:\n    - read_file\n",
        )
        .unwrap();

        let report = load_capabilities(Some(root.path()), &[tool("read_file")]);

        assert_eq!(report.capabilities.len(), 1);
        assert_eq!(report.capabilities[0].manifest.id, "skill-a");
        assert_eq!(
            report.capabilities[0].side_effects,
            vec![EngineActionSideEffect::Read]
        );
        assert!(report.capabilities[0].active_candidate);
    }

    #[test]
    fn capability_loader_marks_missing_tool_invalid() {
        let root = tempdir().unwrap();
        let cap = root.path().join("tool-a");
        fs::create_dir_all(&cap).unwrap();
        fs::write(
            cap.join("capability.yaml"),
            "id: tool-a\ntype: tool\nname: Tool A\npermissions:\n  tools:\n    - missing_tool\n",
        )
        .unwrap();

        let report = load_capabilities(Some(root.path()), &[]);

        assert_eq!(report.capabilities.len(), 1);
        assert!(!report.capabilities[0].active_candidate);
        assert!(report.capabilities[0]
            .diagnostics
            .iter()
            .any(|diag| diag.message.contains("missing_tool")));
    }

    #[test]
    fn capability_loader_keeps_blocked_visible_but_inactive() {
        let root = tempdir().unwrap();
        let cap = root.path().join("skill-a");
        fs::create_dir_all(&cap).unwrap();
        fs::write(
            cap.join("capability.yaml"),
            "id: skill-a\ntype: skill\nname: Skill A\nstatus: blocked\n",
        )
        .unwrap();

        let registry = FileCapabilityRegistry::load(Some(root.path()), &[]);

        assert_eq!(registry.list().len(), 1);
        assert!(registry.active_candidates().is_empty());
        assert!(registry.inspect("skill-a").is_some());
    }
}
