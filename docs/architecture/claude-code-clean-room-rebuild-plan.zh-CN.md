# OpenD 对话与运行时 Clean-Room 重建计划

## 0. 结论先行

目标不是继续在现有混乱界面上修补，而是按可验收的阶段重建 OpenD 的对话工作台和 AI 运行链路。

Claude Code 的公开仓库可以作为产品行为和文档层面的参考，但不能把它的实现代码直接复制进本项目。当前官方仓库 `anthropics/claude-code` 的 `LICENSE.md` 写明 “All rights reserved”，因此本计划采用 clean-room 方式：只参考公开文档、可观察行为、命令体验和交互模式，所有代码在 OpenD 当前 Rust/Tauri/React 架构内重新实现。

参考边界：

- 可参考：公开 README、官方文档、公开命令行为、公开 UX 模式、工具权限理念、流式对话体验、项目上下文使用方式。
- 不可做：复制 Claude Code 源码、改名搬运内部模块、照抄非许可实现、把不兼容协议直接塞进 OpenD。
- 必须保留：OpenD 的协议稳定性、会话文件格式、权限审查、路径安全、diff/checkpoint、Tauri IPC 兼容面。

## 1. 当前事实

当前主链路是：

```text
apps/desktop-ui
  useWorkbenchController.ts / ipc.ts
    -> crates/opend-desktop/src/app.rs send_message
      -> run_agent_task
        -> crates/opend-core/src/internal.rs AgentRuntime::run_agent
          -> crates/opend-model/src/lib.rs ModelProvider::stream_chat
          -> tool execution / permission checks
          -> opend-session persistence
          -> opend://runtime-event
            -> runtimeEvents.ts / store.ts / runView.ts
              -> OverviewView / ChatMessage / progress UI
```

主要问题不是单一样式问题，而是职责纠缠：

- `apps/desktop-ui/src/useWorkbenchController.ts` 同时承担会话、项目、提交、附件、滚动、运行态、设置、诊断、权限、草稿任务等太多职责。
- `apps/desktop-ui/src/components/chat/OverviewView.tsx` 同时承载消息列表、运行状态、composer、书签、错误、计划和活动视图，导致对话显示和流程难以稳定。
- `apps/desktop-ui/src/runView.ts` 已经成为前端运行态投影中心，但它承担了过多补救逻辑。
- `crates/opend-desktop/src/app.rs` 是 Tauri 命令、桌面状态、运行任务、设置、能力库和会话绑定的混合体。
- `crates/opend-core/src/internal.rs` 是运行时核心，但模型轮次、工具轮次、权限轮次、上下文构建、事件发射和收口逻辑聚在一起。
- `crates/opend-model/src/lib.rs` 同时包含多 provider、协议兼容、流式解析、附件处理、工具调用解析和测试，模型交互代码需要模块化。

## 2. 目标体验

前端目标：

- 首屏就是稳定的对话工作台，不再用一堆面板拼凑主流程。
- 消息显示、流式输出、工具步骤、权限请求、错误恢复和最终回答都在同一条对话主线中可理解。
- 运行过程可折叠、可追踪，但不泄漏内部调度文本。
- 动态内容不能导致消息区抖动、跳动或遮挡。
- 旧的 `OverviewView` 逐步退出主流程，新工作台通过清晰 hooks 和组件接管。

后端目标：

- AI 调用链路变成清晰的 turn loop：准备上下文、请求模型、收集流、执行工具、追加工具结果、继续模型轮次、收口完成。
- provider 层把 OpenAI Responses、OpenAI Chat Completions、Anthropic Messages、custom-http 的请求构造和流解析拆开。
- 工具调用、权限、取消、错误、会话持久化、事件发射都有明确边界。
- 桌面端只负责 IPC、任务生命周期和事件桥接，不拥有运行时业务逻辑。

## 3. 架构原则

- Clean-room 重建，不复制外部受限许可代码。
- 保持 `send_message`、`get_session_snapshot`、`opend://runtime-event` 等公共兼容面稳定。
- UI 可以重建，但文件写入和命令执行仍然必须走后端 IPC 与权限链路。
- 运行时重构必须先加测试护栏，再拆模块。
- 每一阶段必须能单独合并、单独回滚、单独验证。

## 4. 阶段计划

### Phase 0: 行为基准与验收合同

目的：先确定要模仿的产品行为和 OpenD 自己必须保留的能力。

任务：

1. 建立 `docs/architecture/claude-code-clean-room-behavior-notes.zh-CN.md`，只记录公开文档和可观察行为，不记录源代码实现。
2. 给当前主链路补一份端到端验收清单：新会话、继续会话、流式回答、工具调用、权限弹窗、取消、错误恢复、附件、会话恢复。
3. 固化当前协议兼容面：`SendMessageInput`、`RuntimeEvent`、`SessionSnapshot`、`Message`、`ToolCallInfo`。
4. 跑一轮窄验证，记录当前 baseline。

验收：

