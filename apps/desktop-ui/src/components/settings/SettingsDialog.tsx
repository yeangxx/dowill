import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
} from "react";
import { X, Bot, Settings, Shield, Plug, Info } from "lucide-react";
import { t } from "../../i18n";
import type {
  AuthorizationLevel,
  BuiltInToolSettingsInput,
  BuiltInToolSettingsSnapshot,
  ModelProviderKind,
  ModelSettingsScope,
  ModelVariantDraft,
  ProviderCompatibilityConfig,
  ProviderDraft,
  ProviderSettingsInput,
  ProviderSettingsTestResult,
  ProviderSettingsSnapshot,
  PermissionMode,
  ThemeMode,
  LocaleMode,
} from "../../types";
import {
  Button,
  Dialog,
  IconButton,
  Input,
  Select,
  Segmented,
  SegmentedButton,
  TabButton,
  Tabs,
} from "../ui";
import { ModelForm } from "./ModelForm";
import { ProviderForm } from "./ProviderForm";
import { ProviderTree, type TreeSelection } from "./ProviderTree";

export type SettingsCategory =
  | "general"
  | "model"
  | "security"
  | "tools"
  | "about";

interface CategoryItem {
  id: SettingsCategory;
  label: string;
  icon: React.ReactNode;
}

function categories(): CategoryItem[] {
  return [
    { id: "general", label: t("general"), icon: <Settings size={16} /> },
    { id: "model", label: t("model"), icon: <Bot size={16} /> },
    { id: "security", label: t("security"), icon: <Shield size={16} /> },
    { id: "tools", label: t("builtinTools"), icon: <Plug size={16} /> },
    { id: "about", label: t("about"), icon: <Info size={16} /> },
  ];
}

function buildInputFromSnapshot(
  settings: ProviderSettingsSnapshot,
  scope: ModelSettingsScope,
): ProviderSettingsInput {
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
      compatibility: p.compatibility,
      http: p.http,
      models: p.models.map((m) => ({
        name: m.name,
        temperature: m.temperature,
        max_tokens: m.max_tokens,
        compatibility: m.compatibility,
      })),
    })),
  };
}

function mergeCompatibility(
  current?: ProviderCompatibilityConfig,
  patch?: ProviderCompatibilityConfig,
): ProviderCompatibilityConfig | undefined {
  if (!current && !patch) return undefined;
  return {
    ...(current ?? {}),
    ...(patch ?? {}),
  };
}

function applyTestResultToInput(
  input: ProviderSettingsInput,
  testResult?: ProviderSettingsTestResult,
): ProviderSettingsInput {
  if (!testResult) return input;
  return {
    ...input,
    active_provider: testResult.provider,
    active_model: testResult.model,
    providers: input.providers.map((provider) =>
      provider.name !== testResult.provider
        ? provider
        : {
            ...provider,
            models: provider.models.map((model) =>
              model.name !== testResult.model
                ? model
                : {
                    ...model,
                    compatibility: mergeCompatibility(
                      model.compatibility,
                      testResult.compatibility,
                    ),
                  },
            ),
          },
    ),
  };
}

interface ModelSettingsPanelHandle {
  buildInput: () => ProviderSettingsInput;
  applyTestResult: (result: ProviderSettingsTestResult) => void;
}

interface BuiltInToolsPanelHandle {
  buildInput: () => BuiltInToolSettingsInput;
}

export interface SettingsSaveInput {
  provider: ProviderSettingsInput;
  builtinTools?: BuiltInToolSettingsInput;
}

