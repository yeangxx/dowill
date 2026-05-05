use opend_protocol::{
    BudgetDecision, BudgetLimitExceeded, BudgetLimitMetric, ExecutionProfile, RunBudget, RunId,
    TokenUsage,
};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetScope {
    Planner,
    ModelCall,
    Worker,
    ToolRound,
    Reducer,
    Verifier,
}

#[derive(Clone, Debug)]
pub struct RunBudgetState {
    pub run_id: RunId,
    pub budget: RunBudget,
    pub model_calls: u32,
    pub tool_rounds: u32,
    pub workers_started: u32,
    pub depth: u32,
    pub usage: TokenUsage,
    pub cost_usd: f64,
    started_at: Instant,
}

impl RunBudgetState {
    pub fn new(run_id: RunId, profile: &ExecutionProfile) -> Self {
        Self {
            run_id,
            budget: profile.budget.clone(),
            model_calls: 0,
            tool_rounds: 0,
            workers_started: 0,
            depth: 0,
            usage: TokenUsage::default(),
            cost_usd: 0.0,
            started_at: Instant::now(),
        }
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.started_at
            .elapsed()
            .as_millis()
            .min(u128::from(u64::MAX)) as u64
    }

    pub fn total_tokens(&self) -> u64 {
        self.usage.total_tokens
    }
}

pub trait RunBudgetPolicy: Send + Sync {
    fn before_scope(&self, state: &RunBudgetState, scope: BudgetScope) -> BudgetDecision;
    fn record_model_call(&self, state: &mut RunBudgetState);
    fn record_worker_started(&self, state: &mut RunBudgetState);
    fn record_tool_round(&self, state: &mut RunBudgetState);
    fn record_usage(&self, state: &mut RunBudgetState, usage: &TokenUsage, cost_usd: f64);
}

#[derive(Clone, Debug, Default)]
pub struct DefaultRunBudgetPolicy;

impl RunBudgetPolicy for DefaultRunBudgetPolicy {
    fn before_scope(&self, state: &RunBudgetState, scope: BudgetScope) -> BudgetDecision {
        if state.model_calls >= state.budget.max_model_calls && scope == BudgetScope::ModelCall {
            return denied(
                state,
                BudgetLimitMetric::ModelCalls,
                u64::from(state.budget.max_model_calls),
                u64::from(state.model_calls + 1),
            );
        }
        if state.budget.max_tokens > 0 && state.total_tokens() >= state.budget.max_tokens {
            return denied(
                state,
                BudgetLimitMetric::Tokens,
                state.budget.max_tokens,
                state.total_tokens(),
            );
        }
        if state.budget.max_workers > 0
            && state.workers_started >= state.budget.max_workers
            && scope == BudgetScope::Worker
        {
            return denied(
                state,
                BudgetLimitMetric::Workers,
                u64::from(state.budget.max_workers),
                u64::from(state.workers_started + 1),
            );
        }
        if state.budget.max_depth > 0 && state.depth > state.budget.max_depth {
            return denied(
                state,
                BudgetLimitMetric::Depth,
                u64::from(state.budget.max_depth),
                u64::from(state.depth),
            );
        }
        if state.tool_rounds >= state.budget.max_tool_rounds && scope == BudgetScope::ToolRound {
            return denied(
                state,
                BudgetLimitMetric::ToolRounds,
                u64::from(state.budget.max_tool_rounds),
                u64::from(state.tool_rounds + 1),
            );
        }
        if state.elapsed_ms() >= state.budget.max_wall_time_ms {
            return denied(
                state,
                BudgetLimitMetric::WallTimeMs,
                state.budget.max_wall_time_ms,
                state.elapsed_ms(),
            );
        }
        if let Some(max_cost_usd) = state.budget.max_cost_usd {
            let limit = (max_cost_usd * 100.0).ceil() as u64;
            let observed = (state.cost_usd * 100.0).ceil() as u64;
            if observed >= limit {
                return denied(state, BudgetLimitMetric::CostUsdCents, limit, observed);
            }
        }
        BudgetDecision::allow()
    }

    fn record_model_call(&self, state: &mut RunBudgetState) {
        state.model_calls = state.model_calls.saturating_add(1);
    }

    fn record_worker_started(&self, state: &mut RunBudgetState) {
        state.workers_started = state.workers_started.saturating_add(1);
    }

    fn record_tool_round(&self, state: &mut RunBudgetState) {
        state.tool_rounds = state.tool_rounds.saturating_add(1);
    }

    fn record_usage(&self, state: &mut RunBudgetState, usage: &TokenUsage, cost_usd: f64) {
        state.usage.prompt_tokens = state
            .usage
            .prompt_tokens
            .saturating_add(usage.prompt_tokens);
        state.usage.completion_tokens = state
            .usage
            .completion_tokens
            .saturating_add(usage.completion_tokens);
        state.usage.total_tokens = state.usage.total_tokens.saturating_add(usage.total_tokens);
        state.cost_usd += cost_usd;
    }
}

fn denied(
    state: &RunBudgetState,
    metric: BudgetLimitMetric,
    limit: u64,
    observed: u64,
) -> BudgetDecision {
    BudgetDecision::deny(BudgetLimitExceeded {
        run_id: state.run_id.clone(),
        metric,
        limit,
        observed,
        message: format!("run budget exceeded for {metric:?}: {observed} > {limit}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::{ExecutionProfileKind, RunBudget};

    #[test]
    fn budget_rejects_model_call_over_limit() {
        let profile = ExecutionProfile {
            kind: ExecutionProfileKind::Normal,
            planner_enabled: false,
            max_parallelism: 1,
            max_tasks: 1,
            verifier_enabled: false,
            budget: RunBudget {
                max_model_calls: 1,
                max_tokens: 0,
                max_workers: 1,
                max_depth: 0,
                max_tool_rounds: 1,
                max_wall_time_ms: 60_000,
                max_cost_usd: None,
            },
        };
        let policy = DefaultRunBudgetPolicy;
        let mut state = RunBudgetState::new(RunId::from("run-1"), &profile);
        assert!(policy.before_scope(&state, BudgetScope::ModelCall).allowed);
        policy.record_model_call(&mut state);
        assert!(!policy.before_scope(&state, BudgetScope::ModelCall).allowed);
    }
}
