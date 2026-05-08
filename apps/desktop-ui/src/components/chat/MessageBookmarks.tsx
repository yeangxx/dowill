import { useEffect, useMemo, useRef, useState } from "react";
import type React from "react";
import type { SessionMessage } from "../../types";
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
    () =>
      messages
        .map((m, i) => ({ message: m, index: i }))
        .filter(({ message }) => message.role === "user"),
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

  if (bookmarks.length <= 1) return null;

  function handleScroll(event: React.UIEvent<HTMLElement>) {
    bookmarkStickToBottomRef.current = isNearScrollBottom(event.currentTarget);
  }

  function scrollTo(message: SessionMessage, idx: number) {
    const el = document.getElementById(`msg-${message.timestamp}`);
    if (el) {
      el.scrollIntoView({ behavior: "smooth", block: "center" });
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
        {bookmarks.map(({ message, index }, i) => (
          <Button
            key={message.timestamp}
            type="button"
            variant="ghost"
            align="start"
            selected={activeIdx === index}
            className={`msg-bookmark ${activeIdx === index ? "active" : ""}`}
            title={truncate(message.content, 120)}
            onClick={() => scrollTo(message, index)}
          >
            <span className="msg-bookmark-pin" aria-hidden="true" />
            <span className="msg-bookmark-text">
              {truncate(message.content, 36)}
            </span>
          </Button>
        ))}
      </div>
    </nav>
  );
}

function truncate(text: string, max: number): string {
  const first = text.split("\n")[0] ?? "";
  const cleaned = first.replace(/^#+\s*/, "").trim();
  if (cleaned.length <= max) return cleaned;
  return cleaned.slice(0, max) + "\u2026";
}

function isNearScrollBottom(el: HTMLElement, threshold = 48) {
  return el.scrollHeight - el.scrollTop - el.clientHeight < threshold;
}
