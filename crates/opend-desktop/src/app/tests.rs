use super::*;
use opend_protocol::{
    Action, ErrorCode, PermissionRuleAction, PermissionRuleEffect, RunStartedPayload,
};
use std::collections::BTreeMap;
use tempfile::tempdir;

fn test_desktop_state(
    project: &Path,
    sessions: &Path,
    runtime: &Path,
    current_session: Option<SessionId>,
    permission_mode: PermissionMode,
) -> DesktopState {
    let mut config = AppConfig::default();
    config.session.save_dir = sessions.display().to_string();
    config.permissions.mode = permission_mode;
    DesktopState {
        inner: Arc::new(DesktopStateInner {
            config: Mutex::new(config),
            project_path: Mutex::new(project.canonicalize().unwrap()),
            session_store: Mutex::new(ConfiguredSessionStore::json(sessions).unwrap()),
            current_session: Mutex::new(current_session),
            current_cancel: Mutex::new(None),
            current_run_id: Mutex::new(None),
            current_control: Mutex::new(None),
            permissions: Arc::new(DesktopPermissionEngine::new(
                permission_mode,
                AuthorizationLevel::Auto,
                Vec::new(),
                Vec::new(),
            )),
            events: Arc::new(DesktopEventTransport::default()),
            runtime_paths: DesktopRuntimePaths::from_base(runtime),
        }),
    }
}

#[test]
fn safe_project_path_blocks_escape() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();

    let blocked = safe_project_path(&root, "../outside.txt");

    assert!(blocked.is_err());
}

#[test]
fn truncate_at_char_boundary_handles_multibyte_text() {
    let text = format!("{}{}", "中".repeat(2_667), "尾");

    let truncated = truncate_at_char_boundary(&text, 8000);

    assert!(truncated.len() <= 8000);
    assert!(text.is_char_boundary(truncated.len()));
}

#[test]
fn desktop_error_envelope_classifies_ipc_errors() {
    let envelope = to_error_envelope("path escapes project root: C:\\outside.txt");
    let timeout = to_error_envelope("agent run timed out after 300 seconds");

    assert_eq!(envelope.code, ErrorCode::InvalidInput);
    assert!(envelope.message.contains("path escapes project root"));
    assert_eq!(timeout.code, ErrorCode::Runtime);
}

#[tokio::test]
async fn save_file_uses_tool_chain_and_emits_file_change() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    let mut config = AppConfig::default();
    config.session.save_dir = sessions.path().display().to_string();
    config.permissions.mode = PermissionMode::Auto;
    let session_store = ConfiguredSessionStore::json(&config.session.save_dir).unwrap();
    let session = session_store
        .create_session(CreateSession {
            project_path: project.path().display().to_string(),
            model_name: "gpt-test".to_owned(),
        })
        .await
        .unwrap();
    let state = DesktopState {
        inner: Arc::new(DesktopStateInner {
            config: Mutex::new(config),
            project_path: Mutex::new(project.path().canonicalize().unwrap()),
            session_store: Mutex::new(session_store),
            current_session: Mutex::new(Some(session.id.clone())),
            current_cancel: Mutex::new(None),
            current_run_id: Mutex::new(None),
            current_control: Mutex::new(None),
            permissions: Arc::new(DesktopPermissionEngine::new(
                PermissionMode::Auto,
                AuthorizationLevel::Auto,
                Vec::new(),
                Vec::new(),
            )),
            events: Arc::new(DesktopEventTransport::default()),
            runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
        }),
    };

    state
        .save_file("nested/a.txt", "hello\n", None)
        .await
        .unwrap();

    assert_eq!(
        std::fs::read_to_string(project.path().join("nested").join("a.txt")).unwrap(),
        "hello\n"
    );
    assert_eq!(
        state
            .inner
            .session_store
            .lock()
            .unwrap()
            .list_checkpoints(&session.id)
            .unwrap()
            .len(),
        2
    );

    let event_log = std::fs::read_to_string(
        PathBuf::from(&state.inner.config.lock().unwrap().session.save_dir)
            .join("events")
            .join(format!("{}.jsonl", session.id.as_str())),
    )
    .unwrap();
    assert!(event_log.contains("\"type\":\"checkpoint_created\""));
    assert!(event_log.contains("\"type\":\"file_change\""));
    assert!(event_log.contains("\"before_hash\""));
    assert!(event_log.contains("\"after_hash\""));
}

#[tokio::test]
async fn save_file_blocks_ignored_paths() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    let mut config = AppConfig::default();
    config.session.save_dir = sessions.path().display().to_string();
    let session_store = ConfiguredSessionStore::json(&config.session.save_dir).unwrap();
    let session = session_store
        .create_session(CreateSession {
            project_path: project.path().display().to_string(),
            model_name: "gpt-test".to_owned(),
        })
        .await
        .unwrap();
    let state = DesktopState {
        inner: Arc::new(DesktopStateInner {
            config: Mutex::new(config),
            project_path: Mutex::new(project.path().canonicalize().unwrap()),
            session_store: Mutex::new(session_store),
            current_session: Mutex::new(Some(session.id)),
            current_cancel: Mutex::new(None),
            current_run_id: Mutex::new(None),
            current_control: Mutex::new(None),
            permissions: Arc::new(DesktopPermissionEngine::new(
                PermissionMode::Auto,
                AuthorizationLevel::Auto,
                Vec::new(),
                Vec::new(),
            )),
            events: Arc::new(DesktopEventTransport::default()),
            runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
        }),
    };

    let result = state.save_file(".env", "secret", None).await;

    assert!(result.is_err());
    assert!(!project.path().join(".env").exists());
}

