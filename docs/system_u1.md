# system_u1: doWill 系统 U1 改造开发计划

状态：执行计划  
日期：2026-05-19  
配套方案：`docs/system_u1_sc.md`

## 0. 开发总原则

U1 改造不是重写项目，也不是把现有问题用更多条件判断盖住。执行时必须遵守：

- 每个阶段只改一个所有权区域或一条清晰链路。
- 先补协议、状态机、测试，再接产品能力。
- 保留 CLI/Desktop 兼容接口，但新逻辑走统一入口。
- 不做无关重构、不改格式、不清理用户未要求的文件。
- 不绕过权限、hash、diff、checkpoint、redaction。
- 不在前端新增执行权。
- 不为了演示效果加入硬编码 tool name、路径、模型、UI 状态。
- 每个阶段都要有可回退的边界和验收标准。

本计划默认文档位于 `docs/`，代码仍按当前 crate 边界推进。

## 1. 当前基线

已确认的基线资产：

- `docs/Engines.md` 定义了 Engine Protocol v2 和 `EngineCall -> EngineResult`。
- `crates/opend-protocol` 有 runtime event v3、`TaskRun`、`TaskPlan`、`EngineResult`。
- `crates/opend-engine` 有 engine registry 和 owner routing。
- `crates/opend-core` 有 `RunController`、plan gate、approval、clarification、verification、replan。
- `crates/opend-decision-engine` 和 `crates/opend-orchestration-engine` 都保持纯逻辑方向。
- `crates/opend-tools` 已集中注册 File/Code/Data/Search/Command/Document/Tool/PluginMcp engines。
- `apps/desktop-ui` 已有 `submitTaskRunAction`、runtime projection 方向和相关测试。

当前必须修正的主线：

1. 协议能力声明不够强。
2. Core 控制权集中但代码职责过载。
3. 前端运行态投影重复。
4. Capability map 无法承载未来多引擎/多 Agent。
5. Session snapshot 还不能优雅支持多 run/plan history。
6. 动态工具/插件/MCP 安全和生命周期还未产品化。

## 2. 阶段 0：基线冻结与证据采集

目标：在正式改造前建立可复现基线，防止“修一处炸一片”。

范围：

- 文档和测试基线。
- 不做架构代码改动。

任务：

1. 记录当前 workspace 状态：
   - `git status --short`
   - 标记已有未跟踪/未提交文件，不触碰不相关用户改动。
2. 运行窄基线：
   - `cargo fmt --all --check`
   - `cargo test -p opend-protocol`
   - `cargo test -p opend-engine`
   - `cargo test -p opend-core planning_control run_control`
   - `npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts runView.test.ts store.test.ts useWorkbenchController.test.ts`
3. 导出现有 event shape 样本：
   - 一个 auto read-only run。
   - 一个 plan approval run。
   - 一个 clarification run。
   - 一个 tool failure run。
4. 建立 U1 tracking 文档：
   - 在 issue/plan 中记录每阶段入口、验收、失败项。

产出：

- 基线测试结果。
- 当前事件样本。
- 已知失败清单。

验收：

- 能区分 baseline failure 和 U1 change failure。
- 后续每阶段可以引用同一组基线检查。

禁止：

- 在阶段 0 修代码。
- 顺手格式化全仓。

## 3. 阶段 1：Protocol Contract 固化

目标：让引擎、运行状态、前端投影都有统一稳定合同。

主要文件：

- `crates/opend-protocol/src/tool.rs`
- `crates/opend-protocol/src/event.rs`
- `crates/opend-protocol/src/session.rs`
- `crates/opend-protocol/tests/*`
- `docs/Engines.md`

任务：

1. 升级 `EngineActionDefinition`：
   - 持久字段增加 `output_schema`。
   - 持久字段增加 `visibility`。
   - 持久字段增加 `side_effects`。
   - 增加 `capability_tags: Vec<String>`。
   - 增加 owner/engine metadata，至少能从 action 查到 engine owner。
2. 保持兼容：
   - 旧字段反序列化不能坏。
   - 默认值必须显式、测试覆盖。
3. 固化 `TaskRun/TaskPlan` 不变量：
   - `TaskRun.active_plan_id` 与 `TaskPlan.run_id` 对齐。
   - terminal status 不再被后续 stale update 覆盖。
   - approval/clarification/replan revision 规则写测试。
