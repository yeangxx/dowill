use super::GeneratedToolsPathValidator;
use crate::ToolsResult;
use opend_protocol::GeneratedToolKind;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct GeneratedToolsWorkspace {
    validator: GeneratedToolsPathValidator,
}

impl GeneratedToolsWorkspace {
    pub fn new(validator: GeneratedToolsPathValidator) -> Self {
        Self { validator }
    }

    pub fn ensure(&self) -> ToolsResult<()> {
        self.validator.ensure_child_dir("temporary")?;
        self.validator.ensure_child_dir("persistent")?;
        Ok(())
    }

    pub fn root(&self) -> &Path {
        self.validator.root()
    }

    pub fn validator(&self) -> &GeneratedToolsPathValidator {
        &self.validator
    }

    pub fn temporary_session_dir(&self, session_id: &str) -> ToolsResult<PathBuf> {
        self.validator
            .ensure_child_dir(Path::new("temporary").join(sanitize_path_segment(session_id)))
    }

    pub fn temporary_tool_dir(&self, session_id: &str, tool_name: &str) -> ToolsResult<PathBuf> {
        self.validator.ensure_child_dir(
            Path::new("temporary")
                .join(sanitize_path_segment(session_id))
                .join(sanitize_path_segment(tool_name)),
        )
    }

    pub fn persistent_tool_dir(&self, tool_name: &str, version: &str) -> ToolsResult<PathBuf> {
        self.validator.ensure_child_dir(
            Path::new("persistent")
                .join(sanitize_path_segment(tool_name))
                .join(sanitize_path_segment(version)),
        )
    }

    pub fn tool_dir(
        &self,
        kind: GeneratedToolKind,
        tool_name: &str,
        version: &str,
        session_id: Option<&str>,
    ) -> ToolsResult<PathBuf> {
        match kind {
            GeneratedToolKind::Temporary => {
                self.temporary_tool_dir(session_id.unwrap_or("session"), tool_name)
            }
            GeneratedToolKind::Persistent => self.persistent_tool_dir(tool_name, version),
        }
    }
}

pub fn sanitize_path_segment(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('.').trim_matches('_');
    if trimmed.is_empty() {
        "tool".to_owned()
    } else {
        trimmed.to_owned()
    }
}
