use opend_protocol::{
    AcceptanceCriterion, AcceptanceVerification, EngineResult, EvidencePacket, PermissionLevel,
    VerificationResult,
};
use serde_json::{json, Value};

pub(crate) fn verify_engine_result_acceptance(
    packet: &EvidencePacket,
    permission_level: &PermissionLevel,
) -> VerificationResult {
    let criteria = engine_result_acceptance_criteria(permission_level, packet);
    let mut satisfied_criteria = Vec::new();
    let mut unmet_criteria = Vec::new();
    for criterion in &criteria {
        if criterion_satisfied(packet, criterion.id.as_str()) {
            satisfied_criteria.push(criterion.id.clone());
        } else if criterion.required {
            unmet_criteria.push(criterion.id.clone());
        }
    }
    VerificationResult {
        status: if unmet_criteria.is_empty() {
            "passed".to_owned()
        } else {
            "failed".to_owned()
        },
        satisfied_criteria,
        unmet_criteria,
        evidence_packet_ids: vec![packet.id.clone()],
        diagnostics: json!({
            "permission_level": permission_level_name(permission_level),
            "criteria": criteria,
        }),
    }
}

pub(crate) fn attach_acceptance_verification_diagnostics(
    mut result: EngineResult,
    verification: &VerificationResult,
) -> EngineResult {
    let verification_json = serde_json::to_value(verification)
        .unwrap_or_else(|_| json!({ "status": verification.status }));
    insert_diagnostic_value(
        &mut result.diagnostics,
        "acceptance_verification",
        verification_json,
    );
    result
}

fn engine_result_acceptance_criteria(
    permission_level: &PermissionLevel,
    packet: &EvidencePacket,
) -> Vec<AcceptanceCriterion> {
    let mut criteria = vec![AcceptanceCriterion {
        id: "engine_result_status_ok".to_owned(),
        description: "Engine result completed successfully.".to_owned(),
        required: true,
        evidence_kinds: vec!["engine_result".to_owned()],
        verification: AcceptanceVerification::Evidence,
    }];
    criteria.push(AcceptanceCriterion {
        id: "artifact_ref_present".to_owned(),
        description: "Engine result produced an artifact reference.".to_owned(),
        required: false,
        evidence_kinds: vec!["artifact_ref".to_owned()],
        verification: AcceptanceVerification::Evidence,
    });
    match permission_level {
        PermissionLevel::Read => {
            criteria.push(AcceptanceCriterion {
                id: "read_evidence_present".to_owned(),
                description: "Read-only action produced bounded evidence.".to_owned(),
                required: true,
                evidence_kinds: vec![
                    "engine_result".to_owned(),
                    "read_path".to_owned(),
                    "web_source".to_owned(),
                    "artifact_ref".to_owned(),
                ],
                verification: AcceptanceVerification::Evidence,
            });
            criteria.push(AcceptanceCriterion {
                id: "data_refinement_present".to_owned(),
                description: "Read-only action produced structured data refinement output."
                    .to_owned(),
                required: false,
                evidence_kinds: vec!["engine_result".to_owned()],
                verification: AcceptanceVerification::Evidence,
            });
            if has_web_sources(packet) {
                criteria.push(AcceptanceCriterion {
                    id: "web_citable_source_present".to_owned(),
                    description:
                        "Web factual evidence includes a fetched, browser-fetched, or artifact-backed source."
                            .to_owned(),
                    required: true,
                    evidence_kinds: vec!["web_source".to_owned(), "artifact_ref".to_owned()],
                    verification: AcceptanceVerification::Evidence,
                });
                if web_sources_require_freshness_disclosure(packet) {
                    criteria.push(AcceptanceCriterion {
                        id: "web_freshness_limitation_disclosed".to_owned(),
                        description:
                            "Final answer discloses that requested source freshness was not verified."
                                .to_owned(),
                        required: true,
                        evidence_kinds: vec!["final_response".to_owned(), "web_source".to_owned()],
                        verification: AcceptanceVerification::Evidence,
                    });
                }
            }
        }
        PermissionLevel::Write => criteria.push(AcceptanceCriterion {
            id: "file_change_evidence_present".to_owned(),
            description: "Mutation action produced file change evidence.".to_owned(),
            required: true,
            evidence_kinds: vec!["file_change".to_owned(), "diff".to_owned()],
            verification: AcceptanceVerification::Evidence,
        }),
        PermissionLevel::Execute => criteria.push(AcceptanceCriterion {
            id: "command_output_exit_code_present".to_owned(),
            description: "Command action produced command output and exit code evidence."
                .to_owned(),
            required: true,
            evidence_kinds: vec!["command_output".to_owned(), "command".to_owned()],
            verification: AcceptanceVerification::Command,
        }),
    }
    criteria
}

