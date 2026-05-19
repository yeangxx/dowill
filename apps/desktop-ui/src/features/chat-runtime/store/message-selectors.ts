import { t } from "../../../i18n";
import type { RuntimeEvent, SessionMessage } from "../../../types";
import { latestRunActivityEvents } from "./run-event-selectors";
import { streamingTextLooksLikeFinalAnswer } from "./streaming-text-selectors";

const localPartialAssistantToolCallId = "__opend_local_partial_assistant__";

export function isConversationMessage(message: SessionMessage) {
  if (message.role === "tool") return false;
  if (message.role === "assistant" && !message.content.trim()) return false;
  if (message.role === "assistant" && message.tool_calls > 0) return false;
  return ["user", "assistant", "system"].includes(message.role);
}

export function visibleConversationMessages(
  messages: SessionMessage[],
  submittedMessage: SessionMessage | undefined,
  timeline: RuntimeEvent[],
  runInProgress: boolean,
) {
  const conversation = messages.filter(isConversationMessage);
  if (
    submittedMessage &&
    !conversation.some(
      (message) =>
        message.role === "user" &&
        message.timestamp === submittedMessage.timestamp &&
        message.content.trim() === submittedMessage.content.trim(),
    )
  ) {
    conversation.push(submittedMessage);
  }
  const fallback = runInProgress ? userMessageFromRunTimeline(timeline) : undefined;
  if (
    fallback &&
    !fallbackMatchesCurrentUserEcho(fallback, submittedMessage, conversation.at(-1)) &&
    !conversation.some(
      (message) =>
        message.role === "user" &&
        message.timestamp === fallback.timestamp &&
        message.content.trim() === fallback.content.trim(),
    ) &&
    messageIsNotOlderThan(fallback, conversation.at(-1))
  ) {
    conversation.push(fallback);
  }
  if (conversation.length > 0 || !runInProgress) {
    return conversation;
  }
  return fallback ? [fallback] : conversation;
}

export function upsertLocalPartialAssistantMessage(
  messages: SessionMessage[],
  text: string,
): SessionMessage[] {
  const message = localPartialAssistantMessage(text);
  if (!message) return messages;
  if (messages.some((item) => messagesAreEquivalent(item, message))) {
    return messages;
  }
  return [...messages, message];
}

export function mergeSnapshotMessages(
  existing: SessionMessage[],
  snapshot: SessionMessage[],
): SessionMessage[] {
  const merged = [...snapshot];
  existing.forEach((message, index) => {
    if (!isLocalRetainedMessage(message)) {
      return;
    }
    if (!snapshotHasMaterializedLocalMessage(existing, snapshot, message, index)) {
      const nextSnapshotMessage = existing
        .slice(index + 1)
        .find((item) =>
          snapshot.some((snapshotMessage) =>
            messagesAreEquivalent(snapshotMessage, item),
          ),
        );
      const insertIndex = nextSnapshotMessage
        ? merged.findIndex((item) =>
            messagesAreEquivalent(item, nextSnapshotMessage),
          )
        : -1;
      if (insertIndex >= 0) {
        merged.splice(insertIndex, 0, message);
      } else {
        merged.push(message);
      }
    }
  });
  return merged;
}

export function snapshotHasMaterializedLocalMessage(
  existing: SessionMessage[],
  snapshot: SessionMessage[],
  message: SessionMessage,
  messageIndex = existing.indexOf(message),
) {
  if (snapshot.some((item) => messagesAreSameTurn(item, message))) {
    return true;
  }
  const existingBeforeCount = existing
    .slice(0, Math.max(0, messageIndex))
    .filter((item) => messagesAreEquivalent(item, message)).length;
  const snapshotCount = snapshot
    .filter((item) => messagesAreEquivalent(item, message)).length;
  return snapshotCount > existingBeforeCount;
}

export function upsertSubmittedUserMessage(
  messages: SessionMessage[],
  submitted: SessionMessage | undefined,
): SessionMessage[] {
  if (!submitted) return messages;
  if (messages.some((message) => messagesAreSameTurn(message, submitted))) {
    return messages;
  }
  return [...messages, submitted];
}

