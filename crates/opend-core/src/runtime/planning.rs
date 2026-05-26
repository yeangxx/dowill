use crate::PrimaryGoal;
use chrono::Utc;
use opend_model::{ModelRequest, ToolChoice};
#[cfg(test)]
use opend_protocol::PlanStepStatusPayload;
use opend_protocol::{
    ClarificationId, ClarificationItemId, Message, MessageRole, PlanApprovalRequestedPayload,
    PlanClarificationRequestedPayload, PlanId, RunId, RunMode, TaskPlan, TaskPlanCheckpointPolicy,
    TaskPlanClarification, TaskPlanClarificationItem, TaskPlanClarificationKind,
    TaskPlanClarificationOption, TaskPlanClarificationSubmitMode, TaskPlanLifecycleStatus,
    TaskPlanPayload, TaskPlanStatus, TaskPlanStep, TaskPlanStepKind, TaskPlanStepRisk,
};
use serde_json::Value;

#[derive(Clone, Debug)]
pub(crate) struct TaskPlanModelOutput {
    pub(crate) goal: Option<String>,
    pub(crate) summary: String,
    pub(crate) steps: Vec<TaskPlanModelStepOutput>,
}

#[derive(Clone, Debug)]
pub(crate) struct TaskPlanModelStepOutput {
    pub(crate) title: String,
    pub(crate) kind: Option<TaskPlanStepKind>,
    pub(crate) risk: Option<TaskPlanStepRisk>,
    pub(crate) target_refs: Vec<String>,
    pub(crate) allowed_tool_groups: Vec<String>,
    pub(crate) forbidden_tool_groups: Vec<String>,
    pub(crate) allowed_capability_tags: Vec<String>,
    pub(crate) forbidden_capability_tags: Vec<String>,
    pub(crate) expected_effects: Vec<String>,
    pub(crate) checkpoint_policy: Option<TaskPlanCheckpointPolicy>,
    pub(crate) done_when: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct TaskClarificationModelOutput {
    kind: TaskPlanClarificationKind,
    submit_mode: TaskPlanClarificationSubmitMode,
    question: String,
    options: Vec<TaskPlanClarificationOption>,
    items: Vec<TaskPlanClarificationItem>,
}

#[derive(Clone, Copy)]
pub(crate) struct PlanModelContext<'a> {
    pub(crate) run_id: &'a RunId,
    pub(crate) session_id: &'a opend_protocol::SessionId,
}

#[derive(Clone)]
pub(crate) struct PlanBuildOptions {
    pub(crate) mode: RunMode,
    pub(crate) status: TaskPlanLifecycleStatus,
    pub(crate) approval_required: bool,
    pub(crate) run_id: Option<RunId>,
    pub(crate) revision: u64,
    pub(crate) clarification: Option<TaskPlanClarification>,
    pub(crate) planning_context: Option<String>,
}

pub(crate) fn task_plan_payload(plan: TaskPlan) -> TaskPlanPayload {
    TaskPlanPayload { plan }
}

pub(crate) fn plan_approval_requested_payload(
    run_id: &RunId,
    plan: &TaskPlan,
) -> PlanApprovalRequestedPayload {
    PlanApprovalRequestedPayload {
        run_id: run_id.clone(),
        plan_id: plan.id.clone(),
        plan_revision: plan.revision,
    }
}

pub(crate) fn plan_clarification_requested_payload(
    run_id: &RunId,
    plan_id: PlanId,
    plan_revision: u64,
    clarification: TaskPlanClarification,
) -> PlanClarificationRequestedPayload {
    PlanClarificationRequestedPayload {
        run_id: run_id.clone(),
        plan_id,
        plan_revision,
        clarification,
    }
}

