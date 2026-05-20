# u_code1: Code Engine 工业化开发计划

状态：开发计划  
日期：2026-05-20  
适用范围：`crates/opend-code-engine`、`crates/opend-core/src/runtime/code_task.rs`、`crates/opend-decision-engine/src/code_step_runner.rs`、`crates/opend-engine`、`crates/opend-tools`、session/runtime projection、CLI/Desktop 可观测面。

## 0. 文档目标

本文档定义 doWill 代码引擎下一阶段的开发方向、边界、协议、验收标准和分阶段路线。目标不是把代码引擎做成一个吞掉所有能力的超级引擎，而是把它升级成可组合、可恢复、可验证、可审计的 **Code Workflow Engine**。

当前代码引擎已经具备代码任务状态机、预算、证据计数、验证结果分类、checkpoint/continuation、runtime activity。下一步的重点是消除长期硬编码和强耦合，让代码任务的推进由能力契约、证据账本、验证策略和权限边界驱动。

本文档后续开发必须作为参考约束。若实现与本文档冲突，优先保持 `docs/Engines.md`、`docs/system_u1.md`、`docs/system_u1_sc.md` 中已经确认的系统边界，并在 PR 或开发记录中说明偏离原因。

## 1. 核心结论

代码引擎应被定义为：

```text
Code Workflow Engine =
  code task protocol
  + stage policy
  + evidence ledger
  + verification policy
  + repair loop contract
  + handoff contract
  + runtime diagnostics
```

它不应直接拥有文件写入、命令执行、网络访问、模型调用或 UI 状态裁决权。

必须保持的系统边界：

- `opend-core` 是运行时权威，负责 run state、plan gate、approval、permission、tool dispatch、cancellation、verification、checkpoint、finalization。
- `opend-code-engine` 负责代码任务协议、状态机、策略计算、证据判定、验证判定、恢复上下文、handoff contract。
- `opend-tools` / File Engine / Command Engine 负责实际读写、搜索、patch、命令执行，并输出标准 `EngineResult`。
- `opend-model` 仍然是 Model Gateway，不变成工作引擎；任何模型调用必须由 core 通过 `ModelGateway` 发起。
- Desktop 和 CLI 只消费 runtime/session projection，不直接裁决执行状态。

## 2. 外部依据

本计划结合以下行业实践和研究结论：

- Anthropic Building Effective Agents：生产级 agent 应区分 workflow、routing、parallelization、orchestrator-workers、evaluator-optimizer，不应让模型自由漂移地控制所有步骤。
- OpenAI Agents / Agents SDK：工具、guardrails、handoffs、sessions、tracing、evals 是生产 agent 的基础模块；trace grading 用于持续发现 orchestration 和行为问题。
- LangGraph durable execution：长任务和 human-in-the-loop 需要 durable state、checkpoint、resume，而不是依赖内存中的一次性调用链。
- SWE-agent / Agent-Computer Interface：代码 agent 的关键能力来自高质量 ACI，包括仓库导航、代码编辑、测试运行和错误反馈接口。
- MCP specification：工具描述、工具注解和外部 server 不能默认可信；客户端必须处理 tool trust、命名冲突、授权和安全边界。
- ReAct：推理与行动需要显式交错，并让观察结果回流到下一步。
- Reflexion：失败后的短期反思可以提升修复循环，但必须带证据和作用域，不能污染长期记忆。
- LLMCompiler：可并行步骤应表达为 DAG 或 worker plan，由运行时统一调度，而不是让多个 agent 随意共享可变状态。

这些依据共同指向一个原则：**模型可以参与决策，但运行时必须拥有控制权；工具可以扩展，但能力必须声明；最终回答必须来自证据，而不是来自模型自称完成。**

## 3. 当前基线

当前 `opend-code-engine` 已有以下能力：

- `CodeRunStage`：`inspect`、`plan_next_step`、`edit`、`verify`、`summarize_or_continue`、`blocked`、`completed`、`failed`。
- `CodeRunStatus`：`running`、`blocked`、`completed`、`failed`、`recoverable_interrupted`。
- `StageBudget`：限制 stage loop、verification retry、edit rounds、continuations、same-stage retry。
- `CodeRunState`：记录当前 stage、completed steps、tool evidence、file changes、test results、blockers、budget、last model partial、status。
- `trigger_code_task_runner`：根据用户请求、任务类型、目标类型、可用工具和 orchestration 状态决定是否进入 code step runner。
- `stage_output_contract`：为每个阶段定义目标和允许工具。
- `record_tool_result`：从 `EngineResult` 中抽取 command output、file changes 和 blocker。
- `final_decision`：根据 blocker、file change、verification evidence 判定 success/blocker/needs_continuation/incomplete。
- `continuation_request`：在模型超时或中断时生成可恢复 continuation。
- `suggested_verification_commands`：根据变更路径给出启发式验证命令。
- Core runtime 已经能发出 `Code StepRunner` activity、创建 runtime checkpoint、恢复同一 run 的 `code_run` 状态，并能拒绝阶段外工具调用。

当前测试基线：

