//! Non-semantic request metrics for intent policy heuristics.
//!
//! This module deliberately avoids lexical route markers. It can answer only
//! structural questions such as "is this turn long enough that skipping the
//! model requirement analyzer would be risky?"

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RequestMetrics {
    pub(crate) non_whitespace_chars: usize,
    pub(crate) word_count: usize,
    pub(crate) cjk_chars: usize,
}

impl RequestMetrics {
    pub(crate) fn analyze(input: &str) -> Self {
        Self {
            non_whitespace_chars: input.chars().filter(|ch| !ch.is_whitespace()).count(),
            word_count: input.split_whitespace().count(),
            cjk_chars: input
                .chars()
                .filter(|ch| {
                    matches!(
                        *ch as u32,
                        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF
                    )
                })
                .count(),
        }
    }

    pub(crate) fn substantial_user_content(self) -> bool {
        self.cjk_chars >= 10 || self.non_whitespace_chars >= 40 || self.word_count > 8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_metrics_track_length_without_semantic_classification() {
        let metrics = RequestMetrics::analyze(
            "Evaluate repository risks across routing, tools, tests, and UI behavior.",
        );

        assert!(metrics.substantial_user_content());
    }

    #[test]
    fn short_request_is_not_substantial() {
        let metrics = RequestMetrics::analyze("hello");

        assert!(!metrics.substantial_user_content());
    }
}
