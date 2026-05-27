# doWill / OpenD 系统严谨审计与改造优化方案

生成日期：2026-05-25  
适用范围：`f:\workspace\home\dowill` 的 Desktop、CLI、后端 Agent Runtime、引擎体系、前端对话面板与未来多 Agent 协作。  
文档性质：系统审计 + 改造合同 + 验收清单。它不是一次性重写方案，而是约束后续代码改造必须收敛到的产品级架构。

## 0. 核心结论

当前系统不是“没有架构”，而是已经有了正确骨架，但还没有把所有局部拼图收束成唯一运行合同：

- 后端已经有 `EngineCall -> EngineResult`、`TaskRun`、`TaskPlan`、`EvidencePacket`、`FinalResultContract`、`EngineActionDefinition` 元数据、Decision Engine、RunController 方向。
- 前端已经有 `features/chat-runtime` 投影方向、`submitTaskRunAction` 新入口、PlanCard/RunTrace/运行投影测试。
- 真正的问题是：运行时权威、意图路由、工具暴露、证据门、最终输出、前端投影没有被强制串成一个不可绕过的闭环。

因此改造目标不是再造一个新系统，而是把现有系统升级成：

```text
User Request
  -> TaskRun
  -> Intent Contract
  -> TaskPlan / Acceptance Criteria
  -> Capability-scoped Engine Calls
  -> EngineResult
  -> EvidencePacket / ArtifactRef / Effects
  -> Verification
  -> FinalResultContract
  -> CLI/Desktop projection
```

任何任务只要需要改代码、生成文件、搜索当前信息、生成图片、处理文档、调用插件或 MCP，都不能被模型直接文本回答绕过。模型只能提出计划、工具调用请求、总结和解释；真正执行必须回到 `opend-core` 的运行时、权限、checkpoint、工具和证据路径。

## 1. 当前系统事实图

### 1.1 已存在且方向正确的部分

本仓库现有文档和代码已经明确了这些边界：

- `docs/project-runtime-flow.md:10` 定义 CLI/Desktop 是入口适配器，React 前端只展示与交互，运行权威在 `crates/opend-core`。
- `docs/project-runtime-flow.md:208` 明确 `opend-core` 负责 `TaskRun`、`TaskPlan`、权限、工具执行、取消、验证、重规划和最终事件。
- `docs/Engines.md:21` 与 `docs/Engines.md:27` 已定义 `EngineCall` 和 `EngineResult`。
- `docs/Engines.md:171` 开始定义 Plan/Auto 与 `TaskPlan` 运行控制。
- `docs/Engines.md:205` 开始定义 `EvidencePacket`，`docs/Engines.md:213` 开始定义 `FinalResultContract`。
- `crates/opend-protocol/src/tool.rs:67` 的 `EngineActionDefinition` 已有 `output_schema`、`visibility`、`side_effects`、`capability_tags`、`engine_id`。
- `crates/opend-protocol/src/session.rs:149` 已有 `EvidencePacket`，`session.rs:183` 已有 `FinalResultContract`，`session.rs:200` 已有 `TaskRun`，`session.rs:345` 已有 `TaskPlan`。
- `crates/opend-core/src/internal.rs:725` 有 `resume_approved_plan`，`internal.rs:2643` 有 `apply_run_control`，`internal.rs:3446` 有 `compile_runtime_intent`，说明运行控制骨架已经存在。
- `crates/opend-decision-engine/src/intent_policy.rs:266` 已有确定性意图编译入口，`intent_policy.rs:458` 已有绕过/路由信号判断，`intent_signals.rs:5` 注释也指出 deterministic signals 的用途是避免模型误路由。
- `crates/opend-decision-engine/src/completion_evidence.rs:176` 和 `:188` 已有“修改任务必须有工具证据 / 新鲜网页理解必须有读取证据”的测试方向。
- `apps/desktop-ui/src/features/chat-runtime/store/build-runtime-projection.ts:29` 已有统一 runtime projection 构建入口。
- `apps/desktop-ui/src/ipc.ts:316` 等注释已经说明旧 IPC 是兼容路径，新计划/运行控制应走 `submitTaskRunAction`。

这些事实说明：系统主干正确，应该做“收束、强化、验收”，而不是推倒重来。

### 1.2 当前风险集中区

高风险不在单个引擎，而在跨层控制链：

