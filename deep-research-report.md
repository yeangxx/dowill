# OpenD 后续交付级开发计划

## 执行摘要

本次审查已先使用启用连接器：entity["company","GitHub","developer platform"]。审查范围覆盖 `yeangxx/dowill` 仓库中当前可见的核心代码与文档，包括 `README.md`、`MIGRATION_DEVELOPMENT_PLAN.zh-CN.md`、`DEVELOPMENT_PLAN.zh-CN.md`、workspace `Cargo.toml`、`opend-core`、`opend-tools`、`opend-session`、`opend-cli`、`opend-desktop`、`apps/desktop-ui`、发布脚本与发布清单。综合结论是：仓库已经具备“可运行骨架”，而且这套骨架方向是对的——Rust core、Rust CLI、Tauri desktop、TypeScript UI、统一 protocol event、local-first tool/runtime、session/checkpoint 与 packaging 脚本都已成形；但它仍然处于“工程原型 + 初步产品化”阶段，未达到可直接 Beta/GA 交付的状态。最值得坚持的策略不是推倒重来，而是在现有架构上做一次彻底的产品化收口。fileciteturn40file0L1-L1 fileciteturn41file0L1-L1 fileciteturn14file0L1-L1 fileciteturn25file0L1-L1 fileciteturn26file0L1-L1 fileciteturn29file0L1-L1 fileciteturn35file0L1-L1

这份计划的核心判断有四点。第一，`DEVELOPMENT_PLAN.zh-CN.md` 仍然有参考价值，但已经不适合作为“当前代码现状”的唯一真相源，因为其中若干问题已经在仓库里被修复或部分修复，例如 session message/usage 持久化、desktop `save_file` 经过工具层与 checkpoint、危险路径识别等；同时，另一些关键能力仍然没有真正落地，例如 `opend-context`、`opend-plugin`、真正可用的 keychain、插件/MCP 执行、会话历史 UI、安装升级闭环等。第二，当前最大的工程缺口并不在 agent loop 本身，而在“配置项没有穿透进 runtime”“桌面 UI 尚未形成可维护的信息架构”“运维与发布仍停留在脚本层”“合规与应急能力缺位”。第三，最优交付路线是继续保留 Rust + Tauri 主线，但将前端从当前单文件 DOM 渲染演进为组件化 TypeScript UI，并把上下文系统、权限策略、会话查询 API、更新签名、日志观测、回滚与合规模块补齐。第四，如果以一个中等强度团队推进，本计划建议按 14 周、约 1,470 人时的节奏实现一个可正式对外或对内推广的 v1。fileciteturn9file0L1-L1 fileciteturn25file0L1-L1 fileciteturn35file0L1-L1 fileciteturn66file0L1-L1

本计划的推荐目标态是：保持现有 workspace 与 core 设计，把 `doWill` 发展为一个“本地优先、协议统一、CLI 与桌面同核、可签名更新、可审计、可恢复、可扩展”的 Codex 类桌面端与 CLI 产品。交付结果不只是代码，而是完整的软件工程包：架构、模块设计、任务拆解、时间线、CI/CD、打包签名、安装升级、权限模型、日志监控、备份恢复、国际化、可访问性、隐私合规、运维手册、回滚预案、验收标准、测试体系、开发模板与 API/CLI 草案。以下文档即为可直接分发给开发团队执行的后续专业规划。

## 仓库审查结论

### 审查输入与假设边界

下表把“用户已提供的信息”和“仍未指定但必须在计划中显式处理的边界”统一列出。凡未指定项，均以“未指定”标识，并给出默认建议，以便开发团队在 kick-off 时一次性锁定范围。

| 项目要素 | 当前输入 | 可选方案 | 默认建议 |
|---|---|---|---|
| 启用连接器 | github | 无 | 已使用 github 作为首要事实来源 |
| 目标产品 | 类 Codex 的桌面端 + CLI | 桌面优先 / CLI 优先 / 双端并进 | 双端并进，但以共用 Rust runtime 为唯一真相核心 |
| 技术栈 | 当前仓库已是 Rust + Tauri + TypeScript；正式最终栈未被再次单独确认 | 保持现有 / 保持壳体但升级 UI / 改平台 | 保持 Rust + Tauri 主线，升级 UI 工程化能力 |
| 目标平台 | 未指定 | Windows 优先 / Windows+macOS / 三平台全量 | Beta 先做 Windows+macOS，GA 覆盖 Windows/macOS/Linux |
| 用户规模 | 未指定 | <100 内部用户 / 100–1000 团队 / 5000+ 企业规模 | 默认按 100–1000 活跃安装端规划，并为更大规模预留更新与遥测能力 |
| 预算 | 未指定 | 精简开源型 / 商业中配 / 企业合规模型 | 默认按“商业中配”实施，保留企业增强位 |
| 模型提供方 | 现状为 OpenAI-compatible | 单一供应商 / 多供应商路由 / 本地模型 | v1 支持 OpenAI-compatible + 供应商抽象，不强绑单一厂商 |
| 远程同步/团队协作 | 未指定 | 不做 / 只做接口预留 / 同步实现 | v1 只做接口预留，不做正式多人协作 |
| 数据驻留/合规区域 | 未指定 | 本地优先 / 指定区域云 / on-prem | 默认本地优先，远端功能默认关闭 |
| 发布渠道 | 未指定 | GitHub Releases / 私有制品库 / 企业 MDM | 默认 GitHub Releases + 静态更新源，企业版再接 MDM |

### 已经具备的可复用基础

从代码与文档看，项目已经完成了一个相当有价值的底座。workspace 已明确包含 `opend-protocol`、`opend-core`、`opend-model`、`opend-tools`、`opend-session`、`opend-config`、`opend-credentials`、`opend-cli`、`opend-desktop` 这九个成员，说明仓库已经从“一份计划书”进入“有分层可编译工程”的阶段；`README.md` 也把 M1–M10 的阶段性成果写成了现状说明。fileciteturn14file0L1-L1 fileciteturn40file0L1-L1

协议与运行时边界是当前仓库最成熟的部分。`opend-protocol` 已经把事件、工具、权限、会话、usage、MCP、插件、远端 session/event transport 的抽象全部立起来；`opend-core` 进一步定义了 `SessionStore`、`ToolRegistry`、`PermissionEngine`、`EventTransport`、`RemoteSessionStore` 与 `RemoteEventTransport`，并在 `AgentRuntime` 中完成了 model streaming、tool call loop、permission gate、event emit、session append、cancel/interrupted/max-iteration 的核心闭环。这意味着“同一套 runtime 同时供 CLI 与 desktop 使用”的方向已经被代码证明为可行。fileciteturn30file0L1-L1 fileciteturn27file0L1-L1

工具层已经具备可复用的安全形态。`opend-tools` 内部的 `BuiltInToolRegistry` 已支持 `read_file`、`list_directory`、`find_files`、`search_files`、`show_diff`、`write_file`、`edit_file`、`apply_patch`、`run_command`；同时已经实现项目根路径校验、`.opendignore`、默认忽略目录、命令超时、输出截断、写入前后哈希与 file change 结构。这部分足以作为正式产品的“工具执行内核”，不需要重做。fileciteturn28file0L1-L1

会话层也已经不是空壳。`opend-session` 实现了 JSON session 文件、索引、event JSONL、checkpoint、restore、undo、resume last、Python 旧 session 迁移，并在 `SessionStore` trait 上支持 `create_session`、`load_session`、`append_message`、`add_usage`、`append_event`、`list_sessions`。换句话说，早期文档里“message persistence 未补齐”的问题，在当前仓库里已经基本解决。fileciteturn35file0L1-L1

CLI 与 desktop 已经能跑通最小闭环。`opend-cli` 提供交互式 loop、`--project`/`--model`/`--permission`/`--resume`、`version`、`config`、`migrate-sessions` 子命令，以及 `/help`、`/mode`、`/model`、`/undo`、`/sessions`、`/checkpoint`、`/restore` 等 slash commands；`opend-desktop` 则通过 Tauri commands 暴露了 app state、session list、new/resume session、send/stop、permission response、file list/read/save、diff preview、settings、logs 等接口，前端 `apps/desktop-ui` 也已经把 session sidebar、activity panel、editor 与基础设置页拼了出来。fileciteturn26file0L1-L1 fileciteturn25file0L1-L1 fileciteturn24file0L1-L1

