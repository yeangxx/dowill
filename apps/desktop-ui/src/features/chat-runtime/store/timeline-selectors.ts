import type { RuntimeEvent, RunTimelineKind } from "../../../types";
import type { RuntimeProjectionState } from "../domain/run-state";

export interface TimelineRow {
  id: string;
  type: string;
  timestamp?: string;
  title: string;
  detail: string;
  detailSummary: string;
  canExpand: boolean;
  detailMode: "inline" | "summary";
  meta?: string;
  kind: RunTimelineKind;
  groupLabel: string;
  stageLabel: string;
  badge: string;
  status: "running" | "done" | "blocked" | "failed";
  accent: "neutral" | "info" | "success" | "warning" | "danger";
  emphasis: "primary" | "secondary" | "tertiary";
  event: RuntimeEvent;
}

export function selectTimelineRows(state: RuntimeProjectionState): TimelineRow[] {
  const rows: TimelineRow[] = [];

  state.orderedEvents.forEach((event, index) => {
    const previous = rows.at(-1);

    if (mergeStreamingRow(previous, event)) {
      return;
    }

    if (mergeToolChainRow(previous, event)) {
      return;
    }

    if (mergePermissionChainRow(previous, event)) {
      return;
    }

    if (mergeSystemEventRow(previous, event)) {
      return;
    }

    if (mergeRunSpineRow(previous, event)) {
      return;
    }

    rows.push(createTimelineRow(event, index));
  });

  return rows;
}

function createTimelineRow(event: RuntimeEvent, index: number): TimelineRow {
  const detail = detailForEvent(event);
  const emphasis = emphasisForEvent(event);
  const canExpand = shouldAllowDetailExpand(detail, emphasis);
  return {
    id: event.id ?? `${event.run_id ?? "run"}:${event.sequence ?? index}:${event.type}`,
    type: event.type,
    timestamp: event.timestamp,
    title: titleForEvent(event),
    detail,
    detailSummary: summarizeTimelineDetail(detail, emphasis),
    canExpand,
    detailMode: canExpand ? "summary" : "inline",
    meta: metaForEvent(event),
    kind: kindForEvent(event),
    groupLabel: groupLabelForEvent(event),
    stageLabel: stageLabelForEvent(event),
    badge: badgeForEvent(event),
    status: statusForEvent(event),
    accent: accentForEvent(event),
    emphasis,
    event,
  };
}

function kindForEvent(event: RuntimeEvent): RunTimelineKind {
  switch (event.type) {
    case "tool_call_start":
    case "tool_call_completed":
    case "tool_result":
      return "tool";
    case "permission_request":
    case "permission_resolved":
      return "permission";
    case "file_change":
      return "file";
    case "run_started":
    case "agent_status":
    case "done":
    case "cancelled":
    case "interrupted":
    case "error":
      return "runtime";
    default:
      return "model";
  }
}

function titleForEvent(event: RuntimeEvent): string {
  switch (event.type) {
    case "run_started":
      return "Run started";
    case "agent_status":
      return String(event.payload.summary ?? "Agent status");
    case "text_delta":
      return "Streaming response";
    case "assistant_message_completed":
      return "Assistant message completed";
    case "tool_call_start":
      return toolLabel(event, "Tool started");
    case "tool_call_completed":
      return toolLabel(event, "Tool prepared");
    case "tool_result":
      return toolResultTitle(event);
    case "permission_request":
      return permissionRequestTitle(event);
    case "permission_resolved":
      return permissionResolvedTitle(event);
    case "file_change":
      return `File changed · ${String((event.payload.change as { path?: string } | undefined)?.path ?? "unknown")}`;
    case "checkpoint_created":
      return "Checkpoint created";
    case "context_compacted":
      return "Context compacted";
    case "usage_updated":
      return "Usage updated";
    case "done":
      return "Run completed";
    case "cancelled":
      return "Run cancelled";
    case "interrupted":
      return "Run interrupted";
    case "error":
      return "Run failed";
    default:
      return event.type;
  }
}

