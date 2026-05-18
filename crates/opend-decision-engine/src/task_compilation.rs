//! Deterministic task compilation for the su1 execution contract.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrimaryGoal {
    Modify,
    Understand,
    Answer,
    Extend,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskTargetKind {
    Code,
    File,
    Document,
    ExternalCapability,
    Concept,
    Project,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskTarget {
    pub kind: TaskTargetKind,
    pub description: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskConstraintKind {
    NoModification,
    ExistingCapabilitiesFirst,
    DynamicToolColdPath,
    UserSpecified,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskConstraint {
    pub kind: TaskConstraintKind,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingContext {
    pub description: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextActionKind {
    AnswerDirectly,
    InspectWorkspace,
    ModifyWorkspace,
    Diagnose,
    ResearchCapabilityGap,
    AskClarification,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NextAction {
    pub kind: NextActionKind,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DoneWhen {
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskCompilationEvidence {
    pub rule: String,
    pub excerpt: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TaskCompilation {
    pub primary_goal: PrimaryGoal,
    pub target: TaskTarget,
    pub constraints: Vec<TaskConstraint>,
    pub missing_context: Vec<MissingContext>,
    pub next_action: NextAction,
    pub allow_dynamic_tool: bool,
    pub done_when: DoneWhen,
    pub confidence: f32,
    pub evidence: Vec<TaskCompilationEvidence>,
}

pub fn compile_task(user_request: impl AsRef<str>) -> TaskCompilation {
    let original = user_request.as_ref().trim();
    let normalized = normalize(original);
    let mut evidence = Vec::new();
    let mut constraints = vec![
        TaskConstraint {
            kind: TaskConstraintKind::ExistingCapabilitiesFirst,
            description: "Prefer existing built-in capabilities before dynamic extension."
                .to_owned(),
        },
        TaskConstraint {
            kind: TaskConstraintKind::DynamicToolColdPath,
            description:
                "Dynamic skill/tool creation remains disabled unless a real capability gap is detected."
                    .to_owned(),
        },
    ];

    let no_modification = contains_any(
        &normalized,
        &[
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
        ],
    );
    if no_modification {
        constraints.push(TaskConstraint {
            kind: TaskConstraintKind::NoModification,
            description: "The user explicitly constrained this turn to avoid direct modification."
                .to_owned(),
        });
        evidence.push(hit("constraint.no_modification", original));
    }

    let extend_signal = has_real_capability_gap(&normalized);
    let analysis_signal = has_analysis_signal(&normalized);
    let mutation_signal = has_mutation_signal(&normalized);
    let answer_signal = has_answer_signal(&normalized);

    let primary_goal = if extend_signal {
        evidence.push(hit("goal.extend.real_capability_gap", original));
        PrimaryGoal::Extend
    } else if no_modification && analysis_signal {
        evidence.push(hit("goal.understand.no_modification_analysis", original));
        PrimaryGoal::Understand
    } else if no_modification {
        evidence.push(hit("goal.answer.no_modification", original));
        PrimaryGoal::Answer
    } else if mutation_signal {
        evidence.push(hit("goal.modify.mutation_request", original));
        PrimaryGoal::Modify
    } else if analysis_signal {
        evidence.push(hit("goal.understand.analysis_request", original));
        PrimaryGoal::Understand
    } else if answer_signal {
        evidence.push(hit("goal.answer.explanation_request", original));
        PrimaryGoal::Answer
    } else {
        evidence.push(hit("goal.answer.default", original));
        PrimaryGoal::Answer
    };

    let target = infer_target(&normalized, primary_goal);
    let mut missing_context = Vec::new();
    if primary_goal == PrimaryGoal::Modify && target.kind == TaskTargetKind::Unknown {
        missing_context.push(MissingContext {
            description: "No concrete workspace target was identified for modification.".to_owned(),
        });
    }

    let allow_dynamic_tool = primary_goal == PrimaryGoal::Extend;
    let next_action = next_action(primary_goal, target.kind, missing_context.is_empty());
    let done_when = done_when(primary_goal);
    let confidence = confidence(primary_goal, &evidence, target.kind);

    TaskCompilation {
        primary_goal,
        target,
        constraints,
        missing_context,
        next_action,
        allow_dynamic_tool,
        done_when,
        confidence,
        evidence,
    }
}

fn normalize(input: &str) -> String {
    input
        .replace("\r\n", "\n")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn hit(rule: &str, excerpt: &str) -> TaskCompilationEvidence {
    TaskCompilationEvidence {
        rule: rule.to_owned(),
        excerpt: excerpt.chars().take(160).collect(),
    }
}

fn contains_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

fn has_real_capability_gap(text: &str) -> bool {
    let creation = contains_any(
        text,
        &[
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
        ],
    );
    let real_gap = contains_any(
        text,
        &[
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
        ],
    );

    creation && real_gap
}

fn has_mutation_signal(text: &str) -> bool {
    contains_any(
        text,
        &[
            "修改",
            "改代码",
            "改这个",
            "修 bug",
            "修bug",
            "修复",
            "实现",
            "新增",
            "添加",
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
            "edit",
            "implement",
            "add ",
            "add a",
            "write ",
            "create ",
            "generate ",
            "refactor",
            "update",
            "configure",
        ],
    )
}

fn has_analysis_signal(text: &str) -> bool {
    contains_any(
        text,
        &[
            "分析",
            "诊断",
            "定位",
            "排查",
            "为什么",
            "原因",
            "影响范围",
            "调用链",
            "看一下",
            "确认",
            "review",
            "diagnose",
            "analyze",
            "analyse",
            "why",
            "root cause",
            "trace",
            "inspect",
        ],
    )
}

fn has_answer_signal(text: &str) -> bool {
    contains_any(
        text,
        &[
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
            "plan",
        ],
    )
}

fn infer_target(text: &str, primary_goal: PrimaryGoal) -> TaskTarget {
    if primary_goal == PrimaryGoal::Extend {
        return TaskTarget {
            kind: TaskTargetKind::ExternalCapability,
            description: "External or currently unavailable capability.".to_owned(),
        };
    }
    if contains_any(
        text,
        &[
            ".ppt",
            ".pptx",
            "ppt",
            "powerpoint",
            "slide deck",
            "slides",
            "幻灯片",
            "演示文稿",
        ],
    ) {
        return TaskTarget {
            kind: TaskTargetKind::Document,
            description: "Presentation or slide deck artifact.".to_owned(),
        };
    }
    if contains_any(
        text,
        &[
            ".md", ".txt", ".doc", ".docx", "document", "guide", "manual",
        ],
    ) {
        return TaskTarget {
            kind: TaskTargetKind::Document,
            description: "Document or planning artifact.".to_owned(),
        };
    }
    if contains_any(
        text,
        &[
            ".md",
            ".txt",
            ".doc",
            ".docx",
            "文档",
            "计划",
            "word要",
            "word 文档",
            "word文档",
            "可编辑",
            "指南",
        ],
    ) {
        return TaskTarget {
            kind: TaskTargetKind::Document,
            description: "Document or planning artifact.".to_owned(),
        };
    }
    if contains_any(
        text,
        &[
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
        ],
    ) {
        return TaskTarget {
            kind: TaskTargetKind::Code,
            description: "Code or test artifact.".to_owned(),
        };
    }
    if contains_any(text, &["项目", "仓库", "repo", "project"]) {
        return TaskTarget {
            kind: TaskTargetKind::Project,
            description: "Current project.".to_owned(),
        };
    }
    if primary_goal == PrimaryGoal::Answer {
        return TaskTarget {
            kind: TaskTargetKind::Concept,
            description: "Conceptual answer.".to_owned(),
        };
    }
    TaskTarget {
        kind: TaskTargetKind::Unknown,
        description: "Unknown target.".to_owned(),
    }
}

fn next_action(
    primary_goal: PrimaryGoal,
    target: TaskTargetKind,
    has_required_context: bool,
) -> NextAction {
    let (kind, description) = match primary_goal {
        PrimaryGoal::Modify if !has_required_context => (
            NextActionKind::AskClarification,
            "Ask for or inspect the minimum target context before modifying.",
        ),
        PrimaryGoal::Modify => (
            NextActionKind::ModifyWorkspace,
            "Use existing workspace capabilities to make the requested change.",
        ),
        PrimaryGoal::Understand => (
            NextActionKind::Diagnose,
            "Use the minimum read-only context needed to produce the diagnosis.",
        ),
        PrimaryGoal::Answer => (
            NextActionKind::AnswerDirectly,
            "Answer directly without executing tools unless repository facts are required.",
        ),
        PrimaryGoal::Extend => (
            NextActionKind::ResearchCapabilityGap,
            "Confirm the concrete capability gap before any dynamic creation path.",
        ),
    };
    let description = if target == TaskTargetKind::Unknown {
        format!("{description} Target is currently unknown.")
    } else {
        description.to_owned()
    };
    NextAction { kind, description }
}

fn done_when(primary_goal: PrimaryGoal) -> DoneWhen {
    let description = match primary_goal {
        PrimaryGoal::Modify => {
            "The requested change is applied or a concrete blocker is reported with evidence."
        }
        PrimaryGoal::Understand => {
            "A grounded diagnosis, location, or impact analysis is provided without unintended modification."
        }
        PrimaryGoal::Answer => {
            "The user's question is answered directly within the stated constraints."
        }
        PrimaryGoal::Extend => {
            "The capability gap is confirmed and a validated draft/research result or blocker is reported."
        }
    };
    DoneWhen {
        description: description.to_owned(),
    }
}

fn confidence(
    primary_goal: PrimaryGoal,
    evidence: &[TaskCompilationEvidence],
    target: TaskTargetKind,
) -> f32 {
    let base = match primary_goal {
        PrimaryGoal::Modify => 0.76,
        PrimaryGoal::Understand => 0.72,
        PrimaryGoal::Answer => 0.68,
        PrimaryGoal::Extend => 0.7,
    };
    let evidence_bonus = (evidence.len() as f32 * 0.03).min(0.12);
    let target_bonus = if target == TaskTargetKind::Unknown {
        0.0
    } else {
        0.06
    };
    (base + evidence_bonus + target_bonus).min(0.95)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal(input: &str) -> PrimaryGoal {
        compile_task(input).primary_goal
    }

    #[test]
    fn task_compilation_classifies_english_document_generation_as_document_target() {
        let compiled = compile_task("create a large software security training document");

        assert_eq!(compiled.primary_goal, PrimaryGoal::Modify);
        assert_eq!(compiled.target.kind, TaskTargetKind::Document);
        assert!(compiled.missing_context.is_empty());
    }

    #[test]
    fn task_compilation_classifies_chinese_word_generation_as_document_target() {
        let compiled =
            compile_task("给我生成一个word要精美可编辑主要内容是针对网络全软件安全的指南说明");

        assert_eq!(compiled.primary_goal, PrimaryGoal::Modify);
        assert_eq!(compiled.target.kind, TaskTargetKind::Document);
        assert!(compiled.missing_context.is_empty());
    }

    #[test]
    fn task_compilation_classifies_presentation_generation_as_document_target() {
        let compiled = compile_task("换成ppt");

        assert_eq!(compiled.primary_goal, PrimaryGoal::Modify);
        assert_eq!(compiled.target.kind, TaskTargetKind::Document);
        assert_eq!(
            compiled.target.description,
            "Presentation or slide deck artifact."
        );
        assert!(compiled.missing_context.is_empty());
    }

    #[test]
    fn task_compilation_classifies_document_generation_as_modify() {
        let compiled = compile_task("根据 su1.md 生成完善的开发计划，写成 su1_d.md");

        assert_eq!(compiled.primary_goal, PrimaryGoal::Modify);
        assert_eq!(compiled.target.kind, TaskTargetKind::Document);
        assert!(!compiled.allow_dynamic_tool);
    }

    #[test]
    fn task_compilation_classifies_code_changes_as_modify() {
        for input in [
            "修 bug",
            "改代码",
            "补测试",
            "please fix this parser bug",
            "implement the missing config option",
        ] {
            let compiled = compile_task(input);
            assert_eq!(compiled.primary_goal, PrimaryGoal::Modify, "{input}");
            assert!(!compiled.allow_dynamic_tool, "{input}");
        }
    }

    #[test]
    fn task_compilation_classifies_no_edit_diagnosis_as_understand() {
        let compiled = compile_task("分析为什么 Faster 不快，不要改代码");

        assert_eq!(compiled.primary_goal, PrimaryGoal::Understand);
        assert!(!compiled.allow_dynamic_tool);
        assert!(compiled
            .constraints
            .iter()
            .any(|constraint| constraint.kind == TaskConstraintKind::NoModification));
    }

    #[test]
    fn task_compilation_classifies_explanation_as_answer() {
        let compiled = compile_task("解释 Capability Map 是什么");

        assert_eq!(compiled.primary_goal, PrimaryGoal::Answer);
        assert_eq!(compiled.next_action.kind, NextActionKind::AnswerDirectly);
        assert!(!compiled.allow_dynamic_tool);
    }

    #[test]
    fn task_compilation_allows_extend_only_for_real_capability_gap() {
        let compiled = compile_task("创建一个调用未接入外部 API 的新工具");

        assert_eq!(compiled.primary_goal, PrimaryGoal::Extend);
        assert_eq!(compiled.target.kind, TaskTargetKind::ExternalCapability);
        assert!(compiled.allow_dynamic_tool);
    }

    #[test]
    fn task_compilation_does_not_extend_for_complexity_only() {
        for input in [
            "这个任务很复杂，需要很多文件，请帮我做",
            "需要搜索很多位置才能修复这个 bug",
            "仓库很大，先分析很多模块",
        ] {
            let compiled = compile_task(input);
            assert_ne!(compiled.primary_goal, PrimaryGoal::Extend, "{input}");
            assert!(!compiled.allow_dynamic_tool, "{input}");
        }
    }

    #[test]
    fn task_compilation_respects_discuss_only_constraint() {
        let compiled = compile_task("只讨论方案，不要改代码");

        assert_ne!(compiled.primary_goal, PrimaryGoal::Modify);
        assert!(!compiled.allow_dynamic_tool);
        assert!(compiled
            .constraints
            .iter()
            .any(|constraint| constraint.kind == TaskConstraintKind::NoModification));
    }

    #[test]
    fn task_compilation_generic_tool_function_is_not_dynamic_extend() {
        assert_ne!(goal("写一个工具函数处理字符串"), PrimaryGoal::Extend);
    }
}
