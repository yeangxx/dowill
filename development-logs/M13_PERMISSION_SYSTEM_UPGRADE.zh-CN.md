# M13 开发日志：权限系统升级

日期：2026-04-30

请求 ID：019dde14-f57d-7041-bcfa-599b508995e1

## 目标

按照 `DEVELOPMENT_PLAN.zh-CN.md` 推进 M13：

- 定义更细的 action 类型：read、write、patch、command、shell、plugin。
- 增加危险等级：read、write、execute、dangerous。
- 实现 allow once、allow session、deny once 的决策基础。
- 为 shell、删除、重置、密钥文件、越界路径标记 dangerous。
- Desktop 权限弹窗展示风险原因和参数摘要。

## 已完成

### 协议层权限模型

`opend-protocol` 扩展了权限协议：

- `Action`：覆盖 `Read`、`Write`、`Patch`、`Shell`、`Plugin`、`ToolCall`、`FileWrite`、`Command`。
- `PermissionRisk`：覆盖 `Read`、`Write`、`Execute`、`Dangerous`。
- `AllowScope`：保留 `Once` 和 `Session` 语义。
- `PermissionRequest`：包含 `action`、`risk`、`dangerous`、`reason`、`context`。

权限事件现在能携带可解释的 action、危险等级、原因和参数摘要。

### Core 工具调用分类

`opend-core` 在 agent tool call 前统一生成权限请求：

- `read_file`、`list_directory`、`find_files`、`search_files` 归类为 read。
- `write_file`、`edit_file` 归类为 write。
- `apply_patch` 归类为 patch。
- `run_command` 根据 `shell` 参数归类为 shell 或 command。
- 带点号的外部工具名预留为 plugin。

危险识别覆盖：

- shell execution。
- `rm -rf`、`del /f`、`rmdir /s`、`format`、`mkfs`、`dd if=`。
- `git reset --hard`、`git clean -fd`、`shutdown`。
- `.env`、SSH key、credentials、secrets 路径。
- `../` 越界路径。

生成的 `PermissionRequest.context` 包含 `tool_name`、`summary`、`permission_key`、`arguments`，用于 UI 或 CLI 展示。

### CLI 和 Desktop 决策行为

CLI 与 Desktop 的权限引擎已按模式处理：

- `plan` 模式允许 read，拒绝 write、patch、execute、dangerous。
- `auto` 模式允许非 dangerous，阻断 dangerous。
- `ask` 模式进入确认流程。
- `allow session` 使用 action key，而不是只按工具名粗放放行。

Desktop `save_file` 的权限请求也会标记敏感路径为 dangerous，并继续走受控保存链路。

## 测试

已有测试覆盖：

- core 会把 write 和 dangerous shell 正确分类。
- 敏感路径和越界路径会标记为 dangerous。
- CLI 权限模式遵守 plan/auto/dangerous 规则。
- Desktop allow-session 使用 action key。
- Desktop 权限模式遵守 plan/auto/dangerous 规则。

M13 验收状态：

- plan 模式拒绝写入和执行：已覆盖。
- auto 模式仍阻断 dangerous：已覆盖。
- allow session 不再只按工具名粗放放行：已覆盖。
- 权限事件包含 action、dangerous、reason：已实现。

## 当前边界

- `AllowScope` 已在协议层存在，CLI 当前交互仍是简化的 allow/deny，后续可在 M16 里完善命令行交互选项。
- Desktop 权限 UI 已有 action/risk/reason 数据源，完整弹窗交互和视觉细节会在 M17 继续产品化。
- plugin/MCP 工具的权限边界已预留，实际工具加载与执行在 M19 推进。

## 进入 M14 前建议

- `apply_patch` 必须从“按旧块搜索替换”升级为按 hunk 行号和 context 校验。
- diff 不能再用“行是否存在”判断，应生成真实 unified diff。
- patch 应支持 dry run、hash mismatch、多 hunk、CRLF/LF 和结构化冲突错误。
