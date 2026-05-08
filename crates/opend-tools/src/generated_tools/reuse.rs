use opend_protocol::{
    ReuseDecisionReport, ReuseRecommendedAction, ToolDiscoveryCandidate,
    ToolDiscoveryCandidateType, ToolDiscoverySource,
};

#[derive(Clone, Debug, Default)]
pub struct DependencyEvaluator;

impl DependencyEvaluator {
    pub fn evaluate(&self, candidate: &ToolDiscoveryCandidate) -> Vec<String> {
        let mut notes = Vec::new();
        if candidate.license.is_none()
            && !matches!(
                candidate.source,
                ToolDiscoverySource::BuiltIn
                    | ToolDiscoverySource::Generated
                    | ToolDiscoverySource::Mcp
            )
        {
            notes.push("license is unknown".to_owned());
        }
        if candidate.maintenance_signal.trim().is_empty()
            || candidate.maintenance_signal.eq_ignore_ascii_case("unknown")
        {
            notes.push("maintenance signal is unknown".to_owned());
        }
        if candidate.fit_score < 0.35 {
            notes.push("fit score is low".to_owned());
        }
        notes
    }
}

#[derive(Clone, Debug, Default)]
pub struct ReuseAnalyzer {
    dependency_evaluator: DependencyEvaluator,
}

impl ReuseAnalyzer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn analyze(
        &self,
        task_description: &str,
        candidates: Vec<ToolDiscoveryCandidate>,
    ) -> ReuseDecisionReport {
        let best = candidates.first().cloned();
        let mut risk_notes = Vec::new();
        for candidate in &candidates {
            risk_notes.extend(self.dependency_evaluator.evaluate(candidate));
        }
        if let Some(candidate) = best.as_ref() {
            if candidate.fit_score >= 0.75
                && matches!(
                    candidate.source,
                    ToolDiscoverySource::BuiltIn
                        | ToolDiscoverySource::Generated
                        | ToolDiscoverySource::Mcp
                )
            {
                return ReuseDecisionReport {
                    need_new_tool: false,
                    recommended_action: ReuseRecommendedAction::DirectReuse,
                    candidates,
                    decision_reason: format!(
                        "existing capability '{}' fits the task; reuse before creating tools",
                        candidate.name
                    ),
                    integration_cost: "low".to_owned(),
                    maintenance_tradeoff: "no new generated tool to maintain".to_owned(),
                    risk_notes,
                };
            }
            if candidate.fit_score >= 0.5 {
                let action = match candidate.candidate_type {
                    ToolDiscoveryCandidateType::McpServer
                    | ToolDiscoveryCandidateType::Integration => {
                        ReuseRecommendedAction::RegisterExternalIntegration
                    }
                    ToolDiscoveryCandidateType::Library | ToolDiscoveryCandidateType::Sdk => {
                        ReuseRecommendedAction::AdapterWrapper
                    }
                    ToolDiscoveryCandidateType::Tool => ReuseRecommendedAction::DirectReuse,
                    ToolDiscoveryCandidateType::Project => {
                        ReuseRecommendedAction::ForkIntegrateExistingProject
                    }
                };
                return ReuseDecisionReport {
                    need_new_tool: !matches!(action, ReuseRecommendedAction::DirectReuse),
                    recommended_action: action,
                    candidates,
                    decision_reason: format!(
                        "candidate '{}' can satisfy the task with reuse or adaptation",
                        candidate.name
                    ),
                    integration_cost: "medium".to_owned(),
                    maintenance_tradeoff: "prefer adapter/wrapper over bespoke implementation"
                        .to_owned(),
                    risk_notes,
                };
            }
        }
        ReuseDecisionReport {
            need_new_tool: true,
            recommended_action: ReuseRecommendedAction::BuildFromScratch,
            candidates,
            decision_reason: format!(
                "no discovered capability has enough fit for task: {}",
                task_description
            ),
            integration_cost: "unknown".to_owned(),
            maintenance_tradeoff: "new generated tool requires ongoing validation and cleanup"
                .to_owned(),
            risk_notes,
        }
    }
}
