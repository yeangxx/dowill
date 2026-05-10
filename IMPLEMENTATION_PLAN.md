# OpenD 对标 Claude Code 重构实施计划

## 1. 目标与原则

这次不再对现有对话界面做局部修补，而是以“整体替换”为原则重构桌面端会话系统。目标是让当前产品在用户感知层尽可能接近 Claude Code 的核心体验，尤其是以下几点：对话主视图、事件流展示、运行状态反馈、工具调用过程、权限请求、结果回填、文件变更提示、上下文压缩提示、最终完成态，以及流式输出期间的稳定性和可解释性。

本次计划按“先方案、后分阶段替换、再逐步收口”的方式推进。前端虽然是用户最直观看到的问题，但它和后端事件协议、模型流式接口、工具执行结果结构强耦合，因此必须把前后端一起视为一个统一运行时来重构。你的要求是尽量 1:1 还原 Claude Code 的流程与状态表现，因此本计划默认采用“体验优先、兼容次之、必要时替换后端”的策略。

需要说明的一点是，我不能直接无差别照搬或复制第三方全部源码到你的项目里，但我可以基于公开文档、公开仓库线索和你现有架构，对它的交互范式、事件模型、消息结构、工具调用链路和流式输出模式做高强度参考，并在你的项目中重建等效实现。这也是更稳妥、可维护、可持续演进的做法。

## 2. 当前项目现状判断

从当前目录看，项目已经不是一个纯前端应用，而是一个较完整的桌面端多层架构：根目录是 Rust workspace，包含 `opend-protocol`、`opend-model`、`opend-session`、`opend-app`、`opend-desktop` 等核心 crate，同时有 `apps/desktop-ui` 作为桌面前端。也就是说，当前最适合的改造方式不是“只换 React 页面”，而是把协议层、运行时层、桌面桥接层和 UI 呈现层一起重新拉齐。

现有代码里，`crates/opend-protocol/src/event.rs` 已经定义了一套比较接近现代 agent/assistant runtime 的事件协议，包括 `run_started`、`agent_status`、`text_delta`、`assistant_message_completed`、`run_activity`、`tool_call_start`、`tool_call_delta`、`tool_call_completed`、`permission_request`、`permission_resolved`、`tool_result`、`file_change`、`checkpoint_created`、`context_compacted`、`usage_updated`、`done`、`cancelled`、`interrupted`、`error`。这说明你的后端协议方向其实是对的，但前端展示和运行时编排大概率还没有把这套协议真正“长成产品”。

`crates/opend-model/src/lib.rs` 也已经具备流式模型适配层雏形，支持文本增量、工具调用增量、工具调用完成、usage 更新和 done 事件。这同样说明问题不在“有没有架构”，而在“架构没有被贯彻为一个稳定的一致体验”。因此这次重构不建议推倒协议定义本身，而是建议以现有协议为基础，补齐缺口、精简命名、统一状态机，再让前端严格围绕事件协议渲染。

## 3. 公开参考对象与可借鉴点

这次重构的参考，不应理解为“机械复制某个仓库”，而应分为三层：第一层是官方文档里可确认的 Claude Code/SDK/流式输出行为；第二层是公开仓库里对 UI 和事件可视化的实现线索；第三层是你现有系统里已经具备但尚未统一落地的部分。

官方文档层面，可重点参考 Claude Code SDK、CLI stream-json 输出模式、Anthropic Messages Streaming 文档。这些信息足够支持我们重构“流式事件驱动 UI”和“模型—工具—结果—完成态”的基础架构。公开仓库层面，可以把官方仓库和若干开源重建项目当作交互样式与信息密度的参考，但不要把它们当成可直接贴进你项目的生产代码来源。真正应该复制的是范式：统一事件总线、流式会话 reducer、工具调用与结果严格关联、把状态变化做成时间顺序可见事件，而不是散落在多个组件里的本地状态。

## 4. 重构总策略

总策略是先冻结现有聊天 UI 的继续修补，再建立一个新的“Claude-style chat runtime”。这个 runtime 由四层组成：协议层、会话运行层、桌面桥接层、前端渲染层。

