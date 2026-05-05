use opend_protocol::{ExecutionProfile, ExecutionProfileKind, RunBudget};

#[derive(Clone, Debug)]
pub struct ExecutionProfileRegistry {
    normal: ExecutionProfile,
    fast: ExecutionProfile,
    faster: ExecutionProfile,
}

impl Default for ExecutionProfileRegistry {
    fn default() -> Self {
        Self {
            normal: ExecutionProfile {
                kind: ExecutionProfileKind::Normal,
                planner_enabled: false,
                max_parallelism: 3,
                max_tasks: 3,
                budget: RunBudget {
                    max_model_calls: 8,
                    max_tokens: 120_000,
                    max_workers: 1,
                    max_depth: 1,
                    max_tool_rounds: 40,
                    max_wall_time_ms: 10 * 60 * 1000,
                    max_cost_usd: Some(0.50),
                },
                verifier_enabled: false,
            },
            fast: ExecutionProfile {
                kind: ExecutionProfileKind::Fast,
                planner_enabled: true,
                max_parallelism: 7,
                max_tasks: 7,
                budget: RunBudget {
                    max_model_calls: 20,
                    max_tokens: 300_000,
                    max_workers: 4,
                    max_depth: 1,
                    max_tool_rounds: 80,
                    max_wall_time_ms: 20 * 60 * 1000,
                    max_cost_usd: Some(2.0),
                },
                verifier_enabled: false,
            },
            faster: ExecutionProfile {
                kind: ExecutionProfileKind::Faster,
                planner_enabled: true,
                max_parallelism: 14,
                max_tasks: 14,
                budget: RunBudget {
                    max_model_calls: 40,
                    max_tokens: 600_000,
                    max_workers: 12,
                    max_depth: 1,
                    max_tool_rounds: 120,
                    max_wall_time_ms: 30 * 60 * 1000,
                    max_cost_usd: Some(5.0),
                },
                verifier_enabled: true,
            },
        }
    }
}

impl ExecutionProfileRegistry {
    pub fn resolve(&self, kind: ExecutionProfileKind) -> ExecutionProfile {
        match kind {
            ExecutionProfileKind::Normal => self.normal.clone(),
            ExecutionProfileKind::Fast => self.fast.clone(),
            ExecutionProfileKind::Faster => self.faster.clone(),
        }
    }
}
