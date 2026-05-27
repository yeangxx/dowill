use crate::{
    DynamicToolPolicy, DynamicToolRegistry, ToolDiscoveryEngine, ToolFactory,
    ToolFactoryInstallRequest, ToolsResult,
};
use opend_file_engine::read_document_tool_schema;
use opend_file_engine::ArtifactRuntimeConfig;
use opend_protocol::{
    capability_tag, EngineActionDefinition, EngineActionSideEffect, EngineContext, EngineResult,
    GeneratedToolKind, GeneratedToolRiskLevel, PermissionLevel, ToolProposal,
};
use serde_json::{json, Value};
use sha2::Digest;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::Mutex as AsyncMutex;

#[derive(Clone, Debug)]
pub struct ToolEngine {
    project_root: PathBuf,
    session_root: Option<PathBuf>,
    artifact_config: ArtifactRuntimeConfig,
    dynamic_settings: opend_config::DynamicToolSettings,
    generated_tools: Option<Arc<AsyncMutex<DynamicToolRegistry>>>,
}

#[derive(Clone, Debug)]
pub struct ToolFactoryExecutionInput {
    pub built_in_tools: Vec<EngineActionDefinition>,
    pub mcp_tools: Vec<EngineActionDefinition>,
    pub available_tools: Vec<EngineActionDefinition>,
    pub invocation_context: EngineContext,
}

impl ToolEngine {
    pub fn new(
        project_root: impl AsRef<Path>,
        session_root: Option<PathBuf>,
        artifact_config: ArtifactRuntimeConfig,
        dynamic_settings: opend_config::DynamicToolSettings,
    ) -> ToolsResult<Self> {
        let project_root = project_root.as_ref().to_path_buf();
        let dynamic_policy = DynamicToolPolicy::new(dynamic_settings.clone());
        let generated_tools = if dynamic_policy.enabled()
            && !dynamic_policy
                .settings
                .generated_tools_root_path
                .trim()
                .is_empty()
        {
            DynamicToolRegistry::load(&project_root, dynamic_policy, true)?
        } else {
            None
        };
        let generated_tools = generated_tools.map(|registry| Arc::new(AsyncMutex::new(registry)));
        Ok(Self {
            project_root,
            session_root,
            artifact_config,
            dynamic_settings,
            generated_tools,
        })
    }

    pub fn dynamic_creation_enabled(&self) -> bool {
        self.dynamic_settings.enable_dynamic_tool_creation
    }

    pub fn factory_tool_definitions(&self) -> Vec<EngineActionDefinition> {
        if self.dynamic_creation_enabled() {
            dynamic_factory_tool_definitions()
        } else {
            Vec::new()
        }
    }

    pub fn default_generated_tool_context(&self) -> EngineContext {
        EngineContext {
            session_id: opend_protocol::SessionId::from("dynamic-tool"),
            project_root: self.project_root.display().to_string(),
        }
    }

    pub async fn list_generated_tools(&self) -> Vec<EngineActionDefinition> {
        let Some(generated_tools) = self.generated_tools.as_ref() else {
            return Vec::new();
        };
        generated_tools.lock().await.list_tools()
    }

    pub async fn invoke_generated_tool(
        &self,
        name: &str,
        ctx: EngineContext,
        arguments: Value,
    ) -> Option<EngineResult> {
        let generated_tools = self.generated_tools.as_ref()?;
        let invocation = {
            let generated_tools = generated_tools.lock().await;
            generated_tools.invocation(name)
        }?;
        let (runtime, tool_dir, manifest) = invocation;
        Some(runtime.invoke(tool_dir, manifest, ctx, arguments).await)
    }

