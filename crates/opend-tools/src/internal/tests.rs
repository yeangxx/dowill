use super::*;
use tempfile::tempdir;

fn registry(root: &Path) -> BuiltInToolRegistry {
    BuiltInToolRegistry::new(ToolRuntimeConfig::new(root)).unwrap()
}

#[test]
fn built_in_tool_schemas_include_properties() {
    let definitions = core_tool_definitions();
    for definition in &definitions {
        assert_eq!(definition.parameters_schema["type"], "object");
        assert!(
            definition
                .parameters_schema
                .get("properties")
                .and_then(Value::as_object)
                .is_some_and(|properties| !properties.is_empty()),
            "tool {} must declare JSON schema properties",
            definition.name
        );
    }

    let run_command = definitions
        .iter()
        .find(|definition| definition.name == "run_command")
        .unwrap();
    let command_schema = &run_command.parameters_schema["properties"]["command"];
    let variants = command_schema["anyOf"].as_array().unwrap();
    assert_eq!(variants.len(), 2);
    assert_eq!(variants[0]["type"], "string");
    assert_eq!(variants[1]["type"], "array");
    assert_eq!(variants[1]["items"]["type"], "string");
}

#[test]
fn truncate_text_preserves_utf8_boundaries() {
    let text = "中文🙂".repeat(20);

    let (truncated, was_truncated) = truncate_text(&text, 11);

    assert!(was_truncated);
    assert!(std::str::from_utf8(truncated.as_bytes()).is_ok());
    assert!(truncated.contains("omitted"));
}

#[cfg(windows)]
#[test]
fn path_prefix_check_accepts_windows_extended_prefix() {
    let path = Path::new(r"\\?\F:\workspace\testspace\test1\.opend\config.yaml");
    let root = Path::new(r"F:\workspace\testspace\test1");

    assert!(path_starts_with(path, root));
}

#[tokio::test]
async fn read_file_blocks_ignored_paths() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join(".env"), "secret").unwrap();
    let registry = registry(dir.path());

    let result = registry
        .execute_named("read_file", json!({"path": ".env"}))
        .await;

    assert!(!result.success);
    assert!(result.error.unwrap().contains("ignored"));
}

#[tokio::test]
async fn edit_file_records_hashes_and_diff() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
    let registry = registry(dir.path());

    let result = registry
        .execute_named(
            "edit_file",
            json!({"path": "a.txt", "old_text": "hello", "new_text": "world"}),
        )
        .await;

    assert!(result.success, "{result:?}");
    assert_eq!(
        fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "world\n"
    );
    assert_eq!(result.file_changes.len(), 1);
    assert!(result.file_changes[0].before_hash.is_some());
    assert!(result.file_changes[0].after_hash.is_some());
}

#[tokio::test]
async fn write_file_records_hashes_diff_and_creates_parent() {
    let dir = tempdir().unwrap();
    let registry = registry(dir.path());

    let result = registry
        .execute_named(
            "write_file",
            json!({"path": "nested/a.txt", "content": "hello\n"}),
        )
        .await;

    assert!(result.success, "{result:?}");
    assert_eq!(
        fs::read_to_string(dir.path().join("nested").join("a.txt")).unwrap(),
        "hello\n"
    );
    assert_eq!(result.file_changes.len(), 1);
    assert!(result.file_changes[0].before_hash.is_some());
    assert!(result.file_changes[0].after_hash.is_some());
    assert!(result.file_changes[0]
        .diff
        .as_ref()
        .unwrap()
        .contains("+hello"));
}

#[tokio::test]
async fn write_file_blocks_ignored_paths() {
    let dir = tempdir().unwrap();
    let registry = registry(dir.path());

    let result = registry
        .execute_named("write_file", json!({"path": ".env", "content": "secret"}))
        .await;

    assert!(!result.success);
    assert!(result.error.unwrap().contains("ignored"));
    assert!(!dir.path().join(".env").exists());
}