4. 增加 golden/stability tests：
   - `EngineActionDefinition` JSON。
   - `EngineResult` JSON。
   - `TaskPlan` JSON。
   - representative runtime events。
5. 更新 `docs/Engines.md`，确保文档和代码字段一致。

验收检查：

```powershell
cargo fmt --all --check
cargo test -p opend-protocol
cargo test -p opend-engine
```

风险：

- UI/desktop DTO 可能依赖字段默认 shape。需要先加默认值，再逐步消费新字段。

禁止：

- 不得在 UI 里先发明 capability tags。
- 不得只改文档不改协议测试。

## 4. 阶段 2：Core Runtime 控制面收口

目标：把 `opend-core` 中的运行权威拆成清晰内部模块，但保持 public API 稳定。

主要文件：

- `crates/opend-core/src/internal.rs`
- `crates/opend-core/src/run_control.rs`
- `crates/opend-core/src/planning_control.rs`
- 新增 `crates/opend-core/src/runtime/*`
- `crates/opend-core/src/lib.rs`
- `crates/opend-core/tests/*`

任务：

1. 先加 characterization tests：
   - auto read-only 直接执行。
   - mutation task 进入 plan approval。
   - clarification task blocked 后可 resume。
   - approve 后只用原 run id resume。
   - tool evidence 推进 plan step。
   - verification failure 触发 replan budget。
   - cancel/interrupt terminal 状态稳定。
2. 抽出模块，不改变行为：
   - `runtime/intake.rs`
   - `runtime/run_gate.rs`
   - `runtime/planning.rs`
   - `runtime/model_loop.rs`
   - `runtime/tool_dispatch.rs`
   - `runtime/finalization.rs`
3. 明确 `RunController` 职责：
   - 只处理状态机和 plan step。
   - 不直接调用模型。
   - 不做 UI DTO。
   - 不直接读写文件。
4. 将 plan action resume 路径统一：
   - `run_agent` 和 `resume_approved_plan` 最终进入同一个 runtime execution pipeline。
   - `append_user_message`、`include_current_plan_context` 保持明确。
5. 消除长期硬编码：
   - 现有 tool group 字符串推断短期保留。
   - 新增 capability tags 后，优先用 action metadata。
   - 给旧推断加 TODO/compat 注释和测试，避免误删。

验收检查：

```powershell
cargo fmt --all --check
cargo test -p opend-core
cargo test -p opend-cli plan
cargo check -p opend-desktop
```

风险：

- `internal.rs` 很大，容易引入行为回归。必须先测后抽。
- 不要一口气把所有函数迁移完；按 run gate、tool dispatch、finalization 分批。

禁止：

- 不得同时改协议和大规模 core 拆分。
- 不得在 Desktop 层补运行状态来掩盖 core 回归。

## 5. 阶段 3：Engine Registry 与 Capability Map v2

目标：让新增文件/搜索/数据/文档/图片/插件能力时，不需要到处 hardcode。

主要文件：

- `crates/opend-engine/src/lib.rs`
- `crates/opend-tools/src/internal.rs`
- `crates/opend-decision-engine/src/capability_map.rs`
- `crates/opend-decision-engine/src/tool_exposure.rs`
- `crates/opend-config/src/*`
- 各 engine crate 的 action definitions

任务：

1. 定义 `CapabilityTag` 命名规则：
   - `project.read`
   - `project.write`
   - `command.execute`
   - `web.search`
   - `web.fetch`
   - `data.refine`
   - `document.read`
   - `document.generate`
   - `image.generate`
   - `plugin.call`
   - `session.memory`
2. 每个 action 填 capability tags：
   - read/list/search file -> `project.read`
   - preview mutation -> `project.write.preview`
   - apply/write/append -> `project.write`
   - run command -> `command.execute`
   - web/search -> `web.search`/`web.fetch`
   - data.refine -> `data.refine`
   - read_document -> `document.read`
3. `CapabilityMap` 改为由 engine/action metadata 构建。
4. `ToolExposurePolicy` 从 goal + risk + capability tags 选择工具。
5. `RunController` step allow/forbid 优先使用 capability tags。
6. Desktop runtime surface 展示 capability tags、permission、side effects。
7. 更新 tests：
   - engine registry action metadata。
   - capability map includes dynamic generated tools。
   - hidden factory tools 不被普通任务暴露。
   - plan step allowed capability 生效。

验收检查：

```powershell
cargo test -p opend-engine
cargo test -p opend-tools
cargo test -p opend-decision-engine
cargo test -p opend-core tool_exposure
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts
```

