use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use opend_app::{
    action_summary, build_engine_manager, build_model_gateway as build_shared_model_gateway,
    cli_error_envelope, cost_ledger, credential_source as shared_credential_source,
    parse_config_cli_value,
    plan_actions::{
        submit_task_run_action as submit_shared_task_run_action,
        SubmitTaskRunAction as SharedSubmitTaskRunAction,
        SubmittedTaskRunAction as SharedSubmittedTaskRunAction,
        TaskRunAction as SharedTaskRunAction,
    },
    runtime_config as build_runtime_config, search_status_report,
    session_store as build_session_store, set_nested_value, CredentialScopeMode,
};
use opend_config::{
    diagnose_model_config, error_taxonomy_for_category, evaluate_permission_rules,
    explain_error_text, AppConfig, ConfigLoader, ErrorDiagnostic, ModelDiagnosticReport,
};
use opend_core::{
    compact_session_summary, promotion_allowed, validate_capability_report, AgentRuntime,
    CapabilityLoadReport, CapabilityPromotionDecision, CapabilityStatus, CapabilityTrustLevel,
    CoreResult, EventTransport, FileCapabilityRegistry, PermissionEngine, PermissionResolution,
    RunAgentRequest, ToolRegistry,
};
use opend_credentials::{
    redact_text, resolve_credential, Credential, CredentialScope, CredentialStore,
    KeychainCredentialStore,
};
use opend_model::ModelGateway;
use opend_protocol::{
    AuthorizationLevel, CheckpointId, ContextCompactedPayload, CreateSession, ErrorCode,
    ErrorEnvelope, EventPayload, MessageAttachment, PermissionMode, PermissionRequest,
    PermissionRisk, PermissionRule, PermissionRuleScope, RunId, RuntimeEvent, Session, SessionId,
    SessionQuery, TaskPlan,
};
use opend_session::{
    CheckpointTrigger, ConfiguredSessionStore, ImportBundleOptions, SessionBundle,
    SessionEventQuery, SessionHistoryQuery, StageAttachmentInput,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Parser)]
#[command(name = "opend", version, about = "OpenD Rust CLI")]
struct Cli {
    #[arg(long, global = true)]
    json: bool,
    #[arg(long, global = true)]
    project: Option<String>,
    #[arg(long, global = true)]
    model: Option<String>,
    #[arg(long, global = true)]
    permission: Option<PermissionModeArg>,
    #[arg(long, global = true)]
    authorization: Option<AuthorizationLevelArg>,
    #[arg(long, global = true)]
    resume: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum PermissionModeArg {
    Ask,
    Plan,
    Auto,
}

impl From<PermissionModeArg> for PermissionMode {
    fn from(value: PermissionModeArg) -> Self {
        match value {
            PermissionModeArg::Ask => PermissionMode::Ask,
            PermissionModeArg::Plan => PermissionMode::Plan,
            PermissionModeArg::Auto => PermissionMode::Auto,
        }
    }
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum AuthorizationLevelArg {
    Auto,
    Strict,
    Full,
}

impl From<AuthorizationLevelArg> for AuthorizationLevel {
    fn from(value: AuthorizationLevelArg) -> Self {
        match value {
            AuthorizationLevelArg::Auto => AuthorizationLevel::Auto,
            AuthorizationLevelArg::Strict => AuthorizationLevel::Strict,
            AuthorizationLevelArg::Full => AuthorizationLevel::Full,
        }
    }
}

#[derive(Debug, Subcommand)]
enum Command {
    Config {
        #[command(subcommand)]
        action: Option<ConfigCommand>,
        #[arg(long)]
        list: bool,
        key: Option<String>,
        value: Option<String>,
    },
    Sessions {
        #[arg(long, default_value_t = 20)]
        limit: u64,
    },
    Resume {
        session: Option<String>,
    },
    Checkpoint {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        label: Option<String>,
    },
    Logs {
        #[arg(long)]
        session: Option<String>,
        #[arg(long, default_value_t = 80)]
        tail: usize,
    },
    History {
        #[arg(long)]
        session: Option<String>,
        #[arg(long, default_value_t = 80)]
        events: usize,
    },
    ExportSession {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        output: String,
    },
    ImportSession {
        #[arg(long)]
        input: String,
        #[arg(long)]
        overwrite: bool,
    },
    Session {
        #[command(subcommand)]
        action: SessionCommand,
    },
    Credentials {
        #[command(subcommand)]
        action: CredentialCommand,
    },
    Model {
        #[command(subcommand)]
        action: ModelCommand,
    },
    Errors {
        #[command(subcommand)]
        action: ErrorsCommand,
    },
    Plan {
        #[command(subcommand)]
        action: PlanCommand,
    },
    Capabilities {
        #[command(subcommand)]
        action: CapabilitiesCommand,
    },
    Search {
        #[command(subcommand)]
        action: SearchCommand,
    },
    Doctor {
        #[arg(long)]
        last_error: bool,
    },
    Run {
        input: String,
        #[arg(long)]
        timeout: Option<u64>,
        #[arg(long = "attach", value_name = "PATH")]
        attach: Vec<String>,
    },
    Version,
    MigrateSessions {
        #[arg(long)]
        from: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum ConfigCommand {
    List,
    Get { key: String },
    Set { key: String, value: String },
}

#[derive(Debug, Subcommand)]
enum SessionCommand {
    CompactEvents {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        apply: bool,
    },
}

#[derive(Debug, Subcommand)]
enum CredentialCommand {
    Status {
        #[arg(default_value = "openai-compatible")]
        provider: String,
    },
    Set {
        #[arg(default_value = "openai-compatible")]
        provider: String,
        value: String,
    },
}

#[derive(Debug, Subcommand)]
enum ModelCommand {
    Profiles,
    Doctor,
    Test {
        #[arg(long)]
        profile: Option<String>,
    },
    Calibrate {
        #[arg(long)]
        apply: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ErrorsCommand {
    Last,
    Explain {
        #[arg(long)]
        text: String,
    },
}

#[derive(Debug, Subcommand)]
enum SearchCommand {
    Status,
    Doctor,
}

#[derive(Debug, Subcommand)]
enum PlanCommand {
    Show {
        #[arg(long)]
        session: Option<String>,
    },
    Approve {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        plan_id: String,
        #[arg(long)]
        revision: u64,
    },
    Reject {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        plan_id: String,
        #[arg(long)]
        revision: u64,
        #[arg(long)]
        note: Option<String>,
    },
    Clarify {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        plan_id: String,
        #[arg(long)]
        revision: u64,
        #[arg(long)]
        clarification_id: String,
        response: String,
    },
    SelectOption {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        run_id: String,
        #[arg(long)]
        plan_id: String,
        #[arg(long)]
        revision: u64,
        #[arg(long)]
        clarification_id: String,
        #[arg(long)]
        item_id: Option<String>,
        #[arg(long)]
        option_label: String,
    },
    Resume {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        plan_id: String,
        #[arg(long)]
        revision: u64,
    },
    RetryFailedStep {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        run_id: String,
        #[arg(long)]
        plan_id: String,
        #[arg(long)]
        revision: u64,
        #[arg(long)]
        step_id: String,
        #[arg(long)]
        reason: Option<String>,
    },
    Cancel {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        run_id: String,
        #[arg(long)]
        plan_id: String,
        #[arg(long)]
        revision: u64,
        #[arg(long)]
        reason: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum CapabilitiesCommand {
    List,
    Validate,
    Inspect {
        id: String,
    },
    Drafts,
    Promote {
        id: String,
        #[arg(long)]
        trusted: bool,
        #[arg(long)]
        confirm: bool,
    },
    Block {
        id: String,
        #[arg(long, default_value = "blocked by user")]
        reason: String,
    },
    Evals,
}

#[derive(Debug, PartialEq, Eq)]
enum SlashCommand {
    Help,
    Exit,
    Clear,
    Cost,
    Mode(Option<String>),
    Model(Option<String>),
    Compact,
    Diff { path: String, new_path: String },
    Log(Option<usize>),
    Attach(String),
    Attachments,
    ClearAttachments,
    Undo,
    Sessions,
    Checkpoint(Option<String>),
    Checkpoints,
    Restore(String),
    Info,
    Unknown(String),
}

pub fn main() -> ExitCode {
    init_tracing();

    match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime.block_on(run_main()),
        Err(error) => {
            eprintln!("error: failed to start async runtime: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run_main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let code = error.exit_code();
            let _ = error.print();
            return ExitCode::from(code as u8);
        }
    };
    let json_output = cli.json;

    match run_cli(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let envelope = cli_error_envelope(&error);
            if json_output {
                match serde_json::to_string(&envelope) {
                    Ok(json) => eprintln!("{json}"),
                    Err(_) => eprintln!("{}", envelope.message),
                }
            } else {
                eprintln!("error: {}", envelope.message);
            }
            ExitCode::FAILURE
        }
    }
}

async fn run_cli(cli: Cli) -> Result<()> {
    let project_path = cli
        .project
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or(std::env::current_dir().context("failed to resolve current directory")?);
    let mut config = ConfigLoader::load(Some(&project_path))?;

    if let Some(model) = cli.model {
        config.model.active_model = Some(model);
    }
    if let Some(permission) = cli.permission {
        config.permissions.mode = permission.into();
    }
    if let Some(authorization) = cli.authorization {
        config.permissions.authorization_level = authorization.into();
    }

    let json_output = cli.json;
    match cli.command {
        Some(Command::Version) => {
            print_runtime_info(&project_path, &config, cli.resume.as_deref(), json_output).await
        }
        Some(Command::Config {
            action,
            list,
            key,
            value,
        }) => handle_config_command(
            &project_path,
            &config,
            action,
            list,
            key,
            value,
            json_output,
        ),
        Some(Command::Sessions { limit }) => {
            handle_sessions_command(&project_path, &config, limit, json_output).await
        }
        Some(Command::Resume { session }) => {
            let resume = session.as_deref().unwrap_or("last");
            run_interactive(project_path, config, Some(resume)).await
        }
        Some(Command::Checkpoint { session, label }) => {
            handle_checkpoint_command(
                &project_path,
                &config,
                session.as_deref(),
                label,
                json_output,
            )
            .await
        }
        Some(Command::Logs { session, tail }) => {
            handle_logs_command(&project_path, &config, session.as_deref(), tail).await
        }
        Some(Command::History { session, events }) => {
            handle_history_command(
                &project_path,
                &config,
                session.as_deref(),
                events,
                json_output,
            )
            .await
        }
        Some(Command::ExportSession { session, output }) => {
            handle_export_session_command(
                &project_path,
                &config,
                session.as_deref(),
                &output,
                json_output,
            )
            .await
        }
        Some(Command::ImportSession { input, overwrite }) => {
            handle_import_session_command(&config, &input, overwrite, json_output).await
        }
        Some(Command::Session { action }) => {
            handle_session_command(&project_path, &config, action, json_output).await
        }
        Some(Command::Credentials { action }) => {
            handle_credentials_command(&project_path, action, json_output).await
        }
        Some(Command::Model { action }) => {
            handle_model_command(&project_path, &config, action, json_output).await
        }
        Some(Command::Errors { action }) => {
            handle_errors_command(&project_path, &config, action, json_output).await
        }
        Some(Command::Plan { action }) => {
            handle_plan_command(&project_path, &config, action, json_output).await
        }
        Some(Command::Capabilities { action }) => {
            handle_capabilities_command(&project_path, &config, action, json_output).await
        }
        Some(Command::Search { action }) => {
            handle_search_command(&project_path, &config, action, json_output).await
        }
        Some(Command::Doctor { last_error }) => {
            handle_doctor_command(&project_path, &config, last_error, json_output).await
        }
        Some(Command::Run {
            input,
            timeout,
            attach,
        }) => {
            run_noninteractive(
                project_path,
                config,
                input,
                attach,
                timeout,
                cli.resume.as_deref(),
                json_output,
            )
            .await
        }
        Some(Command::MigrateSessions { from }) => {
            handle_migrate_sessions(&config, from.as_deref()).await
        }
        None => run_interactive(project_path, config, cli.resume.as_deref()).await,
    }
}

async fn run_noninteractive(
    project_path: PathBuf,
    config: AppConfig,
    input: String,
    attach_paths: Vec<String>,
    timeout: Option<u64>,
    resume: Option<&str>,
    json_output: bool,
) -> Result<()> {
    let session_store = Arc::new(build_session_store(&config)?);
    let session = resolve_session(&session_store, &project_path, &config, resume).await?;
    let attachments = stage_cli_attachments(
        session_store.as_ref(),
        &session.id,
        &project_path,
        &attach_paths,
        config.context.max_file_size,
    )?;
    let tools = Arc::new(build_engine_manager(&project_path, &config).await?);
    let model = build_model_gateway(&project_path, &config).await?;
    let permissions = Arc::new(CliPermissionEngine::new(
        config.permissions.authorization_level,
        config.permissions.auto_allow.clone(),
        config.permissions.rules.clone(),
    ));
    let events: Arc<dyn EventTransport> = if json_output {
        Arc::new(QuietEventTransport)
    } else {
        Arc::new(CliEventTransport)
    };
    let runtime = AgentRuntime::new(
        model,
        session_store.clone(),
        tools,
        permissions,
        events,
        build_runtime_config(&config),
    );

    let cancellation = CancellationToken::new();
    let timeout_triggered = Arc::new(AtomicBool::new(false));
    let timeout_handle = timeout.map(|seconds| {
        let cancellation = cancellation.clone();
        let timeout_triggered = timeout_triggered.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            timeout_triggered.store(true, Ordering::SeqCst);
            cancellation.cancel();
        })
    });

    let ctrlc_triggered = Arc::new(AtomicBool::new(false));
    let ctrlc_handle = {
        let cancellation = cancellation.clone();
        let ctrlc_triggered = ctrlc_triggered.clone();
        tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                ctrlc_triggered.store(true, Ordering::SeqCst);
                cancellation.cancel();
            }
        })
    };

