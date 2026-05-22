对，你现在最该做的不是加新引擎，而是**把当前 md 里的系统先适配成一个稳定范式**：

> **一个任务进来 → Runtime 形成一次受控组合 → 多个引擎产出证据/产物 → 结果合成 → 按成功标准输出。**

你的现有文档已经说明：CLI/Desktop 只是入口，真正运行权威在 `opend-core`；工具统一走 `EngineCall -> EngineResult`，状态通过 session event log 持久化，再投影回 CLI/Desktop UI。这个基础是对的，现在要做的是把每个节点职责收紧。

---

# 一、当前阶段总原则

现在先不要做：

```text
多组合互相调用
多个 agent/worker 自治
复杂 DAG 编排
外部 agent 主动接管
```

现在只做：

```text
一个任务
一个 TaskRun
一个 TaskPlan
一次主要引擎组合
一个最终成熟输出
```

所有优化都围绕这句话：

> **前端只表达用户意图，后端 Runtime 统一约束，引擎只产出证据，最终结果由统一合成层输出。**

---

# 二、后端各节点怎么处理

## 1. `AgentRuntime`

它现在是核心，但不要让它继续无限变胖。

它应该负责：

```text
任务生命周期
计划门
权限门
模型回合
工具调用入口
事件输出
最终结果责任
```

但它不应该长期直接塞满：

```text
计划细节
工具调度细节
成功标准判断细节
结果合成细节
前端兼容逻辑
```

你 md 里也提到 `opend-core/src/internal.rs` 仍然承载大量运行循环逻辑，控制面还没有完全拆薄。这个是当前最需要收紧的地方。

处理方向：

```text
AgentRuntime 保留“总控权”
把具体能力下沉到 runtime/* 子模块
把最终合成、验证、事件预算、权限、工具调度拆成明确 helper/domain
```

一句话：

> `AgentRuntime` 是皇帝，不是所有部门的员工。

---

## 2. `RunController`

`RunController` 应该成为**TaskRun / TaskPlan 状态机的核心辅助**。

它应该处理：

```text
当前任务处于什么状态
是否需要澄清
是否需要计划审批
计划是否已批准
当前 step 是否完成
是否可以进入最终验证
是否需要 replan
```

不要让它处理太多模型 prompt 或 engine 细节。

处理方向：

```text
RunController 管状态，不管具体执行
Plan step advance、blocked、approved、completed、failed 都从这里统一判断
```

也就是说：

```text
ModelLoop 问：“工具执行完了，现在计划怎么走？”
RunController 答：“进入下一步 / 进入验证 / 失败 / 需要重规划”
```

---

## 3. `Planning Control`

它应该只回答一个问题：

> **这个任务现在应该直接做、澄清、要计划审批，还是继续已批准计划？**

不要让它变成完整 planner。

处理方向：

```text
输入：RunMode + TaskCompilation + RuntimeDecision
输出：PlanningControlAction
```

它是 gate，不是 planner，不是 executor。

---

## 4. `DecisionEngine`

`DecisionEngine` 当前方向是对的：纯决策层，负责意图、能力、工具暴露、执行图触发。

但当前阶段要把它压住，不要让它做多组合。

它现在只需要决定：

```text
任务类型是什么
需要哪些基础引擎
是否只读
是否修改
是否执行命令
是否需要计划
是否需要权限
最终需要什么证据
```

不要让它直接执行，也不要让它生成复杂 worker DAG。

处理方向：

```text
DecisionEngine 输出 RuntimeDecision
RuntimeDecision 用来约束本次任务的一次组合
```

一句话：

> DecisionEngine 负责“该用什么能力”，不负责“亲自干活”。

---

## 5. `ModelLoop`

你现在的 ModelLoop 是模型回合、工具调用循环、最终回答。

但你要避免它变成：

```text
模型想一步
调用一步
再想一步
再调用一步
最后随便总结
```

当前阶段优化方向：

```text
模型可以参与思考
但每次工具调用必须受计划、权限、暴露工具范围约束
工具结果必须转成有界 observation
最终回答必须经过 final guard / 成功标准 / evidence 检查
```

你文档里已经写到：模型只产生文本和工具调用请求，真正执行必须回到 runtime 的 permission/tool path；`EngineResult` 会被脱敏、预算裁剪，大内容转成 `ArtifactRef` 再返回模型。这个原则要继续强化。

