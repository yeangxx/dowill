use super::*;

pub(super) fn normalize_path(path: PathBuf) -> ToolsResult<PathBuf> {
    if path.exists() {
        return path
            .canonicalize()
            .map_err(|_| ToolsError::PathResolution(path.display().to_string()));
    }

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let parent = parent
        .canonicalize()
        .map_err(|_| ToolsError::PathResolution(path.display().to_string()))?;
    let file_name = path
        .file_name()
        .ok_or_else(|| ToolsError::PathResolution(path.display().to_string()))?;
    Ok(parent.join(file_name))
}

pub(super) fn normalize_writable_path(path: PathBuf) -> ToolsResult<PathBuf> {
    if path.exists() {
        return path
            .canonicalize()
            .map_err(|_| ToolsError::PathResolution(path.display().to_string()));
    }

    let mut ancestor = path.parent().unwrap_or_else(|| Path::new("."));
    while !ancestor.exists() {
        ancestor = ancestor
            .parent()
            .ok_or_else(|| ToolsError::PathResolution(path.display().to_string()))?;
    }
    let ancestor = ancestor
        .canonicalize()
        .map_err(|_| ToolsError::PathResolution(path.display().to_string()))?;
    let relative = path
        .strip_prefix(&ancestor)
        .map_err(|_| ToolsError::PathResolution(path.display().to_string()))?;
    Ok(ancestor.join(relative))
}

pub(super) fn normalize_separators(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub(super) fn path_starts_with(path: &Path, root: &Path) -> bool {
    path.starts_with(root) || path_text(path).starts_with(&path_prefix_text(root))
}

pub(super) fn path_prefix_text(path: &Path) -> String {
    let text = path_text(path);
    if text.ends_with('/') {
        text
    } else {
        format!("{text}/")
    }
}

pub(super) fn path_text(path: &Path) -> String {
    #[cfg(windows)]
    {
        normalize_separators(path)
            .trim_start_matches("//?/")
            .to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        normalize_separators(path)
    }
}

pub(super) fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern = pattern.as_bytes();
    let text = text.as_bytes();
    let mut dp = vec![vec![false; text.len() + 1]; pattern.len() + 1];
    dp[0][0] = true;
    for i in 1..=pattern.len() {
        if pattern[i - 1] == b'*' {
            dp[i][0] = dp[i - 1][0];
        }
    }
    for i in 1..=pattern.len() {
        for j in 1..=text.len() {
            dp[i][j] = match pattern[i - 1] {
                b'*' => dp[i - 1][j] || dp[i][j - 1],
                b'?' => dp[i - 1][j - 1],
                byte => dp[i - 1][j - 1] && byte == text[j - 1],
            };
        }
    }
    dp[pattern.len()][text.len()]
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}
