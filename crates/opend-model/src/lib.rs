//! Model provider boundary and the first OpenAI-compatible streaming provider.

use async_stream::stream;
use async_trait::async_trait;
use futures_core::Stream;
use futures_util::StreamExt;
use opend_protocol::{Message, MessageRole, TokenUsage, ToolCall, ToolCallInfo, ToolDefinition};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{collections::BTreeMap, collections::BTreeSet, fmt, pin::Pin, time::Duration};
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

#[derive(Clone)]
pub struct OpenAICompatibleConfig {
    pub api_key: String,
    pub api_base: String,
    pub model: String,
    pub timeout: Duration,
    pub max_retries: usize,
}

impl fmt::Debug for OpenAICompatibleConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OpenAICompatibleConfig")
            .field("api_key", &"[REDACTED]")
            .field("api_base", &self.api_base)
            .field("model", &self.model)
            .field("timeout", &self.timeout)
            .field("max_retries", &self.max_retries)
            .finish()
    }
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
        self.request_body_with_stream(request, true)
    }

    fn request_body_with_stream(&self, request: &ModelRequest, stream: bool) -> Value {
        self.request_body_with_stream_schema(request, stream, ToolSchemaMode::Strict)
    }

    fn request_body_with_stream_schema(
        &self,
        request: &ModelRequest,
        stream: bool,
        schema_mode: ToolSchemaMode,
    ) -> Value {
        let mut body = json!({
            "model": &self.config.model,
            "stream": stream,
            "messages": request.messages.iter().map(openai_message).collect::<Vec<_>>(),
        });
        if stream {
            body["stream_options"] = json!({"include_usage": true});
        }

        if !request.tools.is_empty() {
            body["tools"] = Value::Array(
                request
                    .tools
                    .iter()
                    .map(|tool| match schema_mode {
                        ToolSchemaMode::Strict => openai_tool(tool),
                        ToolSchemaMode::Compatible => {
                            openai_tool_with_mode(tool, ToolSchemaMode::Compatible)
                        }
                    })
                    .collect(),
            );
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

    pub async fn smoke_test(&self, tools: Vec<ToolDefinition>) -> ModelResult<()> {
        let request = ModelRequest {
            messages: vec![Message {
                role: MessageRole::User,
                content: Some("Reply with ok.".to_owned()),
                tool_calls: Vec::new(),
                tool_call_id: None,
            }],
            tools,
            temperature: Some(0.0),
            max_tokens: Some(8),
        };
        let body = self.request_body_with_stream_schema(&request, false, ToolSchemaMode::Strict);
        match self.send_smoke_request(body).await {
            Err(ModelError::HttpStatus { status, body })
                if should_retry_with_compatible_tool_schema(status, &body) =>
            {
                self.send_smoke_request(self.request_body_with_stream_schema(
                    &request,
                    false,
                    ToolSchemaMode::Compatible,
                ))
                .await
            }
            result => result,
        }
    }

    async fn send_smoke_request(&self, body: Value) -> ModelResult<()> {
        let mut builder = self
            .client
            .post(self.config.chat_completions_url())
            .json(&body);
        if !self.config.api_key.trim().is_empty() {
            builder = builder.bearer_auth(&self.config.api_key);
        }
        let response = builder.send().await?;
        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let body = response
                .text()
                .await
                .unwrap_or_else(|error| error.to_string());
            Err(ModelError::HttpStatus { status, body })
        }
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
        let response = match self.send_stream_request(body, &cancellation).await {
            Err(ModelError::HttpStatus { status, body })
                if should_retry_with_compatible_tool_schema(status, &body) =>
            {
                self.send_stream_request(
                    self.request_body_with_stream_schema(
                        &request,
                        true,
                        ToolSchemaMode::Compatible,
                    ),
                    &cancellation,
                )
                .await?
            }
            result => result?,
        };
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolSchemaMode {
    Strict,
    Compatible,
}

fn openai_tool(tool: &ToolDefinition) -> Value {
    openai_tool_with_mode(tool, ToolSchemaMode::Strict)
}

fn openai_tool_with_mode(tool: &ToolDefinition, schema_mode: ToolSchemaMode) -> Value {
    let mut function = json!({
        "name": &tool.name,
        "description": &tool.description,
        "parameters": match schema_mode {
            ToolSchemaMode::Strict => openai_strict_schema(&tool.parameters_schema),
            ToolSchemaMode::Compatible => openai_compatible_schema(&tool.parameters_schema),
        },
    });
    if schema_mode == ToolSchemaMode::Strict {
        function["strict"] = Value::Bool(true);
    }
    json!({
        "type": "function",
        "function": function
    })
}

fn openai_strict_schema(schema: &Value) -> Value {
    strict_schema_value(schema, false)
}

fn openai_compatible_schema(schema: &Value) -> Value {
    let Some(object) = schema.as_object() else {
        return json!({"type": "object", "properties": {}});
    };
    if object.get("type").and_then(Value::as_str) != Some("object") {
        return schema.clone();
    }
    let mut output = Map::new();
    output.insert("type".to_owned(), Value::String("object".to_owned()));
    if let Some(properties) = object.get("properties") {
        if let Some(properties) = properties.as_object() {
            output.insert(
                "properties".to_owned(),
                Value::Object(
                    properties
                        .iter()
                        .map(|(property_name, property_schema)| {
                            (
                                property_name.clone(),
                                compatible_schema_value(property_schema),
                            )
                        })
                        .collect(),
                ),
            );
        } else {
            output.insert("properties".to_owned(), properties.clone());
        }
    } else {
        output.insert("properties".to_owned(), Value::Object(Map::new()));
    }
    if let Some(required) = object.get("required") {
        output.insert("required".to_owned(), required.clone());
    }
    Value::Object(output)
}

fn compatible_schema_value(schema: &Value) -> Value {
    let Some(object) = schema.as_object() else {
        return schema.clone();
    };
    let mut output = Map::new();
    for (key, value) in object {
        if !is_supported_schema_keyword(key) && !matches!(key.as_str(), "required") {
            continue;
        }
        if key == "properties" {
            let Some(properties) = value.as_object() else {
                output.insert(key.clone(), value.clone());
                continue;
            };
            output.insert(
                key.clone(),
                Value::Object(
                    properties
                        .iter()
                        .map(|(property_name, property_schema)| {
                            (
                                property_name.clone(),
                                compatible_schema_value(property_schema),
                            )
                        })
                        .collect(),
                ),
            );
            continue;
        }
        if key == "items" {
            output.insert(key.clone(), compatible_schema_value(value));
            continue;
        }
        output.insert(key.clone(), value.clone());
    }
    Value::Object(output)
}

fn strict_schema_value(schema: &Value, nullable: bool) -> Value {
    let Some(object) = schema.as_object() else {
        return schema.clone();
    };
    let original_required = object
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<BTreeSet<_>>();

    let mut output = Map::new();
    for (key, value) in object {
        if matches!(key.as_str(), "required" | "additionalProperties") {
            continue;
        }
        if !is_supported_schema_keyword(key) {
            continue;
        }
        if key == "properties" {
            let Some(properties) = value.as_object() else {
                output.insert(key.clone(), value.clone());
                continue;
            };
            let mut normalized = Map::new();
            for (property_name, property_schema) in properties {
                normalized.insert(
                    property_name.clone(),
                    strict_schema_value(
                        property_schema,
                        !original_required.contains(property_name.as_str()),
                    ),
                );
            }
            output.insert(key.clone(), Value::Object(normalized));
            output.insert(
                "required".to_owned(),
                Value::Array(properties.keys().cloned().map(Value::String).collect()),
            );
            output.insert("additionalProperties".to_owned(), Value::Bool(false));
            continue;
        }
        if key == "items" {
            output.insert(key.clone(), strict_schema_value(value, false));
            continue;
        }
        output.insert(key.clone(), value.clone());
    }

    if nullable {
        make_nullable(&mut output);
    }
    Value::Object(output)
}

fn is_supported_schema_keyword(key: &str) -> bool {
    matches!(
        key,
        "type" | "properties" | "items" | "enum" | "description" | "anyOf"
    )
}

fn make_nullable(schema: &mut Map<String, Value>) {
    match schema.get_mut("type") {
        Some(Value::String(kind)) => {
            let kind = std::mem::take(kind);
            schema.insert(
                "type".to_owned(),
                Value::Array(vec![Value::String(kind), Value::String("null".to_owned())]),
            );
        }
        Some(Value::Array(kinds)) if !kinds.iter().any(|kind| kind.as_str() == Some("null")) => {
            kinds.push(Value::String("null".to_owned()));
        }
        _ => {}
    }
}

fn is_retryable_status(status: StatusCode) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

fn retry_delay(attempt: usize) -> Duration {
    Duration::from_millis(200 * attempt as u64)
}

fn should_retry_with_compatible_tool_schema(status: StatusCode, body: &str) -> bool {
    if !status.is_client_error()
        || matches!(
            status,
            StatusCode::UNAUTHORIZED
                | StatusCode::FORBIDDEN
                | StatusCode::NOT_FOUND
                | StatusCode::TOO_MANY_REQUESTS
        )
    {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    let schema_like = lower.contains("schema")
        || lower.contains("strict")
        || lower.contains("parameters")
        || lower.contains("additionalproperties");
    let tool_like =
        lower.contains("tool") || lower.contains("function") || lower.contains("apply_patch");
    schema_like && tool_like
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
    fn tool_schema_is_normalized_for_strict_openai_functions() {
        let tool = ToolDefinition {
            name: "apply_patch".to_owned(),
            description: "Apply patch".to_owned(),
            parameters_schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "patch": {"type": "string"},
                    "dry_run": {"type": "boolean"}
                },
                "required": ["path", "patch"]
            }),
            permission_level: PermissionLevel::Write,
        };

        let value = openai_tool(&tool);
        let parameters = &value["function"]["parameters"];

        assert_eq!(value["function"]["strict"], true);
        assert_eq!(parameters["additionalProperties"], false);
        let required = parameters["required"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect::<BTreeSet<_>>();
        assert_eq!(required, BTreeSet::from(["path", "patch", "dry_run"]));
        assert_eq!(
            parameters["properties"]["dry_run"]["type"],
            json!(["boolean", "null"])
        );
    }

    #[test]
    fn strict_tool_schema_drops_unsupported_validation_keywords() {
        let tool = ToolDefinition {
            name: "read_file".to_owned(),
            description: "Read".to_owned(),
            parameters_schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Workspace-relative path."},
                    "start_line": {"type": "integer", "minimum": 1}
                },
                "required": ["path"]
            }),
            permission_level: PermissionLevel::Read,
        };

        let value = openai_tool(&tool);
        let start_line = &value["function"]["parameters"]["properties"]["start_line"];

        assert_eq!(start_line["type"], json!(["integer", "null"]));
        assert!(start_line.get("minimum").is_none());
    }

    #[test]
    fn compatible_tool_schema_preserves_original_required_fields() {
        let tool = ToolDefinition {
            name: "apply_patch".to_owned(),
            description: "Apply patch".to_owned(),
            parameters_schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "patch": {"type": "string", "description": "Unified diff patch text."},
                    "dry_run": {"type": "boolean"},
                    "timeout": {"type": "integer", "minimum": 1}
                },
                "required": ["path", "patch"]
            }),
            permission_level: PermissionLevel::Write,
        };

        let value = openai_tool_with_mode(&tool, ToolSchemaMode::Compatible);
        let parameters = &value["function"]["parameters"];

        assert!(value["function"].get("strict").is_none());
        assert_eq!(parameters["required"], json!(["path", "patch"]));
        assert!(parameters.get("additionalProperties").is_none());
        assert_eq!(parameters["properties"]["dry_run"]["type"], "boolean");
        assert!(parameters["properties"]["timeout"].get("minimum").is_none());
    }

    #[test]
    fn schema_fallback_only_retries_tool_schema_client_errors() {
        assert!(should_retry_with_compatible_tool_schema(
            StatusCode::BAD_REQUEST,
            "Invalid schema for function apply_patch"
        ));
        assert!(should_retry_with_compatible_tool_schema(
            StatusCode::BAD_REQUEST,
            "tools[0].function.parameters is invalid"
        ));

        assert!(!should_retry_with_compatible_tool_schema(
            StatusCode::UNAUTHORIZED,
            "invalid api key"
        ));
        assert!(!should_retry_with_compatible_tool_schema(
            StatusCode::TOO_MANY_REQUESTS,
            "rate limit"
        ));
        assert!(!should_retry_with_compatible_tool_schema(
            StatusCode::NOT_FOUND,
            "model not found"
        ));
        assert!(!should_retry_with_compatible_tool_schema(
            StatusCode::BAD_REQUEST,
            "missing required field messages"
        ));
    }

    #[test]
    fn non_stream_request_body_omits_stream_options() {
        let provider =
            OpenAICompatibleProvider::new(OpenAICompatibleConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let request = ModelRequest {
            messages: vec![Message {
                role: MessageRole::User,
                content: Some("ping".to_owned()),
                tool_calls: Vec::new(),
                tool_call_id: None,
            }],
            tools: Vec::new(),
            temperature: Some(0.0),
            max_tokens: Some(8),
        };

        let body = provider.request_body_with_stream(&request, false);

        assert_eq!(body["stream"], false);
        assert!(body.get("stream_options").is_none());
    }

    #[test]
    fn config_debug_redacts_api_key() {
        let debug = format!(
            "{:?}",
            OpenAICompatibleConfig::new("sk-secret123456789", "gpt-test")
        );

        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains("sk-secret123456789"));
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
