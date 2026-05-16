[用户任务 / 外部事件]
        │
        ▼
[入口层 Gateway]
        │
        ▼
[需求分析引擎 Requirement Engine]
  - parse_goal(description)
  - extract_constraints(data)
  - generate_subtasks()
        │
        ▼
[Orchestrator Core + Decision Engine]
  - 动态任务拆解
  - 引擎选择
  - 任务调度
  - 决策方案排序
        │
        ▼
┌─────────────────────────────┐
│ 临时 Agent / Worker 动态装配 │
└─────────────────────────────┘
        │
        ▼
[功能引擎层 Engine Layer]

    ┌─────────────┬─────────────┬─────────────┐
    │ 基础引擎    │ 高级功能引擎 │ 规则与安全引擎 │
    │             │              │                 │
    │ File Engine │ Decision     │ Policy Engine   │
    │ Web Engine  │ Evolution    │ Sandbox Engine  │
    │ DB Engine   │ Requirement  │                 │
    │ API Engine  │ Data Engine  │                 │
    │ Tool Engine │ Validation   │                 │
    │ Vision      │ Eval Engine  │                 │
    │ Audio       │ MultiModal   │                 │
    │ Memory      │ Orchestration│                 │
    │ Communication Engine        │                 │
    │ Plugin Engine               │                 │
    │ State Machine Engine        │                 │
    └─────────────┴─────────────┴─────────────┘

        │
        ▼
[执行与协作流程]
  1. Worker 调用基础引擎获取数据 (文件、Web、DB、API)
  2. Scheduler 根据工具结果类型决定是否插入 Data Engine 做清洗、Markdown 化、证据化和结构化
  3. NLP / MultiModal / Vision / Audio 引擎解析信息
  4. Decision Engine 对多方案/步骤做选择
  5. Tool Engine 生成/执行代码或脚本
  6. Sandbox Engine 安全执行
  7. Validation & Eval 引擎评估结果符合度
  8. Observability Engine 记录 Trace / 日志 / 成本
        │
        ▼
[自愈 / 优化循环]
  - 失败或不合格 → Evolution Engine 生成优化策略
  - 调整任务步骤 / 替换引擎 / 重试
  - 回到 Orchestrator 重新调度执行

        │
        ▼
[任务完成输出 Artifact / 可视化结果]
  - 桌面客户端 UI 展示
  - CLI 输出
  - 日志 / Trace / Memory 更新
        │
        ▼
[长期记忆 & 知识库]
  - 更新任务记忆、项目记忆、系统经验
  - 为进化引擎提供优化依据

## Data Engine 调度原则

Data Engine 是数据提纯阶段，不是权限主体。File/Web/API 等源引擎先在各自权限边界内获取原始或半结构数据，注册中心/调度层再按输出类型选择是否插入 Data Engine。

标准数据流：

`Source Engine -> Scheduler -> Data Engine -> Model / Code Engine / Decision Engine`

v1 中 Data Engine 只处理已取得的数据，不直接读文件、不抓取 URL、不执行命令。它输出统一的 `DataPacket`，包含 Markdown、plain text、blocks、tables、links、code blocks、evidence、warnings、token estimate 和截断状态。`read_file` 等代码编辑上下文默认不走 Data Engine，以保留原始行号和文本形态。
