# U4 对话面板执行过程改造方案：高光条下的 Claude Code 式可折叠执行流

## 0. 结论

这次不能只改前端样式。你要的效果本质是：高光条下面展示一条可信、可回放、可操作、可折叠的“执行过程时间线”，而不是把模型文本、工具事件、权限事件、前端 fallback 混在一起再靠 UI 猜。

当前系统已经有可用底座：`RuntimeEvent` 协议、`RunActivity`、`ToolCallStart/Delta/Completed/Result`、`PermissionRequest/Resolved`、`FileChange`、`Checkpoint`、`Done/Error/Cancelled/Interrupted`，并且 `opend-core` 已经有模型流和工具调用链测试。问题在于：

1. 前端有多条投影路径并存：`store.ts`、`runView.ts`、`features/chat-runtime/*` 都在解释同一批事件。
2. `OverviewView.tsx` 同时承担顶部摘要、消息流、运行过程、技术 timeline、计划面板、composer，导致过程内容会出现在不该出现的位置。
3. `RunActivity` 已经是正确方向，但事件语义还不够强，前端仍需要大量 fallback 和字段猜测。
4. 后端事件有真实工具链，但 `desktop app.rs` 预检状态、panic/error fallback、core runtime 事件没有完全收口到一个“用户可见执行步骤契约”。
5. 现在的 `ChatTimeline` 仍按原始事件临时合并，甚至有 `Expanded view soon` 这种占位，不能承载正式产品体验。

建议方向：保留现有形式，也就是高光总条不变、仍可点击展开/收起；但把展开内容改成一个由后端结构化事件驱动的 Run Trace Projection。最终用户看到的是类似 Claude Code 的过程：Thinking、Read、Search、Edit、Bash/Command、Permission、Write、Verify、Final，每步有状态、目标、可展开详情和必要操作。

## 1. 参考边界与外部调研结论

本方案只参考公开文档和可观察行为，不复制 Claude Code 或 Codex 的实现。

调研来源：

- Claude Code hooks 官方文档：PreToolUse、PostToolUse、Notification、Stop 等 hook 表明工具执行前后是明确生命周期点，适合作为审计/阻断/展示边界。
- Claude Code permission modes 官方文档：plan/ask/auto 等权限模式把“读、写、执行、审批”区别为一等流程，不应由前端临时猜。
- Claude Agent SDK streaming output / TypeScript SDK 文档：消息流里存在 assistant、user/tool_result、result 等结构，工具使用和最终结果是结构化消息，不是普通文本。
- Claude Code tools reference：Read、Write、Edit、Bash、Grep、Glob、Task 等工具以动词+目标呈现，适合映射为用户可读执行步骤。
- OpenAI Codex CLI / approvals and security 文档：Codex 把 sandbox、approval、AGENTS.md 指令和命令执行作为 agent harness 的核心边界。
- OpenAI Codex GitHub 文档和实现形态：Codex 的 harness 强调事件、命令执行、审批、安全边界和可追踪输出，不能用 UI 文案替代 runtime 事实。

提炼出的产品规则：

1. “思考中”应该是状态，不是随便插入的 assistant 正文。
2. “读文件/写文件/跑命令/搜索/联网/审批/验证”必须来自工具或运行时事件。
3. 每个工具调用必须有同一个 id 串起 start、permission、result、file_change、checkpoint。
4. 权限是独立轨道，可以在对应步骤上操作，不应该污染主操作列表。
5. 最终回答只在消息流末尾落地，高光条只展示摘要，不展示完整最终正文。
6. 折叠状态不改变事件顺序，不触发消息跳动。

## 2. 当前系统事实

### 后端链路

主链路：

```text
apps/desktop-ui
  -> ipc.ts / useWorkbenchController.ts
  -> crates/opend-desktop/src/app.rs send_message
  -> send_message_preflight
  -> AgentRuntime::run_agent
  -> opend-model ModelProvider::stream_chat
  -> tool execution / permission / session persistence
  -> opend://runtime-event
  -> frontend store/projection/UI
```

关键文件：

