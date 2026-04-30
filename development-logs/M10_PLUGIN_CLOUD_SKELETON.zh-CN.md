# M10 开发日志：Plugin + Cloud Skeleton

## 范围

M10 不实现真实插件运行、MCP 通讯或云平台，只预留不会迫使 core 重写的协议与 trait 边界：

- plugin manifest types
- tool provider trait
- MCP adapter 位置
- remote session store trait
- remote event transport trait
- team permission context

## 本次实现

### Plugin Manifest Types

`opend-protocol` 新增：

- `PluginManifest`
- `PluginEntrypoint`
- `PluginToolManifest`
- `PluginPermission`
- `ToolProviderKind`
- `PLUGIN_SCHEMA_VERSION`

第一版 schema version：

```text
opend.plugin.v1
```

`PluginManifest::validate()` 当前只做稳定性最低要求：

- schema version 必须匹配
- id 不能为空
- name 不能为空
- version 不能为空

### Cloud / Remote Protocol Types

`opend-protocol` 新增：

- `RemoteEndpoint`
- `RemoteAuth`
- `RemoteEventTransportKind`
- `TeamContext`
- `PermissionContext`

设计要点：

- secret 不直接放进协议对象，远程 token 用 `BearerEnv { env_var }` 形式引用。
- `PermissionContext` 可携带 project/session/team/metadata，供未来 team policy permission engine 使用。

### Tool Provider Trait

`opend-core` 新增 `ToolProvider` trait：

```rust
trait ToolProvider {
    fn provider_id(&self) -> &str;
    fn provider_kind(&self) -> ToolProviderKind;
    fn list_tools(&self) -> Vec<ToolDefinition>;
    async fn execute(&self, ctx: ToolContext, call: ToolCall) -> ToolResult;
}
```

当前 `ToolRegistry` 仍然是 runtime 使用的聚合入口；`ToolProvider` 是未来 `PluginToolRegistry`、`McpToolRegistry`、`RemoteToolRegistry` 的下层 provider 边界。

### MCP Adapter 位置

`opend-protocol` 新增：

- `McpServerConfig`
- `McpAdapterConfig`

`opend-core::mcp` 新增：

- `McpToolProviderAdapter`

当前 adapter 不连接真实 MCP server，`execute()` 返回明确失败：

```text
MCP adapter is reserved for M10 follow-up
```

### Remote Session / Event Traits

`opend-core` 新增：

- `RemoteSessionStore: SessionStore`
- `RemoteEventTransport: EventTransport`

这些 trait 只声明远程实现必须公开 endpoint / transport kind / sync or flush 边界，不改变当前本地 session store 和 in-process event bus。

### Team Permission Context

`PermissionEngine` 新增默认方法：

```rust
async fn check_with_context(
    &self,
    request: PermissionRequest,
    context: PermissionContext,
) -> PermissionDecision
```

默认实现回退到现有 `check()`，因此 CLI/desktop 的 permission engine 不需要立即修改。未来 team policy engine 可以覆盖该方法。

## 验证

新增单元测试覆盖：

- plugin manifest round-trip 与 schema validation
- team permission context JSON shape
- MCP server config JSON shape
- MCP adapter provider boundary
- remote session/event trait 可包裹当前 core 边界

当前本机仍缺少 `cargo` / `rustfmt`，因此 Rust tests 尚未实际执行。

待安装 Rust toolchain 后执行：

```powershell
cd doWill
cargo test --workspace
```

## 完成判断

M10 的验收目标是未来云平台和插件可以在不重写 core 的前提下接入。本次已经把协议类型、provider trait、remote trait、MCP adapter 位置和 team permission context 放在稳定边界上；真实实现可在后续 M11+ 作为独立 provider/store/transport 接入。
