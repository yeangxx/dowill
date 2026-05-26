use crate::runtime::permissions::{
    append_line_range, command_argument, line_range_argument, path_argument,
    search_target_argument, web_target_argument,
};
use chrono::Utc;
use opend_credentials::{redact_json, redact_text};
use opend_protocol::{
    AgentStatusPayload, AgentStatusPhase, AgentStatusSource, AssistantMessageCompletedPayload,
    CheckpointCreatedPayload, CheckpointId, CommandOutput, DonePayload, EngineCall,
    EngineCallDeltaPayload, EngineCallFinishedPayload, EngineCallStartedPayload, EngineResult,
    EventId, FinalResultContract, Message, MessageAttachment, PermissionRequest, PlanId,
    RunActivityKind, RunActivityPayload, RunActivityStatus, RunActivityVisibility, RunDiagnostics,
    RunId, RunMode, RunStartedPayload, RuntimeEvent, SessionId, SessionMessage,
    TaskPlanApprovalRecord, TaskRun, TaskRunPayload, TaskRunSource, TaskRunStatus,
    TaskRunStatusChangedPayload, TaskRunTerminalPayload, TextDeltaPayload, TokenUsage, ToolCallId,
    UsageUpdatedPayload,
};
use serde_json::Value;
use std::{sync::Arc, time::Instant};
use tokio::sync::{Mutex, MutexGuard};

#[derive(Clone)]
pub(crate) struct RunEventSequencer {
    sequence: Arc<Mutex<u64>>,
}

pub(crate) fn elapsed_millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl RunEventSequencer {
    pub(crate) fn new(sequence: u64) -> Self {
        Self {
            sequence: Arc::new(tokio::sync::Mutex::new(sequence)),
        }
    }

    pub(crate) async fn sync_back(&self, sequence: &mut u64) {
        *sequence = *self.sequence.lock().await;
    }

    pub(crate) async fn lock(&self) -> MutexGuard<'_, u64> {
        self.sequence.lock().await
    }
}

pub(crate) fn run_activity_request_id(run_id: &RunId) -> String {
    format!("run:{}:request", run_id.as_str())
}

pub(crate) fn run_activity_final_id(run_id: &RunId) -> String {
    format!("run:{}:final", run_id.as_str())
}

pub(crate) fn run_activity_verification_id(run_id: &RunId) -> String {
    format!("run:{}:verification", run_id.as_str())
}

pub(crate) fn code_step_activity_id(run_id: &RunId) -> String {
    format!("run:{}:code_step_runner", run_id.as_str())
}

pub(crate) fn tool_activity_id(call: &EngineCall) -> String {
    format!("tool:{}", call.id.as_str())
}

pub(crate) fn permission_activity_id(request: &PermissionRequest) -> String {
    format!("permission:{}", request.id.as_str())
}

pub(crate) fn run_started_payload(
    input: Option<String>,
    attachments: Vec<MessageAttachment>,
) -> RunStartedPayload {
    RunStartedPayload { input, attachments }
}

pub(crate) struct TaskRunCreatedPayloadInput {
    pub(crate) run_id: RunId,
    pub(crate) session_id: SessionId,
    pub(crate) mode: RunMode,
    pub(crate) status: TaskRunStatus,
    pub(crate) source: TaskRunSource,
    pub(crate) active_plan_id: Option<PlanId>,
    pub(crate) approvals: Vec<TaskPlanApprovalRecord>,
}

pub(crate) fn task_run_created_payload(input: TaskRunCreatedPayloadInput) -> TaskRunPayload {
    let now = Utc::now();
    TaskRunPayload {
        run: TaskRun {
            id: input.run_id,
            session_id: input.session_id,
            mode: input.mode,
            status: input.status,
            source: input.source,
            active_plan_id: input.active_plan_id,
            approvals: input.approvals,
            created_at: now,
            updated_at: now,
            last_event_at: Some(now),
            deadline_at: None,
            budget_summary: None,
            worker_graph: None,
            cancel_requested_at: None,
            cancel_completed_at: None,
            cancel_latency_ms: None,
        },
    }
}

pub(crate) fn engine_call_started_payload(engine_call: EngineCall) -> EngineCallStartedPayload {
    EngineCallStartedPayload { engine_call }
}

pub(crate) fn engine_call_finished_payload(
    engine_call_id: ToolCallId,
    result: EngineResult,
) -> EngineCallFinishedPayload {
    EngineCallFinishedPayload {
        engine_call_id,
        result,
    }
}

pub(crate) fn task_run_status_changed_payload(
    run_id: &RunId,
    previous_status: TaskRunStatus,
    status: TaskRunStatus,
    reason: Option<String>,
) -> TaskRunStatusChangedPayload {
    TaskRunStatusChangedPayload {
        run_id: run_id.clone(),
        previous_status,
        status,
        reason,
    }
}