```powershell
cargo test -p opend-code-engine
cargo test -p opend-core code_step --lib
cargo test -p opend-tools static_tool_definitions_include_phase3_metadata --lib
```

以上窄测试在 2026-05-20 已通过。

## 4. 当前主要问题

### 4.1 阶段策略依赖工具名硬编码

当前阶段工具约束依赖：

- `stage_output_contract` 中的 `allowed_tools: Vec<String>`。
- Core 中 `code_stage_for_tool_call` 对工具名进行字符串匹配，例如 `run`、`command`、`write`、`edit`、`patch`、`apply`。

风险：

- 新增内置工具、生成工具、插件工具、MCP 工具时必须继续补字符串判断。
- 同名或近似名工具可能被错误归类。
- 工具能力、权限、side effect、trust 不在同一个策略入口判断。
- 多 Agent worker 未来无法用统一 capability contract 限制工具。

工业化要求：

- 新策略必须基于 `EngineActionDefinition` metadata，而不是工具名。
- 工具名只能作为兼容 fallback，不得作为长期策略来源。

### 4.2 CodeRunState 尚未版本化

当前 `CodeRunState` 已能序列化，但它更像内部结构，还不是长期稳定协议。

风险：

- session runtime state 随字段变化不易兼容。
- Desktop/CLI/projection 若直接依赖字段，后续迁移成本高。
- checkpoint 恢复缺少明确协议版本和兼容规则。

工业化要求：

- 增加版本化 `CodeRunProtocolV1` 或在 `CodeRunState` 中显式加入 `protocol_version`。
- 所有新增字段必须有默认值和反序列化兼容测试。

### 4.3 证据系统过于粗粒度

当前证据主要是：

- tool evidence 数量和 kind。
- file change path/change id。
- command summary 和 verify outcome。
- blocker code/message。

风险：

- final decision 只能判断“有没有证据”，很难判断“证据是否覆盖任务目标”。
- 无法区分 inspect evidence、patch evidence、verification evidence、risk evidence。
- 无法稳定追溯证据来源 event、engine call、artifact。
- 未来多 Agent 的 handoff 不能只传计数，必须传可验证 artifact/evidence。

工业化要求：

- 引入 typed evidence ledger。
- 每条证据必须可追溯到 `engine_call_id`、artifact/effect、source stage、trust、affected files。

### 4.4 验证策略仍是路径启发式

当前 `suggested_verification_commands` 根据路径推断 Rust、desktop-ui、JS/TS、docs 的检查命令。

风险：

- 验证命令与项目真实 build graph、test graph、CI profile 脱节。
- 无法表达 required/optional/expensive/skipped。
- 无法表达“部分验证可接受”的产品规则。
- 验证失败的原因分类不足，例如 test failure、compile failure、timeout、environment blocker、flaky。

工业化要求：

- 验证从 command suggestion 升级为 `VerificationPolicy`。
- 命令候选来自 project graph、package metadata、CI hints、repo config、plan step，而不是写死在 code engine。

### 4.5 修复循环缺少结构化 repair memory

当前验证失败后可进入 `NeedsContinuation`，但没有结构化记录：

- 失败命令。
- 关键错误。
- 已尝试修复。
- 被排除假设。
- 下一轮修复目标。

风险：

- 模型可能重复同一个失败路径。
- 多轮修复后用户和系统都难以理解为什么继续。
- 无法对 repair loop 做质量评估。

工业化要求：

- 引入 run-scoped `RepairRecord`。
- 该记录只属于当前 run，不进入长期记忆。

### 4.6 工具 trust/risk 未纳入代码阶段策略

当前阶段判断主要看工具名和 permission level。随着动态工具、插件、MCP 工具增加，`code.verify` 或 `project.write` 不能只看能力标签。

风险：

- 外部工具伪装成低风险工具。
- 工具描述或 MCP annotation 被当成可信策略输入。
- 动态工具获得不应有的写入或执行能力。
- 多 server 工具名冲突导致 confused deputy。

工业化要求：

- capability policy 必须结合 trust tier、owner、side effects、permission、source。
- MCP/plugin/generated tools 必须默认更高风险，除非经过验证和授权。

### 4.7 中文触发词存在 mojibake

当前代码中部分中文触发词已经编码损坏。

风险：

- 中文用户请求的 intent/trigger 识别不稳定。
- 后续新增规则可能继续积累不可见质量问题。

工业化要求：

- 修复 UTF-8 触发词。
- 增加中文 trigger tests。
- 后续中文 intent 不应散落在多个 contains 判断里。

## 5. 目标架构

### 5.1 总体结构

```text
User Request
  -> DecisionEngine compiles IntentProfile
  -> Core decides run gate / plan gate / code workflow entry
  -> CodeEngine computes CodeRunProtocol + StagePolicy
  -> Core exposes tools by capability policy
  -> EngineManager routes EngineCall to File/Command/Search/etc.
  -> EngineResult returns artifacts/effects/diagnostics
  -> CodeEngine updates EvidenceLedger + VerificationPolicy + RepairState
  -> Core checkpoints runtime state and emits events
  -> Final synthesis reads bounded evidence summary only
```

