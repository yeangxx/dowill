use opend_protocol::{ExecutionProfileKind, RunId, RunMetrics, RunStatus, TokenUsage};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

#[derive(Default)]
pub struct RunMetricsCollector {
    runs: Mutex<BTreeMap<RunId, MetricsEntry>>,
}

struct MetricsEntry {
    metrics: RunMetrics,
    started_at: Instant,
}

impl RunMetricsCollector {
    pub fn start_run(&self, run_id: RunId, profile: ExecutionProfileKind) -> RunMetrics {
        let metrics = RunMetrics::new(run_id.clone(), profile);
        self.runs.lock().unwrap().insert(
            run_id,
            MetricsEntry {
                metrics: metrics.clone(),
                started_at: Instant::now(),
            },
        );
        metrics
    }

    pub fn update_status(&self, run_id: &RunId, status: RunStatus) -> Option<RunMetrics> {
        self.update(run_id, |metrics| {
            metrics.status = status;
        })
    }

    pub fn record_model_usage(
        &self,
        run_id: &RunId,
        usage: &TokenUsage,
        cost_usd: f64,
    ) -> Option<RunMetrics> {
        self.update(run_id, |metrics| {
            metrics.model_calls = metrics.model_calls.saturating_add(1);
            metrics.usage.prompt_tokens = metrics
                .usage
                .prompt_tokens
                .saturating_add(usage.prompt_tokens);
            metrics.usage.completion_tokens = metrics
                .usage
                .completion_tokens
                .saturating_add(usage.completion_tokens);
            metrics.usage.total_tokens = metrics
                .usage
                .total_tokens
                .saturating_add(usage.total_tokens);
            metrics.cost_usd += cost_usd;
        })
    }

    pub fn record_model_call(&self, run_id: &RunId) -> Option<RunMetrics> {
        self.update(run_id, |metrics| {
            metrics.model_calls = metrics.model_calls.saturating_add(1);
        })
    }

    pub fn record_tool_round(&self, run_id: &RunId) -> Option<RunMetrics> {
        self.update(run_id, |metrics| {
            metrics.tool_rounds = metrics.tool_rounds.saturating_add(1);
        })
    }

    pub fn record_worker_started(&self, run_id: &RunId) -> Option<RunMetrics> {
        self.update(run_id, |metrics| {
            metrics.workers_started = metrics.workers_started.saturating_add(1);
        })
    }

    pub fn record_worker_finished(&self, run_id: &RunId, failed: bool) -> Option<RunMetrics> {
        self.update(run_id, |metrics| {
            if failed {
                metrics.workers_failed = metrics.workers_failed.saturating_add(1);
            } else {
                metrics.workers_completed = metrics.workers_completed.saturating_add(1);
            }
        })
    }

    pub fn record_retry(&self, run_id: &RunId) -> Option<RunMetrics> {
        self.update(run_id, |metrics| {
            metrics.retry_count = metrics.retry_count.saturating_add(1);
        })
    }

    pub fn record_failure(&self, run_id: &RunId, reason: impl Into<String>) -> Option<RunMetrics> {
        self.update(run_id, |metrics| {
            metrics.failure_reason = Some(reason.into());
        })
    }

    pub fn finish_run(&self, run_id: &RunId, status: RunStatus) -> Option<RunMetrics> {
        let mut runs = self.runs.lock().unwrap();
        let entry = runs.get_mut(run_id)?;
        entry.metrics.status = status;
        entry.metrics.latency_ms = elapsed_ms(entry.started_at);
        let metrics = entry.metrics.clone();
        runs.remove(run_id);
        Some(metrics)
    }

    fn update(&self, run_id: &RunId, update: impl FnOnce(&mut RunMetrics)) -> Option<RunMetrics> {
        let mut runs = self.runs.lock().unwrap();
        let entry = runs.get_mut(run_id)?;
        update(&mut entry.metrics);
        entry.metrics.latency_ms = elapsed_ms(entry.started_at);
        Some(entry.metrics.clone())
    }
}

fn elapsed_ms(started_at: Instant) -> u64 {
    started_at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}
