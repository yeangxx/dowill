use opend_protocol::{
    ErrorCode, ErrorEnvelope, ExecutionProfile, ExecutionTaskPlan as TaskPlan, TaskGraph, TaskId,
    TaskNode, TaskStatus,
};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TaskGraphError {
    #[error("task plan contains no tasks")]
    EmptyPlan,
    #[error("task plan exceeds profile task limit: {tasks} > {limit}")]
    TooManyTasks { tasks: usize, limit: usize },
    #[error("task dependency references unknown task: {0}")]
    UnknownDependency(String),
    #[error("task graph contains a dependency cycle")]
    Cycle,
    #[error("task graph is missing task: {0}")]
    MissingTask(String),
}

impl TaskGraphError {
    pub fn envelope(&self) -> ErrorEnvelope {
        ErrorEnvelope::new(ErrorCode::Runtime, self.to_string())
    }
}

pub fn validate_plan(plan: &TaskPlan, profile: &ExecutionProfile) -> Result<(), TaskGraphError> {
    if plan.tasks.is_empty() {
        return Err(TaskGraphError::EmptyPlan);
    }
    if plan.tasks.len() > profile.max_tasks {
        return Err(TaskGraphError::TooManyTasks {
            tasks: plan.tasks.len(),
            limit: profile.max_tasks,
        });
    }

    let task_ids: BTreeSet<_> = plan.tasks.iter().map(|task| task.task_id.clone()).collect();
    for task in &plan.tasks {
        for dependency in &task.dependencies {
            if !task_ids.contains(dependency) {
                return Err(TaskGraphError::UnknownDependency(
                    dependency.as_str().to_owned(),
                ));
            }
        }
    }
    for dependency in &plan.dependencies {
        if !task_ids.contains(&dependency.before) {
            return Err(TaskGraphError::UnknownDependency(
                dependency.before.as_str().to_owned(),
            ));
        }
        if !task_ids.contains(&dependency.after) {
            return Err(TaskGraphError::UnknownDependency(
                dependency.after.as_str().to_owned(),
            ));
        }
    }

    if topological_order(&plan.tasks)?.len() != plan.tasks.len() {
        return Err(TaskGraphError::Cycle);
    }
    Ok(())
}

pub fn graph_from_plan(plan: &TaskPlan) -> TaskGraph {
    let now = chrono::Utc::now();
    TaskGraph {
        run_id: plan.run_id.clone(),
        nodes: plan
            .tasks
            .iter()
            .cloned()
            .map(|task| (task.task_id.clone(), task))
            .collect(),
        status: TaskStatus::Pending,
        created_at: now,
        updated_at: now,
    }
}

pub fn topological_order(tasks: &[TaskNode]) -> Result<Vec<TaskId>, TaskGraphError> {
    let nodes: BTreeMap<_, _> = tasks
        .iter()
        .map(|task| (task.task_id.clone(), task.clone()))
        .collect();
    let mut remaining: BTreeSet<_> = nodes.keys().cloned().collect();
    let mut completed = BTreeSet::new();
    let mut order = Vec::new();

    while !remaining.is_empty() {
        let ready: Vec<_> = remaining
            .iter()
            .filter(|task_id| {
                nodes
                    .get(*task_id)
                    .map(|task| task.dependencies.iter().all(|dep| completed.contains(dep)))
                    .unwrap_or(false)
            })
            .cloned()
            .collect();

        if ready.is_empty() {
            return Err(TaskGraphError::Cycle);
        }

        for task_id in ready {
            remaining.remove(&task_id);
            completed.insert(task_id.clone());
            order.push(task_id);
        }
    }

    Ok(order)
}

pub fn set_task_status(
    graph: &mut TaskGraph,
    task_id: &TaskId,
    status: TaskStatus,
) -> Result<(), TaskGraphError> {
    let task = graph
        .nodes
        .get_mut(task_id)
        .ok_or_else(|| TaskGraphError::MissingTask(task_id.as_str().to_owned()))?;
    task.status = status;
    graph.updated_at = chrono::Utc::now();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use opend_protocol::{ExecutionMode, TaskDependency, TaskKind};

    #[test]
    fn validates_parallel_and_sequential_task_graphs() {
        let profile = ExecutionProfile {
            kind: opend_protocol::ExecutionProfileKind::Faster,
            planner_enabled: true,
            max_parallelism: 4,
            max_tasks: 4,
            budget: opend_protocol::RunBudget {
                max_model_calls: 4,
                max_tokens: 0,
                max_workers: 4,
                max_depth: 1,
                max_tool_rounds: 0,
                max_wall_time_ms: 120_000,
                max_cost_usd: None,
            },
            verifier_enabled: false,
        };
        let first = TaskId::from("first");
        let second = TaskId::from("second");
        let plan = TaskPlan {
            run_id: opend_protocol::RunId::from("run-1"),
            goal: "inspect".to_owned(),
            done_criteria: Vec::new(),
            tasks: vec![
                task(first.clone(), Vec::new()),
                task(second.clone(), vec![first.clone()]),
            ],
            dependencies: vec![TaskDependency {
                before: first.clone(),
                after: second.clone(),
                reason: "ordered".to_owned(),
            }],
            execution_mode: ExecutionMode::Sequential,
            created_at: Utc::now(),
        };

        validate_plan(&plan, &profile).unwrap();
        assert_eq!(topological_order(&plan.tasks).unwrap(), vec![first, second]);
        let graph = graph_from_plan(&plan);
        assert_eq!(graph.nodes.len(), 2);
    }

    fn task(task_id: TaskId, dependencies: Vec<TaskId>) -> TaskNode {
        TaskNode {
            task_id,
            parent_task_id: None,
            kind: TaskKind::FileAnalysis,
            goal: "goal".to_owned(),
            done_criteria: Vec::new(),
            input_scope: Default::default(),
            dependencies,
            assigned_capability: "model_analysis".to_owned(),
            budget: Default::default(),
            status: TaskStatus::Pending,
            result: None,
            error: None,
        }
    }
}