function detailForEvent(event: RuntimeEvent): string {
  switch (event.type) {
    case "run_started":
      return "Runtime accepted the request and queued the new run.";
    case "agent_status":
      return String(event.payload.stage ?? event.payload.details ?? "");
    case "text_delta":
      return String(event.payload.text ?? "").slice(0, 120);
    case "assistant_message_completed":
      return "Assistant finished composing the current response.";
    case "tool_call_start":
      return summarizeToolArguments(event);
    case "tool_call_completed":
      return "Tool input finished streaming and is ready to execute.";
    case "tool_result":
      return String(
        (event.payload.result as { error?: string; output?: string } | undefined)?.error ??
          (event.payload.result as { output?: string } | undefined)?.output ??
          "",
      ).slice(0, 160);
    case "permission_request":
      return String(event.payload.reason ?? event.payload.summary ?? "");
    case "permission_resolved":
      return String(event.payload.decision ?? "");
    case "file_change":
      return summarizeFileChange(event);
    case "checkpoint_created":
      return "A recoverable checkpoint was written for this run.";
    case "context_compacted":
      return String(event.payload.summary ?? "");
    case "usage_updated":
      return summarizeUsage(event);
    case "done":
      return summarizeTerminalMessage(
        event,
        "Run finished successfully.",
      );
    case "cancelled":
      return summarizeTerminalMessage(
        event,
        "Run was cancelled before completion.",
      );
    case "interrupted":
      return summarizeTerminalMessage(
        event,
        "Run was interrupted and stopped early.",
      );
    case "error":
      return summarizeTerminalMessage(event, String(event.payload.error ?? "Runtime failed."));
    default:
      return "";
  }
}

function badgeForEvent(event: RuntimeEvent): string {
  switch (event.type) {
    case "run_started":
      return "Queued";
    case "agent_status":
      return "In progress";
    case "text_delta":
      return "Streaming";
    case "assistant_message_completed":
      return "Reply";
    case "tool_call_start":
      return "Tool start";
    case "tool_call_completed":
      return "Tool ready";
    case "tool_result":
      return "Tool result";
    case "permission_request":
      return "Needs approval";
    case "permission_resolved":
      return "Resolved";
    case "file_change":
      return "File diff";
    case "checkpoint_created":
      return "Checkpoint";
    case "context_compacted":
      return "Context";
    case "usage_updated":
      return "Usage";
    case "done":
      return "Completed";
    case "cancelled":
      return "Cancelled";
    case "interrupted":
      return "Interrupted";
    case "error":
      return "Needs attention";
    default:
      return event.type;
  }
}

function groupLabelForEvent(event: RuntimeEvent): string {
  switch (event.type) {
    case "run_started":
    case "agent_status":
    case "done":
    case "cancelled":
    case "interrupted":
    case "error":
      return "Run";
    case "text_delta":
    case "assistant_message_completed":
    case "usage_updated":
    case "context_compacted":
      return "Assistant";
    case "tool_call_start":
    case "tool_call_completed":
    case "tool_result":
      return "Tools";
    case "permission_request":
    case "permission_resolved":
      return "Permissions";
    case "file_change":
    case "checkpoint_created":
      return "Workspace";
    default:
      return "Events";
  }
}

function stageLabelForEvent(event: RuntimeEvent): string {
  switch (event.type) {
    case "run_started":
      return "Queued";
    case "agent_status": {
      const stage = firstNonEmptyString(event.payload.stage, event.payload.summary);
      return stage ? humanizeStageLabel(stage) : "Thinking";
    }
    case "text_delta":
    case "assistant_message_completed":
      return "Responding";
    case "tool_call_start":
    case "tool_call_completed":
    case "tool_result":
      return "Using tools";
    case "permission_request":
    case "permission_resolved":
      return "Awaiting approval";
    case "file_change":
    case "checkpoint_created":
      return "Updating workspace";
    case "usage_updated":
    case "context_compacted":
      return "System";
    case "done":
      return "Completed";
    case "cancelled":
      return "Cancelled";
    case "interrupted":
      return "Interrupted";
    case "error":
      return "Failed";
    default:
      return "Working";
  }
}

