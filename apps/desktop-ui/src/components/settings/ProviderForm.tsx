import { t } from "../../i18n";
import type { ModelProviderKind, ProviderDraft } from "../../types";
import { Input } from "../ui";
import { ApiKeyField, Field, ProviderSelect } from "./SettingsHelpers";

export function ProviderForm({
  draft,
  onChange,
  apiKeyValue,
  onApiKeyChange,
}: {
  draft: ProviderDraft;
  onChange: (updated: ProviderDraft) => void;
  apiKeyValue: string;
  onApiKeyChange: (v: string) => void;
}) {
  function update(patch: Partial<ProviderDraft>) {
    onChange({ ...draft, ...patch });
  }

  return (
    <div className="provider-form">
      <div className="settings-section-title">
        <h2>{t("providerSettings")}</h2>
      </div>
      <div className="settings-form-grid">
        <Field label={t("providerName")}>
          <Input
            value={draft.name}
            onChange={(e) => update({ name: e.target.value })}
          />
        </Field>
        <Field label={t("providerKind")}>
          <ProviderSelect
            value={draft.kind}
            onChange={(v) => update({ kind: v as ModelProviderKind })}
          />
        </Field>
        <Field label="API Base URL">
          <Input
            placeholder="https://api.example.com/v1"
            value={draft.api_base ?? ""}
            onChange={(e) => update({ api_base: e.target.value || undefined })}
          />
        </Field>
        <Field label={t("credentialProvider")}>
          <Input
            placeholder="env"
            value={draft.credential_provider ?? ""}
            onChange={(e) =>
              update({ credential_provider: e.target.value || undefined })
            }
          />
        </Field>
        <Field label={t("apiKey")}>
          <ApiKeyField
            present={draft.api_key_present}
            value={apiKeyValue}
            onChange={onApiKeyChange}
          />
        </Field>
      </div>
    </div>
  );
}
