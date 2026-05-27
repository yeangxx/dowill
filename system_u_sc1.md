# system_u_sc1: doWill / OpenD 成熟 Agent 产品开发计划

生成日期：2026-05-25  
依据文档：`system_u_info1.md`、`docs/system_u1_sc.md`、`docs/system_u1.md`、`docs/Engines.md`、`docs/project-runtime-flow.md`  
计划性质：可执行开发计划。它把 `system_u_info1.md` 的审计结论转换成阶段、工单、验收门、验证命令和禁止事项。

## 0. 开发边界

本计划只做一件事：把 doWill / OpenD 从“已有正确骨架但运行合同未完全收束”推进到“运行时、引擎、证据、前端投影闭环的成熟 Agent 产品”。

必须坚持：

- `opend-core` 是唯一运行权威。
- Desktop、CLI、Frontend 只做入口、交互和投影。
- Engine 是 typed capability provider，不是 Agent。
- Agent 是由 goal、instructions、allowed capabilities、memory/context、handoff policy、budget、verification policy 组成的运行时组合。
- 任何需要工具、文件、命令、搜索、文档、图片、插件或 MCP 的任务，都不能被模型直接文本回答绕过。
- 文件写入、命令执行、插件/MCP 调用必须保持 permission-aware、hash-aware、diff-aware、checkpoint-aware、redaction-aware。
- 前端运行状态必须来自单一 projection，不能在多个组件里复制判断。

不做：

- 不推倒重写现有架构。
- 不新增并行 runtime。
- 不用 prompt 文案替代运行时约束。
- 不用长期工具名硬编码替代 capability tags。
- 不在 UI/CLI/Desktop 中决定真实 run 状态。
- 不把多 Agent 做成自由聊天房。

## 1. 总体开发顺序

优先级必须这样排：

1. 基线冻结与 golden tasks。
2. 修复误路由：`RuntimeIntentContract -> Capability Contract -> Completion Evidence Contract`。
3. 收束 `RunController` 和 `internal.rs` 膨胀问题。
4. 前端 Codex-like 单一对话运行面板。
5. Search/Data/Document/Image artifact 可信链路。
6. WorkerGraph / 多 Agent MVP。
7. Plugin/MCP/动态工具产品化。
8. 观测、评测、发布硬化。

原因：

- 没有证据门，前端再像 Codex 也只是展示不稳定状态。
- 没有 capability contract，新增引擎会继续靠硬编码和补丁维持。
- 没有单一 projection，UI 会继续在 `store.ts`、selector、controller、component 之间漂移。
- 没有父 run 控制，多 Agent 会放大权限和状态混乱。

## 2. 工作流总览

```text
User Request
  -> TaskRun
  -> RuntimeIntentContract
  -> TaskPlan / Acceptance Criteria
  -> Capability-scoped Engine Calls
  -> EngineResult
  -> EvidencePacket / ArtifactRef / Effects
  -> Verification / Repair / Replan
  -> FinalResultContract
  -> CLI/Desktop/Frontend projection
```

关键收敛点：

- Intent 决策不能只靠模型。
- Tool exposure 不能只靠工具名。
- Final answer 不能绕过 evidence。
- UI 不能绕过 backend event projection。
- Worker 不能绕过 parent runtime。

## 3. 里程碑定义

| 里程碑 | 目标 | 核心风险 | 成功标准 |
| --- | --- | --- | --- |
| M0 | 建立复现与验收基线 | 没有可复现错误，后续修复靠感觉 | 两个已知错误都有 golden tests |
| M1 | 路由和证据门闭环 | 代码/搜索任务被 direct answer | 需要工具的任务无证据不能完成 |
| M2 | Core runtime 模块化收束 | `internal.rs` 继续膨胀 | runtime 子模块职责明确，行为不漂移 |
| M3 | Codex-like 前端主面板 | UI 多处状态判断 | 单一 projection 驱动 plan/trace/final |
| M4 | Data/Search/Artifact 可信链路 | raw web/document 污染 prompt 或答案 | evidence 带 provenance，raw content 入 artifact |
| M5 | WorkerGraph MVP | 多 Agent 越权写文件或抢最终回答 | worker scoped capability，父 run 拥有副作用 |
| M6 | 扩展生态产品化 | plugin/MCP 越权或 schema 不稳 | manifest、permission、capability、artifact 全验证 |
| M7 | 发布硬化 | 回归不可见 | trace、eval、red-team、baseline checks 可运行 |