- `crates/opend-protocol/src/event.rs`
- `crates/opend-core/src/internal.rs`
- `crates/opend-desktop/src/app.rs`
- `crates/opend-desktop/src/runtime/event_pipeline.rs`
- `apps/desktop-ui/src/store.ts`
- `apps/desktop-ui/src/runView.ts`
- `apps/desktop-ui/src/features/chat-runtime/*`
- `apps/desktop-ui/src/components/chat/OverviewView.tsx`

已经具备的能力：

- `RuntimeEventType` 已覆盖 run、status、text、assistant completion、run activity、tool lifecycle、permission、tool result、file change、checkpoint、context compact、usage、terminal/error。
- `RunActivityPayload` 已包含 `activity_id`、`kind`、`status`、`title`、`detail`、`target`、`visibility`、`tool_call_id`、`permission_request_id`、`duration_ms`、`diagnostics`。
- `opend-core` 已有测试覆盖工具调用轮次、权限事件、文件变更事件、取消、streaming tool call。
- `tool_activity_payload()`、`permission_activity_payload()` 已经把工具/权限转换成用户可见活动。

主要缺口：

- `RunActivityPayload` 的用户可见契约还不够严格，`title/detail/target` 有时泛化。
- 权限 resolved 即使自动允许也会进入事件流，前端需要判断是否展示。
- 工具执行缺少显式 `executing` 阶段，当前主要是 `ToolCallStart + RunActivity(running)`，但 UI 还在混合 fallback。
- `ToolCallCompleted` 表示“模型工具输入流结束”，不是工具执行完成，前端命名容易误导。
- error/panic fallback 不是完全通过同一 `RuntimeEventPipeline` 路径。
- `DesktopRunOrchestrator` 目前更像预检包装，真正 runtime 仍在 `app.rs` 中编排。

### 前端链路

当前有三层投影：

1. `store.ts` 保存 timeline、pendingPermission、liveRuns、runActive，并在 reducer 里更新。
2. `runView.ts` 从事件派生 `AgentRunView`、`UserActivityView`、`LiveRunView`、`RunPresentationModel`。
3. `features/chat-runtime/*` 又提供 `buildRuntimeProjection`、`selectRuntimeProjectionView`、`ChatTimeline`。

`OverviewView.tsx` 的问题：

- 顶部 `run-details` 仍显示大量面板，不是单纯高光条下的执行过程。
- `RunLiveInline` 是你截图里目标形态的雏形，但仍依赖 `liveRunView.presentation` 和 fallback activities。
- `ChatTimeline` 被塞在顶部技术面板里，而不是高光条下的主执行过程。
- 消息流里同时存在 assistant message、streamingText、RunLiveInline、RunLiveCard，顺序容易不稳定。
- 展开区域展示模型/技术事件太多，缺少 Claude Code 那种一行一步的严谨过程。

## 3. 目标体验定义

保持形式不变：

- 高光总条仍在 assistant 消息下方或当前运行块位置。
- 高光总条可点击展开/收起。
- 展开内容仍在高光条下面。
- 任务完成后，高光条和执行过程可保留，用户可回看。

改变语义：

- 高光条只显示“当前/最终摘要”：例如 `正在读取 event.rs`、`正在运行 cargo test`、`已完成 6 步`、`等待权限：写入 src/main.rs`。
- 展开区只显示结构化执行过程，不显示最终完整回答，不显示调度噪声。
- 最终回答固定落在消息流末尾，不被顶部摘要替代。
- Thinking 是空档状态：当没有工具在执行、没有命令、没有文件写入，但 run 仍 active 时显示 Thinking；它不能随机插入到阅读/写入步骤中间。

展开区目标形态：

```text
Thinking

Read  crates/opend-protocol/src/event.rs, apps/desktop-ui/src/runView.ts
  lines 1-220, 476-850

Search  "RunActivityPayload"
  12 matches across 4 files

Edit  apps/desktop-ui/src/features/chat-runtime/store/timeline-selectors.ts
  projected tool activities into stable step rows

Command  npm run test --prefix apps/desktop-ui -- runView
  exit 0, 18.2s

Permission  write apps/desktop-ui/src/...
  approved for this session

Final  completed
  changed 3 files, tests passed
```

