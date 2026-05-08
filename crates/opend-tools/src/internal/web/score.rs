use serde::{Deserialize, Serialize};

use super::parse::{WebLink, WebPage};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScoredLink {
    pub url: String,
    pub anchor: String,
    pub score: f64,
    pub reasons: Vec<String>,
}

pub fn task_keywords(task: &str) -> Vec<String> {
    let mut keywords = task
        .split(|ch: char| !ch.is_alphanumeric())
        .map(|item| item.trim().to_ascii_lowercase())
        .filter(|item| item.len() >= 3)
        .collect::<Vec<_>>();
    keywords.sort();
    keywords.dedup();
    keywords
}

pub fn score_page(page: &WebPage, task: &str) -> (f64, Vec<String>) {
    let keywords = task_keywords(task);
    let mut score = 0.0;
    let mut reasons = Vec::new();
    let title = page.title.as_deref().unwrap_or_default();
    if keyword_matches(title, &keywords) > 0 {
        let hits = keyword_matches(title, &keywords);
        score += 4.0 * hits as f64;
        reasons.push(format!("title matched {hits} task keyword(s)"));
    }
    let heading_hits = keyword_matches(&page.headings.join(" "), &keywords);
    if heading_hits > 0 {
        score += 3.0 * heading_hits as f64;
        reasons.push(format!("heading matched {heading_hits} task keyword(s)"));
    }
    let text_hits = keyword_matches(&page.text, &keywords);
    if text_hits > 0 {
        score += text_hits.min(8) as f64;
        reasons.push(format!("body matched {text_hits} task keyword(s)"));
    }
    if !page.api_signals.is_empty() {
        score += 2.0 + page.api_signals.len() as f64;
        reasons.push(format!("api signals: {}", page.api_signals.join(", ")));
    }
    if !page.doc_signals.is_empty() {
        score += 1.0;
        reasons.push(format!("doc signals: {}", page.doc_signals.join(", ")));
    }
    (score, reasons)
}

pub fn rank_links(page: &WebPage, task: &str, top_k: usize) -> Vec<ScoredLink> {
    let keywords = task_keywords(task);
    let mut scored = page
        .links
        .iter()
        .map(|link| score_link(link, &keywords))
        .filter(|link| link.score > 0.0)
        .collect::<Vec<_>>();
    scored.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.url.cmp(&right.url))
    });
    scored.truncate(top_k);
    scored
}

fn score_link(link: &WebLink, keywords: &[String]) -> ScoredLink {
    let mut score = 0.0;
    let mut reasons = Vec::new();
    let anchor_hits = keyword_matches(&link.anchor, keywords);
    if anchor_hits > 0 {
        score += 5.0 * anchor_hits as f64;
        reasons.push(format!("anchor matched {anchor_hits} task keyword(s)"));
    }
    let title_hits = keyword_matches(link.title.as_deref().unwrap_or_default(), keywords);
    if title_hits > 0 {
        score += 3.0 * title_hits as f64;
        reasons.push(format!("title matched {title_hits} task keyword(s)"));
    }
    let url_hits = keyword_matches(&link.url.replace(['-', '_', '/', '.'], " "), keywords);
    if url_hits > 0 {
        score += 2.0 * url_hits as f64;
        reasons.push(format!("url matched {url_hits} task keyword(s)"));
    }
    let lower = format!("{} {}", link.url, link.anchor).to_ascii_lowercase();
    for (needle, label, weight) in [
        ("api", "api-like link", 1.0),
        ("reference", "reference link", 1.5),
        ("docs", "docs link", 1.0),
        ("guide", "guide link", 1.0),
        ("webhook", "webhook link", 2.0),
        ("upload", "upload link", 2.0),
        ("rate-limit", "rate limit link", 2.0),
        ("rate limit", "rate limit link", 2.0),
        ("auth", "auth link", 1.5),
    ] {
        if lower.contains(needle) {
            score += weight;
            reasons.push(label.to_owned());
        }
    }
    ScoredLink {
        url: link.url.clone(),
        anchor: link.anchor.clone(),
        score,
        reasons,
    }
}

fn keyword_matches(text: &str, keywords: &[String]) -> usize {
    let lower = text.to_ascii_lowercase();
    keywords
        .iter()
        .filter(|keyword| lower.contains(keyword.as_str()))
        .count()
}
