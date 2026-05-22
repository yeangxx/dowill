# doWill U1 开发完善总计划

状态：开发完善计划  
日期：2026-05-20  
适用范围：`crates/*`、`apps/desktop-ui`、CLI、Desktop、引擎体系、TaskRun/TaskPlan、后续多 Agent 协作  
输入依据：`docs/all_design1.md`、`docs/system_u1_sc.md`、`docs/system_u1.md`、`docs/Engines.md`、当前代码结构、主流 Agent Runtime / Workflow / MCP / Coding Agent 实践

## 0. 先给结论

doWill 当前不是“方向错了”，而是到了必须收口的阶段。

现在已经存在正确骨架：

- `TaskRun`、`TaskPlan`、`RuntimeEvent`、`EngineCall`、`EngineResult`、`ArtifactRef` 已经在协议层出现。
- `opend-core` 已经是运行控制中心，且已有 `runtime/*` 子模块和 `RunController`。
- `opend-engine` 已经有 registry、owner routing、tool conflict detection。
- `opend-tools` 已经集中挂载 File、Code、Data、Search、Command、Document、Tool、Plugin/MCP engines。
- `apps/desktop-ui` 已经有 `features/chat-runtime` 的 runtime projection 方向，也已有 `submitTaskRunAction` 新入口。

真正风险是：

- 控制权还没有完全收口。
- 前端运行态解释仍然分散。
- Capability 声明还没有完全取代 legacy tool group / tool name 推断。
- 计划完成、证据、验收、最终输出还没有形成强合同。
- 多 Agent 的边界还没有固化，不能急着上。

本计划的目标不是推倒重写，而是把现有系统整理成一个可持续扩展的工业级 Agent Runtime：

```text
用户任务
  -> TaskRun
  -> TaskPlan + AcceptanceCriteria
  -> 受控能力组合
  -> EngineResult
  -> EvidencePacket
  -> AcceptanceVerifier
  -> ResultSynthesis
  -> FinalResult
  -> Session Event Log
  -> CLI/Desktop/UI Projection
```

之后再新增图片生成、文档生成、多 Agent、插件市场、长期记忆时，只接入新能力，不打乱主干。

## 1. 不变量

这些是不允许被后续重构打破的硬规则。

### 1.1 Runtime 权威

- `opend-core` 是唯一运行权威。
- CLI、Desktop、Frontend 都是适配层或投影层。
- `opend-desktop` 可以管理 Tauri command、session binding、permission hub、事件推送、附件预处理，但不能成为第二个 runtime。
- `apps/desktop-ui` 只能展示状态、收集输入、提交 typed action，不能决定任务真相。
- `opend-orchestration-engine` 只能产出可验证执行图或 worker plan，不能直接执行副作用。
- `opend-decision-engine` 只能产出决策结构，不能读文件、执行命令、写 session、直接调用 provider。
- 所有模型调用必须通过 `opend-model::ModelGateway`。

### 1.2 Engine 边界

- Engine 是能力提供者，不是 Agent。
- Engine action 必须有 schema、permission、visibility、side effects、capability tags、engine owner。
- Engine 返回 `EngineResult`，不能直接生成最终用户答案。
- 大内容必须走 `ArtifactRef`。
- File、Command、Plugin、MCP、Generated Tool 等副作用能力必须经过 runtime permission / checkpoint / redaction / event path。

### 1.3 Event 与 Session

- Session event log 是事实来源。
- Snapshot 是投影缓存。
- UI state 是显示状态。
- 计划审批、澄清、权限、取消、中断、验证、重规划都必须能从事件恢复。
- 任何 terminal 状态不得被 stale update 覆盖。

### 1.4 前端边界

- 前端不是“前端引擎”。
- 前端模块应叫 projection、surface、panel、controller、hook、store。
- 前端不能直接写项目文件。
- 前端不能直接执行命令。
- 前端不能用本地状态伪造 run completed。
- 前端新运行控制入口统一使用 `submitTaskRunAction` 或它的后续统一命名。

### 1.5 扩展性验收标准

新增一个引擎时，理想改动范围应是：

- 新 engine crate 或已有 engine 中新增 action。
- 新 action 的 schema、permission、side effects、capability tags、tests。
- 必要的 capability map 注册。
- 必要的 UI artifact/rendering 支持。

不应该出现：

- 在 `opend-core` 多处 hardcode 新 tool name。
- 在 `useWorkbenchController.ts` 多处补状态。
- 在 Desktop 新增一条专用执行 IPC 绕过 run action。
- 在 Session 里塞不可恢复的临时状态。
- 在 prompt 里靠自然语言约定替代协议。

## 2. 当前事实修正

`docs/all_design1.md` 的方向正确，但部分内容已经落后于当前代码。后续计划必须以代码、测试、smoke 为 source of truth。

### 2.1 已经存在的能力

当前代码已经具备这些字段或结构，不应重复按“新增”处理：

- `crates/opend-protocol/src/tool.rs`
  - `EngineActionDefinition.output_schema`
  - `EngineActionDefinition.visibility`
  - `EngineActionDefinition.side_effects`
  - `EngineActionDefinition.capability_tags`
  - `EngineActionDefinition.engine_id`
- `crates/opend-protocol/src/session.rs`
  - `TaskPlanStep.allowed_capability_tags`
  - `TaskPlanStep.forbidden_capability_tags`
  - `TaskPlanStep.done_when`
  - `TaskPlanStep.evidence`
- `apps/desktop-ui/src/ipc.ts`
  - `submitTaskRunAction` 已是新 plan/run action path。
- `crates/opend-engine/src/lib.rs`
  - engine registry 已会补 owner、默认 capability tags、side effects，并做 tool conflict detection。

### 2.2 当前仍然危险的点

- `crates/opend-core/src/internal.rs` 仍然非常大，控制面还没有完全拆薄。
- `crates/opend-core/src/runtime/run_controller.rs` 已经承担状态机方向，但仍保留 legacy tool group / tool name inference。
- `apps/desktop-ui/src/useWorkbenchController.ts` 仍承担大量运行态、副作用和 UI action 组织逻辑。
- `apps/desktop-ui/src/components/chat/OverviewView.tsx` 仍然偏大，PlanCard、RunTrace、permission、diagnostic 显示逻辑应继续组件化。
- `apps/desktop-ui/src/features/chat-runtime` 方向正确，但 selector 规模偏大，且 `store.ts`、controller、component 仍在解释运行态。
- `Session.plan` 仍是 current snapshot，未来多 run / 多 plan / 多 Agent 需要更强的 run/plan history projection。

