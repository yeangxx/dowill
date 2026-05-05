use opend_protocol::{
    ExecutionMode, ExecutionProfile, ExecutionProfileKind, MessageAttachment, RouteDecision,
    RouteKind, RouteSignals, Session,
};

#[derive(Clone, Debug)]
pub struct RouteInput<'a> {
    pub session: &'a Session,
    pub input: &'a str,
    pub attachments: &'a [MessageAttachment],
    pub project_root: &'a str,
}

pub trait Router: Send + Sync {
    fn route(&self, input: RouteInput<'_>, profile: &ExecutionProfile) -> RouteDecision;
}

#[derive(Clone, Debug, Default)]
pub struct HeuristicRouter;

impl Router for HeuristicRouter {
    fn route(&self, input: RouteInput<'_>, profile: &ExecutionProfile) -> RouteDecision {
        let mentioned_paths = extract_path_like_tokens(input.input);
        let likely_mutation = looks_like_mutation(input.input);
        let estimated_file_count = mentioned_paths.len().max(input.attachments.len()) as u32;

        let signals = RouteSignals {
            input_chars: input.input.chars().count(),
            attachment_count: input.attachments.len(),
            mentioned_paths,
            estimated_file_count,
            likely_mutation,
            confidence: route_confidence(input.session.messages.len(), input.project_root),
        };

        let scope_count = estimated_file_count as usize;
        let has_sequential_cue = looks_sequential(input.input);
        let (route_kind, execution_mode, planner_required, reason) = match profile.kind {
            ExecutionProfileKind::Normal => (
                RouteKind::Direct,
                ExecutionMode::Direct,
                false,
                "normal profile uses direct execution".to_owned(),
            ),
            _ if likely_mutation || looks_permission_sensitive(input.input) => (
                RouteKind::Direct,
                ExecutionMode::Direct,
                false,
                "mutation or permission-sensitive work uses direct execution".to_owned(),
            ),
            ExecutionProfileKind::Fast if scope_count >= 2 => (
                RouteKind::LightweightPlan,
                ExecutionMode::Parallel,
                true,
                "fast profile selected lightweight bounded parallel execution".to_owned(),
            ),
            ExecutionProfileKind::Faster if scope_count >= 2 && has_sequential_cue => (
                RouteKind::FullPlan,
                ExecutionMode::Sequential,
                true,
                "faster profile selected sequential planned execution".to_owned(),
            ),
            ExecutionProfileKind::Faster if scope_count >= 2 => (
                RouteKind::FullPlan,
                ExecutionMode::Parallel,
                true,
                "faster profile selected bounded parallel planned execution".to_owned(),
            ),
            _ => (
                RouteKind::Direct,
                ExecutionMode::Direct,
                false,
                "heuristics selected direct execution".to_owned(),
            ),
        };

        RouteDecision {
            profile: profile.kind,
            route_kind,
            execution_mode,
            planner_required,
            signals,
            reason,
        }
    }
}

fn route_confidence(message_count: usize, project_root: &str) -> f32 {
    if message_count > 0 && !project_root.trim().is_empty() {
        0.75
    } else {
        0.65
    }
}

fn looks_like_mutation(input: &str) -> bool {
    let lower = input.to_ascii_lowercase();
    [
        "edit",
        "write",
        "modify",
        "fix",
        "patch",
        "delete",
        "rename",
        "implement",
        "create",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn looks_permission_sensitive(input: &str) -> bool {
    let lower = input.to_ascii_lowercase();
    ["run ", "execute", "shell", "permission", "approve", "sudo"]
        .iter()
        .any(|needle| lower.contains(needle))
}

fn looks_sequential(input: &str) -> bool {
    let lower = input.to_ascii_lowercase();
    ["then", "after", "before", "first", "second", "step by step"]
        .iter()
        .any(|needle| lower.contains(needle))
}

fn extract_path_like_tokens(input: &str) -> Vec<String> {
    input
        .split_whitespace()
        .filter(|token| {
            token.contains('/')
                || token.contains('\\')
                || token.ends_with(".rs")
                || token.ends_with(".ts")
                || token.ends_with(".tsx")
        })
        .map(|token| {
            token
                .trim_matches(|c: char| c == ',' || c == '.' || c == '`')
                .to_owned()
        })
        .filter(|token| !token.is_empty())
        .collect()
}