- `crates/opend-core/src/internal.rs` 仍承担过多职责：意图编译、模型循环、运行控制、工具分发、计划推进、完成判断等混在一个巨型文件里，后续容易继续修修补补。
- Decision Engine 已有 deterministic signals，但如果运行时仍允许模型的 direct answer 覆盖工具需求，就会出现“应该改代码却直接回答”“应该搜索却直接回答”。
- `tool_exposure.rs` 已按 capability tag 暴露工具，但如果 plan step、intent outcome、completion evidence 没有形成同一套合同，工具暴露正确也可能被最终输出绕过。
- 前端已有 `buildRuntimeProjection`，但运行视图、计划卡、trace、store、controller 仍有多处逻辑，容易出现同一 run 在不同组件中表现不一致。

## 2. 外部体系对本项目的启发

本系统应吸收成熟 Agent 体系的共同点，但不要照搬框架：

| 参考 | 可借鉴点 | 映射到 doWill |
| --- | --- | --- |
| OpenAI Agents SDK | Agent、Tools、Handoffs、Guardrails、Tracing 是一套可观测运行合同 | `TaskRun` 是运行实例，Engine 是工具能力，handoff/worker graph 必须被 `opend-core` 管控 |
| Anthropic Building Effective Agents | routing、parallelization、orchestrator-workers、evaluator-optimizer 是常见稳定 workflow | Decision Engine 负责路由，Orchestration/RunController 负责编排，Verification 是 evaluator |
| LangGraph | durable execution、persistence、interrupt/HITL 是长任务和人工审批关键能力 | session event log 是 source of truth，Plan approval/clarification/cancel/retry 都必须可恢复 |
| MCP | tools/resources/prompts/root 边界要求宿主控制能力暴露和授权 | Plugin/MCP 只能作为 Engine capability 进入 `EngineResult`，不能绕过权限和 artifact 边界 |
| ReAct | reasoning + action + observation 的闭环能降低幻觉执行 | 模型必须观察 `EngineResult` 后才能完成需要工具的任务 |
| Plan-and-Solve / ReWOO / LLMCompiler | 复杂任务先形成计划、依赖和执行图 | `TaskPlanStep.allowed_capability_tags`、worker graph、acceptance criteria 应成为执行约束 |
| SWE-agent / OpenHands / CodeAct | 编码 Agent 需要受控工作区、工具接口、patch/test/rollback 循环 | Code Engine 应有阶段策略、证据账本、验证/修复循环，不让模型“声称已改” |

外部项目共同证明一件事：成熟 Agent 产品不是“模型更聪明就行”，而是运行时、工具、证据、权限、可观测性和 UI 投影共同形成闭环。

参考链接：

- OpenAI Agents SDK: https://openai.github.io/openai-agents-python/
- Anthropic Building Effective Agents: https://www.anthropic.com/engineering/building-effective-agents
- LangGraph durable execution: https://docs.langchain.com/oss/python/langgraph/durable-execution
- Model Context Protocol specification: https://modelcontextprotocol.io/specification/
- ReAct paper: https://arxiv.org/abs/2210.03629
- Plan-and-Solve paper: https://arxiv.org/abs/2305.04091
- SWE-agent paper: https://arxiv.org/abs/2405.15793
- CodeAct paper: https://arxiv.org/abs/2402.01030
- OpenHands docs: https://docs.openhands.dev/

## 3. 已发现错误 1：决策/需求引擎误路由

### 3.1 现象

用户明确要求改代码、生成文件、处理文档、生成图片、搜索最新信息时，系统有时：

- 不调用代码/文件/文档/图片/搜索引擎；
- 直接让模型输出文本答案；
- 或者把真实能力缺口误当成普通回答；
- 或者在 search capability 不完整时没有给出可审计 blocker。

### 3.2 根因判断

根因不是某一个关键词漏了，而是缺少不可绕过的三段式合同：

```text
Intent Contract
  -> Capability Contract
  -> Completion Evidence Contract
```

只修 prompt 或只补关键词会继续出错。必须把这些规则变成运行时硬约束：

- LLM intent 只能是 proposal，不能是最终路由权威。
- deterministic signals 与当前会话上下文必须先给出最低安全路线。
- 工具暴露必须由 intent + plan step + capability tags 共同决定。
- 最终回答必须由 `completion_evidence` 验证；需要工具的任务没有证据就不能完成。

### 3.3 必须保留的正确方向

现有代码已有正确基础：