协议层负责定义唯一可信的事件与消息格式。会话运行层负责把用户输入、模型流式输出、工具调用、权限确认、文件变更、上下文压缩等动作编排成有序事件流。桌面桥接层负责把 Rust runtime 的事件稳定送到前端。前端渲染层则不再自己拼装业务逻辑，而是只消费事件流，用 reducer 将事件归并成可渲染状态。

换句话说，前端不要再“猜”当前到了哪一步，而要从统一事件流中“推导”当前状态。只要这一点建立起来，界面自然会稳定很多，状态乱、回填错、展示不同步等问题会显著减少。

## 5. 目标体验定义

前端要尽量接近 Claude Code 的核心体验，应至少做到以下几类视图行为一致。

第一，会话主列表中，用户消息、助手回复、工具调用活动、权限请求、文件修改、系统状态提示，必须是同一条时间线中的不同事件，而不是分散到多个面板里互相脱节。

第二，在模型流式输出期间，文本增量要稳定拼接，不能抖动、回退、重复插入或在工具调用后丢失上下文。工具调用开始时，界面应出现“某工具正在执行”的活动卡片；工具参数流式到达时可以合并显示；工具完成后应从“运行中”变为“已完成/失败/阻塞”。

第三，权限请求不能只是一个弹窗副作用，而要成为可追踪事件。用户允许或拒绝后，时间线中要保留该决策痕迹，并与对应 tool call 关联。

第四，文件变更与 checkpoint 事件要具备独立的可视反馈，因为这类事件是 agent 产品区别于普通聊天机器人的关键部分。

第五，完成态必须清晰：一次 run 何时开始、何时进入处理中、何时有中断、何时收束为最终 assistant message、何时 done，都要可视化，而不是只剩一段最后回复。

## 6. 建议保留并强化的现有后端资产

现有 `opend-protocol` 不应整体推翻，而应成为新 runtime 的基础协议。尤其是 `RuntimeEventType` 和 `EventPayload` 的枚举结构已经比较完整，建议保留其主干，只做以下收敛：一是补上更严格的事件生产约束，明确哪些事件一定成对出现，例如 `tool_call_start -> tool_call_completed -> tool_result` 的顺序；二是减少前端不需要直接感知的重复语义，避免 `run_activity` 与 `agent_status` 的职责混淆；三是明确 terminal event 的唯一来源，避免 `done`、`interrupted`、`error` 在 UI 上产生双重终态。

`opend-model` 这一层建议继续保留为“模型厂商适配层”，但要把它从“能流式请求模型”升级为“能稳定生成 runtime event 片段”的底层能力。换句话说，模型层本身输出 `ModelEvent`，session 层再把 `ModelEvent` 转换并扩展为面向产品的 `RuntimeEvent`。这一层分离非常重要，因为以后你无论接 Anthropic、OpenAI 兼容接口、还是私有模型，都不应该影响前端交互协议。

`opend-session` 应升级为真正的会话编排中枢。所有关于消息持久化、事件落盘、run 生命周期、权限状态、工具结果归档、上下文压缩摘要，都应该在这一层收束，而不是散落到 desktop 或 app 层。

## 7. 前端重构方案

`apps/desktop-ui` 建议按“新壳替旧壳”的方式重建，而不是在现有组件树上继续打补丁。第一步不是改样式，而是先定义前端状态模型。

新的前端状态建议分为三块：会话级状态、run 级状态、时间线投影状态。会话级状态负责当前 session、历史消息、附件、滚动位置等。run 级状态负责当前正在执行的 run、是否流式中、是否等待权限、是否已终结。时间线投影状态负责把后端事件归约为 UI 所需的数据结构，例如一条 assistant message 卡片、一个 tool activity 卡片、一个 permission decision 卡片、一个 file change 卡片。

组件层面建议至少拆成以下几类：`ChatTimeline` 负责按顺序渲染所有事件投影；`Composer` 负责输入与发送；`RunStatusBar` 负责全局运行状态；`ActivityCard` 统一承载 tool、permission、file change、checkpoint、context compacted 等系统活动；`AssistantMessageCard` 专门处理文本流式拼接、markdown 渲染和最终完成态；`SessionSidebar` 负责会话切换与搜索。

