# Plan / Auto 模式重构架构方案

状态：设计方案  
适用仓库：doWill / OpenD  
日期：2026-05-17  
范围：运行时、协议、会话、权限、Desktop/CLI/UI 投影、测试与迁移计划  

## 1. 结论先行

当前实现已经有了 `RunMode`、`TaskPlan`、`planning_control`、decision engine、orchestration engine、Desktop plan IPC、前端 request-control 等若干局部拼图，但它们没有形成一个唯一的运行时权威。结果是计划、审批、自动执行、工具暴露、动态能力、UI 路由和桌面预检都在不同层重复判断，审批续跑还依赖自然语言 goal 匹配，容易出现重复消息、错认审批、状态丢失、权限边界不清、UI 与后端判断不一致等问题。

本方案不建议继续在 `planning_control.rs` 或 UI request-control 上修补。目标是把 Plan / Auto 改造成一个工业级 run-control 系统：

- 后端核心唯一权威：`opend-core` 负责完整运行时状态机、计划生成、审批闸门、执行、重规划、验证、收尾。
- 协议显式稳定：`opend-protocol` 定义 `TaskRun`、`TaskPlan v2`、`PlanStep`、`ApprovalRecord`、结构化事件和迁移版本。
- 决策引擎纯函数化：`opend-decision-engine` 只输出意图、风险、能力、工具暴露和触发建议，不执行、不持久化、不做 UI 决策。
- 编排引擎纯规划化：`opend-orchestration-engine` 只负责 DAG / worker graph 的生成、校验和进度模型，不直接越过运行时。
- UI / CLI / Desktop 只做投影与输入：它们展示 plan/run 状态、提交 approve/reject/clarify/cancel，不再自行判断请求应该怎么跑。
- 权限永远独立：Plan/Auto 是运行控制模式，permission mode 是能力授权模式；批准计划不等于批准所有工具调用。

一句话架构目标：

> 每个用户请求进入一个可恢复、可审计、可取消的 `TaskRun`；Plan/Auto 只决定是否先规划、何时等待用户批准，以及何时自动继续；所有真实副作用仍必须通过权限、checkpoint、diff 和工具边界。

## 2. 设计目标

### 2.1 必须达成

1. Plan 模式语义确定：每次用户请求先形成可见计划，计划通过显式审批后才允许进入有副作用执行。
2. Auto 模式语义确定：清晰、低风险、只读或回答类任务可直接执行；写文件、运行命令、动态能力、低置信度、目标不明、公共接口变更等必须自动进入计划/澄清/审批。
3. 审批绑定稳定 ID：审批必须绑定 `run_id`、`plan_id`、`plan_revision`，禁止用自然语言 goal 相等来判断是否已批准。
4. 状态可恢复：中断、重启、取消、Desktop 刷新、CLI 恢复都能从 session/event log 还原当前 run 和 plan。
5. 可审计：每次计划创建、更新、审批、拒绝、重规划、工具调用、权限请求、checkpoint、验证结果都有结构化事件。
6. 权限不降级：计划批准只批准“运行意图和计划”，真实文件写入、命令执行、网络、插件、MCP、git 变更仍经过权限引擎。
7. UI 无运行时权威：前端不再独立分析用户请求是否要 code edit、discussion、capability route；它只展示后端状态并提交用户动作。
8. 测试覆盖公共面：协议 golden、session 迁移、core 状态机、权限路径、Desktop IPC、CLI JSON、UI projection、smoke。

### 2.2 非目标

- 不在本方案中直接修改代码。
- 不把 Plan/Auto 等同于 permission auto/ask/never。
- 不把编排引擎变成第二套运行时。
- 不追求最小 diff；实现阶段允许重构，但必须分阶段、带迁移和测试。
- 不复制任何厂商私有提示词、隐藏协议或未公开实现。

## 3. 当前仓库诊断

### 3.1 已有合理基础

仓库已经具备几个值得保留的方向：

- `docs/Engines.md` 已经提出 engine protocol v2，并明确 `agent.run_mode` 和 `permissions.mode` 是两件事：`auto` 可以执行清晰低风险请求，但在不确定时澄清或规划；`plan` 创建可见 `TaskPlan` 并等待审批。
- `crates/opend-protocol/src/session.rs` 已有 `RunMode { Plan, Auto }`、`Session.plan: Option<TaskPlan>`、`TaskPlanLifecycleStatus`、`TaskPlanStep` 等形状。
- `crates/opend-decision-engine` 已经相对干净：它评估 intent、capability map、tool exposure、execution graph trigger、code step trigger、completion evidence，并声明不执行、不调用模型、不访问文件。
- `crates/opend-orchestration-engine` 已有纯 graph/worker 计划、预算、验证和 evidence 模型，可作为未来 multi-worker 的规划层。
- `crates/opend-core/src/internal.rs` 已经是事实上的 agent loop 所在地，适合作为唯一运行控制权威。

这些方向应该被收束，而不是并行扩散。

### 3.2 主要问题

#### 3.2.1 计划与自动执行的权威分裂

当前至少存在以下判断源：

- `opend-protocol` 的 `RunMode` / `TaskPlan`。
- `opend-core/src/planning_control.rs` 的 `PlanningControlAction`。
- `opend-core/src/internal.rs` 的 `apply_run_control`、model plan、fallback plan、complete plan。
- `opend-core/src/orchestrator.rs` 的旧 `ExecutionPlan`/assist/orchestrator 适配。
- `opend-orchestration-engine` 的 `OrchestrationRuntimeMode` 和 DAG。
- `opend-desktop/src/runtime/orchestrator.rs` 的 `DesktopRunOrchestrator` 空壳预检。
- `apps/desktop-ui/src/request-control/*` 的前端请求分析和路由。

这些模块没有统一成一个状态机，所以同一个用户请求可能被 UI、Desktop、Core、Decision、Orchestration 多次解释。

#### 3.2.2 审批续跑使用自然语言匹配

`planning_control.rs` 里当前有 `approved_plan_for_request(session, user_request)`、`normalize_plan_goal`、`pending_plan_context`、`Latest user clarification before approval` 等字符串拼接/解析逻辑。这类逻辑无法成为生产级审批机制：

- 用户改写一句话可能导致批准失效。
- 两个相似任务可能错认同一个批准。
- plan goal 被模型改写后，审批关系难以证明。
- UI approve 后再把 goal 作为新消息发送，会造成“审批”和“新需求”混淆。

