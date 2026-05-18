# Plan/Auto 状态链路与确认交互修复计划

Status: analysis-only plan, no implementation changes in this pass

Date: 2026-05-18

Scope: 本文只针对当前仓库中 Plan/Auto、TaskRun/TaskPlan、执行进度、审批、澄清/确认、人机交互卡片、UI 投影和事件恢复链路做改造计划。本文不是一次性重写方案，而是面向生产稳定性的分阶段修复方案。

## 0. 结论先行

你观察到的 4 个问题不是单个按钮条件写错，而是同一条执行链路被拆成了多套权威：

1. 后端有 `TaskRunStatus`、`TaskPlanLifecycleStatus`、`TaskPlanStatus`，但终态、步骤态、UI 展示态没有一个统一投影契约。
2. Core 会发 `Done`、`RunActivity(final_response)`、`TaskRunCompleted` 等不同终止信号；前端有的选择器识别 `task_run_completed`，有的不识别。
3. 计划审批目前是 `approve_task_plan` 和 `resume_task_plan` 两步，前端在两步之间清理 transient run state，导致“点执行后之前的思考/执行过程不连续”。
4. 澄清/确认同时存在“结构化事件卡片”和“助手文本输出”两条路径，导致问题本应阻塞用户确认，却可能被显示成普通输出。
5. 计划完成依赖 `complete_task_plan_if_running` 的验证和 `TaskRunCompleted` 事件。如果模型已经给了最终结果，但计划没有完成所有步骤或终态事件没有被投影，UI 就会继续显示“开始执行”和进度未完成。

所以不能靠隐藏按钮、改颜色、用字符串匹配“已完成”等方式修补。正确方向是：让 Core 成为唯一 run-control 权威，让事件日志成为唯一事实来源，让 Desktop/CLI/UI 只提交 typed action 并展示 typed projection。

## 1. 用户现象到代码路径的映射

| 用户现象 | 当前高概率代码路径 | 根因判断 | 必须修复的方向 |
| --- | --- | --- | --- |
| 计划已经生成结果，但计划下面还有执行按钮 | `apps/desktop-ui/src/components/chat/OverviewView.tsx:906` 的 `PlanApprovalCard` 只看 `planCard.actionable && approvalRequired && status === "awaiting_approval"`；`apps/desktop-ui/src/useWorkbenchController.ts:298` 的 `selectPlanCardViews` 从事件和 snapshot 合成 card | UI 仍认为最新可操作计划是 `awaiting_approval`，说明 `task_run_completed`/`task_plan_updated(done)` 没有到达、没有被识别、被 stale snapshot 覆盖，或多 card actionability 选中了旧卡 | 后端必须发出可验证终态；前端必须用同一投影识别终态并禁止旧 plan action |
| 左下角进度指示面板绿色圆点像未完成 | `OverviewView.tsx:1185` 的 `PlanProgressPanel` 直接按 step.status 渲染；`OverviewView.tsx:1271` 只要 plan status 属于 awaiting/blocked/approved/running 就显示 | `TaskPlanStatus` 只有 `pending/running/done/cancelled/failed`，没有 `blocked/skipped`；计划终态不保证每个步骤进入明确终态 | 终态不变量：run terminal 后所有步骤必须是明确终态，UI 不能把 pending/running 残留解释成仍在执行 |
| 点击执行计划后，之前思考/执行过程不显示，没有类似 Codex 连续输出 | `useWorkbenchController.ts:3075` 的 `approvePlan` 先 `approveTaskPlan`，然后 `clear_transient_run_state`，再 `resumeTaskPlan`；`store.ts:775` 会清掉 streaming/live 临时状态 | 审批和续跑之间人为切断前端 transient trace；同一 run 的前后半段没有稳定绑定成一个连续 timeline view | 审批恢复必须是单个 typed action，或至少前端不得在 resume 前清空该 run trace；UI 要按 run_id 合并 prelude、approval、resume、tool activity |
| AI 有疑问时本该确认，却被当成输出，用户无法卡片确认就继续 | `internal.rs:2813` AskClarification 会发 `PlanClarificationRequested`，但 `internal.rs:2918` 又调用 `finish_control_run`，该函数在 `internal.rs:3041` 会写 assistant message/text delta/done；执行中 `internal.rs:3336` 也会从模型文本补造澄清 | 澄清不是一等 interrupt，而是部分通过模型文本、部分通过事件；UI 卡片只能消费 typed clarification，普通文本已经流出时体验会错 | 澄清/确认必须统一成 `PlanClarificationRequested` / `HumanInputRequested` 类事件，禁止作为普通 assistant final text 持久化 |

## 2. 已检查到的关键代码事实

### 2.1 协议层

文件：`crates/opend-protocol/src/session.rs`

- `TaskRunStatus` 定义在约 `session.rs:119`，包含 `Intake`、`Planning`、`AwaitingPlanApproval`、`BlockedOnClarification`、`ReadyToExecute`、`Executing`、`Verifying`、`Completed`、`Rejected`、`Cancelled`、`Failed`、`Blocked`。
- `TaskPlan` 定义在约 `session.rs:161`，已有 `id`、`run_id`、`mode`、`status`、`steps`、`approval_required`、`approved_by_user`、`revision`、`clarification`。
- `TaskPlanLifecycleStatus` 定义在约 `session.rs:233`，包含 `Draft`、`AwaitingApproval`、`Approved`、`Running`、`Done`、`Blocked`、`Rejected`、`Cancelled`、`Superseded`、`Failed`。
- `TaskPlanClarification` 定义在约 `session.rs:200`，只有单个 `question/options/allow_free_text`，没有多确认项列表。
- `TaskPlanStatus` 定义在约 `session.rs:330`，只有 `Pending`、`Running`、`Done`、`Cancelled`、`Failed`，缺少 `Blocked`、`Skipped`、`Superseded` 等表达。

判断：协议已经有 run/plan 的雏形，但还不足以稳定表达“多项确认、步骤阻塞、步骤跳过、终态收敛、用户一次性提交确认项”。

### 2.2 Core 运行控制层

文件：`crates/opend-core/src/planning_control.rs`

- `PlanningControlAction` 在约 `planning_control.rs:30`，分为 `ContinueDirect`、`ContinueApproved`、`AskClarification`、`AwaitApproval`。
- `RunGatePolicy::decide` 在约 `planning_control.rs:48`，负责判断 clarify/plan/direct。
- `decide` 在约 `planning_control.rs:79`，优先查 `approved_plan_for_run`。
- `pending_plan_context` 在约 `planning_control.rs:192`，会把旧 plan goal 和最新用户输入拼成上下文。这比旧的自然语言审批匹配安全一些，但仍可能把“用户澄清”混入新的规划输入，形成难以审计的自然语言状态。
- `approved_plan_for_run` 在约 `planning_control.rs:219`，目前已按 run_id 绑定，是正确方向。

