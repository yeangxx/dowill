#[path = "../src/session_binding.rs"]
mod session_binding;

use anyhow::Result;
use chrono::Utc;
use opend_config::AppConfig;
use opend_protocol::{
    AuthorizationLevel, CreateSession, Message, MessageRole, PermissionMode, SessionMessage,
    SessionQuery, SessionSummary,
};
use opend_session::ConfiguredSessionStore;
use serde_json::Value;
use session_binding::{
    collect_known_project_paths, resolve_session_binding_for_query, SessionBinding,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};
use tempfile::tempdir;

#[derive(Clone)]
struct Fixture {
    project_one: PathBuf,
    project_two: PathBuf,
    config_one: AppConfig,
    config_two: AppConfig,
    store_one: ConfiguredSessionStore,
    store_two: ConfiguredSessionStore,
}

impl Fixture {
    fn binding_for_project(&self, project_path: &Path) -> Result<SessionBinding> {
        let (config, store) = if project_path == self.project_one {
            (self.config_one.clone(), self.store_one.clone())
        } else if project_path == self.project_two {
            (self.config_two.clone(), self.store_two.clone())
        } else {
            anyhow::bail!("unexpected project path: {}", project_path.display());
        };
        Ok(SessionBinding {
            project_path: project_path.to_path_buf(),
            config,
            session_store: store,
        })
    }
}

fn config_with_run_controls(
    provider: &str,
    model: &str,
    permission_mode: PermissionMode,
    authorization_level: AuthorizationLevel,
) -> AppConfig {
    let mut config = AppConfig::default();
    config.model.active_provider = Some(provider.to_owned());
    config.model.active_model = Some(model.to_owned());
    config.permissions.mode = permission_mode;
    config.permissions.authorization_level = authorization_level;
    config
}

