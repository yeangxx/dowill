# AI Agent 编码系统改造计划（前端 + 后端）

## Context
你当前系统已经具备 Claude Code / Codex 风格的关键骨架：统一 Runtime 事件协议、工具调用链、权限请求/决策、前端 Timeline 投影、后端阶段状态机。但“前端双轨投影 + 后端事件语义分散 + 工具调用状态约束不足”导致一致性和可维护性不稳定。此次改造目标是**只聚焦编码链路（前端+后端）**，把系统收敛为“一套事件真相源 + 一套工具调用状态机 + 一套前端投影”，为后续执行任务模块迭代提供稳定底座。

---

## Recommended Approach（分阶段实施）

### Phase 0（基线冻结，1周）
**目标**：在不改行为前提下固化现状，建立回归样本。

**关键改动**
1. 建立事件词典（event_type → payload字段 → 后端发出点 → 前端消费点）。
2. 梳理工具调用链（tool_call_start/delta/completed/result + permission_request/resolved + file_change/checkpoint）。
3. 固化 4 类 golden trace：成功、权限拒绝、工具失败、取消/中断。

**关键文件**
- `crates/opend-protocol/src/event.rs`
- `crates/opend-core/src/internal.rs`
- `crates/opend-desktop/src/runtime/event_pipeline.rs`
- `apps/desktop-ui/src/store.ts`
- `apps/desktop-ui/src/runView.ts`

**验收**
- 同一 trace 重放后，前端 run 状态与后端终态一致；无重复终态。

---

### Phase 1（事件语义与错误分类统一，1~2周）
**目标**：统一 Runtime 事件语义和错误结构，减少前端猜测逻辑。

**关键改动**
1. 收紧事件契约：统一 terminal 定义（done/cancelled/interrupted/error）与必填关联字段（run_id/session_id/sequence）。
2. 统一错误信封（error_code/message/recoverable/source），让 interrupted/error/panic fallback 同口径。
3. 禁止旁路发事件，统一走 `RuntimeEventPipeline.emit()`。

**关键文件**
- `crates/opend-protocol/src/event.rs`
- `crates/opend-protocol/src/error.rs`
- `crates/opend-core/src/internal.rs`
- `crates/opend-desktop/src/app.rs`
- `crates/opend-desktop/src/runtime/event_pipeline.rs`

**复用点（保持不推翻）**
- 复用 `RuntimeEvent::validate()` 作为协议一致性守卫。
- 复用 `RuntimeEventType::is_terminal()` 作为终态入口判断。

**验收**
- 前端不再依赖散落 payload 猜字段判断终态；error 展示按统一 error_code 渲染。

---

### Phase 2（工具调用状态机硬约束，2周，MVP 核心）
**目标**：把工具调用生命周期变成可校验状态机，保证每次调用都有确定终局。

**关键改动**
1. 在 runtime 建立 Tool Invocation State Machine：
   - start → (permission?) → executing → completed/result → terminal
   - 非法转移直接转标准 error event（含 tool_call_id）。
2. 权限分支统一：仅 `needs_user_prompt()` 为 true 时发 `permission_request`，并保证 `permission_resolved` 必达。
3. 动态工具执行统一失败语义（timeout/malformed JSON/exit code）映射到标准错误码。

**关键文件**
- `crates/opend-core/src/internal.rs`
- `crates/opend-core/src/orchestrator.rs`
- `crates/opend-core/src/tool_exposure.rs`
- `crates/opend-protocol/src/permission.rs`
- `crates/opend-tools/src/generated_tools/runtime.rs`
- `crates/opend-tools/src/generated_tools/registry.rs`

**复用点**
- 复用 `ToolRegistry::execute_cancellable()` 的取消能力。
- 复用现有 `PermissionEngine` 与 `PermissionResolution`。

**验收**
- 任一 tool_call 都可追踪到 success/failed/cancelled/blocked 之一；无悬空调用。

---

### Phase 3（前端投影单一化，2周）
**目标**：消除前端双轨 runtime 逻辑（`store.ts/runView.ts` 与 `features/chat-runtime/*` 并存）。

