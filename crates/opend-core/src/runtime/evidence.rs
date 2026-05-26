use opend_credentials::redact_text;
use opend_protocol::{
    ArtifactRef, CommandOutput, EngineArtifact, EngineCall, EngineEffect, EngineResult,
    EngineResultStatus, EventId, EvidencePacket, EvidenceRef, FileChange, PlanId,
    RunActivityPayload, RunId,
};
use serde_json::{json, Map, Value};

const EVIDENCE_SUMMARY_LIMIT_CHARS: usize = 1_000;
const MAX_EVIDENCE_REFS: usize = 32;
const MAX_DATA_ARTIFACT_REF_DEPTH: usize = 6;

pub(crate) struct EngineResultEvidenceInput<'a> {
    pub(crate) run_id: &'a RunId,
    pub(crate) plan_id: Option<&'a PlanId>,
    pub(crate) step_id: Option<&'a str>,
    pub(crate) engine_id: Option<&'a str>,
    pub(crate) call: &'a EngineCall,
    pub(crate) result: &'a EngineResult,
    pub(crate) event_id: Option<&'a EventId>,
}

pub(crate) fn engine_result_evidence_packet(
    input: EngineResultEvidenceInput<'_>,
) -> EvidencePacket {
    EvidencePacket {
        id: format!(
            "evidence:{}:{}",
            input.run_id.as_str(),
            input.call.id.as_str()
        ),
        run_id: input.run_id.clone(),
        plan_id: input.plan_id.cloned(),
        step_id: input.step_id.map(ToOwned::to_owned),
        engine_id: input.engine_id.map(ToOwned::to_owned),
        action_name: input.call.name.clone(),
        status: engine_result_status_name(&input.result.status).to_owned(),
        summary: bounded_summary(input.result),
        refs: evidence_refs(&input),
        diagnostics: evidence_diagnostics(input.result),
        confidence: evidence_confidence(input.result),
    }
}

pub(crate) fn attach_evidence_packet_diagnostics(
    mut result: EngineResult,
    packet: &EvidencePacket,
) -> EngineResult {
    let packet_json = serde_json::to_value(packet).unwrap_or_else(|_| json!({ "id": packet.id }));
    insert_diagnostic_value(&mut result.diagnostics, "evidence_packet", packet_json);
    result
}

pub(crate) fn annotate_activity_with_evidence(
    mut payload: RunActivityPayload,
    packet: &EvidencePacket,
) -> RunActivityPayload {
    let mut diagnostics = payload.diagnostics.take().unwrap_or_default();
    diagnostics.evidence_count = Some(diagnostics.evidence_count.unwrap_or(0).saturating_add(1));
    if diagnostics.plan_id.is_none() {
        diagnostics.plan_id = packet.plan_id.clone();
    }
    if diagnostics.step_id.is_none() {
        diagnostics.step_id = packet.step_id.clone();
    }
    if !diagnostics.evidence_refs.iter().any(|id| id == &packet.id) {
        diagnostics.evidence_refs.push(packet.id.clone());
    }
    payload.diagnostics = Some(diagnostics);
    payload
}

fn evidence_refs(input: &EngineResultEvidenceInput<'_>) -> Vec<EvidenceRef> {
    let status = engine_result_status_name(&input.result.status).to_owned();
    let mut refs = vec![EvidenceRef {
        event_id: input.event_id.cloned(),
        engine_call_id: Some(input.call.id.clone()),
        artifact_uri: None,
        kind: "engine_result".to_owned(),
        status: status.clone(),
    }];
    for artifact in &input.result.artifacts {
        collect_artifact_refs(artifact, &status, &mut refs);
        if refs.len() >= MAX_EVIDENCE_REFS {
            break;
        }
    }
    for effect in &input.result.effects {
        collect_effect_refs(effect, &status, &mut refs);
        if refs.len() >= MAX_EVIDENCE_REFS {
            break;
        }
    }
    collect_data_artifact_refs(&input.result.data, &status, &mut refs, 0);
    refs.truncate(MAX_EVIDENCE_REFS);
    refs
}

