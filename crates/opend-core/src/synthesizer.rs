//! Final answer guard and lightweight synthesis helpers.

use opend_credentials::redact_text;

const BLOCKED_PHRASES: &[&str] = &[
    "Evidence checked",
    "Verification passed",
    "Reduced ",
    "worker result(s)",
    "raw reducer summary",
    "raw verifier report",
    "reducer boilerplate",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SynthesisResult {
    pub answer: String,
    pub filtered_lines: usize,
}

pub fn guard_final_answer(input: &str) -> SynthesisResult {
    let mut filtered_lines = 0usize;
    let answer = input
        .lines()
        .filter_map(|line| {
            if should_filter_line(line) {
                filtered_lines += 1;
                None
            } else {
                Some(redact_text(line))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned();

    SynthesisResult {
        answer,
        filtered_lines,
    }
}

fn should_filter_line(line: &str) -> bool {
    BLOCKED_PHRASES.iter().any(|phrase| line.contains(phrase))
        || line.trim_start().starts_with("{\"audit\"")
        || line.trim_start().starts_with("{\"reducer\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesizer_filters_internal_audit_lines() {
        let result = guard_final_answer(
            "Done\nEvidence checked\nVerification passed\nReduced 1 worker result(s)\n",
        );

        assert_eq!(result.answer, "Done");
        assert_eq!(result.filtered_lines, 3);
    }

    #[test]
    fn synthesizer_redacts_secrets() {
        let result = guard_final_answer("api key sk-test-secret\nFinal answer");

        assert!(result.answer.contains("[REDACTED]"));
        assert!(result.answer.contains("Final answer"));
    }
}