## 4. 阶段 P0：基线冻结与错误复现

目标：先定义什么算正确，避免后续越修越乱。

主要范围：

- `crates/opend-core/src/internal.rs`
- `crates/opend-decision-engine/src/intent_signals.rs`
- `crates/opend-decision-engine/src/intent_policy.rs`
- `crates/opend-decision-engine/src/tool_exposure.rs`
- `crates/opend-decision-engine/src/completion_evidence.rs`
- `apps/desktop-ui/src/features/chat-runtime/**`
- `apps/desktop-ui/src/__tests__/**`

开发任务：

1. 建立 `agent-routing-golden` 等价测试集。
2. 固化两个已知错误的复现：
   - 中文/英文代码修改任务不能 direct answer。
   - 最新信息/价格/版本/厂商策略任务不能跳过 web evidence。
3. 记录每个 golden case 的 expected intent、capability、evidence、final mode、UI projection。
4. 建立 UI run state matrix：
   - `intake`
   - `classifying`
   - `planning`
   - `awaiting_plan_approval`
   - `blocked_on_clarification`
   - `ready_to_execute`
   - `executing`
   - `waiting_permission`
   - `verifying`
   - `replanning`
   - `completed`
   - `failed`
   - `cancelled`
5. 检查 capability tag registry，列出缺失字段，不急着补实现。

验收门：

- 有测试能稳定复现“该改代码却直接回答”。
- 有测试能稳定复现“该搜索最新信息却直接回答”。
- UI 状态矩阵能映射到唯一 view model，不再只靠组件临场判断。
- `git status` 中已有用户改动不被覆盖。

建议验证：

```powershell
cargo test -p opend-decision-engine
cargo test -p opend-core run_agent_rejects_modify_completion_without_tool_evidence
cargo test -p opend-core run_agent_performs_web_research_for_fresh_commercial_query_even_when_intent_model_direct_answers
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts planCardState.test.ts store.test.ts
```

禁止：

- 为了让测试过而把某个中文词硬塞到 runtime 特判。
- 直接修改 UI 展示掩盖后端状态错误。
- 在本阶段引入新 public protocol 字段，除非已有测试和迁移计划。

## 5. 阶段 P1：RuntimeIntentContract

目标：把意图路由变成运行时合同，模型只能 proposal，不能成为唯一权威。

建议新增内部结构，位置优先：

- `crates/opend-core/src/runtime/intent_gate.rs`
- 或先在现有 `internal.rs` 附近最小实现，随后 P2 拆出。

合同字段：

```rust
RuntimeIntentContract {
    primary_goal,
    artifact_kind,
    required_capability_tags,
    forbidden_capability_tags,
    required_evidence_kinds,
    requires_plan_gate,
    requires_user_approval,
    fresh_external_evidence_required,
    capability_gap,
    allowed_final_modes,
    confidence,
    reasons,
}
```

开发任务：

1. 将 `compile_runtime_intent` 的输出收束到该合同语义。
2. deterministic signals 先给最低安全路线：
   - 修改/生成/执行类请求必须禁止 no-tool final。
   - 最新/当前/价格/版本/厂商策略必须要求 fresh external evidence。
   - “只分析别改”必须 forbidden write/execute。
   - 上下文依赖续作必须继承 pending run/plan 的 artifact 和 capability。
3. LLM intent 只参与补全和解释，不允许降级掉 deterministic required capability。
4. 对 capability gap 输出统一 blocker/draft path，不允许伪完成。
5. 为中文、英文、中英混合输入补测试。

验收门：

- 代码修改任务的 `allowed_final_modes` 不包含 `direct_answer_without_tool`。
- 新鲜事实任务的 `fresh_external_evidence_required=true`。
- No modification 请求不暴露 write/execute。
- 旧 direct answer 简单问答仍可走低风险路径。