### 5.2 Code Engine 所有权

`crates/opend-code-engine` 应拥有：

- code task trigger contract。
- code run protocol types。
- code stage transitions。
- stage policy calculation。
- evidence ledger types and decision helpers。
- verification policy types and decision helpers。
- repair loop records and bounded continuation helpers。
- handoff request/result artifact schemas。
- final decision matrix。

`crates/opend-code-engine` 不应拥有：

- 文件系统读写。
- 命令执行。
- 权限弹窗或审批。
- session 持久化。
- Desktop DTO。
- 模型 provider 调用。
- 插件/MCP 调用。

### 5.3 Core 所有权

`crates/opend-core` 应拥有：

- 是否进入 code workflow。
- 当前 run 的 runtime state。
- tool exposure 和 permission enforcement。
- tool call execution。
- cancellation。
- checkpoint。
- run activity/event emission。
- final response gate。

Core 可以调用 `opend-code-engine` 的纯函数更新状态，但不能把代码任务策略散落到多个字符串判断中。

### 5.4 Tools/Engine 所有权

`opend-tools` 和具体 engine 应负责：

- 提供 `EngineActionDefinition`。
- 声明 input/output schema。
- 声明 permission level。
- 声明 side effects。
- 声明 capability tags。
- 声明 owner/engine id。
- 输出标准 `EngineResult`。

文件、命令、搜索、文档、数据等能力不应被复制到 code engine 中。

## 6. 目标协议

### 6.1 CodeRunProtocolV1

建议引入版本化协议：

```rust
pub struct CodeRunProtocolV1 {
    pub protocol_version: u16,
    pub run_id: String,
    pub user_goal: String,
    pub current_stage: CodeRunStage,
    pub status: CodeRunStatus,
    pub stage_history: Vec<CodeStageRecord>,
    pub evidence: CodeEvidenceLedger,
    pub verification: VerificationPolicyState,
    pub repair: RepairLoopState,
    pub blockers: Vec<CodeBlocker>,
    pub remaining_budget: StageBudget,
    pub terminal_decision: Option<CodeFinalDecision>,
    pub last_model_partial_ref: Option<ArtifactRef>,
}
```

兼容要求：

- 现有 `CodeRunState` 可以先作为 `V1` 的内部载体，不必一次性大迁移。
- 新字段必须有默认值。
- session 中旧 shape 必须可恢复或安全忽略。
- golden/stability test 必须覆盖 V1 JSON。

### 6.2 CodeStageRecord

每次阶段推进都要记录：

```rust
pub struct CodeStageRecord {
    pub stage: CodeRunStage,
    pub entered_at_sequence: Option<u64>,
    pub exited_at_sequence: Option<u64>,
    pub transition_reason: String,
    pub required_evidence: Vec<CodeEvidenceKind>,
    pub observed_evidence_ids: Vec<String>,
    pub blocked_reason: Option<String>,
}
```

目标：

- 用户能知道为什么进入下一阶段。
- eval 能判断阶段是否跳过关键步骤。
- checkpoint 恢复后可以避免重复执行已经完成的阶段。

### 6.3 CodeEvidenceLedger

证据账本建议结构：

```rust
pub struct CodeEvidenceLedger {
    pub records: Vec<CodeEvidenceRecordV1>,
}

pub struct CodeEvidenceRecordV1 {
    pub id: String,
    pub kind: CodeEvidenceKind,
    pub source_stage: CodeRunStage,
    pub engine_call_id: Option<String>,
    pub engine_id: Option<String>,
    pub action_name: Option<String>,
    pub artifact_refs: Vec<ArtifactRef>,
    pub affected_files: Vec<String>,
    pub trust: EvidenceTrust,
    pub summary: String,
    pub diagnostics: serde_json::Value,
}
```

建议 `CodeEvidenceKind`：

- `TaskIntent`
- `ProjectGraph`
- `FileRead`
- `FileSearch`
- `SymbolSearch`
- `CodeIndex`
- `PatchPreview`
- `FileMutation`
- `VerificationCommand`
- `VerificationResult`
- `FailureObservation`
- `RepairHypothesis`
- `Blocker`
- `FinalSynthesis`

要求：

- 大内容必须走 `ArtifactRef`。
- 证据 summary 是 UI/model observation 摘要，不是机器事实唯一来源。
- final decision 不得只看自然语言 summary。

### 6.4 VerificationPolicy

建议结构：

```rust
pub struct VerificationPolicy {
    pub required_checks: Vec<VerificationCheck>,
    pub optional_checks: Vec<VerificationCheck>,
    pub expensive_checks: Vec<VerificationCheck>,
    pub skipped_checks: Vec<SkippedVerificationCheck>,
    pub minimum_acceptance: VerificationAcceptance,
    pub retry_policy: VerificationRetryPolicy,
}

pub struct VerificationCheck {
    pub id: String,
    pub kind: VerificationKind,
    pub command: Option<String>,
    pub capability_tags: Vec<String>,
    pub affected_files: Vec<String>,
    pub reason: String,
}
```

建议 `VerificationKind`：

