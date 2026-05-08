import { t } from "../../i18n";
import type {
  ModelVariantDraft,
  ProviderCompatibilityConfig,
  ProviderSettingsTestResult,
} from "../../types";
import { Input } from "../ui";
import { Field } from "./SettingsHelpers";

export function ModelForm({
  draft,
  testResult,
  onChange,
}: {
  draft: ModelVariantDraft;
  testResult?: ProviderSettingsTestResult;
  onChange: (updated: ModelVariantDraft) => void;
}) {
  function update(patch: Partial<ModelVariantDraft>) {
    onChange({ ...draft, ...patch });
  }

  return (
    <div className="model-form">
      <div className="settings-section-title">
        <h2>{t("modelSettings")}</h2>
      </div>
      <div className="settings-form-grid compact">
        <Field label={t("modelName")}>
          <Input
            value={draft.name}
            onChange={(e) => update({ name: e.target.value })}
          />
        </Field>
        <Field label="Temperature">
          <Input
            type="number"
            min={0}
            max={2}
            step={0.1}
            value={draft.temperature ?? ""}
            placeholder="0.2"
            onChange={(e) =>
              update({
                temperature:
                  e.target.value === ""
                    ? undefined
                    : parseFloat(e.target.value),
              })
            }
          />
        </Field>
        <Field label="Max Tokens">
          <Input
            type="number"
            min={1}
            step={1}
            value={draft.max_tokens ?? ""}
            placeholder="4096"
            onChange={(e) =>
              update({
                max_tokens:
                  e.target.value === ""
                    ? undefined
                    : parseInt(e.target.value, 10),
              })
            }
          />
        </Field>
      </div>
      {(draft.compatibility || testResult) && (
        <CompatibilitySummary
          compatibility={draft.compatibility}
          steps={testResult?.steps}
        />
      )}
    </div>
  );
}

function CompatibilitySummary({
  compatibility,
  steps,
}: {
  compatibility?: ProviderCompatibilityConfig;
  steps?: ProviderSettingsTestResult["steps"];
}) {
  const items: Array<[string, string]> = [];
  if (!compatibility && (!steps || steps.length === 0)) return null;
  if (compatibility?.endpoint_path)
    items.push(["endpoint_path", compatibility.endpoint_path]);
  if (compatibility?.instructions)
    items.push(["instructions", compatibility.instructions]);
  if (compatibility?.auto_instructions !== undefined)
    items.push(["auto_instructions", String(compatibility.auto_instructions)]);
  if (compatibility?.include_temperature !== undefined)
    items.push([
      "include_temperature",
      String(compatibility.include_temperature),
    ]);
  if (compatibility?.include_max_tokens !== undefined)
    items.push(["include_max_tokens", String(compatibility.include_max_tokens)]);
  if (compatibility?.include_stream_options !== undefined)
    items.push([
      "include_stream_options",
      String(compatibility.include_stream_options),
    ]);
  if (compatibility?.include_tool_choice !== undefined)
    items.push([
      "include_tool_choice",
      String(compatibility.include_tool_choice),
    ]);
  if (compatibility?.tool_schema)
    items.push(["tool_schema", compatibility.tool_schema]);

  return (
    <div className="settings-compatibility-panel">
      <div className="settings-section-title">
        <h2>{t("modelCompatibility")}</h2>
      </div>
      {items.length === 0 ? (
        <div className="settings-placeholder">{t("modelCompatibilityEmpty")}</div>
      ) : (
        <div className="settings-kv-list">
          {items.map(([key, value]) => (
            <div key={key} className="settings-kv-item">
              <span className="settings-kv-key">{key}</span>
              <code>{value}</code>
            </div>
          ))}
        </div>
      )}
      {steps && steps.length > 0 && (
        <div className="settings-probe-steps">
          {steps.map((step) => (
            <div key={`${step.code}-${step.status}`} className="settings-probe-step">
              <strong>{step.code}</strong>
              <span>{step.status}</span>
              <p>{step.detail}</p>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