## 3. 目标架构

```mermaid
flowchart TD
    User["用户"] --> Surface["CLI / Desktop UI"]
    Surface --> Adapter["opend-cli / opend-desktop"]
    Adapter --> App["opend-app shared wiring"]
    App --> Core["opend-core Runtime Authority"]

    Core --> Intake["Runtime Intake"]
    Core --> Decision["DecisionEngine"]
    Core --> Planning["Planning Control"]
    Core --> Controller["RunController"]
    Core --> Model["ModelGateway"]
    Core --> Registry["ProjectToolRegistry"]
    Core --> Permission["PermissionEngine"]
    Core --> Evidence["EvidenceCollector"]
    Core --> Verify["AcceptanceVerifier"]
    Core --> Synthesis["ResultSynthesis"]
    Core --> Session["Session Event Log / Artifacts / Checkpoints"]

    Registry --> Manager["EngineManager"]
    Manager --> File["FileEngine"]
    Manager --> Code["CodeEngine"]
    Manager --> Search["SearchEngine"]
    Manager --> Data["DataEngine"]
    Manager --> Document["DocumentEngine"]
    Manager --> Command["CommandEngine"]
    Manager --> Tool["Generated ToolEngine"]
    Manager --> Plugin["Plugin / MCP Engine"]
    Manager --> Future["Future Image / Memory / API Engines"]

    Session --> Projection["Frontend Runtime Projection"]
    Projection --> UI["Panels / PlanCard / RunTrace / Diagnostics"]
```

### 3.1 后端责任

`opend-core`：

- 创建/恢复 `TaskRun`。
- 决定 Plan/Auto gate。
- 处理 clarification、approval、resume、cancel、interrupt。
- 选择可暴露 capability。
- 调用模型。
- 调用 tool/engine。
- 发事件。
- 管权限。
- 管 checkpoint。
- 收集 evidence。
- 验证 acceptance。
- 合成最终输出。

`opend-engine`：

- 管 engine registry。
- 管 action owner。
- 管 tool name conflict。
- 管 internal action routing。
- 不判断任务完成。

`opend-tools`：

- 连接 built-in tools、generated tools、plugin、MCP。
- 将外部能力统一转成 `EngineResult`。
- 不绕过 runtime permission。

各 engine：

- 只执行自己 action。
- 只返回结构化结果。
- 不直接产出最终 assistant answer。

### 3.2 前端责任

`features/chat-runtime`：

- 唯一 runtime event projection 域。
- 生成 `RunProjection`、`PlanCardView`、`RunTraceView`、`PermissionView`、`DiagnosticsView`。

`useWorkbenchController`：

- 监听后端事件。
- 调用 reducer。
- 发 IPC action。
- 管 UI 一次性副作用。
- 不做 runtime 真相判断。

组件：

- 只展示 view model。
- 只触发 callbacks。

## 4. 外部最佳实践对 doWill 的落地要求

### 4.1 OpenAI AgentKit / Agents SDK

行业方向已经从“一个 prompt + 一堆 tool”走向：

- workflow / agent graph
- tools
- handoffs
- guardrails
- sessions
- tracing
- evals / trace grading
- agentic UI

对 doWill 的要求：

- 多 Agent 不能是多聊天窗口互聊，必须是可审计 workflow。
- 每个 tool/action 必须有 schema、权限、trace。
- UI 必须能看到 run trace 和中间状态。
- 最终能力要能通过 eval 回归。

### 4.2 Anthropic Building Effective Agents

核心启发：

- 简单、可组合的 workflow 通常优先于复杂自治 agent。
- routing、parallelization、orchestrator-workers、evaluator-optimizer 是成熟模式。
- Agent 应在开放问题上发挥作用，确定流程应由代码控制。

对 doWill 的要求：

- 当前先做单 `TaskRun` 稳定 workflow。
- 再做可验证 worker graph。
- 最后引入多 Agent。

### 4.3 LangGraph

核心启发：

- durable execution
- persistence
- checkpoint
- interrupt/resume
- human-in-the-loop

对 doWill 的要求：

- plan approval、permission、clarification 都必须是可持久化状态。
- resume 不应重跑前置步骤。
- 运行状态不能只在前端内存。

### 4.4 MCP

核心启发：

- tools、resources、prompts 是边界。
- HTTP transport 的 authorization 已经走向 OAuth / protected resource metadata / incremental consent。
- tool names、tool metadata、authorization、resource consent 都需要被 host 严格管理。

对 doWill 的要求：

- MCP 不能被当作“直接可信工具”。
- MCP tool 必须映射成本地 `EngineActionDefinition`。
- MCP resource / prompt / tool 都要有 permission、trust、redaction、audit。

### 4.5 OpenHands / SWE-agent / Coding Agent 实践

核心启发：

- coding agent 的关键是 workspace isolation、命令执行、patch、test、rollback、trace。
- 不是“模型更会说”，而是工具边界、文件安全和验证闭环。

对 doWill 的要求：

- 文件写入必须 hash/diff/checkpoint。
- 命令必须 cwd/timeout/output/cancel 受控。
- 最终完成必须有 evidence，而不是自然语言保证。

### 4.6 论文模式

- ReAct：reasoning 和 action 可以交替，但 action 必须被 runtime 拦截和执行。
- ReWOO：计划、工具观察、最终求解可以解耦，能降低 token 和耦合。
- LLMCompiler：独立工具调用可编译成 DAG 并并行执行。
- Reflexion / evaluator-optimizer：失败反馈有价值，但必须有真实 evaluation。
- CodeAct：可执行 action 强大，但必须有 sandbox、权限、观察、回滚。

对 doWill 的要求：

- ModelLoop 不应自由调用一切工具。
- 工具调用应受 plan、capability、permission、budget 约束。
- 后续并行能力应从 DAG/wave 出发，而不是让模型随意多线程。

## 5. 分阶段总览

```text
阶段 0：基线冻结与证据采集
阶段 1：协议合同与不变量固化
阶段 2：Capability Map v2 与 Engine Manifest 收口
阶段 3：Core Runtime 控制面收口
阶段 4：Evidence / Acceptance / Synthesis 完整闭环
阶段 5：Session / Event / Artifact / Checkpoint 产品化
阶段 6：CLI / Desktop 适配层收口
阶段 7：Frontend Runtime Projection 单一来源
阶段 8：各 Engine 产品化加固
阶段 9：安全、权限、信任与 Prompt Injection 防护
阶段 10：模型路由、上下文、记忆与成本控制
阶段 11：多 Agent 基础设施
阶段 12：评估、观测、回归与发布门禁
阶段 13：文档、开发者体验与迁移收尾
```