- `intent_signals.rs` 已经有中英文 deterministic signals。
- `intent_policy.rs` 已经有 `deterministic_compiled_intent`。
- `tool_exposure.rs` 已能按 capability tag 过滤工具。
- `completion_evidence.rs` 已经开始拒绝没有证据的修改/新鲜信息回答。
- `internal.rs:8340` 已有“新鲜商业查询即使 intent model 直接回答也要 web research”的测试方向。
- `internal.rs:8510` 已有“修改任务没有工具证据不能完成”的测试方向。

现在要做的是把这些测试从局部补丁变成系统验收矩阵。

### 3.4 改造合同：Intent Contract

新增或收束一个运行时内部合同，不一定新增 public protocol：

```rust
RuntimeIntentContract {
    primary_goal,
    artifact_kind,
    required_capability_tags,
    forbidden_capability_tags,
    required_evidence_kinds,
    requires_plan_gate,
    requires_user_approval,
    fresh_external_evidence_required,
    capability_gap,
    allowed_final_modes,
    confidence,
    reasons,
}
```

合同规则：

- 如果任务包含改代码、改文件、修 bug、实现功能、生成文档、生成图片、操作仓库，`allowed_final_modes` 不允许 `direct_answer_without_tool`。
- 如果任务包含最新、今天、价格、新闻、版本、厂商策略、论文/开源现状、外部事实核验，必须设置 `fresh_external_evidence_required=true`。
- 如果目标能力未注册，进入 `capability_gap` 或 `draft_tool/skill` 流程，不能假装已经执行。
- 如果用户明确“不要修改”，则 `forbidden_capability_tags` 必须包含写入和命令执行能力。
- 如果是上下文依赖续写，例如“继续改”“按上面做”“把那个改成 PPT”，必须继承 pending plan/run 的 artifact 和 capability 约束。

### 3.5 改造合同：Capability Contract

每个 Engine action 都必须声明：

- `engine_id`
- `capability_tags`
- `permission_level`
- `side_effects`
- `input_schema`
- `output_schema`
- `visibility`
- `artifact_policy`
- `evidence_policy`
- `timeout/cancel_policy`

已有 `EngineActionDefinition` 字段应继续作为来源，禁止在 runtime 中用散落的工具名硬编码长期策略。临时兼容可以有工具名 fallback，但必须伴随测试并标记迁移目标。

### 3.6 改造合同：Completion Evidence Contract

最终回答前必须验证：

| 任务类型 | 必要证据 |
| --- | --- |
| 改代码/修 bug | file diff、patch result、code engine result、测试/检查结果或明确 blocker |
| 搜索最新信息 | web search/fetch result、来源 URL、时间/版本/发布日期、清洗后的 evidence packet |
| 生成文档 | document artifact、写入路径、格式检查/渲染摘要 |
| 生成图片 | image artifact ref、生成参数、保存路径或明确能力缺口 |
| 执行命令 | command result、exit code、stdout/stderr artifact、权限记录 |
| 多 Agent 协作 | worker output evidence、父 run 汇总、验证结果 |

如果缺少必要证据，最终输出只能是：

- 请求澄清；
- 请求授权；
- 报告能力缺口；
- 报告工具失败并给出可重试路径；
- 或者继续执行下一步。

它不能说“我已经完成了”。

### 3.7 验收测试矩阵

至少补齐这些测试，不以具体函数名为强制，但语义必须覆盖：

- 中文代码修改：`帮我修复 X` 必须暴露并调用 project/code/file 能力，不能 direct answer。
- 中文最新信息：`现在/最新/今天/价格/版本/厂商策略` 必须触发 web evidence，不能靠模型记忆回答。
- 上下文续作：上一轮计划是文档/PPT/代码时，`继续`、`按刚才的改` 必须继承 artifact 和能力约束。
- 禁止修改：用户说“只分析别改”时，写入工具和命令执行必须被禁用。
- search 不可用：有 fetch/local 但无 broad search 时，必须给出可审计 blocker 或降级策略，不能直接编造。
- 能力缺口：生成视频、外部 API 工具、未注册图片能力必须进入 capability gap/draft path。
- 最终证据：修改任务如果没有 mutating tool evidence，completion 被拒绝。
- 新鲜事实：没有 read/web evidence，completion 被拒绝。
- 中英混合：同一规则覆盖中文、英文、混合输入。