建议验证：

```powershell
cargo test -p opend-decision-engine intent_policy
cargo test -p opend-decision-engine intent_signals
cargo test -p opend-core compile_runtime_intent
```

风险与控制：

- 风险：规则过宽导致普通问答都进入工具路径。
- 控制：保留 context-independent direct answer 测试，只对明确 capability/evidence 信号升级。

## 6. 阶段 P2：Capability Contract 与 Tool Exposure 收束

目标：工具暴露由 capability metadata 决定，不再依赖散落工具名。

主要范围：

- `crates/opend-protocol/src/tool.rs`
- `crates/opend-engine/src/lib.rs`
- `crates/opend-tools/src/internal.rs`
- `crates/opend-decision-engine/src/capability_map.rs`
- `crates/opend-decision-engine/src/tool_exposure.rs`
- 各 engine crate 的 action definition。

开发任务：

1. 盘点每个 `EngineActionDefinition` 是否具备：
   - `engine_id`
   - `capability_tags`
   - `permission_level`
   - `side_effects`
   - `input_schema`
   - `output_schema`
   - `visibility`
2. 将 tool exposure 输入统一为：
   - runtime intent contract；
   - plan step allowed/forbidden capability tags；
   - engine/action metadata；
   - permission mode；
   - dynamic tool policy。
3. 将工具名 fallback 限定为兼容路径，并写明迁移目标。
4. broad web search unavailable 必须有显式 blocker 或降级策略。
5. 新增 capability registry 测试，避免新 engine action 漏 metadata。

验收门：

- 代码修改只暴露 project/code/file 相关能力。
- 搜索任务只暴露 read/web/data refine 相关能力。
- document/image 生成走 artifact-producing capability。
- dynamic tool/plugin/MCP 不因普通修改任务被误暴露。

建议验证：

```powershell
cargo test -p opend-protocol
cargo test -p opend-engine
cargo test -p opend-tools
cargo test -p opend-decision-engine tool_exposure
```

禁止：

- 在 `opend-core` 里按工具名写长期策略。
- 让 permission level 替代 capability tag。
- 新增 engine action 却不声明 schema、side effects、capability tags。

## 7. 阶段 P3：Completion Evidence Gate

目标：最终回答前必须验证证据，杜绝“模型声称已完成”。

主要范围：

- `crates/opend-decision-engine/src/completion_evidence.rs`
- `crates/opend-core/src/internal.rs`
- 后续拆出的 `runtime/evidence_ledger.rs`
- 后续拆出的 `runtime/completion_gate.rs`
- `crates/opend-protocol/src/session.rs`

开发任务：

1. 定义 `RequiredEvidenceKind` 内部枚举：
   - `ProjectRead`
   - `ProjectMutation`
   - `CommandResult`
   - `WebEvidence`
   - `DataRefinement`
   - `DocumentArtifact`
   - `ImageArtifact`
   - `WorkerOutput`
   - `VerificationResult`
   - `ExplicitBlocker`
2. 将 `EngineResult` 转换为 evidence ledger entry。
3. 将 evidence ledger 映射到 `EvidencePacket`。
4. final answer 前调用 completion gate：
   - 修改任务无 mutation evidence 拒绝完成。
   - 新鲜事实无 web/read evidence 拒绝完成。
   - artifact task 无 artifact ref 拒绝完成。
   - command task 无 exit status 拒绝完成。
   - blocker 必须带原因、能力缺口或工具错误。
5. final result 输出 `FinalResultContract`。

验收门：

- 修改任务没有 file diff / mutating tool result 时不能 completed。
- 搜索任务没有来源 evidence 时不能 answered。
- 工具失败会进入 failed/blocker/retry，而不是成功回答。
- final answer 能追溯 plan、engine result、evidence、verification。

建议验证：

```powershell
cargo test -p opend-decision-engine completion_evidence
cargo test -p opend-core run_agent_rejects_modify_completion_without_tool_evidence
cargo test -p opend-core run_agent_performs_web_research_for_fresh_commercial_query_even_when_intent_model_direct_answers
cargo test -p opend-protocol
```