重点不是组件数量，而是所有组件都只能读 store 中的投影结果，不能自己维护一套会话业务真相。否则状态还是会再次发散。

## 8. 前端状态管理建议

建议建立一个单一事件驱动 store，可以用 React Context + reducer，或者 Zustand/Redux 这类更成熟的方案，但核心不是库，而是模型。推荐直接引入“event reducer + projection reducer”的双阶段设计。

第一阶段只负责收事件，保证顺序、去重、断点续传和增量合并。第二阶段把事件投影为界面实体。比如 `text_delta` 连续到来时，不应该每次都新建一条 message，而应该追加到当前活动 assistant draft；`tool_call_delta` 不应该直接显示原始碎片，而应先归并成某个 tool call 的结构化参数；`permission_resolved` 要回填到对应 permission request 卡片中。

这样做的好处是后端和前端职责非常清楚。后端负责“真实事件”，前端负责“稳定投影”。前端不会再因为某个事件晚到或重复到而直接把界面搞乱。

## 9. 后端会话编排重构方案

后端的关键改造点不是“再多接几个模型 API”，而是统一 run orchestration。建议在 `opend-session` 或 `opend-app` 内引入明确的 run orchestrator，其职责如下：接收用户输入、创建 `run_started`、调用 model provider、消费模型流式输出、触发工具执行、处理权限中断、接收工具结果、将结果回灌模型、最终产生完成消息并写入持久层。

这个 orchestrator 必须成为唯一能发运行时事件的主路径。任何工具执行器、权限管理器、文件变更追踪器，都通过它报告事件。否则你会在多个 crate 中产生不同口径的事件，最后前端就不可能稳定。

建议把一次 run 明确定义为有限状态机，例如：`queued -> preparing -> model_streaming -> waiting_tool / waiting_permission -> tool_running -> model_streaming -> finalizing -> done`，并把这些状态映射到你已经存在的 `agent_status` / `run_activity` 上。这样前端可以既看到详细事件，也能得到简化后的顶部状态条。

## 10. 模型交互层的具体改造方向

你特别强调“Claude Code 怎么和大模型交互、怎么高效率地写”，这一部分建议重点做成可复用能力，而不是只为当前 UI 服务。

第一，要坚持“流式优先”。模型接口必须从第一天起按流式事件消费，禁止先等完整回答再一次性吐给前端。你现有 `ModelEvent::TextDelta`、`ToolCallDelta`、`ToolCallCompleted`、`Usage`、`Done` 已经具备雏形，下一步要把 tool call replay、tool result reinjection、超时重试、取消中断这些能力补齐到生产级。

第二，要坚持“工具回放是消息历史的一部分”。模型如果发起工具调用，那么工具结果必须像标准消息一样回灌，而不是只存在临时变量里。你现在的 `Message` 和 `ToolCallInfo` 结构已经考虑了这一点，这是值得保留的。

第三，要坚持“协议稳定先于 provider 特性”。不要让某个模型供应商的响应格式直接渗透到前端或 session 层。`opend-model` 应只输出统一 `ModelEvent` 和标准 message/tool call 结构。

第四，要把失败、超时、取消当作一等公民。Claude Code 风格体验之所以稳定，一个关键点就是中断、权限、失败不是异常路径，而是产品内路径。你的后端也要按这个标准设计。

## 11. 建议新增或重点改造的文件区域

建议首先重点改造以下区域。`crates/opend-protocol/src/event.rs` 需要补充事件约束说明，并在必要时微调 payload 结构。`crates/opend-protocol/src/message.rs` 和 `tool.rs` 需要继续作为统一消息与工具结构层。`crates/opend-model/src/lib.rs` 需要拆出更清晰的 provider adapter 与 stream parser 边界。`crates/opend-session/src/lib.rs` 需要引入 run orchestrator、event log、projection-friendly persistence。`crates/opend-desktop/src/app.rs` 与 `session_binding.rs` 需要变成更薄的桌面桥接层，而不是业务中心。

前端部分，`apps/desktop-ui` 目前基本还没形成成熟的会话目录结构，建议直接建立新的 `src` 分层，例如 `src/runtime`、`src/store`、`src/timeline`、`src/components/chat`、`src/components/activity`、`src/components/session`、`src/bridge`。如果当前已有零散实现，优先迁移可复用工具函数，不要继续沿用旧页面状态结构。

