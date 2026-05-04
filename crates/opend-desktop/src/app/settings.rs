use super::*;

pub(super) async fn build_model_provider(
    project_path: &Path,
    config: &AppConfig,
) -> Result<Arc<dyn ModelProvider>> {
    build_shared_model_provider(project_path, config, CredentialScopeMode::Global, || {}).await
}

pub(super) async fn credential_source(project_path: &Path, config: &AppConfig) -> String {
    shared_credential_source(project_path, config, CredentialScopeMode::Global).await
}

pub(super) fn model_settings_path(
    paths: &opend_config::ConfigPaths,
    scope: ModelSettingsScope,
) -> Result<PathBuf> {
    match scope {
        ModelSettingsScope::Global => Ok(paths.global.clone()),
        ModelSettingsScope::Project => paths
            .project
            .clone()
            .context("project config path is unavailable"),
    }
}

pub(super) fn load_scoped_config(path: &Path) -> Result<AppConfig> {
    if path.exists() {
        load_project_config(path).map_err(Into::into)
    } else {
        Ok(AppConfig::default())
    }
}

pub(super) fn build_provider_settings_snapshot(
    scope: ModelSettingsScope,
    paths: &opend_config::ConfigPaths,
    config_path: &Path,
    config: &AppConfig,
) -> ProviderSettingsSnapshot {
    let model = &config.model;
    ProviderSettingsSnapshot {
        scope,
        config_path: config_path.display().to_string(),
        global_config_path: paths.global.display().to_string(),
        project_config_path: paths
            .project
            .as_ref()
            .map(|path| path.display().to_string()),
        active_provider: model.active_provider.clone(),
        active_model: model.active_model.clone(),
        context: ContextSettingsDraft {
            max_file_size: config.context.max_file_size,
        },
        providers: model
            .providers
            .iter()
            .map(|(name, provider)| ProviderDraft {
                name: name.clone(),
                kind: provider.kind.clone(),
                api_base: provider.api_base.clone(),
                api_key_present: provider
                    .api_key
                    .as_deref()
                    .is_some_and(|value| !value.trim().is_empty()),
                credential_provider: provider.credential_provider.clone(),
                http: provider.http.clone(),
                models: provider
                    .models
                    .iter()
                    .map(|(model_name, variant)| ModelVariantDraft {
                        name: model_name.clone(),
                        temperature: variant.temperature,
                        max_tokens: variant.max_tokens,
                    })
                    .collect(),
            })
            .collect(),
    }
}

pub(super) fn apply_provider_settings(config: &mut AppConfig, input: &ProviderSettingsInput) {
    if let Some(max_file_size) = input
        .context
        .as_ref()
        .and_then(|context| context.max_file_size)
        .filter(|max_file_size| *max_file_size > 0)
    {
        config.context.max_file_size = max_file_size;
    }
    config.model.active_provider =
        valid_input_active_provider(&input.active_provider, &input.providers);
    config.model.active_model = input.active_model.clone();
    let existing_providers = config.model.providers.clone();
    config.model.providers = input
        .providers
        .iter()
        .filter(|provider| !provider.name.trim().is_empty())
        .map(|provider_input| {
            let mut next = existing_providers
                .get(&provider_input.name)
                .cloned()
                .unwrap_or_default();
            next.kind = provider_input.kind.clone();
            next.api_base = blank_to_none(provider_input.api_base.clone());
            next.credential_provider = blank_to_none(provider_input.credential_provider.clone());
            apply_secret(&mut next.api_key, &provider_input.api_key);
            next.http = provider_input.http.clone();
            next.models = provider_input
                .models
                .iter()
                .map(|model_input| {
                    (
                        model_input.name.clone(),
                        ModelVariant {
                            temperature: model_input.temperature,
                            max_tokens: model_input.max_tokens,
                        },
                    )
                })
                .collect();
            (provider_input.name.clone(), next)
        })
        .collect();
}

pub(super) fn apply_secret(current: &mut Option<String>, update: &Option<Option<String>>) {
    match update {
        Some(Some(value)) if !value.trim().is_empty() => *current = Some(value.clone()),
        Some(_) => *current = None,
        None => {}
    }
}

pub(super) fn blank_to_none(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    })
}

pub(super) fn set_global_config_value(
    project_path: &Path,
    key: &str,
    raw_value: &str,
) -> Result<()> {
    let paths = ConfigLoader::paths(Some(project_path))?;
    let path = paths.global;
    let mut value = if path.exists() {
        let text = fs::read_to_string(&path)?;
        serde_yaml::from_str::<Value>(&text)?
    } else {
        Value::Object(Default::default())
    };
    set_nested_value(&mut value, key, parse_config_cli_value(raw_value));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, serde_yaml::to_string(&value)?)?;
    Ok(())
}

pub(super) fn set_global_config_string(project_path: &Path, key: &str, value: &str) -> Result<()> {
    let paths = ConfigLoader::paths(Some(project_path))?;
    let path = paths.global;
    let mut config_value = if path.exists() {
        let text = fs::read_to_string(&path)?;
        serde_yaml::from_str::<Value>(&text)?
    } else {
        Value::Object(Default::default())
    };
    set_nested_value(&mut config_value, key, Value::String(value.to_owned()));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, serde_yaml::to_string(&config_value)?)?;
    Ok(())
}

