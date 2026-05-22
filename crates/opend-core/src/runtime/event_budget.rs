use crate::{CoreResult, EventBudgetConfig, SessionStore};
use futures_util::{future::BoxFuture, FutureExt};
use opend_protocol::{
    ArtifactRef, CommandOutput, EngineArtifact, EngineEffect, EngineResult, FileChange, SessionId,
};
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap};

pub(crate) const TOOL_ARGUMENT_DELTA_LIMIT: usize = 16 * 1024;

pub(crate) struct ToolArgumentDeltaBudget {
    seen: HashMap<u64, usize>,
    omitted: BTreeSet<u64>,
    limit: usize,
}

impl ToolArgumentDeltaBudget {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            seen: HashMap::new(),
            omitted: BTreeSet::new(),
            limit,
        }
    }

    pub(crate) fn filter(&mut self, index: u64, delta: Option<String>) -> Option<String> {
        let delta = delta?;
        let seen = self.seen.entry(index).or_default();
        if *seen >= self.limit {
            if self.omitted.insert(index) {
                return Some(format!(
                    "... arguments_delta omitted after {} bytes ...",
                    self.limit
                ));
            }
            return None;
        }

        let remaining = self.limit - *seen;
        if delta.len() <= remaining {
            *seen += delta.len();
            return Some(delta);
        }

        *seen = self.limit;
        let mut preview = take_utf8_prefix(&delta, remaining);
        if self.omitted.insert(index) {
            preview.push_str(&format!(
                "\n... arguments_delta omitted after {} bytes ...",
                self.limit
            ));
        }
        Some(preview)
    }
}

impl Default for ToolArgumentDeltaBudget {
    fn default() -> Self {
        Self::new(TOOL_ARGUMENT_DELTA_LIMIT)
    }
}

fn budget_json_value<'a>(
    store: &'a dyn SessionStore,
    session_id: &'a SessionId,
    value: &'a mut Value,
    origin: &'a str,
    budget: &'a EventBudgetConfig,
) -> BoxFuture<'a, CoreResult<()>> {
    async move {
        match value {
            Value::Object(map) => {
                if looks_like_artifact_ref_json(map) {
                    budget_artifact_ref_preview_json(map, budget);
                    return Ok(());
                }
                let keys = map.keys().cloned().collect::<Vec<_>>();
                for key in keys {
                    let large_text = map
                        .get(&key)
                        .and_then(Value::as_str)
                        .filter(|text| text.len() > budget.inline_string_threshold_bytes)
                        .map(ToOwned::to_owned);
                    if let Some(text) = large_text {
                        let preview = truncate_chars(&text, budget.preview_bytes);
                        let content_alias = should_alias_web_content_ref(map, &key);
                        let artifact_origin = content_alias
                            .then(|| string_field(map, "tool"))
                            .flatten()
                            .unwrap_or_else(|| origin.to_owned());
                        let artifact_trust = content_alias
                            .then(|| string_field(map, "trust"))
                            .flatten()
                            .unwrap_or_else(|| "trusted".to_owned());
                        if let Some(reference) = store_text_artifact_with_trust(
                            store,
                            session_id,
                            &text,
                            "text/plain",
                            &artifact_origin,
                            Some(preview.clone()),
                            Some(artifact_trust),
                        )
                        .await?
                        {
                            let reference_value = artifact_ref_json(&reference);
                            map.remove(&key);
                            map.insert(format!("{key}_ref"), reference_value.clone());
                            map.insert(format!("{key}_preview"), Value::String(preview.clone()));
                            if content_alias {
                                map.entry("content_ref")
                                    .or_insert_with(|| reference_value.clone());
                                map.entry("content_preview")
                                    .or_insert_with(|| Value::String(preview.clone()));
                            }
                        } else if let Some(entry) = map.get_mut(&key) {
                            *entry = Value::String(preview);
                        }
                        continue;
                    }
                    let Some(entry) = map.get_mut(&key) else {
                        continue;
                    };
                    budget_json_value(store, session_id, entry, origin, budget).await?;
                }
            }
            Value::Array(items) => {
                for item in items {
                    budget_json_value(store, session_id, item, origin, budget).await?;
                }
            }
            Value::String(text) if text.len() > budget.inline_string_threshold_bytes => {
                let original = text.clone();
                let preview = truncate_chars(&original, budget.preview_bytes);
                if let Some(reference) = store_text_artifact(
                    store,
                    session_id,
                    &original,
                    "text/plain",
                    origin,
                    Some(preview.clone()),
                )
                .await?
                {
                    *value = artifact_ref_json(&reference);
                } else {
                    *text = preview;
                }
            }
            _ => {}
        }
        Ok(())
    }
    .boxed()
}