function fallbackMatchesCurrentUserEcho(
  fallback: SessionMessage,
  submittedMessage: SessionMessage | undefined,
  lastMessage: SessionMessage | undefined,
) {
  if (submittedMessage && messagesHaveSameRoleAndContent(fallback, submittedMessage)) {
    return true;
  }
  return (
    !!lastMessage &&
    lastMessage.role === "user" &&
    messagesHaveSameRoleAndContent(fallback, lastMessage) &&
    messagesAreSameInFlightEcho(fallback, lastMessage)
  );
}

function messagesHaveSameRoleAndContent(left: SessionMessage, right: SessionMessage) {
  return left.role === right.role && left.content.trim() === right.content.trim();
}

function messagesAreEquivalent(left: SessionMessage, right: SessionMessage) {
  return (
    left.role === right.role &&
    left.content.trim() === right.content.trim()
  );
}

function messagesAreSameTurn(left: SessionMessage, right: SessionMessage) {
  return (
    left.role === right.role &&
    left.timestamp === right.timestamp &&
    left.content.trim() === right.content.trim() &&
    (left.engine_call_id ?? "") === (right.engine_call_id ?? "")
  );
}

function localPartialAssistantMessage(text: string): SessionMessage | undefined {
  const content = text.trim();
  if (!content || !streamingTextLooksLikeFinalAnswer(content)) return undefined;
  return {
    role: "assistant",
    content,
    timestamp: new Date().toISOString(),
    tool_calls: 0,
    engine_call_id: localPartialAssistantToolCallId,
  };
}

function isLocalPartialAssistantMessage(message: SessionMessage) {
  return message.engine_call_id === localPartialAssistantToolCallId;
}

function isLocalSubmittedUserMessage(message: SessionMessage) {
  return (
    message.role === "user" &&
    message.timestamp.startsWith("local-submitted-message-")
  );
}

function isLocalRetainedMessage(message: SessionMessage) {
  return isLocalPartialAssistantMessage(message) || isLocalSubmittedUserMessage(message);
}

function messagesAreSameInFlightEcho(fallback: SessionMessage, message: SessionMessage) {
  if (message.timestamp.startsWith("local-submitted-message-")) {
    return true;
  }
  const fallbackTime = messageTimestampMs(fallback.timestamp);
  const messageTime = messageTimestampMs(message.timestamp);
  if (fallbackTime === undefined || messageTime === undefined) return false;
  return Math.abs(fallbackTime - messageTime) <= 5_000;
}

function userMessageFromRunTimeline(
  timeline: RuntimeEvent[],
): SessionMessage | undefined {
  for (const event of [...latestRunActivityEvents(timeline)].reverse()) {
    const payload = event.payload as {
      input?: unknown;
      summary?: unknown;
      source?: unknown;
    };
    let content = "";
    if (event.type === "run_started") {
      content = payloadText(payload.input);
    } else if (event.type === "agent_status" && payload.source === "frontend") {
      content = payloadText(payload.summary);
    }
    if (content && content !== t("agentWorking")) {
      return {
        role: "user",
        content,
        timestamp: event.timestamp ?? `runtime-input-${event.sequence ?? 0}`,
        tool_calls: 0,
      };
    }
  }
  return undefined;
}

function messageIsNotOlderThan(
  candidate: SessionMessage,
  reference: SessionMessage | undefined,
) {
  if (!reference) return true;
  const candidateTime = messageTimestampMs(candidate.timestamp);
  const referenceTime = messageTimestampMs(reference.timestamp);
  if (candidateTime === undefined || referenceTime === undefined) return true;
  return candidateTime >= referenceTime;
}

function messageTimestampMs(timestamp: string | undefined) {
  if (!timestamp) return undefined;
  const parsed = Date.parse(timestamp);
  return Number.isFinite(parsed) ? parsed : undefined;
}

function payloadText(value: unknown) {
  return typeof value === "string" ? value.trim() : "";
}