#[tokio::test]
async fn save_file_rejects_hash_mismatch_before_write() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    fs::write(project.path().join("a.txt"), "current").unwrap();
    let mut config = AppConfig::default();
    config.session.save_dir = sessions.path().display().to_string();
    config.permissions.mode = PermissionMode::Auto;
    let session_store = ConfiguredSessionStore::json(&config.session.save_dir).unwrap();
    let session = session_store
        .create_session(CreateSession {
            project_path: project.path().display().to_string(),
            model_name: "gpt-test".to_owned(),
        })
        .await
        .unwrap();
    let state = DesktopState {
        inner: Arc::new(DesktopStateInner {
            config: Mutex::new(config),
            project_path: Mutex::new(project.path().canonicalize().unwrap()),
            session_store: Mutex::new(session_store),
            current_session: Mutex::new(Some(session.id)),
            current_cancel: Mutex::new(None),
            current_run_id: Mutex::new(None),
            current_control: Mutex::new(None),
            permissions: Arc::new(DesktopPermissionEngine::new(
                PermissionMode::Auto,
                AuthorizationLevel::Auto,
                Vec::new(),
                Vec::new(),
            )),
            events: Arc::new(DesktopEventTransport::default()),
            runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
        }),
    };

    let result = state
        .save_file("a.txt", "updated", Some("definitely-not-the-current-hash"))
        .await;

    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("hash mismatch"));
    assert_eq!(
        std::fs::read_to_string(project.path().join("a.txt")).unwrap(),
        "current"
    );
    assert_eq!(
        to_error_envelope("hash mismatch while saving a.txt").code,
        ErrorCode::InvalidInput
    );
}

#[tokio::test]
async fn direct_save_file_uses_mutation_chain_and_creates_session() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    let state = test_desktop_state(
        project.path(),
        sessions.path(),
        runtime.path(),
        None,
        PermissionMode::Auto,
    );

    let result = state
        .direct_save_file("nested/a.txt", "hello\n", None)
        .await
        .unwrap();

    assert_eq!(result.path, "nested/a.txt");
    assert_eq!(result.content, "hello\n");
    assert_eq!(result.hash, sha256_hex("hello\n".as_bytes()));
    assert_eq!(
        std::fs::read_to_string(project.path().join("nested").join("a.txt")).unwrap(),
        "hello\n"
    );
    let session_id = state.inner.current_session.lock().unwrap().clone().unwrap();
    assert_eq!(
        state
            .inner
            .session_store
            .lock()
            .unwrap()
            .list_checkpoints(&session_id)
            .unwrap()
            .len(),
        2
    );
    let event_log = std::fs::read_to_string(
        PathBuf::from(&state.inner.config.lock().unwrap().session.save_dir)
            .join("events")
            .join(format!("{}.jsonl", session_id.as_str())),
    )
    .unwrap();
    assert!(event_log.contains("\"type\":\"checkpoint_created\""));
    assert!(event_log.contains("\"type\":\"file_change\""));
}

#[tokio::test]
async fn direct_save_file_rejects_hash_mismatch_before_write() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    fs::write(project.path().join("a.txt"), "current").unwrap();
    let session_store = ConfiguredSessionStore::json(sessions.path()).unwrap();
    let session = session_store
        .create_session(CreateSession {
            project_path: project.path().display().to_string(),
            model_name: "gpt-test".to_owned(),
        })
        .await
        .unwrap();
    let state = test_desktop_state(
        project.path(),
        sessions.path(),
        runtime.path(),
        Some(session.id),
        PermissionMode::Auto,
    );

    let result = state
        .direct_save_file("a.txt", "updated", Some("definitely-not-the-current-hash"))
        .await;

    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("hash mismatch"));
    assert_eq!(
        std::fs::read_to_string(project.path().join("a.txt")).unwrap(),
        "current"
    );
}

#[tokio::test]
async fn direct_save_file_blocks_ignored_paths() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    let state = test_desktop_state(
        project.path(),
        sessions.path(),
        runtime.path(),
        None,
        PermissionMode::Auto,
    );

    let result = state.direct_save_file(".env", "secret", None).await;

    assert!(result.is_err());
    assert!(!project.path().join(".env").exists());
}

#[tokio::test]
async fn send_message_rejects_second_active_run() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    let mut config = AppConfig::default();
    config.session.save_dir = sessions.path().display().to_string();
    let session_store = ConfiguredSessionStore::json(&config.session.save_dir).unwrap();
    let session = session_store
        .create_session(CreateSession {
            project_path: project.path().display().to_string(),
            model_name: "gpt-test".to_owned(),
        })
        .await
        .unwrap();
    let state = DesktopState {
        inner: Arc::new(DesktopStateInner {
            config: Mutex::new(config),
            project_path: Mutex::new(project.path().canonicalize().unwrap()),
            session_store: Mutex::new(session_store),
            current_session: Mutex::new(Some(session.id)),
            current_cancel: Mutex::new(Some(CancellationToken::new())),
            current_run_id: Mutex::new(None),
            current_control: Mutex::new(None),
            permissions: Arc::new(DesktopPermissionEngine::new(
                PermissionMode::Auto,
                AuthorizationLevel::Auto,
                Vec::new(),
                Vec::new(),
            )),
            events: Arc::new(DesktopEventTransport::default()),
            runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
        }),
    };

    let result = state
        .send_message(SendMessageInput {
            message: "second run".to_owned(),
            attachments: Vec::new(),
            execution_profile: None,
        })
        .await;

    assert!(result.is_err());
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("session already has an active run"));
}