export function SettingsDialog({
  settings,
  builtinTools,
  scope,
  result,
  testResult,
  busy,
  error,
  permissionMode,
  authorizationLevel,
  theme,
  locale,
  onScope,
  onSave,
  onTest,
  onClose,
  onPermissionModeChange,
  onAuthorizationLevelChange,
  onThemeChange,
  onLocaleChange,
}: {
  settings?: ProviderSettingsSnapshot;
  builtinTools?: BuiltInToolSettingsSnapshot;
  scope: ModelSettingsScope;
  result: string;
  testResult?: ProviderSettingsTestResult;
  busy: boolean;
  error: string;
  permissionMode: PermissionMode;
  authorizationLevel: AuthorizationLevel;
  theme: ThemeMode;
  locale: LocaleMode;
  onScope: (scope: ModelSettingsScope) => void;
  onSave: (input: SettingsSaveInput) => void;
  onTest: (input: ProviderSettingsInput) => void;
  onClose: () => void;
  onPermissionModeChange: (mode: PermissionMode) => void;
  onAuthorizationLevelChange: (level: AuthorizationLevel) => void;
  onThemeChange: (value: ThemeMode) => void;
  onLocaleChange: (value: LocaleMode) => void;
}) {
  const [activeCategory, setActiveCategory] =
    useState<SettingsCategory>("general");
  const [maxFileSize, setMaxFileSize] = useState("");
  const modelSettingsRef = useRef<ModelSettingsPanelHandle>(null);
  const builtinToolsRef = useRef<BuiltInToolsPanelHandle>(null);
  const parsedMaxFileSize = Number(maxFileSize);
  const canSaveSettings =
    Boolean(settings) &&
    Number.isSafeInteger(parsedMaxFileSize) &&
    parsedMaxFileSize > 0;

  useEffect(() => {
    if (testResult) {
      modelSettingsRef.current?.applyTestResult(testResult);
    }
  }, [testResult]);

  useEffect(() => {
    setMaxFileSize(
      settings?.context?.max_file_size
        ? String(settings.context.max_file_size)
        : "",
    );
  }, [settings?.context?.max_file_size]);

  function handleSaveSettings() {
    if (!settings || !canSaveSettings) return;
    const input = applyTestResultToInput(
      modelSettingsRef.current?.buildInput() ??
        buildInputFromSnapshot(settings, scope),
      testResult,
    );
    onSave({
      provider: {
        ...input,
        context: { max_file_size: parsedMaxFileSize },
      },
      builtinTools: builtinTools
        ? builtinToolsRef.current?.buildInput() ?? {
            scope,
            tools: builtinTools.tools.map((tool) => ({
              name: tool.name,
              enabled: tool.enabled,
            })),
          }
        : undefined,
    });
  }

  return (
    <Dialog
      title={t("settings")}
      className="settings-dialog"
      backdropClassName="settings-dialog-backdrop"
      onClose={onClose}
    >
      <div className="settings-dialog-header">
        <h2>{t("settings")}</h2>
        <Tabs className="settings-dialog-scope">
          <TabButton
            type="button"
            active={scope === "global"}
            onClick={() => onScope("global")}
          >
            {t("globalScope")}
          </TabButton>
          <TabButton
            type="button"
            active={scope === "project"}
            onClick={() => onScope("project")}
          >
            {t("projectScope")}
          </TabButton>
        </Tabs>
        <div className="settings-dialog-actions">
          <Button
            type="button"
            variant="primary"
            onClick={handleSaveSettings}
            disabled={!canSaveSettings}
          >
            {t("save")}
          </Button>
          <IconButton type="button" onClick={onClose} aria-label={t("close")}>
            <X size={18} />
          </IconButton>
        </div>
      </div>

      {(error || result) && (
        <div className={`settings-banner ${error ? "error" : ""}`}>
          {error || result}
        </div>
      )}

      <div className="settings-dialog-body">
        <nav className="settings-category-nav" aria-label="Settings categories">
          {categories().map((cat) => (
            <Button
              key={cat.id}
              type="button"
              variant="ghost"
              align="start"
              fullWidth
              selected={activeCategory === cat.id}
              className="settings-category-item"
              onClick={() => setActiveCategory(cat.id)}
            >
              {cat.icon}
              <span>{cat.label}</span>
            </Button>
          ))}
        </nav>

        <div className="settings-content-panel">
          <div
            className="settings-tab-panel"
            hidden={activeCategory !== "general"}
          >
            <GeneralSettingsPanel
              maxFileSize={maxFileSize}
              maxFileSizeDisabled={!settings}
              permissionMode={permissionMode}
              authorizationLevel={authorizationLevel}
              theme={theme}
              locale={locale}
              onMaxFileSizeChange={setMaxFileSize}
              onPermissionModeChange={onPermissionModeChange}
              onAuthorizationLevelChange={onAuthorizationLevelChange}
              onThemeChange={onThemeChange}
              onLocaleChange={onLocaleChange}
            />
          </div>
          <div
            className="settings-tab-panel"
            hidden={activeCategory !== "model"}
          >
            <ModelSettingsPanel
              ref={modelSettingsRef}
              settings={settings}
              scope={scope}
              result={result}
              testResult={testResult}
              busy={busy}
              error={error}
              onTest={onTest}
            />
          </div>
          <div
            className="settings-tab-panel"
            hidden={activeCategory !== "security"}
          >
            <SecuritySettingsPanel />
          </div>
          <div
            className="settings-tab-panel"
            hidden={activeCategory !== "tools"}
          >
            <BuiltInToolsSettingsPanel
              ref={builtinToolsRef}
              settings={builtinTools}
              scope={scope}
            />
          </div>
          <div
            className="settings-tab-panel"
            hidden={activeCategory !== "about"}
          >
            <AboutSettingsPanel settings={settings} />
          </div>
        </div>
      </div>
    </Dialog>
  );
}