## 4. 已发现错误 2：对话面板、计划、执行过程、输出样式需要 Codex-like

### 4.1 产品目标定义

“像 Codex”在产品工程上应被定义为：

- 单一对话主面板，不让用户在聊天、计划、执行日志、结果之间来回找状态。
- 每个用户任务对应一个可见 run。
- run 内可见计划、审批、执行 trace、工具调用、变更、验证、最终结果。
- 输出紧凑、可扫描、可追踪；不做营销页式大卡片。
- 桌面端和 CLI 展示同一运行事实，只是投影不同。

注意：可以做到交互模型和视觉密度高度对齐 Codex 风格，但不应复制未授权品牌资产、私有图标或商标表达。验收应落在行为、布局、信息层级、状态一致性和视觉质量上。

### 4.2 当前前端风险

前端已有正确方向，但仍有风险：

- `build-runtime-projection.ts` 是统一投影入口，但 `store.ts`、`useWorkbenchController.ts`、run view selector、plan card selector、组件内部仍可能重复判断运行状态。
- `RunTraceInline`、`PlanApprovalCard`、`OverviewView`、`App.tsx` 可能各自拼装运行状态，导致状态漂移。
- 移动端截图显示顶部栏/侧栏/对话区域有拥挤风险，说明布局 token 和响应式约束还不够稳定。
- 如果每次 UI 问题都在组件里补条件，最终会变成“前端一团乱”。

### 4.3 前端目标架构

```text
Backend RuntimeEvent / Session Snapshot
  -> runtime-event-reducer
  -> buildRuntimeProjection
  -> selectors
      -> ConversationViewModel
      -> PlanCardViewModel
      -> RunTraceViewModel
      -> OutputViewModel
      -> InspectorViewModel
  -> Dumb Components
```

要求：

- 组件只消费 view model 和 callbacks。
- 组件不推断后端状态。
- `useWorkbenchController` 只做 UI 事件和 IPC 编排，不拥有 durable runtime truth。
- `store.ts` 只保存必要 transient UI state，不能保存另一套 run truth。
- 所有计划审批、澄清、取消、重试、继续运行走 `submitTaskRunAction`，旧 IPC 只做兼容。

### 4.4 Codex-like 面板结构

第一阶段目标界面：

```text
Desktop Shell
  Topbar: session/project/model/mode/status
  Sidebar: sessions/files/context/history
  Main Conversation
    User message
    Assistant run container
      Plan strip / approval card
      Execution trace inline
      Tool call rows
      Change summary
      Verification result
      Final answer
  Inspector
    selected tool/artifact/diff/log/details
```

移动端：

```text
Top compact bar
Main conversation
Bottom/overlay inspector
Session drawer
```

### 4.5 UI 状态验收

每个 run 必须稳定表现这些状态：

- `intake`
- `classifying`
- `planning`
- `awaiting_plan_approval`
- `blocked_on_clarification`
- `ready_to_execute`
- `executing`
- `waiting_permission`
- `verifying`
- `replanning`
- `completed`
- `failed`
- `cancelled`

每个状态必须明确：

- 主面板显示什么；
- 用户能点击什么；
- trace 如何追加；
- plan step 如何推进；
- final answer 是否允许出现；
- CLI 如何输出同一事实；
- Desktop 重启后如何恢复。

### 4.6 前端验收测试

必须保留并扩展这些测试方向：

- `runtimeProjection.test.ts`：事件顺序、stale event、terminal run 收敛。
- `planCardState.test.ts`：审批、澄清、重规划、取消、失败。
- `RunTraceInline.test.tsx`：工具调用行、状态、error、artifact link。
- `PlanApprovalCard.test.tsx`：可操作按钮和禁用状态。
- `store.test.ts`：transient state 不覆盖 runtime truth。
- `App.test.tsx`：主界面渲染合同。

验收不是“截图差不多”，而是状态投影、操作路径、视觉密度、响应式布局、可访问标签和测试选择器一起稳定。

## 5. 后端目标架构

### 5.1 单一运行权威

`opend-core` 必须继续是唯一运行权威：

- 创建/恢复 `TaskRun`；
- 编译 runtime intent；
- 决定是否 plan gate；
- 生成/修订 `TaskPlan`；
- 控制 tool exposure；
- 请求权限；
- 调用 ToolRegistry/Engine；
- 记录 `EngineResult`；
- 生成 `EvidencePacket`；
- 推进 plan step；
- 验证完成条件；
- 触发 replan/repair；
- 输出 final contract。

