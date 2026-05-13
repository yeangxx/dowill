# U2 交互整改开发计划（对齐“总高光保留 + 展开像 Claude Code + 结论稳定落底”）

## 1. 背景与目标

> 视觉与交互基准补充（强约束）：
> 你明确要求 **展开区样式参考 `apple_menu_demo.html`**，并且该展开区必须挂在“高光总条”下方，由用户手动展开查看（总高光保留不变）。
> **会话标题区只显示会话标题，不显示任何“思考过程/执行过程/中间结论”文本**；所有过程性内容必须只出现在高光块及其展开区。

你当前界面的问题可归纳为三类：

1) 顶部总条（高光）保留是对的，但内容有时不够精确（例如显示泛化描述而非具体命令/文件）。
2) 展开区当前偏“事件堆叠”，你希望改成类似 Claude Code 的“过程可读清单 + 最后结论”结构。
3) 最终结论（assistant 最终文本）有时出现在不稳定位置，甚至“跑到最上面大标题区域”，希望固定在消息流语义上的正确位置（最后落底，不跳顶）。

本方案只做收敛修复，不做功能扩展。

---

## 2. 当前实现链路（现状分析）

### 2.1 总高光条来源

- 主体在 `RunLiveInline`：
  - 文件：`apps/desktop-ui/src/components/chat/OverviewView.tsx`
  - 关键位置：
    - `RunLiveInline` 计算 `visibleActivities` 与 `detailActivities`（约 585 行）
    - `runLiveActiveTitle` / `runLiveDisplayText` 决定总条主标题和副文案（约 628、656 行）
- 高光动画样式在：
  - `apps/desktop-ui/src/styles/chat.css`
  - `.running-progress-main-streaming::after` 与 `@keyframes run-message-sheen`（约 1040+、1190+ 行）

结论：高光壳子没问题，问题在于“显示内容来源策略”尚不够稳定。

### 2.2 展开区来源

- 展开明细使用 `RunActivityList(activities)` 渲染（`OverviewView.tsx` 约 744 行）。
- `activities` 来自 `liveRunView.activities`，其上游在：
  - `apps/desktop-ui/src/runView.ts`
  - `deriveLiveRunView()` -> `nativeLiveActivities()` + `fallbackLiveActivities()`
- `fallbackLiveActivities()` 直接从 `deriveUserActivityView(events).operations` 映射，会把 permission 等流程事件也混进来。

结论：展开区目前是“扁平活动列表”，缺少“阶段化聚合 + 终态结论区”。

### 2.3 结论位置不稳定根因

出现“过程跑到最上面大标题区 / 结论蹦出来”的主要原因是：

1) 顶部有独立 `run-details` 区块（不在消息流内），且 `showRunSummary` 条件很宽：
   - `OverviewView.tsx`：`showRunSummary = messages.length > 0 || ...`
   - 会持续显示顶部摘要卡，容易视觉上“抢占主叙事”。

2) 消息区里同时存在：
   - 运行内联卡（`RunLiveInline`）
   - streaming 文本卡（`streamingText && !showLiveRunCard`）
   - 最终 assistant message（来自 `messages`）
   这三条渲染路径在不同事件时序下会切换，导致“先后感”不稳定。

3) 滚动策略是“只要贴底就强制到底”：
   - `useWorkbenchController.ts` 中 `useLayoutEffect(...,[visibleMessages, streamingText, visibleLiveRunView])`
   - 当顶部摘要折叠/展开、高度变化时，用户视觉会感受到“内容跳位”。

---

## 3. 目标交互定义（对齐你要的第二图）

### 3.1 总体原则

- 会话标题区仅用于显示标题（task title/session title），不承载过程信息。
- 保留顶部高光总条（不改视觉基调）。
- **高光总条下方的展开内容区，视觉与信息分层对齐 `apple_menu_demo.html`**（玻璃感容器、分组、状态徽章、列表密度）。
- 过程展开改为“Claude Code 风格”：
  - 一行一个清晰动作（读文件/运行命令/改文件）
  - 每行必须有“动作 + 精确对象 + 状态”
  - 精确对象至少包含：文件绝对/相对路径、命令全文（必要时含 cwd）、变更文件列表
- 最终结论固定在会话消息流末尾，不再被顶部摘要替代或视觉抢位。
- **任务完成后，高光总条与展开明细必须保留（持久化到该会话的 timeline），供用户后续回看。**

### 3.2 运行态结构（单次 run）

统一成以下稳定结构：

