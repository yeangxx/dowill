pub fn path_escapes_project_root(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    normalized == ".." || normalized.starts_with("../") || normalized.contains("/../")
}

pub fn is_sensitive_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    let Some(name) = normalized.rsplit('/').next() else {
        return false;
    };
    matches!(
        name,
        ".env"
            | ".env.local"
            | ".env.production"
            | ".env.development"
            | ".npmrc"
            | ".pypirc"
            | "id_rsa"
            | "id_ed25519"
            | "known_hosts"
            | "credentials"
            | "credentials.json"
            | "config.json"
    ) || normalized.contains(".ssh/")
        || normalized.contains(".aws/")
        || normalized.contains(".azure/")
        || normalized.contains(".gnupg/")
        || normalized.contains("/secrets/")
}

pub fn path_risk_reason(action: &str, path: &str) -> Option<String> {
    if is_sensitive_path(path) {
        Some(format!("sensitive path {action}: {path}"))
    } else if path_escapes_project_root(path) {
        Some(format!("{action} may escape project root: {path}"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_sensitive_and_escaping_paths() {
        assert!(is_sensitive_path(".env"));
        assert!(is_sensitive_path(".ssh/id_ed25519"));
        assert!(is_sensitive_path("config/secrets/token.txt"));
        assert!(path_escapes_project_root("../outside.txt"));
        assert!(!is_sensitive_path("src/main.rs"));
        assert!(!path_escapes_project_root("src/main.rs"));
    }
}