    pub async fn execute_factory_tool(
        &self,
        name: &str,
        arguments: Value,
        input: ToolFactoryExecutionInput,
    ) -> EngineResult {
        let Some(generated_tools) = self.generated_tools.as_ref() else {
            return EngineResult::fail("dynamic tool creation is not configured");
        };
        match name {
            "tool_registry_list" => EngineResult::ok(
                serde_json::to_string_pretty(
                    &generated_tools
                        .lock()
                        .await
                        .list_tools()
                        .into_iter()
                        .map(|tool| {
                            json!({
                                "name": tool.name,
                                "description": tool.description,
                                "permission_level": tool.permission_level,
                            })
                        })
                        .collect::<Vec<_>>(),
                )
                .unwrap_or_else(|_| "[]".to_owned()),
            ),
            "tool_discovery_analysis" => {
                let task = arguments
                    .get("task_description")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let generated_tool_definitions = generated_tools.lock().await.list_tools();
                let engine = ToolDiscoveryEngine::new(
                    input.built_in_tools,
                    generated_tool_definitions,
                    input.mcp_tools,
                );
                let candidates = engine.discover(task);
                EngineResult::ok(serde_json::to_string_pretty(&candidates).unwrap_or_default())
            }
            "tool_factory_install" => {
                let mut arguments = arguments;
                if let Err(error) = self.resolve_tool_factory_source(
                    &mut arguments,
                    &input.invocation_context.session_id,
                ) {
                    return EngineResult::fail(error);
                }
                let request = match parse_tool_factory_install_request(&arguments) {
                    Ok(request) => request,
                    Err(error) => return EngineResult::fail(error),
                };
                let policy = DynamicToolPolicy::new(self.dynamic_settings.clone());
                let mut generated_tools = generated_tools.lock().await;
                let mut factory = ToolFactory {
                    registry: &mut generated_tools,
                    policy,
                    available_tools: input.available_tools,
                };
                match factory.install(request) {
                    Ok(result) => EngineResult::ok(
                        serde_json::to_string_pretty(&json!({
                            "reuse": result.reuse,
                            "validation": result.validation,
                            "manifest": result.manifest,
                            "registered": result.registered
                        }))
                        .unwrap_or_default(),
                    ),
                    Err(error) => EngineResult::fail(error.to_string()),
                }
            }
            "tool_registry_invoke" => {
                let tool_name = arguments
                    .get("tool_name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let input_value = arguments.get("input").cloned().unwrap_or(Value::Null);
                let invocation = {
                    let generated_tools = generated_tools.lock().await;
                    generated_tools.invocation(tool_name)
                };
                match invocation {
                    Some((runtime, tool_dir, manifest)) => {
                        runtime
                            .invoke(tool_dir, manifest, input.invocation_context, input_value)
                            .await
                    }
                    None => EngineResult::fail(format!("generated tool not found: {tool_name}")),
                }
            }
            _ => EngineResult::fail(format!("Tool not found: {name}")),
        }
    }

    fn resolve_tool_factory_source(
        &self,
        arguments: &mut Value,
        session_id: &opend_protocol::SessionId,
    ) -> Result<(), String> {
        let source_code = arguments
            .get("source_code")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let source_ref_value = arguments.get("source_ref");
        let source_ref = source_ref_value.and_then(source_ref_uri);
        match (source_code, source_ref) {
            (Some(_), Some(_)) => Err(
                "tool_factory_install accepts exactly one of source_code or source_ref".to_owned(),
            ),
            (Some(_), None) => Ok(()),
            (None, None) => Ok(()),
            (None, Some(uri)) => {
                let session_root = self
                    .session_root
                    .as_ref()
                    .ok_or_else(|| "artifact store is not configured".to_owned())?;
                let bytes = opend_file_engine::read_session_artifact(
                    session_root,
                    session_id,
                    &uri,
                    &self.artifact_config,
                )?;
                validate_source_ref_expectations(source_ref_value, &bytes)?;
                let source_code = String::from_utf8(bytes)
                    .map_err(|error| format!("source_ref is not UTF-8: {error}"))?;
                if let Some(object) = arguments.as_object_mut() {
                    object.remove("source_ref");
                    object.insert("source_code".to_owned(), Value::String(source_code));
                }
                Ok(())
            }
        }
    }
}

fn mutation_tool_input_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": {
                "type": "string",
                "description": "Workspace-relative file path to preview or mutate."
            },
            "kind": {
                "type": "string",
                "enum": ["write", "replace", "patch"],
                "description": "Mutation operation kind. Use write with content, replace with old_text and new_text, or patch with a unified diff patch."
            },
            "content": {
                "type": "string",
                "description": "Full UTF-8 file content when kind=write."
            },
            "old_text": {
                "type": "string",
                "description": "Exact existing text to replace when kind=replace."
            },
            "new_text": {
                "type": "string",
                "description": "Replacement text when kind=replace."
            },
            "replace_all": {
                "type": "boolean",
                "description": "When kind=replace, replace every match when true; otherwise replace one match."
            },
            "patch": {
                "type": "string",
                "description": "Unified diff patch text when kind=patch."
            },
            "mutation": {
                "type": "object",
                "description": "Compatibility nested mutation object. Prefer top-level kind plus operation fields.",
                "oneOf": [
                    {
                        "type": "object",
                        "properties": {
                            "kind": {"type": "string", "enum": ["write"]},
                            "content": {
                                "type": "string",
                                "description": "Full UTF-8 file content."
                            }
                        },
                        "required": ["kind", "content"]
                    },
                    {
                        "type": "object",
                        "properties": {
                            "kind": {"type": "string", "enum": ["replace"]},
                            "old_text": {
                                "type": "string",
                                "description": "Exact existing text to replace."
                            },
                            "new_text": {
                                "type": "string",
                                "description": "Replacement text."
                            },
                            "replace_all": {
                                "type": "boolean",
                                "description": "Replace every match when true; otherwise replace one match."
                            }
                        },
                        "required": ["kind", "old_text", "new_text"]
                    },
                    {
                        "type": "object",
                        "properties": {
                            "kind": {"type": "string", "enum": ["patch"]},
                            "patch": {
                                "type": "string",
                                "description": "Unified diff patch text."
                            }
                        },
                        "required": ["kind", "patch"]
                    }
                ]
            },
            "expected_hash": {
                "type": "string",
                "description": "Optional expected pre-mutation SHA-256 hash."
            },
            "context_lines": {
                "type": "integer",
                "minimum": 0
            }
        },
        "required": ["path"],
        "oneOf": [
            {
                "properties": {
                    "kind": {"type": "string", "enum": ["write"]}
                },
                "required": ["path", "kind", "content"]
            },
            {
                "properties": {
                    "kind": {"type": "string", "enum": ["replace"]}
                },
                "required": ["path", "kind", "old_text", "new_text"]
            },
            {
                "properties": {
                    "kind": {"type": "string", "enum": ["patch"]}
                },
                "required": ["path", "kind", "patch"]
            },
            {
                "required": ["path", "mutation"]
            }
        ]
    })
}

