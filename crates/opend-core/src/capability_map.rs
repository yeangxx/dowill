//! Read-only capability snapshots for task planning.

use crate::{PrimaryGoal, TaskCompilation};
use opend_protocol::{PermissionLevel, ToolDefinition};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CapabilityGroup {
    Answer,
    CodeUnderstand,
    CodeModify,
    CommandExecution,
    WebRead,
    DocumentRead,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCapability {
    pub name: String,
    pub permission_level: PermissionLevel,
    pub groups: Vec<CapabilityGroup>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DynamicToolPolicyInput {
    pub enable_dynamic_tool_creation: bool,
    pub generated_tools_load_mode: String,
    pub allow_temporary_tools: bool,
    pub allow_persistent_tools: bool,
    pub require_validation_before_load: bool,
}

impl Default for DynamicToolPolicyInput {
    fn default() -> Self {
        Self {
            enable_dynamic_tool_creation: false,
            generated_tools_load_mode: "manual".to_owned(),
            allow_temporary_tools: true,
            allow_persistent_tools: false,
            require_validation_before_load: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DynamicToolPolicySnapshot {
    pub registered: bool,
    pub enabled: bool,
    pub eligible_for_current_task: bool,
    pub generated_tools_load_mode: String,
    pub allow_temporary_tools: bool,
    pub allow_persistent_tools: bool,
    pub require_validation_before_load: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectCapabilitySnapshot {
    pub root: Option<PathBuf>,
    pub languages: Vec<String>,
    pub unknowns: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityMap {
    pub groups: Vec<CapabilityGroup>,
    pub tools: Vec<ToolCapability>,
    pub dynamic_tool_policy: DynamicToolPolicySnapshot,
    pub project: ProjectCapabilitySnapshot,
    pub unknowns: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct CapabilityMapInput<'a> {
    pub tools: &'a [ToolDefinition],
    pub dynamic_policy: &'a DynamicToolPolicyInput,
    pub project_root: Option<&'a Path>,
    pub task: &'a TaskCompilation,
}

pub fn build_capability_map(input: CapabilityMapInput<'_>) -> CapabilityMap {
    let mut group_set = BTreeSet::from([CapabilityGroup::Answer]);
    let mut unknowns = Vec::new();
    let mut tools = Vec::with_capacity(input.tools.len());

    if input.tools.is_empty() {
        unknowns.push(
            "No tool definitions were provided; workspace tool capabilities are unknown."
                .to_owned(),
        );
    }

    for definition in input.tools {
        let groups = classify_tool(definition);
        if groups.is_empty() && !is_dynamic_tool_registration(&definition.name) {
            unknowns.push(format!(
                "Tool '{}' did not match a known capability group.",
                definition.name
            ));
        }
        group_set.extend(groups.iter().copied());
        tools.push(ToolCapability {
            name: definition.name.clone(),
            permission_level: definition.permission_level.clone(),
            groups,
        });
    }

    let dynamic_tool_policy =
        dynamic_tool_policy_snapshot(input.tools, input.dynamic_policy, input.task);
    let project = project_capability_snapshot(input.project_root);

    CapabilityMap {
        groups: group_set.into_iter().collect(),
        tools,
        dynamic_tool_policy,
        project,
        unknowns,
    }
}

fn classify_tool(definition: &ToolDefinition) -> Vec<CapabilityGroup> {
    let name = definition.name.to_ascii_lowercase();
    let mut groups = BTreeSet::new();

    if name.starts_with("web_") && definition.permission_level == PermissionLevel::Read {
        groups.insert(CapabilityGroup::WebRead);
    }
    if name == "read_document" && definition.permission_level == PermissionLevel::Read {
        groups.insert(CapabilityGroup::DocumentRead);
    }
    if definition.permission_level == PermissionLevel::Read
        && (matches_any_token(&name, &["read", "list", "search"]) || name == "show_diff")
    {
        groups.insert(CapabilityGroup::CodeUnderstand);
    }
    if definition.permission_level == PermissionLevel::Write
        && matches_any_token(&name, &["write", "edit", "apply", "patch", "mutation"])
    {
        groups.insert(CapabilityGroup::CodeModify);
    }
    if definition.permission_level == PermissionLevel::Execute
        && matches_any_token(&name, &["run", "command"])
    {
        groups.insert(CapabilityGroup::CommandExecution);
    }

    groups.into_iter().collect()
}

fn matches_any_token(name: &str, tokens: &[&str]) -> bool {
    tokens.iter().any(|token| name.contains(token))
}

fn dynamic_tool_policy_snapshot(
    tools: &[ToolDefinition],
    input: &DynamicToolPolicyInput,
    task: &TaskCompilation,
) -> DynamicToolPolicySnapshot {
    let registered = tools
        .iter()
        .any(|tool| is_dynamic_tool_registration(&tool.name));
    let enabled = input.enable_dynamic_tool_creation;
    let eligible_for_current_task = enabled
        && registered
        && task.primary_goal == PrimaryGoal::Extend
        && task.allow_dynamic_tool;

    DynamicToolPolicySnapshot {
        registered,
        enabled,
        eligible_for_current_task,
        generated_tools_load_mode: input.generated_tools_load_mode.clone(),
        allow_temporary_tools: input.allow_temporary_tools,
        allow_persistent_tools: input.allow_persistent_tools,
        require_validation_before_load: input.require_validation_before_load,
    }
}

fn is_dynamic_tool_registration(name: &str) -> bool {
    matches!(
        name,
        "tool_factory_install" | "tool_registry_invoke" | "tool_discovery_analysis"
    )
}

fn project_capability_snapshot(root: Option<&Path>) -> ProjectCapabilitySnapshot {
    let Some(root) = root else {
        return ProjectCapabilitySnapshot {
            root: None,
            languages: Vec::new(),
            unknowns: vec![
                "No project root was provided for top-level marker detection.".to_owned(),
            ],
        };
    };

    let mut languages = Vec::new();
    if root.join("Cargo.toml").is_file() {
        languages.push("Rust".to_owned());
    }
    if root.join("package.json").is_file() {
        languages.push("Node".to_owned());
    }
    if root.join("pom.xml").is_file() {
        languages.push("Java".to_owned());
    }

    let unknowns = if languages.is_empty() {
        vec!["No top-level Cargo.toml, package.json, or pom.xml marker was found.".to_owned()]
    } else {
        Vec::new()
    };

    ProjectCapabilitySnapshot {
        root: Some(root.to_path_buf()),
        languages,
        unknowns,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compile_task, PrimaryGoal, TaskCompilation};
    use opend_protocol::PermissionLevel;
    use serde_json::json;
    use std::fs;
    use tempfile::tempdir;

    fn tool(name: &str, permission_level: PermissionLevel) -> ToolDefinition {
        ToolDefinition {
            name: name.to_owned(),
            description: String::new(),
            parameters_schema: json!({"type": "object"}),
            permission_level,
        }
    }

    fn map_for_tools(tools: &[ToolDefinition]) -> CapabilityMap {
        let task = compile_task("explain the project");
        build_capability_map(CapabilityMapInput {
            tools,
            dynamic_policy: &DynamicToolPolicyInput::default(),
            project_root: None,
            task: &task,
        })
    }

    fn assert_has_group(map: &CapabilityMap, group: CapabilityGroup) {
        assert!(map.groups.contains(&group), "{map:#?}");
    }

    #[test]
    fn capability_map_empty_tools_still_contains_answer_and_unknown() {
        let map = map_for_tools(&[]);

        assert_eq!(map.groups, vec![CapabilityGroup::Answer]);
        assert!(map
            .unknowns
            .iter()
            .any(|unknown| unknown.contains("No tool definitions")));
    }

    #[test]
    fn capability_map_groups_read_and_search_tools_as_code_understand() {
        let tools = vec![
            tool("read_file", PermissionLevel::Read),
            tool("search_code", PermissionLevel::Read),
        ];
        let map = map_for_tools(&tools);

        assert_has_group(&map, CapabilityGroup::CodeUnderstand);
    }

    #[test]
    fn capability_map_groups_write_and_patch_tools_as_code_modify() {
        let tools = vec![
            tool("write_file", PermissionLevel::Write),
            tool("apply_patch", PermissionLevel::Write),
        ];
        let map = map_for_tools(&tools);

        assert_has_group(&map, CapabilityGroup::CodeModify);
    }

    #[test]
    fn capability_map_groups_run_command_as_command_execution() {
        let tools = vec![tool("run_command", PermissionLevel::Execute)];
        let map = map_for_tools(&tools);

        assert_has_group(&map, CapabilityGroup::CommandExecution);
    }

    #[test]
    fn capability_map_groups_web_tools_as_web_read() {
        let tools = vec![tool("web_fetch", PermissionLevel::Read)];
        let map = map_for_tools(&tools);

        assert_has_group(&map, CapabilityGroup::WebRead);
    }

    #[test]
    fn capability_map_groups_read_document_as_document_read() {
        let tools = vec![tool("read_document", PermissionLevel::Read)];
        let map = map_for_tools(&tools);

        assert_has_group(&map, CapabilityGroup::DocumentRead);
    }

    #[test]
    fn capability_map_dynamic_registered_modify_task_is_not_eligible() {
        let task = modify_task();
        let tools = vec![tool("tool_factory_install", PermissionLevel::Execute)];
        let policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };
        let map = build_capability_map(CapabilityMapInput {
            tools: &tools,
            dynamic_policy: &policy,
            project_root: None,
            task: &task,
        });

        assert!(map.dynamic_tool_policy.registered);
        assert!(map.dynamic_tool_policy.enabled);
        assert!(!map.dynamic_tool_policy.eligible_for_current_task);
    }

    #[test]
    fn capability_map_dynamic_disabled_is_not_enabled_or_eligible() {
        let task = extend_task();
        let tools = vec![tool("tool_factory_install", PermissionLevel::Execute)];
        let policy = DynamicToolPolicyInput::default();
        let map = build_capability_map(CapabilityMapInput {
            tools: &tools,
            dynamic_policy: &policy,
            project_root: None,
            task: &task,
        });

        assert!(map.dynamic_tool_policy.registered);
        assert!(!map.dynamic_tool_policy.enabled);
        assert!(!map.dynamic_tool_policy.eligible_for_current_task);
    }

    #[test]
    fn capability_map_dynamic_extend_task_enabled_and_registered_is_eligible() {
        let task = extend_task();
        let tools = vec![tool("tool_registry_invoke", PermissionLevel::Execute)];
        let policy = DynamicToolPolicyInput {
            enable_dynamic_tool_creation: true,
            ..DynamicToolPolicyInput::default()
        };
        let map = build_capability_map(CapabilityMapInput {
            tools: &tools,
            dynamic_policy: &policy,
            project_root: None,
            task: &task,
        });

        assert!(map.dynamic_tool_policy.registered);
        assert!(map.dynamic_tool_policy.enabled);
        assert!(map.dynamic_tool_policy.eligible_for_current_task);
    }

    #[test]
    fn capability_map_project_markers_detect_top_level_languages() {
        let root = tempdir().unwrap();
        fs::write(root.path().join("Cargo.toml"), "").unwrap();
        fs::write(root.path().join("package.json"), "{}").unwrap();
        fs::write(root.path().join("pom.xml"), "").unwrap();
        let task = compile_task("explain the project");
        let policy = DynamicToolPolicyInput::default();

        let map = build_capability_map(CapabilityMapInput {
            tools: &[],
            dynamic_policy: &policy,
            project_root: Some(root.path()),
            task: &task,
        });

        assert_eq!(map.project.languages, vec!["Rust", "Node", "Java"]);
        assert!(map.project.unknowns.is_empty());
    }

    #[test]
    fn capability_map_project_markers_report_unknown_when_absent() {
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("nested")).unwrap();
        fs::write(root.path().join("nested").join("Cargo.toml"), "").unwrap();
        let task = compile_task("explain the project");
        let policy = DynamicToolPolicyInput::default();

        let map = build_capability_map(CapabilityMapInput {
            tools: &[],
            dynamic_policy: &policy,
            project_root: Some(root.path()),
            task: &task,
        });

        assert!(map.project.languages.is_empty());
        assert!(map
            .project
            .unknowns
            .iter()
            .any(|unknown| unknown.contains("No top-level")));
    }

    fn modify_task() -> TaskCompilation {
        let mut task = compile_task("implement a small code change");
        task.primary_goal = PrimaryGoal::Modify;
        task.allow_dynamic_tool = false;
        task
    }

    fn extend_task() -> TaskCompilation {
        let mut task = compile_task("create a tool for a not integrated external api");
        task.primary_goal = PrimaryGoal::Extend;
        task.allow_dynamic_tool = true;
        task
    }
}
