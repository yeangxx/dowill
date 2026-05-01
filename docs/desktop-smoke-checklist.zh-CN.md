# Desktop Smoke Checklist

本文档记录 v1 beta 前的 Desktop 人工 smoke 路径。首版 Desktop smoke 采用 “Vitest 自动覆盖 + 固定人工清单”，暂不引入 Tauri 全自动 E2E。

## 前置条件

先运行完整自动化门禁：

```powershell
cargo test --workspace
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
```

发布候选额外运行轻量 release 检查：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-release.ps1 -SkipInstall -SkipDesktop
```

如需打开开发界面：

```powershell
npm run dev --prefix apps/desktop-ui
```

如需启动 Tauri：

```powershell
cd crates/opend-desktop
..\..\apps\desktop-ui\node_modules\.bin\tauri.cmd dev
```

## 人工验收路径

| 场景 | 步骤 | 通过标准 |
|---|---|---|
| 启动与工作台 | 打开 Desktop | 第一屏是三栏工作台；左侧导航/会话，中间工作区，右侧 agent/context 可见 |
| 视觉基线 | 检查左上品牌区和 New task | 只显示 Codex / OpenD 版本信息；不出现红黄绿 macOS 圆点；New task 是工具型按钮 |
| Codex 密度 | 对照 `codex_cc.png` 检查 Overview 首屏 | 左侧导航、中间任务进度/时间线/当前步骤/terminal dock、右侧 Agent/Actions/Context 同屏可见；无 landing page |
| 浅色/暗色主题 | 点击主题切换，在两种主题下检查首屏 | sidebar、topbar、tabs、panel、modal、diff、terminal、log、input、textarea、select 均可读，无浅色残留 |
| 长内容布局 | 构造或打开长路径、长日志、长 diff | 三栏不被撑破；长内容在对应区域滚动；按钮和 tabs 不换行挤压 |
| Project state | 检查项目路径、版本、logs/crash 路径 | 路径和版本信息可见；无空白首屏 |
| Session | 点击 New，切换已有 session | 当前 session id 更新；消息、checkpoint、timeline 随 session 刷新 |
| Composer | 输入一条消息并发送 | 输入框清空；run 状态进入运行、完成或可解释错误 |
| Plan | 在 Plan tab 输入目标并创建 | 空目标时 Create 禁用；创建后 plan goal 和 steps 区域刷新 |
| Permission | 触发或模拟 permission request | 弹窗展示 action、risk、reason、affected、payload；Allow、Session、Deny 可点击 |
| Files | 打开 Files tab，进入目录并打开文件 | Files 只展示文件浏览；目录点击刷新列表；打开文件后进入 Changes 审阅视图 |
| File review | 打开文件、修改草稿、点击 Diff、点击 Save | diff 可见；保存携带 hash；hash mismatch 时保留草稿并显示错误 |
| Changes | 打开 Changes tab | 文件变更、checkpoint、diff 或空状态清晰可见；不与 Files 共享同一个 active 状态 |
| Terminal | 打开 Terminal tab | tool、command、permission、runtime 事件结构化展示；命令展示 exit code 和耗时 |
| Logs | 打开 Logs tab 并选择日志 | 日志列表可见；日志内容可读取；不显示 secret 明文 |
| Right rail Actions | 点击 Run tests / Add tests 等右侧动作 | 动作通过 agent 请求发送；busy 时按钮 disabled；不会只做静态 UI 高亮 |
| Right rail Context | 检查右侧 Context | 只展示 repository、session、permission、events、version 等真实 state；不显示假 branch/environment |
| Integrations | 检查右侧 Integrations | GitHub/Slack/Linear/CI 明确为 v1 beta 未连接，不表现为真实接入 |
| Task progress | 触发 checkpoint-only 活动后查看进度 | checkpoint-only 不把任务误判为 complete；只有明确完成事件后进入 Done |
| Settings | 修改 model 或 permission mode 并保存 | 顶栏和 Settings tab 中状态更新；诊断信息可刷新 |
| Diagnostics | 打开 Diagnostics，点击 Refresh/Test/Calibrate | diagnostic 信息可见；失败时错误进入诊断区域 |
| Stop | 运行期间点击 Stop | run 可取消；已产生的消息、事件和错误信息不丢失 |

## 记录模板

```text
日期：
平台：
构建版本：
执行人：

cargo check -p opend-desktop:
cargo test --workspace:
npm run test --prefix apps/desktop-ui:
npm run build --prefix apps/desktop-ui:
scripts\smoke-cli.ps1:
build-release -SkipInstall -SkipDesktop:

人工场景：
- 启动与工作台：
- 视觉基线：
- Codex 密度：
- 浅色/暗色主题：
- 长内容布局：
- Session：
- Composer：
- Plan：
- Permission：
- Files：
- File review：
- Changes：
- Terminal：
- Logs：
- Right rail Actions：
- Right rail Context：
- Integrations：
- Task progress：
- Settings：
- Diagnostics：
- Stop：

已知限制：
```
