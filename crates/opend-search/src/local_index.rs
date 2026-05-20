use std::collections::BTreeMap;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::{
    engine::{
        EvidenceLocator, EvidenceRecord, ResearchSourceRecord, SourceFetchStatus, SourceState,
        SourceTrust,
    },
    parse::truncate,
};

const DEFAULT_MAX_RESULTS: usize = 10;
const DEFAULT_MAX_EVIDENCE_CHARS: usize = 500;

#[derive(Clone, Debug, Default)]
pub struct LocalSearchIndex {
    documents: BTreeMap<String, IndexedLocalDocument>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalIndexDocument {
    pub source_id: String,
    pub uri: String,
    pub title: Option<String>,
    pub source_type: String,
    pub trust: SourceTrust,
    pub modified_at: Option<String>,
    pub content_hash: Option<String>,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalIndexQuery {
    pub query: String,
    pub max_results: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalIndexRegistration {
    pub source_id: String,
    pub status: LocalIndexUpsertStatus,
    pub content_hash: String,
    pub modified_at: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalIndexUpsertStatus {
    Inserted,
    Updated,
    Unchanged,
}

#[derive(Clone, Debug)]
struct IndexedLocalDocument {
    source_id: String,
    uri: String,
    title: Option<String>,
    source_type: String,
    trust: SourceTrust,
    modified_at: Option<String>,
    content_hash: String,
    content: String,
    normalized_title: String,
    normalized_content: String,
}

#[derive(Clone, Debug)]
struct ScoredLocalDocument<'a> {
    document: &'a IndexedLocalDocument,
    score: f64,
    snippet: String,
}

impl LocalSearchIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn source_count(&self) -> usize {
        self.documents.len()
    }

    pub fn register_document(&mut self, document: LocalIndexDocument) -> LocalIndexRegistration {
        let content_hash = document
            .content_hash
            .clone()
            .unwrap_or_else(|| stable_content_hash(&document.content));
        let status = match self.documents.get(&document.source_id) {
            Some(existing)
                if existing.content_hash == content_hash
                    && existing.modified_at == document.modified_at =>
            {
                LocalIndexUpsertStatus::Unchanged
            }
            Some(_) => LocalIndexUpsertStatus::Updated,
            None => LocalIndexUpsertStatus::Inserted,
        };

        if status != LocalIndexUpsertStatus::Unchanged {
            self.documents.insert(
                document.source_id.clone(),
                IndexedLocalDocument::from_document(document.clone(), content_hash.clone()),
            );
        }

        LocalIndexRegistration {
            source_id: document.source_id,
            status,
            content_hash,
            modified_at: document.modified_at,
        }
    }

    pub fn remove_source(&mut self, source_id: &str) -> bool {
        self.documents.remove(source_id).is_some()
    }

    pub fn query(&self, request: LocalIndexQuery) -> Vec<ResearchSourceRecord> {
        let tokens = query_tokens(&request.query);
        if tokens.is_empty() {
            return Vec::new();
        }
        let max_results = request.max_results.clamp(1, DEFAULT_MAX_RESULTS);
        let mut scored = self
            .documents
            .values()
            .filter_map(|document| score_document(document, &request.query, &tokens))
            .collect::<Vec<_>>();
        scored.sort_by(|left, right| {
            right
                .score
                .partial_cmp(&left.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.document.uri.cmp(&right.document.uri))
        });
        scored
            .into_iter()
            .take(max_results)
            .map(local_source_record)
            .collect()
    }
}

impl LocalIndexDocument {
    pub fn new(
        source_id: impl Into<String>,
        uri: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            source_id: source_id.into(),
            uri: uri.into(),
            title: None,
            source_type: "local_document".to_owned(),
            trust: SourceTrust::TrustedLocalFile,
            modified_at: None,
            content_hash: None,
            content: content.into(),
        }
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn with_source_type(mut self, source_type: impl Into<String>) -> Self {
        self.source_type = source_type.into();
        self
    }

    pub fn with_trust(mut self, trust: SourceTrust) -> Self {
        self.trust = trust;
        self
    }

    pub fn with_modified_at(mut self, modified_at: impl Into<String>) -> Self {
        self.modified_at = Some(modified_at.into());
        self
    }
}

impl LocalIndexQuery {
    pub fn new(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            max_results: DEFAULT_MAX_RESULTS,
        }
    }

    pub fn with_max_results(mut self, max_results: usize) -> Self {
        self.max_results = max_results;
        self
    }
}

impl IndexedLocalDocument {
    fn from_document(document: LocalIndexDocument, content_hash: String) -> Self {
        Self {
            source_id: document.source_id,
            uri: document.uri,
            normalized_title: document
                .title
                .as_deref()
                .map(normalize_search_text)
                .unwrap_or_default(),
            normalized_content: normalize_search_text(&document.content),
            title: document.title,
            source_type: document.source_type,
            trust: document.trust,
            modified_at: document.modified_at,
            content_hash,
            content: document.content,
        }
    }
}

fn score_document<'a>(
    document: &'a IndexedLocalDocument,
    query: &str,
    tokens: &[String],
) -> Option<ScoredLocalDocument<'a>> {
    let normalized_query = normalize_search_text(query);
    let mut score = 0.0;
    if !normalized_query.is_empty() && document.normalized_content.contains(&normalized_query) {
        score += 6.0;
    }
    if !normalized_query.is_empty() && document.normalized_title.contains(&normalized_query) {
        score += 4.0;
    }
    for token in tokens {
        if document.normalized_title.contains(token) {
            score += 3.0;
        }
        score += document.normalized_content.matches(token).count() as f64;
    }
    (score > 0.0).then(|| ScoredLocalDocument {
        document,
        score,
        snippet: best_snippet(&document.content, tokens),
    })
}

