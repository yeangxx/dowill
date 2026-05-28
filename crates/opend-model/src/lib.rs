//! Model provider boundary and the first OpenAI-compatible streaming provider.

use async_stream::stream;
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use futures_core::Stream;
use futures_util::{stream as futures_stream, StreamExt};
use opend_protocol::{
    EngineActionDefinition, EngineCall, Message, MessageAttachment, MessageAttachmentKind,
    MessageRole, PermissionLevel, RunId, SessionId, TokenUsage, ToolCallId, ToolCallInfo,
};
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::BTreeMap, collections::BTreeSet, fmt, fs, path::Path, pin::Pin, time::Duration,
};
use thiserror::Error;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

pub type ModelResult<T> = Result<T, ModelError>;
pub type ModelEventStream = Pin<Box<dyn Stream<Item = ModelResult<ModelEvent>> + Send>>;

const DEFAULT_API_BASE: &str = "https://api.openai.com/v1";
const CHAT_COMPLETIONS_ENDPOINT: &str = "chat/completions";
const RESPONSES_ENDPOINT: &str = "responses";
const DEFAULT_TIMEOUT_SECS: u64 = 120;
const DEFAULT_STREAM_CHUNK_TIMEOUT_SECS: u64 = 120;
const DEFAULT_MAX_RETRIES: usize = 3;
const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 15;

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
    #[error("model provider error: {0}")]
    Provider(String),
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
    pub tools: Vec<EngineActionDefinition>,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    pub tool_choice: ToolChoice,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolChoice {
    #[default]
    Auto,
    Required,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolSchemaMode {
    #[default]
    Strict,
    Compatible,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelProbeCompatibility {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_instructions: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_temperature: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_max_tokens: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_stream_options: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_tool_choice: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_schema: Option<ToolSchemaMode>,
}

impl ModelProbeCompatibility {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelProbeStepStatus {
    Passed,
    Inferred,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelProbeStep {
    pub code: String,
    pub status: ModelProbeStepStatus,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelProbeReport {
    pub message: String,
    #[serde(default, skip_serializing_if = "ModelProbeCompatibility::is_default")]
    pub compatibility: ModelProbeCompatibility,
    #[serde(default)]
    pub steps: Vec<ModelProbeStep>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelCallPurpose {
    AgentTurn,
    IntentCompile,
    ToolFactory,
    CodeSynthesis,
    Summarization,
    Evaluation,
    ProviderProbe,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCallContext {
    pub session_id: SessionId,
    pub run_id: RunId,
    pub caller: String,
    pub purpose: ModelCallPurpose,
}

impl ModelCallContext {
    pub fn new(
        session_id: SessionId,
        run_id: RunId,
        caller: impl Into<String>,
        purpose: ModelCallPurpose,
    ) -> Self {
        Self {
            session_id,
            run_id,
            caller: caller.into(),
            purpose,
        }
    }

    pub fn provider_probe(caller: impl Into<String>) -> Self {
        Self::new(
            SessionId::from("provider-probe"),
            RunId::new(),
            caller,
            ModelCallPurpose::ProviderProbe,
        )
    }
}

pub trait ModelCallObserver: Send + Sync {
    fn record_model_call(&self, context: &ModelCallContext, request: &ModelRequest);
}

#[async_trait]
pub trait ModelGateway: Send + Sync {
    async fn stream_model(
        &self,
        context: ModelCallContext,
        request: ModelRequest,
        cancellation: CancellationToken,
    ) -> ModelResult<ModelEventStream>;

    async fn smoke_test(&self, tools: Vec<EngineActionDefinition>) -> ModelResult<()> {
        run_model_gateway_probe(self, tools).await
    }

    async fn smoke_test_report(
        &self,
        tools: Vec<EngineActionDefinition>,
    ) -> ModelResult<ModelProbeReport> {
        self.smoke_test(tools).await?;
        Ok(ModelProbeReport {
            message: "model.probe=ok".to_owned(),
            compatibility: ModelProbeCompatibility::default(),
            steps: Vec::new(),
        })
    }
}

#[derive(Clone)]
pub struct DefaultModelGateway {
    provider: std::sync::Arc<dyn ModelProvider>,
    observer: Option<std::sync::Arc<dyn ModelCallObserver>>,
}

impl DefaultModelGateway {
    pub fn new(provider: std::sync::Arc<dyn ModelProvider>) -> Self {
        Self {
            provider,
            observer: None,
        }
    }

    pub fn with_observer(
        provider: std::sync::Arc<dyn ModelProvider>,
        observer: std::sync::Arc<dyn ModelCallObserver>,
    ) -> Self {
        Self {
            provider,
            observer: Some(observer),
        }
    }

    pub fn provider(&self) -> &std::sync::Arc<dyn ModelProvider> {
        &self.provider
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ChatRequestCompatibility {
    tool_schema: ToolSchemaMode,
    include_temperature: bool,
    include_max_tokens: bool,
    include_stream_options: bool,
    include_tool_choice: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ResponsesRequestCompatibility {
    tool_schema: ToolSchemaMode,
    include_temperature: bool,
    include_max_tokens: bool,
    include_tool_choice: bool,
    auto_instructions: bool,
}

impl ModelRequest {
    pub fn new(messages: Vec<Message>) -> Self {
        Self {
            messages,
            tools: Vec::new(),
            temperature: None,
            max_tokens: None,
            tool_choice: ToolChoice::Auto,
        }
    }
}

impl ModelError {
    pub fn is_transient(&self) -> bool {
        match self {
            ModelError::Timeout => true,
            ModelError::HttpStatus { status, .. } => is_retryable_status(*status),
            ModelError::Http(error) => error.is_timeout() || error.is_connect(),
            _ => false,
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
    pub fn tool_calls_as_calls(&self) -> ModelResult<Vec<EngineCall>> {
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

    async fn smoke_test(&self, tools: Vec<EngineActionDefinition>) -> ModelResult<()> {
        run_model_probe(self, tools).await
    }

    async fn smoke_test_report(
        &self,
        tools: Vec<EngineActionDefinition>,
    ) -> ModelResult<ModelProbeReport> {
        self.smoke_test(tools).await?;
        Ok(ModelProbeReport {
            message: "model.probe=ok".to_owned(),
            compatibility: ModelProbeCompatibility::default(),
            steps: Vec::new(),
        })
    }
}

#[async_trait]
impl ModelGateway for DefaultModelGateway {
    async fn stream_model(
        &self,
        context: ModelCallContext,
        request: ModelRequest,
        cancellation: CancellationToken,
    ) -> ModelResult<ModelEventStream> {
        if let Some(observer) = &self.observer {
            observer.record_model_call(&context, &request);
        }
        self.provider.stream_chat(request, cancellation).await
    }

    async fn smoke_test(&self, tools: Vec<EngineActionDefinition>) -> ModelResult<()> {
        if let Some(observer) = &self.observer {
            let request = provider_text_probe_request(tools.clone());
            observer.record_model_call(
                &ModelCallContext::provider_probe("provider_smoke_test"),
                &request,
            );
        }
        self.provider.smoke_test(tools).await
    }

    async fn smoke_test_report(
        &self,
        tools: Vec<EngineActionDefinition>,
    ) -> ModelResult<ModelProbeReport> {
        if let Some(observer) = &self.observer {
            let request = provider_text_probe_request(tools.clone());
            observer.record_model_call(
                &ModelCallContext::provider_probe("provider_smoke_test_report"),
                &request,
            );
        }
        self.provider.smoke_test_report(tools).await
    }
}

#[async_trait]
impl<T> ModelGateway for T
where
    T: ModelProvider + Send + Sync + ?Sized,
{
    async fn stream_model(
        &self,
        _context: ModelCallContext,
        request: ModelRequest,
        cancellation: CancellationToken,
    ) -> ModelResult<ModelEventStream> {
        self.stream_chat(request, cancellation).await
    }
}

async fn run_model_probe<P>(provider: &P, tools: Vec<EngineActionDefinition>) -> ModelResult<()>
where
    P: ModelProvider + ?Sized,
{
    let mut stream = provider
        .stream_chat(provider_text_probe_request(tools), CancellationToken::new())
        .await?;
    drain_model_probe_stream(&mut stream).await?;

    let mut stream = provider
        .stream_chat(
            provider_tool_replay_probe_request(),
            CancellationToken::new(),
        )
        .await?;
    drain_model_probe_stream(&mut stream).await
}

async fn run_model_gateway_probe<P>(
    gateway: &P,
    tools: Vec<EngineActionDefinition>,
) -> ModelResult<()>
where
    P: ModelGateway + ?Sized,
{
    let mut stream = gateway
        .stream_model(
            ModelCallContext::provider_probe("provider_text_probe"),
            provider_text_probe_request(tools),
            CancellationToken::new(),
        )
        .await?;
    drain_model_probe_stream(&mut stream).await?;

    let mut stream = gateway
        .stream_model(
            ModelCallContext::provider_probe("provider_tool_replay_probe"),
            provider_tool_replay_probe_request(),
            CancellationToken::new(),
        )
        .await?;
    drain_model_probe_stream(&mut stream).await
}

fn provider_text_probe_request(tools: Vec<EngineActionDefinition>) -> ModelRequest {
    let mut request = ModelRequest::new(vec![Message {
        role: MessageRole::User,
        content: Some(
            "Reply with a short sentence: provider probe ok. Do not modify files.".to_owned(),
        ),
        reasoning_content: None,
        attachments: Vec::new(),
        tool_calls: Vec::new(),
        engine_call_id: None,
    }]);
    request.tools = tools;
    request.temperature = Some(0.0);
    request.max_tokens = Some(64);
    request
}

fn provider_tool_replay_probe_request() -> ModelRequest {
    let mut request = ModelRequest::new(vec![
        Message {
            role: MessageRole::User,
            content: Some("Use the provided tool result and reply: provider probe ok.".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        },
        Message {
            role: MessageRole::Assistant,
            content: None,
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: vec![ToolCallInfo {
                id: ToolCallId::from("call_opend_probe_item"),
                call_id: Some("call_opend_probe_correlation".to_owned()),
                name: "opend_probe".to_owned(),
                arguments: "{}".to_owned(),
            }],
            engine_call_id: None,
        },
        Message {
            role: MessageRole::Tool,
            content: Some("provider probe tool output".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: Some(ToolCallId::from("call_opend_probe_correlation")),
        },
        Message {
            role: MessageRole::User,
            content: Some("Reply with the exact phrase: provider probe ok.".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        },
    ]);
    request.tools = vec![EngineActionDefinition {
        name: "opend_probe".to_owned(),
        description: "No-op provider compatibility probe.".to_owned(),
        input_schema: json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        permission_level: PermissionLevel::Read,
        output_schema: serde_json::json!({"type": "object"}),
        visibility: opend_protocol::EngineActionVisibility::User,
        side_effects: Vec::new(),
        capability_tags: Vec::new(),
        engine_id: None,
    }];
    request.temperature = Some(0.0);
    request.max_tokens = Some(64);
    request
}

fn summarize_chat_compatibility(
    initial: ChatRequestCompatibility,
    compatibility: ChatRequestCompatibility,
) -> (ModelProbeCompatibility, Vec<ModelProbeStep>) {
    let mut probe = ModelProbeCompatibility::default();
    let mut steps = vec![
        ModelProbeStep {
            code: "stream_text".to_owned(),
            status: ModelProbeStepStatus::Passed,
            detail: "streaming text request passed".to_owned(),
        },
        ModelProbeStep {
            code: "tool_replay".to_owned(),
            status: ModelProbeStepStatus::Passed,
            detail: "tool result replay passed".to_owned(),
        },
    ];

    if initial.tool_schema != compatibility.tool_schema
        && compatibility.tool_schema == ToolSchemaMode::Compatible
    {
        probe.tool_schema = Some(ToolSchemaMode::Compatible);
        steps.push(ModelProbeStep {
            code: "tool_schema".to_owned(),
            status: ModelProbeStepStatus::Inferred,
            detail: "fell back to compatible tool schema".to_owned(),
        });
    }
    if initial.include_temperature && !compatibility.include_temperature {
        probe.include_temperature = Some(false);
        steps.push(ModelProbeStep {
            code: "temperature".to_owned(),
            status: ModelProbeStepStatus::Inferred,
            detail: "disabled unsupported temperature field".to_owned(),
        });
    }
    if initial.include_max_tokens && !compatibility.include_max_tokens {
        probe.include_max_tokens = Some(false);
        steps.push(ModelProbeStep {
            code: "max_tokens".to_owned(),
            status: ModelProbeStepStatus::Inferred,
            detail: "disabled unsupported max tokens field".to_owned(),
        });
    }
    if initial.include_stream_options && !compatibility.include_stream_options {
        probe.include_stream_options = Some(false);
        steps.push(ModelProbeStep {
            code: "stream_options".to_owned(),
            status: ModelProbeStepStatus::Inferred,
            detail: "disabled unsupported stream options field".to_owned(),
        });
    }
    if initial.include_tool_choice && !compatibility.include_tool_choice {
        probe.include_tool_choice = Some(false);
        steps.push(ModelProbeStep {
            code: "tool_choice".to_owned(),
            status: ModelProbeStepStatus::Inferred,
            detail: "disabled unsupported tool choice field".to_owned(),
        });
    }

    (probe, steps)
}

fn summarize_responses_compatibility(
    initial: ResponsesRequestCompatibility,
    compatibility: ResponsesRequestCompatibility,
) -> (ModelProbeCompatibility, Vec<ModelProbeStep>) {
    let mut probe = ModelProbeCompatibility::default();
    let mut steps = vec![
        ModelProbeStep {
            code: "stream_text".to_owned(),
            status: ModelProbeStepStatus::Passed,
            detail: "responses request passed".to_owned(),
        },
        ModelProbeStep {
            code: "tool_replay".to_owned(),
            status: ModelProbeStepStatus::Passed,
            detail: "responses tool result replay passed".to_owned(),
        },
    ];

    if initial.tool_schema != compatibility.tool_schema
        && compatibility.tool_schema == ToolSchemaMode::Compatible
    {
        probe.tool_schema = Some(ToolSchemaMode::Compatible);
        steps.push(ModelProbeStep {
            code: "tool_schema".to_owned(),
            status: ModelProbeStepStatus::Inferred,
            detail: "fell back to compatible tool schema".to_owned(),
        });
    }
    if !initial.auto_instructions && compatibility.auto_instructions {
        probe.auto_instructions = Some(true);
        steps.push(ModelProbeStep {
            code: "instructions".to_owned(),
            status: ModelProbeStepStatus::Inferred,
            detail: "enabled auto instructions for responses requests".to_owned(),
        });
    }
    if initial.include_temperature && !compatibility.include_temperature {
        probe.include_temperature = Some(false);
        steps.push(ModelProbeStep {
            code: "temperature".to_owned(),
            status: ModelProbeStepStatus::Inferred,
            detail: "disabled unsupported temperature field".to_owned(),
        });
    }
    if initial.include_max_tokens && !compatibility.include_max_tokens {
        probe.include_max_tokens = Some(false);
        steps.push(ModelProbeStep {
            code: "max_tokens".to_owned(),
            status: ModelProbeStepStatus::Inferred,
            detail: "disabled unsupported max tokens field".to_owned(),
        });
    }
    if initial.include_tool_choice && !compatibility.include_tool_choice {
        probe.include_tool_choice = Some(false);
        steps.push(ModelProbeStep {
            code: "tool_choice".to_owned(),
            status: ModelProbeStepStatus::Inferred,
            detail: "disabled unsupported tool choice field".to_owned(),
        });
    }

    (probe, steps)
}

async fn drain_model_probe_stream(stream: &mut ModelEventStream) -> ModelResult<()> {
    let mut saw_output = false;
    while let Some(event) = stream.next().await {
        match event? {
            ModelEvent::TextDelta(delta) => {
                if !delta.trim().is_empty() {
                    saw_output = true;
                }
            }
            ModelEvent::ToolCallDelta(_) | ModelEvent::ToolCallCompleted(_) => {
                saw_output = true;
            }
            ModelEvent::Done(completion) => {
                if saw_output
                    || completion
                        .message
                        .content
                        .as_deref()
                        .is_some_and(|content| !content.trim().is_empty())
                    || !completion.message.tool_calls.is_empty()
                {
                    return Ok(());
                }
                return Err(ModelError::Provider(
                    "model probe completed without text or tool output".to_owned(),
                ));
            }
            ModelEvent::Usage(_) => {}
        }
    }
    Err(ModelError::Provider(
        "model stream ended without a completion".to_owned(),
    ))
}

#[derive(Clone)]
pub struct OpenAICompatibleConfig {
    pub api_key: String,
    pub api_base: String,
    pub model: String,
    pub timeout: Duration,
    pub stream_chunk_timeout: Duration,
    pub max_retries: usize,
    pub endpoint_path: String,
    pub include_temperature: bool,
    pub include_max_tokens: bool,
    pub include_stream_options: bool,
    pub include_tool_choice: bool,
    pub tool_schema: ToolSchemaMode,
}

impl fmt::Debug for OpenAICompatibleConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OpenAICompatibleConfig")
            .field("api_key", &"[REDACTED]")
            .field("api_base", &self.api_base)
            .field("model", &self.model)
            .field("timeout", &self.timeout)
            .field("stream_chunk_timeout", &self.stream_chunk_timeout)
            .field("max_retries", &self.max_retries)
            .field("endpoint_path", &self.endpoint_path)
            .field("include_temperature", &self.include_temperature)
            .field("include_max_tokens", &self.include_max_tokens)
            .field("include_stream_options", &self.include_stream_options)
            .field("include_tool_choice", &self.include_tool_choice)
            .field("tool_schema", &self.tool_schema)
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
            stream_chunk_timeout: Duration::from_secs(DEFAULT_STREAM_CHUNK_TIMEOUT_SECS),
            max_retries: DEFAULT_MAX_RETRIES,
            endpoint_path: CHAT_COMPLETIONS_ENDPOINT.to_owned(),
            include_temperature: true,
            include_max_tokens: true,
            include_stream_options: true,
            include_tool_choice: true,
            tool_schema: ToolSchemaMode::Strict,
        }
    }

    fn chat_completions_url(&self) -> String {
        join_endpoint(&self.api_base, &self.endpoint_path)
    }
}

fn join_endpoint(api_base: &str, endpoint: &str) -> String {
    let base = api_base.trim_end_matches('/');
    let endpoint = endpoint.trim().trim_start_matches('/');
    if endpoint.is_empty() {
        base.to_owned()
    } else {
        format!("{base}/{endpoint}")
    }
}

#[derive(Clone, Debug)]
pub struct OpenAICompatibleProvider {
    client: reqwest::Client,
    config: OpenAICompatibleConfig,
}

impl OpenAICompatibleProvider {
    pub fn new(config: OpenAICompatibleConfig) -> ModelResult<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS))
            .build()?;
        Ok(Self { client, config })
    }

    #[cfg(test)]
    fn request_body(&self, request: &ModelRequest) -> Value {
        self.request_body_with_stream(request, true)
    }

    #[cfg(test)]
    fn request_body_with_stream(&self, request: &ModelRequest, stream: bool) -> Value {
        self.request_body_with_compatibility(request, stream, self.default_compatibility())
    }

    fn request_body_with_compatibility(
        &self,
        request: &ModelRequest,
        stream: bool,
        compatibility: ChatRequestCompatibility,
    ) -> Value {
        let mut body = json!({
            "model": &self.config.model,
            "stream": stream,
            "messages": openai_messages(&request.messages),
        });
        if stream && compatibility.include_stream_options {
            body["stream_options"] = json!({"include_usage": true});
        }

        if !request.tools.is_empty() {
            body["tools"] = Value::Array(
                request
                    .tools
                    .iter()
                    .map(|tool| match compatibility.tool_schema {
                        ToolSchemaMode::Strict => openai_tool(tool),
                        ToolSchemaMode::Compatible => {
                            openai_tool_with_mode(tool, ToolSchemaMode::Compatible)
                        }
                    })
                    .collect(),
            );
            if compatibility.include_tool_choice {
                body["tool_choice"] = openai_tool_choice(request.tool_choice);
            }
        }
        if compatibility.include_temperature {
            if let Some(temperature) = request.temperature {
                body["temperature"] = json!(temperature);
            }
        }
        if compatibility.include_max_tokens {
            if let Some(max_tokens) = request.max_tokens {
                body["max_tokens"] = json!(max_tokens);
            }
        }

        body
    }

    fn default_compatibility(&self) -> ChatRequestCompatibility {
        ChatRequestCompatibility {
            tool_schema: self.config.tool_schema,
            include_temperature: self.config.include_temperature,
            include_max_tokens: self.config.include_max_tokens,
            include_stream_options: self.config.include_stream_options,
            include_tool_choice: self.config.include_tool_choice,
        }
    }

    fn next_compatibility(
        &self,
        current: ChatRequestCompatibility,
        status: StatusCode,
        body: &str,
    ) -> Option<ChatRequestCompatibility> {
        let mut next = current;
        let mut changed = false;

        if current.tool_schema == ToolSchemaMode::Strict
            && should_retry_with_compatible_tool_schema(status, body)
        {
            next.tool_schema = ToolSchemaMode::Compatible;
            changed = true;
        }
        if current.include_temperature && should_retry_without_field(status, body, "temperature") {
            next.include_temperature = false;
            changed = true;
        }
        if current.include_max_tokens
            && (should_retry_without_field(status, body, "max_tokens")
                || should_retry_without_field(status, body, "max_completion_tokens"))
        {
            next.include_max_tokens = false;
            changed = true;
        }
        if current.include_stream_options
            && should_retry_without_field(status, body, "stream_options")
        {
            next.include_stream_options = false;
            changed = true;
        }
        if current.include_tool_choice && should_retry_without_field(status, body, "tool_choice") {
            next.include_tool_choice = false;
            changed = true;
        }

        changed.then_some(next)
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
                result = tokio::time::timeout(self.config.timeout, builder.send()) => {
                    match result {
                        Ok(result) => result,
                        Err(_) => return Err(ModelError::Timeout),
                    }
                }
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
    async fn smoke_test(&self, tools: Vec<EngineActionDefinition>) -> ModelResult<()> {
        run_model_probe(self, tools).await
    }

    async fn smoke_test_report(
        &self,
        tools: Vec<EngineActionDefinition>,
    ) -> ModelResult<ModelProbeReport> {
        let initial_compatibility = self.default_compatibility();
        let mut compatibility = initial_compatibility;

        let mut stream = loop {
            let result = self
                .send_stream_request(
                    self.request_body_with_compatibility(
                        &provider_text_probe_request(tools.clone()),
                        true,
                        compatibility,
                    ),
                    &CancellationToken::new(),
                )
                .await;
            match result {
                Err(ModelError::HttpStatus { status, body }) => {
                    if let Some(next) = self.next_compatibility(compatibility, status, &body) {
                        compatibility = next;
                        continue;
                    }
                    return Err(ModelError::HttpStatus { status, body });
                }
                result => {
                    let response = result?;
                    let chunks = Box::pin(
                        response
                            .bytes_stream()
                            .map(|chunk| chunk.map(|bytes| bytes.to_vec())),
                    );
                    break stream_response_chunks(
                        chunks,
                        CancellationToken::new(),
                        self.config.stream_chunk_timeout,
                    );
                }
            }
        };
        drain_model_probe_stream(&mut stream).await?;

        let mut stream = loop {
            let result = self
                .send_stream_request(
                    self.request_body_with_compatibility(
                        &provider_tool_replay_probe_request(),
                        true,
                        compatibility,
                    ),
                    &CancellationToken::new(),
                )
                .await;
            match result {
                Err(ModelError::HttpStatus { status, body }) => {
                    if let Some(next) = self.next_compatibility(compatibility, status, &body) {
                        compatibility = next;
                        continue;
                    }
                    return Err(ModelError::HttpStatus { status, body });
                }
                result => {
                    let response = result?;
                    let chunks = Box::pin(
                        response
                            .bytes_stream()
                            .map(|chunk| chunk.map(|bytes| bytes.to_vec())),
                    );
                    break stream_response_chunks(
                        chunks,
                        CancellationToken::new(),
                        self.config.stream_chunk_timeout,
                    );
                }
            }
        };
        drain_model_probe_stream(&mut stream).await?;

        let (compatibility_summary, steps) =
            summarize_chat_compatibility(initial_compatibility, compatibility);
        Ok(ModelProbeReport {
            message: "model.probe=ok (streaming + tools + replay)".to_owned(),
            compatibility: compatibility_summary,
            steps,
        })
    }

    async fn stream_chat(
        &self,
        request: ModelRequest,
        cancellation: CancellationToken,
    ) -> ModelResult<ModelEventStream> {
        let mut compatibility = self.default_compatibility();
        let response = loop {
            let result = self
                .send_stream_request(
                    self.request_body_with_compatibility(&request, true, compatibility),
                    &cancellation,
                )
                .await;
            match result {
                Err(ModelError::HttpStatus { status, body }) => {
                    if let Some(next) = self.next_compatibility(compatibility, status, &body) {
                        compatibility = next;
                        continue;
                    }
                    return Err(ModelError::HttpStatus { status, body });
                }
                result => break result?,
            }
        };
        let chunks = Box::pin(
            response
                .bytes_stream()
                .map(|chunk| chunk.map(|bytes| bytes.to_vec())),
        );

        Ok(stream_response_chunks(
            chunks,
            cancellation,
            self.config.stream_chunk_timeout,
        ))
    }
}

#[derive(Clone, Debug)]
pub struct HttpTemplateConfig {
    pub api_key: String,
    pub model: String,
    pub api_base: String,
    pub timeout: Duration,
    pub stream_chunk_timeout: Duration,
    pub max_retries: usize,
    pub request: HttpRequestTemplate,
    pub response: HttpResponseTemplate,
}

#[derive(Clone, Debug)]
pub struct HttpRequestTemplate {
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Value,
}

#[derive(Clone, Debug, Default)]
pub struct HttpResponseTemplate {
    pub text: Option<String>,
    pub tool_calls: Option<String>,
    pub finish_reason: Option<String>,
    pub input_tokens: Option<String>,
    pub output_tokens: Option<String>,
    pub total_tokens: Option<String>,
}

#[derive(Clone, Debug)]
pub struct HttpTemplateProvider {
    client: reqwest::Client,
    config: HttpTemplateConfig,
}

impl HttpTemplateProvider {
    pub fn new(config: HttpTemplateConfig) -> ModelResult<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS))
            .timeout(config.timeout)
            .build()?;
        Ok(Self { client, config })
    }

    fn render_context<'a>(&'a self, request: &'a ModelRequest) -> TemplateRenderContext<'a> {
        TemplateRenderContext {
            model: &self.config.model,
            api_base: &self.config.api_base,
            api_key: &self.config.api_key,
            messages: &request.messages,
            tools: &request.tools,
            temperature: request.temperature,
            max_tokens: request.max_tokens,
        }
    }

    fn render_request(&self, request: &ModelRequest) -> Result<RenderedHttpRequest, ModelError> {
        let context = self.render_context(request);
        let method = Method::from_bytes(
            render_template_string(&self.config.request.method, &context).as_bytes(),
        )
        .map_err(|error| ModelError::Provider(error.to_string()))?;
        let url = render_template_string(&self.config.request.url, &context);
        let headers = self
            .config
            .request
            .headers
            .iter()
            .map(|(key, value)| (key.clone(), render_template_string(value, &context)))
            .collect::<Vec<_>>();
        let body = render_template_value(&self.config.request.body, &context);
        Ok(RenderedHttpRequest {
            method,
            url,
            headers,
            body,
        })
    }

    async fn send_request(
        &self,
        request: &ModelRequest,
        cancellation: &CancellationToken,
    ) -> ModelResult<ModelCompletion> {
        let rendered = self.render_request(request)?;
        let has_auth_header = rendered
            .headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("authorization"));
        let mut attempt = 0usize;
        let response = loop {
            if cancellation.is_cancelled() {
                return Err(ModelError::Cancelled);
            }

            let mut builder = self
                .client
                .request(rendered.method.clone(), rendered.url.clone());
            for (name, value) in &rendered.headers {
                builder = builder.header(name, value);
            }
            if !has_auth_header && !self.config.api_key.trim().is_empty() {
                builder = builder.bearer_auth(&self.config.api_key);
            }
            builder = builder.json(&rendered.body);

            let result = tokio::select! {
                _ = cancellation.cancelled() => return Err(ModelError::Cancelled),
                result = builder.send() => result,
            };

            match result {
                Ok(response) if response.status().is_success() => break response,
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
        };

        let payload = response.json::<Value>().await?;
        self.parse_completion(payload, request)
    }

    fn parse_completion(
        &self,
        payload: Value,
        _request: &ModelRequest,
    ) -> Result<ModelCompletion, ModelError> {
        let text = self
            .config
            .response
            .text
            .as_ref()
            .and_then(|path| select_value(&payload, path))
            .and_then(value_to_string);
        let tool_calls = self
            .config
            .response
            .tool_calls
            .as_ref()
            .and_then(|path| select_value(&payload, path))
            .map(parse_tool_calls)
            .transpose()?
            .unwrap_or_default();
        let finish_reason = self
            .config
            .response
            .finish_reason
            .as_ref()
            .and_then(|path| select_value(&payload, path))
            .and_then(value_to_string);
        let usage = build_usage(
            self.config
                .response
                .input_tokens
                .as_ref()
                .and_then(|path| select_value(&payload, path)),
            self.config
                .response
                .output_tokens
                .as_ref()
                .and_then(|path| select_value(&payload, path)),
            self.config
                .response
                .total_tokens
                .as_ref()
                .and_then(|path| select_value(&payload, path)),
        );
        let message = Message {
            role: MessageRole::Assistant,
            content: text,
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls,
            engine_call_id: None,
        };
        Ok(ModelCompletion {
            message,
            finish_reason,
            usage,
        })
    }
}

#[async_trait]
impl ModelProvider for HttpTemplateProvider {
    async fn stream_chat(
        &self,
        request: ModelRequest,
        cancellation: CancellationToken,
    ) -> ModelResult<ModelEventStream> {
        let completion = self.send_request(&request, &cancellation).await?;
        let mut events = Vec::new();
        if let Some(content) = completion.message.content.clone() {
            if !content.is_empty() {
                events.push(Ok(ModelEvent::TextDelta(content)));
            }
        }
        if let Some(usage) = completion.usage.clone() {
            events.push(Ok(ModelEvent::Usage(usage)));
        }
        events.push(Ok(ModelEvent::Done(completion)));
        Ok(Box::pin(futures_stream::iter(events)))
    }
}

// ---------------------------------------------------------------------------
// OpenAI Responses API provider (/v1/responses)
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct OpenAIResponsesConfig {
    pub api_key: String,
    pub api_base: String,
    pub model: String,
    pub timeout: Duration,
    pub stream_chunk_timeout: Duration,
    pub max_retries: usize,
    pub endpoint_path: String,
    pub instructions: Option<String>,
    pub auto_instructions: bool,
    pub include_temperature: bool,
    pub include_max_tokens: bool,
    pub include_tool_choice: bool,
    pub tool_schema: ToolSchemaMode,
}

impl fmt::Debug for OpenAIResponsesConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OpenAIResponsesConfig")
            .field("api_key", &"[REDACTED]")
            .field("api_base", &self.api_base)
            .field("model", &self.model)
            .field("timeout", &self.timeout)
            .field("stream_chunk_timeout", &self.stream_chunk_timeout)
            .field("max_retries", &self.max_retries)
            .field("endpoint_path", &self.endpoint_path)
            .field("instructions", &self.instructions.as_ref().map(|_| "[SET]"))
            .field("auto_instructions", &self.auto_instructions)
            .field("include_temperature", &self.include_temperature)
            .field("include_max_tokens", &self.include_max_tokens)
            .field("include_tool_choice", &self.include_tool_choice)
            .field("tool_schema", &self.tool_schema)
            .finish()
    }
}

impl OpenAIResponsesConfig {
    pub fn new(api_key: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            api_base: DEFAULT_API_BASE.to_owned(),
            model: model.into(),
            timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS),
            stream_chunk_timeout: Duration::from_secs(DEFAULT_STREAM_CHUNK_TIMEOUT_SECS),
            max_retries: DEFAULT_MAX_RETRIES,
            endpoint_path: RESPONSES_ENDPOINT.to_owned(),
            instructions: None,
            auto_instructions: false,
            include_temperature: true,
            include_max_tokens: true,
            include_tool_choice: true,
            tool_schema: ToolSchemaMode::Strict,
        }
    }

    fn responses_url(&self) -> String {
        join_endpoint(&self.api_base, &self.endpoint_path)
    }
}

#[derive(Clone, Debug)]
pub struct OpenAIResponsesProvider {
    client: reqwest::Client,
    config: OpenAIResponsesConfig,
}

impl OpenAIResponsesProvider {
    pub fn new(config: OpenAIResponsesConfig) -> ModelResult<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS))
            .build()?;
        Ok(Self { client, config })
    }

    #[cfg(test)]
    fn build_request_body(&self, request: &ModelRequest, stream: bool) -> Value {
        self.build_request_body_with_compatibility(request, stream, self.default_compatibility())
    }

    fn build_request_body_with_compatibility(
        &self,
        request: &ModelRequest,
        stream: bool,
        compatibility: ResponsesRequestCompatibility,
    ) -> Value {
        let input_items: Vec<Value> = request
            .messages
            .iter()
            .flat_map(responses_input_items)
            .collect();
        let mut body = json!({
            "model": &self.config.model,
            "stream": stream,
            "input": input_items,
        });
        if let Some(instructions) = &self.config.instructions {
            body["instructions"] = json!(instructions);
        } else if self.config.auto_instructions || compatibility.auto_instructions {
            body["instructions"] = json!(responses_auto_instructions(request));
        }

        if !request.tools.is_empty() {
            body["tools"] = Value::Array(
                request
                    .tools
                    .iter()
                    .map(|tool| responses_tool_with_mode(tool, compatibility.tool_schema))
                    .collect(),
            );
            if compatibility.include_tool_choice {
                body["tool_choice"] = openai_tool_choice(request.tool_choice);
            }
        }
        if compatibility.include_temperature {
            if let Some(temperature) = request.temperature {
                body["temperature"] = json!(temperature);
            }
        }
        if compatibility.include_max_tokens {
            if let Some(max_tokens) = request.max_tokens {
                body["max_output_tokens"] = json!(max_tokens);
            }
        }

        body
    }

    fn default_compatibility(&self) -> ResponsesRequestCompatibility {
        ResponsesRequestCompatibility {
            tool_schema: self.config.tool_schema,
            include_temperature: self.config.include_temperature,
            include_max_tokens: self.config.include_max_tokens,
            include_tool_choice: self.config.include_tool_choice,
            auto_instructions: self.config.auto_instructions,
        }
    }

    fn next_compatibility(
        &self,
        current: ResponsesRequestCompatibility,
        status: StatusCode,
        body: &str,
    ) -> Option<ResponsesRequestCompatibility> {
        let mut next = current;
        let mut changed = false;

        if current.tool_schema == ToolSchemaMode::Strict
            && should_retry_with_compatible_tool_schema(status, body)
        {
            next.tool_schema = ToolSchemaMode::Compatible;
            changed = true;
        }
        if self.config.instructions.is_none()
            && !current.auto_instructions
            && should_retry_with_required_instructions(status, body)
        {
            next.auto_instructions = true;
            changed = true;
        }
        if current.include_temperature && should_retry_without_field(status, body, "temperature") {
            next.include_temperature = false;
            changed = true;
        }
        if current.include_max_tokens
            && (should_retry_without_field(status, body, "max_output_tokens")
                || should_retry_without_field(status, body, "max_tokens"))
        {
            next.include_max_tokens = false;
            changed = true;
        }
        if current.include_tool_choice && should_retry_without_field(status, body, "tool_choice") {
            next.include_tool_choice = false;
            changed = true;
        }

        changed.then_some(next)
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

            let mut builder = self.client.post(self.config.responses_url()).json(&body);
            if !self.config.api_key.trim().is_empty() {
                builder = builder.bearer_auth(&self.config.api_key);
            }

            let result = tokio::select! {
                _ = cancellation.cancelled() => return Err(ModelError::Cancelled),
                result = tokio::time::timeout(self.config.timeout, builder.send()) => {
                    match result {
                        Ok(result) => result,
                        Err(_) => return Err(ModelError::Timeout),
                    }
                }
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
impl ModelProvider for OpenAIResponsesProvider {
    async fn smoke_test(&self, tools: Vec<EngineActionDefinition>) -> ModelResult<()> {
        run_model_probe(self, tools).await
    }

    async fn smoke_test_report(
        &self,
        tools: Vec<EngineActionDefinition>,
    ) -> ModelResult<ModelProbeReport> {
        let initial_compatibility = self.default_compatibility();
        let mut compatibility = initial_compatibility;

        let mut stream = loop {
            let result = self
                .send_stream_request(
                    self.build_request_body_with_compatibility(
                        &provider_text_probe_request(tools.clone()),
                        true,
                        compatibility,
                    ),
                    &CancellationToken::new(),
                )
                .await;
            match result {
                Err(ModelError::HttpStatus { status, body }) => {
                    if let Some(next) = self.next_compatibility(compatibility, status, &body) {
                        compatibility = next;
                        continue;
                    }
                    return Err(ModelError::HttpStatus { status, body });
                }
                result => {
                    let response = result?;
                    let chunks = Box::pin(
                        response
                            .bytes_stream()
                            .map(|chunk| chunk.map(|bytes| bytes.to_vec())),
                    );
                    break stream_responses_chunks(
                        chunks,
                        CancellationToken::new(),
                        self.config.stream_chunk_timeout,
                    );
                }
            }
        };
        drain_model_probe_stream(&mut stream).await?;

        let mut stream = loop {
            let result = self
                .send_stream_request(
                    self.build_request_body_with_compatibility(
                        &provider_tool_replay_probe_request(),
                        true,
                        compatibility,
                    ),
                    &CancellationToken::new(),
                )
                .await;
            match result {
                Err(ModelError::HttpStatus { status, body }) => {
                    if let Some(next) = self.next_compatibility(compatibility, status, &body) {
                        compatibility = next;
                        continue;
                    }
                    return Err(ModelError::HttpStatus { status, body });
                }
                result => {
                    let response = result?;
                    let chunks = Box::pin(
                        response
                            .bytes_stream()
                            .map(|chunk| chunk.map(|bytes| bytes.to_vec())),
                    );
                    break stream_responses_chunks(
                        chunks,
                        CancellationToken::new(),
                        self.config.stream_chunk_timeout,
                    );
                }
            }
        };
        drain_model_probe_stream(&mut stream).await?;

        let (compatibility_summary, steps) =
            summarize_responses_compatibility(initial_compatibility, compatibility);
        Ok(ModelProbeReport {
            message: "model.probe=ok (responses + tools + replay)".to_owned(),
            compatibility: compatibility_summary,
            steps,
        })
    }

    async fn stream_chat(
        &self,
        request: ModelRequest,
        cancellation: CancellationToken,
    ) -> ModelResult<ModelEventStream> {
        let mut compatibility = self.default_compatibility();
        let response = loop {
            let result = self
                .send_stream_request(
                    self.build_request_body_with_compatibility(&request, true, compatibility),
                    &cancellation,
                )
                .await;
            match result {
                Err(ModelError::HttpStatus { status, body }) => {
                    if let Some(next) = self.next_compatibility(compatibility, status, &body) {
                        compatibility = next;
                        continue;
                    }
                    return Err(ModelError::HttpStatus { status, body });
                }
                result => break result?,
            }
        };
        let chunks = Box::pin(
            response
                .bytes_stream()
                .map(|chunk| chunk.map(|bytes| bytes.to_vec())),
        );
        Ok(stream_responses_chunks(
            chunks,
            cancellation,
            self.config.stream_chunk_timeout,
        ))
    }
}

fn responses_input_items(message: &Message) -> Vec<Value> {
    match &message.role {
        MessageRole::Tool => {
            // For Responses API, function_call_output.call_id must match
            // the function_call.call_id from the API response.
            // We use engine_call_id which stores the correlation ID.
            let call_id = message
                .engine_call_id
                .as_ref()
                .map(|id| id.as_str())
                .unwrap_or("");
            vec![json!({
                "type": "function_call_output",
                "call_id": call_id,
                "output": message.content.clone().unwrap_or_default(),
            })]
        }
        MessageRole::Assistant if !message.tool_calls.is_empty() => {
            let mut items: Vec<Value> = Vec::new();
            if let Some(content) = &message.content {
                if !content.is_empty() {
                    items.push(json!({
                        "type": "message",
                        "role": "assistant",
                        "content": vec![json!({"type": "output_text", "text": content})],
                    }));
                }
            }
            for call in &message.tool_calls {
                // OpenAI Responses API function_call item format:
                // - id: item identifier (Responses item id, usually "fc_*")
                // - call_id: correlation identifier for matching with function_call_output
                // - name: function name
                // - arguments: function arguments as JSON string
                let item_id = call.id.as_str();
                let correlation_id = call.call_id.as_deref().unwrap_or(item_id);
                let mut item = json!({
                    "type": "function_call",
                    "call_id": correlation_id,
                    "name": &call.name,
                    "arguments": &call.arguments,
                });
                if let Some(item_id) = responses_function_call_item_id(item_id) {
                    item["id"] = json!(item_id);
                }
                items.push(item);
            }
            items
        }
        _ => {
            let role = match &message.role {
                MessageRole::System => "system",
                MessageRole::User => "user",
                MessageRole::Assistant => "assistant",
                MessageRole::Tool => unreachable!(),
            };
            vec![json!({
                "role": role,
                "content": responses_content(message),
            })]
        }
    }
}

fn responses_function_call_item_id(id: &str) -> Option<&str> {
    id.starts_with("fc").then_some(id)
}

fn responses_auto_instructions(request: &ModelRequest) -> String {
    request
        .messages
        .iter()
        .find(|message| matches!(message.role, MessageRole::System))
        .and_then(|message| message.content.as_deref())
        .filter(|content| !content.trim().is_empty())
        .unwrap_or("Follow the user request.")
        .to_owned()
}

fn responses_content(message: &Message) -> Value {
    if message.attachments.is_empty() {
        return Value::String(message.content.clone().unwrap_or_default());
    }
    Value::Array(
        prepared_content_parts(message)
            .into_iter()
            .map(|part| match part {
                PreparedContentPart::Text(text) => json!({"type": "input_text", "text": text}),
                PreparedContentPart::Image {
                    mime_type,
                    data_base64,
                } => json!({
                    "type": "input_image",
                    "image_url": data_url(&mime_type, &data_base64),
                }),
            })
            .collect(),
    )
}

fn responses_tool_with_mode(tool: &EngineActionDefinition, schema_mode: ToolSchemaMode) -> Value {
    json!({
        "type": "function",
        "name": &tool.name,
        "description": &tool.description,
        "parameters": match schema_mode {
            ToolSchemaMode::Strict => tool.input_schema.clone(),
            ToolSchemaMode::Compatible => openai_compatible_schema(&tool.input_schema),
        },
    })
}

fn stream_responses_chunks(
    mut chunks: Pin<Box<dyn Stream<Item = Result<Vec<u8>, reqwest::Error>> + Send>>,
    cancellation: CancellationToken,
    chunk_timeout: Duration,
) -> ModelEventStream {
    let output = stream! {
        let mut buffer = String::new();
        let mut state = ResponsesStreamState::default();
        let mut current_event = String::new();

        loop {
            let chunk = tokio::select! {
                _ = cancellation.cancelled() => {
                    yield Err(ModelError::Cancelled);
                    return;
                }
                chunk = tokio::time::timeout(chunk_timeout, chunks.next()) => chunk,
            };

            let chunk = match chunk {
                Ok(chunk) => chunk,
                Err(_) => {
                    yield Err(ModelError::Timeout);
                    return;
                }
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

                if let Some(ev) = line.strip_prefix("event:").map(str::trim) {
                    current_event = ev.to_owned();
                    continue;
                }
                let Some(data) = line.strip_prefix("data:").map(str::trim) else {
                    continue;
                };
                if data.is_empty() {
                    continue;
                }

                match state.apply_event(&current_event, data) {
                    Ok(events) => {
                        for event in events {
                            match event {
                                ModelEvent::Done(_) => {
                                    yield Ok(event);
                                    return;
                                }
                                _ => yield Ok(event),
                            }
                        }
                    }
                    Err(error) => {
                        yield Err(error);
                        return;
                    }
                }
                current_event.clear();
            }
        }

        yield Ok(ModelEvent::Done(state.finish()));
    };

    Box::pin(output)
}

#[derive(Default)]
struct ResponsesStreamState {
    content: String,
    tool_calls: BTreeMap<String, PartialResponsesToolCall>,
    emitted_tool_calls: Vec<String>,
    finish_reason: Option<String>,
    usage: Option<TokenUsage>,
}

impl ResponsesStreamState {
    fn apply_event(&mut self, event_type: &str, data: &str) -> ModelResult<Vec<ModelEvent>> {
        // Parse the event data as loose JSON Value first, then extract fields.
        // This avoids serde deserialization errors when the API omits optional fields
        // or changes the event shape slightly.
        let value: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(e) => {
                // Log and ignore malformed events rather than failing the entire stream.
                eprintln!(
                    "[opend-model] Warning: failed to parse SSE data for event '{}': {}. Data: {}",
                    event_type, e, data
                );
                return Ok(Vec::new());
            }
        };

        match event_type {
            "response.output_text.delta" => {
                let delta = value
                    .get("delta")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                self.content.push_str(&delta);
                Ok(vec![ModelEvent::TextDelta(delta)])
            }
            "response.output_item.added" => {
                let item = value.get("item");
                if let Some(item) = item {
                    if item.get("type").and_then(Value::as_str) == Some("function_call") {
                        let call_id = item
                            .get("call_id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let name = item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let item_id = item
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        if !call_id.is_empty() {
                            self.tool_calls.entry(call_id.clone()).or_insert_with(|| {
                                PartialResponsesToolCall {
                                    call_id: call_id.clone(),
                                    name: name.clone(),
                                    arguments: String::new(),
                                    item_id: if item_id.is_empty() {
                                        None
                                    } else {
                                        Some(item_id)
                                    },
                                }
                            });
                            if !name.is_empty() {
                                if let Some(entry) = self.tool_calls.get_mut(&call_id) {
                                    entry.name = name.clone();
                                }
                            }
                        }
                    }
                }
                Ok(Vec::new())
            }
            "response.function_call_arguments.delta" => {
                // Extract call_id for tracking the partial tool call.
                // If missing, use "pending" as fallback until we get the done event.
                let call_id = value
                    .get("call_id")
                    .and_then(Value::as_str)
                    .unwrap_or("pending")
                    .to_owned();
                let name = value
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .map(|s| s.to_owned());
                let arguments_delta = value
                    .get("arguments_delta")
                    .and_then(Value::as_str)
                    .filter(|arguments| !arguments.is_empty())
                    .map(|arguments| arguments.to_owned());
                if name.is_none() && arguments_delta.is_none() {
                    return Ok(Vec::new());
                }

                let entry = self.tool_calls.entry(call_id.clone()).or_insert_with(|| {
                    PartialResponsesToolCall {
                        call_id: call_id.clone(),
                        name: name.clone().unwrap_or_default(),
                        arguments: String::new(),
                        item_id: None,
                    }
                });
                if let Some(ref n) = name {
                    entry.name = n.clone();
                }
                if let Some(arguments_delta) = arguments_delta.as_deref() {
                    entry.arguments.push_str(arguments_delta);
                }
                Ok(vec![ModelEvent::ToolCallDelta(ToolCallDelta {
                    index: 0,
                    id: Some(call_id),
                    name_delta: name,
                    arguments_delta,
                })])
            }
            "response.output_item.done" => {
                let mut events = Vec::new();
                let item_type = value
                    .get("item")
                    .and_then(|item| item.get("type"))
                    .and_then(Value::as_str);

                if item_type == Some("function_call") {
                    let item = value.get("item").unwrap_or(&Value::Null);
                    let call_id = item
                        .get("call_id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let arguments = item
                        .get("arguments")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    // item.id is the unique item identifier (e.g., "fc_123456")
                    // This is separate from call_id which is used for correlation.
                    let item_id = item
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();

                    if !self.emitted_tool_calls.contains(&call_id) {
                        self.emitted_tool_calls.push(call_id.clone());
                        self.tool_calls.insert(
                            call_id.clone(),
                            PartialResponsesToolCall {
                                call_id: call_id.clone(),
                                name: name.clone(),
                                arguments: arguments.clone(),
                                item_id: Some(item_id.clone()),
                            },
                        );
                        // Store both IDs:
                        // - id: the item id from the API (used when referencing this item)
                        // - call_id: the correlation id (used for function_call_output matching)
                        events.push(ModelEvent::ToolCallCompleted(ToolCallInfo {
                            id: item_id.into(),
                            call_id: Some(call_id),
                            name,
                            arguments,
                        }));
                    }
                }
                Ok(events)
            }
            "response.completed" => {
                let mut events = Vec::new();
                let response = value.get("response");
                if let Some(resp) = response {
                    if let Some(usage_val) = resp.get("usage") {
                        // Try to parse usage into our TokenUsage type
                        if let Ok(usage) =
                            serde_json::from_value::<ResponsesUsage>(usage_val.clone())
                        {
                            let usage: TokenUsage = usage.into();
                            self.usage = Some(usage.clone());
                            events.push(ModelEvent::Usage(usage));
                        }
                    }
                    if let Some(status) = resp.get("status").and_then(Value::as_str) {
                        self.finish_reason = Some(status.to_owned());
                    }
                }
                events.push(ModelEvent::Done(self.finish()));
                Ok(events)
            }
            "response.error" => Err(ModelError::Provider(data.to_owned())),
            _ => Ok(Vec::new()),
        }
    }

    fn finish(&self) -> ModelCompletion {
        // Deduplicate tool calls: prefer finalized entries (with item_id) over
        // stale partial entries. This handles the case where delta events arrive
        // without a call_id (falling back to "pending") and output_item.done
        // later provides the real call_id , potentially creating duplicate entries.
        let mut finalized: BTreeMap<String, ToolCallInfo> = BTreeMap::new();

        for partial in self.tool_calls.values() {
            let item_id: ToolCallId = partial
                .item_id
                .clone()
                .unwrap_or_else(|| partial.call_id.clone())
                .into();
            let has_item_id = partial.item_id.is_some();

            if let Some(existing) = finalized.get(&partial.call_id) {
                // Prefer the entry with an item_id from the API
                if has_item_id && existing.call_id.as_deref() == Some(existing.id.as_str()) {
                    finalized.insert(
                        partial.call_id.clone(),
                        ToolCallInfo {
                            id: item_id.clone(),
                            call_id: Some(partial.call_id.clone()),
                            name: partial.name.clone(),
                            arguments: partial.arguments.clone(),
                        },
                    );
                }
            } else {
                finalized.insert(
                    partial.call_id.clone(),
                    ToolCallInfo {
                        id: item_id,
                        call_id: Some(partial.call_id.clone()),
                        name: partial.name.clone(),
                        arguments: partial.arguments.clone(),
                    },
                );
            }
        }

        // Only include tool calls that have both arguments and a name (real calls).
        // Skip "pending" placeholder entries that never received a proper call_id.
        let tool_calls: Vec<ToolCallInfo> = finalized
            .into_values()
            .filter(|info| !info.name.is_empty() && !info.arguments.is_empty())
            .collect();

        ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: if self.content.is_empty() {
                    None
                } else {
                    Some(self.content.clone())
                },
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls,
                engine_call_id: None,
            },
            finish_reason: self.finish_reason.clone(),
            usage: self.usage.clone(),
        }
    }
}

#[derive(Default)]
struct PartialResponsesToolCall {
    call_id: String,
    name: String,
    arguments: String,
    /// The item id from the API (e.g., "fc_123456"), separate from call_id.
    item_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct ResponsesUsage {
    input_tokens: u64,
    output_tokens: u64,
    total_tokens: u64,
}

impl From<ResponsesUsage> for TokenUsage {
    fn from(usage: ResponsesUsage) -> Self {
        TokenUsage {
            prompt_tokens: usage.input_tokens,
            completion_tokens: usage.output_tokens,
            total_tokens: usage.total_tokens,
        }
    }
}

#[derive(Clone, Debug)]
struct RenderedHttpRequest {
    method: Method,
    url: String,
    headers: Vec<(String, String)>,
    body: Value,
}

#[derive(Clone, Debug)]
struct TemplateRenderContext<'a> {
    model: &'a str,
    api_base: &'a str,
    api_key: &'a str,
    messages: &'a [Message],
    tools: &'a [EngineActionDefinition],
    temperature: Option<f32>,
    max_tokens: Option<u32>,
}

fn render_template_value(value: &Value, context: &TemplateRenderContext<'_>) -> Value {
    match value {
        Value::String(text) => render_template_string_value(text, context),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| render_template_value(item, context))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), render_template_value(value, context)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn render_template_string_value(text: &str, context: &TemplateRenderContext<'_>) -> Value {
    if let Some(selector) = placeholder_name(text) {
        return template_value(selector, context);
    }
    Value::String(render_template_string(text, context))
}

fn render_template_string(text: &str, context: &TemplateRenderContext<'_>) -> String {
    let mut output = text.to_owned();
    for (needle, replacement) in template_scalar_pairs(context) {
        output = output.replace(&needle, &replacement);
    }
    output
}

fn template_scalar_pairs(context: &TemplateRenderContext<'_>) -> Vec<(String, String)> {
    vec![
        ("{{model}}".to_owned(), context.model.to_owned()),
        ("{{api_base}}".to_owned(), context.api_base.to_owned()),
        ("{{api_key}}".to_owned(), context.api_key.to_owned()),
        (
            "{{temperature}}".to_owned(),
            context
                .temperature
                .map(|value| value.to_string())
                .unwrap_or_default(),
        ),
        (
            "{{max_tokens}}".to_owned(),
            context
                .max_tokens
                .map(|value| value.to_string())
                .unwrap_or_default(),
        ),
        (
            "{{messages_json}}".to_owned(),
            serde_json::to_string(&openai_messages(context.messages)).unwrap_or_default(),
        ),
        (
            "{{tools_json}}".to_owned(),
            serde_json::to_string(&context.tools.iter().map(openai_tool).collect::<Vec<_>>())
                .unwrap_or_default(),
        ),
    ]
}

fn openai_messages(messages: &[Message]) -> Vec<Value> {
    let mut pending_tool_ids = BTreeMap::<String, String>::new();
    messages
        .iter()
        .map(|message| {
            if matches!(message.role, MessageRole::Assistant) && !message.tool_calls.is_empty() {
                pending_tool_ids.clear();
                for call in &message.tool_calls {
                    let chat_engine_call_id = call.id.as_str().to_owned();
                    pending_tool_ids
                        .insert(chat_engine_call_id.clone(), chat_engine_call_id.clone());
                    if let Some(call_id) = call.call_id.as_ref() {
                        pending_tool_ids.insert(call_id.clone(), chat_engine_call_id);
                    }
                }
                return openai_message(message);
            }

            if matches!(message.role, MessageRole::Tool) {
                let Some(engine_call_id) = message.engine_call_id.as_ref() else {
                    return openai_message(message);
                };
                let Some(chat_engine_call_id) =
                    pending_tool_ids.get(engine_call_id.as_str()).cloned()
                else {
                    return openai_message(message);
                };
                pending_tool_ids.retain(|_, mapped_id| mapped_id != &chat_engine_call_id);

                let mut normalized = message.clone();
                normalized.engine_call_id = Some(ToolCallId::from(chat_engine_call_id));
                return openai_message(&normalized);
            }

            pending_tool_ids.clear();
            openai_message(message)
        })
        .collect()
}

fn placeholder_name(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    trimmed
        .strip_prefix("{{")
        .and_then(|value| value.strip_suffix("}}"))
        .map(str::trim)
}

fn template_value(selector: &str, context: &TemplateRenderContext<'_>) -> Value {
    match selector {
        "model" => Value::String(context.model.to_owned()),
        "api_base" => Value::String(context.api_base.to_owned()),
        "api_key" => Value::String(context.api_key.to_owned()),
        "temperature" => context
            .temperature
            .and_then(|value| serde_json::Number::from_f64(value as f64))
            .map(Value::Number)
            .unwrap_or(Value::Null),
        "max_tokens" => context
            .max_tokens
            .map(|value| Value::Number(value.into()))
            .unwrap_or(Value::Null),
        "messages" => {
            serde_json::to_value(openai_messages(context.messages)).unwrap_or(Value::Null)
        }
        "tools" => serde_json::to_value(context.tools.iter().map(openai_tool).collect::<Vec<_>>())
            .unwrap_or(Value::Null),
        _ => Value::String(format!("{{{{{selector}}}}}")),
    }
}

fn select_value<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = value;
    for part in path.split('.') {
        if part.is_empty() {
            continue;
        }
        if let Ok(index) = part.parse::<usize>() {
            current = current.as_array()?.get(index)?;
            continue;
        }
        current = current.as_object()?.get(part)?;
    }
    Some(current)
}

fn value_to_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(value) => Some(value.to_string()),
        Value::Null => None,
        other => serde_json::to_string(other).ok(),
    }
}

