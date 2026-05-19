# system_u1_sc: doWill 系统 U1 架构方案

状态：方案稿  
日期：2026-05-19  
适用范围：`crates/*`、`apps/desktop-ui`、CLI、Desktop、引擎、Agent 编排、后续多 Agent 协作

## 0. 结论先行

doWill 不应该被改造成“一个超大 Agent + 一堆前端补丁”。它应该被明确成一个工业级 Agent Runtime：

- `TaskRun` 是一次任务的唯一运行单位。
- `opend-core` 是唯一运行控制权中心，负责状态机、事件、计划审批、工具/引擎调度、权限、取消、验证、重规划。
- `Engine` 是能力单元，不是 Agent。引擎只暴露可声明、可审计、可权限控制的动作。
- `Agent` 是运行配置、目标、能力集合、记忆/上下文、交接策略的组合。
- CLI 和 Desktop 是运行时的两个适配器，不拥有业务执行权。
- 前端不是“前端引擎”，而是运行态投影、交互面板、检查器、编辑器、设置面板的组合。前端只能通过 typed IPC 请求后端执行。
- 多 Agent 未来应建立在 `TaskRun/TaskPlan/EngineResult/ArtifactRef` 上，而不是让多个模型互相发散聊天后直接改文件。

当前仓库已经有不少正确骨架：`Engine Protocol v2`、`opend-engine` registry、`TaskRun/TaskPlan`、`RunController`、`DecisionEngine`、`OrchestrationEngine`、`ModelGateway`、文件/搜索/数据/文档/命令引擎、session event log。问题不是“没有架构”，而是“控制面还没有完全收口，前端运行态投影重复，能力声明还不够强，未来多 Agent 的契约还没有被固定”。

本方案的目标是：保留现有骨架，收紧边界，补齐协议与验证，把系统升级为可持续扩展的产品架构。

## 1. 当前系统资产

### 1.1 已经值得保留的部分

后端：

- `crates/opend-protocol` 已经有 runtime event v3、`TaskRun`、`TaskPlan`、`EngineCall`、`EngineResult`、artifact/effect/error 等协议类型。
- `docs/Engines.md` 已经把 `EngineCall -> EngineResult` 定为引擎边界，并把 `opend-model` 定义成 Model I/O Gateway，而不是工作引擎。
- `crates/opend-engine` 已经有 engine descriptor、registry、tool owner routing、internal action routing，能防止工具名冲突。
- `crates/opend-core` 已经有 `RunController`、plan gate、plan approval、clarification、step transition、verification、replan budget。
- `crates/opend-decision-engine` 是纯决策层，不依赖工具、模型、文件、事件、权限，这个方向正确。
- `crates/opend-orchestration-engine` 是纯编排规划与验证层，已有 DAG/wave/worker validation 思路。
- `crates/opend-file-engine` 已经集中处理路径边界、ignore、hash、preview/apply、atomic mutation、artifact。
- `crates/opend-data-engine` 明确只做纯数据清洗/提炼，不抓网页、不读文件、不执行命令。
- `crates/opend-search` 已有 provider fanout、source ranking、fetch、evidence、telemetry、failure taxonomy。
- `crates/opend-model` 已有 provider/gateway/purpose/tool-call dialect/redaction，适合承接所有模型调用。
- `crates/opend-session` 已有 event projection、checkpoint、artifact、attachment、restore/import/export。
- `crates/opend-app` 已经承担 CLI/Desktop 共享 wiring 和 plan action。

前端：

- `apps/desktop-ui/src/ipc.ts` 已经通过 Tauri IPC 调后端，文件保存、diff、mutation、artifact、plan action 都不是浏览器直接执行。
- 组件目录已经基本按 sidebar/chat/topbar/inspector/common/settings/terminal/features 切分。
- `features/chat-runtime` 已经有 runtime projection 的方向。
- `submitTaskRunAction` 已经存在，能把 approve plan 和 submit clarification 收到同一类运行动作。
- 测试覆盖面已有 `App.test.tsx`、`store.test.ts`、`runtimeProjection.test.ts`、`runtimeTraceProjection.test.ts`、`runView.test.ts`、`ipc.test.ts`。

这些资产说明：U1 不需要推倒重写。真正要做的是“收口、固化、补契约、减少重复解释”。

