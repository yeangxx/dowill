# OpenD 后续开发计划

本文档用于 `doWill` 后续开发执行。目标是把当前 Rust rewrite 从迁移骨架推进为接近 Codex 桌面版体验的本地优先 coding agent。

## 0. 总原则

- Core 是唯一 runtime truth。
- CLI 和 Desktop 复用同一套 core、tools、session、permission。
- Desktop UI 只做展示和控制，不直接承担业务真相。
- 所有文件写入、命令执行、patch、checkpoint、undo 必须走受控链路。
- 所有用户可见状态通过 runtime event 表达。
- 高风险能力必须覆盖失败路径测试。

## M11: Session 状态闭环

目标：确保对话、工具结果、usage 和事件都能可靠持久化与恢复。

任务：
- 为 `SessionStore` 增加保存或追加消息能力。
- 在 agent run 中持久化 user、assistant、tool message。
- 将 usage 聚合回 session。
- 保持 session JSON 与 event jsonl 职责清晰。
- 修正 resume 后上下文缺失的问题。

验收：
- 普通对话后 reload session 能看到 user + assistant。
- tool call 后 reload 能看到 assistant tool call + tool message。
- session list 的 message_count 和 usage 正确。
- `cargo test --workspace --exclude opend-desktop` 通过。

风险：
- 事件日志和 session JSON 可能出现双写不一致，需要明确写入顺序。

## M12: 文件修改统一链路

目标：所有文件修改都经过 core/tools，不允许 Desktop 直接写项目文件。

任务：
- 改造 desktop `save_file`，移除直接 `std::fs::write`。
- 统一 path safety、`.opendignore`、diff、hash、checkpoint。
- 写入前自动创建 checkpoint。
- 文件修改后发出 file change event。
- 为 CLI、Desktop、Agent 共用同一写入 API。

验收：
- Desktop 保存文件会生成 checkpoint。
- 每次写入都有 before hash、after hash、diff。
- ignored 文件不能写。
- 越过 project root 的写入被拒绝。

风险：
- UI 编辑器需要携带文件 hash，否则会覆盖并发修改。

## M13: 权限系统升级

目标：权限决策可解释，危险操作不会被静默执行。

任务：
- 定义更细的 action 类型：read、write、patch、command、shell、plugin。
- 增加危险等级：read、write、execute、dangerous。
- 实现 allow once、allow session、deny once。
- 为 shell、删除、重置、密钥文件、越界路径标记危险。
- Desktop 权限弹窗展示风险原因和参数摘要。

验收：
- plan 模式拒绝写入和执行。
- auto 模式仍阻断 dangerous。
- allow session 不再只按工具名粗放放行。
- 权限事件包含 action、dangerous、reason。

风险：
- 规则过严会影响体验，过松会破坏安全边界，需要测试覆盖常见命令。

## M14: Patch 和 Diff 可靠化

目标：让 patch 能用于真实代码修改，不误打 hunk。

任务：
- 替换当前简化 `unified_diff`。
- 重写 `apply_unified_patch`，支持多 hunk 和 context 校验。
- 支持 dry run、冲突结果、hash mismatch。
- 处理 CRLF/LF 和 EOF newline。
- 增加 patch conflict 的结构化错误。

验收：
- 重复行 patch 不打错位置。
- context mismatch 被拒绝。
- dry run 不写文件。
- hash mismatch 被拒绝。
- 多 hunk patch 测试通过。

风险：
- 自研 patch 复杂度高，优先评估成熟 Rust crate。

## M15: Agent Runtime 完整化

目标：让 core 稳定完成多步 coding task。

任务：
- 处理 streaming tool call delta 事件。
- 引入 system prompt 和 OPEND.md 上下文。
- 实现 `/compact` 所需的 summary 接口。
- 完善 cancellation：模型、工具、命令都可取消。
- 明确 tool failure、permission deny、model interrupted 的恢复策略。

验收：
- 多轮 tool loop 稳定。
- terminal event 每个 run 只出现一次。
- cancellation 不丢已有消息。
- tool failure 能进入下一轮模型判断或明确终止。

