use opend_protocol::{
    CapabilityGapReport, EngineActionDefinition, ReuseDecisionReport, ReuseRecommendedAction,
    ToolDiscoveryCandidate,
};

#[derive(Clone, Debug, Default)]
pub struct CapabilityGapAnalyzer;

impl CapabilityGapAnalyzer {
    pub fn analyze(
        &self,
        available_tools: &[EngineActionDefinition],
        candidates: &[ToolDiscoveryCandidate],
        reuse: &ReuseDecisionReport,
        confirmed_capability_gap: bool,
        suggested_category: &str,
    ) -> CapabilityGapReport {
        let can_solve_with_existing_tools = available_tools.iter().any(|tool| {
            reuse.candidates.iter().any(|candidate| {
                rough_match(&tool.name, &candidate.name)
                    || rough_match(&tool.description, &candidate.description)
            })
        }) || candidates
            .iter()
            .any(|candidate| candidate.fit_score >= 0.75);
        let need_new_tool =
            !can_solve_with_existing_tools && reuse.need_new_tool && confirmed_capability_gap;
        let gap_reason = if need_new_tool {
            reuse.decision_reason.clone()
        } else if can_solve_with_existing_tools {
            "existing tools or candidates can satisfy the task".to_owned()
        } else if !confirmed_capability_gap {
            "upstream runtime did not confirm an extend-capability contract".to_owned()
        } else {
            "reuse analysis did not recommend a new generated tool".to_owned()
        };
        CapabilityGapReport {
            can_solve_with_existing_tools,
            need_new_tool,
            gap_reason,
            recommended_strategy: if need_new_tool {
                reuse.recommended_action.clone()
            } else {
                ReuseRecommendedAction::DirectReuse
            },
            suggested_category: if suggested_category.trim().is_empty() {
                "general".to_owned()
            } else {
                suggested_category.trim().to_owned()
            },
            confidence: if need_new_tool { 0.62 } else { 0.82 },
        }
    }
}

fn rough_match(text: &str, task: &str) -> bool {
    let text = text.to_ascii_lowercase();
    task.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .filter(|word| word.len() > 3)
        .any(|word| text.contains(&word.to_ascii_lowercase()))
}
