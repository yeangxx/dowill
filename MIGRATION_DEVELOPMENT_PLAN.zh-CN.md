# OpenD Rust 迁移开发文档

本文档是 `doWill` 新项目的唯一迁移开发基准。后续迁移、开发、验收都按本文档执行。

目标不是做简化版，也不是做临时 demo，而是在 `doWill` 中直接建设终局架构：

```text
Rust Core + Rust CLI + Tauri Desktop + TypeScript UI + future Rust/Go Cloud
```

旧 Python OpenD 作为功能基线、行为参考和测试参考。新项目以 Rust 版为未来主线。

## 1. 产品目标

OpenD 要做的是类 Codex 的正式 coding agent 产品，核心能力包括：

- 本地优先 runtime
- CLI
- 桌面端
- 流式模型输出
- tool calling
- 文件读取、搜索、编辑
- diff / patch
- 命令执行
- 权限确认
- session 持久化
- resume
- checkpoint / undo
- OPEND.md 项目指令
- .opendignore
- token / cost 统计
- 未来支持云平台、插件、团队协作

当前迁移阶段不做账号系统、云数据库、计费、插件市场、远程沙箱、多人实时协作，但底层接口必须预留。

## 2. 技术栈定案

最终技术栈：

```text
Core Runtime: Rust
CLI: Rust
Desktop Shell: Tauri
Desktop UI: TypeScript
Future Cloud: Rust or Go
Plugin Protocol: JSON-RPC / MCP-compatible
```

选择原因：

- Rust 适合本地文件、进程、权限、patch、session、插件边界这些高可靠核心能力。
- Tauri 适合做桌面产品，Rust 负责后端和权限边界，TypeScript 负责高质量 UI。
- TypeScript 只做界面，不做工具执行、文件写入、权限判断、session truth。
- 未来云平台可以用 Rust 复用核心，也可以用 Go 做服务端。

不再作为主线：

- Python runtime
- PySide6 desktop
- FastAPI Web Workspace
- PyInstaller packaging
- Electron 主架构
- 纯 Rust GUI 主架构

## 3. 总架构

```text
                 Future Cloud
          sync / teams / remote jobs
                      |
                   protocol
                      |
Rust CLI  ---->  Rust Core Runtime  <----  Tauri Desktop + TypeScript UI
                      |
        +-------------+-------------+
        |             |             |
      Tools        Session        Model
        |
    Permission
```

核心原则：

- `core` 不依赖 CLI。
- `core` 不依赖 desktop。
- CLI 和 desktop 共用同一个 runtime。
- 所有用户可见状态通过 protocol event 表达。
- 所有工具调用必须经过 permission。
- 所有文件写入必须可 diff、可 checkpoint、可 undo。
- session store、tool registry、permission engine、credential store 都要用 trait 抽象，未来可替换为云端或插件实现。

## 4. 新项目目录

后续源码直接在 `doWill` 下创建：

```text
doWill/
  Cargo.toml
  crates/
    opend-protocol/
    opend-core/
    opend-model/
    opend-tools/
    opend-permissions/
    opend-session/
    opend-context/
    opend-config/
    opend-credentials/
    opend-plugin/
    opend-cli/
    opend-desktop/
  apps/
    desktop-ui/
  tests/
  MIGRATION_DEVELOPMENT_PLAN.zh-CN.md
```

crate 责任：

