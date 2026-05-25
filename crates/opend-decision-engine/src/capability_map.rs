//! Read-only capability snapshots for task planning.

use crate::{PrimaryGoal, TaskCompilation};
use opend_engine::{EngineDescriptor, EngineKind, RegisteredTool};
use opend_protocol::{capability_tag, EngineActionDefinition, PermissionLevel};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CapabilityGroup {
    Answer,
    CodeUnderstand,
    CodeModify,
    CommandExecution,
    WebRead,
    DataRefine,
    DocumentRead,
    DocumentGenerate,
    ImageGenerate,
    PluginCall,
    SessionMemory,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCapability {
    pub name: String,
    pub permission_level: PermissionLevel,
    pub groups: Vec<CapabilityGroup>,
    pub capability_tags: Vec<String>,
    pub engine_id: Option<String>,
    pub engine_kind: Option<String>,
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
    pub tools: &'a [EngineActionDefinition],
    pub dynamic_policy: &'a DynamicToolPolicyInput,
    pub project_root: Option<&'a Path>,
    pub task: &'a TaskCompilation,
}

pub fn build_capability_map(input: CapabilityMapInput<'_>) -> CapabilityMap {
    build_capability_map_internal(input, None)
}

#[derive(Clone, Copy, Debug)]
pub struct CapabilityMapEngineMetadata<'a> {
    pub descriptors: &'a [EngineDescriptor],
    pub registered_tools: &'a [RegisteredTool],
}

pub fn build_capability_map_with_engine_metadata(
    input: CapabilityMapInput<'_>,
    metadata: CapabilityMapEngineMetadata<'_>,
) -> CapabilityMap {
    build_capability_map_internal(input, Some(metadata))
}

