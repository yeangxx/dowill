use super::{
    path_starts_with, read_manifest, read_metadata, DynamicToolPolicy, GeneratedToolsPathValidator,
};
use opend_protocol::{
    GeneratedToolKind, GeneratedToolManifest, GeneratedToolRiskLevel,
    GeneratedToolValidationStatus, ValidationReport,
};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Debug, Default)]
pub struct GeneratedToolValidator {
    registered: BTreeMap<String, String>,
}

impl GeneratedToolValidator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_registered(registered: BTreeMap<String, String>) -> Self {
        Self { registered }
    }

    pub fn validate(
        &self,
        tool_dir: &Path,
        root_validator: &GeneratedToolsPathValidator,
        policy: &DynamicToolPolicy,
    ) -> ValidationReport {
        let mut warnings = Vec::new();
        let mut blocking_issues = Vec::new();
        let mut risk_notes = Vec::new();
        let mut tool_name = String::new();
        let mut version = String::new();
        let mut duplicate_candidates = Vec::new();

        if !path_starts_with(tool_dir, root_validator.root()) {
            blocking_issues.push("tool directory escapes generated tools root".to_owned());
        }

        let manifest = match read_manifest(tool_dir) {
            Ok(manifest) => {
                tool_name = manifest.name.clone();
                version = manifest.version.clone();
                Some(manifest)
            }
            Err(error) => {
                blocking_issues.push(format!("manifest.json cannot be read: {error}"));
                None
            }
        };

        let metadata = match read_metadata(tool_dir) {
            Ok(metadata) => Some(metadata),
            Err(error) => {
                blocking_issues.push(format!("metadata.json cannot be read: {error}"));
                None
            }
        };

        if let Some(manifest) = manifest.as_ref() {
            validate_manifest_fields(manifest, &mut blocking_issues, &mut warnings);
            let entrypoint = tool_dir.join(&manifest.entrypoint);
            if !entrypoint.exists() || !entrypoint.is_file() {
                blocking_issues.push(format!(
                    "entrypoint does not exist: {}",
                    manifest.entrypoint
                ));
            }
            if !path_starts_with(&entrypoint, root_validator.root()) {
                blocking_issues.push("entrypoint escapes generated tools root".to_owned());
            }
            validate_kind_location(
                tool_dir,
                root_validator.root(),
                manifest,
                &mut blocking_issues,
            );
            if !policy.can_load_kind(manifest.tool_kind) {
                blocking_issues.push(format!(
                    "{:?} tools are disabled by settings",
                    manifest.tool_kind
                ));
            }
            if manifest.risk_level == GeneratedToolRiskLevel::Critical {
                blocking_issues.push("critical risk tools cannot be registered".to_owned());
            }
            if manifest.risk_level == GeneratedToolRiskLevel::High {
                risk_notes.push(
                    "high risk tools require manual approval and cannot auto-load".to_owned(),
                );
            }
            if manifest.risk_level == GeneratedToolRiskLevel::Medium {
                risk_notes.push(
                    "medium risk tools require stricter validation/manual approval".to_owned(),
                );
            }
            if let Some(existing_version) = self.registered.get(&manifest.name) {
                duplicate_candidates.push(format!("{}@{}", manifest.name, existing_version));
                blocking_issues.push(format!("duplicate generated tool name: {}", manifest.name));
            }
        }

        if let Some(metadata) = metadata.as_ref() {
            if metadata.validation_status == GeneratedToolValidationStatus::Failed {
                blocking_issues.push("metadata marks validation_status as failed".to_owned());
            }
        }

        let passed = blocking_issues.is_empty();
        ValidationReport {
            passed,
            warnings,
            blocking_issues,
            validation_time: chrono::Utc::now(),
            tool_name,
            version,
            duplicate_candidates,
            risk_notes,
        }
    }
}

fn validate_manifest_fields(
    manifest: &GeneratedToolManifest,
    blocking_issues: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    if manifest.name.trim().is_empty() {
        blocking_issues.push("manifest.name is required".to_owned());
    }
    if manifest.version.trim().is_empty() {
        blocking_issues.push("manifest.version is required".to_owned());
    }
    if manifest.description.trim().is_empty() {
        blocking_issues.push("manifest.description is required".to_owned());
    }
    if manifest.category.trim().is_empty() {
        blocking_issues.push("manifest.category is required".to_owned());
    }
    if manifest.entrypoint.trim().is_empty() {
        blocking_issues.push("manifest.entrypoint is required".to_owned());
    }
    if manifest.runtime.trim().is_empty() {
        blocking_issues.push("manifest.runtime is required".to_owned());
    }
    if manifest.input_schema.is_null() {
        warnings.push("manifest.input_schema is null; using unconstrained object".to_owned());
    }
    if manifest.output_schema.is_null() {
        warnings.push("manifest.output_schema is null; output shape is not constrained".to_owned());
    }
    if matches!(manifest.tool_kind, GeneratedToolKind::Temporary) && manifest.session_id.is_none() {
        blocking_issues.push("temporary tools must include session_id".to_owned());
    }
}

fn validate_kind_location(
    tool_dir: &Path,
    root: &Path,
    manifest: &GeneratedToolManifest,
    blocking_issues: &mut Vec<String>,
) {
    let expected = match manifest.tool_kind {
        GeneratedToolKind::Temporary => root.join("temporary"),
        GeneratedToolKind::Persistent => root.join("persistent"),
    };
    if !path_starts_with(tool_dir, &expected) {
        blocking_issues.push(format!(
            "tool_kind does not match directory location; expected under {}",
            expected.display()
        ));
    }
}