### 1.2 当前主要风险

1. `opend-core/src/internal.rs` 过大，混合了 intake、plan gate、model loop、tool call、event emission、orchestration、finalization、错误恢复。它现在是运行真相，但也最容易继续膨胀。
2. `EngineActionDefinition` 的协议与文档不完全一致。文档要求 `output_schema`、`visibility`、`side_effects` 作为声明字段，但当前实现里这些更像计算默认值，无法成为稳定 manifest 合同。
3. `CapabilityMap` 维度偏窄，目前主要覆盖 answer/code/read/web/command/document。用户目标里的图片、文档生成、搜索清洗、提示优化、数据加工、多 Agent、外部 API、记忆、评测等能力还没有统一能力模型。
4. `RunController` 内部仍有工具分组字符串推断，例如按工具名推 `read/write/command/search`，后续容易变成硬编码。
5. `DecisionEngine` 的 task classifier 仍以启发式文本规则为主，且部分 CJK 文本存在编码损坏迹象。它可以做 fallback，但不能长期承担成熟产品的唯一意图理解。
6. Desktop/CLI 的 Plan 操作已有统一逻辑，但仍保留多个分散入口：`approve_task_plan`、`submit_clarification`、`resume_task_plan`、`submit_task_run_action`。兼容可以保留，产品入口应逐步收口。
7. Frontend 运行态被多处解释：`store.ts`、`runView.ts`、`features/chat-runtime`、`useWorkbenchController.ts` 都有 terminal/run-active/plan-card 逻辑。后续每加一个事件就可能多处修补。
8. `session.plan` 当前是单个 snapshot。短期可用，但多 run、多 Agent、多 plan 历史下，必须以 event log + run/plan graph 为真相，snapshot 只能是投影。
9. Desktop `runtime/orchestrator.rs` 现在更像 preflight scaffold。未来如果不约束，可能发展成第二个运行控制中心。
10. Search/Data/Document 的链路方向正确，但 citation、source freshness、trust、browser fallback、artifact 大对象策略需要成为产品合同。
11. 动态工具/插件/MCP 能力已有边界，但插件执行、manifest 信任、生命周期、审计与回滚还没有达到“可交付给客户”的强度。
12. 中文文档和部分源码字符串存在 mojibake 风险，影响用户可见文本、测试断言、提示词质量和长期维护。

## 2. 外部参考结论

本方案参考以下方向，不照抄框架，但吸收其工业化原则。

### 2.1 厂商策略

OpenAI Agents SDK 强调 agent、tool、handoff、guardrail、session、trace。对 doWill 的启发是：Agent 不等于模型调用，必须有工具契约、交接契约、会话状态和观测链路。

Anthropic 的 Building Effective Agents 把模式分成 workflow 和 agent，并强调 prompt chaining、routing、parallelization、orchestrator-workers、evaluator-optimizer。对 doWill 的启发是：先把确定流程做成 workflow/run state，再把不确定部分交给 agent 决策。

LangGraph 强调 durable execution、persistence、interrupts、human-in-the-loop。对 doWill 的启发是：Plan approval、clarification、permission、resume 都应是可持久化事件，不应只存在前端内存。

Google ADK、Microsoft Agent Framework、AutoGen 都在往 multi-agent、workflow、checkpoint/resume、人类介入、tooling、trace 方向收敛。对 doWill 的启发是：多 Agent 要先有可恢复的运行图和状态机，而不是先堆多个聊天模型。

MCP 把 tools、resources、prompts、roots、sampling、authorization 等能力定义成协议边界。对 doWill 的启发是：外部工具必须先声明、验证、授权，再接入 runtime。

### 2.2 开源项目

OpenHands 和 SWE-agent 都证明了 coding agent 的核心不是“多会说”，而是 workspace isolation、tool execution、observation、patch、test、rollback、trace。对 doWill 的启发是：代码任务的成功标准应落在 evidence、diff、test、checkpoint，而不是聊天输出。

LangGraph、AutoGen、ADK 等项目说明，多 Agent 的成熟形态通常是 graph/workflow/team，而不是自由聊天房。对 doWill 的启发是：`opend-orchestration-engine` 应生成可验证 DAG/worker plan，并把执行权交回 `opend-core`。

