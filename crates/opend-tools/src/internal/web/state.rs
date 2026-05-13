use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use super::{
    api_spec::ApiSpecSummary,
    parse::WebPage,
    score::{score_page, ScoredLink},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisitRecord {
    pub url: String,
    pub status: Option<u16>,
    pub content_type: Option<String>,
    pub depth: usize,
    pub reason: String,
    pub from_url: Option<String>,
    pub cache_hit: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    pub source_url: String,
    pub title: Option<String>,
    pub quote: String,
    pub section: Option<String>,
    pub confidence: f64,
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceRecord {
    pub url: String,
    pub title: Option<String>,
    pub score: f64,
    pub matched_signals: Vec<String>,
    pub evidence: Vec<Evidence>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebExploreResult {
    pub task: String,
    pub visited: Vec<VisitRecord>,
    pub queued: Vec<ScoredLink>,
    pub sources: Vec<SourceRecord>,
    pub facts: Vec<Evidence>,
    pub inferences: Vec<Evidence>,
    pub failures: Vec<ExploreFailure>,
    pub api_specs: Vec<ApiSpecSummary>,
    pub site_graph: BTreeMap<String, Vec<String>>,
    pub limits: ExploreLimits,
    pub stop_reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExploreFailure {
    pub error_kind: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExploreLimits {
    pub max_pages: usize,
    pub max_depth: usize,
    pub allowed_domains: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct QueueItem {
    pub url: String,
    pub depth: usize,
    pub reason: String,
    pub from_url: Option<String>,
    pub score: f64,
}

#[derive(Clone, Debug)]
pub struct WebExploreState {
    pub task: String,
    pub visited_urls: BTreeSet<String>,
    pub queued_urls: BTreeSet<String>,
    pub queued: VecDeque<QueueItem>,
    pub page_cache: BTreeMap<String, WebPage>,
    pub visited: Vec<VisitRecord>,
    pub page_summaries: BTreeMap<String, SourceRecord>,
    pub site_graph: BTreeMap<String, Vec<String>>,
    pub current_best_sources: Vec<SourceRecord>,
    pub api_specs: Vec<ApiSpecSummary>,
    pub limits: ExploreLimits,
}

impl WebExploreState {
    pub fn new(task: String, limits: ExploreLimits) -> Self {
        Self {
            task,
            visited_urls: BTreeSet::new(),
            queued_urls: BTreeSet::new(),
            queued: VecDeque::new(),
            page_cache: BTreeMap::new(),
            visited: Vec::new(),
            page_summaries: BTreeMap::new(),
            site_graph: BTreeMap::new(),
            current_best_sources: Vec::new(),
            api_specs: Vec::new(),
            limits,
        }
    }

    pub fn push_queue(&mut self, item: QueueItem) {
        if self.visited_urls.contains(&item.url) || !self.queued_urls.insert(item.url.clone()) {
            return;
        }
        self.queued.push_back(item);
        self.sort_queue();
    }

    pub fn pop_queue(&mut self) -> Option<QueueItem> {
        let item = self.queued.pop_front()?;
        self.queued_urls.remove(&item.url);
        Some(item)
    }

    pub fn record_visit(&mut self, record: VisitRecord) {
        self.visited.push(record);
    }

    pub fn record_page(&mut self, page: WebPage) {
        self.visited_urls.insert(page.final_url.clone());
        self.page_cache.insert(page.final_url.clone(), page);
    }

    pub fn record_source(&mut self, page: &WebPage) {
        let (score, reasons) = score_page(page, &self.task);
        if score <= 0.0 {
            return;
        }
        let evidence = build_evidence(page, &self.task);
        let source = SourceRecord {
            url: page.final_url.clone(),
            title: page.title.clone(),
            score,
            matched_signals: reasons,
            evidence,
        };
        self.page_summaries
            .insert(page.final_url.clone(), source.clone());
        self.current_best_sources.push(source);
        self.current_best_sources.sort_by(|left, right| {
            right
                .score
                .partial_cmp(&left.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        self.current_best_sources.truncate(10);
    }

    pub fn finish(mut self, stop_reason: String, top_k_sources: usize) -> WebExploreResult {
        self.current_best_sources.truncate(top_k_sources);
        let facts = self
            .current_best_sources
            .iter()
            .flat_map(|source| source.evidence.iter().cloned())
            .filter(|evidence| evidence.kind == "explicit")
            .collect::<Vec<_>>();
        let inferences = self
            .current_best_sources
            .iter()
            .flat_map(|source| source.evidence.iter().cloned())
            .filter(|evidence| evidence.kind == "inferred")
            .collect::<Vec<_>>();
        let queued = self
            .queued
            .into_iter()
            .map(|item| ScoredLink {
                url: item.url,
                anchor: item.reason,
                score: item.score,
                reasons: item.from_url.into_iter().collect(),
            })
            .collect();
        let failures = self
            .visited
            .iter()
            .filter_map(|record| {
                let message = record.error.clone()?;
                Some(ExploreFailure {
                    error_kind: classify_explore_error(&message).to_owned(),
                    message,
                    url: Some(record.url.clone()),
                    provider_id: None,
                })
            })
            .collect();
        WebExploreResult {
            task: self.task,
            visited: self.visited,
            queued,
            sources: self.current_best_sources,
            facts,
            inferences,
            failures,
            api_specs: self.api_specs,
            site_graph: self.site_graph,
            limits: self.limits,
            stop_reason,
        }
    }

    fn sort_queue(&mut self) {
        let mut items = self.queued.drain(..).collect::<Vec<_>>();
        items.sort_by(|left, right| {
            right
                .score
                .partial_cmp(&left.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.depth.cmp(&right.depth))
                .then_with(|| left.url.cmp(&right.url))
        });
        self.queued = items.into();
    }
}

fn classify_explore_error(error: &str) -> &'static str {
    let lower = error.to_ascii_lowercase();
    if lower.contains("unsupported url scheme") {
        "unsupported_url_scheme"
    } else if lower.contains("invalid") && lower.contains("url") {
        "invalid_url"
    } else if lower.contains("timed out") {
        "fetch_timeout"
    } else if lower.contains("too large") {
        "fetch_too_large"
    } else if lower.contains("outside allowed domains") {
        "fetch_blocked"
    } else {
        "fetch_http_error"
    }
}

fn build_evidence(page: &WebPage, task: &str) -> Vec<Evidence> {
    let keywords = super::score::task_keywords(task);
    let mut evidence = Vec::new();
    for sentence in page.text.split(['.', '\n', ';']) {
        if evidence.len() >= 4 {
            break;
        }
        let lower = sentence.to_ascii_lowercase();
        if keywords.iter().any(|keyword| lower.contains(keyword)) {
            let quote = sentence.split_whitespace().collect::<Vec<_>>().join(" ");
            if quote.len() > 24 {
                evidence.push(Evidence {
                    source_url: page.final_url.clone(),
                    title: page.title.clone(),
                    quote: super::parse::truncate(quote, 500),
                    section: nearest_section(page, &keywords),
                    confidence: 0.8,
                    kind: "explicit".to_owned(),
                });
            }
        }
    }
    if !page.api_signals.is_empty() || !page.doc_signals.is_empty() {
        evidence.push(Evidence {
            source_url: page.final_url.clone(),
            title: page.title.clone(),
            quote: format!(
                "Detected page structure signals: {}{}",
                page.doc_signals.join(", "),
                if page.api_signals.is_empty() {
                    String::new()
                } else {
                    format!("; API signals: {}", page.api_signals.join(", "))
                }
            ),
            section: None,
            confidence: 0.5,
            kind: "inferred".to_owned(),
        });
    }
    evidence
}

fn nearest_section(page: &WebPage, keywords: &[String]) -> Option<String> {
    page.headings
        .iter()
        .find(|heading| {
            let lower = heading.to_ascii_lowercase();
            keywords.iter().any(|keyword| lower.contains(keyword))
        })
        .cloned()
        .or_else(|| page.headings.first().cloned())
}