function metaForEvent(event: RuntimeEvent): string | undefined {
  switch (event.type) {
    case "tool_call_start":
    case "tool_call_completed":
    case "tool_result": {
      const toolName = String(
        (event.payload.tool_call as { name?: string } | undefined)?.name ??
          (event.payload.tool_call_info as { name?: string } | undefined)?.name ??
          (event.payload.result as { tool_name?: string } | undefined)?.tool_name ??
          "",
      );
      return toolName || undefined;
    }
    case "permission_request":
      return permissionSubject(event);
    case "permission_resolved":
      return firstNonEmptyString(permissionSubject(event), event.payload.decision, event.payload.summary);
    case "file_change":
      return firstNonEmptyString(
        (event.payload.change as { path?: string } | undefined)?.path,
        (event.payload.change as { summary?: string } | undefined)?.summary,
      );
    case "usage_updated":
      return "Token accounting";
    case "done":
      return "Success";
    case "cancelled":
      return "Stopped by user";
    case "interrupted":
      return "Stopped early";
    case "error":
      return "Needs attention";
    default:
      return undefined;
  }
}

function statusForEvent(
  event: RuntimeEvent,
): "running" | "done" | "blocked" | "failed" {
  switch (event.type) {
    case "permission_request":
      return "blocked";
    case "cancelled":
    case "interrupted":
    case "error":
      return "failed";
    case "done":
    case "permission_resolved":
    case "tool_result":
    case "assistant_message_completed":
    case "checkpoint_created":
    case "usage_updated":
      return "done";
    default:
      return "running";
  }
}

function accentForEvent(
  event: RuntimeEvent,
): "neutral" | "info" | "success" | "warning" | "danger" {
  switch (event.type) {
    case "permission_request":
      return "warning";
    case "permission_resolved":
    case "done":
    case "assistant_message_completed":
    case "file_change":
      return "success";
    case "error":
    case "cancelled":
    case "interrupted":
      return "danger";
    case "tool_call_start":
    case "tool_call_completed":
    case "tool_result":
    case "text_delta":
    case "agent_status":
      return "info";
    default:
      return "neutral";
  }
}

function emphasisForEvent(
  event: RuntimeEvent,
): "primary" | "secondary" | "tertiary" {
  switch (event.type) {
    case "run_started":
    case "agent_status":
    case "done":
    case "cancelled":
    case "interrupted":
    case "error":
      return "primary";
    case "tool_call_start":
    case "tool_call_completed":
    case "tool_result":
    case "permission_request":
    case "permission_resolved":
      return "secondary";
    default:
      return "tertiary";
  }
}

function summarizeToolArguments(event: RuntimeEvent): string {
  const args = (event.payload.tool_call as { arguments?: unknown } | undefined)?.arguments;
  if (typeof args === "string") {
    return args.slice(0, 160);
  }
  if (args && typeof args === "object") {
    return JSON.stringify(args).slice(0, 160);
  }

  return "Preparing tool execution.";
}

function summarizeFileChange(event: RuntimeEvent): string {
  const change = event.payload.change as
    | { kind?: string; path?: string; summary?: string }
    | undefined;
  const kind = change?.kind ? `${change.kind} · ` : "";
  return `${kind}${change?.summary ?? change?.path ?? "Workspace file updated."}`;
}

function summarizeUsage(event: RuntimeEvent): string {
  const usage = event.payload.usage as
    | { input_tokens?: number; output_tokens?: number; total_tokens?: number }
    | undefined;
  if (!usage) {
    return "Usage counters updated.";
  }

  const parts = [
    usage.input_tokens != null ? `in ${usage.input_tokens}` : null,
    usage.output_tokens != null ? `out ${usage.output_tokens}` : null,
    usage.total_tokens != null ? `total ${usage.total_tokens}` : null,
  ].filter(Boolean);

  return parts.length > 0 ? parts.join(" · ") : "Usage counters updated.";
}