文件：`crates/opend-core/src/internal.rs`

- `apply_run_control` 在约 `internal.rs:2790`。
- `AskClarification` 分支在约 `internal.rs:2813`，会生成 blocked plan、发 `TaskRunStatusChanged(BlockedOnClarification)`、`TaskPlanCreated`、`PlanClarificationRequested`。
- 但是同一分支在约 `internal.rs:2918` 调用 `finish_control_run`。
- `finish_control_run` 在约 `internal.rs:3041`，会：
  - emit buffered text delta
  - append assistant message
  - emit assistant completion
  - emit `Done`
  - emit `RunActivity(final_response)`
  这就是“澄清既是卡片又像输出”的结构性风险。
- `AwaitApproval` 分支在约 `internal.rs:2932`，发 `PlanApprovalRequested` 后调用 `finish_blocked_control_run`，不会写 assistant message。这比 clarification 分支更合理。
- `block_plan_clarification_response_if_needed` 在约 `internal.rs:3336`，执行中遇到 `TaskPlanStepKind::Clarify` 时，把模型最终文本改造成 `PlanClarificationRequested`。但它是在模型已经产生文本以后补救，仍需确保 text delta 和 persisted assistant message 没有泄漏。
- `complete_task_plan_if_running` 在约 `internal.rs:3414`，只在 active plan status 为 `Running` 且 run_id 匹配时验证完成。验证通过后发 `TaskRunCompleted`，但它不是每次普通 `Done` 都必然能完成 plan。
- `advance_plan_step_after_tool` 在约 `internal.rs:3546`，工具完成后推进步骤。这意味着如果模型直接给最终结果、工具证据不足、步骤仍 pending，plan 就不会自然收敛。
- 工具进度通过 `tool_activity_payload` 和 `RunActivity` 发出，已有能力支撑 Codex-like trace；问题主要在 trace 的持续绑定和终态识别。

判断：Core 层不是完全没有状态机，而是几个终止/阻塞路径没有统一成一套不可违反的生命周期不变量。

### 2.3 App/Desktop action 层

文件：`crates/opend-app/src/plan_actions.rs`

- `approve_plan_action` 在约 `plan_actions.rs:73`，校验 plan id/revision 后发 `PlanApproved`、`TaskRunStatusChanged(ReadyToExecute)`、`TaskPlanUpdated(Approved)`。
- `submit_clarification_action` 在约 `plan_actions.rs:129`，要求 plan status 为 `Blocked`，校验 clarification id 后发 `PlanClarificationReceived` 和 `TaskRunStatusChanged(Planning)`。

文件：`crates/opend-desktop/src/app.rs`

- Tauri command `approve_task_plan` 在约 `app.rs:1707`。
- Tauri command `submit_clarification` 在约 `app.rs:1728`。
- Tauri command `resume_task_plan` 在约 `app.rs:1736`。
- `start_runtime_run` 在约 `app.rs:2333`，如果 session 已有 active run 会拒绝。
- `DesktopState::approve_task_plan` 在约 `app.rs:3510`，只审批，不恢复执行。
- `DesktopState::submit_clarification` 在约 `app.rs:3565`，先 append clarification action，再用同一 run_id `start_runtime_run(..., append_user_message=false)`。
- `DesktopState::resume_task_plan` 在约 `app.rs:3592`，校验 plan approved 后，用 `plan.goal` 作为 runtime input 继续。
- `run_agent_task` 在约 `app.rs:4315`，`append_user_message=false` 时调用 `resume_approved_plan`。

判断：后端已经尽量避免把审批恢复作为新用户消息持久化，但 Desktop IPC 暴露给 UI 的仍是两步流程，前端就有机会在两步之间清状态、刷新出错或重复显示旧 card。

### 2.4 Session 投影层

文件：`crates/opend-session/src/lib.rs`

- `project_task_plan_event` 在约 `lib.rs:413`。
- `TaskPlanCreated/TaskPlanUpdated` 在约 `lib.rs:454` 直接设置 `session.plan = Some(plan)`，并更新 run。
- `PlanClarificationRequested` 在约 `lib.rs:492` 会把 plan 置为 `Blocked` 并挂 clarification。
- `PlanStepStarted/Completed/Failed` 在约 `lib.rs:550` 只更新 step.status/evidence，不会把 plan.status 设置为 `Running`。
- `TaskRunCompleted/Failed/Cancelled` 在约 `lib.rs:570` 会把 plan.status 投影到 `Done/Failed/Cancelled`。

判断：session projection 的终态依赖 `TaskRunCompleted` 等事件。如果该事件缺失、run_id 不匹配、顺序错误、UI 没消费到，前端会继续看到旧的 approved/running/awaiting 状态。

### 2.5 Desktop UI 层

文件：`apps/desktop-ui/src/types.ts`

- `TaskPlan` UI 类型在约 `types.ts:625`。
- `TaskPlanClarification` UI 类型在约 `types.ts:707` 已有可选 `items`，但 Rust protocol 还没有。说明 UI 已经预留多项确认，后端没跟上。
- `TaskPlanStep.status` 在约 `types.ts:727` 也只有 `pending/running/done/cancelled/failed`。

文件：`apps/desktop-ui/src/useWorkbenchController.ts`

- `selectPlanCardViews` 在约 `useWorkbenchController.ts:298` 从事件和 snapshot 合成计划卡。
- `upsertPlan` 在约 `useWorkbenchController.ts:327` 会尝试保留 terminal projection，但仍依赖 timestamp 和当前 card key。
- `task_run_completed` 映射到 plan card `done` 在约 `useWorkbenchController.ts:563`。
- `projectPlanStatusFromSteps` 在约 `useWorkbenchController.ts:676`，只要有 running 则 running；所有 done 才 done；部分 done 则 running。
- `isTerminalRunLifecycleEvent` 在约 `useWorkbenchController.ts:921` 能识别 `task_run_completed/task_run_failed/task_run_cancelled`。
- `handleRuntimeEvent` 在约 `useWorkbenchController.ts:1723`，遇到 terminal 或 blocked final_response 会清 active run 和 transient state。
- `approvePlan` 在约 `useWorkbenchController.ts:3075`，审批后立即 `clear_transient_run_state`，再 `resumeTaskPlan`。
- `sendPlanClarification` 在约 `useWorkbenchController.ts:3139`，也会先清 transient state 再提交。

文件：`apps/desktop-ui/src/components/chat/OverviewView.tsx`