发布与打包也不是从零开始。`tauri.conf.json` 已定义了 product name、identifier、bundle metadata；desktop 后端已经落地平台相关 logs/crash 目录；仓库中有 `build-release.sh`、`build-release.ps1`、`sign-artifact.ps1` 与 `docs/release-checklist.md`，说明作者已经开始把“工程运行”转向“产品发布”。fileciteturn19file0L1-L1 fileciteturn25file0L1-L1 fileciteturn43file0L1-L1 fileciteturn44file0L1-L1 fileciteturn45file0L1-L1 fileciteturn42file0L1-L1

### 当前最重要的缺口

`DEVELOPMENT_PLAN.zh-CN.md` 里记录的一部分问题已经被当前代码追平，因此后续规划不能机械照抄那份文档。比如，文档曾把 session message/usage 问题、desktop 直接写文件和危险路径判断列为待修项，但当前 `LocalSessionStore` 已经有 `append_message`/`add_usage`，`DesktopState::save_file()` 也已在保存前发出 permission request、创建 `pre-file-save` checkpoint，并通过工具层执行写入。相反，真正还没解决的问题，是更深一层的“配置与模块设计穿透不完整”。fileciteturn9file0L1-L1 fileciteturn35file0L1-L1 fileciteturn25file0L1-L1

第一类缺口是“声明了配置，未真正接入运行时”。`AppConfig` 已定义 `model.temperature`、`model.max_tokens`、`model.router`、`permissions.auto_allow`、`permissions.denied_commands`、`context.max_file_size`、`context.max_output_lines`、`session.storage`、`hooks` 等字段；但 `AgentRuntime` 组 `ModelRequest` 时仍把 `temperature` 与 `max_tokens` 固定为 `None`，CLI/desktop 构造工具层时也直接调用 `ToolRuntimeConfig::new()`，因此工具大小阈值、输出阈值、命令黑名单并没有从 config 真正穿透过来。换言之，当前配置模型比当前真实行为更“宽”，这会导致用户配置与实际行为不一致。fileciteturn36file0L1-L1 fileciteturn27file0L1-L1 fileciteturn28file0L1-L1 fileciteturn25file0L1-L1 fileciteturn26file0L1-L1

第二类缺口是“计划中的关键 crate 仍未真正入场”。迁移文档把 `opend-context`、`opend-permissions`、`opend-plugin` 写进了目标目录，但当前 workspace 成员列表中并不存在这些 crate；同时，CLI 里的 `/compact` 仍然只是占位提示，说明 OPEND.md、项目地图、token trimming、上下文摘要、策略型 permissions、插件 runtime 仍然停留在接口预留或计划阶段，没有形成正式实现。fileciteturn41file0L1-L1 fileciteturn14file0L1-L1 fileciteturn26file0L1-L1

第三类缺口是“桌面端后端比前端成熟很多”。desktop backend 暴露了 `open_project`、`revert_checkpoint`、`list_logs` 等接口，但当前 `apps/desktop-ui/src/main.ts` 并没有把这些能力完整串起来；前端状态 `activity` 只保存当前运行期间监听到的 runtime events，没有从 session store 拉取既有历史消息，所以 resume 一个旧会话时，backend 能用旧上下文继续推理，但 UI 侧并不能真实回放和展示历史 conversation。这意味着“引擎已支持 resume，产品界面还不支持稳定恢复体验”。此外，`index.html` 的 `lang` 仍是 `en`，UI 字符串大量硬编码英文，说明国际化与本地化目前尚未进入工程体系。fileciteturn25file0L1-L1 fileciteturn24file0L1-L1 fileciteturn61file0L1-L1

第四类缺口是“desktop 状态与项目配置切换仍未闭环”。`DesktopState` 在初始化时创建 `LocalSessionStore`，而 `open_project()` 只会重新加载配置与权限模式，不会重建 session store；这意味着如果项目级配置覆盖了 `session.save_dir`，desktop 切换项目后仍然可能读写旧目录。开发日志已经明确把它列为限制项，说明这是一个应在后续计划中优先关闭的真实缺口。fileciteturn25file0L1-L1 fileciteturn66file0L1-L1

第五类缺口是“成本、凭证与存储选项仍偏占位”。`Session` 与 `SessionSummary` 里已经有 `cost_usd` 字段，但 `LocalSessionStore::add_session_usage()` 只累加 token usage，没有任何单价表或 provider 级成本计算逻辑，因此成本统计目前并不可信。凭证层也仅有 env store，`KeychainCredentialStore` 仍是预留；而 `SessionConfig.storage` 虽定义了 `Json`/`Sqlite`，实际实现却只有本地 JSON store。对于一个桌面与 CLI 正式产品，这三项都不能继续占位。fileciteturn34file0L1-L1 fileciteturn35file0L1-L1 fileciteturn37file0L1-L1 fileciteturn36file0L1-L1

第六类缺口是“发布链路只到构建，还没有到正式更新与合规”。`tauri.conf.json` 中 `bundle.icon` 仍为空，`app.security.csp` 为 `null`；发布脚本虽然可用，但仍采用 `npm install` 而不是面向可重复构建的 `npm ci`。更重要的是，lockfile 里的若干包解析地址指向 `registry.npmmirror.com`，这在受限网络环境中也许是便利，但对跨区域 CI、SBOM 与供应链审计都意味着额外管理成本。仓库中的 packaging 文档提到 workflow、checksum、notarization 等事项，但从已审阅的代码材料看，还未形成一个经过验证的“签名、发布、更新、回滚”完整链路。fileciteturn19file0L1-L1 fileciteturn43file0L1-L1 fileciteturn44file0L1-L1 fileciteturn71file0L1-L1 fileciteturn42file0L1-L1 fileciteturn47file0L1-L1

## 技术路线与目标架构

### 技术栈可选方案比较

下面不是“从零选型”，而是结合当前仓库基础做现实比较。结论先说：**不建议换平台，不建议从 Tauri 迁回 Electron 或转 Go/Wails；建议保留 Rust core/CLI + Tauri 2 desktop 主线，同时把桌面 UI 升级为组件化 TypeScript 前端。**

| 方案 | 桌面前端/壳体 | Core/CLI | 打包工具 | 优点 | 缺点 | 结论 |
|---|---|---|---|---|---|---|
| 现状维持型 | Tauri 2 + Vanilla TS/Vite | Rust | cargo + tauri bundler | 迁移成本最低；最大化复用当前仓库 | UI 复杂度一上来就会失控；状态管理、测试、无障碍、i18n 成本高 | 不推荐作为正式产品长期方案 |
| 推荐方案 | Tauri 2 + React/TypeScript/Vite + Monaco | Rust | cargo + tauri bundler + signed updater | 与现有仓库兼容度最高；Rust 继续掌握权限与工具边界；前端可维护性显著提升 | 需要一次前端重构与组件体系建设 | **推荐** |
| 生态成熟型 | Electron + React/TypeScript | Node/Electron 主控 + Rust sidecar/FFI | electron-builder | Electron 生态与组件周边成熟，Auto-update 与企业打包资料多 | 体积更大，安全面更宽，当前 Rust/Tauri 资产会被削弱或复杂化 | 不推荐，除非强依赖 Electron 生态 |
| 平台切换型 | Wails + React/TypeScript | Go + 前端 | wails build / NSIS | 桌面支持明确，Windows 安装器资料齐全 | 与当前 Rust core/CLI 主线方向冲突，几乎等于换道 | 不推荐 |

Tauri v2 已提供平台特定配置、bundler 配置和签名更新能力；Electron 官方则持续强调 context isolation 与 code signing 是安全与分发的基础；Wails 官方文档也明确支持 Windows/macOS/Linux 和 NSIS 安装器。考虑到当前仓库已经落在 Rust + Tauri 路线上，继续沿这条线深化，远比平台切换更低风险。citeturn0search1turn7search0turn1search3turn1search1turn1search7turn1search12

### 推荐目标架构

推荐保留现有的分层主线，但将它从“骨架”升级为“产品结构”：