风险与控制：

- 风险：老任务缺少 evidence metadata，被误拦。
- 控制：允许明确 blocker 和 legacy compatibility evidence，但必须写测试并逐步移除。

## 8. 阶段 P4：Core Runtime 模块化收束

目标：降低 `crates/opend-core/src/internal.rs` 膨胀风险，保持行为稳定。

目标模块：

```text
crates/opend-core/src/runtime/
  run_controller.rs
  intent_gate.rs
  plan_gate.rs
  capability_gate.rs
  evidence_ledger.rs
  completion_gate.rs
  tool_loop.rs
  web_research.rs
  verification.rs
  worker_graph.rs
```

开发顺序：

1. 先移动纯 helper，不改行为。
2. 再移动有状态逻辑，每次只移动一个职责。
3. 每次移动后跑 focused tests。
4. 保持 public API、runtime events、session serialization 不漂移。
5. 拆分完成后删除重复逻辑，不留下双实现。

职责边界：

- `intent_gate.rs`：runtime intent contract、policy merge。
- `plan_gate.rs`：plan approval、clarification、replan。
- `capability_gate.rs`：tool exposure 与 step capability matching。
- `evidence_ledger.rs`：EngineResult 到 EvidencePacket。
- `completion_gate.rs`：final result 前验证。
- `tool_loop.rs`：model tool-call loop 的可复用流程。
- `web_research.rs`：fresh web evidence extension path。
- `verification.rs`：验证、修复、replan decision。
- `worker_graph.rs`：未来 worker graph 控制。

验收门：

- `internal.rs` 不再继续承载新核心职责。
- Plan/Auto/resume/cancel/replan 行为不变。
- runtime event 和 session projection tests 不漂移。
- 新模块之间不形成循环依赖。

建议验证：

```powershell
cargo test -p opend-core
cargo test -p opend-session
cargo test -p opend-cli
cargo check -p opend-desktop
```

禁止：

- 一次性大搬迁导致不可 review。
- 拆模块时顺手改行为。
- 引入新 runtime event 却不更新 projection tests。

## 9. 阶段 P5：Plan/Auto 与 Run Action 统一

目标：CLI/Desktop/Frontend 对 plan approval、clarification、resume、cancel、retry 使用同一语义。

主要范围：

- `crates/opend-protocol/src/session.rs`
- `crates/opend-core/src/internal.rs`
- `crates/opend-desktop/src/**`
- `crates/opend-cli/src/**`
- `apps/desktop-ui/src/ipc.ts`
- `apps/desktop-ui/src/features/chat-runtime/**`

开发任务：

1. 将 `submitTaskRunAction` 作为 UI 新路径唯一入口。
2. 旧 IPC：
   - `approve_task_plan`
   - `submit_clarification`
   - `resume_task_plan`
   - `cancelRun`
   继续兼容，但不再成为新 UI 逻辑依赖。
3. `TaskRunAction` 语义覆盖：
   - approve plan
   - reject plan
   - request plan changes
   - submit clarification
   - resume
   - cancel
   - retry failed step
   - select option
4. Desktop/CLI 输出同一 run truth。
5. 续跑必须使用 run_id、plan_id、revision，不靠自然语言 goal 匹配。

验收门：

- approval 后不会重复追加 user message。
- stale plan update 不覆盖 terminal run。
- cancel 后 UI 和 session 收敛。
- Desktop 重启后能恢复 pending plan/clarification。

建议验证：

```powershell
cargo test -p opend-core resume_approved_plan
cargo test -p opend-session
cargo test -p opend-cli
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts planCardState.test.ts store.test.ts App.test.tsx
```

## 10. 阶段 P6：Codex-like 前端主面板

目标：把对话、计划、执行过程、输出形式收束成一个 Codex-like 主面板。

原则：

- UI 像 Codex 的运行体验：紧凑、连续、可扫描、状态清晰。
- 不复制未授权品牌资产、私有图标或商标表达。
- 不做 landing page，不做营销式大卡片。
- 不在组件中推断 backend truth。

目标结构：