- `PlanApprovalCard` 在约 `OverviewView.tsx:906`，显示“开始执行”的条件是 card actionable、approvalRequired、status awaiting_approval。
- `PlanClarificationReview` 在约 `OverviewView.tsx:998`，已有前后切换、选项、输入和统一提交的 UI 形态。
- `clarificationItems` 在约 `OverviewView.tsx:1123`，支持 `clarification.items`，但后端不会发。
- `PlanProgressPanel` 在约 `OverviewView.tsx:1185`，直接用 step.status 渲染圆点。
- `selectRunPlanViewState` 在约 `OverviewView.tsx:1271`。
- `selectProgressPlanCard` 在约 `OverviewView.tsx:1309`，会选择状态为 awaiting_approval/blocked/approved/running 的 card 来显示进度。

文件：`apps/desktop-ui/src/features/chat-runtime/domain/runtime-event.ts`

- `isTerminalRuntimeEvent` 在约 `runtime-event.ts:18` 只识别 `done/cancelled/interrupted/error`，不识别 `task_run_completed/task_run_failed/task_run_cancelled`。

文件：`apps/desktop-ui/src/features/chat-runtime/store/run-trace-selectors.ts`

- `hasTerminalEvent` 在约 `run-trace-selectors.ts:843` 依赖 `isTerminalRuntimeEvent` 或 terminal `RunActivity`，因此 TaskRun terminal 在 chat-runtime trace 分支里不是一等终态。
- `isTerminalRunActivity` 在约 `run-trace-selectors.ts:878` 识别 `RunActivity(final_response/error)` 的 succeeded/failed/blocked/cancelled。
- `thinkingStepFromAgentStatus` 在约 `run-trace-selectors.ts:261` 能把 `progress_narration` 显示成 thinking row，这正是 Codex-like trace 的基础。

判断：UI 内部至少存在两套 runtime terminal 判断：`useWorkbenchController/runView` 一套，`features/chat-runtime` 一套。它们不完全一致，是“同一 run 一部分 UI 认为完成，另一部分 UI 仍认为未完成”的核心风险。

### 2.6 现有测试与文档事实

- `apps/desktop-ui/src/__tests__/App.test.tsx` 已有计划审批、结构化澄清、进度面板、停止隐藏等测试，但还缺用户当前场景的端到端事件序列：计划审批 -> resume -> 执行 -> 结果生成 -> plan terminal -> UI 不再显示执行按钮且 trace 连续。
- `apps/desktop-ui/src/__tests__/runtimeTraceProjection.test.ts` 已测试 blocked final response 作为 awaiting approval 的投影，但 terminal event 类型覆盖还不完整。
- `docs/plan-auto-mode-remediation.md` 已记录一轮 repair slice，但它的状态是“implemented repair slice”，不足以证明当前链路完整。
- `docs/plan-auto-mode-architecture.md` 已有很大的 Plan/Auto 架构设计，方向基本正确，但本文件要落到当前用户看到的具体缺陷和代码级修复计划。

## 3. 外部系统和论文给出的设计原则

这些外部资料不能照搬实现，但能用来校验架构方向：

- OpenAI Agents SDK 把 agent loop、tools、sessions、tracing、guardrails 和 human-in-the-loop 作为清晰 runtime primitives。对 doWill 的启示：计划/审批/工具/trace 都应在 runtime 协议里，不应由 UI 解析文本。
- Anthropic 的 agent 构建建议强调区分 workflow 和 agent，复杂流程要有清晰的控制流、评估和工具边界。对 doWill 的启示：Plan/Auto 是控制平面，不是“多一点 prompt”。
- LangGraph interrupt/checkpoint/resume 模型把人工输入作为可恢复中断。对 doWill 的启示：澄清/确认应是 typed interrupt，不是 assistant output。
- Microsoft Agent Framework checkpoint/resume、AutoGen human-in-the-loop 都强调 run continuation 和状态恢复。对 doWill 的启示：approve/clarify 后应恢复同一个 run，不应制造新的对话语义。
- MCP spec 把 tools/resources/prompts/lifecycle/auth 分边界。对 doWill 的启示：plan approval 不能绕过 tool permission、plugin/MCP manifest validation、path safety。
- OpenHands、SWE-agent 等开源代码 agent 的核心是事件流、执行环境、命令接口、sandbox、状态恢复、验证闭环。对 doWill 的启示：UI 好看不够，必须有可审计 event log 和验证后的终态。
- ReAct、Plan-and-Solve、ReWOO、Reflexion、CodeAct、LLMCompiler 等论文共同说明：推理、计划、行动、观察、反思/重规划可以分层，但必须有明确的 action/observation 边界。对 doWill 的启示：不能把“模型说我将执行”当成已经执行，也不能把“模型问问题”当成普通结果。

参考链接：

- OpenAI Agents SDK: https://openai.github.io/openai-agents-python/
- OpenAI Agents practical guide: https://cdn.openai.com/business-guides-and-resources/a-practical-guide-to-building-agents.pdf
- Anthropic Building Effective Agents: https://www.anthropic.com/engineering/building-effective-agents
- Claude Code docs: https://docs.anthropic.com/en/docs/claude-code/overview
- LangGraph interrupts: https://docs.langchain.com/oss/python/langgraph/interrupts
- Microsoft Agent Framework checkpoint/resume: https://learn.microsoft.com/en-us/agent-framework/tutorials/workflows/checkpointing-and-resuming
- AutoGen human-in-the-loop: https://microsoft.github.io/autogen/stable/user-guide/agentchat-user-guide/tutorial/human-in-the-loop.html
- MCP specification: https://modelcontextprotocol.io/specification/
- OpenHands: https://github.com/All-Hands-AI/OpenHands
- SWE-agent: https://github.com/SWE-agent/SWE-agent
- ReAct: https://arxiv.org/abs/2210.03629
- Plan-and-Solve: https://arxiv.org/abs/2305.04091
- ReWOO: https://arxiv.org/abs/2305.18323
- Reflexion: https://arxiv.org/abs/2303.11366
- CodeAct: https://arxiv.org/abs/2402.01030
- LLMCompiler: https://arxiv.org/abs/2312.04511

## 4. 目标契约：生产级 Plan/Auto 必须满足的不变量

### 4.1 Run 是唯一执行实例

每个用户任务必须对应一个 `TaskRun`。审批、澄清、重规划、执行、验证、取消都必须绑定同一个 `run_id`。UI 不得通过自然语言内容推断 run。