---

## 6. `PermissionEngine`

权限不要散。

它必须是所有副作用的硬门：

```text
read
write
execute
plugin
MCP
external service
```

处理方向：

```text
工具调用前生成 PermissionRequest
权限决策后才能执行
权限结果写入 RuntimeEvent
权限状态被 UI 投影
权限拒绝要能终止或降级任务
```

不要让 FileEngine、CommandEngine、PluginMcpEngine 自己绕过权限判断。

---

## 7. `ProjectToolRegistry`

它现在是项目工具注册表，组合 built-in、动态工具、plugin、MCP，并做 data routing。

当前阶段它应该是：

```text
工具暴露层
工具查找层
工具执行入口
```

但不要让它变成真正调度器。

处理方向：

```text
ProjectToolRegistry 接收 EngineCall
交给 EngineManager 找 owner
执行后统一返回 EngineResult
```

它不要决定：

```text
任务是否成功
计划是否完成
是否最终输出
是否 replan
```

这些仍然归 Runtime / RunController / Synthesis。

---

## 8. `EngineManager`

`EngineManager` 现在做 engine 注册、工具冲突检测、owner routing、内部 action routing。这个定位是好的。

当前阶段不要急着把它做成复杂 workflow engine。

它先做好三件事：

```text
注册引擎
解决 tool/action owner
保证工具名不冲突
```

之后再逐步升级为：

```text
轻量调度
并发执行
超时
取消传播
retry
```

但当前先不要让它和 Runtime 抢主控权。

一句话：

> EngineManager 是路由器和调度苗子，不是当前版本的总指挥。

---

## 9. 各基础 Engine

每个 engine 都应该变成**证据生产者**，而不是最终回答者。

### FileEngine

处理方向：

```text
路径安全
读写限制
hash
diff
atomic mutation
checkpoint 关联
文件变更 evidence
```

不要让它返回一段“我觉得改好了”的自然语言。

它应该返回：

```text
读了哪些文件
改了哪些文件
diff 是什么
hash 前后是什么
artifact 是什么
```

---

### CodeEngine

处理方向：

```text
代码结构理解
符号/引用/依赖证据
代码任务辅助
代码变更依据
```

它不应该直接成为“写代码 agent”。

它更像：

```text
代码证据引擎
```

---

### SearchEngine

处理方向：

```text
搜索
fetch
source
ranking
evidence
```

不要让搜索结果直接进入最终回答。

搜索输出应该先进入：

```text
DataEngine / Synthesis
```

---

### DocumentEngine

处理方向：

```text
文档读取
文档转 markdown
content_ref
长文 artifact
```

不要把文档大内容塞进事件或模型上下文。

---

### CommandEngine

处理方向：

```text
非交互命令
cwd
timeout
stdout/stderr budget
exit code
文件影响检测
```

它必须输出：

```text
命令是什么
在哪里执行
退出码
输出摘要
完整输出 artifact
产生了哪些文件影响
```

---

### DataEngine

这个是你后面“成熟输出”的关键，但当前要先分清两种能力。

现在的 DataEngine 可以继续做：

```text
不可信数据清洗
结构化
trust/source 标记
data packet
```

但你还需要在概念上新增一层：

```text
ResultSynthesis
```

它不是简单 data clean，而是：

```text
汇总 EngineResult
对齐 TaskPlan
对照成功标准
融合 evidence
生成最终成熟输出
```

当前代码可以先不新建大模块，但方向要定下来：

> DataEngine 负责“把数据变干净”，ResultSynthesis 负责“把任务结果变成熟”。

---

### PluginMcpEngine / ToolEngine

当前阶段先把它们当外部能力边界。

处理方向：

```text
manifest
tool name
permission mapping
risk level
EngineResult 归一化
```

不要让它们变成第二套 Runtime。

文档里也已经写到 plugin/MCP 必须经过 manifest/tool name/permission 边界后才进入 `EngineResult`，这个原则要保持。

---

# 三、成功标准与最终输出怎么处理

你现在最应该补的不是新引擎，而是这三个对象：

```text
AcceptanceCriteria
EvidencePacket
FinalResultContract
```

## `TaskPlan` 里要有成功标准

计划不能只是：