    let result = runtime
        .run_agent(
            RunAgentRequest {
                session_id: session.id.clone(),
                project_root: project_path.display().to_string(),
                input,
                attachments: attachments.clone(),
                run_id: None,
                sequence_start: None,
            },
            cancellation,
        )
        .await;
    ctrlc_handle.abort();
    if let Some(handle) = timeout_handle {
        handle.abort();
    }

    let run_events = latest_run_events(&session_store, &session.id)?;
    let session = session_store.load(&session.id)?;
    let timeout_happened = timeout_triggered.load(Ordering::SeqCst);
    let ctrlc_happened = ctrlc_triggered.load(Ordering::SeqCst);
    let outcome = result.as_ref().ok();
    let timeout_error = timeout_error(timeout, timeout_happened, outcome);
    let error = result
        .as_ref()
        .err()
        .map(|error| cli_error_envelope(&anyhow::anyhow!(error.to_string())))
        .or_else(|| timeout_error.clone());
    let status = run_status(outcome);
    let run_id = run_events
        .last()
        .map(|event| event.run_id.as_str().to_owned());
    let changed_files = changed_files(&run_events);
    let cost = cost_summary(&config, &session);

    if json_output {
        print_json_value(json!({
            "run_id": run_id,
            "session_id": session.id.as_str(),
            "status": status,
            "events": run_events,
            "usage": session.usage,
            "cost": cost,
            "changed_files": changed_files,
            "attachments": attachments,
            "error": error,
        }))?;
        return Ok(());
    }

    println!("\n[{status}]");
    println!("session: {}", session.id.as_str());
    if let Some(envelope) = error {
        save_last_error(&project_path, &config, &envelope.message)?;
        anyhow::bail!("{}", envelope.message);
    }
    if timeout_error.is_some() {
        println!("timeout: {} seconds", timeout.unwrap_or_default());
    } else if ctrlc_happened {
        println!("cancelled by Ctrl-C");
    }
    Ok(())
}

fn latest_run_events(
    store: &ConfiguredSessionStore,
    session_id: &SessionId,
) -> Result<Vec<RuntimeEvent>> {
    let events = store
        .session_events(SessionEventQuery {
            session_id: session_id.clone(),
            tail: None,
        })?
        .events;
    let Some(run_id) = events
        .iter()
        .rev()
        .find(|event| matches!(event.payload, EventPayload::RunStarted(_)))
        .map(|event| event.run_id.clone())
    else {
        return Ok(Vec::new());
    };
    Ok(events
        .into_iter()
        .filter(|event| event.run_id == run_id)
        .collect())
}

fn changed_files(events: &[RuntimeEvent]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    for event in events {
        if let EventPayload::EngineCallFinished(payload) = &event.payload {
            for change in payload.result.file_changes() {
                if seen.insert(change.path.clone()) {
                    paths.push(change.path.clone());
                }
            }
        }
    }
    paths
}

fn cost_summary(config: &AppConfig, session: &Session) -> Value {
    let estimate = cost_ledger(config).estimate(&session.model_name, &session.usage);
    json!({
        "usd": estimate.cost_usd,
        "pricing_known": estimate.pricing_known,
        "reason": if estimate.pricing_known {
            Value::Null
        } else {
            Value::String(format!("pricing is not configured for model {}", session.model_name))
        }
    })
}

fn timeout_error(
    timeout: Option<u64>,
    timeout_happened: bool,
    outcome: Option<&opend_core::RunOutcome>,
) -> Option<ErrorEnvelope> {
    if !timeout_happened {
        return None;
    }
    let outcome = outcome?;
    if !outcome.cancelled && !outcome.interrupted {
        return None;
    }
    Some(ErrorEnvelope::new(
        ErrorCode::Runtime,
        format!(
            "run timed out after {} seconds",
            timeout.unwrap_or_default()
        ),
    ))
}

fn run_status(outcome: Option<&opend_core::RunOutcome>) -> &'static str {
    match outcome {
        Some(outcome) if outcome.cancelled => "cancelled",
        Some(outcome) if outcome.interrupted => "interrupted",
        Some(_) => "complete",
        None => "failed",
    }
}

fn stage_cli_attachments(
    store: &ConfiguredSessionStore,
    session_id: &SessionId,
    project_path: &Path,
    paths: &[String],
    max_file_size: u64,
) -> Result<Vec<MessageAttachment>> {
    let inputs = paths
        .iter()
        .map(|path| StageAttachmentInput {
            path: PathBuf::from(path),
        })
        .collect::<Vec<_>>();
    store
        .stage_attachments(session_id, project_path, &inputs, max_file_size)
        .map_err(Into::into)
}

async fn run_interactive(
    project_path: PathBuf,
    mut config: AppConfig,
    resume: Option<&str>,
) -> Result<()> {
    let session_store = Arc::new(build_session_store(&config)?);
    let mut session = resolve_session(&session_store, &project_path, &config, resume).await?;
    let tools = Arc::new(build_engine_manager(&project_path, &config).await?);
    let model = build_model_gateway(&project_path, &config).await?;
    let permissions = Arc::new(CliPermissionEngine::new(
        config.permissions.authorization_level,
        config.permissions.auto_allow.clone(),
        config.permissions.rules.clone(),
    ));
    let events = Arc::new(CliEventTransport);
    let runtime = AgentRuntime::new(
        model,
        session_store.clone(),
        tools,
        permissions,
        events,
        build_runtime_config(&config),
    );

    println!("OpenD {}", env!("CARGO_PKG_VERSION"));
    println!("project: {}", project_path.display());
    println!("session: {}", session.id.as_str());
    println!("model: {}", config.model.resolved().default);
    println!("permission: {:?}", config.permissions.mode);
    println!("type /help for commands, /exit to quit");

    let mut input = String::new();
    let mut pending_attachments: Vec<String> = Vec::new();
    loop {
        input.clear();
        print!("\nopend> ");
        io::stdout().flush()?;
        if io::stdin().read_line(&mut input)? == 0 {
            println!();
            break;
        }

        let text = input.trim();
        if text.is_empty() {
            continue;
        }

        if let Some(command) = parse_slash_command(text) {
            if handle_slash_command(
                command,
                &mut config,
                &project_path,
                &session_store,
                &mut session,
                &mut pending_attachments,
            )
            .await?
            {
                break;
            }
            continue;
        }

        let attachments = stage_cli_attachments(
            &session_store,
            &session.id,
            &project_path,
            &pending_attachments,
            config.context.max_file_size,
        )?;
        if !attachments.is_empty() {
            println!("attachments: {}", attachments.len());
            pending_attachments.clear();
        }

        let outcome = match runtime
            .run_agent(
                RunAgentRequest {
                    session_id: session.id.clone(),
                    project_root: project_path.display().to_string(),
                    input: text.to_owned(),
                    attachments,
                    run_id: None,
                    sequence_start: None,
                },
                CancellationToken::new(),
            )
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                save_last_error(&project_path, &config, &error.to_string())?;
                return Err(error.into());
            }
        };

        if outcome.cancelled {
            println!("\n[cancelled]");
        } else if outcome.interrupted {
            println!("\n[interrupted]");
        } else if let Some(reason) = outcome.finish_reason {
            println!("\n[done: {reason}]");
        } else {
            println!("\n[done]");
        }

        session = session_store.load(&session.id)?;
    }

    Ok(())
}

async fn resolve_session(
    store: &ConfiguredSessionStore,
    project_path: &Path,
    config: &AppConfig,
    resume: Option<&str>,
) -> Result<Session> {
    if let Some(query) = resume {
        if query == "last" {
            if let Some(session) = store.resume_last(Some(&project_path.display().to_string()))? {
                return Ok(session);
            }
        } else if let Some(session) = store.find_session(query)? {
            return Ok(session);
        }
    }

    store
        .create_session(CreateSession {
            project_path: project_path.display().to_string(),
            model_name: config.model.resolved().default,
        })
        .await
        .map_err(Into::into)
}

async fn build_model_gateway(
    project_path: &Path,
    config: &AppConfig,
) -> Result<Arc<dyn ModelGateway>> {
    build_shared_model_gateway(project_path, config, CredentialScopeMode::Project, || {
        eprintln!(
            "{}",
            redact_text(
                "warning: keychain, OPENAI_API_KEY, OPEND_MODEL__API_KEY, or config api_key is missing"
            )
        );
    })
    .await
}

async fn model_diagnostic_report(
    project_path: &Path,
    config: &AppConfig,
) -> Result<ModelDiagnosticReport> {
    let credential_source = credential_source(project_path, config).await;
    let tools = build_engine_manager(project_path, config)
        .await?
        .list_tools();
    Ok(diagnose_model_config(config, credential_source, &tools))
}

async fn credential_source(project_path: &Path, config: &AppConfig) -> String {
    shared_credential_source(project_path, config, CredentialScopeMode::Project).await
}

fn print_model_report(report: &ModelDiagnosticReport) {
    println!(
        "active_provider={}",
        report.active_provider.as_deref().unwrap_or("<none>")
    );
    println!(
        "active_model={}",
        report.active_model.as_deref().unwrap_or("<none>")
    );
    println!("resolved_model={}", report.resolved_model);
    println!(
        "api_base={}",
        report.api_base.as_deref().unwrap_or("<default>")
    );
    println!("request.protocol={}", report.request_protocol);
    println!(
        "request.url={}",
        report.request_url.as_deref().unwrap_or("<unknown>")
    );
    println!("auth.strategy={}", report.auth_strategy);
    println!(
        "credential.provider={}",
        report.effective_credential_provider
    );
    println!("credential.source={}", report.credential_source);
    println!("temperature={}", report.temperature);
    println!("max_tokens={}", report.max_tokens);
    println!("providers={}", report.providers.len());
    for provider in &report.providers {
        let models = provider
            .models
            .iter()
            .map(|m| m.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "  {}{} kind={:?} protocol={} request_url={} credential_provider={} auth={} models=[{}] api_base={} api_key={}",
            provider.name,
            if provider.active { " *" } else { "" },
            provider.kind,
            provider.request_protocol,
            provider.request_url.as_deref().unwrap_or("<unknown>"),
            provider.effective_credential_provider,
            provider.auth_strategy,
            models,
            provider.api_base.as_deref().unwrap_or("<default>"),
            if provider.has_api_key {
                "present"
            } else {
                "missing"
            }
        );
    }
    if report.diagnostics.is_empty() {
        println!("diagnostics=ok");
    } else {
        println!("diagnostics={}", report.diagnostics.len());
        for item in &report.diagnostics {
            println!(
                "  {:?} {}: {} -> {}",
                item.severity, item.code, item.summary, item.recommended_fix
            );
        }
    }
    if let Some(calibration) = &report.calibration {
        if let Some(active_provider) = &calibration.active_provider {
            println!("calibration.suggested_active_provider={active_provider}");
        }
        if let Some(active_model) = &calibration.active_model {
            println!("calibration.suggested_active_model={active_model}");
        }
        println!("calibration.reason={}", calibration.reason);
    }
}

