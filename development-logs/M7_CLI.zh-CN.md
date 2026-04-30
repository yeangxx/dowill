# M7 开发日志：CLI

日期：2026-04-30

## 目标

按迁移文档推进 M7：

- CLI flags
- config command
- interactive loop
- slash commands
- permission prompt
- streaming terminal render

验收重点：

- CLI 覆盖旧 Python CLI 的核心行为入口，并开始消费 M6 `AgentRuntime`。

## 已完成

### CLI Runtime 组装

`opend-cli` 已接入 M2-M6 的核心 crate：

- `opend-config`
- `opend-credentials`
- `opend-model`
- `opend-core`
- `opend-tools`
- `opend-session`

无子命令启动时进入 interactive loop。

启动时会：

1. 解析 `--project`
2. 加载 config
3. 应用 `--model`
4. 应用 `--permission`
5. 创建或恢复 session
6. 创建 built-in tool registry
7. 创建 OpenAI-compatible provider
8. 创建 CLI permission engine
9. 创建 CLI event transport
10. 组装 `AgentRuntime`

### Session / Resume

支持：

- 新建 session
- `--resume last`
- `--resume <session-id-or-prefix>`
- 当前项目内 session list
- checkpoint / restore / undo
- Python session migration：`opend migrate-sessions --from <python-session-dir>`

### Interactive Loop

CLI 第一版交互循环支持：

- 用户输入普通消息后调用 `AgentRuntime::run_agent`
- 使用当前 session id
- 使用当前 project root
- 每轮结束后重新加载 session

当前 terminal render 通过 `CliEventTransport` 实现，直接消费 runtime event。

### Streaming Terminal Render

`CliEventTransport` 已渲染：

- `text_delta`
- `tool_call_start`
- `permission_request`
- `permission_resolved`
- `tool_result`
- `usage_updated`
- `interrupted`
- `error`

文本 delta 会直接输出到 stdout。

### Permission Prompt

新增 `CliPermissionEngine`：

- `auto`：允许
- `ask`：终端提示 `allow? [y/N]`
- `plan`：拒绝执行工具，保留计划模式语义

权限提示会展示 action summary：

- tool call
- file write
- command

### Slash Commands

已支持：

- `/help`
- `/exit`
- `/quit`
- `/q`
- `/clear`
- `/cost`
- `/mode [ask|plan|auto]`
- `/model [name]`
- `/compact`
- `/undo`
- `/sessions`
- `/checkpoint [label]`
- `/checkpoints`
- `/restore <id>`
- `/info`

`/compact` 当前为占位提示，后续接入 context compaction。

### Config / Version / Migration

保留并扩展：

- `opend version`
- `opend config --list`
- `opend config <key> [value]`
- `opend migrate-sessions --from <path>`

## 测试

新增 CLI 单元测试，覆盖：

- slash command parsing
- permission mode parsing

建议验证命令：

```powershell
cargo +stable-x86_64-pc-windows-gnu fmt --all
cargo +stable-x86_64-pc-windows-gnu test -p opend-cli
cargo +stable-x86_64-pc-windows-gnu test --workspace
```

本次已完成的可验证项：

```powershell
cargo +stable-x86_64-pc-windows-gnu fmt --all
cargo +stable-x86_64-pc-windows-gnu metadata --no-deps --format-version 1
```

结果：

- fmt 通过
- metadata 通过

## 当前限制

- 本机测试仍被 Windows Rust 工具链阻塞：GNU target 缺 `dlltool.exe`；MSVC target 之前也缺 `link.exe`。
- M6 `SessionStore` 目前只有 event append，没有 runtime message save trait；CLI 当前依赖 session store 已有能力与 event log，后续需要补显式 message persistence。
- `/compact` 只是占位，还没有接入 M10/M7 follow-up 的 context compaction。
- 当前 CLI 是 line-based，不是 ratatui 全屏 TUI。
- 当前没有实现用户按键即时 stop generation；底层已传入 `CancellationToken`，但 CLI 还没有异步 Ctrl-C 取消循环。

## 后续进入 M8 前建议

- 为 `AgentRuntime` 补 session message persistence API。
- 为 CLI 增加 Ctrl-C cancellation。
- 将 permission dangerous 检测与 tool permission level 打通。
- 增加 CLI smoke test：启动、发送消息、工具调用、权限拒绝、resume。
- M8 desktop 后端直接复用本次 M7 的 runtime assembly 思路。
