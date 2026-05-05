export type PermissionMode = "ask" | "plan" | "auto";
export type AuthorizationLevel = "auto" | "strict" | "full";
export type ModelSettingsScope = "global" | "project";
export type ModelProviderKind =
  | "openai-compatible"
  | "custom-http"
  | "openai-responses"
  | "anthropic";
export type ExecutionProfileKind = "normal" | "fast" | "faster";
export type AgentRunStatus =
  | "idle"
  | "planning"
  | "running"
  | "paused"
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
  | "settings";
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
  authorization_level: AuthorizationLevel;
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

export type MessageAttachmentKind = "text" | "image" | "binary";

export interface MessageAttachment {
  id: string;
  name: string;
  mime_type: string;
  kind: MessageAttachmentKind;
  size: number;
  sha256: string;
  storage_path: string;
}

export interface PendingAttachment {
  path: string;
  name: string;
  size?: number;
  mime_type?: string;
}

export interface AttachmentInput {
  path: string;
}

export interface SessionMessage {
  role: string;
  content: string;
  timestamp: string;
  attachments?: MessageAttachment[];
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

export interface RouteDecision {
  profile: ExecutionProfileKind;
  route_kind: "direct" | "lightweight_plan" | "full_plan";
  execution_mode: "direct" | "sequential" | "parallel";
  planner_required: boolean;
  reason: string;
}

export interface WorkerResult {
  task_id: string;
  summary: string;
  findings: WorkerFinding[];
  evidence: WorkerEvidence[];
  touched_files: string[];
  risks: WorkerRisk[];
  confidence: number;
  unmet_criteria: string[];
}

export interface WorkerFinding {
  title: string;
  detail: string;
  severity?: string;
}

export interface WorkerEvidence {
  source: string;
  path?: string;
  quote?: string;
}

export interface WorkerRisk {
  title: string;
  detail: string;
  severity?: string;
}

export interface ReduceResult {
  run_id: string;
  summary: string;
  candidate_response: string;
  findings: WorkerFinding[];
  evidence: WorkerEvidence[];
  touched_files: string[];
  risks: WorkerRisk[];
  conflicts: Array<{ title: string; details: string[]; task_ids: string[] }>;
  criteria_coverage: Array<{
    criterion: string;
    satisfied: boolean;
    task_ids: string[];
    evidence: WorkerEvidence[];
  }>;
  confidence: number;
  failed_task_ids: string[];
}

export interface SessionEventDiagnostic {
  path: string;
  line: number;
  column: number;
  error: string;
}

export interface SessionEventLogRepair {
  path: string;
  backup_path: string;
  original_line_count: number;
  retained_event_count: number;
  invalid_line_count: number;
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
  event_log_diagnostics?: SessionEventDiagnostic[];
  event_log_repair?: SessionEventLogRepair;
}

export interface LogEntry {
  kind: string;
  name: string;
  path: string;
}

export interface DiffPreview {
  diff: string;
}

export type MutationOperation =
  | { kind: "write"; content: string }
  | {
      kind: "replace";
      old_text: string;
      new_text: string;
      replace_all?: boolean;
    }
  | { kind: "patch"; patch: string };

export interface MutationApplyRequest {
  path: string;
  mutation: MutationOperation;
  expected_hash?: string;
  context_lines?: number;
}

export interface MutationPreview {
  path: string;
  changed: boolean;
  before_hash: string;
  after_hash: string;
  diff: string;
}

export interface MutationApplyResult {
  output: string;
  preview: MutationPreview;
  file_change: {
    id: string;
    path: string;
    before_hash?: string;
    after_hash?: string;
    diff?: string;
  };
}

export interface LogContent {
  content: string;
  path: string;
}

export interface ModelDiagnosticReport {
  active_provider?: string;
  active_model?: string;
  provider?: ModelProviderKind;
  credential_provider?: string;
  resolved_model: string;
  api_base?: string;
  temperature: string;
  max_tokens: number;
  credential_source: string;
  providers: ProviderSummary[];
  diagnostics: ModelDiagnostic[];
  calibration?: ModelCalibrationPatch;
}

export interface ProviderSummary {
  name: string;
  kind: ModelProviderKind;
  credential_provider?: string;
  api_base?: string;
  has_api_key: boolean;
  active: boolean;
  models: ModelVariantSummary[];
}

export interface ModelVariantSummary {
  name: string;
  active: boolean;
}

export interface HttpModelTemplate {
  method: string;
  url: string;
  headers: Record<string, string>;
  body: unknown;
  response: HttpModelResponseMapping;
}

export interface HttpModelResponseMapping {
  text?: string;
  tool_calls?: string;
  finish_reason?: string;
  input_tokens?: string;
  output_tokens?: string;
  total_tokens?: string;
}

export interface ProviderSettingsSnapshot {
  scope: ModelSettingsScope;
  config_path: string;
  global_config_path: string;
  project_config_path?: string;
  active_provider?: string;
  active_model?: string;
  context: ContextSettingsDraft;
  providers: ProviderDraft[];
}

export interface ContextSettingsDraft {
  max_file_size: number;
}

export interface ProviderDraft {
  name: string;
  kind: ModelProviderKind;
  api_base?: string;
  api_key_present: boolean;
  credential_provider?: string;
  http?: HttpModelTemplate;
  models: ModelVariantDraft[];
}

export interface ModelVariantDraft {
  name: string;
  temperature?: number;
  max_tokens?: number;
}

export interface ProviderSettingsInput {
  scope: ModelSettingsScope;
  active_provider?: string;
  active_model?: string;
  context?: ContextSettingsInput;
  providers: ProviderInput[];
}

export interface ContextSettingsInput {
  max_file_size?: number;
}

export interface ProviderInput {
  name: string;
  kind: ModelProviderKind;
  api_base?: string;
  api_key?: string | null;
  credential_provider?: string;
  http?: HttpModelTemplate;
  models: ModelVariantInput[];
}

export interface ModelVariantInput {
  name: string;
  temperature?: number;
  max_tokens?: number;
}

export interface ModelDiagnostic {
  severity: string;
  code: string;
  summary: string;
  recommended_fix: string;
}

export interface ModelCalibrationPatch {
  active_provider?: string;
  active_model?: string;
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

export interface GitStatusEntry {
  status: string;
  path: string;
}

export interface GitStatus {
  branch: string;
  ahead: number;
  behind: number;
  staged: GitStatusEntry[];
  unstaged: GitStatusEntry[];
  untracked: string[];
  is_repo: boolean;
}

export interface GitDiffResult {
  diff: string;
  path: string;
}

export interface GitCommitResult {
  success: boolean;
  output: string;
}

export interface GitLogEntry {
  hash: string;
  hash_full: string;
  author: string;
  date: string;
  message: string;
}

export interface GitLogResult {
  entries: GitLogEntry[];
}

export interface GitCommitFile {
  status: string;
  path: string;
}

/* ===== Terminal Panel types ===== */

/** A single output line in a terminal session */
export interface TermOutputLine {
  id: string;
  type: "command" | "stdout" | "stderr" | "system" | "divider";
  text: string;
  timestamp: number;
  /** Detected format for rendering */
  format?: "json" | "csv" | "table" | "diff" | "plain";
  /** Whether this block is collapsible */
  collapsible?: boolean;
  collapsed?: boolean;
  /** Highlight markers: line ranges with error/warning/info */
  highlights?: Array<{
    start: number;
    end: number;
    kind: "error" | "warning" | "info";
  }>;
}

/** A command that has been executed in a terminal session */
export interface TermCommandEntry {
  id: string;
  command: string;
  cwd: string;
  timestamp: number;
  exitCode: number;
  durationMs: number;
  bookmarked: boolean;
  nlSource?: string;
}

/** A running background process */
export interface TermProcess {
  id: string;
  pid: number;
  command: string;
  cwd: string;
  startTime: number;
  status: "running" | "stopping" | "exited";
  exitCode?: number;
}

/** A terminal tab (independent session) */
export interface TermTab {
  id: string;
  label: string;
  cwd: string;
  lines: TermOutputLine[];
  history: TermCommandEntry[];
  process: TermProcess | null;
  createdAt: number;
}

/** A split pane containing tabs */
export interface TermSplit {
  id: string;
  tabs: TermTab[];
  activeTabId: string;
}

/** Quick command button */
export interface TermQuickCommand {
  id: string;
  label: string;
  command: string;
  icon?: string;
  detected?: boolean;
}

/** Diagnostic from agent analysis */
export interface TermDiagnostic {
  id: string;
  severity: "error" | "warning" | "info";
  source: string;
  message: string;
  detail?: string;
  suggestedCommand?: string;
  timestamp: number;
}

/** Completion item */
export interface TermCompletionItem {
  text: string;
  kind: "command" | "file" | "flag" | "history" | "path";
  detail?: string;
}

/** Workspace bookmark / snapshot */
export interface TermBookmark {
  id: string;
  label: string;
  cwd: string;
  commands: string[];
  environment?: Record<string, string>;
  createdAt: number;
}

/** Resource metrics point */
export interface TermMetrics {
  timestamp: number;
  cpuPercent: number;
  memMB: number;
}

export interface GitCommitDetail {
  files: GitCommitFile[];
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
