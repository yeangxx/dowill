//! Runtime boundary traits and the first Rust agent loop.

use async_trait::async_trait;
use chrono::Utc;
use futures_util::StreamExt;
use opend_model::{ModelCompletion, ModelError, ModelEvent, ModelProvider, ModelRequest};
use opend_protocol::{
    Action, AssistantMessageCompletedPayload, CancelledPayload, CreateSession, DonePayload,
    ErrorPayload, EventPayload, InterruptedPayload, Message, MessageRole, PermissionContext,
    PermissionDecision, PermissionLevel, PermissionMode, PermissionRequest,
    PermissionResolvedPayload, PermissionRisk, RemoteEndpoint, RemoteEventTransportKind, RequestId,
    RunId, RunStartedPayload, RuntimeEvent, Session, SessionId, SessionMessage, SessionQuery,
    SessionSummary, TextDeltaPayload, ToolCall, ToolCallStartPayload, ToolContext, ToolDefinition,
    ToolProviderKind, ToolResult, ToolResultPayload, UsageUpdatedPayload,
};
use serde_json::{json, Value};
use std::sync::Arc;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

pub type CoreResult<T> = Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("session not found: {0}")]
    SessionNotFound(String),
    #[error("tool not found: {0}")]
    ToolNotFound(String),
    #[error("permission denied for tool call: {0}")]
    PermissionDenied(String),
    #[error("agent exceeded max iterations: {0}")]
    MaxIterationsExceeded(usize),
    #[error("model error: {0}")]
    Model(String),
    #[error("runtime error: {0}")]
    Runtime(String),
}

#[async_trait]
pub trait SessionStore: Send + Sync {
    async fn create_session(&self, input: CreateSession) -> CoreResult<Session>;
    async fn load_session(&self, id: SessionId) -> CoreResult<Session>;
    async fn append_message(&self, id: SessionId, message: SessionMessage) -> CoreResult<()>;
    async fn add_usage(&self, id: SessionId, usage: opend_protocol::TokenUsage) -> CoreResult<()>;
    async fn append_event(&self, event: RuntimeEvent) -> CoreResult<()>;
    async fn list_sessions(&self, query: SessionQuery) -> CoreResult<Vec<SessionSummary>>;
}

#[async_trait]
pub trait ToolRegistry: Send + Sync {
    fn list_tools(&self) -> Vec<ToolDefinition>;
    async fn execute(&self, ctx: ToolContext, call: ToolCall) -> ToolResult;
}

#[async_trait]
pub trait ToolProvider: Send + Sync {
    fn provider_id(&self) -> &str;
    fn provider_kind(&self) -> ToolProviderKind;
    fn list_tools(&self) -> Vec<ToolDefinition>;
    async fn execute(&self, ctx: ToolContext, call: ToolCall) -> ToolResult;
}

#[async_trait]
pub trait PermissionEngine: Send + Sync {
    async fn check(&self, request: PermissionRequest) -> PermissionDecision;

    async fn check_action(
        &self,
        request: PermissionRequest,
        _action: Action,
    ) -> PermissionDecision {
        self.check(request).await
    }

    async fn check_with_context(
        &self,
        request: PermissionRequest,
        _context: PermissionContext,
    ) -> PermissionDecision {
        self.check(request).await
    }
}

#[async_trait]
pub trait EventTransport: Send + Sync {
    async fn publish(&self, event: RuntimeEvent) -> CoreResult<()>;
}

#[async_trait]
pub trait RemoteSessionStore: SessionStore {
    fn endpoint(&self) -> &RemoteEndpoint;
    async fn sync_session(&self, id: SessionId) -> CoreResult<Session>;
}

#[async_trait]
pub trait RemoteEventTransport: EventTransport {
    fn endpoint(&self) -> &RemoteEndpoint;
    fn transport_kind(&self) -> RemoteEventTransportKind;

    async fn flush(&self) -> CoreResult<()> {
        Ok(())
    }
}

pub mod mcp {
    use super::*;
    use opend_protocol::McpServerConfig;

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct McpToolProviderAdapter {
        config: McpServerConfig,
    }

    impl McpToolProviderAdapter {
        pub fn new(config: McpServerConfig) -> Self {
            Self { config }
        }

        pub fn config(&self) -> &McpServerConfig {
            &self.config
        }
    }

    #[async_trait]
    impl ToolProvider for McpToolProviderAdapter {
        fn provider_id(&self) -> &str {
            &self.config.name
        }

        fn provider_kind(&self) -> ToolProviderKind {
            ToolProviderKind::Mcp
        }

        fn list_tools(&self) -> Vec<ToolDefinition> {
            Vec::new()
        }

