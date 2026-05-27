# doWill / OpenD 项目运行链路图

本文基于当前仓库代码与 U1 架构文档整理，目标是回答两个问题：

1. 整个项目从用户输入到最终输出如何运行。
2. 每个关键节点是什么，负责什么，不负责什么。

## 一句话总览

doWill / OpenD 是一个本地 Coding Agent Runtime。CLI 和 Desktop 是入口适配器，React 前端只负责展示与交互，真正的运行权威在 `crates/opend-core`。模型调用统一经过 `crates/opend-model`，工具调用统一走 `EngineCall -> EngineResult` 协议，文件、命令、搜索、插件、MCP 等能力由 engine/tool 层提供，所有运行状态通过 session event log 持久化，再投影回 CLI 或 Desktop UI。

## 总体链路图

```mermaid
flowchart TD
    User["用户: 输入任务、审批计划、响应权限、查看结果"]

    subgraph Entrypoints["入口层"]
        CLI["opend-cli: 命令行入口"]
        DesktopUI["apps/desktop-ui: React/Tauri 前端"]
        DesktopBackend["opend-desktop: Tauri 后端与 IPC 命令"]
    end

    subgraph SharedApp["共享应用装配层"]
        AppWiring["opend-app: 统一装配 config/model/tools/session/plan actions"]
        Config["opend-config: 全局/项目配置、权限模式、工具设置、模型设置"]
        Credentials["opend-credentials: keychain/env/config 凭证解析与脱敏"]
    end

    subgraph Runtime["核心运行时"]
        Core["opend-core::AgentRuntime: 唯一运行控制中心"]
        Context["opend-context + core intake: 项目上下文、会话历史、附件、压缩上下文"]
        Decision["opend-decision-engine: 意图/能力/工具暴露/执行图纯决策"]
        RunController["RunController + planning_control: TaskRun/TaskPlan 状态机、计划门、澄清、审批、重规划、验证"]
        ModelLoop["model loop: 流式模型回合、工具调用循环、最终回答"]
        Permission["PermissionEngine: read/write/execute/plugin/MCP 权限判定"]
    end

    subgraph Model["模型边界"]
        Gateway["opend-model::ModelGateway: provider 适配、流式事件、tool-call 方言转换、usage"]
        Provider["OpenAI compatible / Responses / Anthropic / Custom HTTP"]
    end

    subgraph Tools["工具与引擎层"]
        ProjectTools["opend-tools::ProjectToolRegistry: 项目工具注册表"]
        EngineManager["opend-engine::EngineManager: 工具 owner routing、冲突检测、内部 action 路由"]
        FileEngine["opend-file-engine: 路径安全、读写、diff、hash、artifact、checkpoint 相关文件能力"]
        CodeEngine["opend-code-engine: 代码任务证据与代码相关工具"]
        SearchEngine["opend-search / search-service: web/local 搜索、source/evidence"]
        DataEngine["opend-data-engine: 不可信数据清洗、结构化、data packet"]
        CommandEngine["CommandWorkEngine: 命令执行、cwd/timeout/output/file effects"]
        DocumentEngine["DocumentWorkEngine: 文档读取、markdown/content_ref"]
        ToolEngine["ToolWorkEngine: 动态/生成工具、工具工厂、registry"]
        PluginMcp["PluginMcpWorkEngine: 本地 plugin 与 MCP 工具边界"]
    end

    subgraph Persistence["持久化与投影"]
        Session["opend-session: session JSON/SQLite、event log、message、plan/run snapshot"]
        ArtifactStore["Session artifact store: 大内容、命令输出、diff、文档内容"]
        Checkpoints["Checkpoints: 会话与运行时恢复点"]
        EventTransport["EventTransport: CLI 输出或 Desktop opend://runtime-event"]
        Projection["features/chat-runtime: 前端 runtime projection、plan card、trace、permission、diagnostics"]
    end

    User --> CLI
    User --> DesktopUI
    DesktopUI -->|Tauri invoke| DesktopBackend
    DesktopBackend --> AppWiring
    CLI --> AppWiring
    AppWiring --> Config
    AppWiring --> Credentials
    AppWiring --> Gateway
    AppWiring --> ProjectTools
    AppWiring --> Session
    AppWiring --> Core

    Core --> Context
    Core --> Decision
    Core --> RunController
    Core --> ModelLoop
    ModelLoop --> Gateway --> Provider
    ModelLoop --> Permission
    Permission -->|allow/deny| ModelLoop
    ModelLoop -->|EngineCall| ProjectTools
    ProjectTools --> EngineManager
    EngineManager --> FileEngine
    EngineManager --> CodeEngine
    EngineManager --> SearchEngine
    EngineManager --> DataEngine
    EngineManager --> CommandEngine
    EngineManager --> DocumentEngine
    EngineManager --> ToolEngine
    EngineManager --> PluginMcp
    ProjectTools -->|EngineResult| ModelLoop

    Core -->|RuntimeEvent| Session
    Core -->|large content| ArtifactStore
    Core --> Checkpoints
    Core --> EventTransport
    Session --> Projection
    EventTransport --> Projection
    Projection --> DesktopUI
    EventTransport --> CLI
```