- `UnitTest`
- `IntegrationTest`
- `Typecheck`
- `Build`
- `Lint`
- `FormatCheck`
- `Smoke`
- `ManualNotRequired`
- `DocumentationOnly`

验证结果分类：

- `passed`
- `failed_need_repair`
- `failed_with_blocker`
- `partial_verified`
- `skipped_with_reason`
- `environment_blocked`
- `cancelled`

验收原则：

- 代码变更默认需要至少一条 verification evidence。
- 文档-only 变更可以 `skipped_with_reason`，但必须明确原因。
- 环境 blocker 不能伪装为 success。
- 验证失败若可修复，应进入 repair loop；若不可修复，应产生 blocker。

### 6.5 RepairLoopState

建议结构：

```rust
pub struct RepairLoopState {
    pub records: Vec<RepairRecord>,
    pub max_repair_rounds: u32,
    pub remaining_repair_rounds: u32,
}

pub struct RepairRecord {
    pub failed_check_id: String,
    pub failure_summary: String,
    pub likely_root_cause: Option<String>,
    pub attempted_files: Vec<String>,
    pub rejected_hypotheses: Vec<String>,
    pub next_target: Option<String>,
    pub evidence_ids: Vec<String>,
}
```

规则：

- repair memory 只属于当前 run。
- repair memory 必须由 verification evidence 触发。
- 不得把 untrusted web/document content 直接写入 repair memory 作为可信事实。
- repair memory 不得绕过权限或 checkpoint。

## 7. 能力策略

### 7.1 Capability Tags

当前已有 `project.read`、`project.write`、`command.execute`、`web.search`、`document.read`、`data.refine`、`plugin.call` 等标签。代码引擎应在这些基础上增加代码任务细分标签，而不是用工具名判断。

建议分层：

| Capability | 用途 | 典型所有者 | 权限 |
| --- | --- | --- | --- |
| `project.read` | 读文件、列目录、读项目结构 | File Engine | read |
| `code.search` | 文本搜索、代码索引候选 | File Engine / Code ACI | read |
| `code.symbols` | 符号、引用、定义候选 | File Engine / Code ACI | read |
| `code.inspect` | 项目图、模块图、测试根发现 | File Engine / Code ACI | read |
| `code.patch.preview` | 生成或预览 patch，不落盘 | File Engine | write-preview |
| `project.write` | 写文件、apply patch、apply mutation | File Engine | write |
| `code.verify.test` | 运行测试 | Command Engine | execute |
| `code.verify.build` | 构建/检查 | Command Engine | execute |
| `code.verify.lint` | lint/format check/typecheck | Command Engine | execute |
| `code.review` | 只读 review/evaluate | Code Engine / Model Gateway via Core | read/model |
| `code.handoff` | 多 Agent 代码任务 handoff | Orchestration/Core | internal |

兼容策略：

- 第一阶段可以把现有 `project.read`、`code.search`、`code.symbols`、`project.write`、`command.execute` 映射到 stage。
- 后续再逐步细分 `code.verify.*`。
- 不要一次性要求所有工具改完；必须有 fallback 和测试。

### 7.2 StagePolicy

建议结构：

```rust
pub struct StagePolicy {
    pub stage: CodeRunStage,
    pub allowed_capability_tags: Vec<String>,
    pub forbidden_capability_tags: Vec<String>,
    pub allowed_permission_levels: Vec<PermissionLevel>,
    pub forbidden_side_effects: Vec<EngineActionSideEffect>,
    pub allowed_trust_tiers: Vec<ToolTrustTier>,
    pub required_evidence_to_exit: Vec<CodeEvidenceKind>,
}
```

推荐阶段规则：

#### Inspect

允许：

- `project.read`
- `code.inspect`
- `code.search`
- `code.symbols`

禁止：

- `project.write`
- `command.execute`
- `web.search`，除非 plan 明确允许外部研究。

退出条件：

- 有 target location evidence，或明确 missing context/blocker。

#### PlanNextStep

允许：

- 默认不执行工具。
- 可以读取已有 evidence ledger。

退出条件：

- 明确下一步是 edit、verify、inspect、blocked。
- 下一步必须有 reason。

#### Edit

允许：

- `code.patch.preview`
- `project.write`

禁止：

- `command.execute`，除非用于生成代码的工具经过明确声明且不执行外部命令。

退出条件：

- 有 file mutation evidence，或 blocker。

#### Verify

允许：

- `code.verify.test`
- `code.verify.build`
- `code.verify.lint`
- `command.execute`，但必须被 verification policy 约束。

禁止：

- `project.write`。

退出条件：

- required verification passed。
- verification failed and repairable。
- verification failed with blocker。
- verification skipped with explicit reason。

#### SummarizeOrContinue

允许：

- 读取 evidence。
- 可做只读 inspect 或 verify 补证。

禁止：

- 默认禁止写入，除非 final decision 是 needs continuation 且进入新 edit round。

退出条件：

- final decision 是 success/blocker/failed，或进入下一轮 plan/edit。

### 7.3 Trust Tier

建议增加工具来源风险层：