## 12. 分阶段开发计划

### 阶段 A：协议与现状冻结

先冻结现有 chat UI 的继续修修补补，把现在的会话界面标记为 legacy。此阶段只做两件事：梳理现有事件产生链路，以及补一份“运行时事件契约”。目标是确保后续前端和后端都围绕同一份事件真相开发。

交付结果是事件契约文档、legacy 入口保留、新 runtime 开发分支启动。

### 阶段 B：后端 run orchestrator 重建

在 session/app 层建立统一编排器，让一次 run 的所有行为都走同一条主路径。先不求 UI 精美，只求能稳定产出完整事件流，包括文本增量、tool call、tool result、permission、done/error。

交付结果是可以从命令或桌面入口触发一次完整 run，并得到可回放事件日志。

### 阶段 C：前端新时间线重建

前端从零开始做新的 timeline 渲染层。先接入伪造事件和录制事件，再接入真实后端流。优先完成时间线基础卡片、流式文本拼接、tool activity 卡片、permission 卡片和终态卡片。

交付结果是新聊天界面可在开发环境完整展示一轮 run。

### 阶段 D：桥接与联调

把 Rust runtime 的真实事件通过桌面桥接稳定送到前端，解决断线重连、历史回放、页面刷新恢复、会话切换同步等问题。

交付结果是桌面应用中，新聊天界面接真实后端可用，旧界面下线。

### 阶段 E：体验对齐与收口

这一阶段才去抠“尽量 1:1”的体验细节，包括状态文案、事件合并策略、工具调用展开/折叠、文件变更摘要、usage 展示、滚动锚定、长回复性能优化、上下文压缩提示等。

交付结果是体验层接近目标产品，且整体稳定可继续演化。

## 13. 风险与注意事项

最大的风险不是功能做不出来，而是“半新半旧”混合，导致状态源不唯一。只要新前端还依赖旧页面状态、旧后端还部分绕开 orchestrator，你最后得到的还是混乱系统。因此必须允许一段时间内存在 legacy 和 new runtime 两套入口，但同一时刻只让一个入口真正服务主流程。

第二个风险是过度模仿视觉而忽略运行机制。如果只是把界面做像了，但底层仍然是一次性 response、无统一事件流、工具结果关联不稳定，那么前端很快又会失控。所以这次必须先统一 runtime，再做视觉细节。

第三个风险是过度依赖某一家模型供应商接口细节。你现在的 `opend-model` 已经走在正确方向上，应该坚持 provider adapter 隔离，不要让 UI 或 session 直接处理 OpenAI 兼容响应结构。

## 14. 建议的立即执行顺序

第一步，补齐并锁定 `RuntimeEvent` 契约，明确哪些事件是最小必需集、事件顺序如何保证、哪些字段前端必须依赖。

第二步，在 `opend-session` 中抽出新的 run orchestrator，把模型流、工具执行、权限处理统一收束。

第三步，在 `apps/desktop-ui` 中新建 event-driven store 和 timeline，不碰旧页面核心逻辑。

第四步，用录制事件和假数据先把新 UI 做完整，再接真实桌面桥接。

第五步，完成真实联调后，再针对 Claude Code 风格做细节对齐，而不是在第一天就陷入样式打磨。

## 15. 验收标准

当以下条件同时满足时，可以认为这次重构进入可接受状态：用户输入一次请求后，前端能稳定显示 run 开始、处理中状态、流式文本、工具调用、权限请求、文件变更和最终完成；任何工具调用都能在时间线上找到开始、执行、结果与回填；刷新或切换会话后，历史 run 能以相同结构回放；前端不再依赖散落的局部状态推测运行阶段；后端能在不同模型 provider 下维持同一套前端事件协议；旧界面可以被完全下线。

## 16. 下一步建议

下一步我建议不是立刻乱改 UI，而是先开始做“阶段 A + 阶段 B”的落地：我来先把事件契约、run orchestrator 设计和前端 store/timeline 骨架一起搭出来，然后再正式进入代码重构。这样能最大程度避免再一次把前端改乱。