生产级系统必须使用 `run_id + plan_id + revision` 作为审批绑定。

#### 3.2.3 UI 过度参与运行时决策

`apps/desktop-ui/src/request-control` 里已有 code edit、existing capability、discussion、clarification、dynamic tool creation 等前端控制流。这会带来四类问题：

- Desktop UI 与 CLI 行为不一致。
- 前端版本落后时后端安全策略无法兜底。
- UI 测试变成运行时测试，职责不清。
- 权限、checkpoint、session 恢复无法完整覆盖前端判断。

UI 可以做轻量 preview，但不能成为 durable planning authority。

#### 3.2.4 Desktop 后端 orchestrator 是半截抽象

`DesktopRunOrchestrator` 目前更多像预检/附件统计空壳，真实执行仍在 `AgentRuntime::run_agent`。这会让未来代码自然地继续把运行控制拆到 Desktop 层。Desktop 层应只负责 Tauri transport、状态投影、IPC 输入、窗口/通知，不应拥有另一套 run orchestrator。

#### 3.2.5 TaskPlan 太薄

当前 `TaskPlan` 主要包含 mode/status/goal/summary/steps/approval/revision/clarification，适合 UI 初版展示，但不足以驱动生产级执行：

- step 没有稳定 `step_id`。
- 没有 step 类型、风险等级、预期副作用、工具约束、checkpoint 策略。
- 没有 `done_when` / verification / evidence contract。
- 没有 plan 与 run 的强绑定。
- 没有 approval scope。
- 没有 replan 原因、父版本、替代方案。

这导致计划只能“看起来像计划”，不能作为执行与审计的控制平面。

## 4. 外部方案与论文启发

本节只抽取公开方案里对 doWill 有直接价值的原则，不照搬产品细节。

### 4.1 OpenAI Agents / Agents SDK

OpenAI Agents SDK 公开强调 agents、tools、handoffs、guardrails、sessions、tracing 等概念。对本方案的启发是：

- agent 应由工具、指令和运行时组成，工具调用必须经过显式 schema 与运行时路由。
- handoff / multi-agent 是运行时能力，不应散落到 UI。
- guardrails 与 tracing 应是首层能力，而不是异常时补日志。
- session 是连续任务的核心，计划与审批需要可追踪。

参考：

- https://openai.github.io/openai-agents-python/
- https://openai.github.io/openai-agents-python/multi_agent/
- https://cdn.openai.com/business-guides-and-resources/a-practical-guide-to-building-agents.pdf

### 4.2 Anthropic：Building Effective Agents / Claude Code

Anthropic 的公开文章把 agentic systems 区分为 workflow 和 agents，并总结了 prompt chaining、routing、parallelization、orchestrator-workers、evaluator-optimizer 等模式。Claude Code 公开文档则强调 permissions、hooks、MCP、subagents、skills 等运行边界。

对 doWill 的启发：

- 不要一开始就让所有任务都走复杂 agent；低风险任务走简单路径，复杂任务走可解释 workflow。
- orchestrator-workers 适合复杂任务，但必须由一个中心 orchestrator 管控状态和收敛条件。
- evaluator-optimizer 对应 doWill 的验证/重规划循环，必须有上限和可观测事件。
- hooks/permissions/MCP/skills 都是能力边界，不能被 Plan approval 绕开。

参考：

- https://www.anthropic.com/engineering/building-effective-agents
- https://docs.anthropic.com/en/docs/claude-code/overview
- https://docs.anthropic.com/en/docs/claude-code/settings
- https://code.claude.com/docs/en/permissions

### 4.3 LangGraph / durable agent runtime

LangGraph 公开文档强调 durable execution、persistence、human-in-the-loop、interrupts、time travel、memory 等能力。这些正是 Plan/Auto 工业化的核心：

- 长任务不是一次函数调用，而是 durable state machine。
- human approval 是图中的 interrupt / resume，不是另发一条自然语言消息。
- checkpoint/time travel 能让执行、验证、重规划在同一个 run 内可恢复。

参考：

- https://docs.langchain.com/oss/python/langgraph/overview
- https://langchain-ai.github.io/langgraph/

### 4.4 AutoGen / Google ADK / Microsoft Agent Framework

AutoGen 和 Google ADK 都把 agent、tool、workflow、session、termination/human input/callback 等作为运行时概念。Microsoft Agent Framework 的 checkpoint/resume 文档也强调长流程需要显式恢复点。

对 doWill 的启发：

- termination condition 必须被建模，不能依赖模型“觉得做完了”。
- human input 是状态转移，不是普通用户消息的副作用。
- workflow agents 可以对应 PlanStep/DAG，但仍应受统一 run control 管理。

参考：

- https://microsoft.github.io/autogen/stable/
- https://google.github.io/adk-docs/
- https://learn.microsoft.com/en-us/agent-framework/tutorials/workflows/checkpointing-and-resuming

### 4.5 MCP / 插件边界

Model Context Protocol 把 tools、resources、prompts、roots、sampling、authorization、lifecycle 等边界显式化。对 doWill 的启发：

- MCP/plugin 工具不是“模型想调用就调用”，而是 manifest、权限、schema、root boundary、lifecycle 都要验证。
- planning 可以引用 MCP capability，但执行必须仍走 MCP/tool permission。

参考：

- https://modelcontextprotocol.io/specification/

### 4.6 开源代码 agent

OpenHands、SWE-agent 等开源项目表明，代码 agent 的核心不是 UI，而是可执行环境、命令接口、事件流、sandbox、任务状态和验证闭环。

对 doWill 的启发：

- 本地 repo agent 必须把 dirty worktree、shell、文件写入、测试、超时、回滚做成一等公民。
- 计划本身不能代替真实验证。
- CLI/Desktop/Web 只是同一个运行时的不同入口。

参考：

- https://docs.openhands.dev/
- https://github.com/All-Hands-AI/OpenHands
- https://swe-agent.com/
- https://github.com/SWE-agent/SWE-agent

### 4.7 论文侧原则

以下论文可转化为 doWill 的工程约束：

