import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { PlanApprovalCard } from "../components/chat/PlanApprovalCard";
import { persistLocale } from "../i18n";
import type { PlanCardView } from "../types";

describe("PlanApprovalCard", () => {
  it("renders localized plan metadata instead of raw internal ids", () => {
    persistLocale("zh-CN");
    const planCard: PlanCardView = {
      key: "plan-1",
      planId: "plan-1",
      revision: 1,
      goal: "把个人日程改为google风格",
      summary: "执行前先规划本次工作区修改。",
      status: "awaiting_approval",
      approvalRequired: true,
      actionable: true,
      actionRef: {
        sessionId: "session-1",
        runId: "run-1",
        planId: "plan-1",
        revision: 1,
      },
      steps: [
        {
          id: 1,
          step_id: "step-1",
          title: "读取最小必要项目上下文",
          status: "pending",
          kind: "inspect",
          risk: "low",
          checkpoint_policy: "not_needed",
          target_refs: ["本次请求涉及的工作区"],
          expected_effects: ["已读取与请求相关的最小上下文"],
          done_when: ["运行具备继续执行所需上下文"],
          allowed_tool_groups: ["file_read", "search"],
        },
      ],
    };

    const { container } = render(
      <PlanApprovalCard planCard={planCard} busy={false} runInProgress={false} />,
    );

    expect(screen.getByText("等待确认")).toBeInTheDocument();
    expect(screen.getByText(/检查 \/ 低风险 \/ 无需检查点 \/ 待处理/)).toBeInTheDocument();
    expect(screen.getByText("读取文件, 搜索")).toBeInTheDocument();
    expect(container.textContent).not.toContain("awaiting_approval");
    expect(container.textContent).not.toContain("file_read");
    expect(container.textContent).not.toContain("not_needed");
  });
});