#[cfg(test)]
pub(crate) fn plan_step_status_payload(
    run_id: &RunId,
    plan: &TaskPlan,
    step: &TaskPlanStep,
    status: TaskPlanStatus,
    evidence: Vec<String>,
) -> PlanStepStatusPayload {
    PlanStepStatusPayload {
        run_id: run_id.clone(),
        plan_id: plan.id.clone(),
        plan_revision: plan.revision,
        step_id: step.step_id.clone(),
        status,
        evidence,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PlanDeliverableKind {
    Document,
    Presentation,
}

struct DocumentPlanStepSpec {
    title: String,
    kind: TaskPlanStepKind,
    risk: TaskPlanStepRisk,
    expected_effects: Vec<String>,
    done_when: Vec<String>,
    checkpoint_policy: TaskPlanCheckpointPolicy,
}

pub(crate) fn build_task_plan(
    user_request: &str,
    task: &crate::TaskCompilation,
    runtime_decision: &crate::RuntimeDecision,
    options: PlanBuildOptions,
) -> TaskPlan {
    let steps = plan_steps_for_lifecycle(
        task_plan_steps(user_request, task, runtime_decision),
        options.status,
        user_request,
    );
    TaskPlan {
        id: opend_protocol::PlanId::new(),
        run_id: options.run_id,
        mode: options.mode,
        status: options.status,
        goal: user_request.trim().to_owned(),
        summary: Some(task_plan_summary(user_request, task, runtime_decision)),
        steps,
        approval_required: options.approval_required,
        parent_revision: if options.revision > 1 {
            Some(options.revision - 1)
        } else {
            None
        },
        revision_reason: options
            .planning_context
            .as_ref()
            .map(|_| "user_clarification".to_owned()),
        requires_reapproval: options.approval_required,
        replans: Vec::new(),
        approved_at: None,
        approved_by_user: false,
        approvals: Vec::new(),
        revision: options.revision,
        clarification: options.clarification,
        updated_at: Utc::now(),
    }
}

pub(crate) fn plan_steps_for_lifecycle(
    steps: Vec<TaskPlanStep>,
    status: TaskPlanLifecycleStatus,
    user_request: &str,
) -> Vec<TaskPlanStep> {
    if status != TaskPlanLifecycleStatus::AwaitingApproval {
        return steps;
    }
    let had_steps = !steps.is_empty();
    let mut executable_steps = steps
        .into_iter()
        .filter(|step| step.kind != TaskPlanStepKind::Clarify)
        .collect::<Vec<_>>();
    if executable_steps.is_empty() && had_steps {
        executable_steps.push(non_blocking_assumption_step(user_request));
    }
    renumber_plan_steps(&mut executable_steps);
    executable_steps
}

fn non_blocking_assumption_step(user_request: &str) -> TaskPlanStep {
    let cjk = contains_cjk(user_request);
    let mut step = TaskPlanStep::new(
        1,
        if cjk {
            "梳理已知需求并记录执行假设"
        } else {
            "Resolve known requirements and execution assumptions"
        },
        TaskPlanStatus::Pending,
    );
    step.kind = TaskPlanStepKind::Inspect;
    step.risk = TaskPlanStepRisk::Low;
    step.expected_effects = vec![if cjk {
        "已基于当前请求记录可执行假设".to_owned()
    } else {
        "execution assumptions are recorded from the current request".to_owned()
    }];
    step.done_when = vec![if cjk {
        "可在不追加用户确认的情况下继续执行".to_owned()
    } else {
        "execution can continue without another user confirmation".to_owned()
    }];
    step.checkpoint_policy = TaskPlanCheckpointPolicy::NotNeeded;
    step
}

fn renumber_plan_steps(steps: &mut [TaskPlanStep]) {
    for (index, step) in steps.iter_mut().enumerate() {
        let id = index as u64 + 1;
        step.id = id;
        step.step_id = format!("step-{id}");
    }
}

fn task_plan_summary(
    user_request: &str,
    task: &crate::TaskCompilation,
    _runtime_decision: &crate::RuntimeDecision,
) -> String {
    if task.primary_goal == PrimaryGoal::Modify
        && task.target.kind == crate::TaskTargetKind::Document
    {
        return document_plan_summary(user_request, task);
    }
    let request = user_request.trim();
    if contains_cjk(user_request) {
        return match task.primary_goal {
            PrimaryGoal::Modify => format!("执行前先规划本次工作区修改：{request}。"),
            PrimaryGoal::Understand => format!("检查相关项目上下文并给出结论：{request}。"),
            PrimaryGoal::Answer => format!("基于已有上下文准备直接回答：{request}。"),
            PrimaryGoal::Extend => format!("评估所需能力路径和审批边界：{request}。"),
        };
    }
    match task.primary_goal {
        PrimaryGoal::Modify => {
            format!("Plan the requested workspace change before execution: {request}.")
        }
        PrimaryGoal::Understand => {
            format!("Inspect the relevant project context and report findings for: {request}.")
        }
        PrimaryGoal::Answer => {
            format!("Prepare a direct answer from available context: {request}.")
        }
        PrimaryGoal::Extend => {
            format!("Research the requested capability path and approval boundary: {request}.")
        }
    }
}

fn task_plan_steps(
    user_request: &str,
    task: &crate::TaskCompilation,
    runtime_decision: &crate::RuntimeDecision,
) -> Vec<TaskPlanStep> {
    if task.primary_goal == PrimaryGoal::Modify
        && task.target.kind == crate::TaskTargetKind::Document
    {
        return document_plan_steps(user_request, task, runtime_decision);
    }
    let cjk = contains_cjk(user_request);
    let mut steps = Vec::<(String, TaskPlanStepKind)>::new();
    if !task.missing_context.is_empty()
        || task.next_action.kind == crate::NextActionKind::AskClarification
    {
        steps.push((
            if cjk {
                "确认缺失的目标或验收条件".to_owned()
            } else {
                "Clarify missing target or acceptance criteria".to_owned()
            },
            TaskPlanStepKind::Clarify,
        ));
    } else {
        steps.push((
            if cjk {
                "读取最小必要项目上下文".to_owned()
            } else {
                "Collect the minimum required context".to_owned()
            },
            TaskPlanStepKind::Inspect,
        ));
    }
    match task.primary_goal {
        PrimaryGoal::Modify => steps.push((
            if cjk {
                "按请求修改工作区".to_owned()
            } else {
                "Apply the requested workspace change".to_owned()
            },
            TaskPlanStepKind::Modify,
        )),
        PrimaryGoal::Understand => steps.push((
            if cjk {
                "定位并诊断相关代码或上下文".to_owned()
            } else {
                "Inspect and diagnose the relevant context".to_owned()
            },
            TaskPlanStepKind::Inspect,
        )),
        PrimaryGoal::Answer => steps.push((
            if cjk {
                "基于已有上下文准备回答".to_owned()
            } else {
                "Prepare the answer from available context".to_owned()
            },
            TaskPlanStepKind::Report,
        )),
        PrimaryGoal::Extend => steps.push((
            if cjk {
                "评估真实能力缺口和审批边界".to_owned()
            } else {
                "Research the capability gap before dynamic creation".to_owned()
            },
            TaskPlanStepKind::Plan,
        )),
    }
    if runtime_decision.execution_graph.should_enter {
        steps.push((
            if cjk {
                "验证多步骤能力路径".to_owned()
            } else {
                "Validate the multi-step capability path".to_owned()
            },
            TaskPlanStepKind::Plan,
        ));
    } else if runtime_decision.code_step.should_enter || task.primary_goal == PrimaryGoal::Modify {
        steps.push((
            if cjk {
                "用聚焦检查验证结果".to_owned()
            } else {
                "Verify the result with focused checks where possible".to_owned()
            },
            TaskPlanStepKind::Verify,
        ));
    } else {
        steps.push((
            if cjk {
                "总结结果和剩余阻塞".to_owned()
            } else {
                "Summarize the result and any remaining blocker".to_owned()
            },
            TaskPlanStepKind::Report,
        ));
    }
    steps
        .into_iter()
        .enumerate()
        .map(|(index, (title, kind))| {
            let mut step = TaskPlanStep::new(index as u64 + 1, title, TaskPlanStatus::Pending);
            step.kind = kind;
            localize_fallback_plan_step(&mut step, task, cjk);
            crate::runtime::run_controller::RunController::default().enrich_step(
                step,
                task,
                runtime_decision,
            )
        })
        .collect()
}

fn localize_fallback_plan_step(step: &mut TaskPlanStep, task: &crate::TaskCompilation, cjk: bool) {
    if !cjk {
        return;
    }
    step.target_refs = vec!["本次请求涉及的工作区".to_owned()];
    match step.kind {
        TaskPlanStepKind::Clarify => {
            step.expected_effects = vec!["补齐继续执行所需的目标或验收条件".to_owned()];
            step.done_when = vec!["缺失信息已明确".to_owned()];
        }
        TaskPlanStepKind::Inspect => {
            step.expected_effects = vec!["已读取与请求相关的最小上下文".to_owned()];
            step.done_when = vec!["运行具备继续执行所需上下文".to_owned()];
        }
        TaskPlanStepKind::Modify => {
            step.expected_effects = vec![match task.primary_goal {
                PrimaryGoal::Modify => "按请求完成工作区变更".to_owned(),
                _ => "完成当前步骤要求的工作区操作".to_owned(),
            }];
            step.done_when = vec!["变更已写入并可验证".to_owned()];
        }
        TaskPlanStepKind::Plan => {
            step.expected_effects = vec!["形成可审计的执行路径".to_owned()];
            step.done_when = vec!["能力路径和阻塞条件已说明".to_owned()];
        }
        TaskPlanStepKind::Command | TaskPlanStepKind::Verify => {
            step.expected_effects = vec!["记录验证证据".to_owned()];
            step.done_when = vec!["验证结果已捕获".to_owned()];
        }
        TaskPlanStepKind::Report => {
            step.expected_effects = vec!["准备面向用户的最终结论".to_owned()];
            step.done_when = vec!["结果和剩余阻塞已说明".to_owned()];
        }
        TaskPlanStepKind::Other => {}
    }
}

fn document_plan_summary(user_request: &str, task: &crate::TaskCompilation) -> String {
    let topic = document_topic_label(user_request);
    let format_label = document_format_label(user_request, task);
    if contains_cjk(user_request) {
        format!("生成可编辑的 {format_label} 文档，围绕{topic}完成结构规划、正文撰写、格式检查和交付验证。")
    } else {
        format!(
            "Create an editable {format_label} document for {topic}, covering structure, drafting, formatting, and delivery verification."
        )
    }
}

fn document_plan_steps(
    user_request: &str,
    task: &crate::TaskCompilation,
    runtime_decision: &crate::RuntimeDecision,
) -> Vec<TaskPlanStep> {
    document_plan_step_specs(user_request, task)
        .into_iter()
        .enumerate()
        .map(|(index, spec)| {
            let mut step = TaskPlanStep::new(index as u64 + 1, spec.title, TaskPlanStatus::Pending);
            step.kind = spec.kind;
            step.risk = spec.risk;
            step.target_refs = vec![task.target.description.clone()];
            step.expected_effects = spec.expected_effects;
            step.done_when = spec.done_when;
            step.checkpoint_policy = spec.checkpoint_policy;
            crate::runtime::run_controller::RunController::default().enrich_step(
                step,
                task,
                runtime_decision,
            )
        })
        .collect()
}

fn document_plan_step_specs(
    user_request: &str,
    task: &crate::TaskCompilation,
) -> Vec<DocumentPlanStepSpec> {
    let topic = document_topic_label(user_request);
    let format_label = document_format_label(user_request, task);
    let needs_clarification = !task.missing_context.is_empty()
        || task.next_action.kind == crate::NextActionKind::AskClarification;
    let cjk = contains_cjk(user_request);
    if plan_deliverable_kind(user_request, task) == Some(PlanDeliverableKind::Presentation) && cjk {
        return cjk_presentation_plan_step_specs(&topic, format_label, needs_clarification);
    }
    if plan_deliverable_kind(user_request, task) == Some(PlanDeliverableKind::Presentation) {
        if contains_cjk(user_request) {
            let first = if needs_clarification {
                format!("补充{format_label}演示文稿的受众、页数和重点")
            } else {
                format!("确认{format_label}演示文稿的受众、页数和重点")
            };
            return vec![
                document_step(
                    first,
                    TaskPlanStepKind::Clarify,
                    TaskPlanStepRisk::Low,
                    "记录可执行的演示内容偏好",
                    "受众、页数和重点已明确",
                    TaskPlanCheckpointPolicy::NotNeeded,
                ),
                document_step(
                    format!("梳理{topic}的资料、参考口径和内容边界"),
                    TaskPlanStepKind::Inspect,
                    TaskPlanStepRisk::Low,
                    "收集生成演示所需的上下文",
                    "已获得足够资料来确定页面内容和结构",
                    TaskPlanCheckpointPolicy::NotNeeded,
                ),
                document_step(
                    format!("设计{topic}的页面结构、章节顺序和视觉重点"),
                    TaskPlanStepKind::Plan,
                    TaskPlanStepRisk::Medium,
                    "形成可审计的页面大纲和视觉策略",
                    "页面顺序、每页重点和版式方向已确定",
                    TaskPlanCheckpointPolicy::Optional,
                ),
                document_step(
                    format!("撰写可编辑的 {format_label} 页面文案和讲述逻辑"),
                    TaskPlanStepKind::Modify,
                    TaskPlanStepRisk::High,
                    "生成演示文稿正文内容",
                    "每页标题、要点和叙事逻辑已完成",
                    TaskPlanCheckpointPolicy::RequiredBefore,
                ),
                document_step(
                    format!("排版并生成可编辑的 {format_label} 文件"),
                    TaskPlanStepKind::Modify,
                    TaskPlanStepRisk::High,
                    "创建或更新可交付文件",
                    "文件已按目标格式生成并可编辑",
                    TaskPlanCheckpointPolicy::RequiredBefore,
                ),
                document_step(
                    "检查版式一致性、内容完整性和交付文件".to_owned(),
                    TaskPlanStepKind::Verify,
                    TaskPlanStepRisk::Medium,
                    "记录交付验证证据",
                    "已检查页面完整性、格式一致性和文件可编辑性",
                    TaskPlanCheckpointPolicy::Optional,
                ),
            ];
        }
        let first = if needs_clarification {
            format!("Clarify the {format_label} deck audience, slide count, and emphasis")
        } else {
            format!("Confirm the {format_label} deck audience, slide count, and emphasis")
        };
        return vec![
            document_step(
                first,
                TaskPlanStepKind::Clarify,
                TaskPlanStepRisk::Low,
                "presentation content preferences recorded",
                "audience, slide count, and emphasis are clear",
                TaskPlanCheckpointPolicy::NotNeeded,
            ),
            document_step(
                format!("Review source material and content boundaries for {topic}"),
                TaskPlanStepKind::Inspect,
                TaskPlanStepRisk::Low,
                "presentation context collected",
                "enough source context is available for slide structure",
                TaskPlanCheckpointPolicy::NotNeeded,
            ),
            document_step(
                format!(
                    "Design the slide structure, section order, and visual emphasis for {topic}"
                ),
                TaskPlanStepKind::Plan,
                TaskPlanStepRisk::Medium,
                "auditable deck outline created",
                "slide order, key point per slide, and visual direction are defined",
                TaskPlanCheckpointPolicy::Optional,
            ),
            document_step(
                format!("Draft the editable {format_label} slide copy and narrative"),
                TaskPlanStepKind::Modify,
                TaskPlanStepRisk::High,
                "presentation content created",
                "slide titles, bullets, and narrative flow are drafted",
                TaskPlanCheckpointPolicy::RequiredBefore,
            ),
            document_step(
                format!("Format and generate the editable {format_label} file"),
                TaskPlanStepKind::Modify,
                TaskPlanStepRisk::High,
                "delivery file created or updated",
                "the delivery file exists and can be edited",
                TaskPlanCheckpointPolicy::RequiredBefore,
            ),
            document_step(
                "Review layout consistency, completeness, and delivery file".to_owned(),
                TaskPlanStepKind::Verify,
                TaskPlanStepRisk::Medium,
                "delivery verification recorded",
                "layout, completeness, and file editability are checked",
                TaskPlanCheckpointPolicy::Optional,
            ),
        ];
    }

    if cjk {
        return cjk_document_plan_step_specs(&topic, format_label, needs_clarification);
    }

    if contains_cjk(user_request) {
        let first = if needs_clarification {
            format!("补充{format_label}文档的受众、范围和用途")
        } else {
            format!("确认{format_label}文档的受众、范围和用途")
        };
        return vec![
            document_step(
                first,
                TaskPlanStepKind::Clarify,
                TaskPlanStepRisk::Low,
                "记录可执行的文档内容偏好",
                "受众、范围和用途已明确",
                TaskPlanCheckpointPolicy::NotNeeded,
            ),
            document_step(
                format!("梳理{topic}的资料来源、章节边界和写作口径"),
                TaskPlanStepKind::Inspect,
                TaskPlanStepRisk::Low,
                "收集文档正文所需上下文",
                "已获得足够资料来确定章节和内容范围",
                TaskPlanCheckpointPolicy::NotNeeded,
            ),
            document_step(
                format!("设计{topic}的章节结构、重点内容和检查清单"),
                TaskPlanStepKind::Plan,
                TaskPlanStepRisk::Medium,
                "形成文档大纲和验收清单",
                "章节、关键要点和交付检查项已确定",
                TaskPlanCheckpointPolicy::Optional,
            ),
            document_step(
                format!("撰写可编辑的 {format_label} 正文内容"),
                TaskPlanStepKind::Modify,
                TaskPlanStepRisk::High,
                "生成文档正文",
                "正文覆盖计划章节和重点内容",
                TaskPlanCheckpointPolicy::RequiredBefore,
            ),
            document_step(
                format!("排版并生成可编辑的 {format_label} 文档"),
                TaskPlanStepKind::Modify,
                TaskPlanStepRisk::High,
                "创建或更新可交付文档文件",
                "文件已按目标格式生成并可编辑",
                TaskPlanCheckpointPolicy::RequiredBefore,
            ),
            document_step(
                "检查格式、内容完整性和交付文档".to_owned(),
                TaskPlanStepKind::Verify,
                TaskPlanStepRisk::Medium,
                "记录交付验证证据",
                "已检查格式、内容完整性和文件可编辑性",
                TaskPlanCheckpointPolicy::Optional,
            ),
        ];
    }

    let first = if needs_clarification {
        format!("Clarify the {format_label} document audience, scope, and purpose")
    } else {
        format!("Confirm the {format_label} document audience, scope, and purpose")
    };
    vec![
        document_step(
            first,
            TaskPlanStepKind::Clarify,
            TaskPlanStepRisk::Low,
            "document content preferences recorded",
            "audience, scope, and purpose are clear",
            TaskPlanCheckpointPolicy::NotNeeded,
        ),
        document_step(
            format!("Review source material, section boundaries, and writing criteria for {topic}"),
            TaskPlanStepKind::Inspect,
            TaskPlanStepRisk::Low,
            "document context collected",
            "enough source context is available for the outline and draft",
            TaskPlanCheckpointPolicy::NotNeeded,
        ),
        document_step(
            format!("Outline the sections, key points, and acceptance checklist for {topic}"),
            TaskPlanStepKind::Plan,
            TaskPlanStepRisk::Medium,
            "document outline and checklist created",
            "sections, key points, and delivery checks are defined",
            TaskPlanCheckpointPolicy::Optional,
        ),
        document_step(
            format!("Draft the editable {format_label} document content"),
            TaskPlanStepKind::Modify,
            TaskPlanStepRisk::High,
            "document body created",
            "the body covers the planned sections and key points",
            TaskPlanCheckpointPolicy::RequiredBefore,
        ),
        document_step(
            format!("Format and generate the editable {format_label} document"),
            TaskPlanStepKind::Modify,
            TaskPlanStepRisk::High,
            "delivery document created or updated",
            "the delivery document exists and can be edited",
            TaskPlanCheckpointPolicy::RequiredBefore,
        ),
        document_step(
            "Review formatting, completeness, and delivery document".to_owned(),
            TaskPlanStepKind::Verify,
            TaskPlanStepRisk::Medium,
            "delivery verification recorded",
            "formatting, completeness, and file editability are checked",
            TaskPlanCheckpointPolicy::Optional,
        ),
    ]
}

fn cjk_presentation_plan_step_specs(
    topic: &str,
    format_label: &str,
    needs_clarification: bool,
) -> Vec<DocumentPlanStepSpec> {
    let first = if needs_clarification {
        format!("补充{format_label}演示文稿的受众、页数和重点")
    } else {
        format!("确认{format_label}演示文稿的受众、页数和重点")
    };
    vec![
        document_step(
            first,
            TaskPlanStepKind::Clarify,
            TaskPlanStepRisk::Low,
            "记录可执行的演示内容偏好",
            "受众、页数和重点已明确",
            TaskPlanCheckpointPolicy::NotNeeded,
        ),
        document_step(
            format!("梳理{topic}的资料来源、参考入口和内容边界"),
            TaskPlanStepKind::Inspect,
            TaskPlanStepRisk::Low,
            "收集生成演示所需的上下文",
            "已获得足够资料来确定页面内容和结构",
            TaskPlanCheckpointPolicy::NotNeeded,
        ),
        document_step(
            format!("设计{topic}的页面结构、章节顺序和视觉重点"),
            TaskPlanStepKind::Plan,
            TaskPlanStepRisk::Medium,
            "形成可审计的页面大纲和视觉策略",
            "页面顺序、每页重点和版式方向已确定",
            TaskPlanCheckpointPolicy::Optional,
        ),
        document_step(
            format!("撰写可编辑的 {format_label} 页面文案和讲述逻辑"),
            TaskPlanStepKind::Modify,
            TaskPlanStepRisk::High,
            "生成演示正文内容",
            "每页标题、要点和叙事逻辑已完成",
            TaskPlanCheckpointPolicy::RequiredBefore,
        ),
        document_step(
            format!("排版并生成可编辑的 {format_label} 文件"),
            TaskPlanStepKind::Modify,
            TaskPlanStepRisk::High,
            "创建或更新可交付文件",
            "交付文件已生成并可编辑",
            TaskPlanCheckpointPolicy::RequiredBefore,
        ),
        document_step(
            "检查版式一致性、内容完整性和交付文件".to_owned(),
            TaskPlanStepKind::Verify,
            TaskPlanStepRisk::Medium,
            "记录交付验证证据",
            "已检查页面完整性、格式一致性和文件可编辑性",
            TaskPlanCheckpointPolicy::Optional,
        ),
    ]
}

fn cjk_document_plan_step_specs(
    topic: &str,
    format_label: &str,
    needs_clarification: bool,
) -> Vec<DocumentPlanStepSpec> {
    let first = if needs_clarification {
        format!("补充{format_label}文档的受众、范围和用途")
    } else {
        format!("确认{format_label}文档的受众、范围和用途")
    };
    vec![
        document_step(
            first,
            TaskPlanStepKind::Clarify,
            TaskPlanStepRisk::Low,
            "记录可执行的文档内容偏好",
            "受众、范围和用途已明确",
            TaskPlanCheckpointPolicy::NotNeeded,
        ),
        document_step(
            format!("梳理{topic}的资料来源、章节边界和写作口径"),
            TaskPlanStepKind::Inspect,
            TaskPlanStepRisk::Low,
            "收集文档正文所需上下文",
            "已获得足够资料来确定章节和内容范围",
            TaskPlanCheckpointPolicy::NotNeeded,
        ),
        document_step(
            format!("设计{topic}的章节结构、重点内容和检查清单"),
            TaskPlanStepKind::Plan,
            TaskPlanStepRisk::Medium,
            "形成文档大纲和验收清单",
            "章节、关键要点和交付检查项已确定",
            TaskPlanCheckpointPolicy::Optional,
        ),
        document_step(
            format!("撰写可编辑的 {format_label} 正文内容"),
            TaskPlanStepKind::Modify,
            TaskPlanStepRisk::High,
            "生成文档正文",
            "正文覆盖计划章节和重点内容",
            TaskPlanCheckpointPolicy::RequiredBefore,
        ),
        document_step(
            format!("排版并生成可编辑的 {format_label} 文档"),
            TaskPlanStepKind::Modify,
            TaskPlanStepRisk::High,
            "创建或更新可交付文档文件",
            "交付文档已生成并可编辑",
            TaskPlanCheckpointPolicy::RequiredBefore,
        ),
        document_step(
            "检查格式、内容完整性和交付文档".to_owned(),
            TaskPlanStepKind::Verify,
            TaskPlanStepRisk::Medium,
            "记录交付验证证据",
            "已检查格式、内容完整性和文件可编辑性",
            TaskPlanCheckpointPolicy::Optional,
        ),
    ]
}

fn document_step(
    title: String,
    kind: TaskPlanStepKind,
    risk: TaskPlanStepRisk,
    expected_effect: &str,
    done_when: &str,
    checkpoint_policy: TaskPlanCheckpointPolicy,
) -> DocumentPlanStepSpec {
    DocumentPlanStepSpec {
        title,
        kind,
        risk,
        expected_effects: vec![expected_effect.to_owned()],
        done_when: vec![done_when.to_owned()],
        checkpoint_policy,
    }
}

fn document_format_label(user_request: &str, task: &crate::TaskCompilation) -> &'static str {
    let text = user_request.to_ascii_lowercase();
    let target = task.target.description.to_ascii_lowercase();
    if contains_any(
        &text,
        &[
            "ppt",
            "pptx",
            "powerpoint",
            "slide deck",
            "slides",
            "presentation",
        ],
    ) || target.contains("presentation")
    {
        "PowerPoint"
    } else if contains_any(&text, &["word", "docx", ".docx"]) || target.contains("document") {
        "Word"
    } else {
        "document"
    }
}

fn document_topic_label(user_request: &str) -> String {
    let request = user_request.trim();
    let lowered = request.to_ascii_lowercase();
    let markers = [
        "主要内容是",
        "内容是",
        "主题是",
        "关于",
        "针对",
        "about ",
        "regarding ",
        "for ",
    ];
    let mut topic = request;
    for marker in markers {
        let search = marker.to_ascii_lowercase();
        if let Some(index) = lowered.find(&search) {
            let start = index + marker.len();
            topic = request[start..].trim();
            break;
        }
    }
    let topic = topic
        .trim_matches(|ch: char| {
            ch.is_whitespace() || matches!(ch, ':' | '：' | ',' | '，' | '.' | '。' | ';' | '；')
        })
        .strip_prefix("针对")
        .unwrap_or(topic)
        .trim();
    if topic.is_empty() {
        "the requested content".to_owned()
    } else {
        truncate_chars(topic, 90)
    }
}

fn contains_cjk(value: &str) -> bool {
    value.chars().any(|ch| {
        let code = ch as u32;
        (0x4E00..=0x9FFF).contains(&code)
            || (0x3400..=0x4DBF).contains(&code)
            || (0xF900..=0xFAFF).contains(&code)
    })
}

fn plan_deliverable_kind(
    user_request: &str,
    task: &crate::TaskCompilation,
) -> Option<PlanDeliverableKind> {
    if task.primary_goal != PrimaryGoal::Modify
        || task.target.kind != crate::TaskTargetKind::Document
    {
        return None;
    }
    let text = user_request.to_ascii_lowercase();
    let target = task.target.description.to_ascii_lowercase();
    if target.contains("presentation")
        || contains_any(
            &text,
            &[
                "ppt",
                "pptx",
                "powerpoint",
                "slide deck",
                "slides",
                "presentation",
                "slide",
            ],
        )
    {
        Some(PlanDeliverableKind::Presentation)
    } else {
        Some(PlanDeliverableKind::Document)
    }
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut output = text.chars().take(max_chars).collect::<String>();
    output.push_str("\n... truncated ...");
    output
}

pub(crate) fn parse_task_plan_model_output(text: &str) -> Option<TaskPlanModelOutput> {
    let value = serde_json::from_str::<Value>(text.trim())
        .ok()
        .or_else(|| extract_json_object(text).and_then(|json| serde_json::from_str(&json).ok()));
    if let Some(value) = value {
        return parse_task_plan_json_output(value);
    }
    parse_task_plan_text_output(text)
}

pub(crate) fn task_plan_model_output_matches_request_language(
    user_request: &str,
    output: &TaskPlanModelOutput,
) -> bool {
    if !contains_cjk(user_request) {
        return true;
    }
    task_plan_core_user_visible_fields(output)
        .into_iter()
        .all(contains_cjk)
}

fn task_plan_core_user_visible_fields(output: &TaskPlanModelOutput) -> Vec<&str> {
    let mut fields = Vec::new();
    if let Some(goal) = output
        .goal
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        fields.push(goal);
    }
    if !output.summary.trim().is_empty() {
        fields.push(output.summary.as_str());
    }
    fields.extend(
        output
            .steps
            .iter()
            .map(|step| step.title.as_str())
            .filter(|title| !title.trim().is_empty()),
    );
    fields
}