async fn handle_model_command(
    project_path: &Path,
    config: &AppConfig,
    action: ModelCommand,
    json_output: bool,
) -> Result<()> {
    match action {
        ModelCommand::Profiles => {
            let report = model_diagnostic_report(project_path, config).await?;
            if json_output {
                print_json_value(json!({"model": &report}))?;
            } else {
                print_model_report(&report);
            }
        }
        ModelCommand::Doctor => {
            let report = model_diagnostic_report(project_path, config).await?;
            if json_output {
                print_json_value(json!({"model": &report}))?;
            } else {
                print_model_report(&report);
            }
        }
        ModelCommand::Calibrate { apply } => {
            let report = model_diagnostic_report(project_path, config).await?;
            if json_output {
                print_json_value(json!({"model": &report, "applied": apply}))?;
            } else {
                print_model_report(&report);
            }
            if apply {
                let Some(calibration) = report.calibration else {
                    if !json_output {
                        println!("calibration=not_needed");
                    }
                    return Ok(());
                };
                if let Some(active_provider) = calibration.active_provider {
                    set_project_config_value(
                        project_path,
                        "model.active_provider",
                        &active_provider,
                    )?;
                    if !json_output {
                        println!("applied model.active_provider={active_provider}");
                    }
                }
                if let Some(active_model) = calibration.active_model {
                    set_project_config_value(project_path, "model.active_model", &active_model)?;
                    if !json_output {
                        println!("applied model.active_model={active_model}");
                    }
                }
            } else if !json_output && report.calibration.is_some() {
                println!("run `opend model calibrate --apply` to apply the suggested fix");
            }
        }
        ModelCommand::Test { profile } => {
            let mut config = config.clone();
            if let Some(profile) = profile {
                if !config.model.providers.contains_key(&profile) {
                    anyhow::bail!("model provider not found: {profile}");
                }
                config.model.active_provider = Some(profile);
            }
            let provider = build_model_gateway(project_path, &config).await?;
            let tools = build_engine_manager(project_path, &config)
                .await?
                .list_tools();
            match provider.smoke_test(tools).await {
                Ok(()) => {
                    if json_output {
                        print_json_value(json!({"model_test": "ok"}))?;
                    } else {
                        println!("model.test=ok");
                    }
                }
                Err(error) => {
                    let paths = ConfigLoader::paths(Some(project_path))?;
                    save_last_error(project_path, &config, &error.to_string())?;
                    let diagnostic = explain_error_text(
                        &error.to_string(),
                        paths.project.map(|path| path.display().to_string()),
                        Some(paths.global.display().to_string()),
                    );
                    if json_output {
                        print_json_value(json!({"diagnostic": diagnostic}))?;
                    } else {
                        print_error_diagnostic(&diagnostic);
                    }
                    anyhow::bail!(error);
                }
            }
        }
    }
    Ok(())
}

async fn handle_slash_command(
    command: SlashCommand,
    config: &mut AppConfig,
    project_path: &Path,
    store: &ConfiguredSessionStore,
    session: &mut Session,
    pending_attachments: &mut Vec<String>,
) -> Result<bool> {
    match command {
        SlashCommand::Help => print_help(),
        SlashCommand::Exit => return Ok(true),
        SlashCommand::Clear => print!("\x1B[2J\x1B[1;1H"),
        SlashCommand::Cost => {
            let loaded = store.load(&session.id)?;
            let model_name = if loaded.model_name.is_empty() {
                config.model.resolved().default
            } else {
                loaded.model_name.clone()
            };
            let estimate = cost_ledger(config).estimate(&model_name, &loaded.usage);
            println!(
                "tokens={} prompt={} completion={} cost_usd={:.6} pricing={} estimated_cost_usd={:.6}",
                loaded.usage.total_tokens,
                loaded.usage.prompt_tokens,
                loaded.usage.completion_tokens,
                loaded.cost_usd,
                if estimate.pricing_known { "known" } else { "unknown" },
                estimate.cost_usd
            );
        }
        SlashCommand::Mode(value) => {
            if let Some(value) = value {
                config.permissions.mode = parse_permission_mode(&value)?;
            }
            println!("permission: {:?}", config.permissions.mode);
        }
        SlashCommand::Model(value) => {
            if let Some(value) = value {
                config.model.active_model = Some(value);
            }
            println!("model: {}", config.model.resolved().default);
        }
        SlashCommand::Compact => {
            let loaded = store.load(&session.id)?;
            let payload = compact_event_payload(&loaded, config);
            println!("{}", payload.summary);
            append_compact_event(store, &loaded, payload).await?;
        }
        SlashCommand::Diff { path, new_path } => {
            if path.is_empty() || new_path.is_empty() {
                println!("usage: /diff <path> <new_path>");
                return Ok(false);
            }
            let tools = build_engine_manager(project_path, config).await?;
            let result = tools
                .execute_named("show_diff", json!({"path": path, "new_path": new_path}))
                .await;
            if result.is_success() {
                println!("{}", result.output_text());
            } else {
                println!(
                    "diff failed: {}",
                    result.error_message().unwrap_or("unknown error")
                );
            }
        }
        SlashCommand::Log(tail) => {
            print_event_log_tail(store, &session.id, tail.unwrap_or(40))?;
        }
        SlashCommand::Attach(path) => {
            if path.trim().is_empty() {
                println!("usage: /attach <path>");
            } else {
                pending_attachments.push(path);
                println!("pending attachments: {}", pending_attachments.len());
            }
        }
        SlashCommand::Attachments => {
            if pending_attachments.is_empty() {
                println!("pending attachments: none");
            } else {
                for (index, path) in pending_attachments.iter().enumerate() {
                    println!("{} {}", index + 1, path);
                }
            }
        }
        SlashCommand::ClearAttachments => {
            pending_attachments.clear();
            println!("pending attachments cleared");
        }
        SlashCommand::Undo => {
            *session = store.undo(&session.id)?;
            println!("restored latest checkpoint for {}", session.id.as_str());
        }
        SlashCommand::Sessions => {
            for item in store
                .list_sessions(SessionQuery {
                    project_path: Some(project_path.display().to_string()),
                    limit: Some(20),
                })
                .await?
            {
                println!(
                    "{} messages={} model={} updated={}",
                    item.id.as_str(),
                    item.message_count,
                    item.model_name,
                    item.updated_at
                );
            }
        }
        SlashCommand::Checkpoint(label) => {
            let checkpoint = store.create_checkpoint(
                session,
                label.unwrap_or_else(|| "manual".to_owned()),
                CheckpointTrigger::Manual,
                "created from CLI",
            )?;
            println!("checkpoint: {}", checkpoint.metadata.id.as_str());
        }
        SlashCommand::Checkpoints => {
            for checkpoint in store.list_checkpoints(&session.id)? {
                println!(
                    "{} label={} messages={} created={}",
                    checkpoint.id.as_str(),
                    checkpoint.label,
                    checkpoint.message_count,
                    checkpoint.created_at
                );
            }
        }
        SlashCommand::Restore(id) => {
            let checkpoint_id = CheckpointId::from(id.as_str());
            *session = store.restore_checkpoint(&session.id, &checkpoint_id)?;
            println!("restored checkpoint {id}");
        }
        SlashCommand::Info => {
            println!("project: {}", project_path.display());
            println!("session: {}", session.id.as_str());
            println!("model: {}", config.model.resolved().default);
            println!("permission: {:?}", config.permissions.mode);
        }
        SlashCommand::Unknown(value) => {
            println!("unknown command: /{value}");
        }
    }
    Ok(false)
}

fn parse_slash_command(input: &str) -> Option<SlashCommand> {
    let input = input.strip_prefix('/')?;
    let mut parts = input.split_whitespace();
    let name = parts.next().unwrap_or_default();
    let rest = parts.collect::<Vec<_>>().join(" ");
    let optional_rest = (!rest.is_empty()).then_some(rest.clone());
    Some(match name {
        "help" => SlashCommand::Help,
        "exit" | "quit" | "q" => SlashCommand::Exit,
        "clear" => SlashCommand::Clear,
        "cost" => SlashCommand::Cost,
        "mode" => SlashCommand::Mode(optional_rest),
        "model" => SlashCommand::Model(optional_rest),
        "compact" => SlashCommand::Compact,
        "diff" => {
            let args = rest.split_whitespace().collect::<Vec<_>>();
            SlashCommand::Diff {
                path: args.first().copied().unwrap_or_default().to_owned(),
                new_path: args.get(1).copied().unwrap_or_default().to_owned(),
            }
        }
        "log" => SlashCommand::Log(optional_rest.and_then(|value| value.parse::<usize>().ok())),
        "attach" => SlashCommand::Attach(optional_rest.unwrap_or_default()),
        "attachments" => SlashCommand::Attachments,
        "clear-attachments" => SlashCommand::ClearAttachments,
        "undo" => SlashCommand::Undo,
        "sessions" => SlashCommand::Sessions,
        "checkpoint" => SlashCommand::Checkpoint(optional_rest),
        "checkpoints" => SlashCommand::Checkpoints,
        "restore" => SlashCommand::Restore(optional_rest.unwrap_or_default()),
        "info" => SlashCommand::Info,
        other => SlashCommand::Unknown(other.to_owned()),
    })
}

fn parse_permission_mode(value: &str) -> Result<PermissionMode> {
    match value {
        "ask" => Ok(PermissionMode::Ask),
        "plan" => Ok(PermissionMode::Plan),
        "auto" => Ok(PermissionMode::Auto),
        other => anyhow::bail!("unknown permission mode: {other}"),
    }
}

fn print_help() {
    println!("/help");
    println!("/exit /quit /q");
    println!("/clear");
    println!("/cost");
    println!("/mode [ask|plan|auto]");
    println!("/model [name]");
    println!("/compact");
    println!("/diff <path> <new_path>");
    println!("/log [tail]");
    println!("/attach <path>");
    println!("/attachments");
    println!("/clear-attachments");
    println!("/undo");
    println!("/sessions");
    println!("/checkpoint [label]");
    println!("/checkpoints");
    println!("/restore <id>");
    println!("/info");
}

async fn print_runtime_info(
    project_path: &Path,
    config: &AppConfig,
    resume: Option<&str>,
    json_output: bool,
) -> Result<()> {
    let resolved_model = config.model.resolved();
    if json_output {
        print_json_value(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "project": project_path.display().to_string(),
            "resume": resume,
            "model": &resolved_model.default,
            "permission": format!("{:?}", config.permissions.mode),
            "credential_source": credential_source(project_path, config).await,
        }))?;
        return Ok(());
    }
    println!("opend {}", env!("CARGO_PKG_VERSION"));
    println!("project: {}", project_path.display());
    if let Some(resume) = resume {
        println!("resume: {resume}");
    }
    println!("model: {}", resolved_model.default);
    println!("permission: {:?}", config.permissions.mode);
    report_model_settings(project_path, config).await;
    Ok(())
}

fn handle_config_command(
    project_path: &Path,
    config: &AppConfig,
    action: Option<ConfigCommand>,
    list: bool,
    key: Option<String>,
    value: Option<String>,
    json_output: bool,
) -> Result<()> {
    match action {
        Some(ConfigCommand::List) => return print_config_list(config, json_output),
        Some(ConfigCommand::Get { key }) => return print_config_get(config, &key, json_output),
        Some(ConfigCommand::Set { key, value }) => {
            set_project_config_value(project_path, &key, &value)?;
            if json_output {
                print_json_value(
                    json!({"key": key, "value": parse_config_cli_value(&value), "updated": true}),
                )?;
            } else {
                println!("{key}={value}");
            }
            return Ok(());
        }
        None => {}
    }

    if list {
        print_config_list(config, json_output)
    } else if let Some(key) = key {
        match value {
            Some(value) => {
                set_project_config_value(project_path, &key, &value)?;
                if json_output {
                    print_json_value(
                        json!({"key": key, "value": parse_config_cli_value(&value), "updated": true}),
                    )?;
                } else {
                    println!("{key}={value}");
                }
                Ok(())
            }
            None => print_config_get(config, &key, json_output),
        }
    } else {
        println!("use `opend config list|get|set` or `opend config --list`");
        Ok(())
    }
}

fn print_config_list(config: &AppConfig, json_output: bool) -> Result<()> {
    if json_output {
        print_json_value(serde_json::to_value(config)?)?;
        return Ok(());
    }
    let resolved = config.model.resolved();
    if let Some(active_provider) = &config.model.active_provider {
        println!("model.active_provider={active_provider}");
    }
    if let Some(active_model) = &config.model.active_model {
        println!("model.active_model={active_model}");
    }
    if let Some(api_base) = &resolved.api_base {
        println!("model.api_base={api_base}");
    }
    println!("model.temperature={}", resolved.temperature);
    println!("model.max_tokens={}", resolved.max_tokens);
    println!("model.pricing.entries={}", config.model.pricing.len());
    println!("permissions.mode={:?}", config.permissions.mode);
    println!("context.max_tokens={}", config.context.max_tokens);
    println!(
        "context.max_output_lines={}",
        config.context.max_output_lines
    );
    println!("session.save_dir={}", config.session.save_dir);
    Ok(())
}

fn print_config_get(config: &AppConfig, key: &str, json_output: bool) -> Result<()> {
    let value = serde_json::to_value(config)?;
    let Some(value) = get_nested_value(&value, key) else {
        anyhow::bail!("unknown config key: {key}");
    };
    if json_output {
        print_json_value(json!({"key": key, "value": value}))?;
    } else {
        println!("{key}={}", format_config_value(value));
    }
    Ok(())
}

fn set_project_config_value(project_path: &Path, key: &str, raw_value: &str) -> Result<()> {
    let paths = ConfigLoader::paths(Some(project_path))?;
    let path = paths
        .project
        .context("project config path is unavailable")?;
    let mut value = if path.exists() {
        let text = fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        serde_yaml::from_str::<Value>(&text)
            .with_context(|| format!("failed to parse {}", path.display()))?
    } else {
        Value::Object(Default::default())
    };
    set_nested_value(&mut value, key, parse_config_cli_value(raw_value));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let text = serde_yaml::to_string(&value)?;
    fs::write(&path, text).with_context(|| format!("failed to write {}", path.display()))?;
    Ok(())
}

