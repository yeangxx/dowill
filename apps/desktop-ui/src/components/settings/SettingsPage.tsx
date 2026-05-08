import { t } from "../../i18n";
import type {
  ModelSettingsScope,
  ProviderSettingsInput,
  ProviderSettingsSnapshot,
} from "../../types";
import { Button, Segmented, SegmentedButton } from "../ui";

export function SettingsPage({
  settings,
  scope,
  result,
  busy,
  error,
  onScope,
  onSave,
  onTest,
}: {
  settings?: ProviderSettingsSnapshot;
  scope: ModelSettingsScope;
  result: string;
  busy: boolean;
  error: string;
  onScope: (scope: ModelSettingsScope) => void;
  onSave: (input: ProviderSettingsInput) => void;
  onTest: (input: ProviderSettingsInput) => void;
}) {
  function buildInput(): ProviderSettingsInput | undefined {
    if (!settings) return undefined;
    return {
      scope,
      active_provider: settings.active_provider,
      active_model: settings.active_model,
      providers: settings.providers.map((p) => ({
        name: p.name,
        kind: p.kind,
        api_base: p.api_base,
        api_key: undefined as string | null | undefined,
        credential_provider: p.credential_provider,
        http: p.http,
        models: p.models.map((m) => ({
          name: m.name,
          temperature: m.temperature,
          max_tokens: m.max_tokens,
        })),
      })),
    };
  }

  function handleSave() {
    const input = buildInput();
    if (input) onSave(input);
  }

  function handleTest() {
    const input = buildInput();
    if (input) onTest(input);
  }

  return (
    <div className="settings-page">
      <div className="settings-header">
        <h2>{t("settings")}</h2>
        <Segmented className="row">
          <SegmentedButton
            type="button"
            active={scope === "global"}
            onClick={() => onScope("global")}
          >
            {t("globalScope")}
          </SegmentedButton>
          <SegmentedButton
            type="button"
            active={scope === "project"}
            onClick={() => onScope("project")}
          >
            {t("projectScope")}
          </SegmentedButton>
        </Segmented>
      </div>

      {settings ? (
        <div className="settings-content">
          <div className="settings-section">
            <div className="item-meta">
              {t("configFile")}: {settings.config_path}
            </div>
            <div className="item-meta">
              {t("activeProvider")}: {settings.active_provider ?? `<${t("none")}>`}
            </div>
            <div className="item-meta">
              {t("activeModel")}: {settings.active_model ?? `<${t("none")}>`}
            </div>

            {settings.providers.map((provider) => (
              <div key={provider.name} className="settings-provider-card">
                <div className="item-title">{provider.name}</div>
                <div className="item-meta">{provider.kind}</div>
                {provider.api_base && (
                  <div className="item-meta">API: {provider.api_base}</div>
                )}
                <div className="item-meta">
                  {t("apiKey")}: {provider.api_key_present ? "✓" : "✗"}
                </div>
                {provider.models.map((model) => (
                  <div key={model.name} className="settings-model-item">
                    <span className="item-meta">{model.name}</span>
                  </div>
                ))}
              </div>
            ))}
          </div>
        </div>
      ) : (
        <div className="muted">{t("loading")}</div>
      )}

      {error && <div className="error">{error}</div>}
      {result && <div className="success">{result}</div>}

      <div className="settings-footer row">
        <Button type="button" onClick={handleTest} disabled={busy}>
          {t("testConnection")}
        </Button>
        <Button type="button" variant="primary" onClick={handleSave} disabled={busy}>
          {t("save")}
        </Button>
      </div>
    </div>
  );
}
