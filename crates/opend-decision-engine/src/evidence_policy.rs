//! Typed evidence-demand policy for request routing.
//!
//! This module is intentionally vendor-neutral. It classifies broad evidence
//! requirements such as fresh public facts or project diagnosis, then the
//! runtime decides which registered capability can satisfy that requirement.

use crate::intent_signals::RequestSignals;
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

#[derive(Clone, Debug, Default)]
struct EvidenceSignalProfile {
    workspace_inspection: bool,
    diagnostic: bool,
    web_research_request: bool,
    external_artifact: bool,
    external_lookup_action: bool,
    freshness_or_authority: bool,
    commercial_public_fact: bool,
    public_dynamic_fact: bool,
    workspace_scope: bool,
    code_scope: bool,
    diagnosis_or_issue: bool,
    location_request: bool,
    project_artifact_location_request: bool,
    references_prior_context: bool,
    substantial_user_content: bool,
}

impl EvidenceSignalProfile {
    fn from_request(user_request: &str, baseline: &TaskCompilation) -> Self {
        let signals = RequestSignals::analyze(user_request);
        Self {
            workspace_inspection: signals.workspace_inspection,
            diagnostic: signals.diagnostic,
            web_research_request: signals.web_research_request,
            external_artifact: signals.external_artifact,
            external_lookup_action: signals.external_lookup_action,
            freshness_or_authority: signals.freshness_or_authority,
            commercial_public_fact: signals.commercial_public_fact,
            public_dynamic_fact: signals.public_dynamic_fact,
            workspace_scope: baseline.target.kind == TaskTargetKind::Project
                || signals.workspace_scope,
            code_scope: baseline.target.kind == TaskTargetKind::Code || signals.code_scope,
            diagnosis_or_issue: signals.diagnosis_or_issue,
            location_request: signals.location_request,
            project_artifact_location_request: signals.project_artifact_location_request,
            references_prior_context: signals.references_prior_context,
            substantial_user_content: signals.substantial_user_content,
        }
    }

    fn needs_fresh_external_web(&self, baseline: &TaskCompilation) -> bool {
        if self.external_artifact {
            return false;
        }
        let workspace_bound = self.workspace_scope
            || self.code_scope
            || matches!(
                baseline.target.kind,
                TaskTargetKind::Code | TaskTargetKind::File | TaskTargetKind::Project
            );
        if workspace_bound {
            return false;
        }
        let asks_for_current_public_fact = self.freshness_or_authority
            || self.commercial_public_fact
            || self.public_dynamic_fact
            || baseline.target.kind == TaskTargetKind::ExternalCapability;
        asks_for_current_public_fact && (self.external_lookup_action || self.web_research_request)
    }

    fn needs_project_inspection(&self, baseline: &TaskCompilation) -> bool {
        let unresolved_modification_target =
            baseline.primary_goal == PrimaryGoal::Modify && !baseline.missing_context.is_empty();
        if baseline.primary_goal == PrimaryGoal::Modify && !unresolved_modification_target {
            return false;
        }
        if unresolved_modification_target {
            return !self.references_prior_context || self.substantial_user_content;
        }
        self.workspace_inspection
            || self.project_artifact_location_request
            || (self.diagnostic
                && (self.workspace_scope
                    || self.code_scope
                    || self.location_request
                    || self.diagnosis_or_issue))
            || (self.diagnosis_or_issue
                && (self.workspace_scope || self.code_scope || self.location_request))
    }

    fn project_evidence_action(&self, baseline: &TaskCompilation) -> Option<ProjectEvidenceAction> {
        if !self.needs_project_inspection(baseline) {
            return None;
        }
        if self.diagnosis_or_issue
            || (self.diagnostic
                && (self.workspace_scope || self.code_scope)
                && !self.location_request)
        {
            Some(ProjectEvidenceAction::Diagnose)
        } else {
            Some(ProjectEvidenceAction::Inspect)
        }
    }
}

pub fn evidence_requirements_for_request(
    user_request: &str,
    baseline: &TaskCompilation,
) -> Vec<EvidenceRequirement> {
    let profile = EvidenceSignalProfile::from_request(user_request, baseline);
    let mut requirements = Vec::new();
    if profile.needs_fresh_external_web(baseline) {
        requirements.push(EvidenceRequirement {
            kind: EvidenceRequirementKind::FreshExternalWeb,
        });
    }
    if profile.needs_project_inspection(baseline) {
        requirements.push(EvidenceRequirement {
            kind: EvidenceRequirementKind::ProjectInspection,
        });
    }
    requirements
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

fn apply_project_inspection(task: &mut TaskCompilation, user_request: &str) {
    let profile = EvidenceSignalProfile::from_request(user_request, task);
    let signals = RequestSignals::analyze(user_request);
    let action = profile
        .project_evidence_action(task)
        .unwrap_or(ProjectEvidenceAction::Inspect);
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
        kind: if signals.code_scope {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile_task;

    #[test]
    fn policy_requires_fresh_external_evidence_for_public_pricing() {
        let request = "看下某厂商 coding service 的官方计费方式";
        let baseline = compile_task(request);

        let requirement = evidence_requirement_for_request(request, &baseline)
            .expect("fresh commercial evidence requirement");

        assert_eq!(requirement.kind, EvidenceRequirementKind::FreshExternalWeb);
    }

    #[test]
    fn policy_requires_project_inspection_for_issue_location() {
        let baseline = compile_task("识别项目存在问题 找不到具体代码");

        let requirement =
            evidence_requirement_for_request("识别项目存在问题 找不到具体代码", &baseline)
                .expect("project evidence requirement");

        assert_eq!(requirement.kind, EvidenceRequirementKind::ProjectInspection);
    }

    #[test]
    fn policy_requires_fresh_external_evidence_for_recent_public_hiring_lookup() {
        let request = "帮我看下某公司最近招聘信息";
        let baseline = compile_task(request);

        let requirement = evidence_requirement_for_request(request, &baseline)
            .expect("recent public hiring evidence requirement");

        assert_eq!(requirement.kind, EvidenceRequirementKind::FreshExternalWeb);
    }

    #[test]
    fn applying_fresh_external_requirement_forces_understand_without_dynamic_tooling() {
        let mut task = compile_task("看下官网最新价格并核验计费方式");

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
    fn target_discovery_rewrites_unknown_modification_to_project_inspection() {
        let task = compile_task("change the behavior, but I do not know which part owns it");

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
    fn short_prior_context_modification_keeps_clarification_requirement() {
        let task = compile_task("fix it");

        assert_eq!(task.primary_goal, PrimaryGoal::Modify);
        assert_eq!(task.target.kind, TaskTargetKind::Unknown);
        assert_eq!(task.next_action.kind, NextActionKind::AskClarification);
        assert!(!task.missing_context.is_empty());
        assert!(!task
            .evidence_requirements
            .contains(&EvidenceRequirementKind::ProjectInspection));
    }
}