### 2.3 论文方向

- ReAct：reasoning + acting 的循环证明了观察结果要反馈给模型，但 action 必须是工具调用。
- Plan-and-Solve：先计划再执行能减少复杂任务漂移。
- ReWOO：把推理计划和工具观察解耦，可减少重复模型调用并提高可控性。
- LLMCompiler：将工具调用编译成可并行 DAG，是多引擎并行调度的参考。
- Reflexion：失败后基于反馈改进，但必须有明确 evaluation/evidence，否则会变成自我安慰。
- CodeAct：代码/命令可以作为 action，但必须有沙箱、权限、结果观察。
- MetaGPT/ChatDev 类 multi-agent 说明角色协作有价值，但产品系统必须收敛到 artifact、任务图和验收标准。

## 3. U1 目标架构

### 3.1 总体图

```mermaid
flowchart TD
    User["User"] --> UI["Desktop UI / CLI"]
    UI --> Adapter["opend-desktop / opend-cli adapters"]
    Adapter --> App["opend-app shared wiring"]
    App --> Core["opend-core Runtime Authority"]

    Core --> Protocol["opend-protocol contracts"]
    Core --> Session["opend-session event log / artifacts / checkpoints"]
    Core --> Model["opend-model ModelGateway"]
    Core --> Decision["opend-decision-engine"]
    Core --> Orchestration["opend-orchestration-engine"]
    Core --> Permissions["PermissionEngine"]
    Core --> Tools["opend-tools ProjectToolRegistry"]

    Tools --> EngineManager["opend-engine EngineManager"]
    EngineManager --> FileEngine["opend-file-engine"]
    EngineManager --> CodeEngine["opend-code-engine"]
    EngineManager --> SearchEngine["opend-search / search-service"]
    EngineManager --> DataEngine["opend-data-engine"]
    EngineManager --> DocumentEngine["Document Tool"]
    EngineManager --> CommandEngine["Command Work Engine"]
    EngineManager --> PluginMcp["Plugin / MCP Engines"]

    Session --> UIProjection["Frontend Runtime Projection"]
    Core --> UIProjection
```

### 3.2 唯一权威原则

系统只能有一个运行权威：`opend-core`。

`opend-core` 负责：

- 创建/恢复 `TaskRun`。
- 决定 `RunMode`、plan gate、clarification、approval、resume。
- 调用模型，但只通过 `opend-model::ModelGateway`。
- 选择可暴露工具和能力。
- 调用 `ProjectToolRegistry`，再由 `EngineManager` 分发到具体引擎。
- 发出 runtime events。
- 处理权限、取消、中断、checkpoint、verification、replan。
- 将引擎结果转成模型观察，并将最终回答转成用户消息。

其他层不做这些事：

- CLI/Desktop 不判断任务是否需要计划，只展示和提交动作。
- Frontend 不判断 run 是否真的完成，只投影事件。
- OrchestrationEngine 不直接执行文件写入或命令，只产生 worker graph/plan。
- DecisionEngine 不读文件、不调用模型、不执行工具。
- DataEngine 不抓网页、不读本地文件、不调用模型。
- ModelGateway 不执行工具、不访问项目文件、不绕过权限。

### 3.3 Engine 不是 Agent

Engine 是声明式能力提供者。它必须满足：

- 有稳定 `EngineDescriptor`。
- 有稳定 `EngineActionDefinition`。
- 每个 action 有 input/output schema、permission level、visibility、side effects。
- 输入输出必须可序列化、可测试、可记录、可截断、可脱敏。
- 副作用必须体现在 `EngineEffect` 或 artifact/evidence 中。
- 大内容必须走 `ArtifactRef`，不能塞爆 event/prompt。

Agent 是运行实体。它可以由以下组成：

- Persona/instruction。
- Task goal。
- Allowed engines/actions。
- Memory/context window。
- Handoff policy。
- Verification policy。
- Budget/cost/timeout。
- Artifact handoff set。

多 Agent 时，worker agent 不能直接越权写文件或执行命令。它只能在父 run 授权范围内产生 artifact、proposal、analysis、patch preview 或 verification evidence。真正修改仍走主 runtime 的 permission/checkpoint/mutation 链路。