风险：

- 工具暴露策略改变会影响模型行为。必须保留兼容 fallback，并用事件样本比对。

禁止：

- 不得用 UI 选择工具名来代替后端 capability。
- 不得让 dynamic generated tools 默认获得高权限。

## 6. 阶段 4：Plan/Auto 与运行动作统一

状态：已完成代码迁移；Desktop 测试二进制在当前 Windows 环境仍受 `0xc0000139 STATUS_ENTRYPOINT_NOT_FOUND` 阻塞，已通过编译检查和前端/Rust 聚焦验证。

目标：CLI/Desktop/Frontend 对 plan approval、clarification、resume、cancel 使用同一语义。

主要文件：

- `crates/opend-app/src/plan_actions.rs`
- `crates/opend-desktop/src/app.rs`
- `crates/opend-cli/src/app.rs`
- `apps/desktop-ui/src/ipc.ts`
- `apps/desktop-ui/src/useWorkbenchController.ts`
- `apps/desktop-ui/src/__tests__/App.test.tsx`

任务：

1. 后端定义统一 `SubmitTaskRunAction`：
   - `approve_plan`
   - `reject_plan`
   - `request_changes`
   - `submit_clarification`
   - `resume_plan`
   - `cancel_run`
2. Desktop 保留旧命令，但内部转调统一 action。
3. CLI `opend plan approve/reject/clarify/resume/cancel` 也转调统一 action helper。
4. Frontend 新路径只调用 `submitTaskRunAction`。
5. `approveTaskPlan`、`submitClarification`、`resumeTaskPlan` 标注兼容用途，并减少新测试依赖。
6. 所有 action 必须校验：
   - session id。
   - run id。
   - plan id。
   - revision。
   - clarification id。
   - active run conflict。
7. 错误必须返回结构化 envelope 或可解释错误。

验收检查：

```powershell
cargo test -p opend-app plan_actions
cargo test -p opend-cli plan
cargo test -p opend-desktop submit_task_run_action
npm run test --prefix apps/desktop-ui -- App.test.tsx ipc.test.ts useWorkbenchController.test.ts
```

风险：

- UI 已经使用 `submitTaskRunAction`，但旧入口仍存在。迁移时要确保旧入口行为不变。

禁止：

- 不得用“refresh snapshot 后继续”掩盖 run id 不稳定。
- 不得允许无 run id 的 plan 执行。

## 7. 阶段 5：Frontend Runtime Projection 单一来源

目标：解决前端“一团乱”的核心问题：运行态解释重复。

主要文件：

- `apps/desktop-ui/src/features/chat-runtime/domain/*`
- `apps/desktop-ui/src/features/chat-runtime/store/*`
- `apps/desktop-ui/src/runView.ts`
- `apps/desktop-ui/src/store.ts`
- `apps/desktop-ui/src/useWorkbenchController.ts`
- `apps/desktop-ui/src/components/chat/OverviewView.tsx`
- `apps/desktop-ui/src/features/runtime-workbench/*`

任务：

1. 在 `features/chat-runtime` 定义唯一 `RunProjection`。
2. 收拢 terminal 判断：
   - `isTerminalRuntimeEvent`
   - `isTerminalRunActivity`
   - `eventEndsRun`
   - `hasTerminalRunEvent`
   这些必须只保留一套实现。
3. 把 `selectPlanCardViews` 从 `useWorkbenchController.ts` 移入 projection store。
4. `store.ts` 只做：
   - workspace/session state。
   - local drafts。
   - selected UI state。
   - merge snapshot/events。
   不再做业务 terminal/status 判断。
5. `runView.ts` 变成 compatibility selector：
   - 调用新 projection。
   - 暂时导出旧函数给组件。
   - 分阶段删除重复实现。
6. `OverviewView` 只接 view model，不自己推 runtime state。
7. 增加 projection tests：
   - task_run_completed。
   - run_activity final_response blocked 后继续执行。
   - clarification blocked/received。
   - approve/resume。
   - cancel/interrupt/error。
   - multi-run card ordering。
   - stale snapshot merge。

验收检查：

```powershell
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts runtimeTraceProjection.test.ts runView.test.ts store.test.ts useWorkbenchController.test.ts App.test.tsx
npm run build --prefix apps/desktop-ui
```

风险：

- 前端历史测试很多，迁移要小步进行。
- 不要一边重构 projection 一边 redesign UI。