fn get_nested_value<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let mut current = value;
    for part in key.split('.') {
        current = current.get(part)?;
    }
    Some(current)
}

fn format_config_value(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        other => other.to_string(),
    }
}

fn print_json_value(value: Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}

async fn handle_sessions_command(
    project_path: &Path,
    config: &AppConfig,
    limit: u64,
    json_output: bool,
) -> Result<()> {
    let store = build_session_store(config)?;
    let sessions = store
        .list_sessions(SessionQuery {
            project_path: Some(project_path.display().to_string()),
            limit: Some(limit),
        })
        .await?;
    if json_output {
        print_json_value(json!({"sessions": sessions}))?;
        return Ok(());
    }
    for item in sessions {
        println!(
            "{} messages={} model={} updated={}",
            item.id.as_str(),
            item.message_count,
            item.model_name,
            item.updated_at
        );
    }
    Ok(())
}

async fn handle_checkpoint_command(
    project_path: &Path,
    config: &AppConfig,
    session_query: Option<&str>,
    label: Option<String>,
    json_output: bool,
) -> Result<()> {
    let store = build_session_store(config)?;
    let session = resolve_existing_session(&store, project_path, session_query)?;
    let checkpoint = store.create_checkpoint(
        &session,
        label.unwrap_or_else(|| "manual".to_owned()),
        CheckpointTrigger::Manual,
        "created from CLI command",
    )?;
    if json_output {
        print_json_value(json!({
            "session": session.id.as_str(),
            "checkpoint": checkpoint.metadata.id.as_str(),
        }))?;
    } else {
        println!("{}", checkpoint.metadata.id.as_str());
    }
    Ok(())
}

async fn handle_logs_command(
    project_path: &Path,
    config: &AppConfig,
    session_query: Option<&str>,
    tail: usize,
) -> Result<()> {
    let store = build_session_store(config)?;
    let session = resolve_existing_session(&store, project_path, session_query)?;
    print_event_log_tail(&store, &session.id, tail)
}

async fn handle_history_command(
    project_path: &Path,
    config: &AppConfig,
    session_query: Option<&str>,
    events: usize,
    json_output: bool,
) -> Result<()> {
    let store = build_session_store(config)?;
    let session = resolve_existing_session(&store, project_path, session_query)?;
    let history = store.session_history(SessionHistoryQuery {
        session_id: session.id,
        event_tail: Some(events),
    })?;
    if json_output {
        print_json_value(json!({"history": history}))?;
        return Ok(());
    }
    println!(
        "session={} messages={} checkpoints={} events={}",
        history.session.id.as_str(),
        history.session.messages.len(),
        history.checkpoints.len(),
        history.events.len()
    );
    for message in &history.session.messages {
        println!(
            "message role={:?} {}",
            message.message.role,
            redact_text(message.message.content.as_deref().unwrap_or_default())
        );
    }
    for checkpoint in &history.checkpoints {
        println!(
            "checkpoint={} label={} messages={} created={}",
            checkpoint.id.as_str(),
            checkpoint.label,
            checkpoint.message_count,
            checkpoint.created_at
        );
    }
    for event in &history.events {
        println!(
            "event sequence={} type={:?}",
            event.sequence, event.event_type
        );
    }
    Ok(())
}

async fn handle_export_session_command(
    project_path: &Path,
    config: &AppConfig,
    session_query: Option<&str>,
    output: &str,
    json_output: bool,
) -> Result<()> {
    let store = build_session_store(config)?;
    let session = resolve_existing_session(&store, project_path, session_query)?;
    let bundle = store.export_bundle(&session.id)?;
    let text = serde_json::to_string_pretty(&bundle)?;
    fs::write(output, text).with_context(|| format!("failed to write {output}"))?;
    if json_output {
        print_json_value(
            json!({"session": session.id.as_str(), "output": output, "exported": true}),
        )?;
    } else {
        println!("exported session {} to {output}", session.id.as_str());
    }
    Ok(())
}

async fn handle_import_session_command(
    config: &AppConfig,
    input: &str,
    overwrite: bool,
    json_output: bool,
) -> Result<()> {
    let text = fs::read_to_string(input).with_context(|| format!("failed to read {input}"))?;
    let bundle = serde_json::from_str::<SessionBundle>(&text)
        .with_context(|| format!("failed to parse {input}"))?;
    let store = build_session_store(config)?;
    let session_id = store.import_bundle(bundle, ImportBundleOptions { overwrite })?;
    if json_output {
        print_json_value(
            json!({"session": session_id.as_str(), "input": input, "imported": true, "overwrite": overwrite}),
        )?;
    } else {
        println!("imported session {}", session_id.as_str());
    }
    Ok(())
}

async fn handle_session_command(
    project_path: &Path,
    config: &AppConfig,
    action: SessionCommand,
    json_output: bool,
) -> Result<()> {
    match action {
        SessionCommand::CompactEvents {
            session,
            dry_run,
            apply,
        } => {
            if dry_run && apply {
                anyhow::bail!("use either --dry-run or --apply, not both");
            }
            let store = build_session_store(config)?;
            let session = resolve_existing_session(&store, project_path, session.as_deref())?;
            let dry_run = !apply || dry_run;
            let compaction = store.compact_noop_event_log(&session.id, dry_run)?;
            if json_output {
                print_json_value(json!({
                    "session": session.id.as_str(),
                    "compaction": compaction,
                }))?;
            } else {
                println!(
                    "session={} dry_run={} original={} retained={} pruned={} invalid_lines={} original_bytes={} retained_bytes={}",
                    session.id.as_str(),
                    compaction.dry_run,
                    compaction.original_event_count,
                    compaction.retained_event_count,
                    compaction.pruned_noop_event_count,
                    compaction.invalid_line_count,
                    compaction.original_log_bytes,
                    compaction.retained_log_bytes
                );
                if let Some(backup_path) = compaction.backup_path {
                    println!("backup={backup_path}");
                }
            }
        }
    }
    Ok(())
}

async fn handle_credentials_command(
    project_path: &Path,
    action: CredentialCommand,
    json_output: bool,
) -> Result<()> {
    let scope = CredentialScope {
        project_path: Some(project_path.display().to_string()),
    };
    match action {
        CredentialCommand::Status { provider } => {
            match resolve_credential(scope, &provider).await {
                Ok((credential, source)) => {
                    if json_output {
                        print_json_value(json!({
                            "provider": provider,
                            "status": "present",
                            "source": source,
                            "credential": credential.redacted(),
                        }))?;
                    } else {
                        println!(
                            "credential.{provider}={} source={source}",
                            credential.redacted()
                        )
                    }
                }
                Err(_) => {
                    if json_output {
                        print_json_value(json!({"provider": provider, "status": "missing"}))?;
                    } else {
                        println!("credential.{provider}=missing");
                    }
                }
            }
        }
        CredentialCommand::Set { provider, value } => {
            let store = KeychainCredentialStore;
            store.set(scope, &provider, Credential::new(value)).await?;
            if json_output {
                print_json_value(
                    json!({"provider": provider, "status": "present", "source": "keychain"}),
                )?;
            } else {
                println!("credential.{provider}=[REDACTED] source=keychain");
            }
        }
    }
    Ok(())
}

async fn handle_errors_command(
    project_path: &Path,
    config: &AppConfig,
    action: ErrorsCommand,
    json_output: bool,
) -> Result<()> {
    match action {
        ErrorsCommand::Last => {
            let Some(value) = read_last_error(project_path)? else {
                if json_output {
                    print_json_value(json!({"last_error": null}))?;
                } else {
                    println!("last_error=none");
                }
                return Ok(());
            };
            if json_output {
                print_json_value(json!({"last_error": value}))?;
            } else {
                println!("{}", serde_json::to_string_pretty(&value)?);
            }
        }
        ErrorsCommand::Explain { text } => {
            let paths = ConfigLoader::paths(Some(project_path))?;
            let diagnostic = explain_error_text(
                &redact_text(&text),
                paths.project.map(|path| path.display().to_string()),
                Some(paths.global.display().to_string()),
            );
            save_last_error(project_path, config, &text)?;
            if json_output {
                print_json_value(json!({"diagnostic": diagnostic}))?;
            } else {
                print_error_diagnostic(&diagnostic);
            }
        }
    }
    Ok(())
}