fn collect_artifact_refs(artifact: &EngineArtifact, status: &str, refs: &mut Vec<EvidenceRef>) {
    match artifact {
        EngineArtifact::ArtifactRef { reference } => {
            push_artifact_ref(refs, reference, "artifact_ref", status)
        }
        EngineArtifact::Command { output } => collect_command_refs(output, refs),
        EngineArtifact::FileChange { change } => collect_file_change_ref(change, refs),
        EngineArtifact::Diff {
            path,
            diff_ref,
            diff_truncated,
            ..
        } => {
            refs.push(EvidenceRef {
                event_id: None,
                engine_call_id: None,
                artifact_uri: diff_ref.as_ref().map(|reference| reference.uri.clone()),
                kind: "diff".to_owned(),
                status: if *diff_truncated {
                    "truncated"
                } else {
                    path.as_str()
                }
                .to_owned(),
            });
        }
        EngineArtifact::WebSource { url, untrusted, .. } => refs.push(EvidenceRef {
            event_id: None,
            engine_call_id: None,
            artifact_uri: Some(url.clone()),
            kind: "web_source".to_owned(),
            status: if *untrusted { "untrusted" } else { status }.to_owned(),
        }),
        EngineArtifact::Text { .. }
        | EngineArtifact::Json { .. }
        | EngineArtifact::Table { .. } => {}
    }
}

fn collect_effect_refs(effect: &EngineEffect, status: &str, refs: &mut Vec<EvidenceRef>) {
    match effect {
        EngineEffect::ReadPath { path } => refs.push(EvidenceRef {
            event_id: None,
            engine_call_id: None,
            artifact_uri: Some(path.clone()),
            kind: "read_path".to_owned(),
            status: status.to_owned(),
        }),
        EngineEffect::WriteFile { change } => collect_file_change_ref(change, refs),
        EngineEffect::ExecuteCommand {
            exit_code,
            timed_out,
            ..
        } => refs.push(EvidenceRef {
            event_id: None,
            engine_call_id: None,
            artifact_uri: None,
            kind: "command".to_owned(),
            status: command_status(*exit_code, *timed_out),
        }),
        EngineEffect::Network { url } => refs.push(EvidenceRef {
            event_id: None,
            engine_call_id: None,
            artifact_uri: Some(url.clone()),
            kind: "network".to_owned(),
            status: status.to_owned(),
        }),
    }
}

fn collect_command_refs(output: &CommandOutput, refs: &mut Vec<EvidenceRef>) {
    refs.push(EvidenceRef {
        event_id: None,
        engine_call_id: None,
        artifact_uri: None,
        kind: "command_output".to_owned(),
        status: command_status(output.exit_code, output.timed_out),
    });
    if let Some(reference) = &output.stdout_ref {
        push_artifact_ref(refs, reference, "command_stdout", "artifact_ref");
    }
    if let Some(reference) = &output.stderr_ref {
        push_artifact_ref(refs, reference, "command_stderr", "artifact_ref");
    }
}

fn collect_file_change_ref(change: &FileChange, refs: &mut Vec<EvidenceRef>) {
    refs.push(EvidenceRef {
        event_id: None,
        engine_call_id: None,
        artifact_uri: change
            .diff_ref
            .as_ref()
            .map(|reference| reference.uri.clone()),
        kind: "file_change".to_owned(),
        status: change.path.clone(),
    });
}

fn push_artifact_ref(
    refs: &mut Vec<EvidenceRef>,
    reference: &ArtifactRef,
    kind: &str,
    status: &str,
) {
    refs.push(EvidenceRef {
        event_id: None,
        engine_call_id: None,
        artifact_uri: Some(reference.uri.clone()),
        kind: kind.to_owned(),
        status: status.to_owned(),
    });
}

