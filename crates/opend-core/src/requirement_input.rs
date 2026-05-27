use std::path::Path;

use opend_data_engine::{
    DataEngine, DataInput, DataInputKind, DataRefineOptions, DataSource, DataTrust,
};
use opend_decision_engine::{
    DynamicToolPolicyInput, RequirementAnalysisInput, RequirementAnalysisInputPacket,
    RequirementAttachmentSummary, RequirementBaselineContext, RequirementPolicyHints,
    RequirementRequestContext, RequirementRunContext, RequirementToolContext,
    RequirementToolSummary, RequirementWorkspaceContext, TaskCompilation,
};
use opend_protocol::{
    EngineActionDefinition, MessageAttachment, PermissionMode, RunId, Session,
    TaskPlanLifecycleStatus,
};
use serde_json::Value;

const MAX_USER_REQUEST_CHARS: usize = 8_000;
const MAX_CONTEXT_CHARS: usize = 12_000;
const MAX_ATTACHMENT_NAME_CHARS: usize = 240;
const MAX_ATTACHMENT_SUMMARIES: usize = 16;
const MAX_PROJECT_METADATA: usize = 16;
const MAX_TOOL_SUMMARIES: usize = 48;
const MAX_TOOL_NAME_CHARS: usize = 120;
const MAX_TOOL_CAPABILITY_TAGS: usize = 12;
const MAX_TOOL_CAPABILITY_TAG_CHARS: usize = 80;
const REQUIREMENT_INPUT_MAX_MARKDOWN_BYTES: usize = 32_000;

pub(crate) struct RequirementAnalysisInputAssembler;

pub(crate) struct RequirementAnalysisInputAssemblerRequest<'a> {
    pub(crate) run_id: &'a RunId,
    pub(crate) session: &'a Session,
    pub(crate) project_root: &'a str,
    pub(crate) user_request: &'a str,
    pub(crate) attachments: &'a [MessageAttachment],
    pub(crate) conversation_context: Option<&'a str>,
    pub(crate) run_mode: &'a str,
    pub(crate) permission_mode: PermissionMode,
    pub(crate) baseline: &'a TaskCompilation,
    pub(crate) tools: &'a [EngineActionDefinition],
    pub(crate) dynamic_policy: &'a DynamicToolPolicyInput,
}

impl RequirementAnalysisInputAssembler {
    pub(crate) fn assemble(
        request: RequirementAnalysisInputAssemblerRequest<'_>,
    ) -> RequirementAnalysisInputPacket {
        let mut truncated_fields = Vec::new();
        let input = RequirementAnalysisInput {
            request: RequirementRequestContext {
                raw_text: sanitize_field(
                    request.user_request,
                    "request.raw_text",
                    MAX_USER_REQUEST_CHARS,
                    &mut truncated_fields,
                ),
                locale: infer_locale(request.user_request).to_owned(),
                turn_id: request.run_id.as_str().to_owned(),
                attachments: attachment_summaries(request.attachments, &mut truncated_fields),
            },
            run_context: RequirementRunContext {
                run_mode: request.run_mode.to_owned(),
                permission_mode: permission_mode_name(request.permission_mode).to_owned(),
                has_active_plan: request
                    .session
                    .plan
                    .as_ref()
                    .is_some_and(|plan| !is_terminal_plan_status(plan.status)),
                has_pending_approval: request.session.plan.as_ref().is_some_and(|plan| {
                    plan.status == TaskPlanLifecycleStatus::AwaitingApproval
                        || (plan.approval_required && !plan.approved_by_user)
                }),
                is_continuation: request
                    .conversation_context
                    .is_some_and(|context| !context.trim().is_empty()),
                conversation_summary: request.conversation_context.map(|context| {
                    sanitize_field(
                        context,
                        "run_context.conversation_summary",
                        MAX_CONTEXT_CHARS,
                        &mut truncated_fields,
                    )
                }),
            },
            baseline: RequirementBaselineContext {
                primary_goal: format!("{:?}", request.baseline.primary_goal).to_ascii_lowercase(),
                target_kind: format!("{:?}", request.baseline.target.kind).to_ascii_lowercase(),
                target_description: sanitize_field(
                    &request.baseline.target.description,
                    "baseline.target_description",
                    1_000,
                    &mut truncated_fields,
                ),
                next_action: format!("{:?}", request.baseline.next_action.kind)
                    .to_ascii_lowercase(),
                confidence: (request.baseline.confidence.clamp(0.0, 1.0) * 100.0).round() as u8,
            },
            workspace_context: workspace_context(request.project_root),
            tool_context: RequirementToolContext {
                available_tools: tool_summaries(request.tools, &mut truncated_fields),
                dynamic_tool_creation_enabled: request.dynamic_policy.enable_dynamic_tool_creation,
                permissions_mode: permission_mode_name(request.permission_mode).to_owned(),
            },
            policy_hints: RequirementPolicyHints::default(),
        };

        let value = serde_json::to_value(&input).unwrap_or(Value::Null);
        let data_packet = DataEngine::new().refine(
            DataInput::json(
                DataInputKind::Json,
                DataSource::trusted(
                    "requirement-analysis-input",
                    "runtime://requirement-analysis-input",
                    "runtime_requirement_analysis_input",
                ),
                value,
            ),
            DataRefineOptions {
                max_markdown_bytes: REQUIREMENT_INPUT_MAX_MARKDOWN_BYTES,
                max_links: 0,
                max_table_rows: 0,
                max_evidence_items: 0,
            },
        );
        if data_packet.truncated {
            truncated_fields.push("requirement_input_packet".to_owned());
        }

        let packet_size = data_packet.plain_text.len();
        RequirementAnalysisInputPacket {
            schema_version: 1,
            input,
            model_input_json: data_packet.plain_text,
            packet_size,
            truncated_fields: dedupe(truncated_fields),
            data_trust_summary: trust_summary(&data_packet.source_refs),
        }
    }
}