- ReAct：reasoning 与 acting 交替，但 action 必须经过工具观察闭环。对应 doWill 的 model/tool loop。
- Plan-and-Solve：先规划能降低复杂任务遗漏。对应 Plan mode 和 Auto 中的 plan gate。
- ReWOO：把推理计划与观察执行解耦，有利于减少重复模型调用和让计划可审计。
- Reflexion：失败后基于反馈改进。对应 bounded replan/evaluator loop。
- LLMCompiler：可把独立步骤编译成可并行执行 DAG。对应 orchestration-engine。
- CodeAct：代码/命令作为 action 需要环境反馈。对应 shell/file tool 的权限、timeout、observation。
- MetaGPT / multi-agent workflow：多角色协作需要明确 artifact/evidence，而不是自由聊天。

参考：

- https://arxiv.org/abs/2210.03629
- https://arxiv.org/abs/2305.04091
- https://arxiv.org/abs/2305.18323
- https://arxiv.org/abs/2303.11366
- https://arxiv.org/abs/2312.04511
- https://arxiv.org/abs/2402.01030
- https://arxiv.org/abs/2308.00352

## 5. 目标架构

### 5.1 分层职责

```mermaid
flowchart TB
  User["User"]
  UI["Desktop UI / CLI\nprojection + user actions only"]
  Desktop["opend-desktop / opend-cli\ntransport adapters"]
  App["opend-app\nshared wiring"]
  Core["opend-core\nRunController + AgentRuntime authority"]
  Protocol["opend-protocol\nTaskRun / TaskPlan / Events"]
  Session["opend-session\nappend-only events + snapshots + checkpoints"]
  Decision["opend-decision-engine\nintent/risk/tool exposure"]
  Orch["opend-orchestration-engine\nDAG / worker plan validation"]
  Tools["opend-tools\nfilesystem/shell/plugin/MCP tools"]
  Perm["PermissionEngine\napproval/policy decisions"]
  Model["Model providers"]

  User --> UI
  UI --> Desktop
  Desktop --> App
  App --> Core
  Core --> Protocol
  Core --> Session
  Core --> Decision
  Core --> Orch
  Core --> Model
  Core --> Perm
  Core --> Tools
  Tools --> Perm
  Tools --> Session
  Core --> UI
```

### 5.2 唯一运行时权威

新增或重构为 `opend-core::run_control`：

- `RunController`：每个 user request 的入口，创建/恢复 `TaskRun`，驱动状态机。
- `PlanManager`：生成、解析、修订、比较、持久化 `TaskPlan`。
- `ApprovalGate`：根据 run mode、risk、permission policy、plan status 决定 wait/continue/reject。
- `ExecutionDriver`：把 plan step 或 direct task 转成 agent loop / execution graph / orchestration graph。
- `VerificationDriver`：收集 done_when evidence、测试结果、diff、tool evidence。
- `ReplanController`：失败、用户澄清、环境变化时生成新 revision，限制循环次数。
- `RunProjector`：把内部状态投影为 Desktop/CLI/UI 事件和 session snapshot。

`AgentRuntime::run_agent` 可以继续作为具体 agent loop，但入口前面应由 `RunController` 接管 intake、plan gate、resume 和最终状态收敛。

### 5.3 Engine 边界

| 模块 | 保留职责 | 禁止职责 |
|---|---|---|
| `opend-protocol` | 稳定类型、事件、JSON 兼容、golden | 运行时逻辑、权限判断 |
| `opend-core` | 运行时状态机、模型调用、工具调度、计划/审批/执行/验证 | UI 展示细节、Tauri 依赖 |
| `opend-decision-engine` | 纯意图/风险/能力判断 | 文件读写、模型调用、session 持久化 |
| `opend-orchestration-engine` | DAG/worker plan 生成与验证 | 直接执行工具、直接发 UI 事件 |
| `opend-tools` | 工具 schema、执行、path safety、diff、checkpoint、MCP/plugin 边界 | 计划审批语义 |
| `opend-session` | event log、snapshot、checkpoint、restore、migration | 任务意图判断 |
| `opend-desktop` / `opend-cli` | transport、IPC/CLI command、状态订阅 | 独立 orchestrator 决策 |
| `apps/desktop-ui` | projection、approve/reject/clarify/cancel 输入 | request-control authority、直接文件/命令执行 |

## 6. Mode 语义

### 6.1 RunControlMode 与 PermissionMode 分离

建议命名上明确区分：

- `RunControlMode`: `Plan` / `Auto`。
- `PermissionMode`: `Ask` / `AutoAllow` / `Deny` / `PolicyProfile` 等现有权限模式。

关键不变量：

- `RunControlMode::Plan` 不代表工具权限更严格或更宽松，只代表执行前要有用户批准的计划。
- `RunControlMode::Auto` 不代表所有工具自动批准，只代表运行时可以在低风险情况下跳过计划审批。
- 计划批准只允许 run 从 `AwaitingPlanApproval` 进入 `ReadyToExecute`；工具调用仍必须经过 permission。

### 6.2 Plan 模式

Plan 模式适合用户想先看方案、审查步骤、控制副作用的场景。

规则：

1. 每个新的用户任务必须创建 `TaskRun`。
2. 运行时可做最小只读上下文收集，但必须受权限和配置约束。
3. 创建 `TaskPlan` revision 1。
4. 如果目标不清，状态为 `BlockedOnClarification`，向用户提出结构化澄清。
5. 如果目标清晰，状态为 `AwaitingPlanApproval`。
6. 用户批准指定 `plan_id + revision` 后，run 进入 `ReadyToExecute`。
7. 执行中需要改变计划范围时，创建新 revision 并回到审批/澄清。
8. 执行完成后必须进入 `Verifying`，根据 plan evidence 收敛到 `Completed` 或 `Blocked/Failed`。

Plan 模式不应该因为“用户已经在 Plan 模式”而跳过工具权限。它只是在工具权限之前增加一个计划层审批。

### 6.3 Auto 模式

Auto 模式适合快速回答和清晰低风险任务。

Auto 允许直接执行的条件必须同时满足：

- intent 为 answer/explain/summarize/read-only inspect。
- 无文件写入、删除、移动、git mutation、package install、外部部署、凭据访问。
- 无未知目标、未知 capability、动态工具/skill 创建。
- confidence 达标。
- request 不涉及公共协议/CLI JSON/session 格式/security policy 等兼容面变更。
- 工具 exposure 被 decision engine 判定为 low risk。

Auto 必须进入 plan gate 的条件：