- 文档明确哪些行为可参考、哪些代码不能复制。
- 有一份可执行的桌面主流程验收列表。
- 现有主链路的失败项被记录，而不是被静默跳过。

### Phase 1: 新对话工作台骨架

目的：不再继续修补 `OverviewView`，新建一个职责清晰的对话主界面。

建议文件：

- `apps/desktop-ui/src/components/chat/ConversationWorkbench.tsx`
- `apps/desktop-ui/src/components/chat/ConversationList.tsx`
- `apps/desktop-ui/src/components/chat/Composer.tsx`
- `apps/desktop-ui/src/components/chat/InlineRunStatus.tsx`
- `apps/desktop-ui/src/components/chat/ToolActivityList.tsx`
- `apps/desktop-ui/src/components/chat/PermissionInlineGate.tsx`
- `apps/desktop-ui/src/components/chat/ErrorRecoveryNotice.tsx`
- `apps/desktop-ui/src/components/chat/useConversationViewModel.ts`

任务：

1. 建立新组件树，但先复用当前 `SessionMessage`、`LiveRunView`、`TaskPlan`、`RuntimeEvent` 类型。
2. 把消息列表、composer、运行态、权限态、错误态拆成独立组件。
3. `useConversationViewModel` 只接收已经投影好的状态，不直接调用 Tauri。
4. 保留 `ChatMessage` 和 `MarkdownMessage` 中可用的 Markdown/代码块能力，但不继承旧布局耦合。
5. 用一个显式切换点让 `App.tsx` 从旧 `OverviewView` 切到新 `ConversationWorkbench`。

验收：

- 用户消息、assistant Markdown、流式文本、运行步骤和权限请求都能在新工作台显示。
- 消息区布局稳定，运行态变化不会挤压历史消息。
- `npm run test --prefix apps/desktop-ui -- runView App` 相关测试更新并通过。

### Phase 2: 前端状态与控制器拆分

目的：拆掉 `useWorkbenchController.ts` 的巨型职责，避免新 UI 继续被旧控制器拖乱。

建议拆分：

- `apps/desktop-ui/src/hooks/useSessionSelection.ts`
- `apps/desktop-ui/src/hooks/useRunStream.ts`
- `apps/desktop-ui/src/hooks/useComposerState.ts`
- `apps/desktop-ui/src/hooks/useProjectRegistry.ts`
- `apps/desktop-ui/src/hooks/useWorkbenchSettings.ts`
- `apps/desktop-ui/src/hooks/usePermissionBridge.ts`

任务：

1. 先抽只读 view model，不改变行为。
2. 再抽提交消息、附件、会话切换、运行流订阅。
3. 把运行中本地 optimistic user message 的逻辑收束到一个模块。
4. 删除旧控制器里的重复派生逻辑，让 `runView.ts` 或新的 view model 成为唯一投影源。

验收：

- `sendMessage` 行为不变：同一个 session/project 下提交、创建新 session、草稿任务提交都通过。
- 会话切换不会串消息。
- 运行中刷新 snapshot 不会造成重复 user/assistant 消息。

### Phase 3: 桌面后端边界拆分

目的：让 `crates/opend-desktop/src/app.rs` 从混合文件变成清晰模块。

建议模块：

- `crates/opend-desktop/src/commands/mod.rs`
- `crates/opend-desktop/src/commands/session.rs`
- `crates/opend-desktop/src/commands/project.rs`
- `crates/opend-desktop/src/commands/settings.rs`
- `crates/opend-desktop/src/commands/runtime.rs`
- `crates/opend-desktop/src/runtime_task.rs`
- `crates/opend-desktop/src/event_bridge.rs`
- `crates/opend-desktop/src/state.rs`

任务：

1. 先移动纯命令处理和 DTO，不改 Tauri command 名称。
2. 把 `run_agent_task`、panic fallback、active run cleanup、cancel token 管理移入 `runtime_task.rs`.
3. 把 `opend://runtime-event` 发射封装进 `event_bridge.rs`.
4. 保持所有 serde 字段和 alias 不变。

验收：

- `cargo check -p opend-desktop` 通过。
- `crates/opend-desktop/tests/session_binding_headless.rs` 通过。
- Tauri IPC 命令名、参数名、返回 DTO 不变。

### Phase 4: 核心运行时 turn loop 重构

目的：保留行为，拆清 AI 大模型交互主循环。

建议模块：

- `crates/opend-core/src/runtime/mod.rs`
- `crates/opend-core/src/runtime/loop.rs`
- `crates/opend-core/src/runtime/context.rs`
- `crates/opend-core/src/runtime/model_turn.rs`
- `crates/opend-core/src/runtime/tool_turn.rs`
- `crates/opend-core/src/runtime/permission_turn.rs`
- `crates/opend-core/src/runtime/events.rs`
- `crates/opend-core/src/runtime/completion.rs`

目标 loop：

```text
load session
build context
append user message
emit run_started
while not terminal:
  build model request
  stream model events
  emit text/tool deltas
  if model completed with final answer:
    persist assistant
    emit assistant_completed + done
    stop
  if model requested tools:
    persist assistant tool call
    for each tool call:
      request permission if needed
      execute tool with cancellation and limits
      persist tool result
      emit tool result activity
    continue
  if cancelled/error:
    emit terminal state
    stop
```

