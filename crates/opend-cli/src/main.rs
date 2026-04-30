use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use opend_config::{AppConfig, ConfigLoader};
use opend_core::{
    AgentRuntime, CoreResult, EventTransport, PermissionEngine, RunAgentRequest, RuntimeConfig,
    SessionStore,
};
use opend_credentials::{CredentialScope, CredentialStore, EnvCredentialStore};
use opend_model::{OpenAICompatibleConfig, OpenAICompatibleProvider};
use opend_protocol::{
    Action, CheckpointId, CreateSession, EventPayload, PermissionDecision, PermissionMode,
    PermissionRequest, PermissionRisk, RuntimeEvent, Session, SessionQuery,
};
use opend_session::{CheckpointTrigger, LocalSessionStore};
use opend_tools::{BuiltInToolRegistry, ToolRuntimeConfig};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Parser)]
#[command(name = "opend", version, about = "OpenD Rust CLI")]
struct Cli {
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
        #[arg(long)]
        list: bool,
        key: Option<String>,
        value: Option<String>,
    },
    Version,
    MigrateSessions {
        #[arg(long)]
        from: Option<String>,
    },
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
    Undo,
    Sessions,
    Checkpoint(Option<String>),
    Checkpoints,
    Restore(String),
    Info,
    Unknown(String),
}

