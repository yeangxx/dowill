import { t } from "./i18n";
import type {
  AgentRunView,
  PermissionReview,
  RunTimelineItem,
  RuntimeEvent,
  TaskPlan,
  VerificationStatus,
  VerificationSummary,
} from "./types";

interface RunViewInput {
  timeline: RuntimeEvent[];
  messages: { role: string; content: string; timestamp?: string }[];
  plan?: TaskPlan;
  pendingPermission?: RuntimeEvent;
}

const terminalEventTypes = new Set([
  "run_started",
  "tool_call_start",
  "tool_call_delta",
  "tool_call_completed",
  "tool_result",
  "permission_request",
  "permission_resolved",
  "file_change",
  "checkpoint_created",
  "usage_updated",
  "error",
  "cancelled",
  "interrupted",
  "done",
]);

const verificationPatterns = [
  /\bcargo\s+(test|check)\b/i,
  /\bnpm\s+run\s+(test|build)\b/i,
  /\bpnpm\s+(test|build)\b/i,
  /\byarn\s+(test|build)\b/i,
  /\btauri(\.cmd)?\s+build\b/i,
];

export function deriveAgentRunView(input: RunViewInput): AgentRunView {
  const timeline = deriveRunTimeline(input.timeline);
  const verification = deriveVerificationSummary(timeline);
  const events = input.timeline.filter((event) => event.type !== "text_delta");
  const lastEvent = events.at(-1);
  const finalText = finalAssistantText(input.messages, events);

  if (input.pendingPermission) {
    return {
      status: "blocked",
      title: t("blocked"),
      summary: permissionSummary(input.pendingPermission),
      last_event: input.pendingPermission,
      event_count: events.length,
      updated_at: input.pendingPermission.timestamp,
      phase: { label: t("permission"), detail: permissionSummary(input.pendingPermission) },
      verification,
    };
  }

  if (!lastEvent && input.messages.length === 0 && !input.plan) {
    return {
      status: "idle",
      title: t("idle"),
      summary: t("noMessages"),
      event_count: 0,
      phase: { label: t("idle"), detail: t("noMessages") },
      verification,
    };
  }

  if (lastEvent?.type === "error" || lastEvent?.type === "interrupted") {
    return runView("failed", t("failed"), lastEvent, events.length, verification, finalText);
  }
  if (lastEvent?.type === "cancelled") {
    return runView("cancelled", t("runtimeCancelled"), lastEvent, events.length, verification, finalText);
  }
  const hasDoneEvent = events.some((event) => event.type === "done");
  if (lastEvent && (lastEvent.type === "done" || (lastEvent.type === "usage_updated" && hasDoneEvent))) {
    return runView("complete", t("complete"), lastEvent, events.length, verification, finalText);
  }
  if (input.plan?.steps.some((step) => step.status === "running")) {
    return {
      status: "planning",
      title: t("planning"),
      summary: input.plan.goal,
      last_event: lastEvent,
      event_count: events.length,
      updated_at: lastEvent?.timestamp,
      final_text: finalText,
      phase: { label: t("planning"), detail: input.plan.goal },
      verification,
    };
  }
  if (lastEvent) {
    return runView("running", t("running"), lastEvent, events.length, verification, finalText);
  }
  return {
    status: "idle",
    title: t("idle"),
    summary: input.plan?.goal ?? t("noMessages"),
    event_count: events.length,
    final_text: finalText,
    phase: { label: t("idle"), detail: input.plan?.goal ?? t("noMessages") },
    verification,
  };
}

export function deriveRunTimeline(events: RuntimeEvent[]): RunTimelineItem[] {
  return events
    .filter((event) => event.type !== "text_delta")
    .filter((event) => terminalEventTypes.has(event.type) || isCommandLike(event.payload))
    .map((event, index) => {
      const command = commandText(event.payload);
      const exitCode = numberValue(event.payload, ["exit_code", "exitCode", "code"]);
      const status = statusText(event, exitCode);
      return {
        id: event.id ?? `${event.sequence ?? index}-${event.type}-${event.timestamp ?? ""}`,
        kind: eventKind(event, command),
        title: itemTitle(event, command),
        detail: itemDetail(event),
        timestamp: event.timestamp,
        status,
        command,
        cwd: stringPath(event.payload, ["cwd", "working_directory", "workingDirectory"]),
        exit_code: exitCode,
        duration_ms: numberValue(event.payload, ["duration_ms", "durationMs", "elapsed_ms"]),
        payload: event.payload,
      };
    });
}

export function deriveVerificationSummary(items: RunTimelineItem[]): VerificationSummary {
  const commands = items.filter((item) => item.command && verificationPatterns.some((pattern) => pattern.test(item.command!)));
  const failed = commands.filter((item) => typeof item.exit_code === "number" && item.exit_code !== 0).length;
  const passed = commands.filter((item) => item.exit_code === 0).length;
  let status: VerificationStatus = "unknown";
  let message = t("noVerification");
  if (commands.length > 0 && failed > 0) {
    status = "failed";
    message = t("failedVerification");
  } else if (commands.length > 0 && passed === commands.length) {
    status = "passed";
    message = t("passedVerification");
  } else if (commands.length > 0) {
    message = t("unknownVerification");
  }
  return { status, total: commands.length, passed, failed, commands, message };
}

