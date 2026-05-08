import { describe, expect, it } from "vitest";
import { createRequestControlPlane } from "../request-control";
import type { RequestContext } from "../request-control";

const baseContext: Partial<RequestContext> = {
  projectOpen: true,
  projectPath: "F:/workspace/home/doWill",
  activeFilePath: "apps/desktop-ui/src/App.tsx",
  availableCapabilities: [],
  existingTools: [],
  dynamicToolCreation: {
    enabled: true,
    allowTemporaryTools: true,
    allowPersistentTools: true,
    requireValidationBeforeLoad: true,
    maxCreationRisk: "medium",
  },
};

describe("request control plane", () => {
  it("routes clear code edit requests to CodeEditFlow", () => {
    const output = createRequestControlPlane().process({
      userRequest: "请直接修复 apps/desktop-ui/src/App.tsx 里的按钮点击 bug，并跑相关测试",
      context: baseContext,
    });

    expect(output.routedTask.flow).toBe("code_edit");
    expect(output.analysis.primaryIntent).toBe("code_edit");
    expect(output.decision.shouldExecuteDirectly).toBe(true);
    expect(output.decision.audit.selectedReasons.join(" ")).toContain("Code edit");
  });

  it("routes existing read/search/extract work to ExistingCapabilityFlow", () => {
    const output = createRequestControlPlane().process({
      userRequest: "读取 docs/architecture/ai-request-to-result-chain.zh-CN.md 并提取里面的运行链路要点",
      context: { ...baseContext, activeFilePath: undefined },
    });

    expect(output.routedTask.flow).toBe("existing_capability");
    expect(output.decision.shouldReuseExistingCapability).toBe(true);
    expect(output.analysis.reuseLikelihood).toBeGreaterThan(0.5);
  });

  it("routes explicit design discussion to DiscussionFlow", () => {
    const output = createRequestControlPlane().process({
      userRequest: "我们先不要改代码，先讨论一下这套架构方案的利弊和风险",
      context: baseContext,
    });

    expect(output.routedTask.flow).toBe("discussion");
    expect(output.analysis.userExpectation.mode).toBe("discuss_first");
  });

  it("routes severely underspecified requests to ClarificationFlow", () => {
    const output = createRequestControlPlane().process({
      userRequest: "修一下",
      context: {
        projectOpen: false,
        activeFilePath: undefined,
        hasSelection: false,
      },
    });

    expect(output.routedTask.flow).toBe("clarification");
    expect(output.decision.requiresClarification).toBe(true);
  });

  it("keeps mildly ambiguous code work executable when project context exists", () => {
    const output = createRequestControlPlane().process({
      userRequest: "这个运行状态不对，帮我修一下并验证",
      context: {
        ...baseContext,
        recentExecutionFailures: ["run status remains running after completion"],
      },
    });

    expect(output.routedTask.flow).toBe("code_edit");
    expect(output.analysis.executionReadiness.bestEffortPossible).toBe(true);
  });

  it("does not let discussion preempt an execution request that asks for implementation", () => {
    const output = createRequestControlPlane().process({
      userRequest: "你觉得这个方案可以吗？可以的话请直接实现完整代码，不要只输出方案",
      context: baseContext,
    });

    expect(output.routedTask.flow).toBe("code_edit");
    expect(
      output.decision.audit.vetoes.some(
        (veto) => veto.flow === "discussion" && veto.reason.includes("preempt execution"),
      ),
    ).toBe(true);
  });

  it("clarifies execution-looking requests that are blocked by high risk", () => {
    const output = createRequestControlPlane().process({
      userRequest: "删除所有配置并覆盖全部项目文件",
      context: baseContext,
    });

    expect(output.routedTask.flow).toBe("clarification");
    expect(output.analysis.riskFlags.some((risk) => risk.severity === "high")).toBe(true);
  });

  it("routes to DynamicToolCreationFlow only for confirmed reusable capability gaps", () => {
    const output = createRequestControlPlane().process({
      userRequest:
        "需要为一种特殊且以后会反复使用的专有日志格式创建解析器工具，输出统一 JSON schema；现有读取和文档工具都不能解析这种格式",
      context: {
        ...baseContext,
        activeFilePath: undefined,
        availableCapabilities: [
          {
            id: "workspace.file_read",
            name: "Read workspace files",
            kind: "file_system",
            inputKinds: ["file"],
            actions: ["read"],
            tags: ["read"],
            reusable: true,
          },
        ],
        existingTools: [],
      },
    });

    expect(output.routedTask.flow).toBe("dynamic_tool_creation");
    expect(output.decision.shouldCreateTool).toBe(true);
    expect(output.decision.toolCreationDecision.triggerThresholdPassed).toBe(true);
  });

  it("does not create tools for ordinary bug fixes", () => {
    const output = createRequestControlPlane().process({
      userRequest: "修复 runView.ts 里状态归并的 bug",
      context: baseContext,
    });

    expect(output.routedTask.flow).toBe("code_edit");
    expect(output.decision.shouldCreateTool).toBe(false);
    expect(output.decision.toolCreationDecision.rejectionReasons.join(" ")).toContain("Code edit");
  });

  it("prefers existing capability reuse over dynamic tool creation when enough capability exists", () => {
    const output = createRequestControlPlane().process({
      userRequest: "读取这个网页 https://example.com/report 并提取标题和摘要，不要新建工具",
      context: baseContext,
    });

    expect(output.routedTask.flow).toBe("existing_capability");
    expect(output.decision.shouldCreateTool).toBe(false);
    expect(output.analysis.capabilitySufficiency.status).toBe("sufficient");
  });
});

