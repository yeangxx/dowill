use crate::ToolsResult;
use opend_credentials::redact_text;
use opend_protocol::{GeneratedToolManifest, ToolContext, ToolResult};
use serde_json::{json, Value};
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command, time};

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
        ctx: ToolContext,
        input: Value,
    ) -> ToolResult {
        match self.invoke_inner(tool_dir, manifest, ctx, input).await {
            Ok(result) => result,
            Err(error) => ToolResult::fail(format!("dynamic tool invocation failed: {error}")),
        }
    }

    async fn invoke_inner(
        &self,
        tool_dir: PathBuf,
        manifest: GeneratedToolManifest,
        ctx: ToolContext,
        input: Value,
    ) -> ToolsResult<ToolResult> {
        if !tool_dir.starts_with(&self.root) {
            return Ok(ToolResult::fail(
                "dynamic tool directory escapes generated tools root",
            ));
        }
        let entrypoint = tool_dir.join(&manifest.entrypoint);
        if !entrypoint.exists() {
            return Ok(ToolResult::fail(format!(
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
        let timeout = Duration::from_secs(DEFAULT_TOOL_TIMEOUT_SECS);
        let output = match time::timeout(timeout, child.wait_with_output()).await {
            Ok(output) => output?,
            Err(_) => return Ok(ToolResult::fail("dynamic tool timed out")),
        };
        let stdout = limit_bytes(output.stdout);
        let stderr = limit_bytes(output.stderr);
        if !output.status.success() {
            return Ok(ToolResult::fail(format!(
                "dynamic tool exited with status {:?}: {}",
                output.status.code(),
                redact_text(&String::from_utf8_lossy(&stderr))
            )));
        }
        let stdout_text = redact_text(&String::from_utf8_lossy(&stdout));
        let value = match serde_json::from_str::<Value>(&stdout_text) {
            Ok(value) => value,
            Err(error) => {
                return Ok(ToolResult::fail(format!(
                    "dynamic tool returned malformed JSON: {error}"
                )));
            }
        };
        if let Some(error) = value.get("error").filter(|value| !value.is_null()) {
            return Ok(ToolResult::fail(error.to_string()));
        }
        let result = value.get("result").cloned().unwrap_or(value);
        Ok(ToolResult {
            success: true,
            output: result
                .get("output")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| result.to_string()),
            error: None,
            metadata: json!({
                "provider": "generated_tool",
                "tool": manifest.name,
                "version": manifest.version,
                "stderr": redact_text(&String::from_utf8_lossy(&stderr))
            }),
            command: None,
            file_changes: Vec::new(),
        })
    }
}

fn limit_bytes(mut bytes: Vec<u8>) -> Vec<u8> {
    if bytes.len() > MAX_RUNTIME_OUTPUT_BYTES {
        bytes.truncate(MAX_RUNTIME_OUTPUT_BYTES);
    }
    bytes
}