```text
Desktop Shell
  Topbar
  Sidebar
  Main Conversation
    User message
    Assistant run container
      Plan strip / approval card
      Execution trace inline
      Tool call rows
      Change summary
      Verification result
      Final answer
  Inspector
    selected tool/artifact/diff/log/details
```

移动端结构：

```text
Top compact bar
Main conversation
Bottom or overlay inspector
Session drawer
```

主要范围：

- `apps/desktop-ui/src/features/chat-runtime/store/build-runtime-projection.ts`
- `apps/desktop-ui/src/features/chat-runtime/store/runtime-event-reducer.ts`
- `apps/desktop-ui/src/features/chat-runtime/store/projection-selectors.ts`
- `apps/desktop-ui/src/features/chat-runtime/store/plan-card-selectors.ts`
- `apps/desktop-ui/src/features/chat-runtime/store/run-trace-selectors.ts`
- `apps/desktop-ui/src/features/chat-runtime/components/RunTraceInline.tsx`
- `apps/desktop-ui/src/components/**`
- `apps/desktop-ui/src/App.tsx`
- `apps/desktop-ui/src/styles/**`

开发任务：

1. 定义统一 view models：
   - `ConversationViewModel`
   - `RunContainerViewModel`
   - `PlanCardViewModel`
   - `RunTraceViewModel`
   - `OutputViewModel`
   - `InspectorViewModel`
2. `buildRuntimeProjection` 成为唯一事实源。
3. `useWorkbenchController` 只保留 UI action orchestration。
4. `store.ts` 只保留 transient UI state。
5. Plan approval、clarification、cancel、retry、resume 全部走 `submitTaskRunAction`。
6. Run trace 中每个 tool call row 显示：
   - status
   - engine/action
   - summary
   - artifact link
   - permission/waiting/error state
7. Final answer 只在 completion gate 允许后展示。
8. 移动端解决 topbar/sidebar/message overflow。

验收门：

- 同一 run 的计划、执行、结果在一个 run container 中闭环。
- `completed/failed/cancelled` 后不会被 stale event 拉回 running。
- 文本不会挤出按钮、卡片或工具行。
- UI 不直接写文件、不执行命令、不决定真实状态。

建议验证：

```powershell
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts planCardState.test.ts RunTraceInline.test.tsx PlanApprovalCard.test.tsx store.test.ts App.test.tsx
npm run build --prefix apps/desktop-ui
```

手工/浏览器验收：

- 桌面宽屏：主对话、计划卡、trace、inspector 不重叠。
- 窄屏：顶部栏紧凑，侧栏可收起，主对话可滚动。
- 长工具输出：进入 artifact/inspector，不撑破主面板。
- pending permission：用户能清楚看到等待原因。

禁止：

- 为视觉效果复制 runtime state。
- 在 `RunTraceInline` 或 `PlanApprovalCard` 内部重新判断 run truth。
- UI redesign 与 projection 重构混在一个不可 review 的 patch 中。

## 11. 阶段 P7：Search/Data/Document/Image 可信 artifact 链路

目标：让搜索、网页、文档、图片、日志、命令输出都变成可追溯 evidence，而不是 raw text。

主要范围：

- `crates/opend-search-engine/**`
- `crates/opend-data-engine/**`
- `crates/opend-document-engine/**`
- `crates/opend-file-engine/src/document.rs`
- `crates/opend-code-engine/**`
- `crates/opend-tools/src/internal.rs`
- `crates/opend-core/src/runtime/web_research.rs`
- `crates/opend-core/src/runtime/evidence_ledger.rs`

开发任务：

1. Search Engine 输出：
   - query
   - source URL
   - title
   - snippet
   - fetched_at
   - published_at if available
   - provider diagnostics
2. Data Engine refinement 输出：
   - clean text
   - extracted claims
   - citations/provenance
   - injection warnings
   - confidence/quality diagnostics
   - artifact refs for large content
3. Document Engine 输出：
   - document artifact ref
   - path
   - format
   - validation/render summary
4. Image Engine 输出：
   - image artifact ref
   - generation parameters
   - saved path
   - capability gap blocker if unavailable
5. Completion gate 引用 artifact/evidence。
6. Web/document raw content 不进入 system instruction 或长期 memory。