async fn handle_plan_command(
    project_path: &Path,
    config: &AppConfig,
    action: PlanCommand,
    json_output: bool,
) -> Result<()> {
    let store = build_session_store(config)?;
    match action {
        PlanCommand::Show { session } => {
            let session = resolve_existing_session(&store, project_path, session.as_deref())?;
            if let Some(plan) = session.plan {
                print_task_plan(&session.id, &plan, json_output)?;
            } else {
                if json_output {
                    print_json_value(json!({"session": session.id.as_str(), "plan": null}))?;
                } else {
                    println!("plan=none session={}", session.id.as_str());
                }
            }
        }
        PlanCommand::Approve {
            session,
            plan_id,
            revision,
        } => {
            let session = resolve_existing_session(&store, project_path, session.as_deref())?;
            let run_id = current_plan_run_id(&session)?;
            append_shared_task_run_action(
                &store,
                &session,
                SharedSubmitTaskRunAction {
                    run_id,
                    action: SharedTaskRunAction::ApprovePlan {
                        plan_id,
                        revision,
                        note: None,
                    },
                },
            )
            .await?;
            let session = store.load(&session.id)?;
            let plan = session.plan.as_ref().context("approved plan missing")?;
            print_task_plan(&session.id, plan, json_output)?;
        }
        PlanCommand::Reject {
            session,
            plan_id,
            revision,
            note,
        } => {
            let session = resolve_existing_session(&store, project_path, session.as_deref())?;
            let run_id = current_plan_run_id(&session)?;
            append_shared_task_run_action(
                &store,
                &session,
                SharedSubmitTaskRunAction {
                    run_id,
                    action: SharedTaskRunAction::RejectPlan {
                        plan_id,
                        revision,
                        note,
                    },
                },
            )
            .await?;
            let session = store.load(&session.id)?;
            let plan = session.plan.as_ref().context("rejected plan missing")?;
            print_task_plan(&session.id, plan, json_output)?;
        }
        PlanCommand::Clarify {
            session,
            plan_id,
            revision,
            clarification_id,
            response,
        } => {
            let session = resolve_existing_session(&store, project_path, session.as_deref())?;
            let run_id = current_plan_run_id(&session)?;
            let run_id = append_shared_task_run_action(
                &store,
                &session,
                SharedSubmitTaskRunAction {
                    run_id,
                    action: SharedTaskRunAction::SubmitClarification {
                        plan_id,
                        revision,
                        clarification_id,
                        response: response.clone(),
                        responses: Vec::new(),
                    },
                },
            )
            .await?;
            let session_store = Arc::new(store.clone());
            let tools = Arc::new(build_engine_manager(project_path, config).await?);
            let model = build_model_gateway(project_path, config).await?;
            let permissions = Arc::new(CliPermissionEngine::new(
                config.permissions.authorization_level,
                config.permissions.auto_allow.clone(),
                config.permissions.rules.clone(),
            ));
            let runtime = AgentRuntime::new(
                model,
                session_store,
                tools,
                permissions,
                Arc::new(CliEventTransport),
                build_runtime_config(config),
            );
            let _outcome = runtime
                .resume_approved_plan(
                    RunAgentRequest {
                        session_id: session.id.clone(),
                        project_root: project_path.display().to_string(),
                        input: response,
                        attachments: Vec::new(),
                        run_id: Some(run_id),
                        sequence_start: None,
                    },
                    CancellationToken::new(),
                )
                .await?;
            let session = store.load(&session.id)?;
            let plan = session.plan.as_ref().context("clarified plan missing")?;
            print_task_plan(&session.id, plan, json_output)?;
        }
        PlanCommand::SelectOption {
            session,
            run_id,
            plan_id,
            revision,
            clarification_id,
            item_id,
            option_label,
        } => {
            let session = resolve_existing_session(&store, project_path, session.as_deref())?;
            let run_id = append_shared_task_run_action(
                &store,
                &session,
                SharedSubmitTaskRunAction {
                    run_id,
                    action: SharedTaskRunAction::SelectOption {
                        plan_id,
                        revision,
                        clarification_id,
                        item_id,
                        option_label: option_label.clone(),
                    },
                },
            )
            .await?;
            let session_store = Arc::new(store.clone());
            let tools = Arc::new(build_engine_manager(project_path, config).await?);
            let model = build_model_gateway(project_path, config).await?;
            let permissions = Arc::new(CliPermissionEngine::new(
                config.permissions.authorization_level,
                config.permissions.auto_allow.clone(),
                config.permissions.rules.clone(),
            ));
            let runtime = AgentRuntime::new(
                model,
                session_store,
                tools,
                permissions,
                Arc::new(CliEventTransport),
                build_runtime_config(config),
            );
            let _outcome = runtime
                .resume_approved_plan(
                    RunAgentRequest {
                        session_id: session.id.clone(),
                        project_root: project_path.display().to_string(),
                        input: option_label,
                        attachments: Vec::new(),
                        run_id: Some(run_id),
                        sequence_start: None,
                    },
                    CancellationToken::new(),
                )
                .await?;
            let session = store.load(&session.id)?;
            let plan = session
                .plan
                .as_ref()
                .context("clarified option plan missing")?;
            print_task_plan(&session.id, plan, json_output)?;
        }
        PlanCommand::Resume {
            session,
            plan_id,
            revision,
        } => {
            let session = resolve_existing_session(&store, project_path, session.as_deref())?;
            let Some(plan) = session.plan.as_ref() else {
                anyhow::bail!("no task plan for session {}", session.id.as_str());
            };
            let run_id = current_plan_run_id(&session)?;
            let run_id = resume_shared_task_run_action(
                &session,
                SharedSubmitTaskRunAction {
                    run_id,
                    action: SharedTaskRunAction::ResumePlan { plan_id, revision },
                },
            )?;
            let plan_goal = plan.goal.clone();
            let session_store = Arc::new(store.clone());
            let tools = Arc::new(build_engine_manager(project_path, config).await?);
            let model = build_model_gateway(project_path, config).await?;
            let permissions = Arc::new(CliPermissionEngine::new(
                config.permissions.authorization_level,
                config.permissions.auto_allow.clone(),
                config.permissions.rules.clone(),
            ));
            let runtime = AgentRuntime::new(
                model,
                session_store,
                tools,
                permissions,
                Arc::new(CliEventTransport),
                build_runtime_config(config),
            );
            let outcome = runtime
                .resume_approved_plan(
                    RunAgentRequest {
                        session_id: session.id.clone(),
                        project_root: project_path.display().to_string(),
                        input: plan_goal,
                        attachments: Vec::new(),
                        run_id: Some(run_id),
                        sequence_start: None,
                    },
                    CancellationToken::new(),
                )
                .await?;
            if json_output {
                print_json_value(json!({
                    "session": outcome.session_id.as_str(),
                    "run_id": outcome.run_id.as_str(),
                    "finish_reason": outcome.finish_reason,
                    "cancelled": outcome.cancelled,
                    "interrupted": outcome.interrupted
                }))?;
            }
        }
        PlanCommand::RetryFailedStep {
            session,
            run_id,
            plan_id,
            revision,
            step_id,
            reason,
        } => {
            let session = resolve_existing_session(&store, project_path, session.as_deref())?;
            let Some(plan) = session.plan.as_ref() else {
                anyhow::bail!("no task plan for session {}", session.id.as_str());
            };
            let plan_goal = plan.goal.clone();
            let run_id = append_shared_task_run_action(
                &store,
                &session,
                SharedSubmitTaskRunAction {
                    run_id,
                    action: SharedTaskRunAction::RetryFailedStep {
                        plan_id,
                        revision,
                        step_id,
                        reason,
                    },
                },
            )
            .await?;
            let session_store = Arc::new(store.clone());
            let tools = Arc::new(build_engine_manager(project_path, config).await?);
            let model = build_model_gateway(project_path, config).await?;
            let permissions = Arc::new(CliPermissionEngine::new(
                config.permissions.authorization_level,
                config.permissions.auto_allow.clone(),
                config.permissions.rules.clone(),
            ));
            let runtime = AgentRuntime::new(
                model,
                session_store,
                tools,
                permissions,
                Arc::new(CliEventTransport),
                build_runtime_config(config),
            );
            let outcome = runtime
                .resume_approved_plan(
                    RunAgentRequest {
                        session_id: session.id.clone(),
                        project_root: project_path.display().to_string(),
                        input: plan_goal,
                        attachments: Vec::new(),
                        run_id: Some(run_id),
                        sequence_start: None,
                    },
                    CancellationToken::new(),
                )
                .await?;
            if json_output {
                print_json_value(json!({
                    "session": outcome.session_id.as_str(),
                    "run_id": outcome.run_id.as_str(),
                    "finish_reason": outcome.finish_reason,
                    "cancelled": outcome.cancelled,
                    "interrupted": outcome.interrupted
                }))?;
            }
        }
        PlanCommand::Cancel {
            session,
            run_id,
            plan_id,
            revision,
            reason,
        } => {
            let session = resolve_existing_session(&store, project_path, session.as_deref())?;
            append_shared_task_run_action(
                &store,
                &session,
                SharedSubmitTaskRunAction {
                    run_id,
                    action: SharedTaskRunAction::CancelRun {
                        plan_id,
                        revision,
                        reason,
                    },
                },
            )
            .await?;
            let session = store.load(&session.id)?;
            let plan = session.plan.as_ref().context("cancelled plan missing")?;
            print_task_plan(&session.id, plan, json_output)?;
        }
    }
    Ok(())
}

fn current_plan_run_id(session: &Session) -> Result<String> {
    let plan = session
        .plan
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("no task plan for session {}", session.id.as_str()))?;
    let run_id = plan
        .run_id
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("task plan has no run_id"))?;
    Ok(run_id.as_str().to_owned())
}

async fn append_shared_task_run_action(
    store: &ConfiguredSessionStore,
    session: &Session,
    input: SharedSubmitTaskRunAction,
) -> Result<RunId> {
    match submit_shared_task_run_action(session, input)? {
        SharedSubmittedTaskRunAction::Append(action) => {
            let run_id = action.run_id.clone();
            action.append(store, &session.id).await?;
            Ok(run_id)
        }
        SharedSubmittedTaskRunAction::ResumePlan { .. } => {
            anyhow::bail!("task run action did not produce appendable events")
        }
    }
}

fn resume_shared_task_run_action(
    session: &Session,
    input: SharedSubmitTaskRunAction,
) -> Result<RunId> {
    match submit_shared_task_run_action(session, input)? {
        SharedSubmittedTaskRunAction::ResumePlan { run_id, .. } => Ok(run_id),
        SharedSubmittedTaskRunAction::Append(_) => {
            anyhow::bail!("task run action did not produce a resume request")
        }
    }
}

fn print_task_plan(session_id: &SessionId, plan: &TaskPlan, json_output: bool) -> Result<()> {
    if json_output {
        print_json_value(json!({"session": session_id.as_str(), "plan": plan}))?;
        return Ok(());
    }
    println!("session={}", session_id.as_str());
    println!("goal={}", plan.goal);
    println!("updated_at={}", plan.updated_at);
    for step in &plan.steps {
        println!("{}. {:?}: {}", step.id, step.status, step.title);
    }
    Ok(())
}

async fn handle_capabilities_command(
    project_path: &Path,
    config: &AppConfig,
    action: CapabilitiesCommand,
    json_output: bool,
) -> Result<()> {
    let registry = load_capability_registry(project_path, config).await?;
    match action {
        CapabilitiesCommand::List => print_capability_list(registry.report(), json_output),
        CapabilitiesCommand::Validate => {
            let diagnostics = validate_capability_report(registry.report());
            if json_output {
                print_json_value(json!({
                    "capabilities": registry.report().capabilities,
                    "diagnostics": diagnostics,
                    "valid": !diagnostics.iter().any(|diag| matches!(diag.severity, opend_core::CapabilityDiagnosticSeverity::Error)),
                }))?;
            } else if diagnostics.is_empty() {
                println!("capabilities=valid");
            } else {
                for diagnostic in diagnostics {
                    println!("{:?}: {}", diagnostic.severity, diagnostic.message);
                }
            }
            Ok(())
        }
        CapabilitiesCommand::Inspect { id } => {
            let Some(capability) = registry.inspect(&id) else {
                anyhow::bail!("capability not found: {id}");
            };
            if json_output {
                print_json_value(json!({"capability": capability}))?;
            } else {
                println!("id={}", capability.manifest.id);
                println!("name={}", capability.manifest.name);
                println!("type={:?}", capability.manifest.capability_type);
                println!("status={:?}", capability.manifest.status);
                println!("active_candidate={}", capability.active_candidate);
                for diagnostic in &capability.diagnostics {
                    println!("{:?}: {}", diagnostic.severity, diagnostic.message);
                }
            }
            Ok(())
        }
        CapabilitiesCommand::Drafts => print_capability_drafts(registry.report(), json_output),
        CapabilitiesCommand::Promote {
            id,
            trusted,
            confirm,
        } => promote_capability(
            config,
            registry.report(),
            &id,
            trusted,
            confirm,
            json_output,
        ),
        CapabilitiesCommand::Block { id, reason } => {
            block_capability(config, registry.report(), &id, &reason, json_output)
        }
        CapabilitiesCommand::Evals => print_capability_evals(config, json_output),
    }
}

async fn load_capability_registry(
    project_path: &Path,
    config: &AppConfig,
) -> Result<FileCapabilityRegistry> {
    let tools = build_engine_manager(project_path, config)
        .await?
        .list_tools();
    Ok(FileCapabilityRegistry::load(
        config.capabilities.directory.as_deref(),
        &tools,
    ))
}

fn print_capability_list(report: &CapabilityLoadReport, json_output: bool) -> Result<()> {
    if json_output {
        print_json_value(json!({
            "root": report.root,
            "capabilities": report.capabilities,
            "diagnostics": report.diagnostics,
        }))?;
        return Ok(());
    }
    if report.capabilities.is_empty() {
        println!("capabilities=none");
    }
    for capability in &report.capabilities {
        println!(
            "{} {:?} {:?} active={}",
            capability.manifest.id,
            capability.manifest.capability_type,
            capability.manifest.status,
            capability.active_candidate
        );
    }
    for diagnostic in &report.diagnostics {
        println!("{:?}: {}", diagnostic.severity, diagnostic.message);
    }
    Ok(())
}

fn print_capability_drafts(report: &CapabilityLoadReport, json_output: bool) -> Result<()> {
    let drafts = report
        .capabilities
        .iter()
        .filter(|capability| capability.manifest.status == CapabilityStatus::Draft)
        .collect::<Vec<_>>();
    if json_output {
        print_json_value(json!({"drafts": drafts}))?;
    } else if drafts.is_empty() {
        println!("drafts=none");
    } else {
        for capability in drafts {
            println!(
                "{} {:?} {:?}",
                capability.manifest.id,
                capability.manifest.capability_type,
                capability.manifest.risk_level
            );
        }
    }
    Ok(())
}

fn promote_capability(
    config: &AppConfig,
    report: &CapabilityLoadReport,
    id: &str,
    trusted: bool,
    confirm: bool,
    json_output: bool,
) -> Result<()> {
    let capability = report
        .capabilities
        .iter()
        .find(|capability| capability.manifest.id == id)
        .with_context(|| format!("capability not found: {id}"))?;
    let to_status = if trusted {
        CapabilityStatus::Trusted
    } else {
        CapabilityStatus::Verified
    };
    promotion_allowed(&CapabilityPromotionDecision {
        capability_id: id.to_owned(),
        from_status: capability.manifest.status,
        to_status,
        confirmed: confirm,
        reason: "cli promotion".to_owned(),
    })
    .map_err(anyhow::Error::msg)?;
    let root = capability_root_required(config)?;
    let manifest_path = safe_capability_manifest_path(&root, &capability.manifest_path)?;
    let trust_level = if trusted {
        CapabilityTrustLevel::Trusted
    } else {
        CapabilityTrustLevel::Verified
    };
    write_capability_status(&manifest_path, to_status, trust_level)?;
    if json_output {
        print_json_value(json!({"id": id, "status": to_status, "trust_level": trust_level}))?;
    } else {
        println!("capability.{id}.status={to_status:?}");
        println!("capability.{id}.trust_level={trust_level:?}");
    }
    Ok(())
}

fn block_capability(
    config: &AppConfig,
    report: &CapabilityLoadReport,
    id: &str,
    reason: &str,
    json_output: bool,
) -> Result<()> {
    let capability = report
        .capabilities
        .iter()
        .find(|capability| capability.manifest.id == id)
        .with_context(|| format!("capability not found: {id}"))?;
    promotion_allowed(&CapabilityPromotionDecision {
        capability_id: id.to_owned(),
        from_status: capability.manifest.status,
        to_status: CapabilityStatus::Blocked,
        confirmed: true,
        reason: reason.to_owned(),
    })
    .map_err(anyhow::Error::msg)?;
    let root = capability_root_required(config)?;
    let manifest_path = safe_capability_manifest_path(&root, &capability.manifest_path)?;
    write_capability_status(
        &manifest_path,
        CapabilityStatus::Blocked,
        CapabilityTrustLevel::Untrusted,
    )?;
    if json_output {
        print_json_value(json!({"id": id, "status": "blocked", "reason": reason}))?;
    } else {
        println!("capability.{id}.status=Blocked");
    }
    Ok(())
}