fn build_capability_map_internal(
    input: CapabilityMapInput<'_>,
    metadata: Option<CapabilityMapEngineMetadata<'_>>,
) -> CapabilityMap {
    let mut group_set = BTreeSet::from([CapabilityGroup::Answer]);
    let mut unknowns = Vec::new();
    let mut tools = Vec::with_capacity(input.tools.len());
    let engine_metadata = metadata.map(EngineMetadataLookup::new);

    if input.tools.is_empty() {
        unknowns.push(
            "No tool definitions were provided; workspace tool capabilities are unknown."
                .to_owned(),
        );
    }

    for definition in input.tools {
        let engine = engine_metadata
            .as_ref()
            .and_then(|metadata| metadata.for_tool(&definition.name));
        let groups =
            classify_tool_with_engine(definition, engine.as_ref().map(|engine| engine.kind));
        if groups.is_empty() && !is_dynamic_tool_management_tool(definition) {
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
            capability_tags: definition.capability_tags.clone(),
            engine_id: definition
                .engine_id
                .clone()
                .or_else(|| engine.as_ref().map(|engine| engine.id.clone())),
            engine_kind: engine
                .as_ref()
                .map(|engine| engine_kind_name(engine.kind).to_owned()),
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

#[derive(Clone, Debug)]
struct EngineMetadataLookup {
    descriptors: BTreeMap<String, EngineDescriptor>,
    tool_owners: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct ToolEngineMetadata {
    id: String,
    kind: EngineKind,
}

impl EngineMetadataLookup {
    fn new(metadata: CapabilityMapEngineMetadata<'_>) -> Self {
        let descriptors = metadata
            .descriptors
            .iter()
            .map(|descriptor| (descriptor.id.as_str().to_owned(), descriptor.clone()))
            .collect();
        let tool_owners = metadata
            .registered_tools
            .iter()
            .map(|tool| (tool.definition.name.clone(), tool.owner.as_str().to_owned()))
            .collect();
        Self {
            descriptors,
            tool_owners,
        }
    }

    fn for_tool(&self, tool_name: &str) -> Option<ToolEngineMetadata> {
        let owner = self.tool_owners.get(tool_name)?;
        let descriptor = self.descriptors.get(owner)?;
        Some(ToolEngineMetadata {
            id: owner.clone(),
            kind: descriptor.kind,
        })
    }
}

fn classify_tool_with_engine(
    definition: &EngineActionDefinition,
    engine_kind: Option<EngineKind>,
) -> Vec<CapabilityGroup> {
    let tag_groups = classify_capability_tags(&definition.capability_tags);
    if !tag_groups.is_empty() {
        return tag_groups;
    }

    if let Some(engine_kind) = engine_kind {
        let mut groups = BTreeSet::new();
        match engine_kind {
            EngineKind::File => match &definition.permission_level {
                PermissionLevel::Read => {
                    groups.insert(CapabilityGroup::CodeUnderstand);
                }
                PermissionLevel::Write => {
                    groups.insert(CapabilityGroup::CodeModify);
                }
                PermissionLevel::Execute => {}
            },
            EngineKind::Search => {
                if definition.permission_level == PermissionLevel::Read {
                    groups.insert(CapabilityGroup::WebRead);
                }
            }
            EngineKind::Command => {
                if definition.permission_level == PermissionLevel::Execute {
                    groups.insert(CapabilityGroup::CommandExecution);
                }
            }
            EngineKind::Document => {
                if definition.permission_level == PermissionLevel::Read {
                    groups.insert(CapabilityGroup::DocumentRead);
                }
            }
            EngineKind::Code | EngineKind::Data | EngineKind::Tool | EngineKind::PluginMcp => {}
        }

        if !groups.is_empty() {
            return groups.into_iter().collect();
        }
    }

    classify_tool(definition)
}

fn classify_capability_tags(tags: &[String]) -> Vec<CapabilityGroup> {
    let mut groups = BTreeSet::new();
    for tag in tags {
        match tag.as_str() {
            "project.read" | "project.write.preview" | "code.search" | "code.symbols" => {
                groups.insert(CapabilityGroup::CodeUnderstand);
            }
            "project.write" => {
                groups.insert(CapabilityGroup::CodeModify);
            }
            "command.execute" => {
                groups.insert(CapabilityGroup::CommandExecution);
            }
            "web.search" | "web.fetch" | "web.fetch.browser" => {
                groups.insert(CapabilityGroup::WebRead);
            }
            "data.refine" => {
                groups.insert(CapabilityGroup::DataRefine);
            }
            "document.read" => {
                groups.insert(CapabilityGroup::DocumentRead);
            }
            "document.generate" => {
                groups.insert(CapabilityGroup::DocumentGenerate);
            }
            "image.generate" => {
                groups.insert(CapabilityGroup::ImageGenerate);
            }
            capability_tag::PLUGIN_CALL => {
                groups.insert(CapabilityGroup::PluginCall);
            }
            capability_tag::TOOL_DYNAMIC_MANAGE => {
                groups.insert(CapabilityGroup::PluginCall);
            }
            capability_tag::SESSION_MEMORY => {
                groups.insert(CapabilityGroup::SessionMemory);
            }
            _ => {}
        }
    }
    groups.into_iter().collect()
}

fn engine_kind_name(kind: EngineKind) -> &'static str {
    match kind {
        EngineKind::File => "file",
        EngineKind::Code => "code",
        EngineKind::Data => "data",
        EngineKind::Search => "search",
        EngineKind::Tool => "tool",
        EngineKind::Command => "command",
        EngineKind::Document => "document",
        EngineKind::PluginMcp => "plugin_mcp",
    }
}

fn classify_tool(definition: &EngineActionDefinition) -> Vec<CapabilityGroup> {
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
    tools: &[EngineActionDefinition],
    input: &DynamicToolPolicyInput,
    task: &TaskCompilation,
) -> DynamicToolPolicySnapshot {
    let registered = tools.iter().any(is_dynamic_tool_management_tool);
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

fn is_dynamic_tool_management_tool(tool: &EngineActionDefinition) -> bool {
    tool.capability_tags
        .iter()
        .any(|tag| tag == capability_tag::TOOL_DYNAMIC_MANAGE)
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
    if project_contains_marker(root, &["Cargo.toml"], 4) {
        languages.push("Rust".to_owned());
    }
    if project_contains_marker(root, &["package.json"], 4) {
        languages.push("Node".to_owned());
    }
    if project_contains_marker(
        root,
        &[
            "pom.xml",
            "build.gradle",
            "build.gradle.kts",
            "settings.gradle",
            "settings.gradle.kts",
        ],
        4,
    ) {
        languages.push("Java".to_owned());
    }

    let unknowns = if languages.is_empty() {
        vec![
            "No Cargo.toml, package.json, pom.xml, or Gradle marker was found within the project scan depth."
                .to_owned(),
        ]
    } else {
        Vec::new()
    };

    ProjectCapabilitySnapshot {
        root: Some(root.to_path_buf()),
        languages,
        unknowns,
    }
}

fn project_contains_marker(root: &Path, markers: &[&str], max_depth: usize) -> bool {
    project_contains_marker_at_depth(root, root, markers, 0, max_depth)
}

fn project_contains_marker_at_depth(
    root: &Path,
    dir: &Path,
    markers: &[&str],
    depth: usize,
    max_depth: usize,
) -> bool {
    if markers.iter().any(|marker| dir.join(marker).is_file()) {
        return true;
    }
    if depth >= max_depth {
        return false;
    }
    let Ok(items) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut paths = items
        .filter_map(Result::ok)
        .map(|item| item.path())
        .filter(|path| path.is_dir())
        .collect::<Vec<_>>();
    paths.sort();
    for path in paths {
        if should_skip_project_dir(root, &path) {
            continue;
        }
        if project_contains_marker_at_depth(root, &path, markers, depth + 1, max_depth) {
            return true;
        }
    }
    false
}

fn should_skip_project_dir(root: &Path, path: &Path) -> bool {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative.components().any(|component| {
        matches!(
            component.as_os_str().to_string_lossy().as_ref(),
            ".git"
                | "node_modules"
                | "target"
                | ".opend"
                | "build"
                | "dist"
                | "__pycache__"
                | ".venv"
                | "venv"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compile_task, PrimaryGoal, TaskCompilation};
    use opend_engine::{EngineHealth, EngineId, EngineSideEffect};
    use opend_protocol::PermissionLevel;
    use serde_json::json;
    use std::fs;
    use tempfile::tempdir;

    fn tool(name: &str, permission_level: PermissionLevel) -> EngineActionDefinition {
        EngineActionDefinition {
            name: name.to_owned(),
            description: String::new(),
            input_schema: json!({"type": "object"}),
            permission_level,
            output_schema: serde_json::json!({"type": "object"}),
            visibility: opend_protocol::EngineActionVisibility::User,
            side_effects: Vec::new(),
            capability_tags: Vec::new(),
            engine_id: None,
        }
    }

    fn dynamic_tool(name: &str, permission_level: PermissionLevel) -> EngineActionDefinition {
        tool(name, permission_level).with_capability_tags(["tool.dynamic.manage", "plugin.call"])
    }

    fn map_for_tools(tools: &[EngineActionDefinition]) -> CapabilityMap {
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

    fn descriptor(id: &str, kind: EngineKind) -> EngineDescriptor {
        EngineDescriptor {
            id: EngineId::from(id),
            kind,
            display_name: id.to_owned(),
            version: "test".to_owned(),
            capabilities: Vec::new(),
            permission_profile: vec![PermissionLevel::Read],
            side_effects: vec![EngineSideEffect::Read],
            health: EngineHealth::Healthy,
        }
    }

    fn registered_tool(
        name: &str,
        owner: &str,
        permission_level: PermissionLevel,
    ) -> RegisteredTool {
        RegisteredTool {
            definition: tool(name, permission_level),
            owner: EngineId::from(owner),
        }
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
            tool("symbol_search", PermissionLevel::Read).with_capability_tags(["code.symbols"]),
        ];
        let map = map_for_tools(&tools);

        assert_has_group(&map, CapabilityGroup::CodeUnderstand);
        assert!(map.unknowns.is_empty(), "{map:#?}");
    }

    #[test]
    fn capability_map_prefers_engine_metadata_before_name_fallback() {
        let tools = vec![tool("lookup_reference", PermissionLevel::Read)];
        let descriptors = vec![descriptor("search", EngineKind::Search)];
        let registered_tools = vec![registered_tool(
            "lookup_reference",
            "search",
            PermissionLevel::Read,
        )];
        let task = compile_task("research a reference");
        let map = build_capability_map_with_engine_metadata(
            CapabilityMapInput {
                tools: &tools,
                dynamic_policy: &DynamicToolPolicyInput::default(),
                project_root: None,
                task: &task,
            },
            CapabilityMapEngineMetadata {
                descriptors: &descriptors,
                registered_tools: &registered_tools,
            },
        );

        assert_has_group(&map, CapabilityGroup::WebRead);
        assert!(map.unknowns.is_empty(), "{map:#?}");
        assert_eq!(map.tools[0].engine_id.as_deref(), Some("search"));
        assert_eq!(map.tools[0].engine_kind.as_deref(), Some("search"));
    }

    #[test]
    fn capability_map_prefers_action_capability_tags() {
        let tools = vec![tool("custom_lookup", PermissionLevel::Read)
            .with_capability_tags(["web.fetch"])
            .with_engine_id("custom-search")];
        let map = map_for_tools(&tools);

        assert_has_group(&map, CapabilityGroup::WebRead);
        assert!(map.unknowns.is_empty(), "{map:#?}");
        assert_eq!(map.tools[0].engine_id.as_deref(), Some("custom-search"));
        assert_eq!(map.tools[0].capability_tags, vec!["web.fetch".to_owned()]);
    }

    #[test]
    fn capability_map_classifies_phase3_capability_tags() {
        let tools = vec![
            tool("refine_data", PermissionLevel::Read).with_capability_tags(["data.refine"]),
            tool("generate_doc", PermissionLevel::Write)
                .with_capability_tags(["document.generate"]),
            tool("generate_image", PermissionLevel::Write).with_capability_tags(["image.generate"]),
            tool("browser_fetch", PermissionLevel::Read)
                .with_capability_tags(["web.fetch.browser"]),
            tool("plugin_call", PermissionLevel::Execute).with_capability_tags(["plugin.call"]),
            tool("session_summary", PermissionLevel::Read).with_capability_tags(["session.memory"]),
        ];
        let map = map_for_tools(&tools);

        assert_has_group(&map, CapabilityGroup::DataRefine);
        assert_has_group(&map, CapabilityGroup::DocumentGenerate);
        assert_has_group(&map, CapabilityGroup::ImageGenerate);
        assert_has_group(&map, CapabilityGroup::PluginCall);
        assert_has_group(&map, CapabilityGroup::SessionMemory);
        assert!(map.unknowns.is_empty(), "{map:#?}");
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
        let tools = vec![dynamic_tool(
            "tool_factory_install",
            PermissionLevel::Execute,
        )];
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
        let tools = vec![dynamic_tool(
            "tool_factory_install",
            PermissionLevel::Execute,
        )];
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
        let tools = vec![dynamic_tool(
            "tool_registry_invoke",
            PermissionLevel::Execute,
        )];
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
    fn capability_map_project_markers_detect_nested_languages() {
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("nested")).unwrap();
        fs::write(root.path().join("nested").join("Cargo.toml"), "").unwrap();
        fs::create_dir_all(root.path().join("services").join("api")).unwrap();
        fs::write(
            root.path()
                .join("services")
                .join("api")
                .join("build.gradle"),
            "plugins { id 'java' }",
        )
        .unwrap();
        let task = compile_task("explain the project");
        let policy = DynamicToolPolicyInput::default();

        let map = build_capability_map(CapabilityMapInput {
            tools: &[],
            dynamic_policy: &policy,
            project_root: Some(root.path()),
            task: &task,
        });

        assert_eq!(map.project.languages, vec!["Rust", "Java"]);
        assert!(map.project.unknowns.is_empty());
    }

    #[test]
    fn capability_map_project_markers_report_unknown_when_absent() {
        let root = tempdir().unwrap();
        fs::create_dir_all(root.path().join("src")).unwrap();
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
            .any(|unknown| unknown.contains("project scan depth")));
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