fn user_message(content: &str) -> SessionMessage {
    SessionMessage {
        message: Message {
            role: MessageRole::User,
            content: Some(content.to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        },
        timestamp: Utc::now(),
        metadata: Value::Null,
    }
}

async fn list_for_project(binding: &SessionBinding) -> Result<Vec<SessionSummary>> {
    Ok(binding
        .session_store
        .list_sessions(SessionQuery {
            project_path: Some(binding.project_path.display().to_string()),
            limit: Some(100),
        })
        .await?)
}

async fn list_known_sessions(
    shell_project_path: &Path,
    known_projects: &HashSet<PathBuf>,
    session_bindings: &HashMap<opend_protocol::SessionId, SessionBinding>,
    fixture: &Fixture,
) -> Result<Vec<SessionSummary>> {
    let mut all = Vec::new();
    let mut seen = HashSet::new();
    for project_path in
        collect_known_project_paths(shell_project_path, known_projects, session_bindings)
    {
        let binding = fixture.binding_for_project(&project_path)?;
        for summary in list_for_project(&binding).await? {
            if seen.insert(summary.id.clone()) {
                all.push(summary);
            }
        }
    }
    Ok(all)
}

#[tokio::test]
async fn resolve_session_binding_routes_to_owning_project() {
    let project_one = tempdir().unwrap();
    let project_two = tempdir().unwrap();
    let sessions_one = tempdir().unwrap();
    let sessions_two = tempdir().unwrap();
    let fixture = Fixture {
        project_one: project_one.path().canonicalize().unwrap(),
        project_two: project_two.path().canonicalize().unwrap(),
        config_one: config_with_run_controls(
            "one",
            "gpt-one",
            PermissionMode::Ask,
            AuthorizationLevel::Auto,
        ),
        config_two: config_with_run_controls(
            "two",
            "gpt-two",
            PermissionMode::Plan,
            AuthorizationLevel::Strict,
        ),
        store_one: ConfiguredSessionStore::json(sessions_one.path()).unwrap(),
        store_two: ConfiguredSessionStore::json(sessions_two.path()).unwrap(),
    };
    let session_one = fixture
        .store_one
        .create_session(CreateSession {
            project_path: fixture.project_one.display().to_string(),
            model_name: "gpt-one".to_owned(),
        })
        .await
        .unwrap();
    let session_two = fixture
        .store_two
        .create_session(CreateSession {
            project_path: fixture.project_two.display().to_string(),
            model_name: "gpt-two".to_owned(),
        })
        .await
        .unwrap();

    let known_projects = HashSet::from([fixture.project_one.clone(), fixture.project_two.clone()]);
    let mut session_bindings = HashMap::new();
    let project_paths =
        collect_known_project_paths(&fixture.project_one, &known_projects, &session_bindings);

    let resolved = resolve_session_binding_for_query(
        session_two.id.as_str(),
        project_paths,
        &mut session_bindings,
        |project_path| fixture.binding_for_project(project_path),
    )
    .unwrap()
    .expect("session should resolve");

    assert_eq!(resolved.0, session_two.id);
    assert_eq!(resolved.1.project_path, fixture.project_two);
    assert_eq!(
        resolved.1.config.model.active_provider.as_deref(),
        Some("two")
    );
    assert_eq!(
        resolved.1.config.model.active_model.as_deref(),
        Some("gpt-two")
    );
    assert_eq!(resolved.1.config.permissions.mode, PermissionMode::Plan);
    assert_eq!(
        resolved.1.config.permissions.authorization_level,
        AuthorizationLevel::Strict
    );
    assert!(session_bindings.contains_key(&session_two.id));
    assert!(!session_bindings.contains_key(&session_one.id));
}

#[tokio::test]
async fn cross_project_list_semantics_keep_sessions_in_project_roots() {
    let project_one = tempdir().unwrap();
    let project_two = tempdir().unwrap();
    let sessions_one = tempdir().unwrap();
    let sessions_two = tempdir().unwrap();
    let fixture = Fixture {
        project_one: project_one.path().canonicalize().unwrap(),
        project_two: project_two.path().canonicalize().unwrap(),
        config_one: config_with_run_controls(
            "one",
            "gpt-one",
            PermissionMode::Ask,
            AuthorizationLevel::Auto,
        ),
        config_two: config_with_run_controls(
            "two",
            "gpt-two",
            PermissionMode::Plan,
            AuthorizationLevel::Strict,
        ),
        store_one: ConfiguredSessionStore::json(sessions_one.path()).unwrap(),
        store_two: ConfiguredSessionStore::json(sessions_two.path()).unwrap(),
    };
    let session_one = fixture
        .store_one
        .create_session(CreateSession {
            project_path: fixture.project_one.display().to_string(),
            model_name: "gpt-one".to_owned(),
        })
        .await
        .unwrap();
    let session_two = fixture
        .store_two
        .create_session(CreateSession {
            project_path: fixture.project_two.display().to_string(),
            model_name: "gpt-two".to_owned(),
        })
        .await
        .unwrap();
    fixture
        .store_one
        .append_session_message(&session_one.id, user_message("project one"))
        .unwrap();
    fixture
        .store_two
        .append_session_message(&session_two.id, user_message("project two"))
        .unwrap();

    let binding_one = fixture.binding_for_project(&fixture.project_one).unwrap();
    let binding_two = fixture.binding_for_project(&fixture.project_two).unwrap();
    let listed_one = list_for_project(&binding_one).await.unwrap();
    let listed_two = list_for_project(&binding_two).await.unwrap();

    assert_eq!(listed_one.len(), 1);
    assert_eq!(listed_one[0].id, session_one.id);
    assert_eq!(
        listed_one[0].project_path,
        fixture.project_one.display().to_string()
    );
    assert_eq!(listed_one[0].first_message.as_deref(), Some("project one"));
    assert_eq!(listed_two.len(), 1);
    assert_eq!(listed_two[0].id, session_two.id);
    assert_eq!(
        listed_two[0].project_path,
        fixture.project_two.display().to_string()
    );
    assert_eq!(listed_two[0].first_message.as_deref(), Some("project two"));

    let known_projects = HashSet::from([fixture.project_one.clone(), fixture.project_two.clone()]);
    let mut session_bindings = HashMap::new();
    session_bindings.insert(session_two.id.clone(), binding_two);
    let listed = list_known_sessions(
        &fixture.project_one,
        &known_projects,
        &session_bindings,
        &fixture,
    )
    .await
    .unwrap();

    let from_one = listed
        .iter()
        .find(|summary| summary.id == session_one.id)
        .expect("project one session should be listed");
    let from_two = listed
        .iter()
        .find(|summary| summary.id == session_two.id)
        .expect("project two session should be listed");
    assert_eq!(listed.len(), 2);
    assert_eq!(
        from_one.project_path,
        fixture.project_one.display().to_string()
    );
    assert_eq!(
        from_two.project_path,
        fixture.project_two.display().to_string()
    );
}
