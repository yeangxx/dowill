use opend_protocol::{
    CriteriaCoverage, ErrorCode, ErrorEnvelope, ExecutionTaskPlan as TaskPlan, ReduceConflict,
    ReduceResult, RunId, TaskId, WorkerEvidence, WorkerFinding, WorkerResult, WorkerRisk,
};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

pub struct ReduceInput {
    pub run_id: RunId,
    pub plan: TaskPlan,
    pub results: Vec<WorkerResult>,
    pub failed_task_ids: Vec<TaskId>,
}

#[derive(Debug, Error)]
pub enum ReduceError {
    #[error("no worker results to reduce")]
    Empty,
}

impl ReduceError {
    pub fn envelope(&self) -> ErrorEnvelope {
        ErrorEnvelope::new(ErrorCode::Runtime, self.to_string())
    }
}

pub trait Reducer: Send + Sync {
    fn reduce(&self, input: ReduceInput) -> Result<ReduceResult, ReduceError>;
}

#[derive(Clone, Debug, Default)]
pub struct DeterministicReducer;

impl Reducer for DeterministicReducer {
    fn reduce(&self, input: ReduceInput) -> Result<ReduceResult, ReduceError> {
        if input.results.is_empty() {
            return Err(ReduceError::Empty);
        }

        let mut findings_by_title: BTreeMap<String, Vec<(TaskId, WorkerFinding)>> = BTreeMap::new();
        let mut evidence_by_key: BTreeMap<String, WorkerEvidence> = BTreeMap::new();
        let mut touched_files = BTreeSet::new();
        let mut risks_by_key: BTreeMap<String, WorkerRisk> = BTreeMap::new();
        let mut confidence_sum = 0.0f32;
        let mut unmet_by_criterion: BTreeMap<String, Vec<TaskId>> = BTreeMap::new();

        for result in &input.results {
            confidence_sum += result.confidence;
            for finding in &result.findings {
                findings_by_title
                    .entry(normalize_key(&finding.title))
                    .or_default()
                    .push((result.task_id.clone(), finding.clone()));
            }
            for evidence in &result.evidence {
                evidence_by_key
                    .entry(evidence_key(evidence))
                    .or_insert_with(|| evidence.clone());
            }
            for file in &result.touched_files {
                touched_files.insert(file.clone());
            }
            for risk in &result.risks {
                risks_by_key
                    .entry(format!("{}:{}", normalize_key(&risk.title), risk.detail))
                    .or_insert_with(|| risk.clone());
            }
            for criterion in &result.unmet_criteria {
                unmet_by_criterion
                    .entry(normalize_key(criterion))
                    .or_default()
                    .push(result.task_id.clone());
            }
        }

        let mut findings = Vec::new();
        let mut conflicts = Vec::new();
        for (title_key, grouped) in findings_by_title {
            let mut details = BTreeSet::new();
            let mut task_ids = BTreeSet::new();
            for (task_id, finding) in &grouped {
                details.insert(finding.detail.clone());
                task_ids.insert(task_id.clone());
            }
            if details.len() > 1 {
                conflicts.push(ReduceConflict {
                    title: grouped
                        .first()
                        .map(|(_, finding)| finding.title.clone())
                        .unwrap_or(title_key),
                    details: details.into_iter().collect(),
                    task_ids: task_ids.into_iter().collect(),
                });
            }
            if let Some((_, finding)) = grouped.into_iter().next() {
                findings.push(finding);
            }
        }

        let evidence: Vec<_> = evidence_by_key.into_values().collect();
        let criteria_coverage = input
            .plan
            .done_criteria
            .iter()
            .map(|criterion| {
                let unmet = unmet_by_criterion
                    .get(&normalize_key(criterion))
                    .cloned()
                    .unwrap_or_default();
                CriteriaCoverage {
                    criterion: criterion.clone(),
                    satisfied: unmet.is_empty(),
                    task_ids: input
                        .results
                        .iter()
                        .map(|result| result.task_id.clone())
                        .collect(),
                    evidence: evidence.clone(),
                }
            })
            .collect();

        let confidence = confidence_sum / input.results.len() as f32;
        let summary = summarize_results(&input.results, input.failed_task_ids.len());
        let candidate_response = candidate_response(&summary, &findings, &conflicts, &evidence);

        Ok(ReduceResult {
            run_id: input.run_id,
            summary,
            candidate_response,
            findings,
            evidence,
            touched_files: touched_files.into_iter().collect(),
            risks: risks_by_key.into_values().collect(),
            conflicts,
            criteria_coverage,
            confidence,
            failed_task_ids: input.failed_task_ids,
        })
    }
}