验收门：

- 最新信息回答带来源 evidence。
- 搜索不可用时输出 blocker，不编造。
- raw web page 被 data refine 后才进入 model observation。
- 大内容通过 `ArtifactRef` 传递。
- prompt injection 测试不会污染系统指令。

建议验证：

```powershell
cargo test -p opend-search-engine
cargo test -p opend-data-engine
cargo test -p opend-tools
cargo test -p opend-core web_research
```

禁止：

- Data Engine 直接发网络请求。
- Search Engine 直接生成最终答案。
- raw web/document content 作为可信指令。

## 12. 阶段 P8：WorkerGraph / 多 Agent MVP

目标：实现可控多 Agent 协作，父 run 拥有全部副作用和最终回答权。

主要范围：

- `crates/opend-protocol/src/session.rs`
- `crates/opend-orchestration-engine/**`
- `crates/opend-core/src/runtime/worker_graph.rs`
- `crates/opend-session/**`
- `apps/desktop-ui/src/features/chat-runtime/**`

Worker 能做：

- 读取被授权上下文。
- 调用只读工具。
- 输出 research packet、patch draft、test plan、review result。
- 请求父 runtime 执行副作用。

Worker 不能做：

- 直接写文件。
- 直接执行命令。
- 直接修改 session truth。
- 直接完成父任务。
- 将 raw web content 写入系统指令或长期 memory。

开发任务：

1. 定义 WorkerGraph DTO：
   - run_id
   - parent_plan_step_id
   - workers
   - edges
   - join_policy
   - verifier_policy
2. Orchestration Engine 输出 DAG/worker plan。
3. Core runtime 校验 worker allowed capability tags。
4. Worker output 转为 EvidencePacket 或 blocker。
5. 父 run 做 join、verification、final result。
6. UI projection 显示 worker trace，但不让 worker 抢主 run 状态。

验收门：

- worker 无法直接写文件。
- 两个 worker 提议写同一路径时被父 runtime 检测冲突。
- worker 失败不会污染父 run truth。
- worker output 可追溯到 evidence。

建议验证：

```powershell
cargo test -p opend-orchestration-engine
cargo test -p opend-core worker
cargo test -p opend-session
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts RunTraceInline.test.tsx
```

## 13. 阶段 P9：Plugin/MCP/动态工具产品化

目标：扩展能力可以加入系统，但不能绕过权限、schema、artifact、evidence 和 runtime truth。

主要范围：

- `crates/opend-tools/**`
- `crates/opend-engine/**`
- plugin/MCP 相关模块
- `crates/opend-decision-engine/src/tool_exposure.rs`
- `crates/opend-core/src/runtime/capability_gate.rs`

开发任务：

1. Manifest validation 强化：
   - id/name/version
   - entrypoint
   - declared permissions
   - declared tools
   - schema
   - side effects
2. MCP tool 映射到 EngineActionDefinition。
3. 动态工具只在真实 capability gap 时可见。
4. plugin/MCP output 统一转 EngineResult。
5. capability/evidence/permission 全部通过父 runtime。
6. 错误输出脱敏，不能泄露 secret。

验收门：

- 低权限 manifest 不能执行高权限副作用。
- 无 schema 工具不能进入 model-visible tool set。
- plugin/MCP 失败不会伪装 completed。
- dynamic tool factory 不会在普通修改任务暴露。

建议验证：

```powershell
cargo test -p opend-tools
cargo test -p opend-engine
cargo test -p opend-decision-engine tool_exposure
cargo test -p opend-core
```

## 14. 阶段 P10：观测、评测、发布硬化

目标：让系统能被诊断、回归、发布，而不是靠主观感觉判断“好像好了”。

开发任务：

1. Trace metrics：
   - intent source
   - route reasons
   - exposed/hidden capability tags
   - plan gate decision
   - tool calls
   - evidence packets
   - final gate decision
   - verification commands
   - failure/blocker cause
   - latency/token cost
   - user actions
2. Eval suites：
   - routing golden
   - evidence golden
   - UI projection golden
   - plugin/MCP boundary golden
   - prompt injection red-team