## Desktop 运行链路

```mermaid
sequenceDiagram
    actor U as 用户
    participant UI as React UI
    participant IPC as apps/desktop-ui/src/ipc.ts
    participant D as opend-desktop::DesktopState
    participant A as opend-app
    participant C as opend-core::AgentRuntime
    participant S as opend-session
    participant E as DesktopEventTransport

    U->>UI: 输入消息或点击计划/权限动作
    UI->>IPC: sendMessage / submitTaskRunAction / respondPermission
    IPC->>D: Tauri invoke
    D->>D: ensure_session, active run lane, preflight
    D->>S: stage_attachments / load session
    D->>A: build_model_gateway, build_engine_manager, runtime_config
    D->>C: spawn run_agent 或 resume_approved_plan
    C->>S: append_message, append_event, checkpoint, artifact
    C->>E: publish RuntimeEvent
    E-->>UI: opend://runtime-event
    UI->>UI: normalize, reduce, project into chat/plan/trace/permission
```

Desktop 的关键点：

- `apps/desktop-ui` 不直接执行命令或写项目文件，只通过 IPC 请求后端。
- `opend-desktop` 做 Tauri command、session binding、active run lane、permission hub、错误兜底。
- `DesktopRunOrchestrator` 当前主要承担 preflight scaffold，真正 agent 执行仍交给 `AgentRuntime`。
- `DesktopEventTransport` 把后端 runtime events 以 `opend://runtime-event` 推给前端。

## CLI 运行链路

```mermaid
sequenceDiagram
    actor U as 用户
    participant CLI as opend-cli
    participant A as opend-app
    participant C as opend-core::AgentRuntime
    participant M as opend-model
    participant T as opend-tools
    participant S as opend-session

    U->>CLI: opend run / interactive / plan approve
    CLI->>A: load config, session_store, tools, model, runtime_config
    CLI->>C: run_agent 或 resume_approved_plan
    C->>M: stream_model
    M-->>C: text/tool_call/usage/done
    C->>T: EngineCall
    T-->>C: EngineResult
    C->>S: append events/messages/artifacts/checkpoints
    C-->>CLI: RunOutcome + events
    CLI-->>U: human output 或 --json
```

CLI 的关键点：

- `opend-cli/src/app.rs` 使用 `clap` 解析命令，非交互 `run_noninteractive` 会创建 `AgentRuntime`。
- CLI 权限通过 `CliPermissionEngine` 决定，`ask` 模式会在终端询问，`plan/auto` 有各自自动允许规则。
- `--json` 模式输出 session、run、events、usage、cost、changed\_files、error 等结构化数据。

## AgentRuntime 内部主循环

