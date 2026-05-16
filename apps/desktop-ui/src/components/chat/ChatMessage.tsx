import type React from "react";
import { MarkdownMessage } from "./MarkdownMessage";
import { MessageActions } from "./MessageActions";
import type { MessageAttachment, SessionMessage } from "../../types";
import { Button } from "../ui";

export function AgentAvatar({ className }: { className: string }) {
  return (
    <span className={className} aria-hidden="true">
      <img src="/logo.svg" alt="" />
    </span>
  );
}

export function ChatMessage({
  message,
  messageKey,
  onRegenerate,
  onContinue,
  headerContent,
  beforeContent,
  children,
}: {
  message: SessionMessage;
  messageKey?: string;
  onRegenerate?: () => void;
  onContinue?: () => void;
  headerContent?: React.ReactNode;
  beforeContent?: React.ReactNode;
  children?: React.ReactNode;
}) {
  const isUser = message.role === "user";
  const roleLabel = isUser
    ? "You"
    : message.role === "system"
      ? "System"
      : "DoWill";
  const content = normalizeMessageText(message.content);

  if (isUser) {
    const attachments = message.attachments ?? [];
    return (
      <article
        id={messageDomId(message, messageKey)}
        className="content-card content-card-user"
      >
        <div className="content-card-user-inner">
          {content ? (
            <div className="content-card-user-body">
              <UserMessageContent text={content} />
            </div>
          ) : null}
          {attachments.length > 0 ? (
            <AttachmentList attachments={attachments} align="end" />
          ) : null}
          <div className="content-card-user-actions">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="content-card-hover-btn"
              onClick={() => copyText(content)}
              title="Copy"
            >
              Copy
            </Button>
          </div>
        </div>
      </article>
    );
  }

  return (
    <article
      id={messageDomId(message, messageKey)}
      className={`content-card content-card-${message.role}${headerContent ? " content-card-has-header-status" : ""}`}
    >
      <div className="content-card-header">
        <AgentAvatar className="content-card-agent-avatar" />
        {headerContent ? (
          <div className="content-card-header-status">{headerContent}</div>
        ) : (
          <span className="content-card-agent-name">{roleLabel}</span>
        )}
        <div className="content-card-header-spacer" />
        <MessageActions
          content={content}
          onRegenerate={onRegenerate}
          onContinue={onContinue}
        />
      </div>
      <div className="content-card-body">
        {beforeContent}
        <MarkdownMessage text={content} />
        {(message.attachments ?? []).length > 0 ? (
          <AttachmentList attachments={message.attachments ?? []} />
        ) : null}
        {children}
      </div>
    </article>
  );
}

export function messageDomId(
  message: SessionMessage,
  messageKey = `${message.role}:${message.timestamp}`,
) {
  return `msg-${safeDomId(messageKey)}`;
}

export function isConversationMessage(message: SessionMessage) {
  if (message.role === "tool") return false;
  if (message.role === "assistant" && !message.content.trim()) return false;
  if (message.role === "assistant" && message.tool_calls > 0) return false;
  return ["user", "assistant", "system"].includes(message.role);
}

function normalizeMessageText(text: string) {
  return text.replaceAll("\\u2022", "\u2022");
}

function safeDomId(value: string) {
  const readable = value
    .replace(/[^a-zA-Z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 80);
  return `${readable || "message"}-${hashString(value)}`;
}

function hashString(value: string): string {
  let hash = 0;
  for (let index = 0; index < value.length; index += 1) {
    hash = Math.imul(31, hash) + value.charCodeAt(index);
    hash |= 0;
  }
  return Math.abs(hash).toString(36);
}

function copyText(text: string) {
  navigator.clipboard.writeText(text);
}

function UserMessageContent({ text }: { text: string }) {
  if (!text) return null;
  const parts: React.ReactNode[] = [];
  let remaining = text;
  let key = 0;
  while (remaining.length > 0) {
    const codeStart = remaining.indexOf("```");
    if (codeStart === -1) {
      parts.push(...renderInlineContent(remaining, key));
      break;
    }
    if (codeStart > 0) {
      parts.push(...renderInlineContent(remaining.slice(0, codeStart), key));
      key += 10;
    }
    const afterLang = remaining.indexOf("\n", codeStart + 3);
    const closingFence = remaining.indexOf("```", codeStart + 3);
    if (closingFence === -1 || afterLang === -1 || closingFence < afterLang) {
      parts.push(
        <pre key={key++} className="inline-code">
          {remaining.slice(codeStart + 3)}
        </pre>,
      );
      break;
    }
    const lang = remaining.slice(codeStart + 3, afterLang).trim();
    const code = remaining.slice(afterLang + 1, closingFence);
    parts.push(
      <pre key={key++} className="inline-code">
        {lang && <span className="code-lang-hint">{lang}</span>}
        {code}
      </pre>,
    );
    remaining = remaining.slice(closingFence + 3);
    key++;
  }
  return <>{parts}</>;
}

function AttachmentList({
  attachments,
  align = "start",
}: {
  attachments: MessageAttachment[];
  align?: "start" | "end";
}) {
  return (
    <div className={`message-attachments message-attachments-${align}`}>
      {attachments.map((attachment) => (
        <span key={attachment.id} className="message-attachment">
          <span>{attachment.name}</span>
          <small>
            {attachment.kind} · {formatBytes(attachment.size)}
          </small>
        </span>
      ))}
    </div>
  );
}

function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function renderInlineContent(text: string, baseKey: number): React.ReactNode[] {
  const parts: React.ReactNode[] = [];
  const lines = text.split("\n");
  lines.forEach((line, i) => {
    if (line.startsWith("# ")) {
      parts.push(
        <strong
          key={baseKey + i}
          style={{ fontSize: 15, display: "block", marginTop: 8 }}
        >
          {line.slice(2)}
        </strong>,
      );
    } else if (line.startsWith("## ")) {
      parts.push(
        <strong
          key={baseKey + i}
          style={{ fontSize: 14, display: "block", marginTop: 6 }}
        >
          {line.slice(3)}
        </strong>,
      );
    } else if (line.startsWith("- ") || line.startsWith("* ")) {
      parts.push(
        <span key={baseKey + i} style={{ display: "block", paddingLeft: 8 }}>
          {"\u2022"} {line.slice(2)}
        </span>,
      );
    } else {
      parts.push(<span key={baseKey + i}>{line}</span>);
    }
    if (i < lines.length - 1) parts.push(<br key={`br-${baseKey + i}`} />);
  });
  return parts;
}