- 任何 workspace mutation。
- 任何 shell command 可能改变环境，或命令目的不是纯查询。
- 任何 package install / build system 修改 / dependency change。
- 任何 git branch/stage/commit/push/PR。
- 任何 plugin/MCP manifest、entrypoint、permission 相关变更。
- 任何 credential、secret、redaction、permission、path safety、checkpoint 相关变更。
- 用户要求“完整方案、重构、从头设计、工业级、不要小修补”这类大范围任务。
- decision engine 出现 capability gap、unknown tool group、low confidence。
- execution graph / orchestration graph 被触发。
- 任务需要网络研究且结果会驱动本地修改。
- 计划执行中 evidence 与 plan 偏离。

Auto 中进入 plan gate 后，用户体验应是“自动起草计划，等待批准”，而不是静默切到 Plan 模式。`TaskPlan.mode` 仍记录 `Auto`，表示它是 Auto 的安全闸门。

## 7. 核心状态机

### 7.1 TaskRun 生命周期

```mermaid
stateDiagram-v2
  [*] --> Intake
  Intake --> Classifying
  Classifying --> DirectExecuting: Auto low risk
  Classifying --> Planning: Plan mode or gated Auto
  Classifying --> BlockedOnClarification: missing target
  Planning --> AwaitingPlanApproval
  Planning --> BlockedOnClarification
  AwaitingPlanApproval --> ReadyToExecute: approve(plan_id, revision)
  AwaitingPlanApproval --> Rejected: reject
  AwaitingPlanApproval --> Planning: user clarification / edit plan
  BlockedOnClarification --> Planning: clarification received
  ReadyToExecute --> Executing
  DirectExecuting --> Executing
  Executing --> Verifying
  Executing --> Replanning: blocker / drift / failed evidence
  Executing --> Cancelling: cancel
  Replanning --> AwaitingPlanApproval: material scope change
  Replanning --> Executing: non-material repair
  Verifying --> Completed
  Verifying --> Replanning: verification failed and retry allowed
  Verifying --> Failed: retry exhausted
  Cancelling --> Cancelled
```

### 7.2 Plan 生命周期

```mermaid
stateDiagram-v2
  [*] --> Draft
  Draft --> AwaitingApproval
  Draft --> BlockedOnClarification
  BlockedOnClarification --> Draft: clarification
  AwaitingApproval --> Approved
  AwaitingApproval --> Rejected
  Approved --> Running
  Running --> Done
  Running --> Superseded: replan
  Running --> Failed
  Superseded --> [*]
  Done --> [*]
  Failed --> [*]
  Rejected --> [*]
```

### 7.3 Approval 生命周期

审批是独立记录，不是 plan 字段上的布尔值。

```mermaid
sequenceDiagram
  participant UI
  participant Core
  participant Session
  UI->>Core: approve_plan(run_id, plan_id, revision)
  Core->>Session: load latest run/plan
  Core->>Core: verify plan status and revision match
  Core->>Session: append PlanApproved event
  Core->>Session: set run ReadyToExecute
  Core-->>UI: approved projection
  Core->>Core: continue same run or enqueue continuation
```

禁止流程：

```text
approve -> mark plan approved -> send plan.goal as a new user message -> hope natural language matches
```

正确流程：

```text
approve(run_id, plan_id, revision) -> resume same TaskRun from ReadyToExecute
```

### 7.4 重规划语义

重规划分两类：

- Non-material repair：不改变用户批准的目标、风险、工具类别、预期副作用，只调整执行路径。可自动继续，但必须记录 `PlanAdjusted` 或 `RunActivity`。
- Material replan：改变目标、文件范围、副作用、工具类别、验证方式、风险等级、外部资源、公共接口。必须创建新 plan revision，进入审批。

Replan 必须有上限：

- `max_replan_revisions_per_run` 默认 3。
- `max_retries_per_step` 默认 2。
- `max_orchestration_waves` 默认根据预算配置。
- 超限后进入 `Blocked`，提供 evidence 和下一步建议。

## 8. 协议与数据模型

### 8.1 TaskRun

建议新增 `TaskRun`，不要继续把运行状态塞在 `Session.plan` 上。

```rust
pub struct TaskRun {
    pub id: RunId,
    pub session_id: SessionId,
    pub parent_run_id: Option<RunId>,
    pub user_message_id: MessageId,
    pub mode: RunControlMode,
    pub status: TaskRunStatus,
    pub intent: Option<TaskIntentSnapshot>,
    pub risk: RiskAssessment,
    pub active_plan_id: Option<PlanId>,
    pub approval_state: ApprovalState,
    pub execution_state: ExecutionState,
    pub verification_state: VerificationState,
    pub budgets: RunBudgets,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}
```

`TaskRunStatus`：

- `Intake`
- `Classifying`
- `Planning`
- `AwaitingPlanApproval`
- `BlockedOnClarification`
- `ReadyToExecute`
- `Executing`
- `Verifying`
- `Replanning`
- `Completed`
- `Rejected`
- `Cancelled`
- `Failed`
- `Blocked`

### 8.2 TaskPlan v2

```rust
pub struct TaskPlan {
    pub id: PlanId,
    pub run_id: RunId,
    pub revision: u32,
    pub parent_plan_id: Option<PlanId>,
    pub mode: RunControlMode,
    pub status: TaskPlanStatus,
    pub goal: String,
    pub summary: String,
    pub assumptions: Vec<String>,
    pub non_goals: Vec<String>,
    pub risks: Vec<PlanRisk>,
    pub expected_effects: Vec<ExpectedEffect>,
    pub approval_required: bool,
    pub approval_scope: ApprovalScope,
    pub steps: Vec<PlanStep>,
    pub verification: VerificationPlan,
    pub rollback: RollbackPlan,
    pub evidence_requirements: Vec<EvidenceRequirement>,
    pub generated_by: PlanAuthor,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}
```

### 8.3 PlanStep

```rust
pub struct PlanStep {
    pub id: StepId,
    pub index: u32,
    pub title: String,
    pub kind: PlanStepKind,
    pub status: PlanStepStatus,
    pub target_refs: Vec<TargetRef>,
    pub allowed_tool_groups: Vec<ToolGroup>,
    pub forbidden_tool_groups: Vec<ToolGroup>,
    pub expected_effects: Vec<ExpectedEffect>,
    pub risk: RiskLevel,
    pub checkpoint_policy: CheckpointPolicy,
    pub done_when: Vec<DoneCondition>,
    pub evidence: Vec<EvidenceRef>,
    pub depends_on: Vec<StepId>,
}
```

