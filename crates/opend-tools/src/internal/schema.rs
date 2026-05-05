use super::*;

pub(super) fn core_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        tool_definition(
            "read_file",
            "Read a UTF-8 file, optionally by line range.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Workspace-relative file path."},
                    "start_line": {"type": "integer", "minimum": 1},
                    "end_line": {"type": "integer", "minimum": 1}
                },
                "required": ["path"]
            }),
        ),
        tool_definition(
            "list_directory",
            "List directory entries.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Workspace-relative directory path."},
                    "recursive": {"type": "boolean"}
                }
            }),
        ),
        tool_definition(
            "find_files",
            "Find files using a glob-like pattern.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string"},
                    "path": {"type": "string"}
                },
                "required": ["pattern"]
            }),
        ),
        tool_definition(
            "search_files",
            "Search file contents using a regular expression.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string"},
                    "path": {"type": "string"}
                },
                "required": ["pattern"]
            }),
        ),
        tool_definition(
            "show_diff",
            "Show a unified diff for a file and replacement text or file.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "new_text": {"type": "string"},
                    "content": {"type": "string"},
                    "new_path": {"type": "string"}
                },
                "required": ["path"]
            }),
        ),
        tool_definition(
            "preview_mutation",
            "Preview a file mutation and return diff plus hashes without writing.",
            PermissionLevel::Write,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "mutation": {
                        "type": "object",
                        "description": "Tagged mutation request with write, replace, or patch operation."
                    },
                    "expected_hash": {"type": "string"},
                    "context_lines": {"type": "integer", "minimum": 0}
                },
                "required": ["path", "mutation"]
            }),
        ),
        tool_definition(
            "apply_mutation",
            "Apply a file mutation with hash validation and return diff plus hashes.",
            PermissionLevel::Write,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "mutation": {
                        "type": "object",
                        "description": "Tagged mutation request with write, replace, or patch operation."
                    },
                    "expected_hash": {"type": "string"},
                    "context_lines": {"type": "integer", "minimum": 0}
                },
                "required": ["path", "mutation"]
            }),
        ),
        tool_definition(
            "write_file",
            "Write a UTF-8 file and record file hashes and diff.",
            PermissionLevel::Write,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "content": {"type": "string"},
                    "expected_hash": {"type": "string"}
                },
                "required": ["path", "content"]
            }),
        ),
        tool_definition(
            "edit_file",
            "Replace exact text in a file and record file hashes.",
            PermissionLevel::Write,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "old_text": {"type": "string"},
                    "new_text": {"type": "string"},
                    "expected_hash": {"type": "string"}
                },
                "required": ["path", "old_text", "new_text"]
            }),
        ),
        tool_definition(
            "apply_patch",
            "Apply a unified diff patch with hunk context checks and record file hashes.",
            PermissionLevel::Write,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "patch": {"type": "string", "description": "Unified diff patch text."},
                    "dry_run": {"type": "boolean"},
                    "expected_hash": {"type": "string"},
                    "before_hash": {"type": "string"}
                },
                "required": ["path", "patch"]
            }),
        ),
        tool_definition(
            "run_command",
            "Run a non-interactive command with timeout, cwd boundary, and captured output.",
            PermissionLevel::Execute,
            json!({
                "type": "object",
                "properties": {
                    "command": {
                        "description": "Shell command text or an argv array.",
                        "anyOf": [
                            {"type": "string"},
                            {"type": "array", "items": {"type": "string"}}
                        ]
                    },
                    "shell": {"type": "boolean"},
                    "cwd": {"type": "string"},
                    "timeout": {"type": "integer", "minimum": 1}
                },
                "required": ["command"]
            }),
        ),
    ]
}

pub(super) fn tool_definition(
    name: &str,
    description: &str,
    permission_level: PermissionLevel,
    parameters_schema: Value,
) -> ToolDefinition {
    ToolDefinition {
        name: name.to_owned(),
        description: description.to_owned(),
        parameters_schema,
        permission_level,
    }
}
