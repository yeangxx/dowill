import { invoke } from "@tauri-apps/api/core";
import type {
  AuthorizationLevel,
  AttachmentInput,
  DesktopAppState,
  DiffPreview,
  ExecutionProfileKind,
  FileContent,
  FileEntry,
  GitCommitDetail,
  GitCommitResult,
  GitDiffResult,
  GitLogResult,
  GitStatus,
  LogContent,
  LogEntry,
  ErrorDiagnostic,
  ModelDiagnosticReport,
  ProviderSettingsInput,
  ProviderSettingsSnapshot,
  ModelSettingsScope,
  MutationApplyRequest,
  MutationApplyResult,
  MutationPreview,
  PermissionMode,
  SessionSnapshot,
  SessionSummary,
  TaskPlan,
} from "./types";

export const api = {
  getAppState: () => invoke<DesktopAppState>("get_app_state"),
  openProject: (path: string) =>
    invoke<DesktopAppState>("open_project", { path }),
  listSessions: () => invoke<SessionSummary[]>("list_sessions"),
  listProjectSessions: (path: string) =>
    invoke<SessionSummary[]>("list_project_sessions", { path }),
  listFiles: (path?: string) => invoke<FileEntry[]>("list_files", { path }),
  searchProjectFiles: (query: string) =>
    invoke<FileEntry[]>("search_project_files", { query }),
  getSessionSnapshot: () => invoke<SessionSnapshot>("get_session_snapshot"),
  getSessionHistory: (sessionId?: string, eventTail = 200) =>
    invoke<SessionSnapshot>("get_session_history", {
      session_id: sessionId,
      event_tail: eventTail,
    }),
  listLogs: () => invoke<LogEntry[]>("list_logs"),
  sendMessage: (
    message: string,
    attachments: AttachmentInput[] = [],
    executionProfile: ExecutionProfileKind = "normal",
  ) =>
    invoke<void>("send_message", {
      input: { message, attachments, execution_profile: executionProfile },
    }),
  newSession: () => invoke<string>("new_session"),
  resumeSession: (id: string) => invoke<string>("resume_session", { id }),
  deleteSession: (id: string) => invoke<void>("delete_session", { id }),
  readFile: (path: string) => invoke<FileContent>("read_file", { path }),
  previewMutation: (request: MutationApplyRequest) =>
    invoke<MutationPreview>("preview_mutation", { request }),
  applyMutation: (request: MutationApplyRequest) =>
    invoke<MutationApplyResult>("apply_mutation", { request }),
  previewDiff: (path: string, content: string) =>
    invoke<DiffPreview>("preview_diff", { path, content }),
  saveFile: (path: string, content: string, expectedHash?: string) =>
    invoke<void>("save_file", { path, content, expected_hash: expectedHash }),
  directSaveFile: (path: string, content: string, expectedHash?: string) =>
    invoke<FileContent>("direct_save_file", {
      path,
      content,
      expected_hash: expectedHash,
    }),
  updateSettings: (
    permissionMode?: PermissionMode,
    authorizationLevel?: AuthorizationLevel,
  ) =>
    invoke<DesktopAppState>("update_settings", {
      input: {
        permission_mode: permissionMode,
        authorization_level: authorizationLevel,
      },
    }),
  getProviderSettings: (scope: ModelSettingsScope) =>
    invoke<ProviderSettingsSnapshot>("get_provider_settings", { scope }),
  saveProviderSettings: (input: ProviderSettingsInput) =>
    invoke<DesktopAppState>("save_provider_settings", { input }),
  testProviderSettings: (input: ProviderSettingsInput) =>
    invoke<string>("test_provider_settings", { input }),
  setActiveModel: (provider: string, model: string) =>
    invoke<DesktopAppState>("set_active_model", { input: { provider, model } }),
  getModelDiagnostics: () =>
    invoke<ModelDiagnosticReport>("get_model_diagnostics"),
  applyModelCalibration: () =>
    invoke<ModelDiagnosticReport>("apply_model_calibration"),
  explainError: (text: string) =>
    invoke<ErrorDiagnostic>("explain_error", { input: { text } }),
  getTaskPlan: () => invoke<TaskPlan | undefined>("get_task_plan"),
  createTaskPlan: (goal: string) =>
    invoke<TaskPlan>("create_task_plan", { input: { goal } }),
  clearTaskPlan: () => invoke<void>("clear_task_plan"),
  revertCheckpoint: (id: string) => invoke<string>("revert_checkpoint", { id }),
  readLogFile: (path: string, tail = 240) =>
    invoke<LogContent>("read_log_file", { path, tail }),
  respondPermission: (
    requestId: string,
    allow: boolean,
    alwaysAllowSession: boolean,
  ) =>
    invoke<void>("respond_permission", {
      input: {
        request_id: requestId,
        allow,
        always_allow_session: alwaysAllowSession,
      },
    }),
  stopGeneration: () => invoke<void>("stop_generation"),
  pauseRun: () => invoke<void>("pause_run"),
  resumeRun: () => invoke<void>("resume_run"),
  gitStatus: () => invoke<GitStatus>("git_status"),
  gitDiff: (path?: string, staged = false) =>
    invoke<GitDiffResult>("git_diff", { input: { path, staged } }),
  gitAdd: (path: string) => invoke<string>("git_add", { input: { path } }),
  gitCommit: (message: string) =>
    invoke<GitCommitResult>("git_commit", { input: { message } }),
  gitRestore: (path: string, staged = false) =>
    invoke<string>("git_restore", { input: { path, staged } }),
  gitLog: () => invoke<string>("git_log"),
  gitLogEntries: (count?: number) =>
    invoke<GitLogResult>("git_log_entries", { count }),
  gitShowDiff: (hash: string) =>
    invoke<GitDiffResult>("git_show_diff", { hash }),
  gitCommitFiles: (hash: string) =>
    invoke<GitCommitDetail>("git_commit_files", { hash }),
  gitShowFileDiff: (hash: string, path: string) =>
    invoke<GitDiffResult>("git_show_file_diff", { hash, path }),
  generateCommitMessage: () => invoke<string>("generate_commit_message"),
};

export type ApiClient = typeof api;