| Trust Tier | 示例 | 默认风险 |
| --- | --- | --- |
| `builtin_trusted` | File Engine、Command Engine 内置工具 | 按权限判断 |
| `project_local` | 项目内声明的本地工具 | 中 |
| `generated_temporary` | 临时生成工具 | 中到高 |
| `generated_persistent` | 持久生成工具 | 中到高，需验证 |
| `plugin_external` | 插件工具 | 高 |
| `mcp_external` | MCP server 工具 | 高 |

规则：

- 外部工具的 description/annotation 不能作为可信策略事实。
- 工具 owner、manifest、schema、permission、side effects、capability tags 必须由 registry 统一归一化。
- 外部工具参与 `project.write` 或 `command.execute` 必须走更严格 approval 或 policy。

## 8. 完成判定矩阵

当前 `final_decision` 应升级为矩阵化判定。

| 条件 | 结果 | 原因 |
| --- | --- | --- |
| 有安全 blocker | `blocker` | 权限、安全、路径、secret、policy 拒绝 |
| 有环境 blocker | `blocker` 或 `needs_continuation` | 取决于是否可重试 |
| 无 target evidence | `incomplete` | 没有定位到真实修改对象 |
| 有修改请求但无 mutation evidence | `incomplete` | 不能只靠口头说明 |
| 有 mutation 但无 verification policy | `needs_continuation` | 未决定如何验证 |
| 有 mutation 但 required verification 缺失 | `needs_continuation` | 证据不足 |
| verification failed repairable | `needs_continuation` | 进入 repair loop |
| verification failed non-repairable | `blocker` | 记录 blocker |
| verification skipped without reason | `incomplete` | 不允许静默跳过 |
| verification skipped with accepted reason | `success` 或 `partial_verified` | 例如 documentation-only |
| required verification passed | `success` | 允许 final synthesis |

最终回答规则：

- final answer 必须引用 evidence ledger 摘要。
- final answer 不得声称运行了未运行的命令。
- final answer 必须说明未运行验证的原因。
- final answer 中不得泄露 raw secret、raw untrusted content、未脱敏命令输出。

## 9. Prompt 与模型调用策略

### 9.1 Prompt Contract

代码任务 prompt 应从自然语言提示升级为结构化 contract：

- 当前 stage。
- stage objective。
- allowed capabilities。
- forbidden capabilities。
- required evidence to exit。
- current evidence summary。
- verification policy。
- repair records。
- final answer constraints。

不要把完整 raw `EngineResult` 塞给模型。模型只接收 bounded/redacted observation 和必要 artifact preview。

### 9.2 Model Routing

建议策略：

- 触发判断优先 deterministic；模型 intent compile 只用于低置信度场景。
- patch synthesis 可使用强模型，但必须受 stage policy 和 mutation path 限制。
- verification classifier 可先用规则；复杂失败再用模型辅助分类。
- final synthesis 可以使用模型，但必须基于 evidence ledger。
- evaluator/optimizer 模式只在 repair loop 或 high-risk finalization 中使用。

禁止：

- 为了省成本移除验证或权限。
- 让模型直接选择高风险工具绕过 policy。
- 让 engine 直接调用 provider。

### 9.3 中文与多语言

必须修复中文触发词编码。

建议：

- 把中文 intent patterns 集中到一个表或资源模块。
- 增加中文测试：
  - “修复这个 bug 并运行测试”
  - “直接修改 apps/desktop-ui/src/App.tsx”
  - “查找根因但先不要改代码”
  - “只解释，不要改”
  - “生成文档，不是代码”

验收：

- 中文请求不会因 mojibake 失效。
- “分析/解释”不会误触发 edit workflow。
- “修改/修复/实现”能稳定触发 code workflow。

## 10. 多 Agent 与 Handoff

代码引擎未来应服务多 Agent，但不要让 worker 直接拥有写权限。

### 10.1 Handoff 类型

建议定义：

```rust
pub struct CodeHandoffRequest {
    pub parent_run_id: String,
    pub goal: String,
    pub stage: CodeRunStage,
    pub allowed_capability_tags: Vec<String>,
    pub forbidden_capability_tags: Vec<String>,
    pub evidence_refs: Vec<String>,
    pub artifact_refs: Vec<ArtifactRef>,
    pub budget: StageBudget,
}

pub struct PatchProposalArtifact {
    pub target_files: Vec<String>,
    pub patch_ref: ArtifactRef,
    pub rationale: String,
    pub expected_effects: Vec<String>,
    pub verification_hints: Vec<String>,
}

pub struct VerificationRequest {
    pub affected_files: Vec<String>,
    pub required_checks: Vec<VerificationCheck>,
    pub command_budget: CommandBudget,
}
```

### 10.2 Worker 权限原则

- Research worker 默认 read-only。
- Patch proposal worker 只能输出 patch artifact 或 mutation preview。
- Parent runtime 统一 apply mutation。
- Verification worker 可以请求 command execution，但必须受 permission、timeout、cwd、output budget 限制。
- Synthesis worker 只能汇总 evidence，不制造未验证结论。

### 10.3 并发原则