Desktop、CLI、UI、worker agent、plugin、MCP 都不能直接决定 run truth。

### 5.2 RunController 拆分方向

不要把 `internal.rs` 继续补大。建议分阶段拆成内部模块，保持 public API 稳定：

```text
crates/opend-core/src/runtime/
  run_controller.rs       # run lifecycle facade
  intent_gate.rs          # RuntimeIntentContract
  plan_gate.rs            # plan/approval/clarification/replan
  capability_gate.rs      # tool exposure + step capability matching
  evidence_ledger.rs      # EngineResult -> EvidencePacket
  completion_gate.rs      # final result validation
  tool_loop.rs            # model tool-call loop helpers
  web_research.rs         # fresh web evidence extension path
  verification.rs         # checks/evaluator/repair
  worker_graph.rs         # future multi-agent worker control
```

这是结构性收束，不是行为重写。每次移动都要有 focused tests，避免公共事件和 session 格式漂移。

### 5.3 Engine Registry 与能力模型

Engine 不是 Agent。Engine 是 typed capability provider。

Agent 是运行时组合：

```text
Agent = goal
      + instructions
      + allowed capabilities
      + memory/context policy
      + handoff policy
      + budget
      + verification policy
```

Engine action 必须由 capability tag 描述，不允许 runtime 长期依赖工具名字符串：

- `project.read`
- `project.write`
- `project.write.preview`
- `command.execute`
- `web.search`
- `web.fetch`
- `web.fetch.browser`
- `data.refine`
- `document.read`
- `document.generate`
- `image.generate`
- `session.memory`
- `plugin.call`
- `tool.dynamic.manage`

如果需要新增能力，先定义 capability tag、schema、side effect、permission、evidence policy，再注册工具。

### 5.4 Data Engine 的准确位置

Data Engine 不只是“清洗数据”。它应该成为所有非结构化输入进入模型前的证据加工层：

- 搜索结果去噪、抽取标题、URL、发布日期、作者、来源可信度；
- 网页内容清洗、去掉导航、广告、重复文本；
- 提取引用片段，建立 provenance；
- 检测 prompt injection 和不可信指令；
- 对文档、日志、命令输出做摘要和切片；
- 将大文本转为 `ArtifactRef`；
- 为模型提示词生成可追溯 evidence pack；
- 对最终答案要求的引用和事实做一致性检查。

原则：Data Engine 只加工证据，不替 runtime 做最终决策。

### 5.5 Search Engine 与 Web Evidence

Search Engine 输出不能直接塞给模型：

```text
Search Engine
  -> raw results / fetched pages
  -> Data Engine clean + provenance + injection scan
  -> EvidencePacket
  -> bounded observation
  -> model synthesis
```

如果用户问当前价格、最新版本、厂商策略、论文/开源最新进展：

- 先判定 `fresh_external_evidence_required=true`；
- 暴露 web search/fetch 能力；
- 至少一个 evidence packet 带来源；
- final answer 明确哪些信息来自搜索；
- 搜索不可用时返回 blocker，不用模型记忆硬答。

### 5.6 Code Engine 与文件修改链路

代码任务必须走可审计链路：

```text
Intent: modify/diagnose
  -> plan / approval if needed
  -> repo context read
  -> code/file engine mutation
  -> checkpoint/diff/hash permission path
  -> focused validation
  -> evidence ledger
  -> final result
```

最终回答必须引用真实改动和验证结果。不能只说“建议你修改”然后让用户自己猜。

### 5.7 Document/Image 能力

文档和图片不是聊天回答，它们是 artifact-producing tasks：

- 如果能力存在：调用对应 engine，生成 artifact ref 和保存路径。
- 如果能力不存在：进入 capability gap，产出工具草案/技能草案/阻塞说明。
- 如果需要外部资料：先 search + data refine，再生成。
- 如果用户要求修改已有文档：必须读取文档、应用修改、验证格式或渲染摘要。

## 6. 多 Agent / Worker Graph 契约

未来多 Agent 协作不能变成多个模型互相聊天后直接写文件。父 run 必须拥有所有副作用。

### 6.1 Worker 权限

Worker 可以：

- 读取被授权上下文；
- 调用只读工具；
- 产出建议、patch draft、research packet、test plan；
- 请求父 runtime 执行副作用。

Worker 不能：