禁止：

- 禁止在新组件里再次复制 terminal switch。
- 禁止在 UI 里根据文字内容判断 run 是否完成。

## 8. 阶段 6：Search/Data/Document 可信链路

目标：把“搜索 -> 清洗 -> 证据 -> 模型 -> 产物”变成可审计流水线。

主要文件：

- `crates/opend-search/*`
- `crates/opend-data-engine/*`
- `crates/opend-file-engine/src/document.rs`
- `crates/opend-tools/src/internal.rs`
- `crates/opend-core/src/runtime/tool_dispatch.rs`
- `crates/opend-session/*`

任务：

1. 定义 source trust policy：
   - trusted local file。
   - untrusted web source。
   - user attachment。
   - generated artifact。
2. Search 输出必须包含：
   - provider。
   - query。
   - fetch status。
   - source URL。
   - retrieved_at。
   - snippet/content artifact。
   - ranking/evidence。
3. DataEngine refinement 输出必须包含：
   - warnings。
   - truncation。
   - citations/links。
   - token estimate。
   - source references。
4. Core prompt selection：
   - 小内容可 inline。
   - 大内容走 artifact summary + ref。
   - 不可信内容用 explicit untrusted framing。
5. Document read/generate 分开：
   - `document.read` 保持 ingestion。
   - 新增 `document.generate` 前先定义 artifact/output contract。
6. 增加 e2e tests：
   - web result refined by data engine。
   - document read creates artifact refs。
   - malicious web text 不被当作 system/developer instruction。

验收检查：

```powershell
cargo test -p opend-search
cargo test -p opend-data-engine
cargo test -p opend-tools data_routing
cargo test -p opend-core untrusted
```

风险：

- 搜索 provider 依赖网络和 API key。测试应使用 fake provider/fixture。

禁止：

- 不得把网页正文原样塞给模型且不标记 untrusted。
- 不得让 DataEngine 发网络请求。

## 9. 阶段 7：多 Agent / Worker Graph MVP

目标：在现有 `OrchestrationEngine` 基础上实现可控多 Agent，而不是自由聊天。

主要文件：

- `crates/opend-orchestration-engine/*`
- `crates/opend-core/src/runtime/orchestration_adapter.rs`
- `crates/opend-protocol/src/session.rs`
- `crates/opend-protocol/src/event.rs`
- `crates/opend-session/*`
- `apps/desktop-ui/src/features/chat-runtime/*`

任务：

1. 协议层定义 worker run：
   - parent_run_id。
   - worker_run_id。
   - worker_role。
   - allowed capability tags。
   - artifact handoff。
   - status。
2. OrchestrationEngine 输出 DAG：
   - nodes。
   - dependencies。
   - worker role。
   - allowed capabilities。
   - expected artifacts。
   - validation gates。
3. Core adapter 执行 DAG：
   - read-only worker 可并行。
   - mutation worker 只能生成 proposal。
   - parent runtime 统一 apply。
   - verification worker 受 command permission。
4. Session event：
   - worker started/completed/failed。
   - artifact handoff。
   - graph step status。
5. UI projection：
   - 显示 worker role、状态、产物、失败。
   - 不把 worker 聊天当主最终回答。
6. Tests：
   - parallel read workers 不冲突。
   - two write proposals same path 被 validation 拒绝。
   - worker failure produces parent recoverable state。
   - parent cancel cancels workers。

验收检查：

```powershell
cargo test -p opend-orchestration-engine
cargo test -p opend-core orchestration
cargo test -p opend-session worker
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts runtimeTraceProjection.test.ts
```

风险：

- 多 Agent 会显著增加状态复杂度。必须先做 read-only/patch-proposal MVP。

禁止：

- 不得让 worker 直接写文件。
- 不得让 worker 绕过 parent permission。
- 不得让 worker 隐藏失败。

## 10. 阶段 8：动态工具、插件、MCP 产品化

目标：让扩展能力可用、可审计、可禁用、可回滚。

主要文件：

- `crates/opend-tools/src/internal.rs`
- `crates/opend-engine/*`
- `crates/opend-config/*`
- `crates/opend-core/src/capabilities/*`
- `apps/desktop-ui/src/components/settings/*`

任务：

1. Manifest validation 强化：
   - tool name。
   - entrypoint。
   - permission。
   - schema。
   - owner/source。
   - generated vs installed。