风险：
- 上下文构建会影响模型行为，需要 golden tests 或 fixture tests。

## M16: CLI 产品化

目标：CLI 先成为完整可用入口。

任务：
- 完善 `config get/set/list`。
- 增加 `sessions`、`resume`、`checkpoint`、`logs`、`doctor`。
- 实现 `/compact`、`/diff`、`/log`。
- 优化 streaming 渲染，避免 tool event 打断文本。
- permission prompt 展示风险原因。

验收：
- CLI 不依赖 Desktop 可完成基本 coding workflow。
- 非交互命令不需要 API key。
- `opend version`、`opend config --list`、`opend doctor` 可作为 smoke tests。

风险：
- 交互体验容易被事件输出打乱，需要统一 terminal renderer。

## M17: Desktop Event UI

目标：Desktop 成为 core 的可视化控制台。

任务：
- UI 状态来自 backend snapshot + runtime events。
- 增加 session、chat、tool timeline、permission、file tree、diff、checkpoint、logs 视图。
- 修正中文文档和 UI 图标编码问题。
- 文件编辑器保存时携带 hash。
- 权限弹窗支持 allow once、allow session、deny。

验收：
- Desktop 不直接写项目文件。
- UI 能展示 runtime event timeline。
- diff review 能显示文件修改。
- permission dialog 信息足够判断。

风险：
- 当前 UI 是直接 innerHTML 渲染，复杂后可能需要引入轻量状态管理或组件化。

## M18: 构建与发布稳定

目标：恢复全量 workspace 测试和桌面打包链路。

任务：
- 修复 Tauri build script 旧路径问题。
- 清理并重新生成 desktop 权限/配置产物。
- 确认 `tauri.conf.json` 中 UI 路径稳定。
- 完善 release script 和 checklist。
- 增加 Windows/macOS/Linux CI 构建。

验收：
- `cargo test --workspace` 通过。
- `npm run build` 通过。
- release script 能产出 CLI 和 Desktop artifact。
- 日志、crash log、版本信息可检查。

风险：
- Tauri 平台依赖差异较大，需要分平台验证。

## M19: MCP 和插件边界

目标：让预留的插件和 MCP skeleton 变成第一版可用扩展能力。

任务：
- 实现 plugin manifest loader。
- 校验 schema、权限声明和工具声明。
- 实现 MCP server 启动、list tools、call tool。
- 将 plugin/MCP tool 接入 permission engine。
- 捕获 plugin/MCP stderr 和运行日志。

验收：
- 至少一个 MCP server 可被加载。
- MCP tool call 能产生 runtime event。
- plugin manifest 无效时有明确错误。
- core 不依赖 CLI/Desktop。

风险：
- 插件执行边界涉及安全和生命周期，需要先保持能力最小化。

## 近期执行顺序

第一批只做底座，不做 UI 大改。

1. M11 Session 状态闭环。
2. M12 文件修改统一链路。
3. M13 权限系统升级。
4. M14 Patch 和 Diff 可靠化。

完成第一批后，再推进：

1. M15 Agent Runtime 完整化。
2. M16 CLI 产品化。
3. M17 Desktop Event UI。

最后处理：

1. M18 构建与发布稳定。
2. M19 MCP 和插件边界。

## 开发检查清单

每个里程碑完成前必须检查：

- 是否破坏 core/CLI/Desktop 的依赖方向。
- 是否绕过 permission。
- 是否绕过 checkpoint。
- 是否绕过 session truth。
- 是否有失败路径测试。
- 是否有用户可理解的错误信息。
- 是否能被 runtime event 表达。

## 当前已知问题

- `opend-core` 修改 session 后没有保存回 session store。
- Desktop `save_file` 直接写文件，绕过 tools 和 permission。
- permission dangerous 标记目前固定为 false。
- allow session 目前按工具名放行，粒度过粗。
- 当前 diff/patch 实现过于简化。
- 全量 `cargo test --workspace` 被 `opend-desktop` 的 Tauri 旧路径问题阻断。
- README 和部分 UI 文本存在编码乱码。