fn criterion_satisfied(packet: &EvidencePacket, criterion_id: &str) -> bool {
    match criterion_id {
        "engine_result_status_ok" => packet.status == "ok",
        "artifact_ref_present" => packet
            .refs
            .iter()
            .any(|reference| reference.kind == "artifact_ref"),
        "read_evidence_present" => {
            packet.status == "ok"
                && (!packet.summary.trim().is_empty()
                    || packet.refs.iter().any(|reference| {
                        matches!(
                            reference.kind.as_str(),
                            "engine_result" | "read_path" | "web_source" | "artifact_ref"
                        )
                    }))
        }
        "data_refinement_present" => {
            packet.status == "ok"
                && packet
                    .diagnostics
                    .get("data_refinement")
                    .is_some_and(|refinement| {
                        refinement
                            .get("applied")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                            && refinement
                                .get("source_ref_count")
                                .and_then(Value::as_u64)
                                .unwrap_or(0)
                                > 0
                    })
        }
        "web_citable_source_present" => web_sources_citable(packet),
        "web_freshness_limitation_disclosed" => false,
        "file_change_evidence_present" => {
            packet.status == "ok"
                && (diagnostic_u64(&packet.diagnostics, "file_change_count").unwrap_or(0) > 0
                    || packet
                        .refs
                        .iter()
                        .any(|reference| reference.kind == "file_change"))
        }
        "command_output_exit_code_present" => {
            packet.status == "ok"
                && packet.refs.iter().any(|reference| {
                    matches!(reference.kind.as_str(), "command_output" | "command")
                })
                && packet.diagnostics.get("command").is_some_and(|command| {
                    command
                        .get("exit_code")
                        .is_some_and(|value| !value.is_null())
                        && !command
                            .get("timed_out")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                })
        }
        _ => false,
    }
}

fn has_web_sources(packet: &EvidencePacket) -> bool {
    packet
        .diagnostics
        .get("web_sources")
        .and_then(Value::as_array)
        .is_some_and(|sources| !sources.is_empty())
}

fn web_sources_citable(packet: &EvidencePacket) -> bool {
    packet
        .diagnostics
        .get("web_sources")
        .and_then(Value::as_array)
        .is_some_and(|sources| sources.iter().any(web_source_citable))
}

fn web_sources_require_freshness_disclosure(packet: &EvidencePacket) -> bool {
    packet
        .diagnostics
        .get("web_sources")
        .and_then(Value::as_array)
        .is_some_and(|sources| sources.iter().any(web_source_requires_freshness_disclosure))
}

fn web_source_citable(source: &Value) -> bool {
    let citable_state = matches!(
        string_field(source, "source_state").as_deref(),
        Some("fetched" | "browser_fetched" | "artifact_ref")
    );
    citable_state
        && !source
            .get("needs_verification")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        && web_source_has_evidence(source)
}