`PlanStepKind`：

- `ContextCollect`
- `Design`
- `CodeEdit`
- `FileMutation`
- `CommandExecution`
- `Test`
- `DocumentWrite`
- `ExternalResearch`
- `CapabilityResearch`
- `PluginOrMcp`
- `GitOperation`
- `Synthesis`
- `Verification`

### 8.4 ApprovalRecord

```rust
pub struct ApprovalRecord {
    pub id: ApprovalId,
    pub run_id: RunId,
    pub plan_id: PlanId,
    pub plan_revision: u32,
    pub actor: ApprovalActor,
    pub decision: ApprovalDecision,
    pub scope: ApprovalScope,
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
}
```

`ApprovalDecision`：

- `Approved`
- `Rejected`
- `ApprovedWithClarification`
- `RequestChanges`

`ApprovalScope` 不应是“所有工具无限制”。建议分层：

- `PlanOnly`: 允许进入执行，但每个有副作用工具仍按权限提示。
- `ReadOnlySteps`: 批准只读上下文收集。
- `WorkspaceMutationIntent`: 批准计划中列出的文件修改意图，但具体写入仍需 diff/hash/checkpoint。
- `CommandIntent`: 批准计划中列出的命令类别，但具体命令仍需 command permission。

默认使用 `PlanOnly`。

### 8.5 事件协议

建议新增结构化事件，或至少在现有 `RunActivity` 中承载等价 payload。长期应进入 `opend-protocol`。

核心事件：

- `TaskRunCreated`
- `TaskRunStatusChanged`
- `TaskIntentClassified`
- `RunRiskAssessed`
- `TaskPlanCreated`
- `TaskPlanUpdated`
- `TaskPlanSuperseded`
- `PlanApprovalRequested`
- `PlanApproved`
- `PlanRejected`
- `PlanClarificationRequested`
- `PlanClarificationReceived`
- `PlanStepStarted`
- `PlanStepUpdated`
- `PlanStepCompleted`
- `PlanStepFailed`
- `ReplanRequested`
- `ReplanLimitReached`
- `PermissionRequested`
- `PermissionResolved`
- `CheckpointCreated`
- `ToolCallStarted`
- `ToolCallCompleted`
- `VerificationStarted`
- `VerificationCompleted`
- `TaskRunCompleted`
- `TaskRunFailed`
- `TaskRunCancelled`

事件必须满足：

- append-only。
- 包含 `session_id`、`run_id`，计划相关事件包含 `plan_id` 和 `revision`。
- 可从事件流重建 projection。
- 对 CLI JSON 和 Desktop UI 使用同一套语义。

### 8.6 Session 存储

短期兼容：

- `Session.plan: Option<TaskPlan>` 保留为 projection/兼容字段。
- 新增 `Session.active_run_id` 和 `Session.runs` 或由 `opend-session` event log 构建。
- 旧 `TaskPlan` 迁移成 `TaskRun + TaskPlan v1 projection`。

长期目标：

- session snapshot 只保存最新 projection。
- 完整历史存在 append-only event log。
- checkpoint 与 tool output 通过 event 引用，不把大输出直接塞进 plan。

## 9. 运行时流水线

### 9.1 Intake

输入：

- user message
- session context
- config
- run_control mode
- permission policy
- available tools
- project context
- attachments

输出：

- `TaskRunCreated`
- `TaskRunStatusChanged(Intake -> Classifying)`

规则：

- 每个用户消息创建一个 run，除非它是对现有 run 的 action：approve/reject/clarify/cancel。
- approve/reject/clarify/cancel 必须使用 run/plan/action ID，不作为普通 message 重新解释。

### 9.2 Intent Compile / Risk Assessment

由 `opend-decision-engine` 负责纯计算：

- primary goal: answer / inspect / modify / extend / operate / configure / deploy。
- target kind: repo / file / command / document / plugin / external。
- capability map。
- tool exposure candidates。
- risk class。
- unknowns。
- confidence。
- execution_graph/code_step/orchestration trigger 建议。

Core 负责把结果落入 run：

- `TaskIntentClassified`
- `RunRiskAssessed`
- `TaskRunStatusChanged`

### 9.3 Gate Decision

Core 根据 mode + risk + policy 选择：

| 条件 | Plan mode | Auto mode |
|---|---|---|
| 简单问答 | 起草计划，等待批准或允许“回答类计划”审批 | 直接回答 |
| 只读仓库检查 | 起草计划，可允许只读收集后再计划 | 直接执行，仍受 read 权限 |
| 写文件/编辑代码 | 计划审批 | 自动起草计划并审批 |
| 命令执行 | 计划审批 + 命令权限 | 低风险查询可直接；变更类计划审批 |
| 动态 tool/skill | 计划审批 + 能力 gap evidence | 计划审批 |
| 目标不清 | 澄清 | 澄清 |
| 低置信度 | 澄清或计划 | 澄清或计划 |
| 公共协议/权限/安全 | 计划审批 | 计划审批 |

### 9.4 Planning

Planner 输入：

- user request
- current session summary
- project instructions
- decision snapshot
- relevant context
- available tool groups
- risk policy
- previous plan revision
- user clarification

Planner 输出必须是 typed JSON，不接受自由文本作为主数据：

```json
{
  "goal": "Refactor Plan/Auto run control into a backend-owned state machine",
  "summary": "Create a durable run/plan/approval design before implementation.",
  "assumptions": ["Desktop and CLI must share the same runtime"],
  "non_goals": ["Do not change implementation in this planning task"],
  "risks": [{"level": "high", "reason": "Touches public protocol and session format"}],
  "expected_effects": [{"kind": "documentation", "target": "docs/plan-auto-mode-architecture.md"}],
  "steps": [
    {
      "title": "Diagnose current planning and auto-mode ownership",
      "kind": "ContextCollect",
      "risk": "low",
      "allowed_tool_groups": ["file_read", "search"],
      "done_when": ["Current duplicate authority points are identified"]
    }
  ],
  "verification": {
    "commands": [],
    "manual_checks": ["Document contains migration and test plan"]
  }
}
```

生成后：

- Core 验证 schema。
- Core 归一化 tool groups。
- Core 计算 plan risk 和 approval scope。
- Core 生成 fallback plan 作为模型失败兜底。
- Core 持久化 `TaskPlanCreated`。

### 9.5 Approval

