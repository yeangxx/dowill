use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use opend_app::{
    action_summary, build_model_provider as build_shared_model_provider, cli_error_envelope,
    cost_ledger, credential_source as shared_credential_source, parse_config_cli_value,
    set_nested_value, tool_runtime_config, CredentialScopeMode,
};
use opend_config::{
    diagnose_model_config, explain_error_text, AppConfig, ConfigLoader, ErrorDiagnostic,
    ModelDiagnosticReport,
};
use opend_core::{
    compact_session_summary, AgentRuntime, CoreResult, EventTransport, PermissionEngine,
    RunAgentRequest, RuntimeConfig, SessionStore, ToolRegistry,
};
use opend_credentials::{
    redact_text, resolve_credential, Credential, CredentialScope, CredentialStore,
    KeychainCredentialStore,
};
use opend_model::OpenAICompatibleProvider;
use opend_protocol::{
    CheckpointId, CreateSession, EventPayload, PermissionDecision, PermissionMode,
    PermissionRequest, PermissionRisk, RuntimeEvent, Session, SessionId, SessionQuery, TaskPlan,
    TaskPlanStatus, TaskPlanStep,
};
use opend_session::{
    CheckpointTrigger, ImportBundleOptions, LocalSessionStore, SessionBundle, SessionHistoryQuery,
};
use opend_tools::{BuiltInToolRegistry, ProjectToolRegistry};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Parser)]
#[command(name = "opend", version, about = "OpenD Rust CLI")]
struct Cli {
    #[arg(long, global = true)]
    json: bool,
    #[arg(long)]
    project: Option<String>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    permission: Option<PermissionModeArg>,
    #[arg(long)]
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
    Doctor {
        #[arg(long)]
        last_error: bool,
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
enum PlanCommand {
    Create {
        goal: String,
    },
    Show {
        #[arg(long)]
        session: Option<String>,
    },
    Update {
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        step: u64,
        #[arg(long)]
        status: PlanStatusArg,
    },
    Clear {
        #[arg(long)]
        session: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum PlanStatusArg {
    Pending,
    Running,
    Done,
    Failed,
}

impl From<PlanStatusArg> for TaskPlanStatus {
    fn from(value: PlanStatusArg) -> Self {
        match value {
            PlanStatusArg::Pending => TaskPlanStatus::Pending,
            PlanStatusArg::Running => TaskPlanStatus::Running,
            PlanStatusArg::Done => TaskPlanStatus::Done,
            PlanStatusArg::Failed => TaskPlanStatus::Failed,
        }
    }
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
        config.model.default = model;
    }
    if let Some(permission) = cli.permission {
        config.permissions.mode = permission.into();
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
        Some(Command::Doctor { last_error }) => {
            handle_doctor_command(&project_path, &config, last_error, json_output).await
        }
        Some(Command::MigrateSessions { from }) => {
            handle_migrate_sessions(&config, from.as_deref()).await
        }
        None => run_interactive(project_path, config, cli.resume.as_deref()).await,
    }
}

async fn run_interactive(
    project_path: PathBuf,
    mut config: AppConfig,
    resume: Option<&str>,
) -> Result<()> {
    let session_store = Arc::new(LocalSessionStore::new(&config.session.save_dir)?);
    let mut session = resolve_session(&session_store, &project_path, &config, resume).await?;
    let tools =
        Arc::new(ProjectToolRegistry::new(tool_runtime_config(&project_path, &config)).await?);
    let model = Arc::new(build_model_provider(&project_path, &config).await?);
    let permissions = Arc::new(CliPermissionEngine::new(
        config.permissions.auto_allow.clone(),
    ));
    let events = Arc::new(CliEventTransport);
    let resolved_model = config.model.resolved();
    let runtime = AgentRuntime::new(
        model,
        session_store.clone(),
        tools,
        permissions,
        events,
        RuntimeConfig {
            permission_mode: config.permissions.mode,
            temperature: Some(resolved_model.temperature),
            max_tokens: Some(resolved_model.max_tokens),
            cost_ledger: cost_ledger(&config),
            ..RuntimeConfig::default()
        },
    );

    println!("OpenD {}", env!("CARGO_PKG_VERSION"));
    println!("project: {}", project_path.display());
    println!("session: {}", session.id.as_str());
    println!("model: {}", config.model.default);
    println!("permission: {:?}", config.permissions.mode);
    println!("type /help for commands, /exit to quit");

    let mut input = String::new();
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
            )
            .await?
            {
                break;
            }
            continue;
        }

        let outcome = match runtime
            .run_agent(
                RunAgentRequest {
                    session_id: session.id.clone(),
                    project_root: project_path.display().to_string(),
                    input: text.to_owned(),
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
    store: &LocalSessionStore,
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
            model_name: config.model.default.clone(),
        })
        .await
        .map_err(Into::into)
}

async fn build_model_provider(
    project_path: &Path,
    config: &AppConfig,
) -> Result<OpenAICompatibleProvider> {
    build_shared_model_provider(project_path, config, CredentialScopeMode::Project, || {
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
    let tools = BuiltInToolRegistry::new(tool_runtime_config(project_path, config))?.list_tools();
    Ok(diagnose_model_config(config, credential_source, &tools))
}

async fn credential_source(project_path: &Path, config: &AppConfig) -> String {
    shared_credential_source(project_path, config, CredentialScopeMode::Project).await
}

fn print_model_report(report: &ModelDiagnosticReport) {
    println!(
        "active_profile={}",
        report.active_profile.as_deref().unwrap_or("<none>")
    );
    println!("resolved_model={}", report.resolved_model);
    println!(
        "api_base={}",
        report.api_base.as_deref().unwrap_or("<default>")
    );
    println!("credential.source={}", report.credential_source);
    println!("temperature={}", report.temperature);
    println!("max_tokens={}", report.max_tokens);
    println!("profiles={}", report.profiles.len());
    for profile in &report.profiles {
        println!(
            "  {}{} model={} api_base={} api_key={}",
            profile.name,
            if profile.active { " *" } else { "" },
            profile.model,
            profile.api_base.as_deref().unwrap_or("<default>"),
            if profile.has_api_key {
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
        if let Some(active_profile) = &calibration.active_profile {
            println!("calibration.suggested_active_profile={active_profile}");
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
                if let Some(active_profile) = calibration.active_profile {
                    set_project_config_value(
                        project_path,
                        "model.active_profile",
                        &active_profile,
                    )?;
                    if !json_output {
                        println!("applied model.active_profile={active_profile}");
                    }
                }
            } else if !json_output && report.calibration.is_some() {
                println!("run `opend model calibrate --apply` to apply the suggested fix");
            }
        }
        ModelCommand::Test { profile } => {
            let mut config = config.clone();
            if let Some(profile) = profile {
                if !config.model.profiles.contains_key(&profile) {
                    anyhow::bail!("model profile not found: {profile}");
                }
                config.model.active_profile = Some(profile);
            }
            let provider = build_model_provider(project_path, &config).await?;
            let tools =
                BuiltInToolRegistry::new(tool_runtime_config(project_path, &config))?.list_tools();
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
    store: &LocalSessionStore,
    session: &mut Session,
) -> Result<bool> {
    match command {
        SlashCommand::Help => print_help(),
        SlashCommand::Exit => return Ok(true),
        SlashCommand::Clear => print!("\x1B[2J\x1B[1;1H"),
        SlashCommand::Cost => {
            let loaded = store.load(&session.id)?;
            println!(
                "tokens={} prompt={} completion={} cost_usd={:.6}",
                loaded.usage.total_tokens,
                loaded.usage.prompt_tokens,
                loaded.usage.completion_tokens,
                loaded.cost_usd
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
                config.model.default = value;
            }
            println!("model: {}", config.model.default);
        }
        SlashCommand::Compact => {
            let loaded = store.load(&session.id)?;
            let summary = compact_session_summary(&loaded, 40);
            println!("{}", summary.summary);
        }
        SlashCommand::Diff { path, new_path } => {
            if path.is_empty() || new_path.is_empty() {
                println!("usage: /diff <path> <new_path>");
                return Ok(false);
            }
            let tools = BuiltInToolRegistry::new(tool_runtime_config(project_path, config))?;
            let result = tools
                .execute_named("show_diff", json!({"path": path, "new_path": new_path}))
                .await;
            if result.success {
                println!("{}", result.output);
            } else {
                println!("diff failed: {}", result.error.unwrap_or_default());
            }
        }
        SlashCommand::Log(tail) => {
            print_event_log_tail(store, &session.id, tail.unwrap_or(40))?;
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
            println!("model: {}", config.model.default);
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
    if json_output {
        print_json_value(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "project": project_path.display().to_string(),
            "resume": resume,
            "model": &config.model.default,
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
    println!("model: {}", config.model.default);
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
    println!("model.default={}", config.model.default);
    if let Some(active_profile) = &config.model.active_profile {
        println!("model.active_profile={active_profile}");
    }
    if let Some(api_base) = &config.model.api_base {
        println!("model.api_base={api_base}");
    }
    println!("model.temperature={}", config.model.temperature);
    println!("model.max_tokens={}", config.model.max_tokens);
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
    let store = LocalSessionStore::new(&config.session.save_dir)?;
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
    let store = LocalSessionStore::new(&config.session.save_dir)?;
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
    let store = LocalSessionStore::new(&config.session.save_dir)?;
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
    let store = LocalSessionStore::new(&config.session.save_dir)?;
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
    let store = LocalSessionStore::new(&config.session.save_dir)?;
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
    let store = LocalSessionStore::new(&config.session.save_dir)?;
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
    let store = LocalSessionStore::new(&config.session.save_dir)?;
    match action {
        PlanCommand::Create { goal } => {
            let session = resolve_session(&store, project_path, config, None).await?;
            let plan = TaskPlan {
                goal: goal.clone(),
                steps: vec![TaskPlanStep {
                    id: 1,
                    title: goal,
                    status: TaskPlanStatus::Pending,
                }],
                updated_at: chrono::Utc::now(),
            };
            let plan = store.set_task_plan(&session.id, plan)?;
            print_task_plan(&session.id, &plan, json_output)?;
        }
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
        PlanCommand::Update {
            session,
            step,
            status,
        } => {
            let session = resolve_existing_session(&store, project_path, session.as_deref())?;
            let plan = store.update_task_plan_step(&session.id, step, status.into())?;
            print_task_plan(&session.id, &plan, json_output)?;
        }
        PlanCommand::Clear { session } => {
            let session = resolve_existing_session(&store, project_path, session.as_deref())?;
            store.clear_task_plan(&session.id)?;
            if json_output {
                print_json_value(
                    json!({"session": session.id.as_str(), "plan": null, "cleared": true}),
                )?;
            } else {
                println!("plan=cleared session={}", session.id.as_str());
            }
        }
    }
    Ok(())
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

fn print_error_diagnostic(diagnostic: &ErrorDiagnostic) {
    println!("category={}", diagnostic.category);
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
        let session_store_status = match LocalSessionStore::new(&config.session.save_dir) {
            Ok(_) => json!({"status": "ok"}),
            Err(error) => json!({"status": "error", "message": error.to_string()}),
        };
        let tool_status =
            match ProjectToolRegistry::new(tool_runtime_config(project_path, config)).await {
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
                "active_profile": &config.model.active_profile,
                "api_base": resolved_model.api_base,
                "diagnostics": report,
            },
            "permission": format!("{:?}", config.permissions.mode),
            "cost": {
                "pricing": if config.model.pricing.contains_key(&config.model.resolved().default) { "known" } else { "unknown" }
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
    if let Some(active_profile) = &config.model.active_profile {
        println!("model.active_profile={active_profile}");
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
    match LocalSessionStore::new(&config.session.save_dir) {
        Ok(_) => println!("session_store=ok"),
        Err(error) => println!("session_store=error {error}"),
    }
    match ProjectToolRegistry::new(tool_runtime_config(project_path, config)).await {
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
    store: &LocalSessionStore,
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
    store: &LocalSessionStore,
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

async fn handle_migrate_sessions(config: &AppConfig, source: Option<&str>) -> Result<()> {
    let Some(source) = source else {
        println!("use `opend migrate-sessions --from <python-session-dir>`");
        return Ok(());
    };
    let store = LocalSessionStore::new(&config.session.save_dir)?;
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

    match resolve_credential(scope, "openai-compatible").await {
        Ok((credential, source)) => println!(
            "credential.openai-compatible={} source={source}",
            credential.redacted()
        ),
        Err(_) if config.model.resolved().api_key.is_some() => {
            println!("credential.openai-compatible=[REDACTED] source=config")
        }
        Err(_) => println!("credential.openai-compatible=missing"),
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
            EventPayload::ToolCallStart(payload) => {
                println!("\n[tool: {}]", payload.tool_call.name);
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
            EventPayload::ToolResult(payload) => {
                if payload.result.success {
                    println!("[tool result: ok]");
                } else {
                    println!(
                        "[tool result: error: {}]",
                        redact_text(&payload.result.error.unwrap_or_default())
                    );
                }
            }
            EventPayload::UsageUpdated(payload) => {
                println!("[usage: {} tokens]", payload.usage.total_tokens);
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

struct CliPermissionEngine {
    auto_allow: HashSet<String>,
}

impl CliPermissionEngine {
    fn new(auto_allow: Vec<String>) -> Self {
        Self {
            auto_allow: auto_allow.into_iter().collect(),
        }
    }
}

#[async_trait::async_trait]
impl PermissionEngine for CliPermissionEngine {
    async fn check(&self, request: PermissionRequest) -> PermissionDecision {
        match request.mode {
            PermissionMode::Auto if request.dangerous => PermissionDecision::Deny,
            PermissionMode::Auto => PermissionDecision::Allow,
            PermissionMode::Plan if request.risk == PermissionRisk::Read => {
                PermissionDecision::Allow
            }
            PermissionMode::Plan => PermissionDecision::Deny,
            PermissionMode::Ask if should_auto_allow(&request, &self.auto_allow) => {
                PermissionDecision::Allow
            }
            PermissionMode::Ask => prompt_permission(&request),
        }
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

fn prompt_permission(request: &PermissionRequest) -> PermissionDecision {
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
        return PermissionDecision::Allow;
    }
    PermissionDecision::Deny
}

#[cfg(test)]
mod tests {
    use super::*;
    use opend_protocol::{Action, ErrorCode};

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

        let plan =
            Cli::try_parse_from(["opend", "plan", "update", "--step", "1", "--status", "done"])
                .unwrap();
        assert!(matches!(
            plan.command,
            Some(Command::Plan {
                action: PlanCommand::Update {
                    status: PlanStatusArg::Done,
                    ..
                }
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

        assert_eq!(cli_error_envelope(&invalid).code, ErrorCode::InvalidInput);
        assert_eq!(cli_error_envelope(&not_found).code, ErrorCode::NotFound);
    }

    #[test]
    fn tool_runtime_config_uses_app_config_limits() {
        let mut config = AppConfig::default();
        config.context.max_file_size = 1234;
        config.context.max_output_lines = 12;
        config.permissions.denied_commands = vec!["danger".to_owned()];

        let runtime_config = tool_runtime_config(Path::new("."), &config);

        assert_eq!(runtime_config.max_file_size, 1234);
        assert_eq!(runtime_config.max_output_lines, 12);
        assert_eq!(runtime_config.denied_command_patterns, vec!["danger"]);
    }

    #[tokio::test]
    async fn permission_modes_respect_risk() {
        let engine = CliPermissionEngine::new(Vec::new());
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
        let mut dangerous = write.clone();
        dangerous.mode = PermissionMode::Auto;
        dangerous.risk = PermissionRisk::Dangerous;
        dangerous.dangerous = true;

        assert_eq!(engine.check(read).await, PermissionDecision::Allow);
        assert_eq!(engine.check(write).await, PermissionDecision::Deny);
        assert_eq!(engine.check(dangerous).await, PermissionDecision::Deny);
    }

    #[tokio::test]
    async fn ask_mode_auto_allows_configured_tools() {
        let engine = CliPermissionEngine::new(vec!["read_file".to_owned()]);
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

        assert_eq!(engine.check(request).await, PermissionDecision::Allow);
    }
}