fn workspace_context(project_root: &str) -> RequirementWorkspaceContext {
    let root = Path::new(project_root);
    let project_name = root
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.trim().is_empty())
        .map(ToOwned::to_owned);
    let metadata = project_metadata(root);
    RequirementWorkspaceContext {
        project_root: (!project_root.trim().is_empty()).then(|| project_root.to_owned()),
        project_name,
        known_stack: infer_stack(&metadata),
        available_project_metadata: metadata,
        selected_files: Vec::new(),
        open_files: Vec::new(),
    }
}

fn project_metadata(root: &Path) -> Vec<String> {
    let candidates = [
        "AGENTS.md",
        "OPEND.md",
        "Cargo.toml",
        "package.json",
        "apps/desktop-ui/package.json",
        "pyproject.toml",
        "requirements.txt",
        "go.mod",
        "pom.xml",
        "build.gradle",
        "Makefile",
        "Dockerfile",
    ];
    candidates
        .iter()
        .filter(|candidate| root.join(candidate).exists())
        .take(MAX_PROJECT_METADATA)
        .map(|candidate| (*candidate).to_owned())
        .collect()
}

fn infer_stack(metadata: &[String]) -> Vec<String> {
    let mut stack = Vec::new();
    for item in metadata {
        match item.as_str() {
            "Cargo.toml" => push_unique(&mut stack, "rust"),
            "package.json" | "apps/desktop-ui/package.json" => {
                push_unique(&mut stack, "javascript");
                push_unique(&mut stack, "typescript");
            }
            "pyproject.toml" | "requirements.txt" => push_unique(&mut stack, "python"),
            "go.mod" => push_unique(&mut stack, "go"),
            "pom.xml" | "build.gradle" => push_unique(&mut stack, "jvm"),
            "Dockerfile" => push_unique(&mut stack, "docker"),
            _ => {}
        }
    }
    stack
}

fn attachment_summaries(
    attachments: &[MessageAttachment],
    truncated_fields: &mut Vec<String>,
) -> Vec<RequirementAttachmentSummary> {
    if attachments.len() > MAX_ATTACHMENT_SUMMARIES {
        truncated_fields.push("request.attachments".to_owned());
    }
    attachments
        .iter()
        .take(MAX_ATTACHMENT_SUMMARIES)
        .map(|attachment| RequirementAttachmentSummary {
            id: attachment.id.clone(),
            name: sanitize_field(
                &attachment.name,
                "request.attachments.name",
                MAX_ATTACHMENT_NAME_CHARS,
                truncated_fields,
            ),
            mime_type: attachment.mime_type.clone(),
            kind: format!("{:?}", attachment.kind).to_ascii_lowercase(),
            size: attachment.size,
        })
        .collect()
}