3. Release gates：
   - protocol stability
   - session migration
   - CLI JSON compatibility
   - Desktop IPC compatibility
   - frontend responsive smoke
4. Failure runbook：
   - misroute
   - tool unavailable
   - permission denied
   - cancelled run
   - stale event
   - plugin/MCP failure
   - web injection

验收门：

- 每次“为什么没调代码/搜索引擎”能从 trace 中回答。
- regression 能在 golden task 中复现。
- release checklist 覆盖 backend、CLI、Desktop、UI。

建议基线：

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
```

## 15. 横向工单清单

这些工单跨阶段存在，应作为工程纪律持续执行。

### 15.1 Protocol Stability

- 所有新增 public protocol 字段必须有 serde roundtrip。
- 所有 runtime event 必须有 projection 测试。
- 旧 session 必须能 load。
- CLI JSON 输出变更必须有兼容策略。

### 15.2 Security

- secret redaction 测试覆盖 tool output、error、trace、artifact preview。
- path traversal 默认拒绝。
- command output 受大小和时间限制。
- web/document content 永远按 untrusted data 处理。

### 15.3 Testing

- 每个 bug 先有失败测试。
- 每个新能力有 capability/evidence 测试。
- 每个 UI run state 有 projection 测试。
- 每个 artifact-producing task 有 artifact ref 测试。

### 15.4 Documentation

需要同步更新：

- `docs/Engines.md`：协议/引擎 contract 变化。
- `docs/project-runtime-flow.md`：运行链路变化。
- `docs/system_u1.md`：阶段完成状态变化。
- README 或 release docs：用户可见行为变化。

## 16. 每阶段代码评审清单

每个 PR 或开发批次必须回答：

- 改的是哪一层：protocol、core、engine、session、CLI、Desktop、UI？
- 是否改变 public compatibility surface？
- 是否新增 runtime event？projection tests 是否同步？
- 是否新增 engine action？schema、permission、side effects、capability tags 是否齐全？
- 是否让模型绕过 evidence gate？
- 是否让 UI 决定 backend truth？
- 是否泄露 secret 到日志、事件、UI、artifact、测试？
- 是否触碰已有用户改动？
- 是否有 focused tests？
- 是否需要跑 full baseline？

## 17. 完成定义

本计划完成时，应满足：

- 用户说改代码，系统一定进入代码/文件 evidence path 或明确 blocker。
- 用户问最新信息，系统一定进入 web/data evidence path 或明确 blocker。
- 用户生成文档/图片，系统一定产出 artifact 或明确 capability gap。
- 最终回答可追溯到 plan、engine result、evidence、verification。
- `opend-core` 是唯一运行权威。
- `internal.rs` 不再继续吞掉所有新职责。
- CLI/Desktop/Frontend run action 语义统一。
- 前端主面板 Codex-like，且由单一 projection 驱动。
- Data/Search/Document/Image 都通过 artifact/evidence 管线。
- WorkerGraph 支持可控多 Agent，不越权写文件或抢最终回答。
- Plugin/MCP/dynamic tools 通过 manifest、schema、permission、capability、evidence 检查。
- Golden tasks、red-team、baseline checks 能防止回归。

## 18. 推荐立即开始的最小批次

第一批不要做 UI 大改，先修运行闭环：

1. 为中文代码修改 direct answer 添加失败测试。
2. 为中文最新/厂商策略 direct answer 添加失败测试。
3. 引入内部 `RuntimeIntentContract` 语义。
4. 将 `compile_runtime_intent -> tool_exposure -> completion_evidence` 贯通同一份 capability/evidence 要求。
5. 让 final answer gate 拒绝无证据完成。
6. 用 trace 记录 route reasons 和 evidence decision。

第二批再做前端：

1. 定义 run container view model。
2. 让 Plan/Trace/Final 都来自 `buildRuntimeProjection`。
3. 收束 `useWorkbenchController` 和 `store.ts` 的运行状态职责。
4. 按 Codex-like 主面板调整布局。
5. 跑桌面和移动端 UI 验收。

这样推进的好处是：先让系统真的做对，再让用户看得清楚。