function mergeStreamingRow(
  previous: TimelineRow | undefined,
  event: RuntimeEvent,
): boolean {
  if (event.type !== "text_delta" || !previous) {
    return false;
  }

  if (previous.type !== "text_delta" || previous.event.run_id !== event.run_id) {
    return false;
  }

  previous.detail = mergeStreamingDetail(previous.detail, detailForEvent(event));
  previous.detailSummary = summarizeTimelineDetail(previous.detail, previous.emphasis);
  previous.canExpand = shouldAllowDetailExpand(previous.detail, previous.emphasis);
  previous.timestamp = event.timestamp ?? previous.timestamp;
  previous.event = event;
  return true;
}

function mergeToolChainRow(
  previous: TimelineRow | undefined,
  event: RuntimeEvent,
): boolean {
  if (!previous || previous.kind !== "tool") {
    return false;
  }

  const previousToolId = toolEventId(previous.event);
  const nextToolId = toolEventId(event);
  if (!previousToolId || !nextToolId || previousToolId !== nextToolId) {
    return false;
  }

  if (event.type === "tool_call_completed") {
    previous.type = event.type;
    previous.title = toolLabel(event, "Tool prepared");
    previous.badge = "Tool ready";
    previous.meta = metaForEvent(event) ?? previous.meta;
    previous.detail = appendTimelineDetail(previous.detail, detailForEvent(event));
    previous.detailSummary = summarizeTimelineDetail(previous.detail, previous.emphasis);
    previous.canExpand = shouldAllowDetailExpand(previous.detail, previous.emphasis);
    previous.detailMode = previous.canExpand ? "summary" : "inline";
    previous.timestamp = event.timestamp ?? previous.timestamp;
    previous.stageLabel = stageLabelForEvent(event);
    previous.status = "running";
    previous.accent = accentForEvent(event);
    previous.event = event;
    return true;
  }

  if (event.type === "tool_result") {
    previous.type = event.type;
    previous.title = toolResultTitle(event);
    previous.badge = "Tool result";
    previous.meta = metaForEvent(event) ?? previous.meta;
    previous.detail = appendTimelineDetail(previous.detail, detailForEvent(event));
    previous.detailSummary = summarizeTimelineDetail(previous.detail, previous.emphasis);
    previous.canExpand = shouldAllowDetailExpand(previous.detail, previous.emphasis);
    previous.detailMode = previous.canExpand ? "summary" : "inline";
    previous.timestamp = event.timestamp ?? previous.timestamp;
    previous.stageLabel = stageLabelForEvent(event);
    previous.status = statusForEvent(event);
    previous.accent = accentForEvent(event);
    previous.event = event;
    return true;
  }

  return false;
}

function mergePermissionChainRow(
  previous: TimelineRow | undefined,
  event: RuntimeEvent,
): boolean {
  if (!previous || previous.kind !== "permission") {
    return false;
  }

  if (event.type !== "permission_resolved") {
    return false;
  }

  const previousPermissionId = permissionEventId(previous.event);
  const nextPermissionId = permissionEventId(event);
  if (!previousPermissionId || !nextPermissionId || previousPermissionId !== nextPermissionId) {
    return false;
  }

  previous.type = event.type;
  previous.title = permissionResolvedTitle(event);
  previous.badge = "Resolved";
  previous.meta = metaForEvent(event) ?? previous.meta;
  previous.detail = appendTimelineDetail(previous.detail, detailForEvent(event));
  previous.detailSummary = summarizeTimelineDetail(previous.detail, previous.emphasis);
  previous.canExpand = shouldAllowDetailExpand(previous.detail, previous.emphasis);
  previous.timestamp = event.timestamp ?? previous.timestamp;
  previous.stageLabel = stageLabelForEvent(event);
  previous.status = statusForEvent(event);
  previous.accent = accentForEvent(event);
  previous.event = event;
  return true;
}

