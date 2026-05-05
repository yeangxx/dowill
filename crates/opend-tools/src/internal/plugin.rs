use super::*;

pub(super) fn load_plugin_manifests(
    root: &Path,
) -> ToolsResult<BTreeMap<String, LoadedPluginTool>> {
    let plugins_dir = root.join(".opend").join("plugins");
    let mut tools = BTreeMap::new();
    if !plugins_dir.exists() {
        return Ok(tools);
    }
    for entry in fs::read_dir(&plugins_dir)? {
        let entry = entry?;
        let plugin_dir = entry.path();
        if !plugin_dir.is_dir() {
            continue;
        }
        let candidates = [
            plugin_dir.join("plugin.json"),
            plugin_dir.join(".codex-plugin").join("plugin.json"),
        ];
        let Some(manifest_path) = candidates.iter().find(|path| path.exists()) else {
            continue;
        };
        let text = fs::read_to_string(manifest_path)?;
        let manifest = serde_json::from_str::<PluginManifest>(&text).map_err(|source| {
            ToolsError::PluginManifest {
                path: manifest_path.display().to_string(),
                message: source.to_string(),
            }
        })?;
        manifest
            .validate()
            .map_err(|source| ToolsError::PluginManifest {
                path: manifest_path.display().to_string(),
                message: source.to_string(),
            })?;
        validate_plugin_entrypoint(root, manifest_path, &manifest)?;
        append_plugin_log(root, &format!("loaded plugin {}", manifest.id));
        for tool in manifest.tools {
            if tool.name.trim().is_empty() {
                return Err(ToolsError::PluginManifest {
                    path: manifest_path.display().to_string(),
                    message: "plugin tool name is required".to_owned(),
                });
            }
            let name = if tool.name.contains('.') {
                tool.name
            } else {
                format!("{}.{}", manifest.id, tool.name)
            };
            tools.insert(
                name.clone(),
                LoadedPluginTool {
                    plugin_id: manifest.id.clone(),
                    definition: ToolDefinition {
                        name,
                        description: tool.description,
                        parameters_schema: if tool.parameters_schema.is_null() {
                            json!({"type": "object"})
                        } else {
                            tool.parameters_schema
                        },
                        permission_level: tool.permission_level,
                    },
                },
            );
        }
    }
    Ok(tools)
}

pub(super) fn validate_plugin_entrypoint(
    root: &Path,
    manifest_path: &Path,
    manifest: &PluginManifest,
) -> ToolsResult<()> {
    match &manifest.entrypoint {
        PluginEntrypoint::Command { command, .. } if command.is_empty() => {
            Err(ToolsError::PluginManifest {
                path: manifest_path.display().to_string(),
                message: "plugin command entrypoint must not be empty".to_owned(),
            })
        }
        PluginEntrypoint::Wasm { module } => {
            if path_escapes_project_root(module) {
                return Err(ToolsError::PluginManifest {
                    path: manifest_path.display().to_string(),
                    message: "plugin wasm module escapes project root".to_owned(),
                });
            }
            let module_path = manifest_path.parent().unwrap_or(root).join(module);
            let canonical_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
            let canonical_module = module_path
                .canonicalize()
                .unwrap_or_else(|_| module_path.clone());
            if !canonical_module.starts_with(&canonical_root) {
                return Err(ToolsError::PluginManifest {
                    path: manifest_path.display().to_string(),
                    message: "plugin wasm module escapes project root".to_owned(),
                });
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
