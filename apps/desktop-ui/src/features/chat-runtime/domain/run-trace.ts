import type { RuntimeEvent, RunActivityKind, RunActivityStatus } from "../../../types";

export type RunTraceStepKind =
  | "thinking"
  | "decision"
  | "worker"
  | "plan"
  | "read"
  | "search"
  | "web"
  | "edit"
  | "write"
  | "command"
  | "verify"
  | "permission"
  | "checkpoint"
  | "final"
  | "error";

export type RunTraceStepStatus =
  | "queued"
  | "running"
  | "done"
  | "failed"
  | "blocked"
  | "cancelled";

export type RunTraceActionKind =
  | "allow_once"
  | "allow_session"
  | "deny"
  | "open_file"
  | "view_diff";

export interface RunTraceAction {
  kind: RunTraceActionKind;
  label: string;
}

export interface RunTraceStep {
  id: string;
  runId: string;
  kind: RunTraceStepKind;
  status: RunTraceStepStatus;
  title: string;
  target: string;
  detail: string;
  timestamp?: string;
  durationMs?: number;
  eventIds: string[];
  toolCallId?: string;
  engine?: string;
  action?: string;
  effects?: string[];
  artifacts?: string[];
  diagnostics?: string[];
  permissionRequestId?: string;
  canAct: boolean;
  actions: RunTraceAction[];
  debugPayload?: unknown;
}

export interface RunTraceSummary {
  title: string;
  detail: string;
  status: RunTraceStepStatus;
  count: number;
}

export interface RunTraceView {
  runId: string;
  summary: RunTraceSummary;
  steps: RunTraceStep[];
  permissions: RunTraceStep[];
  finalStep?: RunTraceStep;
  debugEvents: RuntimeEvent[];
  active: boolean;
  retained: boolean;
}

export function runTraceKindFromActivity(kind?: RunActivityKind): RunTraceStepKind | undefined {
  switch (kind) {
    case "thinking":
      return "thinking";
    case "project_scan":
    case "file_read":
      return "read";
    case "code_search":
      return "search";
    case "web_search":
    case "web_read":
      return "web";
    case "file_edit":
      return "edit";
    case "command":
      return "command";
    case "verification":
      return "verify";
    case "permission":
      return "permission";
    case "checkpoint":
      return "checkpoint";
    case "final_response":
      return "final";
    case "error":
      return "error";
    default:
      return undefined;
  }
}

export function runTraceStatusFromActivity(status?: RunActivityStatus): RunTraceStepStatus {
  switch (status) {
    case "queued":
      return "queued";
    case "running":
      return "running";
    case "succeeded":
      return "done";
    case "failed":
      return "failed";
    case "blocked":
      return "blocked";
    case "cancelled":
      return "cancelled";
    default:
      return "running";
  }
}
