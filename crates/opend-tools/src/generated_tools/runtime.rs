use super::{normalize_writable, path_starts_with};
use crate::ToolsResult;
use opend_credentials::redact_text;
use opend_protocol::{
    ArtifactRef, EngineArtifact, EngineContext, EngineResult, GeneratedToolManifest,
};
use serde_json::{json, Map, Value};
use std::{io, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    task::JoinHandle,
    time,
};

const DEFAULT_TOOL_TIMEOUT_SECS: u64 = 20;
const MAX_RUNTIME_OUTPUT_BYTES: usize = 64_000;

#[derive(Clone, Debug)]
pub struct DynamicToolRuntime {
    root: PathBuf,
}

impl DynamicToolRuntime {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub async fn invoke(
        &self,
        tool_dir: PathBuf,
        manifest: GeneratedToolManifest,
        ctx: EngineContext,
        input: Value,
    ) -> EngineResult {
        match self.invoke_inner(tool_dir, manifest, ctx, input).await {
            Ok(result) => result,
            Err(error) => EngineResult::fail(format!("dynamic tool invocation failed: {error}")),
        }
    }

    async fn invoke_inner(
        &self,
        tool_dir: PathBuf,
        manifest: GeneratedToolManifest,
        ctx: EngineContext,
        input: Value,
    ) -> ToolsResult<EngineResult> {
        let root = normalize_writable(&self.root)?;
        let tool_dir = normalize_writable(tool_dir)?;
        if !path_starts_with(&tool_dir, &root) {
            return Ok(EngineResult::fail(
                "dynamic tool directory escapes generated tools root",
            ));
        }
        let entrypoint = match normalize_writable(tool_dir.join(&manifest.entrypoint)) {
            Ok(entrypoint) => entrypoint,
            Err(_) => {
                return Ok(EngineResult::fail(
                    "dynamic tool entrypoint must be a safe relative path",
                ));
            }
        };
        if !path_starts_with(&entrypoint, &tool_dir) || !path_starts_with(&entrypoint, &root) {
            return Ok(EngineResult::fail(
                "dynamic tool entrypoint escapes generated tool directory",
            ));
        }
        if !entrypoint.exists() {
            return Ok(EngineResult::fail(format!(
                "dynamic tool entrypoint missing: {}",
                manifest.entrypoint
            )));
        }
        let mut child = Command::new("node")
            .arg(&manifest.entrypoint)
            .current_dir(&tool_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let request = json!({
            "jsonrpc": "2.0",
            "id": "opend-tool-call",
            "method": "invoke",
            "params": {
                "input": input,
                "context": {
                    "session_id": ctx.session_id.as_str(),
                    "project_root": ctx.project_root,
                    "generated_tools_root": self.root,
                    "tool_name": manifest.name,
                    "tool_version": manifest.version
                }
            }
        });
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(serde_json::to_string(&request)?.as_bytes())
                .await?;
            stdin.write_all(b"\n").await?;
        }
        let Some(stdout) = child.stdout.take() else {
            return Ok(EngineResult::fail("failed to capture dynamic tool stdout"));
        };
        let Some(stderr) = child.stderr.take() else {
            return Ok(EngineResult::fail("failed to capture dynamic tool stderr"));
        };
        let stdout_task = tokio::spawn(read_bounded_runtime_output(
            stdout,
            MAX_RUNTIME_OUTPUT_BYTES,
        ));
        let stderr_task = tokio::spawn(read_bounded_runtime_output(
            stderr,
            MAX_RUNTIME_OUTPUT_BYTES,
        ));
        let timeout = Duration::from_secs(DEFAULT_TOOL_TIMEOUT_SECS);
        let status = match time::timeout(timeout, child.wait()).await {
            Ok(status) => status?,
            Err(_) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                let _ = collect_runtime_outputs(stdout_task, stderr_task).await;
                return Ok(EngineResult::fail("dynamic tool timed out"));
            }
        };
        let (stdout, stderr) = match collect_runtime_outputs(stdout_task, stderr_task).await {
            Ok(output) => output,
            Err(error) => {
                return Ok(EngineResult::fail(format!(
                    "failed to read dynamic tool output: {error}"
                )));
            }
        };
        if !status.success() {
            let stderr_text = bounded_runtime_text(&stderr, "stderr");
            return Ok(EngineResult::fail(format!(
                "dynamic tool exited with status {:?}: {}",
                status.code(),
                stderr_text
            )));
        }
        if stdout.truncated {
            return Ok(EngineResult::fail(format!(
                "dynamic tool stdout exceeded {MAX_RUNTIME_OUTPUT_BYTES} bytes before returning JSON"
            )));
        }
        let stdout_text = redact_text(&String::from_utf8_lossy(&stdout.bytes));
        let value = match serde_json::from_str::<Value>(&stdout_text) {
            Ok(value) => value,
            Err(error) => {
                return Ok(EngineResult::fail(format!(
                    "dynamic tool returned malformed JSON: {error}"
                )));
            }
        };
        if let Some(error) = value.get("error").filter(|value| !value.is_null()) {
            return Ok(EngineResult::fail(error.to_string()));
        }
        let result = value.get("result").cloned().unwrap_or(value);
        let stderr_text = bounded_runtime_text(&stderr, "stderr");
        Ok(generated_tool_engine_result(
            &manifest,
            &stderr_text,
            result,
        ))
    }
}