fn tool_summaries(
    tools: &[EngineActionDefinition],
    truncated_fields: &mut Vec<String>,
) -> Vec<RequirementToolSummary> {
    if tools.len() > MAX_TOOL_SUMMARIES {
        truncated_fields.push("tool_context.available_tools".to_owned());
    }
    tools
        .iter()
        .take(MAX_TOOL_SUMMARIES)
        .map(|tool| {
            if tool.capability_tags.len() > MAX_TOOL_CAPABILITY_TAGS {
                truncated_fields.push(format!(
                    "tool_context.available_tools.{}.capability_tags",
                    tool.name
                ));
            }
            RequirementToolSummary {
                name: sanitize_field(
                    &tool.name,
                    "tool_context.available_tools.name",
                    MAX_TOOL_NAME_CHARS,
                    truncated_fields,
                ),
                permission: format!("{:?}", tool.permission_level).to_ascii_lowercase(),
                capability_tags: tool
                    .capability_tags
                    .iter()
                    .take(MAX_TOOL_CAPABILITY_TAGS)
                    .map(|tag| {
                        sanitize_field(
                            tag,
                            "tool_context.available_tools.capability_tags",
                            MAX_TOOL_CAPABILITY_TAG_CHARS,
                            truncated_fields,
                        )
                    })
                    .collect(),
            }
        })
        .collect()
}

fn sanitize_field(
    value: &str,
    field: &'static str,
    max_chars: usize,
    truncated_fields: &mut Vec<String>,
) -> String {
    let redacted = redact_sensitive_text(value);
    if redacted != value {
        truncated_fields.push(format!("{field}:redacted"));
    }
    if redacted.chars().count() > max_chars {
        truncated_fields.push(field.to_owned());
        let mut output = redacted.chars().take(max_chars).collect::<String>();
        output.push_str("...");
        output
    } else {
        redacted
    }
}

fn redact_sensitive_text(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut token = String::new();
    for ch in value.chars() {
        if ch.is_whitespace() {
            if !token.is_empty() {
                output.push_str(&redact_sensitive_token(&token));
                token.clear();
            }
            output.push(ch);
        } else {
            token.push(ch);
        }
    }
    if !token.is_empty() {
        output.push_str(&redact_sensitive_token(&token));
    }
    output
}

fn redact_sensitive_token(token: &str) -> String {
    let lower = token.to_ascii_lowercase();
    if token.starts_with("sk-") && token.len() > 16 {
        return "[REDACTED_SECRET]".to_owned();
    }
    for key in ["api_key", "apikey", "token", "secret", "password", "passwd"] {
        if let Some(index) = lower.find(key) {
            let suffix = &token[index + key.len()..];
            if suffix.starts_with('=')
                || suffix.starts_with(':')
                || suffix.starts_with("=\"")
                || suffix.starts_with("='")
            {
                return format!("{}=[REDACTED_SECRET]", &token[..index + key.len()]);
            }
        }
    }
    token.to_owned()
}

fn trust_summary(sources: &[opend_data_engine::DataSourceRef]) -> Vec<String> {
    let mut trusted_local = 0;
    let mut untrusted_web = 0;
    let mut user_attachment = 0;
    let mut generated_artifact = 0;
    let mut plugin_external = 0;
    for source in sources {
        match source.trust {
            DataTrust::TrustedLocal => trusted_local += 1,
            DataTrust::UntrustedWeb => untrusted_web += 1,
            DataTrust::UserAttachment => user_attachment += 1,
            DataTrust::GeneratedArtifact => generated_artifact += 1,
            DataTrust::PluginExternal => plugin_external += 1,
        }
    }
    [
        ("trusted_local", trusted_local),
        ("untrusted_web", untrusted_web),
        ("user_attachment", user_attachment),
        ("generated_artifact", generated_artifact),
        ("plugin_external", plugin_external),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(kind, count)| format!("{kind}:{count}"))
    .collect()
}

fn infer_locale(text: &str) -> &'static str {
    if text
        .chars()
        .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch))
    {
        "zh-CN"
    } else {
        "en-US"
    }
}

fn permission_mode_name(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Ask => "ask",
        PermissionMode::Plan => "plan",
        PermissionMode::Auto => "auto",
    }
}