2. Generated tool 生命周期：
   - draft。
   - validated。
   - promoted。
   - disabled。
   - expired。
3. MCP 边界：
   - server trust。
   - tool permission mapping。
   - resource access mapping。
   - timeout/cancel。
   - stderr/log redaction。
4. UI：
   - capability library 显示来源、权限、side effects、状态。
   - promotion 必须显式确认。
5. Tests：
   - invalid manifest rejected。
   - duplicate tool rejected。
   - disabled tool not exposed。
   - dangerous permission prompts。

验收检查：

```powershell
cargo test -p opend-tools plugin
cargo test -p opend-core capabilities
cargo test -p opend-config dynamic
npm run test --prefix apps/desktop-ui -- App.test.tsx
```

禁止：

- 不得默认信任新生成工具。
- 不得让插件 stdout/stderr 泄露 secret。

## 11. 阶段 9：观测、评测、发布硬化

目标：从“能跑”升级为“能定位问题、能评估质量、能交付客户”。

产物：

- `docs/u1-eval-dataset.json`：Phase 9 评测集。
- `docs/u1-release-checklist.md`：U1 发布候选检查清单。
- `scripts/smoke-cli.ps1` / `scripts/smoke-cli.sh`：跨平台 CLI smoke。

主要文件：

- `crates/opend-core/*`
- `crates/opend-session/*`
- `crates/opend-cli/src/app.rs`
- `crates/opend-desktop/src/app.rs`
- `apps/desktop-ui/src/features/chat-runtime/*`
- `scripts/*`
- `docs/*`

任务：

1. Trace：
   - run id。
   - model call purpose。
   - tool/engine call latency。
   - token/cost。
   - permission wait time。
   - artifact count/size。
   - verification result。
2. Error taxonomy：
   - model。
   - tool。
   - permission。
   - session。
   - config。
   - protocol。
   - timeout。
   - cancellation。
3. Eval dataset：
   - read-only question。
   - code modify。
   - test fix。
   - document read。
   - web research。
   - plan approval。
   - clarification。
   - failed command recovery。
4. Smoke：
   - CLI run。
   - CLI plan approve/resume。
   - Desktop event stream。
   - file mutation + checkpoint。
   - command verify。
5. Release checklist：
   - config migration。
   - protocol compatibility。
   - UI build。
   - desktop check。
   - docs updated。

最终基线：

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
```

风险：

- 全量 clippy/test 可能暴露既有失败。必须标注是否 U1 引入。

## 12. 文档与迁移要求

每阶段完成后更新：

- `docs/system_u1.md` 阶段状态。
- `docs/system_u1_sc.md` 如果架构原则改变。
- `docs/Engines.md` 如果协议/引擎 contract 改变。
- `README.md` 仅在用户入口或架构公开说明改变时更新。

迁移规则：

- 旧 CLI/Desktop 命令保留至少一个版本周期。
- 新 UI 不再依赖旧 plan action IPC。
- Event protocol 变更必须有兼容默认值。
- Session projection 变更必须支持旧 session load。

## 13. 代码评审清单

每个 PR/patch 必须回答：

- 改的是协议、core、engine、session、CLI、Desktop、UI 的哪一层？
- 是否改变 public compatibility surface？
- 是否新增权限或副作用？
- 是否经过 `ModelGateway`？
- 是否绕过了 file mutation/hash/checkpoint？
- 是否新增 runtime event？有没有 projection/test？
- 是否新增 engine action？有没有 schema/permission/side effects/capability tags？
- 是否有 artifact 大内容策略？
- 是否影响 secret redaction？
- 是否需要更新 docs？

## 14. U1 完成定义

U1 完成时必须满足：

- `EngineActionDefinition` 与 `docs/Engines.md` 一致。
- Core runtime 控制面模块化，`internal.rs` 不再是所有逻辑唯一堆积点。
- CLI/Desktop/Frontend 的 run action 语义统一。
- Frontend runtime projection 单一来源。
- Capability map 从 engine/action metadata 构建。
- Search/Data/Document 可信链路可审计。
- 多 Agent 至少有 read-only/patch-proposal/verification worker MVP 设计或实现路径。
- 动态工具/插件/MCP 有明确安全生命周期。
- 基线测试和 smoke 有记录。

如果时间不足，优先级为：

1. Protocol contract。
2. Core control plane。
3. Frontend projection。
4. Capability map。
5. 多 Agent。

原因：前三项不完成，继续加功能只会制造更多技术债。
