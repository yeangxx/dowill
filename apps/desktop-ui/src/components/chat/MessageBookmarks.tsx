import { useEffect, useMemo, useRef, useState } from "react";
import type React from "react";
import type { SessionMessage } from "../../types";
import { messageDomId } from "./ChatMessage";
import { Button } from "../ui";

/**
 * Left-side bookmark strip showing user messages as clickable entries.
 * Clicking a bookmark scrolls the corresponding message into view.
 */
export function MessageBookmarks({ messages }: { messages: SessionMessage[] }) {
  const [activeIdx, setActiveIdx] = useState(-1);
  const bookmarksRef = useRef<HTMLElement>(null);
  const bookmarkStickToBottomRef = useRef(true);
  const previousBookmarkCountRef = useRef(0);

  const bookmarks = useMemo(
    () => {
      const userMessages = messages
        .map((m, i) => ({ message: m, index: i, key: stableMessageKey(messages, m, i) }))
        .filter(({ message }) => message.role === "user");
      if (userMessages.length > 0) return userMessages;
      return messages
        .map((m, i) => ({ message: m, index: i, key: stableMessageKey(messages, m, i) }))
        .filter(({ message }) => message.content.trim().length > 0);
    },
    [messages],
  );

  useEffect(() => {
    const el = bookmarksRef.current;
    const countIncreased = bookmarks.length > previousBookmarkCountRef.current;
    previousBookmarkCountRef.current = bookmarks.length;
    if (!el || !countIncreased || !bookmarkStickToBottomRef.current) return;

    el.scrollTop = el.scrollHeight;
    const latestBookmark = bookmarks[bookmarks.length - 1];
    if (latestBookmark) {
      setActiveIdx(latestBookmark.index);
    }
  }, [bookmarks]);

  if (bookmarks.length === 0) return null;

  function handleScroll(event: React.UIEvent<HTMLElement>) {
    bookmarkStickToBottomRef.current = isNearScrollBottom(event.currentTarget);
  }

  function scrollTo(message: SessionMessage, idx: number, key: string) {
    const el = document.getElementById(messageDomId(message, key));
    if (el) {
      scrollMessageContainerTo(el);
      setActiveIdx(idx);
      // Brief highlight
      el.classList.add("bookmark-highlight");
      setTimeout(() => el.classList.remove("bookmark-highlight"), 1200);
    }
  }

  return (
    <nav
      className="msg-bookmarks"
      aria-label="Message bookmarks"
      ref={bookmarksRef}
      onScroll={handleScroll}
    >
      <div className="msg-bookmarks-inner">
        {bookmarks.map(({ message, index, key }) => (
          <Button
            key={key}
            type="button"
            variant="ghost"
            align="start"
            selected={activeIdx === index}
            className={`msg-bookmark msg-bookmark-${message.role} ${activeIdx === index ? "active" : ""}`}
            title={truncate(message.content, 120) || roleLabel(message.role)}
            onClick={() => scrollTo(message, index, key)}
          >
            <span className="msg-bookmark-pin" aria-hidden="true" />
            <span className="msg-bookmark-text">
              {truncate(message.content, 36) || roleLabel(message.role)}
            </span>
          </Button>
        ))}
      </div>
    </nav>
  );
}

function scrollMessageContainerTo(el: HTMLElement) {
  const container = el.closest<HTMLElement>(".msg-bookmarks-content");
  if (!container) {
    el.scrollIntoView({ behavior: "smooth", block: "center" });
    return;
  }
  const containerRect = container.getBoundingClientRect();
  const targetRect = el.getBoundingClientRect();
  const top =
    container.scrollTop +
    targetRect.top -
    containerRect.top -
    container.clientHeight / 2 +
    targetRect.height / 2;
  container.scrollTo({
    top: Math.max(0, top),
    behavior: "smooth",
  });
}

function stableMessageKey(
  messages: SessionMessage[],
  message: SessionMessage,
  index: number,
): string {
  const base = [
    message.role,
    message.timestamp,
    message.engine_call_id ?? "",
    normalizeMessageText(message.content).slice(0, 80),
  ].join(":");
  let count = 0;
  for (let i = 0; i < index; i += 1) {
    const previous = messages[i];
    const previousBase = [
      previous.role,
      previous.timestamp,
      previous.engine_call_id ?? "",
      normalizeMessageText(previous.content).slice(0, 80),
    ].join(":");
    if (previousBase === base) {
      count += 1;
    }
  }
  return count === 0 ? base : `${base}:${count}:${index}`;
}

function normalizeMessageText(value: string): string {
  return value.trim().replace(/\s+/g, " ");
}

function truncate(text: string, max: number): string {
  const first = text.split("\n")[0] ?? "";
  const cleaned = first.replace(/^#+\s*/, "").trim();
  if (cleaned.length <= max) return cleaned;
  return cleaned.slice(0, max) + "\u2026";
}

function roleLabel(role: SessionMessage["role"]) {
  if (role === "user") return "You";
  if (role === "system") return "System";
  return "DoWill";
}

function isNearScrollBottom(el: HTMLElement, threshold = 48) {
  return el.scrollHeight - el.scrollTop - el.clientHeight < threshold;
}