function GeneralSettingsPanel({
  maxFileSize,
  maxFileSizeDisabled,
  permissionMode,
  authorizationLevel,
  theme,
  locale,
  onMaxFileSizeChange,
  onPermissionModeChange,
  onAuthorizationLevelChange,
  onThemeChange,
  onLocaleChange,
}: {
  maxFileSize: string;
  maxFileSizeDisabled: boolean;
  permissionMode: PermissionMode;
  authorizationLevel: AuthorizationLevel;
  theme: ThemeMode;
  locale: LocaleMode;
  onMaxFileSizeChange: (value: string) => void;
  onPermissionModeChange: (mode: PermissionMode) => void;
  onAuthorizationLevelChange: (level: AuthorizationLevel) => void;
  onThemeChange: (value: ThemeMode) => void;
  onLocaleChange: (value: LocaleMode) => void;
}) {
  return (
    <div className="settings-panel">
      <div className="settings-section-title">
        <h2>{t("general")}</h2>
      </div>

      <div className="settings-form-grid">
        <label className="field">
          <span className="field-label">{t("permissionMode")}</span>
          <Select
            value={permissionMode}
            onChange={(e) =>
              onPermissionModeChange(e.target.value as PermissionMode)
            }
          >
            <option value="ask">{t("permissionAsk")}</option>
            <option value="plan">{t("permissionPlan")}</option>
            <option value="auto">{t("permissionAuto")}</option>
          </Select>
        </label>

        <label className="field">
          <span className="field-label">{t("authorizationLevel")}</span>
          <Select
            value={authorizationLevel}
            onChange={(e) =>
              onAuthorizationLevelChange(e.target.value as AuthorizationLevel)
            }
          >
            <option value="auto">{t("authorizationAuto")}</option>
            <option value="strict">{t("authorizationStrict")}</option>
            <option value="full">{t("authorizationFull")}</option>
          </Select>
        </label>

        <label className="field">
          <span className="field-label">{t("theme")}</span>
          <Segmented>
            <SegmentedButton
              active={theme === "light"}
              onClick={() => onThemeChange("light")}
            >
              {t("light")}
            </SegmentedButton>
            <SegmentedButton
              active={theme === "dark"}
              onClick={() => onThemeChange("dark")}
            >
              {t("dark")}
            </SegmentedButton>
          </Segmented>
        </label>

        <label className="field">
          <span className="field-label">{t("language")}</span>
          <Segmented>
            <SegmentedButton
              active={locale === "zh-CN"}
              onClick={() => onLocaleChange("zh-CN")}
            >
              中文
            </SegmentedButton>
            <SegmentedButton
              active={locale === "en-US"}
              onClick={() => onLocaleChange("en-US")}
            >
              English
            </SegmentedButton>
          </Segmented>
        </label>

        <div className="field settings-wide-field">
          <label className="field-label" htmlFor="settings-max-file-size">
            {t("attachmentMaxFileSize")}
          </label>
          <Input
            id="settings-max-file-size"
            type="number"
            min={1}
            step={1}
            inputMode="numeric"
            value={maxFileSize}
            onChange={(e) => onMaxFileSizeChange(e.target.value)}
            disabled={maxFileSizeDisabled}
          />
          <span className="item-meta">{t("attachmentMaxFileSizeHelp")}</span>
        </div>
      </div>
    </div>
  );
}

