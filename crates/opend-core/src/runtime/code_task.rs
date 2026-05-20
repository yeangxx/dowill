use crate::runtime::events::{code_step_activity_id, normalize_tool_name, trim_activity_detail};
use crate::runtime::permissions::command_argument;
use opend_protocol::RunBudgetSummary;
use opend_protocol::{
    EngineActionDefinition, EngineCall, EngineResult, Message, MessageRole, RunActivityKind,
    RunActivityPayload, RunActivityStatus, RunActivityVisibility, RunDiagnostics, RunId, Session,
};
use serde_json::json;

pub(crate) fn code_step_activity_payload(
    run_id: &RunId,
    state: &crate::CodeRunState,
    status: RunActivityStatus,
    reasons: &[String],
) -> RunActivityPayload {
    let decision = crate::final_decision(state);
    RunActivityPayload {
        activity_id: code_step_activity_id(run_id),
        kind: RunActivityKind::Checkpoint,
        status,
        title: "Code StepRunner".to_owned(),
        detail: Some(trim_activity_detail(&format!(
            "stage={} status={} completed={} evidence={} file_changes={} tests={} continuations_left={} final={:?} reasons={}",
            crate::code_stage_name(state.current_stage),
            crate::code_status_name(state.status),
            state.completed_steps.len(),
            state.tool_evidence.len(),
            state.file_changes.len(),
            state.test_results.len(),
            state.remaining_budget.max_continuations_per_run,
            decision.outcome,
            reasons.join(",")
        ))),
        target: Some(crate::code_stage_name(state.current_stage).to_owned()),
        visibility: RunActivityVisibility::Summary,
        evidence_event_ids: Vec::new(),
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: Some(code_step_run_diagnostics(state, reasons)),
    }
}

pub(crate) fn code_step_timeout_activity_payload(
    run_id: &RunId,
    state: &mut crate::CodeRunState,
    why_timeout: &str,
) -> RunActivityPayload {
    let checkpoint = state.checkpoint();
    let detail = match crate::continuation_request(&checkpoint, why_timeout) {
        Ok(request) => {
            if state.remaining_budget.max_continuations_per_run > 0 {
                state.remaining_budget.max_continuations_per_run -= 1;
            }
            state.status = crate::CodeRunStatus::RecoverableInterrupted;
            format!(
                "continuation_ready stage={} completed={} evidence={} file_changes={} tests={} reason={}",
                crate::code_stage_name(request.current_stage),
                request.completed_steps.len(),
                request.tool_evidence.len(),
                request.file_changes.len(),
                request.test_results.len(),
                request.why_timeout,
            )
        }
        Err(blocker) => {
            state.status = crate::CodeRunStatus::Blocked;
            state.blockers.push(blocker.clone());
            format!("continuation_blocked {}", blocker.message)
        }
    };
    let diagnostics_reasons = vec![detail.clone()];
    RunActivityPayload {
        activity_id: code_step_activity_id(run_id),
        kind: RunActivityKind::Checkpoint,
        status: RunActivityStatus::Blocked,
        title: "Code StepRunner checkpoint".to_owned(),
        detail: Some(detail),
        target: Some(crate::code_stage_name(state.current_stage).to_owned()),
        visibility: RunActivityVisibility::Summary,
        evidence_event_ids: Vec::new(),
        engine_call_id: None,
        permission_request_id: None,
        duration_ms: None,
        diagnostics: Some(code_step_run_diagnostics(state, &diagnostics_reasons)),
    }
}

