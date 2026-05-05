use crate::{PermissionEngine, PermissionResolution};
use opend_protocol::{Action, ApprovalNode, ApprovalStatus, PermissionRequest, TaskId, ToolCallId};
use std::sync::Arc;

pub struct PermissionReviewInput {
    pub request: PermissionRequest,
    pub action: Action,
    pub tool_call_id: ToolCallId,
    pub node_id: TaskId,
}

pub struct PermissionReviewOutcome {
    pub node: ApprovalNode,
    pub resolution: PermissionResolution,
    pub prompted: bool,
}

pub struct PermissionReviewExecutor {
    permissions: Arc<dyn PermissionEngine>,
}

impl PermissionReviewExecutor {
    pub fn new(permissions: Arc<dyn PermissionEngine>) -> Self {
        Self { permissions }
    }

    pub async fn review(&self, input: PermissionReviewInput) -> PermissionReviewOutcome {
        let prompted = self.permissions.needs_user_prompt(&input.request);
        let mut node = ApprovalNode {
            node_id: input.node_id,
            request_id: input.request.id.clone(),
            tool_call_id: input.tool_call_id,
            status: ApprovalStatus::Pending,
            created_at: chrono::Utc::now(),
            resolved_at: None,
            reason: input.request.reason.clone(),
        };
        let resolution = self
            .permissions
            .check_action(input.request, input.action)
            .await;
        node.status = match resolution.decision {
            opend_protocol::PermissionDecision::Allow => ApprovalStatus::Approved,
            opend_protocol::PermissionDecision::Deny
            | opend_protocol::PermissionDecision::Confirm => ApprovalStatus::Denied,
        };
        node.resolved_at = Some(chrono::Utc::now());
        PermissionReviewOutcome {
            node,
            resolution,
            prompted,
        }
    }
}
