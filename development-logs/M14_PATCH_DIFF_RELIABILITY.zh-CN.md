# M14 开发日志：Patch 和 Diff 可靠化

日期：2026-04-30

请求 ID：019dde14-f57d-7041-bcfa-599b508995e1

## 目标

按照 `DEVELOPMENT_PLAN.zh-CN.md` 推进 M14：

- 替换当前简化 `unified_diff`。
- 重写 `apply_unified_patch`，支持多 hunk 和 context 校验。
- 支持 dry run、冲突结果、hash mismatch。
- 处理 CRLF/LF 和 EOF newline。
- 增加 patch conflict 的结构化错误。

## 已完成

### 真实行级 unified diff

`opend-tools` 的 `unified_diff` 已从“行是否存在”的粗略比较，升级为基于 LCS 的行级 diff：

- 生成标准 `---`、`+++` 和 `@@ -old +new @@` hunk。
- 支持 `context_lines` 控制上下文范围。
- 重复行会按实际编辑位置进入 hunk，不再因为相同行内容被误判为未修改。
- `show_diff`、`write_file`、`edit_file`、`apply_patch` 继续复用同一 diff 生成入口。

### 可靠 patch 应用

`apply_unified_patch` 已改为解析 unified diff hunk：

- 按 hunk header 的旧文件行号定位。
- 对 context 和 remove 行做精确校验。
- 支持多个 hunk，并根据前序 hunk 的行数变化调整后续 hunk 位置。
- 不再用旧块全文件搜索替换，避免重复行 patch 打到错误位置。
- 支持 CRLF 输入文件，写回时保留原文件换行风格。
- 保留原文件 EOF newline 状态。

### dry run 和 hash mismatch

`apply_patch` 工具新增并强化：

- `dry_run: true` 只校验 patch，不写文件，不产生 `file_changes`。
- 可选 `expected_hash`。
- 可选兼容字段 `before_hash`。
- 当前文件 hash 与期望不一致时拒绝写入，并返回 `hash mismatch`。

### 冲突错误

patch 解析和应用现在返回更明确的错误前缀：

- `patch_parse_error`：hunk 格式、行前缀或计数不匹配。
- `patch_conflict`：hunk 行号或上下文与当前文件不匹配。

这些错误目前通过 `ToolResult.error` 返回；后续如果协议层增加错误码字段，可以直接映射为结构化错误对象。

## 测试

新增和更新测试覆盖：

- 重复行 patch 按 hunk 位置修改正确行。
- context mismatch 被拒绝，文件不变。
- dry run 不写文件。
- hash mismatch 被拒绝，文件不变。
- 多 hunk patch 通过。
- CRLF 文件应用 patch 后保留 CRLF。
- 既有 `show_diff`、`write_file`、`edit_file`、`apply_patch` hash/diff 测试继续通过。

已执行：

```powershell
cargo fmt --all
cargo test -p opend-tools
cargo test --workspace --exclude opend-desktop
cargo test -p opend-desktop --no-run
```

结果：

- 全部通过。

## 当前边界

- patch conflict 目前以 `ToolResult.error` 字符串携带类型前缀；协议层尚无专门的 structured error schema。
- diff 算法为内置 LCS，适合当前本地 coding agent 的中小文件场景；超大文件后续可考虑成熟 diff crate 或分块策略。
- binary 文件仍不在本轮支持范围内，工具链继续以 UTF-8 文本文件为边界。

## 进入 M15 前建议

- Agent runtime 需要处理 streaming tool call delta。
- tool failure、permission deny、model interrupted 的恢复策略需要明确。
- `/compact` 和 OPEND.md 上下文可作为 M15 的主要推进点。