```mermaid
flowchart LR
    U[用户] --> CLI[OpenD CLI]
    U --> UI[Desktop UI]
    UI --> Tauri[Tauri Backend]
    CLI --> Core[opend-core Runtime]
    Tauri --> Core

    Core --> Context[opend-context]
    Core --> Session[Session Repository]
    Core --> Policy[Permission Policy Engine]
    Core --> Tools[Tool Registry]
    Core --> Model[Model Gateway]
    Core --> EventBus[Event Transport]

    Context --> Directives[OPEND.md / .opendignore / Project Map / Summary]
    Session --> Sqlite[(SQLite)]
    Session --> Jsonl[(Event JSONL / Checkpoints)]
    Policy --> Rules[Policy Store / Allow Lists / Audit Trail]
    Tools --> Files[File Mutation Service]
    Tools --> Cmd[Command Runner]
    Model --> Providers[OpenAI-compatible / Future Multi-provider]

    Ext[Plugin / MCP Adapter] --> Core
    EventBus --> UI
    EventBus --> CLI
    Ops[Updater / Telemetry / Release Service] -.-> Tauri
```

这张图与当前仓库的基本方向一致：protocol、core、session、tools、model、desktop、CLI 都已存在；真正新增的，是把 `opend-context`、更正式的 permission policy、会话查询 API、可审计的更新/运维能力、插件/MCP 执行层补齐，并把 desktop UI 升级成可维护的展示层，而不是继续把产品逻辑塞在单个 `main.ts` 中。fileciteturn14file0L1-L1 fileciteturn41file0L1-L1 fileciteturn24file0L1-L1

### 关键运行流程

```mermaid
flowchart TD
    A[用户在 CLI 或 Desktop 输入消息] --> B[加载 Session + Context + Settings]
    B --> C[构造 ModelRequest]
    C --> D[流式请求模型]
    D --> E{是否返回 Tool Call}
    E -- 否 --> F[写入 Assistant Message]
    F --> G[累计 Usage / Cost]
    G --> H[发出 Done Terminal Event]
    E -- 是 --> I[发出 ToolCallStart]
    I --> J[生成 PermissionRequest]
    J --> K{Policy 决策}
    K -- Deny --> L[发出 PermissionResolved + Error]
    K -- Allow --> M[执行工具]
    M --> N{是否文件变更}
    N -- 是 --> O[创建 Checkpoint + 记录 FileChange]
    N -- 否 --> P[记录 ToolResult]
    O --> P
    P --> Q[把工具结果作为 Tool Message 回灌]
    Q --> C
```

当前代码已经实现这条流程的大半段，但正式版需要把 `Context`、`Cost`、`Checkpoint Query`、`Policy Audit`、`History Replay` 与 `Rollback` 补成完整产品链条。当前工具层默认 1MB 文件上限、200 行输出上限和 30 秒命令超时，这些默认值可以保留为 v1 安全基线，但必须真正可通过配置与 UI/CLI 设置穿透。fileciteturn27file0L1-L1 fileciteturn28file0L1-L1 fileciteturn36file0L1-L1

## 模块详细设计

### 核心运行时与上下文系统

当前 `opend-core` 已经完成运行时调度，但还缺失正式的上下文管理与成本核算。后续建议新增 `opend-context` crate，并在 core 中引入 `ContextAssembler` 与 `CostLedger`。其职责不是替代 runtime，而是为 runtime 提供“本轮模型请求前的上下文成品”。这样既能解决 `/compact` 占位问题，也能把 `OPEND.md`、项目地图、裁剪策略、摘要接口、token 预算全部拉进正式链路。`MIGRATION_DEVELOPMENT_PLAN.zh-CN.md` 本来就把这部分定义为必须迁移，但当前 workspace 还没有对应 crate。fileciteturn41file0L1-L1 fileciteturn14file0L1-L1

建议新增以下接口与数据结构：

| 接口/结构 | 说明 |
|---|---|
| `ContextSource` | 读取 `OPEND.md`、`.opendignore`、project map、session summary、最近文件变更 |
| `ContextAssembler::build()` | 输入 session、project state、settings，输出 `PromptBundle` |
| `PromptBundle` | `system_directives`、`history_window`、`project_summary`、`tool_hints`、`token_budget` |
| `CostLedger::record()` | 根据 provider/model/usage 计算 `cost_usd` 并写回 session |
| `RunController` | 每个 session 一次只允许一个活跃 run；提供 cancel、status、resume 语义 |
| `RuntimeSettingsResolved` | 把 config、CLI overrides、desktop settings 合并为真正生效的配置快照 |

这里必须修正当前配置穿透缺口。正式版 `ModelRequest` 不得再把 `temperature`、`max_tokens` 固定为 `None`；`router` 要么真正接入 provider 选择，要么从配置模型里移除；`CostLedger` 要为 `Session.cost_usd` 提供真实来源。否则 UI 上显示的 model/cost 会长期不可信。fileciteturn36file0L1-L1 fileciteturn27file0L1-L1 fileciteturn29file0L1-L1 fileciteturn34file0L1-L1

错误处理上，建议保留库层 typed error、边界层 `anyhow` 的当前风格，但新增统一错误代码枚举并传到 CLI/desktop。最低集应包括：`CONFIG_INVALID`、`CREDENTIAL_MISSING`、`MODEL_UNAVAILABLE`、`MODEL_TIMEOUT`、`MODEL_STREAM_INTERRUPTED`、`TOOL_NOT_FOUND`、`PERMISSION_DENIED`、`PATCH_CONFLICT`、`FILE_HASH_MISMATCH`、`SESSION_CORRUPT`、`UPDATE_SIGNATURE_INVALID`。桌面 Tauri commands 和 CLI 输出都要包含 `code + message + retryable + context_id` 四元组，避免只有字符串错误。并发要求上，v1 明确采用“单 session 单活跃 run、跨 session 可并行”的策略；同一工作区的写操作必须带文件级互斥锁，避免两个 run 同时修改同一文件。

### 工具、文件变更与权限模型

工具层不需要换方向，但要从“能用”升级到“可审核、可恢复、可配置”。当前 `opend-tools` 的 `PathValidator`、`.opendignore`、哈希、差异与命令执行策略已经存在；正式版的工作是把它抽成可被 CLI/desktop/common tests 共享的 `FileMutationService` 与 `CommandExecutionPolicy`。fileciteturn28file0L1-L1

建议以如下对象为主：

| 对象 | 字段 |
|---|---|
| `FileMutationRequest` | `session_id`、`path`、`mode(write/edit/patch)`、`expected_hash`、`content_or_patch`、`reason` |
| `FileMutationResult` | `change_id`、`before_hash`、`after_hash`、`diff`、`checkpoint_id`、`applied` |
| `PermissionRule` | `subject(session/global)`、`action_pattern`、`risk`、`scope(once/session/global)`、`expires_at` |
| `PermissionDecisionRecord` | `request_id`、`decision`、`actor(user/policy)`、`reason`、`timestamp` |
| `CommandPolicy` | `allowed_shell`、`timeout_secs`、`max_output_bytes`、`deny_patterns`、`allow_patterns` |

权限判定推荐采用明确优先级：**显式 deny > 显式 allow once > allow for session > project policy > global auto_allow > ask**。当前 `PermissionConfig.auto_allow` 和 `denied_commands` 已在配置模型里声明，但并未真正成为统一策略源，这会让用户感觉“配置写了但没生效”。后续必须把 config 与 policy engine 统一，以 policy engine 做唯一决策入口。fileciteturn36file0L1-L1 fileciteturn28file0L1-L1 fileciteturn25file0L1-L1 fileciteturn26file0L1-L1

对于文件保存，v1 不建议默认继续用“整文件重写”。推荐流程是：前端永远保存为 draft；真正提交时，backend 先生成 diff preview，再按以下顺序执行：`permission -> checkpoint -> expected_hash 校验 -> apply_patch/edit_file -> file_change 事件 -> post-save 校验`。只有新建文件时才走 `write_file`。这样能比当前实现更好地支持冲突检测、审计和恢复。性能目标建议设定为：小于 1MB 的文本文件 diff 预览 P95 < 500ms；目录浏览采用 lazy load，单次读取默认 200 条但允许前端分页；命令执行默认 30 秒超时，可按策略上调但上限 10 分钟。

### 会话、存储、备份与恢复

当前 `LocalSessionStore` 已经实现 JSON 文件、index、events JSONL、checkpoints，这个方向足够做 v1，但需要正式引入“仓储层双实现”：**JSON 兼容实现继续保留，SQLite 成为正式默认实现，JSONL event log 作为审计与恢复旁路。**原因不是炫技，而是当前配置中已经定义了 `StorageBackend::Sqlite`，但实际上并未实现；如果不补齐，就会持续留下“配置能力大于真实能力”的结构性债务。fileciteturn36file0L1-L1 fileciteturn35file0L1-L1

建议的存储设计如下：