pub(crate) async fn budget_engine_call_arguments(
    store: &dyn SessionStore,
    session_id: &SessionId,
    arguments: &mut Value,
    budget: &EventBudgetConfig,
) -> CoreResult<()> {
    budget_json_value(store, session_id, arguments, "tool_argument", budget).await
}

pub(crate) async fn budget_engine_result(
    store: &dyn SessionStore,
    session_id: &SessionId,
    result: &mut EngineResult,
    budget: &EventBudgetConfig,
) -> CoreResult<()> {
    if result.summary.len() > budget.inline_string_threshold_bytes {
        let original = result.summary.clone();
        let preview = truncate_chars(&original, budget.preview_bytes);
        if let Some(reference) = store_text_artifact(
            store,
            session_id,
            &original,
            "text/plain",
            "engine_result_summary",
            Some(preview.clone()),
        )
        .await?
        {
            result.summary = preview;
            insert_diagnostic_ref(&mut result.diagnostics, "summary_ref", reference);
        } else {
            result.summary = preview;
        }
    }

    budget_json_value(
        store,
        session_id,
        &mut result.data,
        "engine_result_data",
        budget,
    )
    .await?;
    budget_json_value(
        store,
        session_id,
        &mut result.diagnostics,
        "engine_result_diagnostics",
        budget,
    )
    .await?;

    let mut additional_artifacts = Vec::new();
    for artifact in &mut result.artifacts {
        budget_engine_artifact(
            store,
            session_id,
            artifact,
            &mut additional_artifacts,
            budget,
        )
        .await?;
    }
    result.artifacts.extend(additional_artifacts);

    for effect in &mut result.effects {
        if let EngineEffect::WriteFile { change } = effect {
            budget_file_change(store, session_id, change, budget).await?;
        }
    }

    Ok(())
}

async fn budget_engine_artifact(
    store: &dyn SessionStore,
    session_id: &SessionId,
    artifact: &mut EngineArtifact,
    additional_artifacts: &mut Vec<EngineArtifact>,
    budget: &EventBudgetConfig,
) -> CoreResult<()> {
    match artifact {
        EngineArtifact::ArtifactRef { reference } => {
            budget_artifact_ref_preview(reference, budget);
        }
        EngineArtifact::Text { text, .. } if text.len() > budget.inline_string_threshold_bytes => {
            let original = text.clone();
            let preview = truncate_chars(&original, budget.preview_bytes);
            if let Some(reference) = store_text_artifact(
                store,
                session_id,
                &original,
                "text/plain",
                "engine_text_artifact",
                Some(preview.clone()),
            )
            .await?
            {
                *text = preview;
                additional_artifacts.push(EngineArtifact::ArtifactRef { reference });
            } else {
                *text = preview;
            }
        }
        EngineArtifact::Text { .. } => {}
        EngineArtifact::Json { value, .. } => {
            budget_json_value(store, session_id, value, "engine_json_artifact", budget).await?;
        }
        EngineArtifact::Command { output } => {
            budget_command_output(store, session_id, output, budget).await?;
        }
        EngineArtifact::FileChange { change } => {
            budget_file_change(store, session_id, change, budget).await?;
        }
        EngineArtifact::Diff {
            diff,
            diff_ref,
            diff_truncated,
            ..
        } => {
            budget_diff_string(store, session_id, diff, diff_ref, diff_truncated, budget).await?;
        }
        EngineArtifact::WebSource { .. } | EngineArtifact::Table { .. } => {}
    }
    Ok(())
}

async fn budget_command_output(
    store: &dyn SessionStore,
    session_id: &SessionId,
    output: &mut CommandOutput,
    budget: &EventBudgetConfig,
) -> CoreResult<()> {
    budget_string_with_ref(
        store,
        session_id,
        &mut output.stdout,
        &mut output.stdout_ref,
        "text/plain",
        "command_stdout",
        budget,
    )
    .await?;
    if let Some(reference) = &mut output.stdout_ref {
        budget_artifact_ref_preview(reference, budget);
    }
    budget_string_with_ref(
        store,
        session_id,
        &mut output.stderr,
        &mut output.stderr_ref,
        "text/plain",
        "command_stderr",
        budget,
    )
    .await?;
    if let Some(reference) = &mut output.stderr_ref {
        budget_artifact_ref_preview(reference, budget);
    }
    if output.stdout_ref.is_some() || output.stderr_ref.is_some() {
        output.truncated = true;
    }
    Ok(())
}

async fn budget_file_change(
    store: &dyn SessionStore,
    session_id: &SessionId,
    change: &mut FileChange,
    budget: &EventBudgetConfig,
) -> CoreResult<()> {
    if let Some(reference) = &mut change.diff_ref {
        budget_artifact_ref_preview(reference, budget);
    }
    let Some(diff) = &mut change.diff else {
        return Ok(());
    };
    budget_diff_string(
        store,
        session_id,
        diff,
        &mut change.diff_ref,
        &mut change.diff_truncated,
        budget,
    )
    .await
}