pub fn static_tool_definitions() -> Vec<EngineActionDefinition> {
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
            "project_graph",
            "Inspect workspace project modules, build files, source roots, and recommended verification commands.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Workspace-relative project root path."},
                    "max_depth": {"type": "integer", "minimum": 0},
                    "max_modules": {"type": "integer", "minimum": 1}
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
                    "path": {"type": "string"},
                    "max_results": {"type": "integer", "minimum": 1},
                    "max_depth": {"type": "integer", "minimum": 0},
                    "timeout_ms": {"type": "integer", "minimum": 1, "description": "Optional file walk deadline in milliseconds."}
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
                    "path": {"type": "string"},
                    "include": {"type": "string", "description": "Optional glob-like include filter matched against file names and relative paths."},
                    "max_results": {"type": "integer", "minimum": 1},
                    "max_depth": {"type": "integer", "minimum": 0},
                    "context_lines": {"type": "integer", "minimum": 0},
                    "timeout_ms": {"type": "integer", "minimum": 1, "description": "Optional search deadline in milliseconds."}
                },
                "required": ["pattern"]
            }),
        ),
        tool_definition(
            "symbol_search",
            "Search code symbols and references using the project graph source roots.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Symbol name or identifier fragment."},
                    "path": {"type": "string", "description": "Workspace-relative root path or source file."},
                    "include": {"type": "string", "description": "Optional glob-like include filter matched against file names and relative paths."},
                    "max_results": {"type": "integer", "minimum": 1},
                    "max_depth": {"type": "integer", "minimum": 0},
                    "context_lines": {"type": "integer", "minimum": 0},
                    "timeout_ms": {"type": "integer", "minimum": 1, "description": "Optional index/search deadline in milliseconds."},
                    "project_graph_depth": {"type": "integer", "minimum": 0}
                },
                "required": ["query"]
            }),
        ),
        tool_definition(
            "code_index",
            "Return structured code index candidates for modules, symbols, and references using the project graph source roots.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Symbol name or identifier fragment."},
                    "path": {"type": "string", "description": "Workspace-relative root path or source file."},
                    "include": {"type": "string", "description": "Optional glob-like include filter matched against file names and relative paths."},
                    "module": {"type": "string", "description": "Optional project module path filter."},
                    "kind": {"type": "string", "description": "Optional candidate kind such as symbol, reference, class, interface, function, method, struct, enum, or trait."},
                    "max_results": {"type": "integer", "minimum": 1},
                    "max_depth": {"type": "integer", "minimum": 0},
                    "context_lines": {"type": "integer", "minimum": 0},
                    "timeout_ms": {"type": "integer", "minimum": 1, "description": "Optional index/search deadline in milliseconds."},
                    "project_graph_depth": {"type": "integer", "minimum": 0}
                },
                "required": ["query"]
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
            mutation_tool_input_schema(),
        ),
        tool_definition(
            "apply_mutation",
            "Apply a file mutation with hash validation and return diff plus hashes.",
            PermissionLevel::Write,
            mutation_tool_input_schema(),
        ),
        tool_definition(
            "write_file",
            "Write a UTF-8 file and record file hashes and diff. For large generated content, prefer append_file in smaller chunks instead of one huge content argument.",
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
            "append_file",
            "Append a UTF-8 content chunk to a file and record file hashes without returning a full diff. Use reset=true for the first chunk when replacing or creating a generated file.",
            PermissionLevel::Write,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "content": {"type": "string", "description": "A bounded content chunk, not an entire large artifact."},
                    "expected_hash": {"type": "string"},
                    "reset": {"type": "boolean", "description": "When true, replace the file with this first chunk before later appends."}
                },
                "required": ["path", "content"]
            }),
        ),
        tool_definition(
            "artifact_append",
            "Append a bounded UTF-8 chunk to a staged session artifact. Use reset=true for the first chunk, pass the returned artifact_uri for later chunks, and set finalize=true on the last chunk to receive an immutable artifact_ref.",
            PermissionLevel::Write,
            json!({
                "type": "object",
                "properties": {
                    "content": {"type": "string", "description": "A bounded content chunk, not an entire large artifact."},
                    "artifact_uri": {"type": "string", "description": "The artifact URI returned by the previous artifact_append call."},
                    "mime_type": {"type": "string"},
                    "reset": {"type": "boolean", "description": "When true, start a new artifact staging file with this chunk."},
                    "finalize": {"type": "boolean", "description": "When true, finalize the staged artifact and return artifact_ref."}
                },
                "required": ["content"]
            }),
        ),
        tool_definition(
            "write_file_from_ref",
            "Write a UTF-8 workspace file from a session artifact_ref while preserving path safety, hash validation, and file-change reporting.",
            PermissionLevel::Write,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "content_ref": {
                        "description": "Artifact URI string or artifact_ref object containing uri.",
                        "oneOf": [
                            {"type": "string"},
                            {"type": "object"}
                        ]
                    },
                    "expected_hash": {"type": "string"}
                },
                "required": ["path", "content_ref"]
            }),
        ),
        tool_definition(
            "register_file_artifact",
            "Register an existing workspace file, such as a generated PPTX or PDF, as a session artifact_ref.",
            PermissionLevel::Write,
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "mime_type": {"type": "string"}
                },
                "required": ["path"]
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
            "read_document",
            "Read a document through format routing, specialized parsers, fallback, cache, and a unified Markdown plus structured JSON output.",
            PermissionLevel::Read,
            read_document_tool_schema(),
        ),
        tool_definition(
            "web_research",
            "Research a web task through query planning, provider fanout, page fetching, ranking, compact evidence, failures, and telemetry.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "task": {"type": "string", "description": "Research task or question."},
                    "query": {"type": "string", "description": "Optional explicit search query."},
                    "language": {"type": "string", "description": "Optional language hint such as auto, en, zh-CN."},
                    "region": {"type": "string", "description": "Optional region hint such as auto, US, CN."},
                    "freshness": {"type": "string", "description": "Optional freshness hint such as day, week, month, year."},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}, "description": "Allowed hostnames or parent domains."},
                    "blocked_domains": {"type": "array", "items": {"type": "string"}, "description": "Blocked hostnames or parent domains."},
                    "max_sources": {"type": "integer", "description": "Maximum selected sources to return."},
                    "max_pages": {"type": "integer", "description": "Maximum candidate pages to open."},
                    "search_depth": {"type": "string", "description": "Reserved search depth hint: quick, standard, deep."},
                    "include_raw_content": {"type": "boolean", "description": "Include bounded raw content snippets. Defaults to false."},
                    "render_js": {"type": "boolean", "description": "Reserved for browser-backed rendering; true is unsupported in the MVP."}
                },
                "required": ["task"]
            }),
        ),
        tool_definition(
            "web_source_open",
            "Open a previously selected web source by source_id or URL and return bounded page content.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "source_id": {"type": "string", "description": "Stable source handle from web_research."},
                    "url": {"type": "string", "description": "HTTP or HTTPS URL to open when source_id is unavailable."},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}, "description": "Allowed hostnames or parent domains."},
                    "timeout_ms": {"type": "integer", "description": "Request timeout in milliseconds."},
                    "max_bytes": {"type": "integer", "description": "Maximum retained response body bytes; larger pages are truncated before parsing."},
                    "max_chars": {"type": "integer", "description": "Maximum returned text characters."},
                    "respect_robots": {"type": "boolean", "description": "Check same-origin robots.txt before opening the source. Defaults to runtime search policy."},
                    "render_js": {"type": "boolean", "description": "Reserved for browser-backed rendering; true is unsupported in the MVP."}
                }
            }),
        ),
        tool_definition(
            "web_provider_status",
            "Report web search provider configuration status without exposing provider secrets.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "include_disabled": {"type": "boolean", "description": "Reserved; status currently reports all configured providers."}
                }
            }),
        ),
        tool_definition(
            "search_research",
            "Research a web task through the reusable opend-search engine and return compact evidence, failures, and telemetry.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "task": {"type": "string"},
                    "query": {"type": "string"},
                    "mode": {"type": "string", "description": "quick, research, deep_docs, verify, discover_projects, or extract_structured."},
                    "language": {"type": "string"},
                    "region": {"type": "string"},
                    "freshness": {"type": "string"},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}},
                    "blocked_domains": {"type": "array", "items": {"type": "string"}},
                    "max_sources": {"type": "integer"},
                    "max_pages": {"type": "integer"},
                    "include_raw_content": {"type": "boolean"}
                },
                "required": ["task"]
            }),
        ),
        tool_definition(
            "search_open_source",
            "Open a source returned by search_research or a URL and return bounded untrusted page evidence.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "source_id": {"type": "string"},
                    "url": {"type": "string"},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}},
                    "timeout_ms": {"type": "integer"},
                    "max_bytes": {"type": "integer"},
                    "max_chars": {"type": "integer"},
                    "respect_robots": {"type": "boolean"}
                }
            }),
        ),
        tool_definition(
            "search_browser_open_source",
            "Open a source with browser-backed rendering and return bounded untrusted page evidence when a browser backend is available.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "source_id": {"type": "string"},
                    "url": {"type": "string"},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}},
                    "timeout_ms": {"type": "integer"},
                    "max_bytes": {"type": "integer"},
                    "max_chars": {"type": "integer"}
                }
            }),
        ),
        tool_definition(
            "search_local_index",
            "Search workspace files, configured docs roots, and session text artifacts with a bounded local lexical index.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Local search query."},
                    "roots": {
                        "description": "Workspace-relative directories or files to index for this query.",
                        "oneOf": [
                            {"type": "string"},
                            {"type": "array", "items": {"type": "string"}}
                        ]
                    },
                    "docs_roots": {
                        "description": "Additional workspace-relative docs directories or files to index for this query.",
                        "oneOf": [
                            {"type": "string"},
                            {"type": "array", "items": {"type": "string"}}
                        ]
                    },
                    "include_docs_roots": {"type": "boolean", "description": "When true, include configured docs roots and docs_roots."},
                    "include": {
                        "description": "Optional extensions or glob-like patterns. Defaults to common text/code files.",
                        "oneOf": [
                            {"type": "string"},
                            {"type": "array", "items": {"type": "string"}}
                        ]
                    },
                    "include_artifacts": {"type": "boolean", "description": "When true, include text-like artifacts from the current session artifact manifest."},
                    "artifact_uris": {
                        "description": "Optional session artifact URIs to index instead of all session artifacts.",
                        "oneOf": [
                            {"type": "string"},
                            {"type": "array", "items": {"type": "string"}}
                        ]
                    },
                    "max_results": {"type": "integer", "minimum": 1, "maximum": 10},
                    "max_files": {"type": "integer", "minimum": 1, "maximum": 1000},
                    "max_artifacts": {"type": "integer", "minimum": 1, "maximum": 200},
                    "max_bytes_per_file": {"type": "integer", "minimum": 1}
                },
                "required": ["query"]
            }),
        ),
        tool_definition(
            "search_provider_status",
            "Report opend-search provider configuration and diagnostics without exposing secrets.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "include_disabled": {"type": "boolean", "description": "Reserved; status currently reports all configured providers."}
                }
            }),
        ),
        tool_definition(
            "search_extract_structured",
            "Open a source and run schema-constrained structured extraction with field-level evidence.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "source_id": {"type": "string"},
                    "url": {"type": "string"},
                    "schema_id": {"type": "string", "description": "pricing or api_endpoint."},
                    "strict": {"type": "boolean"},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}},
                    "timeout_ms": {"type": "integer"},
                    "max_bytes": {"type": "integer"}
                }
            }),
        ),
        tool_definition(
            "search_crawl_site",
            "Run controlled site exploration for DeepDocs-style discovery with budgets, failures, and evidence.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "task": {"type": "string"},
                    "start_url": {"type": "string"},
                    "query": {"type": "string"},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}},
                    "max_pages": {"type": "integer"},
                    "max_pages_per_host": {"type": "integer"},
                    "max_depth": {"type": "integer"},
                    "top_k_sources": {"type": "integer"},
                    "discover_sitemaps": {"type": "boolean"},
                    "respect_robots": {"type": "boolean"}
                },
                "required": ["task"]
            }),
        ),
        tool_definition(
            "web_search",
            "Compatibility search wrapper backed by web_research. Results are candidates only; open pages before citing them.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Search query."},
                    "site": {"type": "string", "description": "Optional site/domain restriction."},
                    "top_k": {"type": "integer", "description": "Maximum number of candidates to return."},
                    "language": {"type": "string", "description": "Optional language hint such as auto, en, zh-CN."},
                    "region": {"type": "string", "description": "Optional region hint such as auto, US, CN."},
                    "freshness": {"type": "string", "description": "Optional freshness hint such as day, week, month, year."}
                },
                "required": ["query"]
            }),
        ),
        tool_definition(
            "web_open_page",
            "Open a web page with static HTTP fetching, parse text, headings, code blocks, tables, links, and documentation signals.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "HTTP or HTTPS URL to open."},
                    "render_js": {"type": "boolean", "description": "Reserved for browser-backed rendering; true is unsupported in the MVP."},
                    "timeout_ms": {"type": "integer", "description": "Request timeout in milliseconds."},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}, "description": "Allowed hostnames or parent domains."},
                    "max_bytes": {"type": "integer", "description": "Maximum retained response body bytes; larger pages are truncated before parsing."}
                },
                "required": ["url"]
            }),
        ),
        tool_definition(
            "web_open_page_browser",
            "Open a web page with browser-backed rendering and return bounded untrusted page evidence when a browser backend is available.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "HTTP or HTTPS URL to open."},
                    "timeout_ms": {"type": "integer", "description": "Browser render timeout in milliseconds."},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}, "description": "Allowed hostnames or parent domains."},
                    "max_bytes": {"type": "integer", "description": "Maximum retained rendered body bytes."},
                    "max_chars": {"type": "integer", "description": "Maximum returned text characters."}
                },
                "required": ["url"]
            }),
        ),
        tool_definition(
            "web_extract_links",
            "Open a page and return links, optionally ranked against a task.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "HTTP or HTTPS URL to inspect."},
                    "task": {"type": "string", "description": "Optional task used for relevance ranking."},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}, "description": "Allowed hostnames or parent domains."},
                    "top_k": {"type": "integer", "description": "Maximum number of links to return."}
                },
                "required": ["url"]
            }),
        ),
        tool_definition(
            "web_explore",
            "Run a controlled web exploration from a URL or search query, with budgets, dedupe, relevance ranking, trace, and source evidence.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "task": {"type": "string", "description": "Information goal for the exploration."},
                    "start_url": {"type": "string", "description": "Optional starting URL."},
                    "query": {"type": "string", "description": "Optional web search query used when start_url is absent."},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}, "description": "Allowed hostnames or parent domains."},
                    "max_depth": {"type": "integer", "description": "Maximum link depth to explore."},
                    "max_pages": {"type": "integer", "description": "Maximum pages to open."},
                    "max_pages_per_host": {"type": "integer", "description": "Maximum pages to open per host."},
                    "top_k_sources": {"type": "integer", "description": "Maximum source pages to return."},
                    "timeout_ms": {"type": "integer", "description": "Request timeout in milliseconds."},
                    "discover_sitemaps": {"type": "boolean", "description": "Discover same-origin sitemap.xml and robots.txt sitemap references."},
                    "respect_robots": {"type": "boolean", "description": "Apply basic robots.txt Disallow path blocking when robots.txt is discovered."},
                    "render_js": {"type": "boolean", "description": "Reserved for browser-backed rendering; true is unsupported in the MVP."}
                },
                "required": ["task"]
            }),
        ),
        tool_definition(
            "web_extract_api_spec",
            "Extract API documentation details from an OpenAPI/Swagger document or an API reference HTML page.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "HTTP or HTTPS URL to an API document or spec."},
                    "allowed_domains": {"type": "array", "items": {"type": "string"}, "description": "Allowed hostnames or parent domains."},
                    "timeout_ms": {"type": "integer", "description": "Request timeout in milliseconds."}
                },
                "required": ["url"]
            }),
        ),
        tool_definition(
            "run_command",
            "Run a non-interactive command with timeout, cwd boundary, and captured output. Prefer an argv array with shell=false. On Windows, shell=true runs through cmd.exe; POSIX heredocs are unsupported.",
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
                    "env": {
                        "type": "object",
                        "additionalProperties": {"type": ["string", "null"]},
                        "description": "Optional per-command environment overrides. Null removes a variable."
                    },
                    "timeout": {"type": "integer", "minimum": 1}
                },
                "required": ["command"]
            }),
        ),
    ]
}