#[test]
fn completed_old_run_does_not_clear_new_active_cancel() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    let config = AppConfig::default();
    let old_cancel = CancellationToken::new();
    let next_cancel = CancellationToken::new();
    let inner = DesktopStateInner {
        config: Mutex::new(config),
        project_path: Mutex::new(project.path().canonicalize().unwrap()),
        session_store: Mutex::new(ConfiguredSessionStore::json(sessions.path()).unwrap()),
        current_session: Mutex::new(None),
        current_cancel: Mutex::new(Some(next_cancel)),
        current_run_id: Mutex::new(None),
        current_control: Mutex::new(None),
        permissions: Arc::new(DesktopPermissionEngine::new(
            PermissionMode::Auto,
            AuthorizationLevel::Auto,
            Vec::new(),
            Vec::new(),
        )),
        events: Arc::new(DesktopEventTransport::default()),
        runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
    };

    clear_completed_run_cancel(&inner, &old_cancel);

    let current_cancel = inner.current_cancel.lock().unwrap();
    let current_cancel = current_cancel
        .as_ref()
        .expect("new active run cancellation token should remain");
    assert!(!current_cancel.is_cancelled());
}

#[tokio::test]
async fn runtime_error_fallback_persists_terminal_error_event() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let store = ConfiguredSessionStore::json(sessions.path()).unwrap();
    let session = store
        .create_session(CreateSession {
            project_path: project.path().display().to_string(),
            model_name: "gpt-test".to_owned(),
        })
        .await
        .unwrap();
    publish_runtime_error_fallback(
        &store,
        &DesktopEventTransport::default(),
        session.id.clone(),
        CoreError::Model("provider unavailable".to_owned()),
    )
    .await
    .unwrap();

    let events = store
        .session_events(SessionEventQuery {
            session_id: session.id,
            tail: None,
        })
        .unwrap()
        .events;
    let event = events.last().expect("fallback event");
    assert!(matches!(event.payload, EventPayload::Error(_)));
    if let EventPayload::Error(payload) = &event.payload {
        assert_eq!(
            payload.envelope.as_ref().map(|envelope| envelope.code),
            Some(ErrorCode::Model)
        );
        assert!(payload.error.contains("provider unavailable"));
    }
}

#[tokio::test]
async fn runtime_error_fallback_skips_existing_terminal_event() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let store = ConfiguredSessionStore::json(sessions.path()).unwrap();
    let session = store
        .create_session(CreateSession {
            project_path: project.path().display().to_string(),
            model_name: "gpt-test".to_owned(),
        })
        .await
        .unwrap();
    let run_id = RunId::new();
    store
        .append_event(RuntimeEvent::new(
            run_id.clone(),
            session.id.clone(),
            1,
            EventPayload::RunStarted(RunStartedPayload {
                input: None,
                attachments: Vec::new(),
                profile: None,
            }),
        ))
        .await
        .unwrap();
    store
        .append_event(RuntimeEvent::new(
            run_id,
            session.id.clone(),
            2,
            EventPayload::Error(ErrorPayload {
                error: "existing error".to_owned(),
                envelope: Some(ErrorEnvelope::new(
                    ErrorCode::Runtime,
                    "existing error".to_owned(),
                )),
            }),
        ))
        .await
        .unwrap();

    publish_runtime_error_fallback(
        &store,
        &DesktopEventTransport::default(),
        session.id.clone(),
        CoreError::Runtime("duplicate fallback".to_owned()),
    )
    .await
    .unwrap();

    let events = store
        .session_events(SessionEventQuery {
            session_id: session.id,
            tail: None,
        })
        .unwrap()
        .events;
    assert_eq!(events.len(), 2);
    assert!(matches!(
        &events.last().unwrap().payload,
        EventPayload::Error(payload) if payload.error == "existing error"
    ));
}

#[tokio::test]
async fn latest_run_state_detects_terminal_event() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let store = ConfiguredSessionStore::json(sessions.path()).unwrap();
    let session = store
        .create_session(CreateSession {
            project_path: project.path().display().to_string(),
            model_name: "gpt-test".to_owned(),
        })
        .await
        .unwrap();
    let run_id = RunId::new();
    store
        .append_event(RuntimeEvent::new(
            run_id.clone(),
            session.id.clone(),
            1,
            EventPayload::RunStarted(opend_protocol::RunStartedPayload {
                input: None,
                attachments: Vec::new(),
                profile: None,
            }),
        ))
        .await
        .unwrap();
    store
        .append_event(RuntimeEvent::new(
            run_id.clone(),
            session.id.clone(),
            2,
            EventPayload::Done(opend_protocol::DonePayload {
                message: None,
                usage: None,
                finish_reason: Some("stop".to_owned()),
            }),
        ))
        .await
        .unwrap();

    let (state_run_id, terminal_event) = latest_run_state(&store, &session.id).unwrap().unwrap();

    assert_eq!(state_run_id, run_id);
    assert_eq!(terminal_event, Some(RuntimeEventType::Done));
}