pub(crate) fn task_run_terminal_payload(
    run_id: &RunId,
    status: TaskRunStatus,
    message: Option<String>,
) -> TaskRunTerminalPayload {
    TaskRunTerminalPayload {
        run_id: run_id.clone(),
        status,
        message,
    }
}

pub(crate) fn text_delta_payload(text: impl Into<String>) -> TextDeltaPayload {
    TextDeltaPayload { text: text.into() }
}

pub(crate) fn assistant_message_completed_payload(
    message: Message,
    finish_reason: Option<String>,
) -> AssistantMessageCompletedPayload {
    AssistantMessageCompletedPayload {
        message,
        finish_reason,
    }
}

pub(crate) fn engine_call_delta_payload(
    index: u64,
    id: Option<String>,
    name_delta: Option<String>,
    arguments_delta: Option<String>,
) -> EngineCallDeltaPayload {
    EngineCallDeltaPayload {
        index,
        id,
        name_delta,
        arguments_delta,
    }
}

pub(crate) fn checkpoint_created_payload(checkpoint_id: CheckpointId) -> CheckpointCreatedPayload {
    CheckpointCreatedPayload { checkpoint_id }
}

pub(crate) fn usage_updated_payload(usage: TokenUsage) -> UsageUpdatedPayload {
    UsageUpdatedPayload { usage }
}

pub(crate) fn done_payload(
    message: Option<Message>,
    usage: Option<TokenUsage>,
    finish_reason: Option<String>,
) -> DonePayload {
    DonePayload {
        message,
        usage,
        finish_reason,
        final_result: None,
    }
}

pub(crate) fn done_payload_with_final_result(
    message: Option<Message>,
    usage: Option<TokenUsage>,
    finish_reason: Option<String>,
    final_result: Option<FinalResultContract>,
) -> DonePayload {
    DonePayload {
        message,
        usage,
        finish_reason,
        final_result,
    }
}

pub(crate) struct AgentStatusPayloadInput<'a> {
    pub(crate) phase: AgentStatusPhase,
    pub(crate) summary: String,
    pub(crate) recoverable: bool,
    pub(crate) source: AgentStatusSource,
    pub(crate) stage: Option<String>,
    pub(crate) run_id: Option<&'a RunId>,
    pub(crate) session_id: Option<&'a SessionId>,
    pub(crate) elapsed_ms: Option<u64>,
    pub(crate) details: Option<String>,
}

pub(crate) fn agent_status_payload(input: AgentStatusPayloadInput<'_>) -> AgentStatusPayload {
    AgentStatusPayload {
        phase: input.phase,
        summary: input.summary,
        recoverable: input.recoverable,
        source: input.source,
        stage: input.stage,
        run_id: input.run_id.cloned(),
        session_id: input.session_id.cloned(),
        elapsed_ms: input.elapsed_ms,
        details: input.details,
    }
}

pub(crate) fn request_activity_payload(
    run_id: &RunId,
    evidence_event_ids: Vec<EventId>,
) -> RunActivityPayload {
    RunActivityPayload {
        activity_id: run_activity_request_id(run_id),
        kind: RunActivityKind::Request,
        status: RunActivityStatus::Running,
        title: "Request submitted".to_owned(),
        detail: Some("Runtime accepted the task".to_owned()),
        target: None,
        visibility: RunActivityVisibility::Summary,
        evidence_event_ids,
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: None,
    }
}

pub(crate) struct CheckpointActivityPayloadInput<'a> {
    pub(crate) run_id: &'a RunId,
    pub(crate) sequence: u64,
    pub(crate) activity_segment: &'a str,
    pub(crate) title: &'a str,
    pub(crate) description: &'a str,
    pub(crate) label: &'a str,
    pub(crate) visibility: RunActivityVisibility,
    pub(crate) evidence_event_ids: Vec<EventId>,
    pub(crate) diagnostics: Option<RunDiagnostics>,
}

pub(crate) fn checkpoint_activity_payload(
    input: CheckpointActivityPayloadInput<'_>,
) -> RunActivityPayload {
    RunActivityPayload {
        activity_id: format!(
            "run:{}:{}:{}",
            input.run_id.as_str(),
            input.activity_segment,
            input.sequence
        ),
        kind: RunActivityKind::Checkpoint,
        status: RunActivityStatus::Succeeded,
        title: input.title.to_owned(),
        detail: Some(input.description.to_owned()),
        target: Some(input.label.to_owned()),
        visibility: input.visibility,
        evidence_event_ids: input.evidence_event_ids,
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: input.diagnostics,
    }
}