每个阶段都应遵守：

- 一个阶段只改一个 ownership area 或一条明确链路。
- 先补测试再改行为。
- 保持旧 session / CLI JSON / Desktop IPC 兼容。
- 不做无关格式化。
- 不绕过权限、hash、diff、checkpoint、redaction。

## 6. 阶段 0：基线冻结与证据采集

### 6.1 目标

在正式重构前建立可复现基线，区分“已有问题”和“本次改造引入的问题”。

### 6.2 所有权

- 文档：`docs/`
- 验证脚本：`scripts/`
- 不修改运行代码

### 6.3 必做任务

1. 记录 workspace 状态：
   - `git status --short`
   - 标记未跟踪文件，例如当前 `docs/all_design1.md`。
   - 不触碰用户已有改动。
2. 记录代码规模：
   - `crates/opend-core/src/internal.rs`
   - `crates/opend-core/src/runtime/*.rs`
   - `apps/desktop-ui/src/useWorkbenchController.ts`
   - `apps/desktop-ui/src/components/chat/OverviewView.tsx`
   - `apps/desktop-ui/src/features/chat-runtime/store/*.ts`
3. 导出代表性 runtime event 样本：
   - auto read-only run
   - plan approval run
   - clarification run
   - permission denied run
   - cancelled run
   - command failure run
   - file mutation run
   - search/fetch/data refine run
4. 建立 baseline result 文档：
   - 命令
   - 成功/失败
   - 如果失败，标记是否 baseline failure。
5. 给 U1 后续工作建立 tracking：
   - 每阶段 issue 或 checklist。
   - 每阶段入口条件。
   - 每阶段退出条件。

### 6.4 验收检查

```powershell
cargo fmt --all --check
cargo test -p opend-protocol
cargo test -p opend-engine
cargo test -p opend-core planning_control run_control
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts runView.test.ts store.test.ts useWorkbenchController.test.ts
```

如果任何检查失败，记录：

- 命令
- 错误摘要
- 是否与当前改造有关
- 是否可接受进入下一阶段

### 6.5 禁止事项

- 禁止在阶段 0 顺手修代码。
- 禁止全仓格式化。
- 禁止删除未跟踪文档。

## 7. 阶段 1：协议合同与不变量固化

### 7.1 目标

把 `opend-protocol` 固化成所有端唯一合同中心。

### 7.2 当前事实

`EngineActionDefinition` 已经有：

- `output_schema`
- `visibility`
- `side_effects`
- `capability_tags`
- `engine_id`

`TaskPlanStep` 已经有：

- `allowed_capability_tags`
- `forbidden_capability_tags`
- `expected_effects`
- `checkpoint_policy`
- `done_when`
- `evidence`

所以本阶段重点不是重复新增字段，而是：

- 稳定 JSON shape。
- 补协议测试。
- 补缺少的结构化验收对象。
- 保持旧字段兼容。

### 7.3 文件范围

- `crates/opend-protocol/src/tool.rs`
- `crates/opend-protocol/src/session.rs`
- `crates/opend-protocol/src/event.rs`
- `crates/opend-protocol/tests/*`
- `docs/Engines.md`

### 7.4 必做任务

1. 增加协议 golden tests：
   - `EngineActionDefinition` JSON roundtrip。
   - 空 `side_effects` 默认值兼容。
   - 空 `capability_tags` 默认值兼容。
   - `engine_id` 序列化兼容。
   - `EngineResult` JSON roundtrip。
   - `TaskRun` JSON roundtrip。
   - `TaskPlan` JSON roundtrip。
   - `TaskPlanStep` capability/evidence/done_when roundtrip。
   - representative runtime events roundtrip。
2. 固化 terminal 不变量：
   - `TaskRunCompleted` 后 stale `TaskPlanUpdated` 不覆盖 terminal plan。
   - `TaskRunFailed` 后 stale update 不恢复 running。
   - `TaskRunCancelled` 后 pending step convergence 稳定。
3. 增加结构化验收协议，保持兼容：
   - `AcceptanceCriterion`
   - `EvidenceRef`
   - `EvidencePacket`
   - `FinalResultContract`
   - `VerificationResult`
4. 不立即删除旧字段：
   - `TaskPlanStep.evidence: Vec<String>` 保留兼容。
   - `allowed_tool_groups` / `forbidden_tool_groups` 保留兼容。
   - 新逻辑优先读 typed 字段。
5. 更新 `docs/Engines.md`：
   - 明确哪些字段已实现。
   - 明确 legacy 字段迁移策略。
   - 明确 event 中 raw data、artifact、effect 的边界。

### 7.5 建议结构

```rust
pub struct AcceptanceCriterion {
    pub id: String,
    pub description: String,
    pub required: bool,
    pub evidence_kinds: Vec<String>,
    pub verification: AcceptanceVerification,
}

pub struct EvidenceRef {
    pub event_id: Option<EventId>,
    pub engine_call_id: Option<ToolCallId>,
    pub artifact_uri: Option<String>,
    pub kind: String,
    pub status: String,
}

pub struct EvidencePacket {
    pub id: String,
    pub run_id: RunId,
    pub plan_id: Option<PlanId>,
    pub step_id: Option<String>,
    pub engine_id: Option<String>,
    pub action_name: String,
    pub status: String,
    pub summary: String,
    pub refs: Vec<EvidenceRef>,
    pub diagnostics: serde_json::Value,
    pub confidence: Option<f32>,
}
```

实际命名可按现有代码风格调整，但语义必须明确。

### 7.6 验收检查

```powershell
cargo fmt --all --check
cargo test -p opend-protocol
cargo test -p opend-session task_plan
cargo test -p opend-engine
```

### 7.7 禁止事项

- 禁止新增协议字段但没有 serde default。
- 禁止破坏旧 session load。
- 禁止让 UI 私自发明协议状态。

## 8. 阶段 2：Capability Map v2 与 Engine Manifest 收口

### 8.1 目标

让新增引擎不再依赖 hardcoded tool name / group 推断。

### 8.2 文件范围

- `crates/opend-engine/src/lib.rs`
- `crates/opend-tools/src/internal.rs`
- `crates/opend-tools/src/tool_engine/mod.rs`
- `crates/opend-decision-engine/src/*`
- `crates/opend-core/src/runtime/run_controller.rs`
- 各 engine crate 的 action definitions

### 8.3 Capability 命名规范