struct BoundedRuntimeOutput {
    bytes: Vec<u8>,
    truncated: bool,
}

async fn read_bounded_runtime_output<R>(
    mut reader: R,
    limit: usize,
) -> io::Result<BoundedRuntimeOutput>
where
    R: AsyncRead + Unpin,
{
    let mut bytes = Vec::new();
    let mut truncated = false;
    let mut buffer = [0u8; 8192];
    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        if bytes.len() < limit {
            let remaining = limit - bytes.len();
            let take = read.min(remaining);
            bytes.extend_from_slice(&buffer[..take]);
            if take < read {
                truncated = true;
            }
        } else {
            truncated = true;
        }
    }
    Ok(BoundedRuntimeOutput { bytes, truncated })
}

async fn collect_runtime_outputs(
    stdout_task: JoinHandle<io::Result<BoundedRuntimeOutput>>,
    stderr_task: JoinHandle<io::Result<BoundedRuntimeOutput>>,
) -> io::Result<(BoundedRuntimeOutput, BoundedRuntimeOutput)> {
    let stdout = join_runtime_output(stdout_task, "stdout").await?;
    let stderr = join_runtime_output(stderr_task, "stderr").await?;
    Ok((stdout, stderr))
}

async fn join_runtime_output(
    task: JoinHandle<io::Result<BoundedRuntimeOutput>>,
    stream: &str,
) -> io::Result<BoundedRuntimeOutput> {
    task.await
        .map_err(|error| io::Error::other(format!("{stream} reader task failed: {error}")))?
}

fn bounded_runtime_text(output: &BoundedRuntimeOutput, label: &str) -> String {
    let mut text = redact_text(&String::from_utf8_lossy(&output.bytes));
    if output.truncated {
        text.push_str(&format!(
            "\n... {label} omitted after {MAX_RUNTIME_OUTPUT_BYTES} bytes ..."
        ));
    }
    text
}

fn generated_tool_engine_result(
    manifest: &GeneratedToolManifest,
    stderr: &str,
    result: Value,
) -> EngineResult {
    let artifact_ref = match artifact_ref_from_result(&result) {
        Ok(reference) => reference,
        Err(error) => return EngineResult::fail(error),
    };
    if document_generate_requires_artifact_ref(manifest) && artifact_ref.is_none() {
        return EngineResult::fail("document.generate tool result must include artifact_ref");
    }
    let summary = generated_tool_summary(&result, artifact_ref.as_ref());
    let mut engine_result = EngineResult::ok(summary).with_data(generated_tool_data(
        manifest,
        stderr,
        &result,
        artifact_ref.as_ref(),
    ));
    if let Some(reference) = artifact_ref {
        engine_result = engine_result.with_artifact(EngineArtifact::ArtifactRef { reference });
    }
    engine_result
}