```mermaid
flowchart TD
    A["RunAgentRequest: session_id, project_root, input, attachments, run_id"] --> B["load session + build context messages"]
    B --> C["append redacted user message"]
    C --> D["compile_task + compile_runtime_intent"]
    D --> E["DecisionEngine.decide_runtime"]
    E --> F["emit run_started + task_run_created"]
    F --> G{"RunController.apply_run_control"}
    G -->|"直接回答/只读"| H["进入模型循环"]
    G -->|"需要澄清"| G1["生成 clarification plan, emit blocked events, 返回 blocked outcome"]
    G -->|"需要计划审批"| G2["生成 TaskPlan, emit plan_approval_requested, 返回 blocked outcome"]
    G -->|"已批准计划"| G3["emit approved execution payloads, 进入执行"]
    G3 --> H
    H --> I["ModelGateway.stream_model"]
    I --> J{"模型输出"}
    J -->|"text_delta"| J1["emit text_delta"]
    J -->|"usage"| J2["append usage/cost, emit usage_updated"]
    J -->|"tool_call delta/start"| K["emit engine_call_delta / engine_call_started"]
    J -->|"done 且无 tool_call"| L["final guard + pre_response hook + append assistant message"]
    K --> M["validate tool call against exposed tools and plan step"]
    M --> N["build PermissionRequest"]
    N --> O{"PermissionEngine"}
    O -->|"deny"| O1["emit error/run_activity, fail TaskRun"]
    O -->|"allow"| P["execute_tool_call_with_hooks"]
    P --> Q["ProjectToolRegistry.execute_cancellable"]
    Q --> R["EngineResult + trace diagnostics"]
    R --> S["emit engine_call_finished + run_activity"]
    S --> T["advance plan step + checkpoint + evidence"]
    T --> U["tool result becomes bounded model observation"]
    U --> H
    L --> V["emit assistant_message_completed + done + final_response activity"]
    V --> W["complete_task_plan_if_running: verify/replan/done"]
    W --> X["RunOutcome"]
```

AgentRuntime 的关键点：

- 它是唯一运行权威，负责 `TaskRun`、`TaskPlan`、权限、工具执行、取消、验证、重规划和最终事件。
- 模型只产生文本和工具调用请求，真正执行必须回到 runtime 的 permission/tool path。
- `EngineResult` 会被脱敏、预算裁剪，大内容转成 `ArtifactRef`，再作为有界 observation 返回给下一轮模型。
- 对修改类任务，completion 必须有工具/变更证据，否则会失败或要求继续执行。

## 工具与 Engine 路由链路

```mermaid
flowchart TD
    A["模型请求 tool_call"] --> B["opend-core 校验工具是否暴露"]
    B --> C["PermissionRequest: action/risk/mode/context"]
    C --> D["PermissionEngine allow/deny"]
    D --> E["ProjectToolRegistry"]
    E --> F["EngineManager registry"]
    F --> G{"owner_of(tool_name)"}
    G --> File["FileWorkEngine"]
    G --> Code["CodeWorkEngine"]
    G --> Search["SearchWorkEngine"]
    G --> Data["DataWorkEngine"]
    G --> Command["CommandWorkEngine"]
    G --> Document["DocumentWorkEngine"]
    G --> Tool["ToolWorkEngine"]
    G --> Plugin["PluginMcpWorkEngine"]
    File --> R["EngineResult: artifacts/effects/diagnostics"]
    Code --> R
    Search --> R
    Data --> R
    Command --> R
    Document --> R
    Tool --> R
    Plugin --> R
    R --> H["opend-core: event budget, redaction, model observation, session event"]
```

Engine 层的关键点：

- `opend-engine` 只做 engine 注册、工具冲突检测、owner routing、内部 action routing。
- `opend-tools::ProjectToolRegistry` 组合所有 built-in、动态工具、plugin、MCP 工具。
- `opend-file-engine` 是文件安全边界，负责路径限制、ignore、hash、diff、atomic mutation、artifact。
- `CommandWorkEngine` 负责非交互命令，绑定 cwd、timeout、输出预算，并记录命令产生的文件影响。
- `DataWorkEngine` 可作为内部 `data.refine` action 处理搜索/文档输出，不自己联网、不直接读项目文件。
- plugin/MCP 必须经过 manifest/tool name/permission 边界后才进入 `EngineResult`。

## Event 与 UI 投影链路

```mermaid
flowchart LR
    Core["opend-core emit RuntimeEvent"] --> Redact["redacted_event + event budget"]
    Redact --> Store["opend-session append_event JSONL/SQLite"]
    Store --> Snapshot["project_task_plan_event 更新 session.plan / runs snapshot"]
    Redact --> Transport["EventTransport"]
    Transport --> CLI["CLIEventTransport 或 QuietEventTransport"]
    Transport --> Desktop["DesktopEventTransport emit opend://runtime-event"]
    Desktop --> UIHandler["useWorkbenchController.handleRuntimeEvent"]
    UIHandler --> Reducer["features/chat-runtime reduceRuntimeEvent"]
    Reducer --> Selectors["projection selectors"]
    Selectors --> Views["ChatTimeline / PlanCard / RunTrace / PermissionDialog / Diagnostics"]
```

