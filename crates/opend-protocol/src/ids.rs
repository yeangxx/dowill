use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! id_type {
    ($name:ident) => {
        #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            pub fn new() -> Self {
                Self(Uuid::new_v4().to_string())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }
    };
}

id_type!(EventId);
id_type!(RunId);
id_type!(PlanId);
id_type!(ApprovalId);
id_type!(ClarificationId);
id_type!(ClarificationItemId);
id_type!(ReplanId);
id_type!(SessionId);
id_type!(ToolCallId);
id_type!(RequestId);
id_type!(ChangeId);
id_type!(CheckpointId);