pub(crate) fn task_plan_context(plan: &TaskPlan) -> String {
    let mut lines = vec![format!(
        "Current task plan for this session. Mode: {:?}. Status: {:?}. Goal: {}",
        plan.mode, plan.status, plan.goal
    )];
    if plan.approval_required {
        lines.push(
            "Approval is required before executing write, command, or mutation steps.".to_owned(),
        );
    }
    for step in &plan.steps {
        lines.push(format!("{}. {:?}: {}", step.id, step.status, step.title));
    }
    lines.join("\n")
}

pub(crate) fn task_plan_is_current(plan: &TaskPlan) -> bool {
    !matches!(
        plan.status,
        TaskPlanLifecycleStatus::Done
            | TaskPlanLifecycleStatus::Rejected
            | TaskPlanLifecycleStatus::Cancelled
            | TaskPlanLifecycleStatus::Superseded
            | TaskPlanLifecycleStatus::Failed
    )
}

pub(crate) fn task_plan_is_current_for_run(plan: &TaskPlan, run_id: &RunId) -> bool {
    task_plan_is_current(plan)
        && plan
            .run_id
            .as_ref()
            .is_some_and(|plan_run_id| plan_run_id == run_id)
}

pub(crate) fn executable_plan_for_run<'a>(
    session: &'a opend_protocol::Session,
    run_id: &RunId,
) -> Option<&'a TaskPlan> {
    let plan = session.plan.as_ref()?;
    if !matches!(
        plan.status,
        TaskPlanLifecycleStatus::Approved | TaskPlanLifecycleStatus::Running
    ) {
        return None;
    }
    plan.run_id
        .as_ref()
        .is_some_and(|plan_run_id| plan_run_id == run_id)
        .then_some(plan)
}