Event 层的关键点：

- `RuntimeEvent` 是运行态协议，包含 `run_started`、`task_plan_created`、`engine_call_finished`、`permission_request`、`done`、`error` 等。
- `opend-session` 的 event log 是事实来源，`session.plan` 和 `session.runs` 是从事件投影出来的快照。
- 前端 `features/chat-runtime` 根据事件投影消息流、计划卡、权限弹窗、运行轨迹和诊断。
- `text_delta` 在 UI 中走局部 streaming state，避免每个 token 触发整棵组件树重渲染。

## 节点说明表

| 节点                     | 位置                                                | 是什么                    | 作用                                                                       | 主要输入                                                | 主要输出                                     |
| ---------------------- | ------------------------------------------------- | ---------------------- | ------------------------------------------------------------------------ | --------------------------------------------------- | ---------------------------------------- |
| React UI               | `apps/desktop-ui/src`                             | 桌面前端界面                 | 展示会话、计划、权限、文件、诊断，收集用户操作                                                  | 用户消息、按钮操作、runtime event                             | IPC 调用、UI state                          |
| IPC Client             | `apps/desktop-ui/src/ipc.ts`                      | Tauri invoke 封装        | 把前端动作转成后端命令                                                              | sendMessage、submitTaskRunAction、respondPermission 等 | Tauri command result                     |
| UI Controller          | `useWorkbenchController.ts`                       | 前端工作台控制器               | 监听 runtime event、刷新快照、处理权限/计划动作                                          | `opend://runtime-event`、snapshot、用户动作               | reducer action、projection 输入             |
| Runtime Projection     | `features/chat-runtime`                           | 前端事件投影域                | 由事件生成 plan card、run trace、permission、diagnostics                         | RuntimeEvent\[]、session messages、snapshot plan      | UI view model                            |
| Desktop Backend        | `crates/opend-desktop/src/app.rs`                 | Tauri 后端               | 管理项目/session binding、IPC、active run、permission hub、事件推送                  | Tauri 命令、配置、session                                 | AgentRuntime task、DesktopAppState、events |
| DesktopRunOrchestrator | `crates/opend-desktop/src/runtime`                | 桌面预检外壳                 | stage attachments、探测工具数量、构建 preflight 上下文                                | SendMessageInput、session store、config               | PreparedRun                              |
| CLI                    | `crates/opend-cli/src/app.rs`                     | 命令行入口                  | 解析命令、装配 runtime、输出 human/json                                            | clap command、config、stdin                           | RunOutcome、JSON、终端输出                     |
| opend-app              | `crates/opend-app`                                | 共享装配层                  | 构建 model gateway、engine manager、runtime config、session store、plan action | AppConfig、project path                              | Runtime dependencies                     |
| Config                 | `crates/opend-config`                             | 配置模型与加载器               | 合并全局/项目配置，提供 model/tools/permissions/context/session 设置                  | `.opend/config.yaml`、env、CLI override               | AppConfig、diagnostics                    |
| Credentials            | `crates/opend-credentials`                        | 凭证与脱敏                  | 从 keychain/env/config 解析 API key，防止 secret 进入日志/事件                       | credential scope、provider                           | Credential、redacted text/json            |
| Session Store          | `crates/opend-session`                            | 会话持久化                  | 保存 messages、event log、checkpoints、artifacts、attachments、session snapshot | RuntimeEvent、messages、artifact bytes                | Session、events、ArtifactRef               |
| AgentRuntime           | `crates/opend-core/src/internal.rs`               | 核心 Agent 运行时           | 控制整次 run，协调模型、计划、权限、工具、事件、验证                                             | RunAgentRequest、runtime config                      | RunOutcome、RuntimeEvent、messages         |
| RunController          | `crates/opend-core/src/runtime/run_controller.rs` | TaskRun/TaskPlan 状态机辅助 | 决定计划步骤、工具过滤、step advance、verification/replan                             | Session、TaskPlan、EngineResult evidence              | EventPayload、verification decision       |
| Planning Control       | `crates/opend-core/src/planning_control.rs`       | plan/auto gate 策略      | 判断直接执行、澄清、计划审批、继续已批准计划                                                   | RunMode、TaskCompilation、RuntimeDecision             | PlanningControlAction                    |
| DecisionEngine         | `crates/opend-decision-engine`                    | 纯决策层                   | 构建能力图、工具暴露、代码步骤触发、执行图触发、completion 需求                                    | task、tools、engine metadata、intent                   | RuntimeDecision                          |
| OrchestrationEngine    | `crates/opend-orchestration-engine`               | 多 worker 图规划层          | 生成/验证 worker DAG，不直接执行副作用                                                | task、runtime decision、tools、config                  | OrchestrationPlan/State                  |
| ModelGateway           | `crates/opend-model`                              | 模型 I/O 网关              | 适配 provider、流式响应、tool-call 方言、usage、retry/cancel                         | ModelRequest、ModelCallContext                       | ModelEvent stream                        |
| Provider               | `opend-model` provider implementations            | 外部模型服务适配器              | 调 OpenAI-compatible、Responses、Anthropic、Custom HTTP                      | API key、model config、request                        | text/tool calls/usage                    |
| ToolProvider           | `opend-core::ToolRegistry` trait                  | runtime 到工具层接口         | 列出工具、执行可取消工具、返回 engine metadata                                          | EngineCall、EngineContext                            | EngineResult                             |
| ProjectToolRegistry    | `crates/opend-tools/src/internal.rs`              | 项目工具注册表                | 组合 built-in、动态工具、plugin、MCP，并做 data routing                              | ToolRuntimeConfig、EngineCall                        | EngineResult                             |
| EngineManager          | `crates/opend-engine`                             | Engine 注册与路由           | 根据 tool name 找 owner engine，拒绝冲突工具名                                      | WorkEngine descriptors/actions                      | Routed execution                         |
| FileWorkEngine         | `opend-tools` + `opend-file-engine`               | 文件能力引擎                 | read/list/search/diff/mutation/apply\_patch，记录 hash/diff                 | path/mutation request                               | FileChange、diff、read effects             |
| CodeWorkEngine         | `crates/opend-code-engine`                        | 代码任务能力                 | 项目图、符号、代码任务证据相关能力                                                        | code/search request                                 | structured code evidence                 |
| SearchWorkEngine       | `opend-tools` + `opend-search`                    | 搜索能力                   | web/local source 获取、排名、fetch、evidence                                    | query/url/config                                    | web source artifacts/data                |
| DataWorkEngine         | `opend-tools` + `opend-data-engine`               | 数据清洗能力                 | 清洗 HTML/JSON/CSV/搜索结果，标记 trust/source                                    | raw packet/source data                              | refined data packet                      |
| CommandWorkEngine      | `opend-tools`                                     | 命令执行能力                 | 非交互命令、timeout、cwd、输出限制、文件影响检测                                            | command/cwd/env/timeout                             | CommandOutput、ExecuteCommand effect      |
| DocumentWorkEngine     | `opend-tools` + `opend-file-engine/document.rs`   | 文档读取能力                 | 读取文档并生成 markdown/content artifact                                        | document path/ref                                   | text/artifact refs                       |
| ToolWorkEngine         | `opend-tools/src/tool_engine`                     | 动态和生成工具能力              | 工具发现、草稿、安装、调用 generated tools                                            | manifest/tool request                               | tool reports/results                     |
| PluginMcpWorkEngine    | `opend-tools`                                     | 外部扩展边界                 | 加载 plugin manifest、MCP server/tool，映射权限                                  | plugin/MCP call                                     | EngineResult                             |
| PermissionEngine       | CLI/Desktop implementations                       | 权限决策器                  | 根据 mode、authorization、rules、risk、session allow 决定 allow/deny             | PermissionRequest                                   | PermissionResolution                     |
| EventBudget            | `opend-core/src/runtime/event_budget.rs`          | 事件大小控制                 | 大文本、diff、stdout/stderr 转 artifact ref，保留 preview                         | EngineCall/EngineResult                             | bounded RuntimeEvent                     |
| ArtifactRef            | `opend-protocol/src/tool.rs`                      | 大内容引用                  | 用 URI/hash/mime/preview/trust 表示完整内容                                     | bytes/text/diff/output                              | inspectable reference                    |
| Checkpoints            | `opend-session` + core calls                      | 恢复点                    | session start、mutation 前后、code step、cancel/timeout 时保存状态                 | runtime state、workspace snapshot                    | CheckpointId                             |