fn web_source_has_evidence(source: &Value) -> bool {
    diagnostic_u64(source, "evidence_count").unwrap_or(0) > 0
        || diagnostic_u64(source, "citation_count").unwrap_or(0) > 0
        || source
            .get("has_evidence")
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

fn web_source_requires_freshness_disclosure(source: &Value) -> bool {
    string_field(source, "freshness").as_deref() == Some("unverified")
        || source
            .get("signals")
            .and_then(Value::as_array)
            .is_some_and(|signals| {
                signals.iter().any(|signal| {
                    matches!(
                        signal.as_str(),
                        Some("freshness_unverified" | "requires_freshness_disclosure")
                    )
                })
            })
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn diagnostic_u64(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

fn permission_level_name(permission_level: &PermissionLevel) -> &'static str {
    match permission_level {
        PermissionLevel::Read => "read",
        PermissionLevel::Write => "write",
        PermissionLevel::Execute => "execute",
    }
}

fn insert_diagnostic_value(diagnostics: &mut Value, key: &str, value: Value) {
    if let Some(map) = diagnostics.as_object_mut() {
        map.insert(key.to_owned(), value);
    } else if diagnostics.is_null() {
        *diagnostics = json!({ key: value });
    } else {
        let engine_diagnostics = std::mem::take(diagnostics);
        *diagnostics = json!({
            key: value,
            "engine_diagnostics": engine_diagnostics,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::{EvidenceRef, RunId};

    fn packet(kind: &str, status: &str, diagnostics: Value) -> EvidencePacket {
        EvidencePacket {
            id: "evidence-1".to_owned(),
            run_id: RunId::from("run-1"),
            plan_id: None,
            step_id: None,
            engine_id: None,
            action_name: "tool".to_owned(),
            status: status.to_owned(),
            summary: "bounded evidence".to_owned(),
            refs: vec![EvidenceRef {
                event_id: None,
                engine_call_id: None,
                artifact_uri: None,
                kind: kind.to_owned(),
                status: status.to_owned(),
            }],
            diagnostics,
            confidence: Some(1.0),
        }
    }

    #[test]
    fn read_acceptance_passes_with_successful_bounded_evidence() {
        let verification = verify_engine_result_acceptance(
            &packet("engine_result", "ok", json!({})),
            &PermissionLevel::Read,
        );

        assert_eq!(verification.status, "passed");
        assert!(verification
            .satisfied_criteria
            .contains(&"read_evidence_present".to_owned()));
        assert!(verification.unmet_criteria.is_empty());
    }

    #[test]
    fn acceptance_records_artifact_ref_when_present() {
        let verification = verify_engine_result_acceptance(
            &packet("artifact_ref", "ok", json!({})),
            &PermissionLevel::Execute,
        );

        assert!(verification
            .satisfied_criteria
            .contains(&"artifact_ref_present".to_owned()));
    }

    #[test]
    fn read_acceptance_records_data_refinement_when_present() {
        let verification = verify_engine_result_acceptance(
            &packet(
                "engine_result",
                "ok",
                json!({
                    "data_refinement": {
                        "applied": true,
                        "input_kind": "research_result",
                        "source_ref_count": 1,
                        "citation_count": 1,
                        "evidence_count": 1,
                        "truncated": false
                    }
                }),
            ),
            &PermissionLevel::Read,
        );

        assert!(verification
            .satisfied_criteria
            .contains(&"data_refinement_present".to_owned()));
    }

    #[test]
    fn read_acceptance_requires_citable_web_source_when_web_sources_present() {
        let verification = verify_engine_result_acceptance(
            &packet(
                "engine_result",
                "ok",
                json!({
                    "web_sources": [
                        {
                            "source_id": "lead-1",
                            "source_state": "candidate_only",
                            "needs_verification": true
                        },
                        {
                            "source_id": "stale-1",
                            "source_state": "stale",
                            "needs_verification": true
                        }
                    ]
                }),
            ),
            &PermissionLevel::Read,
        );

        assert_eq!(verification.status, "failed");
        assert!(verification
            .satisfied_criteria
            .contains(&"read_evidence_present".to_owned()));
        assert_eq!(
            verification.unmet_criteria,
            vec!["web_citable_source_present".to_owned()]
        );
    }

    #[test]
    fn read_acceptance_passes_with_citable_web_source() {
        for source_state in ["fetched", "browser_fetched", "artifact_ref"] {
            let verification = verify_engine_result_acceptance(
                &packet(
                    "engine_result",
                    "ok",
                    json!({
                        "web_sources": [{
                            "source_id": "source-1",
                            "source_state": source_state,
                            "needs_verification": false,
                            "evidence_count": 1
                        }]
                    }),
                ),
                &PermissionLevel::Read,
            );

            assert_eq!(verification.status, "passed", "{source_state}");
            assert!(verification
                .satisfied_criteria
                .contains(&"web_citable_source_present".to_owned()));
            assert!(verification.unmet_criteria.is_empty());
        }
    }

    #[test]
    fn read_acceptance_rejects_citable_state_without_source_evidence() {
        let verification = verify_engine_result_acceptance(
            &packet(
                "engine_result",
                "ok",
                json!({
                    "web_sources": [{
                        "source_id": "source-1",
                        "source_state": "fetched",
                        "needs_verification": false
                    }]
                }),
            ),
            &PermissionLevel::Read,
        );

        assert_eq!(verification.status, "failed");
        assert_eq!(
            verification.unmet_criteria,
            vec!["web_citable_source_present".to_owned()]
        );
    }

    #[test]
    fn read_acceptance_rejects_citable_state_when_source_needs_verification() {
        let verification = verify_engine_result_acceptance(
            &packet(
                "engine_result",
                "ok",
                json!({
                    "web_sources": [{
                        "source_id": "source-1",
                        "source_state": "fetched",
                        "needs_verification": true
                    }]
                }),
            ),
            &PermissionLevel::Read,
        );

        assert_eq!(verification.status, "failed");
        assert_eq!(
            verification.unmet_criteria,
            vec!["web_citable_source_present".to_owned()]
        );
    }

    #[test]
    fn read_acceptance_requires_freshness_disclosure_when_unverified() {
        let verification = verify_engine_result_acceptance(
            &packet(
                "engine_result",
                "ok",
                json!({
                    "web_sources": [{
                        "source_id": "source-1",
                        "source_state": "fetched",
                        "needs_verification": false,
                        "evidence_count": 1,
                        "signals": ["freshness_unverified", "requires_freshness_disclosure"]
                    }]
                }),
            ),
            &PermissionLevel::Read,
        );

        assert_eq!(verification.status, "failed");
        assert!(verification
            .satisfied_criteria
            .contains(&"web_citable_source_present".to_owned()));
        assert_eq!(
            verification.unmet_criteria,
            vec!["web_freshness_limitation_disclosed".to_owned()]
        );
    }

    #[test]
    fn write_acceptance_requires_file_change_evidence() {
        let failed = verify_engine_result_acceptance(
            &packet("engine_result", "ok", json!({})),
            &PermissionLevel::Write,
        );
        assert_eq!(failed.status, "failed");
        assert_eq!(
            failed.unmet_criteria,
            vec!["file_change_evidence_present".to_owned()]
        );

        let passed = verify_engine_result_acceptance(
            &packet("file_change", "ok", json!({"file_change_count": 1})),
            &PermissionLevel::Write,
        );
        assert_eq!(passed.status, "passed");
    }

    #[test]
    fn command_acceptance_requires_exit_code_and_no_timeout() {
        let timed_out = verify_engine_result_acceptance(
            &packet(
                "command_output",
                "ok",
                json!({"command": {"exit_code": null, "timed_out": true}}),
            ),
            &PermissionLevel::Execute,
        );
        assert_eq!(timed_out.status, "failed");

        let passed = verify_engine_result_acceptance(
            &packet(
                "command_output",
                "ok",
                json!({"command": {"exit_code": 0, "timed_out": false}}),
            ),
            &PermissionLevel::Execute,
        );
        assert_eq!(passed.status, "passed");
    }

    #[test]
    fn acceptance_verification_diagnostics_preserve_existing_values() {
        let result = EngineResult::ok("ok").with_diagnostics(json!({
            "trace": { "duration_ms": 1 }
        }));
        let verification = verify_engine_result_acceptance(
            &packet("engine_result", "ok", json!({})),
            &PermissionLevel::Read,
        );

        let result = attach_acceptance_verification_diagnostics(result, &verification);

        assert_eq!(result.diagnostics["trace"]["duration_ms"], json!(1));
        assert_eq!(
            result.diagnostics["acceptance_verification"]["status"],
            json!("passed")
        );
    }
}
