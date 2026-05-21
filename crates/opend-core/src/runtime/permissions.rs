use crate::runtime::events::permission_activity_id;
use chrono::Utc;
use opend_credentials::redact_json;
use opend_protocol::{
    path_risk_reason, Action, EngineActionDefinition, EngineCall, EventId, PermissionDecision,
    PermissionDecisionRecord, PermissionLevel, PermissionMode, PermissionRequest,
    PermissionResolvedPayload, PermissionRisk, RequestId, RunActivityKind, RunActivityPayload,
    RunActivityStatus, RunActivityVisibility, RunId, SessionId,
};
use serde_json::Value;

pub(crate) struct PermissionClassification {
    pub(crate) action: Action,
    pub(crate) risk: PermissionRisk,
    pub(crate) reason: Option<String>,
    pub(crate) summary: String,
    pub(crate) permission_key: String,
}

pub(crate) struct PermissionRequestInput<'a> {
    pub(crate) call: &'a EngineCall,
    pub(crate) tools: &'a [EngineActionDefinition],
    pub(crate) denied_command_patterns: &'a [String],
    pub(crate) permission_mode: PermissionMode,
    pub(crate) plan_step_context:
        Option<&'a crate::runtime::run_controller::CurrentPlanStepContext>,
}

pub(crate) fn build_permission_request(input: PermissionRequestInput<'_>) -> PermissionRequest {
    let classification =
        classify_tool_call_with_patterns(input.call, input.tools, input.denied_command_patterns);
    let tool_definition = input.tools.iter().find(|tool| tool.name == input.call.name);
    let mut context = serde_json::json!({
        "tool_name": &input.call.name,
        "summary": classification.summary,
        "permission_key": classification.permission_key,
        "arguments": &input.call.arguments,
    });
    if let Some(tool) = tool_definition {
        context["tool"] = serde_json::json!({
            "name": &tool.name,
            "engine_id": &tool.engine_id,
            "permission_level": &tool.permission_level,
            "side_effects": &tool.side_effects,
            "capability_tags": &tool.capability_tags,
        });
        if let Some(engine_id) = &tool.engine_id {
            context["engine_id"] = serde_json::json!(engine_id);
        }
        context["permission_level"] = serde_json::json!(&tool.permission_level);
        if !tool.side_effects.is_empty() {
            context["side_effects"] = serde_json::json!(&tool.side_effects);
        }
        if !tool.capability_tags.is_empty() {
            context["capability_tags"] = serde_json::json!(&tool.capability_tags);
        }
    }
    if let Some(step) = input.plan_step_context {
        context["task_run_step"] = serde_json::json!({
            "plan_id": step.plan_id.as_str(),
            "plan_revision": step.plan_revision,
            "step_id": &step.step_id,
            "title": &step.title,
            "kind": step.kind,
            "risk": step.risk,
            "target_refs": &step.target_refs,
            "checkpoint_policy": step.checkpoint_policy,
            "expected_effects": &step.expected_effects,
            "done_when": &step.done_when,
            "allowed_tool_groups": &step.allowed_tool_groups,
            "forbidden_tool_groups": &step.forbidden_tool_groups,
            "allowed_capability_tags": &step.allowed_capability_tags,
            "forbidden_capability_tags": &step.forbidden_capability_tags,
        });
    }
    PermissionRequest {
        id: RequestId::new(),
        action: classification.action,
        mode: input.permission_mode,
        risk: classification.risk,
        dangerous: classification.risk == PermissionRisk::Dangerous,
        reason: classification.reason,
        context,
    }
}

#[cfg(test)]
pub(crate) fn classify_tool_call(
    call: &EngineCall,
    tools: &[EngineActionDefinition],
) -> PermissionClassification {
    classify_tool_call_with_patterns(call, tools, &[])
}