function mergeSystemEventRow(
  previous: TimelineRow | undefined,
  event: RuntimeEvent,
): boolean {
  if (!previous || !isCompactSystemEvent(event) || !isCompactSystemEvent(previous.event)) {
    return false;
  }

  if (previous.groupLabel !== groupLabelForEvent(event) || previous.stageLabel !== stageLabelForEvent(event)) {
    return false;
  }

  previous.type = event.type;
  previous.title = "System activity";
  previous.badge = "System";
  previous.meta = compactSystemMeta(previous.meta, metaForEvent(event));
  previous.detail = appendTimelineDetail(previous.detail, detailForEvent(event));
  previous.timestamp = event.timestamp ?? previous.timestamp;
  previous.status = statusForEvent(event);
  previous.accent = accentForEvent(event);
  previous.event = event;
  return true;
}

function mergeRunSpineRow(
  previous: TimelineRow | undefined,
  event: RuntimeEvent,
): boolean {
  if (!previous || previous.kind !== "runtime") {
    return false;
  }

  if (!isRunSpineEvent(previous.event) || !isRunSpineEvent(event)) {
    return false;
  }

  if (previous.event.run_id && event.run_id && previous.event.run_id !== event.run_id) {
    return false;
  }

  if (event.type === "agent_status") {
    previous.type = event.type;
    previous.title = String(event.payload.summary ?? previous.title ?? "Agent status");
    previous.badge = "In progress";
    previous.meta = metaForEvent(event) ?? previous.meta;
    previous.detail = appendTimelineDetail(previous.detail, detailForEvent(event));
    previous.detailSummary = summarizeTimelineDetail(previous.detail, previous.emphasis);
    previous.canExpand = shouldAllowDetailExpand(previous.detail, previous.emphasis);
    previous.detailMode = previous.canExpand ? "summary" : "inline";
    previous.timestamp = event.timestamp ?? previous.timestamp;
    previous.stageLabel = stageLabelForEvent(event);
    previous.status = "running";
    previous.accent = accentForEvent(event);
    previous.emphasis = emphasisForEvent(event);
    previous.event = event;
    return true;
  }

  if (isTerminalRunEvent(event)) {
    previous.type = event.type;
    previous.title = titleForEvent(event);
    previous.badge = badgeForEvent(event);
    previous.meta = metaForEvent(event) ?? previous.meta;
    previous.detail = appendTimelineDetail(previous.detail, detailForEvent(event));
    previous.detailSummary = summarizeTimelineDetail(previous.detail, previous.emphasis);
    previous.canExpand = shouldAllowDetailExpand(previous.detail, previous.emphasis);
    previous.detailMode = previous.canExpand ? "summary" : "inline";
    previous.timestamp = event.timestamp ?? previous.timestamp;
    previous.stageLabel = stageLabelForEvent(event);
    previous.status = statusForEvent(event);
    previous.accent = accentForEvent(event);
    previous.emphasis = emphasisForEvent(event);
    previous.event = event;
    return true;
  }

  return false;
}

function toolLabel(event: RuntimeEvent, prefix: string): string {
  const toolName = firstNonEmptyString(
    (event.payload.tool_call as { name?: string } | undefined)?.name,
    (event.payload.tool_call_info as { name?: string } | undefined)?.name,
  );
  return `${prefix} · ${toolName ?? "unknown"}`;
}

function toolResultTitle(event: RuntimeEvent): string {
  const toolName = firstNonEmptyString(
    (event.payload.tool_call as { name?: string } | undefined)?.name,
    (event.payload.tool_call_info as { name?: string } | undefined)?.name,
    (event.payload.result as { tool_name?: string } | undefined)?.tool_name,
  );
  return toolName ? `Tool result · ${toolName}` : "Tool result";
}

function permissionRequestTitle(event: RuntimeEvent): string {
  const action = firstNonEmptyString(
    event.payload.action,
    (event.payload.context as { action?: string } | undefined)?.action,
    event.payload.reason,
  );
  return action ? `Permission request · ${action}` : "Permission request";
}

