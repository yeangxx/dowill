use opend_protocol::{
    CapabilityGapReport, EngineActionDefinition, ReuseDecisionReport, ReuseRecommendedAction,
    ToolDiscoveryCandidate,
};

#[derive(Clone, Debug, Default)]
pub struct CapabilityGapAnalyzer;

impl CapabilityGapAnalyzer {
    pub fn analyze(
        &self,
        task_description: &str,
        available_tools: &[EngineActionDefinition],
        candidates: &[ToolDiscoveryCandidate],
        reuse: &ReuseDecisionReport,
    ) -> CapabilityGapReport {
        let can_solve_with_existing_tools = available_tools.iter().any(|tool| {
            rough_match(&tool.name, task_description)
                || rough_match(&tool.description, task_description)
        }) || candidates
            .iter()
            .any(|candidate| candidate.fit_score >= 0.75);
        let real_capability_gap = has_real_capability_gap(task_description);
        let complexity_only = complexity_only_signal(task_description);
        let need_new_tool =
            !can_solve_with_existing_tools && reuse.need_new_tool && real_capability_gap;
        let gap_reason = if need_new_tool {
            reuse.decision_reason.clone()
        } else if can_solve_with_existing_tools {
            "existing tools or candidates can satisfy the task".to_owned()
        } else if complexity_only {
            "task complexity, many files, or broad search is not a capability gap".to_owned()
        } else {
            "no explicit external integration, unsupported format conversion, or unavailable system operation was identified".to_owned()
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

fn has_real_capability_gap(task: &str) -> bool {
    let lower = task.to_ascii_lowercase();
    contains_any(
        &lower,
        &[
            "external api",
            "external service",
            "not integrated",
            "unsupported format",
            "format conversion",
            "send email",
            "send message",
            "generate video",
            "webhook",
            "oauth",
            "grpc",
            "proprietary format",
            "not integrated",
            "没有接入",
            "外部 api",
            "外部服务",
            "格式转换",
            "专有格式",
            "send email",
            "生成视频",
        ],
    )
}

fn complexity_only_signal(task: &str) -> bool {
    let lower = task.to_ascii_lowercase();
    contains_any(
        &lower,
        &[
            "complex",
            "complicated",
            "many files",
            "multiple files",
            "multi-step",
            "many steps",
            "search many",
            "large repo",
            "复杂",
            "multiple files",
            "multiple files",
            "multi-step",
            "搜索很多",
            "仓库很大",
        ],
    )
}

fn contains_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}
