use crate::{CoreError, CoreResult};
use async_trait::async_trait;
use chrono::Utc;
use opend_protocol::{
    ExecutionMode, ExecutionProfile, ExecutionTaskPlan as TaskPlan, MessageAttachment,
    RouteDecision, RouteKind, RunId, Session, SessionId, TaskBudget, TaskDependency, TaskId,
    TaskInputScope, TaskKind, TaskNode, TaskStatus,
};
use std::collections::BTreeSet;
use tokio_util::sync::CancellationToken;

pub struct PlannerInput<'a> {
    pub run_id: &'a RunId,
    pub session_id: &'a SessionId,
    pub session: &'a Session,
    pub project_root: &'a str,
    pub input: &'a str,
    pub attachments: &'a [MessageAttachment],
}

#[async_trait]
pub trait Planner: Send + Sync {
    async fn create_plan(
        &self,
        input: PlannerInput<'_>,
        profile: &ExecutionProfile,
        route: &RouteDecision,
        cancellation: CancellationToken,
    ) -> CoreResult<TaskPlan>;
}

#[derive(Clone, Debug, Default)]
pub struct HeuristicPlanner;

#[async_trait]
impl Planner for HeuristicPlanner {
    async fn create_plan(
        &self,
        input: PlannerInput<'_>,
        profile: &ExecutionProfile,
        route: &RouteDecision,
        cancellation: CancellationToken,
    ) -> CoreResult<TaskPlan> {
        if cancellation.is_cancelled() {
            return Err(CoreError::Runtime("planning cancelled".to_owned()));
        }

        let scopes = task_scopes(input.attachments, route, profile.max_tasks);
        let execution_mode = if scopes.len() <= 1 {
            ExecutionMode::Direct
        } else {
            route.execution_mode
        };

        let done_criteria = vec![
            "Each scoped task returns structured findings and evidence.".to_owned(),
            "Reducer maps results back to the user's request.".to_owned(),
        ];

        let mut tasks = Vec::new();
        let mut dependencies = Vec::new();
        let mut previous: Option<TaskId> = None;
        for (index, scope) in scopes.into_iter().enumerate() {
            let task_id = TaskId::new();
            let task_goal = scoped_goal(input.input, &scope, index);
            let task_dependencies = match (execution_mode, previous.as_ref()) {
                (ExecutionMode::Sequential, Some(before)) => {
                    dependencies.push(TaskDependency {
                        before: before.clone(),
                        after: task_id.clone(),
                        reason: "sequential route requires ordered task execution".to_owned(),
                    });
                    vec![before.clone()]
                }
                _ => Vec::new(),
            };
            tasks.push(TaskNode {
                task_id: task_id.clone(),
                parent_task_id: None,
                kind: TaskKind::FileAnalysis,
                goal: task_goal,
                done_criteria: done_criteria.clone(),
                input_scope: scope,
                dependencies: task_dependencies,
                assigned_capability: "model_analysis".to_owned(),
                budget: TaskBudget {
                    max_model_calls: 1,
                    max_wall_time_ms: profile.budget.max_wall_time_ms.min(120_000),
                },
                status: TaskStatus::Pending,
                result: None,
                error: None,
            });
            previous = Some(task_id);
        }

        if tasks.is_empty() {
            return Err(CoreError::Runtime("planner produced no tasks".to_owned()));
        }

        Ok(TaskPlan {
            run_id: input.run_id.clone(),
            goal: input.input.trim().to_owned(),
            done_criteria,
            tasks,
            dependencies,
            execution_mode,
            created_at: Utc::now(),
        })
    }
}

fn task_scopes(
    attachments: &[MessageAttachment],
    route: &RouteDecision,
    max_tasks: usize,
) -> Vec<TaskInputScope> {
    let mut scopes = Vec::new();
    let mut seen = BTreeSet::new();
    let limit = max_tasks.max(1);

    for path in &route.signals.mentioned_paths {
        if seen.insert(path.clone()) {
            scopes.push(TaskInputScope {
                paths: vec![path.clone()],
                attachments: Vec::new(),
                notes: Some("path mentioned by user".to_owned()),
            });
        }
        if scopes.len() >= limit {
            return scopes;
        }
    }

    for attachment in attachments {
        let label = if attachment.storage_path.is_empty() {
            attachment.name.clone()
        } else {
            attachment.storage_path.clone()
        };
        if seen.insert(label.clone()) {
            scopes.push(TaskInputScope {
                paths: Vec::new(),
                attachments: vec![label],
                notes: Some("user attachment".to_owned()),
            });
        }
        if scopes.len() >= limit {
            return scopes;
        }
    }

    if scopes.is_empty() && route.route_kind != RouteKind::Direct {
        scopes.push(TaskInputScope {
            paths: Vec::new(),
            attachments: Vec::new(),
            notes: Some("overall request".to_owned()),
        });
    }

    scopes
}

fn scoped_goal(input: &str, scope: &TaskInputScope, index: usize) -> String {
    if let Some(path) = scope.paths.first() {
        return format!("Analyze scoped path `{path}` for request: {input}");
    }
    if let Some(attachment) = scope.attachments.first() {
        return format!("Analyze attachment `{attachment}` for request: {input}");
    }
    format!("Analyze request scope {}: {input}", index + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution::{validate_plan, ExecutionProfileRegistry};
    use opend_protocol::{ExecutionProfileKind, RouteSignals, Session, TokenUsage};

    #[tokio::test]
    async fn heuristic_planner_outputs_valid_bounded_plan() {
        let planner = HeuristicPlanner;
        let profiles = ExecutionProfileRegistry::default();
        let profile = profiles.resolve(ExecutionProfileKind::Fast);
        let session = Session {
            id: SessionId::from("session-1"),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            project_path: ".".to_owned(),
            messages: Vec::new(),
            usage: TokenUsage::default(),
            model_name: "gpt-test".to_owned(),
            cost_usd: 0.0,
            plan: None,
        };
        let route = RouteDecision {
            profile: ExecutionProfileKind::Fast,
            route_kind: RouteKind::LightweightPlan,
            execution_mode: ExecutionMode::Parallel,
            planner_required: true,
            signals: RouteSignals {
                input_chars: 24,
                attachment_count: 0,
                mentioned_paths: vec![
                    "a.rs".to_owned(),
                    "b.rs".to_owned(),
                    "c.rs".to_owned(),
                    "d.rs".to_owned(),
                    "e.rs".to_owned(),
                ],
                estimated_file_count: 5,
                likely_mutation: false,
                confidence: 0.75,
            },
            reason: "test".to_owned(),
        };

        let plan = planner
            .create_plan(
                PlannerInput {
                    run_id: &RunId::from("run-1"),
                    session_id: &SessionId::from("session-1"),
                    session: &session,
                    project_root: ".",
                    input: "inspect a.rs b.rs c.rs d.rs e.rs",
                    attachments: &[],
                },
                &profile,
                &route,
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert!(!plan.tasks.is_empty());
        assert!(plan.tasks.len() <= profile.max_tasks);
        validate_plan(&plan, &profile).unwrap();
    }
}