interface ModelSettingsPanelProps {
  settings?: ProviderSettingsSnapshot;
  scope: ModelSettingsScope;
  result: string;
  testResult?: ProviderSettingsTestResult;
  busy: boolean;
  error: string;
  onTest: (input: ProviderSettingsInput) => void;
}

const ModelSettingsPanel = forwardRef<
  ModelSettingsPanelHandle,
  ModelSettingsPanelProps
>(function ModelSettingsPanel(
  {
    settings,
    scope,
    result,
    testResult,
    busy,
    error,
    onTest,
  },
  ref,
) {
  const [providers, setProviders] = useState<ProviderDraft[]>([]);
  const [activeProvider, setActiveProvider] = useState<string>();
  const [activeModel, setActiveModel] = useState<string>();
  const [selection, setSelection] = useState<TreeSelection>();
  const [expandedProviders, setExpandedProviders] = useState<Set<string>>(
    new Set(),
  );
  const [apiKeyEdits, setApiKeyEdits] = useState<Record<string, string>>({});
  const [localError, setLocalError] = useState("");

  useEffect(() => {
    if (!settings) return;
    setProviders(
      settings.providers.map((p) => ({
        ...p,
        compatibility: p.compatibility ? { ...p.compatibility } : undefined,
        models: p.models.map((m) => ({
          ...m,
          compatibility: m.compatibility ? { ...m.compatibility } : undefined,
        })),
      })),
    );
    setActiveProvider(settings.active_provider);
    setActiveModel(settings.active_model);
    setSelection(undefined);
    setExpandedProviders(new Set(settings.providers.map((p) => p.name)));
    setApiKeyEdits({});
    setLocalError("");
  }, [settings]);

  const toggleExpand = useCallback((name: string) => {
    setExpandedProviders((prev) => {
      const next = new Set(prev);
      if (next.has(name)) next.delete(name);
      else next.add(name);
      return next;
    });
  }, []);

  function updateProvider(name: string, patch: Partial<ProviderDraft>) {
    const newName = patch.name;
    setProviders((prev) =>
      prev.map((p) => (p.name === name ? { ...p, ...patch } : p)),
    );
    if (newName && newName !== name) {
      setActiveProvider((prev) => (prev === name ? newName : prev));
      setSelection((prev) => {
        if (!prev) return prev;
        if (prev.kind === "provider" && prev.name === name)
          return { kind: "provider", name: newName };
        if (prev.kind === "model" && prev.providerName === name)
          return {
            kind: "model",
            providerName: newName,
            modelName: prev.modelName,
          };
        return prev;
      });
      setExpandedProviders((prev) => {
        if (!prev.has(name)) return prev;
        const next = new Set(prev);
        next.delete(name);
        next.add(newName);
        return next;
      });
      setApiKeyEdits((prev) => {
        const val = prev[name];
        if (val === undefined) return prev;
        const next = { ...prev };
        delete next[name];
        next[newName] = val;
        return next;
      });
    }
  }

  function updateModel(
    providerName: string,
    modelName: string,
    patch: Partial<ModelVariantDraft>,
  ) {
    const newName = patch.name;
    setProviders((prev) =>
      prev.map((p) =>
        p.name === providerName
          ? {
              ...p,
              models: p.models.map((m) =>
                m.name === modelName ? { ...m, ...patch } : m,
              ),
            }
          : p,
      ),
    );
    if (newName && newName !== modelName) {
      setActiveModel((prev) => (prev === modelName ? newName : prev));
      setSelection((prev) => {
        if (
          prev?.kind === "model" &&
          prev.modelName === modelName &&
          prev.providerName === providerName
        )
          return { kind: "model", providerName, modelName: newName };
        return prev;
      });
    }
  }

  function handleAddProvider() {
    const name = `provider-${providers.length + 1}`;
    const newProvider: ProviderDraft = {
      name,
      kind: "openai-responses" as ModelProviderKind,
      api_key_present: false,
      models: [],
    };
    setProviders((prev) => [...prev, newProvider]);
    setExpandedProviders((prev) => new Set(prev).add(name));
    setSelection({ kind: "provider", name });
    setActiveProvider(name);
  }

  function handleDeleteProvider(name: string) {
    setProviders((prev) => prev.filter((p) => p.name !== name));
    if (activeProvider === name) {
      setActiveProvider(undefined);
      setActiveModel(undefined);
    }
    if (selection?.kind === "provider" && selection.name === name) {
      setSelection(undefined);
    } else if (selection?.kind === "model" && selection.providerName === name) {
      setSelection(undefined);
    }
  }

  function handleAddModel(providerName: string) {
    const provider = providers.find((p) => p.name === providerName);
    if (!provider) return;
    const name = `model-${provider.models.length + 1}`;
    const newModel: ModelVariantDraft = { name };
    updateProvider(providerName, {
      models: [...provider.models, newModel],
    });
    setSelection({ kind: "model", providerName, modelName: name });
    setActiveModel(name);
  }

  function handleDeleteModel(providerName: string, modelName: string) {
    const provider = providers.find((p) => p.name === providerName);
    if (!provider) return;
    updateProvider(providerName, {
      models: provider.models.filter((m) => m.name !== modelName),
    });
    if (activeModel === modelName) {
      setActiveModel(undefined);
    }
    if (selection?.kind === "model" && selection.modelName === modelName) {
      setSelection(undefined);
    }
  }

  const buildInput = useCallback(
    (
      testProvider?: string,
      testModel?: string,
    ): ProviderSettingsInput => ({
      scope,
      active_provider: testProvider ?? activeProvider,
      active_model: testModel ?? activeModel,
      providers: providers.map((p) => ({
        name: p.name,
        kind: p.kind,
        api_base: p.api_base,
        api_key: apiKeyEdits[p.name] ? apiKeyEdits[p.name] : undefined,
        credential_provider: p.credential_provider,
        compatibility: p.compatibility,
        http: p.http,
        models: p.models.map((m) => ({
          name: m.name,
          temperature: m.temperature,
          max_tokens: m.max_tokens,
          compatibility: m.compatibility,
        })),
      })),
    }),
    [activeModel, activeProvider, apiKeyEdits, providers, scope],
  );

  function applyTestResult(result: ProviderSettingsTestResult) {
    setProviders((prev) =>
      prev.map((provider) =>
        provider.name !== result.provider
          ? provider
          : {
              ...provider,
              models: provider.models.map((model) =>
                model.name !== result.model
                  ? model
                  : {
                      ...model,
                      compatibility: mergeCompatibility(
                        model.compatibility,
                        result.compatibility,
                      ),
                    },
              ),
            },
      ),
    );
    setSelection({
      kind: "model",
      providerName: result.provider,
      modelName: result.model,
    });
    setActiveProvider(result.provider);
    setActiveModel(result.model);
  }

  useImperativeHandle(ref, () => ({ buildInput, applyTestResult }), [buildInput]);

  function handleTest() {
    const testProvider =
      selection?.kind === "provider"
        ? selection.name
        : selection?.kind === "model"
          ? selection.providerName
          : activeProvider;
    const testModel =
      selection?.kind === "model" ? selection.modelName : activeModel;
    onTest(buildInput(testProvider, testModel));
  }

  const selectedProvider =
    selection?.kind === "provider"
      ? providers.find((p) => p.name === selection.name)
      : selection?.kind === "model"
        ? providers.find((p) => p.name === selection.providerName)
        : undefined;

  const selectedModel =
    selection?.kind === "model"
      ? selectedProvider?.models.find((m) => m.name === selection.modelName)
      : undefined;

  return (
    <div className="settings-panel model-settings-panel">
      <div className="model-settings-header">
        <div className="settings-section-title">
          <h2>{t("modelConfiguration")}</h2>
        </div>
        <div className="settings-actions">
          <Button
            type="button"
            variant="secondary"
            onClick={handleTest}
            disabled={busy}
          >
            {t("testConnection")}
          </Button>
        </div>
      </div>

      {(error || localError) && (
        <div className="settings-banner error">{error || localError}</div>
      )}
      {result && <div className="settings-banner">{result}</div>}

      <div className="model-settings-body">
        <ProviderTree
          providers={providers}
          activeProvider={activeProvider}
          activeModel={activeModel}
          selection={selection}
          expandedProviders={expandedProviders}
          onSelect={setSelection}
          onToggleExpand={toggleExpand}
          onAddProvider={handleAddProvider}
          onAddModel={handleAddModel}
          onDeleteProvider={handleDeleteProvider}
          onDeleteModel={handleDeleteModel}
        />
        <div className="settings-editor-panel">
          {selection?.kind === "provider" && selectedProvider ? (
            <ProviderForm
              draft={selectedProvider}
              onChange={(patch) => updateProvider(selectedProvider.name, patch)}
              apiKeyValue={apiKeyEdits[selectedProvider.name] ?? ""}
              onApiKeyChange={(v) =>
                setApiKeyEdits((prev) => ({
                  ...prev,
                  [selectedProvider.name]: v,
                }))
              }
            />
          ) : selection?.kind === "model" &&
            selectedModel &&
            selectedProvider ? (
              <ModelForm
                draft={selectedModel}
                testResult={
                  testResult &&
                  testResult.provider === selectedProvider.name &&
                  testResult.model === selectedModel.name
                    ? testResult
                    : undefined
                }
                onChange={(patch) =>
                  updateModel(selectedProvider.name, selectedModel.name, patch)
                }
            />
          ) : (
            <div className="settings-placeholder">{t("selectProvider")}</div>
          )}
        </div>
      </div>
    </div>
  );
});