pub(crate) fn redacted_message(mut message: Message) -> Message {
    if let Some(content) = message.content {
        message.content = Some(redact_text(&content));
    }
    if let Some(reasoning_content) = message.reasoning_content {
        message.reasoning_content = Some(redact_text(&reasoning_content));
    }
    for call in &mut message.tool_calls {
        call.arguments = redact_text(&call.arguments);
    }
    message
}

pub(crate) fn redacted_event(event: RuntimeEvent) -> RuntimeEvent {
    let Ok(mut value) = serde_json::to_value(&event) else {
        return event;
    };
    redact_json(&mut value);
    serde_json::from_value(value).unwrap_or(event)
}

pub(crate) fn session_message(message: Message) -> SessionMessage {
    SessionMessage {
        message,
        timestamp: Utc::now(),
        metadata: serde_json::Value::Null,
    }
}

pub(crate) fn terminal_activity(
    run_id: &RunId,
    status: RunActivityStatus,
    title: &str,
    detail: &str,
    evidence_event_ids: Vec<EventId>,
) -> RunActivityPayload {
    RunActivityPayload {
        activity_id: format!("run:{}:terminal", run_id.as_str()),
        kind: RunActivityKind::Error,
        status,
        title: title.to_owned(),
        detail: Some(trim_activity_detail(detail)),
        target: None,
        visibility: RunActivityVisibility::Summary,
        evidence_event_ids,
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: None,
    }
}

pub(crate) fn terminal_activity_with_diagnostics(
    run_id: &RunId,
    status: RunActivityStatus,
    title: &str,
    detail: &str,
    evidence_event_ids: Vec<EventId>,
    diagnostics: RunDiagnostics,
) -> RunActivityPayload {
    let mut payload = terminal_activity(run_id, status, title, detail, evidence_event_ids);
    payload.diagnostics = Some(diagnostics);
    payload
}

pub(crate) fn tool_activity_payload(
    call: &EngineCall,
    status: RunActivityStatus,
    result: Option<&EngineResult>,
    evidence_event_ids: Vec<EventId>,
) -> RunActivityPayload {
    let kind = tool_activity_kind(call);
    let target = tool_activity_target(call, result);
    let title = tool_activity_title(kind, status);
    let detail = tool_activity_detail(call, result, status);
    RunActivityPayload {
        activity_id: tool_activity_id(call),
        kind,
        status,
        title,
        detail,
        target,
        visibility: RunActivityVisibility::User,
        evidence_event_ids,
        engine_call_id: Some(call.id.clone()),
        permission_request_id: None,
        duration_ms: result.and_then(tool_result_duration_ms),
        diagnostics: None,
    }
}

fn tool_result_duration_ms(result: &EngineResult) -> Option<u64> {
    result
        .diagnostics
        .get("trace")
        .and_then(|trace| trace.get("duration_ms"))
        .and_then(serde_json::Value::as_u64)
}

fn tool_activity_kind(call: &EngineCall) -> RunActivityKind {
    let normalized = normalize_tool_name(&call.name);
    let command = command_argument(&call.arguments);
    if !command.is_empty() && is_verification_command(&command) {
        return RunActivityKind::Verification;
    }
    if matches!(
        normalized.as_str(),
        "web_research"
            | "search_research"
            | "web_provider_status"
            | "search_provider_status"
            | "web_search"
            | "search_crawl_site"
            | "search_web"
            | "search_internet"
            | "brave_search"
            | "search_query"
            | "web_search_query"
            | "browser_search"
            | "openai_search"
    ) {
        return RunActivityKind::WebSearch;
    }
    if matches!(
        normalized.as_str(),
        "web_open_page"
            | "web_source_open"
            | "search_open_source"
            | "search_browser_open_source"
            | "search_extract_structured"
            | "web_extract_links"
            | "web_explore"
            | "web_extract_api_spec"
            | "fetch_url"
            | "fetch_webpage"
            | "read_url"
            | "read_webpage"
            | "get_url"
            | "open_url"
            | "open_page"
            | "browser_open"
    ) {
        return RunActivityKind::WebRead;
    }
    if matches!(
        normalized.as_str(),
        "search_files"
            | "symbol_search"
            | "grep_search"
            | "file_search"
            | "search_in_file"
            | "search_file"
            | "search_local_index"
            | "semantic_search"
            | "ripgrep"
            | "rg"
    ) {
        return RunActivityKind::CodeSearch;
    }
    if matches!(
        normalized.as_str(),
        "read_file"
            | "read_files"
            | "get_file"
            | "view_file"
            | "cat"
            | "show_diff"
            | "read_document"
    ) {
        return RunActivityKind::FileRead;
    }
    if matches!(
        normalized.as_str(),
        "list_dir"
            | "list_directory"
            | "list_files"
            | "read_directory"
            | "read_directory_tree"
            | "find_files"
            | "project_graph"
            | "project_tree"
            | "scan_project"
            | "quick_scan_project_map"
    ) {
        return RunActivityKind::ProjectScan;
    }
    if matches!(
        normalized.as_str(),
        "write_file"
            | "create_file"
            | "save_file"
            | "write_to_file"
            | "overwrite_file"
            | "append_file"
            | "append_to_file"
            | "str_replace_in_file"
            | "str_replace"
            | "replace_in_file"
            | "patch_file"
            | "edit_file"
            | "apply_diff"
            | "apply_patch"
            | "insert_content"
            | "multi_replace"
            | "multi_replace_string_in_file"
            | "apply_mutation"
            | "preview_mutation"
    ) {
        return RunActivityKind::FileEdit;
    }
    if matches!(
        normalized.as_str(),
        "run_command"
            | "run_terminal_command"
            | "execute_command"
            | "bash"
            | "shell"
            | "run_in_terminal"
    ) {
        return RunActivityKind::Command;
    }
    RunActivityKind::Thinking
}