pub(crate) fn code_step_run_diagnostics(
    state: &crate::CodeRunState,
    reasons: &[String],
) -> RunDiagnostics {
    let decision = crate::final_decision(state);
    RunDiagnostics {
        stage: Some(crate::code_stage_name(state.current_stage).to_owned()),
        status: Some(crate::code_status_name(state.status).to_owned()),
        final_outcome: Some(format!("{:?}", decision.outcome)),
        recoverable: Some(matches!(
            state.status,
            crate::CodeRunStatus::Running | crate::CodeRunStatus::RecoverableInterrupted
        )),
        completed_steps: Some(state.completed_steps.len() as u64),
        evidence_count: Some(state.tool_evidence.len() as u64),
        file_change_count: Some(state.file_changes.len() as u64),
        test_result_count: Some(state.test_results.len() as u64),
        blocker_count: Some(state.blockers.len() as u64),
        continuations_left: Some(state.remaining_budget.max_continuations_per_run as u64),
        remaining_budget: Some(RunBudgetSummary {
            continuations_remaining: Some(state.remaining_budget.max_continuations_per_run as u64),
            ..RunBudgetSummary::default()
        }),
        reasons: reasons.to_vec(),
        ..RunDiagnostics::default()
    }
}

pub(crate) fn code_stage_for_tool_call(call: &EngineCall) -> crate::CodeRunStage {
    let normalized = normalize_tool_name(&call.name);
    let command = command_argument(&call.arguments);
    if !command.is_empty() || normalized.contains("run") || normalized.contains("command") {
        return crate::CodeRunStage::Verify;
    }
    if normalized.contains("write")
        || normalized.contains("edit")
        || normalized.contains("patch")
        || normalized.contains("apply")
        || normalized.contains("append")
    {
        return crate::CodeRunStage::Edit;
    }
    crate::CodeRunStage::Inspect
}

pub(crate) fn code_stage_for_tool_call_with_definition(
    call: &EngineCall,
    tool: Option<&EngineActionDefinition>,
) -> crate::CodeRunStage {
    tool.map(crate::code_stage_for_tool_definition)
        .unwrap_or_else(|| code_stage_for_tool_call(call))
}

pub(crate) fn code_step_tool_allowed(stage: crate::CodeRunStage, call: &EngineCall) -> bool {
    let tool_stage = code_stage_for_tool_call(call);
    match stage {
        crate::CodeRunStage::Inspect => matches!(tool_stage, crate::CodeRunStage::Inspect),
        crate::CodeRunStage::PlanNextStep => matches!(
            tool_stage,
            crate::CodeRunStage::Inspect | crate::CodeRunStage::Edit | crate::CodeRunStage::Verify
        ),
        crate::CodeRunStage::Edit => matches!(
            tool_stage,
            crate::CodeRunStage::Edit | crate::CodeRunStage::Inspect
        ),
        crate::CodeRunStage::Verify => matches!(tool_stage, crate::CodeRunStage::Verify),
        crate::CodeRunStage::SummarizeOrContinue => matches!(
            tool_stage,
            crate::CodeRunStage::Inspect | crate::CodeRunStage::Verify
        ),
        crate::CodeRunStage::Blocked
        | crate::CodeRunStage::Completed
        | crate::CodeRunStage::Failed => false,
    }
}

pub(crate) fn code_step_tool_allowed_with_definition(
    stage: crate::CodeRunStage,
    call: &EngineCall,
    tool: Option<&EngineActionDefinition>,
) -> bool {
    if let Some(tool) = tool {
        return crate::stage_policy_allows_tool(stage, tool).allowed;
    }
    code_step_tool_allowed(stage, call)
}

pub(crate) fn stage_contract_violation_result(
    state: &mut crate::CodeRunState,
    call: &EngineCall,
) -> EngineResult {
    let source_stage = state.current_stage;
    let message = format!(
        "tool '{}' is not allowed during {} stage",
        call.name,
        crate::code_stage_name(source_stage)
    );
    state.status = crate::CodeRunStatus::Blocked;
    state.blockers.push(crate::CodeBlocker {
        code: "stage_contract_violation".to_owned(),
        message: message.clone(),
        source_stage,
    });
    if crate::can_code_stage_transition(source_stage, crate::CodeRunStage::Blocked) {
        let _ = state.complete_stage(crate::CodeRunStage::Blocked);
    } else {
        state.current_stage = crate::CodeRunStage::Blocked;
    }
    EngineResult::fail(message)
        .with_error_code("stage_contract_violation")
        .with_data(json!({"error_kind": "stage_contract_violation"}))
}

