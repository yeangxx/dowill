# OpenD 对话与运行时端到端验收清单

本清单用于 `claude-code-clean-room-rebuild-plan.zh-CN.md` 的 Phase 0 和后续每个实现阶段。每次大改后至少跑通相关子集，最终切换前跑完整集。

## 1. 桌面对话主流程

- 新建会话后输入第一条消息，用户消息立即出现在对话主线。
- 后端确认 run 后不会重复插入同一条用户消息。
- assistant 流式文本显示在最新用户消息之后。
- run 结束后最终 assistant 消息被持久化，刷新 session 后仍能看到。
- 历史会话切换后，当前会话和其他会话不会串消息。
- 中文请求下，用户可见状态和最终回答保持中文。

## 2. 工具调用流程

- 模型请求工具时，前端显示结构化工具步骤摘要。
- 工具参数和 raw output 不直接污染最终 assistant 回答。
- 工具执行成功后，tool result 被追加回模型上下文。
- 多轮工具调用后，模型能继续生成最终回答。
- 工具失败时，错误进入可恢复状态或终态错误，不让 UI 停在运行中。

## 3. 权限流程

- 需要写文件、执行命令或高风险工具时，后端发出权限请求。
- 权限请求在对话主线或明确 UI surface 中可见。
- 允许一次后，本次工具继续执行。
- 拒绝后，run 进入可解释状态，并保存拒绝事件。
- 会话级 always allow 不影响其他会话或其他项目。
- 权限弹窗关闭、取消、stop 后不残留 pending permission。

## 4. 文件修改流程

- 文件修改必须经过后端 mutation/patch/diff/checkpoint 链路。
- React 前端不直接写项目文件。
- 修改前 hash 不匹配时，后端拒绝或要求重新预览。
- 修改后 changes panel 能显示 diff。
- checkpoint/undo 仍能定位到本次修改。

## 5. 命令执行与取消

- 命令执行前按权限策略检查。
- 命令运行中 stop 能取消或标记取消，并清理 active run。
- 超时或输出过大时，事件中给出摘要，不撑爆 UI。
- 命令 exit code 被记录，验证成功/失败可被前端总结。

## 6. 错误恢复

- 模型 provider 401/429/5xx 有可读错误。
- 流式解析失败不会造成桌面白屏。
- Tauri IPC bridge 缺失时，UI 给出明确错误。
- runtime panic fallback 能清理 active run 并发出终态。
- session snapshot 加载失败时，错误可见，不破坏其他 session。

## 7. 附件与上下文

- 文本附件被传入模型上下文。
- 支持的图片附件按 provider 能力转换。
- 不支持的二进制附件给出说明，不静默丢失。
- 项目规则、当前项目路径、会话历史进入 runtime context，而不是由 UI 拼接。

## 8. CLI/Desktop 一致性

- CLI 和 Desktop 都通过 `opend-app`/`opend-core` 主运行时。
- 相同 provider 配置下，模型/tool 行为一致。
- CLI JSON 输出字段不因桌面 UI 重建而变化。
- smoke script 仍能跑通基础任务。

## 9. 运行态 UI 稳定性

- 运行状态更新不改变历史消息高度。
- 长工具输出不把对话区撑到不可用。
- 消息 Markdown、代码块、表格、Mermaid 渲染不会导致 React crash。
- stop、permission、error、done 四类终态互斥清晰。

## 10. 最终切换 baseline

最终替换旧 `OverviewView` 和旧控制器逻辑前，至少执行：

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
```

如果某项失败，必须记录：

- 命令。
- 错误摘要。
- 是否由当前改动引起。
- 是否阻塞继续切换。