fn generated_tool_summary(result: &Value, artifact_ref: Option<&ArtifactRef>) -> String {
    result
        .get("output")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .or_else(|| artifact_ref.map(|reference| format!("generated artifact: {}", reference.uri)))
        .unwrap_or_else(|| result.to_string())
}

fn generated_tool_data(
    manifest: &GeneratedToolManifest,
    stderr: &str,
    result: &Value,
    artifact_ref: Option<&ArtifactRef>,
) -> Value {
    let mut data = Map::new();
    data.insert("provider".to_owned(), json!("generated_tool"));
    data.insert("tool".to_owned(), json!(manifest.name));
    data.insert("version".to_owned(), json!(manifest.version));
    data.insert("stderr".to_owned(), json!(stderr));
    if let Some(format) = result.get("format").and_then(Value::as_str) {
        data.insert("format".to_owned(), json!(format));
    }
    if let Some(reference) = artifact_ref {
        if let Ok(value) = serde_json::to_value(reference) {
            data.insert("artifact_ref".to_owned(), value);
        }
    }
    Value::Object(data)
}

fn document_generate_requires_artifact_ref(manifest: &GeneratedToolManifest) -> bool {
    manifest
        .permissions
        .iter()
        .any(|permission| permission.eq_ignore_ascii_case("document.generate"))
}

fn artifact_ref_from_result(result: &Value) -> Result<Option<ArtifactRef>, String> {
    let Some(value) = result.get("artifact_ref") else {
        return Ok(None);
    };
    let Some(object) = value.as_object() else {
        return Err("artifact_ref must be an object".to_owned());
    };
    let uri = required_string(object, "uri")?;
    let mime_type = required_string(object, "mime_type")?;
    let size_bytes = object
        .get("size_bytes")
        .and_then(Value::as_u64)
        .ok_or_else(|| "artifact_ref.size_bytes must be an unsigned integer".to_owned())?;
    let sha256 = required_string(object, "sha256")?;
    Ok(Some(ArtifactRef::new(
        uri,
        mime_type,
        size_bytes,
        sha256,
        optional_string(object, "preview"),
        optional_string(object, "origin"),
        optional_string(object, "trust"),
    )))
}

fn required_string(object: &Map<String, Value>, field: &str) -> Result<String, String> {
    object
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("artifact_ref.{field} must be a non-empty string"))
}

