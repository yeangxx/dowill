use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerConfig {
    pub name: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpAdapterConfig {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<McpServerConfig>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_server_config_has_stable_shape() {
        let config = McpServerConfig {
            name: "filesystem".to_owned(),
            command: "mcp-server-filesystem".to_owned(),
            args: vec![".".to_owned()],
            env: BTreeMap::new(),
        };

        let encoded = serde_json::to_value(&config).unwrap();
        assert_eq!(encoded["name"], "filesystem");
        assert!(encoded.get("env").is_none());
    }
}
