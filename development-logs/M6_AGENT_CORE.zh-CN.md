# M6 开发日志：Agent Core

日期：2026-04-30

## 目标

按迁移文档推进 M6：

- AgentLoop
- Runtime
- event bus
- permission integration
- tool execution integration
- session integration
- cancellation
- interrupted stream handling
- max iteration guard

验收重点：

- Rust core 可以完成多步 coding task 的核心回合：模型流式输出、工具调用、权限检查、工具结果回灌，再继续模型回合。

## 已完成

### opend-core Runtime

在 `opend-core` 中新增第一版 `AgentRuntime`：

- `RunAgentRequest`
- `RunOutcome`
- `RuntimeConfig`
- `AgentRuntime::run_agent`

`AgentRuntime` 通过 trait 注入依赖：

- `ModelProvider`
- `SessionStore`
- `ToolRegistry`
- `PermissionEngine`
- `EventTransport`

这样 core 不依赖 CLI、desktop 或具体工具实现。

### Event Bus

新增 `InProcessEventBus`：

- 实现 `EventTransport`
- 在本进程内保存已发布事件
- 可供 CLI、desktop backend 或测试读取事件序列

所有 runtime 事件都经过统一 `emit()`：

- 写入 `SessionStore::append_event`
- 发布到 `EventTransport`
- 递增 sequence

### Model Event 映射

M6 消费 M5 的 `ModelEvent`，并映射为协议事件：

- `TextDelta` -> `RuntimeEventType::TextDelta`
- `Usage` -> `RuntimeEventType::UsageUpdated`
- `Done` -> `AssistantMessageCompleted`
- 最终无工具调用时 -> `Done`

模型取消会映射为 `Cancelled`。

模型断流、解析错误或无 completion 结束会映射为 `Interrupted`。

### Tool Call Loop

当模型 completion 中包含 tool calls：

1. 发出 `ToolCallStart`
2. 发出 `PermissionRequest`
3. 调用 `PermissionEngine::check_action`
4. 发出 `PermissionResolved`
5. 权限允许后执行 `ToolRegistry::execute`
6. 发出 `ToolResult`
7. 将工具结果作为 tool message 放回下一轮模型输入

工具调用循环受 `RuntimeConfig::max_iterations` 限制。

### Permission Integration

当前第一版权限请求使用：

- `Action::ToolCall`
- `PermissionMode` 来自 `RuntimeConfig`
- `dangerous = false`
- context 中包含 tool name

如果权限返回 `Deny`：

- 发出 `Error`
- 返回 `CoreError::PermissionDenied`

### Cancellation / Interrupted / Max Iteration

已接入：

- run 开始前 cancellation 检查
- model request / stream cancellation
- interrupted stream handling
- max iteration guard

max iteration 超限时发出 `Error` 并返回 `CoreError::MaxIterationsExceeded`。

## 测试

新增 `opend-core` 单元测试，覆盖：

- 纯文本 streaming 后发出 `Done`
- tool call 回合：permission -> tool execution -> 下一轮模型 -> `Done`
- max iteration 超限路径

建议验证命令：

```powershell
cargo +stable-x86_64-pc-windows-gnu fmt --all
cargo +stable-x86_64-pc-windows-gnu test -p opend-core
cargo +stable-x86_64-pc-windows-gnu test --workspace
```

## 当前限制

- 当前 `SessionStore` trait 只有 `append_event`，还没有显式 `save_session` / message persistence API；M6 第一版通过 event append 完成 session 集成，后续可在 M7/M8 前补 runtime message persistence。
- permission dangerous 判断仍由后续权限策略增强；当前 M6 只打通 core 调用链。
- tool call delta 当前由 M5 聚合后在 completion 阶段执行，M6 暂不把每个 tool delta 作为 runtime event 暴露。
- 本机验证被 Rust Windows 工具链阻塞：GNU target 缺 `dlltool.exe`，MSVC target 缺 `link.exe`。

## 后续进入 M7 前建议

- CLI 接入 `AgentRuntime`，把 streaming event 渲染到终端。
- 增加 session message 持久化 API，避免只依赖 event replay。
- 将 `PermissionEngine` 的危险动作识别与 M3 工具 permission level 打通。
- 为 cancellation 和 interrupted 增加 CLI smoke test。
