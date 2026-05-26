import { invoke } from "@tauri-apps/api/core";
import type {
  ArtifactRead,
  AuthorizationLevel,
  AttachmentInput,
  CapabilityInspection,
  CapabilityLibrary,
  CapabilityMutationResult,
  CapabilityValidation,
  DesktopAppState,
  DiffPreview,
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
  BuiltInToolSettingsInput,
  BuiltInToolSettingsSnapshot,
  DynamicToolSettingsInput,
  DynamicToolSettingsSnapshot,
  DynamicToolSettingsDraft,
  ModelDiagnosticReport,
  ProviderSettingsInput,
  ProviderSettingsTestResult,
  ProviderSettingsSnapshot,
  ModelSettingsScope,
  MutationApplyRequest,
  MutationApplyResult,
  MutationPreview,
  PermissionMode,
  PlanClarificationResponseItem,
  RunMode,
  RunCapabilitySummary,
  RuntimeSurface,
  SearchStatusReport,
  SessionEventLogCompaction,
  SessionSnapshot,
  SessionSummary,
  TaskPlan,
} from "./types";

function invokeTauri<T>(cmd: string, args?: Record<string, unknown>) {
  const w = window as unknown as {
    __TAURI_INTERNALS__?: { invoke?: unknown };
  };
  // In a regular browser (or if the WebView bridge fails to inject),
  // Tauri IPC calls will hang against `http://ipc.localhost/...`.
  // Fail fast with a clear error so the UI can recover.
  if (!w.__TAURI_INTERNALS__?.invoke) {
    return Promise.reject(
      new Error(
        "Tauri IPC bridge is unavailable. Please open the UI inside the Tauri desktop window (tauri dev/build), not a regular browser tab.",
      ),
    );
  }
  return invoke<T>(cmd, args);
}

function normalizedExpectedHash(hash?: string) {
  const trimmed = hash?.trim();
  return trimmed ? trimmed : undefined;
}

export type SubmitTaskRunAction =
  | {
      type: "approve_plan";
      plan_id: string;
      revision: number;
      note?: string;
    }
  | {
      type: "reject_plan";
      plan_id: string;
      revision: number;
      note?: string;
    }
  | {
      type: "request_changes";
      plan_id: string;
      revision: number;
      note?: string;
    }
  | {
      type: "submit_clarification";
      plan_id: string;
      revision: number;
      clarification_id: string;
      response?: string;
      responses?: PlanClarificationResponseItem[];
    }
  | {
      type: "select_option";
      plan_id: string;
      revision: number;
      clarification_id: string;
      item_id?: string;
      option_label: string;
    }
  | {
      type: "retry_failed_step";
      plan_id: string;
      revision: number;
      step_id: string;
      reason?: string;
    }
  | {
      type: "resume_plan";
      plan_id: string;
      revision: number;
    }
  | {
      type: "cancel_run";
      plan_id: string;
      revision: number;
      reason?: string;
    };

export interface TaskRunActionResult {
  session_id: string;
  run_id: string;
  plan?: TaskPlan;
}

export interface CompactSessionEventsOptions {
  dryRun?: boolean;
  apply?: boolean;
}

