use opend_protocol::{
    EngineActionDefinition, ToolDiscoveryCandidate, ToolDiscoveryCandidateType, ToolDiscoverySource,
};

#[derive(Clone, Debug, Default)]
pub struct ToolDiscoveryEngine {
    built_in: Vec<EngineActionDefinition>,
    generated: Vec<EngineActionDefinition>,
    mcp: Vec<EngineActionDefinition>,
}

impl ToolDiscoveryEngine {
    pub fn new(
        built_in: Vec<EngineActionDefinition>,
        generated: Vec<EngineActionDefinition>,
        mcp: Vec<EngineActionDefinition>,
    ) -> Self {
        Self {
            built_in,
            generated,
            mcp,
        }
    }

    pub fn discover(&self, task_description: &str) -> Vec<ToolDiscoveryCandidate> {
        let mut candidates = Vec::new();
        candidates.extend(definition_candidates(
            &self.built_in,
            ToolDiscoverySource::BuiltIn,
            "direct tool call",
            task_description,
        ));
        candidates.extend(definition_candidates(
            &self.generated,
            ToolDiscoverySource::Generated,
            "registry invocation",
            task_description,
        ));
        candidates.extend(definition_candidates(
            &self.mcp,
            ToolDiscoverySource::Mcp,
            "MCP tools/call",
            task_description,
        ));
        candidates.sort_by(|a, b| b.fit_score.total_cmp(&a.fit_score));
        candidates
    }
}

fn definition_candidates(
    tools: &[EngineActionDefinition],
    source: ToolDiscoverySource,
    integration_method: &str,
    task: &str,
) -> Vec<ToolDiscoveryCandidate> {
    tools
        .iter()
        .map(|tool| ToolDiscoveryCandidate {
            name: tool.name.clone(),
            source: source.clone(),
            candidate_type: ToolDiscoveryCandidateType::Tool,
            description: tool.description.clone(),
            integration_method: integration_method.to_owned(),
            license: None,
            maintenance_signal: "local".to_owned(),
            fit_score: score_tool(tool, task),
        })
        .collect()
}

fn score_tool(tool: &EngineActionDefinition, task: &str) -> f32 {
    let haystack = format!(
        "{} {}",
        tool.name.to_ascii_lowercase(),
        tool.description.to_ascii_lowercase()
    );
    let mut score: f32 = 0.1;
    for word in task
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .filter(|word| word.len() > 2)
    {
        if haystack.contains(&word.to_ascii_lowercase()) {
            score += 0.15;
        }
    }
    score.clamp(0.0, 1.0)
}