```mermaid
stateDiagram-v2
  [*] --> Intake
  Intake --> Classifying
  Classifying --> Planning: needs plan
  Classifying --> Executing: direct safe work
  Planning --> BlockedOnClarification: missing required input
  Planning --> AwaitingPlanApproval: plan created
  BlockedOnClarification --> Planning: clarification submitted
  AwaitingPlanApproval --> ReadyToExecute: approve(run_id, plan_id, revision)
  AwaitingPlanApproval --> Rejected: reject
  ReadyToExecute --> Executing: resume same run
  Executing --> BlockedOnClarification: execution needs human input
  Executing --> Replanning: material drift or failed evidence
  Executing --> Verifying: final response or tool sequence complete
  Verifying --> Completed: evidence satisfies plan
  Verifying --> Replanning: evidence failed and budget remains
  Verifying --> Blocked: evidence failed and needs human decision
  Replanning --> AwaitingPlanApproval: material revision
  Replanning --> Executing: non-material repair
  Intake --> Cancelled
  Planning --> Cancelled
  AwaitingPlanApproval --> Cancelled
  Executing --> Cancelled
```

### 4.2 Plan 是 run 的当前控制面，不是 UI 卡片缓存

`TaskPlan` 必须是 `TaskRun.active_plan_id` 指向的当前 revision。旧 revision 只能作为历史，不得再有 actionable button。

```mermaid
stateDiagram-v2
  [*] --> Draft
  Draft --> Blocked: clarification requested
  Draft --> AwaitingApproval: plan materialized
  Blocked --> Draft: clarification received, regenerate
  AwaitingApproval --> Approved: user approves current revision
  AwaitingApproval --> Rejected
  Approved --> Running: runtime resumes
  Running --> Done: TaskRunCompleted
  Running --> Blocked: human input required
  Running --> Superseded: material replan
  Running --> Failed
  Running --> Cancelled
```

### 4.3 终态事件必须可收敛

当 run 到达 `Completed/Failed/Cancelled/Rejected/Blocked` 这类终态或半终态时：

- `session.active_run_id` 必须清理或指向明确的 blocked run。
- `session.plan.status` 必须与 run status 一致。
- 当前 plan revision 的所有 steps 必须进入明确状态：`done/failed/cancelled/blocked/skipped/superseded` 之一。
- UI 不能再从旧 `awaiting_approval` card 显示“开始执行”。
- 进度面板不能显示 running/pending 圆点，除非 run 真的处于 waiting/executing。

当前协议缺少 step-level `blocked/skipped/superseded`，因此这部分需要协议兼容扩展。

### 4.4 澄清和确认必须是 typed interrupt

任何需要用户判断的项目都必须走结构化事件：

- `HumanInputRequested` 或扩展后的 `PlanClarificationRequested`
- 包含 `run_id`、`plan_id`、`plan_revision`、`request_id/clarification_id`
- 包含 `items[]`
- 每个 item 有 `id/question/options/allow_free_text/required/default_response`
- UI 允许左右切换、返回修改、一次提交
- 后端收到 structured response 后恢复同一个 run

禁止路径：

- 把 “请选择 A/B/C” 写成普通 assistant message 后继续执行。
- UI 用正则识别文本里的问题。
- 把多项确认拼成一段自然语言后让模型重新解释。

### 4.5 Trace 必须按 run_id 连续

用户点击“开始执行”后，应看到同一个 run 的连续 trace：

1. 已生成计划。
2. 用户批准 plan revision。
3. Runtime resumes same run。
4. AgentStatus 显示“先查看/准备/下一步”。
5. RunActivity 显示 file read/search/command/edit/verification。
6. Final response。
7. TaskRunCompleted / plan done。

不要求暴露模型私有推理，但必须显示公开的行动叙事和工具进度。当前 `progress_narration` 和 `RunActivity` 已有基础，缺的是事件合并、终态识别和审批前后 trace 保留。

## 5. 具体根因分析

### 5.1 “开始执行”按钮残留

按钮残留不是按钮本身的问题，而是 card projection 仍然满足：

```ts
planCard.actionable &&
Boolean(planCard.actionRef) &&
planCard.approvalRequired &&
planCard.status === "awaiting_approval"
```

可能链路：

1. Core 只发了普通 `Done` 或 final `RunActivity`，没有发 `TaskRunCompleted`。
2. Core 发了 `TaskRunCompleted`，但 UI 的 chat-runtime 分支不把它当 terminal。
3. `TaskRunCompleted` run_id 和 plan card run_id 不一致，`updatePlanIdentity` 找不到目标 card。
4. Session snapshot 还是旧 `AwaitingApproval`，`selectPlanCardViews` 重新 upsert 后盖住 live terminal projection。
5. 多个 plan card 并存，`latestActionableKey` 选到了旧的 awaiting card。
6. `approval_required` 没在 terminal projection 中强制 false。

修复原则：

- 后端终态是主修复，前端 actionability 是防御。
- `TaskRunCompleted`、`TaskPlanUpdated(Done)`、step terminal events 的顺序要确定。
- UI actionability 只允许 current active run/current plan revision，且 terminal run 禁止 action。
- Snapshot 不得覆盖更新时间更晚的 terminal event。

### 5.2 进度面板绿色圆点未完成

当前面板直接展示 step.status。如果最终结果已经生成但步骤还 pending/running，UI 没有依据判断这是“真的还没做”还是“已经完成但后端没收敛”。

真实情况必须分开：

- 如果 final response 只是模型总结，但 plan evidence 不满足，应进入 `Verifying -> Blocked/Replanning/Failed`，不能显示完成。
- 如果 final response 确实完成 plan，后端必须发 step completion 和 `TaskRunCompleted`。
- 如果某些步骤被新 plan 取代，应标记 `superseded/skipped`，不能留 pending。
- 如果执行中等待用户确认，应标记 `blocked`，不能显示成运行绿点。

修复原则：

- 增加 step terminal vocabulary，或至少增加 projection 层的 explicit terminal reason。
- `complete_task_plan_if_running` 成功时必须保证所有 plan steps 的状态收敛。
- `TaskRunCancelled/Failed/Blocked` 时也要给 running/pending steps 一个明确 terminal/provisional 状态。

### 5.3 点击执行后 trace 不连续

当前 UI 审批流程：

1. `api.approveTaskPlan(...)`
2. `refreshSnapshot(...)`
3. `clear_transient_run_state(commitStreamingText: true)`
4. `api.resumeTaskPlan(...)`

问题：

- 第 3 步在 resume 前清掉当前 streaming/live 状态。
- 审批和 resume 是两个 IPC 调用，中间任何刷新/事件延迟都会出现短暂错误态。
- run trace selector 对 terminal event 的理解不一致，导致审批前 blocked final_response 可能被当成一段已结束 run，而 resume 后又像另一段。

修复原则：

- 后端提供单一 `approve_plan_and_resume` 或更通用 `submit_run_action`。
- 前端审批时不清空该 run 的 trace，只追加一条 approval action row。
- run trace 分组以 `run_id` 为主，不以当前 active boolean 或最后一条 `Done` 为唯一边界。
- blocked-for-approval 是等待用户输入，不是普通 final answer。