fn parse_tool_calls(value: &Value) -> Result<Vec<ToolCallInfo>, ModelError> {
    let Some(items) = value.as_array() else {
        return Err(ModelError::Provider(
            "tool call selector did not resolve to an array".to_owned(),
        ));
    };
    items
        .iter()
        .map(|item| {
            let Some(object) = item.as_object() else {
                return Err(ModelError::Provider(
                    "tool call item did not resolve to an object".to_owned(),
                ));
            };
            let id = object.get("id").and_then(Value::as_str).unwrap_or_default();
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let arguments = object.get("arguments").cloned().unwrap_or(Value::Null);
            let arguments = match arguments {
                Value::String(text) => text,
                other => serde_json::to_string(&other).unwrap_or_default(),
            };
            Ok(ToolCallInfo {
                id: ToolCallId::from(id),
                call_id: None,
                name: name.to_owned(),
                arguments,
            })
        })
        .collect()
}

fn build_usage(
    input_tokens: Option<&Value>,
    output_tokens: Option<&Value>,
    total_tokens: Option<&Value>,
) -> Option<TokenUsage> {
    let prompt_tokens = input_tokens.and_then(value_to_u64);
    let completion_tokens = output_tokens.and_then(value_to_u64);
    let total_tokens = total_tokens.and_then(value_to_u64).or_else(|| {
        prompt_tokens
            .zip(completion_tokens)
            .map(|(prompt, completion)| prompt + completion)
    });
    if prompt_tokens.is_none() && completion_tokens.is_none() && total_tokens.is_none() {
        return None;
    }
    Some(TokenUsage {
        prompt_tokens: prompt_tokens.unwrap_or_default(),
        completion_tokens: completion_tokens.unwrap_or_default(),
        total_tokens: total_tokens.unwrap_or_default(),
    })
}