| 层 | 介质 | 作用 |
|---|---|---|
| Session 主存储 | SQLite | query、history replay、usage/cost 汇总、checkpoint 元数据、settings snapshots |
| 事件追加日志 | JSONL | 审计追踪、崩溃恢复、问题排查、导出 |
| Checkpoint 快照 | SQLite blob 或单独 JSON | 精确恢复某次文件改动前状态 |
| 导出/迁移格式 | JSON | 人类可读、与旧 Python 会话兼容 |

恢复策略要优先基于 `checkpoint + event replay`，而不是只依赖 session JSON。建议定义恢复目标：**RPO 15 分钟以内，RTO 30 分钟以内**，这是 v1 对本地应用已经足够进取且现实的基线。备份可分三层：本地自动快照、用户手动导出会话包、可选远端加密备份。由于用户规模与预算未指定，远端备份默认关闭；但后端接口与数据格式必须预留。

特别需要新增两类 API：`get_session_history(session_id)` 与 `list_checkpoints(session_id)`。原因很简单：当前 runtime 已经能依赖历史继续工作，但桌面 UI 不能完整显示旧会话历史，导致引擎和界面状态脱节。把 query API 补齐，UI 才能进入真正的“resume closed loop”。fileciteturn24file0L1-L1 fileciteturn25file0L1-L1 fileciteturn35file0L1-L1

### 桌面端、CLI 与扩展层

桌面端后续不应该继续沿当前单文件 `main.ts` 扩写。当前 UI 的价值在于证明 Tauri bridge 可用，而不是证明这套前端架构可长期维护。正式版建议把前端升级为组件化应用，并划分为六个稳定区域：项目切换、会话与历史、主对话流、活动时间线、文件/差异工作区、设置与运维抽屉。`DesktopState` 和 Tauri commands 则负责唯一真相。fileciteturn24file0L1-L1 fileciteturn25file0L1-L1

建议 desktop Tauri command 契约扩展为如下接口：

| Command | 输入 | 输出 | 说明 |
|---|---|---|---|
| `get_app_state` | 无 | `DesktopAppState` | 保留 |
| `open_project` | `path` | `DesktopAppState` | 保留，但需重建 session store / config cache |
| `list_sessions` | `project_path?`、`cursor?` | `SessionSummary[]` | 增加分页/过滤 |
| `get_session_history` | `session_id` | `SessionHistoryDto` | 新增，UI 历史回放必须 |
| `list_checkpoints` | `session_id` | `CheckpointDto[]` | 新增 |
| `revert_checkpoint` | `checkpoint_id` | `SessionSummaryDto` | 保留并增强 |
| `preview_mutation` | `FileMutationRequest` | `DiffPreviewDto` | 用于提交前审阅 |
| `apply_mutation` | `FileMutationRequest` | `FileMutationResult` | 新增，统一写入入口 |
| `list_logs` | `kind?` | `LogEntryDto[]` | 保留 |
| `read_log` | `path`、`tail?` | `LogContentDto` | 新增，真正 log viewer 所需 |
| `resolve_credentials` | provider | redacted state | 新增 |
| `set_credential` | provider、secret | void | 新增；生产环境走 keychain |
| `check_for_updates` | channel | `UpdateInfoDto` | 新增 |
| `install_update` | release_id | void | 新增 |

CLI 方面，当前交互 loop 已可复用，但产品化仍未完成。`opend config <key> [value]` 还只是占位输出，`/compact` 还没有上下文裁剪实现，`Ctrl-C` 取消运行也未形成完整的用户体验。建议 CLI 在 v1 明确补齐这几项，并新增 `opend logs`、`opend sessions`、`opend checkpoints`、`opend doctor`、`opend export-session`、shell completion、man page 与非交互模式 `opend run --input <file|text>`。fileciteturn26file0L1-L1

扩展层方面，不建议在 v1 实现“插件市场”，但必须把 plugin/MCP 运行闭环落地。仓库当前已经有插件 manifest 类型、MCP server config 与 adapter 占位，但这还不等于“可用扩展系统”。v1 的交付标准应是：可以从本地 manifest 装载一个 plugin provider，可以启动至少一个 MCP server，并在 tool call、permission、logging、timeout、crash handling 中被统一治理。fileciteturn38file0L1-L1 fileciteturn39file0L1-L1 fileciteturn27file0L1-L1

## 实施计划与任务分解

### 里程碑时间线

以下时间线以 **14 周** 为推荐节奏，前提是配置一个“3 名核心工程师 + 若干兼职支持角色”的中等强度团队。若资源更少，可以线性拉长到 18–20 周；若资源更强，可以把 Beta 压缩到 10–12 周，但不建议压缩测试与发布准备阶段。

```mermaid
gantt
    title OpenD 后续交付计划
    dateFormat  YYYY-MM-DD
    axisFormat  %m-%d

    section 基线收口
    代码与配置审计冻结            :a1, 2026-05-04, 5d
    配置穿透修复                  :a2, after a1, 8d
    错误码与边界协议统一          :a3, after a1, 6d

    section 核心能力补齐
    opend-context 落地            :b1, after a2, 10d
    Session API 与 SQLite 后端    :b2, after a2, 10d
    成本核算与凭证安全            :b3, after a2, 8d
    文件变更统一入口与权限 DSL    :b4, after a3, 10d

    section 产品界面
    Desktop UI 组件化重构         :c1, after b1, 12d
    会话历史/日志/检查点 UI       :c2, after b2, 10d
    CLI 产品化增强                :c3, after b1, 8d
    i18n 与可访问性               :c4, after c1, 8d

    section 扩展与发布
    Plugin/MCP 执行闭环           :d1, after b4, 10d
    CI/CD 与多平台打包            :d2, after c1, 10d
    安装升级与签名更新            :d3, after d2, 8d

    section 研发收尾
    全量测试与性能安全回归        :e1, after c2, 10d
    运维手册与应急预案            :e2, after d3, 5d
    Release Candidate             :milestone, after e1, 0d
    GA 发布                       :milestone, after e2, 0d
```

### 里程碑定义

| 里程碑 | 退出标准 |
|---|---|
| 架构冻结 | 配置穿透清单、接口清单、错误码清单全部冻结；不再新增 crate 级大重构 |
| 核心闭环完成 | context、session query、SQLite、cost、policy、file mutation 全部打通 |
| 产品 Beta | desktop UI 能完整展示会话历史、diff、checkpoint、logs；CLI 能完成完整 coding workflow |
| 发布候选 | 三平台构建/签名/安装/升级/回滚脚本跑通；测试通过率达标 |
| 正式发布 | 验收标准全部通过；运维手册、DPIA、发布说明、安装说明、回滚预案齐全 |

### 人力与工时估算

| 角色 | 建议投入 | 预计工时 |
|---|---:|---:|
| 技术负责人 / 架构师 | 0.8 人月 | 180h |
| Rust 工程师 A | 1.25 人月 | 280h |
| Rust 工程师 B | 1.15 人月 | 260h |
| 前端工程师 | 1.05 人月 | 240h |
| QA / 自动化测试工程师 | 0.8 人月 | 180h |
| DevOps / Release 工程师 | 0.55 人月 | 120h |
| UX / 产品设计 | 0.35 人月 | 80h |
| 安全与隐私合规顾问 | 0.2 人月 | 50h |
| 项目管理 / Scrum | 0.35 人月 | 80h |
| **合计** | 约 6.55 人月 | **1,470h** |

预算当前为“未指定”。若按精简模式执行，可把 QA、UX、合规顾问压缩为兼职支持，但代价是验收风险与返工风险都会明显上升。

### 可执行任务分解

以下任务表按 Jira/Issue 可直接落地。优先级定义：`P0` 必做，`P1` 应做，`P2` 可延期。

