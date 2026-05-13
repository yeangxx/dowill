# Runtime Event Dictionary

本词典冻结 U4 执行流改造依赖的事件契约。UI 的正式执行过程只能从后端事实事件投影，不能从 assistant 正文或 `text_delta` 猜测工具步骤。

## 原则

- `run_activity` 是用户可见 Run Trace 的主源。
- `tool_call_start`、`tool_call_delta`、`tool_call_completed`、`tool_result` 只作为证据和 debug；其中 `tool_call_completed` 仅表示模型工具参数流结束，不表示工具执行完成。
- `permission_request` 是可操作审批的来源；自动 resolved 的 `permission_resolved` 只进入 debug/audit。
- `done`、`cancelled`、`interrupted`、`error` 是 terminal 事实；最终正文只来自消息流或 terminal payload，不进入高光条详情。
- `agent_status` 的 preflight 阶段只进入 summary/debug，除失败外不作为主步骤。

## 事件字典

| Event | 后端发出点 | 关键字段 | 前端消费 |
| --- | --- | --- | --- |
| `run_started` | `opend-core::AgentRuntime::run_agent` | `input`, `attachments` | 运行起点、thinking 空档判断、debug |
| `agent_status` | desktop preflight/runtime narration | `phase`, `stage`, `summary`, `details`, `elapsed_ms` | 顶层状态和 diagnostics；不生成主步骤 |
| `text_delta` | 模型正文流 | `text` | assistant streaming 正文；禁止进入 Run Trace 步骤 |
| `assistant_message_completed` | 模型消息完成 | `message`, `finish_reason` | 消息流和 debug；禁止当作工具完成 |
| `run_activity` | core/runtime/desktop fallback | `activity_id`, `kind`, `status`, `title`, `detail`, `target`, `visibility`, `tool_call_id`, `permission_request_id`, `evidence_event_ids` | Run Trace 主源；同一 `activity_id` upsert 同一步 |
| `tool_call_start` | 工具调用进入执行管线 | `tool_call.id`, `tool_call.name`, `tool_call.arguments` | debug/evidence，补充工具 id/name/参数 |
| `tool_call_delta` | 工具参数流增量 | `index`, `id`, `name_delta`, `arguments_delta` | debug only |
| `tool_call_completed` | 工具参数流结束 | `tool_call_info` | debug only，显示为 tool arguments completed |
| `permission_request` | runtime permission engine 需要人工审批 | `id`, `action`, `risk`, `reason`, `context` | pending permission、Run Trace permission step、inline actions |
| `permission_resolved` | permission engine 审批结果 | `request_id`, `decision`, `record` | 更新已有 permission step 或 audit；自动 resolved 不生成主步骤 |
| `tool_result` | 工具执行完成 | `tool_call_id`, `result.success`, `result.command`, `result.file_changes`, `result.error` | debug/evidence；正式步骤由对应 `run_activity` 更新 |
| `file_change` | 工具或 mutation 产生文件变更 | `change.path`, `change.diff`, `change.before_hash`, `change.after_hash` | debug/evidence；可辅助 diff 操作 |
| `checkpoint_created` | session/runtime checkpoint | `checkpoint_id` | checkpoint step 或 debug，取决于对应 `run_activity.visibility` |
| `context_compacted` | 上下文压缩 | `strategy`, `summary`, `message_count` | debug only |
| `usage_updated` | token 统计 | `usage` | debug/统计，不进主步骤 |
| `done` | run 成功终止 | `message`, `usage`, `finish_reason` | terminal final step 摘要、消息流最终正文 |
| `cancelled` | 用户或 runtime 取消 | `message` | terminal cancelled step |
| `interrupted` | recoverable/非正常中断 | `message`, `error`, `envelope` | terminal error/cancel step |
| `error` | runtime 失败 | `error`, `envelope` | terminal error step；desktop fallback 也必须补 `RunActivity(kind=error)` |

## Golden Trace 场景

- 纯文本完成：`run_started -> text_delta* -> assistant_message_completed -> done -> run_activity(final_response)`
- 读文件完成：`run_activity(file_read running) -> tool_result -> run_activity(file_read succeeded) -> done/final`
- 写文件完成：`run_activity(file_edit running) -> tool_result -> run_activity(file_edit succeeded) -> file_change -> checkpoint_created -> done/final`
- 命令失败：`run_activity(command running) -> tool_result(success=false) -> run_activity(command failed) -> error/run_activity(error)`
- 权限 allow/deny：`permission_request -> run_activity(permission blocked) -> permission_resolved -> run_activity(permission succeeded|failed) -> continue or error`