| Crate | 责任 |
|---|---|
| `opend-protocol` | 事件、工具、权限、session、错误等共享协议类型 |
| `opend-core` | agent loop、runtime、事件流、取消、工具调度 |
| `opend-model` | 模型 provider、streaming、tool call 解析、usage |
| `opend-tools` | read/list/search/edit/apply_patch/show_diff/run_command |
| `opend-permissions` | ask/plan/auto、危险动作判断、session allow |
| `opend-session` | session、resume、checkpoint、undo、迁移旧数据 |
| `opend-context` | OPEND.md、项目地图、上下文裁剪、摘要 |
| `opend-config` | 全局/项目配置、环境变量覆盖 |
| `opend-credentials` | API key、keychain、未来团队 credential |
| `opend-plugin` | 插件接口、MCP/JSON-RPC 扩展边界 |
| `opend-cli` | CLI 入口、交互、slash commands |
| `opend-desktop` | Tauri 后端、runtime lifecycle、事件桥 |
| `apps/desktop-ui` | TypeScript 桌面 UI |

禁止依赖方向：

```text
opend-core -> opend-cli
opend-core -> opend-desktop
opend-tools -> opend-desktop
opend-session -> opend-cli
```

## 5. 旧功能迁移映射

| Python 模块 | Rust 目标 |
|---|---|
| `src/opend/agent/` | `opend-core` |
| `src/opend/model/` | `opend-model` |
| `src/opend/tools/` | `opend-tools` |
| `src/opend/permissions/` | `opend-permissions` |
| `src/opend/session/` | `opend-session` |
| `src/opend/context/` | `opend-context` |
| `src/opend/config/` | `opend-config` |
| `src/opend/cli/` | `opend-cli` |
| `src/opend/desktop/` | `opend-desktop` + `apps/desktop-ui` |
| `src/opend/web/` | 废弃，只作参考 |

## 6. 必须迁移的功能

### Core

- agent loop
- streaming response
- tool call loop
- max iteration guard
- cancellation
- interrupted stream handling
- finish_reason 透传
- usage 累计
- 错误恢复
- event stream

### Model

第一版必须支持 OpenAI-compatible：

- `api_key`
- `api_base`
- `model`
- streaming
- tool calls
- finish_reason
- usage
- retry
- timeout
- cancellation

后续 provider：

- Anthropic
- Gemini
- Ollama
- OpenRouter
- Azure OpenAI

### Tools

必须迁移：

- `read_file`
- `list_directory`
- `find_files`
- `search_files`
- `show_diff`
- `edit_file`
- `apply_patch`
- `run_command`

Rust 版要求比旧版更严格：

- 默认不能越出 project root。
- `.opendignore` 必须生效。
- 文件写入必须记录 before/after hash。
- revert 前必须校验当前 hash。
- command 默认避免 shell 字符串模式。
- shell mode 必须显式。
- stdout/stderr/exit code/timeout 必须记录。
- 输出过长必须截断。

### Permissions

必须支持：

- `ask`
- `plan`
- `auto`
- allow once
- deny once
- always allow this session
- dangerous action detection

权限系统要抽象成 `PermissionEngine`，未来支持 team policy 和 audit log。

### Session

必须支持：

- create session
- save messages
- load session
- resume by id
- resume last
- list sessions
- checkpoint
- restore checkpoint
- undo
- Python 旧 session 迁移

session store 要抽象成 trait，第一版实现 `LocalSessionStore`，未来可替换 `CloudSessionStore`。

### Context

必须支持：

- OPEND.md
- .opendignore
- project map
- token trimming
- summarization interface

### CLI

必须支持：

```bash
opend
opend --project <path>
opend --model <model>
opend --permission ask|plan|auto
opend --resume <session-id|last>
opend --version
opend config
opend config --list
opend config <key>
opend config <key> <value>
opend version
opend migrate-sessions
```

必须支持 slash commands：

```text
/help
/exit
/quit
/q
/clear
/cost
/mode
/model
/compact
/undo
/sessions
/checkpoint
/checkpoints
/restore <id>
/info
```

第一版 CLI 可以不是全屏 TUI，但功能必须完整。后续可以用 `ratatui` 做 Codex 风格终端 UI。

### Desktop

必须支持：

- project picker
- current project display
- session list
- new session
- resume session
- streaming chat
- stop generation
- permission dialog
- always allow this session
- activity timeline
- file tree
- file viewer
- file editor
- diff review
- revert change
- settings
- API key management
- model switch
- permission mode switch
- log viewer