1) 顶部总条（始终 1 条，实时更新）
2) 展开过程清单（可折叠）
3) 结论区（仅 run terminal 后显示）
   - 成功：显示最终 assistant 内容摘要（可“查看完整回答”）
   - 失败/中断：显示 blocker/错误摘要

### 3.3 展开清单显示规则

每个活动条目展示：

- 主文案：`动作动词 + 目标`
  - 运行命令：`运行命令` + `command`
  - 修改文件：`已修改文件` + `path`
  - 读取文件：`已读取文件` + `path`
- 次文案：必要上下文（cwd、行数、耗时、失败原因）
- 右侧状态：`进行中/完成/失败/阻断`

严格禁止：
- 只显示泛化标题但目标为空（例如仅“已查看项目”但无路径）
- permission 流程污染主操作清单（full 授权下隐藏；非 full 也降权到“审批轨”而非主轨）

---

## 4. 状态机与数据契约整改

### 4.1 新增视图模型（前端聚合层）

在 `runView.ts` 增加“面向展示”的聚合模型（不改后端协议）：

- `RunPresentationModel`
  - `summaryBar`: { title, detail, status, count }
  - `operationItems`: OperationItem[]
  - `approvalItems`: ApprovalItem[]
  - `finalConclusion`: { type: success|failed|cancelled|blocked, text, sourceEventId }
  - `retained`: boolean（run 结束后仍保留显示）

- `OperationItem` 必填精确字段（禁止空目标）：
  - `kind`: read_file | search_code | edit_file | run_command | verification | project_scan
  - `title`: 展示文案（如“已读取文件”）
  - `target`: 精确对象（文件路径/命令全文）
  - `detail`: 补充信息（cwd、行范围、diff 摘要、exit code）
  - `status`: running | done | failed | blocked
  - `timestamp`
  - `evidence`: { toolCallId?, eventId?, fileChanges?[] }

### 4.2 总条内容优先级（避免不精确）

`summaryBar.detail` 优先级：

1. 正在运行的 command/file_edit 的 `target`
2. 最近一次成功完成的 command/file_edit 的 `target`
3. `run.summary`
4. 空字符串

并做“空目标降级保护”：若 target/detail 为空，不允许覆盖已有有效 detail。

### 4.3 结论出场时机

`finalConclusion` 仅在 terminal 条件下生成：

- terminal 事件：`done / error / interrupted / cancelled / run_activity(kind=final_response|error 且终态)`
- 一旦生成 `finalConclusion`，过程清单停止增量追加（只允许状态补齐，不再重排）
- `retained = true`：run 结束后保留高光块与展开明细，不因新消息自动清空（仅在会话切换或用户显式清理时隐藏）

### 4.4 防“跳顶”约束

- 顶部 `run-details` 改为“固定摘要，不承载最终正文”。
- 最终正文只来自消息流 `messages`（assistant turn），不再在顶部摘要重复渲染完整文本。
- 顶部区高度变化最小化：
  - 运行中默认折叠；
  - 仅用户手动展开过程明细。

---

## 5. 具体改造步骤（按最小风险顺序）

## Step A：梳理展示模型（不改样式）

文件：`apps/desktop-ui/src/runView.ts`

1. 新增 `deriveRunPresentationModel(events, messages, authorizationLevel)`。
2. 明确分离两类文案来源：
   - `sessionTitle`（仅标题，静态任务名/会话名）
   - `runProgressText`（过程文本，仅供高光块和展开区使用）
3. 从 `deriveLiveRunView` 中抽离：
   - 总条标题/详情计算
   - 主过程条目计算（operationItems）
   - 审批条目计算（approvalItems）
   - finalConclusion 计算
3. 维持现有 `deriveLiveRunView` 对外接口，先内部调用新模型，确保回归成本低。

验收：
- 对同一事件序列，输出稳定（不因 text_delta 抖动重排）。
- 会话标题区在 run 全生命周期不出现过程句子（如“我看到这个项目...”这类思考文案）。

## Step B：展开区改成“双轨”（并套用 apple_menu_demo 风格）

文件：`apps/desktop-ui/src/components/chat/OverviewView.tsx`

1. `RunLiveInline` 使用新模型：
   - `operationItems` 作为主清单
   - `approvalItems` 单独分组（仅非 full 显示）
2. 保留现有高光条 DOM/CSS（不改 animation）。
3. **在高光条下方挂载展开容器，容器结构与样式 token 对齐 `apple_menu_demo.html`**：
   - 分组头（进行中 / 已完成 / 失败）
   - 条目行（图标 + 主文案 + 次文案 + 右侧状态）
   - 状态徽章与分割线风格统一