```text
1. 读取文件
2. 修改代码
3. 运行测试
```

应该变成：

```text
目标：完成什么
步骤：怎么完成
需要证据：什么能证明完成
成功标准：满足哪些条件才算完成
最终输出：用户应该看到什么
```

例如：

```text
成功标准：
- 指定文件已修改
- 命令成功执行或说明失败
- 有 diff evidence
- 有最终摘要
- 如果未完成，必须明确阻塞原因
```

## 每个 EngineResult 要变成 Evidence

不要只把工具结果当 observation。

你应该把每个 `EngineResult` 转成：

```text
EvidencePacket
```

里面包含：

```text
action_id
engine_id
status
summary
artifacts
effects
diagnostics
confidence
error
```

## 最终输出必须经过合成

最终回答不要由 ModelLoop 随便结束。

应该是：

```text
EngineResult[]
+ ArtifactRef[]
+ TaskPlan
+ AcceptanceCriteria
+ VerificationResult
=> FinalAnswer
```

最后给用户的结果最好包含：

```text
做了什么
完成了什么
证据是什么
改了什么
哪些没做
下一步建议
```

---

# 四、前端各部分怎么处理

## 1. React UI

前端只负责：

```text
展示
交互
收集用户动作
提交 UIIntent
```

不要负责：

```text
任务状态真相
计划推进
权限逻辑
文件写入
命令执行
结果判断
```

你的文档里已经明确 React UI 展示会话、计划、权限、文件、诊断，收集用户操作；真正动作通过 IPC。这个方向要保持。

---

## 2. `ipc.ts`

`ipc.ts` 应该成为前端唯一后端调用门面。

处理方向：

```text
sendMessage
submitTaskRunAction
respondPermission
cancelRun
loadSession
readArtifact
```

旧接口要逐渐收敛。

你文档里也提到 `submitTaskRunAction` 已经是新计划/运行动作入口，旧的 `approve_task_plan`、`submit_clarification`、`resume_task_plan` 仍保留兼容。当前方向应该是逐步把旧入口收束到新入口。

---

## 3. `useWorkbenchController`

它现在容易变成前端上帝对象。

处理方向：

```text
监听 RuntimeEvent
调用 reducer
发起 IPC
处理一次性 UI side effect
```

不要让它长期持有复杂业务判断。

比如这些不该放这里：

```text
计划是否完成
权限是否真正允许
工具是否成功
任务是否满足成功标准
```

这些应该来自 RuntimeEvent / Projection。

---

## 4. `features/chat-runtime`

这个是前端核心方向，应该继续强化成**单一投影域**。

文档里已经写到：前端 `features/chat-runtime` 根据事件投影消息流、计划卡、权限弹窗、运行轨迹和诊断；`text_delta` 使用局部 streaming state，避免 token 级事件触发整棵组件树重渲染。

处理方向：

```text
所有 RuntimeEvent 先进入 chat-runtime
chat-runtime 生成 view model
UI 只消费 view model
```

不要让：

```text
store.ts
runView.ts
useWorkbenchController.ts
各页面组件
```

各自理解 RuntimeEvent。

---

## 5. PlanCard

PlanCard 不应该只是显示步骤。

它应该显示：

```text
任务目标
计划步骤
成功标准
需要权限
当前状态
证据数量
是否可批准
是否可取消
是否已完成
```

当前阶段可以先简单，但方向是：

> PlanCard 是 TaskPlan 的可视化，不是按钮集合。

---

## 6. RunTrace

RunTrace 应该显示引擎级证据链。

不是只显示“调用了某工具”，而是：

```text
哪个 step
哪个 engine
做了什么 action
结果状态
产生什么 artifact
有什么 diagnostics
是否被用于最终结果
```

这样用户才知道系统不是黑箱。

---

## 7. PermissionDialog

权限弹窗不要只显示“允许/拒绝”。

应该尽量显示：

```text
哪个 engine 请求权限
要访问什么
风险是什么
属于哪个 plan step
允许后会产生什么副作用
是否本次 run 记住
```

这会让你的权限系统更像 Runtime 权限，而不是普通弹窗。

---

## 8. Diagnostics

Diagnostics 不只是错误面板。

它应该承载：

```text
失败原因
权限拒绝原因
工具超时
模型失败
文件冲突
证据不足
最终成功标准未满足
```