## 4. 后端架构方案

### 4.1 Protocol Contract 层

位置：`crates/opend-protocol`

必须固定为所有端的契约中心：

- Runtime event type。
- TaskRun/TaskPlan/PlanStep。
- EngineCall/EngineResult/EngineArtifact/EngineEffect。
- Permission/Checkpoint/Mutation/Artifact。
- DTO 可从协议派生，但不能私自发明语义。

U1 需要补齐：

1. 将 `EngineActionDefinition` 中的 `output_schema`、`visibility`、`side_effects` 变成稳定序列化字段。
2. 给 `EngineActionDefinition` 加 `engine_id` 或 owner metadata，避免 UI/策略只能靠 tool name 反推来源。
3. 给 tool/action 加 typed capability tags，例如 `read.project_file`、`write.project_file`、`execute.shell`、`fetch.web`、`refine.data`、`generate.document`、`generate.image`。
4. 给 `TaskPlanStep.allowed_tool_groups` 逐步替换或增强为 typed capability constraints。
5. 增加 golden/stability tests，覆盖 JSON shape。

禁止：

- 新增事件时只在前端 string switch 里补。
- 在 Desktop DTO 里创造后端协议没有的状态真相。
- 为某个 UI 卡片临时新增后端字段但不写协议测试。

### 4.2 Core Runtime 层

位置：`crates/opend-core`

U1 后的目标模块：

- `runtime/intake.rs`：输入、附件、session、context assembly。
- `runtime/run_gate.rs`：Plan/Auto gate、clarification、approval decision。
- `runtime/planning.rs`：模型计划生成、schema parse、fallback plan。
- `runtime/model_loop.rs`：模型 turn、tool call 循环、streaming。
- `runtime/tool_dispatch.rs`：权限、engine call、observation、artifact。
- `runtime/run_controller.rs`：TaskRun/TaskPlan 状态机。
- `runtime/orchestration_adapter.rs`：把 OrchestrationEngine graph 转成 runtime 可执行计划。
- `runtime/finalization.rs`：verification、final answer、terminal event。
- `runtime/errors.rs`：recoverable/interrupted/blocked/failure envelope。

短期可以不改变 public API，但要把 `internal.rs` 的职责逐步抽走。目标不是“文件变小”本身，而是防止运行权威被散落到多个地方。

`RunController` 应升级成明确的核心组件：

- 只能由它推进 `TaskRunStatus` 和 material plan step。
- 只能由它决定 blocked/terminal/replan/verify。
- tool evidence 必须通过它记录到 plan step。
- 它不调用模型、不读文件、不做 UI DTO。

### 4.3 Decision 层

位置：`crates/opend-decision-engine`

目标：纯决策，不执行。

U1 升级方向：

- 将 `TaskCompilation` 扩展成 `IntentProfile`：
  - `goal_type`：answer/understand/modify/generate/search/analyze/operate。
  - `target_domain`：code/file/document/image/web/data/config/session/unknown。
  - `risk`：read/write/execute/network/secret/public_surface。
  - `required_capabilities`：typed capability tags。
  - `confidence` 和 `missing_information`。
- 保留 deterministic heuristic 作为 fallback。
- 可通过 `ModelGateway` 做 intent compile，但模型调用必须由 core 发起，DecisionEngine 只接收已编译输入或返回纯结构。
- CJK/多语言触发词必须用 UTF-8 修复并加测试，不允许继续积累 mojibake。

### 4.4 Orchestration 层

位置：`crates/opend-orchestration-engine`

目标：生成可验证执行图，不直接执行。

U1 多 Agent 前置原则：

- Orchestration graph 是 `TaskRun` 的子图。
- Worker 不共享可变状态，只通过 artifact/evidence/handoff events 通信。
- 并行 worker 不能写同一 target；写操作必须回到主 runtime。
- Research/analysis worker 默认 read-only。
- Patch-proposal worker 只能生成 patch artifact 或 mutation preview，不能绕过 permission。
- Verification worker 可运行命令，但必须受权限、timeout、cwd、output budget 约束。
- Synthesis worker 只汇总 evidence，不制造未验证结论。

### 4.5 Engine/Tool 层

位置：`crates/opend-engine`、`crates/opend-tools`、各 engine crate