fn is_terminal_plan_status(status: TaskPlanLifecycleStatus) -> bool {
    matches!(
        status,
        TaskPlanLifecycleStatus::Done
            | TaskPlanLifecycleStatus::Rejected
            | TaskPlanLifecycleStatus::Cancelled
            | TaskPlanLifecycleStatus::Superseded
            | TaskPlanLifecycleStatus::Failed
    )
}

fn push_unique(values: &mut Vec<String>, value: &str) {
    if !values.iter().any(|existing| existing == value) {
        values.push(value.to_owned());
    }
}

fn dedupe(values: Vec<String>) -> Vec<String> {
    let mut output = Vec::new();
    for value in values {
        if !output.iter().any(|existing| existing == &value) {
            output.push(value);
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_decision_engine::compile_task;
    use opend_protocol::{
        MessageAttachmentKind, PermissionLevel, SessionId, TaskPlan, TaskPlanLifecycleStatus,
    };

    fn session() -> Session {
        Session {
            id: SessionId::from("session-1"),
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
            project_path: ".".to_owned(),
            messages: Vec::new(),
            usage: Default::default(),
            model_name: "test".to_owned(),
            cost_usd: 0.0,
            plan: None,
            active_run_id: None,
            runs: Vec::new(),
            runtime_state: Value::Null,
        }
    }

    #[test]
    fn assembler_redacts_truncates_and_records_packet_diagnostics() {
        let mut session = session();
        session.plan = Some(TaskPlan {
            id: opend_protocol::PlanId::from("plan-1"),
            run_id: Some(RunId::from("run-1")),
            mode: opend_protocol::RunMode::Plan,
            status: TaskPlanLifecycleStatus::AwaitingApproval,
            goal: "Test".to_owned(),
            summary: None,
            steps: Vec::new(),
            approval_required: true,
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: false,
            replans: Vec::new(),
            approved_at: None,
            approved_by_user: false,
            approvals: Vec::new(),
            revision: 0,
            clarification: None,
            updated_at: chrono::Utc::now(),
        });
        let long_context = "context ".repeat(3_000);
        let attachment = MessageAttachment {
            id: "att-1".to_owned(),
            name: "notes.txt".to_owned(),
            mime_type: "text/plain".to_owned(),
            kind: MessageAttachmentKind::Text,
            size: 12,
            sha256: "abc".to_owned(),
            storage_path: "attachments/att-1/notes.txt".to_owned(),
            local_path: None,
        };
        let tools = (0..=MAX_TOOL_SUMMARIES)
            .map(|index| {
                EngineActionDefinition::new(
                    format!("read_file_{index}"),
                    "Read a project file",
                    serde_json::json!({"type": "object"}),
                    PermissionLevel::Read,
                )
                .with_capability_tags(["project.read"])
            })
            .collect::<Vec<_>>();

        let packet =
            RequirementAnalysisInputAssembler::assemble(RequirementAnalysisInputAssemblerRequest {
                run_id: &RunId::from("run-1"),
                session: &session,
                project_root: ".",
                user_request: "用 token=abc123 sk-testsecret000000000 改页面",
                attachments: &[attachment],
                conversation_context: Some(&long_context),
                run_mode: "plan",
                permission_mode: PermissionMode::Ask,
                baseline: &compile_task("改页面"),
                tools: &tools,
                dynamic_policy: &DynamicToolPolicyInput::default(),
            });

        assert_eq!(packet.schema_version, 1);
        assert_eq!(packet.input.request.locale, "zh-CN");
        assert!(serde_json::from_str::<serde_json::Value>(&packet.model_input_json).is_ok());
        assert!(packet.model_input_json.contains("\"raw_text\""));
        assert!(packet.input.request.raw_text.contains("[REDACTED_SECRET]"));
        assert!(!packet.input.request.raw_text.contains("abc123"));
        assert!(!packet.model_input_json.contains("abc123"));
        assert!(packet.input.run_context.has_pending_approval);
        assert_eq!(
            packet.input.tool_context.available_tools.len(),
            MAX_TOOL_SUMMARIES
        );
        assert!(packet
            .truncated_fields
            .iter()
            .any(|field| field == "run_context.conversation_summary"));
        assert!(packet
            .truncated_fields
            .iter()
            .any(|field| field == "tool_context.available_tools"));
        assert!(packet
            .data_trust_summary
            .iter()
            .any(|entry| entry == "trusted_local:1"));
        assert!(packet.packet_size > 0);
    }
}