fn collect_data_artifact_refs(
    value: &Value,
    status: &str,
    refs: &mut Vec<EvidenceRef>,
    depth: usize,
) {
    if refs.len() >= MAX_EVIDENCE_REFS || depth > MAX_DATA_ARTIFACT_REF_DEPTH {
        return;
    }
    match value {
        Value::Object(map) => {
            if let Some(uri) = artifact_ref_uri(value, false) {
                push_data_artifact_ref(refs, uri, status);
                return;
            }
            for (key, nested) in map {
                if refs.len() >= MAX_EVIDENCE_REFS {
                    return;
                }
                let is_ref_key =
                    matches!(key.as_str(), "artifact_ref" | "content_ref" | "diff_ref");
                if let Some(uri) = artifact_ref_uri(nested, is_ref_key) {
                    push_data_artifact_ref(refs, uri, status);
                    continue;
                }
                if nested.is_object() || nested.is_array() {
                    collect_data_artifact_refs(nested, status, refs, depth + 1);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                if refs.len() >= MAX_EVIDENCE_REFS {
                    return;
                }
                collect_data_artifact_refs(item, status, refs, depth + 1);
            }
        }
        _ => {}
    }
}

fn artifact_ref_uri(value: &Value, allow_string_uri: bool) -> Option<String> {
    if allow_string_uri {
        if let Some(uri) = value.as_str().map(str::trim).filter(|uri| !uri.is_empty()) {
            return Some(uri.to_owned());
        }
    }
    let object = value.as_object()?;
    if !["uri", "mime_type", "size_bytes", "sha256"]
        .iter()
        .all(|key| object.contains_key(*key))
    {
        return None;
    }
    string_field(value, "uri")
}

fn push_data_artifact_ref(refs: &mut Vec<EvidenceRef>, uri: String, status: &str) {
    if refs.iter().any(|reference| {
        reference.kind == "artifact_ref" && reference.artifact_uri.as_deref() == Some(uri.as_str())
    }) {
        return;
    }
    refs.push(EvidenceRef {
        event_id: None,
        engine_call_id: None,
        artifact_uri: Some(uri),
        kind: "artifact_ref".to_owned(),
        status: status.to_owned(),
    });
}

fn evidence_diagnostics(result: &EngineResult) -> Value {
    let mut diagnostics = Map::new();
    diagnostics.insert("artifact_count".to_owned(), json!(result.artifacts.len()));
    diagnostics.insert("effect_count".to_owned(), json!(result.effects.len()));
    diagnostics.insert(
        "file_change_count".to_owned(),
        json!(result.file_changes().len()),
    );
    let web_sources = web_source_diagnostics(result);
    if !web_sources.is_empty() {
        diagnostics.insert("web_sources".to_owned(), Value::Array(web_sources));
    }
    if let Some(data_refinement) = data_refinement_diagnostics(&result.data) {
        diagnostics.insert("data_refinement".to_owned(), data_refinement);
    }
    if let Some(command) = result.command_output() {
        diagnostics.insert(
            "command".to_owned(),
            json!({
                "exit_code": command.exit_code,
                "timed_out": command.timed_out,
                "truncated": command.truncated,
                "stdout_ref": command.stdout_ref.as_ref().map(|reference| reference.uri.as_str()),
                "stderr_ref": command.stderr_ref.as_ref().map(|reference| reference.uri.as_str()),
            }),
        );
    }
    let file_changes = result
        .file_changes()
        .into_iter()
        .map(|change| {
            json!({
                "path": change.path,
                "before_hash": change.before_hash,
                "after_hash": change.after_hash,
                "diff_ref": change.diff_ref.as_ref().map(|reference| reference.uri.as_str()),
                "diff_truncated": change.diff_truncated,
            })
        })
        .collect::<Vec<_>>();
    if !file_changes.is_empty() {
        diagnostics.insert("file_changes".to_owned(), Value::Array(file_changes));
    }
    if let Some(trace) = result.diagnostics.get("trace") {
        diagnostics.insert("trace".to_owned(), trace.clone());
    }
    Value::Object(diagnostics)
}

fn data_refinement_diagnostics(data: &Value) -> Option<Value> {
    let packet = data.get("data_packet")?;
    Some(json!({
        "applied": data
            .get("data_engine")
            .and_then(|engine| engine.get("applied"))
            .and_then(Value::as_bool)
            .unwrap_or(true),
        "input_kind": string_field(packet, "input_kind").unwrap_or_else(|| "unknown".to_owned()),
        "source_ref_count": packet
            .get("source_refs")
            .and_then(Value::as_array)
            .map_or(0, |items| items.len()),
        "citation_count": packet
            .get("citations")
            .and_then(Value::as_array)
            .map_or(0, |items| items.len()),
        "evidence_count": packet
            .get("evidence")
            .and_then(Value::as_array)
            .map_or(0, |items| items.len()),
        "truncated": packet
            .get("truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }))
}

fn web_source_diagnostics(result: &EngineResult) -> Vec<Value> {
    let mut sources = result
        .artifacts
        .iter()
        .filter_map(web_source_artifact_diagnostic)
        .collect::<Vec<_>>();
    sources.extend(web_source_data_diagnostics(&result.data));
    sources.truncate(20);
    sources
}

fn web_source_artifact_diagnostic(artifact: &EngineArtifact) -> Option<Value> {
    let EngineArtifact::WebSource {
        source_id,
        url,
        title,
        untrusted,
    } = artifact
    else {
        return None;
    };
    Some(json!({
        "source_id": source_id,
        "url": url,
        "title": title,
        "trust": if *untrusted { "untrusted" } else { "trusted" },
        "source_state": "fetched",
        "freshness": "unknown",
    }))
}

fn web_source_data_diagnostics(data: &Value) -> Vec<Value> {
    let mut sources = Vec::new();
    if let Some(items) = primary_web_source_items(data) {
        append_web_source_diagnostics(&mut sources, items);
    }
    if let Some(packet) = data.get("data_packet") {
        append_data_packet_source_ref_diagnostics(&mut sources, packet);
    }
    if !sources.is_empty() {
        sources.truncate(20);
        return sources;
    }
    web_source_value_diagnostic(data).into_iter().collect()
}

fn primary_web_source_items(data: &Value) -> Option<&Vec<Value>> {
    data.get("sources")
        .and_then(Value::as_array)
        .or_else(|| {
            data.get("research")
                .and_then(|research| research.get("sources"))
                .and_then(Value::as_array)
        })
        .or_else(|| data.get("results").and_then(Value::as_array))
}

fn append_web_source_diagnostics(output: &mut Vec<Value>, items: &[Value]) {
    for item in items.iter().take(20) {
        if let Some(diagnostic) = web_source_value_diagnostic(item) {
            push_web_source_diagnostic(output, diagnostic);
            if output.len() >= 20 {
                return;
            }
        }
    }
}

fn append_data_packet_source_ref_diagnostics(output: &mut Vec<Value>, packet: &Value) {
    let Some(items) = packet.get("source_refs").and_then(Value::as_array) else {
        return;
    };
    for item in items.iter().take(20) {
        let Some(mut diagnostic) = web_source_value_diagnostic(item) else {
            continue;
        };
        annotate_data_packet_source_counts(&mut diagnostic, packet);
        push_web_source_diagnostic(output, diagnostic);
        if output.len() >= 20 {
            return;
        }
    }
}

fn annotate_data_packet_source_counts(diagnostic: &mut Value, packet: &Value) {
    let Some(source_id) = string_field(diagnostic, "source_id") else {
        return;
    };
    let evidence_count = matching_source_item_count(packet, "evidence", &source_id);
    let citation_count = matching_source_item_count(packet, "citations", &source_id);
    if let Some(object) = diagnostic.as_object_mut() {
        object.insert("evidence_count".to_owned(), json!(evidence_count));
        object.insert("citation_count".to_owned(), json!(citation_count));
    }
}

fn matching_source_item_count(packet: &Value, key: &str, source_id: &str) -> usize {
    packet
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|item| string_field(item, "source_id").as_deref() == Some(source_id))
                .count()
        })
        .unwrap_or(0)
}

fn push_web_source_diagnostic(output: &mut Vec<Value>, diagnostic: Value) {
    let key = web_source_diagnostic_key(&diagnostic);
    if key.as_ref().is_some_and(|key| {
        output
            .iter()
            .filter_map(web_source_diagnostic_key)
            .any(|existing| existing == *key)
    }) {
        return;
    }
    output.push(diagnostic);
}

fn web_source_diagnostic_key(source: &Value) -> Option<String> {
    string_field(source, "source_id")
        .map(|source_id| format!("source_id:{source_id}"))
        .or_else(|| string_field(source, "url").map(|url| format!("url:{url}")))
}

fn web_source_value_diagnostic(source: &Value) -> Option<Value> {
    let source_id = string_field(source, "source_id");
    let url = string_field(source, "url")
        .or_else(|| string_field(source, "uri"))
        .or_else(|| string_field(source, "source_url"))
        .or_else(|| string_field(source, "final_url"))
        .or_else(|| string_field(source, "canonical_url"));
    if source_id.is_none() && url.is_none() {
        return None;
    }
    let source_state = string_field(source, "source_state")
        .or_else(|| string_field(source, "fetch_status"))
        .or_else(|| string_field(source, "state"));
    let needs_verification = source
        .get("needs_verification")
        .and_then(Value::as_bool)
        .unwrap_or({
            matches!(
                source_state.as_deref(),
                Some("candidate_only" | "failed" | "stale")
            )
        });
    Some(json!({
        "source_id": source_id,
        "url": url,
        "title": string_field(source, "title"),
        "source_type": string_field(source, "source_type"),
        "trust": string_field(source, "trust").unwrap_or_else(|| "unknown".to_owned()),
        "source_state": source_state.unwrap_or_else(|| "unknown".to_owned()),
        "freshness": string_field(source, "freshness").unwrap_or_else(|| "unknown".to_owned()),
        "signals": string_array_field(source, "signals"),
        "needs_verification": needs_verification,
        "evidence_count": array_len_field(source, "evidence"),
        "citation_count": array_len_field(source, "citations"),
        "fetched_at": string_field(source, "fetched_at"),
        "retrieved_at": string_field(source, "retrieved_at"),
        "published_at": string_field(source, "published_at"),
    }))
}

fn array_len_field(value: &Value, key: &str) -> usize {
    value.get(key).and_then(Value::as_array).map_or(0, Vec::len)
}

fn string_array_field(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn evidence_confidence(result: &EngineResult) -> Option<f64> {
    if result.is_success() {
        Some(1.0)
    } else {
        Some(0.0)
    }
}

fn bounded_summary(result: &EngineResult) -> String {
    let summary = if result.summary.trim().is_empty() {
        result.error_message().unwrap_or_default()
    } else {
        result.summary.as_str()
    };
    truncate_chars(&redact_text(summary), EVIDENCE_SUMMARY_LIMIT_CHARS)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut output = text.chars().take(max_chars).collect::<String>();
    output.push_str("\n... truncated ...");
    output
}

fn command_status(exit_code: Option<i32>, timed_out: bool) -> String {
    if timed_out {
        return "timed_out".to_owned();
    }
    exit_code
        .map(|code| format!("exit_code:{code}"))
        .unwrap_or_else(|| "exit_code:unknown".to_owned())
}

fn engine_result_status_name(status: &EngineResultStatus) -> &'static str {
    match status {
        EngineResultStatus::Ok => "ok",
        EngineResultStatus::Error => "error",
        EngineResultStatus::Blocked => "blocked",
        EngineResultStatus::Cancelled => "cancelled",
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
    use crate::runtime::acceptance::verify_engine_result_acceptance;
    use opend_protocol::{ChangeId, FileChange, PermissionLevel, ToolCallId};

    fn call() -> EngineCall {
        EngineCall {
            id: ToolCallId::from("call-1"),
            name: "write_file".to_owned(),
            arguments: json!({"path": "src/lib.rs"}),
        }
    }

    #[test]
    fn engine_result_evidence_packet_records_bounded_mutation_metadata() {
        let run_id = RunId::from("run-1");
        let plan_id = PlanId::from("plan-1");
        let result = EngineResult::ok("wrote secret sk-test-value".repeat(200)).with_file_change(
            FileChange {
                id: ChangeId::from("change-1"),
                path: "src/lib.rs".to_owned(),
                before_hash: Some("before".to_owned()),
                after_hash: Some("after".to_owned()),
                diff: Some("@@ raw diff".to_owned()),
                diff_ref: Some(ArtifactRef::new(
                    "artifact://diff-1",
                    "text/x-diff",
                    10,
                    "abc",
                    None,
                    Some("file-engine".to_owned()),
                    Some("trusted_local".to_owned()),
                )),
                diff_truncated: false,
            },
        );

        let packet = engine_result_evidence_packet(EngineResultEvidenceInput {
            run_id: &run_id,
            plan_id: Some(&plan_id),
            step_id: Some("step-1"),
            engine_id: Some("file-engine"),
            call: &call(),
            result: &result,
            event_id: Some(&EventId::from("event-1")),
        });

        assert_eq!(packet.id, "evidence:run-1:call-1");
        assert_eq!(packet.plan_id, Some(plan_id));
        assert_eq!(packet.step_id.as_deref(), Some("step-1"));
        assert_eq!(packet.engine_id.as_deref(), Some("file-engine"));
        assert_eq!(packet.action_name, "write_file");
        assert_eq!(packet.status, "ok");
        assert!(packet.summary.contains("[REDACTED]"));
        assert!(packet.summary.contains("truncated"));
        assert!(packet.refs.iter().any(|reference| {
            reference.kind == "file_change"
                && reference.artifact_uri.as_deref() == Some("artifact://diff-1")
        }));
        assert_eq!(packet.diagnostics["file_change_count"], json!(1));
        assert_eq!(
            packet.diagnostics["file_changes"][0]["before_hash"],
            json!("before")
        );
        assert!(packet.diagnostics["file_changes"][0]["diff"].is_null());
    }

    #[test]
    fn evidence_packet_can_be_attached_without_overwriting_trace() {
        let run_id = RunId::from("run-1");
        let result = EngineResult::ok("ok").with_diagnostics(json!({
            "trace": { "duration_ms": 7 }
        }));
        let packet = engine_result_evidence_packet(EngineResultEvidenceInput {
            run_id: &run_id,
            plan_id: None,
            step_id: None,
            engine_id: None,
            call: &call(),
            result: &result,
            event_id: None,
        });

        let result = attach_evidence_packet_diagnostics(result, &packet);

        assert_eq!(result.diagnostics["trace"]["duration_ms"], json!(7));
        assert_eq!(
            result.diagnostics["evidence_packet"]["id"],
            json!("evidence:run-1:call-1")
        );
    }

    #[test]
    fn tool_activity_diagnostics_reference_evidence_packet_only() {
        let run_id = RunId::from("run-1");
        let plan_id = PlanId::from("plan-1");
        let result = EngineResult::ok("ok");
        let packet = engine_result_evidence_packet(EngineResultEvidenceInput {
            run_id: &run_id,
            plan_id: Some(&plan_id),
            step_id: Some("step-1"),
            engine_id: None,
            call: &call(),
            result: &result,
            event_id: None,
        });
        let payload = RunActivityPayload {
            activity_id: "activity-1".to_owned(),
            kind: opend_protocol::RunActivityKind::Command,
            status: opend_protocol::RunActivityStatus::Succeeded,
            title: "Tool completed".to_owned(),
            detail: None,
            target: None,
            visibility: opend_protocol::RunActivityVisibility::User,
            evidence_event_ids: Vec::new(),
            engine_call_id: Some(call().id),
            permission_request_id: None,
            duration_ms: None,
            diagnostics: None,
        };

        let payload = annotate_activity_with_evidence(payload, &packet);

        let diagnostics = payload.diagnostics.expect("diagnostics");
        assert_eq!(diagnostics.evidence_count, Some(1));
        assert_eq!(diagnostics.plan_id, Some(plan_id));
        assert_eq!(diagnostics.step_id.as_deref(), Some("step-1"));
        assert_eq!(diagnostics.evidence_refs, vec!["evidence:run-1:call-1"]);
    }

    #[test]
    fn evidence_packet_records_structured_data_artifact_refs() {
        let run_id = RunId::from("run-1");
        let result = EngineResult::ok("document artifacts").with_data(json!({
            "content_ref": {
                "uri": "opend-artifact://session/run-1/document-md",
                "mime_type": "text/markdown",
                "size_bytes": 120000,
                "sha256": "document-md"
            },
            "outputs": [{
                "format": "docx",
                "artifact_ref": {
                    "uri": "opend-artifact://session/run-1/generated-docx",
                    "mime_type": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                    "size_bytes": 80000,
                    "sha256": "generated-docx"
                }
            }],
            "mutation": {
                "diff_ref": "opend-artifact://session/run-1/full-diff"
            }
        }));

        let packet = engine_result_evidence_packet(EngineResultEvidenceInput {
            run_id: &run_id,
            plan_id: None,
            step_id: None,
            engine_id: Some("document"),
            call: &call(),
            result: &result,
            event_id: None,
        });

        for uri in [
            "opend-artifact://session/run-1/document-md",
            "opend-artifact://session/run-1/generated-docx",
            "opend-artifact://session/run-1/full-diff",
        ] {
            assert!(packet.refs.iter().any(|reference| {
                reference.kind == "artifact_ref" && reference.artifact_uri.as_deref() == Some(uri)
            }));
        }

        let verification = verify_engine_result_acceptance(&packet, &PermissionLevel::Read);
        assert!(verification
            .satisfied_criteria
            .contains(&"artifact_ref_present".to_owned()));
    }

    #[test]
    fn evidence_packet_records_web_source_state_and_trust() {
        let run_id = RunId::from("run-1");
        let result = EngineResult::ok("web result").with_artifact(EngineArtifact::WebSource {
            source_id: "source-1".to_owned(),
            url: "https://example.com/report".to_owned(),
            title: Some("Report".to_owned()),
            untrusted: true,
        });

        let packet = engine_result_evidence_packet(EngineResultEvidenceInput {
            run_id: &run_id,
            plan_id: None,
            step_id: None,
            engine_id: Some("web"),
            call: &call(),
            result: &result,
            event_id: None,
        });

        assert!(packet.refs.iter().any(|reference| {
            reference.kind == "web_source"
                && reference.artifact_uri.as_deref() == Some("https://example.com/report")
                && reference.status == "untrusted"
        }));
        assert_eq!(
            packet.diagnostics["web_sources"][0]["source_id"],
            json!("source-1")
        );
        assert_eq!(
            packet.diagnostics["web_sources"][0]["trust"],
            json!("untrusted")
        );
        assert_eq!(
            packet.diagnostics["web_sources"][0]["source_state"],
            json!("fetched")
        );
        assert_eq!(
            packet.diagnostics["web_sources"][0]["freshness"],
            json!("unknown")
        );
    }

    #[test]
    fn evidence_packet_records_structured_web_research_sources() {
        let run_id = RunId::from("run-1");
        let result = EngineResult::ok("web research").with_data(json!({
            "tool": "web_research",
            "sources": [
                {
                    "source_id": "source-1",
                    "url": "https://example.com/report",
                    "title": "Report",
                    "source_type": "web_page",
                    "trust": "untrusted_web_source",
                    "source_state": "fetched",
                    "needs_verification": false,
                    "evidence": [{"kind": "quote", "text": "Report evidence"}],
                    "signals": ["freshness_unverified", "requires_freshness_disclosure"],
                    "retrieved_at": "2026-05-21T00:00:00Z"
                },
                {
                    "source_id": "source-2",
                    "url": "https://example.com/stale",
                    "source_state": "stale"
                }
            ]
        }));

        let packet = engine_result_evidence_packet(EngineResultEvidenceInput {
            run_id: &run_id,
            plan_id: None,
            step_id: None,
            engine_id: Some("web"),
            call: &call(),
            result: &result,
            event_id: None,
        });

        assert_eq!(
            packet.diagnostics["web_sources"][0]["source_state"],
            json!("fetched")
        );
        assert_eq!(
            packet.diagnostics["web_sources"][0]["trust"],
            json!("untrusted_web_source")
        );
        assert_eq!(
            packet.diagnostics["web_sources"][0]["retrieved_at"],
            json!("2026-05-21T00:00:00Z")
        );
        assert_eq!(
            packet.diagnostics["web_sources"][0]["signals"],
            json!(["freshness_unverified", "requires_freshness_disclosure"])
        );
        assert_eq!(
            packet.diagnostics["web_sources"][0]["evidence_count"],
            json!(1)
        );
        assert_eq!(
            packet.diagnostics["web_sources"][1]["source_state"],
            json!("stale")
        );
        assert_eq!(
            packet.diagnostics["web_sources"][1]["needs_verification"],
            json!(true)
        );
    }

    #[test]
    fn evidence_packet_reads_nested_web_search_research_sources() {
        let run_id = RunId::from("run-1");
        let result = EngineResult::ok("web search").with_data(json!({
            "tool": "web_search",
            "results": [{"source_id": "result-1", "fetch_status": "candidate_only"}],
            "research": {
                "sources": [{
                    "source_id": "source-1",
                    "url": "https://example.com/fetched",
                    "source_state": "fetched"
                }]
            }
        }));

        let packet = engine_result_evidence_packet(EngineResultEvidenceInput {
            run_id: &run_id,
            plan_id: None,
            step_id: None,
            engine_id: Some("web"),
            call: &call(),
            result: &result,
            event_id: None,
        });

        assert_eq!(
            packet.diagnostics["web_sources"].as_array().map(Vec::len),
            Some(1)
        );
        assert_eq!(
            packet.diagnostics["web_sources"][0]["source_id"],
            json!("source-1")
        );
        assert_eq!(
            packet.diagnostics["web_sources"][0]["source_state"],
            json!("fetched")
        );
    }

    #[test]
    fn evidence_packet_combines_search_sources_with_data_refinement_source_refs() {
        let run_id = RunId::from("run-1");
        let result = EngineResult::ok("# Web Research Evidence").with_data(json!({
            "tool": "web_research",
            "sources": [{
                "source_id": "candidate-1",
                "url": "https://example.com/lead",
                "source_state": "candidate_only",
                "needs_verification": true
            }],
            "data_engine": {
                "applied": true,
                "action": "data.refine"
            },
            "data_packet": {
                "input_kind": "research_result",
                "source_refs": [{
                    "source_id": "source-1",
                    "uri": "https://example.com/article",
                    "source_type": "web_page",
                    "trust": "untrusted_web",
                    "source_state": "fetched",
                    "needs_verification": false,
                    "retrieved_at": "2026-05-21T00:00:00Z"
                }],
                "citations": [{"source_id": "source-1"}],
                "evidence": [{"source_id": "source-1"}],
                "truncated": false
            }
        }));

        let packet = engine_result_evidence_packet(EngineResultEvidenceInput {
            run_id: &run_id,
            plan_id: None,
            step_id: None,
            engine_id: Some("search"),
            call: &call(),
            result: &result,
            event_id: None,
        });

        let web_sources = packet.diagnostics["web_sources"]
            .as_array()
            .expect("web source diagnostics");
        assert_eq!(web_sources.len(), 2);
        assert!(web_sources.iter().any(|source| {
            source["source_id"] == json!("candidate-1")
                && source["source_state"] == json!("candidate_only")
                && source["needs_verification"] == json!(true)
        }));
        assert!(web_sources.iter().any(|source| {
            source["source_id"] == json!("source-1")
                && source["url"] == json!("https://example.com/article")
                && source["source_state"] == json!("fetched")
                && source["needs_verification"] == json!(false)
                && source["evidence_count"] == json!(1)
                && source["citation_count"] == json!(1)
        }));
        assert_eq!(
            packet.diagnostics["data_refinement"]["source_ref_count"],
            json!(1)
        );

        let verification = verify_engine_result_acceptance(&packet, &PermissionLevel::Read);
        assert_eq!(verification.status, "passed");
        assert!(verification
            .satisfied_criteria
            .contains(&"data_refinement_present".to_owned()));
        assert!(verification
            .satisfied_criteria
            .contains(&"web_citable_source_present".to_owned()));
    }

    #[test]
    fn evidence_packet_records_data_refinement_metadata() {
        let run_id = RunId::from("run-1");
        let result = EngineResult::ok("refined summary").with_data(json!({
            "data_engine": {
                "applied": true,
                "action": "data.refine"
            },
            "data_packet": {
                "input_kind": "research_result",
                "source_refs": [{
                    "source_id": "source-1",
                    "uri": "https://example.com/article",
                    "source_type": "web_page",
                    "trust": "untrusted_web",
                    "source_state": "fetched",
                    "needs_verification": false
                }],
                "citations": [{
                    "source_id": "source-1"
                }],
                "evidence": [{
                    "source_id": "source-1"
                }],
                "truncated": false
            }
        }));

        let packet = engine_result_evidence_packet(EngineResultEvidenceInput {
            run_id: &run_id,
            plan_id: None,
            step_id: None,
            engine_id: Some("data"),
            call: &call(),
            result: &result,
            event_id: None,
        });

        assert_eq!(
            packet.diagnostics["data_refinement"]["applied"],
            json!(true)
        );
        assert_eq!(
            packet.diagnostics["data_refinement"]["input_kind"],
            json!("research_result")
        );
        assert_eq!(
            packet.diagnostics["data_refinement"]["source_ref_count"],
            json!(1)
        );
        assert_eq!(
            packet.diagnostics["data_refinement"]["citation_count"],
            json!(1)
        );
        assert_eq!(
            packet.diagnostics["data_refinement"]["evidence_count"],
            json!(1)
        );
        assert_eq!(
            packet.diagnostics["web_sources"][0]["url"],
            json!("https://example.com/article")
        );
        assert_eq!(
            packet.diagnostics["web_sources"][0]["source_state"],
            json!("fetched")
        );
        assert_eq!(
            packet.diagnostics["web_sources"][0]["evidence_count"],
            json!(1)
        );
        assert_eq!(
            packet.diagnostics["web_sources"][0]["citation_count"],
            json!(1)
        );

        let verification = verify_engine_result_acceptance(&packet, &PermissionLevel::Read);
        assert!(verification
            .satisfied_criteria
            .contains(&"data_refinement_present".to_owned()));
        assert!(verification
            .satisfied_criteria
            .contains(&"web_citable_source_present".to_owned()));
    }
}