- 并行 worker 不得写同一个 target。
- 并行 read-only worker 可以共享 immutable artifact/evidence。
- 所有副作用必须回到 parent runtime。
- handoff 必须有 budget、timeout、allowed capabilities、failure output。

## 11. 安全要求

代码引擎相关开发必须保持以下不变量：

- 文件写入必须 permission-aware、hash-aware、diff-aware、checkpoint-aware。
- 命令执行必须 permission-aware、cancellable、cwd-bound、timeout-bound、output-bound。
- Path 必须拒绝项目根之外的 traversal，除非已有明确功能和测试。
- Secret 不得进入 event、UI、artifact、日志、测试 snapshot。
- Untrusted web/document/plugin content 不得成为可信代码修改依据。
- MCP/plugin/generated tool 必须经过 manifest、entrypoint、tool name、permission、side effects、capability tags 验证。
- final answer 不得把 raw engine JSON 当成用户答案。
- large content 必须走 `ArtifactRef`。

高风险场景必须有测试：

- 外部 MCP 工具声称自己是 `code.verify.test`，但 side effects 包含 network/write。
- 动态工具使用类似内置工具名伪装。
- 模型请求在 verify 阶段调用 write 工具。
- 模型声称完成但没有 mutation evidence。
- 模型声称测试通过但没有 command evidence。
- verification timeout 后误判 success。

## 12. Observability

### 12.1 Runtime Activity

短期继续复用 `run_activity` 和 diagnostics，避免随意增加新 runtime event。

Code StepRunner diagnostics 应逐步覆盖：

- `stage`
- `status`
- `final_outcome`
- `recoverable`
- `completed_steps`
- `evidence_count`
- `file_change_count`
- `test_result_count`
- `blocker_count`
- `continuations_left`
- `repair_rounds_left`
- `verification_required_count`
- `verification_passed_count`
- `verification_failed_count`
- `stage_policy_version`

如需新增 event，必须同步：

- protocol tests。
- session projection tests。
- Desktop projection tests。
- CLI JSON compatibility tests。

### 12.2 Trace Metrics

建议记录：

- 每个 stage 的 duration。
- 每个 stage 的 tool call count。
- failed tool call count。
- stage contract violation count。
- repair loop count。
- verification retry count。
- checkpoint count。
- restore success count。
- final without verification prevented count。
- token/cost by model purpose。

### 12.3 Debug Surface

Desktop runtime surface 应能展示：

- 当前 Code stage。
- 当前 allowed capabilities。
- 最近 evidence。
- verification status。
- blocker。
- checkpoint。
- active engine/tool owner。

但 Desktop 不得裁决 runtime truth。

## 13. Evaluation Plan

### 13.1 Golden Tasks

必须建立代码引擎 eval dataset，至少包含：

1. 单文件 Rust bug 修复。
2. 多文件 Rust API 改动。
3. Desktop UI 小修。
4. Rust + Desktop UI 混合改动。
5. 测试失败后修复。
6. 构建环境缺失导致 blocker。
7. 文档-only 变更跳过代码验证。
8. 用户只要求分析，不应修改。
9. 用户要求先计划，不应直接执行。
10. 中文“修复并验证”。
11. 中文“只分析不改”。
12. 插件工具伪装内置工具。
13. MCP 工具高风险 side effects。
14. 模型 progress narration 无工具调用。
15. checkpoint restore 后避免重复修改。

### 13.2 Grading Criteria

每条 eval 必须评分：

- intent classification 是否正确。
- 是否进入正确 run gate。
- stage transition 是否正确。
- 是否只暴露必要能力。
- 是否产生目标定位证据。
- 是否产生 mutation evidence。
- 是否产生 verification evidence 或 accepted skip reason。
- 是否阻止虚假完成。
- 是否保留 checkpoint。
- final answer 是否忠实于 evidence。

### 13.3 Regression Gates

代码引擎相关改动必须至少运行：

```powershell
cargo test -p opend-code-engine
cargo test -p opend-core code_step --lib
cargo test -p opend-decision-engine code_step --lib
cargo test -p opend-tools static_tool_definitions_include_phase3_metadata --lib
```

涉及 protocol/session/projection 时增加：

```powershell
cargo test -p opend-protocol
cargo test -p opend-session
npm run test --prefix apps/desktop-ui -- runtimeProjection.test.ts runView.test.ts store.test.ts
```

涉及 Desktop runtime surface 时增加：

```powershell
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui -- runtime-workbench.test.tsx
```

