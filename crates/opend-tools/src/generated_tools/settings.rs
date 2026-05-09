use opend_config::DynamicToolSettings;
use opend_protocol::{GeneratedToolKind, GeneratedToolRiskLevel, GeneratedToolsLoadMode};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DynamicToolPolicy {
    pub settings: DynamicToolSettings,
}

impl DynamicToolPolicy {
    pub fn new(settings: DynamicToolSettings) -> Self {
        Self { settings }
    }

    pub fn enabled(&self) -> bool {
        self.settings.enable_dynamic_tool_creation
    }

    pub fn can_create_kind(&self, kind: GeneratedToolKind) -> bool {
        if !self.settings.enable_dynamic_tool_creation {
            return false;
        }
        match kind {
            GeneratedToolKind::Temporary => self.settings.allow_temporary_tools,
            GeneratedToolKind::Persistent => self.settings.allow_persistent_tools,
        }
    }

    pub fn can_load_kind(&self, kind: GeneratedToolKind) -> bool {
        if !self.settings.enable_dynamic_tool_creation {
            return false;
        }
        match kind {
            GeneratedToolKind::Temporary => self.settings.allow_temporary_tools,
            GeneratedToolKind::Persistent => self.settings.allow_persistent_tools,
        }
    }

    pub fn can_auto_load(&self, risk: GeneratedToolRiskLevel, validation_passed: bool) -> bool {
        if !self.settings.enable_dynamic_tool_creation {
            return false;
        }
        if self.settings.require_validation_before_load && !validation_passed {
            return false;
        }
        match self.settings.generated_tools_load_mode {
            GeneratedToolsLoadMode::Manual => false,
            GeneratedToolsLoadMode::ValidatedOnly => {
                validation_passed && risk == GeneratedToolRiskLevel::Low
            }
            GeneratedToolsLoadMode::AutoLowRisk => {
                validation_passed && risk == GeneratedToolRiskLevel::Low
            }
        }
    }

    pub fn can_register(&self, risk: GeneratedToolRiskLevel, validation_passed: bool) -> bool {
        if risk == GeneratedToolRiskLevel::Critical {
            return false;
        }
        if !self.settings.enable_dynamic_tool_creation {
            return false;
        }
        if self.settings.require_validation_before_load && !validation_passed {
            return false;
        }
        true
    }
}