桌面 UI 禁止：

- 直接读写项目文件
- 直接执行命令
- 自己实现权限系统
- 自己维护 session truth

## 7. 事件协议

所有客户端都消费统一事件。

事件 envelope：

```json
{
  "id": "event-id",
  "run_id": "run-id",
  "session_id": "session-id",
  "sequence": 1,
  "timestamp": "2026-04-30T00:00:00Z",
  "type": "text_delta",
  "payload": {}
}
```

必须支持事件类型：

```text
run_started
text_delta
assistant_message_completed
tool_call_start
permission_request
permission_resolved
tool_result
file_change
checkpoint_created
usage_updated
done
cancelled
interrupted
error
```

每个 run 必须且只能有一个 terminal event：

```text
done | cancelled | interrupted | error
```

必须使用 correlation IDs：

- `run_id`
- `session_id`
- `tool_call_id`
- `request_id`
- `change_id`

## 8. 开发顺序

后续迁移按这个顺序执行，不从桌面 UI 开始。

### M1: Workspace + Protocol

产物：

- Cargo workspace
- `opend-protocol`
- shared event types
- tool types
- session types
- serde tests
- JSON golden tests

验收：

- CLI、desktop、future cloud 都能依赖 `opend-protocol`。

### M2: Config + Credentials + Logging

产物：

- config loading
- env overrides
- project config
- credential store trait
- env credential store
- keychain 预留或实现
- tracing setup

验收：

- Rust app 可以加载旧项目等价配置。
- API key 不进入普通日志。

### M3: Tools

产物：

- built-in tool registry
- 8 个核心工具
- path safety
- .opendignore
- output truncation
- command execution policy

验收：

- 每个旧工具都有 Rust 等价测试。
- 安全性不低于旧 Python。

### M4: Session + Checkpoint + Undo

产物：

- local session store
- message persistence
- session list
- resume last
- checkpoint
- restore
- undo
- migrate Python sessions

验收：

- 旧 session 行为在 Rust 可用。

### M5: Model

产物：

- OpenAI-compatible provider
- streaming
- tool call parsing
- finish_reason
- usage
- retry
- timeout
- cancellation

验收：

- Rust 能跑完整 streaming + tool call 回合。

### M6: Agent Core

产物：

- AgentLoop
- Runtime
- event bus
- permission integration
- tool execution integration
- session integration
- cancellation
- interrupted stream handling
- max iteration guard

验收：

- Rust core 可以完成多步骤 coding task。

### M7: CLI

产物：

- CLI flags
- config command
- interactive loop
- slash commands
- permission prompt
- streaming terminal render

验收：

- CLI 覆盖旧 Python CLI 行为。

### M8: Desktop

产物：

- Tauri backend
- TypeScript UI
- project picker
- session list
- chat stream
- stop generation
- permission dialog
- activity timeline
- file tree
- editor
- diff review
- settings
- logs

验收：

- desktop 覆盖旧 PySide6 desktop 行为。

### M9: Packaging

产物：

- Windows build
- macOS build
- Linux build 如可行
- app metadata
- logs directory
- crash logs
- signing hooks
- release checklist

验收：

- 用户可以安装和运行 CLI + desktop。

### M10: Plugin + Cloud Skeleton

产物：

- plugin manifest types
- tool provider trait
- MCP adapter 位置
- remote session store trait
- remote event transport trait
- team permission context

验收：

- 未来云平台和插件可以在不重写 core 的前提下接入。

## 9. 未来云和插件预留接口

现在必须预留这些 trait：

