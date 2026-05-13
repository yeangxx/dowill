# U1 工业级整改清单

本文档基于当前仓库对“写代码 / 编辑代码 agent”主链路的审计结果整理，作为后续开发和整改的基线。目标不是做概念性优化，而是把当前系统推进到可长期稳定支撑生产级代码任务的水位。文档按整改优先级分为 P0、P1、P2，其中 P0 为必须优先完成的稳定性与正确性项，P1 为显著提升可靠性与可运维性的增强项，P2 为进一步拉齐成熟工业系统体验和治理能力的优化项。

当前系统已经具备较好的基础，包括较清晰的 runtime / tools / session / config 分层，针对代码任务的分阶段执行 contract，工具调用前的权限分类与校验，路径边界与 ignore 约束，基于 diff 和 hash 的 mutation 流程，以及较完善的 runtime events 与上下文裁剪逻辑。这些能力说明整体架构方向是正确的，后续整改应尽量在现有边界上增强闭环，不建议推倒重来。

## 一、审计结论摘要

当前系统最强的部分在于主执行链路已经具备工业 agent 的雏形。`opend-core` 中的 agent loop 已经完成了任务编译、intent 编译、tool exposure、tool validation、permission gating、循环检测、事件发射以及 completion evidence 记录。`opend-tools` 中的 mutation 流程已经统一收口到 write / replace / patch 三类操作，并且支持 `expected_hash` 用于防止基于陈旧内容的修改。`opend-session` 中已经有本地 checkpoint 与 JSON / SQLite 双存储能力。`code_step_runner` 中也已经定义了 inspect、edit、verify、continue 等结构化阶段。

但是从工业生产标准来看，当前系统仍存在几个关键断点。最核心的问题是执行状态、文件变更、超时控制和恢复能力之间还没有形成完整闭环。系统具备这些能力的“部件”，但它们还没有被真正编排成稳定、可恢复、可诊断、可审计的生产执行协议。

## 二、P0 整改项：必须最优先完成

### P0-1：将文件写入升级为原子提交协议

实现状态（2026-05-12）：已完成。`opend-tools` 的 mutation 写入已改为 prepare -> 临时文件写入 -> flush/fsync -> 提交前重读目标存在性和 hash -> 原子 persist/replace -> 落盘后 hash 复核。`write_file` / `edit_file` / `apply_patch` / `apply_mutation` 统一走该提交路径；目标在 prepare 与 commit 之间被外部修改、删除或创建时会返回 `mutation_conflict`，不会继续覆盖。新增回归测试覆盖并发 hash 冲突、结构化错误分类、二进制/非 UTF-8 文本拒绝。

当前 `crates/opend-tools/src/internal.rs` 中的 `apply_mutation_request()` 在创建父目录后，直接通过 `fs::write()` 覆盖目标文件。这种方式在功能上可用，但在工业环境下风险很高。如果写入过程中进程崩溃、磁盘异常、外部进程并发修改目标文件，当前文件可能处于部分写入、脏写入或覆盖最新内容的状态。

后续开发应将写入协议升级为“准备内容 → 写入临时文件 → flush / fsync → 提交前重新校验目标文件 hash → 原子 rename 覆盖”的模式。若提交前发现目标文件当前 hash 已不再等于 prepare 阶段读取到的 before_hash，则应直接返回冲突错误，而不是继续覆盖。对于 replace / patch / write 三种 mutation 均应统一走该协议。

验收标准应包括：第一，任意一次写入失败不会留下半写文件；第二，目标文件在 prepare 与 commit 之间被他方修改时，提交必然失败并给出明确 conflict 错误；第三，最终 `file_change` 记录中的 before/after hash 与实际落盘内容一致；第四，已有 diff 输出能力不被破坏。

建议涉及文件至少包括 `crates/opend-tools/src/internal.rs`，必要时可以新增专门的 mutation commit 辅助模块。若后续支持 undo / rollback，可顺带为原子提交保留备份点或恢复点。

### P0-2：补齐命令超时后的进程树清理机制

实现状态（2026-05-12）：已完成核心闭环。`run_command` 已改为 spawn + cancellable wait，超时和取消都会进入统一回收路径；Windows 使用 `taskkill /T /F` 清理进程树，Unix 使用独立 process group 并执行 TERM/KILL。Tool result 现在区分 timeout/cancelled/普通失败，并在 `command.stderr`、`error`、`metadata.timeout_secs`、`metadata.error_kind` 中保留可诊断信息。新增测试覆盖超时命令返回 `timed_out=true` 且包含进程树清理证据。

