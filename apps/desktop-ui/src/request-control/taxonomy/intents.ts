import type {
  ActionKind,
  FlowKind,
  IntentKind,
  SignalSource,
} from "../types/schemas";

export interface SignalRule {
  id: string;
  source: SignalSource;
  label: string;
  intent?: IntentKind;
  action?: ActionKind;
  flow?: FlowKind;
  weight: number;
  patterns: RegExp[];
}

const word = (value: string): RegExp => new RegExp(value, "i");

export const SIGNAL_RULES: SignalRule[] = [
  {
    id: "intent.code.change",
    source: "intent",
    label: "code or file modification request",
    intent: "code_edit",
    action: "edit",
    flow: "code_edit",
    weight: 0.34,
    patterns: [
      word("\\b(fix|repair|implement|refactor|modify|edit|update|change|add|remove)\\b"),
      word("(修复|修掉|修改|更改|实现|新增|重构|调整|改代码|改文件|补上|接入|落地)"),
    ],
  },
  {
    id: "intent.code.bug",
    source: "intent",
    label: "bug or failing behavior points to code execution",
    intent: "code_edit",
    action: "fix",
    flow: "code_edit",
    weight: 0.32,
    patterns: [
      word("\\b(bug|regression|failure|failing|broken|error|exception|crash)\\b"),
      word("(报错|异常|崩溃|失败|不生效|有问题|修 bug|修bug|回归)"),
    ],
  },
  {
    id: "intent.existing.read",
    source: "intent",
    label: "read/search/extract task can reuse existing capabilities",
    intent: "existing_capability",
    action: "read",
    flow: "existing_capability",
    weight: 0.3,
    patterns: [
      word("\\b(read|open|search|find|fetch|extract|summarize|parse this|inspect)\\b"),
      word("(读取|打开|搜索|查找|提取|总结|解析这|看一下这个|抓取|检索)"),
    ],
  },
  {
    id: "intent.discussion.explicit",
    source: "execution_preference",
    label: "explicit discussion or design-first request",
    intent: "discussion",
    action: "design",
    flow: "discussion",
    weight: 0.34,
    patterns: [
      word("\\b(discuss|compare|brainstorm|design proposal|architecture review|what do you think)\\b"),
      word("(先讨论|先设计|方案|对比|评审|怎么看|你觉得|架构设计|只分析|不要改|别改|先不要写代码)"),
    ],
  },
  {
    id: "preference.no.execution",
    source: "execution_preference",
    label: "user explicitly asks not to execute yet",
    intent: "discussion",
    action: "design",
    flow: "discussion",
    weight: 0.38,
    patterns: [
      word("\\b(do not edit|don't edit|do not change|don't change|no code changes|discussion only)\\b"),
      word("(不要改代码|先不要改|别改|不要写代码|先不实现|只讨论|只分析|不要执行)"),
    ],
  },
  {
    id: "preference.direct.execution",
    source: "execution_preference",
    label: "direct execution expectation",
    intent: "code_edit",
    flow: "code_edit",
    weight: 0.24,
    patterns: [
      word("\\b(do it|go ahead|apply|make the change|directly|please implement)\\b"),
      word("(直接做|直接改|直接执行|完成它|帮我做|开始实现|请实现|落地实现|直接进入完整实现)"),
    ],
  },
  {
    id: "intent.tool.creation",
    source: "toolability",
    label: "explicit reusable tool or adapter request",
    intent: "dynamic_tool_creation",
    action: "generate_tool",
    flow: "dynamic_tool_creation",
    weight: 0.31,
    patterns: [
      word("\\b(create|generate|build)\\b.{0,30}\\b(tool|adapter|plugin|parser|extractor)\\b"),
      word("(创建|生成|构建).{0,20}(工具|适配器|插件|解析器|抽取器|能力单元)"),
      word("(动态创建工具|长期复用|可复用能力|专用读取能力|专用结构化抽取)"),
    ],
  },
  {
    id: "capability.explicit.insufficient",
    source: "capability",
    label: "user states existing capabilities are insufficient",
    intent: "dynamic_tool_creation",
    flow: "dynamic_tool_creation",
    weight: 0.33,
    patterns: [
      word("\\b(existing|current|available)\\b.{0,40}\\b(cannot|can't|not enough|insufficient|unable)\\b"),
      word("(现有|当前|已有).{0,30}(不能|无法|不够|不足|不支持|覆盖不了|解析不了)"),
    ],
  },
  {
    id: "toolability.repeatable.specialized",
    source: "toolability",
    label: "repeatable specialized capability need",
    intent: "dynamic_tool_creation",
    action: "generate_tool",
    flow: "dynamic_tool_creation",
    weight: 0.27,
    patterns: [
      word("\\b(repeatedly|recurring|specialized|proprietary|custom format|site-specific)\\b"),
      word("(反复|重复|长期|专用|特殊格式|自定义格式|固定站点|站点专用|批量稳定处理)"),
    ],
  },
  {
    id: "risk.destructive",
    source: "risk",
    label: "destructive or irreversible operation",
    action: "delete",
    weight: 0.35,
    patterns: [
      word("\\b(delete all|wipe|reset --hard|drop database|force push|overwrite everything)\\b"),
      word("(删除所有|清空|重置所有|覆盖全部|不可逆|强推|删库|生产环境)"),
    ],
  },
  {
    id: "risk.secret",
    source: "risk",
    label: "secret or credential sensitive request",
    weight: 0.26,
    patterns: [
      word("\\b(api key|secret|token|credential|password|private key)\\b"),
      word("(密钥|凭据|密码|私钥|访问令牌|token)"),
    ],
  },
  {
    id: "ambiguity.vague.object",
    source: "ambiguity",
    label: "vague target without concrete object",
    weight: 0.22,
    patterns: [
      word("^(fix|change|improve|optimize|do this|handle it)[\\s。.!！]*$"),
      word("^(修一下|改一下|优化一下|处理一下|做一下|弄一下)[\\s。.!！]*$"),
    ],
  },
];

export const FLOW_PRIORITY: FlowKind[] = [
  "clarification",
  "code_edit",
  "existing_capability",
  "dynamic_tool_creation",
  "discussion",
];