pub(crate) fn messages_with_plan_step_context(
    messages: &[Message],
    context: Option<&crate::runtime::run_controller::CurrentPlanStepContext>,
    controller: &crate::runtime::run_controller::RunController,
) -> Vec<Message> {
    let mut round_messages = messages.to_vec();
    if let Some(context) = context {
        round_messages.push(Message {
            role: MessageRole::System,
            content: Some(controller.step_instruction(context)),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        });
    }
    round_messages
}

pub(crate) fn clarification_for_plan_step(
    context: &crate::runtime::run_controller::CurrentPlanStepContext,
    question_override: Option<&str>,
) -> TaskPlanClarification {
    let text = plan_step_context_text(context);
    let cjk = contains_clarification_cjk(&text);
    let question = question_override
        .map(str::trim)
        .filter(|question| !question.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| context.title.clone())
        .chars()
        .take(500)
        .collect::<String>();
    TaskPlanClarification {
        id: ClarificationId::new(),
        kind: TaskPlanClarificationKind::Clarification,
        submit_mode: TaskPlanClarificationSubmitMode::AllRequired,
        question: question.clone(),
        options: Vec::new(),
        allow_free_text: true,
        items: generic_clarification_items(&question, cjk),
    }
}

pub(crate) fn plan_step_clarification_is_usable(clarification: &TaskPlanClarification) -> bool {
    !contains_system_delivery_detail(&clarification.question)
        && (2..=4).contains(&clarification.items.len())
        && clarification.items.iter().all(|item| {
            !item.question.trim().is_empty()
                && item.options.len() >= 2
                && !contains_system_delivery_detail(&item.question)
                && item.options.iter().all(|option| {
                    !option.label.trim().is_empty()
                        && !option.response_text.trim().is_empty()
                        && !contains_system_delivery_detail(&option.label)
                        && !contains_system_delivery_detail(&option.response_text)
                })
        })
}