这样“任务没完成”时，用户知道是哪里没完成。

---

# 五、Desktop Backend 怎么处理

`opend-desktop` 现在应该是 Desktop Host，不是第二个 Runtime。

它负责：

```text
Tauri command
session binding
active run lane
permission hub
事件推送
错误兜底
附件 stage
preflight
```

文档也明确 DesktopRunOrchestrator 当前主要承担 preflight scaffold，真正 agent 执行仍交给 `AgentRuntime`。

处理方向：

```text
DesktopBackend 只准备运行条件
不决定任务逻辑
不推进计划
不直接执行 engine
不改 session truth
```

一句话：

> Desktop 是宿主，不是大脑。

---

# 六、Session / Event / Artifact 怎么处理

这层是系统稳定性的根。

当前原则：

```text
Event log 是事实来源
Session snapshot 是投影缓存
UI state 是显示状态
ArtifactRef 是大内容入口
Checkpoint 是恢复边界
```

文档已经说明 `RuntimeEvent` 包含 run_started、task_plan_created、engine_call_finished、permission_request、done、error 等；`opend-session` 的 event log 是事实来源，session.plan 和 session.runs 是从事件投影出来的快照。

处理方向：

```text
所有重要状态变化都发 RuntimeEvent
所有大内容都进 ArtifactStore
所有文件修改前后都有关联 checkpoint/diff
所有最终结果都能追溯到 evidence
```

不要让最终结果只存在 assistant message 里。

---

# 七、当前最应该补的“薄层”

你不需要马上大改，但应该在概念上补这几层。

## 1. `TaskResultSynthesis`

方向：

```text
输入 TaskPlan + EngineResult[] + ArtifactRef[] + VerificationResult
输出 FinalAnswerDraft / FinalRunSummary
```

它负责成熟输出。

## 2. `EvidenceCollector`

方向：

```text
把每个 EngineResult 转成 EvidencePacket
绑定 plan step
绑定 artifact
绑定 diagnostics
```

## 3. `AcceptanceVerifier`

方向：

```text
根据 TaskPlan 成功标准判断任务是否完成
```

它不一定复杂，可以先很简单：

```text
有无 required evidence
修改类任务是否有 diff
命令是否有 exit code
失败是否说明原因
```

## 4. `RuntimeProjection Contract`

方向：

```text
前端只依赖稳定 view model
不直接到处解析 RuntimeEvent
```

---

# 八、你当前 md 可以调整成的新主线

建议你把文档主线从：

```text
模型循环 -> 工具调用 -> 事件 -> UI
```

调整成：

```text
任务 -> 计划 -> 一次引擎组合 -> 证据 -> 合成 -> 验证 -> 输出
```

对应图可以是：

```mermaid
flowchart TD
    U["用户任务"] --> R["AgentRuntime"]
    R --> I["Context Intake"]
    I --> D["DecisionEngine"]
    D --> P["TaskPlan + AcceptanceCriteria"]
    P --> G["Single WorkGraph / Engine Composition"]
    G --> E["Capability Engines"]
    E --> ER["EngineResult"]
    ER --> EC["EvidenceCollector"]
    EC --> RS["ResultSynthesis"]
    P --> V["AcceptanceVerifier"]
    RS --> V
    V --> F["Final Mature Output"]
    R --> S["Session Event Log"]
    ER --> S
    EC --> S
    F --> S
    S --> UI["Frontend Projection"]
```

这就是你当前系统最应该适配的方向。

---

# 九、当前阶段优先处理顺序

不是开发计划，只是架构收束顺序：

```text
1. 先固定 AgentRuntime / RunController / PlanningControl 的边界
2. 再统一 EngineResult -> EvidencePacket
3. 再给 TaskPlan 补成功标准 / 输出契约
4. 再增加 ResultSynthesis / AcceptanceVerifier 的概念
5. 再清理前端 RuntimeEvent 投影路径
6. 最后再扩展新引擎、MCP、外部 agent
```

你现在不要先追求“更多能力”。

先把这条线跑顺：

> **一个任务，一次组合，证据完整，结果成熟，可追溯，可恢复。**

这个跑顺了，后面无论加文件引擎、代码引擎、搜索引擎、MCP 引擎、外部 agent 引擎，都只是接入新的能力源，不会破坏主干。
