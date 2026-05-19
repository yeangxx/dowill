use crate::{
    validate_capability_report, CapabilityDiagnosticSeverity, CapabilityLoadReport,
    CapabilityStatus,
};
use serde::Serialize;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CapabilityEvaluation {
    pub total: usize,
    pub active_candidates: usize,
    pub drafts: usize,
    pub verified: usize,
    pub trusted: usize,
    pub blocked: usize,
    pub deprecated: usize,
    pub warning_count: usize,
    pub error_count: usize,
}

pub fn evaluate_capabilities(report: &CapabilityLoadReport) -> CapabilityEvaluation {
    let mut evaluation = CapabilityEvaluation {
        total: report.capabilities.len(),
        active_candidates: report
            .capabilities
            .iter()
            .filter(|capability| capability.active_candidate)
            .count(),
        ..CapabilityEvaluation::default()
    };

    for capability in &report.capabilities {
        match capability.manifest.status {
            CapabilityStatus::Draft => evaluation.drafts += 1,
            CapabilityStatus::Verified => evaluation.verified += 1,
            CapabilityStatus::Trusted => evaluation.trusted += 1,
            CapabilityStatus::Blocked => evaluation.blocked += 1,
            CapabilityStatus::Deprecated => evaluation.deprecated += 1,
        }
    }

    for diagnostic in validate_capability_report(report) {
        match diagnostic.severity {
            CapabilityDiagnosticSeverity::Warning => evaluation.warning_count += 1,
            CapabilityDiagnosticSeverity::Error => evaluation.error_count += 1,
        }
    }

    evaluation
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{load_capabilities, CapabilityDiagnosticSeverity, CapabilityStatus};
    use opend_protocol::{EngineActionDefinition, PermissionLevel};
    use serde_json::json;
    use std::fs;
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
    fn capability_eval_counts_statuses_and_diagnostics() {
        let root = tempdir().unwrap();
        let draft = root.path().join("draft");
        let trusted = root.path().join("trusted");
        fs::create_dir_all(&draft).unwrap();
        fs::create_dir_all(&trusted).unwrap();
        fs::write(
            draft.join("capability.yaml"),
            "id: draft-cap\ntype: skill\nname: Draft Cap\nstatus: draft\npermissions:\n  tools:\n    - missing_tool\n",
        )
        .unwrap();
        fs::write(
            trusted.join("capability.yaml"),
            "id: trusted-cap\ntype: skill\nname: Trusted Cap\nstatus: trusted\npermissions:\n  tools:\n    - read_file\n",
        )
        .unwrap();

        let report = load_capabilities(Some(root.path()), &[tool("read_file")]);
        let evaluation = evaluate_capabilities(&report);

        assert_eq!(evaluation.total, 2);
        assert_eq!(evaluation.drafts, 1);
        assert_eq!(evaluation.trusted, 1);
        assert_eq!(evaluation.active_candidates, 1);
        assert_eq!(evaluation.error_count, 1);
        assert_eq!(evaluation.warning_count, 0);
    }

    #[test]
    fn capability_eval_keeps_blocked_capability_inactive() {
        let root = tempdir().unwrap();
        let blocked = root.path().join("blocked");
        fs::create_dir_all(&blocked).unwrap();
        fs::write(
            blocked.join("capability.yaml"),
            "id: blocked-cap\ntype: skill\nname: Blocked Cap\nstatus: blocked\n",
        )
        .unwrap();

        let report = load_capabilities(Some(root.path()), &[]);
        let evaluation = evaluate_capabilities(&report);

        assert_eq!(
            report.capabilities[0].manifest.status,
            CapabilityStatus::Blocked
        );
        assert_eq!(evaluation.blocked, 1);
        assert_eq!(evaluation.active_candidates, 0);
        assert_eq!(evaluation.warning_count, 1);
    }

    #[test]
    fn capability_eval_reports_missing_root_warning() {
        let report = load_capabilities(None, &[]);
        let evaluation = evaluate_capabilities(&report);

        assert_eq!(evaluation.total, 0);
        assert_eq!(evaluation.warning_count, 1);
        assert_eq!(
            report.diagnostics[0].severity,
            CapabilityDiagnosticSeverity::Warning
        );
    }
}
