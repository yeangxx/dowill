# plan/auto 状态与 AI 交互链路修复计划

## 1. 问题定义

当前问题不是单个按钮或提示词问题，而是“运行模式、用户本轮意图、计划生命周期、模型上下文”没有形成清晰边界：

- `RunMode::Plan` 表示用户偏好的运行策略，但不应自动表示“本轮输入是继续/修改旧计划”。
- 停止计划后，普通新消息（例如问候、独立问题）不应继承已取消计划的执行上下文。
- 显式继续、显式修改上一个任务、审批后的恢复执行，必须保留可审计、可测试的路径。
- UI 不应直接执行或修改工作区；所有执行仍由 Desktop/Core/Engine 管理。

## 2. 目标架构

采用“显式命令 + 纯策略路由 + 模型兜底”的分层：

1. UI 层只表达用户动作：普通发送、停止、审批、恢复、澄清。
2. Desktop 层负责 IPC、活动运行互斥、停止屏障、任务运行取消事件落盘。
3. Core 层负责 agent loop、计划生命周期、事件发射、模型调用。
4. Decision Engine 负责纯函数策略：判断当前 turn 是否可以使用历史/计划上下文，保护普通新消息不被模型误升级。
5. Data Engine 继续保持“模型前数据整理”职责，不承担会话路由和模型调用；后续如要扩展，可增加独立 Conversation/Turn Engine，而不是塞进 Data Engine。

## 3. 禁止方案

- 不用 `if message == "你好"` 或类似单点硬编码。
- 不靠 prompt 单独约束模型继续/不继续。
- 不让 UI 直接决定执行工具或写文件。
- 不把已终止 plan 作为所有后续消息的默认模型上下文。
- 不绕过权限、checkpoint、diff/hash、安全边界。

## 4. 修复策略

### Phase 1：计划与终止状态收口

- 停止生成时，Desktop 必须取消 active lane，并追加 `TaskRunCancelled`。
- 新消息开始前，如存在 orphaned/non-terminal task run，先落取消事件。
- 已取消、失败、完成、拒绝、superseded 的计划不得作为执行上下文注入 agent loop。

### Phase 2：Turn Context 策略

- 在 `opend-decision-engine` 增加纯策略：
  - 当前 turn 是直接回答/普通聊天，且没有显式引用、继续、替换上文意图时，不注入旧计划上下文。
  - 当前 turn 显式继续、恢复、基于上文修改、使用代词引用上文时，允许注入摘要上下文供 Intent Compiler 使用。
  - 模型输出不得把一个上下文无关的直接回答 turn 升级成修改/执行任务。
- 该策略必须是可单测的纯函数，不依赖 UI、Desktop、Core 状态。

### Phase 3：Core 路由接入

- `run_agent` 默认只处理本轮输入。
- `resume_approved_plan` 是唯一的审批后计划执行恢复入口，显式带当前 plan context。
- 普通 `send_message` 创建的新 run 不继承已取消/旧 run 的 plan context，除非 Decision Engine 判断本轮文本需要解析上文引用。
- 计划重写和新计划创建保持可区分：
  - 同 run 未审批计划的明确反馈 -> replan。
  - 新 run 的普通修改请求 -> fresh plan。
  - 普通问候/直接问题 -> direct answer，无工具、无计划面板。

### Phase 4：测试矩阵

必须覆盖：

- Plan 模式首次修改请求生成 awaiting approval plan，且不执行工具。
- Plan 模式普通问候直接回答，不创建计划。
- 停止/取消后的普通问候不继续旧计划、不注入旧 plan、不执行工具。
- 停止/取消后的显式继续可以用旧上下文生成新的可审批计划。
- 旧未审批计划下的新修改请求创建 fresh plan，不错误累加 revision。
- 审批后的 resume 走 `resume_task_plan` / `resume_approved_plan`，不追加重复用户消息。
- Desktop 新消息前能封存 orphaned task run。
- UI 停止后发送新消息会等待 stop barrier。

## 5. 验收命令

优先运行聚焦检查：

```powershell
cargo test -p opend-decision-engine intent_policy -- --nocapture
cargo test -p opend-core run_agent_does_not_continue_cancelled_plan_for_direct_chat_turn -- --nocapture
cargo test -p opend-core run_agent_uses_model_intent_to_start_fresh_plan_for_continuation_turn -- --nocapture
cargo test -p opend-core plan_run_mode_directly_answers_chat_tasks -- --nocapture
cargo test -p opend-desktop send_message_seals_orphaned_task_run_before_starting_new_run -- --nocapture
npm run test --prefix apps/desktop-ui -- --run
```

交付前按可行范围扩大到：

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opend-desktop
npm run build --prefix apps/desktop-ui
```

## 6. 当前实施清单

- [x] 补齐本计划文档。
- [x] 增加 Decision Engine 的 turn context policy 和 intent upgrade guard。
- [x] Core 使用该策略控制 `turn_intent_context_for_run`。
- [x] 更新停止后问候、显式继续、直接回答、fresh plan 测试。
- [x] 运行聚焦验证并修复当前变更导致的问题。

## 7. 实施结果

- 普通 direct-answer turn 会在 Decision Engine 层压制旧计划上下文，Core 不再把已停止计划传给 Intent Compiler。
- 显式继续、恢复、引用上文的 turn 仍可使用旧上下文生成新的可审批计划。
- 裸代词不再单独作为旧计划引用信号；必须是明确继续/修改短语，或由 baseline 判定存在缺失上下文，才允许旧上下文进入 Intent Compiler。
- Intent Compiler 的模型输出增加策略保护：上下文无关的直接回答不能被升级成修改/执行任务；真实外部能力缺口仍可进入 extend 路径。
- Desktop/UI 已保留显式 `resume_task_plan`、停止屏障和 orphaned run 封存路径；普通发送不会隐式 resume 已审批计划。

## 8. 二次回归收口

- 裸 `继续` 在 Core 已解析到旧任务目标后，后续 Intent Compiler 也以解析后的任务目标作为分类输入，避免模型把短句误判成普通回答后“回一句就停”。
- 已审批执行游标会跳过遗留 `Clarify` 步骤；即使旧计划里已经存了确认受众/范围/用途之类步骤，resume 执行也不会再触发执行期固定澄清弹窗。
- UI run trace 以当前 active run 为唯一绑定；新 run 还没有事件时不会回退展示上一轮已取消 run 的进度。
