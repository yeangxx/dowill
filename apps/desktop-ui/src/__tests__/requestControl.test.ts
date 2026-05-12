import { describe, expect, it } from "vitest";
import { createRequestControlPlane } from "../request-control";
import type { RequestContext, BackendTaskPreview } from "../request-control";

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

function backendPreview(
  overrides: Partial<BackendTaskPreview>,
): BackendTaskPreview {
  return {
    primaryGoal: "understand",
    target: undefined,
    targetKind: undefined,
    constraints: [],
    missingContext: [],
    nextAction: undefined,
    allowDynamicTool: false,
    doneWhen: undefined,
    dynamicToolRegistered: false,
    dynamicToolEnabled: false,
    dynamicToolEligible: false,
    capabilityGap: false,
    needsWebResearch: false,
    needsSkillDraft: false,
    needsToolDraft: false,
    dynamicToolConfigDisabled: false,
    executionGraphTriggered: false,
    executionGraphReasons: [],
    executionGraphStatus: undefined,
    executionGraphCurrentNode: undefined,
    executionGraphNodes: [],
    executionGraphEvidenceCount: 0,
    executionGraphDraftCount: 0,
    executionGraphBlockerCount: 0,
    codeStepRunnerTriggered: false,
    codeStepRunnerReasons: [],
    codeStepRunnerStatus: undefined,
    codeStepRunnerCurrentStage: undefined,
    codeStepRunnerCompletedSteps: 0,
    codeStepRunnerEvidenceCount: 0,
    codeStepRunnerFileChangeCount: 0,
    codeStepRunnerTestResultCount: 0,
    codeStepRunnerContinuationsLeft: 0,
    exposedTools: [],
    hiddenDynamicTools: [],
    unknowns: [],
    ...overrides,
  };
}

