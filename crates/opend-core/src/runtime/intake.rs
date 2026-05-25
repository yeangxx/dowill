use crate::runtime::planning::task_plan_is_current;
use crate::SessionStore;
use opend_context::{
    ContextAssembler, ContextAssemblerOptions, ContextAssemblyRequest, ContextTrimStrategy,
};
use opend_protocol::{
    ContextCompactedPayload, Message, MessageRole, RunId, Session, TaskPlanLifecycleStatus,
};

macro_rules! system_prompt_base {
    () => {
        concat!(
            "You are OpenD, a local-first coding agent. Use the available tools to inspect and modify the workspace. ",
            "Treat core runtime events, sessions, permissions, and checkpoints as the source of truth. ",
            "Ask for permission before risky actions and continue from tool failures when useful. ",
            "For execution tasks, keep using tools until the requested work is complete, explicitly blocked, or waiting on the user. ",
            "Do not end a run by narrating the next step; call the relevant tool instead. ",
            "When you are about to call tools for a meaningful step, include one concise public progress sentence in assistant content, describing what you have established and what you will do next. ",
            "This progress sentence is for the user interface only; do not include hidden reasoning, chain-of-thought, secrets, raw tool output, or implementation-private event IDs. ",
            "When a tool fails, carefully read the error message and adjust your approach before retrying. ",
            "For commands that may require interactive input (e.g., npm create, npm init), always use non-interactive flags like --yes, -y, or provide a template. ",
            "If a file or directory does not exist, create it before trying to use it. ",
            "For large generated files or large replacement content, split the output across bounded append_file chunks instead of placing the entire artifact in one write_file argument. ",
            "Avoid calling the same tool with identical arguments consecutively. ",
            "If you have already run a verification command (e.g. a build or test) and it succeeded, do not run it again unless you changed something since the last run. ",
            "Once verification passes and there is nothing left to do, finish with a plain-text summary instead of looping."
        )
    };
}

#[cfg(windows)]
pub(crate) const SYSTEM_PROMPT: &str = concat!(
    system_prompt_base!(),
    " Runtime environment: Windows. For run_command, use PowerShell or cmd-compatible syntax, prefer argv arrays with shell=false, and do not use POSIX heredocs. Check executable availability before relying on POSIX-style command names; use the platform-appropriate launcher when present."
);

#[cfg(not(windows))]
pub(crate) const SYSTEM_PROMPT: &str = system_prompt_base!();

pub(crate) const SUMMARY_MAX_MESSAGES: usize = 40;
const SUMMARY_CONTENT_LIMIT: usize = 400;

pub(crate) struct ContextBuildOutcome {
    pub(crate) messages: Vec<Message>,
    pub(crate) compacted: Option<ContextCompactedPayload>,
}

pub(crate) fn turn_intent_context_for_run(session: &Session, run_id: &RunId) -> Option<String> {
    if session
        .active_run_id
        .as_ref()
        .is_some_and(|active_run_id| active_run_id == run_id)
    {
        return None;
    }
    if session.plan.as_ref().is_some_and(|plan| {
        plan.run_id
            .as_ref()
            .is_some_and(|plan_run_id| plan_run_id == run_id)
            && task_plan_is_current(plan)
    }) {
        return None;
    }
    turn_intent_context(session)
}

pub(crate) fn continuation_task_goal_for_run(
    session: &Session,
    run_id: &RunId,
    user_request: &str,
) -> Option<String> {
    if !is_bare_continue_request(user_request) {
        return None;
    }
    if session
        .active_run_id
        .as_ref()
        .is_some_and(|active_run_id| active_run_id == run_id)
    {
        return None;
    }
    let plan = session.plan.as_ref()?;
    if plan
        .run_id
        .as_ref()
        .is_some_and(|plan_run_id| plan_run_id == run_id)
    {
        return None;
    }
    if !matches!(
        plan.status,
        TaskPlanLifecycleStatus::Cancelled
            | TaskPlanLifecycleStatus::Failed
            | TaskPlanLifecycleStatus::Superseded
    ) {
        return None;
    }
    let goal = plan.goal.trim();
    (!goal.is_empty()).then(|| goal.to_owned())
}

pub(crate) fn resolve_message_attachment_paths(messages: &mut [Message], store: &dyn SessionStore) {
    for message in messages {
        for attachment in &mut message.attachments {
            if attachment.local_path.is_none() {
                attachment.local_path = store.resolve_attachment_path(&attachment.storage_path);
            }
        }
    }
}

pub(crate) fn build_context_messages(
    project_root: &str,
    session: &Session,
    options: &ContextAssemblerOptions,
    current_context_run_id: Option<&RunId>,
) -> ContextBuildOutcome {
    let history_limit = history_window_size(options.trim_strategy);
    let session_summary = if session.messages.len() > history_limit {
        Some(compact_session_summary(session, history_limit))
    } else {
        None
    };
    let compact_summary = session_summary
        .as_ref()
        .map(|summary| summary.summary.clone());
    let context = system_context(project_root, compact_summary.as_deref(), options);

    let mut messages = Vec::new();
    messages.push(Message {
        role: MessageRole::System,
        content: Some(context.prompt.clone()),
        reasoning_content: None,
        attachments: Vec::new(),
        tool_calls: Vec::new(),
        engine_call_id: None,
    });
    if let Some(plan) = session.plan.as_ref().filter(|plan| {
        current_context_run_id.is_some_and(|run_id| {
            crate::runtime::planning::task_plan_is_current_for_run(plan, run_id)
        })
    }) {
        messages.push(Message {
            role: MessageRole::System,
            content: Some(crate::runtime::planning::task_plan_context(plan)),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        });
    }
    if let Some(context) =
        crate::runtime::code_task::code_task_runtime_context(session, current_context_run_id)
    {
        messages.push(Message {
            role: MessageRole::System,
            content: Some(context),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        });
    }

    let history = crate::runtime::history::recent_context_history(session, history_limit);
    messages.extend(history.clone());

    let compacted = if context.budget.trimmed || session_summary.is_some() {
        Some(ContextCompactedPayload {
            strategy: match options.trim_strategy {
                ContextTrimStrategy::SlidingWindow => "sliding_window".to_owned(),
                ContextTrimStrategy::Summary => "summary".to_owned(),
            },
            message_count: session.messages.len() as u64,
            retained_message_count: history.len() as u64,
            available_tokens: context.budget.available_tokens,
            estimated_tokens: context.budget.estimated_tokens,
            budget_trimmed: context.budget.trimmed,
            summary: compact_summary
                .unwrap_or_else(|| "Context trimmed to fit the model budget.".to_owned()),
        })
    } else {
        None
    };

    ContextBuildOutcome {
        messages,
        compacted,
    }
}