pub fn dynamic_factory_tool_definitions() -> Vec<EngineActionDefinition> {
    vec![
        tool_definition(
            "tool_discovery_analysis",
            "Analyze existing built-in, generated, and MCP tools before creating any dynamic tool.",
            PermissionLevel::Read,
            json!({
                "type": "object",
                "properties": {
                    "task_description": {"type": "string"}
                },
                "required": ["task_description"]
            }),
        ),
        tool_definition(
            "tool_factory_install",
            "Install a generated Node.js JSON-RPC tool after reuse and capability-gap analysis, manifest generation, validation, and registry registration. The entrypoint must be a .js file that reads one JSON-RPC request from stdin and writes JSON to stdout.",
            PermissionLevel::Execute,
            json!({
                "type": "object",
                "properties": {
                    "task_description": {"type": "string"},
                    "tool_name": {"type": "string"},
                    "version": {"type": "string"},
                    "tool_kind": {"type": "string", "enum": ["temporary", "persistent"]},
                    "session_id": {"type": "string"},
                    "entrypoint": {"type": "string", "description": "Node.js entrypoint filename, usually index.js. Python, shell, and other runtime entrypoints are not supported by generated tools."},
                    "source_code": {"type": "string", "description": "Complete Node.js JSON-RPC source code. It must read stdin, parse the JSON-RPC request, and print a JSON-RPC response."},
                    "source_ref": {"description": "Artifact URI string or artifact_ref object containing the complete Node.js JSON-RPC source code.", "oneOf": [{"type": "string"}, {"type": "object"}]},
                    "proposal": {
                        "type": "object",
                        "description": "Optional creation rationale. If omitted, OpenD derives a conservative low-risk proposal.",
                        "properties": {
                            "reason": {"type": "string"},
                            "expected_benefit": {"type": "string"},
                            "why_existing_tools_are_insufficient": {"type": "string"},
                            "expected_reusability": {"type": "string"},
                            "estimated_risk": {"type": "string", "enum": ["low", "medium", "high", "critical"]},
                            "proposed_category": {"type": "string"}
                        }
                    },
                    "confirmed_capability_gap": {
                        "type": "boolean",
                        "description": "Set true only when the upstream runtime decision contract has confirmed this is an extend-capability task. Natural-language task text is not sufficient."
                    },
                    "input_schema": {"type": "object"},
                    "output_schema": {"type": "object"}
                },
                "required": ["task_description", "tool_name", "version", "tool_kind", "entrypoint"]
            }),
        ),
        tool_definition(
            "tool_registry_list",
            "List registered generated tools from the dynamic tool registry.",
            PermissionLevel::Read,
            json!({"type": "object", "properties": {}}),
        ),
        tool_definition(
            "tool_registry_invoke",
            "Invoke a registered generated tool through the dynamic tool registry.",
            PermissionLevel::Execute,
            json!({
                "type": "object",
                "properties": {
                    "tool_name": {"type": "string"},
                    "input": {"type": "object"}
                },
                "required": ["tool_name"]
            }),
        ),
    ]
}