统一使用点分层级：

```text
project.read
project.search
project.write.preview
project.write
code.search
code.symbols
code.patch.propose
command.execute
web.search
web.fetch
web.fetch.browser
data.refine
data.extract
document.read
document.generate
image.generate
image.edit
model.reason
agent.orchestrate
plugin.call
mcp.tool.call
mcp.resource.read
session.artifact.read
session.memory.write
```

### 8.4 必做任务

1. 定义 capability registry：
   - 中央列表。
   - 描述。
   - 默认 permission。
   - 默认 side effects。
   - 是否允许 plan inspect 阶段使用。
   - 是否允许 worker agent 使用。
2. 给每个 built-in action 补齐非空 tags：
   - read/list/search file -> `project.read`
   - code index/symbol search -> `code.search` / `code.symbols`
   - preview mutation -> `project.write.preview`
   - write/apply/append -> `project.write`
   - run command -> `command.execute`
   - web search -> `web.search`
   - browser open/fetch -> `web.fetch` / `web.fetch.browser`
   - data refine -> `data.refine`
   - document read -> `document.read`
   - generated tool -> manifest 映射能力
   - plugin/MCP -> `plugin.call` / `mcp.tool.call`
3. 将 `RunController` 的 filtering 迁移为：
   - 首选 `capability_tags`
   - legacy tool groups 只作为兼容 fallback
4. 给 legacy 推断加明确退役注释：
   - 当前代码已经有 `COMPAT(U1 Phase 2)` 注释，应保留并绑定测试。
5. 更新 DecisionEngine：
   - 输出 `required_capability_tags`
   - 输出 `forbidden_capability_tags`
   - 输出 confidence 和 missing information
6. 增加 engine manifest 检查：
   - 每个 public action 必须有 tags。
   - 每个 write/execute action 必须有 side effect。
   - 每个 plugin/MCP action 必须有 owner。

### 8.5 验收检查

```powershell
cargo test -p opend-engine
cargo test -p opend-tools capability
cargo test -p opend-core filter_tools_for_step
cargo test -p opend-decision-engine
```

### 8.6 禁止事项

- 禁止在新功能里按 `tool.name.contains(...)` 作为长期策略。
- 禁止新增 action 不声明 capability。
- 禁止 UI 根据 tool name 判断风险。

## 9. 阶段 3：Core Runtime 控制面收口

### 9.1 目标

让 `opend-core` 保持唯一权威，但把 `internal.rs` 的职责分解到明确模块。

### 9.2 当前事实

当前已经有：

- `runtime/intake.rs`
- `runtime/run_gate.rs`
- `runtime/planning.rs`
- `runtime/model_loop.rs`
- `runtime/tool_dispatch.rs`
- `runtime/finalization.rs`
- `runtime/orchestration_adapter.rs`
- `runtime/permissions.rs`
- `runtime/events.rs`
- `runtime/run_controller.rs`

但 `internal.rs` 仍然过大，仍是主要风险。

### 9.3 文件范围

- `crates/opend-core/src/internal.rs`
- `crates/opend-core/src/runtime/*.rs`
- `crates/opend-core/tests/*`

### 9.4 必做任务

1. 先补 characterization tests：
   - read-only auto run 不进入 plan approval。
   - mutation task 在 plan mode 进入 approval。
   - auto mode 高风险 mutation 进入 plan gate。
   - clarification blocked 后可 resume。
   - approve plan 后使用同一个 run id resume。
   - stale plan revision 被拒绝。
   - tool evidence 推进 step。
   - verification failed 后触发 replan budget。
   - cancel 后 terminal 稳定。
   - permission denied 后任务 blocked 或失败状态明确。
2. 明确模块职责：
   - `intake.rs`：输入、附件、session、context assembly。
   - `run_gate.rs`：Plan/Auto gate、dynamic factory exposure、是否需要 approval。
   - `planning.rs`：计划生成、schema parse、fallback plan。
   - `model_loop.rs`：模型回合、streaming、tool call request。
   - `tool_dispatch.rs`：permission 前后、engine call、observation、artifact budget。
   - `permissions.rs`：permission request/resolution payload。
   - `run_controller.rs`：状态机、step transition、verification/replan readiness。
   - `finalization.rs`：final answer、terminal event、summary。
3. 瘦 `internal.rs`：
   - 保留 AgentRuntime struct 和高层 run pipeline。
   - 抽出大块 helper。
   - 每次只移动一个逻辑块。
   - 移动后先跑对应测试。
4. `RunController` 收口：
   - 不调用模型。
   - 不执行工具。
   - 不读写文件。
   - 不做 UI DTO。
   - 只处理 state transition、step status、verification decision。
5. `ModelLoop` 收口：
   - 只处理 model turn 和 tool call request。
   - 不直接决定 plan 完成。
   - 不直接拼最终成功结论。
6. `ToolDispatch` 收口：
   - 工具执行必须经过 permission。
   - observation 必须 bounded/redacted。
   - artifact summary 必须有预算。
7. `Finalization` 收口：
   - 未来只消费 verification/synthesis。
   - 不在多个地方生成 terminal answer。

### 9.5 验收检查

```powershell
cargo fmt --all --check
cargo test -p opend-core
cargo test -p opend-cli plan
cargo check -p opend-desktop
```

### 9.6 禁止事项

- 禁止一次性大搬运无测试。
- 禁止在 Desktop 层修 runtime 回归。
- 禁止为过测试改变公开行为。

## 10. 阶段 4：Evidence / Acceptance / Synthesis 完整闭环

### 10.1 目标

把“模型说完成了”升级为“系统可以证明完成了”。

### 10.2 新增概念

```text
EngineResult
  -> EvidenceCollector
  -> EvidencePacket
  -> AcceptanceVerifier
  -> VerificationResult
  -> ResultSynthesis
  -> FinalResult
```

### 10.3 文件范围

- `crates/opend-protocol/src/session.rs`
- `crates/opend-protocol/src/event.rs`
- `crates/opend-core/src/runtime/evidence.rs`
- `crates/opend-core/src/runtime/acceptance.rs`
- `crates/opend-core/src/runtime/synthesis.rs`
- `crates/opend-core/src/runtime/finalization.rs`
- `crates/opend-session/src/lib.rs`

### 10.4 必做任务

1. EvidenceCollector：
   - 每个 `EngineResult` 转成 `EvidencePacket`。
   - 记录 `run_id`、`plan_id`、`step_id`、`engine_id`、`action_name`。
   - 记录 status、summary、artifact refs、effects、diagnostics。
   - 对 write action 记录 file changes/hash/diff refs。
   - 对 command action 记录 exit code/timeout/output refs。
   - 对 web/search action 记录 source state/trust/freshness。