### 5.4 澄清/确认被当成输出

当前 `AskClarification` 先发 typed event，再调用 `finish_control_run` 写出 assistant 文本。这会造成两个坏处：

- UI 可能显示一张 clarification card，同时聊天里还有一段“请确认...”文本。
- 如果 card event 丢失或投影未绑定，用户只能看到普通输出，无法提交确认。

执行中 `Clarify` step 的处理更危险：它从模型 final text 中截取 question，然后补发 clarification event。这是兜底，不应作为主要机制。

修复原则：

- 澄清请求不应该经过普通 final assistant message。
- 模型规划输出必须按 schema 产出 clarification items。
- 如果模型在执行中生成疑问文本，runtime 要在写入 message/text_delta 前拦截为 typed interrupt。
- UI 提交的不是一段“自然语言回答”，而是 `items: [{ item_id, response_text }]`。

## 6. 不应采用的修修补补

以下做法会短期遮住问题，但会让状态更乱：

- 只在前端看到 `assistant_message_completed` 后隐藏“开始执行”。
- 通过文本包含“完成/已执行/Done”来改 plan 状态。
- 把 clarification 的问题用正则从 assistant 文本里抓成卡片。
- 在 `PlanApprovalCard` 里加更多特例条件，而不修 run/plan terminal event。
- 审批后强制 `setTimeout(refreshSnapshot)` 等待后端。
- 把所有 step 在最终回答时直接标记 done，不检查 evidence。
- 为某一种截图里的文案或状态硬编码 CSS 颜色。
- 让 Desktop UI 直接决定任务是否该执行、是否该重规划。
- 让 plan approval 代替 shell/file/plugin/MCP 权限。

## 7. 分阶段改造计划

### Phase 0: 复现和事件取证

目标：在动代码前拿到用户场景的真实 event sequence，确认是“终态没发”“终态没投影”“snapshot 覆盖”“多 card 选错”中的哪几类。

需要做：

1. 在 Desktop 调试入口或现有 session store 增加只读导出步骤：导出某个 session 的 runtime events，包含 `sequence/type/run_id/session_id/payload.plan.status/payload.status`。
2. 捕获用户场景：
   - Plan created
   - Plan approval requested
   - User clicks execute
   - Resume starts
   - Tool/agent activity
   - Final response
   - TaskRunCompleted or absence
   - Snapshot plan final status
3. 写成测试 fixture，禁止靠人工截图判断。

涉及文件：

- `crates/opend-session/src/lib.rs`
- `crates/opend-desktop/src/app.rs`
- `apps/desktop-ui/src/__tests__/App.test.tsx`
- `apps/desktop-ui/src/__tests__/runtimeTraceProjection.test.ts`

交付物：

- 一个最小事件 fixture。
- 一个失败测试：当前代码会显示残留 Start execution 或 progress pending。

### Phase 1: 协议补齐和兼容策略

目标：协议能表达所有真实状态，不逼 UI 猜。

建议改动：

1. 扩展 `TaskPlanStatus`：
   - `Blocked`: 当前 step 等待用户输入、权限或外部条件。
   - `Skipped`: 因 replan 或非必要路径被跳过。
   - `Superseded`: 因新 plan revision 替代。
2. 扩展 `TaskPlanClarification`：
   - 保留旧字段 `question/options/allow_free_text` 兼容旧 UI。
   - 新增 `items: Vec<TaskPlanClarificationItem>`。
   - 新增 `kind`: `clarification | confirmation | choice | review`。
   - 新增 `submit_mode`: `all_required | any_one | optional`。
3. 新增结构：

```rust
pub struct TaskPlanClarificationItem {
    pub id: ClarificationItemId,
    pub question: String,
    pub options: Vec<TaskPlanClarificationOption>,
    pub allow_free_text: bool,
    pub required: bool,
    pub default_response: Option<String>,
}

pub struct PlanClarificationResponseItem {
    pub item_id: ClarificationItemId,
    pub response_text: String,
}
```

4. `PlanClarificationReceivedPayload` 支持 structured items，同时保留旧 `response: String` 作为兼容字段。
5. 明确 `TaskRunTerminalPayload` 的语义：run terminal 必须伴随 active plan projection terminal。

涉及文件：

- `crates/opend-protocol/src/session.rs`
- `crates/opend-protocol/src/event.rs`
- `crates/opend-protocol/tests/golden.rs`
- `apps/desktop-ui/src/types.ts`

兼容要求：

- 旧 session 没有 `items` 时，UI 使用单题 fallback。
- Golden tests 覆盖新增 enum 值和 payload。
- 不删除旧字段，避免破坏已保存 session。

### Phase 2: Session projection 变成强一致收敛层

目标：同一事件日志投影出的 run/plan 状态唯一且可恢复。

建议改动：

1. 在 `project_task_plan_event` 中定义事件优先级：
   - terminal run event 不得被旧 timestamp 的 `TaskPlanUpdated(AwaitingApproval/Approved/Running)` 覆盖。
   - `TaskRunCompleted` 必须把 active plan status 置 `Done`，并将未终态步骤收敛为 `done/skipped`，具体取决于 evidence。
   - `TaskRunFailed` 把 running step 标记 failed，把 pending step 标记 skipped 或 blocked。
   - `TaskRunCancelled` 把 running step 标记 cancelled，把 pending step 标记 skipped/cancelled。
2. `PlanStepStarted` 应把 plan lifecycle 投影到 `Running`，除非 plan 已 terminal。
3. `PlanClarificationRequested` 应把当前 step 标记 `Blocked`，如果能定位 step。
4. `PlanClarificationReceived` 不应只改 run status，也应清理 plan.clarification 或生成新 revision 的 Draft/Planning 中间态。
5. 增加 session projection tests：
   - terminal event after awaiting plan
   - stale plan update after terminal
   - step started implies plan running
   - clarification request blocks plan and step
   - reload after desktop restart preserves blocked/awaiting/done

涉及文件：

- `crates/opend-session/src/lib.rs`
- `crates/opend-protocol/src/session.rs`
- `crates/opend-session` 相关 tests

### Phase 3: Core run-control 统一阻塞、审批、恢复、完成

目标：Core 是唯一状态机权威，任何用户确认都是 interrupt/resume。

建议改动：

1. 把 `finish_control_run` 分成两类：
   - `finish_user_visible_answer_run`: 用于普通最终回答。
   - `finish_waiting_for_user_run`: 用于 approval/clarification/permission-like run wait，不写 assistant message，不发普通 `Done`，只发 typed wait activity。