pub(crate) fn classify_tool_call_with_patterns(
    call: &EngineCall,
    tools: &[EngineActionDefinition],
    denied_command_patterns: &[String],
) -> PermissionClassification {
    let level = tools
        .iter()
        .find(|tool| tool.name == call.name)
        .map(|tool| tool.permission_level.clone())
        .unwrap_or(PermissionLevel::Execute);

    let mut risk = match level {
        PermissionLevel::Read => PermissionRisk::Read,
        PermissionLevel::Write => PermissionRisk::Write,
        PermissionLevel::Execute => PermissionRisk::Execute,
    };
    let mut reason = None;
    let action = match call.name.as_str() {
        "read_file" | "list_directory" | "find_files" | "search_files" | "show_diff" => {
            let target = path_argument(&call.arguments).unwrap_or_else(|| ".".to_owned());
            if let Some(risk_reason) = path_risk_reason("access", &target) {
                risk = PermissionRisk::Dangerous;
                reason = Some(risk_reason);
            }
            Action::Read { target }
        }
        name if name.starts_with("web_") => {
            let target = web_target_argument(&call.arguments).unwrap_or_else(|| name.to_owned());
            Action::Read { target }
        }
        "write_file" | "append_file" | "edit_file" => {
            let path = path_argument(&call.arguments).unwrap_or_default();
            if let Some(risk_reason) = path_risk_reason("write", &path) {
                risk = PermissionRisk::Dangerous;
                reason = Some(risk_reason);
            }
            Action::Write { path }
        }
        "apply_patch" => {
            let path = path_argument(&call.arguments).unwrap_or_default();
            if let Some(risk_reason) = path_risk_reason("patch", &path) {
                risk = PermissionRisk::Dangerous;
                reason = Some(risk_reason);
            }
            Action::Patch { path }
        }
        "run_command" => {
            let command = command_argument(&call.arguments);
            let shell = call
                .arguments
                .get("shell")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if shell {
                risk = PermissionRisk::Dangerous;
                reason =
                    Some("shell execution can run compound or destructive commands".to_owned());
                Action::Shell { command }
            } else {
                if let Some(pattern) =
                    command_matches_denied_pattern(&command, denied_command_patterns)
                {
                    risk = PermissionRisk::Dangerous;
                    reason = Some(format!("dangerous command pattern: {pattern}"));
                }
                Action::Command {
                    command: split_command(&command),
                    shell: false,
                }
            }
        }
        _ if call.name.starts_with("mcp.") => {
            if let Some(risk_reason) = external_tool_risk_reason(&call.arguments) {
                risk = PermissionRisk::Dangerous;
                reason = Some(risk_reason);
            } else {
                reason = Some("external MCP tool provider".to_owned());
            }
            Action::Plugin {
                name: call.name.clone(),
            }
        }
        _ if call.name.contains('.') => {
            if let Some(risk_reason) = external_tool_risk_reason(&call.arguments) {
                risk = PermissionRisk::Dangerous;
                reason = Some(risk_reason);
            } else {
                reason = Some("external plugin tool provider".to_owned());
            }
            Action::Plugin {
                name: call.name.clone(),
            }
        }
        _ => Action::EngineCall { call: call.clone() },
    };

    let summary = action_summary(&action);
    let permission_key = permission_key(&action, risk);
    PermissionClassification {
        action,
        risk,
        reason,
        summary,
        permission_key,
    }
}

pub(crate) fn action_summary(action: &Action) -> String {
    match action {
        Action::Read { target } => format!("read {target}"),
        Action::Write { path } => format!("write {path}"),
        Action::Patch { path } => format!("patch {path}"),
        Action::Shell { command } => format!("shell {command}"),
        Action::Plugin { name } => format!("plugin {name}"),
        Action::EngineCall { call } => format!("tool {} {}", call.name, call.arguments),
        Action::FileWrite { path } => format!("write {path}"),
        Action::Command { command, shell } => {
            format!("command shell={shell} {}", command.join(" "))
        }
    }
}

pub(crate) fn permission_activity_payload(
    request: &PermissionRequest,
    status: RunActivityStatus,
    evidence_event_ids: Vec<EventId>,
) -> RunActivityPayload {
    permission_activity_payload_with_duration(request, status, evidence_event_ids, None)
}

pub(crate) fn permission_activity_payload_with_duration(
    request: &PermissionRequest,
    status: RunActivityStatus,
    evidence_event_ids: Vec<EventId>,
    duration_ms: Option<u64>,
) -> RunActivityPayload {
    RunActivityPayload {
        activity_id: permission_activity_id(request),
        kind: RunActivityKind::Permission,
        status,
        title: match status {
            RunActivityStatus::Blocked => "Waiting for approval",
            RunActivityStatus::Failed => "Approval denied",
            _ => "Approval granted",
        }
        .to_owned(),
        detail: request
            .reason
            .clone()
            .or_else(|| Some(action_summary(&request.action))),
        target: Some(action_summary(&request.action)),
        visibility: RunActivityVisibility::User,
        evidence_event_ids,
        engine_call_id: None,
        permission_request_id: Some(request.id.clone()),
        duration_ms,
        diagnostics: None,
    }
}

