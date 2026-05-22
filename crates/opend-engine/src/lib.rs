//! Engine registry and scheduling primitives for OpenD backends.

use async_trait::async_trait;
use opend_protocol::{
    EngineActionDefinition, EngineActionSideEffect, EngineCall, EngineContext, EngineResult,
    PermissionLevel,
};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, fmt, sync::Arc};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EngineId(String);

impl EngineId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for EngineId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for EngineId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl fmt::Display for EngineId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineKind {
    File,
    Code,
    Data,
    Search,
    Tool,
    Command,
    Document,
    PluginMcp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineHealth {
    Healthy,
    Degraded,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineSideEffect {
    Read,
    Write,
    Execute,
    Network,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineDescriptor {
    pub id: EngineId,
    pub kind: EngineKind,
    pub display_name: String,
    pub version: String,
    pub capabilities: Vec<String>,
    pub permission_profile: Vec<PermissionLevel>,
    pub side_effects: Vec<EngineSideEffect>,
    pub health: EngineHealth,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RegisteredTool {
    pub definition: EngineActionDefinition,
    pub owner: EngineId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolConflict {
    pub tool_name: String,
    pub existing_owner: EngineId,
    pub skipped_owner: EngineId,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EngineLoadReport {
    pub registered_engines: usize,
    pub registered_tools: usize,
    pub conflicts: Vec<ToolConflict>,
}

#[derive(Clone, Debug, Default)]
pub struct EngineRegistry {
    engines: BTreeMap<EngineId, EngineDescriptor>,
    tools: BTreeMap<String, RegisteredTool>,
    internal_actions: BTreeMap<String, EngineId>,
    conflicts: Vec<ToolConflict>,
}

impl EngineRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_engine(
        &mut self,
        descriptor: EngineDescriptor,
        tools: Vec<EngineActionDefinition>,
        internal_actions: Vec<String>,
    ) -> Vec<ToolConflict> {
        let owner = descriptor.id.clone();
        self.engines.insert(owner.clone(), descriptor.clone());
        let mut conflicts = Vec::new();
        for mut definition in tools {
            if let Some(existing) = self.tools.get(&definition.name) {
                let conflict = ToolConflict {
                    tool_name: definition.name,
                    existing_owner: existing.owner.clone(),
                    skipped_owner: owner.clone(),
                };
                conflicts.push(conflict.clone());
                self.conflicts.push(conflict);
                continue;
            }
            normalize_object_schema(&mut definition.input_schema);
            normalize_object_schema(&mut definition.output_schema);
            if definition.engine_id.is_none() {
                definition.engine_id = Some(owner.as_str().to_owned());
            }
            if definition.side_effects.is_empty() {
                definition.side_effects = default_side_effects(&definition.permission_level);
            }
            if definition.capability_tags.is_empty() {
                definition.capability_tags =
                    default_capability_tags(&definition.permission_level, descriptor.kind);
            }
            self.tools.insert(
                definition.name.clone(),
                RegisteredTool {
                    definition,
                    owner: owner.clone(),
                },
            );
        }
        for action in internal_actions {
            self.internal_actions
                .entry(action)
                .or_insert_with(|| owner.clone());
        }
        conflicts
    }

    pub fn list_tools(&self) -> Vec<EngineActionDefinition> {
        self.tools
            .values()
            .map(|tool| tool.definition.clone())
            .collect()
    }

    pub fn owner_of(&self, tool_name: &str) -> Option<&EngineId> {
        self.tools.get(tool_name).map(|tool| &tool.owner)
    }

    pub fn owner_of_internal_action(&self, action_name: &str) -> Option<&EngineId> {
        self.internal_actions.get(action_name)
    }

    pub fn internal_actions(&self) -> Vec<String> {
        self.internal_actions.keys().cloned().collect()
    }

    pub fn registered_tool(&self, tool_name: &str) -> Option<&RegisteredTool> {
        self.tools.get(tool_name)
    }

    pub fn registered_tools(&self) -> Vec<RegisteredTool> {
        self.tools.values().cloned().collect()
    }

    pub fn report(&self) -> EngineLoadReport {
        EngineLoadReport {
            registered_engines: self.engines.len(),
            registered_tools: self.tools.len(),
            conflicts: self.conflicts.clone(),
        }
    }

    pub fn descriptors(&self) -> Vec<EngineDescriptor> {
        self.engines.values().cloned().collect()
    }
}

fn normalize_object_schema(schema: &mut Value) {
    let Some(object) = schema.as_object_mut() else {
        return;
    };
    if object.is_empty() {
        object.insert("type".to_owned(), Value::String("object".to_owned()));
        object.insert("properties".to_owned(), Value::Object(Map::new()));
        return;
    }
    if object.get("type").and_then(Value::as_str) == Some("object") {
        object
            .entry("properties".to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
    } else if !object.contains_key("type") && object.contains_key("properties") {
        object.insert("type".to_owned(), Value::String("object".to_owned()));
    }
}

fn default_side_effects(permission_level: &PermissionLevel) -> Vec<EngineActionSideEffect> {
    match permission_level {
        PermissionLevel::Read => vec![EngineActionSideEffect::Read],
        PermissionLevel::Write => vec![EngineActionSideEffect::Write],
        PermissionLevel::Execute => vec![EngineActionSideEffect::Execute],
    }
}

fn default_capability_tags(
    permission_level: &PermissionLevel,
    engine_kind: EngineKind,
) -> Vec<String> {
    let tag = match (engine_kind, permission_level) {
        (EngineKind::File | EngineKind::Code, PermissionLevel::Read) => "project.read",
        (EngineKind::File | EngineKind::Code, PermissionLevel::Write) => "project.write",
        (EngineKind::Command, PermissionLevel::Execute) => "command.execute",
        (EngineKind::Search, PermissionLevel::Read) => "web.search",
        (EngineKind::Data, PermissionLevel::Read) => "data.refine",
        (EngineKind::Document, PermissionLevel::Read) => "document.read",
        (EngineKind::Document, PermissionLevel::Write) => "document.generate",
        (EngineKind::PluginMcp | EngineKind::Tool, _) => "plugin.call",
        (_, PermissionLevel::Read) => "project.read",
        (_, PermissionLevel::Write) => "project.write",
        (_, PermissionLevel::Execute) => "command.execute",
    };
    vec![tag.to_owned()]
}

#[async_trait]
pub trait EngineRuntime: Send + Sync {
    fn list_tools(&self) -> Vec<EngineActionDefinition>;

    fn engine_descriptors(&self) -> Vec<EngineDescriptor> {
        Vec::new()
    }

    fn registered_tools(&self) -> Vec<RegisteredTool> {
        Vec::new()
    }

    fn list_internal_actions(&self) -> Vec<String> {
        Vec::new()
    }

    async fn execute(&self, ctx: EngineContext, call: EngineCall) -> EngineResult;

    async fn execute_internal_action(
        &self,
        _ctx: EngineContext,
        action_name: &str,
        _arguments: Value,
    ) -> EngineResult {
        EngineResult::fail(format!("internal action not found: {action_name}"))
    }

    async fn execute_cancellable(
        &self,
        ctx: EngineContext,
        call: EngineCall,
        cancellation: CancellationToken,
    ) -> EngineResult {
        tokio::select! {
            _ = cancellation.cancelled() => EngineResult::fail("tool execution cancelled"),
            result = self.execute(ctx, call) => result,
        }
    }
}

#[async_trait]
pub trait WorkEngine: Send + Sync {
    fn descriptor(&self) -> EngineDescriptor;

    fn tool_definitions(&self) -> Vec<EngineActionDefinition>;

    fn internal_action_names(&self) -> Vec<String> {
        Vec::new()
    }

    async fn execute(&self, ctx: EngineContext, call: EngineCall) -> EngineResult;

    async fn execute_internal_action(
        &self,
        _ctx: EngineContext,
        action_name: &str,
        _arguments: Value,
    ) -> EngineResult {
        EngineResult::fail(format!("internal action not found: {action_name}"))
    }

    async fn execute_cancellable(
        &self,
        ctx: EngineContext,
        call: EngineCall,
        cancellation: CancellationToken,
    ) -> EngineResult {
        tokio::select! {
            _ = cancellation.cancelled() => EngineResult::fail("tool execution cancelled"),
            result = self.execute(ctx, call) => result,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct EngineScheduler;

impl EngineScheduler {
    pub fn new() -> Self {
        Self
    }

    pub fn owner_for<'a>(
        &self,
        registry: &'a EngineRegistry,
        tool_name: &str,
    ) -> Option<&'a EngineId> {
        registry.owner_of(tool_name)
    }
}

#[derive(Clone)]
pub struct EngineManager {
    registry: EngineRegistry,
    scheduler: EngineScheduler,
    engines: BTreeMap<EngineId, Arc<dyn WorkEngine>>,
}

impl EngineManager {
    pub fn new() -> Self {
        Self {
            registry: EngineRegistry::new(),
            scheduler: EngineScheduler::new(),
            engines: BTreeMap::new(),
        }
    }

    pub fn register_engine<E>(&mut self, engine: E) -> Vec<ToolConflict>
    where
        E: WorkEngine + 'static,
    {
        self.register_engine_arc(Arc::new(engine))
    }

    pub fn register_engine_arc(&mut self, engine: Arc<dyn WorkEngine>) -> Vec<ToolConflict> {
        let descriptor = engine.descriptor();
        let id = descriptor.id.clone();
        let tool_definitions = engine.tool_definitions();
        let internal_actions = engine.internal_action_names();
        let conflicts =
            self.registry
                .register_engine(descriptor, tool_definitions, internal_actions);
        self.engines.insert(id, engine);
        conflicts
    }

    pub fn registry(&self) -> &EngineRegistry {
        &self.registry
    }

    pub fn load_report(&self) -> EngineLoadReport {
        self.registry.report()
    }
}

impl Default for EngineManager {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for EngineManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineManager")
            .field("load_report", &self.load_report())
            .finish()
    }
}

#[async_trait]
impl EngineRuntime for EngineManager {
    fn list_tools(&self) -> Vec<EngineActionDefinition> {
        self.registry.list_tools()
    }

    fn engine_descriptors(&self) -> Vec<EngineDescriptor> {
        self.registry.descriptors()
    }

    fn registered_tools(&self) -> Vec<RegisteredTool> {
        self.registry.registered_tools()
    }

    fn list_internal_actions(&self) -> Vec<String> {
        self.registry.internal_actions()
    }

    async fn execute(&self, ctx: EngineContext, call: EngineCall) -> EngineResult {
        let Some(owner) = self.scheduler.owner_for(&self.registry, &call.name) else {
            return EngineResult::fail(format!("Tool not found: {}", call.name));
        };
        let Some(engine) = self.engines.get(owner) else {
            return EngineResult::fail(format!(
                "engine owner for tool '{}' is not loaded: {}",
                call.name, owner
            ));
        };
        engine.execute(ctx, call).await
    }

    async fn execute_internal_action(
        &self,
        ctx: EngineContext,
        action_name: &str,
        arguments: Value,
    ) -> EngineResult {
        let Some(owner) = self.registry.owner_of_internal_action(action_name) else {
            return EngineResult::fail(format!("internal action not found: {action_name}"));
        };
        let Some(engine) = self.engines.get(owner) else {
            return EngineResult::fail(format!(
                "engine owner for internal action '{}' is not loaded: {}",
                action_name, owner
            ));
        };
        engine
            .execute_internal_action(ctx, action_name, arguments)
            .await
    }

    async fn execute_cancellable(
        &self,
        ctx: EngineContext,
        call: EngineCall,
        cancellation: CancellationToken,
    ) -> EngineResult {
        let Some(owner) = self.scheduler.owner_for(&self.registry, &call.name) else {
            return EngineResult::fail(format!("Tool not found: {}", call.name));
        };
        let Some(engine) = self.engines.get(owner) else {
            return EngineResult::fail(format!(
                "engine owner for tool '{}' is not loaded: {}",
                call.name, owner
            ));
        };
        engine.execute_cancellable(ctx, call, cancellation).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::{SessionId, ToolCallId};
    use serde_json::json;

    #[derive(Clone)]
    struct TestEngine {
        id: EngineId,
        tool_name: String,
        output: &'static str,
    }

    #[async_trait]
    impl WorkEngine for TestEngine {
        fn descriptor(&self) -> EngineDescriptor {
            EngineDescriptor {
                id: self.id.clone(),
                kind: EngineKind::Tool,
                display_name: self.id.to_string(),
                version: "test".to_owned(),
                capabilities: vec![self.tool_name.clone()],
                permission_profile: vec![PermissionLevel::Read],
                side_effects: vec![EngineSideEffect::Read],
                health: EngineHealth::Healthy,
            }
        }

        fn tool_definitions(&self) -> Vec<EngineActionDefinition> {
            vec![EngineActionDefinition::new(
                self.tool_name.clone(),
                "test tool",
                json!({"type": "object"}),
                PermissionLevel::Read,
            )]
        }

        async fn execute(&self, _ctx: EngineContext, _call: EngineCall) -> EngineResult {
            EngineResult::ok(self.output)
        }
    }

    #[tokio::test]
    async fn manager_routes_to_registered_owner() {
        let mut manager = EngineManager::new();
        manager.register_engine(TestEngine {
            id: EngineId::from("one"),
            tool_name: "echo".to_owned(),
            output: "from-one",
        });

        let result = manager
            .execute(
                EngineContext {
                    session_id: SessionId::from("s"),
                    project_root: ".".to_owned(),
                },
                EngineCall {
                    id: ToolCallId::new(),
                    name: "echo".to_owned(),
                    arguments: json!({}),
                },
            )
            .await;

        assert!(result.is_success());
        assert_eq!(result.output_text(), "from-one");
    }

    #[test]
    fn registry_skips_conflicting_later_tool() {
        let mut manager = EngineManager::new();
        manager.register_engine(TestEngine {
            id: EngineId::from("one"),
            tool_name: "echo".to_owned(),
            output: "from-one",
        });
        manager.register_engine(TestEngine {
            id: EngineId::from("two"),
            tool_name: "echo".to_owned(),
            output: "from-two",
        });

        let report = manager.load_report();
        assert_eq!(manager.list_tools().len(), 1);
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.conflicts[0].existing_owner, EngineId::from("one"));
        assert_eq!(report.conflicts[0].skipped_owner, EngineId::from("two"));
    }

    #[test]
    fn manager_exposes_engine_metadata_for_registered_tools() {
        let mut manager = EngineManager::new();
        manager.register_engine(TestEngine {
            id: EngineId::from("one"),
            tool_name: "echo".to_owned(),
            output: "from-one",
        });

        let descriptors = manager.engine_descriptors();
        let registered_tools = manager.registered_tools();

        assert_eq!(descriptors.len(), 1);
        assert_eq!(descriptors[0].id, EngineId::from("one"));
        assert_eq!(registered_tools.len(), 1);
        assert_eq!(registered_tools[0].definition.name, "echo");
        assert_eq!(
            registered_tools[0].definition.input_schema["type"],
            "object"
        );
        assert!(registered_tools[0].definition.input_schema["properties"]
            .as_object()
            .is_some());
        assert_eq!(
            registered_tools[0].definition.engine_id.as_deref(),
            Some("one")
        );
        assert_eq!(
            registered_tools[0].definition.capability_tags,
            vec!["plugin.call".to_owned()]
        );
        assert_eq!(
            registered_tools[0].definition.side_effects,
            vec![opend_protocol::EngineActionSideEffect::Read]
        );
        assert_eq!(registered_tools[0].owner, EngineId::from("one"));
    }

    #[derive(Clone)]
    struct InternalActionEngine;

    #[async_trait]
    impl WorkEngine for InternalActionEngine {
        fn descriptor(&self) -> EngineDescriptor {
            EngineDescriptor {
                id: EngineId::from("data"),
                kind: EngineKind::Data,
                display_name: "Data Engine".to_owned(),
                version: "test".to_owned(),
                capabilities: vec!["data.refine".to_owned()],
                permission_profile: vec![PermissionLevel::Read],
                side_effects: vec![EngineSideEffect::Read],
                health: EngineHealth::Healthy,
            }
        }

        fn tool_definitions(&self) -> Vec<EngineActionDefinition> {
            Vec::new()
        }

        fn internal_action_names(&self) -> Vec<String> {
            vec!["data.refine".to_owned()]
        }

        async fn execute(&self, _ctx: EngineContext, _call: EngineCall) -> EngineResult {
            EngineResult::fail("no public tools")
        }

        async fn execute_internal_action(
            &self,
            _ctx: EngineContext,
            action_name: &str,
            arguments: serde_json::Value,
        ) -> EngineResult {
            assert_eq!(action_name, "data.refine");
            EngineResult::ok(arguments["value"].as_str().unwrap_or_default())
        }
    }

    #[tokio::test]
    async fn manager_routes_internal_actions_without_exposing_tools() {
        let mut manager = EngineManager::new();
        manager.register_engine(InternalActionEngine);

        assert!(manager.list_tools().is_empty());
        assert_eq!(
            manager.list_internal_actions(),
            vec!["data.refine".to_owned()]
        );

        let result = manager
            .execute_internal_action(
                EngineContext {
                    session_id: SessionId::from("s"),
                    project_root: ".".to_owned(),
                },
                "data.refine",
                json!({"value": "ok"}),
            )
            .await;

        assert!(result.is_success());
        assert_eq!(result.output_text(), "ok");
    }
}