2. `AskClarification` 分支不要调用会 append assistant message 的 `finish_control_run`。
3. `block_plan_clarification_response_if_needed` 前移到 text delta 持久化之前，避免模型疑问作为普通输出流出。
4. `complete_task_plan_if_running` 必须保证：
   - verification evidence 满足 plan done_when。
   - 所有 steps 收敛。
   - 发 `TaskPlanUpdated(Done)` 或明确由 `TaskRunCompleted` 投影出 Done。
   - 如果 evidence 不足，进入 `Verifying -> Blocked/Replanning/Failed`，而不是让 UI 看起来既有结果又未完成。
5. `advance_plan_step_after_tool` 不能只依赖“第一个 running 或 pending step”。长期应按 `current_step_id` 或 execution cursor 推进，避免工具对应错步骤。
6. `pending_plan_context` 不应拼自然语言“旧 goal + 最新澄清”作为唯一上下文。应保存 structured clarification responses，并由 planner 显式读取。
7. material replan 必须创建新 revision，旧 revision `Superseded`，旧 card 不 actionable。

涉及文件：

- `crates/opend-core/src/internal.rs`
- `crates/opend-core/src/planning_control.rs`
- `crates/opend-core/src/run_control.rs`
- `crates/opend-core/src/task_compilation.rs`

需要新增/更新测试：

- clarification request does not append assistant message
- in-execution clarify step emits card before normal text persists
- approved plan resumes same run_id
- final answer without evidence blocks/replans instead of marking complete
- verified plan emits terminal run and plan status
- replan supersedes previous revision

### Phase 4: Desktop/App action API 原子化

目标：用户动作通过 typed run action 一次提交，后端负责验证和恢复。

建议新增统一 API：

```rust
submit_task_run_action({
  session_id,
  run_id,
  action: ApprovePlan {
    plan_id,
    revision,
    note
  }
})

submit_task_run_action({
  session_id,
  run_id,
  action: SubmitClarification {
    plan_id,
    revision,
    clarification_id,
    responses
  }
})
```

行为：

- ApprovePlan 在后端一个事务中：
  1. load latest session
  2. validate run_id/plan_id/revision/status
  3. append approval events
  4. mark plan approved/ready
  5. start/resume same run
  6. 返回 run_id 和 accepted event ids
- SubmitClarification 在后端一个事务中：
  1. validate blocked clarification
  2. append structured response
  3. clear blocked state or create draft revision
  4. resume same run
- 保留旧 `approve_task_plan`、`resume_task_plan`、`submit_clarification` 作为 compatibility wrappers，但 UI 改用新 API。

涉及文件：

- `crates/opend-app/src/plan_actions.rs`
- `crates/opend-desktop/src/app.rs`
- `apps/desktop-ui/src/ipc.ts`
- `apps/desktop-ui/src/__tests__/ipc.test.ts`

为什么要原子化：

- 防止前端两步调用之间清状态。
- 防止 approve 成功但 resume 失败后 UI 显示 approved 但没执行。
- 防止 active run race。
- 防止用户重复点击旧按钮。

### Phase 5: UI 投影收口

目标：UI 内部只有一个 run/plan projection，不再多套 selector 各自判断。

建议改动：

1. 在 `features/chat-runtime/domain/runtime-event.ts` 中让 `isTerminalRuntimeEvent` 识别：
   - `task_run_completed`
   - `task_run_failed`
   - `task_run_cancelled`
2. 将 `useWorkbenchController.ts` 中的 terminal 判断复用 domain helper，避免分叉。
3. 建立单一 `RunPlanViewModel`：

```ts
interface RunPlanViewModel {
  runId?: string;
  runStatus: TaskRun["status"] | AgentRunView["status"];
  terminal: boolean;
  waitingForUser: boolean;
  currentPlan?: PlanCardView;
  actionable?: {
    kind: "approve_plan" | "submit_clarification" | "cancel";
    ref: PlanActionRef;
  };
  progress: {
    visible: boolean;
    terminal: boolean;
    steps: TaskPlanStep[];
  };
  trace: RunTraceViewEntry;
}
```

4. `PlanApprovalCard` 显示 Start execution 的条件改为：
   - current run status is `awaiting_plan_approval`
   - current plan status is `awaiting_approval`
   - plan revision is latest active revision
   - run is not terminal
   - actionRef complete
5. `PlanProgressPanel`：
   - awaiting/blocked/running 时显示。
   - done 后可以隐藏，或显示“已完成”短暂总结，但不得显示 pending/running 圆点。
   - terminal failed/cancelled 显示明确失败/取消，不显示“还在执行”。
6. Snapshot 合并规则：
   - live events newer than snapshot win。
   - terminal live event always wins over non-terminal snapshot unless snapshot revision newer。
   - stale actionable card 显示只读历史，不显示按钮。

涉及文件：

- `apps/desktop-ui/src/features/chat-runtime/domain/runtime-event.ts`
- `apps/desktop-ui/src/features/chat-runtime/store/run-trace-selectors.ts`
- `apps/desktop-ui/src/features/chat-runtime/store/projection-selectors.ts`
- `apps/desktop-ui/src/useWorkbenchController.ts`
- `apps/desktop-ui/src/components/chat/OverviewView.tsx`
- `apps/desktop-ui/src/runView.ts`
- `apps/desktop-ui/src/types.ts`

### Phase 6: Codex-like 连续执行输出

目标：用户批准计划后能持续看到“先查看什么、运行什么命令、结果如何”的公开行动流。

当前已有基础：

- `AgentStatusPhase::ProgressNarration`
- `RunActivityKind` 包含 file read/search/edit/command/verification 等
- `tool_activity_payload` 能把工具调用转成 summary row

需要补齐：

1. 审批 action 自身显示为 trace row：
   - “Plan approved”
   - “Resuming execution”
2. `approvePlan` 不再 `clear_transient_run_state`，而是保持同一 run trace。
3. `RunTraceView` 按 run_id 合并：
   - plan creation/waiting
   - approval
   - resume
   - progress narration
   - tool activity
   - verification
   - final response
4. `progress_narration` 不持久化为普通 assistant message，只显示在 trace。
5. 如果模型只说“我将查看 X”但没有工具调用，Core 已有 retry 机制，应继续强化测试，防止用户看到空转。
6. 若执行被 clarification interrupt，trace 显示“等待用户确认”，并保留之前所有工具行。

涉及文件：

- `crates/opend-core/src/internal.rs`
- `apps/desktop-ui/src/features/chat-runtime/store/run-trace-selectors.ts`
- `apps/desktop-ui/src/components/chat/OverviewView.tsx`
- `apps/desktop-ui/src/store.ts`

### Phase 7: 多项确认卡片和统一提交

目标：满足“卡片左右切换，用户可以返回修改，统一提交，融入计划执行”。

UI 当前已有 `PlanClarificationReview` 的大部分交互。后端和协议需要补齐。