每一行都必须满足：

- 有明确动作：Thinking / Read / Search / Web / Edit / Write / Command / Verify / Permission / Checkpoint / Final / Error。
- 有明确对象：文件路径、命令、查询、URL、权限动作、checkpoint id、错误码。
- 有状态：running / done / failed / blocked / cancelled。
- 有详情可展开：原始参数摘要、cwd、exit code、耗时、输出摘要、diff 摘要、permission record、error envelope。
- 有证据 id：关联 `event_id`、`activity_id`、`tool_call_id` 或 `permission_request_id`。

## 4. 核心设计：Run Trace Contract

新增前后端共同概念，但不必第一步修改公共 IPC 名称：

```ts
type RunTraceStepKind =
  | "thinking"
  | "read"
  | "search"
  | "web"
  | "edit"
  | "write"
  | "command"
  | "verify"
  | "permission"
  | "checkpoint"
  | "final"
  | "error";

type RunTraceStepStatus =
  | "queued"
  | "running"
  | "done"
  | "failed"
  | "blocked"
  | "cancelled";

interface RunTraceStep {
  id: string;
  runId: string;
  kind: RunTraceStepKind;
  status: RunTraceStepStatus;
  title: string;
  target: string;
  detail: string;
  timestamp?: string;
  durationMs?: number;
  eventIds: string[];
  toolCallId?: string;
  permissionRequestId?: string;
  canAct: boolean;
  actions: RunTraceAction[];
  debugPayload?: unknown;
}
```

这不是让 UI 自己编故事，而是把现有 `RuntimeEvent + RunActivity` 投影为稳定步骤。后端逐步增强 `RunActivity`，前端只做投影和本地化。

### 后端必须保证的字段

对用户可见的 `RunActivityVisibility::User`：

- `activity_id` 必须稳定，同一工具调用反复更新同一个 id。
- `kind` 必须准确，不能把所有事都归为 `checkpoint` 或 `thinking`。
- `target` 对 read/search/edit/command/web/permission 必须尽量非空。
- `tool_call_id` 对工具类活动必须存在。
- `permission_request_id` 对审批活动必须存在。
- `evidence_event_ids` 必须包含触发它的底层事件。
- 终态活动必须是 `FinalResponse` 或 `Error`，不要把 `Error` 同时当普通步骤和终态重复显示。

### 前端必须停止的行为

- 停止用 assistant 文本猜“正在读文件/正在写文件”。
- 停止把 `text_delta` 当过程步骤。
- 停止把 `ToolCallCompleted` 翻译成工具执行完成。
- 停止把 permission 自动 resolved 当用户可见主步骤。
- 停止在顶部摘要里渲染完整 final assistant 正文。

## 5. 分阶段方案

### Phase 0：基线与事件词典冻结

目的：先把真实事件链摸清，不再凭感觉改 UI。

工作：

1. 建立事件词典文档，列出每个事件的后端发出点、字段含义、前端消费点。
2. 增加 5 条 golden trace：
   - 纯文本完成。
   - read_file 后完成。
   - write_file + file_change + checkpoint 后完成。
   - run_command 失败。
   - permission request 后 allow/deny。
3. 记录当前 UI 对这 5 条 trace 的渲染结果，作为改造验收基线。

建议文件：

- `docs/architecture/runtime-event-dictionary.zh-CN.md`
- `apps/desktop-ui/src/__tests__/runtimeTraceProjection.test.ts`
- `crates/opend-protocol/tests/golden/*.json`

验收：

- 每条 trace 都能重放到同一个前端 projection。
- 明确哪些字段来自后端事实，哪些是前端本地化文案。

### Phase 1：后端 RunActivity 语义收紧

目的：让后端发出的用户可见活动足够精确。

重点改动：

1. 收紧 `tool_activity_target()`：
   - read_file/read_document：路径 + 行范围。
   - search_files/grep：query + scope。
   - write/edit/apply_patch：路径 + diff 摘要。
   - run_command：完整 command，detail 里放 cwd/exit/duration。
   - web_search/web_read：query/url。