#[tokio::main]
async fn main() -> Result<()> {
    init_tracing();

    let cli = Cli::parse();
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

    match cli.command {
        Some(Command::Version) => {
            print_runtime_info(&project_path, &config, cli.resume.as_deref()).await
        }
        Some(Command::Config { list, key, value }) => {
            handle_config_command(&config, list, key, value)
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
    let tools = Arc::new(BuiltInToolRegistry::new(ToolRuntimeConfig::new(
        &project_path,
    ))?);
    let model = Arc::new(build_model_provider(&project_path, &config).await?);
    let permissions = Arc::new(CliPermissionEngine);
    let events = Arc::new(CliEventTransport);
    let runtime = AgentRuntime::new(
        model,
        session_store.clone(),
        tools,
        permissions,
        events,
        RuntimeConfig {
            permission_mode: config.permissions.mode,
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

        let outcome = runtime
            .run_agent(
                RunAgentRequest {
                    session_id: session.id.clone(),
                    project_root: project_path.display().to_string(),
                    input: text.to_owned(),
                },
                CancellationToken::new(),
            )
            .await?;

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
    let store = EnvCredentialStore;
    let scope = CredentialScope {
        project_path: Some(project_path.display().to_string()),
    };
    let api_key = match store.get(scope, "openai-compatible").await {
        Ok(credential) => credential.expose_secret().to_owned(),
        Err(_) => {
            eprintln!("warning: OPENAI_API_KEY or OPEND_MODEL__API_KEY is missing");
            String::new()
        }
    };
    let mut model_config = OpenAICompatibleConfig::new(api_key, config.model.default.clone());
    if let Some(api_base) = config.model.api_base.clone() {
        model_config.api_base = api_base;
    }
    OpenAICompatibleProvider::new(model_config).map_err(Into::into)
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
            println!("context compaction is reserved for M7 follow-up");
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
    let optional_rest = (!rest.is_empty()).then_some(rest);
    Some(match name {
        "help" => SlashCommand::Help,
        "exit" | "quit" | "q" => SlashCommand::Exit,
        "clear" => SlashCommand::Clear,
        "cost" => SlashCommand::Cost,
        "mode" => SlashCommand::Mode(optional_rest),
        "model" => SlashCommand::Model(optional_rest),
        "compact" => SlashCommand::Compact,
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
) -> Result<()> {
    println!("opend {}", env!("CARGO_PKG_VERSION"));
    println!("project: {}", project_path.display());
    if let Some(resume) = resume {
        println!("resume: {resume}");
    }
    println!("model: {}", config.model.default);
    println!("permission: {:?}", config.permissions.mode);
    report_openai_credential(Some(project_path)).await;
    Ok(())
}

fn handle_config_command(
    config: &AppConfig,
    list: bool,
    key: Option<String>,
    value: Option<String>,
) -> Result<()> {
    if list {
        println!("model.default={}", config.model.default);
        println!("permissions.mode={:?}", config.permissions.mode);
        println!("session.save_dir={}", config.session.save_dir);
    } else if let Some(key) = key {
        match value {
            Some(value) => println!("{key}={value}"),
            None => println!("{key}: config persistence is not implemented yet"),
        }
    } else {
        println!("use `opend config --list` or `opend config <key> [value]`");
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

async fn report_openai_credential(project_path: Option<&Path>) {
    let store = EnvCredentialStore;
    let scope = CredentialScope {
        project_path: project_path.map(|path| path.display().to_string()),
    };

    match store.get(scope, "openai-compatible").await {
        Ok(credential) => println!("credential.openai-compatible={}", credential.redacted()),
        Err(_) => println!("credential.openai-compatible=missing"),
    }
}

struct CliEventTransport;

#[async_trait::async_trait]
impl EventTransport for CliEventTransport {
    async fn publish(&self, event: RuntimeEvent) -> CoreResult<()> {
        match event.payload {
            EventPayload::TextDelta(payload) => {
                print!("{}", payload.text);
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
                        payload.result.error.unwrap_or_default()
                    );
                }
            }
            EventPayload::UsageUpdated(payload) => {
                println!("[usage: {} tokens]", payload.usage.total_tokens);
            }
            EventPayload::Interrupted(payload) => {
                println!(
                    "[interrupted: {}]",
                    payload.error.unwrap_or_else(|| "unknown".to_owned())
                );
            }
            EventPayload::Error(payload) => {
                println!("[error: {}]", payload.error);
            }
            _ => {}
        }
        Ok(())
    }
}

struct CliPermissionEngine;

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
            PermissionMode::Ask => prompt_permission(&request),
        }
    }
}

fn prompt_permission(request: &PermissionRequest) -> PermissionDecision {
    println!("permission required: {}", action_summary(&request.action));
    println!("risk: {:?} dangerous={}", request.risk, request.dangerous);
    if let Some(reason) = &request.reason {
        println!("reason: {reason}");
    }
    print!("allow? [y/N] ");
    let _ = io::stdout().flush();
    let mut input = String::new();
    if io::stdin().read_line(&mut input).is_ok() {
        if matches!(input.trim(), "y" | "Y" | "yes" | "YES") {
            return PermissionDecision::Allow;
        }
    }
    PermissionDecision::Deny
}

fn action_summary(action: &Action) -> String {
    match action {
        Action::Read { target } => format!("read {target}"),
        Action::Write { path } => format!("write {path}"),
        Action::Patch { path } => format!("patch {path}"),
        Action::Shell { command } => format!("shell {command}"),
        Action::Plugin { name } => format!("plugin {name}"),
        Action::ToolCall { call } => format!("tool {} {}", call.name, call.arguments),
        Action::FileWrite { path } => format!("write {path}"),
        Action::Command { command, shell } => {
            format!("command shell={shell} {}", command.join(" "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_slash_commands() {
        assert_eq!(parse_slash_command("/help"), Some(SlashCommand::Help));
        assert_eq!(parse_slash_command("/q"), Some(SlashCommand::Exit));
        assert_eq!(
            parse_slash_command("/mode auto"),
            Some(SlashCommand::Mode(Some("auto".to_owned())))
        );
        assert_eq!(
            parse_slash_command("/restore abc"),
            Some(SlashCommand::Restore("abc".to_owned()))
        );
        assert_eq!(parse_slash_command("hello"), None);
    }

    #[test]
    fn parses_permission_mode_values() {
        assert_eq!(parse_permission_mode("ask").unwrap(), PermissionMode::Ask);
        assert_eq!(parse_permission_mode("plan").unwrap(), PermissionMode::Plan);
        assert_eq!(parse_permission_mode("auto").unwrap(), PermissionMode::Auto);
        assert!(parse_permission_mode("bad").is_err());
    }

    #[tokio::test]
    async fn permission_modes_respect_risk() {
        let engine = CliPermissionEngine;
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
}
