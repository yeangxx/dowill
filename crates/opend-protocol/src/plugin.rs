use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

use crate::{PermissionLevel, ProtocolError, ProtocolResult};

pub const PLUGIN_SCHEMA_VERSION: &str = "opend.plugin.v1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginManifest {
    pub schema_version: String,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub entrypoint: PluginEntrypoint,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<PluginToolManifest>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<PluginPermission>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub metadata: Value,
}

impl PluginManifest {
    pub fn validate(&self) -> ProtocolResult<()> {
        if self.schema_version != PLUGIN_SCHEMA_VERSION {
            return Err(ProtocolError::InvalidJson(format!(
                "unsupported plugin schema version: {}",
                self.schema_version
            )));
        }
        if self.id.trim().is_empty() {
            return Err(ProtocolError::InvalidJson(
                "plugin id is required".to_owned(),
            ));
        }
        if self.name.trim().is_empty() {
            return Err(ProtocolError::InvalidJson(
                "plugin name is required".to_owned(),
            ));
        }
        if self.version.trim().is_empty() {
            return Err(ProtocolError::InvalidJson(
                "plugin version is required".to_owned(),
            ));
        }
        match &self.entrypoint {
            PluginEntrypoint::Command { command, .. } => {
                if command.is_empty() || command.iter().any(|item| item.trim().is_empty()) {
                    return Err(ProtocolError::InvalidJson(
                        "plugin command entrypoint must not be empty".to_owned(),
                    ));
                }
            }
            PluginEntrypoint::Http { url } => {
                if url.trim().is_empty() {
                    return Err(ProtocolError::InvalidJson(
                        "plugin http entrypoint url is required".to_owned(),
                    ));
                }
            }
            PluginEntrypoint::Wasm { module } => {
                if module.trim().is_empty() {
                    return Err(ProtocolError::InvalidJson(
                        "plugin wasm entrypoint module is required".to_owned(),
                    ));
                }
            }
        }
        for tool in &self.tools {
            if tool.name.trim().is_empty() {
                return Err(ProtocolError::InvalidJson(
                    "plugin tool name is required".to_owned(),
                ));
            }
            if tool.description.trim().is_empty() {
                return Err(ProtocolError::InvalidJson(
                    "plugin tool description is required".to_owned(),
                ));
            }
        }
        for permission in &self.permissions {
            if permission.name.trim().is_empty() {
                return Err(ProtocolError::InvalidJson(
                    "plugin permission name is required".to_owned(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PluginEntrypoint {
    Command {
        command: Vec<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        env: BTreeMap<String, String>,
    },
    Http {
        url: String,
    },
    Wasm {
        module: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginToolManifest {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub input_schema: Value,
    pub permission_level: PermissionLevel,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginPermission {
    pub name: String,
    pub level: PermissionLevel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolProviderKind {
    BuiltIn,
    Plugin,
    Mcp,
    Remote,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plugin_manifest_round_trips_and_validates() {
        let manifest = PluginManifest {
            schema_version: PLUGIN_SCHEMA_VERSION.to_owned(),
            id: "example.plugin".to_owned(),
            name: "Example".to_owned(),
            version: "0.1.0".to_owned(),
            description: None,
            author: None,
            entrypoint: PluginEntrypoint::Command {
                command: vec!["example".to_owned()],
                env: BTreeMap::new(),
            },
            tools: vec![PluginToolManifest {
                name: "example.echo".to_owned(),
                description: "Echo input".to_owned(),
                input_schema: json!({"type": "object"}),
                permission_level: PermissionLevel::Read,
            }],
            permissions: vec![PluginPermission {
                name: "filesystem.read".to_owned(),
                level: PermissionLevel::Read,
                reason: Some("Read workspace files".to_owned()),
            }],
            metadata: Value::Null,
        };

        manifest.validate().unwrap();
        let encoded = serde_json::to_string(&manifest).unwrap();
        let decoded = serde_json::from_str::<PluginManifest>(&encoded).unwrap();
        assert_eq!(decoded, manifest);
    }

    #[test]
    fn plugin_manifest_has_stable_json_shape() {
        let manifest = PluginManifest {
            schema_version: PLUGIN_SCHEMA_VERSION.to_owned(),
            id: "example.plugin".to_owned(),
            name: "Example".to_owned(),
            version: "0.1.0".to_owned(),
            description: Some("Demo plugin".to_owned()),
            author: None,
            entrypoint: PluginEntrypoint::Command {
                command: vec!["node".to_owned(), "plugin.js".to_owned()],
                env: BTreeMap::new(),
            },
            tools: vec![PluginToolManifest {
                name: "echo".to_owned(),
                description: "Echo input".to_owned(),
                input_schema: json!({"type": "object"}),
                permission_level: PermissionLevel::Read,
            }],
            permissions: vec![PluginPermission {
                name: "network".to_owned(),
                level: PermissionLevel::Execute,
                reason: Some("Calls localhost helper".to_owned()),
            }],
            metadata: Value::Null,
        };

        let value = serde_json::to_value(&manifest).unwrap();

        assert_eq!(value["schema_version"], PLUGIN_SCHEMA_VERSION);
        assert_eq!(value["entrypoint"]["kind"], "command");
        assert_eq!(value["tools"][0]["permission_level"], "read");
        assert_eq!(value["permissions"][0]["level"], "execute");
    }

    #[test]
    fn plugin_manifest_rejects_unknown_schema() {
        let manifest = PluginManifest {
            schema_version: "unknown".to_owned(),
            id: "example.plugin".to_owned(),
            name: "Example".to_owned(),
            version: "0.1.0".to_owned(),
            description: None,
            author: None,
            entrypoint: PluginEntrypoint::Http {
                url: "http://127.0.0.1".to_owned(),
            },
            tools: Vec::new(),
            permissions: Vec::new(),
            metadata: Value::Null,
        };

        assert!(manifest.validate().is_err());
    }

    #[test]
    fn plugin_manifest_rejects_empty_tool_and_permission_names() {
        let manifest = PluginManifest {
            schema_version: PLUGIN_SCHEMA_VERSION.to_owned(),
            id: "example.plugin".to_owned(),
            name: "Example".to_owned(),
            version: "0.1.0".to_owned(),
            description: None,
            author: None,
            entrypoint: PluginEntrypoint::Http {
                url: "http://127.0.0.1".to_owned(),
            },
            tools: vec![PluginToolManifest {
                name: " ".to_owned(),
                description: "Echo input".to_owned(),
                input_schema: json!({"type": "object"}),
                permission_level: PermissionLevel::Read,
            }],
            permissions: vec![PluginPermission {
                name: " ".to_owned(),
                level: PermissionLevel::Read,
                reason: None,
            }],
            metadata: Value::Null,
        };

        assert!(manifest.validate().is_err());
    }

    #[test]
    fn plugin_manifest_rejects_empty_entrypoints() {
        let manifests = vec![
            PluginManifest {
                schema_version: PLUGIN_SCHEMA_VERSION.to_owned(),
                id: "example.command".to_owned(),
                name: "Example".to_owned(),
                version: "0.1.0".to_owned(),
                description: None,
                author: None,
                entrypoint: PluginEntrypoint::Command {
                    command: vec![" ".to_owned()],
                    env: BTreeMap::new(),
                },
                tools: Vec::new(),
                permissions: Vec::new(),
                metadata: Value::Null,
            },
            PluginManifest {
                schema_version: PLUGIN_SCHEMA_VERSION.to_owned(),
                id: "example.http".to_owned(),
                name: "Example".to_owned(),
                version: "0.1.0".to_owned(),
                description: None,
                author: None,
                entrypoint: PluginEntrypoint::Http {
                    url: " ".to_owned(),
                },
                tools: Vec::new(),
                permissions: Vec::new(),
                metadata: Value::Null,
            },
            PluginManifest {
                schema_version: PLUGIN_SCHEMA_VERSION.to_owned(),
                id: "example.wasm".to_owned(),
                name: "Example".to_owned(),
                version: "0.1.0".to_owned(),
                description: None,
                author: None,
                entrypoint: PluginEntrypoint::Wasm {
                    module: " ".to_owned(),
                },
                tools: Vec::new(),
                permissions: Vec::new(),
                metadata: Value::Null,
            },
        ];

        for manifest in manifests {
            assert!(manifest.validate().is_err());
        }
    }
}