4. 条目精确化渲染规则（必须）：
   - read_file：显示完整文件路径（过长则中段省略，但 hover 可看全）
   - edit_file：显示修改文件路径 + 变更摘要（如变更行数/文件数）
   - run_command：显示命令全文；次行显示 cwd 与 exit code
   - verification：显示验证命令与通过/失败结果
5. 将“操作总数”改为主清单计数，不再把 permission 算入。

验收：
- full 授权：展开仅见操作，不见 permission。
- strict/auto：审批信息可见，但不污染主操作轨。
- 展开区视觉表现接近 `apple_menu_demo.html`，且仅在高光条下方出现。

## Step C：最终结论稳定落位 + 运行记录保留

文件：
- `apps/desktop-ui/src/components/chat/OverviewView.tsx`
- `apps/desktop-ui/src/useWorkbenchController.ts`
- `apps/desktop-ui/src/store.ts`

1. 顶部摘要区不再展示“可与最终结论混淆”的完整正文，仅显示一句状态摘要。
2. 在消息流底部明确渲染 finalConclusion 引导块（若最终 assistant 文本尚未入 messages，显示“结论生成中”占位，不跳到顶部）。
3. run terminal 后保留该 run 的高光块与展开内容（retained 视图），不因新消息立即替换。
4. 滚动策略微调：
   - 保持“贴底自动滚动”；
   - 顶部摘要展开/收起不触发强制滚动到底（避免视觉跳）。

验收：
- 结论始终在消息区底部语义完成，不出现“先在顶部抢显示”。

## Step D：文案精确化

文件：`apps/desktop-ui/src/runView.ts`（文案映射函数）

1. 命令类：标题固定 `运行命令`，detail 优先 command。
2. 文件类：标题固定 `已修改文件/已读取文件`，detail 优先 path。
3. 项目扫描类：必须携带目录（无目录则降级显示最近有效目录）。

验收：
- 你截图中的“内容不精确和缺少”场景可复现并消除。

---

## 6. 关键文件清单

- `apps/desktop-ui/src/runView.ts`
- `apps/desktop-ui/src/components/chat/OverviewView.tsx`
- `apps/desktop-ui/src/useWorkbenchController.ts`
- `apps/desktop-ui/src/styles/chat.css`（仅必要微调，不动高光主视觉）
- `apps/desktop-ui/src/types.ts`（补充展示模型类型）

---

## 7. 回归与验证（必须执行）

### 场景 1：纯读取型任务

- 期望：总条 detail 显示具体文件/目录；展开主清单都是读取动作；结论在底部。

### 场景 2：读 + 改 + 命令验证

- 期望：主清单顺序稳定，命令显示完整 command，文件显示 path，状态徽章准确。
- 期望：每条都有精确目标对象，不出现“已查看项目/已处理”这类无对象文案。

### 场景 3：full 授权

- 期望：无 permission 条目出现在主清单；总条与结论仍完整。

### 场景 4：strict 授权

- 期望：审批信息存在但独立分区，不污染主清单。

### 场景 5：失败/中断

- 期望：总条显示失败态，展开有失败条目，底部结论为失败摘要，不跳到顶部。
- 期望：失败结束后高光块与展开明细仍保留，便于复盘。

### 场景 6：标题区污染回归（你当前截图问题）

- 触发：发送复杂任务，模型先产出“思考式首句”。
- 期望：该文本不进入会话标题区；标题区只显示标题。
- 期望：过程文本仅进入高光块（及其展开区）。

---

## 8. 风险与防护

1) 事件顺序抖动导致条目重排
- 防护：按 `activity_id` 去重 + 首次出现顺序稳定化。

2) 无 target/detail 的空条目
- 防护：渲染前做 `displayText` 兜底（标题不空，目标尽量补全）。

3) 滚动跳动
- 防护：将自动滚动触发限制为“消息流增量”，不把顶部摘要高度变化计入触发。

---

## 9. 交付范围声明（不扩展）

本次只做：
- 过程展示结构化（像 Claude Code）
- 总条内容精确化
- 结论落位稳定化
- full 授权下 permission 去污染

不做：
- 新增后端事件协议
- 新增复杂配置项
- 大规模样式重构

---

## 10. 建议实施顺序（2 个迭代）

- 迭代 1（低风险）：Step A + Step B（模型与展开结构）
- 迭代 2（体验收口）：Step C + Step D（结论落位 + 文案精确）

完成后再统一跑前端回归测试与手工场景验证。