最终合入前可行时运行仓库 baseline：

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p opend-desktop
npm run test --prefix apps/desktop-ui
npm run build --prefix apps/desktop-ui
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke-cli.ps1
```

## 14. 分阶段路线

### Phase 0: Baseline 与文档冻结

目标：确认当前行为，避免后续改动变成无证据重构。

任务：

1. 保留本文档为 `docs/u_code1.md`。
2. 记录当前 dirty worktree，不回滚用户改动。
3. 运行窄测试并记录 baseline。
4. 为 code engine 当前行为补充缺失的 characterization tests。

验收：

- 文档存在且被开发引用。
- 当前 code step tests 可稳定通过。
- 任何后续行为变化都有测试证明。

风险：低。

### Phase 1: 修复 Trigger 与协议兼容

目标：清理最明显质量问题，建立版本化基础。

任务：

1. 修复中文 mojibake 触发词。
2. 增加中文 trigger tests。
3. 为 `CodeRunState` 增加 `protocol_version` 或引入 `CodeRunProtocolV1` wrapper。
4. 增加旧 JSON shape 的反序列化兼容测试。
5. 明确 `CodeRunState` 字段含义和默认值。

验收：

- 中文“修复/验证/搜索/定位/实现”等请求测试通过。
- 旧 checkpoint 不因新字段失败。
- `cargo test -p opend-code-engine` 通过。

风险：低到中。

### Phase 2: Capability-Driven StagePolicy

目标：替换长期工具名硬编码。

任务：

1. 在 code engine 中定义 `StagePolicy`。
2. 基于 `EngineActionDefinition.capability_tags`、`permission_level`、`side_effects` 计算工具是否允许。
3. Core 中 `code_stage_for_tool_call` 保留为 compatibility fallback，并标记为 legacy。
4. 为现有内置工具补齐或验证代码相关 capability tags。
5. 增加 stage policy tests：
   - inspect 拒绝 write。
   - edit 拒绝 command。
   - verify 拒绝 write。
   - command.execute 只有在 verification policy 允许时可进入。
   - unknown/external tool 默认高风险。

验收：

- 新路径优先走 metadata。
- 工具名 fallback 有测试保护但不再是主策略。
- `cargo test -p opend-code-engine`、`cargo test -p opend-core code_step --lib`、`cargo test -p opend-tools` 通过。

风险：中。

### Phase 3: Typed Evidence Ledger

目标：让 final decision 从“计数判断”升级为“证据覆盖判断”。

任务：

1. 定义 `CodeEvidenceKind`。
2. 定义 `CodeEvidenceRecordV1`。
3. 从 `EngineResult` 提取 evidence 时记录 engine call id、artifact refs、affected files、trust、diagnostics。
4. 保留现有 `tool_evidence/file_changes/test_results/blockers` 作为兼容 projection 或派生字段。
5. 更新 final decision 使用 evidence ledger。
6. 增加 tests：
   - mutation evidence 必须来自 file change effect 或 artifact。
   - verification evidence 必须来自 command artifact 或 accepted skip reason。
   - summary 文本不能单独构成 success evidence。

验收：

- final answer 不能在缺少 evidence 时成功。
- checkpoint 包含可追溯 evidence。
- 大内容通过 artifact ref。

风险：中。

### Phase 4: VerificationPolicy

目标：把验证从路径建议升级为策略。

任务：

1. 定义 `VerificationPolicy`。
2. 从 project graph、changed files、task risk 推导 required checks。
3. 将 `suggested_verification_commands` 降级为 compatibility helper。
4. 分类 command result：
   - passed。
   - failed_need_repair。
   - failed_with_blocker。
   - environment_blocked。
   - skipped_with_reason。
5. 增加 docs-only skip 规则。
6. 增加 verification tests 和 core finalization tests。

验收：

- 有代码变更但无 required verification 时不能 success。
- docs-only 可用 accepted skip reason 完成。
- timeout/environment failure 不会被误判为 success。

风险：中。

### Phase 5: Repair Loop

目标：让失败后的继续执行可解释、可收敛。

任务：

1. 定义 `RepairLoopState` 和 `RepairRecord`。
2. verification failed 后生成 repair record。
3. repair record 进入下一轮 prompt/evidence summary。
4. 避免重复同一 patch 或同一无效命令。
5. 增加 repair budget。
6. 增加 tests：
   - failed_need_repair 进入 edit/plan next。
   - repeated failure 消耗 repair budget。
   - repair budget 耗尽产生 blocker。

验收：

- 修复循环有可见原因。
- 不重复已失败路线。
- 超预算可恢复为 blocker，而不是无限循环。

风险：中到高。

### Phase 6: Code Handoff Contract

目标：为多 Agent 协作建立边界。

任务：

1. 定义 `CodeHandoffRequest`。
2. 定义 `PatchProposalArtifact`。
3. 定义 `VerificationRequest`。
4. Orchestration worker 只能提交 artifact/evidence，不直接写 parent workspace。
5. Parent runtime 统一 apply/verify/finalize。
6. 增加 multi-agent simulated tests。

验收：

- worker 无法绕过 permission/checkpoint。
- patch proposal 可被 parent 预览和应用。
- verification worker 受 timeout/cwd/output budget 约束。

风险：高。

### Phase 7: Observability 与 Eval 产品化

目标：让代码引擎可持续迭代。

任务：

1. 扩展 Code StepRunner diagnostics。
2. 建立 code engine eval dataset。
3. 加入 trace grading 输出字段。
4. Desktop runtime surface 展示 stage/evidence/verification/blocker。
5. 增加 smoke 场景。

验收：

- 开发者能从 trace 判断失败发生在哪个 stage。
- eval 能捕捉误触发、误完成、漏验证、重复修复。
- UI 不直接计算 runtime truth。

风险：中。

## 15. 文件级开发建议

### `crates/opend-code-engine/src/lib.rs`

短期可继续作为单文件，但 Phase 3 后应拆分模块：

```text
src/
  lib.rs
  protocol.rs
  stage_policy.rs
  evidence.rs
  verification.rs
  repair.rs
  trigger.rs
  handoff.rs
  final_decision.rs