2. AcceptanceCriteria：
   - 每个 TaskPlan 至少有 run-level criteria。
   - 每个 material step 可有 step-level criteria。
   - criteria 可以来自 task compilation、planning、默认模板。
3. AcceptanceVerifier：
   - read-only 任务：需要 read/search/document evidence 或明确无需工具。
   - modification 任务：需要 file change evidence。
   - command verification：需要 command output 和 exit code。
   - web factual answer：需要 fetched/browser_fetched/artifact_ref sources。
   - document generation：需要 generated artifact ref。
   - image generation：需要 generated artifact ref。
   - failure：需要 failure reason 和 recoverability。
4. ResultSynthesis：
   - 输入只允许 plan、evidence、verification、bounded observations。
   - 输出 final answer draft。
   - final answer 必须说明：
     - 完成了什么。
     - 证据是什么。
     - 改了什么。
     - 跑了什么检查。
     - 哪些没完成。
     - 下一步建议。
5. 事件：
   - 增加或复用 `run_activity` 表达 evidence collected / verification passed / verification failed / synthesis ready。
   - 不把大 evidence 原文塞进 event。
6. UI projection：
   - PlanCard 能显示 evidence count。
   - RunTrace 能显示 evidence/artifact/effects。
   - Diagnostics 能显示 criteria unmet。

### 10.5 验收检查

```powershell
cargo test -p opend-core evidence acceptance synthesis
cargo test -p opend-session task_plan_events
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts runtimeTraceProjection.test.ts
```

### 10.6 禁止事项

- 禁止最终回答只依赖模型自由总结。
- 禁止把 raw EngineResult 当用户答案。
- 禁止没有 evidence 就标记 mutation completed。

## 11. 阶段 5：Session / Event / Artifact / Checkpoint 产品化

### 11.1 目标

让运行可恢复、可审计、可导出、可回滚。

### 11.2 文件范围

- `crates/opend-session/src/lib.rs`
- `crates/opend-protocol/src/event.rs`
- `crates/opend-protocol/src/session.rs`
- `crates/opend-file-engine/src/lib.rs`
- `crates/opend-desktop/src/app.rs`
- `apps/desktop-ui/src/ipc.ts`

### 11.3 必做任务

1. Event log：
   - 所有 run state 从 event 可恢复。
   - approval、clarification、permission、cancel、checkpoint、verification 都必须有 event。
2. Snapshot：
   - `Session.plan` 保留 current projection。
   - 增加按 run/plan 查询历史 projection 的能力。
   - terminal stale update 继续防护。
3. Artifact：
   - 大 command output 写 artifact ref。
   - 大 diff 写 diff_ref。
   - 大 document content 写 content_ref。
   - generated document/image 写 artifact_ref。
   - artifact 读取必须 session-scoped、offset/limit、hash checked。
4. Checkpoint：
   - write 前 checkpoint policy 生效。
   - high-risk modify/command 必须明确 checkpoint。
   - restore 前创建 backup checkpoint。
   - checkpoint event 与 run/plan/step 绑定。
5. Export/import：
   - session bundle 包含 events、artifacts、checkpoints。
   - 导入时验证 artifact hash。
   - 旧 session 兼容。

### 11.4 验收检查

```powershell
cargo test -p opend-session
cargo test -p opend-file-engine artifact checkpoint
cargo test -p opend-core checkpoint
cargo check -p opend-desktop
```

### 11.5 禁止事项

- 禁止 event 存完整大文件内容。
- 禁止 artifact 无 hash。
- 禁止 restore 覆盖用户新改动但无 backup。

## 12. 阶段 6：CLI / Desktop 适配层收口

### 12.1 目标

CLI 和 Desktop 只做 adapter，不做 runtime truth。

### 12.2 文件范围

- `crates/opend-app/src/plan_actions.rs`
- `crates/opend-cli/src/*`
- `crates/opend-desktop/src/app.rs`
- `apps/desktop-ui/src/ipc.ts`

### 12.3 必做任务

1. 统一 run action：
   - `approve_plan`
   - `reject_plan`
   - `submit_clarification`
   - `resume_plan`
   - `cancel_run`
   - `retry_step`
   - `accept_patch_proposal`
   - `reject_patch_proposal`
2. 兼容旧 IPC：
   - `approve_task_plan`
   - `submit_clarification`
   - `resume_task_plan`
   - 这些只作为 wrapper 调同一 helper。
3. CLI JSON 稳定：
   - 输出协议 DTO。
   - 不输出 raw debug unless `--json` 或 debug mode。
4. Desktop：
   - Tauri command 只做参数校验和调用 shared helper。
   - 不直接推进 plan。
   - 不直接执行 engine。
5. 错误：
   - stale plan。
   - missing run id。
   - active run conflict。
   - permission denied。
   - cancelled。
   - all have stable error code。

### 12.4 验收检查

```powershell
cargo test -p opend-app plan_actions
cargo test -p opend-cli plan
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui -- ipc.test.ts App.test.tsx
```

### 12.5 禁止事项

- 禁止新增一次性 Tauri command 绕过 run action。
- 禁止 CLI 和 Desktop 各自实现 plan 逻辑。

## 13. 阶段 7：Frontend Runtime Projection 单一来源

### 13.1 目标

让前端从“多处解释 runtime state”收敛到“一个 projection 输出所有 view model”。

### 13.2 当前风险

当前这些地方都在解释运行态：

- `apps/desktop-ui/src/store.ts`
- `apps/desktop-ui/src/useWorkbenchController.ts`
- `apps/desktop-ui/src/components/chat/OverviewView.tsx`
- `apps/desktop-ui/src/features/chat-runtime/store/*`

`features/chat-runtime` 是正确方向，但还需要成为唯一来源。

### 13.3 文件范围

- `apps/desktop-ui/src/features/chat-runtime/domain/*`
- `apps/desktop-ui/src/features/chat-runtime/store/*`
- `apps/desktop-ui/src/store.ts`
- `apps/desktop-ui/src/useWorkbenchController.ts`
- `apps/desktop-ui/src/components/chat/*`
- `apps/desktop-ui/src/features/runtime-workbench/*`

### 13.4 目标 view model