| ID | 任务 | 验收标准 | 估时 | 优先级 | 依赖 |
|---|---|---|---:|---|---|
| ARC-01 | 冻结现有模块边界与 crate 责任 | 输出 ADR；成员 crate、依赖方向、禁止方向写入仓库 | 12h | P0 | 无 |
| CFG-01 | 配置穿透到 model request | `temperature/max_tokens` 真正进入 `ModelRequest`；覆盖测试通过 | 16h | P0 | ARC-01 |
| CFG-02 | 配置穿透到 tools runtime | `max_file_size/max_output_lines/denied_commands` 生效；回归测试通过 | 18h | P0 | ARC-01 |
| CFG-03 | 配置持久化实现 | `opend config set/get/list` 真正可写入 global/project config | 20h | P0 | ARC-01 |
| CTX-01 | 新建 `opend-context` crate | crate 加入 workspace，能加载 OPEND.md/.opendignore，测试通过 | 24h | P0 | ARC-01 |
| CTX-02 | 实现 project map 与 token trimming | 大项目可生成项目摘要；`/compact` 生效 | 32h | P0 | CTX-01 |
| SES-01 | 新增 session query API | desktop/CLI 可读取完整历史与 checkpoints | 24h | P0 | ARC-01 |
| SES-02 | SQLite session backend | 支持 `Json/Sqlite` 切换；迁移脚本与回滚脚本齐全 | 40h | P0 | SES-01 |
| SES-03 | 成本核算与 ledger | `cost_usd` 可计算、可测试、可展示 | 20h | P1 | CFG-01 |
| SEC-01 | Keychain/Credential store 落地 | 桌面端可安全写入凭证；日志不泄密 | 32h | P0 | ARC-01 |
| SEC-02 | 权限 DSL 与策略持久化 | allow once/session/global、deny、过期规则全部可用 | 40h | P0 | ARC-01 |
| TOOL-01 | 统一 file mutation 入口 | 新建 `preview_mutation/apply_mutation`；所有写入统一走此入口 | 28h | P0 | SEC-02 |
| TOOL-02 | Patch/hash 冲突处理 | hash mismatch、patch conflict、dry-run 均有测试 | 24h | P0 | TOOL-01 |
| UI-01 | Desktop UI 组件化重构 | 不再依赖单文件 `innerHTML`；有状态层、组件层和测试层 | 56h | P0 | SES-01 |
| UI-02 | 会话历史 / checkpoint / log viewer | UI 可查看历史消息、checkpoint 列表与日志内容 | 48h | P0 | UI-01 |
| UI-03 | 项目选择器、设置页、更新页 | open project、credential、channel、about 页面可用 | 36h | P1 | UI-01 |
| UI-04 | i18n 与可访问性 | zh-CN/en-US 双语；键盘可达；WCAG 2.2 AA 基线通过 | 40h | P1 | UI-01 |
| CLI-01 | CLI 产品化增强 | `doctor/logs/sessions/checkpoints/export-session` 可用 | 32h | P1 | SES-01 |
| CLI-02 | Ctrl-C 取消与非交互模式 | 运行中可取消；`opend run` 可脚本化执行 | 24h | P1 | CFG-01 |
| EXT-01 | Plugin manifest loader | 本地 plugin manifest 可加载并列出 tool | 32h | P1 | ARC-01 |
| EXT-02 | MCP adapter 执行闭环 | 至少 1 个 MCP server 可调用并受权限与日志治理 | 48h | P1 | EXT-01 |
| REL-01 | GitHub Actions 多平台流水线 | lint/test/build/package/sign/upload 全链路通过 | 32h | P0 | UI-01 |
| REL-02 | 安装包配置与签名流程 | Win/macOS/Linux 构建产物齐全，签名/公钥管理文档齐全 | 40h | P0 | REL-01 |
| REL-03 | 更新策略与回滚策略 | stable/beta/canary 生效；回滚演练通过 | 24h | P0 | REL-02 |
| QA-01 | 单元/集成/E2E 自动化基线 | 覆盖门禁写入 CI；最低覆盖率阈值生效 | 36h | P0 | UI-01 |
| QA-02 | 性能/安全/恢复测试 | 压测、渗透、恢复演练、fuzz 清单执行并出报告 | 44h | P0 | QA-01 |
| OPS-01 | 运维手册与值班预案 | 安装、日志、更新失败、回滚、凭证丢失全部可操作 | 16h | P0 | REL-03 |
| CMP-01 | DPIA/隐私与数据保留策略 | 文档完整；外部模型提供方边界清楚；发布门禁接入 | 20h | P1 | SEC-01 |

### Jira / Issue 模板

```md
# 标题
[EPIC-KEY] <一句话任务标题>

## 背景
- 当前现状：
- 问题/风险：
- 与哪个里程碑相关：

## 范围
- In Scope:
- Out of Scope:

## 技术方案
- 目标模块：
- 接口/数据结构：
- 需要修改的文件/目录：
- 兼容性影响：

## 验收标准
- [ ] 功能验收一
- [ ] 功能验收二
- [ ] 单元测试通过
- [ ] 集成测试通过
- [ ] 文档更新完成

## 估时
- 开发：
- 测试：
- 评审：
- 总计（小时）：

## 优先级
P0 / P1 / P2

## 依赖关系
- Depends on:
- Blocks:

## 风险与回滚
- 风险点：
- 回滚方法：

## 交付物
- PR
- 测试报告
- 文档链接
```

## 工程治理、发布与运维

### 依赖清单、第三方服务与许可证策略

当前仓库显式展示出的核心依赖包括：Rust workspace 版本与 edition 统一管理，`tokio`、`reqwest`、`serde`、`clap`、`tracing`、`tauri` 等作为核心 Rust 依赖；desktop UI 则使用 `@tauri-apps/api`、`typescript`、`vite` 与 `@tauri-apps/cli`。此外，lockfile 已提交，这对可重复构建是好事，但目前 lockfile 中可见镜像解析地址包含 `registry.npmmirror.com`，需要在正式发布前决定是保留镜像、切回官方源，还是统一走企业级代理仓库。fileciteturn14file0L1-L1 fileciteturn17file0L1-L1 fileciteturn20file0L1-L1 fileciteturn71file0L1-L1

建议依赖与许可证管理分成三层：

| 类别 | 当前/计划依赖 | 许可证策略 | 备注 |
|---|---|---|---|
| Rust runtime | tokio、reqwest、serde、clap、tracing、tauri | 允许 MIT / Apache-2.0 / BSD 类；GPL/AGPL 默认禁入 | 以 `cargo metadata + SBOM` 为准 |
| Desktop UI | TypeScript、Vite、React（计划）、Monaco（计划） | 同上 | Monaco 体积与 CSP 需额外评估 |
| 安全/测试 | Playwright、Vitest、cargo nextest、依赖审计工具 | 允许开发期依赖，但要区分 runtime / dev-only | 进入 CI 门禁 |

第三方服务方面，v1 应把“必须依赖”和“可选依赖”分开。必须依赖通常只有模型提供方、代码签名证书、更新分发存储；可选依赖包括崩溃分析、遥测聚合、企业 MDM/软件分发。所有外部服务都要在架构里标注为“可替换”，并输出 DPA/服务清单。若使用 entity["company","OpenAI","ai lab"] 兼容接口之外的第三方模型服务，必须在合规表中分别标注数据驻留、日志保留与是否训练回流。

### CI/CD 流程

推荐的正式流水线建立在三条事实上：一是当前仓库已经有跨平台 release 脚本与 Tauri bundling 起点；二是 Tauri v2 支持平台特定配置和签名更新工件；三是 GitHub Actions 官方支持矩阵构建与 artifact 存储，并会在 artifact 上传/下载时提供 digest 校验辅助。fileciteturn43file0L1-L1 fileciteturn44file0L1-L1 citeturn0search1turn7search0turn1search8turn1search9

推荐流水线拆成五层：`lint`、`test`、`build`、`package`、`release`。其中 `lint/test/build` 对所有 PR 运行；`package` 只在 `main` 或 `release/*` 上运行；`release` 只在 tag 上运行。构建产物按 `os-arch-channel-version` 命名，所有产物必须附带 SHA256、SBOM、签名状态与发布说明。

### GitHub Actions 示例配置

