# M8 开发日志：Desktop

日期：2026-04-30

## 目标

按迁移文档推进 M8：

- Tauri backend
- TypeScript UI
- project picker
- session list
- chat stream
- stop generation
- permission dialog
- activity timeline
- file tree
- editor
- diff review
- settings
- logs

验收重点：

- desktop 覆盖旧 PySide6 desktop 的核心行为，并复用 M6 `AgentRuntime`，不在 TypeScript UI 中实现业务逻辑。

## 已完成

### opend-desktop crate

新增 `opend-desktop` crate，并加入 workspace。

第一版包含：

- Tauri `run()` 入口
- `DesktopState`
- `DesktopEventTransport`
- `DesktopPermissionEngine`
- Tauri commands
- `tauri.conf.json`
- `build.rs`

后端依赖 M2-M7 已有 crate：

- `opend-config`
- `opend-credentials`
- `opend-model`
- `opend-core`
- `opend-tools`
- `opend-session`
- `opend-protocol`

### Runtime Lifecycle

desktop 后端在发送消息时组装：

- OpenAI-compatible provider
- built-in tool registry
- local session store
- desktop permission engine
- desktop event transport
- `AgentRuntime`

每次 `send_message` 创建 `CancellationToken`，并保存为当前 run 的 cancel handle。

`stop_generation` 会取消当前 token。

### Tauri Commands

已新增 commands：

- `get_app_state`
- `open_project`
- `list_sessions`
- `new_session`
- `resume_session`
- `send_message`
- `stop_generation`
- `respond_permission`
- `list_files`
- `read_file`
- `preview_diff`
- `save_file`
- `revert_checkpoint`
- `get_settings`
- `update_settings`
- `list_logs`

### Event Bridge

新增 `DesktopEventTransport`：

- 实现 `EventTransport`
- 将 runtime event 通过 Tauri event `opend://runtime-event` 发给前端

前端只消费统一 protocol event，不直接接触 runtime 内部对象。

### Permission Dialog Backend

新增 `DesktopPermissionEngine`：

- `auto`：直接允许
- `plan`：拒绝执行工具
- `ask`：挂起 permission request，等待 UI 调用 `respond_permission`

支持 `always_allow_session`：

- 对 tool call 记录 tool name
- 本 session 后续相同工具自动 allow

### Project / Session

已支持：

- 打开项目目录
- 当前项目状态
- 新建 session
- resume session
- session list
- checkpoint restore

### Files / Editor / Diff

已支持：

- file tree listing
- file viewer
- editor content save
- diff preview

安全约束：

- 所有路径都必须位于 project root 内
- `save_file` 必须有 active session
- `save_file` 写入前创建 `pre-file-save` checkpoint

### TypeScript UI

新增 `apps/desktop-ui`：

- Vite + TypeScript
- Tauri API invoke/listen
- 三栏桌面布局
- session sidebar
- chat/activity panel
- permission dialog
- file tree
- editor
- settings controls

UI 只调用 Tauri commands，不直接读写项目文件、不执行命令、不维护 session truth。

## 测试

新增 desktop backend 单元测试，覆盖：

- project root path escape 被阻止
- diff preview 输出变化
- session allow permission 状态记录

建议验证命令：

```powershell
cargo +stable-x86_64-pc-windows-gnu fmt --all
cargo +stable-x86_64-pc-windows-gnu test -p opend-desktop
cargo +stable-x86_64-pc-windows-gnu test --workspace
npm install --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
```

本次已完成的可验证项：

```powershell
cargo +stable-x86_64-pc-windows-gnu fmt --all
cargo +stable-x86_64-pc-windows-gnu metadata --no-deps --format-version 1
```

结果：

- fmt 通过
- metadata 通过

## 当前限制

- 本机 Rust 测试仍被 Windows GNU toolchain 阻塞：缺 `dlltool.exe`。
- MSVC target 之前也缺 `link.exe`。
- 前端尚未执行 `npm install` / `npm run build`。
- 当前 diff 是第一版简单 diff，后续应复用 M3 更严格的 diff/patch 逻辑。
- `open_project` 当前不会重建 session store，如果项目 config 覆盖 session save dir，需后续调整为 per-project store。
- 权限挂起依赖 UI 在收到 event 后调用 `respond_permission`，后续需要补超时/取消路径。
- desktop 还没有系统级文件选择器、真实日志 viewer 内容读取、富文本 Markdown 渲染。

## 后续进入 M9 前建议

- 安装完整 Windows GNU 或 MSVC build tools，跑通 Rust 编译测试。
- 为 desktop backend 增加 smoke test：open project -> new session -> send message -> permission -> stop。
- 接入文件选择器插件或 Tauri dialog capability。
- 将 editor save 改为复用工具层 edit/apply_patch，保留 before/after hash。
- 增加前端 build 验证与基础 UI 自动化截图。
- M9 开始补 app metadata、logs directory、crash logs、signing hooks 和 release checklist。