#[tokio::test]
async fn open_project_rebuilds_session_store_from_project_config() {
    let project_one = tempdir().unwrap();
    let project_two = tempdir().unwrap();
    let sessions_one = tempdir().unwrap();
    let sessions_two = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    fs::create_dir_all(project_two.path().join(".opend")).unwrap();
    fs::write(
        project_two.path().join(".opend").join("config.yaml"),
        format!(
            "session:\n  save_dir: \"{}\"\n",
            sessions_two
                .path()
                .display()
                .to_string()
                .replace('\\', "\\\\")
        ),
    )
    .unwrap();
    let mut config = AppConfig::default();
    config.session.save_dir = sessions_one.path().display().to_string();
    let state = DesktopState {
        inner: Arc::new(DesktopStateInner {
            config: Mutex::new(config),
            project_path: Mutex::new(project_one.path().canonicalize().unwrap()),
            session_store: Mutex::new(ConfiguredSessionStore::json(sessions_one.path()).unwrap()),
            current_session: Mutex::new(None),
            current_cancel: Mutex::new(None),
            current_run_id: Mutex::new(None),
            current_control: Mutex::new(None),
            permissions: Arc::new(DesktopPermissionEngine::new(
                PermissionMode::Auto,
                AuthorizationLevel::Auto,
                Vec::new(),
                Vec::new(),
            )),
            events: Arc::new(DesktopEventTransport::default()),
            runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
        }),
    };

    state
        .open_project(project_two.path().display().to_string())
        .unwrap();
    state.new_session().await.unwrap();

    assert!(sessions_two.path().join("index.json").exists());
    assert!(!sessions_one.path().join("index.json").exists());
}

#[tokio::test]
async fn update_settings_persists_permission_mode() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    fs::create_dir_all(project.path().join(".opend")).unwrap();
    fs::write(
        project.path().join(".opend").join("config.yaml"),
        r#"
model:
  default: gpt-original
context:
  max_tokens: 1234
permissions:
  mode: ask
"#,
    )
    .unwrap();
    let mut config = AppConfig::default();
    config.model.active_model = Some("gpt-original".to_owned());
    config.session.save_dir = sessions.path().display().to_string();
    let state = DesktopState {
        inner: Arc::new(DesktopStateInner {
            config: Mutex::new(config),
            project_path: Mutex::new(project.path().canonicalize().unwrap()),
            session_store: Mutex::new(ConfiguredSessionStore::json(sessions.path()).unwrap()),
            current_session: Mutex::new(None),
            current_cancel: Mutex::new(None),
            current_run_id: Mutex::new(None),
            current_control: Mutex::new(None),
            permissions: Arc::new(DesktopPermissionEngine::new(
                PermissionMode::Ask,
                AuthorizationLevel::Auto,
                Vec::new(),
                Vec::new(),
            )),
            events: Arc::new(DesktopEventTransport::default()),
            runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
        }),
    };

    let snapshot = state
        .update_settings(SettingsInput {
            permission_mode: Some(PermissionMode::Auto),
            authorization_level: None,
        })
        .unwrap();
    let persisted = serde_yaml::from_str::<serde_json::Value>(
        &fs::read_to_string(project.path().join(".opend").join("config.yaml")).unwrap(),
    )
    .unwrap();

    assert_eq!(snapshot.model, "gpt-original");
    assert_eq!(snapshot.permission_mode, PermissionMode::Auto);
    assert_eq!(persisted["model"]["default"], "gpt-original");
    assert_eq!(persisted["permissions"]["mode"], "auto");
    assert_eq!(persisted["context"]["max_tokens"], 1234);
}

#[tokio::test]
async fn save_provider_settings_persists_project_scope_and_redacts_snapshot_secret() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    fs::create_dir_all(project.path().join(".opend")).unwrap();
    fs::write(
        project.path().join(".opend").join("config.yaml"),
        r#"
model:
  active_provider: default
  active_model: gpt-original
  providers:
    default:
      kind: openai-compatible
      models:
        gpt-original:
          temperature: 0.0
          max_tokens: 4096
context:
  max_tokens: 1234
"#,
    )
    .unwrap();
    let mut config = AppConfig::default();
    config.session.save_dir = sessions.path().display().to_string();
    let state = DesktopState {
        inner: Arc::new(DesktopStateInner {
            config: Mutex::new(config),
            project_path: Mutex::new(project.path().canonicalize().unwrap()),
            session_store: Mutex::new(ConfiguredSessionStore::json(sessions.path()).unwrap()),
            current_session: Mutex::new(None),
            current_cancel: Mutex::new(None),
            current_run_id: Mutex::new(None),
            current_control: Mutex::new(None),
            permissions: Arc::new(DesktopPermissionEngine::new(
                PermissionMode::Ask,
                AuthorizationLevel::Auto,
                Vec::new(),
                Vec::new(),
            )),
            events: Arc::new(DesktopEventTransport::default()),
            runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
        }),
    };

    let snapshot = state
        .save_provider_settings(ProviderSettingsInput {
            scope: ModelSettingsScope::Project,
            active_provider: Some("relay".to_owned()),
            active_model: Some("gpt-profile".to_owned()),
            context: Some(ContextSettingsInput {
                max_file_size: Some(2_000_000),
            }),
            providers: vec![
                ProviderInput {
                    name: "default".to_owned(),
                    kind: ModelProviderKind::CustomHttp,
                    credential_provider: Some("relay".to_owned()),
                    api_base: Some("https://relay.example/v1".to_owned()),
                    api_key: Some(Some("sk-secret123456789".to_owned())),
                    http: Some(HttpModelTemplate {
                        method: "POST".to_owned(),
                        url: "{{api_base}}/generate".to_owned(),
                        headers: BTreeMap::new(),
                        body: json!({"model": "{{model}}", "messages": "{{messages}}"}),
                        response: opend_config::HttpModelResponseMapping {
                            text: Some("choices.0.text".to_owned()),
                            ..Default::default()
                        },
                    }),
                    models: vec![ModelVariantInput {
                        name: "gpt-updated".to_owned(),
                        temperature: Some(0.2),
                        max_tokens: Some(8192),
                    }],
                },
                ProviderInput {
                    name: "relay".to_owned(),
                    kind: ModelProviderKind::CustomHttp,
                    credential_provider: Some("relay-profile".to_owned()),
                    api_base: Some("https://profile.example/v1".to_owned()),
                    api_key: Some(None),
                    http: None,
                    models: vec![ModelVariantInput {
                        name: "gpt-profile".to_owned(),
                        temperature: Some(0.1),
                        max_tokens: Some(4096),
                    }],
                },
            ],
        })
        .await
        .unwrap();
    let persisted = serde_yaml::from_str::<Value>(
        &fs::read_to_string(project.path().join(".opend").join("config.yaml")).unwrap(),
    )
    .unwrap();
    let settings = state
        .provider_settings(ModelSettingsScope::Project)
        .unwrap();

    assert_eq!(snapshot.model, "gpt-profile");
    assert_eq!(
        persisted["model"]["providers"]["default"]["kind"],
        "custom-http"
    );
    assert_eq!(
        persisted["model"]["providers"]["default"]["api_key"],
        "sk-secret123456789"
    );
    assert_eq!(
        persisted["model"]["providers"]["relay"]["models"]["gpt-profile"]["temperature"],
        0.1
    );
    assert!(persisted["context"]["max_tokens"].as_i64().is_some());
    assert_eq!(persisted["context"]["max_file_size"], 2_000_000);
    assert_eq!(settings.context.max_file_size, 2_000_000);
    assert!(settings
        .providers
        .iter()
        .any(|p| p.name == "default" && p.api_key_present));
}