```yaml
name: opend-ci

on:
  pull_request:
  push:
    branches: [main, release/**]
    tags: ["v*"]

jobs:
  lint-test:
    strategy:
      fail-fast: false
      matrix:
        os: [ubuntu-latest, macos-latest, windows-latest]
    runs-on: ${{ matrix.os }}

    steps:
      - uses: actions/checkout@v4

      - name: Setup Rust
        uses: dtolnay/rust-toolchain@stable
        with:
          components: clippy, rustfmt

      - name: Setup Node
        uses: actions/setup-node@v4
        with:
          node-version: 20
          cache: npm
          cache-dependency-path: apps/desktop-ui/package-lock.json

      - name: Install Linux system deps
        if: runner.os == 'Linux'
        run: |
          sudo apt-get update
          sudo apt-get install -y \
            libwebkit2gtk-4.1-dev \
            libappindicator3-dev \
            librsvg2-dev \
            patchelf

      - name: Install UI deps
        run: npm ci --prefix apps/desktop-ui

      - name: UI typecheck and build
        run: |
          npm run build --prefix apps/desktop-ui

      - name: Rust fmt
        run: cargo fmt --all -- --check

      - name: Rust clippy
        run: cargo clippy --workspace --all-targets -- -D warnings

      - name: Rust tests
        run: cargo test --workspace

  package:
    if: github.event_name == 'push'
    needs: lint-test
    strategy:
      fail-fast: false
      matrix:
        os: [ubuntu-latest, macos-latest, windows-latest]
    runs-on: ${{ matrix.os }}

    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - uses: actions/setup-node@v4
        with:
          node-version: 20
          cache: npm
          cache-dependency-path: apps/desktop-ui/package-lock.json

      - name: Install UI deps
        run: npm ci --prefix apps/desktop-ui

      - name: Build packages
        shell: bash
        run: |
          npm run build --prefix apps/desktop-ui
          cargo build -p opend-cli --release
          cd crates/opend-desktop
          ../../apps/desktop-ui/node_modules/.bin/tauri build

      - name: Generate checksums
        shell: bash
        run: |
          mkdir -p dist
          find target/release -type f \
            \( -name 'opend' -o -name 'opend.exe' -o -name '*.msi' -o -name '*.dmg' -o -name '*.AppImage' -o -name '*.deb' -o -name '*.rpm' \) \
            -exec sh -c 'sha256sum "$1" >> dist/SHA256SUMS.txt' _ {} \;

      - name: Upload artifacts
        uses: actions/upload-artifact@v4
        with:
          name: opend-${{ matrix.os }}-${{ github.sha }}
          path: |
            target/release/opend*
            target/release/bundle/**
            dist/SHA256SUMS.txt

  release:
    if: startsWith(github.ref, 'refs/tags/v')
    needs: package
    runs-on: ubuntu-latest
    steps:
      - name: Download artifacts
        uses: actions/download-artifact@v5
      - name: Publish release
        run: echo "publish step here"
```

### 打包、签名与多平台发布

当前仓库的 `tauri.conf.json` 已开启 `bundle.targets = "all"`，这可以继续保留，但正式版应明确主发包策略。建议 Windows 主发 **NSIS + MSI**，前者面向普通用户更新体验，后者面向企业 IT 分发；macOS 主发 **.app + .dmg**；Linux 主发 **AppImage + deb**，rpm 作为补充。当前 `bundle.icon` 为空，因此正式版必须补齐 `.ico`、`.icns` 与按尺寸生成的 PNG 集。fileciteturn19file0L1-L1

Tauri v2 的 updater 需要签名，而且该签名不可关闭；配置上可以生成 updater artifacts，并通过公钥与 endpoint 完成校验。Windows 侧应使用 entity["company","Microsoft","software company"] 的 SignTool，且现代 SDK 要显式传 `/fd` 与 `/td`；macOS 侧则必须使用 entity["company","Apple","consumer technology"] Developer ID 签名、开启 hardened runtime，并通过 `notarytool` 做 notarization。对于正式分发，这些都不是“可选增强”，而是基础门槛。citeturn7search0turn7search2turn6search1turn6search0

### 示例安装包配置与更新配置

```json
{
  "$schema": "https://schema.tauri.app/config/2",
  "productName": "OpenD",
  "version": "0.2.0",
  "identifier": "dev.opend.desktop",
  "mainBinaryName": "opend-desktop",
  "build": {
    "beforeDevCommand": "npm run dev --prefix ../apps/desktop-ui",
    "beforeBuildCommand": "npm run build --prefix ../apps/desktop-ui",
    "devUrl": "http://127.0.0.1:1420",
    "frontendDist": "../../apps/desktop-ui/dist"
  },
  "app": {
    "windows": [
      {
        "title": "OpenD",
        "width": 1440,
        "height": 900,
        "minWidth": 1024,
        "minHeight": 700
      }
    ],
    "security": {
      "csp": "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; connect-src 'self' https://updates.example.com https://api.example.com"
    }
  },
  "bundle": {
    "active": true,
    "targets": ["appimage", "deb", "rpm", "msi", "nsis", "dmg"],
    "icon": [
      "icons/32x32.png",
      "icons/128x128.png",
      "icons/icon.icns",
      "icons/icon.ico"
    ],
    "createUpdaterArtifacts": true
  },
  "plugins": {
    "updater": {
      "pubkey": "TAURI_UPDATER_PUBLIC_KEY_CONTENT",
      "endpoints": [
        "https://updates.example.com/stable/{{target}}/{{arch}}/{{current_version}}"
      ],
      "windows": {
        "installMode": "passive"
      }
    }
  }
}
```

### 示例签名流程脚本

```bash
#!/usr/bin/env bash
set -euo pipefail

APP_PATH="$1"
DMG_PATH="$2"

codesign --force --deep --options runtime \
  --sign "Developer ID Application: Example Corp" \
  "$APP_PATH"

xcrun notarytool submit "$DMG_PATH" \
  --apple-id "$APPLE_ID" \
  --team-id "$APPLE_TEAM_ID" \
  --password "$APPLE_APP_SPECIFIC_PASSWORD" \
  --wait

xcrun stapler staple "$APP_PATH"
xcrun stapler staple "$DMG_PATH"
```

```powershell
param([string]$Artifact)

signtool sign `
  /fd SHA256 `
  /td SHA256 `
  /tr http://timestamp.digicert.com `
  /sha1 $env:OPEND_SIGNTOOL_THUMBPRINT `
  $Artifact
```

### 安装与升级策略

安装策略建议分三个通道：`stable`、`beta`、`canary`。desktop 通过签名更新源拉取更新，CLI 通过发布页包管理器或简化安装脚本获取更新。由于 Tauri updater 默认按版本升级而不是回退，生产环境不应把“强制降级”当作主要回滚手段；默认策略应是**快速前滚热修复**，只有在极端情况下才启用受控的版本比较覆盖与降级策略。Tauri 官方确实允许通过覆盖版本比较逻辑实现回滚，但这应只在签名仍可信、通道仍受控的前提下使用。citeturn7search0turn0search0

CLI 安装建议如下：Windows 提供独立 zip + Scoop manifest；macOS 提供 tar.gz + Homebrew tap；Linux 提供 tar.gz、deb、rpm。desktop 与 CLI 版本号应共享一个 semver 主版本，但可以分别发包。安装与升级文档必须明确：系统要求、工作目录、配置文件位置、session 数据目录、日志目录、卸载后是否保留用户数据。

### 安全与权限模型

正式版的安全模型应把系统分成五个信任边界：前端 UI、Tauri backend/CLI boundary、core runtime、工具/子进程、外部模型与更新服务。当前代码的优点是工具执行与权限判断都在 Rust 侧；但仍需补上三类硬化：一是 frontend 的安全渲染与 CSP，二是凭证存储与脱敏，三是更新与插件边界。当前 `tauri.conf.json` 的 `csp:null` 在产品化阶段应被收紧；同时，考虑到当前前端是手写 `innerHTML` 模式，哪怕现在做了 `escapeHtml()`，也不应把未来复杂功能继续建立在这种渲染方式上。Tauri 配置文档本身就把 security/capabilities 作为主要配置项之一，因此这里必须升级。fileciteturn19file0L1-L1 fileciteturn24file0L1-L1 citeturn0search1

权限模型建议定义为：

| 层级 | 描述 |
|---|---|
| Global policy | 企业/默认配置，可下发 read/write/execute/deny 模式 |
| Project policy | 项目级规则，例如允许某些目录、拒绝某些命令 |
| Session grants | 本次会话“始终允许” |
| Run grants | 单次执行内允许一次 |
| User confirmation | ask 模式交互授权 |
| Hard deny | secrets、越界路径、破坏性命令、未签名插件、非法更新包 |

插件与 MCP 必须沿用同一权限模型，而不是开新后门。所有 secrets、token、API key、cookie、SSH key、`.env` 类文件的读写，都必须默认提升为危险动作。

### 隐私合规、国际化与可访问性

隐私侧，正式版至少要满足四个原则：**数据最小化、隐私保护设计、与风险相称的安全措施、以及 breach 响应机制**。GDPR 第 5 条要求合法性、透明性、目的限制与数据最小化；第 25 条要求 privacy by design/by default；第 32 条要求按风险采取适当技术与组织措施；第 33 条要求在适用情形下尽快且尽可能在 72 小时内向监管方通报数据泄露。因此，本地优先是优势，但并不能免除对外部模型供应商、遥测服务、更新服务、崩溃上传服务的处理边界说明。凡有远程传输，必须明确：传输了什么、保存多久、谁可访问、是否跨境、是否能关闭。citeturn3search0turn4search9turn4search0turn4search5