#[test]
fn tool_logs_are_redacted() {
    let dir = tempdir().unwrap();

    append_plugin_log(dir.path(), "api_key=sk-secret123456789");

    let text = fs::read_to_string(
        dir.path()
            .join(".opend")
            .join("logs")
            .join("plugins")
            .join("loader.log"),
    )
    .unwrap();
    assert!(text.contains("[REDACTED]"));
    assert!(!text.contains("sk-secret123456789"));
}

#[tokio::test]
async fn write_file_blocks_path_traversal() {
    let dir = tempdir().unwrap();
    let registry = registry(dir.path());

    let result = registry
        .execute_named(
            "write_file",
            json!({"path": "../outside.txt", "content": "nope"}),
        )
        .await;

    assert!(!result.success);
    assert!(result.error.unwrap().contains("outside project root"));
    assert!(!dir.path().parent().unwrap().join("outside.txt").exists());
}

#[tokio::test]
async fn list_directory_skips_ignored_entries() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("visible.txt"), "ok").unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    fs::write(dir.path().join(".git").join("config"), "ignored").unwrap();
    let registry = registry(dir.path());

    let result = registry
        .execute_named("list_directory", json!({"path": ".", "recursive": true}))
        .await;

    assert!(result.success, "{result:?}");
    assert!(result.output.contains("visible.txt"));
    assert!(!result.output.contains(".git"));
}

#[tokio::test]
async fn find_and_search_files_respect_patterns() {
    let dir = tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src").join("main.rs"), "fn main() {}\n").unwrap();
    fs::write(dir.path().join("README.md"), "OpenD\n").unwrap();
    let registry = registry(dir.path());

    let found = registry
        .execute_named("find_files", json!({"pattern": "*.rs", "path": "src"}))
        .await;
    assert!(found.success, "{found:?}");
    assert!(found.output.contains("main.rs"));

    let searched = registry
        .execute_named(
            "search_files",
            json!({"pattern": "main", "include": "*.rs"}),
        )
        .await;
    assert!(searched.success, "{searched:?}");
    assert!(searched.output.contains("src/main.rs:1"));
}

#[tokio::test]
async fn show_diff_reports_changes() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
    let registry = registry(dir.path());

    let result = registry
        .execute_named("show_diff", json!({"path": "a.txt", "new_text": "world\n"}))
        .await;

    assert!(result.success, "{result:?}");
    assert!(result.output.contains("-hello"));
    assert!(result.output.contains("+world"));
}

#[tokio::test]
async fn preview_mutation_returns_hashes_and_diff_without_writing() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
    let registry = registry(dir.path());

    let result = registry
        .execute_named(
            "preview_mutation",
            json!({
                "path": "a.txt",
                "mutation": {
                    "kind": "write",
                    "content": "world\n"
                }
            }),
        )
        .await;

    assert!(result.success, "{result:?}");
    assert!(result.output.contains("-hello"));
    assert!(result.output.contains("+world"));
    assert!(result.metadata["before_hash"].is_string());
    assert!(result.metadata["after_hash"].is_string());
    assert_eq!(
        fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "hello\n"
    );
}

#[tokio::test]
async fn apply_mutation_writes_file_and_records_change() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
    let registry = registry(dir.path());

    let result = registry
        .execute_named(
            "apply_mutation",
            json!({
                "path": "a.txt",
                "mutation": {
                    "kind": "replace",
                    "old_text": "hello",
                    "new_text": "world"
                }
            }),
        )
        .await;

    assert!(result.success, "{result:?}");
    assert_eq!(
        fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "world\n"
    );
    assert_eq!(result.file_changes.len(), 1);
    assert!(result.output.contains("replaced 1 occurrence"));
}

#[tokio::test]
async fn apply_patch_updates_file_and_records_hashes() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
    let registry = registry(dir.path());
    let patch = "--- a.txt\n+++ a.txt\n@@ -1,1 +1,1 @@\n-hello\n+world\n";

    let result = registry
        .execute_named("apply_patch", json!({"path": "a.txt", "patch": patch}))
        .await;

    assert!(result.success, "{result:?}");
    assert_eq!(
        fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "world\n"
    );
    assert_eq!(result.file_changes.len(), 1);
    assert!(result.file_changes[0].before_hash.is_some());
    assert!(result.file_changes[0].after_hash.is_some());
}