协议：

- `TaskPlanClarification.items[]`
- 每个 item 可选 options/free text/required/default
- response payload 是 structured items，不是单段 string

Core：

- planner 输出 JSON schema：

```json
{
  "kind": "confirmation",
  "items": [
    {
      "id": "target",
      "question": "确认要修改哪个目标？",
      "options": [
        { "label": "当前文件", "response_text": "..." }
      ],
      "allow_free_text": true,
      "required": true
    }
  ]
}
```

- schema 解析失败时使用 deterministic fallback。
- 用户提交后，responses 存入 event log。
- 重新规划时引用 structured responses。

UI：

- 保留左右切换。
- 增加 item completion indicator。
- 允许返回修改。
- 最后一页统一提交。
- busy/runInProgress 时禁用但不清空本地草稿。
- 如果 stale revision，卡片变只读并提示刷新。

涉及文件：

- `crates/opend-protocol/src/session.rs`
- `crates/opend-protocol/src/event.rs`
- `crates/opend-core/src/internal.rs`
- `crates/opend-core/src/planning_control.rs`
- `crates/opend-app/src/plan_actions.rs`
- `crates/opend-desktop/src/app.rs`
- `apps/desktop-ui/src/types.ts`
- `apps/desktop-ui/src/components/chat/OverviewView.tsx`
- `apps/desktop-ui/src/useWorkbenchController.ts`

### Phase 8: 验证、重规划和完成语义

目标：避免“模型说完成”和“系统完成”混淆。

规则：

- `Done` 表示模型回合完成。
- `TaskRunCompleted` 表示任务运行完成。
- `TaskPlanLifecycleStatus::Done` 表示计划完成。
- UI 的“任务完成”只能由 `TaskRunCompleted` 或投影后的 plan done 触发，不能只看 `Done`。

Core 需要：

1. `Done` 后如果 active plan running，则必须进入 `complete_task_plan_if_running`。
2. 验证失败：
   - 非材料偏差可内部 repair，记录 activity。
   - 材料偏差进入 replan approval。
   - 缺少用户输入进入 clarification。
   - budget 耗尽进入 blocked/failed。
3. 每次 verification/replan 都发 user-visible activity。

UI 需要：

- final answer 可以出现，但 plan progress 必须显示 verification 状态，直到 `TaskRunCompleted`。
- 如果 verification failed，显示“需要重规划/需要确认”，而不是继续显示执行按钮。

涉及文件：

- `crates/opend-core/src/run_control.rs`
- `crates/opend-core/src/internal.rs`
- `crates/opend-session/src/lib.rs`
- `apps/desktop-ui/src/features/chat-runtime/store/projection-selectors.ts`
- `apps/desktop-ui/src/components/chat/OverviewView.tsx`

### Phase 9: 测试矩阵

Rust 协议测试：

```powershell
cargo test -p opend-protocol golden
```

Rust session projection：

```powershell
cargo test -p opend-session task_plan
```

Rust core run-control：

```powershell
cargo test -p opend-core planning_control
cargo test -p opend-core run_control
cargo test -p opend-core progress_narration
```

Desktop app action：

```powershell
cargo test -p opend-app plan_actions
cargo check -p opend-desktop
```

UI focused tests：

```powershell
npm run test --prefix apps/desktop-ui -- --run apps/desktop-ui/src/__tests__/App.test.tsx
npm run test --prefix apps/desktop-ui -- --run apps/desktop-ui/src/__tests__/runtimeTraceProjection.test.ts
npm run test --prefix apps/desktop-ui -- --run apps/desktop-ui/src/__tests__/runView.test.ts
npm run test --prefix apps/desktop-ui -- --run apps/desktop-ui/src/__tests__/ipc.test.ts
```

