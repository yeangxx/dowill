use super::{
    path_starts_with, read_manifest, read_metadata, DynamicToolPolicy, GeneratedToolsPathValidator,
};
use opend_protocol::{
    GeneratedToolKind, GeneratedToolManifest, GeneratedToolRiskLevel,
    GeneratedToolValidationStatus, ValidationReport,
};
use std::{
    collections::BTreeMap,
    path::{Component, Path},
};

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
    } else if !safe_tool_name(&manifest.name) {
        blocking_issues.push(
            "manifest.name must contain only ASCII letters, numbers, '.', '-', or '_'".to_owned(),
        );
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
    } else if !safe_relative_path(&manifest.entrypoint) {
        blocking_issues.push("manifest.entrypoint must be a safe relative path".to_owned());
    }
    if manifest.runtime.trim().is_empty() {
        blocking_issues.push("manifest.runtime is required".to_owned());
    } else if manifest.runtime.trim() != "node-json-rpc" {
        blocking_issues.push("manifest.runtime must be node-json-rpc".to_owned());
    }
    if manifest.permissions.is_empty()
        || manifest
            .permissions
            .iter()
            .any(|permission| permission.trim().is_empty())
    {
        blocking_issues
            .push("manifest.permissions must declare at least one non-empty permission".to_owned());
    }
    if manifest.input_schema.is_null() {
        warnings.push("manifest.input_schema is null; using unconstrained object".to_owned());
    }
    if manifest.output_schema.is_null() {
        warnings.push("manifest.output_schema is null; output shape is not constrained".to_owned());
    }
    if is_document_generation_manifest(manifest)
        && !document_generation_output_contract_valid(&manifest.output_schema)
    {
        blocking_issues.push(
            "document.generate tools must declare output_schema with required format and artifact_ref fields; artifact_ref must require uri, mime_type, size_bytes, and sha256".to_owned(),
        );
    }
    if matches!(manifest.tool_kind, GeneratedToolKind::Temporary) && manifest.session_id.is_none() {
        blocking_issues.push("temporary tools must include session_id".to_owned());
    }
}

fn safe_tool_name(value: &str) -> bool {
    value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
}

fn safe_relative_path(path: &str) -> bool {
    let path = Path::new(path);
    !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

fn is_document_generation_manifest(manifest: &GeneratedToolManifest) -> bool {
    manifest
        .permissions
        .iter()
        .map(|permission| permission.to_ascii_lowercase())
        .any(|permission| {
            permission.contains("document")
                && (permission.contains("write") || permission.contains("generate"))
        })
}

fn document_generation_output_contract_valid(schema: &serde_json::Value) -> bool {
    if schema.get("type").and_then(serde_json::Value::as_str) != Some("object") {
        return false;
    }
    if !required_contains(schema, "format") || !required_contains(schema, "artifact_ref") {
        return false;
    }
    let Some(artifact_ref) = schema
        .get("properties")
        .and_then(|properties| properties.get("artifact_ref"))
    else {
        return false;
    };
    if artifact_ref.get("type").and_then(serde_json::Value::as_str) != Some("object") {
        return false;
    }
    ["uri", "mime_type", "size_bytes", "sha256"]
        .iter()
        .all(|field| required_contains(artifact_ref, field))
}

fn required_contains(schema: &serde_json::Value, field: &str) -> bool {
    schema
        .get("required")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|required| required.iter().any(|item| item.as_str() == Some(field)))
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use opend_protocol::{GeneratedToolSourceType, ToolAcquisitionStrategy};
    use serde_json::{json, Value};

    fn manifest(output_schema: Value) -> GeneratedToolManifest {
        let now = Utc::now();
        GeneratedToolManifest {
            name: "generate_report".to_owned(),
            version: "0.1.0".to_owned(),
            description: "Generate a report document".to_owned(),
            category: "document_generation".to_owned(),
            risk_level: opend_protocol::GeneratedToolRiskLevel::Low,
            entrypoint: "index.js".to_owned(),
            input_schema: json!({"type": "object"}),
            output_schema,
            permissions: vec!["document.generate".to_owned(), "document.write".to_owned()],
            runtime: "node-json-rpc".to_owned(),
            created_at: now,
            updated_at: now,
            tool_kind: GeneratedToolKind::Persistent,
            session_id: None,
            source_type: GeneratedToolSourceType::Generated,
            acquisition_strategy: ToolAcquisitionStrategy::BuildFromScratch,
        }
    }

    fn document_generation_output_schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "format": {"type": "string"},
                "artifact_ref": {
                    "type": "object",
                    "properties": {
                        "uri": {"type": "string"},
                        "mime_type": {"type": "string"},
                        "size_bytes": {"type": "integer"},
                        "sha256": {"type": "string"}
                    },
                    "required": ["uri", "mime_type", "size_bytes", "sha256"]
                },
                "warnings": {"type": "array", "items": {"type": "string"}}
            },
            "required": ["format", "artifact_ref"]
        })
    }

    #[test]
    fn document_generation_manifest_requires_artifact_output_contract() {
        let manifest = manifest(json!({"type": "object"}));
        let mut blocking_issues = Vec::new();
        let mut warnings = Vec::new();

        validate_manifest_fields(&manifest, &mut blocking_issues, &mut warnings);

        assert!(blocking_issues
            .iter()
            .any(|issue| issue.contains("document.generate tools must declare output_schema")));
    }

    #[test]
    fn document_generation_manifest_accepts_artifact_output_contract() {
        let manifest = manifest(document_generation_output_schema());
        let mut blocking_issues = Vec::new();
        let mut warnings = Vec::new();

        validate_manifest_fields(&manifest, &mut blocking_issues, &mut warnings);

        assert!(blocking_issues.is_empty(), "{blocking_issues:?}");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn manifest_rejects_unsafe_tool_name_entrypoint_runtime_and_permissions() {
        let mut manifest = manifest(document_generation_output_schema());
        manifest.name = "bad name".to_owned();
        manifest.entrypoint = "../index.js".to_owned();
        manifest.runtime = "node".to_owned();
        manifest.permissions = vec![" ".to_owned()];
        let mut blocking_issues = Vec::new();
        let mut warnings = Vec::new();

        validate_manifest_fields(&manifest, &mut blocking_issues, &mut warnings);

        assert!(blocking_issues
            .iter()
            .any(|issue| issue.contains("manifest.name must contain")));
        assert!(blocking_issues
            .iter()
            .any(|issue| issue.contains("safe relative path")));
        assert!(blocking_issues
            .iter()
            .any(|issue| issue.contains("node-json-rpc")));
        assert!(blocking_issues
            .iter()
            .any(|issue| issue.contains("non-empty permission")));
    }

    #[test]
    fn non_document_generation_manifest_keeps_existing_output_schema_warning() {
        let mut manifest = manifest(Value::Null);
        manifest.permissions = vec!["read".to_owned()];
        manifest.category = "general".to_owned();
        let mut blocking_issues = Vec::new();
        let mut warnings = Vec::new();

        validate_manifest_fields(&manifest, &mut blocking_issues, &mut warnings);

        assert!(blocking_issues.is_empty(), "{blocking_issues:?}");
        assert!(warnings
            .iter()
            .any(|warning| warning.contains("output shape is not constrained")));
    }
}