2. 明确 `ToolCallCompleted` 只表示模型工具参数完成。用户主时间线不直接显示它，只放 debug。
3. 自动允许的 `PermissionResolved` 默认不生成用户可见 permission step；只进入 debug/audit。
4. 对需要人工审批的 permission，`permission_activity_payload()` 必须把 action summary 放到 `target`。
5. 统一 preflight status：
   - `queued`
   - `staging_attachments`
   - `building_model_provider`
   - `loading_tools`
   - `spawning_runtime`
   这些只作为 summary/debug，不进入主执行步骤，除非失败。
6. 把 error/panic fallback 也补充 `RunActivity(kind=error)`，保证前端不用单独猜。

关键文件：

- `crates/opend-core/src/internal.rs`
- `crates/opend-protocol/src/event.rs`
- `crates/opend-desktop/src/app.rs`
- `crates/opend-desktop/src/runtime/event_pipeline.rs`

验收：

- 任一工具调用都有 `tool_call_id` 串起 start/result/activity。
- 用户可见 activity 的 `target` 不为空，除 `thinking/final/error` 外。
- denied permission 生成明确 failed/blocked final，而不是 UI 卡在 running。

### Phase 2：前端单一 Run Trace Projection

目的：让高光条和展开内容只消费一套投影。

建议新增模块：

- `apps/desktop-ui/src/features/chat-runtime/domain/run-trace.ts`
- `apps/desktop-ui/src/features/chat-runtime/store/run-trace-selectors.ts`
- `apps/desktop-ui/src/features/chat-runtime/components/RunTraceInline.tsx`
- `apps/desktop-ui/src/features/chat-runtime/components/RunTraceDetails.tsx`

投影规则：

1. 以 `run_activity` 为主源。
2. 工具底层事件只补充 debug/evidence，不直接变成主步骤。
3. 如果 run active 且没有 running user activity，生成一个虚拟 `thinking` step。
4. 同一 `activity_id` 更新同一 step，不重复插入。
5. 首次出现顺序固定，后续状态更新不重排。
6. `permission` 独立分组显示；`authorizationLevel === full` 时隐藏人工审批轨。
7. `final` 只在 terminal 事件或 `RunActivity(kind=final_response|error terminal)` 出现后生成。

`RunPresentationModel` 可以继续保留，但应降级为兼容层；新的权威输出应该是：

```ts
interface RunTraceView {
  summary: RunTraceSummary;
  steps: RunTraceStep[];
  permissions: RunTraceStep[];
  finalStep?: RunTraceStep;
  debugEvents: RuntimeEvent[];
  active: boolean;
  retained: boolean;
}
```

关键文件：

- `apps/desktop-ui/src/features/chat-runtime/store/projection-selectors.ts`
- `apps/desktop-ui/src/features/chat-runtime/store/timeline-selectors.ts`
- `apps/desktop-ui/src/runView.ts`
- `apps/desktop-ui/src/store.ts`

验收：

- `RunLiveInline` 不再直接读 `liveRunView.activities` fallback。
- `ChatTimeline` 不再作为正式过程 UI，只保留 debug 或删除。
- 同一 trace 下，高光条摘要、展开步骤、permission dialog 三者一致。

### Phase 3：对话面板重构

目的：让过程只出现在高光条下，最终回答只出现在消息流末尾。

改造点：

1. 在 `OverviewView.tsx` 中拆出：
   - `ConversationMessages`
   - `RunTraceInline`
   - `RunTraceDetails`
   - `Composer`
   - `ConversationStatus`
2. 顶部 `run-details` 不再承载主流程，只保留极简 overview 或直接移除。
3. `RunLiveInline` 替换为新 `RunTraceInline`。
4. 展开区使用新 `RunTraceDetails`，视觉保持你现有高光条风格，但内部行结构改成 Claude Code 式 timeline。
5. `streamingText` 只用于 assistant 正文流，不进入执行步骤。
6. 消息滚动只在消息增加或 assistant streaming 增加时贴底，展开/收起过程不强制滚到底。