#[tokio::test]
async fn apply_patch_uses_hunk_position_for_repeated_lines() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "same\nkeep\nsame\nend\n").unwrap();
    let registry = registry(dir.path());
    let patch = "--- a.txt\n+++ a.txt\n@@ -3,2 +3,2 @@\n-same\n+changed\n end\n";

    let result = registry
        .execute_named("apply_patch", json!({"path": "a.txt", "patch": patch}))
        .await;

    assert!(result.success, "{result:?}");
    assert_eq!(
        fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "same\nkeep\nchanged\nend\n"
    );
}

#[tokio::test]
async fn apply_patch_rejects_context_mismatch() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "alpha\nbeta\n").unwrap();
    let registry = registry(dir.path());
    let patch = "--- a.txt\n+++ a.txt\n@@ -1,2 +1,2 @@\n alpha\n-gamma\n+delta\n";

    let result = registry
        .execute_named("apply_patch", json!({"path": "a.txt", "patch": patch}))
        .await;

    assert!(!result.success);
    assert!(result.error.unwrap().contains("patch_conflict"));
    assert_eq!(
        fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "alpha\nbeta\n"
    );
}

#[tokio::test]
async fn apply_patch_dry_run_does_not_write_file() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
    let registry = registry(dir.path());
    let patch = "--- a.txt\n+++ a.txt\n@@ -1 +1 @@\n-hello\n+world\n";

    let result = registry
        .execute_named(
            "apply_patch",
            json!({"path": "a.txt", "patch": patch, "dry_run": true}),
        )
        .await;

    assert!(result.success, "{result:?}");
    assert!(result.file_changes.is_empty());
    assert_eq!(
        fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "hello\n"
    );
}

#[tokio::test]
async fn apply_patch_rejects_hash_mismatch() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
    let registry = registry(dir.path());
    let patch = "--- a.txt\n+++ a.txt\n@@ -1 +1 @@\n-hello\n+world\n";

    let result = registry
        .execute_named(
            "apply_patch",
            json!({"path": "a.txt", "patch": patch, "expected_hash": "not-the-current-hash"}),
        )
        .await;

    assert!(!result.success);
    assert!(result.error.unwrap().contains("hash mismatch"));
    assert_eq!(
        fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "hello\n"
    );
}

#[tokio::test]
async fn apply_patch_supports_multiple_hunks_and_crlf() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "one\r\ntwo\r\nthree\r\nfour\r\n").unwrap();
    let registry = registry(dir.path());
    let before_hash = sha256_hex("one\r\ntwo\r\nthree\r\nfour\r\n".as_bytes());
    let patch = "--- a.txt\r\n+++ a.txt\r\n@@ -1,2 +1,2 @@\r\n one\r\n-two\r\n+TWO\r\n@@ -4 +4 @@\r\n-four\r\n+FOUR\r\n";

    let result = registry
        .execute_named(
            "apply_patch",
            json!({"path": "a.txt", "patch": patch, "before_hash": before_hash}),
        )
        .await;

    assert!(result.success, "{result:?}");
    assert_eq!(
        fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "one\r\nTWO\r\nthree\r\nFOUR\r\n"
    );
}

#[tokio::test]
async fn run_command_captures_output_without_shell() {
    let dir = tempdir().unwrap();
    let registry = registry(dir.path());

    let command = if cfg!(windows) {
        json!(["cmd", "/C", "echo", "hello"])
    } else {
        json!(["printf", "hello"])
    };
    let result = registry
        .execute_named("run_command", json!({"command": command, "timeout": 5}))
        .await;

    assert!(result.success, "{result:?}");
    assert!(result.output.contains("hello"));
    assert_eq!(result.command.unwrap().exit_code, Some(0));
}

#[tokio::test]
async fn path_traversal_is_blocked() {
    let dir = tempdir().unwrap();
    let registry = registry(dir.path());

    let result = registry
        .execute_named("read_file", json!({"path": "../outside.txt"}))
        .await;

    assert!(!result.success);
    assert!(result.error.unwrap().contains("outside project root"));
}