当前 `run_command()` 已经做了 `kill_on_drop(true)` 与 `tokio::time::timeout()`，这是正确的第一步，但还不足以保证 shell 命令或其子进程树在超时后被完全清理。对于通过 shell 启动的复合命令、构建工具拉起的后台子进程、测试进程孵化的 watcher 等情况，仅依赖 child handle drop 并不能确保所有后代进程退出。

需要将“命令执行”升级为带平台适配的受控进程管理。在 Windows 上应考虑使用 Job Object 或等价的进程组手段，确保超时或取消时整棵进程树都能被终止。在 Unix 类环境上应基于 process group / session 建立统一 kill 策略。系统要能够区分“命令返回失败”和“命令被 runtime 超时终止”，并保证后者在资源层面真正结束。

验收标准应包括：第一，超时命令不会残留子进程；第二，命令超时后文件锁、端口、CPU 占用等资源被释放；第三，runtime event 与 tool result 中能够区分普通失败和 timeout kill；第四，取消 run 与 timeout 终止在进程回收行为上保持一致。

建议改造位置主要在 `crates/opend-tools/src/internal.rs` 的 `run_command()`，如有必要，可抽离独立的 command executor 层，为不同平台实现统一抽象。

### P0-3：把 checkpoint 真正接入 agent 执行主链路

实现状态（2026-05-12）：已完成主链路接入与恢复闭环。`SessionStore` 暴露 runtime checkpoint 接口，JSON / SQLite session store 都能保存并恢复 `runtime_state`；`ConfiguredSessionStore` 会把 runtime checkpoint 同步到底层 store 并返回 checkpoint id。`opend-core` 在进入或恢复 CodeStepRunner、mutation 后、verify 前后、模型超时、取消、权限阻断、run 完成后自动创建 checkpoint 并发送 `checkpoint_created` runtime event。恢复时 runtime 会从 `session.runtime_state.code_run` 重建 `CodeRunState`、注入恢复上下文，并按恢复后的 stage 继续执行。新增 session/core 测试覆盖结构化 runtime state 持久化、SQLite 恢复、checkpoint 恢复后的 stage contract 与事件投递。

当前 `opend-session` 已经有较完整的 checkpoint 存储能力，但 `opend-core` 的主 run loop 没有真正把每轮关键状态落到 checkpoint 上。现状更像“有 checkpoint 子系统，但 run-time 并不依赖它”。这会导致中断恢复时主要依赖会话消息历史，而不是明确的结构化执行状态。

需要把 checkpoint 接到真实运行过程里。至少在以下节点自动落 checkpoint：进入代码任务分阶段执行后；每次成功 mutation 后；每次 verify 前后；模型流超时或取消前；权限决策造成 blocked 前；run 正常完成时。checkpoint 内容不应只保存消息历史，还应包括 `CodeRunState`、当前 stage、已记录 evidence、已变更文件列表、最近验证结果、剩余 budget、最近一次部分模型输出、最近 blocker 等。

验收标准应包括：第一，中断后可以从 checkpoint 恢复到最近阶段，而不是仅让模型重新阅读历史；第二，恢复后不会重复执行已经落盘完成的 mutation；第三，恢复后 verify / continue 行为与中断前状态一致；第四，checkpoint 与 event log 能够互相对照。

建议主要改造 `crates/opend-core/src/internal.rs` 与 `crates/opend-session/src/lib.rs` 的集成方式。如果现有 session trait 没暴露 checkpoint 操作，需要新增 runtime 可调用的抽象接口。

### P0-4：把 CodeStepRunner 从“状态记录”升级为“硬性执行协议”

实现状态（2026-05-12）：已完成首轮硬约束。runtime 现在按当前 stage 在工具执行前校验工具类型：inspect 阶段拒绝写入，verify 阶段只允许验证命令，terminal 阶段拒绝继续调用工具；违规不会进入真实工具执行或 hook 执行，会记录 `stage_contract_violation` blocker 并进入 blocked。最终响应前会调用 `final_decision`，代码任务必须具备 file change evidence 与 verify evidence，缺失时先强制模型继续调用允许的工具，重复缺失则失败。verify 失败会按 `FailedNeedRepair` / `FailedWithBlocker` 进入不同预算和终止路径。新增测试覆盖 stage contract、checkpoint runtime state、hook 阻断与验证证据闭环。