关键文件：

- `apps/desktop-ui/src/components/chat/OverviewView.tsx`
- `apps/desktop-ui/src/styles/chat.css`
- `apps/desktop-ui/src/useWorkbenchController.ts`

验收：

- 过程文本不会出现在会话标题区。
- Thinking 不会插在工具结果卡里，也不会变成 assistant 最终回答。
- 展开/收起不造成大跳动。
- 最终回答出现位置固定在最后一个 assistant message。

### Phase 4：操作能力接入

目的：实现“每一步还可以操作”的体验。

优先操作：

- Permission step：允许一次、允许本会话、拒绝。
- Failed command / failed verification：复制命令、重新运行同命令、查看输出。
- File edit/write：打开文件、查看 diff、回滚 checkpoint。
- Read/Search：打开目标文件或搜索结果。
- Error：查看诊断、复制错误、打开日志。

注意边界：

- UI 不直接写文件或执行命令。
- 所有操作仍走现有 Tauri IPC：`respond_permission`、`read_file`、`git_diff`、`revert_checkpoint`、未来的 rerun command IPC。
- 第一期只做 permission、open file、view diff，命令重跑可后置。

关键文件：

- `apps/desktop-ui/src/features/chat-runtime/components/RunTraceDetails.tsx`
- `apps/desktop-ui/src/components/inspector/PermissionDialog.tsx`
- `apps/desktop-ui/src/ipc.ts`

验收：

- permission 弹窗和 inline permission action 同步。
- 操作按钮不会绕过权限。
  “不会一团糟”。

建立 `ToolInvocationState`：

```text
planned/model_requested
  -> arguments_streaming
  -> arguments_completed
  -> permission_pending? 
  -> permission_resolved
  -> executing
  -> result_succeeded | result_failed | cancelled | blocked
```

约束：

- 每个 tool_call 必须有终态。
- 非法状态转移生成标准 error event，并关联 `tool_call_id`。
- permission denied 必须让该 tool step failed/blocked，并生成 run terminal 或明确可恢复状态。
- cancellation during permission/tool execution 必须生成 cancelled terminal。
- file_change 必须关联最近 tool_result 或 mutation checkpoint。

关键文件：

- `crates/opend-core/src/internal.rs`
- 后续可拆到 `crates/opend-core/src/runtime/tool_invocation.rs`

验收：

- `cargo test -p opend-core` 覆盖合法/非法转移。
- UI 不再需要靠“最后有没有 done”猜工具是否悬空。

## 6. 推荐实施顺序

第一批：不大改外观，先打通正确数据

1. Phase 0 事件词典和 trace 测试。
2. Phase 1 收紧后端 `RunActivity` target/detail/visibility。
3. Phase 2 新建 `RunTraceView` projection。

第二批：替换高光条下的执行过程

4. Phase 3 替换 `RunLiveInline` 展开区。
5. 移除或隐藏 `ChatTimeline` 正式展示入口。
6. 修正滚动和最终回答位置。

第三批：增强交互和硬约束

7. Phase 4 接 inline 操作。
8. Phase 5 工具状态机硬约束。
9. 清理旧 `runView.ts` 重复派生和 `store.ts` run 派生。

## 7. 具体文件建议

### 必改

- `crates/opend-core/src/internal.rs`
  - 收紧 `tool_activity_payload`、`permission_activity_payload`、terminal activity。
  - 增强 target/detail/duration/diagnostics。

- `apps/desktop-ui/src/features/chat-runtime/*`
  - 成为唯一 runtime projection。
  - 新增 RunTrace 选择器和组件。

- `apps/desktop-ui/src/components/chat/OverviewView.tsx`
  - 拆出高光条和展开过程。
  - 移除顶部大 overview 对过程的承载。

- `apps/desktop-ui/src/store.ts`
  - 长期目标是只存原始事件和壳层状态，不派生 run UI。

- `apps/desktop-ui/src/runView.ts`
  - 短期保留兼容，逐步把 runtime 派生迁到 `features/chat-runtime`。