pub(crate) fn advance_code_step_state_after_tool(
    state: &mut crate::CodeRunState,
    call: &EngineCall,
    tool: Option<&EngineActionDefinition>,
    result: &EngineResult,
) -> Result<(), String> {
    let stage = code_stage_for_tool_call_with_definition(call, tool);
    if !code_step_tool_allowed_with_definition(state.current_stage, call, tool) {
        state.status = crate::CodeRunStatus::Blocked;
        state.blockers.push(crate::CodeBlocker {
            code: "stage_contract_violation".to_owned(),
            message: format!(
                "tool '{}' is not allowed during {} stage",
                call.name,
                crate::code_stage_name(state.current_stage)
            ),
            source_stage: state.current_stage,
        });
        state.complete_stage(crate::CodeRunStage::Blocked)?;
        return Ok(());
    }
    if result.is_failure() {
        if matches!(stage, crate::CodeRunStage::Verify) {
            state.remaining_budget.max_verify_retries =
                state.remaining_budget.max_verify_retries.saturating_sub(1);
            if state.remaining_budget.max_verify_retries == 0 {
                state.status = crate::CodeRunStatus::Blocked;
            }
        }
        return Ok(());
    }
    if !result.file_changes().is_empty() {
        state.remaining_budget.max_edit_rounds =
            state.remaining_budget.max_edit_rounds.saturating_sub(1);
    }
    let next = if !result.file_changes().is_empty() {
        crate::CodeRunStage::Verify
    } else if result.command_output().is_some() {
        crate::CodeRunStage::SummarizeOrContinue
    } else {
        crate::CodeRunStage::PlanNextStep
    };
    if crate::can_code_stage_transition(state.current_stage, next) {
        state.complete_stage(next)?;
    }
    Ok(())
}

pub(crate) fn restored_code_run_state(
    session: &Session,
    run_id: &RunId,
    user_goal: &str,
) -> Option<crate::CodeRunState> {
    let checkpoint_run_id = session.runtime_state.get("run_id")?.as_str()?;
    if checkpoint_run_id != run_id.as_str() {
        return None;
    }
    if !session
        .active_run_id
        .as_ref()
        .is_some_and(|active_run_id| active_run_id.as_str() == checkpoint_run_id)
    {
        return None;
    }
    let value = session.runtime_state.get("code_run")?;
    if value.is_null() {
        return None;
    }
    let mut state = serde_json::from_value::<crate::CodeRunState>(value.clone()).ok()?;
    if !matches!(
        state.status,
        crate::CodeRunStatus::Running | crate::CodeRunStatus::RecoverableInterrupted
    ) {
        return None;
    }
    if matches!(
        state.current_stage,
        crate::CodeRunStage::Blocked | crate::CodeRunStage::Completed | crate::CodeRunStage::Failed
    ) {
        return None;
    }
    state.run_id = run_id.as_str().to_owned();
    if !user_goal.trim().is_empty() {
        state.user_goal = user_goal.to_owned();
    }
    state.status = crate::CodeRunStatus::Running;
    state.last_model_partial = Some(match state.last_model_partial {
        Some(previous) => format!("restored_checkpoint; previous_partial={previous}"),
        None => "restored_checkpoint".to_owned(),
    });
    Some(state)
}

pub(crate) fn restored_code_task_goal_for_run<'a>(
    session: &'a Session,
    run_id: &RunId,
) -> Option<&'a str> {
    let checkpoint_run_id = session.runtime_state.get("run_id")?.as_str()?;
    if checkpoint_run_id != run_id.as_str() {
        return None;
    }
    if !session
        .active_run_id
        .as_ref()
        .is_some_and(|active_run_id| active_run_id.as_str() == checkpoint_run_id)
    {
        return None;
    }
    session
        .runtime_state
        .get("code_run")?
        .get("user_goal")?
        .as_str()
        .map(str::trim)
        .filter(|goal| !goal.is_empty())
}