pub(super) fn persist_provider_settings(
    project_path: &Path,
    input: &ProviderSettingsInput,
) -> Result<()> {
    let paths = ConfigLoader::paths(Some(project_path))?;
    let path = model_settings_path(&paths, input.scope)?;
    let mut value = read_config_value(&path)?;
    let existing_providers = value
        .get("model")
        .and_then(|model| model.get("providers"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    set_nested_value(
        &mut value,
        "model.active_provider",
        json!(valid_input_active_provider(
            &input.active_provider,
            &input.providers
        )),
    );
    set_nested_value(&mut value, "model.active_model", json!(input.active_model));
    set_nested_value(
        &mut value,
        "model.providers",
        providers_to_json_value(existing_providers, &input.providers),
    );
    if let Some(max_file_size) = input
        .context
        .as_ref()
        .and_then(|context| context.max_file_size)
        .filter(|max_file_size| *max_file_size > 0)
    {
        set_nested_value(&mut value, "context.max_file_size", json!(max_file_size));
    }
    // Remove old-format keys to prevent mixed state on next load
    if let Some(model) = value.get_mut("model").and_then(|m| m.as_object_mut()) {
        for key in [
            "default",
            "provider",
            "api_base",
            "api_key",
            "credential_provider",
            "temperature",
            "max_tokens",
            "http",
            "active_profile",
            "profiles",
        ] {
            model.remove(key);
        }
    }
    write_config_value(&path, &value)
}

pub(super) fn read_config_value(path: &Path) -> Result<Value> {
    if path.exists() {
        let text = fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        serde_yaml::from_str::<Value>(&text)
            .with_context(|| format!("failed to parse {}", path.display()))
    } else {
        Ok(Value::Object(Map::new()))
    }
}

pub(super) fn write_config_value(path: &Path, value: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let mut clean_value = value.clone();
    prune_null_values(&mut clean_value);
    let text = serde_yaml::to_string(&clean_value)?;
    fs::write(path, text).with_context(|| format!("failed to write {}", path.display()))?;
    Ok(())
}

pub(super) fn providers_to_json_value(
    existing_providers: Map<String, Value>,
    providers: &[ProviderInput],
) -> Value {
    let mut providers_map = Map::new();
    for provider in providers {
        let name = provider.name.trim();
        if name.is_empty() {
            continue;
        }
        let mut provider_value = existing_providers
            .get(name)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        provider_value.insert("kind".to_owned(), json!(provider.kind));
        provider_value.insert(
            "api_base".to_owned(),
            json!(blank_to_none(provider.api_base.clone())),
        );
        if let Some(api_key) = secret_update_value(&provider.api_key) {
            provider_value.insert("api_key".to_owned(), api_key);
        }
        provider_value.insert(
            "credential_provider".to_owned(),
            json!(blank_to_none(provider.credential_provider.clone())),
        );
        provider_value.insert("http".to_owned(), json!(provider.http));
        let mut models_map = Map::new();
        for model in &provider.models {
            let model_name = model.name.trim();
            if model_name.is_empty() {
                continue;
            }
            let mut variant = Map::new();
            if let Some(t) = model.temperature {
                variant.insert("temperature".to_owned(), json!(t));
            }
            if let Some(t) = model.max_tokens {
                variant.insert("max_tokens".to_owned(), json!(t));
            }
            models_map.insert(model_name.to_owned(), Value::Object(variant));
        }
        provider_value.insert("models".to_owned(), Value::Object(models_map));
        providers_map.insert(name.to_owned(), Value::Object(provider_value));
    }
    Value::Object(providers_map)
}

pub(super) fn secret_update_value(update: &Option<Option<String>>) -> Option<Value> {
    match update {
        Some(Some(value)) if !value.trim().is_empty() => Some(json!(value)),
        Some(_) => Some(Value::Null),
        None => None,
    }
}

pub(super) fn valid_input_active_provider(
    active_provider: &Option<String>,
    providers: &[ProviderInput],
) -> Option<String> {
    let active_provider = active_provider.as_deref()?.trim();
    if active_provider.is_empty() {
        return None;
    }
    providers
        .iter()
        .map(|provider| provider.name.trim())
        .any(|name| name == active_provider)
        .then(|| active_provider.to_owned())
}

pub(super) fn prune_null_values(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for value in map.values_mut() {
                prune_null_values(value);
            }
            map.retain(|_, value| !value.is_null());
        }
        Value::Array(items) => {
            for item in items {
                prune_null_values(item);
            }
        }
        _ => {}
    }
}

pub(super) fn persist_project_config(project_path: &Path, input: &SettingsInput) -> Result<()> {
    let path = project_path.join(".opend").join("config.yaml");
    let mut value = if path.exists() {
        let text = fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        serde_yaml::from_str::<Value>(&text)
            .with_context(|| format!("failed to parse {}", path.display()))?
    } else {
        Value::Object(Default::default())
    };
    let mut updated = false;
    if let Some(permission_mode) = input.permission_mode {
        set_nested_value(&mut value, "permissions.mode", json!(permission_mode));
        updated = true;
    }
    if let Some(authorization_level) = input.authorization_level {
        set_nested_value(
            &mut value,
            "permissions.authorization_level",
            json!(authorization_level),
        );
        updated = true;
    }
    if !updated {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let text = serde_yaml::to_string(&value)?;
    fs::write(&path, text).with_context(|| format!("failed to write {}", path.display()))?;
    Ok(())
}

pub(super) fn save_last_error_file(
    project_path: &Path,
    config: &AppConfig,
    error: &str,
) -> Result<()> {
    let path = project_path.join(".opend").join("last-error.json");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let redacted = redact_text(error);
    let paths = ConfigLoader::paths(Some(project_path))?;
    // Project config is disabled 鈥?only pass global config path.
    let diagnostic = explain_error_text(&redacted, None, Some(paths.global.display().to_string()));
    fs::write(
        &path,
        serde_json::to_string_pretty(&json!({
            "error": redacted,
            "diagnostic": diagnostic,
            "model": config.model.resolved().default,
        }))?,
    )?;
    Ok(())
}