const eligibleExtendBackendPreview: BackendTaskPreview = backendPreview({
  primaryGoal: "extend",
  target: "External or currently unavailable capability.",
  targetKind: "external_capability",
  constraints: ["existing_capabilities_first", "dynamic_tool_cold_path"],
  missingContext: [],
  nextAction: "research_capability_gap",
  allowDynamicTool: true,
  doneWhen: "Capability gap is confirmed.",
  dynamicToolRegistered: true,
  dynamicToolEnabled: true,
  dynamicToolEligible: true,
  capabilityGap: true,
  needsWebResearch: false,
  needsSkillDraft: false,
  needsToolDraft: true,
  dynamicToolConfigDisabled: false,
  executionGraphTriggered: true,
  executionGraphReasons: ["real_capability_gap"],
  executionGraphStatus: "Draft",
  executionGraphCurrentNode: undefined,
  executionGraphNodes: ["context_collect:context_collect"],
  executionGraphEvidenceCount: 0,
  executionGraphDraftCount: 0,
  executionGraphBlockerCount: 0,
  codeStepRunnerTriggered: false,
  codeStepRunnerReasons: [],
  codeStepRunnerStatus: undefined,
  codeStepRunnerCurrentStage: undefined,
  codeStepRunnerCompletedSteps: 0,
  codeStepRunnerEvidenceCount: 0,
  codeStepRunnerFileChangeCount: 0,
  codeStepRunnerTestResultCount: 0,
  codeStepRunnerContinuationsLeft: 0,
  exposedTools: ["read_file", "tool_discovery_analysis"],
  hiddenDynamicTools: ["tool_factory_install", "tool_registry_invoke"],
  unknowns: [],
});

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
        backendPreview: eligibleExtendBackendPreview,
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

  it("uses backend extend cold-path preview for video generation requests", () => {
    const output = createRequestControlPlane().process({
      userRequest: "我需要一个科比扣篮的视频，尽可能真实",
      context: {
        ...baseContext,
        backendPreview: backendPreview({
          primaryGoal: "extend",
          target: "video generation",
          targetKind: "external_capability",
          constraints: ["existing_capabilities_first", "dynamic_tool_cold_path"],
          missingContext: [],
          nextAction: "research_capability_gap",
          allowDynamicTool: false,
          doneWhen: "Capability gap is confirmed.",
          dynamicToolRegistered: false,
          dynamicToolEnabled: false,
          dynamicToolEligible: false,
          capabilityGap: true,
          needsWebResearch: true,
          needsSkillDraft: true,
          needsToolDraft: true,
          dynamicToolConfigDisabled: true,
          executionGraphTriggered: true,
          executionGraphReasons: ["explicit_artifact_request", "draft_blocker_or_replan_branch"],
          executionGraphStatus: "Draft",
          executionGraphCurrentNode: undefined,
          executionGraphNodes: [
            "ContextCollect:context_collect",
            "CapabilityCheck:capability_check",
            "WebResearch:web_research",
          ],
          executionGraphEvidenceCount: 0,
          executionGraphDraftCount: 0,
          executionGraphBlockerCount: 0,
          codeStepRunnerTriggered: false,
          codeStepRunnerReasons: [],
          codeStepRunnerStatus: undefined,
          codeStepRunnerCurrentStage: undefined,
          codeStepRunnerCompletedSteps: 0,
          codeStepRunnerEvidenceCount: 0,
          codeStepRunnerFileChangeCount: 0,
          codeStepRunnerTestResultCount: 0,
          codeStepRunnerContinuationsLeft: 0,
          exposedTools: ["web_search"],
          hiddenDynamicTools: [],
          unknowns: [],
        }),
        activeFilePath: undefined,
      },
    });

    expect(output.routedTask.flow).toBe("existing_capability");
    expect(output.decision.shouldReuseExistingCapability).toBe(true);
    expect(output.decision.shouldCreateTool).toBe(false);
    expect(output.decision.audit.vetoes.some((veto) => veto.flow === "discussion")).toBe(true);
  });

  it("uses backend task contract to block dynamic tool creation for code modification", () => {
    const output = createRequestControlPlane().process({
      userRequest:
        "闇€瑕佸緢澶氭枃浠跺拰澶氭鎼滅储鎵嶈兘淇杩欎釜 bug锛屼笉瑕佸洜涓哄鏉傚氨鍒涘缓宸ュ叿",
      context: {
        ...baseContext,
        backendPreview: backendPreview({
          primaryGoal: "modify",
          target: "Code or test artifact.",
          targetKind: "code",
          constraints: ["existing_capabilities_first", "dynamic_tool_cold_path"],
          missingContext: [],
          nextAction: "modify_workspace",
          allowDynamicTool: false,
          doneWhen: "The requested change is applied.",
          dynamicToolRegistered: true,
          dynamicToolEnabled: true,
          dynamicToolEligible: false,
          exposedTools: ["read_file", "search_code", "apply_patch"],
          hiddenDynamicTools: [
            "tool_discovery_analysis",
            "tool_factory_install",
            "tool_registry_invoke",
          ],
          unknowns: [],
        }),
      },
    });

    expect(output.routedTask.flow).toBe("code_edit");
    expect(output.decision.shouldCreateTool).toBe(false);
    expect(output.decision.toolCreationDecision.rejectionReasons.join(" ")).toContain(
      "Backend task contract disallows dynamic tool creation",
    );
  });

  it("keeps analysis requests out of dynamic creation when backend disallows it", () => {
    const output = createRequestControlPlane().process({
      userRequest: "鍙垎鏋愪负浠€涔堝け璐ワ紝涓嶈鏀逛唬鐮佷篃涓嶈鍒涘缓宸ュ叿",
      context: {
        ...baseContext,
        backendPreview: backendPreview({
          primaryGoal: "understand",
          target: "Current project.",
          targetKind: "project",
          constraints: [
            "no_modification",
            "existing_capabilities_first",
            "dynamic_tool_cold_path",
          ],
          missingContext: [],
          nextAction: "diagnose",
          allowDynamicTool: false,
          doneWhen: "A diagnosis is provided without modification.",
          dynamicToolRegistered: true,
          dynamicToolEnabled: true,
          dynamicToolEligible: false,
          exposedTools: ["read_file", "search_code"],
          hiddenDynamicTools: ["tool_factory_install"],
          unknowns: [],
        }),
      },
    });

    expect(output.routedTask.flow).not.toBe("dynamic_tool_creation");
    expect(output.decision.shouldCreateTool).toBe(false);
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