function permissionResolvedTitle(event: RuntimeEvent): string {
  const decision = firstNonEmptyString(event.payload.decision, event.payload.summary);
  return decision ? `Permission resolved · ${decision}` : "Permission resolved";
}

function permissionSubject(event: RuntimeEvent): string | undefined {
  return firstNonEmptyString(
    (event.payload.context as { summary?: string } | undefined)?.summary,
    event.payload.summary,
    event.payload.reason,
  );
}

function toolEventId(event: RuntimeEvent): string | undefined {
  return firstNonEmptyString(
    (event.payload.tool_call as { id?: string; call_id?: string } | undefined)?.id,
    (event.payload.tool_call as { id?: string; call_id?: string } | undefined)?.call_id,
    (event.payload.tool_call_info as { id?: string; call_id?: string } | undefined)?.id,
    (event.payload.tool_call_info as { id?: string; call_id?: string } | undefined)?.call_id,
    event.payload.tool_call_id,
  );
}

function permissionEventId(event: RuntimeEvent): string | undefined {
  return firstNonEmptyString(event.payload.id, event.payload.permission_request_id);
}

function appendTimelineDetail(previous: string, next: string): string {
  const left = previous.trim();
  const right = next.trim();
  if (!left) return right;
  if (!right || left.includes(right)) return left;
  return `${left}\n${right}`.slice(0, 320);
}

function isCompactSystemEvent(event: RuntimeEvent): boolean {
  return (
    event.type === "usage_updated" ||
    event.type === "context_compacted" ||
    event.type === "checkpoint_created"
  );
}

function isRunSpineEvent(event: RuntimeEvent): boolean {
  return (
    event.type === "run_started" ||
    event.type === "agent_status" ||
    isTerminalRunEvent(event)
  );
}

function isTerminalRunEvent(event: RuntimeEvent): boolean {
  return (
    event.type === "done" ||
    event.type === "cancelled" ||
    event.type === "interrupted" ||
    event.type === "error"
  );
}

function compactSystemMeta(
  previous?: string,
  next?: string,
): string | undefined {
  if (!previous) return next;
  if (!next || previous.includes(next)) return previous;
  return `${previous} · ${next}`.slice(0, 120);
}

function humanizeStageLabel(value: string): string {
  return value
    .replace(/[_-]+/g, " ")
    .trim()
    .replace(/\b\w/g, (letter) => letter.toUpperCase());
}

function summarizeTerminalMessage(event: RuntimeEvent, fallback: string): string {
  return firstNonEmptyString(
    (event.payload.message as { content?: string } | undefined)?.content,
    event.payload.summary,
    event.payload.error,
    fallback,
  ) ?? fallback;
}

function summarizeTimelineDetail(
  detail: string,
  emphasis: "primary" | "secondary" | "tertiary",
): string {
  const normalized = detail.replace(/\s+/g, " ").trim();
  const limit = emphasis === "primary" ? 220 : emphasis === "secondary" ? 140 : 96;
  if (normalized.length <= limit) {
    return normalized;
  }

  return `${normalized.slice(0, Math.max(0, limit - 1)).trimEnd()}…`;
}

function shouldAllowDetailExpand(
  detail: string,
  emphasis: "primary" | "secondary" | "tertiary",
): boolean {
  const normalized = detail.replace(/\s+/g, " ").trim();
  const limit = emphasis === "primary" ? 220 : emphasis === "secondary" ? 140 : 96;
  return normalized.length > limit;
}

function mergeStreamingDetail(previous: string, next: string): string {
  const merged = `${previous}${next}`.trim();
  return merged.slice(0, 240);
}

function firstNonEmptyString(...values: unknown[]): string | undefined {
  for (const value of values) {
    if (typeof value === "string") {
      const trimmed = value.trim();
      if (trimmed.length > 0) {
        return trimmed;
      }
    }
  }

  return undefined;
}