当前 `crates/opend-core/src/code_step_runner.rs` 设计了比较完整的状态机与预算结构，但在 runtime 中的真实推进逻辑仍较轻量，`advance_code_step_state_after_tool()` 主要依据“是否有 file change / 是否有 command output”来推下一阶段。这个状态机更像辅助观测，而不是严格约束 agent 行为的执行器。

后续应把 CodeStepRunner 升级为真正的 stage contract。inspect 阶段只允许读取与定位类工具；edit 阶段只允许 mutation 类工具；verify 阶段只允许验证类工具；summarize/continue 阶段由 runtime 基于 evidence 与 budget 决定是否允许继续。verify 失败时应明确区分 `FailedNeedRepair`、`FailedWithBlocker`、`PartialVerified` 三种结果，并由 runtime 决定是回到 inspect/edit，还是终止为 blocked。阶段预算、verify retry 次数、continuation 次数不应仅记录在 state 中，而应被真正执行。

验收标准应包括：第一，模型无法绕过 stage contract 随意跨阶段执行；第二，代码任务完成必须满足 file change evidence 与 verify evidence；第三，verify 失败后的 repair loop 次数受预算严格限制；第四，阶段转移在日志与 event 中可观测且可解释。

建议改造重点在 `crates/opend-core/src/code_step_runner.rs` 与 `crates/opend-core/src/internal.rs` 的集成逻辑。

## 三、P1 整改项：显著提升可靠性与可运维性

### P1-1：建立统一的 timeout / deadline / budget 体系

实现状态（2026-05-12）：部分完成。命令 timeout/cancel、模型 timeout、stage budget 已在 runtime checkpoint、tool result metadata 和 CodeStepRunner 状态中形成同一条诊断链；但尚未抽出独立的全局 deadline 结构，也未统一 run/阶段/工具/模型四层预算的数据类型。后续如果继续深化，应在不改变现有协议的前提下提炼共享 budget envelope。

当前系统已经有 model provider timeout、stream chunk timeout、tool command timeout，以及 code step runner 中的 stage budget，但这些机制并没有被统一组织成分层 deadline 模型。后续应明确四层预算：整次 run 预算、阶段预算、单个工具预算、模型流预算。四层预算之间需要有清晰优先级，且 timeout 原因要结构化写入事件与 checkpoint。

建议新增统一的 execution budget 结构，由 runtime 在 run 开始时初始化，并在阶段推进、工具执行、模型调用时分别消耗与检查。最终 UI 或日志应能回答“这次任务为什么停了，是模型超时、命令超时、阶段预算耗尽，还是总运行预算耗尽”。

### P1-2：实现结构化错误分类与恢复策略

实现状态（2026-05-12）：已完成工具层首轮分类。内置工具失败现在会在 `ToolResult.metadata.error_kind` 中输出稳定类别，包括 `timeout`、`cancelled`、`path_policy`、`mutation_conflict`、`binary_file`、`non_utf8_text`、`file_too_large`、`not_found`、`command_denied`、`invalid_input` 等。runtime 已把这些结果纳入 CodeStepRunner blocker/verification 逻辑；更细的编译错误、测试失败、外部依赖缺失分类可在后续按命令输出解析继续扩展。

当前失败后的主要恢复方式仍是把错误文本喂给模型继续尝试，或在完全相同失败重复过多时中止。工业系统通常会对错误进行结构化分类，例如路径错误、权限拒绝、命令不存在、命令超时、编译失败、测试失败、模型中断、上下文不一致、文件 hash 冲突、外部依赖缺失等。不同错误应映射到不同恢复动作。

建议在 runtime 与 tools 层引入统一 error taxonomy，并让 tool result / event payload / checkpoint 都带上错误类别。这样后续无论是 agent 自恢复、UI 解释、统计报表还是策略调优，都会清晰得多。

### P1-3：补齐 Hook 机制，把 pre_tool_call / post_tool_call 真正接入执行管线

实现状态（2026-05-12）：已完成主链路接线。`RuntimeConfig` 增加 hook 配置，CLI/Desktop 从共享 app config 注入。runtime 在每个工具调用前后执行 `pre_tool_call` / `post_tool_call` hook，并在最终回复前后执行 `pre_response` / `post_response` hook；hook 以受控 `run_command` 工具调用形式运行，带 10 秒超时、runtime event、RunActivity 和 `OPEND_HOOK_*` 环境 payload，payload 会先做 secret redaction。`pre_tool_call` 失败会阻断原工具，`pre_response` 失败会阻断最终回复，`post_tool_call` 失败会写入原工具结果 metadata/error 供审计。新增测试覆盖 pre hook 失败阻断与成功放行、response hook 阻断、post response 执行和 payload 脱敏。