国际化与本地化上，建议 v1 直接采用 `zh-CN` 与 `en-US` 双语资源包。当前 HTML `lang="en"` 且字符串硬编码，意味着 i18n 还未开始；后续要改为统一词条系统、命令与按钮的 resource key、日志/错误的可本地化 message catalog。日期、数字、货币符号和快捷键帮助都应按 locale 切换。fileciteturn61file0L1-L1 fileciteturn24file0L1-L1

可访问性上，建议把目标直接设为 `WCAG 2.2 AA`。这是 entity["organization","W3C","web standards body"] 当前推荐的 Web 可访问性基线，覆盖键盘可达、焦点可见、标签与说明、错误提示、身份验证辅助等关键标准。对桌面应用来说，这至少意味着：所有主流程可仅键盘完成，焦点与快捷键可见，图标有文本替代，动态区域对读屏可感知，颜色不是唯一区分手段。citeturn5search0turn5search2

### 日志、监控、备份恢复与运维手册

当前 desktop backend 已有 app logs、crash logs 与 session event logs 的路径概念，这一点可以继续拉高到正式运维体系。日志建议分四类：应用日志、运行事件日志、命令执行日志、崩溃日志。应用日志按滚动文件保存；运行事件日志随 session 归档；命令执行日志记录 command、cwd、exit code、duration、stdout/stderr 摘要与截断标记；崩溃日志必须附版本、平台、构建号、panic location、active session id。fileciteturn25file0L1-L1 fileciteturn42file0L1-L1

推荐的运维动作基线如下：

| 场景 | 一线操作步骤 |
|---|---|
| 应用无法启动 | 检查签名与安装器完整性 → 读取 crash log → 以 `--safe-mode` 启动 |
| 会话损坏 | 从 SQLite/JSON 主存储恢复 → 重放 event JSONL → 必要时回退最近 checkpoint |
| 文件误改 | 打开 checkpoint 列表 → diff 审阅 → 回滚指定 checkpoint |
| 模型异常 | 切换 provider/profile → 降级至只读 plan 模式 → 记录 request id |
| 更新失败 | 保留旧版本安装包 → 禁用更新通道 → 前滚热修复 |
| 凭证泄露怀疑 | 立即清除本地 credential store → 轮换 provider key → 审计最近 event/command logs |
| 插件异常 | 拉黑插件 ID → 终止 plugin process → 隔离日志与 crash dump |

备份与恢复策略建议写进产品设置：默认本地每天一次轻量快照，最近 7 天保留；用户可手动导出 session bundle；企业版可接远端备份，但默认关闭。恢复时优先用 checkpoint，不直接覆盖当前工作目录。

## 质量保障与验收

### 完整测试计划

测试策略必须覆盖五个维度：正确性、安全性、稳定性、可恢复性、发布可用性。当前仓库已经有不少单元测试，但正式版要把“用户工作流”而不是“局部函数”作为主要对象。fileciteturn26file0L1-L1 fileciteturn27file0L1-L1 fileciteturn35file0L1-L1

| 测试层级 | 范围 | 重点用例 | 门禁 |
|---|---|---|---|
| 单元测试 | protocol/core/tools/session/config/model | path escape、hash mismatch、patch conflict、permission deny、tool delta 聚合、cost 计算 | PR 必跑 |
| 集成测试 | CLI + core、desktop backend + core、session store + filesystem | new session → send message → tool call → permission → checkpoint → resume | PR 必跑 |
| 端到端测试 | desktop UI、CLI 非交互模式、安装包 smoke | project open、chat streaming、history replay、log viewer、update check | main 必跑 |
| 性能测试 | 大项目目录、长会话、长 diff、命令输出、冷启动 | 10k 文件项目树、1000 条消息 session、1MB diff | RC 必跑 |
| 安全测试 | secrets、路径逃逸、命令滥用、签名更新、插件隔离 | `.env`/`.ssh` 访问、`../` 路径、危险命令、无签名更新包、恶意 plugin | RC 必跑 |
| 恢复测试 | checkpoint restore、event replay、索引重建、故障回滚 | 崩溃后继续、数据库损坏恢复、升级失败恢复 | RC 必跑 |
| 合规测试 | 数据最小化、日志脱敏、i18n、WCAG | API key 是否落日志、语言切换、键盘可达、焦点可见 | RC 必跑 |

推荐自动化覆盖目标：核心 Rust crate 语句覆盖率不低于 75%，工具层与 session 层关键路径覆盖率不低于 85%，desktop UI 关键用户旅程至少 12 条自动化 E2E，CLI smoke 至少 10 条。更关键的是“失败路径测试”必须与成功路径同等优先：权限拒绝、补丁冲突、模型超时、更新签名错误、SQLite 损坏、日志读取失败、项目切换失败都必须自动化。

### 自动化测试用例模板

```md
# 用例编号
E2E-DESKTOP-001

## 用例名称
恢复旧会话并显示完整历史

## 级别
E2E

## 前置条件
- 已存在一个包含 20 条消息的 session
- session 中含至少一次工具调用与一次 checkpoint
- 当前用户已配置有效模型凭证

## 测试步骤
1. 启动 desktop 应用
2. 打开目标项目
3. 在 session 列表中点击目标 session
4. 观察历史消息面板
5. 再发送一条新消息
6. 触发一次文件 diff 预览
7. 切换到 logs 抽屉

## 预期结果
- 历史消息按时间顺序完整显示
- 工具调用与 checkpoint 在活动时间线可见
- 新消息成功流式返回
- diff 预览显示正确
- logs 抽屉可加载最近日志
- 不出现空白状态、重复事件或未捕获异常

## 自动化实现
- 路径：tests/e2e/desktop/session-history.spec.ts
- 标签：desktop, regression, session

## 验收证据
- 运行截图
- 视频
- 日志片段
```

### 示例自动化测试脚本片段

Rust 集成测试示例：

```rust
#[tokio::test]
async fn apply_mutation_creates_checkpoint_and_records_file_change() {
    let fixture = TestFixture::new().await;
    let session = fixture.create_session().await;
    let before = fixture.read_file("src/lib.rs").await;

    let preview = fixture.preview_mutation("src/lib.rs", "replace_all", "old", "new").await;
    assert!(preview.diff.contains("-old") || preview.diff.contains("+new"));

    let result = fixture.apply_mutation_with_permission(
        session.id.as_str(),
        "src/lib.rs",
        "replace_all",
        "old",
        "new",
    ).await;

    assert!(result.checkpoint_id.is_some());
    assert_ne!(result.before_hash, result.after_hash);

    let after = fixture.read_file("src/lib.rs").await;
    assert_ne!(before, after);
}
```

前端 E2E 示例：

```ts
import { test, expect } from "@playwright/test";

test("resume session and display history", async ({ page }) => {
  await page.goto("http://127.0.0.1:1420");
  await page.getByRole("button", { name: /session-abc/i }).click();
  await expect(page.getByTestId("history-panel")).toContainText("tool result");
  await page.getByPlaceholder("Ask OpenD").fill("继续上一轮，先总结再修改");
  await page.getByRole("button", { name: /send/i }).click();
  await expect(page.getByTestId("activity-timeline")).toContainText("text_delta");
});
```

CLI smoke 示例：

```bash
set -euo pipefail

opend --project ./fixtures/demo --model gpt-test --resume last <<'EOF'
/info
/permissions ask
请读取 README.md 并给出三条建议
/exit
EOF
```

### 代码审查与分支策略

建议采用**主干开发 + 受保护发布分支**。`main` 始终可发布；功能开发走短期 `feat/*`；RC 阶段创建 `release/x.y`；线上补丁走 `hotfix/x.y.z`。所有合并都必须经 PR，不允许直接 push `main`。代码审查至少满足以下规则：

| 规则 | 要求 |
|---|---|
| Reviewer 数量 | 至少 2 人，其中 1 人必须是模块 owner |
| PR 大小 | 目标 < 600 行有效变更；超过则拆分 |
| 必需门禁 | lint、unit、integration、security scan 全绿 |
| 文档同步 | 影响接口、配置、行为时必须同步更新文档与 changelog |
| 破坏性变更 | 必须附 ADR/RFC 与迁移说明 |
| UI 变更 | 必须附截图或录屏 |
| 安全相关变更 | 必须附 threat model 片段与日志脱敏说明 |