任务：

1. 加测试覆盖：纯文本完成、工具调用完成、权限拒绝、取消、模型错误、工具错误、历史上下文修复。
2. 把上下文构建和历史修复从 `internal.rs` 抽出。
3. 把模型流处理抽成 `model_turn`，输出结构化 `TurnOutcome`。
4. 把工具执行和权限处理抽成 `tool_turn` / `permission_turn`。
5. 保持 `AgentRuntime::run_agent` 作为公共入口，内部委托到新模块。

验收：

- `cargo test -p opend-core` 通过。
- 文本、工具、权限、取消的 runtime event 顺序稳定。
- 不再出现内部进度文本泄漏到最终回答。

### Phase 5: 模型 provider 模块化

目的：把真正与 AI 大模型交互的代码从单文件拆成可维护 provider 层。

建议模块：

- `crates/opend-model/src/provider/mod.rs`
- `crates/opend-model/src/provider/openai_responses.rs`
- `crates/opend-model/src/provider/openai_chat.rs`
- `crates/opend-model/src/provider/anthropic_messages.rs`
- `crates/opend-model/src/provider/custom_http.rs`
- `crates/opend-model/src/provider/stream.rs`
- `crates/opend-model/src/provider/tool_calls.rs`
- `crates/opend-model/src/provider/attachments.rs`
- `crates/opend-model/src/provider/compatibility.rs`

任务：

1. 先抽共享类型和 stream parser，不改外部 `ModelProvider` trait。
2. 抽 OpenAI Responses 请求构造、tool call item、function_call_output 逻辑。
3. 抽 Chat Completions 请求构造和工具调用 delta 聚合逻辑。
4. 抽 Anthropic Messages 请求构造、content block、tool_use/tool_result 逻辑。
5. 将 custom-http 的兼容解析保持为 provider adapter，而不是混在核心逻辑里。

验收：

- `cargo test -p opend-model` 通过。
- 现有 provider 兼容测试继续通过。
- 工具调用 id/call_id 对齐逻辑有独立测试。
- 附件、reasoning_content、strict schema fallback 不回退。

### Phase 6: 工具、权限与事件体验收口

目的：让工具执行看起来像一个可靠 agent，而不是内部日志堆叠。

任务：

1. 定义用户可见 activity taxonomy：读取、搜索、编辑、执行命令、验证、权限等待、错误恢复。
2. 后端只发结构化事件，前端负责本地化和展示。
3. 权限请求必须能在对话主线中看到原因、目标、命令/路径、允许范围。
4. 工具结果默认摘要化，详细原始输出放到 inspector/logs。
5. Stop/cancel 后必须清理 active run、pending permission、后台进程。

验收：

- 工具调用不会把大段 raw output 冲进主对话。
- 权限弹窗和对话内状态一致。
- stop 后不残留运行中状态。

### Phase 7: 切换、清理与删除旧路径

目的：新链路稳定后删除旧补丁和过期组件。

任务：

1. 新工作台成为默认入口。
2. 删除或降级旧 `OverviewView` 中不再使用的流程代码。
3. 清理 `useWorkbenchController.ts` 的遗留派生逻辑。
4. 更新 `docs/architecture`，记录最终链路。
5. 跑完整 baseline。

验收：

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
```

如果某项是既有 baseline 问题，必须记录具体错误和影响范围。

## 5. 第一批开发建议

第一批不要直接拆 runtime。先做最能止血且风险可控的工作：

1. 完成 Phase 0 行为基准文档和验收清单。
2. 新建 `ConversationWorkbench` 组件树，保持只读接入当前状态。
3. 用当前 `sendMessage` 和 `runtimeEvents` 链路跑通新工作台。
4. 给消息显示、流式文本、权限态和错误态补前端测试。
5. 确认新工作台可替代 `OverviewView` 后，再拆控制器。

这样做的原因：用户最痛的是对话显示和流程；后端大重构必须有 UI 端可观察的验收目标，否则会继续陷入“后端看起来动了、前端还是乱”的状态。

## 6. 明确不做

- 不复制 Claude Code 源码。
- 不把 Claude Code 的内部协议直接变成 OpenD 协议。
- 不绕过 OpenD 的权限、安全、checkpoint、diff、session 存储。
- 不在 React 里直接写文件或执行命令。
- 不为了重构改变已有 Tauri command 名称和 JSON 字段。
- 不做纯视觉换皮，必须同时解决消息流、运行流和模型/tool 交互链路。

## 7. Definition of Done

完成后应满足：

- 对话主流程稳定、清楚、可持续迭代。
- 模型流式输出、工具调用、权限、取消、错误恢复都有一致事件模型。
- 后端 AI 交互代码可按 provider 单独维护。
- 用户最终回答中不再混入内部调度文本。
- 真实桌面运行能证明从用户输入到最终结果的完整链路闭合。