fn local_source_record(hit: ScoredLocalDocument<'_>) -> ResearchSourceRecord {
    let source_id = hit.document.source_id.clone();
    let retrieved_at = Utc::now().to_rfc3339();
    ResearchSourceRecord {
        source_id: source_id.clone(),
        url: hit.document.uri.clone(),
        canonical_url: hit.document.uri.clone(),
        title: hit.document.title.clone(),
        provider_ids: vec!["local_index".to_owned()],
        source_type: hit.document.source_type.clone(),
        trust: hit.document.trust,
        fetch_status: SourceFetchStatus::Fetched,
        source_state: SourceState::Fetched,
        needs_verification: false,
        fetched_at: Some(retrieved_at.clone()),
        retrieved_at: Some(retrieved_at),
        published_at: hit.document.modified_at.clone(),
        score: hit.score,
        signals: vec![
            "local_index".to_owned(),
            format!("content_hash:{}", hit.document.content_hash),
        ],
        evidence: vec![EvidenceRecord {
            evidence_id: format!("{source_id}:local-index-0"),
            source_id,
            kind: "quote".to_owned(),
            text: truncate(hit.snippet, DEFAULT_MAX_EVIDENCE_CHARS),
            section: None,
            locator: EvidenceLocator {
                kind: "local_index".to_owned(),
                value: hit.document.uri.clone(),
            },
            confidence: 0.8,
            char_range: None,
            needs_verification: false,
        }],
        raw_content: None,
    }
}

fn best_snippet(content: &str, tokens: &[String]) -> String {
    content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .max_by_key(|line| {
            let normalized = normalize_search_text(line);
            tokens
                .iter()
                .map(|token| normalized.matches(token).count())
                .sum::<usize>()
        })
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| truncate(content.to_owned(), DEFAULT_MAX_EVIDENCE_CHARS))
}

fn query_tokens(query: &str) -> Vec<String> {
    normalize_search_text(query)
        .split_whitespace()
        .map(str::to_owned)
        .filter(|token| token.len() > 1)
        .collect()
}

fn normalize_search_text(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(&ch) {
                ch.to_lowercase().collect::<String>()
            } else {
                " ".to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn stable_content_hash(content: &str) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in content.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_index_returns_trusted_fetched_source_records() {
        let mut index = LocalSearchIndex::new();
        let registration = index.register_document(
            LocalIndexDocument::new(
                "workspace:src/search.rs",
                "file:///workspace/src/search.rs",
                "SearchRuntimeConfig provider readiness is reported by provider_status.",
            )
            .with_title("search.rs")
            .with_source_type("workspace_file")
            .with_modified_at("2026-05-20T00:00:00Z"),
        );

        assert_eq!(registration.status, LocalIndexUpsertStatus::Inserted);
        let results = index.query(LocalIndexQuery::new("provider readiness").with_max_results(3));

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_ids, ["local_index"]);
        assert_eq!(results[0].source_type, "workspace_file");
        assert_eq!(results[0].trust, SourceTrust::TrustedLocalFile);
        assert_eq!(results[0].source_state, SourceState::Fetched);
        assert!(!results[0].needs_verification);
        assert!(!results[0].evidence[0].needs_verification);
        assert!(results[0].evidence[0].text.contains("provider readiness"));
    }

    #[test]
    fn local_index_reports_unchanged_for_same_mtime_and_hash() {
        let mut index = LocalSearchIndex::new();
        let document = LocalIndexDocument::new("doc", "file:///doc.md", "same content")
            .with_modified_at("2026-05-20T00:00:00Z");

        let first = index.register_document(document.clone());
        let second = index.register_document(document);

        assert_eq!(first.status, LocalIndexUpsertStatus::Inserted);
        assert_eq!(second.status, LocalIndexUpsertStatus::Unchanged);
        assert_eq!(first.content_hash, second.content_hash);
        assert_eq!(index.source_count(), 1);
    }

    #[test]
    fn local_index_updates_when_content_changes() {
        let mut index = LocalSearchIndex::new();
        let first = index.register_document(LocalIndexDocument::new(
            "doc",
            "file:///doc.md",
            "old alpha content",
        ));
        let second = index.register_document(LocalIndexDocument::new(
            "doc",
            "file:///doc.md",
            "new beta content",
        ));

        assert_eq!(first.status, LocalIndexUpsertStatus::Inserted);
        assert_eq!(second.status, LocalIndexUpsertStatus::Updated);
        assert_ne!(first.content_hash, second.content_hash);
        assert!(index.query(LocalIndexQuery::new("beta")).len() == 1);
        assert!(index.query(LocalIndexQuery::new("alpha")).is_empty());
    }

    #[test]
    fn local_index_preserves_utf8_cjk_queries() {
        let mut index = LocalSearchIndex::new();
        index.register_document(LocalIndexDocument::new(
            "docs:agent",
            "file:///docs/agent.md",
            "AI Agent 最新论文 工业实践 需要本地证据链。",
        ));

        let results = index.query(LocalIndexQuery::new("最新论文 工业实践"));

        assert_eq!(results.len(), 1);
        assert!(results[0].evidence[0].text.contains("工业实践"));
    }
}