pub fn is_dynamic_factory_tool_name(name: &str) -> bool {
    matches!(
        name,
        "tool_discovery_analysis"
            | "tool_factory_install"
            | "tool_registry_list"
            | "tool_registry_invoke"
    )
}

fn parse_tool_factory_install_request(
    arguments: &Value,
) -> Result<ToolFactoryInstallRequest, String> {
    let task_description = required_string(arguments, "task_description")?;
    let tool_name = required_string(arguments, "tool_name")?;
    let version = required_string(arguments, "version")?;
    let entrypoint = required_string(arguments, "entrypoint")?;
    if !entrypoint.to_ascii_lowercase().ends_with(".js") {
        return Err(
            "tool_factory_install supports node-json-rpc tools only; entrypoint must be a .js file"
                .to_owned(),
        );
    }
    if arguments
        .get("source_code")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .is_some()
        && arguments
            .get("source_ref")
            .and_then(source_ref_uri)
            .is_some()
    {
        return Err(
            "tool_factory_install accepts exactly one of source_code or source_ref".to_owned(),
        );
    }
    let source_code = required_string(arguments, "source_code")?;
    let tool_kind = match required_string(arguments, "tool_kind")?.as_str() {
        "temporary" => GeneratedToolKind::Temporary,
        "persistent" => GeneratedToolKind::Persistent,
        other => return Err(format!("unsupported tool_kind: {other}")),
    };
    let proposal = match arguments.get("proposal").cloned() {
        Some(value) => parse_tool_proposal(value)?,
        None => default_tool_proposal(&task_description, &tool_name),
    };
    let session_id = arguments
        .get("session_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            if matches!(tool_kind, GeneratedToolKind::Temporary) {
                Some("session".to_owned())
            } else {
                None
            }
        });
    Ok(ToolFactoryInstallRequest {
        task_description,
        proposal,
        confirmed_capability_gap: arguments
            .get("confirmed_capability_gap")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        tool_kind,
        session_id,
        tool_name,
        version,
        source_code,
        entrypoint,
        input_schema: arguments
            .get("input_schema")
            .cloned()
            .unwrap_or_else(|| json!({"type": "object"})),
        output_schema: arguments
            .get("output_schema")
            .cloned()
            .unwrap_or_else(|| json!({"type": "object"})),
    })
}