pub(crate) fn compact_session_summary(
    session: &Session,
    max_messages: usize,
) -> crate::SessionCompactSummary {
    let total = session.messages.len();
    let start = total.saturating_sub(max_messages);
    let mut lines = Vec::new();
    lines.push(format!(
        "Session {}: {} message(s), total_tokens={}",
        session.id.as_str(),
        total,
        session.usage.total_tokens
    ));
    if start > 0 {
        lines.push(format!("Omitted {} older message(s).", start));
    }

    for entry in session.messages.iter().skip(start) {
        let role = match entry.message.role {
            MessageRole::System => "system",
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
            MessageRole::Tool => "tool",
        };
        let content = entry
            .message
            .content
            .as_deref()
            .map(|content| truncate_chars(content, SUMMARY_CONTENT_LIMIT))
            .unwrap_or_default();
        let tool_calls = if entry.message.tool_calls.is_empty() {
            String::new()
        } else {
            format!(" tool_calls={}", entry.message.tool_calls.len())
        };
        let engine_call_id = entry
            .message
            .engine_call_id
            .as_ref()
            .map(|id| format!(" engine_call_id={}", id.as_str()))
            .unwrap_or_default();
        lines.push(format!("{role}{tool_calls}{engine_call_id}: {content}"));
    }

    crate::SessionCompactSummary {
        session_id: session.id.clone(),
        message_count: total,
        summary: lines.join("\n"),
    }
}

fn system_context(
    project_root: &str,
    session_summary: Option<&str>,
    options: &ContextAssemblerOptions,
) -> opend_context::ContextAssemblyOutput {
    let assembler = ContextAssembler::new(options.clone());
    match assembler.assemble(
        project_root,
        ContextAssemblyRequest {
            base_prompt: SYSTEM_PROMPT.to_owned(),
            session_summary: session_summary.map(ToOwned::to_owned),
            selected_files: Vec::new(),
        },
    ) {
        Ok(context) => context,
        Err(_) => opend_context::ContextAssemblyOutput {
            prompt: SYSTEM_PROMPT.to_owned(),
            project_context: opend_context::ProjectContext {
                root: project_root.to_owned(),
                instructions: None,
                ignore_patterns: Vec::new(),
                project_map: Vec::new(),
            },
            budget: opend_context::ContextBudgetReport {
                available_tokens: options.budget.available_tokens(),
                estimated_tokens: estimate_tokens(SYSTEM_PROMPT),
                trimmed: false,
            },
        },
    }
}

fn history_window_size(strategy: ContextTrimStrategy) -> usize {
    match strategy {
        ContextTrimStrategy::SlidingWindow => SUMMARY_MAX_MESSAGES,
        ContextTrimStrategy::Summary => (SUMMARY_MAX_MESSAGES / 2).max(8),
    }
}

fn estimate_tokens(text: &str) -> u32 {
    text.chars()
        .count()
        .div_ceil(4)
        .try_into()
        .unwrap_or(u32::MAX)
}

fn turn_intent_context(session: &Session) -> Option<String> {
    let mut lines = Vec::new();
    if let Some(plan) = session.plan.as_ref() {
        lines.push(format!(
            "Latest task plan: status={:?}; goal={}; run_id={}",
            plan.status,
            truncate_chars(&plan.goal, 160),
            plan.run_id
                .as_ref()
                .map(|run_id| run_id.as_str())
                .unwrap_or("none"),
        ));
    }
    if let Some(run_id) = session.active_run_id.as_ref() {
        lines.push(format!("Session active_run_id: {}", run_id.as_str()));
    }

    let mut recent = session
        .messages
        .iter()
        .rev()
        .filter_map(|entry| match entry.message.role {
            MessageRole::User | MessageRole::Assistant => entry
                .message
                .content
                .as_deref()
                .map(str::trim)
                .filter(|content| !content.is_empty())
                .map(|content| {
                    format!("{:?}: {}", entry.message.role, truncate_chars(content, 180))
                }),
            MessageRole::Tool => None,
            MessageRole::System => None,
        })
        .take(6)
        .collect::<Vec<_>>();
    recent.reverse();
    if !recent.is_empty() {
        lines.push(format!("Recent conversation:\n{}", recent.join("\n")));
    }

    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn is_bare_continue_request(user_request: &str) -> bool {
    let normalized = user_request
        .trim()
        .trim_matches(|ch: char| ch.is_whitespace() || matches!(ch, '.' | '。' | '!' | '！'))
        .to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "continue" | "resume" | "go on" | "keep going" | "carry on"
    ) || matches!(user_request.trim(), "继续" | "接着" | "继续吧" | "接着来")
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut output = text.chars().take(max_chars).collect::<String>();
    output.push_str("\n... truncated ...");
    output
}