export const api = {
  getAppState: (sessionId?: string) =>
    invokeTauri<DesktopAppState>("get_app_state", { sessionId }),
  openProject: (path: string) =>
    invokeTauri<DesktopAppState>("open_project", { path }),
  listSessions: () => invokeTauri<SessionSummary[]>("list_sessions"),
  listProjectSessions: (path: string) =>
    invokeTauri<SessionSummary[]>("list_project_sessions", { path }),
  listFiles: (path?: string, sessionId?: string) =>
    invokeTauri<FileEntry[]>("list_files", { path, sessionId }),
  searchProjectFiles: (query: string, sessionId?: string) =>
    invokeTauri<FileEntry[]>("search_project_files", {
      query,
      sessionId,
    }),
  getSessionSnapshot: (sessionId?: string) =>
    invokeTauri<SessionSnapshot>("get_session_snapshot", {
      sessionId,
    }),
  getSessionHistory: (
    sessionId?: string,
    eventTail?: number,
    includeAllEvents = false,
  ) =>
    invokeTauri<SessionSnapshot>("get_session_history", {
      sessionId,
      eventTail,
      includeAllEvents,
    }),
  compactSessionEvents: (
    sessionId?: string,
    options: CompactSessionEventsOptions = {},
  ) =>
    invokeTauri<SessionEventLogCompaction>("compact_session_events", {
      input: {
        session_id: sessionId,
        dry_run: options.dryRun ?? !options.apply,
        apply: options.apply,
      },
    }),
  listLogs: () => invokeTauri<LogEntry[]>("list_logs"),
  sendMessage: (
    message: string,
    attachments: AttachmentInput[] = [],
    sessionId?: string,
  ) =>
    invokeTauri<void>("send_message", {
      input: { message, attachments, session_id: sessionId },
    }),
  listCapabilities: (sessionId?: string) =>
    invokeTauri<CapabilityLibrary>("list_capabilities", {
      input: { session_id: sessionId },
    }),
  inspectCapability: (id: string, sessionId?: string) =>
    invokeTauri<CapabilityInspection>("inspect_capability", {
      input: { id, session_id: sessionId },
    }),
  validateCapabilities: (sessionId?: string) =>
    invokeTauri<CapabilityValidation>("validate_capabilities", {
      input: { session_id: sessionId },
    }),
  promoteCapability: (id: string, confirm: boolean, trusted = false, sessionId?: string) =>
    invokeTauri<CapabilityMutationResult>("promote_capability", {
      input: { id, confirm, trusted, session_id: sessionId },
    }),
  blockCapability: (id: string, sessionId?: string) =>
    invokeTauri<CapabilityMutationResult>("block_capability", {
      input: { id, session_id: sessionId },
    }),
  deleteCapabilityDraft: (id: string, sessionId?: string) =>
    invokeTauri<CapabilityLibrary>("delete_capability_draft", {
      input: { id, session_id: sessionId },
    }),
  getRunCapabilitySummary: (sessionId?: string) =>
    invokeTauri<RunCapabilitySummary>("get_run_capability_summary", {
      input: { session_id: sessionId },
    }),
  getRuntimeSurface: (sessionId?: string) =>
    invokeTauri<RuntimeSurface>("get_runtime_surface", {
      input: { session_id: sessionId },
    }),
  getSearchStatus: (sessionId?: string) =>
    invokeTauri<SearchStatusReport>("get_search_status", { sessionId }),
  newSession: () => invokeTauri<string>("new_session"),
  resumeSession: (id: string) => invokeTauri<string>("resume_session", { id }),
  deleteSession: (id: string) => invokeTauri<void>("delete_session", { id }),
  readFile: (path: string, sessionId?: string) =>
    invokeTauri<FileContent>("read_file", {
      input: { path, session_id: sessionId },
    }),
  readArtifact: (
    uri: string,
    sessionId?: string,
    offset = 0,
    limit = 64 * 1024,
  ) =>
    invokeTauri<ArtifactRead>("read_artifact", {
      input: { uri, session_id: sessionId, offset, limit },
    }),
  previewMutation: (request: MutationApplyRequest, sessionId?: string) =>
    invokeTauri<MutationPreview>("preview_mutation", {
      input: { request, session_id: sessionId },
    }),
  applyMutation: (request: MutationApplyRequest, sessionId?: string) =>
    invokeTauri<MutationApplyResult>("apply_mutation", {
      input: { request, session_id: sessionId },
    }),
  previewDiff: (path: string, content: string, sessionId?: string) =>
    invokeTauri<DiffPreview>("preview_diff", {
      input: { path, content, session_id: sessionId },
    }),
  saveFile: (
    path: string,
    content: string,
    expectedHash?: string,
    sessionId?: string,
  ) =>
    invokeTauri<void>("save_file", {
      input: {
        path,
        content,
        expected_hash: normalizedExpectedHash(expectedHash),
        session_id: sessionId,
      },
    }),
  directSaveFile: (
    path: string,
    content: string,
    expectedHash?: string,
    sessionId?: string,
  ) =>
    invokeTauri<FileContent>("direct_save_file", {
      input: {
        path,
        content,
        expected_hash: normalizedExpectedHash(expectedHash),
        session_id: sessionId,
      },
    }),
  updateSettings: (
    permissionMode?: PermissionMode,
    authorizationLevel?: AuthorizationLevel,
    sessionId?: string,
    runMode?: RunMode,
  ) =>
    invokeTauri<DesktopAppState>("update_settings", {
      input: {
        session_id: sessionId,
        run_mode: runMode,
        permission_mode: permissionMode,
        authorization_level: authorizationLevel,
      },
    }),
  getProviderSettings: (scope: ModelSettingsScope, sessionId?: string) =>
    invokeTauri<ProviderSettingsSnapshot>("get_provider_settings", {
      scope,
      sessionId,
    }),
  getBuiltinToolSettings: (scope: ModelSettingsScope, sessionId?: string) =>
    invokeTauri<BuiltInToolSettingsSnapshot>("get_builtin_tool_settings", {
      scope,
      sessionId,
    }),
  getDynamicToolSettings: (scope: ModelSettingsScope, sessionId?: string) =>
    invokeTauri<DynamicToolSettingsSnapshot>("get_dynamic_tool_settings", {
      scope,
      sessionId,
    }),
  saveProviderSettings: (input: ProviderSettingsInput) =>
    invokeTauri<DesktopAppState>("save_provider_settings", { input }),
  saveBuiltinToolSettings: (input: BuiltInToolSettingsInput) =>
    invokeTauri<DesktopAppState>("save_builtin_tool_settings", { input }),
  validateGeneratedToolsRoot: (
    settings: DynamicToolSettingsDraft,
    sessionId?: string,
  ) =>
    invokeTauri<void>("validate_generated_tools_root", {
      input: { settings, session_id: sessionId },
    }),
  saveDynamicToolSettings: (input: DynamicToolSettingsInput) =>
    invokeTauri<DesktopAppState>("save_dynamic_tool_settings", { input }),
  testProviderSettings: (input: ProviderSettingsInput) =>
    invokeTauri<ProviderSettingsTestResult>("test_provider_settings", { input }),
  setActiveModel: (provider: string, model: string, sessionId?: string) =>
    invokeTauri<DesktopAppState>("set_active_model", {
      input: { provider, model, session_id: sessionId },
    }),
  getModelDiagnostics: () =>
    invokeTauri<ModelDiagnosticReport>("get_model_diagnostics"),
  applyModelCalibration: () =>
    invokeTauri<ModelDiagnosticReport>("apply_model_calibration"),
  explainError: (text: string) =>
    invokeTauri<ErrorDiagnostic>("explain_error", { input: { text } }),
  getTaskPlan: (sessionId?: string) =>
    invokeTauri<TaskPlan | undefined>("get_task_plan", {
      sessionId,
    }),
  // Compatibility IPC path. New plan/run controls should use submitTaskRunAction.
  approveTaskPlan: (sessionId?: string, planId?: string, revision?: number) =>
    invokeTauri<TaskPlan>("approve_task_plan", {
      sessionId,
      planId,
      revision,
    }),
  // Compatibility IPC path. New plan review controls should use submitTaskRunAction.
  rejectTaskPlan: (
    sessionId: string | undefined,
    planId: string,
    revision: number,
    note?: string,
  ) =>
    invokeTauri<TaskPlan>("reject_task_plan", {
      input: { session_id: sessionId, plan_id: planId, revision, note },
    }),
  // Compatibility IPC path. New clarification controls should use submitTaskRunAction.
  submitClarification: (
    sessionId: string | undefined,
    planId: string,
    revision: number,
    clarificationId: string,
    response: string,
    responses: PlanClarificationResponseItem[] = [],
  ) =>
    invokeTauri<void>("submit_clarification", {
      input: {
        session_id: sessionId,
        plan_id: planId,
        revision,
        clarification_id: clarificationId,
        response,
        responses,
      },
    }),
  // Compatibility IPC path. New plan/run controls should use submitTaskRunAction.
  resumeTaskPlan: (sessionId: string | undefined, planId: string, revision: number) =>
    invokeTauri<void>("resume_task_plan", {
      input: { session_id: sessionId, plan_id: planId, revision },
    }),
  submitTaskRunAction: (
    sessionId: string | undefined,
    runId: string,
    action: SubmitTaskRunAction,
  ) =>
    invokeTauri<TaskRunActionResult>("submit_task_run_action", {
      input: { session_id: sessionId, run_id: runId, action },
    }),
  // Compatibility IPC path. New cancellation controls should use submitTaskRunAction.
  cancelTaskRun: (
    sessionId: string | undefined,
    runId: string,
    planId: string,
    revision: number,
    reason?: string,
  ) =>
    invokeTauri<TaskPlan>("cancel_task_run", {
      input: { session_id: sessionId, run_id: runId, plan_id: planId, revision, reason },
    }),
  revertCheckpoint: (id: string, sessionId?: string) =>
    invokeTauri<string>("revert_checkpoint", {
      input: { id, session_id: sessionId },
    }),
  readLogFile: (path: string, tail = 240) =>
    invokeTauri<LogContent>("read_log_file", { path, tail }),
  respondPermission: (
    requestId: string,
    allow: boolean,
    alwaysAllowSession: boolean,
  ) =>
    invokeTauri<void>("respond_permission", {
      input: {
        request_id: requestId,
        allow,
        always_allow_session: alwaysAllowSession,
      },
    }),
  stopGeneration: (sessionId?: string) =>
    invokeTauri<void>("stop_generation", { sessionId: sessionId ?? null }),
  gitStatus: (sessionId?: string) =>
    invokeTauri<GitStatus>("git_status", { sessionId }),
  gitDiff: (path?: string, staged = false, sessionId?: string) =>
    invokeTauri<GitDiffResult>("git_diff", {
      input: { path, staged, session_id: sessionId },
    }),
  gitAdd: (path: string, sessionId?: string) =>
    invokeTauri<string>("git_add", {
      input: { path, session_id: sessionId },
    }),
  gitCommit: (message: string, sessionId?: string) =>
    invokeTauri<GitCommitResult>("git_commit", {
      input: { message, session_id: sessionId },
    }),
  gitRestore: (path: string, staged = false, sessionId?: string) =>
    invokeTauri<string>("git_restore", {
      input: { path, staged, session_id: sessionId },
    }),
  gitLog: (sessionId?: string) =>
    invokeTauri<string>("git_log", { sessionId }),
  gitLogEntries: (count?: number, sessionId?: string) =>
    invokeTauri<GitLogResult>("git_log_entries", {
      count,
      sessionId,
    }),
  gitShowDiff: (hash: string, sessionId?: string) =>
    invokeTauri<GitDiffResult>("git_show_diff", {
      input: { hash, session_id: sessionId },
    }),
  gitCommitFiles: (hash: string, sessionId?: string) =>
    invokeTauri<GitCommitDetail>("git_commit_files", {
      input: { hash, session_id: sessionId },
    }),
  gitShowFileDiff: (hash: string, path: string, sessionId?: string) =>
    invokeTauri<GitDiffResult>("git_show_file_diff", {
      input: { hash, path, session_id: sessionId },
    }),
  generateCommitMessage: (sessionId?: string) =>
    invokeTauri<string>("generate_commit_message", { sessionId }),
};

export type ApiClient = typeof api;