fn source_ref_uri(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            value
                .as_object()
                .and_then(|object| object.get("uri"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
        })
}

fn validate_source_ref_expectations(value: Option<&Value>, bytes: &[u8]) -> Result<(), String> {
    let Some(object) = value.and_then(Value::as_object) else {
        return Ok(());
    };
    if let Some(expected_size) = object.get("size_bytes").and_then(Value::as_u64) {
        if expected_size != bytes.len() as u64 {
            return Err(format!(
                "source_ref size mismatch: expected {expected_size}, got {}",
                bytes.len()
            ));
        }
    }
    if let Some(expected_sha) = object
        .get("sha256")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let actual = format!("{:x}", sha2::Sha256::digest(bytes));
        if expected_sha != actual {
            return Err("source_ref sha256 mismatch".to_owned());
        }
    }
    Ok(())
}

fn default_tool_proposal(task_description: &str, tool_name: &str) -> ToolProposal {
    ToolProposal {
        reason: format!("Generated tool for {tool_name}"),
        expected_benefit: "Provide a reusable tool for the requested workflow".to_owned(),
        why_existing_tools_are_insufficient: format!(
            "No existing registered generated tool was selected for: {}",
            task_description.trim()
        ),
        expected_reusability: "Reusable for similar local tasks".to_owned(),
        estimated_risk: GeneratedToolRiskLevel::Low,
        proposed_category: "general".to_owned(),
    }
}

fn parse_tool_proposal(value: Value) -> Result<ToolProposal, String> {
    let risk = value
        .get("estimated_risk")
        .and_then(Value::as_str)
        .unwrap_or("low");
    let estimated_risk = match risk {
        "low" => GeneratedToolRiskLevel::Low,
        "medium" => GeneratedToolRiskLevel::Medium,
        "high" => GeneratedToolRiskLevel::High,
        "critical" => GeneratedToolRiskLevel::Critical,
        other => return Err(format!("unsupported estimated_risk: {other}")),
    };
    Ok(ToolProposal {
        reason: value_string(&value, "reason", "Generated tool"),
        expected_benefit: value_string(&value, "expected_benefit", ""),
        why_existing_tools_are_insufficient: value_string(
            &value,
            "why_existing_tools_are_insufficient",
            "",
        ),
        expected_reusability: value_string(&value, "expected_reusability", ""),
        estimated_risk,
        proposed_category: value_string(&value, "proposed_category", "general"),
    })
}

fn value_string(value: &Value, key: &str, default: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or(default)
        .to_owned()
}

fn required_string(arguments: &Value, key: &str) -> Result<String, String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("{key} is required"))
}

fn tool_definition(
    name: &str,
    description: &str,
    permission_level: PermissionLevel,
    input_schema: Value,
) -> EngineActionDefinition {
    EngineActionDefinition::new(
        name.to_owned(),
        description.to_owned(),
        input_schema,
        permission_level.clone(),
    )
    .with_side_effects(tool_side_effects(name, &permission_level))
    .with_capability_tags(tool_capability_tags(name, &permission_level))
}

fn tool_side_effects(
    name: &str,
    permission_level: &PermissionLevel,
) -> Vec<EngineActionSideEffect> {
    match name {
        "read_file"
        | "list_directory"
        | "project_graph"
        | "find_files"
        | "search_files"
        | "symbol_search"
        | "code_index"
        | "show_diff"
        | "preview_mutation"
        | "read_document"
        | "search_local_index"
        | "web_provider_status"
        | "search_provider_status"
        | "tool_discovery_analysis"
        | "tool_registry_list" => {
            vec![EngineActionSideEffect::Read]
        }
        "apply_mutation"
        | "write_file"
        | "append_file"
        | "artifact_append"
        | "write_file_from_ref"
        | "register_file_artifact"
        | "edit_file"
        | "apply_patch" => {
            vec![EngineActionSideEffect::Write]
        }
        "web_research"
        | "web_source_open"
        | "search_research"
        | "search_open_source"
        | "search_browser_open_source"
        | "search_extract_structured"
        | "search_crawl_site"
        | "web_search"
        | "web_open_page"
        | "web_open_page_browser"
        | "web_extract_links"
        | "web_explore"
        | "web_extract_api_spec" => {
            vec![
                EngineActionSideEffect::Read,
                EngineActionSideEffect::Network,
            ]
        }
        "run_command" => vec![
            EngineActionSideEffect::Read,
            EngineActionSideEffect::Write,
            EngineActionSideEffect::Execute,
        ],
        "tool_factory_install" => {
            vec![
                EngineActionSideEffect::Write,
                EngineActionSideEffect::Execute,
            ]
        }
        "tool_registry_invoke" => vec![EngineActionSideEffect::Execute],
        _ => default_tool_side_effects(permission_level),
    }
}

fn default_tool_side_effects(permission_level: &PermissionLevel) -> Vec<EngineActionSideEffect> {
    match permission_level {
        PermissionLevel::Read => vec![EngineActionSideEffect::Read],
        PermissionLevel::Write => vec![EngineActionSideEffect::Write],
        PermissionLevel::Execute => vec![EngineActionSideEffect::Execute],
    }
}

fn tool_capability_tags(name: &str, permission_level: &PermissionLevel) -> Vec<&'static str> {
    match name {
        "read_file" | "list_directory" | "project_graph" | "find_files" | "search_files"
        | "show_diff" => vec!["project.read"],
        "symbol_search" | "code_index" => vec!["project.read", "code.search", "code.symbols"],
        "search_local_index" => vec![capability_tag::PROJECT_READ, capability_tag::SEARCH_LOCAL],
        "preview_mutation" => vec!["project.write.preview"],
        "apply_mutation"
        | "write_file"
        | "append_file"
        | "artifact_append"
        | "write_file_from_ref"
        | "register_file_artifact"
        | "edit_file"
        | "apply_patch" => {
            vec!["project.write"]
        }
        "web_research" | "search_research" | "web_search" => {
            vec![capability_tag::WEB_SEARCH]
        }
        "search_crawl_site" | "web_explore" => vec![capability_tag::WEB_FETCH],
        "web_provider_status" | "search_provider_status" => vec!["search.diagnostics"],
        "web_source_open"
        | "search_open_source"
        | "web_open_page"
        | "web_extract_links"
        | "web_extract_api_spec" => vec!["web.fetch"],
        "search_browser_open_source" | "web_open_page_browser" => vec!["web.fetch.browser"],
        "search_extract_structured" => vec!["web.fetch", "data.refine"],
        "read_document" => vec!["document.read"],
        "run_command" => vec!["command.execute"],
        "tool_discovery_analysis"
        | "tool_factory_install"
        | "tool_registry_list"
        | "tool_registry_invoke" => vec![
            capability_tag::PLUGIN_CALL,
            capability_tag::TOOL_DYNAMIC_MANAGE,
        ],
        _ => default_tool_capability_tags(permission_level),
    }
}

