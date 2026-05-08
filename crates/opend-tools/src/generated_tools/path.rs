use crate::{ToolsError, ToolsResult};
use std::{
    env, fs,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct GeneratedToolsPathValidator {
    project_root: PathBuf,
    root: PathBuf,
}

impl GeneratedToolsPathValidator {
    pub fn new(
        project_root: impl AsRef<Path>,
        root: impl AsRef<Path>,
        auto_create: bool,
    ) -> ToolsResult<Self> {
        let project_root = project_root
            .as_ref()
            .canonicalize()
            .map_err(|_| ToolsError::PathResolution(project_root.as_ref().display().to_string()))?;
        let root = normalize_existing_or_writable(root.as_ref(), auto_create)?;
        let validator = Self { project_root, root };
        validator.validate_root(auto_create)?;
        Ok(validator)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn temporary_root(&self) -> PathBuf {
        self.root.join("temporary")
    }

    pub fn persistent_root(&self) -> PathBuf {
        self.root.join("persistent")
    }

    pub fn validate_root(&self, auto_create: bool) -> ToolsResult<()> {
        if self.root.as_os_str().is_empty() {
            return Err(ToolsError::GeneratedToolPath(
                "generated tools root path is required".to_owned(),
            ));
        }
        if self.root.parent().is_none() {
            return Err(ToolsError::GeneratedToolPath(
                "filesystem root cannot be used as generated tools root".to_owned(),
            ));
        }
        if is_drive_root(&self.root) {
            return Err(ToolsError::GeneratedToolPath(
                "drive root cannot be used as generated tools root".to_owned(),
            ));
        }
        if path_starts_with(&self.project_root, &self.root)
            || path_starts_with(&self.root, &self.project_root)
        {
            return Err(ToolsError::GeneratedToolPath(
                "generated tools root must be outside the project source tree".to_owned(),
            ));
        }
        let lower = self.root.to_string_lossy().to_ascii_lowercase();
        for forbidden in ["node_modules", ".git", ".opend", "crates", "apps", "target"] {
            if lower
                .split(['/', '\\'])
                .any(|part| part.eq_ignore_ascii_case(forbidden))
            {
                return Err(ToolsError::GeneratedToolPath(format!(
                    "generated tools root cannot be inside {forbidden}"
                )));
            }
        }
        for sensitive in sensitive_roots() {
            if self.root == sensitive {
                return Err(ToolsError::GeneratedToolPath(format!(
                    "generated tools root cannot be a sensitive system directory: {}",
                    sensitive.display()
                )));
            }
        }
        if auto_create {
            fs::create_dir_all(&self.root)?;
        }
        if !self.root.is_dir() {
            return Err(ToolsError::GeneratedToolPath(format!(
                "generated tools root is not a directory: {}",
                self.root.display()
            )));
        }
        validate_writable(&self.root)
    }

    pub fn validate_child(&self, path: impl AsRef<Path>) -> ToolsResult<PathBuf> {
        let path = path.as_ref();
        if has_parent_component(path) {
            return Err(ToolsError::GeneratedToolPath(
                "generated tool path cannot contain parent traversal".to_owned(),
            ));
        }
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        let resolved = normalize_writable(candidate)?;
        if !path_starts_with(&resolved, &self.root) {
            return Err(ToolsError::GeneratedToolPath(format!(
                "generated tool path escapes root: {}",
                resolved.display()
            )));
        }
        Ok(resolved)
    }

    pub fn ensure_child_dir(&self, path: impl AsRef<Path>) -> ToolsResult<PathBuf> {
        let resolved = self.validate_child(path)?;
        fs::create_dir_all(&resolved)?;
        Ok(resolved)
    }
}

pub fn normalize_writable(path: impl AsRef<Path>) -> ToolsResult<PathBuf> {
    let path = path.as_ref();
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()?.join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(ToolsError::GeneratedToolPath(
                    "path traversal is not allowed".to_owned(),
                ));
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    Ok(normalized)
}

fn normalize_existing_or_writable(path: &Path, auto_create: bool) -> ToolsResult<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(ToolsError::GeneratedToolPath(
            "generated tools root path is required".to_owned(),
        ));
    }
    let normalized = normalize_writable(path)?;
    if normalized.exists() {
        normalized
            .canonicalize()
            .map_err(|_| ToolsError::PathResolution(normalized.display().to_string()))
    } else if auto_create {
        if let Some(parent) = normalized.parent() {
            if parent.exists() {
                let parent = parent
                    .canonicalize()
                    .map_err(|_| ToolsError::PathResolution(parent.display().to_string()))?;
                Ok(parent.join(normalized.file_name().unwrap_or_default()))
            } else {
                Ok(normalized)
            }
        } else {
            Ok(normalized)
        }
    } else {
        Ok(normalized)
    }
}

fn validate_writable(path: &Path) -> ToolsResult<()> {
    let probe = path.join(".opend-write-probe");
    fs::write(&probe, b"ok").map_err(|error| {
        ToolsError::GeneratedToolPath(format!(
            "generated tools root is not writable: {} ({error})",
            path.display()
        ))
    })?;
    let _ = fs::remove_file(probe);
    Ok(())
}

fn has_parent_component(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, Component::ParentDir))
}

fn is_drive_root(path: &Path) -> bool {
    #[cfg(windows)]
    {
        let mut components = path.components();
        matches!(components.next(), Some(Component::Prefix(_)))
            && matches!(components.next(), Some(Component::RootDir))
            && components.next().is_none()
    }
    #[cfg(not(windows))]
    {
        path == Path::new("/")
    }
}

fn sensitive_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = env::var_os("USERPROFILE").or_else(|| env::var_os("HOME")) {
        roots.push(PathBuf::from(home));
    }
    for key in [
        "WINDIR",
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "TEMP",
        "TMP",
    ] {
        if let Some(value) = env::var_os(key) {
            roots.push(PathBuf::from(value));
        }
    }
    roots
        .into_iter()
        .filter_map(|path| path.canonicalize().ok())
        .collect()
}

pub fn path_starts_with(path: &Path, root: &Path) -> bool {
    path.components()
        .zip(root.components())
        .all(|(a, b)| a == b)
        && path.components().count() >= root.components().count()
}