pub(crate) fn code_step_restore_context_message(state: &crate::CodeRunState) -> Message {
    Message {
        role: MessageRole::System,
        content: Some(format!(
            "A recoverable code-task checkpoint was restored. Continue from stage={} with file_changes={}, verification_results={}, blockers={}, continuations_left={}. Do not repeat already recorded file mutations unless a new change is required.",
            crate::code_stage_name(state.current_stage),
            state.file_changes.len(),
            state.test_results.len(),
            state.blockers.len(),
            state.remaining_budget.max_continuations_per_run,
        )),
        reasoning_content: None,
        attachments: Vec::new(),
        tool_calls: Vec::new(),
        engine_call_id: None,
    }
}

pub(crate) fn code_task_runtime_context(
    session: &Session,
    current_context_run_id: Option<&RunId>,
) -> Option<String> {
    let checkpoint_run_id = session.runtime_state.get("run_id")?.as_str()?;
    if !current_context_run_id.is_some_and(|run_id| run_id.as_str() == checkpoint_run_id) {
        return None;
    }
    let value = session.runtime_state.get("code_run")?;
    if value.is_null() {
        return None;
    }
    let state = serde_json::from_value::<crate::CodeRunState>(value.clone()).ok()?;
    let mut lines = vec![
        "Current code-task runtime state from the latest checkpoint.".to_owned(),
        format!("Stage: {}", crate::code_stage_name(state.current_stage)),
        format!("Status: {}", crate::code_status_name(state.status)),
        format!(
            "Evidence: file_changes={}, verification_results={}, blockers={}, tool_evidence={}, continuations_left={}",
            state.file_changes.len(),
            state.test_results.len(),
            state.blockers.len(),
            state.tool_evidence.len(),
            state.remaining_budget.max_continuations_per_run,
        ),
    ];
    let files = state
        .file_changes
        .iter()
        .rev()
        .take(5)
        .map(|change| change.path.as_str())
        .collect::<Vec<_>>();
    if !files.is_empty() {
        lines.push(format!("Recent changed files: {}", files.join(", ")));
    }
    if let Some(test) = state.test_results.last() {
        lines.push(format!(
            "Latest verification: {:?} `{}` - {}",
            test.outcome, test.command, test.summary
        ));
    }
    if let Some(blocker) = state.blockers.last() {
        lines.push(format!(
            "Latest blocker: {} - {}",
            blocker.code, blocker.message
        ));
    }
    if let Some(partial) = state
        .last_model_partial
        .as_deref()
        .filter(|partial| !partial.trim().is_empty())
    {
        lines.push(format!(
            "Last partial model output: {}",
            truncate_chars(partial, 240)
        ));
    }
    Some(lines.join("\n"))
}