Baseline handoff checks from repository guidance:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
```

新增必须覆盖的场景：

1. Plan awaiting approval 后只显示一个 Start execution，旧 revision 无按钮。
2. Approve 后 same run trace 保留 plan creation 和 approval rows。
3. Resume 后 progress narration 和 tool activity 追加到同一个 run。
4. Final response 后，如果 verification 通过，plan done，progress panel 不再显示 running/pending。
5. Final response 后，如果 verification 不通过，进入 blocked/replan，不显示 Start execution 旧按钮。
6. Clarification requested 不产生 ordinary assistant message。
7. 多项 clarification items 可以左右切换、返回修改、一次提交。
8. Stale clarification revision 提交被拒绝，UI 卡片只读并刷新。
9. Desktop restart 后 awaiting approval/blocked/done 状态可恢复。
10. `task_run_completed` 被所有 UI terminal selectors 识别。
11. Tool permission 仍独立弹出，plan approval 不绕过权限。
12. Cancel run 后 progress steps 不再 pending/running。

## 8. 每个用户问题的验收标准

### 8.1 计划已生成结果但还有执行按钮

验收：

- 当 `TaskRunCompleted` 到达后，任何同 run/current plan revision 的 `PlanApprovalCard` 不再显示 Start execution。
- 如果旧 plan revision 仍在消息历史里，只能显示只读历史。
- 即使 snapshot 延迟返回旧 `awaiting_approval`，live terminal projection 仍优先。
- 测试中故意乱序投递旧 `TaskPlanUpdated(AwaitingApproval)`，按钮也不会复活。

### 8.2 左下进度绿点未完成

验收：

- run terminal 后 progress panel 不出现 running/pending 圆点。
- completed run 的所有 steps 显示 done/skipped/superseded 等明确终态。
- blocked run 显示 blocked，不显示“正在执行”的绿色动效。
- verification 未通过时，面板显示 blocked/replanning/failed，而不是完成。

### 8.3 点击执行后过程不显示

验收：

- 点击 Start execution 后，计划卡下方或当前 assistant trace 中保留：
  - plan created
  - approval submitted
  - resume started
  - progress narration
  - tool calls
  - verification
  - final result
- 不因为 `clear_transient_run_state` 清空同一 run 的 trace。
- 同一 run_id 在前端只有一个 trace group。
- 用户刷新 Desktop 后，历史 trace 能从 event log 恢复。

### 8.4 疑问/确认被当成输出

验收：

- 澄清/确认只显示为卡片，不作为普通 assistant final answer。
- 卡片支持多项、左右切换、返回修改、统一提交。
- 提交前 runtime 不继续执行需要该输入的步骤。
- 提交后同一 run 恢复，trace 保留“用户已提交确认”。
- 如果模型输出疑问文本，runtime 在持久化普通消息前拦截为 typed interrupt。

## 9. 风险和迁移

风险：

- 协议 enum 新增值会影响 golden tests 和旧 session 兼容。
- UI selector 收口可能触发大量快照测试变化。
- approve/resume 原子化可能改变 IPC 调用时序，需要兼容旧命令。
- 如果一次性改太多，容易把真实 root cause 淹没。

缓解：

- 先加失败测试和 event fixture。
- 协议新增字段用 serde default，旧字段保留。
- 旧 IPC command 保留一段时间，UI 先迁移到新 action API。
- 每一阶段都跑 focused tests，再跑 baseline。
- 避免重构无关 UI、样式和文案。

回滚：

- 如果新 action API 有问题，UI 可临时回退旧 approve/resume wrappers。
- 协议新增字段保持向后兼容，不需要删除旧 session。
- Projection 改动用测试 fixture 锁定，失败时回滚单一 projection 模块。

## 10. 最小可执行修复顺序

推荐实际实施顺序：

1. 加复现测试：构造用户当前 4 个现象的 event sequence。
2. UI terminal helper 补齐 `task_run_completed/task_run_failed/task_run_cancelled`，让所有 selector 共用。
3. 修 `approvePlan/sendPlanClarification` 的 trace 清理时机，先保证点击后 trace 不断。
4. 修 `AskClarification` 不写普通 assistant message。
5. 修 session projection 的 terminal 优先和 step 收敛。
6. 增加 protocol 的 multi-item clarification，并让 UI 使用 structured response。
7. 原子化 Desktop run action API。
8. 强化 Core verification/replan/block terminal 不变量。

这个顺序的原因：先用测试钉住用户可见 bug，再收敛 UI 终态识别，随后修后端 typed interrupt 和 projection，最后补完整协议和 action API。这样不是硬编码截图，也不会一次性大爆炸。

## 11. 文件级改造清单

### 必改核心文件

- `crates/opend-protocol/src/session.rs`
  - 扩展 step status。
  - 扩展 clarification items。
  - 保留旧字段兼容。
- `crates/opend-protocol/src/event.rs`
  - 扩展 clarification received payload。
  - 明确 terminal payload 语义。
- `crates/opend-session/src/lib.rs`
  - terminal projection priority。
  - step terminal convergence。
  - clarification blocked projection。
- `crates/opend-core/src/internal.rs`
  - 拆分 final answer 和 waiting-for-user finish。
  - clarification 不写普通 assistant message。
  - 完成验证和 terminal event 顺序。
  - trace activity 补齐。
- `crates/opend-core/src/planning_control.rs`
  - structured clarification context。
  - 避免自然语言 pending plan 拼接成为主要状态。
- `crates/opend-core/src/run_control.rs`
  - run/plan invariant helpers。
  - step transition 和 verification failure resolution。
- `crates/opend-app/src/plan_actions.rs`
  - structured clarification response。
  - approve/clarify action validation。
  - 可选新增 unified run action。
- `crates/opend-desktop/src/app.rs`
  - 原子 approve-and-resume / submit-run-action。
  - 兼容旧 Tauri command。
  - active run race 处理。
- `apps/desktop-ui/src/types.ts`
  - 同步协议类型。
- `apps/desktop-ui/src/features/chat-runtime/domain/runtime-event.ts`
  - 统一 terminal event helper。
- `apps/desktop-ui/src/features/chat-runtime/store/run-trace-selectors.ts`
  - same-run trace merge。
  - waiting approval/clarification rows。
- `apps/desktop-ui/src/features/chat-runtime/store/projection-selectors.ts`
  - 共用 terminal semantics。
- `apps/desktop-ui/src/useWorkbenchController.ts`
  - approve/clarify 不清 trace。
  - plan card projection 使用 RunPlanViewModel。
  - stale snapshot 不覆盖 terminal live event。
- `apps/desktop-ui/src/components/chat/OverviewView.tsx`
  - Start execution actionability 使用 current run/plan view。
  - progress terminal/blocked 显示。
  - clarification review 提交 structured items。
- `apps/desktop-ui/src/store.ts`
  - transient clearing 不破坏 run_id trace。

### 应更新测试文件

- `crates/opend-protocol/tests/golden.rs`
- `crates/opend-session/src/lib.rs` 内相关 tests 或新增 test module
- `crates/opend-core/src/internal.rs` 内 runtime tests
- `crates/opend-app/src/plan_actions.rs` tests
- `apps/desktop-ui/src/__tests__/App.test.tsx`
- `apps/desktop-ui/src/__tests__/runtimeTraceProjection.test.ts`
- `apps/desktop-ui/src/__tests__/runView.test.ts`
- `apps/desktop-ui/src/__tests__/ipc.test.ts`
- `apps/desktop-ui/src/__tests__/useWorkbenchController.test.ts`

### 暂不应改动的范围

- 不改文件执行权限、path safety、checkpoint、secret redaction 的安全策略，除非测试证明 plan approval 绕过了它们。
- 不恢复已删除的 frontend `request-control` 决策树。
- 不重设计整个 Desktop UI 视觉。
- 不把 orchestration engine 变成第二套执行 runtime。
- 不动无关文档和样式格式化。

## 12. 工业标准检查表

实现完成前必须逐项回答：

- 是否每个用户动作都有 stable IDs：session_id/run_id/plan_id/revision/action_id？
- 是否所有危险副作用仍走 permission engine？
- 是否 run terminal 和 plan terminal 可以从 event log 重放恢复？
- 是否旧 revision 永远不可操作？
- 是否 blocked clarification 不会作为普通 assistant output？
- 是否 approval/clarification resume 是 same run，而不是新消息语义？
- 是否 UI terminal helper 只有一套？
- 是否 progress panel 的每个圆点都有明确状态含义？
- 是否 verification failure 有用户可见路径？
- 是否所有新增 protocol 字段都有 serde default/golden tests？
- 是否有乱序/stale snapshot 测试？
- 是否有 Desktop restart 恢复测试？

## 13. 最终期望体验

用户发起任务后：

1. 系统生成计划，显示计划卡和左侧进度面板。
2. 如果需要确认，显示结构化卡片；用户可以左右切换、返回修改、统一提交。
3. 用户点击开始执行后，按钮立即进入已提交/恢复状态，不消失成空白，也不清掉之前过程。
4. 运行过程持续输出公开 trace：正在检查文件、运行命令、编辑文件、验证结果。
5. 如果遇到疑问，运行暂停，显示确认卡，用户提交后继续同一 run。
6. 最终结果生成后，系统进入验证。
7. 验证通过：plan done，按钮消失，进度完成或折叠为完成摘要。
8. 验证不通过：进入 replan/blocked/failed，明确告诉用户下一步，而不是留下一个看似还能执行的旧计划按钮。

这才是接近 Codex、Claude Code、LangGraph HITL 等成熟 agent 系统的行为：不是隐藏思考链，而是保留可审计、可恢复、可交互的行动链。