Plan approval 是运行时 action：

```text
approve_plan(session_id, run_id, plan_id, revision, decision, optional_note)
```

服务端校验：

- run 存在且未终止。
- active plan id 匹配。
- revision 匹配最新 revision。
- plan status 为 `AwaitingApproval`。
- actor 有权审批。

成功后：

- append `PlanApproved`。
- run 状态进入 `ReadyToExecute`。
- 同一 run 被唤醒执行。

如果 revision 已过期：

- 返回 `409 stale_plan_revision`。
- UI 刷新 projection。

### 9.6 Execution

执行分三层：

1. Direct agent loop：简单回答或低风险只读任务。
2. Step execution：按 plan steps 顺序执行，逐步更新 evidence。
3. Orchestration graph：复杂任务由 `opend-orchestration-engine` 生成 DAG，Core 驱动节点执行。

无论哪种执行，都必须：

- 通过同一个 permission engine。
- 在 mutation 前创建 checkpoint 或 diff/hash guard。
- 记录 tool call events。
- 将 observation 绑定到 `step_id`。
- 支持 cancellation token。
- 支持 timeout/output limit。

### 9.7 Verification

Verification 不应只是“模型总结”。它至少包含：

- plan `done_when` 条件逐项检查。
- 相关命令/测试/构建结果。
- diff summary。
- 是否触及计划外文件。
- 是否有 permission denial。
- 是否有 unresolved blocker。
- 是否满足 user-facing deliverable。

完成条件：

- 全部 required evidence satisfied。
- 没有未处理的高风险 drift。
- 输出最终回答，包含检查结果。
- plan status -> Done。
- run status -> Completed。

失败条件：

- required evidence failed。
- retry/replan 预算耗尽。
- 用户取消。
- 权限拒绝且无替代路径。

## 10. 风险分类与策略矩阵

### 10.1 RiskLevel

建议至少四级：

- `Low`: 纯回答、只读查询、无外部副作用。
- `Medium`: 读大量上下文、运行只读命令、生成本地草稿但不写入。
- `High`: 写文件、执行测试/构建、修改配置、触及公共接口。
- `Critical`: 删除/移动大量文件、安装依赖、凭据、权限、安全、git push、部署、插件/MCP 执行边界。

### 10.2 EffectClass

- `None`
- `ReadLocal`
- `ReadExternal`
- `WriteWorkspace`
- `ExecuteLocalCommand`
- `InstallDependency`
- `ModifyGitState`
- `UseSecret`
- `ChangePermissionBoundary`
- `ExternalSideEffect`

### 10.3 Auto 策略

| EffectClass | Auto 行为 |
|---|---|
| `None` | 直接执行 |
| `ReadLocal` | 可直接，必要时提示正在读取 |
| `ReadExternal` | 用户要求或任务需要时可直接；结果驱动 mutation 时计划审批 |
| `WriteWorkspace` | 自动计划并等待批准 |
| `ExecuteLocalCommand` | 只读查询可直接；其他计划审批 + permission |
| `InstallDependency` | 计划审批 + permission |
| `ModifyGitState` | 计划审批 + explicit git action |
| `UseSecret` | 默认阻断或 explicit permission |
| `ChangePermissionBoundary` | 计划审批 + 高风险提示 |
| `ExternalSideEffect` | 计划审批 + explicit permission |

## 11. 权限、安全与数据保护

### 11.1 不变量

- 计划审批不是工具授权。
- 工具授权不是计划审批。
- permission auto-allow 也不取消 Plan mode 的计划审批。
- Plan mode approval 也不取消 shell/file/plugin/MCP 的具体权限。
- 所有 mutation 都要 path safety、hash/diff/checkpoint。
- secret 永不进入计划、日志、UI、测试快照。
- 动态 tool/skill/plugin 必须 manifest 校验、entrypoint 校验、权限声明校验。

### 11.2 Plan approval 与 tool permission 的关系

推荐执行顺序：

```text
User approves plan
  -> Core marks run ReadyToExecute
  -> Step starts
  -> Tool call proposed
  -> PermissionEngine evaluates concrete tool call
  -> Checkpoint/diff/hash guard
  -> Tool executes
  -> Observation/evidence recorded
```

用户体验可优化为：

- plan 中提前展示预计会用到的工具类别。
- 执行时具体危险工具仍弹权限。
- 如果 permission policy 支持 session allowlist，可由用户显式授予“本 run 内允许某类命令/文件范围”，并记录 scope。

### 11.3 Dirty worktree

运行时必须在计划和执行中处理 dirty worktree：

- mutation 前记录 baseline diff/hash。
- 不覆盖非本 run 修改。
- 如果外部修改触及目标文件，暂停并提示 rebase/merge/ask user。
- plan evidence 要标明哪些文件由本 run 修改。

### 11.4 Cancellation

取消是一级状态：

- UI/CLI 发 `cancel_run(run_id)`。
- Core 设置 cancellation token。
- 运行中的 tool 必须尽量终止。
- 已完成 mutation 保留 checkpoint/evidence。
- run 进入 `Cancelled`，最终回答说明完成到哪一步。

## 12. Desktop / CLI / UI 改造

### 12.1 Desktop IPC

建议 IPC 从 “create_task_plan / approve_task_plan 只操作 session.plan” 改为 run action API：

- `start_run(session_id, user_message, mode_override?)`
- `get_run(session_id, run_id)`
- `list_runs(session_id)`
- `approve_plan(session_id, run_id, plan_id, revision, note?)`
- `reject_plan(session_id, run_id, plan_id, revision, reason?)`
- `submit_clarification(session_id, run_id, clarification_id, response)`
- `cancel_run(session_id, run_id)`
- `subscribe_run_events(session_id, run_id?)`

兼容层可以保留旧命令一段时间，但内部必须转发到新 API。

### 12.2 UI

UI 删除或降级：

- `apps/desktop-ui/src/request-control/*` 不再作为权威路径。
- 可保留为“本地输入辅助/预览”，但不能改变后端 run decision。
- `approvePlan` 不再发送 `approved.goal` 作为新用户消息。
- `sendPlanClarification` 不再清空 plan 后发送普通消息；改为 `submit_clarification(run_id, ...)`。

UI 需要展示：

- active run status。
- active plan revision。
- approval stale/active。
- step 状态。
- blocked reason。
- permission prompts。
- verification result。
- cancellation/retry/replan action。