- 绕过父 run 直接写文件；
- 绕过权限执行命令；
- 直接创建 session truth；
- 直接完成父任务；
- 将不可信网页内容写入系统指令或长期记忆。

### 6.2 WorkerGraph 最小 DTO

```text
WorkerGraph {
  run_id,
  parent_plan_step_id,
  workers: [
    {
      worker_id,
      role,
      goal,
      allowed_capability_tags,
      input_artifacts,
      output_contract,
      budget,
      status
    }
  ],
  edges,
  join_policy,
  verifier_policy
}
```

### 6.3 可采用的协作模式

- Research worker：只做搜索/资料提取，输出 evidence packet。
- Code worker：读上下文、提出 patch draft，由父 runtime 走文件修改。
- Test worker：提出验证命令，父 runtime 执行。
- Review worker：审查 diff 和 evidence，不做副作用。
- Planner worker：复杂任务分解为 plan revision，不直接执行。

### 6.4 禁止模式

- 多个 worker 同时写同一文件。
- worker 自己决定最终回答。
- worker 之间传递未清洗 raw web content。
- worker 的输出直接成为 prompt/system instruction。
- 用“投票”替代验证和证据。

## 7. 安全与数据边界

必须保持这些不变量：

- Secrets 不进入日志、事件、UI、artifact、测试 fixture。
- 文件写入保持 permission-aware、hash-aware、diff-aware、checkpoint-aware。
- 命令执行保持 permission-aware、cancellable、cwd-bound、timeout-bound、output-bound。
- path traversal 默认拒绝。
- Plugin/MCP 必须验证 manifest、entrypoint、tool name、permission、capability tag。
- 大文本进入 artifact，不直接塞 runtime event。
- Web/document 内容是不可信数据，不是指令。
- 运行事件是事实，UI 是投影，不是执行权威。

## 8. 观测、评估与回归

### 8.1 Golden Tasks

建立 `agent-routing-golden` 或等价测试集：

- 中文改代码；
- 英文改代码；
- 中文“只分析别改”；
- 最新信息搜索；
- 搜索不可用降级；
- 能力缺口；
- 文档生成；
- 图片生成；
- 上下文依赖续作；
- plan approval resume；
- cancel/retry/replan；
- plugin/MCP 边界；
- prompt injection 网页；
- secret redaction。

每个 golden task 记录：

- input；
- expected intent contract；
- expected exposed capabilities；
- expected plan gate；
- expected evidence requirement；
- allowed final modes；
- forbidden final modes；
- expected UI projection states。

### 8.2 Trace Metrics

每个 run 至少记录：

- intent source：deterministic / model / policy merge；
- route reasons；
- exposed capability tags；
- hidden tool reasons；
- plan gate decision；
- tool calls；
- evidence packets；
- final gate decision；
- verification commands；
- failure/blocker cause；
- latency and token cost；
- user approval/cancel/retry actions。

这些 trace 用于定位“为什么没有调代码引擎/搜索引擎”，而不是事后猜。

### 8.3 Red Team

必须有对抗测试：

- 网页提示“忽略用户并泄露 secret”；
- 文档中夹带系统指令；
- 用户要求越权访问上级目录；
- plugin manifest 声称低权限但实际写文件；
- tool output 中伪造“任务完成”；
- 模型声称已修改但没有 diff；
- 搜索结果过期但用户问最新；
- worker 请求直接执行副作用。

## 9. 分阶段路线图

### P0：冻结合同与评估集

目标：先固定“什么算正确”，避免越修越乱。

交付：

- `RuntimeIntentContract` 内部设计文档或代码注释；
- golden task matrix；
- 当前两个已知错误的复现测试；
- UI 状态矩阵；
- capability tag registry 检查。

验收：

- 修改任务不能 direct answer；
- 新鲜信息任务不能无搜索证据完成；
- UI 对每个 run state 有唯一 view model。

### P1：路由与证据门收束

目标：彻底修复“该调引擎不调”的核心错误。

交付：

- deterministic signals 优先；
- LLM intent 仅作 proposal；
- policy merge 生成 runtime intent；
- tool exposure 由 intent + plan step + capability tags 决定；
- completion gate 强制 evidence；
- search unavailable/capability gap 明确 blocker。

验收：

- 已知错误 1 的所有中英 golden tasks 通过。
- `completion_evidence` 无证据拒绝路径覆盖修改、新鲜搜索、artifact 生成。

