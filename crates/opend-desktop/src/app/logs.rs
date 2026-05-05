use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DesktopRuntimePaths {
    pub(super) logs_dir: PathBuf,
    pub(super) crash_dir: PathBuf,
}

impl DesktopRuntimePaths {
    pub(super) fn new() -> Result<Self> {
        if let Some(base) = env::var_os("OPEND_DATA_DIR") {
            return Ok(Self::from_base(base));
        }
        default_runtime_paths()
    }

    pub(super) fn from_base(base: impl Into<PathBuf>) -> Self {
        let base = base.into();
        Self {
            logs_dir: base.join("logs"),
            crash_dir: base.join("crashes"),
        }
    }

    pub(super) fn ensure(&self) -> Result<()> {
        fs::create_dir_all(&self.logs_dir)
            .with_context(|| format!("failed to create logs dir {}", self.logs_dir.display()))?;
        fs::create_dir_all(&self.crash_dir).with_context(|| {
            format!(
                "failed to create crash logs dir {}",
                self.crash_dir.display()
            )
        })?;
        Ok(())
    }
}

#[cfg(target_os = "windows")]
pub(super) fn default_runtime_paths() -> Result<DesktopRuntimePaths> {
    let base = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join("AppData").join("Local")))
        .context("LOCALAPPDATA or USERPROFILE is required for desktop runtime paths")?
        .join(APP_NAME);
    Ok(DesktopRuntimePaths::from_base(base))
}

#[cfg(target_os = "macos")]
pub(super) fn default_runtime_paths() -> Result<DesktopRuntimePaths> {
    let home = home_dir().context("HOME is required for desktop runtime paths")?;
    Ok(DesktopRuntimePaths {
        logs_dir: home.join("Library").join("Logs").join(APP_NAME),
        crash_dir: home
            .join("Library")
            .join("Application Support")
            .join(APP_NAME)
            .join("crashes"),
    })
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
pub(super) fn default_runtime_paths() -> Result<DesktopRuntimePaths> {
    let state_base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".local").join("state")))
        .context("XDG_STATE_HOME or HOME is required for desktop runtime paths")?
        .join("opend");
    Ok(DesktopRuntimePaths::from_base(state_base))
}

pub(super) fn home_dir() -> Option<PathBuf> {
    env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(PathBuf::from))
}

pub(super) fn resolve_startup_project_path() -> Result<PathBuf> {
    let current = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    resolve_project_root_with_env(env::var_os(PROJECT_ROOT_ENV).map(PathBuf::from), current)
}

pub(super) fn collect_logs(logs: &mut Vec<LogEntryDto>, kind: &str, dir: &Path) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_logs(logs, kind, &path)?;
            continue;
        }
        let extension = path.extension().and_then(|ext| ext.to_str());
        if matches!(extension, Some("log" | "jsonl" | "txt")) {
            logs.push(LogEntryDto {
                kind: kind.to_owned(),
                name: entry.file_name().to_string_lossy().to_string(),
                path: path.display().to_string(),
            });
        }
    }
    Ok(())
}

pub(super) fn install_crash_handler(paths: DesktopRuntimePaths) {
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = write_crash_report(&paths, info);
        previous_hook(info);
    }));
}

pub(super) fn append_app_log(paths: &DesktopRuntimePaths, message: &str) -> io::Result<()> {
    fs::create_dir_all(&paths.logs_dir)?;
    let path = paths.logs_dir.join("opend-desktop.log");
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{} {}", current_epoch_seconds(), redact_text(message))
}

#[allow(clippy::incompatible_msrv)]
pub(super) fn write_crash_report(
    paths: &DesktopRuntimePaths,
    info: &PanicHookInfo<'_>,
) -> io::Result<PathBuf> {
    let payload = if let Some(value) = info.payload().downcast_ref::<&str>() {
        *value
    } else if let Some(value) = info.payload().downcast_ref::<String>() {
        value.as_str()
    } else {
        "unknown panic payload"
    };
    let location = info
        .location()
        .map(|location| {
            format!(
                "{}:{}:{}",
                location.file(),
                location.line(),
                location.column()
            )
        })
        .unwrap_or_else(|| "unknown".to_owned());
    write_crash_report_text(paths, &redact_text(payload), &redact_text(&location))
}

pub(super) fn write_crash_report_text(
    paths: &DesktopRuntimePaths,
    payload: &str,
    location: &str,
) -> io::Result<PathBuf> {
    fs::create_dir_all(&paths.crash_dir)?;
    let path = paths
        .crash_dir
        .join(format!("crash-{}.log", current_epoch_seconds()));
    let mut file = fs::File::create(&path)?;
    writeln!(file, "app={APP_NAME}")?;
    writeln!(file, "identifier={APP_IDENTIFIER}")?;
    writeln!(file, "version={}", env!("CARGO_PKG_VERSION"))?;
    writeln!(file, "timestamp={}", current_epoch_seconds())?;
    writeln!(file, "location={location}")?;
    writeln!(file, "panic={payload}")?;
    Ok(path)
}

pub(super) fn current_epoch_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