### 12.3 CLI

CLI 需要与 Desktop 同语义：

- `opend run --mode plan "..."`：创建 plan，输出 JSON/人类可读计划，等待 approve 命令或交互确认。
- `opend run --mode auto "..."`：低风险直接执行，高风险输出 plan awaiting approval。
- `opend plan approve --run <id> --plan <id> --revision <n>`。
- JSON 输出必须稳定，加入 golden。

### 12.4 DesktopRunOrchestrator

当前 Desktop 层的 `DesktopRunOrchestrator` 应二选一：

1. 删除，把附件预检/工具统计迁到 `opend-app` 或 `opend-core` 的 intake input builder。
2. 改名为 `DesktopRunAdapter`，明确只做 transport preparation，不做 orchestrator 决策。

不要保留“看起来像 orchestrator 但不执行”的抽象。

## 13. Orchestration 与多 worker

### 13.1 启用条件

不是所有任务都进入 DAG。建议：

- 简单问答：direct。
- 小改动：single-agent step execution。
- 多文件复杂重构、大型调研、多 artifact 生成：orchestration graph。
- 动态 capability research：orchestration graph 可用于 research/validate/draft。

### 13.2 编排原则

- `opend-orchestration-engine` 只生成和验证 graph。
- `opend-core` 是 graph executor。
- 每个 graph node 映射到 `PlanStep` 或 `SubStep`。
- worker 输出必须是 evidence，不是最终真理。
- final synthesis 由 Core/primary agent 根据 evidence 完成。
- 并行 worker 必须有独立预算、取消和错误传播。

### 13.3 Worker 权限

worker 不直接拥有权限。它们只能提出 tool call request，Core 统一路由到 permission engine。

### 13.4 收敛条件

每个 orchestration run 必须有：

- max waves。
- max worker count。
- max tool calls。
- required evidence。
- final evaluator。
- retry/replan policy。

## 14. 迁移方案

本迁移不是“小修补”，但必须可审查、可回滚、可验证。

### Phase 0：冻结语义与 ADR

目标：

- 将本文精炼成 ADR 或 architecture doc。
- 明确 Plan/Auto 与 PermissionMode 分离。
- 明确 UI 不再拥有 request-control authority。
- 列出 public compatibility surfaces。

交付：

- `docs/plan-auto-mode-architecture.md`
- `docs/architecture/run-control.md` 或 ADR
- migration checklist

### Phase 1：协议与 session 基础

目标：

- 在 `opend-protocol` 增加 `TaskRun`、`TaskPlan v2`、`ApprovalRecord`、events。
- 保留旧 `TaskPlan` 兼容 projection。
- 增加 serde golden。
- 在 `opend-session` 增加 event/snapshot migration。

测试：

- protocol golden。
- old session load。
- new session roundtrip。
- stale approval rejection。

### Phase 2：Core RunController

目标：

- 新增 `opend-core::run_control`。
- 将 `apply_run_control`、`planning_control`、model plan、fallback plan 收口。
- 删除自然语言 approval matching。
- 审批后 resume same run。
- direct/plan/clarify/replan/verify 统一状态机。

测试：

- Plan mode creates awaiting plan without tool execution。
- Auto simple answer directly executes。
- Auto write task creates awaiting plan。
- approve with correct revision continues same run。
- approve stale revision fails。
- clarification updates plan revision。
- cancellation stops run。
- replan limit works。

### Phase 3：权限与 checkpoint 绑定

目标：

- approval scope 与 PermissionEngine 明确连接。
- mutation step 前 checkpoint。
- tool call event 绑定 step_id。
- dirty worktree drift 检测。

测试：

- approved plan still prompts dangerous tool permission。
- denied permission blocks step with evidence。
- file hash mismatch pauses run。
- checkpoint restore after failed mutation。

### Phase 4：Desktop/CLI API 迁移

目标：

- Desktop IPC 切到 run action API。
- `approvePlan` 不再发送 goal 作为新消息。
- `sendPlanClarification` 改为 run action。
- CLI 加 plan approve/reject/clarify/cancel。
- 旧命令保留兼容但内部转发。

测试：

- Desktop IPC state projection。
- UI approve stale revision。
- CLI JSON golden。
- smoke CLI。

### Phase 5：移除重复控制面

目标：

- 删除或降级 `apps/desktop-ui/src/request-control`。
- 删除或改名 `DesktopRunOrchestrator`。
- 清理 `opend-core/src/orchestrator.rs` 与 `opend-orchestration-engine` 重叠路径。
- documentation 更新。

测试：

- UI tests 更新为 projection tests。
- no duplicate route authority。
- core orchestrated task tests。

### Phase 6：硬化与观测

目标：

- run tracing。
- event log compaction。
- long-running background run。
- telemetry redaction。
- performance budget。
- failure dashboard。

测试：

- resume after process restart。
- background run cancellation。
- large tool output truncation。
- secret redaction snapshots。

## 15. 测试矩阵

### 15.1 Protocol

- `TaskRun` serde roundtrip。
- `TaskPlan v2` serde roundtrip。
- unknown enum forward compatibility。
- old `Session.plan` migration。
- golden JSON for CLI/Desktop events。

### 15.2 Core state machine

- Plan mode always creates plan first。
- Auto low-risk direct answer。
- Auto write task enters plan gate。
- unknown target asks clarification。
- approved plan executes same run。
- stale approval rejected。
- rejected plan terminal state。
- material replan requires approval。
- non-material repair continues。
- cancellation during model call。
- cancellation during tool call。
- verification failure triggers replan。
- replan budget exhausted。

### 15.3 Permissions

- plan approval does not auto-approve shell。
- permission denial blocks step。
- permission allowlist scoped to run。
- plugin/MCP tool requires manifest permission。
- secret is redacted in plan/events/logs。

### 15.4 Session / recovery

- reload awaiting plan。
- reload blocked clarification。
- reload executing run。
- resume after approval。
- recover after crash before tool result。
- checkpoint restore。
- dirty worktree conflict。

### 15.5 Desktop/UI

- UI renders run status from projection。
- approve button sends IDs。
- stale approval displays refresh state。
- clarification action updates run。
- cancel action terminates run。
- no request-control authority needed for execution。

### 15.6 CLI

- `--mode plan` outputs awaiting plan。
- `--mode auto` direct answer for low risk。
- `--mode auto` plan gate for mutation。
- approve command resumes run。
- JSON output stable。