fn plan_step_context_text(
    context: &crate::runtime::run_controller::CurrentPlanStepContext,
) -> String {
    let mut parts = vec![context.plan_goal.clone(), context.title.clone()];
    parts.push(context.target_refs.join("; "));
    parts.push(context.expected_effects.join("; "));
    parts.push(context.done_when.join("; "));
    parts.join("\n")
}

fn generic_clarification_items(question: &str, cjk: bool) -> Vec<TaskPlanClarificationItem> {
    let options = if cjk {
        vec![
            clarification_option(
                "沿用计划默认值",
                "请基于已批准计划和已有上下文，按最安全的执行假设处理这一项。",
            ),
            clarification_option("我来补充", "我会补充这个澄清项的具体执行要求。"),
        ]
    } else {
        vec![
            clarification_option(
                "Use plan defaults",
                "Use the approved plan and the safest available execution assumptions for this item.",
            ),
            clarification_option(
                "I'll specify",
                "I will provide the specific execution requirement for this item.",
            ),
        ]
    };
    vec![clarification_item("details", question, options)]
}

fn clarification_item(
    id: &str,
    question: impl Into<String>,
    options: Vec<TaskPlanClarificationOption>,
) -> TaskPlanClarificationItem {
    TaskPlanClarificationItem {
        id: ClarificationItemId::from(id.to_owned()),
        question: question.into(),
        options,
        allow_free_text: true,
        required: true,
        default_response: None,
    }
}

fn clarification_option(
    label: impl Into<String>,
    response_text: impl Into<String>,
) -> TaskPlanClarificationOption {
    TaskPlanClarificationOption {
        label: label.into(),
        response_text: response_text.into(),
    }
}

pub(crate) fn contains_system_delivery_detail(value: &str) -> bool {
    let lowered = value.to_ascii_lowercase();
    [
        "output path",
        "delivery path",
        "file path",
        "save path",
        "where to save",
        "editable format",
        "editable file format",
        "file format",
    ]
    .iter()
    .any(|needle| lowered.contains(needle))
        || [
            "输出路径",
            "交付路径",
            "保存路径",
            "文件路径",
            "存放位置",
            "可编辑格式",
            "编辑格式",
            "文件格式",
        ]
        .iter()
        .any(|needle| value.contains(needle))
}

fn contains_clarification_cjk(value: &str) -> bool {
    value.chars().any(|ch| {
        ('\u{4e00}'..='\u{9fff}').contains(&ch) || ('\u{3400}'..='\u{4dbf}').contains(&ch)
    })
}

fn parse_task_plan_json_output(value: Value) -> Option<TaskPlanModelOutput> {
    let goal = value
        .get("goal")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|goal| !goal.is_empty())
        .map(|goal| goal.chars().take(280).collect::<String>());
    let summary = value
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|summary| !summary.is_empty())
        .unwrap_or("Plan the requested work before execution.")
        .chars()
        .take(240)
        .collect::<String>();
    let steps = value
        .get("steps")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(parse_task_plan_model_step_json)
        .take(8)
        .collect::<Vec<_>>();
    if steps.is_empty() {
        None
    } else {
        Some(TaskPlanModelOutput {
            goal,
            summary,
            steps,
        })
    }
}

fn parse_task_plan_model_step_json(value: &Value) -> Option<TaskPlanModelStepOutput> {
    if let Some(title) = value
        .as_str()
        .map(str::trim)
        .filter(|title| !title.is_empty())
    {
        return Some(TaskPlanModelStepOutput {
            title: title.chars().take(140).collect(),
            kind: None,
            risk: None,
            target_refs: Vec::new(),
            allowed_tool_groups: Vec::new(),
            forbidden_tool_groups: Vec::new(),
            allowed_capability_tags: Vec::new(),
            forbidden_capability_tags: Vec::new(),
            expected_effects: Vec::new(),
            checkpoint_policy: None,
            done_when: Vec::new(),
        });
    }
    let object = value.as_object()?;
    let title = object
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())?;
    Some(TaskPlanModelStepOutput {
        title: title.chars().take(140).collect(),
        kind: object
            .get("kind")
            .and_then(Value::as_str)
            .and_then(parse_task_plan_step_kind),
        risk: object
            .get("risk")
            .and_then(Value::as_str)
            .and_then(parse_task_plan_step_risk),
        target_refs: parse_string_list(object.get("target_refs"), 8, 160),
        allowed_tool_groups: parse_string_list(object.get("allowed_tool_groups"), 8, 80),
        forbidden_tool_groups: parse_string_list(object.get("forbidden_tool_groups"), 8, 80),
        allowed_capability_tags: parse_string_list(object.get("allowed_capability_tags"), 8, 80),
        forbidden_capability_tags: parse_string_list(
            object.get("forbidden_capability_tags"),
            8,
            80,
        ),
        expected_effects: parse_string_list(object.get("expected_effects"), 8, 160),
        checkpoint_policy: object
            .get("checkpoint_policy")
            .and_then(Value::as_str)
            .and_then(parse_task_plan_checkpoint_policy),
        done_when: parse_string_list(object.get("done_when"), 8, 160),
    })
}

fn parse_task_plan_step_kind(value: &str) -> Option<TaskPlanStepKind> {
    match value.trim().to_ascii_lowercase().as_str() {
        "clarify" => Some(TaskPlanStepKind::Clarify),
        "inspect" => Some(TaskPlanStepKind::Inspect),
        "plan" => Some(TaskPlanStepKind::Plan),
        "modify" => Some(TaskPlanStepKind::Modify),
        "command" => Some(TaskPlanStepKind::Command),
        "verify" => Some(TaskPlanStepKind::Verify),
        "report" => Some(TaskPlanStepKind::Report),
        "other" => Some(TaskPlanStepKind::Other),
        _ => None,
    }
}

fn parse_task_plan_step_risk(value: &str) -> Option<TaskPlanStepRisk> {
    match value.trim().to_ascii_lowercase().as_str() {
        "low" => Some(TaskPlanStepRisk::Low),
        "medium" => Some(TaskPlanStepRisk::Medium),
        "high" => Some(TaskPlanStepRisk::High),
        "unknown" => Some(TaskPlanStepRisk::Unknown),
        _ => None,
    }
}

fn parse_task_plan_checkpoint_policy(value: &str) -> Option<TaskPlanCheckpointPolicy> {
    match value.trim().to_ascii_lowercase().as_str() {
        "inherit" => Some(TaskPlanCheckpointPolicy::Inherit),
        "required_before" => Some(TaskPlanCheckpointPolicy::RequiredBefore),
        "optional" => Some(TaskPlanCheckpointPolicy::Optional),
        "not_needed" => Some(TaskPlanCheckpointPolicy::NotNeeded),
        _ => None,
    }
}