async fn budget_diff_string(
    store: &dyn SessionStore,
    session_id: &SessionId,
    diff: &mut String,
    diff_ref: &mut Option<ArtifactRef>,
    diff_truncated: &mut bool,
    budget: &EventBudgetConfig,
) -> CoreResult<()> {
    budget_string_with_ref(
        store,
        session_id,
        diff,
        diff_ref,
        "text/x-diff",
        "diff",
        budget,
    )
    .await?;
    if let Some(reference) = diff_ref {
        budget_artifact_ref_preview(reference, budget);
    }
    if diff_ref.is_some() {
        *diff_truncated = true;
    }
    Ok(())
}

async fn budget_string_with_ref(
    store: &dyn SessionStore,
    session_id: &SessionId,
    value: &mut String,
    reference_slot: &mut Option<ArtifactRef>,
    mime_type: &str,
    origin: &str,
    budget: &EventBudgetConfig,
) -> CoreResult<()> {
    let inline_limit = if reference_slot.is_some() {
        budget.preview_bytes
    } else {
        budget.inline_string_threshold_bytes
    };
    if value.len() <= inline_limit {
        return Ok(());
    }
    let original = value.clone();
    let preview = truncate_chars(&original, budget.preview_bytes);
    if reference_slot.is_some() {
        *value = preview;
        return Ok(());
    }
    if let Some(reference) = store_text_artifact(
        store,
        session_id,
        &original,
        mime_type,
        origin,
        Some(preview.clone()),
    )
    .await?
    {
        *value = preview;
        *reference_slot = Some(reference);
    } else {
        *value = preview;
    }
    Ok(())
}

async fn store_text_artifact(
    store: &dyn SessionStore,
    session_id: &SessionId,
    text: &str,
    mime_type: &str,
    origin: &str,
    preview: Option<String>,
) -> CoreResult<Option<ArtifactRef>> {
    store_text_artifact_with_trust(
        store,
        session_id,
        text,
        mime_type,
        origin,
        preview,
        Some("trusted".to_owned()),
    )
    .await
}

async fn store_text_artifact_with_trust(
    store: &dyn SessionStore,
    session_id: &SessionId,
    text: &str,
    mime_type: &str,
    origin: &str,
    preview: Option<String>,
    trust: Option<String>,
) -> CoreResult<Option<ArtifactRef>> {
    store
        .store_artifact(
            session_id.clone(),
            text.as_bytes().to_vec(),
            mime_type.to_owned(),
            preview,
            Some(origin.to_owned()),
            trust,
        )
        .await
}

fn looks_like_artifact_ref_json(map: &Map<String, Value>) -> bool {
    map.contains_key("uri")
        && map.contains_key("mime_type")
        && map.contains_key("size_bytes")
        && map.contains_key("sha256")
}

fn budget_artifact_ref_preview_json(map: &mut Map<String, Value>, budget: &EventBudgetConfig) {
    if let Some(Value::String(preview)) = map.get_mut("preview") {
        budget_preview_string(preview, budget);
    }
}

fn budget_artifact_ref_preview(reference: &mut ArtifactRef, budget: &EventBudgetConfig) {
    if let Some(preview) = &mut reference.preview {
        budget_preview_string(preview, budget);
    }
}

fn budget_preview_string(preview: &mut String, budget: &EventBudgetConfig) {
    if preview.len() > budget.preview_bytes {
        *preview = truncate_chars(preview, budget.preview_bytes);
    }
}

fn should_alias_web_content_ref(map: &serde_json::Map<String, Value>, key: &str) -> bool {
    key == "text"
        && matches!(
            string_field(map, "tool").as_deref(),
            Some(
                "web_source_open"
                    | "search_open_source"
                    | "web_open_page_browser"
                    | "search_browser_open_source"
            )
        )
        && matches!(
            string_field(map, "source_type").as_deref(),
            Some("web_page")
        )
}

fn string_field(map: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    map.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn artifact_ref_json(reference: &ArtifactRef) -> Value {
    serde_json::to_value(reference).unwrap_or(Value::Null)
}

fn insert_diagnostic_ref(diagnostics: &mut Value, key: &str, reference: ArtifactRef) {
    insert_diagnostic_value(diagnostics, key, artifact_ref_json(&reference));
}

pub(crate) fn insert_diagnostic_value(diagnostics: &mut Value, key: &str, value: Value) {
    if !diagnostics.is_object() {
        *diagnostics = Value::Object(Map::new());
    }
    if let Some(map) = diagnostics.as_object_mut() {
        map.insert(key.to_owned(), value);
    }
}

fn take_utf8_prefix(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut output = text.chars().take(max_chars).collect::<String>();
    output.push_str("\n... truncated ...");
    output
}