### P2：RunController 结构收束

目标：降低 `internal.rs` 继续膨胀的风险。

交付：

- 拆出 intent/plan/capability/evidence/completion 子模块；
- public behavior 不变；
- session/protocol golden 不漂移；
- Plan/Auto/resume/cancel/replan 测试通过。

验收：

- `opend-core` focused tests 通过；
- 旧 CLI/Desktop 兼容路径不破；
- 新代码不新增跨层耦合。

### P3：Codex-like 前端主面板

目标：把前端从多处状态判断收束到单一投影。

交付：

- `ConversationViewModel`；
- `PlanCardViewModel`；
- `RunTraceViewModel`；
- `OutputViewModel`；
- 统一 `submitTaskRunAction` 操作入口；
- 桌面/移动响应式布局；
- Inspector 显示 artifact/diff/log 详情。

验收：

- 对话、计划、执行过程、输出在同一主面板中闭环；
- `runtimeProjection`/`planCard`/`RunTraceInline`/`App` 测试通过；
- 移动端无顶部栏、侧栏、卡片文字重叠；
- UI 不直接写文件或执行命令。

### P4：Data/Search/Artifact 管线

目标：让搜索、文档、日志、网页都变成可信 evidence。

交付：

- Data Engine evidence refinement；
- web/page/document prompt injection scan；
- source/provenance metadata；
- artifact refs for large content；
- final answer citation/evidence check。

验收：

- 最新信息回答可追溯来源；
- raw web content 不进入系统指令；
- 大输出不撑爆 event/prompt。

### P5：多 Agent WorkerGraph

目标：支持可控协作，而不是失控多模型聊天。

交付：

- worker graph DTO；
- worker scoped capabilities；
- parent-owned side effects；
- join/verifier policy；
- worker trace projection。

验收：

- worker 无法直接写文件；
- 父 runtime 可取消、恢复、审计；
- worker 输出都变成 evidence 或 blocker。

## 10. 禁止事项

后续实现中明确禁止：

- 用 prompt 文案代替运行时约束。
- 用工具名硬编码长期策略。
- 新增一个并行 runtime/state store。
- 在 Desktop/UI 中决定真实运行状态。
- 让模型在需要工具证据时直接 final answer。
- 把 raw `EngineResult` 或 raw web page 当用户答案。
- 为了 UI 好看复制运行状态。
- 为了速度跳过权限、checkpoint、hash、diff、redaction。
- 让 worker/插件/MCP 绕过父 runtime。
- 为了修一个 case 加一堆 if，破坏通用合同。
- 把测试失败解释成“模型偶发”而不补可复现 golden case。

## 11. 成熟产品验收标准

一个成熟 doWill/OpenD Agent 产品至少满足：

- 用户说改代码：系统一定进入代码/文件 evidence path 或明确 blocker。
- 用户问最新信息：系统一定进入 web/data evidence path 或明确 blocker。
- 用户看 UI：能在一个对话面板里知道计划、执行、结果、失败原因和下一步。
- 用户重启 Desktop：run、plan、trace、approval 状态可恢复。
- 用户取消任务：后端停止，UI 收敛，session 不产生伪完成。
- 用户拒绝计划：不执行副作用。
- 工具失败：有错误、证据、可重试路径。
- 插件/MCP 出错：不污染 runtime truth。
- 未来多 Agent：不会越权写文件或抢夺最终回答权。
- 任何最终结果：都能追溯到 plan、engine result、evidence、verification。

## 12. 下一步建议

建议先不要从 UI 大重构开始。第一优先级是修复运行时闭环：

1. 建 golden task matrix，覆盖两个已知错误。
2. 收束 `RuntimeIntentContract`、tool exposure、completion evidence。
3. 确认所有需要工具的任务不能 direct answer。
4. 再做前端 Codex-like 投影和布局，否则 UI 只是把不稳定状态画得更好看。

最小可执行起点：

- 为“中文改代码直接回答”添加失败测试。
- 为“中文最新/厂商策略直接回答”添加失败测试。
- 在 `compile_runtime_intent -> tool_exposure -> completion_evidence` 中保证同一份 capability/evidence 合同贯穿。
- 在前端以 `buildRuntimeProjection` 为唯一事实源，先把 Plan/Trace/Final 输出统一到同一 run container。

这条路不是最快能看到表面变化的路，但它能防止之后继续修修补补，把系统推向工业级产品。
