//! Conservative task-compilation baseline for the su1 execution contract.
//!
//! Natural-language requirement understanding is intentionally not implemented
//! here. Runtime should call the model-backed requirement analysis contract and
//! then validate the structured report through the policy layer. This baseline
//! exists only as a safe compatibility shape when no model report is available.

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
    let primary_goal = PrimaryGoal::Answer;
    let target = TaskTarget {
        kind: TaskTargetKind::Concept,
        description: "Conceptual answer baseline.".to_owned(),
    };
    let evidence = vec![hit("baseline.no_semantic_analysis", original)];

    let mut task = TaskCompilation {
        primary_goal,
        target,
        constraints: baseline_constraints(),
        missing_context: Vec::new(),
        evidence_requirements: Vec::new(),
        next_action: NextAction {
            kind: NextActionKind::AnswerDirectly,
            description:
                "Answer directly unless model-backed requirement analysis routes the turn."
                    .to_owned(),
        },
        allow_dynamic_tool: false,
        done_when: done_when(primary_goal),
        confidence: 0.35,
        evidence,
    };
    for requirement in crate::evidence_requirements_for_request(original, &task) {
        crate::apply_evidence_requirement(&mut task, requirement, original);
    }
    task
}

fn baseline_constraints() -> Vec<TaskConstraint> {
    vec![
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
    ]
}

fn hit(rule: &str, excerpt: &str) -> TaskCompilationEvidence {
    TaskCompilationEvidence {
        rule: rule.to_owned(),
        excerpt: excerpt.chars().take(160).collect(),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_compilation_does_not_semantically_classify_user_text() {
        for input in [
            "给我生成一个word要精美可编辑主要内容是针对网络全软件安全的指南说明",
            "搜一下这个仓库里 RuntimeWorkbench 在哪里",
            "分析为什么 Faster 不快，不要改代码",
            "创建一个调用未接入外部 API 的新工具",
            "generate a product hero image for the landing page",
            "please fix this parser bug",
        ] {
            let compiled = compile_task(input);
            assert_eq!(compiled.primary_goal, PrimaryGoal::Answer);
            assert_eq!(compiled.target.kind, TaskTargetKind::Concept);
            assert_eq!(compiled.next_action.kind, NextActionKind::AnswerDirectly);
            assert!(!compiled.allow_dynamic_tool);
            assert!(compiled
                .evidence
                .iter()
                .any(|evidence| { evidence.rule == "baseline.no_semantic_analysis" }));
        }
    }

    #[test]
    fn task_compilation_keeps_safety_constraints_as_static_baseline() {
        let compiled = compile_task("opaque request");

        assert!(compiled
            .constraints
            .iter()
            .any(|constraint| constraint.kind == TaskConstraintKind::ExistingCapabilitiesFirst));
        assert!(compiled
            .constraints
            .iter()
            .any(|constraint| constraint.kind == TaskConstraintKind::DynamicToolColdPath));
    }
}