## 关键运行分支

| 分支      | 触发条件                           | 运行方式                                                   | 用户看到什么                      |
| ------- | ------------------------------ | ------------------------------------------------------ | --------------------------- |
| 直接回答    | 简单问答或明确低风险只读任务                 | `RunController` 返回 `ContinueDirect`，进入模型循环             | 文本流、最终回答                    |
| 只读检查    | 分析/阅读/搜索类任务                    | 暴露 read/search/document/data 能力，权限通常较低                 | 工具轨迹、证据、回答                  |
| 澄清      | 目标不明、上下文不足、动态能力风险不确定           | 生成 blocked TaskPlan + clarification event              | 澄清卡片                        |
| 计划审批    | 修改、执行命令、复杂代码任务、能力扩展            | 生成 `TaskPlan`，等待 `submitTaskRunAction(approve_plan)`   | 计划卡、审批按钮                    |
| 已批准计划执行 | 用户批准后 resume 同一 run/plan       | plan steps 逐步运行，工具按 step capability 过滤                 | 步骤进度、证据、最终结果                |
| 权限等待    | 工具风险需要人工确认                     | emit `permission_request`，Desktop/CLI 等待用户             | 权限弹窗或终端确认                   |
| 工具失败可恢复 | 模型/工具暂时失败、重复失败、无进展             | emit recoverable status、error/run\_activity，可能 blocked | 诊断卡、失败原因                    |
| 取消      | UI stop、Ctrl-C、窗口关闭、timeout    | cancellation token 传播，pending permission 被拒绝           | cancelled/interrupted event |
| 大内容处理   | stdout/diff/document/data 超过阈值 | 写入 artifact store，event 内只放 preview/ref                | UI 可按 ref 读取 artifact       |

