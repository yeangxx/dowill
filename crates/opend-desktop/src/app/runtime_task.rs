use super::*;

pub(super) fn redacted_event(event: RuntimeEvent) -> RuntimeEvent {
    let Ok(mut value) = serde_json::to_value(&event) else {
        return event;
    };
    redact_json(&mut value);
    serde_json::from_value(value).unwrap_or(event)
}

pub(super) async fn publish_runtime_error_fallback(
    session_store: &ConfiguredSessionStore,
    events: &DesktopEventTransport,
    session_id: SessionId,
    error: CoreError,
) -> CoreResult<()> {
    if matches!(
        error,
        CoreError::PermissionDenied(_)
            | CoreError::MaxIterationsExceeded(_)
            | CoreError::ToolFailure(_)
    ) {
        return Ok(());
    }
    if let Ok(Some((_run_id, Some(_terminal_event)))) = latest_run_state(session_store, &session_id)
    {
        return Ok(());
    }
    let (run_id, sequence) = session_store
        .session_events(SessionEventQuery {
            session_id: session_id.clone(),
            tail: None,
        })
        .map(|page| {
            page.events.last().map_or((RunId::new(), 0), |event| {
                (event.run_id.clone(), event.sequence + 1)
            })
        })
        .unwrap_or_else(|_| (RunId::new(), 0));
    let message = error.to_string();
    let event = redacted_event(RuntimeEvent::new(
        run_id,
        session_id,
        sequence,
        EventPayload::Error(ErrorPayload {
            error: message.clone(),
            envelope: Some(ErrorEnvelope::new(runtime_error_code(&error), message)),
        }),
    ));
    session_store.append_event(event.clone()).await?;
    events.publish(event).await
}

pub(super) fn latest_run_state(
    session_store: &ConfiguredSessionStore,
    session_id: &SessionId,
) -> Result<Option<(RunId, Option<RuntimeEventType>)>> {
    let events = session_store
        .session_events(SessionEventQuery {
            session_id: session_id.clone(),
            tail: None,
        })?
        .events;
    let Some(run_id) = events
        .iter()
        .rev()
        .find(|event| matches!(event.payload, EventPayload::RunStarted(_)))
        .map(|event| event.run_id.clone())
    else {
        return Ok(None);
    };
    let terminal_event = events
        .iter()
        .rev()
        .find(|event| event.run_id == run_id && event.event_type.is_terminal())
        .map(|event| event.event_type);
    Ok(Some((run_id, terminal_event)))
}

pub(super) struct RunAgentTask {
    pub(super) runtime: AgentRuntime,
    pub(super) request: RunAgentRequest,
    pub(super) cancel: CancellationToken,
    pub(super) project_path: PathBuf,
    pub(super) config: AppConfig,
    pub(super) session_store: ConfiguredSessionStore,
    pub(super) events: Arc<DesktopEventTransport>,
    pub(super) session_id: SessionId,
    pub(super) inner: Arc<DesktopStateInner>,
}

pub(super) async fn run_agent_task(task: RunAgentTask) {
    let RunAgentTask {
        runtime,
        request,
        cancel,
        project_path,
        config,
        session_store,
        events,
        session_id,
        inner,
    } = task;

    match runtime.run_agent(request, cancel.clone()).await {
        Ok(_) => {}
        Err(error) => {
            let _ = save_last_error_file(&project_path, &config, &error.to_string());
            let _ =
                publish_runtime_error_fallback(&session_store, &events, session_id, error).await;
        }
    }
    clear_completed_run_cancel(&inner, &cancel);
}

pub(super) fn clear_completed_run_cancel(inner: &DesktopStateInner, cancel: &CancellationToken) {
    cancel.cancel();
    let mut current_cancel = inner.current_cancel.lock().unwrap();
    if current_cancel
        .as_ref()
        .is_some_and(|current| current.is_cancelled())
    {
        current_cancel.take();
        inner.current_control.lock().unwrap().take();
        inner.current_run_id.lock().unwrap().take();
    }
}

pub(super) fn runtime_error_code(error: &CoreError) -> ErrorCode {
    match error {
        CoreError::SessionNotFound(_) => ErrorCode::Session,
        CoreError::ToolNotFound(_) => ErrorCode::Tool,
        CoreError::ToolFailure(_) => ErrorCode::Tool,
        CoreError::Model(_) => ErrorCode::Model,
        CoreError::Runtime(_) => ErrorCode::Runtime,
        CoreError::PermissionDenied(_) => ErrorCode::PermissionDenied,
        CoreError::MaxIterationsExceeded(_) => ErrorCode::Runtime,
    }
}

#[derive(Default)]
pub(super) struct DesktopEventTransport {
    app: Mutex<Option<AppHandle>>,
}

impl DesktopEventTransport {
    pub(super) fn set_app_handle(&self, app: AppHandle) {
        *self.app.lock().unwrap() = Some(app);
    }
}

#[async_trait::async_trait]
impl EventTransport for DesktopEventTransport {
    async fn publish(&self, event: RuntimeEvent) -> CoreResult<()> {
        if let Some(app) = self.app.lock().unwrap().as_ref() {
            let _ = app.emit("opend://runtime-event", redacted_event(event));
        }
        Ok(())
    }
}
