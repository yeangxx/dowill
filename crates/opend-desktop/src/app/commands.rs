use super::*;

#[tauri::command]
pub(crate) async fn get_app_state(
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    Ok(state.snapshot())
}

#[tauri::command]
pub(crate) async fn open_project(
    path: String,
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    state.open_project(path).map_err(to_error)
}

#[tauri::command]
pub(crate) async fn list_sessions(
    state: State<'_, DesktopState>,
) -> Result<Vec<SessionSummaryDto>, String> {
    state.list_sessions().await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn list_project_sessions(
    path: String,
    state: State<'_, DesktopState>,
) -> Result<Vec<SessionSummaryDto>, String> {
    state.list_project_sessions(path).await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn new_session(state: State<'_, DesktopState>) -> Result<String, String> {
    state.new_session().await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn resume_session(
    id: String,
    state: State<'_, DesktopState>,
) -> Result<String, String> {
    state.resume_session(&id).map_err(to_error)
}

#[tauri::command]
pub(crate) async fn delete_session(
    id: String,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state.delete_session(&id).map_err(to_error)
}

#[tauri::command]
pub(crate) async fn send_message(
    input: SendMessageInput,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state.send_message(input).await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn stop_generation(state: State<'_, DesktopState>) -> Result<(), String> {
    state.stop_generation();
    Ok(())
}

#[tauri::command]
pub(crate) async fn pause_run(state: State<'_, DesktopState>) -> Result<(), String> {
    state.pause_run().await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn resume_run(state: State<'_, DesktopState>) -> Result<(), String> {
    state.resume_run().await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn respond_permission(
    input: PermissionResponseInput,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state
        .inner
        .permissions
        .respond(&input.request_id, input.allow, input.always_allow_session)
        .map_err(to_error)
}

#[tauri::command]
pub(crate) async fn get_session_snapshot(
    state: State<'_, DesktopState>,
) -> Result<SessionSnapshotDto, String> {
    state.session_snapshot().map_err(to_error)
}

#[tauri::command]
pub(crate) async fn get_session_history(
    session_id: Option<String>,
    event_tail: Option<usize>,
    state: State<'_, DesktopState>,
) -> Result<SessionSnapshotDto, String> {
    state
        .session_history(session_id.as_deref(), event_tail.unwrap_or(200))
        .map_err(to_error)
}

#[tauri::command]
pub(crate) async fn list_checkpoints(
    state: State<'_, DesktopState>,
) -> Result<Vec<CheckpointDto>, String> {
    state.list_checkpoints().map_err(to_error)
}

#[tauri::command]
pub(crate) async fn list_files(
    path: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<Vec<FileEntryDto>, String> {
    state.list_files(path.as_deref()).map_err(to_error)
}

#[tauri::command]
pub(crate) async fn search_project_files(
    query: String,
    state: State<'_, DesktopState>,
) -> Result<Vec<FileEntryDto>, String> {
    state.search_files(&query).map_err(to_error)
}

#[tauri::command]
pub(crate) async fn read_file(
    path: String,
    state: State<'_, DesktopState>,
) -> Result<FileContentDto, ErrorEnvelope> {
    state.read_file(&path).map_err(to_error_envelope)
}

#[tauri::command]
pub(crate) async fn preview_mutation(
    request: MutationApplyRequest,
    state: State<'_, DesktopState>,
) -> Result<MutationPreview, String> {
    state.preview_mutation(&request).await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn apply_mutation(
    request: MutationApplyRequest,
    state: State<'_, DesktopState>,
) -> Result<MutationApplyResult, String> {
    state.apply_mutation(&request).await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn preview_diff(
    path: String,
    content: String,
    state: State<'_, DesktopState>,
) -> Result<DiffPreviewDto, String> {
    state.preview_diff(&path, &content).await.map_err(to_error)
}

/// Save a file from the file panel editor through the same mutation
/// pipeline used by agent edits, including path safety, permissions,
/// checkpointing, event emission, and hash validation.
#[tauri::command]
pub(crate) async fn direct_save_file(
    path: String,
    content: String,
    expected_hash: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<FileContentDto, String> {
    state
        .direct_save_file(&path, &content, expected_hash.as_deref())
        .await
        .map_err(to_error)
}

#[tauri::command]
pub(crate) async fn save_file(
    path: String,
    content: String,
    expected_hash: Option<String>,
    state: State<'_, DesktopState>,
) -> Result<(), String> {
    state
        .save_file(&path, &content, expected_hash.as_deref())
        .await
        .map(|_| ())
        .map_err(to_error)
}

#[tauri::command]
pub(crate) async fn revert_checkpoint(
    id: String,
    state: State<'_, DesktopState>,
) -> Result<String, String> {
    state.revert_checkpoint(&id).map_err(to_error)
}

#[tauri::command]
pub(crate) async fn get_settings(
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    Ok(state.snapshot())
}

#[tauri::command]
pub(crate) async fn update_settings(
    input: SettingsInput,
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    state.update_settings(input).map_err(to_error)
}

#[tauri::command]
pub(crate) async fn get_provider_settings(
    scope: ModelSettingsScope,
    state: State<'_, DesktopState>,
) -> Result<ProviderSettingsSnapshot, String> {
    state.provider_settings(scope).map_err(to_error)
}

#[tauri::command]
pub(crate) async fn save_provider_settings(
    input: ProviderSettingsInput,
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    state.save_provider_settings(input).await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn test_provider_settings(
    input: ProviderSettingsInput,
    state: State<'_, DesktopState>,
) -> Result<String, String> {
    state.test_provider_settings(input).await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn set_active_model(
    input: SetActiveModelInput,
    state: State<'_, DesktopState>,
) -> Result<DesktopAppState, String> {
    state.set_active_model(input).await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn get_model_diagnostics(
    state: State<'_, DesktopState>,
) -> Result<ModelDiagnosticReport, String> {
    state.model_diagnostics().await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn apply_model_calibration(
    state: State<'_, DesktopState>,
) -> Result<ModelDiagnosticReport, String> {
    state.apply_model_calibration().await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn explain_error(
    input: ExplainErrorInput,
    state: State<'_, DesktopState>,
) -> Result<ErrorDiagnostic, String> {
    state.explain_error(&input.text).map_err(to_error)
}

#[tauri::command]
pub(crate) async fn get_task_plan(
    state: State<'_, DesktopState>,
) -> Result<Option<TaskPlanDto>, String> {
    state.get_task_plan().map_err(to_error)
}

#[tauri::command]
pub(crate) async fn create_task_plan(
    input: CreateTaskPlanInput,
    state: State<'_, DesktopState>,
) -> Result<TaskPlanDto, String> {
    state.create_task_plan(input.goal).await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn clear_task_plan(state: State<'_, DesktopState>) -> Result<(), String> {
    state.clear_task_plan().map_err(to_error)
}

#[tauri::command]
pub(crate) async fn list_logs(state: State<'_, DesktopState>) -> Result<Vec<LogEntryDto>, String> {
    state.list_logs().map_err(to_error)
}

#[tauri::command]
pub(crate) async fn read_log_file(
    path: String,
    tail: Option<usize>,
    state: State<'_, DesktopState>,
) -> Result<LogContentDto, String> {
    state
        .read_log_file(&path, tail.unwrap_or(200))
        .map_err(to_error)
}

#[tauri::command]
pub(crate) async fn git_status(
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitStatus, String> {
    state.git_status().await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn git_diff(
    input: GitDiffInput,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitDiffResult, String> {
    state
        .git_diff(input.path.as_deref(), input.staged)
        .await
        .map_err(to_error)
}

#[tauri::command]
pub(crate) async fn git_add(
    input: GitAddInput,
    state: State<'_, DesktopState>,
) -> Result<String, String> {
    state.git_add(&input.path).await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn git_commit(
    input: GitCommitInput,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitCommitResult, String> {
    state.git_commit(&input.message).await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn git_restore(
    input: GitRestoreInput,
    state: State<'_, DesktopState>,
) -> Result<String, String> {
    state
        .git_restore(&input.path, input.staged)
        .await
        .map_err(to_error)
}

#[tauri::command]
pub(crate) async fn git_log(state: State<'_, DesktopState>) -> Result<String, String> {
    state.git_log().await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn git_log_entries(
    count: Option<usize>,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitLogResult, String> {
    let n = count.unwrap_or(50);
    state.git_log_entries(n).await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn git_show_diff(
    hash: String,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitDiffResult, String> {
    state.git_show_diff(&hash).await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn git_commit_files(
    hash: String,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitCommitDetail, String> {
    state.git_commit_files(&hash).await.map_err(to_error)
}

#[tauri::command]
pub(crate) async fn git_show_file_diff(
    hash: String,
    path: String,
    state: State<'_, DesktopState>,
) -> Result<opend_tools::GitDiffResult, String> {
    state
        .git_show_file_diff(&hash, &path)
        .await
        .map_err(to_error)
}

#[tauri::command]
pub(crate) async fn generate_commit_message(
    state: State<'_, DesktopState>,
) -> Result<String, String> {
    state.generate_commit_message().await.map_err(to_error)
}
