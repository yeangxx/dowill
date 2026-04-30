# doWill

doWill is the new Rust rewrite workspace for OpenD.

后续迁移开发只以这一份文档为准：

- [OpenD Rust 迁移开发文档](MIGRATION_DEVELOPMENT_PLAN.zh-CN.md)

目标技术栈：

```text
Rust Core + Rust CLI + Tauri Desktop + TypeScript UI + future Rust/Go Cloud
```

旧 Python OpenD 只作为功能基线、行为参考和测试参考。新项目源码后续直接在 `doWill` 下创建。

## 当前进度

- M1 已启动：Cargo workspace 与第一批 Rust crates 已创建。
- `opend-protocol` 已包含事件、工具、权限、session、usage 等共享协议类型。
- `opend-cli` 已有最小 CLI 入口，可用于版本输出和基础命令占位。
- M2 已启动：配置加载、环境变量覆盖、credential store 和 tracing 初始化已接入。
- M3 已启动：`opend-tools` crate 已创建，8 个核心本地工具已有第一版实现和测试。
- M4 已启动：`opend-session` crate 已创建，本地 session、checkpoint、restore、undo 和旧 Python session 迁移已有第一版实现和测试。
- M5 已启动：`opend-model` 已接入 OpenAI-compatible provider、streaming 和 token/cost 统计。
- M6 已启动：`opend-core` 已接入 agent runtime、tool loop、permission gate、event transport 和 cancellation。
- M7 已启动：`opend-cli` 已接入交互循环、slash commands、session resume、checkpoint/undo 和 runtime event 渲染。
- M8 已启动：`opend-desktop` 与 TypeScript UI 已接入 Tauri backend、session/file/diff/settings/permission 基础能力。
- M9 已启动：desktop app metadata、runtime logs、crash logs、release scripts、signing hooks 和 packaging workflow 已接入。
- M10 已启动：plugin manifest、tool provider、MCP adapter 位置、remote session/event trait 和 team permission context 已预留。