fn optional_string(object: &Map<String, Value>, field: &str) -> Option<String> {
    object
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use opend_protocol::{
        GeneratedToolKind, GeneratedToolRiskLevel, GeneratedToolSourceType, ToolAcquisitionStrategy,
    };

    fn manifest(permissions: Vec<&str>) -> GeneratedToolManifest {
        let now = Utc::now();
        GeneratedToolManifest {
            name: "generate_deck".to_owned(),
            version: "0.1.0".to_owned(),
            description: "Generate a document artifact".to_owned(),
            category: "document_generation".to_owned(),
            risk_level: GeneratedToolRiskLevel::Low,
            entrypoint: "index.js".to_owned(),
            input_schema: json!({"type": "object"}),
            output_schema: json!({"type": "object"}),
            permissions: permissions.into_iter().map(ToOwned::to_owned).collect(),
            runtime: "node-json-rpc".to_owned(),
            created_at: now,
            updated_at: now,
            tool_kind: GeneratedToolKind::Temporary,
            session_id: Some("session-1".to_owned()),
            source_type: GeneratedToolSourceType::Generated,
            acquisition_strategy: ToolAcquisitionStrategy::BuildFromScratch,
        }
    }

    #[test]
    fn artifact_ref_from_result_accepts_document_artifact_metadata() {
        let result = json!({
            "format": "pptx",
            "artifact_ref": {
                "uri": "opend-artifact://session/session-1/abc",
                "mime_type": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
                "size_bytes": 42,
                "sha256": "abc",
                "origin": "generated_tool",
                "trust": "trusted"
            }
        });

        let reference = artifact_ref_from_result(&result)
            .unwrap()
            .expect("artifact ref");

        assert_eq!(reference.uri, "opend-artifact://session/session-1/abc");
        assert_eq!(
            reference.mime_type,
            "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        );
        assert_eq!(reference.size_bytes, 42);
        assert_eq!(reference.sha256, "abc");
        assert_eq!(reference.origin.as_deref(), Some("generated_tool"));
        assert_eq!(reference.trust.as_deref(), Some("trusted"));
    }

    #[test]
    fn artifact_ref_from_result_rejects_malformed_metadata() {
        let error = artifact_ref_from_result(&json!({
            "artifact_ref": {
                "uri": "opend-artifact://session/session-1/abc",
                "mime_type": "application/octet-stream",
                "size_bytes": "42",
                "sha256": "abc"
            }
        }))
        .unwrap_err();

        assert!(error.contains("size_bytes"));
    }

    #[tokio::test]
    async fn bounded_runtime_output_drains_after_limit() {
        let (mut writer, reader) = tokio::io::duplex(8);
        let writer_task = tokio::spawn(async move {
            writer.write_all(&[b'x'; 128]).await.unwrap();
        });

        let output = read_bounded_runtime_output(reader, 16).await.unwrap();
        writer_task.await.unwrap();

        assert_eq!(output.bytes.len(), 16);
        assert!(output.truncated);
    }

    #[test]
    fn generated_tool_data_carries_bounded_artifact_metadata() {
        let manifest = manifest(vec!["document.generate"]);
        let result = json!({
            "format": "docx",
            "artifact_ref": {
                "uri": "opend-artifact://session/session-1/def",
                "mime_type": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                "size_bytes": 10,
                "sha256": "def"
            },
            "unused_large_payload": "not copied into data"
        });
        let reference = artifact_ref_from_result(&result).unwrap().unwrap();

        let data = generated_tool_data(&manifest, "", &result, Some(&reference));

        assert_eq!(data["provider"], "generated_tool");
        assert_eq!(data["tool"], "generate_deck");
        assert_eq!(data["format"], "docx");
        assert_eq!(
            data["artifact_ref"]["uri"],
            "opend-artifact://session/session-1/def"
        );
        assert!(data.get("unused_large_payload").is_none());
    }

    #[test]
    fn generated_tool_engine_result_promotes_artifact_ref() {
        let manifest = manifest(vec!["document.generate"]);
        let engine_result = generated_tool_engine_result(
            &manifest,
            "",
            json!({
                "format": "pptx",
                "artifact_ref": {
                    "uri": "opend-artifact://session/session-1/ghi",
                    "mime_type": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
                    "size_bytes": 99,
                    "sha256": "ghi"
                }
            }),
        );

        assert!(engine_result.is_success());
        assert_eq!(engine_result.data["format"], "pptx");
        assert!(engine_result.artifacts.iter().any(|artifact| {
            matches!(
                artifact,
                EngineArtifact::ArtifactRef { reference }
                    if reference.uri == "opend-artifact://session/session-1/ghi"
                        && reference.size_bytes == 99
            )
        }));
    }

    #[test]
    fn generated_tool_engine_result_fails_document_generate_without_artifact_ref() {
        let manifest = manifest(vec!["document.generate"]);
        let engine_result = generated_tool_engine_result(
            &manifest,
            "",
            json!({
                "format": "pptx",
                "output": "created a deck but did not return artifact metadata"
            }),
        );

        assert!(engine_result.is_failure());
        assert!(engine_result.summary.contains("artifact_ref"));
    }

    #[test]
    fn document_generate_requires_artifact_ref_permission_contract() {
        assert!(document_generate_requires_artifact_ref(&manifest(vec![
            "document.generate"
        ])));
        assert!(!document_generate_requires_artifact_ref(&manifest(vec![
            "document.read"
        ])));
    }
}
