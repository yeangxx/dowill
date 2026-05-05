use crate::execution::event_sink::RunEventSink;
use crate::execution::task_graph::{graph_from_plan, set_task_status};
use crate::execution::worker::{Worker, WorkerInput};
use crate::execution::{
    BudgetScope, RunBudgetPolicy, RunBudgetState, RunControlHandle, RunMetricsCollector,
};
use crate::CoreResult;
use async_trait::async_trait;
use futures_util::{stream, StreamExt};
use opend_protocol::{
    BudgetLimitExceededPayload, ErrorCode, ErrorEnvelope, EventPayload, ExecutionMode,
    ExecutionProfile, ExecutionTaskPlan as TaskPlan, Message, RunControlPayload, RunStatus,
    SessionId, TaskFailedPayload, TaskFinishedPayload, TaskId, TaskQueuedPayload,
    TaskStartedPayload, TaskStatus, WorkerResult,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

pub struct TaskExecutionInput {
    pub session_id: SessionId,
    pub project_root: String,
    pub user_input: String,
    pub context_messages: Vec<Message>,
    pub plan: TaskPlan,
    pub profile: ExecutionProfile,
    pub worker: Arc<dyn Worker>,
    pub event_sink: RunEventSink,
    pub budget_policy: Arc<dyn RunBudgetPolicy>,
    pub budget_state: Arc<Mutex<RunBudgetState>>,
    pub run_control: RunControlHandle,
    pub metrics: Arc<RunMetricsCollector>,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct TaskFailure {
    pub task_id: TaskId,
    pub error: ErrorEnvelope,
}

#[derive(Clone, Debug)]
pub struct TaskExecutionReport {
    pub graph: opend_protocol::TaskGraph,
    pub results: Vec<WorkerResult>,
    pub failures: Vec<TaskFailure>,
    pub max_observed_parallelism: usize,
}

#[async_trait]
pub trait TaskExecutor: Send + Sync {
    async fn execute(
        &self,
        input: TaskExecutionInput,
        cancellation: CancellationToken,
    ) -> CoreResult<TaskExecutionReport>;
}

#[derive(Clone, Debug, Default)]
pub struct BoundedTaskExecutor;

#[async_trait]
impl TaskExecutor for BoundedTaskExecutor {
    async fn execute(
        &self,
        input: TaskExecutionInput,
        cancellation: CancellationToken,
    ) -> CoreResult<TaskExecutionReport> {
        let mut graph = graph_from_plan(&input.plan);
        for task in &input.plan.tasks {
            input
                .event_sink
                .emit(EventPayload::TaskQueued(TaskQueuedPayload {
                    task: task.clone(),
                }))
                .await?;
        }

        let parallel_limit = match input.plan.execution_mode {
            ExecutionMode::Direct | ExecutionMode::Sequential => 1,
            ExecutionMode::Parallel => input
                .profile
                .max_parallelism
                .max(1)
                .min(input.profile.budget.max_workers.max(1) as usize)
                .min(input.plan.tasks.len().max(1)),
        };

        let mut pending: BTreeMap<_, _> = input
            .plan
            .tasks
            .iter()
            .cloned()
            .map(|task| (task.task_id.clone(), task))
            .collect();
        let mut completed = BTreeSet::new();
        let mut failed = BTreeSet::new();
        let mut results = Vec::new();
        let mut failures = Vec::new();
        let mut max_observed_parallelism = 0usize;

        while !pending.is_empty() {
            if cancellation.is_cancelled() {
                break;
            }
            if input.run_control.enter_pause_if_requested() {
                input
                    .event_sink
                    .emit(EventPayload::RunPaused(RunControlPayload {
                        status: RunStatus::Paused,
                        reason: "run paused at task scheduling boundary".to_owned(),
                    }))
                    .await?;
                input
                    .run_control
                    .wait_until_resumed(cancellation.clone())
                    .await
                    .map_err(|error| crate::CoreError::Runtime(error.to_string()))?;
                input
                    .event_sink
                    .emit(EventPayload::RunResumed(RunControlPayload {
                        status: RunStatus::Running,
                        reason: "run resumed".to_owned(),
                    }))
                    .await?;
            }

            let blocked: Vec<_> = pending
                .values()
                .filter(|task| task.dependencies.iter().any(|dep| failed.contains(dep)))
                .cloned()
                .collect();
            for task in blocked {
                pending.remove(&task.task_id);
                set_task_status(&mut graph, &task.task_id, TaskStatus::Failed)?;
                let error = ErrorEnvelope::new(
                    ErrorCode::Runtime,
                    "dependency failed before task could run",
                );
                input
                    .event_sink
                    .emit(EventPayload::TaskFailed(TaskFailedPayload {
                        task_id: task.task_id.clone(),
                        error: error.clone(),
                    }))
                    .await?;
                failed.insert(task.task_id.clone());
                failures.push(TaskFailure {
                    task_id: task.task_id,
                    error,
                });
            }

            let ready: Vec<_> = pending
                .values()
                .filter(|task| task.dependencies.iter().all(|dep| completed.contains(dep)))
                .take(parallel_limit)
                .cloned()
                .collect();

            if ready.is_empty() {
                let error =
                    ErrorEnvelope::new(ErrorCode::Runtime, "task graph has no runnable tasks");
                for task_id in pending.keys().cloned().collect::<Vec<_>>() {
                    set_task_status(&mut graph, &task_id, TaskStatus::Failed)?;
                    input
                        .event_sink
                        .emit(EventPayload::TaskFailed(TaskFailedPayload {
                            task_id: task_id.clone(),
                            error: error.clone(),
                        }))
                        .await?;
                    failed.insert(task_id.clone());
                    failures.push(TaskFailure {
                        task_id,
                        error: error.clone(),
                    });
                }
                pending.clear();
                break;
            }

            let mut admitted = Vec::new();
            for task in ready {
                let worker_decision = {
                    let state = input
                        .budget_state
                        .lock()
                        .expect("run budget state lock poisoned");
                    input
                        .budget_policy
                        .before_scope(&state, BudgetScope::Worker)
                };
                let model_decision = {
                    let state = input
                        .budget_state
                        .lock()
                        .expect("run budget state lock poisoned");
                    input
                        .budget_policy
                        .before_scope(&state, BudgetScope::ModelCall)
                };
                if let Some(limit) = worker_decision.limit.or(model_decision.limit) {
                    pending.remove(&task.task_id);
                    set_task_status(&mut graph, &task.task_id, TaskStatus::Failed)?;
                    input
                        .event_sink
                        .emit(EventPayload::BudgetLimitExceeded(
                            BudgetLimitExceededPayload { limit },
                        ))
                        .await?;
                    let error =
                        ErrorEnvelope::new(ErrorCode::Runtime, "worker budget limit exceeded");
                    input
                        .event_sink
                        .emit(EventPayload::TaskFailed(TaskFailedPayload {
                            task_id: task.task_id.clone(),
                            error: error.clone(),
                        }))
                        .await?;
                    failed.insert(task.task_id.clone());
                    failures.push(TaskFailure {
                        task_id: task.task_id,
                        error,
                    });
                    continue;
                }
                {
                    let mut state = input
                        .budget_state
                        .lock()
                        .expect("run budget state lock poisoned");
                    input.budget_policy.record_worker_started(&mut state);
                    input.budget_policy.record_model_call(&mut state);
                }
                input.metrics.record_worker_started(&input.plan.run_id);
                input.metrics.record_model_call(&input.plan.run_id);
                admitted.push(task);
            }

            if admitted.is_empty() {
                continue;
            }

            max_observed_parallelism = max_observed_parallelism.max(admitted.len());
            for task in &admitted {
                pending.remove(&task.task_id);
                set_task_status(&mut graph, &task.task_id, TaskStatus::Running)?;
            }

            let batch = stream::iter(admitted.into_iter().map(|task| {
                let worker = input.worker.clone();
                let sink = input.event_sink.clone();
                let worker_input = WorkerInput {
                    session_id: input.session_id.clone(),
                    project_root: input.project_root.clone(),
                    user_input: input.user_input.clone(),
                    task: task.clone(),
                    context_messages: input.context_messages.clone(),
                    temperature: input.temperature,
                    max_tokens: input.max_tokens,
                };
                let cancellation = cancellation.clone();
                async move {
                    sink.emit(EventPayload::TaskStarted(TaskStartedPayload {
                        task_id: task.task_id.clone(),
                        goal: task.goal.clone(),
                        assigned_capability: task.assigned_capability.clone(),
                    }))
                    .await?;
                    let result = worker.execute(worker_input, cancellation).await;
                    match &result {
                        Ok(worker_result) => {
                            sink.emit(EventPayload::TaskFinished(TaskFinishedPayload {
                                task_id: task.task_id.clone(),
                                result: worker_result.clone(),
                            }))
                            .await?;
                        }
                        Err(error) => {
                            sink.emit(EventPayload::TaskFailed(TaskFailedPayload {
                                task_id: task.task_id.clone(),
                                error: error.envelope(),
                            }))
                            .await?;
                        }
                    }
                    Ok::<_, crate::CoreError>((task.task_id, result))
                }
            }))
            .buffer_unordered(parallel_limit)
            .collect::<Vec<_>>()
            .await;

            for item in batch {
                let (task_id, result) = item?;
                match result {
                    Ok(result) => {
                        input
                            .metrics
                            .record_worker_finished(&input.plan.run_id, false);
                        set_task_status(&mut graph, &task_id, TaskStatus::Succeeded)?;
                        graph
                            .nodes
                            .get_mut(&task_id)
                            .expect("task exists after status update")
                            .result = Some(result.clone());
                        completed.insert(task_id);
                        results.push(result);
                    }
                    Err(error) => {
                        input
                            .metrics
                            .record_worker_finished(&input.plan.run_id, true);
                        let envelope = error.envelope();
                        set_task_status(&mut graph, &task_id, TaskStatus::Failed)?;
                        graph
                            .nodes
                            .get_mut(&task_id)
                            .expect("task exists after status update")
                            .error = Some(envelope.clone());
                        failed.insert(task_id.clone());
                        failures.push(TaskFailure {
                            task_id,
                            error: envelope,
                        });
                    }
                }
            }
        }

        graph.status = if failures.is_empty() {
            TaskStatus::Succeeded
        } else if results.is_empty() {
            TaskStatus::Failed
        } else {
            TaskStatus::Succeeded
        };

        Ok(TaskExecutionReport {
            graph,
            results,
            failures,
            max_observed_parallelism,
        })
    }
}

impl From<crate::execution::task_graph::TaskGraphError> for crate::CoreError {
    fn from(value: crate::execution::task_graph::TaskGraphError) -> Self {
        crate::CoreError::Runtime(value.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CoreResult, EventTransport, SessionStore};
    use async_trait::async_trait;
    use chrono::Utc;
    use opend_protocol::{
        CreateSession, ExecutionProfileKind, Message, MessageRole, RunBudget, RunId, RuntimeEvent,
        Session, SessionMessage, SessionQuery, SessionSummary, TaskKind, TaskNode, TokenUsage,
        WorkerFinding,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio::time::{sleep, Duration};

    #[tokio::test]
    async fn bounded_executor_respects_parallelism_limit_and_emits_task_events() {
        let store = Arc::new(FakeStore::default());
        let transport = Arc::new(FakeTransport);
        let sink = RunEventSink::new(
            store.clone(),
            transport,
            RunId::from("run-1"),
            SessionId::from("session-1"),
            1,
        );
        let worker = Arc::new(CountingWorker::default());
        let plan = plan(4, ExecutionMode::Parallel);
        let profile = ExecutionProfile {
            kind: ExecutionProfileKind::Faster,
            planner_enabled: true,
            max_parallelism: 2,
            max_tasks: 4,
            budget: RunBudget {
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

        let report = BoundedTaskExecutor
            .execute(
                TaskExecutionInput {
                    session_id: SessionId::from("session-1"),
                    project_root: ".".to_owned(),
                    user_input: "inspect".to_owned(),
                    context_messages: Vec::new(),
                    plan,
                    profile: profile.clone(),
                    worker: worker.clone(),
                    event_sink: sink,
                    budget_policy: Arc::new(crate::execution::DefaultRunBudgetPolicy),
                    budget_state: Arc::new(Mutex::new(crate::execution::RunBudgetState::new(
                        RunId::from("run-1"),
                        &profile,
                    ))),
                    run_control: crate::execution::RunControlHandle::new(RunId::from("run-1")),
                    metrics: Arc::new(crate::execution::RunMetricsCollector::default()),
                    temperature: None,
                    max_tokens: None,
                },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(report.results.len(), 4);
        assert!(worker.max_seen.load(Ordering::SeqCst) <= 2);
        assert_eq!(report.max_observed_parallelism, 2);
        let events = store.events.lock().unwrap();
        assert!(events
            .iter()
            .any(|event| event.event_type == opend_protocol::RuntimeEventType::TaskStarted));
        assert!(events
            .iter()
            .any(|event| event.event_type == opend_protocol::RuntimeEventType::TaskFinished));
    }

    #[derive(Default)]
    struct CountingWorker {
        active: AtomicUsize,
        max_seen: AtomicUsize,
    }

    #[async_trait]
    impl Worker for CountingWorker {
        async fn execute(
            &self,
            input: WorkerInput,
            _cancellation: CancellationToken,
        ) -> Result<WorkerResult, crate::execution::TaskExecutionError> {
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_seen.fetch_max(active, Ordering::SeqCst);
            sleep(Duration::from_millis(10)).await;
            self.active.fetch_sub(1, Ordering::SeqCst);
            Ok(WorkerResult {
                task_id: input.task.task_id,
                summary: "ok".to_owned(),
                findings: vec![WorkerFinding {
                    title: "ok".to_owned(),
                    detail: "done".to_owned(),
                    severity: None,
                }],
                evidence: Vec::new(),
                touched_files: Vec::new(),
                risks: Vec::new(),
                confidence: 1.0,
                unmet_criteria: Vec::new(),
            })
        }
    }

    #[derive(Default)]
    struct FakeStore {
        events: Mutex<Vec<RuntimeEvent>>,
    }

    #[async_trait]
    impl SessionStore for FakeStore {
        async fn create_session(&self, input: CreateSession) -> CoreResult<Session> {
            Ok(session("session-1", input.project_path, input.model_name))
        }

        async fn load_session(&self, id: SessionId) -> CoreResult<Session> {
            Ok(session(id.as_str(), ".", "gpt-test"))
        }

        async fn append_message(&self, _id: SessionId, _message: SessionMessage) -> CoreResult<()> {
            Ok(())
        }

        async fn add_usage(&self, _id: SessionId, _usage: TokenUsage) -> CoreResult<()> {
            Ok(())
        }

        async fn append_event(&self, event: RuntimeEvent) -> CoreResult<()> {
            self.events.lock().unwrap().push(event);
            Ok(())
        }

        async fn list_sessions(&self, _query: SessionQuery) -> CoreResult<Vec<SessionSummary>> {
            Ok(Vec::new())
        }
    }

    #[derive(Default)]
    struct FakeTransport;

    #[async_trait]
    impl EventTransport for FakeTransport {
        async fn publish(&self, _event: RuntimeEvent) -> CoreResult<()> {
            Ok(())
        }
    }

    fn plan(count: usize, mode: ExecutionMode) -> TaskPlan {
        TaskPlan {
            run_id: RunId::from("run-1"),
            goal: "inspect".to_owned(),
            done_criteria: Vec::new(),
            tasks: (0..count)
                .map(|index| TaskNode {
                    task_id: TaskId::from(format!("task-{index}")),
                    parent_task_id: None,
                    kind: TaskKind::FileAnalysis,
                    goal: format!("task {index}"),
                    done_criteria: Vec::new(),
                    input_scope: Default::default(),
                    dependencies: Vec::new(),
                    assigned_capability: "model_analysis".to_owned(),
                    budget: Default::default(),
                    status: TaskStatus::Pending,
                    result: None,
                    error: None,
                })
                .collect(),
            dependencies: Vec::new(),
            execution_mode: mode,
            created_at: Utc::now(),
        }
    }

    fn session(
        id: &str,
        project_path: impl Into<String>,
        model_name: impl Into<String>,
    ) -> Session {
        Session {
            id: SessionId::from(id),
            created_at: Utc::now(),
            updated_at: Utc::now(),
            project_path: project_path.into(),
            messages: vec![SessionMessage {
                message: Message {
                    role: MessageRole::User,
                    content: Some("hello".to_owned()),
                    attachments: Vec::new(),
                    tool_calls: Vec::new(),
                    tool_call_id: None,
                },
                timestamp: Utc::now(),
                metadata: serde_json::Value::Null,
            }],
            usage: TokenUsage::default(),
            model_name: model_name.into(),
            cost_usd: 0.0,
            plan: None,
        }
    }
}