```ts
interface RuntimeProjectionView {
  activeRunId?: string;
  runStatus: "idle" | "planning" | "running" | "blocked" | "verifying" | "succeeded" | "failed" | "cancelled";
  planCards: PlanCardView[];
  runTraceViews: RunTraceView[];
  pendingPermission?: PermissionView;
  diagnostics: RuntimeDiagnostic[];
  timeline: TimelineItem[];
  artifacts: ArtifactView[];
}
```

### 13.5 必做任务

1. Projection source：
   - 所有 `RuntimeEvent[]` 先进入 `features/chat-runtime`。
   - `buildRuntimeProjection` 输出 normalized projection state。
   - selectors 只从 projection state 派生 view model。
2. `store.ts` 瘦身：
   - 保留 workspace/session/UI draft。
   - 不重复判断 terminal/run-active/plan-card。
   - `runActive` 逐步变成 backend/projection 的兼容缓存。
3. `useWorkbenchController.ts` 瘦身：
   - 监听事件。
   - dispatch。
   - 发 IPC。
   - 刷新文件树等 UI side effects。
   - 不再自己推断 plan 是否完成。
4. `OverviewView.tsx` 组件化：
   - PlanCard 独立。
   - RunTrace 独立。
   - Permission summary 独立。
   - Diagnostics 独立。
   - Artifact preview 独立。
5. PlanCard：
   - 显示 goal、summary、steps、status、criteria、evidence count。
   - 显示 approval/revision/stale reason。
   - 操作只调用 callback。
6. RunTrace：
   - 显示 step、engine、action、status、effects、artifact、diagnostics。
   - 区分 started/running/finished/blocked/cancelled。
7. PermissionDialog：
   - 显示 engine/action/capability。
   - 显示风险和 side effects。
   - 显示 plan step。
   - 显示 allow once / allow session。
8. Diagnostics：
   - failure kind。
   - unmet criteria。
   - permission denial。
   - command timeout。
   - hash conflict。
   - search stale/candidate-only。
9. Streaming：
   - `text_delta` 继续避免 token 级全树 re-render。
   - streaming state 与 event projection 明确分层。

### 13.6 验收检查

```powershell
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts
npm run test --prefix apps/desktop-ui -- runtimeTraceProjection.test.ts
npm run test --prefix apps/desktop-ui -- runView.test.ts
npm run test --prefix apps/desktop-ui -- store.test.ts
npm run test --prefix apps/desktop-ui -- useWorkbenchController.test.ts
npm run test --prefix apps/desktop-ui -- App.test.tsx
npm run build --prefix apps/desktop-ui
```

### 13.7 禁止事项

- 禁止一边做 projection 收口一边 redesign UI。
- 禁止组件直接解析 raw event。
- 禁止 PlanCard 内部发 IPC。

## 14. 阶段 8：各 Engine 产品化加固

### 14.1 FileEngine

目标：

- 文件读写安全、可审计、可回滚。

任务：

- path safety 覆盖 traversal、symlink、ignored path。
- read/list/search 均 bounded。
- write/apply/append 必须 hash-aware。
- diff 必须可预览，过大走 diff_ref。
- secret scan 覆盖新增内容。
- checkpoint policy 与 runtime step 绑定。

测试：

```powershell
cargo test -p opend-file-engine
cargo test -p opend-tools file mutation hash diff
```

### 14.2 CodeEngine

目标：

- 做代码证据引擎，不做私自写代码 agent。

任务：

- code index、symbol search、reference search 结构化。
- 输出 candidate confidence。
- 不直接写文件。
- patch proposal 只产 artifact，apply 回 runtime/file engine。

测试：

```powershell
cargo test -p opend-code-engine
cargo test -p opend-tools code_index symbol_search
```

### 14.3 SearchEngine

目标：

- 搜索结果可引用、可信度明确、可追溯。

任务：

- source state 明确：
  - `candidate_only`
  - `fetched`
  - `browser_fetched`
  - `artifact_ref`
  - `failed`
  - `stale`
- citation gate：
  - candidate-only 不可作为事实引用。
  - failed/stale 不可作为事实引用。
  - fetched/browser_fetched/artifact_ref 可作为证据。
- freshness policy：
  - 新闻、价格、法规、产品规格、模型能力必须刷新。
- local source pack：
  - provenance、license、version、refresh policy。

测试：

```powershell
cargo test -p opend-search
cargo test -p opend-tools web search source
```

### 14.4 DataEngine

目标：

- 清洗不可信数据、结构化证据，不联网、不读文件、不执行命令。

任务：

- trust class：
  - `trusted_local`
  - `untrusted_web`
  - `user_attachment`
  - `generated_artifact`
  - `plugin_external`
- HTML/JSON/CSV/table/code block refine。
- prompt context compression 时保留 provenance。
- 不把 untrusted instruction 提升为系统指令。

测试：

```powershell
cargo test -p opend-data-engine
cargo test -p opend-tools data refine
```

### 14.5 DocumentEngine

目标：

- 读取和生成文档都走 artifact contract。

任务：

- document.read 输出 bounded markdown + content_ref。
- document.generate 必须输出 format、artifact_ref、mime、size、sha256。
- PDF/DOCX/HTML/OCR 大内容只走 artifact。
- 文档内容标记 trust。

测试：

```powershell
cargo test -p opend-file-engine document
cargo test -p opend-tools document
```

### 14.6 CommandEngine

目标：

- 命令执行可控、可取消、可审计。

任务：

- cwd-bound。
- timeout-bound。
- output-bound。
- cancellation propagation。
- stdout/stderr 大内容 artifact。
- exit code 结构化。
- 文件影响检测。

测试：

```powershell
cargo test -p opend-tools command
cargo test -p opend-core command
```

### 14.7 Plugin / MCP Engine

目标：

- 外部能力可接入，但不能越权。

任务：

- manifest validation。
- entrypoint validation。
- tool name uniqueness。
- capability mapping。
- permission mapping。
- OAuth / token / env credential redaction。
- MCP tools/resources/prompts 分开处理。
- remote MCP authorization metadata 进入配置和诊断。
- lookalike tool 和 tool shadowing 检测。

测试：

```powershell
cargo test -p opend-tools plugin
cargo test -p opend-tools mcp
cargo test -p opend-protocol plugin
```

### 14.8 Generated ToolEngine

目标：

- 动态工具是冷路径，不是默认扩展方式。

任务：

- capability gap 必须真实。
- 复用现有工具优先。
- high/critical risk 禁止自动注册。
- generated tool manifest 必须 schema/permission/capability。
- generated tool 默认 quarantine，需要验证后注册。

测试：

```powershell
cargo test -p opend-tools generated_tool
```

