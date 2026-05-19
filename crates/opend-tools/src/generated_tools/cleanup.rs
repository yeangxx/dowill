use super::{path_starts_with, read_metadata, GeneratedToolsPathValidator};
use crate::ToolsResult;
use chrono::{Duration as ChronoDuration, Utc};
use opend_protocol::CleanupReport;
use std::{fs, path::Path};

pub fn cleanup_expired_temporary_tools(
    validator: &GeneratedToolsPathValidator,
    ttl_hours: u64,
) -> ToolsResult<CleanupReport> {
    let temporary_root = validator.temporary_root();
    let mut report = CleanupReport::default();
    if !temporary_root.exists() {
        return Ok(report);
    }
    let cutoff = Utc::now() - ChronoDuration::hours(ttl_hours as i64);
    for session_entry in fs::read_dir(&temporary_root)? {
        let session_entry = session_entry?;
        let session_dir = session_entry.path();
        if !session_dir.is_dir() {
            continue;
        }
        for tool_entry in fs::read_dir(&session_dir)? {
            let tool_entry = tool_entry?;
            let tool_dir = tool_entry.path();
            if !tool_dir.is_dir() {
                continue;
            }
            report.scanned_count += 1;
            if !path_starts_with(&tool_dir, validator.root()) {
                report.skipped_count += 1;
                report
                    .errors
                    .push(format!("skipped escaping path: {}", tool_dir.display()));
                continue;
            }
            if is_expired_tool_dir(&tool_dir, cutoff) {
                match fs::remove_dir_all(&tool_dir) {
                    Ok(()) => {
                        report.deleted_count += 1;
                        report.deleted_paths.push(tool_dir.display().to_string());
                    }
                    Err(error) => {
                        report.skipped_count += 1;
                        report
                            .errors
                            .push(format!("failed to delete {}: {error}", tool_dir.display()));
                    }
                }
            } else {
                report.skipped_count += 1;
            }
        }
        let _ = remove_dir_if_empty(&session_dir);
    }
    Ok(report)
}

pub fn cleanup_session_temporary_tools(
    validator: &GeneratedToolsPathValidator,
    session_id: &str,
) -> ToolsResult<CleanupReport> {
    let session_dir = validator.temporary_root().join(session_id);
    let mut report = CleanupReport::default();
    if !session_dir.exists() {
        return Ok(report);
    }
    report.scanned_count = 1;
    if !path_starts_with(&session_dir, validator.root()) {
        report.skipped_count = 1;
        report.errors.push(format!(
            "session temporary path escapes root: {}",
            session_dir.display()
        ));
        return Ok(report);
    }
    match fs::remove_dir_all(&session_dir) {
        Ok(()) => {
            report.deleted_count = 1;
            report.deleted_paths.push(session_dir.display().to_string());
        }
        Err(error) => {
            report.skipped_count = 1;
            report.errors.push(format!(
                "failed to delete {}: {error}",
                session_dir.display()
            ));
        }
    }
    Ok(report)
}

fn is_expired_tool_dir(tool_dir: &Path, cutoff: chrono::DateTime<Utc>) -> bool {
    if let Ok(metadata) = read_metadata(tool_dir) {
        return metadata.generated_at < cutoff;
    }
    fs::metadata(tool_dir)
        .and_then(|metadata| metadata.modified())
        .ok()
        .map(chrono::DateTime::<Utc>::from)
        .is_some_and(|modified| modified < cutoff)
}

fn remove_dir_if_empty(path: &Path) -> std::io::Result<()> {
    if path.read_dir()?.next().is_none() {
        fs::remove_dir(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration as ChronoDuration;
    use opend_protocol::{
        GeneratedToolInstallStatus, GeneratedToolMetadata, GeneratedToolStatus,
        GeneratedToolValidationStatus,
    };
    use std::path::PathBuf;
    use tempfile::tempdir;

    fn metadata(generated_at: chrono::DateTime<Utc>) -> GeneratedToolMetadata {
        GeneratedToolMetadata {
            created_by: "test".to_owned(),
            created_from_task: "temporary helper".to_owned(),
            generated_at,
            session_id: Some("session-a".to_owned()),
            status: GeneratedToolStatus::Draft,
            validation_status: GeneratedToolValidationStatus::Pending,
            install_status: GeneratedToolInstallStatus::Pending,
            based_on_candidate: None,
            discovery_report_ref: None,
        }
    }

    fn write_temporary_tool(
        root: &Path,
        session_id: &str,
        tool_name: &str,
        generated_at: chrono::DateTime<Utc>,
    ) -> PathBuf {
        let tool_dir = root.join("temporary").join(session_id).join(tool_name);
        fs::create_dir_all(&tool_dir).unwrap();
        crate::write_metadata(&tool_dir, &metadata(generated_at)).unwrap();
        tool_dir
    }

    #[test]
    fn cleanup_expired_temporary_tools_removes_only_expired_tools() {
        let project = tempdir().unwrap();
        let generated = tempdir().unwrap();
        let validator =
            GeneratedToolsPathValidator::new(project.path(), generated.path(), true).unwrap();
        let old_tool = write_temporary_tool(
            generated.path(),
            "session-a",
            "old-tool",
            Utc::now() - ChronoDuration::hours(25),
        );
        let fresh_tool = write_temporary_tool(
            generated.path(),
            "session-a",
            "fresh-tool",
            Utc::now() - ChronoDuration::hours(1),
        );

        let report = cleanup_expired_temporary_tools(&validator, 24).unwrap();

        assert_eq!(report.scanned_count, 2);
        assert_eq!(report.deleted_count, 1);
        assert_eq!(report.skipped_count, 1);
        assert!(!old_tool.exists());
        assert!(fresh_tool.exists());
    }
}