配置层已经存在 hook 配置，但当前主链路里没有看到明确接线。后续应将 hook 作为正式执行拦截层接入 runtime，至少支持以下用途：工具执行前安全审查、secret/path 检查、命令规范校验、工具执行后格式化或验证、统一审计日志、外部治理系统回调。

工业上 hook 不是附属功能，而是组织级治理的重要入口。实现时要考虑 hook 自身的超时、失败策略、是否可阻断主执行、以及 hook 的可观测性。

### P1-4：引入语义级进展检测，而不只检测相同调用循环

实现状态（2026-05-12）：已完成基础 heuristics。runtime 现在按结构化进展标记检测连续无语义进展轮次，标记包含成功 file changes、CodeStepRunner 文件变更、验证结果和工具证据；连续多轮没有新增结构化证据时会发出 runtime error 并停止，避免不同 read/search 调用形成空转。后续可继续把 failing tests 数量、blocker 收敛程度纳入更细粒度判断。

当前 runtime 已能检测完全相同参数的失败工具调用，以及连续相同 write/execute 调用，这很好，但仍不足以覆盖“不同调用但本质无进展”的空转情况。后续应增加 progress heuristics，例如最近 N 轮是否产生新 file_change，是否有新增 verify evidence，是否减少 failing tests，是否从 blocker 中恢复，是否只是不同 grep/query 间抖动。

一旦识别到语义无进展，应触发更强的收束策略，例如要求模型先总结 blocker、缩小目标、请求用户确认或终止 run，而不是继续浪费 token 和时间。

### P1-5：增强文本文件边界与编码处理

实现状态（2026-05-12）：已完成基础边界。`read_file` 与 mutation 准备阶段不再直接把所有目标当作 UTF-8 文本；二进制内容会返回 `binary_file`，非 UTF-8 文本会返回 `non_utf8_text`，超大文件仍要求行范围读取。该策略避免默认对二进制或编码不明确文件执行 edit/patch。

当前 mutation pipeline 主要以文本读写为中心，后续应更明确地区分 text 与 binary，并对非 UTF-8、超大文件、CRLF/LF 差异、权限受限文件、软链接目标等情况给出一致策略。至少应做到：默认拒绝对二进制文件做 edit/patch；对编码不明确文本给出明确错误；对大文件修改要求更窄范围的 patch / chunked edit。

## 四、P2 整改项：继续对齐成熟工业 coding agent 能力

### P2-1：增加自动验证策略选择器

实现状态（2026-05-12）：已完成最小可用入口。`CodeStepRunner` 增加基于 changed paths 的验证命令建议器，Rust crate 路径优先建议 affected crate 的 `cargo test/check`，桌面前端路径建议 `npm run test/build --prefix apps/desktop-ui`，文档变更给出轻量提示；runtime 在代码任务缺少 verify evidence 时把建议注入继续提示。后续可继续替换 `<affected-crate>` 为真实 crate 名并接入更完整的 affected-file 分析。

当前 verify 更多依赖模型自己选择命令。后续可以引入基于仓库结构和变更范围的验证选择器。例如 Rust 项目优先按 crate 维度测试，前端项目优先按 package 或 affected files 维度运行 test/lint/typecheck，修改纯文档则跳过重验证。这个能力可以大幅减少验证成本，提高成功率。

### P2-2：增强代码任务上下文装配策略

当前上下文裁剪偏会话中心。后续应让代码任务上下文更多围绕“目标文件、相关文件、最近 diff、最近失败验证、当前 blocker、计划中的下一步”来装配。这样恢复和续跑会更稳，也更接近成熟 coding agent 的状态驱动模式。

实现状态（2026-05-12）：部分完成。上下文装配现在会读取 `session.runtime_state.code_run`，向模型注入当前代码任务 runtime 状态，包括 stage、status、已完成阶段数、证据数、最近变更文件、最近验证结果、最新 blocker、剩余 continuation budget 与上次部分输出。该能力已经覆盖 checkpoint 恢复和续跑的关键上下文，但尚未扩展到目标文件依赖图、最近 diff 摘要和 affected-file 级上下文排序。

测试覆盖：已新增 core 单元测试覆盖 code-task runtime state context message 的注入内容。

### P2-3：把权限策略、危险命令模式、敏感路径规则完全配置化