        async fn execute(&self, _ctx: ToolContext, call: ToolCall) -> ToolResult {
            ToolResult::fail(format!(
                "MCP adapter is reserved for M10 follow-up: {}",
                call.name
            ))
        }
    }
}

#[derive(Debug, Default)]
pub struct InProcessEventBus {
    events: std::sync::Mutex<Vec<RuntimeEvent>>,
}

impl InProcessEventBus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn events(&self) -> Vec<RuntimeEvent> {
        self.events.lock().unwrap().clone()
    }
}

#[async_trait]
impl EventTransport for InProcessEventBus {
    async fn publish(&self, event: RuntimeEvent) -> CoreResult<()> {
        self.events.lock().unwrap().push(event);
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct RuntimeConfig {
    pub permission_mode: PermissionMode,
    pub max_iterations: usize,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            permission_mode: PermissionMode::Ask,
            max_iterations: 8,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunAgentRequest {
    pub session_id: SessionId,
    pub project_root: String,
    pub input: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunOutcome {
    pub run_id: RunId,
    pub session_id: SessionId,
    pub message: Option<Message>,
    pub finish_reason: Option<String>,
    pub cancelled: bool,
    pub interrupted: bool,
}

pub struct AgentRuntime {
    model: Arc<dyn ModelProvider>,
    sessions: Arc<dyn SessionStore>,
    tools: Arc<dyn ToolRegistry>,
    permissions: Arc<dyn PermissionEngine>,
    events: Arc<dyn EventTransport>,
    config: RuntimeConfig,
}

impl AgentRuntime {
    pub fn new(
        model: Arc<dyn ModelProvider>,
        sessions: Arc<dyn SessionStore>,
        tools: Arc<dyn ToolRegistry>,
        permissions: Arc<dyn PermissionEngine>,
        events: Arc<dyn EventTransport>,
        config: RuntimeConfig,
    ) -> Self {
        Self {
            model,
            sessions,
            tools,
            permissions,
            events,
            config,
        }
    }

    pub async fn run_agent(
        &self,
        request: RunAgentRequest,
        cancellation: CancellationToken,
    ) -> CoreResult<RunOutcome> {
        let run_id = RunId::new();
        let mut sequence = 1u64;
        let session = self
            .sessions
            .load_session(request.session_id.clone())
            .await?;
        let mut messages = session
            .messages
            .iter()
            .map(|entry| entry.message.clone())
            .collect::<Vec<_>>();
        let user_message = Message {
            role: MessageRole::User,
            content: Some(request.input.clone()),
            tool_calls: Vec::new(),
            tool_call_id: None,
        };
        messages.push(user_message.clone());
        self.sessions
            .append_message(request.session_id.clone(), session_message(user_message))
            .await?;

        self.emit(
            &run_id,
            &request.session_id,
            &mut sequence,
            EventPayload::RunStarted(RunStartedPayload {
                input: Some(request.input.clone()),
            }),
        )
        .await?;

        for _iteration in 0..self.config.max_iterations {
            if cancellation.is_cancelled() {
                self.emit(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    EventPayload::Cancelled(CancelledPayload {
                        message: Some("cancelled before model request".to_owned()),
                    }),
                )
                .await?;
                return Ok(RunOutcome {
                    run_id,
                    session_id: request.session_id,
                    message: None,
                    finish_reason: None,
                    cancelled: true,
                    interrupted: false,
                });
            }

            let model_request = ModelRequest {
                messages: messages.clone(),
                tools: self.tools.list_tools(),
                temperature: None,
                max_tokens: None,
            };
            let mut stream = match self
                .model
                .stream_chat(model_request, cancellation.clone())
                .await
            {
                Ok(stream) => stream,
                Err(ModelError::Cancelled) => {
                    return self
                        .cancelled(&run_id, &request.session_id, &mut sequence)
                        .await;
                }
                Err(error) => {
                    return self
                        .interrupted(&run_id, &request.session_id, &mut sequence, error)
                        .await;
                }
            };

            let mut completion = None;
            let mut round_usage = None;
            while let Some(event) = stream.next().await {
                match event {
                    Ok(ModelEvent::TextDelta(text)) => {
                        self.emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::TextDelta(TextDeltaPayload { text }),
                        )
                        .await?;
                    }
                    Ok(ModelEvent::Usage(usage)) => {
                        round_usage = Some(usage.clone());
                        self.emit(
                            &run_id,
                            &request.session_id,
                            &mut sequence,
                            EventPayload::UsageUpdated(UsageUpdatedPayload { usage }),
                        )
                        .await?;
                    }
                    Ok(ModelEvent::Done(done)) => {
                        completion = Some(done);
                        break;
                    }
                    Ok(ModelEvent::ToolCallDelta(_)) | Ok(ModelEvent::ToolCallCompleted(_)) => {}
                    Err(ModelError::Cancelled) => {
                        return self
                            .cancelled(&run_id, &request.session_id, &mut sequence)
                            .await;
                    }
                    Err(error) => {
                        return self
                            .interrupted(&run_id, &request.session_id, &mut sequence, error)
                            .await;
                    }
                }
            }

            let Some(completion) = completion else {
                return self
                    .interrupted(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        CoreError::Runtime("model stream ended without a completion".to_owned()),
                    )
                    .await;
            };

            messages.push(completion.message.clone());
            let usage = completion.usage.clone().or(round_usage);
            self.sessions
                .append_message(
                    request.session_id.clone(),
                    session_message(completion.message.clone()),
                )
                .await?;
            if let Some(usage) = usage.clone() {
                self.sessions
                    .add_usage(request.session_id.clone(), usage)
                    .await?;
            }
            self.emit_completion(&run_id, &request.session_id, &mut sequence, &completion)
                .await?;

            let tool_calls = completion
                .tool_calls_as_calls()
                .map_err(|error| CoreError::Model(error.to_string()))?;
            if tool_calls.is_empty() {
                self.emit(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    EventPayload::Done(DonePayload {
                        message: Some(completion.message.clone()),
                        usage: completion.usage.clone(),
                        finish_reason: completion.finish_reason.clone(),
                    }),
                )
                .await?;
                return Ok(RunOutcome {
                    run_id,
                    session_id: request.session_id,
                    message: Some(completion.message),
                    finish_reason: completion.finish_reason,
                    cancelled: false,
                    interrupted: false,
                });
            }

            for call in tool_calls {
                self.emit(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    EventPayload::ToolCallStart(ToolCallStartPayload {
                        tool_call: call.clone(),
                    }),
                )
                .await?;

                let permission_request = self.permission_request(&call);
                self.emit(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    EventPayload::PermissionRequest(permission_request.clone()),
                )
                .await?;
                let decision = self
                    .permissions
                    .check_action(
                        permission_request.clone(),
                        permission_request.action.clone(),
                    )
                    .await;
                self.emit(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    EventPayload::PermissionResolved(PermissionResolvedPayload {
                        request_id: permission_request.id,
                        decision,
                    }),
                )
                .await?;

                if decision == PermissionDecision::Deny {
                    self.emit(
                        &run_id,
                        &request.session_id,
                        &mut sequence,
                        EventPayload::Error(ErrorPayload {
                            error: format!("permission denied for tool call {}", call.name),
                        }),
                    )
                    .await?;
                    return Err(CoreError::PermissionDenied(call.name));
                }

                let result = self
                    .tools
                    .execute(
                        ToolContext {
                            session_id: request.session_id.clone(),
                            project_root: request.project_root.clone(),
                        },
                        call.clone(),
                    )
                    .await;
                self.emit(
                    &run_id,
                    &request.session_id,
                    &mut sequence,
                    EventPayload::ToolResult(ToolResultPayload {
                        tool_call_id: call.id.clone(),
                        result: result.clone(),
                    }),
                )
                .await?;

                let tool_message = Message {
                    role: MessageRole::Tool,
                    content: Some(tool_message_content(&result)),
                    tool_calls: Vec::new(),
                    tool_call_id: Some(call.id),
                };
                messages.push(tool_message.clone());
                self.sessions
                    .append_message(request.session_id.clone(), session_message(tool_message))
                    .await?;
            }
        }

        self.emit(
            &run_id,
            &request.session_id,
            &mut sequence,
            EventPayload::Error(ErrorPayload {
                error: format!("max iterations exceeded: {}", self.config.max_iterations),
            }),
        )
        .await?;
        Err(CoreError::MaxIterationsExceeded(self.config.max_iterations))
    }

    fn permission_request(&self, call: &ToolCall) -> PermissionRequest {
        let classification = classify_tool_call(call, &self.tools.list_tools());
        PermissionRequest {
            id: RequestId::new(),
            action: classification.action,
            mode: self.config.permission_mode,
            risk: classification.risk,
            dangerous: classification.risk == PermissionRisk::Dangerous,
            reason: classification.reason,
            context: json!({
                "tool_name": &call.name,
                "summary": classification.summary,
                "permission_key": classification.permission_key,
                "arguments": &call.arguments,
            }),
        }
    }

    async fn emit_completion(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        completion: &ModelCompletion,
    ) -> CoreResult<()> {
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::AssistantMessageCompleted(AssistantMessageCompletedPayload {
                message: completion.message.clone(),
                finish_reason: completion.finish_reason.clone(),
            }),
        )
        .await
    }

    async fn cancelled(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
    ) -> CoreResult<RunOutcome> {
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::Cancelled(CancelledPayload {
                message: Some("model request cancelled".to_owned()),
            }),
        )
        .await?;
        Ok(RunOutcome {
            run_id: run_id.clone(),
            session_id: session_id.clone(),
            message: None,
            finish_reason: None,
            cancelled: true,
            interrupted: false,
        })
    }

    async fn interrupted(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        error: impl std::fmt::Display,
    ) -> CoreResult<RunOutcome> {
        self.emit(
            run_id,
            session_id,
            sequence,
            EventPayload::Interrupted(InterruptedPayload {
                message: Some("model stream interrupted".to_owned()),
                error: Some(error.to_string()),
            }),
        )
        .await?;
        Ok(RunOutcome {
            run_id: run_id.clone(),
            session_id: session_id.clone(),
            message: None,
            finish_reason: None,
            cancelled: false,
            interrupted: true,
        })
    }

    async fn emit(
        &self,
        run_id: &RunId,
        session_id: &SessionId,
        sequence: &mut u64,
        payload: EventPayload,
    ) -> CoreResult<()> {
        let event = RuntimeEvent::new(run_id.clone(), session_id.clone(), *sequence, payload);
        *sequence += 1;
        self.sessions.append_event(event.clone()).await?;
        self.events.publish(event).await
    }
}

fn session_message(message: Message) -> SessionMessage {
    SessionMessage {
        message,
        timestamp: Utc::now(),
        metadata: serde_json::Value::Null,
    }
}

fn tool_message_content(result: &ToolResult) -> String {
    if result.success {
        result.output.clone()
    } else {
        result
            .error
            .clone()
            .unwrap_or_else(|| "tool execution failed".to_owned())
    }
}

struct PermissionClassification {
    action: Action,
    risk: PermissionRisk,
    reason: Option<String>,
    summary: String,
    permission_key: String,
}

fn classify_tool_call(call: &ToolCall, tools: &[ToolDefinition]) -> PermissionClassification {
    let level = tools
        .iter()
        .find(|tool| tool.name == call.name)
        .map(|tool| tool.permission_level.clone())
        .unwrap_or(PermissionLevel::Execute);

    let mut risk = match level {
        PermissionLevel::Read => PermissionRisk::Read,
        PermissionLevel::Write => PermissionRisk::Write,
        PermissionLevel::Execute => PermissionRisk::Execute,
    };
    let mut reason = None;
    let action = match call.name.as_str() {
        "read_file" | "list_directory" | "find_files" | "search_files" | "show_diff" => {
            let target = path_argument(&call.arguments).unwrap_or_else(|| ".".to_owned());
            if is_sensitive_path(&target) {
                risk = PermissionRisk::Dangerous;
                reason = Some(format!("sensitive path access: {target}"));
            } else if escapes_project_root(&target) {
                risk = PermissionRisk::Dangerous;
                reason = Some(format!("path may escape project root: {target}"));
            }
            Action::Read { target }
        }
        "write_file" | "edit_file" => {
            let path = path_argument(&call.arguments).unwrap_or_default();
            if is_sensitive_path(&path) {
                risk = PermissionRisk::Dangerous;
                reason = Some(format!("sensitive file write: {path}"));
            } else if escapes_project_root(&path) {
                risk = PermissionRisk::Dangerous;
                reason = Some(format!("write may escape project root: {path}"));
            }
            Action::Write { path }
        }
        "apply_patch" => {
            let path = path_argument(&call.arguments).unwrap_or_default();
            if is_sensitive_path(&path) {
                risk = PermissionRisk::Dangerous;
                reason = Some(format!("sensitive file patch: {path}"));
            } else if escapes_project_root(&path) {
                risk = PermissionRisk::Dangerous;
                reason = Some(format!("patch may escape project root: {path}"));
            }
            Action::Patch { path }
        }
        "run_command" => {
            let command = command_argument(&call.arguments);
            let shell = call
                .arguments
                .get("shell")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if shell {
                risk = PermissionRisk::Dangerous;
                reason =
                    Some("shell execution can run compound or destructive commands".to_owned());
                Action::Shell { command }
            } else {
                if is_dangerous_command(&command) {
                    risk = PermissionRisk::Dangerous;
                    reason = Some(format!("dangerous command pattern: {command}"));
                }
                Action::Command {
                    command: split_command(&command),
                    shell: false,
                }
            }
        }
        _ if call.name.contains('.') => Action::Plugin {
            name: call.name.clone(),
        },
        _ => Action::ToolCall { call: call.clone() },
    };

    let summary = action_summary(&action);
    let permission_key = permission_key(&action, risk);
    PermissionClassification {
        action,
        risk,
        reason,
        summary,
        permission_key,
    }
}

fn action_summary(action: &Action) -> String {
    match action {
        Action::Read { target } => format!("read {target}"),
        Action::Write { path } => format!("write {path}"),
        Action::Patch { path } => format!("patch {path}"),
        Action::Shell { command } => format!("shell {command}"),
        Action::Plugin { name } => format!("plugin {name}"),
        Action::ToolCall { call } => format!("tool {} {}", call.name, call.arguments),
        Action::FileWrite { path } => format!("write {path}"),
        Action::Command { command, shell } => {
            format!("command shell={shell} {}", command.join(" "))
        }
    }
}

fn permission_key(action: &Action, risk: PermissionRisk) -> String {
    format!("{risk:?}:{}", action_summary(action))
}

fn path_argument(arguments: &Value) -> Option<String> {
    arguments
        .get("path")
        .and_then(Value::as_str)
        .or_else(|| arguments.get("cwd").and_then(Value::as_str))
        .map(ToOwned::to_owned)
}

fn command_argument(arguments: &Value) -> String {
    let Some(command) = arguments.get("command") else {
        return String::new();
    };
    if let Some(text) = command.as_str() {
        return text.to_owned();
    }
    if let Some(items) = command.as_array() {
        return items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ");
    }
    String::new()
}

fn split_command(command: &str) -> Vec<String> {
    command
        .split_whitespace()
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>()
}

fn escapes_project_root(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    normalized == ".." || normalized.starts_with("../") || normalized.contains("/../")
}

fn is_sensitive_path(path: &str) -> bool {
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    let Some(name) = normalized.rsplit('/').next() else {
        return false;
    };
    matches!(
        name,
        ".env"
            | ".env.local"
            | ".env.production"
            | "id_rsa"
            | "id_ed25519"
            | "known_hosts"
            | "credentials"
            | "credentials.json"
    ) || normalized.contains(".ssh/")
        || normalized.contains("/secrets/")
}

fn is_dangerous_command(command: &str) -> bool {
    let lowered = command.to_ascii_lowercase();
    [
        "rm -rf",
        "del /f",
        "rmdir /s",
        "format ",
        "mkfs",
        "dd if=",
        "git reset --hard",
        "git clean -fd",
        "shutdown",
    ]
    .iter()
    .any(|pattern| lowered.contains(pattern))
}

impl From<ModelError> for CoreError {
    fn from(value: ModelError) -> Self {
        match value {
            ModelError::Cancelled => CoreError::Runtime("model request cancelled".to_owned()),
            other => CoreError::Model(other.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;
    use opend_model::{ModelCompletion, ModelEventStream};
    use opend_protocol::{
        RuntimeEventType, TextDeltaPayload, ToolCallId, ToolCallInfo, ToolResult,
    };
    use std::sync::Mutex;

    struct MockModel {
        runs: Mutex<Vec<Vec<ModelEvent>>>,
    }

    #[async_trait]
    impl ModelProvider for MockModel {
        async fn stream_chat(
            &self,
            _request: ModelRequest,
            _cancellation: CancellationToken,
        ) -> opend_model::ModelResult<ModelEventStream> {
            let events = self.runs.lock().unwrap().remove(0);
            Ok(Box::pin(stream::iter(events.into_iter().map(Ok))))
        }
    }

    #[derive(Default)]
    struct MockSessionStore {
        session: Mutex<Option<Session>>,
        events: Mutex<Vec<RuntimeEvent>>,
    }

    #[async_trait]
    impl SessionStore for MockSessionStore {
        async fn create_session(&self, input: CreateSession) -> CoreResult<Session> {
            let session = session("session-1", input.project_path, input.model_name);
            *self.session.lock().unwrap() = Some(session.clone());
            Ok(session)
        }

        async fn load_session(&self, id: SessionId) -> CoreResult<Session> {
            let mut guard = self.session.lock().unwrap();
            if let Some(session) = guard.as_ref() {
                return Ok(session.clone());
            }
            let session = session(id.as_str(), ".", "gpt-test");
            *guard = Some(session.clone());
            Ok(session)
        }

        async fn append_message(&self, id: SessionId, message: SessionMessage) -> CoreResult<()> {
            let mut guard = self.session.lock().unwrap();
            let session = guard.get_or_insert_with(|| session(id.as_str(), ".", "gpt-test"));
            session.messages.push(message);
            session.updated_at = Utc::now();
            Ok(())
        }

        async fn add_usage(
            &self,
            id: SessionId,
            usage: opend_protocol::TokenUsage,
        ) -> CoreResult<()> {
            let mut guard = self.session.lock().unwrap();
            let session = guard.get_or_insert_with(|| session(id.as_str(), ".", "gpt-test"));
            session.usage.add_assign(&usage);
            session.updated_at = Utc::now();
            Ok(())
        }

        async fn append_event(&self, event: RuntimeEvent) -> CoreResult<()> {
            self.events.lock().unwrap().push(event);
            Ok(())
        }

        async fn list_sessions(&self, _query: SessionQuery) -> CoreResult<Vec<SessionSummary>> {
            Ok(Vec::new())
        }
    }

    struct MockTools;

    #[async_trait]
    impl ToolRegistry for MockTools {
        fn list_tools(&self) -> Vec<ToolDefinition> {
            vec![ToolDefinition {
                name: "read_file".to_owned(),
                description: "Read a file".to_owned(),
                parameters_schema: json!({"type": "object"}),
                permission_level: opend_protocol::PermissionLevel::Read,
            }]
        }

        async fn execute(&self, _ctx: ToolContext, call: ToolCall) -> ToolResult {
            assert_eq!(call.name, "read_file");
            ToolResult::ok("file contents")
        }
    }

    struct AllowPermissions;

    #[async_trait]
    impl PermissionEngine for AllowPermissions {
        async fn check(&self, _request: PermissionRequest) -> PermissionDecision {
            PermissionDecision::Allow
        }
    }

    #[derive(Default)]
    struct CapturingTransport {
        events: Mutex<Vec<RuntimeEvent>>,
    }

    #[async_trait]
    impl EventTransport for CapturingTransport {
        async fn publish(&self, event: RuntimeEvent) -> CoreResult<()> {
            self.events.lock().unwrap().push(event);
            Ok(())
        }
    }

    #[tokio::test]
    async fn run_agent_streams_text_and_emits_done() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![
                ModelEvent::TextDelta("hello".to_owned()),
                ModelEvent::Done(completion_with_usage(
                    "hello",
                    "stop",
                    Vec::new(),
                    Some(opend_protocol::TokenUsage {
                        prompt_tokens: 3,
                        completion_tokens: 4,
                        total_tokens: 7,
                    }),
                )),
            ]],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        assert!(!outcome.cancelled);
        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));

