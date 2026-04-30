# M5 开发日志：Model

日期：2026-04-30

## 目标

按迁移文档推进 M5：

- OpenAI-compatible provider
- streaming
- tool call parsing
- finish_reason
- usage
- retry
- timeout
- cancellation

验收重点：

- Rust 能跑完整 streaming + tool call 回合。

## 已完成

### opend-model

新增 `opend-model` crate，并加入 workspace。

第一版包含：

- `ModelProvider` trait
- `ModelRequest`
- `ModelEvent`
- `ModelCompletion`
- `OpenAICompatibleProvider`
- `OpenAICompatibleConfig`

### OpenAI-Compatible Provider

`OpenAICompatibleProvider` 使用 Chat Completions streaming 接口：

- 默认 endpoint：`https://api.openai.com/v1/chat/completions`
- 支持自定义 `api_base`
- 支持 bearer API key
- 支持 `temperature`
- 支持 `max_tokens`
- 支持工具 schema 映射到 OpenAI `tools`
- 默认请求 `stream_options.include_usage = true`

### Streaming Parsing

当前支持解析：

- SSE `data:` 行
- `[DONE]`
- text delta
- streaming tool call delta
- finish_reason
- usage chunk

streaming tool call 会按 `index` 聚合：

- `id`
- function name
- function arguments

完成后输出 `ToolCallInfo`，并可通过 `ModelCompletion::tool_calls_as_calls()` 转换为协议层 `ToolCall`。

### Retry / Timeout / Cancellation

已接入：

- HTTP 429 / 5xx 建连阶段 retry
- reqwest request timeout
- `CancellationToken`
- streaming 过程中取消会返回 `ModelError::Cancelled`

## 测试

新增 `opend-model` 单元测试，覆盖：

- Chat Completions request body 映射
- text delta 聚合
- tool call delta 聚合
- finish_reason 透传
- usage 解析
- tool call arguments 转协议层 `ToolCall`

建议验证命令：

```powershell
cargo +stable-x86_64-pc-windows-gnu fmt --all
cargo +stable-x86_64-pc-windows-gnu test -p opend-model
cargo +stable-x86_64-pc-windows-gnu test --workspace
```

## 当前限制

- 当前测试不直接请求真实模型 API，避免依赖外部网络与真实 key。
- retry 只覆盖建连/响应状态阶段；stream 已开始后的断流会作为错误交给 M6 Agent Core 决定是否重试整个回合。
- 暂未实现 Anthropic/Gemini/Ollama 等 provider，后续按迁移计划扩展。

## 后续进入 M6 前建议

- 在 M6 `AgentLoop` 中消费 `ModelEvent`，把 text delta、tool call、usage、done 映射为统一 `RuntimeEvent`。
- 在 tool call 回合中把 `finish_reason = tool_calls` 作为继续循环信号。
- 为真实 provider 增加可注入 HTTP transport 或 mock server 集成测试。