当前系统已经有一部分 denied command 配置，但仍有不少危险模式写死在代码里。建议最终把命令分类、危险路径、敏感文件规则、外部工具危险标记、自动允许 / 自动拒绝规则都收敛到配置层或策略层，以便不同团队、不同项目、不同环境灵活治理。

实现状态（2026-05-12）：部分完成。`opend-config` 已成为默认 denied command patterns 的共享来源，Windows 侧危险命令模式已并入共享默认 deny 列表；`opend-app` 统一构造 `RuntimeConfig`，CLI/Desktop 通过共享 app runtime config 注入 denied command patterns；`opend-core` 的权限分类和 `opend-tools` 的命令执行默认策略都消费同一来源。敏感路径规则、tool ignore patterns、always-skip directories 和外部工具危险标记尚未在本轮完全收敛到同一个策略对象，仍是后续工作。

测试覆盖：已新增 core 回归测试覆盖 runtime denied command patterns 对权限分类的影响；相关 crates 已通过 `cargo check`，工具层命令 deny 行为继续由 `opend-tools` 既有测试覆盖。

剩余问题：仍需把敏感路径、ignore/skip 规则、外部工具危险标记和更细粒度的团队策略分层继续收敛，避免后续再次出现多层默认值分叉。

### P2-4：增加统一的 run diagnostics 输出

成熟系统需要一眼回答以下问题：当前在哪个 stage；最后一次成功变更是什么；最近一次 verify 结果是什么；当前 blocker 是什么；还剩多少 budget；为什么会被中断；从哪一个 checkpoint 可以恢复。建议沉淀统一的 diagnostics 结构，供 UI、CLI、日志、恢复器共同使用。

实现状态（2026-05-12）：部分完成。`RunDiagnostics` 结构已进入共享协议层，`RunActivityPayload` 可携带 typed diagnostics；`opend-core` 会在 CodeStepRunner activity、runtime checkpoint activity 和 continuation timeout activity 中输出 stage、status、final outcome、recoverable、evidence/file change/test/blocker counts、continuation budget 与原因列表。Desktop UI 的 runtime projection 已优先使用 typed diagnostics，并保留原字符串解析回退。CLI 的专门 diagnostics 展示、完整 timeline/run view 收敛和 resume checkpoint 指针仍未完全完成。

测试覆盖：已新增 protocol golden 测试覆盖无 diagnostics 的兼容反序列化和携带 diagnostics 的序列化；core 测试覆盖 CodeStepRunner diagnostics；desktop-ui runtime projection 测试已覆盖 typed diagnostics 消费。

剩余问题：还需要把 CLI 输出、完整 UI run view/timeline 和恢复入口统一到同一 typed diagnostics 结构上，并补齐 resume checkpoint id 等直接可操作字段。

## 五、建议的实施顺序

如果要按风险收益比推进，建议第一阶段只做四件事：第一，把文件 mutation 改成原子提交；第二，把命令超时后的进程树清理做实；第三，把 checkpoint 接入主执行链路；第四，把 CodeStepRunner 的阶段约束从软状态升级为硬协议。完成这四项后，系统的稳定性会有质变。

第二阶段建议补统一 budget/error taxonomy/hook 接线/语义进展检测。第三阶段再做验证选择器、上下文增强、策略配置化和 run diagnostics。这种顺序能保证系统先“稳”，再“强”，最后再“好用”。

## 六、建议的开发任务拆分

后续正式开发时，可以按以下工作包拆解。

第一个工作包是“mutation transaction layer”，目标是重构 `opend-tools` 中的写入协议，产出原子提交、冲突检测和失败恢复基础能力。第二个工作包是“command execution hardening”，目标是替换当前轻量超时控制为平台感知的受控进程执行器。第三个工作包是“runtime checkpoint integration”，目标是让 `opend-core` 与 `opend-session` 建立结构化恢复闭环。第四个工作包是“code step runner enforcement”，目标是让代码任务真正由 stage contract 驱动。第五个工作包是“policy & observability hardening”，覆盖 hooks、错误分类、progress heuristics、diagnostics 等增强项。

## 七、文档使用方式

本文件应作为后续开发的基线文档使用。建议之后每完成一个整改项，就在对应章节下追加“实现状态、涉及 PR、测试覆盖、剩余问题”。如果要进一步进入设计阶段，下一步可以基于本文档输出一版更细的《实施设计说明》，逐项明确数据结构、模块边界、事件协议、回滚策略与测试计划。
