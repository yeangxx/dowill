//! Append-only audit and evaluation records for capability runtime surfaces.

use crate::CapabilityStatus;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityAuditEventKind {
    CapabilityLoaded,
    CapabilityInvalid,
    CapabilityValidated,
    CapabilitySelected,
    DraftCreated,
    ToolDraftSandboxStarted,
    ToolDraftSandboxFinished,
    ApprovalRequested,
    CapabilityPromoted,
    CapabilityDeprecated,
    CapabilityBlocked,
    CapabilityExecutionFailed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityAuditEvent {
    pub event: CapabilityAuditEventKind,
    pub capability_id: Option<String>,
    pub run_id: Option<String>,
    pub session_id: Option<String>,
    pub message: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityEvalRecord {
    pub run_id: String,
    pub session_id: String,
    pub capability_ids: Vec<String>,
    pub task_summary: String,
    pub completed: bool,
    pub output_contract_satisfied: bool,
    pub tool_policy_satisfied: bool,
    pub permission_violations: Vec<String>,
    pub user_feedback: Option<String>,
    pub promoted: bool,
    pub failure_reason: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityPromotionDecision {
    pub capability_id: String,
    pub from_status: CapabilityStatus,
    pub to_status: CapabilityStatus,
    pub confirmed: bool,
    pub reason: String,
}

pub fn append_capability_audit_event(
    root: &Path,
    event: &CapabilityAuditEvent,
) -> io::Result<PathBuf> {
    let path = root.join("audit").join("capability-events.jsonl");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    let text = serde_json::to_string(&redact_audit_event(event)).map_err(io::Error::other)?;
    writeln!(file, "{text}")?;
    Ok(path)
}

pub fn write_capability_eval_record(
    root: &Path,
    record: &CapabilityEvalRecord,
) -> io::Result<PathBuf> {
    let safe_run_id = safe_file_stem(&record.run_id);
    let path = root
        .join("eval")
        .join("results")
        .join(format!("{safe_run_id}.json"));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text =
        serde_json::to_string_pretty(&redact_eval_record(record)).map_err(io::Error::other)?;
    fs::write(&path, text)?;
    Ok(path)
}

pub fn promotion_allowed(decision: &CapabilityPromotionDecision) -> Result<(), String> {
    if !decision.confirmed {
        return Err("capability promotion requires explicit user confirmation".to_owned());
    }
    if decision.to_status == CapabilityStatus::Trusted
        && decision.from_status == CapabilityStatus::Draft
    {
        return Err("draft capability cannot be promoted directly to trusted".to_owned());
    }
    if decision.to_status == CapabilityStatus::Blocked && decision.reason.trim().is_empty() {
        return Err("blocking a capability requires a reason".to_owned());
    }
    Ok(())
}

fn redact_audit_event(event: &CapabilityAuditEvent) -> CapabilityAuditEvent {
    let mut redacted = event.clone();
    redacted.message = redact_sensitive(&redacted.message);
    redacted
}

fn redact_eval_record(record: &CapabilityEvalRecord) -> CapabilityEvalRecord {
    let mut redacted = record.clone();
    redacted.task_summary = redact_sensitive(&redacted.task_summary);
    redacted.user_feedback = redacted.user_feedback.as_deref().map(redact_sensitive);
    redacted.failure_reason = redacted.failure_reason.as_deref().map(redact_sensitive);
    redacted.permission_violations = redacted
        .permission_violations
        .iter()
        .map(|value| redact_sensitive(value))
        .collect();
    redacted
}

fn redact_sensitive(input: &str) -> String {
    let lowered = input.to_ascii_lowercase();
    if lowered.contains("secret")
        || lowered.contains("api_key")
        || lowered.contains("apikey")
        || lowered.contains("token")
        || lowered.contains("password")
    {
        "[REDACTED]".to_owned()
    } else {
        input.to_owned()
    }
}

fn safe_file_stem(input: &str) -> String {
    input
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn capability_audit_redacts_secrets() {
        let root = tempdir().unwrap();
        let event = CapabilityAuditEvent {
            event: CapabilityAuditEventKind::DraftCreated,
            capability_id: Some("cap-a".to_owned()),
            run_id: Some("run-1".to_owned()),
            session_id: Some("session-1".to_owned()),
            message: "api_key=abc".to_owned(),
            created_at: Utc::now(),
        };

        let path = append_capability_audit_event(root.path(), &event).unwrap();
        let text = fs::read_to_string(&path).unwrap();

        assert!(text.contains("[REDACTED]"));
        assert!(!text.contains("abc"));
    }

    #[test]
    fn capability_eval_record_redacts_feedback() {
        let root = tempdir().unwrap();
        let record = CapabilityEvalRecord {
            run_id: "run/1".to_owned(),
            session_id: "session-1".to_owned(),
            capability_ids: vec!["cap-a".to_owned()],
            task_summary: "normal".to_owned(),
            completed: true,
            output_contract_satisfied: true,
            tool_policy_satisfied: true,
            permission_violations: vec!["token leaked".to_owned()],
            user_feedback: Some("password=abc".to_owned()),
            promoted: false,
            failure_reason: None,
            created_at: Utc::now(),
        };

        let path = write_capability_eval_record(root.path(), &record).unwrap();
        let text = fs::read_to_string(&path).unwrap();

        assert!(text.contains("[REDACTED]"));
        assert!(!text.contains("abc"));
        assert!(path.ends_with("run_1.json"));
    }

    #[test]
    fn promotion_requires_confirmation_and_no_direct_trust() {
        let unconfirmed = CapabilityPromotionDecision {
            capability_id: "cap-a".to_owned(),
            from_status: CapabilityStatus::Draft,
            to_status: CapabilityStatus::Verified,
            confirmed: false,
            reason: "ok".to_owned(),
        };
        assert!(promotion_allowed(&unconfirmed).is_err());

        let direct_trust = CapabilityPromotionDecision {
            confirmed: true,
            to_status: CapabilityStatus::Trusted,
            ..unconfirmed
        };
        assert!(promotion_allowed(&direct_trust).is_err());
    }
}