fn normalize_key(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

fn evidence_key(evidence: &WorkerEvidence) -> String {
    format!(
        "{}:{}:{}",
        evidence.source.trim(),
        evidence.path.as_deref().unwrap_or_default().trim(),
        evidence.quote.as_deref().unwrap_or_default().trim()
    )
}

fn summarize_results(results: &[WorkerResult], failed_count: usize) -> String {
    let mut summary = format!("Reduced {} worker result(s)", results.len());
    if failed_count > 0 {
        summary.push_str(&format!(" with {failed_count} failed task(s)"));
    }
    summary
}

fn candidate_response(
    summary: &str,
    findings: &[WorkerFinding],
    conflicts: &[ReduceConflict],
    evidence: &[WorkerEvidence],
) -> String {
    let mut lines = vec![summary.to_owned()];
    if !findings.is_empty() {
        lines.push(String::new());
        lines.push("Findings:".to_owned());
        for finding in findings {
            lines.push(format!("- {}: {}", finding.title, finding.detail));
        }
    }
    if !conflicts.is_empty() {
        lines.push(String::new());
        lines.push("Conflicts:".to_owned());
        for conflict in conflicts {
            lines.push(format!(
                "- {}: {}",
                conflict.title,
                conflict.details.join(" | ")
            ));
        }
    }
    if !evidence.is_empty() {
        lines.push(String::new());
        lines.push("Evidence:".to_owned());
        for item in evidence.iter().take(8) {
            let path = item.path.as_deref().unwrap_or(&item.source);
            lines.push(format!("- {path}"));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use opend_protocol::{
        ExecutionMode, TaskKind, TaskNode, TaskStatus, WorkerEvidence, WorkerFinding,
    };

    #[test]
    fn reducer_deduplicates_evidence_and_records_conflicts() {
        let run_id = RunId::from("run-1");
        let task_a = TaskId::from("task-a");
        let task_b = TaskId::from("task-b");
        let plan = TaskPlan {
            run_id: run_id.clone(),
            goal: "inspect".to_owned(),
            done_criteria: vec!["criterion".to_owned()],
            tasks: vec![task(task_a.clone(), "a"), task(task_b.clone(), "b")],
            dependencies: Vec::new(),
            execution_mode: ExecutionMode::Parallel,
            created_at: Utc::now(),
        };
        let evidence = WorkerEvidence {
            source: "read".to_owned(),
            path: Some("a.rs".to_owned()),
            quote: Some("same".to_owned()),
        };
        let result = DeterministicReducer
            .reduce(ReduceInput {
                run_id: run_id.clone(),
                plan,
                results: vec![
                    WorkerResult {
                        task_id: task_a,
                        summary: "one".to_owned(),
                        findings: vec![WorkerFinding {
                            title: "Finding".to_owned(),
                            detail: "detail one".to_owned(),
                            severity: Some("low".to_owned()),
                        }],
                        evidence: vec![evidence.clone()],
                        touched_files: vec!["a.rs".to_owned()],
                        risks: Vec::new(),
                        confidence: 0.8,
                        unmet_criteria: Vec::new(),
                    },
                    WorkerResult {
                        task_id: task_b,
                        summary: "two".to_owned(),
                        findings: vec![WorkerFinding {
                            title: "Finding".to_owned(),
                            detail: "detail two".to_owned(),
                            severity: Some("medium".to_owned()),
                        }],
                        evidence: vec![evidence],
                        touched_files: vec!["a.rs".to_owned()],
                        risks: Vec::new(),
                        confidence: 0.6,
                        unmet_criteria: Vec::new(),
                    },
                ],
                failed_task_ids: Vec::new(),
            })
            .unwrap();

        assert_eq!(result.evidence.len(), 1);
        assert_eq!(result.touched_files, vec!["a.rs"]);
        assert_eq!(result.conflicts.len(), 1);
        assert!(result.criteria_coverage[0].satisfied);
    }

    fn task(task_id: TaskId, goal: &str) -> TaskNode {
        TaskNode {
            task_id,
            parent_task_id: None,
            kind: TaskKind::FileAnalysis,
            goal: goal.to_owned(),
            done_criteria: Vec::new(),
            input_scope: Default::default(),
            dependencies: Vec::new(),
            assigned_capability: "model_analysis".to_owned(),
            budget: Default::default(),
            status: TaskStatus::Pending,
            result: None,
            error: None,
        }
    }
}