#[tokio::test]
async fn project_registry_loads_plugin_manifest_tools() {
    let dir = tempdir().unwrap();
    let plugin_dir = dir.path().join(".opend").join("plugins").join("example");
    fs::create_dir_all(&plugin_dir).unwrap();
    fs::write(
        plugin_dir.join("plugin.json"),
        serde_json::to_string(&json!({
            "schema_version": "opend.plugin.v1",
            "id": "example.plugin",
            "name": "Example",
            "version": "0.1.0",
            "entrypoint": {"kind": "command", "command": ["example"]},
            "tools": [{
                "name": "echo",
                "description": "Echo input",
                "parameters_schema": {"type": "object"},
                "permission_level": "read"
            }]
        }))
        .unwrap(),
    )
    .unwrap();

    let registry = ProjectToolRegistry::new(ToolRuntimeConfig::new(dir.path()))
        .await
        .unwrap();
    let tools = registry.list_tools();

    assert!(tools.iter().any(|tool| tool.name == "example.plugin.echo"));
    let result = registry
        .execute_named("example.plugin.echo", json!({"text": "hello"}))
        .await;
    assert!(!result.success);
    assert!(result.error.unwrap().contains("plugin tool execution"));
}

#[tokio::test]
async fn plugin_manifest_rejects_invalid_entrypoints() {
    let dir = tempdir().unwrap();
    let plugin_dir = dir.path().join(".opend").join("plugins").join("bad");
    fs::create_dir_all(&plugin_dir).unwrap();
    fs::write(
        plugin_dir.join("plugin.json"),
        serde_json::to_string(&json!({
            "schema_version": "opend.plugin.v1",
            "id": "bad.plugin",
            "name": "Bad",
            "version": "0.1.0",
            "entrypoint": {"kind": "command", "command": []}
        }))
        .unwrap(),
    )
    .unwrap();

    let error = match ProjectToolRegistry::new(ToolRuntimeConfig::new(dir.path())).await {
        Ok(_) => panic!("invalid plugin entrypoint should fail"),
        Err(error) => error,
    };

    assert!(error
        .to_string()
        .contains("plugin command entrypoint must not be empty"));
}

#[tokio::test]
async fn plugin_manifest_rejects_wasm_entrypoint_that_escapes_project() {
    let dir = tempdir().unwrap();
    let plugin_dir = dir.path().join(".opend").join("plugins").join("bad");
    fs::create_dir_all(&plugin_dir).unwrap();
    fs::write(
        plugin_dir.join("plugin.json"),
        serde_json::to_string(&json!({
            "schema_version": "opend.plugin.v1",
            "id": "bad.plugin",
            "name": "Bad",
            "version": "0.1.0",
            "entrypoint": {"kind": "wasm", "module": "../../outside.wasm"}
        }))
        .unwrap(),
    )
    .unwrap();

    let error = match ProjectToolRegistry::new(ToolRuntimeConfig::new(dir.path())).await {
        Ok(_) => panic!("escaping wasm entrypoint should fail"),
        Err(error) => error,
    };

    assert!(error
        .to_string()
        .contains("plugin wasm module escapes project root"));
}

#[test]
fn mcp_tool_name_parses_provider_prefix() {
    assert_eq!(
        parse_mcp_tool_name("mcp.filesystem.read_file"),
        Some(("filesystem", "read_file"))
    );
    assert_eq!(parse_mcp_tool_name("read_file"), None);
}

#[tokio::test]
async fn mcp_message_round_trips_content_length_frame() {
    let (mut writer, mut reader) = tokio::io::duplex(1024);
    write_mcp_message(
        &mut writer,
        json!({"jsonrpc": "2.0", "id": 1, "result": {"ok": true}}),
    )
    .await
    .unwrap();
    drop(writer);

    let message = read_mcp_message(&mut reader).await.unwrap();

    assert_eq!(message["id"], 1);
    assert_eq!(message["result"]["ok"], true);
}

#[tokio::test]
async fn mcp_response_timeout_returns_stable_error() {
    let (_writer, mut reader) = tokio::io::duplex(1024);

    let error = read_mcp_response_with_timeout(&mut reader, 1, Duration::from_millis(10))
        .await
        .unwrap_err();

    assert!(error.to_string().contains("MCP request timed out"));
}
