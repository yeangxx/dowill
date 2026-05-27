//! Typed evidence-demand policy for request routing.
//!
//! This module is intentionally vendor-neutral. It classifies broad evidence
//! requirements such as fresh public facts or project diagnosis, then the
//! runtime decides which registered capability can satisfy that requirement.

use crate::{
    DoneWhen, NextAction, NextActionKind, PrimaryGoal, TaskCompilation, TaskCompilationEvidence,
    TaskTarget, TaskTargetKind,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvidenceRequirementKind {
    FreshExternalWeb,
    ProjectInspection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EvidenceRequirement {
    pub kind: EvidenceRequirementKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProjectEvidenceAction {
    Inspect,
    Diagnose,
}

impl EvidenceRequirement {
    fn evidence_rule(self) -> &'static str {
        match self.kind {
            EvidenceRequirementKind::FreshExternalWeb => "evidence_requirement.fresh_external_web",
            EvidenceRequirementKind::ProjectInspection => "evidence_requirement.project_inspection",
        }
    }
}

pub fn evidence_requirements_for_request(
    _user_request: &str,
    baseline: &TaskCompilation,
) -> Vec<EvidenceRequirement> {
    baseline
        .evidence_requirements
        .iter()
        .copied()
        .map(|kind| EvidenceRequirement { kind })
        .collect()
}

pub fn evidence_requirement_for_request(
    user_request: &str,
    baseline: &TaskCompilation,
) -> Option<EvidenceRequirement> {
    evidence_requirements_for_request(user_request, baseline)
        .into_iter()
        .next()
}

pub fn apply_evidence_requirement(
    task: &mut TaskCompilation,
    requirement: EvidenceRequirement,
    user_request: &str,
) {
    if !task.evidence_requirements.contains(&requirement.kind) {
        task.evidence_requirements.push(requirement.kind);
    }
    match requirement.kind {
        EvidenceRequirementKind::FreshExternalWeb => apply_fresh_external_web(task),
        EvidenceRequirementKind::ProjectInspection => apply_project_inspection(task, user_request),
    }
    if !task
        .evidence
        .iter()
        .any(|evidence| evidence.rule == requirement.evidence_rule())
    {
        task.evidence.push(TaskCompilationEvidence {
            rule: requirement.evidence_rule().to_owned(),
            excerpt: user_request.chars().take(160).collect(),
        });
    }
}

pub fn task_needs_web_research(task: &TaskCompilation) -> bool {
    task.evidence_requirements
        .contains(&EvidenceRequirementKind::FreshExternalWeb)
        || (task.primary_goal == PrimaryGoal::Understand
            && task.target.kind == TaskTargetKind::ExternalCapability
            && task.next_action.kind == NextActionKind::InspectWorkspace)
}

fn apply_fresh_external_web(task: &mut TaskCompilation) {
    task.primary_goal = PrimaryGoal::Understand;
    task.target = TaskTarget {
        kind: TaskTargetKind::ExternalCapability,
        description: "Fresh public external evidence.".to_owned(),
    };
    task.next_action = NextAction {
        kind: NextActionKind::InspectWorkspace,
        description: "Collect current public source evidence before answering.".to_owned(),
    };
    task.done_when = DoneWhen {
        description:
            "Fresh public evidence is collected or a precise provider/source blocker is reported."
                .to_owned(),
    };
    task.allow_dynamic_tool = false;
    task.missing_context.clear();
    task.confidence = task.confidence.max(0.82);
}

fn apply_project_inspection(task: &mut TaskCompilation, _user_request: &str) {
    let action = project_evidence_action(task);
    if task.primary_goal == PrimaryGoal::Modify {
        if !task.missing_context.is_empty() {
            task.target = TaskTarget {
                kind: TaskTargetKind::Project,
                description: "Current project evidence.".to_owned(),
            };
            task.next_action = NextAction {
                kind: NextActionKind::ModifyWorkspace,
                description:
                    "Resolve the relevant project target from read-only evidence before modifying."
                        .to_owned(),
            };
            task.allow_dynamic_tool = false;
            task.missing_context.clear();
            task.confidence = task.confidence.max(0.8);
        }
        return;
    }
    task.primary_goal = PrimaryGoal::Understand;
    task.target = TaskTarget {
        kind: if task.target.kind == TaskTargetKind::Code {
            TaskTargetKind::Code
        } else {
            TaskTargetKind::Project
        },
        description: "Current project evidence.".to_owned(),
    };
    task.next_action = NextAction {
        kind: match action {
            ProjectEvidenceAction::Inspect => NextActionKind::InspectWorkspace,
            ProjectEvidenceAction::Diagnose => NextActionKind::Diagnose,
        },
        description: match action {
            ProjectEvidenceAction::Inspect => {
                "Inspect project evidence and identify the relevant location or blocker."
            }
            ProjectEvidenceAction::Diagnose => {
                "Inspect project evidence and identify the relevant issue, code, or blocker."
            }
        }
        .to_owned(),
    };
    task.done_when = DoneWhen {
        description:
            "Project evidence, code locations, or a concrete inspection blocker are reported."
                .to_owned(),
    };
    task.allow_dynamic_tool = false;
    task.missing_context.clear();
    task.confidence = task.confidence.max(0.8);
}

fn project_evidence_action(task: &TaskCompilation) -> ProjectEvidenceAction {
    if task.next_action.kind == NextActionKind::Diagnose || task.target.kind == TaskTargetKind::Code
    {
        ProjectEvidenceAction::Diagnose
    } else {
        ProjectEvidenceAction::Inspect
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_returns_existing_typed_evidence_requirements_only() {
        let baseline = TaskCompilation {
            primary_goal: PrimaryGoal::Answer,
            target: TaskTarget {
                kind: TaskTargetKind::Concept,
                description: "answer".to_owned(),
            },
            constraints: Vec::new(),
            missing_context: Vec::new(),
            evidence_requirements: vec![
                EvidenceRequirementKind::FreshExternalWeb,
                EvidenceRequirementKind::ProjectInspection,
            ],
            next_action: NextAction {
                kind: NextActionKind::AnswerDirectly,
                description: "answer".to_owned(),
            },
            allow_dynamic_tool: false,
            done_when: DoneWhen {
                description: "done".to_owned(),
            },
            confidence: 0.4,
            evidence: Vec::new(),
        };

        let requirements =
            evidence_requirements_for_request("opaque user text that is not parsed", &baseline);

        assert_eq!(
            requirements,
            vec![
                EvidenceRequirement {
                    kind: EvidenceRequirementKind::FreshExternalWeb
                },
                EvidenceRequirement {
                    kind: EvidenceRequirementKind::ProjectInspection
                }
            ]
        );
    }

    #[test]
    fn applying_fresh_external_requirement_forces_understand_without_dynamic_tooling() {
        let mut task = TaskCompilation {
            primary_goal: PrimaryGoal::Answer,
            target: TaskTarget {
                kind: TaskTargetKind::Concept,
                description: "answer".to_owned(),
            },
            constraints: Vec::new(),
            missing_context: Vec::new(),
            evidence_requirements: Vec::new(),
            next_action: NextAction {
                kind: NextActionKind::AnswerDirectly,
                description: "answer".to_owned(),
            },
            allow_dynamic_tool: false,
            done_when: DoneWhen {
                description: "done".to_owned(),
            },
            confidence: 0.4,
            evidence: Vec::new(),
        };

        apply_evidence_requirement(
            &mut task,
            EvidenceRequirement {
                kind: EvidenceRequirementKind::FreshExternalWeb,
            },
            "看下官网最新价格并核验计费方式",
        );

        assert_eq!(task.primary_goal, PrimaryGoal::Understand);
        assert_eq!(task.next_action.kind, NextActionKind::InspectWorkspace);
        assert_eq!(task.target.kind, TaskTargetKind::ExternalCapability);
        assert!(task_needs_web_research(&task));
        assert!(!task.allow_dynamic_tool);
    }

    #[test]
    fn applying_project_inspection_resolves_unknown_modification_target() {
        let mut task = TaskCompilation {
            primary_goal: PrimaryGoal::Modify,
            target: TaskTarget {
                kind: TaskTargetKind::Unknown,
                description: "unknown".to_owned(),
            },
            constraints: Vec::new(),
            missing_context: vec![crate::MissingContext {
                description: "target missing".to_owned(),
            }],
            evidence_requirements: Vec::new(),
            next_action: NextAction {
                kind: NextActionKind::AskClarification,
                description: "clarify".to_owned(),
            },
            allow_dynamic_tool: false,
            done_when: DoneWhen {
                description: "done".to_owned(),
            },
            confidence: 0.4,
            evidence: Vec::new(),
        };

        apply_evidence_requirement(
            &mut task,
            EvidenceRequirement {
                kind: EvidenceRequirementKind::ProjectInspection,
            },
            "opaque user text",
        );

        assert_eq!(task.primary_goal, PrimaryGoal::Modify);
        assert_eq!(task.target.kind, TaskTargetKind::Project);
        assert_eq!(task.next_action.kind, NextActionKind::ModifyWorkspace);
        assert!(task.missing_context.is_empty());
        assert!(task
            .evidence_requirements
            .contains(&EvidenceRequirementKind::ProjectInspection));
        assert!(!task.allow_dynamic_tool);
    }

    #[test]
    fn project_inspection_for_structured_code_diagnosis_preserves_diagnose_action() {
        let mut task = TaskCompilation {
            primary_goal: PrimaryGoal::Understand,
            target: TaskTarget {
                kind: TaskTargetKind::Code,
                description: "code".to_owned(),
            },
            constraints: Vec::new(),
            missing_context: Vec::new(),
            evidence_requirements: Vec::new(),
            next_action: NextAction {
                kind: NextActionKind::Diagnose,
                description: "diagnose".to_owned(),
            },
            allow_dynamic_tool: false,
            done_when: DoneWhen {
                description: "done".to_owned(),
            },
            confidence: 0.4,
            evidence: Vec::new(),
        };

        apply_evidence_requirement(
            &mut task,
            EvidenceRequirement {
                kind: EvidenceRequirementKind::ProjectInspection,
            },
            "opaque user text",
        );

        assert_eq!(task.primary_goal, PrimaryGoal::Understand);
        assert_eq!(task.target.kind, TaskTargetKind::Code);
        assert_eq!(task.next_action.kind, NextActionKind::Diagnose);
    }
}