PR 模板建议如下：

```md
## 变更摘要
## 用户影响
## 技术实现
## 风险点
## 回滚方案
## 测试证据
## 截图/录屏
## 文档更新
```

### 验收标准与交付物清单

最终验收建议分为“功能验收”“工程验收”“发布验收”三块。只有三块都通过，才算完成。

| 类别 | 验收标准 |
|---|---|
| 功能验收 | CLI 与 desktop 能独立完成 coding task；支持 session/resume/checkpoint/undo；文件修改可 preview 和回滚；权限模式 ask/plan/auto 正确 |
| 工程验收 | config 真正生效；keychain 可用；SQLite/JSON backend 可切换；日志与 crash 报告可读；i18n 与 a11y 基线达标 |
| 发布验收 | Win/macOS/Linux 产物可安装；签名与更新链路跑通；热修复与回滚演练通过；文档与 runbook 完整 |

交付物清单应至少包含：

| 交付物 | 内容 |
|---|---|
| 源代码 | workspace、前端、脚本、测试 |
| 构建流水线 | GitHub Actions、发布脚本、secret 说明 |
| 安装包 | Windows/macOS/Linux |
| SBOM 与许可证报告 | runtime/dev 依赖清单 |
| API 文档 | OpenAPI 3.1 模板与生成流程 |
| CLI 手册 | 命令、参数、示例、故障处理 |
| 运维手册 | 安装、日志、恢复、更新、回滚 |
| 安全与隐私文档 | threat model、DPIA、数据保留策略 |
| 测试报告 | 单元、集成、E2E、性能、安全 |
| 发布说明 | 已知限制、升级方式、兼容性说明 |

### OpenAPI / Swagger 模板示例

OpenAPI 3.1 本身就是语言无关的 HTTP API 描述标准，支持 JSON/YAML 表达，适合为未来的远程 session、update service 或企业控制面预先定义接口。下面给出一个可直接作为“未来云同步/更新控制面”模板起点的示例。citeturn2search0

```yaml
openapi: 3.1.0
info:
  title: OpenD Control Plane API
  version: 0.1.0
  summary: Future remote session, release, and policy control APIs for OpenD
servers:
  - url: https://api.example.com
tags:
  - name: Sessions
  - name: Runs
  - name: Checkpoints
  - name: Policies
  - name: Releases

paths:
  /v1/sessions:
    get:
      tags: [Sessions]
      summary: List sessions
      parameters:
        - in: query
          name: project_path
          schema: { type: string }
        - in: query
          name: limit
          schema: { type: integer, minimum: 1, maximum: 200 }
      responses:
        "200":
          description: Session list
          content:
            application/json:
              schema:
                type: object
                properties:
                  items:
                    type: array
                    items:
                      $ref: "#/components/schemas/SessionSummary"

  /v1/sessions/{session_id}:
    get:
      tags: [Sessions]
      summary: Get session history
      parameters:
        - in: path
          name: session_id
          required: true
          schema: { type: string }
      responses:
        "200":
          description: Session detail
          content:
            application/json:
              schema:
                $ref: "#/components/schemas/SessionDetail"

  /v1/sessions/{session_id}/checkpoints:
    get:
      tags: [Checkpoints]
      summary: List checkpoints
      parameters:
        - in: path
          name: session_id
          required: true
          schema: { type: string }
      responses:
        "200":
          description: Checkpoint list

  /v1/releases/latest:
    get:
      tags: [Releases]
      summary: Resolve desktop update manifest
      parameters:
        - in: query
          name: channel
          schema: { type: string, enum: [stable, beta, canary] }
        - in: query
          name: target
          schema: { type: string }
        - in: query
          name: arch
          schema: { type: string }
        - in: query
          name: current_version
          schema: { type: string }
      responses:
        "200":
          description: Update manifest
          content:
            application/json:
              schema:
                $ref: "#/components/schemas/ReleaseManifest"
        "204":
          description: No update available

components:
  schemas:
    SessionSummary:
      type: object
      required: [id, updated_at, project_path, model_name]
      properties:
        id: { type: string }
        updated_at: { type: string, format: date-time }
        project_path: { type: string }
        model_name: { type: string }
        message_count: { type: integer }
        total_tokens: { type: integer }
        cost_usd: { type: number }

    SessionDetail:
      type: object
      required: [id, messages]
      properties:
        id: { type: string }
        messages:
          type: array
          items:
            $ref: "#/components/schemas/SessionMessage"

    SessionMessage:
      type: object
      required: [role, timestamp]
      properties:
        role: { type: string, enum: [system, user, assistant, tool] }
        content: { type: string }
        timestamp: { type: string, format: date-time }

    ReleaseManifest:
      type: object
      required: [version, url, signature]
      properties:
        version: { type: string }
        pub_date: { type: string, format: date-time }
        notes: { type: string }
        url: { type: string, format: uri }
        signature: { type: string }
```

### 本地 CLI 使用手册草稿

```md
# OpenD CLI 使用手册

## 安装
- 下载对应平台的 `opend` 可执行文件
- 配置模型凭证：
  - 开发环境：`OPENAI_API_KEY` 或 `OPEND_MODEL__API_KEY`
  - 正式环境：使用系统凭证存储（推荐）

## 快速开始
```bash
opend --project /path/to/repo
```

## 常用参数
```bash
opend --project <path>
opend --model <model>
opend --permission ask|plan|auto
opend --resume <session-id|last>
opend version
opend config --list
opend migrate-sessions --from <legacy-dir>
```

## 推荐新增命令
```bash
opend doctor
opend sessions
opend checkpoints --session <id>
opend logs --tail 200
opend run --input "请分析当前仓库并给出变更建议"
opend export-session --session <id> --output session.zip
```

## 交互命令
```text
/help
/exit
/quit
/q
/clear
/cost
/mode ask|plan|auto
/model <name>
/compact
/undo
/sessions
/checkpoint [label]
/checkpoints
/restore <id>
/info
```

## 典型工作流
1. 打开项目
2. 查看 `/info`
3. 输入需求
4. 预览 diff
5. 确认权限
6. 查看 `/cost`
7. 创建 `/checkpoint`
8. 必要时 `/restore`

## 故障处理
- 模型无响应：检查 `OPENAI_API_KEY` 与网络
- 会话损坏：尝试 `opend checkpoints` 后恢复
- 权限卡住：切换 `/mode ask` 或检查 policy
- 输出过长：使用 `/compact` 或缩小任务范围
```

### 开发文档模板

下面给出最少必须落地的模板集合。

**ADR 模板**

```md
# ADR-00X: <决策标题>
- 状态：Proposed / Accepted / Superseded
- 日期：
- 决策人：
- 背景：
- 备选方案：
- 决策：
- 影响：
- 回滚条件：
```

**详细设计模板**

```md
# 详细设计：<模块名>
## 背景
## 目标
## 非目标
## 架构图
## 接口定义
## 数据结构
## 错误处理
## 并发模型
## 性能目标
## 安全考虑
## 测试计划
## 上线与回滚
```

**Threat Model 模板**

```md
# Threat Model：<功能/模块>
## 资产
## 对手模型
## 攻击面
## 主要威胁
## 现有控制
## 加固项
## 残余风险
```

**DPIA / 隐私评审模板**

```md
# DPIA：<功能/服务>
## 处理目的
## 数据类型
## 数据主体
## 处理范围
## 存储与保留
## 第三方接收方
## 跨境情况
## 风险评估
## 缓解措施
## 是否需要法务/安全复审
```

**运行手册模板**

```md
# Runbook：<场景>
## 触发条件
## 检查项
## 操作步骤
## 升级路径
## 回滚步骤
## 事后验证
## 记录要求
```

**事故复盘模板**

```md
# Incident Review：<事故标题>
## 摘要
## 时间线
## 影响范围
## 根因
## 发现与响应
## 修复动作
## 长期改进
## Owner 与截止日期
```

**发布说明模板**

```md
# Release Notes vX.Y.Z
## 亮点
## 兼容性影响
## Bug 修复
## 已知限制
## 升级说明
## 回滚说明
```

这套模板足以覆盖架构决策、模块设计、隐私与安全、测试、发布与运维的全生命周期。如果团队把这些模板与上面的任务表、CI/CD 配置和验收标准绑定，本计划就可以直接转化为实际开发执行。