export type PermissionMode = "ask" | "plan" | "auto";
export type AgentRunStatus =
  | "idle"
  | "planning"
  | "running"
  | "blocked"
  | "failed"
  | "cancelled"
  | "complete";
export type ThemeMode = "light" | "dark";
export type LocaleMode = "zh-CN" | "en-US";
export type InspectorTab =
  | "plan"
  | "files"
  | "changes"
  | "terminal"
  | "logs"
  | "settings"
  | "diagnostics";
export type RunTimelineKind =
  | "model"
  | "tool"
  | "permission"
  | "file"
  | "verification"
  | "runtime";
export type VerificationStatus = "passed" | "failed" | "unknown";

export interface DesktopAppState {
  app_name: string;
  app_version: string;
  app_identifier: string;
  project_path: string;
  current_session_id?: string;
  active_run?: boolean;
  model: string;
  permission_mode: PermissionMode;
  logs_dir: string;
  crash_dir: string;
}

export interface SessionSummary {
  id: string;
  updated_at: string;
  project_path: string;
  message_count: number;
  model_name: string;
  total_tokens: number;
  cost_usd: number;
  first_message?: string;
}

export interface FileEntry {
  path: string;
  name: string;
  directory: boolean;
}

export interface FileContent {
  path: string;
  content: string;
  hash: string;
}

export interface SessionMessage {
  role: string;
  content: string;
  timestamp: string;
  tool_calls: number;
  tool_call_id?: string;
}

export interface Checkpoint {
  id: string;
  label: string;
  created_at: string;
  message_count: number;
  total_tokens: number;
  trigger: string;
  description: string;
}

export interface RuntimeEvent {
  id?: string;
  type: string;
  sequence?: number;
  timestamp?: string;
  payload: Record<string, unknown>;
}

export interface ErrorEnvelope {
  code: string;
  message: string;
  details?: unknown;
}

export interface SessionSnapshot {
  session_id?: string;
  messages: SessionMessage[];
  checkpoints: Checkpoint[];
  events: RuntimeEvent[];
  plan?: TaskPlan;
}

export interface LogEntry {
  kind: string;
  name: string;
  path: string;
}

export interface DiffPreview {
  diff: string;
}

export interface LogContent {
  content: string;
  path: string;
}

export interface ModelDiagnosticReport {
  active_profile?: string;
  resolved_model: string;
  api_base?: string;
  temperature: string;
  max_tokens: number;
  credential_source: string;
  profiles: ModelProfileSummary[];
  diagnostics: ModelDiagnostic[];
  calibration?: ModelCalibrationPatch;
}

export interface ModelProfileSummary {
  name: string;
  model: string;
  api_base?: string;
  has_api_key: boolean;
  active: boolean;
}

export interface ModelDiagnostic {
  severity: string;
  code: string;
  summary: string;
  recommended_fix: string;
}

export interface ModelCalibrationPatch {
  active_profile?: string;
  reason: string;
}

export interface ErrorDiagnostic {
  category: string;
  summary: string;
  likely_cause: string;
  recommended_fix: string;
  config_path?: string;
  global_config_path?: string;
}

export interface TaskPlan {
  goal: string;
  updated_at: string;
  steps: TaskPlanStep[];
}

export interface TaskPlanStep {
  id: number;
  title: string;
  status: "pending" | "running" | "done" | "failed";
}

export interface AgentRunView {
  status: AgentRunStatus;
  title: string;
  summary: string;
  last_event?: RuntimeEvent;
  event_count: number;
  updated_at?: string;
  final_text?: string;
  phase?: RunPhaseSummary;
  verification?: VerificationSummary;
}

export interface RunPhaseSummary {
  label: string;
  detail: string;
}

export interface RunTimelineItem {
  id: string;
  kind: RunTimelineKind;
  title: string;
  detail: string;
  timestamp?: string;
  status?: string;
  command?: string;
  cwd?: string;
  exit_code?: number;
  duration_ms?: number;
  payload: Record<string, unknown>;
}

export interface VerificationSummary {
  status: VerificationStatus;
  total: number;
  passed: number;
  failed: number;
  commands: RunTimelineItem[];
  message: string;
}

export interface FileReviewState {
  path: string;
  draft: string;
  hash: string;
  diff: string;
  dirty: boolean;
  saving: boolean;
  error: string;
}

export interface PermissionReview {
  request_id?: string;
  action: string;
  risk: string;
  reason: string;
  affected: string;
  dangerous: boolean;
  payload: Record<string, unknown>;
}