pub(crate) fn permission_resolution_activity_status(
    decision: PermissionDecision,
) -> RunActivityStatus {
    if decision == PermissionDecision::Deny {
        RunActivityStatus::Failed
    } else {
        RunActivityStatus::Succeeded
    }
}

pub(crate) fn permission_denied_tool_message(tool_name: &str, reason: Option<&str>) -> String {
    format!(
        "permission denied for tool call {}: {}",
        tool_name,
        reason.unwrap_or("no reason provided")
    )
}

pub(crate) fn permission_denied_orchestration_tool_message(
    tool_name: &str,
    reason: Option<&str>,
) -> String {
    format!(
        "permission denied for orchestration tool {}: {}",
        tool_name,
        reason.unwrap_or("no reason provided")
    )
}

pub(crate) fn permission_decision_record(
    request: &PermissionRequest,
    resolution: &crate::PermissionResolution,
    run_id: &RunId,
    session_id: &SessionId,
) -> PermissionDecisionRecord {
    let mut redacted_request = serde_json::to_value(request).unwrap_or(Value::Null);
    redact_json(&mut redacted_request);
    PermissionDecisionRecord {
        request_id: request.id.clone(),
        session_id: Some(session_id.as_str().to_owned()),
        run_id: Some(run_id.as_str().to_owned()),
        decision: resolution.decision,
        scope: resolution.scope,
        matched_rule: resolution.matched_rule.clone(),
        reason: resolution.reason.clone(),
        timestamp: Utc::now(),
        redacted_request,
    }
}

pub(crate) fn permission_resolved_payload(
    request: &PermissionRequest,
    decision: PermissionDecision,
    record: PermissionDecisionRecord,
) -> PermissionResolvedPayload {
    PermissionResolvedPayload {
        request_id: request.id.clone(),
        decision,
        record: Some(record),
    }
}

fn permission_key(action: &Action, risk: PermissionRisk) -> String {
    format!("{risk:?}:{}", action_summary(action))
}

pub(crate) fn path_argument(arguments: &Value) -> Option<String> {
    arguments
        .get("path")
        .and_then(Value::as_str)
        .or_else(|| arguments.get("cwd").and_then(Value::as_str))
        .map(ToOwned::to_owned)
}

pub(crate) fn line_range_argument(arguments: &Value) -> Option<String> {
    let start = arguments
        .get("line_start")
        .or_else(|| arguments.get("start_line"))
        .or_else(|| arguments.get("offset"))
        .and_then(Value::as_u64);
    let end = arguments
        .get("line_end")
        .or_else(|| arguments.get("end_line"))
        .or_else(|| arguments.get("limit"))
        .and_then(Value::as_u64);
    match (start, end) {
        (Some(start), Some(end)) => Some(format!("lines {start}-{end}")),
        (Some(start), None) => Some(format!("line {start}")),
        (None, Some(end)) => Some(format!("lines 1-{end}")),
        (None, None) => None,
    }
}

pub(crate) fn append_line_range(path: String, arguments: &Value) -> String {
    match line_range_argument(arguments) {
        Some(range) if !path.contains(" line") => format!("{path} {range}"),
        _ => path,
    }
}

pub(crate) fn search_target_argument(arguments: &Value) -> Option<String> {
    let query = arguments
        .get("query")
        .and_then(Value::as_str)
        .or_else(|| arguments.get("pattern").and_then(Value::as_str))
        .or_else(|| arguments.get("regex").and_then(Value::as_str))
        .or_else(|| arguments.get("needle").and_then(Value::as_str));
    let scope = arguments
        .get("path")
        .and_then(Value::as_str)
        .or_else(|| arguments.get("scope").and_then(Value::as_str))
        .or_else(|| arguments.get("glob").and_then(Value::as_str));
    match (query, scope) {
        (Some(query), Some(scope)) => Some(format!("{query} in {scope}")),
        (Some(query), None) => Some(query.to_owned()),
        (None, Some(scope)) => Some(scope.to_owned()),
        (None, None) => None,
    }
}