## 当前架构现状和注意点

- 项目的主干已经存在：`Engine Protocol v2/v3 event`、`TaskRun/TaskPlan`、`RunController`、`DecisionEngine`、`OrchestrationEngine`、`ModelGateway`、session event log、frontend runtime projection。
- `opend-core/src/internal.rs` 仍然承载了大量运行循环逻辑，虽然已经有 `runtime/*` 模块，但控制面还没有完全拆薄。
- Desktop 的 `runtime/orchestrator.rs` 当前是 preflight scaffold，不能把它理解成第二个 runtime authority。
- 前端已有 `features/chat-runtime` 单一投影方向，但 `store.ts`、`runView.ts`、`useWorkbenchController.ts` 仍有部分兼容逻辑。
- `submitTaskRunAction` 已经是新计划/运行动作入口；旧的 `approve_task_plan`、`submit_clarification`、`resume_task_plan` 等 IPC 仍保留兼容。
- 文件写入必须继续走 permission/hash/diff/checkpoint 路径，前端不能直接写项目文件，worker/orchestration 也不能绕过 parent runtime。

## 主要依据文件

- `README.md`
- `docs/Engines.md`
- `docs/system_u1_sc.md`
- `docs/system_u1.md`
- `crates/opend-cli/src/app.rs`
- `crates/opend-desktop/src/app.rs`
- `crates/opend-core/src/internal.rs`
- `crates/opend-core/src/planning_control.rs`
- `crates/opend-core/src/runtime/run_controller.rs`
- `crates/opend-core/src/runtime/tool_dispatch.rs`
- `crates/opend-core/src/runtime/permissions.rs`
- `crates/opend-protocol/src/event.rs`
- `crates/opend-protocol/src/session.rs`
- `crates/opend-protocol/src/tool.rs`
- `crates/opend-engine/src/lib.rs`
- `crates/opend-tools/src/internal.rs`
- `crates/opend-session/src/lib.rs`
- `crates/opend-model/src/lib.rs`
- `apps/desktop-ui/src/ipc.ts`
- `apps/desktop-ui/src/useWorkbenchController.ts`
- `apps/desktop-ui/src/features/chat-runtime/*`
