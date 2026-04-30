# M12 开发日志：文件修改统一链路

日期：2026-04-30

## 目标

按照 `DEVELOPMENT_PLAN.zh-CN.md` 推进 M12：

- 改造 Desktop `save_file`，移除直接 `std::fs::write`
- 统一 path safety、`.opendignore`、diff、hash、checkpoint
- 写入前自动创建 checkpoint
- 文件修改后发出 file change event
- 为 CLI、Desktop、Agent 共用同一写入 API

## 已完成

### 共享 write_file 工具

`opend-tools` 新增 built-in tool：

- `write_file`

该工具负责：

- project root 边界校验
- `.opendignore` 校验
- 自动创建父目录
- 写入 UTF-8 文件
- 生成 before hash
- 生成 after hash
- 生成 diff
- 返回 `ToolResult.file_changes`

同时新增 `PathValidator::validate_for_write`，用于支持新文件或新目录下文件的安全解析。

### Desktop 保存链路改造

Desktop backend 的 `save_file` 已从直接：

```rust
std::fs::write(...)
```

改为调用共享工具层：

```rust
BuiltInToolRegistry::execute_named("write_file", ...)
```

保存前会创建 `pre-file-save` checkpoint。保存成功后，会把 `file_change` runtime event 写入 session event jsonl，并通过 Desktop event transport 广播给 UI。

### Diff 预览复用工具层

Desktop `preview_diff` 改为复用 `show_diff`，删除了 Desktop 本地的重复 `simple_diff` 实现。

## 测试

新增和更新测试覆盖：

- `write_file` 会记录 before hash、after hash、diff
- `write_file` 会自动创建父目录
- ignored 文件不能写
- 越过 project root 的写入会被拒绝
- Desktop 保存文件会生成 checkpoint
- Desktop 保存文件会写入 `file_change` event

已执行：

```powershell
cargo fmt --all
cargo test -p opend-tools
cargo test --workspace --exclude opend-desktop
cargo test -p opend-desktop --no-run
```

结果：

- 全部通过

## 当前边界

- `cargo test -p opend-desktop` 在当前 Windows/Tauri 环境运行测试二进制时仍会触发 `STATUS_ENTRYPOINT_NOT_FOUND`，但 `--no-run` 编译检查通过。
- UI 编辑器尚未携带文件 hash，因此并发覆盖保护仍留给后续里程碑完善。
- `write_file` 是整文件写入，精细 patch 可靠化会在 M14 继续推进。

## 进入 M13 前建议

- 权限系统需要基于 action/risk 统一判断，而不是只按工具名。
- `auto` 模式不能静默执行 dangerous action。
- Desktop allow-session 需要从“按工具名”升级为“按 action key”。