pub(crate) fn web_target_argument(arguments: &Value) -> Option<String> {
    arguments
        .get("url")
        .and_then(Value::as_str)
        .or_else(|| arguments.get("start_url").and_then(Value::as_str))
        .or_else(|| arguments.get("query").and_then(Value::as_str))
        .or_else(|| arguments.get("task").and_then(Value::as_str))
        .map(ToOwned::to_owned)
}

fn external_tool_risk_reason(arguments: &Value) -> Option<String> {
    if arguments
        .get("dangerous")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Some("external tool marked request as dangerous".to_owned());
    }
    if let Some(path) = path_argument(arguments) {
        if let Some(reason) = path_risk_reason("external tool access", &path) {
            return Some(reason);
        }
    }
    let command = command_argument(arguments);
    if !command.is_empty() && is_dangerous_command(&command) {
        return Some(format!(
            "external tool dangerous command pattern: {command}"
        ));
    }
    if arguments
        .get("shell")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Some("external tool requested shell execution".to_owned());
    }
    None
}

pub(crate) fn command_argument(arguments: &Value) -> String {
    let Some(command) = arguments.get("command") else {
        return String::new();
    };
    if let Some(text) = command.as_str() {
        return text.to_owned();
    }
    if let Some(items) = command.as_array() {
        return items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ");
    }
    String::new()
}

fn split_command(command: &str) -> Vec<String> {
    command
        .split_whitespace()
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>()
}

fn is_dangerous_command(command: &str) -> bool {
    let default_patterns = [
        "rm -rf",
        "del /f",
        "rmdir /s",
        "format ",
        "mkfs",
        "dd if=",
        "git reset --hard",
        "git clean -fd",
        "shutdown",
    ];
    default_patterns
        .iter()
        .any(|pattern| command_matches_pattern(command, pattern))
}

fn command_matches_denied_pattern<'a>(command: &str, patterns: &'a [String]) -> Option<&'a str> {
    patterns
        .iter()
        .map(String::as_str)
        .find(|pattern| command_matches_pattern(command, pattern))
}

