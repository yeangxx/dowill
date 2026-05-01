import { describe, expect, it } from "vitest";
import type { SessionSummary } from "../types";
import { sessionTitle } from "../utils";

function session(overrides: Partial<SessionSummary> = {}): SessionSummary {
  return {
    id: "ccfa71c7-extra",
    updated_at: "2026-05-01T00:00:00Z",
    project_path: "F:/workspace/home/doWill",
    message_count: 1,
    model_name: "gpt-test",
    total_tokens: 0,
    cost_usd: 0,
    ...overrides,
  };
}

describe("sessionTitle", () => {
  it("uses a cleaned first user message as the title", () => {
    expect(sessionTitle(session({
      first_message: "### 初始化项目\n\n```text\nSpring Boot Maven\n```\n- 集成 shiro pac4j",
    }))).toBe("初始化项目 集成 shiro pac4j");
  });

  it("truncates long first messages", () => {
    const title = sessionTitle(session({
      first_message: "给我把桌面端会话列表标题改成首条用户消息摘要，不要再显示随机任务编号和抽象哈希值以及时间戳",
    }));

    expect(title.length).toBeLessThanOrEqual(42);
    expect(title.endsWith("…")).toBe(true);
  });

  it("does not expose session ids for untitled sessions", () => {
    expect(sessionTitle(session({ first_message: undefined, message_count: 3 })))
      .toBe("Untitled conversation");
    expect(sessionTitle(session({ first_message: undefined, message_count: 0 })))
      .toBe("New conversation");
  });
});