目标：从 tool-name routing 升级为 capability routing。

每个 engine 必须声明：

- `engine_id`
- `engine_kind`
- `version`
- `capabilities`
- `actions`
- `permission_profile`
- `side_effects`
- `health`
- `artifact_policy`
- `timeout_policy`

Action 必须声明：

- `name`
- `description`
- `input_schema`
- `output_schema`
- `permission_level`
- `visibility`
- `side_effects`
- `capability_tags`
- `stable` 或 `experimental`

Engine 分类建议：

- Source Engines：file/search/document/API/DB/git/session/context。
- Refinement Engines：data clean、HTML/JSON/CSV normalize、prompt context compress、citation extract。
- Reasoning Engines：model gateway、decision、evaluation、planning parse。
- Execution Engines：file mutation、command、plugin/MCP、tool factory。
- Generation Engines：document generation、image generation、code synthesis。
- Orchestration Engines：graph planning、worker assignment、handoff。
- Memory Engines：session summary、long-term memory、artifact index。

注意：`opend-model` 仍是 gateway，不变成“模型引擎”。如果需要把模型能力纳入 capability map，应暴露为 `reason.model_call` 这样的受控能力描述，而不是让任意 engine 调模型。

### 4.6 Search/Data/Document 链路

用户关心“搜索出来的网页清洗、给模型的提示词优化、文档生成”。U1 需要把链路明确：

```text
SearchEngine fetches sources
  -> DataEngine refines untrusted web/document data
  -> Session stores artifacts/evidence/citations
  -> Core decides whether model sees summary, table, citation, or artifact ref
  -> ModelGateway performs reasoning/generation
  -> Document/Image/Code engines materialize outputs if needed
```

规则：

- SearchEngine 负责找和取，不负责相信。
- DataEngine 负责清洗和结构化，不负责联网。
- Core 负责选择什么进入 prompt。
- ModelGateway 负责调用模型。
- Output engine 负责落地产物。
- Evidence 必须能追溯到 source/artifact。

### 4.7 Session/Event/Artifact 层

位置：`crates/opend-session`

目标：event log 是真相，snapshot 是投影。

U1 规则：

- 所有可恢复动作必须发 event。
- approval、clarification、permission、checkpoint、cancel、replan、verification 都不能只存在前端内存。
- `Session.plan` 短期保留为 current plan snapshot。
- 多 Agent 前应引入 plan/run history projection：按 `run_id` 和 `plan_id` 查询，而不是只看单个 `session.plan`。
- ArtifactRef 是大内容唯一正确通道。
- Event 中不得泄露 secret，必须保持 redaction。

## 5. 前端架构方案

### 5.1 前端模块不是 Engine

前端建议命名为 surface/panel/controller/view/store，而不是 engine。原因：

- Engine 在后端代表有权限和副作用的能力。
- 前端模块只负责展示、输入、投影、请求后端动作。
- 如果前端也叫 engine，未来容易把执行权放进 UI。

建议前端结构：

```text
apps/desktop-ui/src
  features/runtime-workbench
    shell/
    panels/
    projections/
  features/chat-runtime
    domain/
    store/
    components/
  features/request-control
    plan-actions/
    permission-actions/
    clarification-actions/
  components/sidebar
  components/chat
  components/topbar
  components/inspector
  components/common
  ipc/
```

不要求一次搬目录，但 U1 后所有新逻辑按这个边界放。

### 5.2 单一 Runtime Projection

当前运行态解释散在：

- `store.ts`
- `runView.ts`
- `features/chat-runtime/store/*`
- `useWorkbenchController.ts`
- `OverviewView` 的部分卡片逻辑

U1 目标：

- `features/chat-runtime` 成为唯一 runtime event projection 域。
- `store.ts` 只保存 workspace/session/UI draft，不再重复判断 terminal/run-active/plan step。
- `runView.ts` 逐步变成 selector wrapper 或被并入 `features/chat-runtime`。
- `useWorkbenchController.ts` 只 orchestrate UI actions，不再包含复杂 plan card projection。
- 所有 terminal 判断共用一个函数，且它从协议状态派生。

前端核心类型建议：