pub(crate) fn normalize_tool_name(name: &str) -> String {
    name.trim()
        .to_ascii_lowercase()
        .replace([' ', '.', '-'], "_")
}

fn is_verification_command(command: &str) -> bool {
    let lowered = command.to_ascii_lowercase();
    lowered.contains("cargo test")
        || lowered.contains("cargo check")
        || lowered.contains("npm run test")
        || lowered.contains("npm run build")
        || lowered.contains("pnpm test")
        || lowered.contains("pnpm build")
        || lowered.contains("yarn test")
        || lowered.contains("yarn build")
        || lowered.contains("tauri build")
}

fn tool_activity_target(call: &EngineCall, result: Option<&EngineResult>) -> Option<String> {
    let kind = tool_activity_kind(call);
    let target = match kind {
        RunActivityKind::FileRead | RunActivityKind::ProjectScan => path_argument(&call.arguments)
            .or_else(|| line_range_argument(&call.arguments))
            .map(|path| append_line_range(path, &call.arguments)),
        RunActivityKind::CodeSearch => search_target_argument(&call.arguments),
        RunActivityKind::FileEdit => result
            .and_then(|next| {
                next.file_changes()
                    .first()
                    .map(|change| change.path.clone())
            })
            .or_else(|| path_argument(&call.arguments))
            .or_else(|| search_target_argument(&call.arguments)),
        RunActivityKind::Command | RunActivityKind::Verification => {
            let command = command_argument(&call.arguments);
            (!command.is_empty()).then_some(command)
        }
        RunActivityKind::WebSearch | RunActivityKind::WebRead => {
            web_target_argument(&call.arguments)
        }
        _ => path_argument(&call.arguments)
            .or_else(|| web_target_argument(&call.arguments))
            .or_else(|| search_target_argument(&call.arguments)),
    };
    target
        .filter(|text| !text.trim().is_empty())
        .or_else(|| Some(call.name.clone()))
        .map(|text| trim_activity_detail(&text))
}