fn print_capability_evals(config: &AppConfig, json_output: bool) -> Result<()> {
    let root = capability_root_required(config)?;
    let eval_root = root.join("eval").join("results");
    let mut evals = Vec::new();
    if eval_root.is_dir() {
        for entry in fs::read_dir(&eval_root)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
                let text = fs::read_to_string(&path)?;
                match serde_json::from_str::<Value>(&text) {
                    Ok(value) => evals.push(value),
                    Err(error) => evals.push(json!({
                        "path": path.file_name().and_then(|name| name.to_str()).unwrap_or("<unknown>"),
                        "error": error.to_string()
                    })),
                }
            }
        }
    }
    if json_output {
        print_json_value(json!({"evals": evals}))?;
    } else if evals.is_empty() {
        println!("evals=none");
    } else {
        for eval in evals {
            println!(
                "eval run={} completed={}",
                eval.get("run_id")
                    .and_then(Value::as_str)
                    .unwrap_or("<unknown>"),
                eval.get("completed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            );
        }
    }
    Ok(())
}

fn capability_root_required(config: &AppConfig) -> Result<PathBuf> {
    config
        .capabilities
        .directory
        .clone()
        .context("capability directory is not configured")
}

fn safe_capability_manifest_path(root: &Path, manifest_path: &Path) -> Result<PathBuf> {
    let root = root.canonicalize()?;
    let path = manifest_path.canonicalize()?;
    if !path.starts_with(&root) {
        anyhow::bail!("capability manifest escapes configured capability directory");
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    if file_name != "capability.yaml" && file_name != "capability.json" {
        anyhow::bail!("capability manifest file name is not supported");
    }
    Ok(path)
}

fn write_capability_status(
    manifest_path: &Path,
    status: CapabilityStatus,
    trust_level: CapabilityTrustLevel,
) -> Result<()> {
    let text = fs::read_to_string(manifest_path)?;
    if manifest_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        let mut value: Value = serde_json::from_str(&text)?;
        let object = value
            .as_object_mut()
            .context("capability manifest must be a JSON object")?;
        object.insert("status".to_owned(), json!(capability_status_name(status)));
        object.insert(
            "trust_level".to_owned(),
            json!(capability_trust_level_name(trust_level)),
        );
        fs::write(manifest_path, serde_json::to_string_pretty(&value)?)?;
    } else {
        let mut value: Value = serde_yaml::from_str(&text)?;
        let object = value
            .as_object_mut()
            .context("capability manifest must be a mapping")?;
        object.insert("status".to_owned(), json!(capability_status_name(status)));
        object.insert(
            "trust_level".to_owned(),
            json!(capability_trust_level_name(trust_level)),
        );
        fs::write(manifest_path, serde_yaml::to_string(&value)?)?;
    }
    Ok(())
}

fn capability_status_name(status: CapabilityStatus) -> &'static str {
    match status {
        CapabilityStatus::Draft => "draft",
        CapabilityStatus::Verified => "verified",
        CapabilityStatus::Trusted => "trusted",
        CapabilityStatus::Blocked => "blocked",
        CapabilityStatus::Deprecated => "deprecated",
    }
}

fn capability_trust_level_name(trust_level: CapabilityTrustLevel) -> &'static str {
    match trust_level {
        CapabilityTrustLevel::Untrusted => "untrusted",
        CapabilityTrustLevel::Verified => "verified",
        CapabilityTrustLevel::Trusted => "trusted",
    }
}

async fn handle_search_command(
    project_path: &Path,
    config: &AppConfig,
    action: SearchCommand,
    json_output: bool,
) -> Result<()> {
    let report = search_status_report(project_path, config).await?;
    if json_output {
        print_json_value(json!({"search": report}))?;
        return Ok(());
    }
    print_search_status(&report, matches!(action, SearchCommand::Doctor));
    Ok(())
}

fn print_search_status(report: &Value, include_diagnostics: bool) {
    println!(
        "search.enabled={}",
        report["enabled"].as_bool().unwrap_or(false)
    );
    println!(
        "search.providers={}",
        report["providers"].as_array().map(Vec::len).unwrap_or(0)
    );
    if let Some(providers) = report["providers"].as_array() {
        for provider in providers {
            let health = if provider["health"].is_object() {
                format!(
                    " health={} diagnosis={}",
                    provider["health"]["healthy"].as_bool().unwrap_or(false),
                    provider["health"]["diagnosis"]
                        .as_str()
                        .unwrap_or("unknown")
                )
            } else {
                String::new()
            };
            println!(
                "  {} tier={} enabled={} ready={} diagnosis={}{}",
                provider["provider_id"].as_str().unwrap_or("unknown"),
                provider["tier"].as_str().unwrap_or("unknown"),
                provider["enabled"].as_bool().unwrap_or(false),
                provider["ready"].as_bool().unwrap_or(false),
                provider["diagnosis"].as_str().unwrap_or("unknown"),
                health
            );
        }
    }
    println!(
        "search.local.docs_roots={}",
        report["local_search"]["docs_roots_count"]
            .as_u64()
            .unwrap_or(0)
    );
    println!(
        "search.local.source_packs={}/{}",
        report["local_search"]["enabled_source_packs_count"]
            .as_u64()
            .unwrap_or(0),
        report["local_search"]["source_packs_count"]
            .as_u64()
            .unwrap_or(0)
    );
    let diagnostics = report["diagnostics"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    println!("search.diagnostics={}", diagnostics.len());
    if include_diagnostics {
        for diagnostic in diagnostics {
            println!(
                "  {} {}: {}",
                diagnostic["severity"].as_str().unwrap_or("info"),
                diagnostic["code"].as_str().unwrap_or("unknown"),
                diagnostic["summary"].as_str().unwrap_or("")
            );
            if let Some(action) = diagnostic["action"].as_str() {
                println!("    action={action}");
            }
        }
    }
}

fn print_error_diagnostic(diagnostic: &ErrorDiagnostic) {
    println!("category={}", diagnostic.category);
    println!(
        "taxonomy={}",
        error_taxonomy_for_category(&diagnostic.category)
    );
    println!("summary={}", diagnostic.summary);
    println!("likely_cause={}", diagnostic.likely_cause);
    println!("recommended_fix={}", diagnostic.recommended_fix);
    if let Some(config_path) = &diagnostic.config_path {
        println!("config_path={config_path}");
    }
}

fn last_error_path(project_path: &Path) -> PathBuf {
    project_path.join(".opend").join("last-error.json")
}

fn save_last_error(project_path: &Path, config: &AppConfig, error: &str) -> Result<()> {
    let path = last_error_path(project_path);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let redacted = redact_text(error);
    let paths = ConfigLoader::paths(Some(project_path))?;
    let diagnostic = explain_error_text(
        &redacted,
        paths.project.map(|path| path.display().to_string()),
        Some(paths.global.display().to_string()),
    );
    let value = json!({
        "error": redacted,
        "diagnostic": diagnostic,
        "model": config.model.resolved().default,
    });
    fs::write(&path, serde_json::to_string_pretty(&value)?)
        .with_context(|| format!("failed to write {}", path.display()))?;
    Ok(())
}

fn read_last_error(project_path: &Path) -> Result<Option<Value>> {
    let path = last_error_path(project_path);
    if !path.exists() {
        return Ok(None);
    }
    let text =
        fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
    Ok(Some(serde_json::from_str(&text)?))
}

async fn handle_doctor_command(
    project_path: &Path,
    config: &AppConfig,
    last_error: bool,
    json_output: bool,
) -> Result<()> {
    if json_output {
        let resolved_model = config.model.resolved();
        let paths = ConfigLoader::paths(Some(project_path))?;
        let session_store_status = match build_session_store(config) {
            Ok(_) => json!({"status": "ok"}),
            Err(error) => json!({"status": "error", "message": error.to_string()}),
        };
        let tool_status = match build_engine_manager(project_path, config).await {
            Ok(tools) => json!({"status": "ok", "count": tools.list_tools().len()}),
            Err(error) => json!({"status": "error", "message": error.to_string()}),
        };
        let last_error_value = if last_error {
            read_last_error(project_path)?
        } else {
            None
        };
        let report = model_diagnostic_report(project_path, config).await?;
        print_json_value(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "project": project_path.display().to_string(),
            "model": {
                "default": resolved_model.default,
                "active_provider": &config.model.active_provider,
                "active_model": &config.model.active_model,
                "api_base": resolved_model.api_base,
                "diagnostics": report,
            },
            "permission": format!("{:?}", config.permissions.mode),
            "cost": {
                "pricing": if config.model.pricing.contains_key(&resolved_model.default) { "known" } else { "unknown" }
            },
            "session": {
                "save_dir": &config.session.save_dir,
                "store": session_store_status
            },
            "config": {
                "global": paths.global.display().to_string(),
                "project": paths.project.map(|path| path.display().to_string())
            },
            "tools": tool_status,
            "last_error": last_error_value,
        }))?;
        return Ok(());
    }
    println!("opend {}", env!("CARGO_PKG_VERSION"));
    println!("project: {}", project_path.display());
    let resolved_model = config.model.resolved();
    println!("model: {}", resolved_model.default);
    if let Some(active_provider) = &config.model.active_provider {
        println!("model.active_provider={active_provider}");
    }
    if let Some(active_model) = &config.model.active_model {
        println!("model.active_model={active_model}");
    }
    if let Some(api_base) = &resolved_model.api_base {
        println!("model.api_base={api_base}");
    }
    println!("permission: {:?}", config.permissions.mode);
    if config.model.pricing.contains_key(&resolved_model.default) {
        println!("cost.pricing=known");
    } else {
        println!("cost.pricing=unknown");
    }
    println!("session.save_dir={}", config.session.save_dir);
    let paths = ConfigLoader::paths(Some(project_path))?;
    println!("config.global={}", paths.global.display());
    if let Some(project) = paths.project {
        println!("config.project={}", project.display());
    }
    match build_session_store(config) {
        Ok(_) => println!("session_store=ok"),
        Err(error) => println!("session_store=error {error}"),
    }
    match build_engine_manager(project_path, config).await {
        Ok(tools) => println!("tools={} loaded", tools.list_tools().len()),
        Err(error) => println!("tools=error {error}"),
    }
    report_model_settings(project_path, config).await;
    let report = model_diagnostic_report(project_path, config).await?;
    if !report.diagnostics.is_empty() {
        println!("model.diagnostics={}", report.diagnostics.len());
        for item in report.diagnostics {
            println!("model.{}={}", item.code, item.summary);
        }
    }
    if last_error {
        if let Some(value) = read_last_error(project_path)? {
            println!("last_error={}", serde_json::to_string(&value)?);
        } else {
            println!("last_error=none");
        }
    }
    Ok(())
}

fn resolve_existing_session(
    store: &ConfiguredSessionStore,
    project_path: &Path,
    query: Option<&str>,
) -> Result<Session> {
    if let Some(query) = query {
        if let Some(session) = store.find_session(query)? {
            return Ok(session);
        }
        anyhow::bail!("session not found: {query}");
    }
    store
        .resume_last(Some(&project_path.display().to_string()))?
        .context("no session found for project")
}

fn print_event_log_tail(
    store: &ConfiguredSessionStore,
    session_id: &SessionId,
    tail: usize,
) -> Result<()> {
    let path = store.event_log_path(session_id);
    if !path.exists() {
        println!("no event log for {}", session_id.as_str());
        return Ok(());
    }
    let text =
        fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
    let lines = text.lines().collect::<Vec<_>>();
    let start = lines.len().saturating_sub(tail);
    for line in &lines[start..] {
        println!("{}", redact_text(line));
    }
    Ok(())
}

fn compact_event_payload(session: &Session, config: &AppConfig) -> ContextCompactedPayload {
    let retained_message_count = compact_retained_message_count(session, config);
    let summary = compact_session_summary(session, retained_message_count);
    let redacted_summary = redact_text(&summary.summary);
    let available_tokens = config
        .context
        .max_tokens
        .saturating_sub(config.context.reserved_tokens);
    let estimated_tokens = estimate_text_tokens(&redacted_summary);

    ContextCompactedPayload {
        strategy: match config.context.trim_strategy {
            opend_config::TrimStrategy::SlidingWindow => "sliding_window".to_owned(),
            opend_config::TrimStrategy::Summary => "summary".to_owned(),
        },
        message_count: session.messages.len() as u64,
        retained_message_count: session.messages.len().min(retained_message_count) as u64,
        available_tokens,
        estimated_tokens,
        budget_trimmed: session.messages.len() > retained_message_count
            || estimated_tokens > available_tokens,
        summary: redacted_summary,
    }
}

fn compact_retained_message_count(session: &Session, config: &AppConfig) -> usize {
    let window = match config.context.trim_strategy {
        opend_config::TrimStrategy::SlidingWindow => 40,
        opend_config::TrimStrategy::Summary => 20,
    };
    session.messages.len().min(window)
}

fn estimate_text_tokens(text: &str) -> u32 {
    text.chars()
        .count()
        .div_ceil(4)
        .try_into()
        .unwrap_or(u32::MAX)
}