**关键改动**
1. 收敛为 `features/chat-runtime/*` 作为唯一 runtime projection。
2. `store.ts` 只保留壳层状态（session/files/git/settings），run/timeline/permission 派生迁移到 projection。
3. `useWorkbenchController.ts` 中与 run 投影相关逻辑下沉，减少控制器耦合。
4. `OverviewView`、`PermissionDialog` 仅消费统一 projection 输出。

**关键文件**
- `apps/desktop-ui/src/features/chat-runtime/store/runtime-event-reducer.ts`
- `apps/desktop-ui/src/features/chat-runtime/store/timeline-selectors.ts`
- `apps/desktop-ui/src/features/chat-runtime/store/build-runtime-projection.ts`
- `apps/desktop-ui/src/store.ts`
- `apps/desktop-ui/src/runView.ts`
- `apps/desktop-ui/src/useWorkbenchController.ts`
- `apps/desktop-ui/src/components/chat/OverviewView.tsx`
- `apps/desktop-ui/src/components/inspector/PermissionDialog.tsx`

**复用点**
- 复用 `buildRuntimeProjection()` 与 `runtime-event-reducer` 现有模块。
- 保留 `text_delta` 轻量更新思路，但统一落入同一 projection 接口。

**验收**
- 删除至少一套重复派生路径；run 卡片、timeline、权限弹窗在切 session/回放时状态一致。

---

### Phase 4（Hooks 与 Observability 收口，1~2周）
**目标**：把 hook 与诊断能力做成一等公民，提升排障与治理能力。

**关键改动**
1. 将 pre/post tool hook 结果结构化为 runtime event（耗时、结果、阻断原因）。
2. 增加 run 级诊断字段：trace_id、阶段耗时、最后失败点、最后工具证据。
3. 前端技术详情面板统一展示 diagnostics（不再散落多处拼接）。

**关键文件**
- `crates/opend-core/src/internal.rs`
- `crates/opend-protocol/src/event.rs`
- `crates/opend-desktop/src/app.rs`
- `apps/desktop-ui/src/components/chat/OverviewView.tsx`
- `apps/desktop-ui/src/store.ts`

**验收**
- 任一失败 run 可在一次展开中定位：失败阶段 + 错误码 + 最近工具调用 + 权限决策。

---

## 执行顺序与依赖
1. **必须先做**：Phase 0 → Phase 1 → Phase 2（MVP）
2. **再做体验收敛**：Phase 3
3. **最后做可观测增强**：Phase 4

依赖关系：
- Phase 2 依赖 Phase 1 的事件/错误口径统一；
- Phase 3 依赖 Phase 2 的稳定状态机，否则前端投影会继续补丁化；
- Phase 4 依赖前 3 阶段统一语义，才能稳定诊断。

---

## Verification（端到端与回归）

### 后端验证
- 协议测试：`opend-protocol` 的 serde/golden（事件与错误信封）。
- 状态机测试：`opend-core` 覆盖合法/非法状态转移、权限分支、取消分支。
- 工具执行测试：`opend-tools` 覆盖 timeout / malformed / non-zero exit code。

### 前端验证
- Runtime projection 单测：给定固定事件序列，输出 timeline/live-run/permission 结果稳定。
- 回归场景：
  1) 正常编码完成；
  2) 触发权限并 allow/deny；
  3) 工具失败；
  4) 用户中断；
  5) 会话切换后返回。

### 端到端验证
- 启动桌面 UI，执行“输入请求→流式文本→工具调用→权限确认→完成态”全链路。
- 校验 run summary、timeline、permission dialog 三者状态一致；无重复终态、无悬空 tool_call。

---

## 交付里程碑
- **M1（Phase 0-1）**：统一事件/错误口径，完成回归基线。
- **M2（Phase 2）**：工具调用状态机闭环（MVP 可上线内测）。
- **M3（Phase 3）**：前端单一投影收敛，控制器瘦身。
- **M4（Phase 4）**：hooks+diagnostics 完整可观测。