```rust
trait SessionStore {
    async fn create_session(&self, input: CreateSession) -> Result<Session>;
    async fn load_session(&self, id: SessionId) -> Result<Session>;
    async fn append_event(&self, event: RuntimeEvent) -> Result<()>;
    async fn list_sessions(&self, query: SessionQuery) -> Result<Vec<SessionSummary>>;
}

trait ToolRegistry {
    fn list_tools(&self) -> Vec<ToolDefinition>;
    async fn execute(&self, ctx: ToolContext, call: ToolCall) -> ToolResult;
}

trait PermissionEngine {
    async fn check(&self, ctx: PermissionContext, action: Action) -> PermissionDecision;
}

trait CredentialStore {
    async fn get(&self, scope: CredentialScope, provider: ProviderId) -> Result<Credential>;
    async fn set(&self, scope: CredentialScope, provider: ProviderId, credential: Credential) -> Result<()>;
}

trait EventTransport {
    async fn publish(&self, event: RuntimeEvent) -> Result<()>;
}
```

第一版实现：

```text
LocalSessionStore
BuiltInToolRegistry
LocalPermissionEngine
EnvCredentialStore / KeychainCredentialStore
InProcessEventBus
```

未来实现：

```text
CloudSessionStore
PluginToolRegistry
McpToolRegistry
RemoteToolRegistry
TeamPolicyPermissionEngine
CloudAuditPermissionEngine
TeamCredentialStore
WebSocketEventTransport
SseEventTransport
QueueEventTransport
```

## 10. 工程标准

Rust 标准：

- library crate 使用 typed error。
- `thiserror` 用于库错误。
- `anyhow` 只用于 app boundary。
- 全链路使用 `tracing`。
- async runtime 使用 `tokio`。
- 协议类型全部 `serde`。
- 避免全局可变状态。
- 安全策略不要散落成 bool，尽量用明确 policy 类型。

安全标准：

- 默认禁止越出 project root。
- ignored 文件默认不可读。
- 写文件前必须 snapshot。
- revert 前必须校验 hash。
- command 必须有 timeout。
- shell execution 必须显式。
- secrets 必须从 logs/events/UI 中脱敏。

测试标准：

- protocol JSON golden tests
- tool unit tests
- session integration tests
- agent loop tests
- permission tests
- cancellation tests
- CLI smoke tests
- desktop backend smoke tests

高风险功能必须测失败路径：

- 文件写入
- patch application
- command execution
- permission deny
- cancellation
- session restore
- hash mismatch revert

## 11. 完成定义

Rust 迁移完成必须满足：

- Required 功能全部完成。
- CLI 可以独立完成 coding agent 工作流。
- Desktop 可以完成同样核心工作流。
- Core、CLI、Desktop 使用同一套 runtime。
- 文件修改可 diff、可 checkpoint、可 undo。
- 权限确认、拒绝、session allow 行为正确。
- session 可以保存、恢复、迁移。
- tool 执行安全性不低于旧 Python 版。
- protocol event 可以支撑未来远程运行。
- Python Web/PySide6 不再是主入口。

## 12. 禁止事项

- 不要把业务逻辑写进 TypeScript UI。
- 不要让 CLI 和 desktop 各写一套 runtime。
- 不要让工具绕过 permission。
- 不要让文件写入绕过 checkpoint/diff。
- 不要把 session store 写死成本地文件实现。
- 不要把 credential 写死成单个本地 API key。
- 不要为了云平台提前实现账号、计费、团队后台。
- 不要继续扩展旧 Python 桌面/Web 主线。

## 13. 第一步实际开发任务

后续开工时，第一步是在 `doWill` 中初始化 Rust workspace：

```text
doWill/Cargo.toml
doWill/crates/opend-protocol
doWill/crates/opend-core
doWill/crates/opend-config
doWill/crates/opend-credentials
doWill/crates/opend-cli
```

第一批代码目标：

- workspace 可编译
- protocol 类型存在
- error 类型存在
- logging 可用
- config 基础加载可用
- CLI 能启动并打印版本

然后按 M1 到 M10 继续迁移。
