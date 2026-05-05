use async_trait::async_trait;
use opend_protocol::TaskNode;
use std::collections::BTreeMap;
use std::sync::Arc;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityDescriptor {
    pub id: String,
    pub label: String,
    pub model_only: bool,
    pub can_use_tools: bool,
}

#[derive(Clone, Debug)]
pub struct CapabilityInput {
    pub task: TaskNode,
}

#[derive(Clone, Debug)]
pub struct CapabilityOutput {
    pub summary: String,
}

#[derive(Debug, Error)]
pub enum CapabilityError {
    #[error("capability failed: {0}")]
    Failed(String),
}

#[async_trait]
pub trait CapabilityExecutor: Send + Sync {
    fn descriptor(&self) -> CapabilityDescriptor;

    async fn execute(
        &self,
        input: CapabilityInput,
        cancellation: CancellationToken,
    ) -> Result<CapabilityOutput, CapabilityError>;
}

#[derive(Default)]
pub struct CapabilityRegistry {
    descriptors: BTreeMap<String, CapabilityDescriptor>,
    executors: BTreeMap<String, Arc<dyn CapabilityExecutor>>,
}

impl CapabilityRegistry {
    pub fn with_defaults() -> Self {
        let mut registry = Self::default();
        registry.register_descriptor(CapabilityDescriptor {
            id: "model_analysis".to_owned(),
            label: "Model analysis worker".to_owned(),
            model_only: true,
            can_use_tools: false,
        });
        registry.register_descriptor(CapabilityDescriptor {
            id: "direct_tool_permission_review".to_owned(),
            label: "Direct tool permission review".to_owned(),
            model_only: false,
            can_use_tools: false,
        });
        registry
    }

    pub fn register_descriptor(&mut self, descriptor: CapabilityDescriptor) {
        self.descriptors.insert(descriptor.id.clone(), descriptor);
    }

    pub fn register_executor(&mut self, executor: Arc<dyn CapabilityExecutor>) {
        let descriptor = executor.descriptor();
        self.descriptors
            .insert(descriptor.id.clone(), descriptor.clone());
        self.executors.insert(descriptor.id, executor);
    }

    pub fn descriptor(&self, id: &str) -> Option<&CapabilityDescriptor> {
        self.descriptors.get(id)
    }
}
