//! Deterministic task compilation for the su1 execution contract.

use crate::intent_signals::RequestSignals;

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
    Image,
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
    pub evidence_requirements: Vec<crate::EvidenceRequirementKind>,
    pub next_action: NextAction,
    pub allow_dynamic_tool: bool,
    pub done_when: DoneWhen,
    pub confidence: f32,
    pub evidence: Vec<TaskCompilationEvidence>,
}

pub fn compile_task(user_request: impl AsRef<str>) -> TaskCompilation {
    let original = user_request.as_ref().trim();
    let signals = RequestSignals::analyze(original);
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

    let no_modification = signals.no_modification;
    if no_modification {
        constraints.push(TaskConstraint {
            kind: TaskConstraintKind::NoModification,
            description: "The user explicitly constrained this turn to avoid direct modification."
                .to_owned(),
        });
        evidence.push(hit("constraint.no_modification", original));
    }

    let action_signals = signals.action;
    let extend_signal = signals.real_capability_gap() || signals.external_artifact;
    let workspace_inspection_signal = signals.workspace_inspection;
    let diagnostic_signal = signals.diagnostic;
    let analysis_signal = signals.analysis();
    let mutation_signal = action_signals.is_workspace_mutation();
    let answer_signal = signals.answer;

    let primary_goal = if extend_signal {
        if signals.real_capability_gap() {
            evidence.push(hit("goal.extend.real_capability_gap", original));
        }
        if signals.external_artifact {
            evidence.push(hit("goal.extend.external_artifact_request", original));
        }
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
    } else if workspace_inspection_signal {
        evidence.push(hit(
            "goal.understand.workspace_inspection_request",
            original,
        ));
        PrimaryGoal::Understand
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

    let target = infer_target(&signals, primary_goal);
    let mut missing_context = Vec::new();
    if primary_goal == PrimaryGoal::Modify && target.kind == TaskTargetKind::Unknown {
        missing_context.push(MissingContext {
            description: "No concrete workspace target was identified for modification.".to_owned(),
        });
    }

    let allow_dynamic_tool = primary_goal == PrimaryGoal::Extend;
    let next_action = next_action(
        primary_goal,
        target.kind,
        missing_context.is_empty(),
        diagnostic_signal,
    );
    let done_when = done_when(primary_goal);
    let confidence = confidence(primary_goal, &evidence, target.kind);

    let mut task = TaskCompilation {
        primary_goal,
        target,
        constraints,
        missing_context,
        evidence_requirements: Vec::new(),
        next_action,
        allow_dynamic_tool,
        done_when,
        confidence,
        evidence,
    };
    for requirement in crate::evidence_requirements_for_request(original, &task) {
        crate::apply_evidence_requirement(&mut task, requirement, original);
    }
    task
}

fn hit(rule: &str, excerpt: &str) -> TaskCompilationEvidence {
    TaskCompilationEvidence {
        rule: rule.to_owned(),
        excerpt: excerpt.chars().take(160).collect(),
    }
}

fn infer_target(signals: &RequestSignals, primary_goal: PrimaryGoal) -> TaskTarget {
    if primary_goal == PrimaryGoal::Extend {
        if signals.image_artifact {
            return TaskTarget {
                kind: TaskTargetKind::Image,
                description: "Image generation artifact.".to_owned(),
            };
        }
        return TaskTarget {
            kind: TaskTargetKind::ExternalCapability,
            description: "External or currently unavailable capability.".to_owned(),
        };
    }
    if signals.presentation_target {
        return TaskTarget {
            kind: TaskTargetKind::Document,
            description: "Presentation or slide deck artifact.".to_owned(),
        };
    }
    if signals.document_target {
        return TaskTarget {
            kind: TaskTargetKind::Document,
            description: "Document or planning artifact.".to_owned(),
        };
    }
    if signals.file_target {
        return TaskTarget {
            kind: TaskTargetKind::File,
            description: "Workspace file or directory.".to_owned(),
        };
    }
    if signals.code_target {
        return TaskTarget {
            kind: TaskTargetKind::Code,
            description: "Code or test artifact.".to_owned(),
        };
    }
    if signals.project_target {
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
    diagnostic_signal: bool,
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
        PrimaryGoal::Understand if diagnostic_signal => (
            NextActionKind::Diagnose,
            "Use the minimum read-only context needed to produce the diagnosis.",
        ),
        PrimaryGoal::Understand => (
            NextActionKind::InspectWorkspace,
            "Inspect the minimum workspace or reference context needed before answering.",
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
            "帮我改这个 bug",
        ] {
            let compiled = compile_task(input);
            assert_eq!(compiled.primary_goal, PrimaryGoal::Modify, "{input}");
            assert!(!compiled.allow_dynamic_tool, "{input}");
        }
    }

    #[test]
    fn task_compilation_leaves_style_transform_for_intent_compiler() {
        let compiled = compile_task("把个人日程改为google风格");

        assert_eq!(compiled.primary_goal, PrimaryGoal::Answer);
        assert_eq!(compiled.next_action.kind, NextActionKind::AnswerDirectly);
        assert!(!compiled.allow_dynamic_tool);
    }

    #[test]
    fn task_compilation_keeps_transform_questions_as_answers() {
        for input in [
            "解释把个人日程改为google风格是什么意思",
            "把个人日程改为google风格可以吗",
            "what does make the page compact mean?",
        ] {
            let compiled = compile_task(input);
            assert_ne!(compiled.primary_goal, PrimaryGoal::Modify, "{input}");
            assert_eq!(
                compiled.next_action.kind,
                NextActionKind::AnswerDirectly,
                "{input}"
            );
        }
    }

    #[test]
    fn task_compilation_routes_explicit_chinese_search_to_workspace_inspection() {
        for input in [
            "搜一下这个仓库里 RuntimeWorkbench 在哪里",
            "搜索 docs 并总结",
            "查找 apply_patch 的实现位置",
        ] {
            let compiled = compile_task(input);
            assert_eq!(compiled.primary_goal, PrimaryGoal::Understand, "{input}");
            assert_eq!(
                compiled.next_action.kind,
                NextActionKind::InspectWorkspace,
                "{input}"
            );
            assert!(!compiled.allow_dynamic_tool, "{input}");
        }
    }

    #[test]
    fn task_compilation_routes_project_artifact_location_question_to_inspection() {
        let compiled = compile_task("这个功能那个页面是哪个");

        assert_eq!(compiled.primary_goal, PrimaryGoal::Understand);
        assert_eq!(compiled.target.kind, TaskTargetKind::Project);
        assert_eq!(compiled.next_action.kind, NextActionKind::InspectWorkspace);
        assert!(compiled
            .evidence_requirements
            .contains(&crate::EvidenceRequirementKind::ProjectInspection));
        assert!(!compiled.allow_dynamic_tool);
    }

    #[test]
    fn task_compilation_classifies_no_edit_diagnosis_as_understand() {
        let compiled = compile_task("分析为什么 Faster 不快，不要改代码");

        assert_eq!(compiled.primary_goal, PrimaryGoal::Understand);
        assert_eq!(compiled.next_action.kind, NextActionKind::Diagnose);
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
    fn task_compilation_routes_image_generation_requests_to_extend() {
        let compiled = compile_task("generate a product hero image for the landing page");

        assert_eq!(compiled.primary_goal, PrimaryGoal::Extend);
        assert_eq!(compiled.target.kind, TaskTargetKind::Image);
        assert_eq!(
            compiled.next_action.kind,
            NextActionKind::ResearchCapabilityGap
        );
        assert!(compiled.allow_dynamic_tool);
    }

    #[test]
    fn task_compilation_routes_video_generation_requests_to_external_capability_extend() {
        let compiled = compile_task("generate a short promo video from this concept");

        assert_eq!(compiled.primary_goal, PrimaryGoal::Extend);
        assert_eq!(compiled.target.kind, TaskTargetKind::ExternalCapability);
        assert_eq!(
            compiled.next_action.kind,
            NextActionKind::ResearchCapabilityGap
        );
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
