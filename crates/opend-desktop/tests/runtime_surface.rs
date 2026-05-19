use opend_desktop::{CapabilityScopedInput, DesktopState};
use std::{collections::BTreeSet, fs};
use tempfile::tempdir;

#[tokio::test]
async fn runtime_surface_lists_engine_tool_owners_and_capability_summary() {
    let project = tempdir().unwrap();
    fs::write(
        project.path().join("Cargo.toml"),
        "[package]\nname = \"surface\"\n",
    )
    .unwrap();
    let state = DesktopState::new(project.path()).unwrap();

    let surface = state
        .runtime_surface(CapabilityScopedInput { session_id: None })
        .await
        .unwrap();

    let engine_ids = surface
        .engines
        .iter()
        .map(|engine| engine.id.as_str())
        .collect::<BTreeSet<_>>();
    for expected in [
        "file", "code", "data", "search", "command", "document", "tool",
    ] {
        assert!(
            engine_ids.contains(expected),
            "missing runtime engine {expected}"
        );
    }

    let read_file = surface
        .tools
        .iter()
        .find(|tool| tool.name == "read_file")
        .expect("read_file should be registered");
    assert_eq!(read_file.owner, "file");
    assert_eq!(read_file.owner_kind, "file");
    assert_eq!(read_file.permission_level, "read");
    assert_eq!(read_file.visibility, "user");
    assert!(read_file.side_effects.contains(&"read".to_owned()));
    assert!(read_file
        .capability_tags
        .contains(&"project.read".to_owned()));

    let run_command = surface
        .tools
        .iter()
        .find(|tool| tool.name == "run_command")
        .expect("run_command should be registered");
    assert_eq!(run_command.owner, "command");
    assert_eq!(run_command.owner_kind, "command");
    assert_eq!(run_command.permission_level, "execute");
    assert!(run_command
        .capability_tags
        .contains(&"command.execute".to_owned()));

    let data_refine = surface
        .internal_actions
        .iter()
        .find(|action| action.name == "data.refine")
        .expect("data.refine internal action should be registered");
    assert_eq!(data_refine.owner.as_deref(), Some("data"));
    assert_eq!(data_refine.owner_kind.as_deref(), Some("data"));

    assert!(surface.capability_summary.sandboxed);
    assert!(!surface.capability_summary.raw_logs_visible);
}
