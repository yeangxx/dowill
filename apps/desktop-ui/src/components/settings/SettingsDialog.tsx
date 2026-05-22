import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
} from "react";
import { X, Bot, Settings, Shield, Plug, Info, FolderCog, Library } from "lucide-react";
import { dynamicToolSettingsSchema } from "../../dynamicToolsSchema";
import { t } from "../../i18n";
import type {
  AuthorizationLevel,
  BuiltInToolSettingsInput,
  BuiltInToolSettingsSnapshot,
  CapabilityLibrary,
  CapabilitySummary,
  CapabilityValidation,
  DynamicToolSettingsInput,
  DynamicToolSettingsSnapshot,
  DynamicToolSettingsDraft,
  ModelProviderKind,
  ModelSettingsScope,
  ModelVariantDraft,
  ProviderCompatibilityConfig,
  ProviderDraft,
  ProviderSettingsInput,
  ProviderSettingsTestResult,
  ProviderSettingsSnapshot,
  PermissionMode,
  RunCapabilitySummary,
  SearchStatusReport,
  SessionEventLogCompaction,
  ThemeMode,
  LocaleMode,
} from "../../types";
import {
  Button,
  Checkbox,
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
  | "capabilities"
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
    { id: "capabilities", label: t("capabilityLibrary"), icon: <Library size={16} /> },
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

interface DynamicToolsPanelHandle {
  buildInput: () => DynamicToolSettingsInput;
  isValid: () => boolean;
  getValidationError: () => string;
}

export interface SettingsSaveInput {
  provider: ProviderSettingsInput;
  builtinTools?: BuiltInToolSettingsInput;
  dynamicTools?: DynamicToolSettingsInput;
}

export function SettingsDialog({
  settings,
  builtinTools,
  dynamicTools,
  capabilityLibrary,
  runCapabilitySummary,
  searchStatus,
  scope,
  result,
  testResult,
  busy,
  error,
  permissionMode,
  authorizationLevel,
  theme,
  locale,
  activeSessionId,
  onScope,
  onSave,
  onValidateDynamicTools,
  onCompactSessionEvents,
  onRefreshCapabilities,
  onValidateCapabilities,
  onPromoteCapability,
  onBlockCapability,
  onDeleteCapabilityDraft,
  onTest,
  onClose,
  onPermissionModeChange,
  onAuthorizationLevelChange,
  onThemeChange,
  onLocaleChange,
}: {
  settings?: ProviderSettingsSnapshot;
  builtinTools?: BuiltInToolSettingsSnapshot;
  dynamicTools?: DynamicToolSettingsSnapshot;
  capabilityLibrary?: CapabilityLibrary;
  runCapabilitySummary?: RunCapabilitySummary;
  searchStatus?: SearchStatusReport;
  scope: ModelSettingsScope;
  result: string;
  testResult?: ProviderSettingsTestResult;
  busy: boolean;
  error: string;
  permissionMode: PermissionMode;
  authorizationLevel: AuthorizationLevel;
  theme: ThemeMode;
  locale: LocaleMode;
  activeSessionId?: string;
  onScope: (scope: ModelSettingsScope) => void;
  onSave: (input: SettingsSaveInput) => void;
  onValidateDynamicTools: (input: DynamicToolSettingsInput) => Promise<void>;
  onCompactSessionEvents: (options: {
    dryRun?: boolean;
    apply?: boolean;
  }) => Promise<SessionEventLogCompaction>;
  onRefreshCapabilities: () => Promise<void>;
  onValidateCapabilities: () => Promise<CapabilityValidation>;
  onPromoteCapability: (id: string, trusted?: boolean) => Promise<unknown>;
  onBlockCapability: (id: string) => Promise<unknown>;
  onDeleteCapabilityDraft: (id: string) => Promise<unknown>;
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
  const dynamicToolsRef = useRef<DynamicToolsPanelHandle>(null);
  const [localSettingsError, setLocalSettingsError] = useState("");
  const parsedMaxFileSize = Number(maxFileSize);
  const maxFileSizeValid =
    Number.isSafeInteger(parsedMaxFileSize) && parsedMaxFileSize > 0;
  const canSaveSettings = Boolean(settings);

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
    if (!maxFileSizeValid) {
      setLocalSettingsError(t("attachmentMaxFileSizeInvalid"));
      setActiveCategory("general");
      return;
    }
    const currentDynamicToolsValid = dynamicToolsRef.current?.isValid() ?? true;
    if (!currentDynamicToolsValid) {
      setLocalSettingsError(
        dynamicToolsRef.current?.getValidationError() || t("dynamicToolsInvalid"),
      );
      setActiveCategory("tools");
    }
    const canSaveCurrent =
      Boolean(settings) &&
      maxFileSizeValid &&
      currentDynamicToolsValid;
    if (!settings || !canSaveCurrent) return;
    setLocalSettingsError("");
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
      dynamicTools: dynamicTools
        ? dynamicToolsRef.current?.buildInput() ?? {
            scope,
            settings: dynamicTools.settings,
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
            loading={busy}
          >
            {t("save")}
          </Button>
          <IconButton type="button" onClick={onClose} aria-label={t("close")}>
            <X size={18} />
          </IconButton>
        </div>
      </div>

      {(error || localSettingsError || result) && (
        <div className={`settings-banner ${error || localSettingsError ? "error" : ""}`}>
          {error || localSettingsError || result}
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
              activeSessionId={activeSessionId}
              permissionMode={permissionMode}
              authorizationLevel={authorizationLevel}
              theme={theme}
              locale={locale}
              onCompactSessionEvents={onCompactSessionEvents}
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
            <SearchStatusPanel status={searchStatus} />
            <BuiltInToolsSettingsPanel
              ref={builtinToolsRef}
              settings={builtinTools}
              scope={scope}
            />
            <DynamicToolsSettingsPanel
              ref={dynamicToolsRef}
              settings={dynamicTools}
              scope={scope}
              onValidate={onValidateDynamicTools}
            />
          </div>
          <div
            className="settings-tab-panel"
            hidden={activeCategory !== "capabilities"}
          >
            <CapabilityLibraryPanel
              library={capabilityLibrary}
              runSummary={runCapabilitySummary}
              onRefresh={onRefreshCapabilities}
              onValidate={onValidateCapabilities}
              onPromote={onPromoteCapability}
              onBlock={onBlockCapability}
              onDeleteDraft={onDeleteCapabilityDraft}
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
  activeSessionId,
  permissionMode,
  authorizationLevel,
  theme,
  locale,
  onCompactSessionEvents,
  onMaxFileSizeChange,
  onPermissionModeChange,
  onAuthorizationLevelChange,
  onThemeChange,
  onLocaleChange,
}: {
  maxFileSize: string;
  maxFileSizeDisabled: boolean;
  activeSessionId?: string;
  permissionMode: PermissionMode;
  authorizationLevel: AuthorizationLevel;
  theme: ThemeMode;
  locale: LocaleMode;
  onCompactSessionEvents: (options: {
    dryRun?: boolean;
    apply?: boolean;
  }) => Promise<SessionEventLogCompaction>;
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

      <SessionEventMaintenancePanel
        activeSessionId={activeSessionId}
        onCompactSessionEvents={onCompactSessionEvents}
      />
    </div>
  );
}

function SessionEventMaintenancePanel({
  activeSessionId,
  onCompactSessionEvents,
}: {
  activeSessionId?: string;
  onCompactSessionEvents: (options: {
    dryRun?: boolean;
    apply?: boolean;
  }) => Promise<SessionEventLogCompaction>;
}) {
  const [busyAction, setBusyAction] = useState<"dry-run" | "apply" | "">("");
  const [result, setResult] = useState<SessionEventLogCompaction>();
  const [error, setError] = useState("");
  const hasSession = Boolean(activeSessionId);
  const canApply =
    hasSession &&
    !busyAction &&
    result?.dry_run === true &&
    result.pruned_noop_event_count > 0;

  async function compactSessionEvents(apply: boolean) {
    if (!activeSessionId) {
      setError("No active session is selected.");
      return;
    }
    if (
      apply &&
      !window.confirm(
        "Apply session event compaction now? A backup is created before the log is rewritten.",
      )
    ) {
      return;
    }
    setBusyAction(apply ? "apply" : "dry-run");
    setError("");
    try {
      const next = await onCompactSessionEvents(
        apply ? { apply: true } : { dryRun: true },
      );
      setResult(next);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction("");
    }
  }

  return (
    <section className="settings-maintenance-group">
      <div className="settings-maintenance-group-title">
        <h3>Session event maintenance</h3>
        <span>{activeSessionId ?? "No active session"}</span>
      </div>
      <div className="capability-action-row">
        <Button
          type="button"
          variant="secondary"
          size="sm"
          disabled={!hasSession}
          loading={busyAction === "dry-run"}
          onClick={() => void compactSessionEvents(false)}
        >
          Dry run compaction
        </Button>
        <Button
          type="button"
          variant="secondary"
          size="sm"
          disabled={!canApply}
          loading={busyAction === "apply"}
          onClick={() => void compactSessionEvents(true)}
        >
          Apply compaction
        </Button>
      </div>
      <p className="item-meta">
        Dry-run reports noisy no-op runtime events first. Apply is enabled only
        after a dry-run finds prunable events.
      </p>
      {result && <SessionEventCompactionSummary result={result} />}
      {error && <div className="settings-banner error">{error}</div>}
    </section>
  );
}

function SessionEventCompactionSummary({
  result,
}: {
  result: SessionEventLogCompaction;
}) {
  return (
    <div className="settings-form-grid compact">
      <CompactionMetric label="Mode" value={result.dry_run ? "Dry run" : "Applied"} />
      <CompactionMetric
        label="Events"
        value={`${formatCount(result.original_event_count)} -> ${formatCount(result.retained_event_count)}`}
      />
      <CompactionMetric
        label="Pruned no-op"
        value={formatCount(result.pruned_noop_event_count)}
      />
      <CompactionMetric
        label="Invalid lines"
        value={formatCount(result.invalid_line_count)}
      />
      <CompactionMetric
        label="Bytes"
        value={`${formatBytes(result.original_log_bytes)} -> ${formatBytes(result.retained_log_bytes)}`}
      />
      <CompactionMetric label="Log" value={result.path} />
      {result.backup_path && (
        <CompactionMetric label="Backup" value={result.backup_path} />
      )}
    </div>
  );
}

function CompactionMetric({ label, value }: { label: string; value: string }) {
  return (
    <div className="field">
      <span className="field-label">{label}</span>
      <div className="item-meta">{value}</div>
    </div>
  );
}

function formatCount(value: number) {
  return value.toLocaleString();
}

function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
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

function SearchStatusPanel({ status }: { status?: SearchStatusReport }) {
  const providers = status?.providers ?? [];
  const diagnostics = status?.diagnostics ?? [];
  const localSearch = status?.local_search;
  const readyProviderCount = providers.filter((provider) => provider.ready).length;
  const generalReadyCount = providers.filter(
    (provider) => provider.general_search_capable && provider.ready,
  ).length;
  const docsRootCount =
    localSearch?.docs_roots_count ?? localSearch?.docs_roots?.length ?? 0;
  const sourcePackCount =
    localSearch?.source_packs_count ?? localSearch?.source_packs?.length ?? 0;
  const enabledSourcePackCount =
    localSearch?.enabled_source_packs_count ??
    localSearch?.source_packs?.filter((sourcePack) => sourcePack.enabled).length ??
    0;

  return (
    <div className="settings-panel capability-library-panel">
      <div className="settings-section-title dynamic-tools-heading">
        <div>
          <h2>{t("search")}</h2>
          <span>{status?.tool ?? "search_provider_status"}</span>
        </div>
        {status && (
          <span className={`tool-status-pill ${status.enabled ? "enabled" : ""}`}>
            {status.enabled ? t("enabled") : t("disabled")}
          </span>
        )}
      </div>

      {status ? (
        <>
          <section className="settings-maintenance-group">
            <div className="settings-maintenance-group-title">
              <h3>{t("providers")}</h3>
              <span>
                {readyProviderCount}/{providers.length} {t("ready")}
              </span>
            </div>
            <div className="capability-summary-grid">
              <CapabilityMetric label={t("providers")} value={providers.length} />
              <CapabilityMetric label={t("ready")} value={readyProviderCount} />
              <CapabilityMetric label={t("general")} value={generalReadyCount} />
              <CapabilityMetric label="Local" value={docsRootCount + sourcePackCount} />
            </div>
            <div className="capability-list">
              {providers.length ? (
                providers.map((provider) => (
                  <div key={provider.provider_id} className="capability-list-item">
                    <span className="item-title">
                      {displaySearchProviderName(provider.provider_id)}
                    </span>
                    <span className="item-meta">{searchProviderMeta(provider)}</span>
                    <span className={`capability-status ${searchProviderStatusClass(provider)}`}>
                      {searchProviderStatusLabel(provider)}
                    </span>
                    {provider.diagnosis && (
                      <span className="item-meta">{provider.diagnosis}</span>
                    )}
                    {provider.health && (
                      <span className="item-meta">
                        {provider.health.diagnosis}
                        {provider.health.latency_ms !== undefined
                          ? ` (${provider.health.latency_ms} ms)`
                          : ""}
                      </span>
                    )}
                  </div>
                ))
              ) : (
                <div className="settings-placeholder">{t("noProviders")}</div>
              )}
            </div>
          </section>

          <section className="settings-maintenance-group">
            <div className="settings-maintenance-group-title">
              <h3>Local search</h3>
              <span>{localSearch?.workspace?.root ?? ""}</span>
            </div>
            <div className="capability-run-flags">
              <span>
                docs_roots: {docsRootCount}
              </span>
              <span>
                source_packs: {enabledSourcePackCount}/{sourcePackCount}
              </span>
              <span>
                session_artifacts:{" "}
                {localSearch?.session_artifacts_enabled ? t("enabled") : t("disabled")}
              </span>
            </div>
          </section>

          {diagnostics.length > 0 && (
            <div className="capability-diagnostics">
              {diagnostics.map((diagnostic, index) => (
                <div
                  key={`${diagnostic.code}-${index}`}
                  className={`settings-banner ${diagnostic.severity === "error" ? "error" : ""}`}
                >
                  {[
                    diagnostic.code,
                    diagnostic.summary,
                    diagnostic.diagnosis,
                    diagnostic.action,
                  ]
                    .filter(Boolean)
                    .join(" - ")}
                </div>
              ))}
            </div>
          )}
        </>
      ) : (
        <div className="muted">{t("loading")}</div>
      )}
    </div>
  );
}

function displaySearchProviderName(providerId: string) {
  return providerId === "searxng" ? "SearXNG" : providerId;
}

function searchProviderMeta(provider: SearchStatusReport["providers"][number]) {
  return [
    provider.tier,
    provider.provider_class,
    provider.general_search_capable ? t("general") : undefined,
  ]
    .filter(Boolean)
    .join(" - ");
}

function searchProviderStatusLabel(
  provider: SearchStatusReport["providers"][number],
) {
  if (!provider.enabled) return t("disabled");
  if (provider.ready) return t("ready");
  if (provider.configured || provider.base_url_configured || provider.has_api_key) {
    return t("configured");
  }
  return t("notConfigured");
}

function searchProviderStatusClass(
  provider: SearchStatusReport["providers"][number],
) {
  if (provider.ready) return "verified";
  if (!provider.enabled) return "blocked";
  return "";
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
              <Checkbox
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

function formatDynamicToolValidationError(
  validation: ReturnType<typeof dynamicToolSettingsSchema.safeParse>,
) {
  return validation.success
    ? ""
    : validation.error.issues
        .map((issue: { message: string }) =>
          translateDynamicToolValidationMessage(issue.message),
        )
        .join(" ");
}

function translateDynamicToolValidationMessage(message: string) {
  if (message === "Generated tools directory is required.") {
    return t("generatedToolsRootRequired");
  }
  if (message === "Enable temporary or persistent tools.") {
    return t("dynamicToolsKindRequired");
  }
  if (message === "Temporary tool TTL must be a positive integer.") {
    return t("temporaryToolTTLHoursInvalid");
  }
  return message;
}

const DynamicToolsSettingsPanel = forwardRef<
  DynamicToolsPanelHandle,
  {
    settings?: DynamicToolSettingsSnapshot;
    scope: ModelSettingsScope;
    onValidate: (input: DynamicToolSettingsInput) => Promise<void>;
  }
>(function DynamicToolsSettingsPanel(
  { settings, scope, onValidate },
  ref,
) {
  const [draft, setDraft] = useState<DynamicToolSettingsDraft>(
    normalizeDynamicToolSettingsDraft(settings?.settings),
  );
  const [ttlHoursDraft, setTtlHoursDraft] = useState(
    String(normalizeDynamicToolSettingsDraft(settings?.settings).temporaryToolTTLHours),
  );
  const [validationResult, setValidationResult] = useState("");
  const [validationError, setValidationError] = useState("");
  const [validating, setValidating] = useState(false);

  useEffect(() => {
    const nextSettings = normalizeDynamicToolSettingsDraft(settings?.settings);
    setDraft(nextSettings);
    setTtlHoursDraft(String(nextSettings.temporaryToolTTLHours));
    setValidationResult("");
    setValidationError("");
  }, [settings]);

  const draftForValidation = normalizeDynamicToolDraft(draft, ttlHoursDraft);
  const validation = dynamicToolSettingsSchema.safeParse(draftForValidation);
  const error = formatDynamicToolValidationError(validation);
  const rootConfigured = draft.generatedToolsRootPath.trim().length > 0;
  const creationStatus = draft.enableDynamicToolCreation
    ? t("enabled")
    : t("disabled");
  const workspaceStatus = rootConfigured ? t("configured") : t("notConfigured");

  function patch(update: Partial<DynamicToolSettingsDraft>) {
    setDraft((prev) => ({ ...prev, ...update }));
    setValidationResult("");
    setValidationError("");
  }

  function patchTtl(value: string) {
    setTtlHoursDraft(value);
    setValidationResult("");
    setValidationError("");
  }

  const buildInput = useCallback(
    (): DynamicToolSettingsInput => ({
      scope,
      settings: normalizeDynamicToolDraft(draft, ttlHoursDraft),
    }),
    [draft, scope, ttlHoursDraft],
  );

  const isValid = useCallback(
    () =>
      dynamicToolSettingsSchema.safeParse(
        normalizeDynamicToolDraft(draft, ttlHoursDraft),
      ).success,
    [draft, ttlHoursDraft],
  );

  const getValidationError = useCallback(
    () =>
      formatDynamicToolValidationError(
        dynamicToolSettingsSchema.safeParse(
          normalizeDynamicToolDraft(draft, ttlHoursDraft),
        ),
      ),
    [draft, ttlHoursDraft],
  );

  useImperativeHandle(
    ref,
    () => ({ buildInput, isValid, getValidationError }),
    [buildInput, isValid, getValidationError],
  );

  async function validateWorkspaceRoot() {
    const nextValidation = dynamicToolSettingsSchema.safeParse(
      normalizeDynamicToolDraft(draft, ttlHoursDraft),
    );
    if (!nextValidation.success) {
      setValidationResult("");
      setValidationError(formatDynamicToolValidationError(nextValidation));
      return;
    }
    setValidating(true);
    setValidationResult("");
    setValidationError("");
    try {
      await onValidate({
        scope,
        settings: nextValidation.data,
      });
      setValidationResult(t("generatedToolsRootValid"));
    } catch (error) {
      setValidationError(
        error instanceof Error ? error.message : String(error),
      );
    } finally {
      setValidating(false);
    }
  }

  return (
    <div className="settings-panel dynamic-tools-panel">
      <div className="settings-section-title dynamic-tools-heading">
        <div>
          <h2>{t("dynamicTools")}</h2>
          <span>{t("dynamicToolsSummary")}</span>
        </div>
        <span className={`tool-status-pill ${draft.enableDynamicToolCreation ? "enabled" : ""}`}>
          {creationStatus}
        </span>
      </div>
      {settings ? (
        <div className="dynamic-tools-layout">
          <div className="dynamic-tools-status">
            <div className="dynamic-tools-status-icon">
              <FolderCog size={18} />
            </div>
            <div className="dynamic-tools-status-main">
              <strong>{workspaceStatus}</strong>
              <span className="dynamic-tools-path-preview">
                {rootConfigured
                  ? draft.generatedToolsRootPath
                  : t("generatedToolsRootEmpty")}
              </span>
              <div className="dynamic-tools-status-meta">
                <span>{draft.generatedToolsLoadMode}</span>
                <span>
                  {draft.requireValidationBeforeLoad
                    ? t("validationBeforeLoadEnabled")
                    : t("validationBeforeLoadDisabled")}
                </span>
              </div>
            </div>
          </div>

          <section className="settings-maintenance-group">
            <div className="settings-maintenance-group-title">
              <h3>{t("workspace")}</h3>
              <span>{settings.config_path}</span>
            </div>
            <label className="field settings-wide-field">
              <span className="field-label">{t("generatedToolsRootPath")}</span>
              <Input
                value={draft.generatedToolsRootPath}
                onChange={(e) => patch({ generatedToolsRootPath: e.target.value })}
                placeholder="C:\\Users\\you\\.opend\\generated-tools"
              />
            </label>
      <div className="capability-action-row">
              <Button
                type="button"
                variant="secondary"
                size="sm"
                onClick={() => void validateWorkspaceRoot()}
                loading={validating}
              >
                {t("validateGeneratedToolsRoot")}
              </Button>
              <p>{t("validateGeneratedToolsRootHelp")}</p>
            </div>
            {(validationError || validationResult) && (
              <div className={`settings-banner ${validationError ? "error" : ""}`}>
                {validationError || validationResult}
              </div>
            )}
            <ToggleRow
              title={t("enableDynamicToolCreation")}
              description={t("enableDynamicToolCreationHelp")}
              checked={draft.enableDynamicToolCreation}
              onChange={(checked) => patch({ enableDynamicToolCreation: checked })}
            />
          </section>

          <section className="settings-maintenance-group">
            <div className="settings-maintenance-group-title">
              <h3>{t("loadingPolicy")}</h3>
              <span>{t("loadingPolicyHelp")}</span>
            </div>
            <label className="field settings-wide-field">
              <span className="field-label">{t("generatedToolsLoadMode")}</span>
              <Select
                value={draft.generatedToolsLoadMode}
                onChange={(e) =>
                  patch({
                    generatedToolsLoadMode:
                      e.target.value as DynamicToolSettingsDraft["generatedToolsLoadMode"],
                  })
                }
              >
                <option value="manual">{t("loadModeManual")}</option>
                <option value="validated_only">{t("loadModeValidatedOnly")}</option>
                <option value="auto_low_risk">{t("loadModeAutoLowRisk")}</option>
              </Select>
            </label>
            <ToggleRow
              title={t("requireValidationBeforeLoad")}
              description={t("requireValidationBeforeLoadHelp")}
              checked={draft.requireValidationBeforeLoad}
              onChange={(checked) => patch({ requireValidationBeforeLoad: checked })}
            />
          </section>

          <section className="settings-maintenance-group">
            <div className="settings-maintenance-group-title">
              <h3>{t("lifecycle")}</h3>
              <span>{t("lifecycleHelp")}</span>
            </div>
            <div className="dynamic-tools-two-column">
              <ToggleRow
                title={t("allowTemporaryTools")}
                description={t("allowTemporaryToolsHelp")}
                checked={draft.allowTemporaryTools}
                onChange={(checked) => patch({ allowTemporaryTools: checked })}
              />
              <ToggleRow
                title={t("allowPersistentTools")}
                description={t("allowPersistentToolsHelp")}
                checked={draft.allowPersistentTools}
                onChange={(checked) => patch({ allowPersistentTools: checked })}
              />
            </div>
            <div className="dynamic-tools-two-column">
              <label className="field">
                <span className="field-label">{t("temporaryToolTTLHours")}</span>
                <Input
                  type="number"
                  min={1}
                  step={1}
                  value={ttlHoursDraft}
                  onChange={(e) => patchTtl(e.target.value)}
                />
              </label>
              <ToggleRow
                title={t("cleanupTemporaryToolsOnExit")}
                description={t("cleanupTemporaryToolsOnExitHelp")}
                checked={draft.cleanupTemporaryToolsOnExit}
                onChange={(checked) =>
                  patch({ cleanupTemporaryToolsOnExit: checked })
                }
              />
            </div>
          </section>
          {error && <div className="settings-banner error">{error}</div>}
        </div>
      ) : (
        <div className="muted">{t("loading")}</div>
      )}
    </div>
  );
});

function normalizeDynamicToolDraft(
  draft: DynamicToolSettingsDraft,
  ttlHoursDraft: string,
): DynamicToolSettingsDraft {
  const parsedTtl = Number(ttlHoursDraft);
  return {
    ...draft,
    temporaryToolTTLHours: Number.isSafeInteger(parsedTtl) ? parsedTtl : NaN,
  };
}

function normalizeDynamicToolSettingsDraft(
  settings?: DynamicToolSettingsDraft,
): DynamicToolSettingsDraft {
  const defaults = defaultDynamicToolSettings();
  if (!settings) {
    return defaults;
  }
  const legacySettings = settings as DynamicToolSettingsDraft & {
    temporaryToolTtlHours?: number;
  };
  const ttlHours =
    Number.isSafeInteger(settings.temporaryToolTTLHours) &&
    settings.temporaryToolTTLHours > 0
      ? settings.temporaryToolTTLHours
      : legacySettings.temporaryToolTtlHours;
  return {
    ...defaults,
    ...settings,
    temporaryToolTTLHours:
      Number.isSafeInteger(ttlHours) && Number(ttlHours) > 0
        ? Number(ttlHours)
        : defaults.temporaryToolTTLHours,
  };
}

function ToggleRow({
  title,
  description,
  checked,
  onChange,
}: {
  title: string;
  description: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label className="settings-toggle-row">
      <span className="settings-toggle-copy">
        <span className="settings-toggle-title">{title}</span>
        <span className="settings-toggle-description">{description}</span>
      </span>
      <Checkbox
        checked={checked}
        onChange={(e) => onChange(e.target.checked)}
      />
    </label>
  );
}

function defaultDynamicToolSettings(): DynamicToolSettingsDraft {
  return {
    enableDynamicToolCreation: false,
    generatedToolsRootPath: "",
    generatedToolsLoadMode: "manual",
    allowTemporaryTools: true,
    allowPersistentTools: false,
    temporaryToolTTLHours: 24,
    cleanupTemporaryToolsOnExit: true,
    requireValidationBeforeLoad: true,
  };
}

function CapabilityLibraryPanel({
  library,
  runSummary,
  onRefresh,
  onValidate,
  onPromote,
  onBlock,
  onDeleteDraft,
}: {
  library?: CapabilityLibrary;
  runSummary?: RunCapabilitySummary;
  onRefresh: () => Promise<void>;
  onValidate: () => Promise<CapabilityValidation>;
  onPromote: (id: string, trusted?: boolean) => Promise<unknown>;
  onBlock: (id: string) => Promise<unknown>;
  onDeleteDraft: (id: string) => Promise<unknown>;
}) {
  const [selectedId, setSelectedId] = useState("");
  const [busyAction, setBusyAction] = useState("");
  const [message, setMessage] = useState("");
  const selected =
    library?.capabilities.find((capability) => capability.id === selectedId) ??
    library?.capabilities[0];

  useEffect(() => {
    if (!library?.capabilities.length) {
      setSelectedId("");
      return;
    }
    setSelectedId((current) =>
      library.capabilities.some((capability) => capability.id === current)
        ? current
        : library.capabilities[0].id,
    );
  }, [library?.capabilities]);

  async function runCapabilityAction(
    label: string,
    action: () => Promise<unknown>,
  ) {
    setBusyAction(label);
    setMessage("");
    try {
      await action();
      setMessage(t("capabilityActionComplete"));
    } catch (error) {
      setMessage(error instanceof Error ? error.message : String(error));
    } finally {
      setBusyAction("");
    }
  }

  const diagnostics = [
    ...(library?.diagnostics ?? []),
    ...(selected?.diagnostics ?? []),
  ];

  return (
    <div className="settings-panel capability-library-panel">
      <div className="settings-section-title dynamic-tools-heading">
        <div>
          <h2>{t("capabilityLibrary")}</h2>
          <span>{t("capabilityLibrarySummary")}</span>
        </div>
        <span className={`tool-status-pill ${library?.enabled ? "enabled" : ""}`}>
          {library?.enabled ? t("enabled") : t("observeMode")}
        </span>
      </div>

      <section className="settings-maintenance-group">
        <div className="settings-maintenance-group-title">
          <h3>{t("runCapabilitySummary")}</h3>
          <span>{runSummary?.runtime_mode ?? library?.runtime_mode ?? "observe"}</span>
        </div>
        <div className="capability-summary-grid">
          <CapabilityMetric label={t("capabilities")} value={library?.evaluation.total ?? 0} />
          <CapabilityMetric
            label={t("activeCandidates")}
            value={library?.evaluation.active_candidates ?? 0}
          />
          <CapabilityMetric label={t("draft")} value={library?.evaluation.drafts ?? 0} />
          <CapabilityMetric label={t("blocked")} value={library?.evaluation.blocked ?? 0} />
        </div>
        <div className="capability-run-flags">
          <span>{runSummary?.approval_required ? t("approvalRequired") : t("approvalOptional")}</span>
          <span>{runSummary?.sandboxed ? t("sandboxed") : t("notSandboxed")}</span>
          <span>{runSummary?.synthesizer_guard_enabled ? t("synthesizerGuarded") : t("synthesizerGuardMissing")}</span>
        </div>
        <div className="dynamic-tools-action-row">
          <Button
            type="button"
            variant="secondary"
            size="sm"
            loading={busyAction === "refresh"}
            onClick={() =>
              void runCapabilityAction("refresh", () => onRefresh())
            }
          >
            {t("refresh")}
          </Button>
          <Button
            type="button"
            variant="secondary"
            size="sm"
            loading={busyAction === "validate"}
            onClick={() =>
              void runCapabilityAction("validate", () => onValidate())
            }
          >
            {t("validateCapabilities")}
          </Button>
        </div>
      </section>

      <div className="capability-library-layout">
        <div className="capability-list">
          {library?.capabilities.length ? (
            library.capabilities.map((capability) => (
              <Button
                key={capability.id}
                type="button"
                variant="ghost"
                align="start"
                fullWidth
                className={
                  selected?.id === capability.id
                    ? "capability-list-item active"
                    : "capability-list-item"
                }
                onClick={() => setSelectedId(capability.id)}
              >
                <span className="item-title">{capability.name}</span>
                <span className="item-meta">{capability.id}</span>
                <span className={`capability-status ${capability.status}`}>
                  {capability.status}
                </span>
              </Button>
            ))
          ) : (
            <div className="settings-placeholder">{t("noCapabilities")}</div>
          )}
        </div>

        <div className="capability-detail">
          {selected ? (
            <CapabilityDetail
              capability={selected}
              busyAction={busyAction}
              onPromote={(trusted) =>
                runCapabilityAction("promote", () =>
                  onPromote(selected.id, trusted),
                )
              }
              onBlock={() =>
                runCapabilityAction("block", () => onBlock(selected.id))
              }
              onDeleteDraft={() =>
                runCapabilityAction("delete", () =>
                  onDeleteDraft(selected.id),
                )
              }
            />
          ) : (
            <div className="settings-placeholder">{t("selectCapability")}</div>
          )}
        </div>
      </div>

      {diagnostics.length > 0 && (
        <div className="capability-diagnostics">
          {diagnostics.slice(0, 8).map((diagnostic, index) => (
            <div
              key={`${diagnostic.capability_id ?? "global"}-${index}`}
              className={`settings-banner ${diagnostic.severity === "error" ? "error" : ""}`}
            >
              {diagnostic.message}
            </div>
          ))}
        </div>
      )}
      {message && (
        <div className={`settings-banner ${message.toLowerCase().includes("error") ? "error" : ""}`}>
          {message}
        </div>
      )}
    </div>
  );
}

function CapabilityMetric({ label, value }: { label: string; value: number }) {
  return (
    <div className="capability-metric">
      <strong>{value}</strong>
      <span>{label}</span>
    </div>
  );
}

function CapabilityDetail({
  capability,
  busyAction,
  onPromote,
  onBlock,
  onDeleteDraft,
}: {
  capability: CapabilitySummary;
  busyAction: string;
  onPromote: (trusted: boolean) => Promise<void>;
  onBlock: () => Promise<void>;
  onDeleteDraft: () => Promise<void>;
}) {
  const canDelete = capability.status === "draft";
  const permissions = capability.permissions ?? [];
  const sideEffects = capability.side_effects ?? [];
  return (
    <section className="settings-maintenance-group capability-detail-card">
      <div className="settings-maintenance-group-title">
        <h3>{capability.name}</h3>
        <span>{capability.id}</span>
      </div>
      <p>{capability.description || t("noCapabilityDescription")}</p>
      <div className="capability-meta-grid">
        <span>{t("status")}</span>
        <strong>{capability.status}</strong>
        <span>{t("risk")}</span>
        <strong>{capability.risk_level}</strong>
        <span>{t("trustLevel")}</span>
        <strong>{capability.trust_level}</strong>
        <span>{t("source")}</span>
        <strong>{capability.source || t("none")}</strong>
        <span>{t("tools")}</span>
        <strong>{capability.tools.length ? capability.tools.join(", ") : t("none")}</strong>
        <span>{t("permissions")}</span>
        <strong>{permissions.length ? permissions.join(", ") : t("none")}</strong>
        <span>{t("sideEffects")}</span>
        <strong>{sideEffects.length ? sideEffects.join(", ") : t("none")}</strong>
      </div>
      <div className="capability-action-row capability-actions">
        <Button
          type="button"
          variant="secondary"
          size="sm"
          loading={busyAction === "promote"}
          onClick={() => {
            if (window.confirm(t("confirmPromoteCapability"))) {
              void onPromote(false);
            }
          }}
        >
          {t("promoteCapability")}
        </Button>
        <Button
          type="button"
          variant="secondary"
          size="sm"
          loading={busyAction === "promote"}
          onClick={() => {
            if (window.confirm(t("confirmTrustCapability"))) {
              void onPromote(true);
            }
          }}
        >
          {t("trustCapability")}
        </Button>
        <Button
          type="button"
          variant="secondary"
          size="sm"
          loading={busyAction === "block"}
          onClick={() => void onBlock()}
        >
          {t("blockCapability")}
        </Button>
        <Button
          type="button"
          variant="secondary"
          size="sm"
          disabled={!canDelete}
          loading={busyAction === "delete"}
          onClick={() => {
            if (window.confirm(t("confirmDeleteCapabilityDraft"))) {
              void onDeleteDraft();
            }
          }}
        >
          {t("deleteDraft")}
        </Button>
      </div>
    </section>
  );
}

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