#[tokio::test]
async fn save_provider_settings_drops_missing_active_provider_and_null_fields() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    fs::create_dir_all(project.path().join(".opend")).unwrap();
    fs::write(
        project.path().join(".opend").join("config.yaml"),
        r#"
model:
  active_provider: default
  active_model: gpt-original
  providers:
    default:
      kind: openai-compatible
      models:
        gpt-original:
          temperature: 0.0
          max_tokens: 4096
"#,
    )
    .unwrap();
    let mut config = AppConfig::default();
    config.session.save_dir = sessions.path().display().to_string();
    let state = DesktopState {
        inner: Arc::new(DesktopStateInner {
            config: Mutex::new(config),
            project_path: Mutex::new(project.path().canonicalize().unwrap()),
            session_store: Mutex::new(ConfiguredSessionStore::json(sessions.path()).unwrap()),
            current_session: Mutex::new(None),
            current_cancel: Mutex::new(None),
            current_run_id: Mutex::new(None),
            current_control: Mutex::new(None),
            permissions: Arc::new(DesktopPermissionEngine::new(
                PermissionMode::Ask,
                AuthorizationLevel::Auto,
                Vec::new(),
                Vec::new(),
            )),
            events: Arc::new(DesktopEventTransport::default()),
            runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
        }),
    };

    let snapshot = state
        .save_provider_settings(ProviderSettingsInput {
            scope: ModelSettingsScope::Project,
            active_provider: Some("missing".to_owned()),
            active_model: Some("gpt-updated".to_owned()),
            context: None,
            providers: vec![ProviderInput {
                name: "relay".to_owned(),
                kind: ModelProviderKind::OpenAiCompatible,
                credential_provider: Some(String::new()),
                api_base: Some(String::new()),
                api_key: Some(None),
                http: None,
                models: vec![ModelVariantInput {
                    name: "gpt-relay".to_owned(),
                    temperature: None,
                    max_tokens: None,
                }],
            }],
        })
        .await
        .unwrap();
    let persisted = serde_yaml::from_str::<Value>(
        &fs::read_to_string(project.path().join(".opend").join("config.yaml")).unwrap(),
    )
    .unwrap();

    assert_eq!(snapshot.model, "gpt-updated");
    assert!(persisted["model"].get("active_provider").is_none());
    assert!(persisted["model"]["providers"]["relay"]
        .get("credential_provider")
        .is_none());
    assert!(persisted["model"]["providers"]["relay"]
        .get("api_base")
        .is_none());
    assert!(persisted["model"]["providers"]["relay"]
        .get("api_key")
        .is_none());
}

#[tokio::test]
async fn list_project_sessions_reads_target_without_switching_current_project() {
    let project_one = tempdir().unwrap();
    let project_two = tempdir().unwrap();
    let sessions_one = tempdir().unwrap();
    let sessions_two = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    fs::create_dir_all(project_two.path().join(".opend")).unwrap();
    fs::write(
        project_two.path().join(".opend").join("config.yaml"),
        format!(
            "session:\n  save_dir: \"{}\"\n",
            sessions_two
                .path()
                .display()
                .to_string()
                .replace('\\', "\\\\")
        ),
    )
    .unwrap();
    let mut config = AppConfig::default();
    config.session.save_dir = sessions_one.path().display().to_string();
    let state = DesktopState {
        inner: Arc::new(DesktopStateInner {
            config: Mutex::new(config),
            project_path: Mutex::new(project_one.path().canonicalize().unwrap()),
            session_store: Mutex::new(ConfiguredSessionStore::json(sessions_one.path()).unwrap()),
            current_session: Mutex::new(Some(SessionId::from("current-one"))),
            current_cancel: Mutex::new(None),
            current_run_id: Mutex::new(None),
            current_control: Mutex::new(None),
            permissions: Arc::new(DesktopPermissionEngine::new(
                PermissionMode::Auto,
                AuthorizationLevel::Auto,
                Vec::new(),
                Vec::new(),
            )),
            events: Arc::new(DesktopEventTransport::default()),
            runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
        }),
    };
    let target_store = ConfiguredSessionStore::json(sessions_two.path()).unwrap();
    let target_session = target_store
        .create_session(CreateSession {
            project_path: project_two
                .path()
                .canonicalize()
                .unwrap()
                .display()
                .to_string(),
            model_name: "gpt-test".to_owned(),
        })
        .await
        .unwrap();

    let listed = state
        .list_project_sessions(project_two.path().display().to_string())
        .await
        .unwrap();

    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, target_session.id.as_str());
    assert_eq!(
        state.inner.project_path.lock().unwrap().as_path(),
        project_one.path().canonicalize().unwrap().as_path()
    );
    assert_eq!(
        state
            .inner
            .current_session
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .as_str(),
        "current-one"
    );
}