fn parse_string_list(value: Option<&Value>, limit: usize, max_chars: usize) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .take(limit)
                .map(|item| item.chars().take(max_chars).collect())
                .collect()
        })
        .unwrap_or_default()
}

fn parse_task_plan_text_output(text: &str) -> Option<TaskPlanModelOutput> {
    let mut summary_parts = Vec::new();
    let mut steps = Vec::new();
    for raw_line in text.lines() {
        let line = normalize_plan_text_line(raw_line);
        if line.is_empty() || is_plan_text_heading(&line) {
            continue;
        }
        if let Some(step) = strip_plan_step_marker(&line) {
            let step = clean_plan_text(&step);
            if !step.is_empty() {
                steps.push(step.chars().take(140).collect::<String>());
            }
            continue;
        }
        if steps.is_empty() {
            let summary = strip_plan_summary_marker(&line);
            let summary = clean_plan_text(&summary);
            if !summary.is_empty() {
                summary_parts.push(summary);
            }
        }
    }
    if steps.is_empty() {
        return None;
    }
    let summary = if summary_parts.is_empty() {
        "Plan the requested work before execution.".to_owned()
    } else {
        summary_parts
            .join(" ")
            .chars()
            .take(240)
            .collect::<String>()
    };
    Some(TaskPlanModelOutput {
        goal: None,
        summary,
        steps: steps
            .into_iter()
            .take(6)
            .map(|title| TaskPlanModelStepOutput {
                title,
                kind: None,
                risk: None,
                target_refs: Vec::new(),
                allowed_tool_groups: Vec::new(),
                forbidden_tool_groups: Vec::new(),
                allowed_capability_tags: Vec::new(),
                forbidden_capability_tags: Vec::new(),
                expected_effects: Vec::new(),
                checkpoint_policy: None,
                done_when: Vec::new(),
            })
            .collect(),
    })
}

fn normalize_plan_text_line(line: &str) -> String {
    line.trim()
        .trim_matches('`')
        .trim_matches('*')
        .trim()
        .to_owned()
}

fn is_plan_text_heading(line: &str) -> bool {
    let normalized = line.trim().trim_end_matches(':').trim();
    matches!(
        normalized.to_ascii_lowercase().as_str(),
        "json" | "steps" | "step" | "plan" | "execution plan"
    )
}

fn strip_plan_summary_marker(line: &str) -> String {
    for marker in ["summary:", "summary"] {
        if line
            .to_ascii_lowercase()
            .starts_with(&marker.to_ascii_lowercase())
        {
            return line[marker.len()..].trim().to_owned();
        }
    }
    line.to_owned()
}

fn strip_plan_step_marker(line: &str) -> Option<String> {
    let line = line.trim();
    for marker in ["- ", "* "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return Some(rest.trim().to_owned());
        }
    }
    if let Some(rest) = line.strip_prefix("Step ") {
        return strip_after_step_separator(rest);
    }
    if let Some(rest) = line.strip_prefix("step ") {
        return strip_after_step_separator(rest);
    }
    let digit_count = line.chars().take_while(|ch| ch.is_ascii_digit()).count();
    if digit_count > 0 {
        let rest = &line[digit_count..];
        if let Some(separator) = rest.chars().next() {
            if matches!(separator, '.' | ')' | ':') {
                return Some(rest[separator.len_utf8()..].trim().to_owned());
            }
        }
    }
    None
}

fn strip_after_step_separator(text: &str) -> Option<String> {
    let trimmed = text.trim_start();
    let split_index = trimmed
        .char_indices()
        .find_map(|(index, ch)| matches!(ch, '.' | ')' | ':').then_some(index))?;
    Some(
        trimmed[split_index + trimmed[split_index..].chars().next()?.len_utf8()..]
            .trim()
            .to_owned(),
    )
}

fn clean_plan_text(text: &str) -> String {
    text.trim()
        .trim_matches('-')
        .trim_matches('*')
        .trim()
        .to_owned()
}

pub(crate) fn extract_json_object(text: &str) -> Option<String> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    (start <= end).then(|| text[start..=end].to_owned())
}