fn command_matches_pattern(command: &str, pattern: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    command
        .to_ascii_lowercase()
        .contains(&pattern.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::{
        EngineActionSideEffect, EngineActionVisibility, PermissionRuleScope, PlanId,
        TaskPlanCheckpointPolicy, TaskPlanStepKind, TaskPlanStepRisk, ToolCallId,
    };
    use serde_json::json;

    fn tool(name: &str, permission_level: PermissionLevel) -> EngineActionDefinition {
        EngineActionDefinition {
            name: name.to_owned(),
            description: name.to_owned(),
            input_schema: json!({}),
            permission_level,
            output_schema: json!({"type": "object"}),
            visibility: EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
        }
    }

    fn call(name: &str, arguments: Value) -> EngineCall {
        EngineCall {
            id: ToolCallId::from("call-1"),
            name: name.to_owned(),
            arguments,
        }
    }

    fn plan_step_context() -> crate::runtime::run_controller::CurrentPlanStepContext {
        crate::runtime::run_controller::CurrentPlanStepContext {
            plan_id: PlanId::from("plan-1"),
            plan_revision: 2,
            plan_goal: "edit file".to_owned(),
            step_id: "step-2".to_owned(),
            title: "Apply change".to_owned(),
            kind: TaskPlanStepKind::Modify,
            risk: TaskPlanStepRisk::High,
            target_refs: vec!["src/lib.rs".to_owned()],
            allowed_tool_groups: vec!["write".to_owned()],
            forbidden_tool_groups: vec!["command".to_owned()],
            allowed_capability_tags: vec!["project.write".to_owned()],
            forbidden_capability_tags: vec!["command.execute".to_owned()],
            expected_effects: vec!["file_changed".to_owned()],
            checkpoint_policy: TaskPlanCheckpointPolicy::RequiredBefore,
            done_when: vec!["tests pass".to_owned()],
        }
    }

    #[test]
    fn build_permission_request_preserves_classification_and_context() {
        let tools = vec![tool("write_file", PermissionLevel::Write)
            .with_engine_id("file")
            .with_side_effects(vec![EngineActionSideEffect::Write])
            .with_capability_tags(["project.write"])];
        let call = call(
            "write_file",
            json!({"path": "src/lib.rs", "content": "updated"}),
        );
        let step = plan_step_context();

        let request = build_permission_request(PermissionRequestInput {
            call: &call,
            tools: &tools,
            denied_command_patterns: &[],
            permission_mode: PermissionMode::Ask,
            plan_step_context: Some(&step),
        });

        assert!(matches!(request.action, Action::Write { ref path } if path == "src/lib.rs"));
        assert_eq!(request.mode, PermissionMode::Ask);
        assert_eq!(request.risk, PermissionRisk::Write);
        assert!(!request.dangerous);
        assert_eq!(request.context["tool_name"], json!("write_file"));
        assert_eq!(request.context["engine_id"], json!("file"));
        assert_eq!(request.context["permission_level"], json!("write"));
        assert_eq!(request.context["side_effects"], json!(["write"]));
        assert_eq!(request.context["capability_tags"], json!(["project.write"]));
        assert_eq!(request.context["tool"]["engine_id"], json!("file"));
        assert_eq!(request.context["task_run_step"]["plan_id"], json!("plan-1"));
        assert_eq!(request.context["task_run_step"]["step_id"], json!("step-2"));
        assert_eq!(
            request.context["task_run_step"]["checkpoint_policy"],
            json!("required_before")
        );
        assert_eq!(
            request.context["task_run_step"]["allowed_capability_tags"],
            json!(["project.write"])
        );
    }

    #[test]
    fn build_permission_request_applies_denied_command_patterns() {
        let tools = vec![tool("run_command", PermissionLevel::Execute)];
        let call = call(
            "run_command",
            json!({"command": "danger --target repo", "shell": false}),
        );

        let request = build_permission_request(PermissionRequestInput {
            call: &call,
            tools: &tools,
            denied_command_patterns: &["danger".to_owned()],
            permission_mode: PermissionMode::Auto,
            plan_step_context: None,
        });

        assert!(matches!(request.action, Action::Command { .. }));
        assert_eq!(request.mode, PermissionMode::Auto);
        assert_eq!(request.risk, PermissionRisk::Dangerous);
        assert!(request.dangerous);
        assert!(request.reason.unwrap().contains("danger"));
        assert!(request.context.get("task_run_step").is_none());
    }

    #[test]
    fn permission_resolution_status_and_denied_messages_are_stable() {
        assert_eq!(
            permission_resolution_activity_status(PermissionDecision::Allow),
            RunActivityStatus::Succeeded
        );
        assert_eq!(
            permission_resolution_activity_status(PermissionDecision::Deny),
            RunActivityStatus::Failed
        );
        assert_eq!(
            permission_denied_tool_message("write_file", Some("policy")),
            "permission denied for tool call write_file: policy"
        );
        assert_eq!(
            permission_denied_orchestration_tool_message("apply_patch", None),
            "permission denied for orchestration tool apply_patch: no reason provided"
        );
    }

    #[test]
    fn permission_activity_payload_can_record_wait_duration() {
        let command_call = call("run_command", json!({"command": "cargo test"}));
        let tools = vec![tool("run_command", PermissionLevel::Execute)];
        let request = build_permission_request(PermissionRequestInput {
            call: &command_call,
            tools: &tools,
            denied_command_patterns: &[],
            permission_mode: PermissionMode::Ask,
            plan_step_context: None,
        });

        let payload = permission_activity_payload_with_duration(
            &request,
            RunActivityStatus::Succeeded,
            vec![EventId::from("event-1")],
            Some(123),
        );

        assert_eq!(payload.duration_ms, Some(123));
        assert_eq!(payload.permission_request_id, Some(request.id));
    }

    #[test]
    fn permission_resolved_payload_keeps_audit_record_attached() {
        let request = PermissionRequest {
            id: RequestId::from("perm-1"),
            action: Action::Read {
                target: "README.md".to_owned(),
            },
            mode: PermissionMode::Ask,
            risk: PermissionRisk::Read,
            dangerous: false,
            reason: None,
            context: json!({"tool_name": "read_file"}),
        };
        let record = PermissionDecisionRecord {
            request_id: request.id.clone(),
            session_id: Some("session-1".to_owned()),
            run_id: Some("run-1".to_owned()),
            decision: PermissionDecision::Allow,
            scope: PermissionRuleScope::Once,
            matched_rule: None,
            reason: None,
            timestamp: Utc::now(),
            redacted_request: json!({"id": "perm-1"}),
        };

        let payload =
            permission_resolved_payload(&request, PermissionDecision::Allow, record.clone());

        assert_eq!(payload.request_id, request.id);
        assert_eq!(payload.decision, PermissionDecision::Allow);
        assert_eq!(payload.record, Some(record));
    }
}