export function derivePermissionReview(event: RuntimeEvent | undefined): PermissionReview | undefined {
  if (!event) return undefined;
  const payload = event.payload;
  return {
    request_id: firstString(payload, ["id", "request_id", "requestId"]),
    action: firstText(valueAt(payload, "action"), valueAt(payload, "tool_name"), t("permission")),
    risk: firstText(valueAt(payload, "risk"), t("riskUnknown")),
    reason: firstText(valueAt(payload, "reason"), valueAt(payload, "context.reason"), ""),
    affected: firstText(valueAt(payload, "context.summary"), valueAt(payload, "path"), valueAt(payload, "command"), valueAt(payload, "action"), ""),
    dangerous: Boolean(valueAt(payload, "dangerous")),
    payload,
  };
}

export function safeSummary(value: unknown): string {
  return firstText(value, messageContent(value), valueToJson(value), t("empty"));
}

function runView(
  status: AgentRunView["status"],
  title: string,
  event: RuntimeEvent | undefined,
  eventCount: number,
  verification: VerificationSummary,
  finalText?: string,
): AgentRunView {
  const summary = status === "complete" && finalText ? finalText : eventSummary(event);
  return {
    status,
    title,
    summary,
    last_event: event,
    event_count: eventCount,
    updated_at: event?.timestamp,
    final_text: finalText,
    phase: { label: title, detail: summary },
    verification,
  };
}

function finalAssistantText(messages: { role: string; content: string }[], events: RuntimeEvent[]) {
  const doneEvent = [...events].reverse().find((event) => event.type === "done" || event.type === "assistant_message_completed");
  const fromEvent = eventSummary(doneEvent);
  if (fromEvent && fromEvent !== doneEvent?.type && fromEvent !== t("empty")) return fromEvent;
  return [...messages].reverse().find((message) => message.role === "assistant" && message.content)?.content;
}

function eventSummary(event: RuntimeEvent | undefined) {
  if (!event) return t("empty");
  const payload = event.payload;
  return firstText(
    valueAt(payload, "summary"),
    messageContent(valueAt(payload, "message")),
    valueAt(payload, "error"),
    valueAt(payload, "input"),
    itemDetail(event),
    event.type,
  );
}

function permissionSummary(event: RuntimeEvent) {
  const review = derivePermissionReview(event);
  return firstText(review?.reason, review?.affected, review?.action, t("permission"));
}

function eventKind(event: RuntimeEvent, command?: string): RunTimelineItem["kind"] {
  if (command || event.type.includes("tool")) return verificationPatterns.some((pattern) => pattern.test(command ?? "")) ? "verification" : "tool";
  if (event.type.includes("permission")) return "permission";
  if (event.type.includes("file") || event.type.includes("checkpoint")) return "file";
  if (event.type.includes("usage") || event.type.includes("assistant") || event.type === "done") return "model";
  return "runtime";
}

function itemTitle(event: RuntimeEvent, command?: string) {
  if (command) return command;
  if (event.type === "permission_request") return t("permission");
  if (event.type === "file_change") return t("changes");
  return event.type;
}

function itemDetail(event: RuntimeEvent) {
  const payload = event.payload;
  return firstText(
    valueAt(payload, "context.summary"),
    valueAt(payload, "summary"),
    valueAt(payload, "result.output"),
    valueAt(payload, "output"),
    valueAt(payload, "stdout"),
    valueAt(payload, "stderr"),
    valueAt(payload, "error"),
    messageContent(valueAt(payload, "message")),
    event.type,
  );
}

function commandText(payload: Record<string, unknown>) {
  return firstString(payload, [
    "command",
    "cmd",
    "tool_call.arguments.command",
    "tool_call_info.arguments.command",
    "tool_call_info.name",
    "tool_call.name",
    "result.command",
  ]);
}

function isCommandLike(payload: Record<string, unknown>) {
  return Boolean(commandText(payload) || valueAt(payload, "stdout") || valueAt(payload, "stderr") || valueAt(payload, "result.output"));
}

function statusText(event: RuntimeEvent, exitCode?: number) {
  if (event.type === "error" || event.type === "interrupted") return "failed";
  if (event.type === "cancelled") return "cancelled";
  if (typeof exitCode === "number") return exitCode === 0 ? "passed" : "failed";
  return undefined;
}

function messageContent(value: unknown) {
  if (typeof value === "object" && value !== null && "content" in value) {
    return (value as { content?: unknown }).content;
  }
  return value;
}

function firstString(payload: Record<string, unknown>, paths: string[]) {
  for (const path of paths) {
    const value = valueAt(payload, path);
    if (typeof value === "string" && value.trim()) return value;
  }
  return undefined;
}

function stringPath(payload: Record<string, unknown>, paths: string[]) {
  return firstString(payload, paths);
}

function numberValue(payload: Record<string, unknown>, paths: string[]) {
  for (const path of paths) {
    const value = valueAt(payload, path);
    if (typeof value === "number") return value;
  }
  return undefined;
}

function valueAt(source: unknown, path: string) {
  return path.split(".").reduce<unknown>((value, key) => {
    if (typeof value === "object" && value !== null && key in value) {
      return (value as Record<string, unknown>)[key];
    }
    return undefined;
  }, source);
}

function firstText(...values: unknown[]) {
  for (const value of values) {
    if (typeof value === "string" && value.trim().length > 0) return value;
  }
  for (const value of values) {
    if (typeof value === "number" || typeof value === "boolean") return String(value);
  }
  return t("empty");
}

function valueToJson(value: unknown) {
  if (typeof value !== "object" || value === null) return undefined;
  try {
    return JSON.stringify(value);
  } catch {
    return undefined;
  }
}