#[tokio::test]
async fn list_project_sessions_rejects_non_directory_path() {
    let project = tempdir().unwrap();
    let file = project.path().join("README.md");
    fs::write(&file, "test").unwrap();
    let sessions = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    let mut config = AppConfig::default();
    config.session.save_dir = sessions.path().display().to_string();
    let state = DesktopState {
        inner: Arc::new(DesktopStateInner {
            config: Mutex::new(config),
            project_path: Mutex::new(project.path().canonicalize().unwrap()),
            session_store: Mutex::new(ConfiguredSessionStore::json(sessions.path()).unwrap()),
            current_session: Mutex::new(None),
            current_cancel: Mutex::new(None),
            current_run_id: Mutex::new(None),
            current_control: Mutex::new(None),
            permissions: Arc::new(DesktopPermissionEngine::new(
                PermissionMode::Auto,
                AuthorizationLevel::Auto,
                Vec::new(),
                Vec::new(),
            )),
            events: Arc::new(DesktopEventTransport::default()),
            runtime_paths: DesktopRuntimePaths::from_base(runtime.path()),
        }),
    };

    let error = state
        .list_project_sessions(file.display().to_string())
        .await
        .unwrap_err()
        .to_string();

    assert!(error.contains("project path is not a directory"));
}

#[test]
fn permission_response_uses_action_key_for_allow_session() {
    let engine = DesktopPermissionEngine::new(
        PermissionMode::Ask,
        AuthorizationLevel::Auto,
        Vec::new(),
        Vec::new(),
    );
    let request = PermissionRequest {
        id: RequestId::from("request-1"),
        action: Action::Write {
            path: "src/main.rs".to_owned(),
        },
        mode: PermissionMode::Ask,
        risk: PermissionRisk::Write,
        dangerous: false,
        reason: None,
        context: json!({"permission_key": "Write:write src/main.rs"}),
    };
    engine
        .session_allow
        .lock()
        .unwrap()
        .insert(permission_key(&request));

    assert!(engine
        .session_allow
        .lock()
        .unwrap()
        .contains("Write:write src/main.rs"));
    assert!(!engine.session_allow.lock().unwrap().contains("write_file"));
}

