use anyhow::Result;
use opend_config::AppConfig;
use opend_protocol::SessionId;
use opend_session::ConfiguredSessionStore;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub(crate) struct SessionBinding {
    pub(crate) project_path: PathBuf,
    pub(crate) config: AppConfig,
    pub(crate) session_store: ConfiguredSessionStore,
}

pub(crate) fn collect_known_project_paths(
    shell_project_path: &Path,
    known_projects: &HashSet<PathBuf>,
    session_bindings: &HashMap<SessionId, SessionBinding>,
) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    let shell = shell_project_path.to_path_buf();
    if seen.insert(shell.clone()) {
        paths.push(shell);
    }
    for path in known_projects {
        if seen.insert(path.clone()) {
            paths.push(path.clone());
        }
    }
    for binding in session_bindings.values() {
        if seen.insert(binding.project_path.clone()) {
            paths.push(binding.project_path.clone());
        }
    }
    paths
}

pub(crate) fn resolve_session_binding_for_query(
    query: &str,
    project_paths: Vec<PathBuf>,
    session_bindings: &mut HashMap<SessionId, SessionBinding>,
    mut load_binding_for_project: impl FnMut(&Path) -> Result<SessionBinding>,
) -> Result<Option<(SessionId, SessionBinding)>> {
    if let Some(binding) = session_bindings.iter().find_map(|(session_id, binding)| {
        if session_id.as_str() == query {
            Some((session_id.clone(), binding.clone()))
        } else {
            None
        }
    }) {
        return Ok(Some(binding));
    }

    for project_path in project_paths {
        let Ok(binding) = load_binding_for_project(&project_path) else {
            continue;
        };
        if let Some(session) = binding.session_store.find_session(query)? {
            let session_id = session.id.clone();
            session_bindings.insert(session_id.clone(), binding.clone());
            return Ok(Some((session_id, binding)));
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::CreateSession;
    use tempfile::tempdir;

    #[tokio::test]
    async fn resolves_explicit_session_to_owning_project_binding() {
        let project_one = tempdir().unwrap();
        let project_two = tempdir().unwrap();
        let sessions_one = tempdir().unwrap();
        let sessions_two = tempdir().unwrap();
        let store_one = ConfiguredSessionStore::json(sessions_one.path()).unwrap();
        let store_two = ConfiguredSessionStore::json(sessions_two.path()).unwrap();
        let session_one = store_one
            .create_session(CreateSession {
                project_path: project_one.path().display().to_string(),
                model_name: "gpt-one".to_owned(),
            })
            .await
            .unwrap();
        let session_two = store_two
            .create_session(CreateSession {
                project_path: project_two.path().display().to_string(),
                model_name: "gpt-two".to_owned(),
            })
            .await
            .unwrap();
        let shell = project_one.path().canonicalize().unwrap();
        let known_projects = HashSet::from([
            project_one.path().canonicalize().unwrap(),
            project_two.path().canonicalize().unwrap(),
        ]);
        let mut session_bindings = HashMap::new();
        let project_paths = collect_known_project_paths(&shell, &known_projects, &session_bindings);

        let resolved = resolve_session_binding_for_query(
            session_two.id.as_str(),
            project_paths,
            &mut session_bindings,
            |project_path| {
                let store = if project_path == project_one.path().canonicalize().unwrap() {
                    store_one.clone()
                } else {
                    store_two.clone()
                };
                Ok(SessionBinding {
                    project_path: project_path.to_path_buf(),
                    config: AppConfig::default(),
                    session_store: store,
                })
            },
        )
        .unwrap()
        .expect("session should resolve");

        assert_eq!(resolved.0, session_two.id);
        assert_eq!(
            resolved.1.project_path,
            project_two.path().canonicalize().unwrap()
        );
        assert!(session_bindings.contains_key(&session_two.id));
        assert!(!session_bindings.contains_key(&session_one.id));
    }

    #[tokio::test]
    async fn resolve_session_binding_skips_unloadable_project_paths() {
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
        let shell = project.path().canonicalize().unwrap();
        let missing = project.path().join("missing");
        let project_paths = vec![missing, shell.clone()];
        let mut session_bindings = HashMap::new();

        let resolved = resolve_session_binding_for_query(
            session.id.as_str(),
            project_paths,
            &mut session_bindings,
            |project_path| {
                if project_path == shell {
                    Ok(SessionBinding {
                        project_path: shell.clone(),
                        config: AppConfig::default(),
                        session_store: store.clone(),
                    })
                } else {
                    anyhow::bail!("missing project")
                }
            },
        )
        .unwrap()
        .expect("session should resolve");

        assert_eq!(resolved.0, session.id);
    }
}