        let events = transport.events.lock().unwrap();
        let event_types = events
            .iter()
            .map(|event| event.event_type)
            .collect::<Vec<_>>();
        assert_eq!(
            event_types,
            vec![
                RuntimeEventType::RunStarted,
                RuntimeEventType::TextDelta,
                RuntimeEventType::AssistantMessageCompleted,
                RuntimeEventType::Done,
            ]
        );
        assert!(matches!(
            &events[1].payload,
            EventPayload::TextDelta(TextDeltaPayload { text }) if text == "hello"
        ));
        drop(events);

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(persisted.messages.len(), 2);
        assert_eq!(persisted.messages[0].message.role, MessageRole::User);
        assert_eq!(persisted.messages[1].message.role, MessageRole::Assistant);
        assert_eq!(persisted.usage.total_tokens, 7);
    }

    #[tokio::test]
    async fn run_agent_executes_tool_call_round_then_finishes() {
        let session_store = Arc::new(MockSessionStore::default());
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![
                vec![ModelEvent::Done(completion(
                    "",
                    "tool_calls",
                    vec![ToolCallInfo {
                        id: ToolCallId::from("call-1"),
                        name: "read_file".to_owned(),
                        arguments: r#"{"path":"README.md"}"#.to_owned(),
                    }],
                ))],
                vec![ModelEvent::Done(completion(
                    "read README",
                    "stop",
                    Vec::new(),
                ))],
            ],
            session_store.clone(),
            transport.clone(),
            RuntimeConfig::default(),
        );

