# OpenD v1 可用闭环开发计划

本文档是当前 Rust/Tauri/React 工作区的开发主计划。代码、测试、smoke 脚本、release checklist 是交付事实来源；旧 Python OpenD 仅作为行为迁移参考。

## 目标

v1 的目标不是一次做完整扩展生态，而是先交付一个可验证、可审阅、可回滚的本地优先 coding agent 工作台：

- Rust core 是运行时事实来源，CLI 和 Desktop 复用同一套 session、tool、permission、config 语义。
- Desktop 提供 Codex/IDE 风格三栏工作台，支持任务输入、执行状态、权限审批、文件审阅、diff、保存、checkpoint、日志和诊断。
- 所有文件写入保持 hash-aware、diff-aware、checkpoint-aware、permission-aware。
- secret 不进入日志、事件、UI、测试 fixture 或调试输出。
- 每个开发批次必须通过 Rust、Desktop UI、CLI smoke 和 release 相关检查。

## 里程碑

### M1：基线收敛

优先级：P0

- 修复中文文档和 UI 文案编码问题。
- README、release checklist、desktop smoke checklist 指向同一套当前入口。
- 保留现有未提交工程状态，不回滚无关变更。

验收：

- `README.md` 能明确指向本计划和验证命令。
- `docs/desktop-smoke-checklist.zh-CN.md` 可直接用于人工验收。
- UI 中不再出现 mojibake 文案。

### M2：Desktop 可用工作台

优先级：P0

- 保留左侧 Project/Sessions/Files，中间 Run Workspace，右侧 Inspector 的三栏结构。
- Composer 支持任务提交和运行状态反馈。
- Plan 面板使用正式输入框创建计划，不使用浏览器 prompt。
- Permission 弹窗清晰展示 action、risk、reason、affected、payload，并支持 Allow、Session、Deny。
- Changes/File Review 支持打开文件、编辑草稿、预览 diff、按 expected hash 保存；hash mismatch 时保留草稿并显示错误。
- Terminal/Verification 展示工具事件、命令、退出码、耗时和验证状态。

验收：

- 用户可以完成“输入任务 -> 查看运行事件 -> 审批权限 -> 审阅文件 diff -> 保存或回滚”的闭环。
- 权限和文件写入路径不绕过 Rust backend。

### M3：Codex/IDE 风格样式

优先级：P1

当前状态：实施中，作为 v1 beta 发布前的主要产品化收敛批次。

- 本批次执行“视觉基线 + 视图语义收敛”：移除 macOS traffic lights，保留跨平台 Codex/OpenD 品牌区。
- Files 与 Changes 拆分为独立工作区视图：Files 只负责目录浏览和打开文件，Changes 负责文件审阅、diff、保存、checkpoint 和变更事件。
- 完整覆盖浅色/暗色主题 token，sidebar、topbar、tabs、panel、modal、diff、terminal、log、input、textarea、select 都必须可读。
- 使用克制、高密度、低装饰的开发工具风格。
- 固定三栏滚动边界和最小宽度，避免长路径、长日志、长 diff 导致布局重排。
- 统一 button、tab、input、textarea、status pill、permission modal、diff/code block 的视觉状态。
- 深浅主题都必须保持 code、diff、terminal、error 可读。
- 右侧 Actions 必须触发真实 agent 请求，busy 时禁用，不保留静态占位按钮。
- Context 只展示真实 state：repository、session、permission、events、version，不显示假 branch 或 environment。
- Integrations 明确标注为 v1 beta 未连接，不伪装为真实接入。
- Task progress 必须从 runtime event 和 verification 推导；checkpoint-only 活动不能误判为 complete。

验收：

- 首屏即是可操作工作台，不做 landing page 或营销式 hero。
- 左上角不出现红黄绿 macOS 圆点或其他平台窗口装饰。
- `Files` tab 和 `Changes` tab 不共享同一个 active 状态；打开文件后自动进入审阅视图。
- 卡片圆角不超过 8px，不使用大面积渐变装饰。
- 所有按钮、输入框和 tabs 有清晰 hover、disabled、focus-visible 状态。
- Vite 页面和 Tauri dev 都要检查浅色/暗色主题、长路径、长日志、长 diff 的滚动边界。

### M4：验证和发布门禁

优先级：P0

每个批次必须运行：

```powershell
cargo test --workspace
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-release.ps1 -SkipInstall -SkipDesktop
```

候选发布还必须执行：

- `docs/desktop-smoke-checklist.zh-CN.md`
- `docs/release-checklist.md`
- Windows signing dry-run 和 updater rollback drill 文档检查。

### M5：桌面人工 smoke 与视觉 QA

优先级：P0

- 使用 Vite 页面检查 UI 基线、深浅主题、三栏滚动边界和长内容表现。
- 使用 Tauri dev 检查真实 IPC：启动、新建 session、发送任务、停止任务、权限审批、打开文件、diff、save、checkpoint restore、logs、diagnostics、settings。
- 对照 `codex_cc.png` 检查首屏是否是工作台、信息密度是否专业、是否无 macOS traffic lights、是否无 landing page。

验收：

- `docs/desktop-smoke-checklist.zh-CN.md` 的人工场景可逐项填写。
- 任何自动化门禁失败都必须先修复，再进入人工 smoke。
- 手工 smoke 发现的视觉或 IPC 问题必须回写本计划或相关 issue/记录。

## 样式规范

- 布局：三栏工作台，左侧 260-286px，中间最小 520px，右侧 380-430px。
- 字体：系统 UI 字体；代码、diff、日志使用等宽字体。
- 颜色：中性背景、清晰边框、少量 accent；danger/success 只用于状态语义。
- 组件：按钮、tabs、状态 pill、权限弹窗、diff/code block 使用统一 border、radius、padding。
- 文案：中文和英文 catalog 都必须可读，不允许混入 mojibake。

## 不在本批次范围

- 不实现真实 MCP/plugin/cloud 扩展能力。
- 不新增 Tauri command 或 Rust 协议字段，除非测试暴露现有接口无法满足 v1 闭环。
- 不恢复旧 migration development logs；旧 Python 迁移内容保留在 research/report 类文档中作为参考。
