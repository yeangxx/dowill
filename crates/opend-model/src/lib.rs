//! Model provider boundary and the first OpenAI-compatible streaming provider.

use async_stream::stream;
use async_trait::async_trait;
use futures_core::Stream;
use futures_util::StreamExt;
use opend_protocol::{Message, MessageRole, TokenUsage, ToolCall, ToolCallInfo, ToolDefinition};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, pin::Pin, time::Duration};
use thiserror::Error;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

pub type ModelResult<T> = Result<T, ModelError>;
pub type ModelEventStream = Pin<Box<dyn Stream<Item = ModelResult<ModelEvent>> + Send>>;

const DEFAULT_API_BASE: &str = "https://api.openai.com/v1";
const DEFAULT_TIMEOUT_SECS: u64 = 60;
const DEFAULT_MAX_RETRIES: usize = 2;

#[derive(Debug, Error)]
pub enum ModelError {
    #[error("model request was cancelled")]
    Cancelled,
    #[error("model request timed out")]
    Timeout,
    #[error("model provider returned status {status}: {body}")]
    HttpStatus { status: StatusCode, body: String },
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("failed to parse model stream chunk: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("tool call {id} arguments are not valid JSON: {source}")]
    InvalidToolArguments {
        id: String,
        #[source]
        source: serde_json::Error,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelRequest {
    pub messages: Vec<Message>,
    pub tools: Vec<ToolDefinition>,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
}

impl ModelRequest {
    pub fn new(messages: Vec<Message>) -> Self {
        Self {
            messages,
            tools: Vec::new(),
            temperature: None,
            max_tokens: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCallDelta {
    pub index: u64,
    pub id: Option<String>,
    pub name_delta: Option<String>,
    pub arguments_delta: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ModelEvent {
    TextDelta(String),
    ToolCallDelta(ToolCallDelta),
    ToolCallCompleted(ToolCallInfo),
    Usage(TokenUsage),
    Done(ModelCompletion),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelCompletion {
    pub message: Message,
    pub finish_reason: Option<String>,
    pub usage: Option<TokenUsage>,
}

impl ModelCompletion {
    pub fn tool_calls_as_calls(&self) -> ModelResult<Vec<ToolCall>> {
        self.message
            .tool_calls
            .iter()
            .map(parse_tool_call_info)
            .collect()
    }
}

#[async_trait]
pub trait ModelProvider: Send + Sync {
    async fn stream_chat(
        &self,
        request: ModelRequest,
        cancellation: CancellationToken,
    ) -> ModelResult<ModelEventStream>;
}

#[derive(Clone, Debug)]
pub struct OpenAICompatibleConfig {
    pub api_key: String,
    pub api_base: String,
    pub model: String,
    pub timeout: Duration,
    pub max_retries: usize,
}

impl OpenAICompatibleConfig {
    pub fn new(api_key: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            api_base: DEFAULT_API_BASE.to_owned(),
            model: model.into(),
            timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS),
            max_retries: DEFAULT_MAX_RETRIES,
        }
    }

    fn chat_completions_url(&self) -> String {
        format!("{}/chat/completions", self.api_base.trim_end_matches('/'))
    }
}

#[derive(Clone, Debug)]
pub struct OpenAICompatibleProvider {
    client: reqwest::Client,
    config: OpenAICompatibleConfig,
}

impl OpenAICompatibleProvider {
    pub fn new(config: OpenAICompatibleConfig) -> ModelResult<Self> {
        let client = reqwest::Client::builder().timeout(config.timeout).build()?;
        Ok(Self { client, config })
    }

    fn request_body(&self, request: &ModelRequest) -> Value {
        let mut body = json!({
            "model": &self.config.model,
            "stream": true,
            "stream_options": {"include_usage": true},
            "messages": request.messages.iter().map(openai_message).collect::<Vec<_>>(),
        });

        if !request.tools.is_empty() {
            body["tools"] = Value::Array(request.tools.iter().map(openai_tool).collect());
            body["tool_choice"] = Value::String("auto".to_owned());
        }
        if let Some(temperature) = request.temperature {
            body["temperature"] = json!(temperature);
        }
        if let Some(max_tokens) = request.max_tokens {
            body["max_tokens"] = json!(max_tokens);
        }

        body
    }

    async fn send_stream_request(
        &self,
        body: Value,
        cancellation: &CancellationToken,
    ) -> ModelResult<reqwest::Response> {
        let mut attempt = 0usize;
        loop {
            if cancellation.is_cancelled() {
                return Err(ModelError::Cancelled);
            }

            let mut builder = self
                .client
                .post(self.config.chat_completions_url())
                .json(&body);
            if !self.config.api_key.trim().is_empty() {
                builder = builder.bearer_auth(&self.config.api_key);
            }

            let result = tokio::select! {
                _ = cancellation.cancelled() => return Err(ModelError::Cancelled),
                result = builder.send() => result,
            };

            match result {
                Ok(response) if response.status().is_success() => return Ok(response),
                Ok(response)
                    if is_retryable_status(response.status())
                        && attempt < self.config.max_retries =>
                {
                    attempt += 1;
                    sleep(retry_delay(attempt)).await;
                }
                Ok(response) => {
                    let status = response.status();
                    let body = response
                        .text()
                        .await
                        .unwrap_or_else(|error| error.to_string());
                    return Err(ModelError::HttpStatus { status, body });
                }
                Err(error) if error.is_timeout() => return Err(ModelError::Timeout),
                Err(error) if attempt < self.config.max_retries => {
                    attempt += 1;
                    sleep(retry_delay(attempt)).await;
                    let _ = error;
                }
                Err(error) => return Err(ModelError::Http(error)),
            }
        }
    }
}

#[async_trait]
impl ModelProvider for OpenAICompatibleProvider {
    async fn stream_chat(
        &self,
        request: ModelRequest,
        cancellation: CancellationToken,
    ) -> ModelResult<ModelEventStream> {
        let body = self.request_body(&request);
        let response = self.send_stream_request(body, &cancellation).await?;
        let mut chunks = response.bytes_stream();

        let output = stream! {
            let mut buffer = String::new();
            let mut state = OpenAIStreamState::default();

            loop {
                let chunk = tokio::select! {
                    _ = cancellation.cancelled() => {
                        yield Err(ModelError::Cancelled);
                        return;
                    }
                    chunk = chunks.next() => chunk,
                };

                let Some(chunk) = chunk else {
                    break;
                };

                let bytes = match chunk {
                    Ok(bytes) => bytes,
                    Err(error) if error.is_timeout() => {
                        yield Err(ModelError::Timeout);
                        return;
                    }
                    Err(error) => {
                        yield Err(ModelError::Http(error));
                        return;
                    }
                };

                buffer.push_str(&String::from_utf8_lossy(&bytes));
                while let Some(line_end) = buffer.find('\n') {
                    let line = buffer[..line_end].trim_end_matches('\r').to_owned();
                    buffer.drain(..=line_end);

                    let Some(data) = line.strip_prefix("data:").map(str::trim) else {
                        continue;
                    };
                    if data.is_empty() {
                        continue;
                    }
                    if data == "[DONE]" {
                        yield Ok(ModelEvent::Done(state.finish()));
                        return;
                    }

                    match state.apply_json(data) {
                        Ok(events) => {
                            for event in events {
                                yield Ok(event);
                            }
                        }
                        Err(error) => {
                            yield Err(error);
                            return;
                        }
                    }
                }
            }

            yield Ok(ModelEvent::Done(state.finish()));
        };

        Ok(Box::pin(output))
    }
}

#[derive(Default)]
struct OpenAIStreamState {
    content: String,
    tool_calls: BTreeMap<u64, PartialToolCall>,
    emitted_tool_calls: Vec<u64>,
    finish_reason: Option<String>,
    usage: Option<TokenUsage>,
}

impl OpenAIStreamState {
    fn apply_json(&mut self, data: &str) -> ModelResult<Vec<ModelEvent>> {
        let chunk: OpenAIStreamChunk = serde_json::from_str(data)?;
        Ok(self.apply_chunk(chunk))
    }

    fn apply_chunk(&mut self, chunk: OpenAIStreamChunk) -> Vec<ModelEvent> {
        let mut events = Vec::new();

        if let Some(usage) = chunk.usage {
            let usage: TokenUsage = usage.into();
            self.usage = Some(usage.clone());
            events.push(ModelEvent::Usage(usage));
        }

        for choice in chunk.choices {
            if let Some(content) = choice.delta.content {
                self.content.push_str(&content);
                events.push(ModelEvent::TextDelta(content));
            }

            for delta in choice.delta.tool_calls {
                let entry = self.tool_calls.entry(delta.index).or_default();
                if let Some(id) = delta.id.as_deref() {
                    entry.id = Some(id.to_owned());
                }
                if let Some(function) = delta.function.as_ref() {
                    if let Some(name) = function.name.as_deref() {
                        entry.name.push_str(name);
                    }
                    if let Some(arguments) = function.arguments.as_deref() {
                        entry.arguments.push_str(arguments);
                    }
                }
                events.push(ModelEvent::ToolCallDelta(ToolCallDelta {
                    index: delta.index,
                    id: delta.id,
                    name_delta: delta
                        .function
                        .as_ref()
                        .and_then(|function| function.name.clone()),
                    arguments_delta: delta
                        .function
                        .as_ref()
                        .and_then(|function| function.arguments.clone()),
                }));
            }

            if let Some(reason) = choice.finish_reason {
                self.finish_reason = Some(reason);
                events.extend(self.completed_tool_call_events());
            }
        }

        events
    }

    fn completed_tool_call_events(&mut self) -> Vec<ModelEvent> {
        let mut events = Vec::new();
        for (index, partial) in &self.tool_calls {
            if self.emitted_tool_calls.contains(index) {
                continue;
            }
            self.emitted_tool_calls.push(*index);
            events.push(ModelEvent::ToolCallCompleted(
                partial.to_tool_call_info(*index),
            ));
        }
        events
    }

    fn finish(mut self) -> ModelCompletion {
        let _ = self.completed_tool_call_events();
        let tool_calls = self
            .tool_calls
            .iter()
            .map(|(index, partial)| partial.to_tool_call_info(*index))
            .collect();

        ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: if self.content.is_empty() {
                    None
                } else {
                    Some(self.content)
                },
                tool_calls,
                tool_call_id: None,
            },
            finish_reason: self.finish_reason,
            usage: self.usage,
        }
    }
}

#[derive(Default)]
struct PartialToolCall {
    id: Option<String>,
    name: String,
    arguments: String,
}

impl PartialToolCall {
    fn to_tool_call_info(&self, index: u64) -> ToolCallInfo {
        ToolCallInfo {
            id: self
                .id
                .clone()
                .unwrap_or_else(|| format!("tool_call_{index}"))
                .into(),
            name: self.name.clone(),
            arguments: self.arguments.clone(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct OpenAIStreamChunk {
    #[serde(default)]
    choices: Vec<OpenAIChoice>,
    usage: Option<OpenAIUsage>,
}

#[derive(Debug, Deserialize)]
struct OpenAIChoice {
    #[serde(default)]
    delta: OpenAIDelta,
    finish_reason: Option<String>,
}

#[derive(Default, Debug, Deserialize)]
struct OpenAIDelta {
    content: Option<String>,
    #[serde(default)]
    tool_calls: Vec<OpenAIToolCallDelta>,
}

#[derive(Debug, Deserialize)]
struct OpenAIToolCallDelta {
    index: u64,
    id: Option<String>,
    function: Option<OpenAIFunctionDelta>,
}

#[derive(Debug, Deserialize)]
struct OpenAIFunctionDelta {
    name: Option<String>,
    arguments: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct OpenAIUsage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
    #[serde(default)]
    total_tokens: u64,
}

impl From<OpenAIUsage> for TokenUsage {
    fn from(value: OpenAIUsage) -> Self {
        Self {
            prompt_tokens: value.prompt_tokens,
            completion_tokens: value.completion_tokens,
            total_tokens: value.total_tokens,
        }
    }
}

fn parse_tool_call_info(info: &ToolCallInfo) -> ModelResult<ToolCall> {
    let arguments = if info.arguments.trim().is_empty() {
        Value::Object(Default::default())
    } else {
        serde_json::from_str(&info.arguments).map_err(|source| {
            ModelError::InvalidToolArguments {
                id: info.id.as_str().to_owned(),
                source,
            }
        })?
    };

    Ok(ToolCall {
        id: info.id.clone(),
        name: info.name.clone(),
        arguments,
    })
}

fn openai_message(message: &Message) -> Value {
    let role = match &message.role {
        MessageRole::System => "system",
        MessageRole::User => "user",
        MessageRole::Assistant => "assistant",
        MessageRole::Tool => "tool",
    };

    let mut value = json!({
        "role": role,
        "content": message.content.clone().unwrap_or_default(),
    });

    if !message.tool_calls.is_empty() {
        value["tool_calls"] = Value::Array(
            message
                .tool_calls
                .iter()
                .map(|call| {
                    json!({
                        "id": call.id.as_str(),
                        "type": "function",
                        "function": {
                            "name": &call.name,
                            "arguments": &call.arguments,
                        }
                    })
                })
                .collect(),
        );
    }
    if let Some(tool_call_id) = message.tool_call_id.as_ref() {
        value["tool_call_id"] = json!(tool_call_id.as_str());
    }

    value
}

fn openai_tool(tool: &ToolDefinition) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": &tool.name,
            "description": &tool.description,
            "parameters": &tool.parameters_schema,
        }
    })
}

fn is_retryable_status(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

fn retry_delay(attempt: usize) -> Duration {
    Duration::from_millis(200 * attempt as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::{PermissionLevel, ToolCallId};

    #[test]
    fn request_body_maps_messages_and_tools_to_chat_completions_shape() {
        let provider =
            OpenAICompatibleProvider::new(OpenAICompatibleConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let request = ModelRequest {
            messages: vec![
                Message {
                    role: MessageRole::User,
                    content: Some("hello".to_owned()),
                    tool_calls: Vec::new(),
                    tool_call_id: None,
                },
                Message {
                    role: MessageRole::Tool,
                    content: Some("ok".to_owned()),
                    tool_calls: Vec::new(),
                    tool_call_id: Some(ToolCallId::from("call-1")),
                },
            ],
            tools: vec![ToolDefinition {
                name: "read_file".to_owned(),
                description: "Read a file".to_owned(),
                parameters_schema: json!({"type": "object"}),
                permission_level: PermissionLevel::Read,
            }],
            temperature: Some(0.0),
            max_tokens: Some(128),
        };

        let body = provider.request_body(&request);

        assert_eq!(body["model"], "gpt-test");
        assert_eq!(body["stream"], true);
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["messages"][1]["tool_call_id"], "call-1");
        assert_eq!(body["tools"][0]["function"]["name"], "read_file");
        assert_eq!(body["tool_choice"], "auto");
    }

    #[test]
    fn stream_state_accumulates_text_tool_calls_finish_reason_and_usage() {
        let mut state = OpenAIStreamState::default();

        let text_events = state
            .apply_json(r#"{"choices":[{"delta":{"content":"hel"},"finish_reason":null}]}"#)
            .unwrap();
        assert_eq!(text_events, vec![ModelEvent::TextDelta("hel".to_owned())]);

        let tool_start = state
            .apply_json(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","function":{"name":"read_file","arguments":"{\"path\""}}]},"finish_reason":null}]}"#)
            .unwrap();
        assert!(matches!(tool_start[0], ModelEvent::ToolCallDelta(_)));

        state
            .apply_json(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":":\"README.md\"}"}}]},"finish_reason":"tool_calls"}]}"#)
            .unwrap();
        state
            .apply_json(
                r#"{"choices":[],"usage":{"prompt_tokens":3,"completion_tokens":4,"total_tokens":7}}"#,
            )
            .unwrap();

        let completion = state.finish();
        assert_eq!(completion.finish_reason.as_deref(), Some("tool_calls"));
        assert_eq!(completion.usage.unwrap().total_tokens, 7);
        assert_eq!(completion.message.content.as_deref(), Some("hel"));
        assert_eq!(completion.message.tool_calls.len(), 1);
        assert_eq!(completion.message.tool_calls[0].name, "read_file");
        assert_eq!(
            completion.message.tool_calls[0].arguments,
            r#"{"path":"README.md"}"#
        );
    }

    #[test]
    fn completion_converts_tool_call_arguments_to_protocol_calls() {
        let completion = ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: None,
                tool_calls: vec![ToolCallInfo {
                    id: ToolCallId::from("call-1"),
                    name: "read_file".to_owned(),
                    arguments: r#"{"path":"README.md"}"#.to_owned(),
                }],
                tool_call_id: None,
            },
            finish_reason: Some("tool_calls".to_owned()),
            usage: None,
        };

        let calls = completion.tool_calls_as_calls().unwrap();

        assert_eq!(calls[0].id, ToolCallId::from("call-1"));
        assert_eq!(calls[0].name, "read_file");
        assert_eq!(calls[0].arguments["path"], "README.md");
    }
}
