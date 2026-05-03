import { t } from "../../i18n";
import type { ModelVariantDraft } from "../../types";
import { Field } from "./SettingsHelpers";

export function ModelForm({
  draft,
  onChange,
}: {
  draft: ModelVariantDraft;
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
          <input
            value={draft.name}
            onChange={(e) => update({ name: e.target.value })}
          />
        </Field>
        <Field label="Temperature">
          <input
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
          <input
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
    </div>
  );
}