```ts
interface RunProjection {
  sessionId: string;
  activeRunId?: string;
  runs: Record<string, RunProjectionItem>;
  current?: RunProjectionItem;
  pendingPermission?: PermissionView;
  planCards: PlanCardView[];
  timeline: TimelineItem[];
  diagnostics: RuntimeDiagnostic[];
}
```

### 5.3 IPC 收口

已有 `submitTaskRunAction`，应将它作为新 UI 的标准入口：

- approve plan
- submit clarification
- request changes
- cancel run
- resume approved plan
- later: accept patch proposal, retry failed step, start worker, stop worker

兼容命令可以保留，但 UI 新逻辑不应继续调用旧入口：

- `approveTaskPlan`
- `submitClarification`
- `resumeTaskPlan`

目标 IPC 形态：

```ts
submitRunAction({
  session_id,
  run_id,
  action: {
    type,
    plan_id,
    revision,
    payload
  }
})
```

### 5.4 前端安全边界

允许：

- 读文件：通过 `api.readFile`。
- 预览 diff/mutation：通过后端 preview。
- 保存文件：通过后端 hash-aware/permission-aware API。
- 模拟 terminal：只能展示或调用后端安全 API。
- 展示 command output：来自 runtime event 或后端 API。

禁止：

- 在前端直接运行系统命令。
- 在前端直接写项目文件。
- 在前端根据按钮状态伪造 run completed。
- 在 UI 里 hardcode 某个工具名决定权限。
- 在 UI 中保存 secret 或原始未脱敏 event。

## 6. 产品级能力地图

U1 后建议形成一份可机器读取的 capability map：

| 能力域 | 示例能力 | 权限 | 典型引擎 | 备注 |
| --- | --- | --- | --- | --- |
| `project.read` | 读文件、列目录、搜索代码 | read | file/code | 默认低风险 |
| `project.write` | 写文件、patch、apply mutation | write | file/code | 必须 hash/checkpoint |
| `command.execute` | 运行测试、构建、脚本 | execute | command | 必须 timeout/cwd/output limit |
| `web.search` | 搜索、打开网页 | network | search | 结果不可信 |
| `data.refine` | HTML/JSON/CSV 清洗、摘要、表格 | read/internal | data | 不联网不写文件 |
| `document.read` | PDF/DOCX/HTML/OCR 读取 | read | document | 大内容走 artifact |
| `document.generate` | 生成 docx/pdf/md | write | document generation | U1 可后置 |
| `image.generate` | 生成/编辑图片 | write/network/model | image generation | 要 artifact/asset contract |
| `model.reason` | 规划、总结、评估 | model | model gateway | 只能由 core 发起 |
| `agent.orchestrate` | worker graph、handoff | internal | orchestration | 不直接执行副作用 |
| `plugin.call` | MCP/plugin tool | varies | plugin/mcp | manifest + permission |
| `session.memory` | summary、artifact index | read/write session | session/memory | 不泄露 secret |

## 7. 多 Agent 目标模型

多 Agent 不应先做“多个聊天窗口互相说话”。建议模型：

```text
Parent TaskRun
  TaskPlan
    Step 1: inspect
      WorkerRun: context-agent, read-only
    Step 2: research
      WorkerRun: research-agent, web/data only
    Step 3: patch proposal
      WorkerRun: code-agent, patch artifact only
    Step 4: apply
      Parent runtime applies mutation with permission/checkpoint
    Step 5: verify
      WorkerRun: verifier-agent, command execute allowed
    Step 6: synthesize
      Parent runtime final answer
```

通信规则：

- Worker 输出 artifact/evidence，不直接修改 parent state。
- Parent 决定是否采纳。
- 所有副作用经 parent permission。
- 所有 worker 有 budget、timeout、allowed capability tags。
- 失败必须有 failure event 和 recoverability。

## 8. 安全与数据保护

必须保持以下不变量：

- Secret 不进日志、event、UI、artifact、测试快照。
- 文件写入必须 permission-aware、hash-aware、diff-aware、checkpoint-aware。
- 命令必须 permission-aware、cancellable、timeout-bound、cwd-bound、output-bound。
- Path 必须拒绝越界，除非有明确功能与测试。
- MCP/plugin 必须 validate manifest、entrypoint、tool name、permission。
- 模型调用必须经过 `ModelGateway`，不得在任意 engine 中直接拼 HTTP。
- 大内容走 artifact，event 只放摘要和引用。
- UI 不能成为执行权威。

