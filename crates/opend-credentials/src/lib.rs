//! Credential storage and redaction boundaries.

use async_trait::async_trait;
use regex::Regex;
use serde_json::Value;
use std::{env, fmt, sync::OnceLock};
use thiserror::Error;

pub type CredentialResult<T> = Result<T, CredentialError>;
pub const REDACTION: &str = "[REDACTED]";
const KEYCHAIN_SERVICE: &str = "dev.opend.credentials";

#[derive(Debug, Error)]
pub enum CredentialError {
    #[error("credential not found for provider {provider}")]
    NotFound { provider: String },
    #[error("credential store is read-only")]
    ReadOnly,
    #[error("credential backend error for provider {provider}: {message}")]
    Backend { provider: String, message: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialScope {
    pub project_path: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Credential {
    secret: String,
}

impl fmt::Debug for Credential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Credential")
            .field("secret", &self.redacted())
            .finish()
    }
}

impl Credential {
    pub fn new(secret: impl Into<String>) -> Self {
        Self {
            secret: secret.into(),
        }
    }

    pub fn expose_secret(&self) -> &str {
        &self.secret
    }

    pub fn redacted(&self) -> &'static str {
        REDACTION
    }
}

#[async_trait]
pub trait CredentialStore: Send + Sync {
    async fn get(&self, scope: CredentialScope, provider: &str) -> CredentialResult<Credential>;
    async fn set(
        &self,
        scope: CredentialScope,
        provider: &str,
        credential: Credential,
    ) -> CredentialResult<()>;
}

#[derive(Clone, Debug, Default)]
pub struct EnvCredentialStore;

#[async_trait]
impl CredentialStore for EnvCredentialStore {
    async fn get(&self, _scope: CredentialScope, provider: &str) -> CredentialResult<Credential> {
        for env_name in provider_env_names(provider) {
            if let Ok(value) = env::var(env_name) {
                if !value.trim().is_empty() {
                    return Ok(Credential::new(value));
                }
            }
        }

        Err(CredentialError::NotFound {
            provider: provider.to_owned(),
        })
    }

    async fn set(
        &self,
        _scope: CredentialScope,
        provider: &str,
        _credential: Credential,
    ) -> CredentialResult<()> {
        let _ = provider;
        Err(CredentialError::ReadOnly)
    }
}

fn provider_env_names(provider: &str) -> &'static [&'static str] {
    match provider {
        "openai" | "openai-compatible" => &["OPEND_MODEL__API_KEY", "OPENAI_API_KEY"],
        "anthropic" => &["ANTHROPIC_API_KEY"],
        "gemini" | "google" => &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        "openrouter" => &["OPENROUTER_API_KEY"],
        "azure-openai" | "azure" => &["AZURE_OPENAI_API_KEY"],
        _ => &[],
    }
}

#[derive(Clone, Debug, Default)]
pub struct KeychainCredentialStore;

#[async_trait]
impl CredentialStore for KeychainCredentialStore {
    async fn get(&self, scope: CredentialScope, provider: &str) -> CredentialResult<Credential> {
        let provider = provider.to_owned();
        tokio_keychain_get(scope, provider).await
    }

    async fn set(
        &self,
        scope: CredentialScope,
        provider: &str,
        credential: Credential,
    ) -> CredentialResult<()> {
        let provider = provider.to_owned();
        tokio_keychain_set(scope, provider, credential).await
    }
}

async fn tokio_keychain_get(
    scope: CredentialScope,
    provider: String,
) -> CredentialResult<Credential> {
    let account = keychain_account(&scope, &provider);
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, &account).map_err(|error| {
        CredentialError::Backend {
            provider: provider.clone(),
            message: error.to_string(),
        }
    })?;
    match entry.get_password() {
        Ok(secret) if !secret.trim().is_empty() => Ok(Credential::new(secret)),
        Ok(_) => Err(CredentialError::NotFound { provider }),
        Err(error) => {
            let message = error.to_string();
            if message.to_ascii_lowercase().contains("no entry") {
                Err(CredentialError::NotFound { provider })
            } else {
                Err(CredentialError::Backend { provider, message })
            }
        }
    }
}

async fn tokio_keychain_set(
    scope: CredentialScope,
    provider: String,
    credential: Credential,
) -> CredentialResult<()> {
    let account = keychain_account(&scope, &provider);
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, &account).map_err(|error| {
        CredentialError::Backend {
            provider: provider.clone(),
            message: error.to_string(),
        }
    })?;
    entry
        .set_password(credential.expose_secret())
        .map_err(|error| CredentialError::Backend {
            provider,
            message: error.to_string(),
        })
}

fn keychain_account(scope: &CredentialScope, provider: &str) -> String {
    match scope.project_path.as_deref() {
        Some(project_path) if !project_path.trim().is_empty() => {
            format!("{provider}:{project_path}")
        }
        _ => provider.to_owned(),
    }
}

pub async fn resolve_credential(
    scope: CredentialScope,
    provider: &str,
) -> CredentialResult<(Credential, &'static str)> {
    let keychain = KeychainCredentialStore;
    if let Ok(credential) = keychain.get(scope.clone(), provider).await {
        return Ok((credential, "keychain"));
    }

    let env = EnvCredentialStore;
    env.get(scope, provider)
        .await
        .map(|credential| (credential, "env"))
}

pub fn redact_text(input: &str) -> String {
    let mut output = input.to_owned();
    for pattern in redaction_patterns() {
        output = pattern.replace_all(&output, REDACTION).to_string();
    }
    output
}

pub fn redact_json(value: &mut Value) {
    match value {
        Value::String(text) => *text = redact_text(text),
        Value::Array(items) => {
            for item in items {
                redact_json(item);
            }
        }
        Value::Object(map) => {
            for (key, value) in map {
                if is_sensitive_key(key) {
                    *value = Value::String(REDACTION.to_owned());
                } else {
                    redact_json(value);
                }
            }
        }
        _ => {}
    }
}

fn redaction_patterns() -> &'static [Regex; 4] {
    static PATTERNS: OnceLock<[Regex; 4]> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            Regex::new(r"sk-[A-Za-z0-9_\-]{8,}").unwrap(),
            Regex::new(r#"(?i)api[_-]?key\s*[:=]\s*[^\s,'"}]+"#).unwrap(),
            Regex::new(r#"(?i)(token|secret|password)\s*[:=]\s*[^\s,'"}]+"#).unwrap(),
            Regex::new(
                r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----",
            )
            .unwrap(),
        ]
    })
}

fn is_sensitive_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    key.contains("api_key")
        || key.contains("apikey")
        || key.contains("token")
        || key.contains("secret")
        || key.contains("password")
        || key == "authorization"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_debug_is_redacted() {
        let credential = Credential::new("sk-secret");
        let debug = format!("{credential:?}");

        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains("sk-secret"));
    }

    #[test]
    fn redacts_text_and_json_secrets() {
        let text = redact_text("OPENAI_API_KEY=sk-secret123456789 token: abc12345");
        assert!(text.contains(REDACTION));
        assert!(!text.contains("sk-secret123456789"));
        assert!(!text.contains("abc12345"));

        let mut value = serde_json::json!({
            "api_key": "sk-secret123456789",
            "nested": {"message": "password=letmein"}
        });
        redact_json(&mut value);
        assert_eq!(value["api_key"], REDACTION);
        assert!(!value.to_string().contains("letmein"));
    }
}