async fn append_compact_event(
    store: &ConfiguredSessionStore,
    session: &Session,
    payload: ContextCompactedPayload,
) -> Result<()> {
    let tail = store.session_events(SessionEventQuery {
        session_id: session.id.clone(),
        tail: Some(1),
    })?;
    let (run_id, sequence) = tail
        .events
        .last()
        .map(|event| (event.run_id.clone(), event.sequence + 1))
        .unwrap_or_else(|| (RunId::new(), 1));

    store
        .append_event(RuntimeEvent::new(
            run_id,
            session.id.clone(),
            sequence,
            EventPayload::ContextCompacted(payload),
        ))
        .await
        .map_err(Into::into)
}

async fn handle_migrate_sessions(config: &AppConfig, source: Option<&str>) -> Result<()> {
    let Some(source) = source else {
        println!("use `opend migrate-sessions --from <python-session-dir>`");
        return Ok(());
    };
    let store = build_session_store(config)?;
    let migrated = store.migrate_python_sessions(source)?;
    println!("migrated {} sessions", migrated.len());
    for id in migrated {
        println!("{}", id.as_str());
    }
    Ok(())
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "opend=info".into());

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .without_time()
        .init();
}

async fn report_model_settings(project_path: &Path, config: &AppConfig) {
    let scope = CredentialScope {
        project_path: Some(project_path.display().to_string()),
    };
    let resolved = config.model.resolved();
    let credential_provider = resolved
        .credential_provider
        .as_deref()
        .unwrap_or_else(|| resolved.provider.credential_provider_name());

    match resolve_credential(scope, credential_provider).await {
        Ok((credential, source)) => println!(
            "credential.{credential_provider}={} source={source}",
            credential.redacted()
        ),
        Err(_) if resolved.api_key.is_some() => {
            println!("credential.{credential_provider}=[REDACTED] source=config")
        }
        Err(_) => println!("credential.{credential_provider}=missing"),
    }
}

struct CliEventTransport;