fn tool_activity_detail(
    call: &EngineCall,
    result: Option<&EngineResult>,
    status: RunActivityStatus,
) -> Option<String> {
    if status == RunActivityStatus::Running {
        return tool_activity_target(call, None);
    }
    if let Some(result) = result {
        if let Some(detail) = search_result_activity_detail(result) {
            if result.is_failure() {
                let error = result
                    .error_message()
                    .filter(|error| !error.trim().is_empty())
                    .unwrap_or("Tool failed");
                return Some(trim_activity_detail_to(&format!("{error}; {detail}"), 160));
            }
            return Some(trim_activity_detail_to(&detail, 160));
        }
        if let Some(command) = result.command_output() {
            return Some(trim_activity_detail(&command_activity_detail(
                &call.arguments,
                result,
                command,
            )));
        }
        if result.is_failure() {
            if let Some(error) = result.error_message() {
                return Some(trim_activity_detail(error));
            }
            if !result.output_text().is_empty() {
                return Some("Tool failed; see execution details".to_owned());
            }
            return Some("Tool failed".to_owned());
        }
        let file_changes = result.file_changes();
        if !file_changes.is_empty() {
            let paths = file_changes
                .iter()
                .take(3)
                .map(|change| change.path.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Some(trim_activity_detail(&format!(
                "{} file(s) changed{}",
                file_changes.len(),
                if paths.is_empty() {
                    String::new()
                } else {
                    format!(": {paths}")
                }
            )));
        }
    }
    tool_activity_target(call, result)
}

fn search_result_activity_detail(result: &EngineResult) -> Option<String> {
    let tool = string_field(&result.data, "tool")?;
    if tool == "search_local_index" {
        return local_index_activity_detail(&result.data);
    }
    if !matches!(
        tool.as_str(),
        "web_research"
            | "search_research"
            | "web_search"
            | "search_provider_status"
            | "web_provider_status"
            | "search_crawl_site"
    ) {
        return None;
    }

    let research = result.data.get("research").unwrap_or(&result.data);
    let sources = research
        .get("sources")
        .and_then(Value::as_array)
        .or_else(|| result.data.get("results").and_then(Value::as_array));
    let source_counts = sources.map(|items| source_state_counts(items));
    let failure_count = array_len(research, "failures")
        .or_else(|| array_len(&result.data, "failures"))
        .unwrap_or(0);
    let telemetry = research.get("telemetry").unwrap_or(&Value::Null);

    let mut parts = Vec::new();
    let mut citation_gate_needed = false;
    if let Some(count) = array_len(research, "query_plan") {
        parts.push(format!("query_plan={count}"));
    }
    if let Some(counts) = source_counts {
        parts.push(format!("fetched={}", counts.fetched));
        parts.push(format!("candidate_only={}", counts.candidate_only));
        parts.push(format!("stale={}", counts.stale));
        parts.push(format!("failed={}", counts.failed));
        citation_gate_needed = counts.candidate_only > 0 || counts.stale > 0 || counts.failed > 0;
    }
    if search_freshness_unverified(research, &result.data) {
        parts.push("freshness=unverified".to_owned());
    }
    if failure_count > 0 {
        parts.push(format!("provider_failures={failure_count}"));
    }
    if let Some(stop_reason) = string_field(telemetry, "stop_reason") {
        parts.push(format!("stop_reason={stop_reason}"));
    }
    if citation_gate_needed {
        parts.push("no_cite".to_owned());
    }

    (!parts.is_empty()).then(|| parts.join(", "))
}

fn search_freshness_unverified(research: &Value, data: &Value) -> bool {
    [research, data].iter().any(|value| {
        string_field(value, "error_kind").as_deref() == Some("freshness_unverified")
            || array_has_error_kind(value, "failures", "freshness_unverified")
            || array_has_freshness_signal(value, "sources")
            || array_has_freshness_signal(value, "results")
    })
}

fn array_has_error_kind(value: &Value, key: &str, error_kind: &str) -> bool {
    value
        .get(key)
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items
                .iter()
                .any(|item| string_field(item, "error_kind").as_deref() == Some(error_kind))
        })
}

fn array_has_freshness_signal(value: &Value, key: &str) -> bool {
    value
        .get(key)
        .and_then(Value::as_array)
        .is_some_and(|items| items.iter().any(source_has_freshness_signal))
}

fn source_has_freshness_signal(source: &Value) -> bool {
    source
        .get("signals")
        .and_then(Value::as_array)
        .is_some_and(|signals| {
            signals.iter().any(|signal| {
                matches!(
                    signal.as_str(),
                    Some("freshness_unverified" | "requires_freshness_disclosure")
                )
            })
        })
}