#[tokio::test]
async fn session_allow_response_sets_session_scope_for_followup_requests() {
    let engine = Arc::new(DesktopPermissionEngine::new(
        PermissionMode::Ask,
        AuthorizationLevel::Auto,
        Vec::new(),
        Vec::new(),
    ));
    let request = PermissionRequest {
        id: RequestId::from("request-2"),
        action: Action::Write {
            path: "src/main.rs".to_owned(),
        },
        mode: PermissionMode::Ask,
        risk: PermissionRisk::Write,
        dangerous: false,
        reason: None,
        context: json!({"permission_key": "Write:write src/main.rs"}),
    };

    let pending = {
        let engine = engine.clone();
        let request = request.clone();
        tokio::spawn(async move { engine.check(request).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    engine
        .respond(request.id.as_str(), true, true)
        .expect("permission response should succeed");

    let resolution = pending.await.unwrap();
    assert_eq!(resolution.decision, PermissionDecision::Allow);
    assert_eq!(resolution.scope, PermissionRuleScope::Session);
    assert!(engine.pending.lock().unwrap().is_empty());

    let follow_up = engine.check(request).await;
    assert_eq!(follow_up.decision, PermissionDecision::Allow);
    assert_eq!(follow_up.scope, PermissionRuleScope::Session);
}

#[tokio::test]
async fn new_session_clears_session_allow_list() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    let state = test_desktop_state(
        project.path(),
        sessions.path(),
        runtime.path(),
        None,
        PermissionMode::Ask,
    );
    state
        .inner
        .permissions
        .session_allow
        .lock()
        .unwrap()
        .insert("Write:src/lib.rs".to_owned());

    state.new_session().await.unwrap();

    assert!(state
        .inner
        .permissions
        .session_allow
        .lock()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn resume_session_clears_session_allow_list() {
    let project = tempdir().unwrap();
    let sessions = tempdir().unwrap();
    let runtime = tempdir().unwrap();
    let session_store = ConfiguredSessionStore::json(sessions.path()).unwrap();
    let session = session_store
        .create_session(CreateSession {
            project_path: project.path().display().to_string(),
            model_name: "gpt-test".to_owned(),
        })
        .await
        .unwrap();
    let state = test_desktop_state(
        project.path(),
        sessions.path(),
        runtime.path(),
        None,
        PermissionMode::Ask,
    );
    state
        .inner
        .permissions
        .session_allow
        .lock()
        .unwrap()
        .insert("Write:src/lib.rs".to_owned());

    state.resume_session(session.id.as_str()).unwrap();

    assert!(state
        .inner
        .permissions
        .session_allow
        .lock()
        .unwrap()
        .is_empty());
}

#[test]
fn permission_policy_updates_clear_session_allow_list() {
    let engine = DesktopPermissionEngine::new(
        PermissionMode::Ask,
        AuthorizationLevel::Auto,
        Vec::new(),
        Vec::new(),
    );
    engine
        .session_allow
        .lock()
        .unwrap()
        .insert("Write:src/lib.rs".to_owned());

    engine.set_policy(PermissionMode::Auto, Vec::new(), Vec::new());

    assert!(engine.session_allow.lock().unwrap().is_empty());
}

#[tokio::test]
async fn early_permission_allow_response_is_consumed_when_check_starts() {
    let engine = DesktopPermissionEngine::new(
        PermissionMode::Ask,
        AuthorizationLevel::Auto,
        Vec::new(),
        Vec::new(),
    );
    let request = permission_test_request("request-early-allow", "src/lib.rs");

    engine
        .respond(request.id.as_str(), true, false)
        .expect("permission response should be queued");

    let resolution =
        tokio::time::timeout(std::time::Duration::from_millis(100), engine.check(request))
            .await
            .expect("queued response should resolve immediately");

    assert_eq!(resolution.decision, PermissionDecision::Allow);
    assert_eq!(resolution.scope, PermissionRuleScope::Once);
    assert!(engine.pending.lock().unwrap().is_empty());
}

#[tokio::test]
async fn early_permission_session_allow_response_updates_session_allow_list() {
    let engine = DesktopPermissionEngine::new(
        PermissionMode::Ask,
        AuthorizationLevel::Auto,
        Vec::new(),
        Vec::new(),
    );
    let request = permission_test_request("request-early-session", "src/lib.rs");

    engine
        .respond(request.id.as_str(), true, true)
        .expect("permission response should be queued");

    let resolution = engine.check(request.clone()).await;
    assert_eq!(resolution.decision, PermissionDecision::Allow);
    assert_eq!(resolution.scope, PermissionRuleScope::Session);
    assert!(engine.pending.lock().unwrap().is_empty());
    assert!(engine
        .session_allow
        .lock()
        .unwrap()
        .contains("Write:write src/lib.rs"));

    let follow_up = permission_test_request("request-early-session-follow-up", "src/lib.rs");
    let follow_up_resolution = tokio::time::timeout(
        std::time::Duration::from_millis(100),
        engine.check(follow_up),
    )
    .await
    .expect("session allowance should bypass a second prompt");

    assert_eq!(follow_up_resolution.decision, PermissionDecision::Allow);
    assert_eq!(follow_up_resolution.scope, PermissionRuleScope::Session);
    assert!(engine.pending.lock().unwrap().is_empty());
}

#[tokio::test]
async fn early_permission_deny_response_is_consumed_when_check_starts() {
    let engine = DesktopPermissionEngine::new(
        PermissionMode::Ask,
        AuthorizationLevel::Auto,
        Vec::new(),
        Vec::new(),
    );
    let request = permission_test_request("request-early-deny", "src/lib.rs");

    engine
        .respond(request.id.as_str(), false, false)
        .expect("permission response should be queued");

    let resolution = engine.check(request).await;
    assert_eq!(resolution.decision, PermissionDecision::Deny);
    assert_eq!(resolution.scope, PermissionRuleScope::Once);
    assert!(engine.pending.lock().unwrap().is_empty());
}

#[test]
fn deny_all_pending_clears_queued_permission_responses() {
    let engine = DesktopPermissionEngine::new(
        PermissionMode::Ask,
        AuthorizationLevel::Auto,
        Vec::new(),
        Vec::new(),
    );

    engine
        .respond("request-clear", true, true)
        .expect("permission response should be queued");
    assert!(!engine.early_responses.lock().unwrap().is_empty());

    engine.deny_all_pending();

    assert!(engine.early_responses.lock().unwrap().is_empty());
}

/// Mode controls what is auto-approved, never what is auto-denied.
/// Dangerous requests in Auto mode and write requests in Plan mode
/// must block until the user responds — they must not be silently denied.
#[tokio::test]
async fn desktop_permission_modes_respect_risk() {
    // Plan mode: reads are auto-approved without prompting.
    let engine = DesktopPermissionEngine::new(
        PermissionMode::Plan,
        AuthorizationLevel::Auto,
        Vec::new(),
        Vec::new(),
    );
    let read = PermissionRequest {
        id: RequestId::from("request-read"),
        action: Action::Read {
            target: "README.md".to_owned(),
        },
        mode: PermissionMode::Ask,
        risk: PermissionRisk::Read,
        dangerous: false,
        reason: None,
        context: serde_json::Value::Null,
    };
    let mut write = read.clone();
    write.id = RequestId::from("request-write");
    write.action = Action::Write {
        path: "README.md".to_owned(),
    };
    write.risk = PermissionRisk::Write;

    assert_eq!(engine.check(read).await.decision, PermissionDecision::Allow);

    // Plan+write: requires user input; pre-register a deny response so
    // check() resolves via early_response without blocking the test.
    engine
        .respond(write.id.as_str(), false, false)
        .expect("queuing early deny response must succeed");
    let write_resolution =
        tokio::time::timeout(std::time::Duration::from_millis(100), engine.check(write))
            .await
            .expect("early response must resolve plan-mode write immediately");
    assert_eq!(write_resolution.decision, PermissionDecision::Deny);

    // Auto mode: non-dangerous operations are auto-approved.
    engine.set_policy(PermissionMode::Auto, Vec::new(), Vec::new());
    let safe = PermissionRequest {
        id: RequestId::from("request-safe"),
        action: Action::Read {
            target: "README.md".to_owned(),
        },
        mode: PermissionMode::Ask,
        risk: PermissionRisk::Read,
        dangerous: false,
        reason: None,
        context: serde_json::Value::Null,
    };
    let dangerous = PermissionRequest {
        id: RequestId::from("request-danger"),
        action: Action::Shell {
            command: "rm -rf target".to_owned(),
        },
        mode: PermissionMode::Ask,
        risk: PermissionRisk::Dangerous,
        dangerous: true,
        reason: Some("shell execution".to_owned()),
        context: serde_json::Value::Null,
    };

    assert_eq!(engine.check(safe).await.decision, PermissionDecision::Allow);

    // Auto+dangerous: requires user input; pre-register an allow response.
    engine
        .respond(dangerous.id.as_str(), true, false)
        .expect("queuing early allow response must succeed");
    let danger_resolution = tokio::time::timeout(
        std::time::Duration::from_millis(100),
        engine.check(dangerous),
    )
    .await
    .expect("early response must resolve auto-mode dangerous request immediately");
    assert_eq!(danger_resolution.decision, PermissionDecision::Allow);
}

#[tokio::test]
async fn desktop_permission_rule_resolution_records_metadata() {
    let engine = DesktopPermissionEngine::new(
        PermissionMode::Ask,
        AuthorizationLevel::Auto,
        Vec::new(),
        vec![PermissionRule {
            id: "allow-read".to_owned(),
            effect: PermissionRuleEffect::Allow,
            scope: PermissionRuleScope::Global,
            expires_at: None,
            tool: None,
            action: Some(PermissionRuleAction::Read),
            path_pattern: None,
            command_pattern: None,
            risk_max: None,
        }],
    );
    let request = PermissionRequest {
        id: RequestId::from("request-read"),
        action: Action::Read {
            target: "README.md".to_owned(),
        },
        mode: PermissionMode::Ask,
        risk: PermissionRisk::Read,
        dangerous: false,
        reason: None,
        context: serde_json::Value::Null,
    };

    let resolution = engine.check(request).await;

    assert_eq!(resolution.decision, PermissionDecision::Allow);
    assert_eq!(resolution.scope, PermissionRuleScope::Global);
    assert_eq!(resolution.matched_rule.as_deref(), Some("allow-read"));
}

#[tokio::test]
async fn ask_mode_auto_allows_configured_read_tools_without_pending_prompt() {
    let engine = DesktopPermissionEngine::new(
        PermissionMode::Ask,
        AuthorizationLevel::Auto,
        vec!["read_file".to_owned(), "list_directory".to_owned()],
        Vec::new(),
    );
    let request = PermissionRequest {
        id: RequestId::from("request-read"),
        action: Action::Read {
            target: "pom.xml".to_owned(),
        },
        mode: PermissionMode::Ask,
        risk: PermissionRisk::Read,
        dangerous: false,
        reason: None,
        context: json!({
            "tool_name": "read_file",
            "permission_key": "Read:read pom.xml"
        }),
    };

    let resolution =
        tokio::time::timeout(std::time::Duration::from_millis(100), engine.check(request))
            .await
            .expect("configured read tool should not block for UI permission");

    assert_eq!(resolution.decision, PermissionDecision::Allow);
    assert!(engine.pending.lock().unwrap().is_empty());
}

fn permission_test_request(id: &'static str, path: &'static str) -> PermissionRequest {
    PermissionRequest {
        id: RequestId::from(id),
        action: Action::Write {
            path: path.to_owned(),
        },
        mode: PermissionMode::Ask,
        risk: PermissionRisk::Write,
        dangerous: false,
        reason: None,
        context: json!({
            "permission_key": format!("Write:write {path}"),
            "tool_name": "write_file",
        }),
    }
}

#[test]
fn runtime_paths_use_dedicated_log_and_crash_dirs() {
    let dir = tempdir().unwrap();
    let paths = DesktopRuntimePaths::from_base(dir.path());

    assert_eq!(paths.logs_dir, dir.path().join("logs"));
    assert_eq!(paths.crash_dir, dir.path().join("crashes"));
    paths.ensure().unwrap();
    assert!(paths.logs_dir.is_dir());
    assert!(paths.crash_dir.is_dir());
}

#[test]
fn writes_app_and_crash_logs() {
    let dir = tempdir().unwrap();
    let paths = DesktopRuntimePaths::from_base(dir.path());

    append_app_log(&paths, "started").unwrap();
    let crash = write_crash_report_text(&paths, "boom", "test:1:1").unwrap();

    let app_log = std::fs::read_to_string(paths.logs_dir.join("opend-desktop.log")).unwrap();
    let crash_log = std::fs::read_to_string(crash).unwrap();
    assert!(app_log.contains("started"));
    assert!(crash_log.contains("panic=boom"));
    assert!(crash_log.contains("identifier=dev.opend.desktop"));
}

#[test]
fn collect_logs_labels_runtime_log_kinds() {
    let dir = tempdir().unwrap();
    let paths = DesktopRuntimePaths::from_base(dir.path());
    append_app_log(&paths, "started").unwrap();
    let _ = write_crash_report_text(&paths, "boom", "test:1:1").unwrap();

    let mut logs = Vec::new();
    collect_logs(&mut logs, "app", &paths.logs_dir).unwrap();
    collect_logs(&mut logs, "crash", &paths.crash_dir).unwrap();

    assert!(logs
        .iter()
        .any(|entry| entry.kind == "app" && entry.name == "opend-desktop.log"));
    assert!(logs.iter().any(|entry| entry.kind == "crash"));
}
