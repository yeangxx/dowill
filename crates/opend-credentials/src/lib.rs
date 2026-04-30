//! Credential storage boundary. The first implementation reads from environment variables.

use async_trait::async_trait;
use std::{env, fmt};
use thiserror::Error;

pub type CredentialResult<T> = Result<T, CredentialError>;

#[derive(Debug, Error)]
pub enum CredentialError {
    #[error("credential not found for provider {provider}")]
    NotFound { provider: String },
    #[error("credential store is read-only")]
    ReadOnly,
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
        "[REDACTED]"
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
    async fn get(&self, _scope: CredentialScope, provider: &str) -> CredentialResult<Credential> {
        Err(CredentialError::NotFound {
            provider: format!("{provider} (keychain store is reserved)"),
        })
    }

    async fn set(
        &self,
        _scope: CredentialScope,
        _provider: &str,
        _credential: Credential,
    ) -> CredentialResult<()> {
        Err(CredentialError::ReadOnly)
    }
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
}