fn local_index_activity_detail(data: &Value) -> Option<String> {
    let telemetry = data.get("telemetry").unwrap_or(&Value::Null);
    let returned = u64_field(telemetry, "returned_sources").or_else(|| {
        data.get("sources")
            .and_then(Value::as_array)
            .map(|sources| sources.len() as u64)
    });
    let mut parts = Vec::new();
    if let Some(returned) = returned {
        parts.push(format!("local_index_returned={returned}"));
    }
    if let Some(indexed) = u64_field(telemetry, "indexed_sources") {
        parts.push(format!("indexed_sources={indexed}"));
    }
    if let Some(scanned) = u64_field(telemetry, "scanned_files") {
        parts.push(format!("scanned_files={scanned}"));
    }
    if let Some(artifacts) = u64_field(telemetry, "indexed_artifacts") {
        parts.push(format!("indexed_artifacts={artifacts}"));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

#[derive(Clone, Copy)]
struct SourceStateCounts {
    fetched: usize,
    candidate_only: usize,
    stale: usize,
    failed: usize,
}

fn source_state_counts(sources: &[Value]) -> SourceStateCounts {
    let mut counts = SourceStateCounts {
        fetched: 0,
        candidate_only: 0,
        stale: 0,
        failed: 0,
    };
    for source in sources {
        match string_field(source, "source_state")
            .or_else(|| string_field(source, "fetch_status"))
            .or_else(|| string_field(source, "state"))
            .as_deref()
        {
            Some("fetched" | "browser_fetched" | "artifact_ref") => counts.fetched += 1,
            Some("candidate_only") => counts.candidate_only += 1,
            Some("stale") => counts.stale += 1,
            Some("failed") => counts.failed += 1,
            _ => {}
        }
    }
    counts
}

fn array_len(value: &Value, key: &str) -> Option<usize> {
    value.get(key).and_then(Value::as_array).map(Vec::len)
}

fn u64_field(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn command_activity_detail(
    arguments: &Value,
    result: &EngineResult,
    command: &CommandOutput,
) -> String {
    let mut parts = Vec::new();
    if let Some(cwd) = arguments
        .get("cwd")
        .and_then(Value::as_str)
        .or_else(|| result.data.get("cwd").and_then(Value::as_str))
    {
        parts.push(format!("cwd {cwd}"));
    }
    if let Some(code) = command.exit_code {
        parts.push(format!("exit {code}"));
    } else if command.timed_out {
        parts.push("timed out".to_owned());
    } else if result.is_success() {
        parts.push("completed".to_owned());
    } else {
        parts.push("failed".to_owned());
    }
    if let Some(timeout) = result.data.get("timeout_secs").and_then(Value::as_u64) {
        parts.push(format!("timeout {timeout}s"));
    }
    if let Some(error) = result
        .error_message()
        .filter(|error| !error.trim().is_empty())
    {
        parts.push(error.to_owned());
    }
    parts.join(", ")
}

fn tool_activity_title(kind: RunActivityKind, status: RunActivityStatus) -> String {
    let running = status == RunActivityStatus::Running;
    let failed = status == RunActivityStatus::Failed;
    match kind {
        RunActivityKind::ProjectScan => {
            if running {
                "Inspecting project"
            } else {
                "Inspected project"
            }
        }
        RunActivityKind::FileRead => {
            if running {
                "Reading file"
            } else {
                "Read file"
            }
        }
        RunActivityKind::CodeSearch => {
            if running {
                "Searching code"
            } else {
                "Searched code"
            }
        }
        RunActivityKind::WebSearch => {
            if running {
                "Searching web"
            } else {
                "Searched web"
            }
        }
        RunActivityKind::WebRead => {
            if running {
                "Reading web page"
            } else {
                "Read web page"
            }
        }
        RunActivityKind::FileEdit => {
            if running {
                "Editing file"
            } else if failed {
                "File edit failed"
            } else {
                "Edited file"
            }
        }
        RunActivityKind::Verification => {
            if running {
                "Verifying result"
            } else if failed {
                "Verification failed"
            } else {
                "Verification passed"
            }
        }
        RunActivityKind::Command => {
            if running {
                "Running command"
            } else if failed {
                "Command failed"
            } else {
                "Command completed"
            }
        }
        _ => {
            if running {
                "Working"
            } else if failed {
                "Step failed"
            } else {
                "Step completed"
            }
        }
    }
    .to_owned()
}

pub(crate) fn trim_activity_detail(detail: &str) -> String {
    trim_activity_detail_to(detail, 120)
}

fn trim_activity_detail_to(detail: &str, max_chars: usize) -> String {
    if detail.chars().count() <= max_chars {
        return detail.to_owned();
    }
    let mut output = detail.chars().take(max_chars).collect::<String>();
    output.push_str("...");
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::{PermissionMode, PermissionRisk, RequestId, ToolCallId};

    #[test]
    fn activity_ids_stay_stable() {
        let run_id = RunId::from("run-1");
        let call = EngineCall {
            id: ToolCallId::from("call-1"),
            name: "read_file".to_owned(),
            arguments: serde_json::json!({}),
        };
        let request = PermissionRequest {
            id: RequestId::from("perm-1"),
            action: opend_protocol::Action::EngineCall { call: call.clone() },
            mode: PermissionMode::Ask,
            risk: PermissionRisk::Read,
            dangerous: false,
            reason: None,
            context: serde_json::json!({}),
        };

        assert_eq!(run_activity_request_id(&run_id), "run:run-1:request");
        assert_eq!(run_activity_final_id(&run_id), "run:run-1:final");
        assert_eq!(
            run_activity_verification_id(&run_id),
            "run:run-1:verification"
        );
        assert_eq!(code_step_activity_id(&run_id), "run:run-1:code_step_runner");
        assert_eq!(tool_activity_id(&call), "tool:call-1");
        assert_eq!(permission_activity_id(&request), "permission:perm-1");
    }

    #[test]
    fn request_and_checkpoint_activity_payloads_keep_runtime_contract() {
        let run_id = RunId::from("run-1");
        let request = request_activity_payload(&run_id, vec![EventId::from("event-1")]);
        assert_eq!(request.activity_id, "run:run-1:request");
        assert_eq!(request.kind, RunActivityKind::Request);
        assert_eq!(request.status, RunActivityStatus::Running);
        assert_eq!(request.title, "Request submitted");
        assert_eq!(request.evidence_event_ids, vec![EventId::from("event-1")]);

        let checkpoint = checkpoint_activity_payload(CheckpointActivityPayloadInput {
            run_id: &run_id,
            sequence: 7,
            activity_segment: "checkpoint",
            title: "Checkpoint saved",
            description: "after tool execution",
            label: "run completed",
            visibility: RunActivityVisibility::Debug,
            evidence_event_ids: vec![EventId::from("event-2")],
            diagnostics: None,
        });
        assert_eq!(checkpoint.activity_id, "run:run-1:checkpoint:7");
        assert_eq!(checkpoint.kind, RunActivityKind::Checkpoint);
        assert_eq!(checkpoint.status, RunActivityStatus::Succeeded);
        assert_eq!(checkpoint.detail.as_deref(), Some("after tool execution"));
        assert_eq!(checkpoint.target.as_deref(), Some("run completed"));
        assert_eq!(checkpoint.visibility, RunActivityVisibility::Debug);
    }

    #[test]
    fn engine_call_event_payloads_keep_protocol_contract() {
        let call = EngineCall {
            id: ToolCallId::from("call-1"),
            name: "read_file".to_owned(),
            arguments: serde_json::json!({"path": "README.md"}),
        };
        let started = engine_call_started_payload(call.clone());
        assert_eq!(started.engine_call, call);

        let result = EngineResult::ok("read ok");
        let finished = engine_call_finished_payload(call.id.clone(), result.clone());
        assert_eq!(finished.engine_call_id, call.id);
        assert_eq!(finished.result, result);
    }

    #[test]
    fn tool_activity_payload_uses_engine_result_trace_duration() {
        let call = EngineCall {
            id: ToolCallId::from("call-1"),
            name: "read_file".to_owned(),
            arguments: serde_json::json!({"path": "README.md"}),
        };
        let result = EngineResult::ok("read ok")
            .with_diagnostics(serde_json::json!({ "trace": { "duration_ms": 42 } }));

        let payload = tool_activity_payload(
            &call,
            RunActivityStatus::Succeeded,
            Some(&result),
            vec![EventId::from("event-1")],
        );

        assert_eq!(payload.duration_ms, Some(42));
        assert_eq!(payload.engine_call_id, Some(call.id));
    }

    #[test]
    fn tool_activity_payload_summarizes_web_search_trace_details() {
        let call = EngineCall {
            id: ToolCallId::from("call-1"),
            name: "web_research".to_owned(),
            arguments: serde_json::json!({"task": "search pricing"}),
        };
        let result =
            EngineResult::ok("web research selected sources").with_data(serde_json::json!({
                "tool": "web_research",
                "query_plan": [{"query": "pricing"}, {"query": "pricing docs"}],
                "sources": [
                    {"source_state": "fetched"},
                    {"source_state": "candidate_only"},
                    {"source_state": "stale", "signals": ["freshness_unverified"]}
                ],
                "failures": [{"provider_id": "searxng", "error_kind": "timeout"}],
                "telemetry": {"stop_reason": "partial"}
            }));

        let payload = tool_activity_payload(
            &call,
            RunActivityStatus::Succeeded,
            Some(&result),
            vec![EventId::from("event-1")],
        );

        assert_eq!(payload.kind, RunActivityKind::WebSearch);
        let detail = payload.detail.as_deref().unwrap_or_default();
        assert!(detail.contains("query_plan=2"));
        assert!(detail.contains("fetched=1"));
        assert!(detail.contains("candidate_only=1"));
        assert!(detail.contains("stale=1"));
        assert!(detail.contains("freshness=unverified"));
        assert!(detail.contains("provider_failures=1"));
        assert!(detail.contains("stop_reason=partial"));
        assert!(detail.contains("no_cite"));
    }

    #[test]
    fn tool_activity_payload_summarizes_local_index_status() {
        let call = EngineCall {
            id: ToolCallId::from("call-1"),
            name: "search_local_index".to_owned(),
            arguments: serde_json::json!({"query": "provider readiness"}),
        };
        let result =
            EngineResult::ok("local index returned sources").with_data(serde_json::json!({
                "tool": "search_local_index",
                "sources": [{"source_state": "fetched"}],
                "telemetry": {
                    "returned_sources": 1,
                    "indexed_sources": 12,
                    "scanned_files": 20,
                    "indexed_artifacts": 2
                }
            }));

        let payload = tool_activity_payload(
            &call,
            RunActivityStatus::Succeeded,
            Some(&result),
            vec![EventId::from("event-1")],
        );

        assert_eq!(payload.kind, RunActivityKind::CodeSearch);
        assert_eq!(
            payload.detail.as_deref(),
            Some(
                "local_index_returned=1, indexed_sources=12, scanned_files=20, indexed_artifacts=2"
            )
        );
    }

    #[test]
    fn task_run_event_payloads_keep_status_contract() {
        let run_id = RunId::from("run-1");
        let changed = task_run_status_changed_payload(
            &run_id,
            TaskRunStatus::Planning,
            TaskRunStatus::BlockedOnClarification,
            Some("clarification_required".to_owned()),
        );
        assert_eq!(changed.run_id, run_id);
        assert_eq!(changed.previous_status, TaskRunStatus::Planning);
        assert_eq!(changed.status, TaskRunStatus::BlockedOnClarification);
        assert_eq!(changed.reason.as_deref(), Some("clarification_required"));

        let terminal = task_run_terminal_payload(
            &run_id,
            TaskRunStatus::Completed,
            Some("task run completed".to_owned()),
        );
        assert_eq!(terminal.run_id, run_id);
        assert_eq!(terminal.status, TaskRunStatus::Completed);
        assert_eq!(terminal.message.as_deref(), Some("task run completed"));
    }

    #[test]
    fn protocol_event_payload_helpers_keep_wrappers_stable() {
        let run_id = RunId::from("run-1");
        let session_id = SessionId::from("session-1");
        let message = Message {
            role: opend_protocol::MessageRole::Assistant,
            content: Some("done".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        };
        let usage = TokenUsage {
            prompt_tokens: 2,
            completion_tokens: 3,
            total_tokens: 5,
        };

        let started = run_started_payload(Some("hello".to_owned()), Vec::new());
        assert_eq!(started.input.as_deref(), Some("hello"));
        assert!(started.attachments.is_empty());

        let created = task_run_created_payload(TaskRunCreatedPayloadInput {
            run_id: run_id.clone(),
            session_id: session_id.clone(),
            mode: RunMode::Auto,
            status: TaskRunStatus::Classifying,
            source: TaskRunSource::Runtime,
            active_plan_id: None,
            approvals: Vec::new(),
        });
        assert_eq!(created.run.id, run_id);
        assert_eq!(created.run.session_id, session_id);
        assert_eq!(created.run.status, TaskRunStatus::Classifying);
        assert_eq!(created.run.created_at, created.run.updated_at);

        assert_eq!(text_delta_payload("hello").text, "hello");
        assert_eq!(
            assistant_message_completed_payload(message.clone(), Some("stop".to_owned()))
                .finish_reason
                .as_deref(),
            Some("stop")
        );

        let delta = engine_call_delta_payload(
            1,
            Some("call-1".to_owned()),
            Some("read".to_owned()),
            Some("{}".to_owned()),
        );
        assert_eq!(delta.index, 1);
        assert_eq!(delta.id.as_deref(), Some("call-1"));

        let checkpoint_id = CheckpointId::from("checkpoint-1");
        assert_eq!(
            checkpoint_created_payload(checkpoint_id.clone()).checkpoint_id,
            checkpoint_id
        );

        assert_eq!(usage_updated_payload(usage.clone()).usage, usage);
        let done = done_payload(Some(message), Some(usage), Some("stop".to_owned()));
        assert!(done.message.is_some());
        assert_eq!(done.finish_reason.as_deref(), Some("stop"));
        assert!(done.final_result.is_none());

        let status = agent_status_payload(AgentStatusPayloadInput {
            phase: AgentStatusPhase::Preparing,
            summary: "streaming".to_owned(),
            recoverable: false,
            source: AgentStatusSource::Runtime,
            stage: Some("model_streaming".to_owned()),
            run_id: Some(&run_id),
            session_id: Some(&session_id),
            elapsed_ms: None,
            details: Some("detail".to_owned()),
        });
        assert_eq!(status.run_id.as_ref(), Some(&run_id));
        assert_eq!(status.session_id.as_ref(), Some(&session_id));
        assert_eq!(status.stage.as_deref(), Some("model_streaming"));
    }

    #[test]
    fn elapsed_millis_reports_recent_instant_as_bounded_duration() {
        let elapsed = elapsed_millis(Instant::now());

        assert!(elapsed < 1_000);
    }

    #[test]
    fn trim_activity_detail_preserves_short_text_and_truncates_long_text() {
        assert_eq!(trim_activity_detail("short"), "short");

        let long = "a".repeat(121);
        let trimmed = trim_activity_detail(&long);

        assert_eq!(trimmed.chars().count(), 123);
        assert!(trimmed.ends_with("..."));
    }
}
