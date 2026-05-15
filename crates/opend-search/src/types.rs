use serde::{Deserialize, Serialize};

use crate::engine::{
    EvidenceRecord, ResearchLimits, ResearchSourceRecord, SearchQuerySpec, WebFailure,
    WebResearchRequest, WebResearchResult, WebSearchTelemetry,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    Quick,
    #[default]
    Research,
    DeepDocs,
    Verify,
    OpenSource,
    ExtractStructured,
    DiscoverProjects,
}

impl SearchMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quick => "quick",
            Self::Research => "research",
            Self::DeepDocs => "deep_docs",
            Self::Verify => "verify",
            Self::OpenSource => "open_source",
            Self::ExtractStructured => "extract_structured",
            Self::DiscoverProjects => "discover_projects",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SearchFilters {
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    #[serde(default)]
    pub blocked_domains: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freshness: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchBudget {
    pub max_sources: usize,
    pub max_pages: usize,
    #[serde(default)]
    pub max_depth: usize,
}

impl Default for SearchBudget {
    fn default() -> Self {
        Self {
            max_sources: 5,
            max_pages: 8,
            max_depth: 2,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SearchOutputPolicy {
    #[serde(default)]
    pub include_raw_content: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RetrievalPolicy {
    #[serde(default)]
    pub render_js: bool,
    #[serde(default)]
    pub must_verify: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchRequest {
    pub request_id: String,
    pub task: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(default)]
    pub mode: SearchMode,
    #[serde(default)]
    pub filters: SearchFilters,
    #[serde(default)]
    pub budget: SearchBudget,
    #[serde(default)]
    pub output: SearchOutputPolicy,
    #[serde(default)]
    pub retrieval: RetrievalPolicy,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchResult {
    pub request_id: String,
    pub query_plan: Vec<SearchQuerySpec>,
    pub sources: Vec<ResearchSourceRecord>,
    pub evidence: Vec<EvidenceRecord>,
    pub claims: Vec<VerifiedClaim>,
    pub open_questions: Vec<String>,
    pub failures: Vec<WebFailure>,
    pub limits: ResearchLimits,
    pub telemetry: WebSearchTelemetry,
    #[serde(default)]
    pub project_candidates: Vec<ProjectCandidate>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerifiedClaim {
    pub text: String,
    pub source_ids: Vec<String>,
    pub confidence: f64,
    pub needs_verification: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectCandidate {
    pub name: String,
    pub repo_url: Option<String>,
    pub homepage: Option<String>,
    pub license: Option<String>,
    pub stars: Option<u64>,
    pub last_release: Option<String>,
    pub primary_language: Option<String>,
    pub paper_url: Option<String>,
    pub demo_url: Option<String>,
    pub docs_url: Option<String>,
    pub signals: Vec<String>,
    pub score: f64,
    pub source_id: String,
}

impl SearchRequest {
    pub fn into_research_request(self) -> WebResearchRequest {
        WebResearchRequest {
            task: self.task,
            query: self.query,
            mode: self.mode,
            language: self.filters.language,
            region: self.filters.region,
            freshness: self.filters.freshness,
            allowed_domains: self.filters.allowed_domains,
            blocked_domains: self.filters.blocked_domains,
            max_sources: self.budget.max_sources,
            max_pages: self.budget.max_pages,
            search_depth: match self.mode {
                SearchMode::Quick => "quick",
                SearchMode::DeepDocs => "deep",
                _ => "standard",
            }
            .to_owned(),
            include_raw_content: self.output.include_raw_content,
        }
    }
}

impl SearchResult {
    pub fn from_research_result(request_id: String, result: WebResearchResult) -> Self {
        Self {
            request_id,
            query_plan: result.query_plan,
            sources: result.sources,
            evidence: result.facts,
            claims: Vec::new(),
            open_questions: result.open_questions,
            failures: result.failures,
            limits: result.limits,
            telemetry: result.telemetry,
            project_candidates: result.project_candidates,
        }
    }
}
