import { invoke } from "@tauri-apps/api/core";
import type {
  DesktopAppState,
  DiffPreview,
  FileContent,
  FileEntry,
  LogContent,
  LogEntry,
  ErrorDiagnostic,
  ModelDiagnosticReport,
  PermissionMode,
  SessionSnapshot,
  SessionSummary,
  TaskPlan,
} from "./types";

export const api = {
  getAppState: () => invoke<DesktopAppState>("get_app_state"),
  openProject: (path: string) => invoke<DesktopAppState>("open_project", { path }),
  listSessions: () => invoke<SessionSummary[]>("list_sessions"),
  listProjectSessions: (path: string) => invoke<SessionSummary[]>("list_project_sessions", { path }),
  listFiles: (path?: string) => invoke<FileEntry[]>("list_files", { path }),
  getSessionSnapshot: () => invoke<SessionSnapshot>("get_session_snapshot"),
  getSessionHistory: (sessionId?: string, eventTail = 200) =>
    invoke<SessionSnapshot>("get_session_history", { session_id: sessionId, event_tail: eventTail }),
  listLogs: () => invoke<LogEntry[]>("list_logs"),
  sendMessage: (message: string) => invoke<void>("send_message", { input: { message } }),
  newSession: () => invoke<string>("new_session"),
  resumeSession: (id: string) => invoke<string>("resume_session", { id }),
  readFile: (path: string) => invoke<FileContent>("read_file", { path }),
  previewDiff: (path: string, content: string) => invoke<DiffPreview>("preview_diff", { path, content }),
  saveFile: (path: string, content: string, expectedHash?: string) =>
    invoke<void>("save_file", { path, content, expected_hash: expectedHash }),
  updateSettings: (model: string | undefined, permissionMode: PermissionMode) =>
    invoke<DesktopAppState>("update_settings", { input: { model, permission_mode: permissionMode } }),
  getModelDiagnostics: () => invoke<ModelDiagnosticReport>("get_model_diagnostics"),
  testModelProfile: (profile?: string) => invoke<string>("test_model_profile", { profile }),
  applyModelCalibration: () => invoke<ModelDiagnosticReport>("apply_model_calibration"),
  explainError: (text: string) => invoke<ErrorDiagnostic>("explain_error", { input: { text } }),
  getTaskPlan: () => invoke<TaskPlan | undefined>("get_task_plan"),
  createTaskPlan: (goal: string) => invoke<TaskPlan>("create_task_plan", { input: { goal } }),
  clearTaskPlan: () => invoke<void>("clear_task_plan"),
  revertCheckpoint: (id: string) => invoke<string>("revert_checkpoint", { id }),
  readLogFile: (path: string, tail = 240) => invoke<LogContent>("read_log_file", { path, tail }),
  respondPermission: (requestId: string, allow: boolean, alwaysAllowSession: boolean) =>
    invoke<void>("respond_permission", {
      input: { request_id: requestId, allow, always_allow_session: alwaysAllowSession },
    }),
  stopGeneration: () => invoke<void>("stop_generation"),
};

export type ApiClient = typeof api;