### 15.7 Baseline

最终合并前按仓库规则运行：

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
```

如果某项因既有 baseline 失败，必须在结果中标明与本次修改是否相关。

## 16. 验收标准

Plan/Auto 重构完成后，以下场景必须成立：

1. 用户在 Plan 模式发送“修复 bug 并跑测试”，系统只创建计划，不执行写入和命令。
2. 用户批准 plan revision 1 后，同一个 run 继续执行，不产生新的 user message。
3. 用户批准旧 revision 时后端返回 stale approval。
4. Auto 模式下“解释这个函数”直接回答。
5. Auto 模式下“修改这个函数”自动生成计划并等待审批。
6. 计划批准后，具体 shell/write/plugin 调用仍按权限策略处理。
7. 用户澄清“不是 Word，是 PPT”时，系统创建新 plan revision，不嵌套 `Original request` 文本。
8. Desktop 刷新后仍能看到 awaiting approval 的 run 和 plan。
9. CLI 与 Desktop 对同一 session 的状态一致。
10. 进程重启后可恢复 awaiting/blocked/running/completed 状态。
11. 执行中发现计划外文件变更时暂停并要求用户决策。
12. 验证失败时进入 bounded replan，超限后清晰阻断。
13. UI request-control 删除后，核心行为不变。
14. 协议 golden 覆盖新增事件和 plan/run schema。

## 17. 主要风险与缓解

| 风险 | 影响 | 缓解 |
|---|---|---|
| 协议变更影响旧 session | 用户历史任务不可读 | versioned migration + projection compatibility |
| 状态机复杂度上升 | bug 难查 | typed transitions + exhaustive tests |
| UI 迁移期间双路径并存 | 行为不一致 | feature flag + 单后端 projection |
| 权限与 plan approval 混淆 | 安全事故 | ApprovalScope 默认 PlanOnly |
| orchestration 与 core 重叠 | 第二套运行时复活 | orchestration engine 只产 graph，core 执行 |
| 模型 plan 输出不稳定 | plan schema 解析失败 | strict JSON schema + fallback plan |
| 长任务事件过多 | session 膨胀 | event compaction + artifact refs |
| dirty worktree 并发修改 | 覆盖用户改动 | hash guard + checkpoint + pause on drift |

## 18. 实现顺序建议

最推荐顺序：

1. 协议和 session 先立起来。
2. Core `RunController` 接管所有 plan/auto 决策。
3. 审批 ID 化，移除自然语言匹配。
4. Desktop/UI 改成 run action。
5. 删除前端 request-control authority。
6. 再接 orchestration DAG。
7. 最后做硬化、监控、性能和 UX 优化。

不要先做：

- 继续扩展 `apps/desktop-ui/src/request-control`。
- 给 `DesktopRunOrchestrator` 增加真实决策。
- 继续在 `planning_control.rs` 加字符串规则。
- 在 plan approval 里塞更多自然语言 prompt。

## 19. 最小垂直切片

虽然整体不追求最小改动，但实现第一刀应是可运行闭环：

1. `TaskRun` + `TaskPlan v2` 协议。
2. Core 创建 awaiting plan。
3. approve by ID。
4. same run resume。
5. Auto low-risk direct。
6. Auto mutation gated。
7. UI approve 不再发 goal 消息。
8. golden + core tests。

这个切片完成后，当前最危险的“自然语言审批”和“UI 重发 goal”问题就会消失。

## 20. 后续文档拆分

本文是总方案。实现前建议拆成：

- `docs/architecture/run-control.md`：状态机和模块职责。
- `docs/architecture/task-run-protocol.md`：schema 和 event contract。
- `docs/architecture/plan-auto-migration.md`：迁移阶段和兼容策略。
- `docs/architecture/security-permissions.md`：approval scope 与 permission policy。
- ADR：是否删除 UI request-control authority。

## 21. 附录：术语

- RunControlMode：Plan/Auto，决定请求进入计划还是直接执行。
- PermissionMode：工具权限策略，决定具体 tool call 是否允许。
- TaskRun：一次用户任务的可恢复运行实例。
- TaskPlan：某个 run 的计划 revision。
- ApprovalRecord：用户对某个 plan revision 的审批记录。
- Evidence：证明 step 完成或失败的结构化观察。
- Material Replan：改变已批准范围或风险的重规划。
- Projection：从事件流派生给 UI/CLI 展示的状态。

## 22. 附录：参考资料

- OpenAI Agents SDK: https://openai.github.io/openai-agents-python/
- OpenAI Agents SDK Multi-Agent: https://openai.github.io/openai-agents-python/multi_agent/
- OpenAI Practical Guide to Building Agents: https://cdn.openai.com/business-guides-and-resources/a-practical-guide-to-building-agents.pdf
- Anthropic Building Effective Agents: https://www.anthropic.com/engineering/building-effective-agents
- Claude Code Overview: https://docs.anthropic.com/en/docs/claude-code/overview
- Claude Code Settings / Permissions: https://docs.anthropic.com/en/docs/claude-code/settings
- Claude Code Permissions: https://code.claude.com/docs/en/permissions
- LangGraph Overview: https://docs.langchain.com/oss/python/langgraph/overview
- LangGraph Docs: https://langchain-ai.github.io/langgraph/
- Microsoft AutoGen: https://microsoft.github.io/autogen/stable/
- Google Agent Development Kit: https://google.github.io/adk-docs/
- Microsoft Agent Framework checkpointing/resuming: https://learn.microsoft.com/en-us/agent-framework/tutorials/workflows/checkpointing-and-resuming
- Model Context Protocol Specification: https://modelcontextprotocol.io/specification/
- OpenHands Docs: https://docs.openhands.dev/
- OpenHands GitHub: https://github.com/All-Hands-AI/OpenHands
- SWE-agent: https://swe-agent.com/
- SWE-agent GitHub: https://github.com/SWE-agent/SWE-agent
- ReAct: https://arxiv.org/abs/2210.03629
- Plan-and-Solve Prompting: https://arxiv.org/abs/2305.04091
- ReWOO: https://arxiv.org/abs/2305.18323
- Reflexion: https://arxiv.org/abs/2303.11366
- LLMCompiler: https://arxiv.org/abs/2312.04511
- CodeAct: https://arxiv.org/abs/2402.01030
- MetaGPT: https://arxiv.org/abs/2308.00352
