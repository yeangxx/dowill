//! Deterministic request signal extraction for the intent policy layer.
//!
//! The model-backed intent compiler owns nuanced semantic interpretation. This
//! module is the deterministic fallback and policy guardrail so required tools
//! are not hidden when the model misroutes a task. Keep language examples here,
//! not scattered across runtime, tool exposure, or graph policy.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RequestActionSignals {
    explicit_mutation: bool,
    transformation: bool,
}

impl RequestActionSignals {
    pub(crate) fn is_workspace_mutation(self) -> bool {
        self.explicit_mutation || self.transformation
    }

    pub(crate) fn needs_intent_resolution(self) -> bool {
        self.is_workspace_mutation()
    }

    pub(crate) fn has_implicit_workspace_target(self) -> bool {
        self.transformation
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RequestSignals {
    pub(crate) normalized: String,
    pub(crate) no_modification: bool,
    pub(crate) action: RequestActionSignals,
    pub(crate) capability_creation: bool,
    pub(crate) unavailable_capability_context: bool,
    pub(crate) workspace_inspection: bool,
    pub(crate) diagnostic: bool,
    pub(crate) answer: bool,
    pub(crate) external_lookup_action: bool,
    pub(crate) freshness_or_authority: bool,
    pub(crate) commercial_public_fact: bool,
    pub(crate) public_dynamic_fact: bool,
    pub(crate) workspace_scope: bool,
    pub(crate) code_scope: bool,
    pub(crate) diagnosis_or_issue: bool,
    pub(crate) location_request: bool,
    pub(crate) presentation_target: bool,
    pub(crate) document_target: bool,
    pub(crate) file_target: bool,
    pub(crate) code_target: bool,
    pub(crate) project_target: bool,
    pub(crate) external_artifact: bool,
    pub(crate) video_artifact: bool,
    pub(crate) audio_artifact: bool,
    pub(crate) image_artifact: bool,
    pub(crate) web_research_request: bool,
    pub(crate) references_prior_context: bool,
    pub(crate) substantial_user_content: bool,
}

impl RequestSignals {
    pub(crate) fn analyze(input: &str) -> Self {
        let normalized = normalize(input);
        let transformation = has_transformation_instruction(&normalized);
        let explicit_mutation = contains_any(&normalized, MUTATION_MARKERS);
        let capability_creation = contains_any(&normalized, CAPABILITY_CREATION_MARKERS);
        let unavailable_capability_context =
            contains_any(&normalized, UNAVAILABLE_CAPABILITY_CONTEXT_MARKERS);
        let workspace_inspection = contains_any(&normalized, WORKSPACE_INSPECTION_MARKERS);
        let diagnostic = contains_any(&normalized, DIAGNOSTIC_MARKERS);
        let external_artifact = request_implies_external_artifact(&normalized);
        let video_artifact = contains_any(&normalized, VIDEO_ARTIFACT_MARKERS);
        let audio_artifact = contains_any(&normalized, AUDIO_ARTIFACT_MARKERS);
        let image_artifact = contains_any(&normalized, IMAGE_ARTIFACT_MARKERS);
        let web_research_request =
            external_artifact || contains_any(&normalized, WEB_RESEARCH_MARKERS);
        let references_prior_context =
            contains_any(&normalized, PRIOR_CONTEXT_MARKERS) || prior_context_word(&normalized);

        Self {
            no_modification: contains_any(&normalized, NO_MODIFICATION_MARKERS),
            action: RequestActionSignals {
                explicit_mutation,
                transformation,
            },
            capability_creation,
            unavailable_capability_context,
            workspace_inspection,
            diagnostic,
            answer: contains_any(&normalized, ANSWER_MARKERS),
            external_lookup_action: contains_any(&normalized, EXTERNAL_LOOKUP_MARKERS),
            freshness_or_authority: contains_any(&normalized, FRESHNESS_AUTHORITY_MARKERS),
            commercial_public_fact: contains_any(&normalized, COMMERCIAL_FACT_MARKERS),
            public_dynamic_fact: contains_any(&normalized, PUBLIC_DYNAMIC_FACT_MARKERS),
            workspace_scope: contains_any(&normalized, WORKSPACE_SCOPE_MARKERS),
            code_scope: contains_any(&normalized, CODE_SCOPE_MARKERS),
            diagnosis_or_issue: contains_any(&normalized, DIAGNOSIS_ISSUE_MARKERS),
            location_request: contains_any(&normalized, LOCATION_REQUEST_MARKERS),
            presentation_target: contains_any(&normalized, PRESENTATION_TARGET_MARKERS),
            document_target: contains_any(&normalized, DOCUMENT_TARGET_MARKERS),
            file_target: contains_any(&normalized, FILE_TARGET_MARKERS),
            code_target: contains_any(&normalized, CODE_TARGET_MARKERS),
            project_target: contains_any(&normalized, PROJECT_TARGET_MARKERS),
            external_artifact,
            video_artifact,
            audio_artifact,
            image_artifact,
            web_research_request,
            references_prior_context,
            substantial_user_content: has_substantial_user_content(input),
            normalized,
        }
    }

    pub(crate) fn analysis(&self) -> bool {
        self.diagnostic
            || self.workspace_inspection
            || contains_any(&self.normalized, REVIEW_MARKERS)
    }

    pub(crate) fn real_capability_gap(&self) -> bool {
        self.capability_creation && self.unavailable_capability_context
    }
}

pub(crate) fn normalize(input: &str) -> String {
    input
        .replace("\r\n", "\n")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

pub(crate) fn contains_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

fn has_transformation_instruction(text: &str) -> bool {
    has_cjk_transformation_instruction(text) || has_english_transformation_instruction(text)
}

fn has_cjk_transformation_instruction(text: &str) -> bool {
    if looks_like_transformation_question(text) {
        return false;
    }
    TRANSFORMATION_CJK_MARKERS
        .iter()
        .any(|marker| has_semantic_text_around(text, marker))
}

fn has_english_transformation_instruction(text: &str) -> bool {
    if looks_like_transformation_question(text) {
        return false;
    }
    TRANSFORMATION_EN_START_MARKERS
        .iter()
        .any(|prefix| text.starts_with(prefix))
        && contains_any(text, TRANSFORMATION_EN_RELATION_MARKERS)
}

fn looks_like_transformation_question(text: &str) -> bool {
    contains_any(text, TRANSFORMATION_QUESTION_MARKERS)
}

fn has_semantic_text_around(text: &str, marker: &str) -> bool {
    let Some(index) = text.find(marker) else {
        return false;
    };
    let before = &text[..index];
    let after = &text[index + marker.len()..];
    has_semantic_char(before) && has_semantic_char(after)
}

fn has_semantic_char(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

fn request_implies_external_artifact(text: &str) -> bool {
    contains_any(text, VIDEO_ARTIFACT_MARKERS)
        || contains_any(text, AUDIO_ARTIFACT_MARKERS)
        || contains_any(text, IMAGE_ARTIFACT_MARKERS)
        || contains_any(text, EXTERNAL_ACTION_MARKERS)
}

fn prior_context_word(text: &str) -> bool {
    [
        "continue", "resume", "previous", "prior", "above", "earlier", "same",
    ]
    .iter()
    .any(|needle| contains_word(text, needle))
}

fn contains_word(text: &str, needle: &str) -> bool {
    text.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .any(|token| token == needle)
}

fn has_substantial_user_content(input: &str) -> bool {
    let non_whitespace_chars = input.chars().filter(|ch| !ch.is_whitespace()).count();
    let word_count = input.split_whitespace().count();
    let cjk_chars = input
        .chars()
        .filter(|ch| {
            matches!(
                *ch as u32,
                0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF
            )
        })
        .count();
    cjk_chars >= 10 || non_whitespace_chars >= 40 || word_count > 8
}

const NO_MODIFICATION_MARKERS: &[&str] = &[
    "不要改",
    "不要修改",
    "不要动代码",
    "不改代码",
    "不修改代码",
    "只讨论",
    "只分析",
    "只回答",
    "不要执行",
    "do not edit",
    "don't edit",
    "do not modify",
    "don't modify",
    "no changes",
    "explain only",
    "discussion only",
];

const TRANSFORMATION_CJK_MARKERS: &[&str] = &[
    "改为",
    "改成",
    "调整为",
    "调整成",
    "变成",
    "换成",
    "转成",
    "转换为",
    "改造成",
    "迁移到",
    "适配成",
    "统一为",
    "优化为",
    "优化成",
    "做成",
    "设为",
];

const TRANSFORMATION_EN_START_MARKERS: &[&str] = &[
    "make ",
    "please make ",
    "turn ",
    "please turn ",
    "convert ",
    "please convert ",
    "restyle",
    "re-style",
    "change ",
    "update ",
];

const TRANSFORMATION_EN_RELATION_MARKERS: &[&str] = &[
    " to ",
    " into ",
    " as ",
    " like ",
    " look like",
    " style",
    " compact",
    " tighter",
];

const TRANSFORMATION_QUESTION_MARKERS: &[&str] = &[
    "解释",
    "是什么",
    "什么意思",
    "为什么",
    "是否",
    "会不会",
    "能不能",
    "可以吗",
    "吗",
    "?",
    "what ",
    "what does",
    "why ",
    "does ",
    "is ",
    "can ",
    "could ",
];

const CAPABILITY_CREATION_MARKERS: &[&str] = &[
    "skill_creator",
    "创建 skill",
    "创建skill",
    "创建一个 skill",
    "创建一个skill",
    "创建工具",
    "创建一个工具",
    "新工具",
    "专用工具",
    "generate tool",
    "create tool",
    "create a tool",
    "new tool",
    "new skill",
    "capability",
];

const UNAVAILABLE_CAPABILITY_CONTEXT_MARKERS: &[&str] = &[
    "未接入",
    "没有接入",
    "外部 api",
    "外部服务",
    "调用外部",
    "发送邮件",
    "发送消息",
    "制作视频",
    "生成视频",
    "格式转换",
    "转换文件格式",
    "当前系统没有",
    "当前工具没有",
    "not integrated",
    "external api",
    "external service",
    "send email",
    "send message",
    "make video",
    "generate video",
    "format conversion",
];

const MUTATION_MARKERS: &[&str] = &[
    "帮我改",
    "修改",
    "改一下",
    "改代码",
    "改这个",
    "修 bug",
    "修bug",
    "修一下",
    "修复",
    "修正",
    "帮我实现",
    "实现功能",
    "实现这个",
    "实现缺失",
    "新增",
    "添加",
    "替换",
    "删除",
    "移除",
    "补测试",
    "重构",
    "写成文档",
    "生成文档",
    "生成完善的开发计划",
    "生成一个word",
    "生成 word",
    "生成word",
    "创建一个word",
    "创建 word",
    "做一个word",
    "制作一个word",
    "写一个word",
    "写一份word",
    "生成ppt",
    "生成 ppt",
    "创建ppt",
    "创建 ppt",
    "做ppt",
    "做个ppt",
    "做一个ppt",
    "制作ppt",
    "制作 ppt",
    "写一个ppt",
    "换成ppt",
    "换成 ppt",
    "改成ppt",
    "改成 ppt",
    "pptx",
    "slide deck",
    "写入",
    "创建文档",
    "可编辑",
    "配置",
    "fix",
    "modify",
    "change",
    "edit",
    "implement",
    "apply patch",
    "repair",
    "add ",
    "add a",
    "write ",
    "create ",
    "generate ",
    "refactor",
    "update",
    "configure",
];

const DIAGNOSTIC_MARKERS: &[&str] = &[
    "分析",
    "诊断",
    "排查",
    "为什么",
    "原因",
    "影响范围",
    "调用链",
    "review",
    "diagnose",
    "analyze",
    "analyse",
    "why",
    "root cause",
    "trace",
];

const WORKSPACE_INSPECTION_MARKERS: &[&str] = &[
    "搜索",
    "搜一下",
    "帮我搜",
    "搜",
    "搜 ",
    "查找",
    "查一下",
    "找一下",
    "找出",
    "检索",
    "读取",
    "读一下",
    "打开",
    "查看",
    "看一下",
    "定位",
    "在哪里",
    "在哪",
    "联网",
    "联网搜索",
    "search",
    "find",
    "lookup",
    "look up",
    "read ",
    "open ",
    "scan",
    "grep",
    "rg ",
    "where is",
    "where are",
];

const REVIEW_MARKERS: &[&str] = &["确认", "review", "inspect"];

const ANSWER_MARKERS: &[&str] = &[
    "解释",
    "是什么",
    "什么是",
    "建议",
    "方案",
    "对比",
    "只回答",
    "explain",
    "what is",
    "advice",
    "compare",
    "proposal",
];

const EXTERNAL_LOOKUP_MARKERS: &[&str] = &[
    "看", "查", "搜", "了解", "核验", "确认", "验证", "look", "lookup", "look up", "check",
    "search", "research", "verify", "inspect", "find out",
];

const FRESHNESS_AUTHORITY_MARKERS: &[&str] = &[
    "最新",
    "最近",
    "近期",
    "近日",
    "当前",
    "实时",
    "现在",
    "官网",
    "官方",
    "today",
    "current",
    "latest",
    "recent",
    "recently",
    "real-time",
    "realtime",
    "official",
    "site",
    "website",
];

const COMMERCIAL_FACT_MARKERS: &[&str] = &[
    "价格",
    "计费",
    "费用",
    "套餐",
    "报价",
    "订阅",
    "购买",
    "pricing",
    "billing",
    "price",
    "cost",
    "tier",
    "subscription",
    "commercial",
];

const PUBLIC_DYNAMIC_FACT_MARKERS: &[&str] = &[
    "招聘",
    "招人",
    "岗位",
    "职位",
    "校招",
    "社招",
    "hiring",
    "recruiting",
    "recruitment",
    "jobs",
    "job openings",
    "open roles",
    "careers",
    "vacancies",
];

const WORKSPACE_SCOPE_MARKERS: &[&str] = &[
    "项目",
    "仓库",
    "代码库",
    "工作区",
    "repo",
    "repository",
    "project",
    "workspace",
    "codebase",
];

const CODE_SCOPE_MARKERS: &[&str] = &[
    "代码",
    "具体代码",
    "函数",
    "模块",
    "调用链",
    "文件",
    "code",
    "source",
    "function",
    "module",
    "call chain",
    ".rs",
    ".ts",
    ".tsx",
    ".js",
    ".java",
    ".py",
];

const DIAGNOSIS_ISSUE_MARKERS: &[&str] = &[
    "识别",
    "问题",
    "诊断",
    "排查",
    "风险",
    "原因",
    "错误",
    "异常",
    "bug",
    "issue",
    "problem",
    "diagnose",
    "root cause",
    "risk",
    "error",
    "failure",
];

const LOCATION_REQUEST_MARKERS: &[&str] = &[
    "找不到",
    "定位",
    "位置",
    "在哪里",
    "在哪",
    "具体代码",
    "调用链",
    "locate",
    "where",
    "find",
    "location",
    "call chain",
];

const PRESENTATION_TARGET_MARKERS: &[&str] = &[
    ".ppt",
    ".pptx",
    "ppt",
    "powerpoint",
    "slide deck",
    "slides",
    "幻灯片",
    "演示文稿",
];

const DOCUMENT_TARGET_MARKERS: &[&str] = &[
    ".md",
    ".txt",
    ".doc",
    ".docx",
    "document",
    "guide",
    "manual",
    "docs",
    "readme",
    "文档",
    "计划",
    "word要",
    "word 文档",
    "word文档",
    "可编辑",
    "指南",
];

const FILE_TARGET_MARKERS: &[&str] = &[
    "文件",
    "目录",
    "路径",
    "file",
    "folder",
    "directory",
    "path",
];

const CODE_TARGET_MARKERS: &[&str] = &[
    ".rs",
    ".ts",
    ".tsx",
    ".js",
    ".jsx",
    ".py",
    ".java",
    ".go",
    ".cs",
    ".cpp",
    ".c",
    "代码",
    "bug",
    "测试",
    "函数",
    "模块",
    "component",
    "function",
    "module",
    "code",
];

const PROJECT_TARGET_MARKERS: &[&str] = &["项目", "仓库", "repo", "project"];

const VIDEO_ARTIFACT_MARKERS: &[&str] = &[
    "生成视频",
    "制作视频",
    "视频",
    "video",
    "make a video",
    "generate a video",
];

const AUDIO_ARTIFACT_MARKERS: &[&str] = &[
    "生成音频",
    "制作音频",
    "音频",
    "audio",
    "make audio",
    "generate audio",
];

const IMAGE_ARTIFACT_MARKERS: &[&str] = &[
    "生成图片",
    "生成图像",
    "生成海报",
    "图片",
    "图像",
    "image",
    "poster",
    "海报",
];

const EXTERNAL_ACTION_MARKERS: &[&str] = &[
    "调用外部",
    "接入",
    "external api",
    "send email",
    "send message",
];

const WEB_RESEARCH_MARKERS: &[&str] = &["搜索", "联网", "查找", "web", "search", "research"];

const PRIOR_CONTEXT_MARKERS: &[&str] = &[
    "carry on",
    "keep going",
    "go on",
    "last task",
    "last plan",
    "previous task",
    "previous plan",
    "prior task",
    "prior plan",
    "same task",
    "same plan",
    "this task",
    "this plan",
    "that task",
    "that plan",
    "do it",
    "change it",
    "update it",
    "fix it",
    "make it",
    "上一个",
    "上个",
    "上条",
    "上次",
    "上面的",
    "刚才",
    "之前",
    "前面",
    "原计划",
    "旧计划",
    "同一个",
    "这个任务",
    "这个计划",
    "那个任务",
    "那个计划",
    "继续",
    "接着",
];