pub(crate) fn parse_task_clarification_model_output(
    text: &str,
) -> Option<TaskClarificationModelOutput> {
    let value = serde_json::from_str::<Value>(text.trim())
        .ok()
        .or_else(|| extract_json_object(text).and_then(|json| serde_json::from_str(&json).ok()))?;
    let question = value
        .get("question")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|question| !question.is_empty())?
        .chars()
        .take(240)
        .collect::<String>();
    let options = value
        .get("options")
        .and_then(Value::as_array)
        .map(|options| {
            options
                .iter()
                .filter_map(parse_task_clarification_option_json)
                .take(3)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(parse_task_clarification_item_json)
                .take(8)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if options.is_empty() && items.is_empty() {
        None
    } else {
        Some(TaskClarificationModelOutput {
            kind: task_clarification_kind_from_value(value.get("kind")),
            submit_mode: task_clarification_submit_mode_from_value(value.get("submit_mode")),
            question,
            options,
            items,
        })
    }
}

pub(crate) fn task_clarification_from_model_output(
    output: TaskClarificationModelOutput,
) -> TaskPlanClarification {
    let items = if output.items.is_empty() {
        vec![TaskPlanClarificationItem {
            id: ClarificationItemId::new(),
            question: output.question.clone(),
            options: output.options.clone(),
            allow_free_text: true,
            required: true,
            default_response: None,
        }]
    } else {
        output.items
    };
    TaskPlanClarification {
        id: ClarificationId::new(),
        kind: output.kind,
        submit_mode: output.submit_mode,
        question: output.question,
        options: output.options,
        allow_free_text: true,
        items,
    }
}

pub(crate) fn task_plan_model_request(
    user_request: &str,
    planning_context: Option<&str>,
    task: &crate::TaskCompilation,
    runtime_decision: &crate::RuntimeDecision,
) -> ModelRequest {
    let planning_context = planning_context
        .map(str::trim)
        .filter(|context| !context.is_empty())
        .map(|context| {
            format!("\nPending-plan conversation context for resolving references:\n{context}\n")
        })
        .unwrap_or_default();
    let runtime_tool_policy = runtime_tool_policy_guidance(runtime_decision);
    let prompt = format!(
        concat!(
            "You are OpenD's planning assistant. Return exactly one JSON object and no markdown. ",
            "Create a concrete execution plan for the user request before any work starts. ",
            "Do not answer the request, do not claim work is complete, and do not call tools. ",
            "The latest user message is the new request for this turn. ",
            "If conversation context is provided, use it only to resolve references and changed requirements. ",
            "Later user messages are authoritative when they refine or replace earlier details. ",
            "Return a clean user-visible goal that restates the latest resolved intent, not the source log. ",
            "The plan must show that you understood the requirement, current environment, deliverable, execution boundary, and verification path. ",
            "Make the steps specific to the requested deliverable. ",
            "Return 5 to 8 steps for non-trivial work, with each step carrying a concrete target, expected effect, allowed tool groups, and observable completion condition. ",
            "Avoid generic steps such as collect context, prepare answer, or validate path unless they name the concrete target. ",
            "Do not include user clarification, user confirmation, or preference-collection steps in an approval plan. ",
            "If the request lacks critical information, ask clarification before planning; otherwise record safe assumptions in the summary and continue with executable inspect/plan/modify/verify steps. ",
            "Write every user-visible value in the user's own wording and language style; preserve mixed-language terms exactly when they matter. ",
            "For document tasks, include research/outline/drafting/review steps as appropriate. ",
            "For code tasks, include inspect/change/verify steps as appropriate.\n",
            "Latest user message: {user_request}\n",
            "{planning_context}",
            "Primary goal: {primary_goal:?}\n",
            "Target: {target}\n",
            "Next action: {next_action}\n",
            "Runtime reasons: {reasons}\n",
            "{runtime_tool_policy}",
            "Schema: {{\"goal\":\"one clean revised user-visible goal\",",
            "\"summary\":\"one concise sentence\",",
            "\"steps\":[{{\"title\":\"short imperative step title\",",
            "\"kind\":\"clarify|inspect|plan|modify|command|verify|report|other\",",
            "\"risk\":\"low|medium|high|unknown\",",
            "\"target_refs\":[\"optional concrete file/module/area\"],",
            "\"allowed_tool_groups\":[\"file_read|search|file_write|command|git|plugin\"],",
            "\"forbidden_tool_groups\":[\"optional groups\"],",
            "\"allowed_capability_tags\":[\"project.read|project.write|command.execute|web.search|search.local|web.fetch|web.fetch.browser|document.read|data.refine|plugin.call\"],",
            "\"forbidden_capability_tags\":[\"optional capability tags\"],",
            "\"expected_effects\":[\"auditable expected effect\"],",
            "\"checkpoint_policy\":\"inherit|required_before|optional|not_needed\",",
            "\"done_when\":[\"observable completion condition\"]}}]}}"
        ),
        user_request = user_request,
        planning_context = planning_context,
        primary_goal = task.primary_goal,
        target = task.target.description,
        next_action = task.next_action.description,
        reasons = runtime_decision.reasons.join("; "),
        runtime_tool_policy = runtime_tool_policy,
    );
    ModelRequest {
        messages: vec![Message {
            role: MessageRole::User,
            content: Some(prompt),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }],
        tools: Vec::new(),
        temperature: Some(0.2),
        max_tokens: Some(2200),
        tool_choice: ToolChoice::Auto,
    }
}

pub(crate) fn task_clarification_model_request(
    user_request: &str,
    planning_context: Option<&str>,
    task: &crate::TaskCompilation,
    runtime_decision: &crate::RuntimeDecision,
) -> ModelRequest {
    let planning_context = planning_context
        .map(str::trim)
        .filter(|context| !context.is_empty())
        .map(|context| {
            format!("\nPending-plan conversation context for resolving references:\n{context}\n")
        })
        .unwrap_or_default();
    let missing_context = task
        .missing_context
        .iter()
        .map(|item| item.description.as_str())
        .collect::<Vec<_>>()
        .join("; ");
    let runtime_tool_policy = runtime_tool_policy_guidance(runtime_decision);
    let prompt = format!(
        concat!(
            "You are OpenD's planning clarification assistant. Return exactly one JSON object and no markdown. ",
            "Ask one narrow clarification question before planning. ",
            "Do not answer the request, do not claim work is complete, and do not call tools. ",
            "The latest user message is the new request for this turn. ",
            "If conversation context is provided, use it only to resolve references and changed requirements. ",
            "Write every user-visible value in the user's own wording and language style; preserve mixed-language terms exactly when they matter. ",
            "Options must be short, mutually exclusive actions the user can click. ",
            "Each response_text must be a complete message that can be sent back as the next user turn and cause a fresh plan. ",
            "Latest user message: {user_request}\n",
            "{planning_context}",
            "Primary goal: {primary_goal:?}\n",
            "Target: {target}\n",
            "Next action: {next_action}\n",
            "Missing context: {missing_context}\n",
            "Runtime reasons: {reasons}\n",
            "{runtime_tool_policy}",
            "Schema: {{\"kind\":\"clarification|confirmation|choice|review\",",
            "\"submit_mode\":\"all_required|any_one|optional\",",
            "\"question\":\"one concise fallback question\",",
            "\"options\":[{{\"label\":\"short label\",\"response_text\":\"full user response\"}}],",
            "\"items\":[{{\"id\":\"stable-slug\",",
            "\"question\":\"one concise question\",",
            "\"options\":[{{\"label\":\"short label\",\"response_text\":\"full user response\"}}],",
            "\"allow_free_text\":true,\"required\":true,\"default_response\":null}}],",
            "\"allow_free_text\":true}}"
        ),
        user_request = user_request,
        planning_context = planning_context,
        primary_goal = task.primary_goal,
        target = task.target.description,
        next_action = task.next_action.description,
        missing_context = missing_context,
        reasons = runtime_decision.reasons.join("; "),
        runtime_tool_policy = runtime_tool_policy,
    );
    ModelRequest {
        messages: vec![Message {
            role: MessageRole::User,
            content: Some(prompt),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }],
        tools: Vec::new(),
        temperature: Some(0.2),
        max_tokens: Some(500),
        tool_choice: ToolChoice::Auto,
    }
}

fn runtime_tool_policy_guidance(runtime_decision: &crate::RuntimeDecision) -> String {
    let hidden_broad_web_tools = runtime_decision
        .tool_exposure
        .hidden_tools
        .iter()
        .filter(|tool| tool.reason == crate::HiddenToolReason::BroadWebSearchUnavailable)
        .map(|tool| tool.name.as_str())
        .collect::<Vec<_>>();
    if hidden_broad_web_tools.is_empty() {
        return String::new();
    }
    format!(
        "\nRuntime tool policy:\n\
         - Broad web search is unavailable because no ready general web search provider or self-hosted metasearch is configured. Hidden tools: {}.\n\
         - Do not plan broad web research as the evidence path or rely on web.search for provider-backed broad queries.\n\
         - If fresh broad web evidence is required, ask for a URL, local docs/workspace sources, or ask the user to enable/configure a provider.\n\
         - Direct URL fetch/open, browser fetch when exposed, local search, and project/document reads may still be used when applicable.\n",
        hidden_broad_web_tools.join(", ")
    )
}

pub(crate) fn plan_step_clarification_model_request(
    context: &crate::runtime::run_controller::CurrentPlanStepContext,
) -> ModelRequest {
    let targets = context.target_refs.join("; ");
    let expected_effects = context.expected_effects.join("; ");
    let done_when = context.done_when.join("; ");
    let prompt = format!(
        concat!(
            "You are OpenD's approved-plan clarification assistant. Return exactly one JSON object and no markdown. ",
            "The approved plan is paused on a Clarify step. Ask only for user intent or acceptance details that materially change execution. ",
            "Prefer 2 to 4 separate items instead of one combined question. ",
            "Every item must have one concise question, 2 or 3 mutually exclusive click options, allow_free_text=true, and required=true. ",
            "Do not ask for output path, delivery path, save path, file path, editable file format, or where to save unless the user explicitly asked to choose those. ",
            "The system will infer editable document formats and default delivery paths. ",
            "Write every user-visible value in the user's own language style from the plan goal and step wording. ",
            "Each response_text must be a complete answer that can be stored as the user's clarification. ",
            "Plan goal: {plan_goal}\n",
            "Current step: {step_title}\n",
            "Step kind: {step_kind:?}\n",
            "Targets: {targets}\n",
            "Expected effects: {expected_effects}\n",
            "Done when: {done_when}\n",
            "Schema: {{\"kind\":\"clarification|confirmation|choice|review\",",
            "\"submit_mode\":\"all_required|any_one|optional\",",
            "\"question\":\"short fallback heading\",",
            "\"options\":[{{\"label\":\"short label\",\"response_text\":\"full user response\"}}],",
            "\"items\":[{{\"id\":\"stable-slug\",",
            "\"question\":\"one concise question\",",
            "\"options\":[{{\"label\":\"short label\",\"response_text\":\"full user response\"}}],",
            "\"allow_free_text\":true,\"required\":true,\"default_response\":null}}],",
            "\"allow_free_text\":true}}"
        ),
        plan_goal = context.plan_goal.as_str(),
        step_title = context.title.as_str(),
        step_kind = context.kind,
        targets = targets,
        expected_effects = expected_effects,
        done_when = done_when,
    );
    ModelRequest {
        messages: vec![Message {
            role: MessageRole::User,
            content: Some(prompt),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        }],
        tools: Vec::new(),
        temperature: Some(0.2),
        max_tokens: Some(900),
        tool_choice: ToolChoice::Auto,
    }
}

fn parse_task_clarification_item_json(value: &Value) -> Option<TaskPlanClarificationItem> {
    let question = value
        .get("question")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|question| !question.is_empty())?
        .chars()
        .take(240)
        .collect::<String>();
    let options = value
        .get("options")
        .and_then(Value::as_array)
        .map(|options| {
            options
                .iter()
                .filter_map(parse_task_clarification_option_json)
                .take(3)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Some(TaskPlanClarificationItem {
        id: value
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(|id| ClarificationItemId::from(id.chars().take(80).collect::<String>()))
            .unwrap_or_default(),
        question,
        options,
        allow_free_text: value
            .get("allow_free_text")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        required: value
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        default_response: value
            .get("default_response")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|response| !response.is_empty())
            .map(|response| response.chars().take(240).collect()),
    })
}

fn parse_task_clarification_option_json(value: &Value) -> Option<TaskPlanClarificationOption> {
    let label = value
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|label| !label.is_empty())?;
    let response_text = value
        .get("response_text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|response| !response.is_empty())?;
    Some(TaskPlanClarificationOption {
        label: label.chars().take(60).collect(),
        response_text: response_text.chars().take(240).collect(),
    })
}

fn task_clarification_kind_from_value(value: Option<&Value>) -> TaskPlanClarificationKind {
    match value.and_then(Value::as_str).unwrap_or_default() {
        "confirmation" => TaskPlanClarificationKind::Confirmation,
        "choice" => TaskPlanClarificationKind::Choice,
        "review" => TaskPlanClarificationKind::Review,
        _ => TaskPlanClarificationKind::Clarification,
    }
}

fn task_clarification_submit_mode_from_value(
    value: Option<&Value>,
) -> TaskPlanClarificationSubmitMode {
    match value.and_then(Value::as_str).unwrap_or_default() {
        "any_one" => TaskPlanClarificationSubmitMode::AnyOne,
        "optional" => TaskPlanClarificationSubmitMode::Optional,
        _ => TaskPlanClarificationSubmitMode::AllRequired,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CapabilityGroup, CapabilityMap, CompletionDecision, DynamicToolPolicySnapshot,
        ExecutionGraphTriggerDecision, HiddenTool, HiddenToolReason, ProjectCapabilitySnapshot,
        StepRunnerTriggerDecision, ToolExposure,
    };

    fn sample_plan(run_id: &RunId) -> TaskPlan {
        TaskPlan {
            id: PlanId::from("plan-1"),
            run_id: Some(run_id.clone()),
            mode: RunMode::Plan,
            status: TaskPlanLifecycleStatus::AwaitingApproval,
            goal: "edit file".to_owned(),
            summary: Some("make a small change".to_owned()),
            steps: vec![TaskPlanStep::new(1, "Edit", TaskPlanStatus::Pending)],
            approval_required: true,
            parent_revision: None,
            revision_reason: None,
            requires_reapproval: false,
            replans: Vec::new(),
            approved_at: None,
            approved_by_user: false,
            approvals: Vec::new(),
            revision: 2,
            clarification: None,
            updated_at: Utc::now(),
        }
    }

    fn runtime_decision_with_hidden_broad_web_search(
        task: &crate::TaskCompilation,
    ) -> crate::RuntimeDecision {
        crate::RuntimeDecision {
            task: task.clone(),
            intent_contract: crate::compile_runtime_intent_contract(task, None),
            capability_map: CapabilityMap {
                groups: vec![CapabilityGroup::Answer],
                tools: Vec::new(),
                dynamic_tool_policy: DynamicToolPolicySnapshot {
                    registered: false,
                    enabled: false,
                    eligible_for_current_task: false,
                    generated_tools_load_mode: "manual".to_owned(),
                    allow_temporary_tools: true,
                    allow_persistent_tools: false,
                    require_validation_before_load: true,
                },
                project: ProjectCapabilitySnapshot {
                    root: None,
                    languages: Vec::new(),
                    unknowns: Vec::new(),
                },
                unknowns: Vec::new(),
            },
            tool_exposure: ToolExposure {
                tools: Vec::new(),
                hidden_tools: vec![HiddenTool {
                    name: "web_research".to_owned(),
                    reason: HiddenToolReason::BroadWebSearchUnavailable,
                }],
            },
            execution_graph: ExecutionGraphTriggerDecision {
                should_enter: false,
                reasons: Vec::new(),
            },
            code_step: StepRunnerTriggerDecision {
                should_enter: false,
                reasons: Vec::new(),
            },
            completion: CompletionDecision::Complete,
            reasons: vec!["tools_hidden_by_exposure_policy".to_owned()],
        }
    }

    #[test]
    fn plan_event_payload_helpers_keep_revision_contract() {
        let run_id = RunId::from("run-1");
        let plan = sample_plan(&run_id);
        let step = plan.steps[0].clone();

        let created = task_plan_payload(plan.clone());
        assert_eq!(created.plan.id, plan.id);
        assert_eq!(created.plan.revision, 2);

        let approval = plan_approval_requested_payload(&run_id, &plan);
        assert_eq!(approval.run_id, run_id);
        assert_eq!(approval.plan_id, plan.id);
        assert_eq!(approval.plan_revision, 2);

        let clarification = TaskPlanClarification {
            id: ClarificationId::from("clarify-1"),
            kind: TaskPlanClarificationKind::Clarification,
            submit_mode: TaskPlanClarificationSubmitMode::AllRequired,
            question: "Which file?".to_owned(),
            options: Vec::new(),
            allow_free_text: true,
            items: Vec::new(),
        };
        let requested = plan_clarification_requested_payload(
            &run_id,
            plan.id.clone(),
            plan.revision,
            clarification.clone(),
        );
        assert_eq!(requested.plan_id, plan.id);
        assert_eq!(requested.plan_revision, plan.revision);
        assert_eq!(requested.clarification, clarification);

        let failed = plan_step_status_payload(
            &run_id,
            &plan,
            &step,
            TaskPlanStatus::Failed,
            vec!["task_run_failed".to_owned()],
        );
        assert_eq!(failed.plan_id, plan.id);
        assert_eq!(failed.step_id, "step-1");
        assert_eq!(failed.status, TaskPlanStatus::Failed);
        assert_eq!(failed.evidence, vec!["task_run_failed"]);
    }

    #[test]
    fn plan_prompts_include_broad_web_search_unavailable_policy() {
        let user_request = "research the latest search engine options";
        let task = crate::compile_task(user_request);
        let decision = runtime_decision_with_hidden_broad_web_search(&task);

        let plan_request = task_plan_model_request(user_request, None, &task, &decision);
        let plan_prompt = plan_request.messages[0].content.as_deref().unwrap();

        assert!(plan_prompt.contains("Broad web search is unavailable"));
        assert!(plan_prompt.contains("ask for a URL, local docs/workspace sources"));
        assert!(plan_prompt.contains("search.local"));
        assert!(plan_prompt.contains("web.fetch.browser"));

        let clarification_request =
            task_clarification_model_request(user_request, None, &task, &decision);
        let clarification_prompt = clarification_request.messages[0]
            .content
            .as_deref()
            .unwrap();

        assert!(clarification_prompt.contains("Broad web search is unavailable"));
        assert!(clarification_prompt.contains("enable/configure a provider"));
    }

    #[test]
    fn fallback_plan_uses_user_language_for_chinese_workspace_change() {
        let user_request = "修改项目个人日程为google风格";
        let task = crate::compile_task(user_request);
        let decision = runtime_decision_with_hidden_broad_web_search(&task);
        let plan = build_task_plan(
            user_request,
            &task,
            &decision,
            PlanBuildOptions {
                mode: RunMode::Plan,
                status: TaskPlanLifecycleStatus::AwaitingApproval,
                approval_required: true,
                run_id: Some(RunId::from("run-zh-plan")),
                revision: 1,
                clarification: None,
                planning_context: None,
            },
        );

        let summary = plan.summary.as_deref().unwrap_or_default();
        assert!(summary.contains("执行前先规划本次工作区修改"));
        assert!(!summary.contains("Plan the requested workspace change"));
        assert!(plan
            .steps
            .iter()
            .any(|step| step.title.contains("修改工作区")));
        assert!(plan
            .steps
            .iter()
            .all(|step| !step.title.contains("Collect the minimum required context")));
        assert!(plan
            .steps
            .iter()
            .flat_map(|step| step.done_when.iter())
            .any(|done_when| done_when.contains("验证结果已捕获")));
    }

    #[test]
    fn chinese_plan_rejects_model_output_with_english_summary_or_step_titles() {
        let mixed = TaskPlanModelOutput {
            goal: Some("把个人日程改为 google 风格".to_owned()),
            summary: "Plan the workspace change before execution.".to_owned(),
            steps: vec![TaskPlanModelStepOutput {
                title: "Inspect calendar files".to_owned(),
                kind: Some(TaskPlanStepKind::Inspect),
                risk: Some(TaskPlanStepRisk::Low),
                target_refs: Vec::new(),
                allowed_tool_groups: Vec::new(),
                forbidden_tool_groups: Vec::new(),
                allowed_capability_tags: Vec::new(),
                forbidden_capability_tags: Vec::new(),
                expected_effects: Vec::new(),
                checkpoint_policy: Some(TaskPlanCheckpointPolicy::NotNeeded),
                done_when: Vec::new(),
            }],
        };
        let localized = TaskPlanModelOutput {
            goal: Some("把个人日程改为 google 风格".to_owned()),
            summary: "执行前先规划个人日程界面调整。".to_owned(),
            steps: vec![TaskPlanModelStepOutput {
                title: "检查个人日程相关文件".to_owned(),
                kind: Some(TaskPlanStepKind::Inspect),
                risk: Some(TaskPlanStepRisk::Low),
                target_refs: Vec::new(),
                allowed_tool_groups: Vec::new(),
                forbidden_tool_groups: Vec::new(),
                allowed_capability_tags: Vec::new(),
                forbidden_capability_tags: Vec::new(),
                expected_effects: Vec::new(),
                checkpoint_policy: Some(TaskPlanCheckpointPolicy::NotNeeded),
                done_when: Vec::new(),
            }],
        };

        assert!(!task_plan_model_output_matches_request_language(
            "把个人日程改为google风格",
            &mixed
        ));
        assert!(task_plan_model_output_matches_request_language(
            "把个人日程改为google风格",
            &localized
        ));
    }
}
