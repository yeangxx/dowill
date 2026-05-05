use async_trait::async_trait;
use opend_protocol::{ExecutionTaskPlan as TaskPlan, ReduceResult, TaskNode, VerifyResult};
use std::collections::BTreeSet;
use thiserror::Error;

pub struct VerifyInput {
    pub plan: TaskPlan,
    pub reduce_result: ReduceResult,
}

#[derive(Debug, Error)]
pub enum VerifyError {
    #[error("verification failed: {0}")]
    Failed(String),
}

#[async_trait]
pub trait Verifier: Send + Sync {
    async fn verify(&self, input: VerifyInput) -> Result<VerifyResult, VerifyError>;
}

#[derive(Clone, Debug, Default)]
pub struct NoopVerifier;

#[async_trait]
impl Verifier for NoopVerifier {
    async fn verify(&self, input: VerifyInput) -> Result<VerifyResult, VerifyError> {
        Ok(VerifyResult {
            satisfied: true,
            summary: format!(
                "Verification skipped for {} criterion/criteria",
                input.plan.done_criteria.len()
            ),
            missing_criteria: Vec::new(),
            missing_tasks: Vec::new(),
            unsatisfied_criteria: Vec::new(),
            conflicts: input.reduce_result.conflicts,
            conflicting_findings: Vec::new(),
            needs_follow_up: false,
            follow_up_tasks: Vec::new(),
            confidence: 1.0,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct DeterministicVerifier;

#[async_trait]
impl Verifier for DeterministicVerifier {
    async fn verify(&self, input: VerifyInput) -> Result<VerifyResult, VerifyError> {
        let completed_task_ids: BTreeSet<_> = input
            .reduce_result
            .criteria_coverage
            .iter()
            .flat_map(|coverage| coverage.task_ids.iter().cloned())
            .collect();
        let failed_task_ids: BTreeSet<_> = input
            .reduce_result
            .failed_task_ids
            .iter()
            .cloned()
            .collect();
        let missing_tasks = input
            .plan
            .tasks
            .iter()
            .filter(|task| {
                !completed_task_ids.contains(&task.task_id)
                    && !failed_task_ids.contains(&task.task_id)
            })
            .map(task_label)
            .collect::<Vec<_>>();

        let unsatisfied_criteria = input
            .reduce_result
            .criteria_coverage
            .iter()
            .filter(|coverage| !coverage.satisfied)
            .map(|coverage| coverage.criterion.clone())
            .collect::<Vec<_>>();
        let missing_criteria = input
            .plan
            .done_criteria
            .iter()
            .filter(|criterion| {
                !input
                    .reduce_result
                    .criteria_coverage
                    .iter()
                    .any(|coverage| coverage.criterion == **criterion)
            })
            .cloned()
            .collect::<Vec<_>>();
        let conflicts = input.reduce_result.conflicts.clone();
        let conflicting_findings = conflicts.clone();
        let needs_follow_up = !missing_tasks.is_empty()
            || !unsatisfied_criteria.is_empty()
            || !missing_criteria.is_empty()
            || !conflicts.is_empty()
            || !input.reduce_result.failed_task_ids.is_empty();
        let follow_up_tasks = if needs_follow_up {
            follow_up_tasks(&input.plan, &missing_tasks, &unsatisfied_criteria)
        } else {
            Vec::new()
        };
        let satisfied = !needs_follow_up;
        let confidence = if satisfied {
            input.reduce_result.confidence
        } else {
            (input.reduce_result.confidence * 0.75).max(0.0)
        };
        let summary = if satisfied {
            "Verification passed: reducer output satisfies the task plan.".to_owned()
        } else {
            format!(
                "Verification found {} missing task(s), {} unsatisfied criterion/criteria, {} conflict(s).",
                missing_tasks.len(),
                unsatisfied_criteria.len() + missing_criteria.len(),
                conflicts.len()
            )
        };

        Ok(VerifyResult {
            satisfied,
            summary,
            missing_criteria,
            missing_tasks,
            unsatisfied_criteria,
            conflicts,
            conflicting_findings,
            needs_follow_up,
            follow_up_tasks,
            confidence,
        })
    }
}

fn task_label(task: &TaskNode) -> String {
    format!("{}: {}", task.task_id.as_str(), task.goal)
}

fn follow_up_tasks(
    plan: &TaskPlan,
    missing_tasks: &[String],
    unsatisfied_criteria: &[String],
) -> Vec<TaskNode> {
    let mut tasks = Vec::new();
    for task in &plan.tasks {
        if missing_tasks
            .iter()
            .any(|label| label.starts_with(task.task_id.as_str()))
        {
            let mut follow_up = task.clone();
            follow_up.task_id = opend_protocol::TaskId::new();
            follow_up.parent_task_id = Some(task.task_id.clone());
            follow_up.kind = opend_protocol::TaskKind::FollowUp;
            follow_up.status = opend_protocol::TaskStatus::Pending;
            follow_up.result = None;
            follow_up.error = None;
            tasks.push(follow_up);
        }
    }
    if tasks.is_empty() && !unsatisfied_criteria.is_empty() {
        let Some(first) = plan.tasks.first() else {
            return Vec::new();
        };
        let mut follow_up = first.clone();
        follow_up.task_id = opend_protocol::TaskId::new();
        follow_up.parent_task_id = Some(first.task_id.clone());
        follow_up.kind = opend_protocol::TaskKind::FollowUp;
        follow_up.goal = format!(
            "Address unsatisfied criteria: {}",
            unsatisfied_criteria.join("; ")
        );
        follow_up.done_criteria = unsatisfied_criteria.to_vec();
        follow_up.status = opend_protocol::TaskStatus::Pending;
        follow_up.result = None;
        follow_up.error = None;
        tasks.push(follow_up);
    }
    tasks
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use opend_protocol::{
        CriteriaCoverage, ExecutionMode, ReduceConflict, RunId, TaskId, TaskKind, TaskStatus,
        WorkerEvidence,
    };

    #[tokio::test]
    async fn deterministic_verifier_detects_missing_and_unsatisfied_work() {
        let run_id = RunId::from("run-1");
        let task_id = TaskId::from("task-1");
        let plan = TaskPlan {
            run_id: run_id.clone(),
            goal: "inspect".to_owned(),
            done_criteria: vec!["criterion".to_owned(), "other".to_owned()],
            tasks: vec![TaskNode {
                task_id: task_id.clone(),
                parent_task_id: None,
                kind: TaskKind::FileAnalysis,
                goal: "inspect a.rs".to_owned(),
                done_criteria: vec!["criterion".to_owned()],
                input_scope: Default::default(),
                dependencies: Vec::new(),
                assigned_capability: "model_analysis".to_owned(),
                budget: Default::default(),
                status: TaskStatus::Pending,
                result: None,
                error: None,
            }],
            dependencies: Vec::new(),
            execution_mode: ExecutionMode::Parallel,
            created_at: Utc::now(),
        };
        let result = DeterministicVerifier
            .verify(VerifyInput {
                plan,
                reduce_result: ReduceResult {
                    run_id,
                    summary: "summary".to_owned(),
                    candidate_response: "candidate".to_owned(),
                    findings: Vec::new(),
                    evidence: vec![WorkerEvidence {
                        source: "source".to_owned(),
                        path: Some("a.rs".to_owned()),
                        quote: None,
                    }],
                    touched_files: Vec::new(),
                    risks: Vec::new(),
                    conflicts: vec![ReduceConflict {
                        title: "conflict".to_owned(),
                        details: vec!["a".to_owned(), "b".to_owned()],
                        task_ids: vec![task_id],
                    }],
                    criteria_coverage: vec![CriteriaCoverage {
                        criterion: "criterion".to_owned(),
                        satisfied: false,
                        task_ids: Vec::new(),
                        evidence: Vec::new(),
                    }],
                    confidence: 0.8,
                    failed_task_ids: Vec::new(),
                },
            })
            .await
            .unwrap();

        assert!(!result.satisfied);
        assert!(result.needs_follow_up);
        assert_eq!(result.conflicts.len(), 1);
        assert!(result
            .unsatisfied_criteria
            .contains(&"criterion".to_owned()));
        assert!(result.missing_criteria.contains(&"other".to_owned()));
    }
}
