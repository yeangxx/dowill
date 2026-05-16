import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { messageDomId } from "../components/chat/ChatMessage";
import { MessageBookmarks } from "../components/chat/MessageBookmarks";
import type { SessionMessage } from "../types";

function message(
  content: string,
  timestamp: string,
  role: SessionMessage["role"] = "user",
): SessionMessage {
  return {
    role,
    content,
    timestamp,
    tool_calls: 0,
  };
}

function bookmarkKey(message: SessionMessage) {
  return [
    message.role,
    message.timestamp,
    message.engine_call_id ?? "",
    message.content.trim().replace(/\s+/g, " ").slice(0, 80),
  ].join(":");
}

describe("MessageBookmarks", () => {
  it("renders a bookmark for a single user message", () => {
    render(<MessageBookmarks messages={[message("Only question", "2026-05-16T00:00:00Z")]} />);

    expect(screen.getByRole("navigation", { name: "Message bookmarks" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Only question/ })).toBeInTheDocument();
  });

  it("keeps the bookmark rail visible when a transcript has only assistant messages", () => {
    render(
      <MessageBookmarks
        messages={[
          message("Assistant answer", "2026-05-16T00:00:00Z", "assistant"),
        ]}
      />,
    );

    expect(screen.getByRole("navigation", { name: "Message bookmarks" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Assistant answer/ })).toBeInTheDocument();
  });

  it("scrolls the transcript container without scrolling the whole page", () => {
    const messages = [
      message("First question", "2026-05-16T00:00:00Z"),
      message("Second question", "2026-05-16T00:00:01Z"),
    ];
    const targetId = messageDomId(messages[1], bookmarkKey(messages[1]));
    const scrollIntoView = vi.fn();
    const scrollTo = vi.fn();
    HTMLElement.prototype.scrollIntoView = scrollIntoView;

    render(
      <>
        <MessageBookmarks messages={messages} />
        <div className="msg-bookmarks-content">
          <article id={targetId}>Second question</article>
        </div>
      </>,
    );

    const container = document.querySelector<HTMLElement>(".msg-bookmarks-content");
    const target = document.getElementById(targetId);
    expect(container).not.toBeNull();
    expect(target).not.toBeNull();

    Object.defineProperty(container, "clientHeight", {
      configurable: true,
      value: 400,
    });
    Object.defineProperty(container, "scrollTop", {
      configurable: true,
      value: 20,
    });
    container!.scrollTo = scrollTo;
    container!.getBoundingClientRect = () =>
      ({ top: 100, height: 400 } as DOMRect);
    target!.getBoundingClientRect = () =>
      ({ top: 500, height: 80 } as DOMRect);

    fireEvent.click(screen.getByRole("button", { name: /Second question/ }));

    expect(scrollTo).toHaveBeenCalledWith({
      top: 260,
      behavior: "smooth",
    });
    expect(scrollIntoView).not.toHaveBeenCalled();
  });
});