### 可后置

- `crates/opend-desktop/src/app.rs`
  - 先不大拆文件，但需要统一 fallback event。
  - 后续再把 runtime task / event bridge / commands 分模块。

- `crates/opend-model/src/lib.rs`
  - 本次 UI 执行流不强依赖 provider 拆分，可后置。

## 8. 验收场景

必须用固定 trace 和真实桌面各跑一遍：

1. 只读分析任务：
   - 显示 Thinking -> Read/Search -> Final。
   - 无写入/命令/permission 噪声。

2. 文件修改任务：
   - 显示 Read -> Edit/Write -> FileChange/Checkpoint -> Final。
   - 每个 edit/write 有文件路径。

3. 命令验证任务：
   - 显示 Command/Verify，命令全文可见。
   - exit code 和耗时在详情里。

4. strict 权限：
   - permission step 可操作。
   - allow 后同一工具继续执行。
   - deny 后出现明确 failed/blocked final。

5. full 授权：
   - 自动 resolved permission 不污染主列表。
   - 审计仍在 debug 详情里可见。

6. 工具失败：
   - failed step 固定在对应工具行。
   - 顶部摘要显示失败摘要。
   - 最终回答或错误结论固定在消息流末尾。

7. 用户 stop：
   - running step 变 cancelled。
   - 没有悬空 Thinking。
   - pending permission 清理。

8. 会话切换/刷新：
   - 重放 session events 后步骤顺序不变。
   - retained run 仍可展开。

## 9. 风险与防护

风险 1：后端 target 仍为空，前端只能显示泛化文案。

防护：把用户可见 activity 的 target 非空作为测试条件。除 Thinking/Final/Error 外，空 target 视为 projection warning。

风险 2：旧 `runView.ts` 和新 projection 同时驱动 UI。

防护：新 `RunTraceInline` 只消费 `RunTraceView`，不要混读 `liveRunView.activities`。

风险 3：`ToolCallCompleted` 被误解为工具完成。

防护：主 UI 不展示它，只在 debug 里显示 “tool arguments completed”。

风险 4：自动 permission resolved 产生闪烁。

防护：只有 `permission_request` 或 `RunActivity(kind=permission, blocked)` 才进入用户审批区。

风险 5：最终回答和过程混位。

防护：assistant final text 只来自 `messages` 或 terminal done message，RunTrace final 只展示摘要。

风险 6：重构范围过大。

防护：先新增 RunTrace projection 和组件，并行接入；稳定后再删除旧路径。

## 10. 测试计划

后端：

```powershell
cargo test -p opend-protocol
cargo test -p opend-core run_agent_executes_tool_call_round_then_finishes
cargo test -p opend-core run_agent_emits_permission_request_when_prompt_required
cargo test -p opend-core run_agent_emits_file_change_events_from_tool_results
cargo test -p opend-core cancellation_after_permission_wait_emits_cancelled_instead_of_permission_error
cargo test -p opend-core run_agent_emits_streaming_tool_call_events
```

前端：

```powershell
npm run test --prefix apps/desktop-ui -- runtimeTraceProjection
npm run test --prefix apps/desktop-ui -- runView
npm run test --prefix apps/desktop-ui -- App
npm run build --prefix apps/desktop-ui
```

最终 baseline：

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
```

## 11. 我建议的第一张开发票

第一轮不要先拆 `opend-core` 大文件，也不要先大改视觉。先做最能命中根因的垂直切片：

1. 后端补强 `RunActivity` 的 target/detail/visibility 规则。
2. 前端新增 `RunTraceView` projection，写固定 trace 单测。
3. 用 `RunTraceInline` 替换 `RunLiveInline` 的展开内容。
4. 保留高光条视觉不变。
5. 隐藏 `ChatTimeline` 的正式展示，只保留 debug。

这个切片完成后，你截图里的目标体验会先稳定下来：高光条下是一条规范执行过程，位置准确，可展开/收起，最终回答不乱跳。随后再做 inline 操作和工具状态机硬约束。