function SecuritySettingsPanel() {
  return (
    <div className="settings-panel">
      <div className="settings-section-title">
        <h2>{t("security")}</h2>
      </div>
      <div className="settings-placeholder">
        <p>{t("securitySettingsPlaceholder")}</p>
      </div>
    </div>
  );
}

const BuiltInToolsSettingsPanel = forwardRef<
  BuiltInToolsPanelHandle,
  {
    settings?: BuiltInToolSettingsSnapshot;
    scope: ModelSettingsScope;
  }
>(function BuiltInToolsSettingsPanel({ settings, scope }, ref) {
  const [tools, setTools] = useState(settings?.tools ?? []);

  useEffect(() => {
    setTools(settings?.tools ?? []);
  }, [settings]);

  const buildInput = useCallback(
    (): BuiltInToolSettingsInput => ({
      scope,
      tools: tools.map((tool) => ({
        name: tool.name,
        enabled: tool.enabled,
      })),
    }),
    [scope, tools],
  );

  useImperativeHandle(ref, () => ({ buildInput }), [buildInput]);

  function toggleTool(name: string) {
    setTools((prev) =>
      prev.map((tool) =>
        tool.name === name ? { ...tool, enabled: !tool.enabled } : tool,
      ),
    );
  }

  return (
    <div className="settings-panel">
      <div className="settings-section-title">
        <h2>{t("builtinTools")}</h2>
      </div>
      {settings ? (
        <div className="builtin-tool-list">
          {tools.map((tool) => (
            <label key={tool.name} className="builtin-tool-row">
              <input
                type="checkbox"
                checked={tool.enabled}
                onChange={() => toggleTool(tool.name)}
              />
              <span className="builtin-tool-main">
                <span className="item-title">{tool.name}</span>
                <span className="item-meta">{tool.description}</span>
              </span>
              <span className={`tool-risk-badge ${tool.permission_level}`}>
                {t(tool.permission_level)}
              </span>
            </label>
          ))}
        </div>
      ) : (
        <div className="muted">{t("loading")}</div>
      )}
    </div>
  );
});

function AboutSettingsPanel({
  settings,
}: {
  settings?: ProviderSettingsSnapshot;
}) {
  return (
    <div className="settings-panel">
      <div className="settings-section-title">
        <h2>{t("about")}</h2>
      </div>
      <div className="settings-form-grid">
        {settings && (
          <>
            <div className="field">
              <span className="field-label">{t("configFile")}</span>
              <div className="item-meta">{settings.config_path}</div>
            </div>
            <div className="field">
              <span className="field-label">{t("activeProvider")}</span>
              <div className="item-meta">
                {settings.active_provider ?? `<${t("none")}>`}
              </div>
            </div>
            <div className="field">
              <span className="field-label">{t("activeModel")}</span>
              <div className="item-meta">
                {settings.active_model ?? `<${t("none")}>`}
              </div>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