fn default_tool_capability_tags(permission_level: &PermissionLevel) -> Vec<&'static str> {
    match permission_level {
        PermissionLevel::Read => vec!["project.read"],
        PermissionLevel::Write => vec!["project.write"],
        PermissionLevel::Execute => vec!["command.execute"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_config::DynamicToolSettings;
    use opend_protocol::GeneratedToolsLoadMode;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::fs;
    use tempfile::tempdir;

    fn dynamic_settings(root: &std::path::Path) -> DynamicToolSettings {
        DynamicToolSettings {
            enable_dynamic_tool_creation: true,
            generated_tools_root_path: root.display().to_string(),
            generated_tools_load_mode: GeneratedToolsLoadMode::AutoLowRisk,
            allow_temporary_tools: true,
            allow_persistent_tools: true,
            temporary_tool_ttl_hours: 24,
            cleanup_temporary_tools_on_exit: false,
            require_validation_before_load: true,
        }
    }

    fn write_source_artifact(
        session_root: &std::path::Path,
        session_id: &str,
        source_code: &[u8],
    ) -> String {
        let sha256 = format!("{:x}", Sha256::digest(source_code));
        let dir = session_root.join("artifacts").join(session_id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(&sha256), source_code).unwrap();
        let uri = format!("opend-artifact://session/{session_id}/{sha256}");
        let reference = opend_protocol::ArtifactRef::new(
            uri.clone(),
            "application/javascript",
            source_code.len() as u64,
            sha256,
            None,
            Some("test".to_owned()),
            Some("trusted".to_owned()),
        );
        fs::write(
            dir.join(format!("{}.meta.json", reference.sha256)),
            serde_json::to_vec_pretty(&reference).unwrap(),
        )
        .unwrap();
        uri
    }

    #[test]
    fn dynamic_factory_definitions_keep_public_names() {
        let names = dynamic_factory_tool_definitions()
            .into_iter()
            .map(|definition| definition.name)
            .collect::<Vec<_>>();

        assert_eq!(
            names,
            vec![
                "tool_discovery_analysis",
                "tool_factory_install",
                "tool_registry_list",
                "tool_registry_invoke"
            ]
        );
    }

    fn find_definition<'a>(
        definitions: &'a [EngineActionDefinition],
        name: &str,
    ) -> &'a EngineActionDefinition {
        definitions
            .iter()
            .find(|definition| definition.name == name)
            .unwrap_or_else(|| panic!("{name} definition exists"))
    }

    #[test]
    fn static_tool_definitions_include_phase3_metadata() {
        let definitions = static_tool_definitions();
        for definition in &definitions {
            assert!(
                !definition.side_effects.is_empty(),
                "{} must declare side effects",
                definition.name
            );
            assert!(
                !definition.capability_tags.is_empty(),
                "{} must declare capability tags",
                definition.name
            );
            assert!(
                definition.engine_id.is_none(),
                "{} owner is populated by the engine registry",
                definition.name
            );
        }

        let read_file = find_definition(&definitions, "read_file");
        assert_eq!(read_file.side_effects, vec![EngineActionSideEffect::Read]);
        assert_eq!(read_file.capability_tags, vec!["project.read".to_owned()]);

        let symbol_search = find_definition(&definitions, "symbol_search");
        assert_eq!(
            symbol_search.side_effects,
            vec![EngineActionSideEffect::Read]
        );
        assert_eq!(
            symbol_search.capability_tags,
            vec![
                "project.read".to_owned(),
                "code.search".to_owned(),
                "code.symbols".to_owned()
            ]
        );

        let code_index = find_definition(&definitions, "code_index");
        assert_eq!(code_index.side_effects, vec![EngineActionSideEffect::Read]);
        assert_eq!(
            code_index.capability_tags,
            vec![
                "project.read".to_owned(),
                "code.search".to_owned(),
                "code.symbols".to_owned()
            ]
        );

        let preview_mutation = find_definition(&definitions, "preview_mutation");
        assert_eq!(
            preview_mutation.side_effects,
            vec![EngineActionSideEffect::Read]
        );
        assert_eq!(
            preview_mutation.capability_tags,
            vec!["project.write.preview".to_owned()]
        );

        let write_file = find_definition(&definitions, "write_file");
        assert_eq!(write_file.side_effects, vec![EngineActionSideEffect::Write]);
        assert_eq!(write_file.capability_tags, vec!["project.write".to_owned()]);

        let web_search = find_definition(&definitions, "web_search");
        assert_eq!(
            web_search.side_effects,
            vec![
                EngineActionSideEffect::Read,
                EngineActionSideEffect::Network
            ]
        );
        assert_eq!(web_search.capability_tags, vec!["web.search".to_owned()]);

        let browser_open = find_definition(&definitions, "web_open_page_browser");
        assert_eq!(
            browser_open.side_effects,
            vec![
                EngineActionSideEffect::Read,
                EngineActionSideEffect::Network
            ]
        );
        assert_eq!(
            browser_open.capability_tags,
            vec!["web.fetch.browser".to_owned()]
        );

        let search_extract = find_definition(&definitions, "search_extract_structured");
        assert_eq!(
            search_extract.capability_tags,
            vec!["web.fetch".to_owned(), "data.refine".to_owned()]
        );

        let read_document = find_definition(&definitions, "read_document");
        assert_eq!(
            read_document.capability_tags,
            vec!["document.read".to_owned()]
        );

        let run_command = find_definition(&definitions, "run_command");
        assert_eq!(
            run_command.side_effects,
            vec![
                EngineActionSideEffect::Read,
                EngineActionSideEffect::Write,
                EngineActionSideEffect::Execute
            ]
        );
        assert_eq!(
            run_command.capability_tags,
            vec!["command.execute".to_owned()]
        );
    }

    #[test]
    fn mutation_tool_schemas_expose_flat_operation_contract_with_nested_compatibility() {
        let definitions = static_tool_definitions();
        for name in ["preview_mutation", "apply_mutation"] {
            let definition = find_definition(&definitions, name);
            let mutation_schema = &definition.input_schema["properties"]["mutation"];

            assert_eq!(definition.input_schema["required"], json!(["path"]));
            assert_eq!(
                definition.input_schema["properties"]["kind"]["enum"],
                json!(["write", "replace", "patch"])
            );
            assert!(definition.input_schema["properties"].get("patch").is_some());
            assert!(definition.input_schema["properties"]
                .get("content")
                .is_some());
            assert!(definition.input_schema["properties"]
                .get("old_text")
                .is_some());
            assert!(definition.input_schema["properties"]
                .get("new_text")
                .is_some());
            let top_level_variants = definition.input_schema["oneOf"]
                .as_array()
                .expect("top-level mutation variants");
            assert_eq!(top_level_variants.len(), 4);
            assert_eq!(
                top_level_variants[0]["required"],
                json!(["path", "kind", "content"])
            );
            assert_eq!(
                top_level_variants[1]["required"],
                json!(["path", "kind", "old_text", "new_text"])
            );
            assert_eq!(
                top_level_variants[2]["required"],
                json!(["path", "kind", "patch"])
            );
            assert_eq!(
                top_level_variants[3]["required"],
                json!(["path", "mutation"])
            );
            let variants = mutation_schema["oneOf"]
                .as_array()
                .expect("mutation variants");
            assert_eq!(variants.len(), 3);
            assert_eq!(variants[0]["properties"]["kind"]["enum"], json!(["write"]));
            assert_eq!(variants[0]["required"], json!(["kind", "content"]));
            assert_eq!(
                variants[1]["properties"]["kind"]["enum"],
                json!(["replace"])
            );
            assert_eq!(
                variants[1]["required"],
                json!(["kind", "old_text", "new_text"])
            );
            assert_eq!(variants[2]["properties"]["kind"]["enum"], json!(["patch"]));
            assert_eq!(variants[2]["required"], json!(["kind", "patch"]));
        }
    }

    #[test]
    fn dynamic_factory_definitions_include_phase3_metadata() {
        let definitions = dynamic_factory_tool_definitions();
        for definition in &definitions {
            assert!(
                !definition.side_effects.is_empty(),
                "{} must declare side effects",
                definition.name
            );
            assert_eq!(
                definition.capability_tags,
                vec!["plugin.call".to_owned(), "tool.dynamic.manage".to_owned()],
                "{} must route through plugin/tool capability",
                definition.name
            );
            assert!(
                definition.engine_id.is_none(),
                "{} owner is populated by the engine registry",
                definition.name
            );
        }

        let discovery = find_definition(&definitions, "tool_discovery_analysis");
        assert_eq!(discovery.side_effects, vec![EngineActionSideEffect::Read]);

        let install = find_definition(&definitions, "tool_factory_install");
        assert_eq!(
            install.side_effects,
            vec![
                EngineActionSideEffect::Write,
                EngineActionSideEffect::Execute
            ]
        );

        let invoke = find_definition(&definitions, "tool_registry_invoke");
        assert_eq!(invoke.side_effects, vec![EngineActionSideEffect::Execute]);
    }

    #[test]
    fn tool_factory_install_defaults_missing_proposal_and_temporary_session() {
        let request = parse_tool_factory_install_request(&json!({
            "task_description": "Create a reusable JSON helper for a local workflow",
            "tool_name": "json_helper",
            "version": "0.1.0",
            "tool_kind": "temporary",
            "entrypoint": "index.js",
            "source_code": "process.stdin.resume();"
        }))
        .unwrap();

        assert_eq!(request.session_id.as_deref(), Some("session"));
        assert!(!request.confirmed_capability_gap);
        assert_eq!(request.proposal.estimated_risk, GeneratedToolRiskLevel::Low);
        assert!(request
            .proposal
            .why_existing_tools_are_insufficient
            .contains("Create a reusable JSON helper"));
    }

    #[test]
    fn tool_factory_install_rejects_non_node_entrypoint() {
        let error = parse_tool_factory_install_request(&json!({
            "task_description": "Create a Python helper",
            "tool_name": "python_helper",
            "version": "0.1.0",
            "tool_kind": "temporary",
            "entrypoint": "helper.py",
            "source_code": "print('ok')"
        }))
        .unwrap_err();

        assert!(error.contains("node-json-rpc"));
        assert!(error.contains(".js"));
    }

    #[test]
    fn tool_factory_install_rejects_source_code_and_source_ref_together() {
        let error = parse_tool_factory_install_request(&json!({
            "task_description": "Create a reusable helper",
            "tool_name": "conflict_helper",
            "version": "0.1.0",
            "tool_kind": "temporary",
            "entrypoint": "index.js",
            "source_code": "process.stdin.resume();",
            "source_ref": "opend-artifact://session/session-1/abc"
        }))
        .unwrap_err();

        assert!(error.contains("exactly one of source_code or source_ref"));
    }

    #[tokio::test]
    async fn tool_factory_install_loads_source_ref_from_session_artifact() {
        let project = tempdir().unwrap();
        let generated = tempdir().unwrap();
        let session_root = tempdir().unwrap();
        let session_id = opend_protocol::SessionId::from("session-1");
        let source_ref = write_source_artifact(
            session_root.path(),
            session_id.as_str(),
            b"process.stdin.resume();\n",
        );
        let engine = ToolEngine::new(
            project.path(),
            Some(session_root.path().to_path_buf()),
            ArtifactRuntimeConfig::default(),
            dynamic_settings(generated.path()),
        )
        .unwrap();

        let result = engine
            .execute_factory_tool(
                "tool_factory_install",
                json!({
                    "task_description": "Create a helper for an external api that is not integrated",
                    "tool_name": "artifact_source_helper",
                    "version": "0.1.0",
                    "tool_kind": "temporary",
                    "session_id": session_id.as_str(),
                    "confirmed_capability_gap": true,
                    "entrypoint": "index.js",
                    "source_ref": source_ref,
                    "input_schema": {"type": "object"},
                    "output_schema": {"type": "object"}
                }),
                ToolFactoryExecutionInput {
                    built_in_tools: Vec::new(),
                    mcp_tools: Vec::new(),
                    available_tools: Vec::new(),
                    invocation_context: EngineContext {
                        session_id: session_id.clone(),
                        project_root: project.path().display().to_string(),
                    },
                },
            )
            .await;

        assert!(result.is_success(), "{result:?}");
        assert!(result.output_text().contains("\"registered\": true"));
        assert!(generated
            .path()
            .join("temporary")
            .join(session_id.as_str())
            .join("artifact_source_helper")
            .join("index.js")
            .is_file());
    }
}