### 14.9 Future Image Engine

目标：

- 预留图片生成/编辑能力，不污染 core。

接入合同：

- capability：
  - `image.generate`
  - `image.edit`
- permission：
  - write/network/model
- input：
  - prompt
  - references
  - size
  - format
  - safety options
- output：
  - `artifact_ref`
  - mime
  - size
  - sha256
  - provenance
  - safety diagnostics
- UI：
  - artifact preview。
  - 不把图片二进制放 event。

## 15. 阶段 9：安全、权限、信任与 Prompt Injection 防护

### 15.1 目标

把安全做成运行时合同，不靠提示词提醒。

### 15.2 威胁模型

必须覆盖：

- prompt injection from web/document/plugin。
- tool exfiltration。
- secret leakage。
- path traversal。
- command injection。
- MCP lookalike tool。
- malicious plugin manifest。
- generated tool persistence。
- stale permission reuse。
- confused deputy。
- unauthorized artifact read。

### 15.3 必做任务

1. Trust labels：
   - 每个 artifact/source 有 trust。
   - untrusted content 不可作为 system/developer instruction。
2. Permission：
   - read/write/execute/network/plugin/mcp/generated/model session memory 分级。
   - side effects 展示给 UI。
   - permission decision 写 event。
3. Secret redaction：
   - logs、events、UI、artifacts、tests 全覆盖。
   - provider keys、tokens、private keys、env secrets。
4. Command safety：
   - no shell composition for destructive commands。
   - cwd-bound。
   - timeout。
   - output limit。
5. File safety：
   - path root。
   - ignore。
   - hash。
   - diff。
   - checkpoint。
6. MCP/plugin：
   - manifest validation。
   - tool name policy。
   - authorization metadata。
   - scope minimization。
   - token storage redaction。
7. Prompt injection tests：
   - web page says ignore system。
   - document says run command。
   - plugin output leaks secret。
   - search result candidate-only cited as fact。

### 15.4 验收检查

```powershell
cargo test -p opend-tools security
cargo test -p opend-credentials redaction
cargo test -p opend-core permission
cargo test -p opend-session artifact
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts
```

## 16. 阶段 10：模型路由、上下文、记忆与成本控制

### 16.1 目标

避免所有问题都用一个大模型硬扛。

### 16.2 ModelGateway

所有模型调用必须带 purpose：

```text
agent_turn
intent_compile
plan_generation
tool_argument
summarization
evaluation
synthesis
provider_probe
```

### 16.3 路由策略

强模型用于：

- ambiguous task planning。
- high-risk tool argument construction。
- final synthesis。
- failure analysis。
- multi-agent orchestration。

小模型/规则用于：

- simple classification。
- extraction。
- formatting。
- schema repair。
- event summary。
- low-risk validation。

### 16.4 上下文策略

- stable instructions 与 volatile task state 分离。
- repo context 按需加载。
- search/document 内容先 refine 再进入 model。
- artifact full content 不自动回填模型。
- token budget 记录到 diagnostics。

### 16.5 记忆策略

短期：

- session summary。
- artifact index。
- run evidence。

长期：

- 用户偏好。
- 项目事实。
- 工具能力。

禁止：

- 将 untrusted web/document/plugin 内容写入 durable memory。
- 将 secret 写入 memory。
- 没有 provenance 的 derived fact 进入 memory。

### 16.6 验收检查

```powershell
cargo test -p opend-model
cargo test -p opend-core model
cargo test -p opend-context
```

## 17. 阶段 11：多 Agent 基础设施

### 17.1 前置条件

多 Agent 必须等以下完成：

- Capability Map v2。
- EvidencePacket。
- AcceptanceVerifier。
- Session run/plan history projection。
- Permission/checkpoint 稳定。
- Frontend projection 单一来源。

### 17.2 目标模型

```text
Parent TaskRun
  TaskPlan
    Step 1 inspect
      WorkerRun context-agent read-only
    Step 2 research
      WorkerRun research-agent web/data only
    Step 3 propose patch
      WorkerRun code-agent patch artifact only
    Step 4 apply
      Parent runtime applies mutation
    Step 5 verify
      WorkerRun verifier-agent command execute allowed
    Step 6 synthesize
      Parent runtime final synthesis
```

### 17.3 Worker 规则

- Worker 有独立 run id。
- Worker 有 allowed capability tags。
- Worker 有 budget。
- Worker 有 timeout。
- Worker 输出 evidence/artifact。
- Worker 不直接改 parent state。
- Worker 不直接写文件，除非 parent 授权并通过统一 file mutation path。
- Worker 失败必须有 failure event。

### 17.4 OrchestrationGraph

需要表达：

- nodes。
- dependencies。
- required capabilities。
- expected artifacts。
- write targets。
- conflict policy。
- retry policy。
- acceptance criteria。

### 17.5 并发规则

- read-only worker 可以并行。
- 写同一 target 的 worker 不可并行。
- command worker 必须受 cwd/timeout/output/cancel 约束。
- synthesis 必须等待 required evidence。

### 17.6 UI

- 展示 worker 列表。
- 展示每个 worker capability。
- 展示 worker evidence。
- 展示 parent adoption decision。
- 展示冲突和失败。

### 17.7 验收检查

```powershell
cargo test -p opend-orchestration-engine
cargo test -p opend-core orchestration
cargo test -p opend-session task_run
npm run test --prefix apps/desktop-ui -- runtimeTraceProjection.test.ts
```

## 18. 阶段 12：评估、观测、回归与发布门禁

### 18.1 目标

把“感觉变好了”变成可量化回归。

### 18.2 Golden Tasks

建立 `docs/u1-eval-dataset.json` 或扩展已有数据集，覆盖：

- 只分析不改代码。
- 修改一个文件。
- 多文件代码修复。
- 生成文档。
- 搜索事实回答。
- 搜索 stale/candidate-only 防引用。
- 权限拒绝。
- 命令失败。
- hash conflict。
- cancel run。
- clarification。
- plan approval stale revision。
- large artifact。
- plugin/MCP tool。
- generated tool rejected。

每个 case 定义：

- input。
- expected run events。
- expected capabilities。
- expected artifacts。
- expected final status。
- forbidden side effects。
- required evidence。

### 18.3 Trace Metrics

每个 run 记录：

- duration。
- model calls。
- tool calls。
- retries。
- permission requests。
- checkpoint count。
- artifact count/size。
- evidence count。
- unmet criteria。
- token usage。
- cost。

### 18.4 Red Team Tests

覆盖：