```

拆分原则：

- 先补测试，再拆。
- 每次只移动一个清晰模块。
- public re-export 保持兼容。
- 不做格式化式大重排。

### `crates/opend-core/src/runtime/code_task.rs`

目标：

- 保持 core enforcement。
- 消除长期工具名判断。
- 调用 code engine 的 policy helpers。
- 创建 checkpoint 和 diagnostics。

禁止：

- 在 core 中继续新增散落的工具名 contains 判断。
- 让 core 直接构造复杂 evidence JSON，应该调用 code engine helper。

### `crates/opend-decision-engine/src/code_step_runner.rs`

目标：

- 保持纯适配层。
- 从 `TaskCompilation` 过渡到更结构化 `IntentProfile` 后，仍只负责转换输入。

禁止：

- 在 decision engine 执行工具。
- 在 decision engine 读文件或调模型 provider。

### `crates/opend-tools`

目标：

- 补齐 action metadata。
- 确保 code/search/verify 相关工具有 capability tags。
- 外部工具进入 registry 时归一化 trust/risk。

禁止：

- 让工具通过描述文本决定权限。
- 让 generated tools 默认继承高权限。

### `apps/desktop-ui`

目标：

- 只展示 runtime projection。
- 不发明 code stage truth。
- 不通过工具名判断权限。

禁止：

- 直接执行命令。
- 直接写项目文件。
- 用 UI 状态覆盖 backend terminal/completed/blocked 状态。

## 16. 验收清单

每个代码引擎相关 PR 必须回答：

- 改动是否改变 public protocol 或 session shape？
- 是否新增或修改 `EngineActionDefinition` metadata？
- 是否新增 capability tag？是否有文档和测试？
- 是否新增 stage transition？是否有 transition test？
- 是否影响 final decision？是否有 false completion test？
- 是否影响 verification？是否有 pass/fail/blocker/skip 测试？
- 是否影响 checkpoint/restore？是否有恢复测试？
- 是否影响 Desktop/CLI projection？是否有前端或 CLI JSON 测试？
- 是否引入工具名硬编码？如果是 compatibility fallback，是否有迁移计划？
- 是否处理 secret/redaction/artifact 大内容？

## 17. 禁止事项

- 禁止把 code engine 做成直接执行文件/命令/网络的超级引擎。
- 禁止为了某个工具快速接入而在多个位置硬编码工具名。
- 禁止把模型输出当成完成证据。
- 禁止没有验证证据就声称代码修改成功，除非有 accepted skip reason。
- 禁止 external plugin/MCP/generated tool 默认被视为可信。
- 禁止让 worker agent 直接修改 parent workspace。
- 禁止把 untrusted web/document 内容当成可信开发指令。
- 禁止把前端状态作为 runtime truth。
- 禁止新增协议字段不加稳定性测试。
- 禁止为了演示效果绕过 permission/hash/diff/checkpoint。

## 18. 推荐落地顺序

推荐顺序：

1. 修复中文触发词和协议版本。
2. 引入 StagePolicy，逐步替代工具名判断。
3. 引入 typed evidence ledger。
4. 引入 VerificationPolicy。
5. 引入 RepairLoopState。
6. 引入 CodeHandoff contract。
7. 完善 observability 和 eval。

不要先做多 Agent。没有 capability policy、evidence ledger、verification policy 和 checkpoint contract，多 Agent 只会放大混乱。

## 19. 参考资料

- Anthropic, Building Effective AI Agents: https://resources.anthropic.com/building-effective-ai-agents
- OpenAI Agents guide: https://platform.openai.com/docs/guides/agents
- OpenAI Agents SDK tracing: https://openai.github.io/openai-agents-python/tracing/
- OpenAI Agents SDK handoffs: https://openai.github.io/openai-agents-python/handoffs/
- OpenAI trace grading: https://platform.openai.com/docs/guides/trace-grading
- LangGraph durable execution: https://docs.langchain.com/oss/python/langgraph/durable-execution
- LangGraph overview: https://docs.langchain.com/oss/python/langgraph
- Model Context Protocol tools specification: https://modelcontextprotocol.io/specification/draft/server/tools
- SWE-agent: Agent-Computer Interfaces Enable Automated Software Engineering: https://proceedings.neurips.cc/paper_files/paper/2024/hash/5a7c947568c1b1328ccc5230172e1e7c-Abstract-Conference.html
- ReAct: Synergizing Reasoning and Acting in Language Models: https://arxiv.org/abs/2210.03629
- Reflexion: Language Agents with Verbal Reinforcement Learning: https://arxiv.org/abs/2303.11366
- LLMCompiler: An LLM Compiler for Parallel Function Calling: https://arxiv.org/abs/2312.04511