## 9. U1 验收标准

架构验收：

- 任意运行状态都能从 event log 投影出来。
- 任意工具/引擎 action 都能查到 owner、schema、permission、side effects、capability tags。
- 任意 plan approval/clarification/resume 都通过统一 run action 或兼容包装进入同一后端路径。
- 任意 UI run status 都来自单一 projection。
- 任意文件写入都有 diff/hash/checkpoint 或明确说明不需要。
- 任意 command 有 timeout/cancel/output limit。

测试验收：

- Protocol golden/stability tests 覆盖 EngineActionDefinition、TaskRun/TaskPlan、EngineResult。
- Core tests 覆盖 plan gate、approval resume、clarification resume、cancel、replan、verification。
- Engine tests 覆盖 registry conflict、capability tags、side effects、artifact refs。
- Session projection tests 覆盖多 run、多 plan、terminal、stale update。
- UI tests 覆盖 projection、plan cards、submitTaskRunAction、terminal events。
- Smoke 覆盖 CLI plan/auto、desktop run event、file mutation、command verification。

产品验收：

- 用户可清晰看到 Agent 正在计划、等待确认、执行、调用哪个能力、产生什么证据、是否完成验证。
- 失败时能看到错误分类、可恢复性、下一步建议。
- 多 Agent 能解释 worker 的职责、权限和产物。
- 开发者能根据能力声明接新引擎，不需要改一堆硬编码 switch。

## 10. 禁止事项

- 禁止为了某个 UI bug 在多个文件复制 terminal 判断。
- 禁止用 tool name 字符串硬编码权限策略作为长期方案。
- 禁止让 frontend 直接写文件或执行命令。
- 禁止让 OrchestrationEngine 直接执行副作用。
- 禁止让 DataEngine 联网或读项目文件。
- 禁止让 ModelGateway 越过 core 调工具。
- 禁止新增协议字段不加稳定性测试。
- 禁止把多 Agent 做成无状态互聊。
- 禁止“先能跑再说”的补丁式架构迁移。
- 禁止把计划文档当 source of truth；最终以代码、协议、测试、smoke 为准。

## 11. 推荐落地顺序

1. 固化协议和能力声明。
2. 收口 core runtime 控制面。
3. 把前端 runtime projection 做成单一来源。
4. 升级 capability map 和 engine manifest。
5. 再做多 Agent worker graph。
6. 最后做高阶能力：文档生成、图片生成、长期记忆、插件市场。

这个顺序的原因：没有协议和运行控制面，多 Agent 只会放大混乱；没有单一 projection，前端会继续靠补丁维持；没有 capability map，新增引擎会继续硬编码。

## 12. 参考资料

- OpenAI Agents SDK: https://openai.github.io/openai-agents-python/
- OpenAI practical guide to building agents: https://cdn.openai.com/business-guides-and-resources/a-practical-guide-to-building-agents.pdf
- Anthropic, Building Effective Agents: https://www.anthropic.com/engineering/building-effective-agents
- Anthropic Claude Code docs: https://docs.anthropic.com/en/docs/claude-code/overview
- LangGraph overview: https://docs.langchain.com/oss/python/langgraph/overview
- Model Context Protocol specification: https://modelcontextprotocol.io/specification/
- Microsoft AutoGen: https://microsoft.github.io/autogen/stable/
- Microsoft Agent Framework: https://learn.microsoft.com/en-us/agent-framework/overview/
- Google Agent Development Kit: https://google.github.io/adk-docs/
- OpenHands: https://github.com/All-Hands-AI/OpenHands
- SWE-agent: https://github.com/SWE-agent/SWE-agent
- ReAct: https://arxiv.org/abs/2210.03629
- Plan-and-Solve: https://arxiv.org/abs/2305.04091
- ReWOO: https://arxiv.org/abs/2305.18323
- Reflexion: https://arxiv.org/abs/2303.11366
- LLMCompiler: https://arxiv.org/abs/2312.04511
- CodeAct: https://arxiv.org/abs/2402.01030
- MetaGPT: https://arxiv.org/abs/2308.00352
