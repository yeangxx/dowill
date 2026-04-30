# M11 开发日志：Session 状态闭环

日期：2026-04-30

## 目标

按照 `DEVELOPMENT_PLAN.zh-CN.md` 推进 M11：

- 为 `SessionStore` 增加保存或追加消息能力
- 在 agent run 中持久化 user、assistant、tool message
- 将 usage 聚合回 session
- 保持 session JSON 与 event jsonl 职责清晰
- 修正 resume 后上下文缺失的问题

## 已完成

### SessionStore 写入接口

`opend-core::SessionStore` 新增：

- `append_message(session_id, message)`
- `add_usage(session_id, usage)`

这两个接口让 core runtime 不再只追加 runtime event，而是能显式维护 session truth。

### Agent Runtime 持久化

`AgentRuntime::run_agent` 现在会：

- 在收到用户输入后立即追加 user message
- 在模型完成一轮 assistant message 后追加 assistant message
- 在工具执行后追加 tool message
- 将 completion usage 或 streaming usage 累加到 session usage

恢复 session 时，runtime 仍从 session JSON 的 messages 构造上下文，因此 resume 后能带上历史对话与工具结果。

### LocalSessionStore 实现

`LocalSessionStore` 新增：

- `append_session_message`
- `add_session_usage`

每次写入都会：

- 更新 session JSON
- 更新 `updated_at`
- 更新 `index.json`

event jsonl 继续只负责 runtime event 轨迹，不作为恢复上下文的 truth。

## 测试

新增和更新测试覆盖：

- 普通对话后 session reload 能看到 user + assistant
- tool call 后 session reload 能看到 assistant tool call + tool message
- usage 能写回 session JSON
- session list 的 `message_count` 和 usage 来自最新 session state
- event jsonl 仍能正常追加 runtime event

已执行：

```powershell
cargo fmt --all
cargo test -p opend-session
cargo test -p opend-core
cargo test --workspace --exclude opend-desktop
```

结果：

- 全部通过

## 当前边界

- usage 目前按模型返回的 usage 直接累加，尚未做跨 provider 成本估算。
- event 写入与 session 写入仍是两个文件操作，M11 已明确职责，但还没有事务型落盘。
- tool failure 的恢复策略仍留给 M15 进一步完善。

## 进入 M12 前建议

- Desktop `save_file` 必须移除直接 `std::fs::write`。
- 文件写入应复用 core/tools 的 path safety、`.opendignore`、diff/hash 结果。
- 写入前继续创建 checkpoint，写入后发出 file change event。
