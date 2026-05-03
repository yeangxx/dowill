import type React from "react";
import { MarkdownMessage } from "./MarkdownMessage";
import { MessageActions } from "./MessageActions";
import type { SessionMessage } from "../../types";

export function ChatMessage({
  message,
  onRegenerate,
  onContinue,
}: {
  message: SessionMessage;
  onRegenerate?: () => void;
  onContinue?: () => void;
}) {
  const isUser = message.role === "user";
  const roleLabel = isUser
    ? "You"
    : message.role === "system"
      ? "System"
      : "DoWill";
  const content = normalizeMessageText(message.content);

  if (isUser) {
    return (
      <article
        id={`msg-${message.timestamp}`}
        className="content-card content-card-user"
      >
        <div className="content-card-user-inner">
          <div className="content-card-user-body">
            <UserMessageContent text={content} />
          </div>
          <div className="content-card-user-actions">
            <button
              type="button"
              className="content-card-hover-btn"
              onClick={() => copyText(content)}
              title="Copy"
            >
              Copy
            </button>
          </div>
        </div>
      </article>
    );
  }

  return (
    <article
      id={`msg-${message.timestamp}`}
      className={`content-card content-card-${message.role}`}
    >
      <div className="content-card-header">
        <div className="content-card-agent-avatar" aria-hidden="true">
          {roleLabel[0]}
        </div>
        <span className="content-card-agent-name">{roleLabel}</span>
        <div className="content-card-header-spacer" />
        <MessageActions
          content={content}
          onRegenerate={onRegenerate}
          onContinue={onContinue}
        />
      </div>
      <div className="content-card-body">
        <MarkdownMessage text={content} />
      </div>
    </article>
  );
}

export function isConversationMessage(message: SessionMessage) {
  if (message.role === "tool") return false;
  if (message.role === "assistant" && !message.content.trim()) return false;
  return ["user", "assistant", "system"].includes(message.role);
}

function normalizeMessageText(text: string) {
  return text.replaceAll("\\u2022", "\u2022");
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