pub(crate) fn code_step_followup_message(
    state: &crate::CodeRunState,
    reasons: &[String],
) -> String {
    let reason = if reasons.is_empty() {
        "required code-task evidence is missing".to_owned()
    } else {
        reasons.join("; ")
    };
    let file_count = state.file_changes.len();
    let verify_count = state.test_results.len();
    let blocker_count = state.blockers.len();
    let suggestion = if file_count > 0 && verify_count == 0 {
        "Run the narrowest verification command now, such as the affected crate test, typecheck, or build command."
    } else if file_count == 0 {
        "Inspect the target file and apply the smallest file mutation before attempting verification."
    } else {
        "Continue with the next repair or verification step allowed by the current stage."
    };
    let commands = crate::suggested_verification_commands(state);
    let command_hint = if commands.is_empty() {
        String::new()
    } else {
        format!(" Suggested verification: {}.", commands.join(" | "))
    };
    format!(
        "The code-task execution contract is not complete yet: {reason}. Current stage={}, file_changes={file_count}, verification_results={verify_count}, blockers={blocker_count}. {suggestion}{command_hint} Only finish with plain text after verification evidence exists or a real blocker is recorded.",
        crate::code_stage_name(state.current_stage),
    )
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut output = text.chars().take(max_chars).collect::<String>();
    output.push_str("\n... truncated ...");
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::{ChangeId, CommandOutput, FileChange, ToolCallId};

    fn call(name: &str, arguments: serde_json::Value) -> EngineCall {
        EngineCall {
            id: ToolCallId::from("call-1"),
            name: name.to_owned(),
            arguments,
        }
    }

    fn file_change() -> FileChange {
        FileChange {
            id: ChangeId::from("change-1"),
            path: "src/lib.rs".to_owned(),
            before_hash: None,
            after_hash: Some("after".to_owned()),
            diff: None,
            diff_ref: None,
            diff_truncated: false,
        }
    }

    #[test]
    fn advance_code_step_state_moves_edit_success_to_verify() {
        let mut state = crate::CodeRunState::new("run-1", "fix code");
        state.current_stage = crate::CodeRunStage::Edit;
        let edit_rounds = state.remaining_budget.max_edit_rounds;
        let call = call(
            "write_file",
            json!({"path": "src/lib.rs", "content": "updated"}),
        );
        let result = EngineResult::ok("wrote").with_file_change(file_change());

        advance_code_step_state_after_tool(&mut state, &call, None, &result).unwrap();

        assert_eq!(state.current_stage, crate::CodeRunStage::Verify);
        assert_eq!(state.status, crate::CodeRunStatus::Running);
        assert_eq!(
            state.remaining_budget.max_edit_rounds,
            edit_rounds.saturating_sub(1)
        );
        assert!(state.completed_steps.contains(&crate::CodeRunStage::Edit));
    }

    #[test]
    fn advance_code_step_state_blocks_after_verify_retry_budget_exhausted() {
        let mut state = crate::CodeRunState::new("run-1", "fix code");
        state.current_stage = crate::CodeRunStage::Verify;
        state.remaining_budget.max_verify_retries = 1;
        let call = call("run_command", json!({"command": "cargo test"}));
        let result = EngineResult::fail("tests failed");

        advance_code_step_state_after_tool(&mut state, &call, None, &result).unwrap();

        assert_eq!(state.current_stage, crate::CodeRunStage::Verify);
        assert_eq!(state.status, crate::CodeRunStatus::Blocked);
        assert_eq!(state.remaining_budget.max_verify_retries, 0);
    }

    #[test]
    fn advance_code_step_state_moves_verify_command_success_to_summary() {
        let mut state = crate::CodeRunState::new("run-1", "fix code");
        state.current_stage = crate::CodeRunStage::Verify;
        let call = call("run_command", json!({"command": "cargo test"}));
        let result = EngineResult::ok("tests passed").with_command(CommandOutput {
            stdout: "ok".to_owned(),
            stderr: String::new(),
            stdout_ref: None,
            stderr_ref: None,
            exit_code: Some(0),
            timed_out: false,
            truncated: false,
        });

        advance_code_step_state_after_tool(&mut state, &call, None, &result).unwrap();

        assert_eq!(
            state.current_stage,
            crate::CodeRunStage::SummarizeOrContinue
        );
        assert_eq!(state.status, crate::CodeRunStatus::Running);
        assert!(state.completed_steps.contains(&crate::CodeRunStage::Verify));
    }

    #[test]
    fn code_step_timeout_activity_marks_recoverable_and_decrements_budget() {
        let run_id = RunId::from("run-1");
        let mut state = crate::CodeRunState::new("run-1", "fix code");
        state.current_stage = crate::CodeRunStage::Verify;
        let continuations = state.remaining_budget.max_continuations_per_run;

        let payload = code_step_timeout_activity_payload(&run_id, &mut state, "model_timeout");

        assert_eq!(state.status, crate::CodeRunStatus::RecoverableInterrupted);
        assert_eq!(
            state.remaining_budget.max_continuations_per_run,
            continuations.saturating_sub(1)
        );
        assert_eq!(payload.activity_id, "run:run-1:code_step_runner");
        assert_eq!(payload.status, RunActivityStatus::Blocked);
        assert!(payload
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("continuation_ready")));
        assert_eq!(
            payload
                .diagnostics
                .as_ref()
                .and_then(|diag| diag.recoverable),
            Some(true)
        );
    }
}