        let outcome = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap();

        assert_eq!(outcome.finish_reason.as_deref(), Some("stop"));
        let events = transport.events.lock().unwrap();
        let event_types = events
            .iter()
            .map(|event| event.event_type)
            .collect::<Vec<_>>();
        assert!(event_types.contains(&RuntimeEventType::ToolCallStart));
        assert!(event_types.contains(&RuntimeEventType::PermissionRequest));
        assert!(event_types.contains(&RuntimeEventType::PermissionResolved));
        assert!(event_types.contains(&RuntimeEventType::ToolResult));
        assert_eq!(event_types.last(), Some(&RuntimeEventType::Done));
        drop(events);

        let persisted = session_store
            .load_session(SessionId::from("session-1"))
            .await
            .unwrap();
        assert_eq!(persisted.messages.len(), 4);
        assert_eq!(persisted.messages[0].message.role, MessageRole::User);
        assert_eq!(persisted.messages[1].message.role, MessageRole::Assistant);
        assert_eq!(persisted.messages[1].message.tool_calls.len(), 1);
        assert_eq!(persisted.messages[2].message.role, MessageRole::Tool);
        assert_eq!(
            persisted.messages[2].message.tool_call_id,
            Some(ToolCallId::from("call-1"))
        );
        assert_eq!(persisted.messages[3].message.role, MessageRole::Assistant);
    }

    #[tokio::test]
    async fn run_agent_stops_at_max_iterations() {
        let transport = Arc::new(CapturingTransport::default());
        let runtime = runtime_with_model(
            vec![vec![ModelEvent::Done(completion(
                "",
                "tool_calls",
                vec![ToolCallInfo {
                    id: ToolCallId::from("call-1"),
                    name: "read_file".to_owned(),
                    arguments: r#"{"path":"README.md"}"#.to_owned(),
                }],
            ))]],
            Arc::new(MockSessionStore::default()),
            transport.clone(),
            RuntimeConfig {
                max_iterations: 1,
                ..RuntimeConfig::default()
            },
        );

        let error = runtime
            .run_agent(run_request(), CancellationToken::new())
            .await
            .unwrap_err();

        assert!(matches!(error, CoreError::MaxIterationsExceeded(1)));
        let events = transport.events.lock().unwrap();
        assert_eq!(events.last().unwrap().event_type, RuntimeEventType::Error);
    }

    #[test]
    fn permission_request_classifies_write_and_dangerous_shell() {
        let tools = vec![
            ToolDefinition {
                name: "write_file".to_owned(),
                description: "Write".to_owned(),
                parameters_schema: json!({}),
                permission_level: opend_protocol::PermissionLevel::Write,
            },
            ToolDefinition {
                name: "run_command".to_owned(),
                description: "Run".to_owned(),
                parameters_schema: json!({}),
                permission_level: opend_protocol::PermissionLevel::Execute,
            },
        ];

        let write = classify_tool_call(
            &ToolCall {
                id: ToolCallId::from("call-write"),
                name: "write_file".to_owned(),
                arguments: json!({"path": "src/main.rs", "content": ""}),
            },
            &tools,
        );
        assert!(matches!(write.action, Action::Write { .. }));
        assert_eq!(write.risk, opend_protocol::PermissionRisk::Write);
        assert!(write.reason.is_none());

        let shell = classify_tool_call(
            &ToolCall {
                id: ToolCallId::from("call-shell"),
                name: "run_command".to_owned(),
                arguments: json!({"command": "echo hi && del /f secret", "shell": true}),
            },
            &tools,
        );
        assert!(matches!(shell.action, Action::Shell { .. }));
        assert_eq!(shell.risk, opend_protocol::PermissionRisk::Dangerous);
        assert!(shell.reason.unwrap().contains("shell execution"));
    }

    #[test]
    fn permission_request_marks_sensitive_or_escaping_paths_dangerous() {
        let tools = vec![ToolDefinition {
            name: "write_file".to_owned(),
            description: "Write".to_owned(),
            parameters_schema: json!({}),
            permission_level: opend_protocol::PermissionLevel::Write,
        }];

        let secret = classify_tool_call(
            &ToolCall {
                id: ToolCallId::from("call-secret"),
                name: "write_file".to_owned(),
                arguments: json!({"path": ".env", "content": "secret"}),
            },
            &tools,
        );
        assert_eq!(secret.risk, opend_protocol::PermissionRisk::Dangerous);
        assert!(secret.reason.unwrap().contains("sensitive"));

        let escaping = classify_tool_call(
            &ToolCall {
                id: ToolCallId::from("call-escape"),
                name: "write_file".to_owned(),
                arguments: json!({"path": "../outside.txt", "content": ""}),
            },
            &tools,
        );
        assert_eq!(escaping.risk, opend_protocol::PermissionRisk::Dangerous);
        assert!(escaping.reason.unwrap().contains("escape"));
    }

    #[tokio::test]
    async fn mcp_adapter_reserves_provider_boundary() {
        let adapter = mcp::McpToolProviderAdapter::new(opend_protocol::McpServerConfig {
            name: "filesystem".to_owned(),
            command: "mcp-server-filesystem".to_owned(),
            args: vec![".".to_owned()],
            env: Default::default(),
        });

        assert_eq!(adapter.provider_id(), "filesystem");
        assert_eq!(adapter.provider_kind(), ToolProviderKind::Mcp);
        assert!(adapter.list_tools().is_empty());

        let result = adapter
            .execute(
                ToolContext {
                    session_id: SessionId::from("session-1"),
                    project_root: ".".to_owned(),
                },
                ToolCall {
                    id: ToolCallId::from("call-1"),
                    name: "read_file".to_owned(),
                    arguments: json!({"path": "README.md"}),
                },
            )
            .await;

        assert!(!result.success);
        assert!(result
            .error
            .unwrap()
            .contains("MCP adapter is reserved for M10 follow-up"));
    }

    #[tokio::test]
    async fn remote_traits_can_wrap_core_boundaries() {
        struct MockRemoteStore {
            endpoint: RemoteEndpoint,
        }

        #[async_trait]
        impl SessionStore for MockRemoteStore {
            async fn create_session(&self, input: CreateSession) -> CoreResult<Session> {
                Ok(session(
                    "remote-session",
                    input.project_path,
                    input.model_name,
                ))
            }

            async fn load_session(&self, id: SessionId) -> CoreResult<Session> {
                Ok(session(id.as_str(), ".", "gpt-test"))
            }

            async fn append_message(
                &self,
                _id: SessionId,
                _message: SessionMessage,
            ) -> CoreResult<()> {
                Ok(())
            }

            async fn add_usage(
                &self,
                _id: SessionId,
                _usage: opend_protocol::TokenUsage,
            ) -> CoreResult<()> {
                Ok(())
            }

            async fn append_event(&self, _event: RuntimeEvent) -> CoreResult<()> {
                Ok(())
            }

            async fn list_sessions(&self, _query: SessionQuery) -> CoreResult<Vec<SessionSummary>> {
                Ok(Vec::new())
            }
        }

        #[async_trait]
        impl RemoteSessionStore for MockRemoteStore {
            fn endpoint(&self) -> &RemoteEndpoint {
                &self.endpoint
            }

            async fn sync_session(&self, id: SessionId) -> CoreResult<Session> {
                self.load_session(id).await
            }
        }

        struct MockRemoteEvents {
            endpoint: RemoteEndpoint,
        }

        #[async_trait]
        impl EventTransport for MockRemoteEvents {
            async fn publish(&self, _event: RuntimeEvent) -> CoreResult<()> {
                Ok(())
            }
        }

        #[async_trait]
        impl RemoteEventTransport for MockRemoteEvents {
            fn endpoint(&self) -> &RemoteEndpoint {
                &self.endpoint
            }

            fn transport_kind(&self) -> RemoteEventTransportKind {
                RemoteEventTransportKind::WebSocket
            }
        }

        let endpoint = RemoteEndpoint {
            url: "https://cloud.example.test".to_owned(),
            headers: Default::default(),
            auth: Some(opend_protocol::RemoteAuth::BearerEnv {
                env_var: "OPEND_CLOUD_TOKEN".to_owned(),
            }),
        };
        let store = MockRemoteStore {
            endpoint: endpoint.clone(),
        };
        let events = MockRemoteEvents { endpoint };

        assert_eq!(store.endpoint().url, "https://cloud.example.test");
        assert_eq!(events.transport_kind(), RemoteEventTransportKind::WebSocket);
        assert_eq!(
            store
                .sync_session(SessionId::from("session-1"))
                .await
                .unwrap()
                .id
                .as_str(),
            "session-1"
        );
        events.flush().await.unwrap();
    }

    fn runtime_with_model(
        runs: Vec<Vec<ModelEvent>>,
        session_store: Arc<MockSessionStore>,
        transport: Arc<CapturingTransport>,
        config: RuntimeConfig,
    ) -> AgentRuntime {
        AgentRuntime::new(
            Arc::new(MockModel {
                runs: Mutex::new(runs),
            }),
            session_store,
            Arc::new(MockTools),
            Arc::new(AllowPermissions),
            transport,
            config,
        )
    }

    fn run_request() -> RunAgentRequest {
        RunAgentRequest {
            session_id: SessionId::from("session-1"),
            project_root: ".".to_owned(),
            input: "inspect README".to_owned(),
        }
    }

    fn completion(
        content: &str,
        finish_reason: &str,
        tool_calls: Vec<ToolCallInfo>,
    ) -> ModelCompletion {
        completion_with_usage(content, finish_reason, tool_calls, None)
    }

    fn completion_with_usage(
        content: &str,
        finish_reason: &str,
        tool_calls: Vec<ToolCallInfo>,
        usage: Option<opend_protocol::TokenUsage>,
    ) -> ModelCompletion {
        ModelCompletion {
            message: Message {
                role: MessageRole::Assistant,
                content: if content.is_empty() {
                    None
                } else {
                    Some(content.to_owned())
                },
                tool_calls,
                tool_call_id: None,
            },
            finish_reason: Some(finish_reason.to_owned()),
            usage,
        }
    }

    fn session(
        id: &str,
        project_path: impl Into<String>,
        model_name: impl Into<String>,
    ) -> Session {
        let now = Utc::now();
        Session {
            id: SessionId::from(id),
            created_at: now,
            updated_at: now,
            project_path: project_path.into(),
            messages: Vec::new(),
            usage: Default::default(),
            model_name: model_name.into(),
            cost_usd: 0.0,
        }
    }
}