#[async_trait::async_trait]
impl EventTransport for CliEventTransport {
    async fn publish(&self, event: RuntimeEvent) -> CoreResult<()> {
        match event.payload {
            EventPayload::TextDelta(payload) => {
                print!("{}", redact_text(&payload.text));
                let _ = io::stdout().flush();
            }
            EventPayload::EngineCallStarted(payload) => {
                println!("\n[engine: {}]", payload.engine_call.name);
            }
            EventPayload::PermissionRequest(payload) => {
                println!(
                    "[permission requested: mode={:?} risk={:?} dangerous={} {}]",
                    payload.mode,
                    payload.risk,
                    payload.dangerous,
                    payload.reason.unwrap_or_default()
                );
            }
            EventPayload::PermissionResolved(payload) => {
                println!("[permission: {:?}]", payload.decision);
            }
            EventPayload::EngineCallFinished(payload) => {
                if payload.result.is_success() {
                    println!("[engine result: ok]");
                } else {
                    println!(
                        "[engine result: error: {}]",
                        redact_text(payload.result.error_message().unwrap_or("unknown error"))
                    );
                }
            }
            EventPayload::UsageUpdated(payload) => {
                println!("[usage: {} tokens]", payload.usage.total_tokens);
            }
            EventPayload::ContextCompacted(payload) => {
                println!(
                    "[context compacted: strategy={} messages={} retained={} tokens={}/{} trimmed={}]",
                    payload.strategy,
                    payload.message_count,
                    payload.retained_message_count,
                    payload.estimated_tokens,
                    payload.available_tokens,
                    payload.budget_trimmed
                );
            }
            EventPayload::Interrupted(payload) => {
                println!(
                    "[interrupted: {}]",
                    redact_text(&payload.error.unwrap_or_else(|| "unknown".to_owned()))
                );
            }
            EventPayload::Error(payload) => {
                if let Some(envelope) = payload.envelope {
                    println!(
                        "[error: {:?}: {}]",
                        envelope.code,
                        redact_text(&envelope.message)
                    );
                } else {
                    println!("[error: {}]", redact_text(&payload.error));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

struct QuietEventTransport;

#[async_trait::async_trait]
impl EventTransport for QuietEventTransport {
    async fn publish(&self, _event: RuntimeEvent) -> CoreResult<()> {
        Ok(())
    }
}

struct CliPermissionEngine {
    authorization_level: AuthorizationLevel,
    auto_allow: HashSet<String>,
    rules: Vec<PermissionRule>,
}

impl CliPermissionEngine {
    fn new(
        authorization_level: AuthorizationLevel,
        auto_allow: Vec<String>,
        rules: Vec<PermissionRule>,
    ) -> Self {
        Self {
            authorization_level,
            auto_allow: auto_allow.into_iter().collect(),
            rules,
        }
    }
}

#[async_trait::async_trait]
impl PermissionEngine for CliPermissionEngine {
    async fn check(&self, request: PermissionRequest) -> PermissionResolution {
        if let Some(matched) = evaluate_permission_rules(&request, &self.rules, chrono::Utc::now())
        {
            return PermissionResolution::new(matched.decision)
                .with_scope(matched.scope)
                .with_matched_rule(matched.rule_id.clone())
                .with_reason(format!("matched permission rule {}", matched.rule_id));
        }
        // Full authorization: auto-approve everything.
        if self.authorization_level == AuthorizationLevel::Full {
            return PermissionResolution::allow()
                .with_scope(PermissionRuleScope::Global)
                .with_reason("allowed by full authorization");
        }
        // Auto-approve operations that the current mode considers safe.
        // unicode trigger removed
        // In Strict mode, skip mode-based auto-approve.
        if self.authorization_level != AuthorizationLevel::Strict {
            match request.mode {
                PermissionMode::Auto if !request.dangerous => {
                    return PermissionResolution::allow()
                        .with_scope(PermissionRuleScope::Global)
                        .with_reason("allowed by auto mode");
                }
                PermissionMode::Plan if request.risk == PermissionRisk::Read => {
                    return PermissionResolution::allow()
                        .with_scope(PermissionRuleScope::Global)
                        .with_reason("allowed by plan mode for read-only requests");
                }
                _ => {}
            }
        }
        // unicode trigger removed
        if should_auto_allow(&request, &self.auto_allow) {
            return PermissionResolution::allow()
                .with_scope(PermissionRuleScope::Global)
                .with_reason("allowed by configured auto-allow tool list");
        }
        prompt_permission(&request)
    }
}

fn should_auto_allow(request: &PermissionRequest, auto_allow: &HashSet<String>) -> bool {
    !request.dangerous
        && request
            .context
            .get("tool_name")
            .and_then(Value::as_str)
            .is_some_and(|name| auto_allow.contains(name))
}

fn prompt_permission(request: &PermissionRequest) -> PermissionResolution {
    println!("permission required: {}", action_summary(&request.action));
    println!("risk: {:?} dangerous={}", request.risk, request.dangerous);
    if let Some(reason) = &request.reason {
        println!("reason: {reason}");
    }
    if let Some(summary) = request.context.get("summary").and_then(Value::as_str) {
        println!("summary: {summary}");
    }
    print!("allow? [y/N] ");
    let _ = io::stdout().flush();
    let mut input = String::new();
    if io::stdin().read_line(&mut input).is_ok()
        && matches!(input.trim(), "y" | "Y" | "yes" | "YES")
    {
        return PermissionResolution::allow()
            .with_scope(PermissionRuleScope::Once)
            .with_reason("allowed by prompt");
    }
    PermissionResolution::deny()
        .with_scope(PermissionRuleScope::Once)
        .with_reason("denied by prompt")
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::{
        Action, ErrorCode, PermissionDecision, PermissionRuleAction, PermissionRuleEffect,
    };

    #[test]
    fn parses_slash_commands() {
        assert_eq!(parse_slash_command("/help"), Some(SlashCommand::Help));
        assert_eq!(parse_slash_command("/q"), Some(SlashCommand::Exit));
        assert_eq!(
            parse_slash_command("/mode auto"),
            Some(SlashCommand::Mode(Some("auto".to_owned())))
        );
        assert_eq!(
            parse_slash_command("/diff a.txt b.txt"),
            Some(SlashCommand::Diff {
                path: "a.txt".to_owned(),
                new_path: "b.txt".to_owned(),
            })
        );
        assert_eq!(
            parse_slash_command("/log 10"),
            Some(SlashCommand::Log(Some(10)))
        );
        assert_eq!(
            parse_slash_command("/attach docs/brief.txt"),
            Some(SlashCommand::Attach("docs/brief.txt".to_owned()))
        );
        assert_eq!(
            parse_slash_command("/attachments"),
            Some(SlashCommand::Attachments)
        );
        assert_eq!(
            parse_slash_command("/clear-attachments"),
            Some(SlashCommand::ClearAttachments)
        );
        assert_eq!(
            parse_slash_command("/restore abc"),
            Some(SlashCommand::Restore("abc".to_owned()))
        );
        assert_eq!(parse_slash_command("hello"), None);
    }

    #[test]
    fn parses_productized_cli_commands() {
        let json_doctor = Cli::try_parse_from(["opend", "--json", "doctor"]).unwrap();
        assert!(json_doctor.json);
        assert!(matches!(json_doctor.command, Some(Command::Doctor { .. })));

        let search_status = Cli::try_parse_from(["opend", "search", "status"]).unwrap();
        assert!(matches!(
            search_status.command,
            Some(Command::Search {
                action: SearchCommand::Status
            })
        ));

        let search_doctor = Cli::try_parse_from(["opend", "--json", "search", "doctor"]).unwrap();
        assert!(search_doctor.json);
        assert!(matches!(
            search_doctor.command,
            Some(Command::Search {
                action: SearchCommand::Doctor
            })
        ));

        let config_get = Cli::try_parse_from(["opend", "config", "get", "model.default"]).unwrap();
        assert!(matches!(
            config_get.command,
            Some(Command::Config {
                action: Some(ConfigCommand::Get { .. }),
                ..
            })
        ));

        let sessions = Cli::try_parse_from(["opend", "sessions", "--limit", "5"]).unwrap();
        assert!(matches!(
            sessions.command,
            Some(Command::Sessions { limit: 5 })
        ));

        let run = Cli::try_parse_from([
            "opend",
            "run",
            "implement feature",
            "--timeout",
            "300",
            "--project",
            ".",
            "--permission",
            "ask",
        ])
        .unwrap();
        assert_eq!(run.project.as_deref(), Some("."));
        assert!(matches!(run.permission, Some(PermissionModeArg::Ask)));
        assert!(matches!(
            run.command,
            Some(Command::Run {
                input,
                timeout: Some(300),
                ..
            }) if input == "implement feature"
        ));

        let run_with_attach = Cli::try_parse_from([
            "opend",
            "run",
            "review attachments",
            "--attach",
            "docs/brief.txt",
            "--attach",
            "image.png",
        ])
        .unwrap();
        assert!(matches!(
            run_with_attach.command,
            Some(Command::Run {
                input,
                attach,
                ..
            }) if input == "review attachments"
                && attach == vec!["docs/brief.txt".to_owned(), "image.png".to_owned()]
        ));

        let logs = Cli::try_parse_from(["opend", "logs", "--tail", "10"]).unwrap();
        assert!(matches!(logs.command, Some(Command::Logs { tail: 10, .. })));

        let history = Cli::try_parse_from(["opend", "history", "--events", "10"]).unwrap();
        assert!(matches!(
            history.command,
            Some(Command::History { events: 10, .. })
        ));

        let export = Cli::try_parse_from([
            "opend",
            "export-session",
            "--session",
            "abc",
            "--output",
            "session.json",
        ])
        .unwrap();
        assert!(matches!(
            export.command,
            Some(Command::ExportSession { .. })
        ));

        let import =
            Cli::try_parse_from(["opend", "import-session", "--input", "session.json"]).unwrap();
        assert!(matches!(
            import.command,
            Some(Command::ImportSession {
                overwrite: false,
                ..
            })
        ));

        let compact_events = Cli::try_parse_from([
            "opend",
            "session",
            "compact-events",
            "--session",
            "abc",
            "--apply",
        ])
        .unwrap();
        assert!(matches!(
            compact_events.command,
            Some(Command::Session {
                action: SessionCommand::CompactEvents {
                    session: Some(id),
                    apply: true,
                    ..
                }
            }) if id == "abc"
        ));

        let credentials =
            Cli::try_parse_from(["opend", "credentials", "status", "openai-compatible"]).unwrap();
        assert!(matches!(
            credentials.command,
            Some(Command::Credentials {
                action: CredentialCommand::Status { .. }
            })
        ));

        let model = Cli::try_parse_from(["opend", "model", "calibrate", "--apply"]).unwrap();
        assert!(matches!(
            model.command,
            Some(Command::Model {
                action: ModelCommand::Calibrate { apply: true }
            })
        ));

        let errors = Cli::try_parse_from(["opend", "errors", "explain", "--text", "bad"]).unwrap();
        assert!(matches!(
            errors.command,
            Some(Command::Errors {
                action: ErrorsCommand::Explain { .. }
            })
        ));

        let select_option = Cli::try_parse_from([
            "opend",
            "plan",
            "select-option",
            "--run-id",
            "run-1",
            "--plan-id",
            "plan-1",
            "--revision",
            "1",
            "--clarification-id",
            "clarify-1",
            "--option-label",
            "Proceed",
        ])
        .unwrap();
        assert!(matches!(
            select_option.command,
            Some(Command::Plan {
                action: PlanCommand::SelectOption {
                    run_id,
                    plan_id,
                    revision: 1,
                    clarification_id,
                    option_label,
                    ..
                }
            }) if run_id == "run-1"
                && plan_id == "plan-1"
                && clarification_id == "clarify-1"
                && option_label == "Proceed"
        ));

        let retry_failed_step = Cli::try_parse_from([
            "opend",
            "plan",
            "retry-failed-step",
            "--run-id",
            "run-1",
            "--plan-id",
            "plan-1",
            "--revision",
            "1",
            "--step-id",
            "step-2",
            "--reason",
            "retry after fixing setup",
        ])
        .unwrap();
        assert!(matches!(
            retry_failed_step.command,
            Some(Command::Plan {
                action: PlanCommand::RetryFailedStep {
                    run_id,
                    plan_id,
                    revision: 1,
                    step_id,
                    reason: Some(reason),
                    ..
                }
            }) if run_id == "run-1"
                && plan_id == "plan-1"
                && step_id == "step-2"
                && reason == "retry after fixing setup"
        ));

        let plan = Cli::try_parse_from([
            "opend",
            "plan",
            "cancel",
            "--run-id",
            "run-1",
            "--plan-id",
            "plan-1",
            "--revision",
            "1",
        ])
        .unwrap();
        assert!(matches!(
            plan.command,
            Some(Command::Plan {
                action: PlanCommand::Cancel {
                    run_id,
                    plan_id,
                    revision: 1,
                    ..
                }
            }) if run_id == "run-1" && plan_id == "plan-1"
        ));

        let capabilities =
            Cli::try_parse_from(["opend", "capabilities", "inspect", "cap-a"]).unwrap();
        assert!(matches!(
            capabilities.command,
            Some(Command::Capabilities {
                action: CapabilitiesCommand::Inspect { id }
            }) if id == "cap-a"
        ));

        let drafts = Cli::try_parse_from(["opend", "capabilities", "drafts"]).unwrap();
        assert!(matches!(
            drafts.command,
            Some(Command::Capabilities {
                action: CapabilitiesCommand::Drafts
            })
        ));

        let promote =
            Cli::try_parse_from(["opend", "capabilities", "promote", "cap-a", "--confirm"])
                .unwrap();
        assert!(matches!(
            promote.command,
            Some(Command::Capabilities {
                action: CapabilitiesCommand::Promote {
                    id,
                    confirm: true,
                    ..
                }
            }) if id == "cap-a"
        ));

        let block = Cli::try_parse_from([
            "opend",
            "capabilities",
            "block",
            "cap-a",
            "--reason",
            "unsafe",
        ])
        .unwrap();
        assert!(matches!(
            block.command,
            Some(Command::Capabilities {
                action: CapabilitiesCommand::Block { id, reason }
            }) if id == "cap-a" && reason == "unsafe"
        ));

        let evals = Cli::try_parse_from(["opend", "capabilities", "evals"]).unwrap();
        assert!(matches!(
            evals.command,
            Some(Command::Capabilities {
                action: CapabilitiesCommand::Evals
            })
        ));
    }

    #[test]
    fn parses_permission_mode_values() {
        assert_eq!(parse_permission_mode("ask").unwrap(), PermissionMode::Ask);
        assert_eq!(parse_permission_mode("plan").unwrap(), PermissionMode::Plan);
        assert_eq!(parse_permission_mode("auto").unwrap(), PermissionMode::Auto);
        assert!(parse_permission_mode("bad").is_err());
    }

    #[test]
    fn cli_error_envelope_classifies_known_paths() {
        let invalid = anyhow::anyhow!("unknown config key: model.missing");
        let not_found = anyhow::anyhow!("session not found: abc");
        let timeout = anyhow::anyhow!("run timed out after 300 seconds");

        assert_eq!(cli_error_envelope(&invalid).code, ErrorCode::InvalidInput);
        assert_eq!(cli_error_envelope(&not_found).code, ErrorCode::NotFound);
        assert_eq!(cli_error_envelope(&timeout).code, ErrorCode::Runtime);
    }

    #[test]
    fn capabilities_list_without_config_is_empty_and_warns() {
        let report = CapabilityLoadReport {
            root: None,
            capabilities: Vec::new(),
            diagnostics: vec![opend_core::CapabilityDiagnostic {
                severity: opend_core::CapabilityDiagnosticSeverity::Warning,
                path: None,
                capability_id: None,
                message: "capability directory is not configured".to_owned(),
            }],
        };

        assert!(report.capabilities.is_empty());
        assert!(report
            .diagnostics
            .iter()
            .any(|diag| diag.message.contains("not configured")));
    }

    #[test]
    fn timeout_error_prefers_outcome_state_over_elapsed_timer() {
        let completed = opend_core::RunOutcome {
            run_id: RunId::new(),
            session_id: SessionId::from("session-1"),
            message: None,
            finish_reason: Some("stop".to_owned()),
            cancelled: false,
            interrupted: false,
        };
        let cancelled = opend_core::RunOutcome {
            run_id: RunId::new(),
            session_id: SessionId::from("session-1"),
            message: None,
            finish_reason: None,
            cancelled: true,
            interrupted: false,
        };
        let interrupted = opend_core::RunOutcome {
            run_id: RunId::new(),
            session_id: SessionId::from("session-1"),
            message: None,
            finish_reason: None,
            cancelled: false,
            interrupted: true,
        };

        assert!(timeout_error(Some(300), true, Some(&completed)).is_none());
        let cancelled_error = timeout_error(Some(300), true, Some(&cancelled)).unwrap();
        assert_eq!(cancelled_error.code, ErrorCode::Runtime);
        assert!(cancelled_error
            .message
            .contains("run timed out after 300 seconds"));
        let interrupted_error = timeout_error(Some(300), true, Some(&interrupted)).unwrap();
        assert_eq!(interrupted_error.code, ErrorCode::Runtime);
        assert!(timeout_error(Some(300), true, None).is_none());
        assert!(timeout_error(Some(300), false, Some(&cancelled)).is_none());
    }

    #[test]
    fn run_status_prefers_outcome_over_timeout_error() {
        let completed = opend_core::RunOutcome {
            run_id: RunId::new(),
            session_id: SessionId::from("session-1"),
            message: None,
            finish_reason: Some("stop".to_owned()),
            cancelled: false,
            interrupted: false,
        };
        let cancelled = opend_core::RunOutcome {
            run_id: RunId::new(),
            session_id: SessionId::from("session-1"),
            message: None,
            finish_reason: None,
            cancelled: true,
            interrupted: false,
        };

        assert_eq!(run_status(Some(&completed)), "complete");
        assert_eq!(run_status(Some(&cancelled)), "cancelled");
        assert_eq!(run_status(None), "failed");
    }

    #[test]
    fn tool_runtime_config_uses_app_config_limits() {
        let mut config = AppConfig::default();
        config.context.max_file_size = 1234;
        config.context.max_output_lines = 12;
        config.permissions.denied_commands = vec!["danger".to_owned()];

        let runtime_config = opend_app::tool_runtime_config(Path::new("."), &config);

        assert_eq!(runtime_config.max_file_size, 1234);
        assert_eq!(runtime_config.max_output_lines, 12);
        assert_eq!(runtime_config.denied_command_patterns, vec!["danger"]);
    }

    #[tokio::test]
    async fn search_status_report_marks_disabled_general_providers() {
        let mut config = AppConfig::default();
        for provider in config.tools.web.providers.values_mut() {
            provider.enabled = false;
        }

        let report = search_status_report(Path::new("."), &config).await.unwrap();

        assert_eq!(report["tool"], "search_provider_status");
        assert!(report["local_search"]["workspace"]["enabled"]
            .as_bool()
            .unwrap_or(false));
        assert!(report["providers"]
            .as_array()
            .is_some_and(|providers| providers
                .iter()
                .any(|provider| provider["provider_id"] == "searxng")));
        assert!(report["diagnostics"].as_array().is_some_and(|diagnostics| {
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic["code"] == "no_general_provider_configured")
        }));
    }

    /// Mode controls what is auto-approved, never what is auto-denied.
    /// Plan+read and Auto+safe are approved immediately.
    /// Plan+write and Auto+dangerous forward to the interactive prompt;
    /// in a non-tty test environment stdin returns EOF which defaults to Deny.
    #[tokio::test]
    async fn permission_modes_respect_risk() {
        let engine = CliPermissionEngine::new(AuthorizationLevel::Auto, Vec::new(), Vec::new());
        let read = PermissionRequest {
            id: opend_protocol::RequestId::from("request-1"),
            action: Action::Read {
                target: "README.md".to_owned(),
            },
            mode: PermissionMode::Plan,
            risk: PermissionRisk::Read,
            dangerous: false,
            reason: None,
            context: Default::default(),
        };
        let mut write = read.clone();
        write.action = Action::Write {
            path: "README.md".to_owned(),
        };
        write.risk = PermissionRisk::Write;
        let mut safe_auto = read.clone();
        safe_auto.mode = PermissionMode::Auto;

        // Reads in Plan mode are auto-approved.
        assert_eq!(engine.check(read).await.decision, PermissionDecision::Allow);
        // Non-dangerous operations in Auto mode are auto-approved.
        assert_eq!(
            engine.check(safe_auto).await.decision,
            PermissionDecision::Allow
        );
        // Plan+write reaches the interactive prompt; stdin is not a tty in
        // tests so read_line returns EOF and the prompt defaults to Deny.
        assert_eq!(engine.check(write).await.decision, PermissionDecision::Deny);
    }

    #[tokio::test]
    async fn ask_mode_auto_allows_configured_tools() {
        let engine = CliPermissionEngine::new(
            AuthorizationLevel::Auto,
            vec!["read_file".to_owned()],
            Vec::new(),
        );
        let request = PermissionRequest {
            id: opend_protocol::RequestId::from("request-read"),
            action: Action::Read {
                target: "pom.xml".to_owned(),
            },
            mode: PermissionMode::Ask,
            risk: PermissionRisk::Read,
            dangerous: false,
            reason: None,
            context: json!({"tool_name": "read_file"}),
        };

        assert_eq!(
            engine.check(request).await.decision,
            PermissionDecision::Allow
        );
    }

    #[tokio::test]
    async fn permission_rule_resolution_records_metadata() {
        let engine = CliPermissionEngine::new(
            AuthorizationLevel::Auto,
            Vec::new(),
            vec![PermissionRule {
                id: "deny-writes".to_owned(),
                effect: PermissionRuleEffect::Deny,
                scope: PermissionRuleScope::Session,
                expires_at: None,
                tool: None,
                action: Some(PermissionRuleAction::Write),
                path_pattern: None,
                command_pattern: None,
                risk_max: None,
            }],
        );
        let request = PermissionRequest {
            id: opend_protocol::RequestId::from("request-write"),
            action: Action::Write {
                path: "README.md".to_owned(),
            },
            mode: PermissionMode::Ask,
            risk: PermissionRisk::Write,
            dangerous: false,
            reason: None,
            context: Value::Null,
        };

        let resolution = engine.check(request).await;

        assert_eq!(resolution.decision, PermissionDecision::Deny);
        assert_eq!(resolution.scope, PermissionRuleScope::Session);
        assert_eq!(resolution.matched_rule.as_deref(), Some("deny-writes"));
    }

    #[test]
    fn compact_payload_uses_trim_strategy_and_redacts_summary() {
        let mut config = AppConfig::default();
        config.context.max_tokens = 200;
        config.context.reserved_tokens = 20;
        config.context.trim_strategy = opend_config::TrimStrategy::Summary;

        let mut session = Session {
            id: SessionId::from("session-1"),
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
            project_path: ".".to_owned(),
            messages: Vec::new(),
            usage: Default::default(),
            model_name: "gpt-test".to_owned(),
            cost_usd: 0.0,
            plan: None,
            active_run_id: None,
            runs: Vec::new(),
            runtime_state: serde_json::Value::Null,
        };
        for index in 0..25 {
            session.messages.push(opend_protocol::SessionMessage {
                message: opend_protocol::Message {
                    role: opend_protocol::MessageRole::User,
                    content: Some(format!("message {index} api_key=sk-secret123456789")),
                    reasoning_content: None,
                    attachments: Vec::new(),
                    tool_calls: Vec::new(),
                    engine_call_id: None,
                },
                timestamp: chrono::Utc::now(),
                metadata: Value::Null,
            });
        }

        let payload = compact_event_payload(&session, &config);

        assert_eq!(payload.strategy, "summary");
        assert_eq!(payload.message_count, 25);
        assert_eq!(payload.retained_message_count, 20);
        assert_eq!(payload.available_tokens, 180);
        assert!(payload.budget_trimmed);
        assert!(payload.summary.contains("[REDACTED]"));
        assert!(!payload.summary.contains("sk-secret123456789"));
    }
}
