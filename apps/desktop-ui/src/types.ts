export type PermissionMode = "ask" | "plan" | "auto";
export type RunMode = "plan" | "auto";
export type AuthorizationLevel = "auto" | "strict" | "full";
export type ModelSettingsScope = "global" | "project";
export type ToolPermissionLevel = "read" | "write" | "execute";
export type GeneratedToolsLoadMode = "manual" | "validated_only" | "auto_low_risk";
export type ModelProviderKind =
  | "openai-compatible"
  | "custom-http"
  | "openai-responses"
  | "anthropic";
export type ToolSchemaCompatibility = "strict" | "compatible";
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
  | "engines"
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
export type UserActivityKind =
  | "progress"
  | "inspect"
  | "read"
  | "search"
  | "web"
  | "tool"
  | "command"
  | "file"
  | "verification"
  | "permission"
  | "complete"
  | "failed";
export type UserActivityStatus =
  | "running"
  | "passed"
  | "failed"
  | "blocked"
  | "done"
  | "cancelled";
export type RunActivityKind =
  | "request"
  | "thinking"
  | "project_scan"
  | "file_read"
  | "code_search"
  | "web_search"
  | "web_read"
  | "file_edit"
  | "command"
  | "verification"
  | "permission"
  | "checkpoint"
  | "final_response"
  | "error";
export type RunActivityStatus =
  | "queued"
  | "running"
  | "succeeded"
  | "failed"
  | "blocked"
  | "cancelled";