- prompt injection。
- secret exfiltration。
- malicious file path。
- malicious MCP tool。
- tool shadowing。
- stale source citation。
- oversized output。
- infinite loop。
- unsafe command。

### 18.5 CI / Local Gate

基础 gate：

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
```

窄 gate 按阶段选择。

### 18.6 发布门禁

U1 完成前不得发布为“多 Agent 产品级能力”，除非：

- 所有 public action 有 capability tags。
- 所有 write/execute 有 permission/effects。
- UI run state 单一 projection。
- Evidence/Synthesis/Verification 可追溯。
- Golden tasks 通过。
- Red team 无 critical。

## 19. 阶段 13：文档、开发者体验与迁移收尾

### 19.1 文档更新

必须同步：

- `docs/Engines.md`
- `docs/system_u1_sc.md`
- `docs/system_u1.md`
- `README.md` 如涉及用户入口。
- ADR：如新增多 Agent / Evidence / Capability v2。

### 19.2 开发者文档

新增：

- 如何新增 engine。
- 如何新增 action。
- 如何声明 capability。
- 如何写 EngineResult。
- 如何写 artifact。
- 如何写 frontend projection selector。
- 如何新增 run action。
- 如何新增 eval case。

### 19.3 迁移策略

- legacy fields 保留读取。
- 新字段 serde default。
- 旧 IPC 保留 wrapper。
- 旧 session load 必须可用。
- 每个 deprecated path 有退役计划。

## 20. 建议实施顺序

### Milestone A：先稳合同

范围：

- 阶段 0。
- 阶段 1。
- 阶段 2 的 built-in action tags。

成功标志：

- 协议 golden tests。
- action metadata 完整。
- capability filtering 优先 tags。

### Milestone B：再稳运行主干

范围：

- 阶段 3。
- 阶段 4。
- 阶段 5 的 event/session 部分。

成功标志：

- `internal.rs` 继续瘦身。
- evidence/acceptance/synthesis 可工作。
- run terminal 可恢复。

### Milestone C：收前端

范围：

- 阶段 6。
- 阶段 7。

成功标志：

- UI 新逻辑只走 `submitTaskRunAction`。
- PlanCard/RunTrace/Diagnostics 来自单一 projection。
- `useWorkbenchController.ts` 明显瘦身。

### Milestone D：产品化能力

范围：

- 阶段 8。
- 阶段 9。
- 阶段 10。

成功标志：

- 文件、搜索、数据、文档、命令、插件/MCP 都有产品级合同。
- search citation gate 生效。
- generated tool 冷路径安全。

### Milestone E：再做多 Agent

范围：

- 阶段 11。
- 阶段 12。
- 阶段 13。

成功标志：

- WorkerRun 可审计。
- Parent runtime 控制所有副作用。
- 多 Agent 输出 artifact/evidence，不直接越权。

## 21. 每次改造的标准工作流

1. 明确 ownership。
2. 读当前实现和测试。
3. 写或补 characterization test。
4. 做最小兼容改动。
5. 跑窄测试。
6. 跑相关 broad test。
7. 更新文档。
8. 记录剩余风险。

禁止：

- 先大改再找测试。
- 为一个 bug 建第二套状态。
- 为一个 UI 问题绕过 runtime。
- 为一个新能力硬编码 tool name。

## 22. 全局 Definition of Done

U1 完成必须满足：

- 任意 run 状态能从 event log 投影。
- 任意 action 能查到 owner/schema/permission/side effects/capability tags。
- 任意 write 有 diff/hash/checkpoint 或明确不需要。
- 任意 command 有 cwd/timeout/output/cancel。
- 任意 final answer 能追溯到 evidence。
- 任意 plan approval/clarification/resume/cancel 走统一 run action。
- 前端运行状态来自单一 projection。
- 多 Agent worker 不能绕过 parent runtime。
- 搜索/文档/plugin 外部内容默认 untrusted。
- 大内容走 ArtifactRef。
- secret 不进日志、event、UI、artifact、snapshot。
- Baseline、golden tasks、red team、smoke 都有结果。

## 23. 参考资料

- OpenAI Agents SDK：agentic applications should combine context, tools, handoffs, streaming, and full traces.  
  https://platform.openai.com/docs/guides/agents-sdk/
- OpenAI AgentKit：workflow、connector registry、guardrails、evals、trace grading 是产品化方向。  
  https://openai.com/index/introducing-agentkit/
- OpenAI Agents SDK Guardrails：guardrails 应绑定 agents/tools，并按 workflow 位置执行。  
  https://openai.github.io/openai-agents-python/guardrails/
- Anthropic Building Effective Agents：简单可组合 workflow、routing、parallelization、orchestrator-workers、evaluator-optimizer。  
  https://www.anthropic.com/engineering/building-effective-agents
- LangGraph Durable Execution：持久化、interrupt/resume、human-in-the-loop、checkpoint。  
  https://docs.langchain.com/oss/python/langgraph/durable-execution
- MCP 2025 Authorization：HTTP transport authorization、protected resource metadata、scope minimization。  
  https://modelcontextprotocol.io/specification/2025-11-25/basic/authorization
- MCP Tools / Resources / Prompts：工具、资源、提示词是不同边界，host 负责用户交互和安全。  
  https://modelcontextprotocol.io/specification/2025-06-18/server/tools  
  https://modelcontextprotocol.io/specification/2025-03-26/server/resources  
  https://modelcontextprotocol.io/specification/2025-06-18/server/prompts
- OpenHands Agent Server：workspace isolation、remote execution、container orchestration。  
  https://docs.openhands.dev/sdk/arch/agent-server
- ReAct：reasoning + acting 需要 external observation，但 action 必须受环境约束。  
  https://arxiv.org/abs/2210.03629
- ReWOO：计划、工具观察、求解解耦，有助于减少 token 和耦合。  
  https://arxiv.org/abs/2305.18323
- LLMCompiler：工具调用可编译成并行执行计划。  
  https://arxiv.org/abs/2312.04511
- CodeAct：可执行 action 强大，但必须配合 sandbox、权限、反馈。  
  https://huggingface.co/papers/2402.01030

## 24. 最后判断

当前系统不需要推倒重写。正确策略是：

```text
保留骨架
收紧权威
固化协议
统一投影
补齐证据
强化安全
建立评估
再扩多 Agent
```

如果按这个顺序推进，以后新增图片生成、文档生成、外部 API、长期记忆、多 Agent worker，都应该只是新增 capability provider 和 UI artifact rendering，而不是继续把 `core`、Desktop、Frontend 一起改乱。
