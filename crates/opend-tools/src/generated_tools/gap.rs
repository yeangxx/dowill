use opend_protocol::{
    CapabilityGapReport, ReuseDecisionReport, ReuseRecommendedAction, ToolDefinition,
    ToolDiscoveryCandidate,
};

#[derive(Clone, Debug, Default)]
pub struct CapabilityGapAnalyzer;

impl CapabilityGapAnalyzer {
    pub fn analyze(
        &self,
        task_description: &str,
        available_tools: &[ToolDefinition],
        candidates: &[ToolDiscoveryCandidate],
        reuse: &ReuseDecisionReport,
    ) -> CapabilityGapReport {
        let can_solve_with_existing_tools = available_tools.iter().any(|tool| {
            rough_match(&tool.name, task_description)
                || rough_match(&tool.description, task_description)
        }) || candidates
            .iter()
            .any(|candidate| candidate.fit_score >= 0.75);
        let need_new_tool = !can_solve_with_existing_tools && reuse.need_new_tool;
        CapabilityGapReport {
            can_solve_with_existing_tools,
            need_new_tool,
            gap_reason: if need_new_tool {
                reuse.decision_reason.clone()
            } else {
                "existing tools or candidates can satisfy the task".to_owned()
            },
            recommended_strategy: if need_new_tool {
                reuse.recommended_action.clone()
            } else {
                ReuseRecommendedAction::DirectReuse
            },
            suggested_category: infer_category(task_description),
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

fn infer_category(task: &str) -> String {
    let lower = task.to_ascii_lowercase();
    if lower.contains("file") || lower.contains("code") {
        "developer_productivity".to_owned()
    } else if lower.contains("web") || lower.contains("http") || lower.contains("api") {
        "integration".to_owned()
    } else if lower.contains("data") || lower.contains("csv") || lower.contains("json") {
        "data_processing".to_owned()
    } else {
        "general".to_owned()
    }
}