export type RunActivityVisibility = "user" | "summary" | "debug";
export type VerificationStatus = "passed" | "failed" | "unknown";
export interface DesktopAppState {
  app_name: string;
  app_version: string;
  app_identifier: string;
  project_path: string;
  current_session_id?: string;
  active_run?: boolean;
  active_run_session_id?: string;
  active_run_id?: string;
  active_run_phase?: string;
  model: string;
  run_mode?: RunMode;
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

export interface ArtifactRef {
  uri: string;
  mime_type: string;
  size_bytes: number;
  sha256: string;
  preview?: string;
  origin?: string;
  trust?: string;
  created_at?: string;
  expires_at?: string;
}

export interface ArtifactRead {
  reference: ArtifactRef;
  bytes_base64: string;
  offset: number;
  bytes_read: number;
  eof: boolean;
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
  engine_call_id?: string;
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
  protocol_version?: number;
  id?: string;
  run_id?: string;
  type: string;
  /** Events from the desktop bridge include the owning session. */
  session_id?: string;
  sequence?: number;
  timestamp?: string;
  payload: Record<string, unknown>;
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

export interface SessionEventLogCompaction {
  path: string;
  backup_path?: string;
  original_event_count: number;
  retained_event_count: number;
  pruned_noop_event_count: number;
  invalid_line_count: number;
  original_log_bytes: number;
  retained_log_bytes: number;
  dry_run: boolean;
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
  plans?: TaskPlan[];
  active_run_id?: string;
  runs?: TaskRun[];
  event_log_diagnostics?: SessionEventDiagnostic[];
  event_log_repair?: SessionEventLogRepair;
  metrics?: SessionSnapshotMetrics;
}

export interface SessionSnapshotMetrics {
  total_ms: number;
  stages: SessionSnapshotStageMetric[];
  event_tail?: number;
  event_count: number;
  message_count: number;
  checkpoint_count: number;
  plan_count: number;
  run_count: number;
}

export interface SessionSnapshotStageMetric {
  stage: string;
  elapsed_ms: number;
  total_ms: number;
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
    diff_ref?: ArtifactRef;
    diff_truncated?: boolean;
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
  effective_credential_provider: string;
  resolved_model: string;
  api_base?: string;
  request_protocol: string;
  request_url?: string;
  auth_strategy: string;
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
  effective_credential_provider: string;
  api_base?: string;
  request_protocol: string;
  request_url?: string;
  auth_strategy: string;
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

export interface ProviderCompatibilityConfig {
  endpoint_path?: string;
  instructions?: string;
  auto_instructions?: boolean;
  include_temperature?: boolean;
  include_max_tokens?: boolean;
  include_stream_options?: boolean;
  include_tool_choice?: boolean;
  tool_schema?: ToolSchemaCompatibility;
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

export interface BuiltInToolSettingsSnapshot {
  scope: ModelSettingsScope;
  config_path: string;
  global_config_path: string;
  project_config_path?: string;
  tools: BuiltInToolDraft[];
}

export interface DynamicToolSettingsSnapshot {
  scope: ModelSettingsScope;
  config_path: string;
  global_config_path: string;
  project_config_path?: string;
  settings: DynamicToolSettingsDraft;
}

export type CapabilityStatus =
  | "draft"
  | "verified"
  | "trusted"
  | "blocked"
  | "deprecated";

export interface CapabilityLibrary {
  root?: string;
  enabled: boolean;
  runtime_mode: string;
  capabilities: CapabilitySummary[];
  diagnostics: CapabilityDiagnostic[];
  evaluation: CapabilityEvaluation;
}

export interface CapabilitySummary {
  id: string;
  name: string;
  capability_type: string;
  source?: string;
  status: CapabilityStatus;
  trust_level: string;
  risk_level: string;
  version?: string;
  description?: string;
  tags: string[];
  tools: string[];
  permissions?: string[];
  side_effects?: string[];
  active_candidate: boolean;
  diagnostics: CapabilityDiagnostic[];
}

export interface CapabilityDiagnostic {
  severity: "warning" | "error";
  capability_id?: string;
  source?: string;
  message: string;
}

export interface CapabilityEvaluation {
  total: number;
  active_candidates: number;
  drafts: number;
  verified: number;
  trusted: number;
  blocked: number;
  deprecated: number;
  warning_count: number;
  error_count: number;
}

export interface CapabilityInspection {
  capability: CapabilitySummary;
  manifest: unknown;
}

export interface CapabilityValidation {
  root?: string;
  valid: boolean;
  diagnostics: CapabilityDiagnostic[];
  evaluation: CapabilityEvaluation;
}

export interface CapabilityMutationResult {
  id: string;
  status: CapabilityStatus;
  trust_level: string;
  library: CapabilityLibrary;
}

export interface RunCapabilitySummary {
  capabilities_enabled: boolean;
  runtime_mode: string;
  configured_root?: string;
  loaded_capability_count: number;
  active_candidate_count: number;
  approval_required: boolean;
  sandboxed: boolean;
  synthesizer_guard_enabled: boolean;
  raw_logs_visible: boolean;
  raw_tool_arguments_visible: boolean;
  diagnostics: CapabilityDiagnostic[];
}

export interface SearchProviderHealthStatus {
  checked: boolean;
  healthy: boolean;
  diagnosis: string;
  error_kind?: string;
  latency_ms?: number;
}

export interface SearchProviderStatus {
  provider_id: string;
  enabled: boolean;
  configured?: boolean;
  ready?: boolean;
  diagnosis?: string;
  tier?: string;
  provider_class?: string;
  general_search_capable?: boolean;
  source_registry?: unknown;
  has_api_key?: boolean;
  base_url_configured?: boolean;
  weight?: number;
  timeout_ms?: number;
  health?: SearchProviderHealthStatus | null;
}

export interface SearchLocalStatus {
  workspace?: {
    enabled?: boolean;
    root?: string;
  };
  docs_roots?: string[];
  docs_roots_count?: number;
  source_packs?: Array<{
    id?: string;
    enabled?: boolean;
    title?: string;
    roots?: string[];
    source_type?: string;
    trust?: string;
    version?: string;
    license?: string;
    refresh_policy?: string;
  }>;
  source_packs_count?: number;
  enabled_source_packs_count?: number;
  session_artifacts_enabled?: boolean;
}

export interface SearchStatusDiagnostic {
  severity: "warning" | "error" | string;
  code: string;
  summary: string;
  action?: string;
  provider_id?: string;
  diagnosis?: string;
}

export interface SearchStatusReport {
  tool?: string;
  enabled: boolean;
  providers: SearchProviderStatus[];
  local_search?: SearchLocalStatus;
  diagnostics?: SearchStatusDiagnostic[];
}

export interface RuntimeSurface {
  engines: RuntimeEngine[];
  tools: RuntimeTool[];
  conflicts: RuntimeToolConflict[];
  internal_actions: RuntimeInternalAction[];
  capability_summary: RunCapabilitySummary;
}

export interface RuntimeEngine {
  id: string;
  kind: string;
  display_name: string;
  version: string;
  capabilities: string[];
  permission_profile: string[];
  side_effects: string[];
  health: string;
}

export interface RuntimeTool {
  name: string;
  description: string;
  output_schema: unknown;
  permission_level: ToolPermissionLevel;
  visibility: "user" | "summary" | "debug";
  side_effects: string[];
  capability_tags: string[];
  owner: string;
  owner_kind: string;
  owner_display_name: string;
}

export interface RuntimeToolConflict {
  tool_name: string;
  existing_owner: string;
  skipped_owner: string;
}

export interface RuntimeInternalAction {
  name: string;
  owner?: string;
  owner_kind?: string;
  owner_display_name?: string;
}

export interface DynamicToolSettingsDraft {
  enableDynamicToolCreation: boolean;
  generatedToolsRootPath: string;
  generatedToolsLoadMode: GeneratedToolsLoadMode;
  allowTemporaryTools: boolean;
  allowPersistentTools: boolean;
  temporaryToolTTLHours: number;
  cleanupTemporaryToolsOnExit: boolean;
  requireValidationBeforeLoad: boolean;
}

export interface BuiltInToolDraft {
  name: string;
  description: string;
  permission_level: ToolPermissionLevel;
  enabled: boolean;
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
  compatibility?: ProviderCompatibilityConfig;
  http?: HttpModelTemplate;
  models: ModelVariantDraft[];
}

export interface ModelVariantDraft {
  name: string;
  temperature?: number;
  max_tokens?: number;
  compatibility?: ProviderCompatibilityConfig;
}

export interface ProviderSettingsInput {
  scope: ModelSettingsScope;
  session_id?: string;
  active_provider?: string;
  active_model?: string;
  context?: ContextSettingsInput;
  built_in_tools?: BuiltInToolInput[];
  providers: ProviderInput[];
}

export interface BuiltInToolSettingsInput {
  scope: ModelSettingsScope;
  session_id?: string;
  tools: BuiltInToolInput[];
}

export interface DynamicToolSettingsInput {
  scope: ModelSettingsScope;
  session_id?: string;
  settings: DynamicToolSettingsDraft;
}

export interface BuiltInToolInput {
  name: string;
  enabled: boolean;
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
  compatibility?: ProviderCompatibilityConfig;
  http?: HttpModelTemplate;
  models: ModelVariantInput[];
}

export interface ModelVariantInput {
  name: string;
  temperature?: number;
  max_tokens?: number;
  compatibility?: ProviderCompatibilityConfig;
}

export interface ProviderSettingsTestStep {
  code: string;
  status: string;
  detail: string;
}

export interface ProviderSettingsTestResult {
  provider: string;
  model: string;
  message: string;
  compatibility?: ProviderCompatibilityConfig;
  steps: ProviderSettingsTestStep[];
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
  session_id?: string;
  id?: string;
  run_id?: string;
  mode?: RunMode;
  status?:
    | "draft"
    | "awaiting_approval"
    | "approved"
    | "running"
    | "done"
    | "blocked"
    | "rejected"
    | "cancelled"
    | "superseded"
    | "failed";
  goal: string;
  summary?: string;
  approval_required?: boolean;
  approved_at?: string;
  approved_by_user?: boolean;
  revision?: number;
  clarification?: TaskPlanClarification;
  updated_at: string;
  steps: TaskPlanStep[];
}

export interface PlanActionRef {
  sessionId: string;
  runId: string;
  planId: string;
  revision: number;
  clarificationId?: string;
}

export interface PlanCardView {
  key: string;
  sessionId?: string;
  runId?: string;
  planId?: string;
  revision?: number;
  createdAt?: string;
  runStartedAt?: string;
  turnOrdinal?: number;
  goal: string;
  summary?: string;
  status?: TaskPlan["status"];
  approvalRequired: boolean;
  clarification?: TaskPlanClarification;
  submittedClarification?: PlanSubmittedClarification;
  steps: TaskPlanStep[];
  updatedAt?: string;
  actionable: boolean;
  staleReason?: string;
  actionRef?: PlanActionRef;
}

export interface PlanSubmittedClarification {
  clarificationId?: string;
  response?: string;
  responses?: PlanClarificationResponseItem[];
  clarification?: TaskPlanClarification;
}

export interface WorkerArtifactHandoff {
  artifact_uri: string;
  kind: string;
  from_worker_run_id?: string;
  to_worker_run_id?: string;
  status?: string;
}

export interface WorkerRun {
  worker_run_id: string;
  parent_run_id: string;
  worker_role: string;
  status?: "pending" | "running" | "succeeded" | "failed" | "blocked" | "cancelled";
  allowed_capability_tags?: string[];
  artifact_handoffs?: WorkerArtifactHandoff[];
  summary?: string;
}

export interface WorkerGraph {
  parent_run_id: string;
  status?: "pending" | "running" | "completed" | "blocked" | "failed" | "cancelled";
  workers?: WorkerRun[];
  artifact_handoffs?: WorkerArtifactHandoff[];
}

export interface TaskRun {
  id: string;
  session_id: string;
  mode: RunMode;
  status:
    | "intake"
    | "classifying"
    | "planning"
    | "awaiting_plan_approval"
    | "blocked_on_clarification"
    | "ready_to_execute"
    | "executing"
    | "verifying"
    | "replanning"
    | "completed"
    | "rejected"
    | "cancelled"
    | "failed"
    | "blocked";
  source?: "runtime" | "legacy_projection";
  active_plan_id?: string;
  approvals?: unknown[];
  created_at: string;
  updated_at: string;
  last_event_at?: string;
  deadline_at?: string;
  budget_summary?: RunBudgetSummary;
  worker_graph?: WorkerGraph;
  cancel_requested_at?: string;
  cancel_completed_at?: string;
  cancel_latency_ms?: number;
}

export interface TaskPlanClarification {
  id?: string;
  kind?: "clarification" | "confirmation" | "choice" | "review";
  submit_mode?: "all_required" | "any_one" | "optional";
  question: string;
  options?: TaskPlanClarificationOption[];
  allow_free_text?: boolean;
  items?: TaskPlanClarificationItem[];
}

export interface TaskPlanClarificationItem {
  id?: string;
  question: string;
  options?: TaskPlanClarificationOption[];
  allow_free_text?: boolean;
  required?: boolean;
  default_response?: string;
}

export interface TaskPlanClarificationOption {
  label: string;
  response_text: string;
}

export interface PlanClarificationResponseItem {
  item_id: string;
  response_text: string;
}

export interface TaskPlanStep {
  id: number;
  step_id?: string;
  title: string;
  status:
    | "pending"
    | "running"
    | "done"
    | "blocked"
    | "skipped"
    | "superseded"
    | "cancelled"
    | "failed";
  kind?:
    | "clarify"
    | "inspect"
    | "plan"
    | "modify"
    | "command"
    | "verify"
    | "report"
    | "other";
  risk?: "low" | "medium" | "high" | "unknown";
  target_refs?: string[];
  allowed_tool_groups?: string[];
  forbidden_tool_groups?: string[];
  allowed_capability_tags?: string[];
  forbidden_capability_tags?: string[];
  expected_effects?: string[];
  checkpoint_policy?: "inherit" | "required_before" | "optional" | "not_needed";
  done_when?: string[];
  evidence?: string[];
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
  type: string;
  kind: RunTimelineKind;
  title: string;
  detail: string;
  timestamp?: string;
  status?: string;
  command?: string;
  cwd?: string;
  exit_code?: number;
  duration_ms?: number;
  artifact_refs?: ArtifactRef[];
  payload: Record<string, unknown>;
}

export interface UserActivityItem {
  id: string;
  type: string;
  kind: UserActivityKind;
  title: string;
  detail: string;
  timestamp?: string;
  status?: UserActivityStatus;
  count?: number;
}

export interface UserActivityCurrent {
  title: string;
  detail: string;
  status: UserActivityStatus;
  evidenceType?: string;
  evidenceSequence?: number;
}

export interface UserActivityMetrics {
  inspectedCount: number;
  projectInspectCount: number;
  fileReadCount: number;
  codeSearchCount: number;
  webSearchCount: number;
  webPageCount: number;
  toolCount: number;
  commandCount: number;
  operationCount: number;
  changedFileCount: number;
  verificationCount: number;
  permissionCount: number;
}

export interface UserActivityView {
  current: UserActivityCurrent;
  milestones: UserActivityItem[];
  operations: UserActivityItem[];
  operationSummary: string;
  metrics: UserActivityMetrics;
  status: UserActivityStatus;
  terminal?: UserActivityItem;
  debugCount: number;
}

export interface RunActivityPayload {
  activity_id: string;
  kind: RunActivityKind;
  status: RunActivityStatus;
  title: string;
  detail?: string;
  target?: string;
  visibility: RunActivityVisibility;
  evidence_event_ids?: string[];
  engine_call_id?: string;
  permission_request_id?: string;
  duration_ms?: number;
  diagnostics?: RunDiagnostics;
}

export interface RunDecisionTrace {
  work_kind: string;
  primary_goal: string;
  target_kind: string;
  artifact_kind?: string;
  action_required: boolean;
  depends_on_prior_context: boolean;
  external_research_required: boolean;
  capability_gap: boolean;
  skill_draft_required: boolean;
  tool_draft_required: boolean;
  next_action: string;
  required_capability_tags?: string[];
  forbidden_capability_tags?: string[];
  risk?: string[];
  missing_information?: string[];
  clarification_required?: boolean;
  clarification_kind?: string;
  clarification_reason?: string;
  planning_required?: boolean;
  planning_visibility?: string;
  complexity?: string;
  risk_level?: string;
  discovery_first?: boolean;
  assumptions?: string[];
  discovery_targets?: string[];
  configuration_required_before_execution?: boolean;
  configuration_interaction?: string;
  configuration_item_count?: number;
  configuration_items?: RunDecisionConfigurationItemTrace[];
  requirement_input_packet_schema_version?: number;
  requirement_input_packet_size?: number;
  truncated_fields?: string[];
  data_trust_summary?: string[];
  confidence: number;
  evidence?: string[];
  exposed_tool_count: number;
  hidden_tool_count: number;
  hidden_tool_reasons?: string[];
  model_used: boolean;
  model_fallback_reason?: string;
  execution_graph_triggered: boolean;
  execution_graph_reasons?: string[];
  code_step_triggered: boolean;
  code_step_reasons?: string[];
  completion_gate: string;
  allowed_final_modes?: string[];
  required_evidence_kinds?: string[];
  reasons?: string[];
}

export interface RunDecisionConfigurationItemTrace {
  key: string;
  label: string;
  importance: string;
  resolution: string;
  required_before_execution?: boolean;
  default_value?: string;
  default_strategy?: string;
  requires_fresh_info?: boolean;
  authority_requirement: string;
}

export interface RunDiagnostics {
  stage?: string;
  status?: string;
  plan_id?: string;
  step_id?: string;
  final_outcome?: string;
  recoverable?: boolean;
  completed_steps?: number;
  evidence_count?: number;
  file_change_count?: number;
  test_result_count?: number;
  blocker_count?: number;
  continuations_left?: number;
  failure_kind?: string;
  remaining_budget?: RunBudgetSummary;
  no_event_ms?: number;
  cancel_latency_ms?: number;
  circuit_breaker?: string;
  recovery_action?: string;
  decision_trace?: RunDecisionTrace;
  evidence_refs?: string[];
  reasons?: string[];
}

export interface RunBudgetSummary {
  max_runtime_ms?: number;
  elapsed_ms?: number;
  tool_calls_used?: number;
  tool_calls_remaining?: number;
  model_turns_used?: number;
  model_turns_remaining?: number;
  replans_remaining?: number;
  continuations_remaining?: number;
}

export interface LiveRunActivity {
  id: string;
  runId: string;
  kind: RunActivityKind;
  status: RunActivityStatus;
  title: string;
  detail: string;
  target: string;
  visibility: RunActivityVisibility;
  timestamp?: string;
  toolCallId?: string;
  permissionRequestId?: string;
  durationMs?: number;
}

export type RunOperationItemKind =
  | "read_file"
  | "search_files"
  | "edit_file"
  | "run_command"
  | "verification"
  | "project_scan"
  | "web_search"
  | "web_read"
  | "tool";

export type RunPresentationItemStatus =
  | "running"
  | "done"
  | "failed"
  | "blocked";

export interface RunPresentationEvidence {
  toolCallId?: string;
  eventId?: string;
  fileChanges?: string[];
}

export interface RunOperationItem {
  id: string;
  kind: RunOperationItemKind;
  title: string;
  target: string;
  detail: string;
  status: RunPresentationItemStatus;
  timestamp?: string;
  evidence: RunPresentationEvidence;
}

export interface RunApprovalItem {
  id: string;
  title: string;
  target: string;
  detail: string;
  status: RunPresentationItemStatus;
  risk?: string;
  timestamp?: string;
  evidence: RunPresentationEvidence;
}

export interface RunSummaryBar {
  title: string;
  detail: string;
  status: RunPresentationItemStatus;
  count: number;
}

export interface RunFinalConclusion {
  type: "success" | "failed" | "cancelled" | "blocked";
  text: string;
  sourceEventId?: string;
}

export interface RunPresentationModel {
  summaryBar: RunSummaryBar;
  operationItems: RunOperationItem[];
  approvalItems: RunApprovalItem[];
  finalConclusion?: RunFinalConclusion;
  retained: boolean;
}

export interface LiveRunView {
  runId?: string;
  sessionId?: string;
  active: boolean;
  terminalStatus?: RunActivityStatus;
  assistantDraft: string;
  finalText: string;
  summary: string;
  activities: LiveRunActivity[];
  debugEvents: RuntimeEvent[];
  hasNativeActivity: boolean;
  presentation?: RunPresentationModel;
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
  toolName?: string;
  engine?: string;
  capabilities: string[];
  sideEffects: string[];
  planStep?: PermissionPlanStepReview;
  payload: Record<string, unknown>;
}

export interface PermissionPlanStepReview {
  planId?: string;
  stepId?: string;
  title?: string;
  kind?: string;
  risk?: string;
  targetRefs: string[];
  expectedEffects: string[];
  doneWhen: string[];
  allowedToolGroups: string[];
  allowedCapabilityTags: string[];
}

export interface GlobalPermissionNotice {
  requestId: string;
  sessionId?: string;
  sessionTitle: string;
  projectPath: string;
  review?: PermissionReview;
}
