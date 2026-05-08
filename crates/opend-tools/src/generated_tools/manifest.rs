use crate::ToolsResult;
use opend_protocol::{GeneratedToolManifest, GeneratedToolMetadata, GeneratedToolTests};
use serde::Serialize;
use std::{fs, path::Path};

pub fn read_manifest(tool_dir: &Path) -> ToolsResult<GeneratedToolManifest> {
    read_json(&tool_dir.join("manifest.json"))
}

pub fn read_metadata(tool_dir: &Path) -> ToolsResult<GeneratedToolMetadata> {
    read_json(&tool_dir.join("metadata.json"))
}

pub fn read_tests(tool_dir: &Path) -> ToolsResult<GeneratedToolTests> {
    read_json(&tool_dir.join("tests.json"))
}

pub fn write_manifest(tool_dir: &Path, manifest: &GeneratedToolManifest) -> ToolsResult<()> {
    write_json(&tool_dir.join("manifest.json"), manifest)
}

pub fn write_metadata(tool_dir: &Path, metadata: &GeneratedToolMetadata) -> ToolsResult<()> {
    write_json(&tool_dir.join("metadata.json"), metadata)
}

pub fn write_tests(tool_dir: &Path, tests: &GeneratedToolTests) -> ToolsResult<()> {
    write_json(&tool_dir.join("tests.json"), tests)
}

pub fn write_entrypoint(tool_dir: &Path, entrypoint: &str, content: &str) -> ToolsResult<()> {
    let path = tool_dir.join(entrypoint);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)?;
    Ok(())
}

fn read_json<T>(path: &Path) -> ToolsResult<T>
where
    T: serde::de::DeserializeOwned,
{
    let text = fs::read_to_string(path)?;
    serde_json::from_str(&text).map_err(Into::into)
}

fn write_json<T>(path: &Path, value: &T) -> ToolsResult<()>
where
    T: Serialize,
{
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(value)?;
    fs::write(path, text)?;
    Ok(())
}