fn value_to_u64(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number
            .as_u64()
            .or_else(|| number.as_i64().and_then(|value| u64::try_from(value).ok())),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

fn stream_response_chunks(
    mut chunks: Pin<Box<dyn Stream<Item = Result<Vec<u8>, reqwest::Error>> + Send>>,
    cancellation: CancellationToken,
    chunk_timeout: Duration,
) -> ModelEventStream {
    let output = stream! {
        let mut buffer = String::new();
        let mut state = OpenAIStreamState::default();

        loop {
            let chunk = tokio::select! {
                _ = cancellation.cancelled() => {
                    yield Err(ModelError::Cancelled);
                    return;
                }
                chunk = tokio::time::timeout(chunk_timeout, chunks.next()) => chunk,
            };

            let chunk = match chunk {
                Ok(chunk) => chunk,
                Err(_) => {
                    yield Err(ModelError::Timeout);
                    return;
                }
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

    Box::pin(output)
}

#[derive(Default)]
struct OpenAIStreamState {
    content: String,
    reasoning_content: String,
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
            if let Some(reasoning_content) = choice.delta.reasoning_content {
                self.reasoning_content.push_str(&reasoning_content);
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
        let tool_calls: Vec<_> = self
            .tool_calls
            .iter()
            .map(|(index, partial)| partial.to_tool_call_info(*index))
            .filter(|info| !info.name.is_empty())
            .collect();

        ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: if self.content.is_empty() {
                    None
                } else {
                    Some(self.content)
                },
                attachments: Vec::new(),
                tool_calls,
                engine_call_id: None,
                reasoning_content: if self.reasoning_content.is_empty() {
                    None
                } else {
                    Some(self.reasoning_content)
                },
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
            call_id: None,
            name: self.name.clone(),
            arguments: self.arguments.clone(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct OpenAIStreamChunk {
    #[serde(default, deserialize_with = "null_to_default")]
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
    reasoning_content: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    tool_calls: Vec<OpenAIToolCallDelta>,
}

fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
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

fn parse_tool_call_info(info: &ToolCallInfo) -> ModelResult<EngineCall> {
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

    Ok(EngineCall {
        id: info.id.clone(),
        name: info.name.clone(),
        arguments,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PreparedContentPart {
    Text(String),
    Image {
        mime_type: String,
        data_base64: String,
    },
}

fn prepared_content_parts(message: &Message) -> Vec<PreparedContentPart> {
    let mut parts = Vec::new();
    if let Some(content) = &message.content {
        if !content.is_empty() {
            parts.push(PreparedContentPart::Text(content.clone()));
        }
    }
    for attachment in &message.attachments {
        parts.extend(prepared_attachment_parts(attachment));
    }
    if parts.is_empty() {
        parts.push(PreparedContentPart::Text(String::new()));
    }
    parts
}

fn prepared_attachment_parts(attachment: &MessageAttachment) -> Vec<PreparedContentPart> {
    match attachment.kind {
        MessageAttachmentKind::Text => {
            if let Some(text) = read_attachment_text(attachment) {
                vec![PreparedContentPart::Text(format!(
                    "[attachment: {} type={} size={} sha256={}]\n{}",
                    attachment.name, attachment.mime_type, attachment.size, attachment.sha256, text
                ))]
            } else {
                vec![PreparedContentPart::Text(attachment_metadata_text(
                    attachment,
                    Some("text content unavailable"),
                ))]
            }
        }
        MessageAttachmentKind::Image if is_supported_image_mime(&attachment.mime_type) => {
            if let Some(bytes) = read_attachment_bytes(attachment) {
                vec![PreparedContentPart::Image {
                    mime_type: attachment.mime_type.clone(),
                    data_base64: BASE64_STANDARD.encode(bytes),
                }]
            } else {
                vec![PreparedContentPart::Text(attachment_metadata_text(
                    attachment,
                    Some("image content unavailable"),
                ))]
            }
        }
        _ => vec![PreparedContentPart::Text(attachment_metadata_text(
            attachment,
            binary_attachment_note(attachment),
        ))],
    }
}

fn read_attachment_bytes(attachment: &MessageAttachment) -> Option<Vec<u8>> {
    let path = attachment.local_path.as_deref()?;
    fs::read(Path::new(path)).ok()
}

fn read_attachment_text(attachment: &MessageAttachment) -> Option<String> {
    String::from_utf8(read_attachment_bytes(attachment)?).ok()
}

fn attachment_metadata_text(attachment: &MessageAttachment, note: Option<&str>) -> String {
    let note = note
        .map(|value| format!(" note={value}"))
        .unwrap_or_default();
    let path = attachment
        .local_path
        .as_deref()
        .map(|value| format!(" local_path={}", value.replace('\\', "\\\\")))
        .unwrap_or_default();
    format!(
        "[attachment: {} type={} size={} sha256={}{}{}]",
        attachment.name, attachment.mime_type, attachment.size, attachment.sha256, path, note
    )
}

fn binary_attachment_note(attachment: &MessageAttachment) -> Option<&'static str> {
    if attachment.local_path.is_some() && is_document_attachment(attachment) {
        Some(
            "document content not inlined; use read_document with local_path exactly; \
             other file tools cannot access staged attachments",
        )
    } else {
        Some("binary content omitted")
    }
}

fn is_document_attachment(attachment: &MessageAttachment) -> bool {
    is_document_mime(&attachment.mime_type)
        || attachment
            .name
            .rsplit_once('.')
            .and_then(|(_, extension)| document_mime_from_extension(extension))
            .is_some()
}

fn is_document_mime(mime_type: &str) -> bool {
    mime_type.starts_with("text/")
        || matches!(
            mime_type,
            "application/pdf"
                | "application/json"
                | "application/xml"
                | "application/zip"
                | "application/epub+zip"
                | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                | "application/vnd.openxmlformats-officedocument.presentationml.presentation"
                | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                | "application/msword"
                | "application/vnd.ms-excel"
                | "application/vnd.ms-powerpoint"
        )
}

fn document_mime_from_extension(extension: &str) -> Option<&'static str> {
    match extension.to_ascii_lowercase().as_str() {
        "txt" | "md" | "markdown" | "csv" | "json" | "xml" | "html" | "htm" => Some("text/plain"),
        "pdf" => Some("application/pdf"),
        "doc" => Some("application/msword"),
        "docx" => Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
        "ppt" => Some("application/vnd.ms-powerpoint"),
        "pptx" => Some("application/vnd.openxmlformats-officedocument.presentationml.presentation"),
        "xls" => Some("application/vnd.ms-excel"),
        "xlsx" => Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
        "rtf" => Some("application/rtf"),
        "epub" => Some("application/epub+zip"),
        _ => None,
    }
}

fn is_supported_image_mime(mime_type: &str) -> bool {
    matches!(
        mime_type,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

fn data_url(mime_type: &str, data_base64: &str) -> String {
    format!("data:{mime_type};base64,{data_base64}")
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
        "content": openai_content(message),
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
    if let Some(engine_call_id) = message.engine_call_id.as_ref() {
        value["engine_call_id"] = json!(engine_call_id.as_str());
    }
    if matches!(message.role, MessageRole::Assistant) {
        if let Some(reasoning_content) = message.reasoning_content.as_ref() {
            if !reasoning_content.is_empty() {
                value["reasoning_content"] = json!(reasoning_content);
            }
        }
    }

    value
}

fn openai_content(message: &Message) -> Value {
    if message.attachments.is_empty() {
        return Value::String(message.content.clone().unwrap_or_default());
    }
    Value::Array(
        prepared_content_parts(message)
            .into_iter()
            .map(|part| match part {
                PreparedContentPart::Text(text) => json!({"type": "text", "text": text}),
                PreparedContentPart::Image {
                    mime_type,
                    data_base64,
                } => json!({
                    "type": "image_url",
                    "image_url": {"url": data_url(&mime_type, &data_base64)},
                }),
            })
            .collect(),
    )
}

fn openai_tool(tool: &EngineActionDefinition) -> Value {
    openai_tool_with_mode(tool, ToolSchemaMode::Strict)
}

fn openai_tool_with_mode(tool: &EngineActionDefinition, schema_mode: ToolSchemaMode) -> Value {
    let mut function = json!({
        "name": &tool.name,
        "description": &tool.description,
        "parameters": match schema_mode {
            ToolSchemaMode::Strict => openai_strict_schema(&tool.input_schema),
            ToolSchemaMode::Compatible => openai_compatible_schema(&tool.input_schema),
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

fn openai_tool_choice(choice: ToolChoice) -> Value {
    match choice {
        ToolChoice::Auto => Value::String("auto".to_owned()),
        ToolChoice::Required => Value::String("required".to_owned()),
    }
}

fn openai_strict_schema(schema: &Value) -> Value {
    strict_schema_value(schema, false)
}

fn openai_compatible_schema(schema: &Value) -> Value {
    let Some(object) = schema.as_object() else {
        return json!({"type": "object", "properties": {}});
    };
    if object.is_empty() {
        return json!({"type": "object", "properties": {}});
    }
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
    if !output.contains_key("properties") {
        output.insert("properties".to_owned(), Value::Object(Map::new()));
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
        if key == "anyOf" {
            if let Some(items) = value.as_array() {
                output.insert(
                    key.clone(),
                    Value::Array(items.iter().map(compatible_schema_value).collect()),
                );
            } else {
                output.insert(key.clone(), value.clone());
            }
            continue;
        }
        output.insert(key.clone(), value.clone());
    }
    if object.is_empty() || object.get("type").and_then(Value::as_str) == Some("object") {
        output
            .entry("properties".to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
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
        if key == "anyOf" {
            if let Some(items) = value.as_array() {
                output.insert(
                    key.clone(),
                    Value::Array(
                        items
                            .iter()
                            .map(|item| strict_schema_value(item, false))
                            .collect(),
                    ),
                );
            } else {
                output.insert(key.clone(), value.clone());
            }
            continue;
        }
        output.insert(key.clone(), value.clone());
    }

    if object.is_empty() || object.get("type").and_then(Value::as_str) == Some("object") {
        output
            .entry("properties".to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        output
            .entry("required".to_owned())
            .or_insert_with(|| Value::Array(Vec::new()));
        output
            .entry("additionalProperties".to_owned())
            .or_insert_with(|| Value::Bool(false));
        output
            .entry("type".to_owned())
            .or_insert_with(|| Value::String("object".to_owned()));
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
    // Exponential backoff: 1s, 2s, 4s, .  capped at 30s.
    // The deterministic offset (attempt % 5 * 100ms) provides spread without
    // pulling in an external rand dependency.
    let exp = attempt.min(5) as u32;
    let base_ms = 1000u64.saturating_mul(1u64 << exp);
    let cap_ms = 30_000u64;
    let jitter_ms = (attempt % 5) as u64 * 100;
    Duration::from_millis(base_ms.min(cap_ms) + jitter_ms)
}

fn should_retry_with_compatible_tool_schema(status: StatusCode, body: &str) -> bool {
    if !is_compatibility_client_error(status) {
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

fn should_retry_without_field(status: StatusCode, body: &str, field: &str) -> bool {
    if !is_compatibility_client_error(status) {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    let normalized_field = field.to_ascii_lowercase();
    let dotted_field = normalized_field.replace('_', ".");
    let spaced_field = normalized_field.replace('_', " ");
    let field_like = lower.contains(&normalized_field)
        || lower.contains(&dotted_field)
        || lower.contains(&spaced_field);
    if !field_like {
        return false;
    }
    [
        "unsupported",
        "unknown",
        "unrecognized",
        "invalid parameter",
        "invalid field",
        "not permitted",
        "not allowed",
        "extra inputs are not permitted",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn should_retry_with_required_instructions(status: StatusCode, body: &str) -> bool {
    if !is_compatibility_client_error(status) {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    lower.contains("instructions") && (lower.contains("required") || lower.contains("missing"))
}

fn is_compatibility_client_error(status: StatusCode) -> bool {
    status.is_client_error()
        && !matches!(
            status,
            StatusCode::UNAUTHORIZED
                | StatusCode::FORBIDDEN
                | StatusCode::NOT_FOUND
                | StatusCode::TOO_MANY_REQUESTS
        )
}

// ---------------------------------------------------------------------------
// Anthropic Messages API provider (/v1/messages)
// ---------------------------------------------------------------------------

const ANTHROPIC_DEFAULT_API_BASE: &str = "https://api.anthropic.com";
const ANTHROPIC_VERSION: &str = "2023-06-01";

#[derive(Clone)]
pub struct AnthropicConfig {
    pub api_key: String,
    pub api_base: String,
    pub model: String,
    pub timeout: Duration,
    pub stream_chunk_timeout: Duration,
    pub max_retries: usize,
}

impl fmt::Debug for AnthropicConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AnthropicConfig")
            .field("api_key", &"[REDACTED]")
            .field("api_base", &self.api_base)
            .field("model", &self.model)
            .field("timeout", &self.timeout)
            .field("stream_chunk_timeout", &self.stream_chunk_timeout)
            .field("max_retries", &self.max_retries)
            .finish()
    }
}

impl AnthropicConfig {
    pub fn new(api_key: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            api_base: ANTHROPIC_DEFAULT_API_BASE.to_owned(),
            model: model.into(),
            timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS),
            stream_chunk_timeout: Duration::from_secs(DEFAULT_STREAM_CHUNK_TIMEOUT_SECS),
            max_retries: DEFAULT_MAX_RETRIES,
        }
    }

    fn messages_url(&self) -> String {
        format!("{}/v1/messages", self.api_base.trim_end_matches('/'))
    }
}

#[derive(Clone, Debug)]
pub struct AnthropicProvider {
    client: reqwest::Client,
    config: AnthropicConfig,
}

impl AnthropicProvider {
    pub fn new(config: AnthropicConfig) -> ModelResult<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS))
            .build()?;
        Ok(Self { client, config })
    }

    fn build_request_body(&self, request: &ModelRequest, stream: bool) -> Value {
        // Anthropic separates system messages from the conversation messages.
        let mut system_parts: Vec<String> = Vec::new();
        let mut conversation: Vec<Value> = Vec::new();
        let mut pending_tool_ids = BTreeMap::<String, String>::new();

        for message in &request.messages {
            match &message.role {
                MessageRole::System => {
                    pending_tool_ids.clear();
                    if let Some(content) = &message.content {
                        system_parts.push(content.clone());
                    }
                }
                MessageRole::Tool => {
                    // Anthropic tool results are sent as role=user with tool_result content blocks.
                    let tool_use_id = message
                        .engine_call_id
                        .as_ref()
                        .map(|id| {
                            pending_tool_ids
                                .get(id.as_str())
                                .cloned()
                                .unwrap_or_else(|| id.as_str().to_owned())
                        })
                        .unwrap_or_default();
                    if !tool_use_id.is_empty() {
                        pending_tool_ids.retain(|_, mapped_id| mapped_id != &tool_use_id);
                    }
                    conversation.push(json!({
                        "role": "user",
                        "content": vec![json!({
                            "type": "tool_result",
                            "tool_use_id": tool_use_id,
                            "content": message.content.clone().unwrap_or_default(),
                        })],
                    }));
                }
                MessageRole::Assistant => {
                    if message.tool_calls.is_empty() {
                        pending_tool_ids.clear();
                        conversation.push(json!({
                            "role": "assistant",
                            "content": message.content.clone().unwrap_or_default(),
                        }));
                    } else {
                        pending_tool_ids.clear();
                        let mut content_blocks: Vec<Value> = Vec::new();
                        if let Some(text) = &message.content {
                            if !text.is_empty() {
                                content_blocks.push(json!({
                                    "type": "text",
                                    "text": text,
                                }));
                            }
                        }
                        for call in &message.tool_calls {
                            let tool_use_id = call.id.as_str().to_owned();
                            pending_tool_ids.insert(tool_use_id.clone(), tool_use_id.clone());
                            if let Some(call_id) = call.call_id.as_ref() {
                                pending_tool_ids.insert(call_id.clone(), tool_use_id.clone());
                            }
                            content_blocks.push(json!({
                                "type": "tool_use",
                                "id": tool_use_id,
                                "name": &call.name,
                                "input": call.arguments,
                            }));
                        }
                        conversation.push(json!({
                            "role": "assistant",
                            "content": content_blocks,
                        }));
                    }
                }
                MessageRole::User => {
                    pending_tool_ids.clear();
                    conversation.push(json!({
                        "role": "user",
                        "content": anthropic_content(message),
                    }));
                }
            }
        }

        let mut body = json!({
            "model": &self.config.model,
            "max_tokens": request.max_tokens.unwrap_or(4096),
            "stream": stream,
            "messages": conversation,
        });

        if !system_parts.is_empty() {
            body["system"] = json!(system_parts.join("\n\n"));
        }

        if !request.tools.is_empty() {
            body["tools"] = Value::Array(request.tools.iter().map(anthropic_tool).collect());
            body["tool_choice"] = anthropic_tool_choice(request.tool_choice);
        }

        if let Some(temperature) = request.temperature {
            body["temperature"] = json!(temperature);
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

            let builder = self
                .client
                .post(self.config.messages_url())
                .header("x-api-key", &self.config.api_key)
                .header("anthropic-version", ANTHROPIC_VERSION)
                .header("content-type", "application/json")
                .json(&body);

            let result = tokio::select! {
                _ = cancellation.cancelled() => return Err(ModelError::Cancelled),
                result = tokio::time::timeout(self.config.timeout, builder.send()) => {
                    match result {
                        Ok(result) => result,
                        Err(_) => return Err(ModelError::Timeout),
                    }
                }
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
impl ModelProvider for AnthropicProvider {
    async fn smoke_test(&self, tools: Vec<EngineActionDefinition>) -> ModelResult<()> {
        run_model_probe(self, tools).await
    }

    async fn stream_chat(
        &self,
        request: ModelRequest,
        cancellation: CancellationToken,
    ) -> ModelResult<ModelEventStream> {
        let body = self.build_request_body(&request, true);
        let response = self.send_stream_request(body, &cancellation).await?;
        let chunks = Box::pin(
            response
                .bytes_stream()
                .map(|chunk| chunk.map(|bytes| bytes.to_vec())),
        );
        Ok(stream_anthropic_chunks(
            chunks,
            cancellation,
            self.config.stream_chunk_timeout,
        ))
    }
}

fn anthropic_tool(tool: &EngineActionDefinition) -> Value {
    json!({
        "name": &tool.name,
        "description": &tool.description,
        "input_schema": &tool.input_schema,
    })
}

fn anthropic_tool_choice(choice: ToolChoice) -> Value {
    match choice {
        ToolChoice::Auto => json!({"type": "auto"}),
        ToolChoice::Required => json!({"type": "any"}),
    }
}

fn anthropic_content(message: &Message) -> Value {
    if message.attachments.is_empty() {
        return Value::String(message.content.clone().unwrap_or_default());
    }
    Value::Array(
        prepared_content_parts(message)
            .into_iter()
            .map(|part| match part {
                PreparedContentPart::Text(text) => json!({"type": "text", "text": text}),
                PreparedContentPart::Image {
                    mime_type,
                    data_base64,
                } => json!({
                    "type": "image",
                    "source": {
                        "type": "base64",
                        "media_type": mime_type,
                        "data": data_base64,
                    },
                }),
            })
            .collect(),
    )
}

fn stream_anthropic_chunks(
    mut chunks: Pin<Box<dyn Stream<Item = Result<Vec<u8>, reqwest::Error>> + Send>>,
    cancellation: CancellationToken,
    chunk_timeout: Duration,
) -> ModelEventStream {
    let output = stream! {
        let mut buffer = String::new();
        let mut state = AnthropicStreamState::default();
        let mut current_event = String::new();

        loop {
            let chunk = tokio::select! {
                _ = cancellation.cancelled() => {
                    yield Err(ModelError::Cancelled);
                    return;
                }
                chunk = tokio::time::timeout(chunk_timeout, chunks.next()) => chunk,
            };

            let chunk = match chunk {
                Ok(chunk) => chunk,
                Err(_) => {
                    yield Err(ModelError::Timeout);
                    return;
                }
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

                if let Some(ev) = line.strip_prefix("event:").map(str::trim) {
                    current_event = ev.to_owned();
                    continue;
                }
                let Some(data) = line.strip_prefix("data:").map(str::trim) else {
                    continue;
                };
                if data.is_empty() {
                    continue;
                }

                match state.apply_event(&current_event, data) {
                    Ok(events) => {
                        for event in events {
                            match event {
                                ModelEvent::Done(_) => {
                                    yield Ok(event);
                                    return;
                                }
                                _ => yield Ok(event),
                            }
                        }
                    }
                    Err(error) => {
                        yield Err(error);
                        return;
                    }
                }
                current_event.clear();
            }
        }

        yield Ok(ModelEvent::Done(state.finish()));
    };

    Box::pin(output)
}

#[derive(Default)]
struct AnthropicStreamState {
    content: String,
    tool_calls: BTreeMap<String, PartialAnthropicToolCall>,
    emitted_tool_calls: Vec<String>,
    finish_reason: Option<String>,
    usage: Option<TokenUsage>,
}

#[derive(Default)]
struct PartialAnthropicToolCall {
    #[allow(dead_code)]
    id: String,
    name: String,
    arguments: String,
}

impl AnthropicStreamState {
    fn apply_event(&mut self, event_type: &str, data: &str) -> ModelResult<Vec<ModelEvent>> {
        let value: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(e) => {
                eprintln!(
                    "[opend-model] Warning: failed to parse Anthropic SSE data for event '{}': {}. Data: {}",
                    event_type, e, data
                );
                return Ok(Vec::new());
            }
        };

        match event_type {
            "message_start" => {
                if let Some(message) = value.get("message") {
                    if let Some(usage) = message.get("usage") {
                        let input_tokens = usage
                            .get("input_tokens")
                            .and_then(value_to_u64)
                            .unwrap_or_default();
                        let output_tokens = usage
                            .get("output_tokens")
                            .and_then(value_to_u64)
                            .unwrap_or_default();
                        let token_usage = TokenUsage {
                            prompt_tokens: input_tokens,
                            completion_tokens: output_tokens,
                            total_tokens: input_tokens + output_tokens,
                        };
                        self.usage = Some(token_usage.clone());
                        return Ok(vec![ModelEvent::Usage(token_usage)]);
                    }
                }
                Ok(Vec::new())
            }
            "content_block_start" => {
                let mut events = Vec::new();
                let content_block = value.get("content_block");
                if let Some(block) = content_block {
                    let block_type = block.get("type").and_then(Value::as_str);
                    if let Some("tool_use") = block_type {
                        let id = block
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let name = block
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        if !id.is_empty() {
                            self.tool_calls.entry(id.clone()).or_insert_with(|| {
                                PartialAnthropicToolCall {
                                    id: id.clone(),
                                    name: name.clone(),
                                    arguments: String::new(),
                                }
                            });
                            if !name.is_empty() {
                                if let Some(entry) = self.tool_calls.get_mut(&id) {
                                    entry.name = name.clone();
                                }
                            }
                            events.push(ModelEvent::ToolCallDelta(ToolCallDelta {
                                index: 0,
                                id: Some(id),
                                name_delta: Some(name),
                                arguments_delta: None,
                            }));
                        }
                    }
                }
                Ok(events)
            }
            "content_block_delta" => {
                let mut events = Vec::new();
                let index = value.get("index").and_then(Value::as_u64).unwrap_or(0);
                if let Some(delta) = value.get("delta") {
                    let delta_type = delta.get("type").and_then(Value::as_str);
                    match delta_type {
                        Some("text_delta") => {
                            let text = delta
                                .get("text")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned();
                            self.content.push_str(&text);
                            events.push(ModelEvent::TextDelta(text));
                        }
                        Some("input_json_delta") => {
                            let partial_json = delta
                                .get("partial_json")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned();

                            // Find the most recent tool call that is still accumulating arguments.
                            let active_id = self
                                .tool_calls
                                .iter()
                                .rev()
                                .find(|(_, tc)| !tc.name.is_empty())
                                .map(|(id, _)| id.clone())
                                .unwrap_or_default();

                            if let Some(entry) = self.tool_calls.get_mut(&active_id) {
                                entry.arguments.push_str(&partial_json);
                            }

                            events.push(ModelEvent::ToolCallDelta(ToolCallDelta {
                                index,
                                id: if active_id.is_empty() {
                                    None
                                } else {
                                    Some(active_id)
                                },
                                name_delta: None,
                                arguments_delta: Some(partial_json),
                            }));
                        }
                        _ => {}
                    }
                }
                Ok(events)
            }
            "content_block_stop" => {
                // When a tool_use content block stops, finalize it.
                let index_val = value.get("index").and_then(Value::as_u64);
                if let Some(_idx) = index_val {
                    // Check if there's a tool call that needs completing.
                    // Find tool calls that haven't been emitted yet.
                    for id in self.tool_calls.keys() {
                        if self.emitted_tool_calls.contains(id) {
                            continue;
                        }
                    }
                    Ok(Vec::new())
                } else {
                    Ok(Vec::new())
                }
            }
            "message_delta" => {
                let mut events = Vec::new();
                if let Some(delta) = value.get("delta") {
                    if let Some(stop_reason) = delta.get("stop_reason").and_then(Value::as_str) {
                        self.finish_reason = Some(stop_reason.to_owned());
                    }
                }
                if let Some(usage) = value.get("usage") {
                    let output_tokens = usage
                        .get("output_tokens")
                        .and_then(value_to_u64)
                        .unwrap_or_default();
                    if let Some(existing) = &mut self.usage {
                        existing.completion_tokens = output_tokens;
                        existing.total_tokens = existing.prompt_tokens + output_tokens;
                        events.push(ModelEvent::Usage(existing.clone()));
                    }
                }
                Ok(events)
            }
            "message_stop" => {
                // Emit completed tool call events and final Done.
                let mut events = self.emit_completed_tool_calls();
                events.push(ModelEvent::Done(self.finish()));
                Ok(events)
            }
            "error" => Err(ModelError::Provider(data.to_owned())),
            _ => Ok(Vec::new()),
        }
    }

    fn emit_completed_tool_calls(&mut self) -> Vec<ModelEvent> {
        let mut events = Vec::new();
        for (id, partial) in &self.tool_calls {
            if self.emitted_tool_calls.contains(id) {
                continue;
            }
            self.emitted_tool_calls.push(id.clone());
            events.push(ModelEvent::ToolCallCompleted(ToolCallInfo {
                id: id.clone().into(),
                call_id: None,
                name: partial.name.clone(),
                arguments: partial.arguments.clone(),
            }));
        }
        events
    }

    fn finish(&self) -> ModelCompletion {
        let tool_calls: Vec<ToolCallInfo> = self
            .tool_calls
            .iter()
            .filter(|(_, partial)| !partial.name.is_empty())
            .map(|(id, partial)| ToolCallInfo {
                id: id.clone().into(),
                call_id: None,
                name: partial.name.clone(),
                arguments: partial.arguments.clone(),
            })
            .collect();

        ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: if self.content.is_empty() {
                    None
                } else {
                    Some(self.content.clone())
                },
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls,
                engine_call_id: None,
            },
            finish_reason: self.finish_reason.clone(),
            usage: self.usage.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;
    use opend_protocol::{PermissionLevel, ToolCallId};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    fn user_message(content: &str, attachments: Vec<MessageAttachment>) -> Message {
        Message {
            role: MessageRole::User,
            content: Some(content.to_owned()),
            reasoning_content: None,
            attachments,
            tool_calls: Vec::new(),
            engine_call_id: None,
        }
    }

    fn test_attachment(
        id: &str,
        name: &str,
        mime_type: &str,
        kind: MessageAttachmentKind,
        local_path: Option<&Path>,
    ) -> MessageAttachment {
        MessageAttachment {
            id: id.to_owned(),
            name: name.to_owned(),
            mime_type: mime_type.to_owned(),
            kind,
            size: 3,
            sha256: "abc123".to_owned(),
            storage_path: format!("attachments/session/{id}/{name}"),
            local_path: local_path.map(|path| path.display().to_string()),
        }
    }

    fn streaming_chat_message(content: &str) -> ModelRequest {
        ModelRequest::new(vec![Message {
            role: MessageRole::User,
            content: Some(content.to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }])
    }

    fn test_done(content: &str) -> ModelEvent {
        ModelEvent::Done(ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: Some(content.to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            },
            finish_reason: Some("stop".to_owned()),
            usage: None,
        })
    }

    struct GatewayTestProvider {
        requests: Arc<Mutex<Vec<ModelRequest>>>,
        error: Option<ModelError>,
    }

    #[async_trait::async_trait]
    impl ModelProvider for GatewayTestProvider {
        async fn stream_chat(
            &self,
            request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> ModelResult<ModelEventStream> {
            self.requests.lock().unwrap().push(request);
            if let Some(error) = &self.error {
                return Err(match error {
                    ModelError::Cancelled => ModelError::Cancelled,
                    ModelError::Timeout => ModelError::Timeout,
                    ModelError::Provider(message) => ModelError::Provider(message.clone()),
                    other => ModelError::Provider(other.to_string()),
                });
            }
            Ok(Box::pin(stream::iter(vec![
                Ok(ModelEvent::TextDelta("pong".to_owned())),
                Ok(test_done("pong")),
            ])))
        }
    }

    struct RecordingObserver {
        contexts: Arc<Mutex<Vec<ModelCallContext>>>,
    }

    impl ModelCallObserver for RecordingObserver {
        fn record_model_call(&self, context: &ModelCallContext, _request: &ModelRequest) {
            self.contexts.lock().unwrap().push(context.clone());
        }
    }

    #[tokio::test]
    async fn default_model_gateway_streams_through_provider() {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let gateway = DefaultModelGateway::new(Arc::new(GatewayTestProvider {
            requests: requests.clone(),
            error: None,
        }));

        let mut stream = gateway
            .stream_model(
                ModelCallContext::new(
                    SessionId::from("session-1"),
                    RunId::from("run-1"),
                    "test",
                    ModelCallPurpose::AgentTurn,
                ),
                streaming_chat_message("ping"),
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert!(matches!(
            futures_util::StreamExt::next(&mut stream).await,
            Some(Ok(ModelEvent::TextDelta(text))) if text == "pong"
        ));
        assert_eq!(requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn default_model_gateway_records_call_context_for_observer() {
        let contexts = Arc::new(Mutex::new(Vec::new()));
        let gateway = DefaultModelGateway::with_observer(
            Arc::new(GatewayTestProvider {
                requests: Arc::new(Mutex::new(Vec::new())),
                error: None,
            }),
            Arc::new(RecordingObserver {
                contexts: contexts.clone(),
            }),
        );

        let context = ModelCallContext::new(
            SessionId::from("session-1"),
            RunId::from("run-1"),
            "opend-core::intent_compiler",
            ModelCallPurpose::IntentCompile,
        );
        let _ = gateway
            .stream_model(
                context.clone(),
                streaming_chat_message("classify"),
                CancellationToken::new(),
            )
            .await
            .unwrap();

        assert_eq!(contexts.lock().unwrap().as_slice(), &[context]);
    }

    #[tokio::test]
    async fn default_model_gateway_preserves_provider_errors() {
        let gateway = DefaultModelGateway::new(Arc::new(GatewayTestProvider {
            requests: Arc::new(Mutex::new(Vec::new())),
            error: Some(ModelError::Timeout),
        }));

        let error = match gateway
            .stream_model(
                ModelCallContext::new(
                    SessionId::from("session-1"),
                    RunId::from("run-1"),
                    "test",
                    ModelCallPurpose::AgentTurn,
                ),
                streaming_chat_message("ping"),
                CancellationToken::new(),
            )
            .await
        {
            Ok(_) => panic!("expected provider timeout"),
            Err(error) => error,
        };

        assert!(matches!(error, ModelError::Timeout));
    }

    fn serve_slow_chat_completion_stream(
        delay_between_chunks: Duration,
    ) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(read) => request.extend_from_slice(&buffer[..read]),
                    Err(_) => break,
                }
            }

            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\n\
                      content-type: text/event-stream\r\n\
                      connection: close\r\n\r\n",
                )
                .unwrap();
            stream
                .write_all(br#"data: {"choices":[{"delta":{"content":"slow "}}]}"#)
                .unwrap();
            stream.write_all(b"\n\n").unwrap();
            stream.flush().unwrap();

            thread::sleep(delay_between_chunks);

            stream
                .write_all(
                    br#"data: {"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}"#,
                )
                .unwrap();
            stream.write_all(b"\n\ndata: [DONE]\n\n").unwrap();
            stream.flush().unwrap();
        });
        (format!("http://{addr}/v1"), handle)
    }

    #[tokio::test]
    async fn streaming_chat_timeout_applies_to_response_start_not_total_body_duration() {
        let (api_base, server) = serve_slow_chat_completion_stream(Duration::from_millis(250));
        let mut config = OpenAICompatibleConfig::new("sk-test", "gpt-test");
        config.api_base = api_base;
        config.timeout = Duration::from_millis(100);
        config.stream_chunk_timeout = Duration::from_secs(1);
        config.max_retries = 0;
        let provider = OpenAICompatibleProvider::new(config).unwrap();

        let mut events = provider
            .stream_chat(
                streaming_chat_message("keep streaming"),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        let mut text = String::new();
        while let Some(event) = events.next().await {
            match event.unwrap() {
                ModelEvent::TextDelta(delta) => text.push_str(&delta),
                ModelEvent::Done(_) => break,
                _ => {}
            }
        }

        server.join().unwrap();
        assert_eq!(text, "slow done");
    }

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
                    reasoning_content: None,
                    attachments: Vec::new(),
                    tool_calls: Vec::new(),
                    engine_call_id: None,
                },
                Message {
                    role: MessageRole::Tool,
                    content: Some("ok".to_owned()),
                    reasoning_content: None,
                    attachments: Vec::new(),
                    tool_calls: Vec::new(),
                    engine_call_id: Some(ToolCallId::from("call-1")),
                },
            ],
            tools: vec![EngineActionDefinition {
                name: "read_file".to_owned(),
                description: "Read a file".to_owned(),
                input_schema: json!({"type": "object"}),
                permission_level: PermissionLevel::Read,
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: Vec::new(),
                engine_id: None,
            }],
            temperature: Some(0.0),
            max_tokens: Some(128),
            tool_choice: ToolChoice::Auto,
        };

        let body = provider.request_body(&request);

        assert_eq!(body["model"], "gpt-test");
        assert_eq!(body["stream"], true);
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["messages"][1]["engine_call_id"], "call-1");
        assert_eq!(body["tools"][0]["function"]["name"], "read_file");
        assert_eq!(body["tool_choice"], "auto");
    }

    #[test]
    fn chat_completions_replay_normalizes_tool_result_correlation_id() {
        let provider =
            OpenAICompatibleProvider::new(OpenAICompatibleConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let request = ModelRequest::new(vec![
            Message {
                role: MessageRole::Assistant,
                content: Some("I'll inspect the project.".to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: vec![ToolCallInfo {
                    id: ToolCallId::from("fc_0bbf4bb1716a11840169fc37d378a48191848c3c4289bf5acf"),
                    call_id: Some("call_D9p1Zvfcor2623QlfzKZAJOT".to_owned()),
                    name: "run_command".to_owned(),
                    arguments: r#"{"command":"pwd"}"#.to_owned(),
                }],
                engine_call_id: None,
            },
            Message {
                role: MessageRole::Tool,
                content: Some("F:\\workspace\\home\\doWill".to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: Some(ToolCallId::from("call_D9p1Zvfcor2623QlfzKZAJOT")),
            },
        ]);

        let body = provider.request_body(&request);

        assert_eq!(
            body["messages"][0]["tool_calls"][0]["id"],
            "fc_0bbf4bb1716a11840169fc37d378a48191848c3c4289bf5acf"
        );
        assert_eq!(
            body["messages"][1]["engine_call_id"],
            "fc_0bbf4bb1716a11840169fc37d378a48191848c3c4289bf5acf"
        );
    }

    #[test]
    fn provider_tool_replay_probe_exercises_distinct_item_and_correlation_ids() {
        let provider =
            OpenAICompatibleProvider::new(OpenAICompatibleConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let request = provider_tool_replay_probe_request();

        let body = provider.request_body(&request);

        assert_eq!(
            body["messages"][1]["tool_calls"][0]["id"],
            "call_opend_probe_item"
        );
        assert_eq!(
            body["messages"][2]["engine_call_id"],
            "call_opend_probe_item"
        );
        assert_eq!(body["tools"][0]["function"]["name"], "opend_probe");
    }

    #[test]
    fn chat_completions_replays_assistant_reasoning_content() {
        let provider =
            OpenAICompatibleProvider::new(OpenAICompatibleConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let request = ModelRequest::new(vec![Message {
            role: MessageRole::Assistant,
            content: Some("answer".to_owned()),
            reasoning_content: Some("hidden reasoning state".to_owned()),
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }]);

        let body = provider.request_body(&request);

        assert_eq!(
            body["messages"][0]["reasoning_content"],
            "hidden reasoning state"
        );
    }

    #[test]
    fn chat_compatibility_infers_unsupported_fields_from_provider_errors() {
        let provider =
            OpenAICompatibleProvider::new(OpenAICompatibleConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let current = provider.default_compatibility();

        let without_temperature = provider
            .next_compatibility(
                current,
                StatusCode::BAD_REQUEST,
                "Unsupported parameter: temperature",
            )
            .unwrap();
        assert!(!without_temperature.include_temperature);

        let without_stream_options = provider
            .next_compatibility(
                current,
                StatusCode::BAD_REQUEST,
                "Unknown field stream_options",
            )
            .unwrap();
        assert!(!without_stream_options.include_stream_options);

        assert!(provider
            .next_compatibility(current, StatusCode::NOT_FOUND, "model not found")
            .is_none());
    }

    #[test]
    fn chat_completions_request_body_maps_attachment_content_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let image_path = dir.path().join("pixel.png");
        fs::write(&image_path, [1_u8, 2, 3]).unwrap();
        let provider =
            OpenAICompatibleProvider::new(OpenAICompatibleConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let request = ModelRequest::new(vec![user_message(
            "inspect",
            vec![
                test_attachment(
                    "image-1",
                    "pixel.png",
                    "image/png",
                    MessageAttachmentKind::Image,
                    Some(&image_path),
                ),
                test_attachment(
                    "binary-1",
                    "report.pdf",
                    "application/pdf",
                    MessageAttachmentKind::Binary,
                    Some(&dir.path().join("report.pdf")),
                ),
            ],
        )]);

        let body = provider.request_body(&request);
        let content = body["messages"][0]["content"].as_array().unwrap();

        assert_eq!(content[0], json!({"type": "text", "text": "inspect"}));
        assert_eq!(content[1]["type"], "image_url");
        assert_eq!(content[1]["image_url"]["url"], "data:image/png;base64,AQID");
        assert_eq!(content[2]["type"], "text");
        let binary_text = content[2]["text"].as_str().unwrap();
        assert!(binary_text.contains("local_path="));
        assert!(binary_text.contains("use read_document with local_path"));
    }

    #[test]
    fn responses_request_body_maps_attachment_content_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let image_path = dir.path().join("pixel.png");
        fs::write(&image_path, [1_u8, 2, 3]).unwrap();
        let provider =
            OpenAIResponsesProvider::new(OpenAIResponsesConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let request = ModelRequest::new(vec![user_message(
            "inspect",
            vec![test_attachment(
                "image-1",
                "pixel.png",
                "image/png",
                MessageAttachmentKind::Image,
                Some(&image_path),
            )],
        )]);

        let body = provider.build_request_body(&request, true);
        let content = body["input"][0]["content"].as_array().unwrap();

        assert_eq!(content[0], json!({"type": "input_text", "text": "inspect"}));
        assert_eq!(content[1]["type"], "input_image");
        assert_eq!(content[1]["image_url"], "data:image/png;base64,AQID");
    }

    #[test]
    fn binary_attachment_without_local_path_still_reports_omitted_content() {
        let provider =
            OpenAICompatibleProvider::new(OpenAICompatibleConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let request = ModelRequest::new(vec![user_message(
            "inspect",
            vec![test_attachment(
                "binary-1",
                "archive.bin",
                "application/octet-stream",
                MessageAttachmentKind::Binary,
                None,
            )],
        )]);

        let body = provider.request_body(&request);
        let content = body["messages"][0]["content"].as_array().unwrap();
        let text = content[1]["text"].as_str().unwrap();

        assert!(text.contains("binary content omitted"));
        assert!(!text.contains("local_path="));
    }

    #[test]
    fn pdf_attachment_metadata_points_agent_to_read_document() {
        let dir = tempfile::tempdir().unwrap();
        let pdf_path = dir.path().join("report.pdf");
        fs::write(&pdf_path, b"%PDF").unwrap();
        let provider =
            OpenAICompatibleProvider::new(OpenAICompatibleConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let request = ModelRequest::new(vec![user_message(
            "inspect",
            vec![test_attachment(
                "binary-1",
                "report.pdf",
                "application/pdf",
                MessageAttachmentKind::Binary,
                Some(&pdf_path),
            )],
        )]);

        let body = provider.request_body(&request);
        let content = body["messages"][0]["content"].as_array().unwrap();
        let text = content[1]["text"].as_str().unwrap();

        assert!(text.contains("local_path="));
        assert!(text.contains("use read_document with local_path"));
    }

    #[test]
    fn office_attachment_metadata_points_agent_to_read_document_even_with_legacy_mime() {
        let dir = tempfile::tempdir().unwrap();
        let pptx_path = dir.path().join("template.pptx");
        fs::write(&pptx_path, b"pptx").unwrap();
        let provider =
            OpenAICompatibleProvider::new(OpenAICompatibleConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let request = ModelRequest::new(vec![user_message(
            "use the uploaded template",
            vec![test_attachment(
                "binary-1",
                "template.pptx",
                "application/octet-stream",
                MessageAttachmentKind::Binary,
                Some(&pptx_path),
            )],
        )]);

        let body = provider.request_body(&request);
        let content = body["messages"][0]["content"].as_array().unwrap();
        let text = content[1]["text"].as_str().unwrap();

        assert!(text.contains("local_path="));
        assert!(text.contains("use read_document with local_path"));
        assert!(text.contains("other file tools cannot access staged attachments"));
    }

    #[test]
    fn responses_replay_omits_non_responses_function_call_item_id() {
        let provider =
            OpenAIResponsesProvider::new(OpenAIResponsesConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let request = ModelRequest::new(vec![Message {
            role: MessageRole::Assistant,
            content: None,
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: vec![ToolCallInfo {
                id: ToolCallId::from("call_00_9OfxHsUOR5ZqArJYprwT3150"),
                call_id: None,
                name: "read_file".to_owned(),
                arguments: r#"{"path":"README.md"}"#.to_owned(),
            }],
            engine_call_id: None,
        }]);

        let body = provider.build_request_body(&request, true);
        let call = &body["input"][0];

        assert!(call.get("id").is_none());
        assert_eq!(call["call_id"], "call_00_9OfxHsUOR5ZqArJYprwT3150");
        assert_eq!(call["type"], "function_call");
    }

    #[test]
    fn responses_replay_keeps_responses_function_call_item_id() {
        let provider =
            OpenAIResponsesProvider::new(OpenAIResponsesConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let request = ModelRequest::new(vec![Message {
            role: MessageRole::Assistant,
            content: None,
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: vec![ToolCallInfo {
                id: ToolCallId::from("fc_123"),
                call_id: Some("call_123".to_owned()),
                name: "read_file".to_owned(),
                arguments: r#"{"path":"README.md"}"#.to_owned(),
            }],
            engine_call_id: None,
        }]);

        let body = provider.build_request_body(&request, true);
        let call = &body["input"][0];

        assert_eq!(call["id"], "fc_123");
        assert_eq!(call["call_id"], "call_123");
    }

    #[test]
    fn custom_http_messages_placeholder_uses_openai_attachment_shape() {
        let provider = HttpTemplateProvider::new(HttpTemplateConfig {
            api_key: "sk-test".to_owned(),
            model: "custom-test".to_owned(),
            api_base: "https://example.test/v1".to_owned(),
            timeout: Duration::from_secs(1),
            stream_chunk_timeout: Duration::from_secs(1),
            max_retries: 0,
            request: HttpRequestTemplate {
                method: "POST".to_owned(),
                url: "{{api_base}}/chat".to_owned(),
                headers: BTreeMap::new(),
                body: json!({"messages": "{{messages}}"}),
            },
            response: HttpResponseTemplate::default(),
        })
        .unwrap();
        let request = ModelRequest::new(vec![user_message(
            "inspect",
            vec![test_attachment(
                "binary-1",
                "report.pdf",
                "application/pdf",
                MessageAttachmentKind::Binary,
                Some(Path::new("C:/tmp/report.pdf")),
            )],
        )]);

        let rendered = provider.render_request(&request).unwrap();
        let content = rendered.body["messages"][0]["content"].as_array().unwrap();

        assert_eq!(content[0], json!({"type": "text", "text": "inspect"}));
        assert!(content[1]["text"].as_str().unwrap().contains("local_path="));
        assert!(content[1]["text"]
            .as_str()
            .unwrap()
            .contains("use read_document with local_path"));
    }

    fn serve_custom_http_retry_sequence() -> (String, thread::JoinHandle<usize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let responses = [
                (
                    "502 Bad Gateway",
                    r#"{"error":{"message":"upstream temporarily unavailable"}}"#,
                ),
                ("200 OK", r#"{"text":"ok"}"#),
            ];
            let mut served = 0usize;
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = Vec::new();
                let mut buffer = [0u8; 1024];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    match stream.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(read) => request.extend_from_slice(&buffer[..read]),
                        Err(_) => break,
                    }
                }
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
                stream.flush().unwrap();
                served += 1;
            }
            served
        });
        (format!("http://{addr}/chat"), handle)
    }

    #[tokio::test]
    async fn custom_http_retries_retryable_status_before_completion() {
        let (url, server) = serve_custom_http_retry_sequence();
        let provider = HttpTemplateProvider::new(HttpTemplateConfig {
            api_key: "sk-test".to_owned(),
            model: "custom-test".to_owned(),
            api_base: "https://example.test/v1".to_owned(),
            timeout: Duration::from_secs(5),
            stream_chunk_timeout: Duration::from_secs(1),
            max_retries: 1,
            request: HttpRequestTemplate {
                method: "POST".to_owned(),
                url,
                headers: BTreeMap::new(),
                body: json!({"messages": "{{messages}}"}),
            },
            response: HttpResponseTemplate {
                text: Some("text".to_owned()),
                ..HttpResponseTemplate::default()
            },
        })
        .unwrap();

        let mut stream = provider
            .stream_chat(streaming_chat_message("hello"), CancellationToken::new())
            .await
            .unwrap();
        let mut text = String::new();
        while let Some(event) = stream.next().await {
            match event.unwrap() {
                ModelEvent::TextDelta(delta) => text.push_str(&delta),
                ModelEvent::Done(_) => break,
                _ => {}
            }
        }

        assert_eq!(text, "ok");
        assert_eq!(server.join().unwrap(), 2);
    }

    #[test]
    fn request_body_serializes_required_tool_choice() {
        let provider =
            OpenAICompatibleProvider::new(OpenAICompatibleConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let request = ModelRequest {
            messages: vec![Message {
                role: MessageRole::User,
                content: Some("hello".to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            }],
            tools: vec![EngineActionDefinition {
                name: "read_file".to_owned(),
                description: "Read a file".to_owned(),
                input_schema: json!({"type": "object"}),
                permission_level: PermissionLevel::Read,
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: Vec::new(),
                engine_id: None,
            }],
            temperature: Some(0.0),
            max_tokens: Some(128),
            tool_choice: ToolChoice::Required,
        };

        let body = provider.request_body(&request);

        assert_eq!(body["tool_choice"], "required");
    }

    #[test]
    fn compatible_request_body_honors_field_compatibility_options() {
        let mut config = OpenAICompatibleConfig::new("sk-test", "gpt-test");
        config.api_base = "https://relay.example/v1/".to_owned();
        config.endpoint_path = "/chat".to_owned();
        config.include_stream_options = false;
        config.include_tool_choice = false;
        config.include_temperature = false;
        config.include_max_tokens = false;
        config.tool_schema = ToolSchemaMode::Compatible;
        let provider = OpenAICompatibleProvider::new(config).unwrap();
        let request = ModelRequest {
            messages: vec![Message {
                role: MessageRole::User,
                content: Some("hello".to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            }],
            tools: vec![EngineActionDefinition {
                name: "read_file".to_owned(),
                description: "Read a file".to_owned(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "path": {"type": "string"},
                        "line": {"type": "integer", "minimum": 1}
                    },
                    "required": ["path"]
                }),
                permission_level: PermissionLevel::Read,
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: Vec::new(),
                engine_id: None,
            }],
            temperature: Some(0.0),
            max_tokens: Some(128),
            tool_choice: ToolChoice::Required,
        };

        let body = provider.request_body(&request);

        assert_eq!(
            provider.config.chat_completions_url(),
            "https://relay.example/v1/chat"
        );
        assert!(body.get("stream_options").is_none());
        assert!(body.get("tool_choice").is_none());
        assert!(body.get("temperature").is_none());
        assert!(body.get("max_tokens").is_none());
        assert!(body["tools"][0]["function"].get("strict").is_none());
        assert!(
            body["tools"][0]["function"]["parameters"]["properties"]["line"]
                .get("minimum")
                .is_none()
        );
    }

    #[test]
    fn tool_schema_is_normalized_for_strict_openai_functions() {
        let tool = EngineActionDefinition {
            name: "apply_patch".to_owned(),
            description: "Apply patch".to_owned(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "patch": {"type": "string"},
                    "dry_run": {"type": "boolean"}
                },
                "required": ["path", "patch"]
            }),
            permission_level: PermissionLevel::Write,
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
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
        let tool = EngineActionDefinition {
            name: "read_file".to_owned(),
            description: "Read".to_owned(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Workspace-relative path."},
                    "start_line": {"type": "integer", "minimum": 1}
                },
                "required": ["path"]
            }),
            permission_level: PermissionLevel::Read,
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
        };

        let value = openai_tool(&tool);
        let start_line = &value["function"]["parameters"]["properties"]["start_line"];

        assert_eq!(start_line["type"], json!(["integer", "null"]));
        assert!(start_line.get("minimum").is_none());
    }

    #[test]
    fn compatible_tool_schema_preserves_original_required_fields() {
        let tool = EngineActionDefinition {
            name: "apply_patch".to_owned(),
            description: "Apply patch".to_owned(),
            input_schema: json!({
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
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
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
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            }],
            tools: Vec::new(),
            temperature: Some(0.0),
            max_tokens: Some(8),
            tool_choice: ToolChoice::Auto,
        };

        let body = provider.request_body_with_stream(&request, false);

        assert_eq!(body["stream"], false);
        assert!(body.get("stream_options").is_none());
    }

    #[test]
    fn responses_request_body_honors_field_compatibility_options() {
        let mut config = OpenAIResponsesConfig::new("sk-test", "gpt-test");
        config.api_base = "https://relay.example/v1/".to_owned();
        config.endpoint_path = "/responses-alt".to_owned();
        config.instructions = Some("Reply as OpenD.".to_owned());
        config.include_tool_choice = false;
        config.include_temperature = false;
        config.include_max_tokens = false;
        config.tool_schema = ToolSchemaMode::Compatible;
        let provider = OpenAIResponsesProvider::new(config).unwrap();
        let mut request = ModelRequest::new(vec![Message {
            role: MessageRole::User,
            content: Some("hello".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }]);
        request.temperature = Some(0.0);
        request.max_tokens = Some(128);
        request.tool_choice = ToolChoice::Required;
        request.tools = vec![EngineActionDefinition {
            name: "read_file".to_owned(),
            description: "Read a file".to_owned(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "line": {"type": "integer", "minimum": 1}
                },
                "required": ["path"]
            }),
            permission_level: PermissionLevel::Read,
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
        }];

        let body = provider.build_request_body(&request, true);

        assert_eq!(
            provider.config.responses_url(),
            "https://relay.example/v1/responses-alt"
        );
        assert_eq!(body["instructions"], "Reply as OpenD.");
        assert!(body.get("tool_choice").is_none());
        assert!(body.get("temperature").is_none());
        assert!(body.get("max_output_tokens").is_none());
        assert!(body["tools"][0]["parameters"]["properties"]["line"]
            .get("minimum")
            .is_none());
    }

    #[test]
    fn responses_compatibility_infers_required_instructions_and_unsupported_fields() {
        let provider =
            OpenAIResponsesProvider::new(OpenAIResponsesConfig::new("sk-test", "gpt-test"))
                .unwrap();
        let current = provider.default_compatibility();

        let with_instructions = provider
            .next_compatibility(
                current,
                StatusCode::BAD_REQUEST,
                r#"{"detail":"Instructions are required"}"#,
            )
            .unwrap();
        assert!(with_instructions.auto_instructions);

        let without_max_tokens = provider
            .next_compatibility(
                current,
                StatusCode::BAD_REQUEST,
                "Unsupported parameter: max_output_tokens",
            )
            .unwrap();
        assert!(!without_max_tokens.include_max_tokens);

        let request = ModelRequest::new(vec![Message {
            role: MessageRole::System,
            content: Some("System rules".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }]);
        let body =
            provider.build_request_body_with_compatibility(&request, false, with_instructions);
        assert_eq!(body["instructions"], "System rules");
    }

    #[test]
    fn responses_stream_skips_empty_function_argument_delta() {
        let mut state = ResponsesStreamState::default();

        let events = state
            .apply_event(
                "response.function_call_arguments.delta",
                r#"{"type":"response.function_call_arguments.delta"}"#,
            )
            .unwrap();
        assert!(events.is_empty());

        let events = state
            .apply_event(
                "response.function_call_arguments.delta",
                r#"{"type":"response.function_call_arguments.delta","call_id":"call-1","name":"write_file"}"#,
            )
            .unwrap();
        assert!(matches!(
            &events[0],
            ModelEvent::ToolCallDelta(delta)
                if delta.id.as_deref() == Some("call-1")
                    && delta.name_delta.as_deref() == Some("write_file")
                    && delta.arguments_delta.is_none()
        ));

        let events = state
            .apply_event(
                "response.function_call_arguments.delta",
                r#"{"type":"response.function_call_arguments.delta","call_id":"call-1","arguments_delta":"{\"path\":"}"#,
            )
            .unwrap();
        assert!(matches!(
            &events[0],
            ModelEvent::ToolCallDelta(delta)
                if delta.id.as_deref() == Some("call-1")
                    && delta.arguments_delta.as_deref() == Some("{\"path\":")
        ));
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
    fn openai_stream_state_treats_null_arrays_as_empty() {
        let mut state = OpenAIStreamState::default();

        let no_choices = state.apply_json(r#"{"choices":null}"#).unwrap();
        assert!(no_choices.is_empty());

        let text_events = state
            .apply_json(
                r#"{"choices":[{"delta":{"content":"ok","tool_calls":null},"finish_reason":"stop"}]}"#,
            )
            .unwrap();

        assert_eq!(text_events, vec![ModelEvent::TextDelta("ok".to_owned())]);
        let completion = state.finish();
        assert_eq!(completion.message.content.as_deref(), Some("ok"));
        assert!(completion.message.tool_calls.is_empty());
    }

    #[test]
    fn openai_stream_state_accumulates_reasoning_content() {
        let mut state = OpenAIStreamState::default();

        state
            .apply_json(
                r#"{"choices":[{"delta":{"reasoning_content":"step "},"finish_reason":null}]}"#,
            )
            .unwrap();
        state
            .apply_json(
                r#"{"choices":[{"delta":{"reasoning_content":"state","content":"answer"},"finish_reason":"stop"}]}"#,
            )
            .unwrap();

        let completion = state.finish();

        assert_eq!(completion.message.content.as_deref(), Some("answer"));
        assert_eq!(
            completion.message.reasoning_content.as_deref(),
            Some("step state")
        );
    }

    #[test]
    fn completion_converts_tool_call_arguments_to_protocol_calls() {
        let completion = ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: None,
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: vec![ToolCallInfo {
                    id: ToolCallId::from("call-1"),
                    call_id: None,
                    name: "read_file".to_owned(),
                    arguments: r#"{"path":"README.md"}"#.to_owned(),
                }],
                engine_call_id: None,
            },
            finish_reason: Some("tool_calls".to_owned()),
            usage: None,
        };

        let calls = completion.tool_calls_as_calls().unwrap();

        assert_eq!(calls[0].id, ToolCallId::from("call-1"));
        assert_eq!(calls[0].name, "read_file");
        assert_eq!(calls[0].arguments["path"], "README.md");
    }

    // -----------------------------------------------------------------------
    // Anthropic provider tests
    // -----------------------------------------------------------------------

    #[test]
    fn anthropic_request_body_extracts_system_and_maps_conversation() {
        let provider = AnthropicProvider::new(AnthropicConfig::new(
            "sk-ant-test",
            "claude-sonnet-4-20250514",
        ))
        .unwrap();
        let request = ModelRequest {
            messages: vec![
                Message {
                    role: MessageRole::System,
                    content: Some("You are helpful.".to_owned()),
                    reasoning_content: None,
                    attachments: Vec::new(),
                    tool_calls: Vec::new(),
                    engine_call_id: None,
                },
                Message {
                    role: MessageRole::User,
                    content: Some("hello".to_owned()),
                    reasoning_content: None,
                    attachments: Vec::new(),
                    tool_calls: Vec::new(),
                    engine_call_id: None,
                },
                Message {
                    role: MessageRole::Assistant,
                    content: Some("hi there".to_owned()),
                    reasoning_content: None,
                    attachments: Vec::new(),
                    tool_calls: Vec::new(),
                    engine_call_id: None,
                },
            ],
            tools: Vec::new(),
            temperature: Some(0.5),
            max_tokens: Some(1024),
            tool_choice: ToolChoice::Auto,
        };

        let body = provider.build_request_body(&request, true);

        assert_eq!(body["model"], "claude-sonnet-4-20250514");
        assert_eq!(body["max_tokens"], 1024);
        assert_eq!(body["stream"], true);
        assert_eq!(body["temperature"], 0.5);
        // System is extracted separately
        assert_eq!(body["system"], "You are helpful.");
        // Messages exclude system role
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["role"], "user");
        assert_eq!(messages[0]["content"], "hello");
        assert_eq!(messages[1]["role"], "assistant");
        assert_eq!(messages[1]["content"], "hi there");
    }

    #[test]
    fn anthropic_request_body_maps_attachment_content_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let image_path = dir.path().join("pixel.png");
        fs::write(&image_path, [1_u8, 2, 3]).unwrap();
        let provider = AnthropicProvider::new(AnthropicConfig::new(
            "sk-ant-test",
            "claude-sonnet-4-20250514",
        ))
        .unwrap();
        let request = ModelRequest::new(vec![user_message(
            "inspect",
            vec![test_attachment(
                "image-1",
                "pixel.png",
                "image/png",
                MessageAttachmentKind::Image,
                Some(&image_path),
            )],
        )]);

        let body = provider.build_request_body(&request, false);
        let content = body["messages"][0]["content"].as_array().unwrap();

        assert_eq!(content[0], json!({"type": "text", "text": "inspect"}));
        assert_eq!(content[1]["type"], "image");
        assert_eq!(content[1]["source"]["type"], "base64");
        assert_eq!(content[1]["source"]["media_type"], "image/png");
        assert_eq!(content[1]["source"]["data"], "AQID");
    }

    #[test]
    fn anthropic_request_body_maps_tools_with_input_schema() {
        let provider = AnthropicProvider::new(AnthropicConfig::new(
            "sk-ant-test",
            "claude-sonnet-4-20250514",
        ))
        .unwrap();
        let request = ModelRequest {
            messages: vec![Message {
                role: MessageRole::User,
                content: Some("list files".to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            }],
            tools: vec![EngineActionDefinition {
                name: "read_file".to_owned(),
                description: "Read a file".to_owned(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "path": {"type": "string"}
                    },
                    "required": ["path"]
                }),
                permission_level: PermissionLevel::Read,
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: Vec::new(),
                engine_id: None,
            }],
            temperature: None,
            max_tokens: None,
            tool_choice: ToolChoice::Required,
        };

        let body = provider.build_request_body(&request, true);

        assert_eq!(body["tools"][0]["name"], "read_file");
        assert_eq!(body["tools"][0]["description"], "Read a file");
        assert_eq!(body["tools"][0]["input_schema"]["type"], "object");
        // Anthropic uses {"type": "any"} for required tool choice
        assert_eq!(body["tool_choice"]["type"], "any");
    }

    #[test]
    fn anthropic_request_body_maps_tool_results_as_user_tool_result() {
        let provider = AnthropicProvider::new(AnthropicConfig::new(
            "sk-ant-test",
            "claude-sonnet-4-20250514",
        ))
        .unwrap();
        let request = ModelRequest {
            messages: vec![
                Message {
                    role: MessageRole::User,
                    content: Some("read README".to_owned()),
                    reasoning_content: None,
                    attachments: Vec::new(),
                    tool_calls: Vec::new(),
                    engine_call_id: None,
                },
                Message {
                    role: MessageRole::Assistant,
                    content: None,
                    reasoning_content: None,
                    attachments: Vec::new(),
                    tool_calls: vec![ToolCallInfo {
                        id: ToolCallId::from("toolu_123"),
                        call_id: None,
                        name: "read_file".to_owned(),
                        arguments: r#"{"path":"README.md"}"#.to_owned(),
                    }],
                    engine_call_id: None,
                },
                Message {
                    role: MessageRole::Tool,
                    content: Some("file contents here".to_owned()),
                    reasoning_content: None,
                    attachments: Vec::new(),
                    tool_calls: Vec::new(),
                    engine_call_id: Some(ToolCallId::from("toolu_123")),
                },
            ],
            tools: Vec::new(),
            temperature: None,
            max_tokens: None,
            tool_choice: ToolChoice::Auto,
        };

        let body = provider.build_request_body(&request, false);

        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);

        // User message
        assert_eq!(messages[0]["role"], "user");
        assert_eq!(messages[0]["content"], "read README");

        // Assistant with tool_use content block
        assert_eq!(messages[1]["role"], "assistant");
        let assistant_content = messages[1]["content"].as_array().unwrap();
        assert_eq!(assistant_content[0]["type"], "tool_use");
        assert_eq!(assistant_content[0]["id"], "toolu_123");
        assert_eq!(assistant_content[0]["name"], "read_file");

        // Tool result mapped as user message with tool_result content block
        assert_eq!(messages[2]["role"], "user");
        let tool_result_content = messages[2]["content"].as_array().unwrap();
        assert_eq!(tool_result_content[0]["type"], "tool_result");
        assert_eq!(tool_result_content[0]["tool_use_id"], "toolu_123");
        assert_eq!(tool_result_content[0]["content"], "file contents here");
    }

    #[test]
    fn anthropic_replay_normalizes_tool_result_correlation_id() {
        let provider = AnthropicProvider::new(AnthropicConfig::new(
            "sk-ant-test",
            "claude-sonnet-4-20250514",
        ))
        .unwrap();
        let request = provider_tool_replay_probe_request();

        let body = provider.build_request_body(&request, false);

        let messages = body["messages"].as_array().unwrap();
        let assistant_content = messages[1]["content"].as_array().unwrap();
        let tool_result_content = messages[2]["content"].as_array().unwrap();
        assert_eq!(assistant_content[0]["id"], "call_opend_probe_item");
        assert_eq!(
            tool_result_content[0]["tool_use_id"],
            "call_opend_probe_item"
        );
    }

    #[test]
    fn anthropic_config_debug_redacts_api_key() {
        let debug = format!(
            "{:?}",
            AnthropicConfig::new("sk-ant-secret123", "claude-sonnet-4-20250514")
        );

        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains("sk-ant-secret123"));
    }

    #[test]
    fn anthropic_stream_state_accumulates_text_tool_calls_usage_and_finish() {
        let mut state = AnthropicStreamState::default();

        // message_start with initial usage
        let events = state
            .apply_event(
                "message_start",
                r#"{"type":"message_start","message":{"id":"msg_123","type":"message","role":"assistant","usage":{"input_tokens":25,"output_tokens":1}}}"#,
            )
            .unwrap();
        assert!(matches!(&events[0], ModelEvent::Usage(u) if u.prompt_tokens == 25));

        // content_block_start with text
        let events = state
            .apply_event(
                "content_block_start",
                r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
            )
            .unwrap();
        assert!(events.is_empty());

        // content_block_delta with text_delta
        let events = state
            .apply_event(
                "content_block_delta",
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hel"}}"#,
            )
            .unwrap();
        assert_eq!(events, vec![ModelEvent::TextDelta("hel".to_owned())]);

        // content_block_stop for text block
        let events = state
            .apply_event(
                "content_block_stop",
                r#"{"type":"content_block_stop","index":0}"#,
            )
            .unwrap();
        assert!(events.is_empty());

        // content_block_start for tool_use
        let events = state
            .apply_event(
                "content_block_start",
                r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_abc","name":"read_file"}}"#,
            )
            .unwrap();
        assert!(
            matches!(&events[0], ModelEvent::ToolCallDelta(d) if d.id.as_deref() == Some("toolu_abc") && d.name_delta.as_deref() == Some("read_file"))
        );

        // content_block_delta with input_json_delta
        let events = state
            .apply_event(
                "content_block_delta",
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"path\":"}}"#,
            )
            .unwrap();
        assert!(
            matches!(&events[0], ModelEvent::ToolCallDelta(d) if d.arguments_delta.as_deref() == Some("{\"path\":"))
        );

        let events = state
            .apply_event(
                "content_block_delta",
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"\"README.md\"}"}}"#,
            )
            .unwrap();
        assert!(matches!(&events[0], ModelEvent::ToolCallDelta(d) if d.arguments_delta.is_some()));

        // content_block_stop for tool_use block
        let events = state
            .apply_event(
                "content_block_stop",
                r#"{"type":"content_block_stop","index":1}"#,
            )
            .unwrap();
        assert!(events.is_empty());

        // message_delta with stop_reason and final output_tokens
        let events = state
            .apply_event(
                "message_delta",
                r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":50}}"#,
            )
            .unwrap();
        assert!(
            matches!(&events[0], ModelEvent::Usage(u) if u.completion_tokens == 50 && u.prompt_tokens == 25)
        );

        // message_stop emits completed tool calls and Done
        let events = state
            .apply_event("message_stop", r#"{"type":"message_stop"}"#)
            .unwrap();
        // Should have: ToolCallCompleted + Done
        assert!(events.len() >= 2);
        assert!(
            matches!(&events[0], ModelEvent::ToolCallCompleted(info) if info.name == "read_file" && info.id.as_str() == "toolu_abc")
        );
        assert!(matches!(&events[events.len() - 1], ModelEvent::Done(_)));

        // Verify final state via finish
        let completion = state.finish();
        assert_eq!(completion.finish_reason.as_deref(), Some("tool_use"));
        assert_eq!(completion.message.content.as_deref(), Some("hel"));
        assert_eq!(completion.message.tool_calls.len(), 1);
        assert_eq!(completion.message.tool_calls[0].name, "read_file");
        assert_eq!(
            completion.message.tool_calls[0].arguments,
            r#"{"path":"README.md"}"#
        );
        let usage = completion.usage.unwrap();
        assert_eq!(usage.prompt_tokens, 25);
        assert_eq!(usage.completion_tokens, 50);
        assert_eq!(usage.total_tokens, 75);
    }

    #[test]
    fn anthropic_tool_choice_auto_serializes_correctly() {
        let provider =
            AnthropicProvider::new(AnthropicConfig::new("sk-ant-test", "claude-test")).unwrap();
        let request = ModelRequest {
            messages: vec![Message {
                role: MessageRole::User,
                content: Some("hello".to_owned()),
                reasoning_content: None,
                attachments: Vec::new(),
                tool_calls: Vec::new(),
                engine_call_id: None,
            }],
            tools: vec![EngineActionDefinition {
                name: "read_file".to_owned(),
                description: "Read".to_owned(),
                input_schema: json!({"type": "object"}),
                permission_level: PermissionLevel::Read,
                output_schema: serde_json::json!({"type": "object"}),
                visibility: opend_protocol::EngineActionVisibility::User,
                side_effects: Vec::new(),
                capability_tags: Vec::new(),
                engine_id: None,
            }],
            temperature: None,
            max_tokens: None,
            tool_choice: ToolChoice::Auto,
        };

        let body = provider.build_request_body(&request, false);
        assert_eq!(body["tool_choice"]["type"], "auto");
    }

    #[test]
    fn anthropic_non_stream_body_omits_stream_flag_false() {
        let provider =
            AnthropicProvider::new(AnthropicConfig::new("sk-ant-test", "claude-test")).unwrap();
        let request = ModelRequest::new(vec![Message {
            role: MessageRole::User,
            content: Some("ping".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }]);

        let body = provider.build_request_body(&request, false);
        assert_eq!(body["stream"], false);
    }
}
