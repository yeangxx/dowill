import { t } from "./i18n";
import type {
  AgentRunView,
  PermissionReview,
  RunPhaseSummary,
  RunTimelineItem,
  RuntimeEvent,
  SessionMessage,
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
  "route_selected",
  "plan_created",
  "task_queued",
  "task_started",
  "task_finished",
  "task_failed",
  "reduce_started",
  "reduce_finished",
  "verification_started",
  "verification_finished",
  "budget_limit_exceeded",
  "run_metrics_updated",
  "run_trace_recorded",
  "run_pause_requested",
  "run_paused",
  "run_resume_requested",
  "run_resumed",
  "approval_node_created",
  "approval_node_resolved",
  "tool_call_start",
  "tool_call_delta",
  "tool_call_completed",
  "tool_result",
  "permission_request",
  "permission_resolved",
  "file_change",
  "checkpoint_created",
  "context_compacted",
  "usage_updated",
  "budget_updated",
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

export function deriveAgentPhase(
  events: RuntimeEvent[],
  pendingPermission?: RuntimeEvent,
): RunPhaseSummary {
  if (pendingPermission) {
    return {
      label: t("agentWaitingPermission"),
      detail: permissionSummary(pendingPermission),
    };
  }

  const meaningful = events.filter(
    (e) => e.type !== "text_delta" && e.type !== "usage_updated" && e.type !== "tool_call_delta"
  );
  const last = meaningful.at(-1);
  if (!last) return { label: t("agentWorking"), detail: "" };

  const summary = phaseSummary(last);
  const empty = t("empty");
  if (summary === empty) return { label: t("agentWorking"), detail: "" };
  return { label: summary, detail: summary };
}

function phaseSummary(event: RuntimeEvent): string {
  const payload = event.payload;
  if (event.type === "route_selected") {
    const profile = firstString(payload, ["decision.profile"]);
    const mode = firstString(payload, ["decision.execution_mode"]);
    return [profile, mode].filter(Boolean).join(" / ") || t("agentWorking");
  }
  if (event.type === "plan_created") {
    return firstText(valueAt(payload, "plan.goal"), t("agentWorking"));
  }
  if (event.type === "task_started" || event.type === "task_finished" || event.type === "task_failed") {
    return firstText(valueAt(payload, "goal"), valueAt(payload, "result.summary"), valueAt(payload, "error.message"), t("agentWorking"));
  }
  if (event.type === "reduce_started") {
    return t("agentWorking");
  }
  if (event.type === "reduce_finished") {
    return firstText(valueAt(payload, "result.summary"), t("agentWorking"));
  }
  if (event.type === "verification_finished") {
    return firstText(valueAt(payload, "result.summary"), t("agentWorking"));
  }
  if (event.type === "budget_limit_exceeded") {
    return firstText(valueAt(payload, "limit.message"), t("agentNeedsAttention"));
  }
  if (event.type === "run_paused") {
    return firstText(valueAt(payload, "reason"), t("pause"));
  }
  if (event.type === "run_resumed") {
    return firstText(valueAt(payload, "reason"), t("agentWorking"));
  }
  if (event.type === "approval_node_created" || event.type === "approval_node_resolved") {
    return firstText(valueAt(payload, "node.reason"), valueAt(payload, "node.status"), t("permission"));
  }
  const cmd = commandText(payload);
  if (cmd) return humanizeToolName(cmd);
  return firstText(
    valueAt(payload, "context.summary"),
    valueAt(payload, "summary"),
    valueAt(payload, "input"),
    valueAt(payload, "error"),
    messageContent(valueAt(payload, "message")),
    t("agentWorking"),
  );
}

export function mergeAssistantTurns(messages: SessionMessage[]): SessionMessage[] {
  const result: SessionMessage[] = [];
  let i = 0;
  while (i < messages.length) {
    const msg = messages[i];
    if (msg.role === "assistant") {
      const parts: string[] = [];
      let timestamp = msg.timestamp;
      let toolCalls = msg.tool_calls;
      let toolCallId = msg.tool_call_id;
      while (i < messages.length && messages[i].role === "assistant") {
        const content = messages[i].content.trim();
        if (content) parts.push(content);
        i++;
      }
      if (parts.length > 0) {
        result.push({
          role: "assistant",
          content: parts.join("\n\n"),
          timestamp,
          tool_calls: toolCalls,
          tool_call_id: toolCallId,
        });
      }
    } else {
      result.push(msg);
      i++;
    }
  }
  return result;
}

export function deriveAgentRunView(input: RunViewInput): AgentRunView {
  const timeline = deriveRunTimeline(input.timeline);
  const verification = deriveVerificationSummary(timeline);
  const events = input.timeline.filter((event) => event.type !== "text_delta");
  const lastEvent = events.at(-1);
  const finalText = finalAssistantText(input.messages, events);

  if (input.pendingPermission) {
    const phase = deriveAgentPhase(events, input.pendingPermission);
    return {
      status: "blocked",
      title: taskTitle(input),
      summary: permissionSummary(input.pendingPermission),
      last_event: input.pendingPermission,
      event_count: events.length,
      updated_at: input.pendingPermission.timestamp,
      phase,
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
    return runView("failed", taskTitle(input), lastEvent, events.length, verification, finalText);
  }
  if (lastEvent?.type === "cancelled") {
    return runView("cancelled", taskTitle(input), lastEvent, events.length, verification, finalText);
  }
  if (lastEvent?.type === "run_paused") {
    return runView("paused", taskTitle(input), lastEvent, events.length, verification, finalText);
  }
  const hasDoneEvent = events.some((event) => event.type === "done");
  if (lastEvent && (lastEvent.type === "done" || (lastEvent.type === "usage_updated" && hasDoneEvent))) {
    return runView("complete", taskTitle(input), lastEvent, events.length, verification, finalText);
  }
  if (input.plan?.steps.some((step) => step.status === "running")) {
    const phase = deriveAgentPhase(events, input.pendingPermission);
    return {
      status: "planning",
      title: taskTitle(input),
      summary: input.plan.goal,
      last_event: lastEvent,
      event_count: events.length,
      updated_at: lastEvent?.timestamp,
      final_text: finalText,
      phase,
      verification,
    };
  }
  if (lastEvent) {
    const phase = deriveAgentPhase(events, input.pendingPermission);
    return {
      status: "running",
      title: taskTitle(input),
      summary: eventSummary(lastEvent),
      last_event: lastEvent,
      event_count: events.length,
      updated_at: lastEvent?.timestamp,
      final_text: finalText,
      phase,
      verification,
    };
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
  // Build tool_call_id → tool_name map so tool_result items can resolve the tool name
  const toolCallNames = new Map<string, string>();
  for (const e of events) {
    if (e.type === "tool_call_start") {
      const id = firstString(e.payload, ["tool_call.id"]);
      const name = firstString(e.payload, ["tool_call.name"]);
      if (id && name) toolCallNames.set(id, name);
    }
    if (e.type === "tool_call_completed") {
      const id = firstString(e.payload, ["tool_call_info.id"]);
      const callId = firstString(e.payload, ["tool_call_info.call_id"]);
      const name = firstString(e.payload, ["tool_call_info.name"]);
      if (name) {
        if (id) toolCallNames.set(id, name);
        if (callId) toolCallNames.set(callId, name);
      }
    }
  }
  return events
    .filter((event) => event.type !== "text_delta" && event.type !== "tool_call_delta")
    .filter((event) => terminalEventTypes.has(event.type) || isCommandLike(event.payload))
    .map((event, index) => {
      const command = commandText(event.payload);
      const exitCode = numberValue(event.payload, ["exit_code", "exitCode", "code"]);
      const status = statusText(event, exitCode);
      return {
        id: event.id ?? `${event.sequence ?? index}-${event.type}-${event.timestamp ?? ""}`,
        kind: eventKind(event, command),
        title: itemTitle(event, command, toolCallNames),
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
  const humanized = humanizePermissionAction(payload);
  return {
    request_id: firstString(payload, ["id", "request_id", "requestId"]),
    action: humanized.title,
    risk: firstText(valueAt(payload, "risk"), t("riskUnknown")),
    reason: firstText(valueAt(payload, "reason"), valueAt(payload, "context.reason"), ""),
    affected: humanized.detail || firstText(valueAt(payload, "context.summary"), valueAt(payload, "path"), ""),
    dangerous: Boolean(valueAt(payload, "dangerous")),
    payload,
  };
}

/** Convert a structured Action payload to a human-readable title + detail pair. */
function humanizePermissionAction(payload: Record<string, unknown>): { title: string; detail: string } {
  const act = valueAt(payload, "action");
  if (!act || typeof act !== "object") {
    return { title: t("permission"), detail: "" };
  }
  const action = act as Record<string, unknown>;
  const kind = String(action.kind ?? "");
  switch (kind) {
    case "read": {
      return { title: t("permissionActionRead"), detail: trimPath(String(action.target ?? "")) };
    }
    case "write":
    case "file_write": {
      return { title: t("permissionActionWrite"), detail: trimPath(String(action.path ?? "")) };
    }
    case "patch": {
      return { title: t("permissionActionPatch"), detail: trimPath(String(action.path ?? "")) };
    }
    case "shell": {
      return humanizeCommandText(String(action.command ?? ""));
    }
    case "command": {
      const cmdArr = action.command;
      const cmd = Array.isArray(cmdArr) ? (cmdArr as string[]).join(" ") : String(cmdArr ?? "");
      return humanizeCommandText(cmd);
    }
    case "plugin": {
      return { title: t("permissionActionPlugin"), detail: String(action.name ?? "") };
    }
    case "tool_call": {
      const call = action.call as Record<string, unknown> | undefined;
      return { title: t("permissionActionPlugin"), detail: String(call?.name ?? "") };
    }
    default:
      return { title: t("permission"), detail: "" };
  }
}

function trimPath(path: string): string {
  if (!path) return "";
  const parts = path.replace(/\\/g, "/").split("/").filter(Boolean);
  if (parts.length <= 2) return parts.join("/") || path;
  return "\u2026/" + parts.slice(-2).join("/");
}

/**
 * Convert a raw tool name or shell command to a human-readable label.
 * Shell commands (contain spaces) are returned as-is.
 */
function humanizeToolName(name: string): string {
  if (name.includes(" ")) return name; // already a shell command phrase
  const n = name.toLowerCase();
  if (/^(read_file|read_files|get_file|view_file|cat)$/.test(n)) return t("toolReadFile");
  if (/^(write_file|create_file|save_file|write_to_file|overwrite_file)$/.test(n)) return t("toolWriteFile");
  if (/^(str_replace_in_file|str_replace|replace_in_file|patch_file|edit_file|apply_diff|apply_patch|insert_content|multi_replace|multi_replace_string_in_file)$/.test(n)) return t("toolEditFile");
  if (/^(search_files|grep_search|file_search|find_files|search_in_file|search_file|semantic_search)$/.test(n)) return t("toolSearchFiles");
  if (/^(list_dir|list_directory|list_files|read_directory|read_directory_tree)$/.test(n)) return t("toolListDirectory");
  if (/^(run_command|run_terminal_command|execute_command|bash|shell|run_in_terminal)$/.test(n)) return t("toolRunCommand");
  if (/^(web_search|search_web|search_internet|brave_search)$/.test(n)) return t("toolWebSearch");
  if (/^(fetch_url|fetch_webpage|read_url|read_webpage|get_url)$/.test(n)) return t("toolFetchUrl");
  if (/^(get_memory|read_memory|memory_read)$/.test(n)) return t("toolGetMemory");
  if (/^(write_memory|update_memory|save_memory|memory_write|create_memory)$/.test(n)) return t("toolWriteMemory");
  // Unknown tool: snake_case → space-separated words so it's at least readable
  return name.replace(/_/g, " ");
}

function humanizeCommandText(cmd: string): { title: string; detail: string } {
  const c = cmd.trim();
  // Package installation
  if (/^npm\s+(i|install)\b/.test(c)) {
    const pkgs = c.replace(/^npm\s+(?:i|install)\s+/, "").replace(/\s*--\S+/g, "").trim();
    return { title: t("permissionCmdInstallDeps"), detail: pkgs };
  }
  if (/^(yarn|pnpm)\s+add\b/.test(c)) {
    const pkgs = c.replace(/^(?:yarn|pnpm)\s+add\s+/, "").replace(/\s*--\S+/g, "").trim();
    return { title: t("permissionCmdInstallDeps"), detail: pkgs };
  }
  // Script execution
  if (/^npm\s+run\b/.test(c)) {
    return { title: t("permissionCmdRunScript"), detail: c.replace(/^npm\s+run\s+/, "").split(/\s/)[0] };
  }
  if (/^(yarn|pnpm)\s+run\b/.test(c)) {
    return { title: t("permissionCmdRunScript"), detail: c.replace(/^(?:yarn|pnpm)\s+run\s+/, "").split(/\s/)[0] };
  }
  // Build/test shorthands
  if (/^(npm|yarn|pnpm)\s+build\b/.test(c)) return { title: t("permissionCmdBuild"), detail: "" };
  if (/^(npm|yarn|pnpm)\s+test\b/.test(c)) return { title: t("permissionCmdTest"), detail: "" };
  // Git
  if (/^git\s+commit\b/.test(c)) {
    const msg = c.match(/-m\s+["']?([^"']+)["']?/)?.[1] ?? "";
    return { title: t("permissionCmdGitCommit"), detail: msg.slice(0, 60) };
  }
  if (/^git\s+push\b/.test(c)) return { title: t("permissionCmdGitPush"), detail: "" };
  if (/^git\b/.test(c)) return { title: t("permissionCmdGitOp"), detail: c.split(/\s/)[1] ?? "" };
  // Cargo
  if (/^cargo\s+build\b/.test(c)) return { title: t("permissionCmdBuild"), detail: "Rust" };
  if (/^cargo\s+test\b/.test(c)) return { title: t("permissionCmdTest"), detail: "Rust" };
  if (/^cargo\s+run\b/.test(c)) return { title: t("permissionCmdRunScript"), detail: "cargo run" };
  if (/^cargo\b/.test(c)) return { title: t("permissionCmdBuild"), detail: `cargo ${c.split(/\s/)[1] ?? ""}` };
  // File deletion
  if (/^rm\s+.*-[rRfF]*r/.test(c) || /^rm\s+-[rRfF]*r/.test(c)) {
    const target = c.replace(/^rm\s+(?:-\S+\s+)+/, "").trim();
    return { title: t("permissionCmdDeleteDir"), detail: trimPath(target) };
  }
  if (/^rm\b/.test(c)) {
    return { title: t("permissionCmdDeleteFile"), detail: trimPath(c.replace(/^rm\s+(?:-\S+\s+)?/, "").trim()) };
  }
  if (/^(rmdir|rd)\b/.test(c)) {
    return { title: t("permissionCmdDeleteDir"), detail: trimPath(c.replace(/^(?:rmdir|rd)\s+(?:\/[sS]\s+)?/, "").trim()) };
  }
  // mkdir / mv / cp
  if (/^mkdir\b/.test(c)) {
    return { title: t("permissionCmdMkdir"), detail: trimPath(c.replace(/^mkdir\s+(?:-p\s+)?/, "").trim()) };
  }
  // Python / Node
  if (/^python[23]?\b/.test(c)) {
    return { title: t("permissionCmdRunProgram"), detail: trimPath(c.split(/\s/)[1] ?? "") };
  }
  if (/^node\b/.test(c)) {
    return { title: t("permissionCmdRunProgram"), detail: trimPath(c.split(/\s/)[1] ?? "") };
  }
  // Shell mode — explicitly dangerous
  if (c.includes("|") || c.includes("&&") || c.includes(";")) {
    return { title: t("permissionActionShell"), detail: c.length > 60 ? c.slice(0, 60) + "\u2026" : c };
  }
  // Default
  return { title: t("permissionCmdExecute"), detail: c.length > 60 ? c.slice(0, 60) + "\u2026" : c };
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
    phase: { label: title, detail: "" },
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
  return firstText(review?.affected, review?.reason, review?.action, t("permission"));
}

function eventKind(event: RuntimeEvent, command?: string): RunTimelineItem["kind"] {
  if (command || event.type.includes("tool")) return verificationPatterns.some((pattern) => pattern.test(command ?? "")) ? "verification" : "tool";
  if (event.type.includes("permission") || event.type.includes("approval")) return "permission";
  if (event.type.includes("file") || event.type.includes("checkpoint")) return "file";
  if (event.type.includes("usage") || event.type.includes("assistant") || event.type === "done") return "model";
  return "runtime";
}

function itemTitle(event: RuntimeEvent, command?: string, toolCallNames?: Map<string, string>) {
  if (command) return humanizeToolName(command);
  if (event.type === "permission_request") return t("permission");
  if (event.type === "route_selected") return t("agentWorking");
  if (event.type === "plan_created") return t("agentWorking");
  if (event.type === "task_queued") return t("agentWorking");
  if (event.type === "task_started") return t("agentWorking");
  if (event.type === "task_finished") return t("agentWorking");
  if (event.type === "task_failed") return t("agentWorking");
  if (event.type === "reduce_started") return t("agentWorking");
  if (event.type === "reduce_finished") return t("agentWorking");
  if (event.type === "verification_started") return t("agentWorking");
  if (event.type === "verification_finished") return t("agentWorking");
  if (event.type === "budget_limit_exceeded") return t("agentNeedsAttention");
  if (event.type === "run_pause_requested" || event.type === "run_paused") return t("pause");
  if (event.type === "run_resume_requested" || event.type === "run_resumed") return t("resume");
  if (event.type === "approval_node_created" || event.type === "approval_node_resolved") return t("permission");
  if (event.type === "file_change") return t("changes");
  if (event.type === "tool_call_start" || event.type === "tool_call_completed") {
    const name = firstString(event.payload, ["tool_call.name", "tool_call_info.name"]);
    if (name) return humanizeToolName(name);
  }
  if (event.type === "tool_result") {
    const callId = firstString(event.payload, ["tool_call_id"]);
    const name = callId ? toolCallNames?.get(callId) : undefined;
    return name ? humanizeToolName(name) : t("agentWorking");
  }
  return t("agentWorking");
}

function itemDetail(event: RuntimeEvent) {
  const payload = event.payload;
  return firstText(
    valueAt(payload, "decision.reason"),
    valueAt(payload, "plan.goal"),
    valueAt(payload, "task.goal"),
    valueAt(payload, "goal"),
    valueAt(payload, "result.summary"),
    valueAt(payload, "result.candidate_response"),
    valueAt(payload, "limit.message"),
    valueAt(payload, "trace.message"),
    valueAt(payload, "metrics.failure_reason"),
    valueAt(payload, "node.reason"),
    valueAt(payload, "node.status"),
    valueAt(payload, "error.message"),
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
  if (event.type === "error" || event.type === "interrupted" || event.type === "task_failed") return "failed";
  if (event.type === "budget_limit_exceeded") return "failed";
  if (event.type === "task_finished" || event.type === "reduce_finished" || event.type === "verification_finished" || event.type === "approval_node_resolved") return "passed";
  if (event.type === "run_paused") return "paused";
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

/**
 * Stable title for the run: the user's original request text.
 * Uses run_started input → first user message → fallback label.
 * Must not change as tool calls execute.
 */
function taskTitle(input: RunViewInput): string {
  const runStarted = input.timeline.find((e) => e.type === "run_started");
  if (runStarted) {
    const text = String(valueAt(runStarted.payload, "input") ?? "").trim();
    if (text) return text.length > 60 ? text.slice(0, 60) + "\u2026" : text;
  }
  const firstUser = input.messages.find((m) => m.role === "user");
  if (firstUser?.content) {
    const text = firstUser.content.trim();
    return text.length > 60 ? text.slice(0, 60) + "\u2026" : text;
  }
  return t("agentWorking");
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
