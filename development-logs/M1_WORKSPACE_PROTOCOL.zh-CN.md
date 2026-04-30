# M1 开发日志：Workspace + Protocol

日期：2026-04-30

## 目标

按 `MIGRATION_DEVELOPMENT_PLAN.zh-CN.md` 启动 Rust 迁移主线，完成 M1 的第一批工程骨架和共享协议类型：

- Cargo workspace
- `opend-protocol`
- shared event types
- tool types
- session types
- serde tests
- JSON golden tests

同时按第一步实际开发任务创建后续 M2/M7 会依赖的基础 crates：

- `opend-core`
- `opend-config`
- `opend-credentials`
- `opend-cli`

## 已完成

### Workspace

新增 `doWill/Cargo.toml`：

- 使用 Cargo workspace 管理第一批 crates。
- 统一 workspace package metadata。
- 统一依赖版本：`serde`、`serde_json`、`thiserror`、`chrono`、`uuid`、`clap`、`tokio`、`tracing` 等。
- workspace lint 禁止 `unsafe_code`。

### opend-protocol

新增共享协议 crate：

- ID 类型：`EventId`、`RunId`、`SessionId`、`ToolCallId`、`RequestId`、`ChangeId`、`CheckpointId`
- message 类型：`MessageRole`、`Message`、`ToolCallInfo`
- usage 类型：`TokenUsage`
- tool 类型：`ToolDefinition`、`ToolCall`、`ToolContext`、`ToolResult`、`CommandOutput`、`FileChange`
- permission 类型：`PermissionMode`、`PermissionDecision`、`AllowScope`、`Action`、`PermissionRequest`
- session 类型：`CreateSession`、`Session`、`SessionMessage`、`SessionSummary`、`SessionQuery`、`CheckpointSummary`
- event envelope：`RuntimeEvent`
- event type：`run_started`、`text_delta`、`assistant_message_completed`、`tool_call_start`、`permission_request`、`permission_resolved`、`tool_result`、`file_change`、`checkpoint_created`、`usage_updated`、`done`、`cancelled`、`interrupted`、`error`
- terminal event 判断：`done | cancelled | interrupted | error`
- typed error：`ProtocolError`

设计上保持和迁移文档一致：所有用户可见状态通过 protocol event 表达，CLI、desktop、future cloud 后续都消费这套协议。

### JSON Golden Tests

新增 `doWill/crates/opend-protocol/tests/golden/text_delta_event.json`。

测试覆盖：

- `text_delta` event envelope 序列化结果必须匹配 golden JSON。
- terminal event 类型判断。
- `text_delta` payload 反序列化不会被错误匹配为其他 payload。

### opend-core

新增 core 边界 traits：

- `SessionStore`
- `ToolRegistry`
- `PermissionEngine`
- `EventTransport`

这些 trait 是后续本地实现、云端实现、插件实现的替换边界。

### opend-config

新增基础配置模型：

- `AppConfig`
- `ModelConfig`
- `PermissionConfig`
- `SessionConfig`

第一版支持默认值和项目 TOML 配置读取。

### opend-credentials

新增 credential 抽象：

- `CredentialStore`
- `CredentialScope`
- `Credential`
- `EnvCredentialStore`

第一版只实现环境变量读取，避免 API key 进入普通日志或协议事件。

### opend-cli

新增最小 CLI 入口：

- `opend`
- `opend version`
- `opend config --list`
- `opend config <key> [value]`
- `opend migrate-sessions` 占位
- `--project`
- `--model`
- `--permission ask|plan|auto`
- `--resume`

当前 CLI 只满足 M1/第一步启动和版本输出要求，完整交互式 CLI 放到 M7。

## 参考旧 Python 行为

本阶段读取了旧 Python 主线中的以下模块作为行为参考：

- `src/opend/model/base.py`
- `src/opend/tools/base.py`
- `src/opend/session/models.py`
- `src/opend/permissions/manager.py`
- `src/opend/runtime/runtime.py`

主要映射：

- `ToolCallInfo` -> `opend-protocol::ToolCallInfo`
- `ToolResult` -> `opend-protocol::ToolResult`
- `TokenUsage` -> `opend-protocol::TokenUsage`
- `SessionMessage` / `Session` -> `opend-protocol` session 类型
- Python agent events -> `RuntimeEvent` + `EventPayload`
- Python permission mode -> `PermissionMode`

## 验收状态

已完成源码和测试文件创建。

已验证：

- `cargo fmt`
- `cargo check --workspace`
- `cargo test --workspace`

验证命令使用 GNU toolchain：

```powershell
cargo +stable-x86_64-pc-windows-gnu fmt --all
cargo +stable-x86_64-pc-windows-gnu check --workspace
cargo +stable-x86_64-pc-windows-gnu test --workspace
```

说明：当前机器没有 MSVC linker `link.exe`，因此 Windows MSVC toolchain 无法完成 build script 链接。已安装 WinLibs/MinGW 和 `stable-x86_64-pc-windows-gnu` 用于本地验证。

## 后续进入 M2

M2 将继续完善：

- config loading
- env overrides
- project config
- credential store trait
- env credential store
- keychain 预留或实现
- tracing setup

当前 M2 已开始，详见 `M2_CONFIG_CREDENTIALS_LOGGING.zh-CN.md`。
