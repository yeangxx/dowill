# Claude Code Clean-Room 行为参考笔记

## 1. 来源与许可边界

本文件只记录公开文档和可观察产品行为，用于指导 OpenD 自己的实现，不记录、复制或改写 Claude Code 源码。

已确认的许可边界：

- GitHub 仓库：`https://github.com/anthropics/claude-code`
- License：`https://github.com/anthropics/claude-code/blob/main/LICENSE.md`
- 当前许可文本为 “All rights reserved”，因此不能把仓库代码直接搬入 OpenD。

可参考资料：

- Claude Code overview：`https://docs.anthropic.com/en/docs/agents-and-tools/claude-code/overview`
- Claude Code settings：`https://docs.anthropic.com/en/docs/claude-code/settings`
- Claude Code memory：`https://docs.anthropic.com/en/docs/claude-code/memory`
- Claude Code security：`https://docs.anthropic.com/en/docs/claude-code/security`
- Claude Code common workflows：`https://docs.anthropic.com/en/docs/claude-code/tutorials`

## 2. 可参考行为

### 2.1 面向项目的 agent 体验

公开文档强调 Claude Code 是运行在开发者项目目录中的 agentic coding tool，能理解项目结构、回答代码问题、实现功能、修复 bug、执行验证并自动化重复任务。

OpenD 对应实现方向：

- 启动或打开项目时，明确当前 project root。
- 每次用户请求都带入项目上下文、会话历史、可用工具和权限策略。
- 前端对话主线必须能解释 agent 正在做什么，而不是只显示零散日志。

### 2.2 先计划再修改

Claude Code 工作流文档把 Plan Mode 用于多步骤实现、代码探索和复杂变更前的安全分析。

OpenD 对应实现方向：

- 大范围改动默认先生成计划和验收清单。
- 计划阶段只读项目，不写文件。
- 进入执行阶段后，每个文件变更都能追溯到计划项。

### 2.3 权限优先

公开安全文档强调默认严格权限，编辑文件、运行测试、执行命令等动作需要明确授权，用户可选择单次批准或自动允许。

OpenD 对应实现方向：

- 保留 `PermissionMode`、权限请求事件和桌面权限 UI。
- 文件写入、命令执行、网络访问、外部工具必须继续由后端工具层裁决。
- 对话主线中要显示权限等待原因、目标和结果；详细参数可进入 inspector/logs。

### 2.4 工具是结构化能力，不是 UI 日志

Claude Code settings 文档列出工具类型和权限要求，例如 Bash/Edit/Read/Grep/Glob/WebFetch/WebSearch 等。

OpenD 对应实现方向：

- 工具调用在协议层继续以结构化 `ToolCallInfo`、runtime event、tool result 表达。
- 前端只展示用户可理解摘要，不把原始命令输出直接塞进最终回答。
- 工具细节、raw output、参数、stderr/stdout 进入专门的 activity/log/detail surface。

### 2.5 记忆与项目指令

Claude Code memory 文档描述项目级、用户级、企业级记忆，并支持 `CLAUDE.md` 风格的项目指令。

OpenD 对应实现方向：

- 当前仓库已有 `AGENTS.md` 规则，OpenD 应继续把仓库规则作为项目上下文的一部分。
- 后续可把项目规则加载、优先级、可见诊断做成正式上下文模块。
- 不要让前端自行拼接规则，规则加载属于 runtime/context 边界。

### 2.6 可组合和自动化

Claude Code overview 强调 CLI 可组合、可脚本化、可进入 CI。

OpenD 对应实现方向：

- CLI 和 Desktop 应共享 `opend-app`/`opend-core` 运行时。
- Desktop 的 UI 只是同一事件模型的可视化，不应形成第二套 agent 逻辑。
- smoke scripts 和 JSON 输出兼容面需要保留。

## 3. OpenD 不能照搬的部分

- 不能照搬 Claude Code 源码或模块命名。
- 不能把 Claude Code 的内部工具协议替换 OpenD 现有协议。
- 不能削弱 OpenD 的 session JSON/JSONL、checkpoint、diff、path safety。
- 不能因为追求类似体验而让 React 直接写文件、执行命令或绕过权限。

## 4. 对 OpenD 的 clean-room 产品要求

### 对话工作台

- 单一主线展示用户输入、assistant 输出、流式文本、运行步骤、权限等待、错误恢复。
- 运行步骤默认摘要，详情按需展开。
- 动态运行状态不改变历史消息布局。
- 最终回答只保留用户需要的结果，不泄漏内部验证、调度或 reducer 文本。

### Runtime turn loop

- 每个用户请求形成一个 run。
- run 负责构建上下文、调用模型、处理模型流、执行工具、追加工具结果、继续模型轮次、发出终态事件。
- 所有状态变化都通过 `RuntimeEvent` 进入 session/event transport。

### Provider 层

- OpenAI Responses、OpenAI Chat Completions、Anthropic Messages、custom-http 必须分模块维护。
- 工具调用 id/call_id、附件、reasoning content、strict schema fallback 必须有测试。
- provider 只负责模型协议，不负责 UI 展示、权限 UI 或 session view model。

### 权限与安全

- 默认只读和显式审批仍是底线。
- 命令执行必须可取消、有限时、有输出限制。
- 文件写入必须继续走 preview/apply、hash、checkpoint、diff。

## 5. 后续开发使用方式

每次实现计划中的阶段时，先对照本文件确认：

- 是否只是参考公开行为，而不是搬代码。
- 是否保持 OpenD 自己的协议和安全边界。
- 是否有可验证的用户体验结果。
