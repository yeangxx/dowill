use async_trait::async_trait;
use futures_util::StreamExt;
use opend_model::{ModelError, ModelEvent, ModelProvider, ModelRequest, ToolChoice};
use opend_protocol::{
    ErrorCode, ErrorEnvelope, Message, MessageRole, SessionId, TaskNode, WorkerResult,
};
use std::sync::Arc;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub struct WorkerInput {
    pub session_id: SessionId,
    pub project_root: String,
    pub user_input: String,
    pub task: TaskNode,
    pub context_messages: Vec<Message>,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
}

#[derive(Debug, Error)]
pub enum TaskExecutionError {
    #[error("task execution cancelled")]
    Cancelled,
    #[error("worker model error: {0}")]
    Model(String),
    #[error("worker returned invalid structured output: {0}")]
    InvalidOutput(String),
    #[error("worker runtime error: {0}")]
    Runtime(String),
}

impl TaskExecutionError {
    pub fn envelope(&self) -> ErrorEnvelope {
        let code = match self {
            TaskExecutionError::Cancelled => ErrorCode::Runtime,
            TaskExecutionError::Model(_) => ErrorCode::Model,
            TaskExecutionError::InvalidOutput(_) | TaskExecutionError::Runtime(_) => {
                ErrorCode::Runtime
            }
        };
        ErrorEnvelope::new(code, self.to_string())
    }
}

#[async_trait]
pub trait Worker: Send + Sync {
    async fn execute(
        &self,
        input: WorkerInput,
        cancellation: CancellationToken,
    ) -> Result<WorkerResult, TaskExecutionError>;
}

#[derive(Clone)]
pub struct ModelWorker {
    model: Arc<dyn ModelProvider>,
}

impl ModelWorker {
    pub fn new(model: Arc<dyn ModelProvider>) -> Self {
        Self { model }
    }
}

#[async_trait]
impl Worker for ModelWorker {
    async fn execute(
        &self,
        input: WorkerInput,
        cancellation: CancellationToken,
    ) -> Result<WorkerResult, TaskExecutionError> {
        if cancellation.is_cancelled() {
            return Err(TaskExecutionError::Cancelled);
        }

        let mut messages = input.context_messages.clone();
        messages.push(Message {
            role: MessageRole::User,
            content: Some(worker_prompt(&input)),
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        });

        let request = ModelRequest {
            messages,
            tools: Vec::new(),
            temperature: input.temperature.or(Some(0.0)),
            max_tokens: input.max_tokens,
            tool_choice: ToolChoice::Auto,
        };
        let mut stream = self
            .model
            .stream_chat(request, cancellation.clone())
            .await
            .map_err(model_error)?;

        let mut text = String::new();
        let mut final_content = None;
        while let Some(event) = stream.next().await {
            match event.map_err(model_error)? {
                ModelEvent::TextDelta(delta) => text.push_str(&delta),
                ModelEvent::Done(completion) => {
                    final_content = completion.message.content;
                    break;
                }
                ModelEvent::Usage(_)
                | ModelEvent::ToolCallDelta(_)
                | ModelEvent::ToolCallCompleted(_) => {}
            }
        }

        let raw = final_content
            .filter(|content| !content.trim().is_empty())
            .unwrap_or(text);
        let json = strip_json_fence(raw.trim());
        let mut result: WorkerResult = serde_json::from_str(json)
            .map_err(|error| TaskExecutionError::InvalidOutput(error.to_string()))?;
        result.task_id = input.task.task_id;
        Ok(result)
    }
}

fn model_error(error: ModelError) -> TaskExecutionError {
    match error {
        ModelError::Cancelled => TaskExecutionError::Cancelled,
        other => TaskExecutionError::Model(other.to_string()),
    }
}

fn strip_json_fence(text: &str) -> &str {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("```json") {
        return rest.trim().trim_end_matches("```").trim();
    }
    if let Some(rest) = text.strip_prefix("```") {
        return rest.trim().trim_end_matches("```").trim();
    }
    text
}

fn worker_prompt(input: &WorkerInput) -> String {
    format!(
        r#"You are a scoped analysis worker. Do not call tools. Analyze only the assigned scope.

Project root: {project_root}
User request: {user_input}
Task goal: {task_goal}
Task scope paths: {paths}
Task scope attachments: {attachments}
Done criteria: {criteria}

Return only JSON with this shape:
{{
  "task_id": "{task_id}",
  "summary": "short task summary",
  "findings": [{{"title": "...", "detail": "...", "severity": "low|medium|high"}}],
  "evidence": [{{"source": "...", "path": "...", "quote": "..."}}],
  "touched_files": ["path"],
  "risks": [{{"title": "...", "detail": "...", "severity": "low|medium|high"}}],
  "confidence": 0.0,
  "unmet_criteria": ["criterion"]
}}"#,
        project_root = input.project_root,
        user_input = input.user_input,
        task_goal = input.task.goal,
        paths = input.task.input_scope.paths.join(", "),
        attachments = input.task.input_scope.attachments.join(", "),
        criteria = input.task.done_criteria.join("; "),
        task_id = input.task.task_id.as_str(),
    )
}
