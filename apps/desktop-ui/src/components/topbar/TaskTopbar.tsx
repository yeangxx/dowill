import { ChevronDown, CircleStop, Languages, Moon, Sun } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { t } from "../../i18n";
import type {
  AgentRunView,
  AuthorizationLevel,
  DesktopAppState,
  ExecutionProfileKind,
  LocaleMode,
  PermissionMode,
  ProviderDraft,
} from "../../types";

export function TaskTopbar({
  app,
  runView,
  permissionDraft,
  authorizationDraft,
  providers,
  activeProvider,
  activeModel,
  executionProfile,
  busy,
  hasActiveRun,
  onPermissionMode,
  onAuthorizationLevel,
  onModelChange,
  onExecutionProfileChange,
  onStop,
  onTheme,
  onLocale,
  theme,
  locale,
}: {
  app?: DesktopAppState;
  runView: AgentRunView;
  permissionDraft: PermissionMode;
  authorizationDraft: AuthorizationLevel;
  providers: ProviderDraft[];
  activeProvider?: string;
  activeModel?: string;
  executionProfile: ExecutionProfileKind;
  busy: boolean;
  hasActiveRun: boolean;
  onPermissionMode: (value: PermissionMode) => void;
  onAuthorizationLevel: (value: AuthorizationLevel) => void;
  onModelChange: (provider: string, model: string) => void;
  onExecutionProfileChange: (value: ExecutionProfileKind) => void;
  onStop: () => void;
  onTheme: () => void;
  onLocale: () => void;
  theme: string;
  locale: LocaleMode;
}) {
  const title = app?.current_session_id
    ? `${runView.title} ${app.current_session_id.slice(0, 8)}`
    : runView.title || t("openDWorkbench");

  return (
    <header className="task-topbar">
      <div className="task-title-wrap">
        <h1>{title}</h1>
        <span className={`run-badge run-badge-${runView.status}`}>
          {runView.status}
        </span>
      </div>
      <div className="topbar-tools">
        <ModelSelector
          providers={providers}
          activeProvider={activeProvider}
          activeModel={activeModel}
          onModelChange={onModelChange}
        />
        <select
          aria-label={t("executionMode")}
          value={executionProfile}
          disabled={busy}
          onChange={(event) =>
            onExecutionProfileChange(
              event.target.value as ExecutionProfileKind,
            )
          }
        >
          <option value="normal">{t("executionModeNormal")}</option>
          <option value="fast">{t("executionModeFast")}</option>
          <option value="faster">{t("executionModeFaster")}</option>
        </select>
        <select
          aria-label={t("permissionMode")}
          value={permissionDraft}
          onChange={(event) =>
            onPermissionMode(event.target.value as PermissionMode)
          }
        >
          <option value="ask">{t("permissionAsk")}</option>
          <option value="plan">{t("permissionPlan")}</option>
          <option value="auto">{t("permissionAuto")}</option>
        </select>
        <select
          aria-label={t("authorizationLevel")}
          value={authorizationDraft}
          onChange={(event) =>
            onAuthorizationLevel(event.target.value as AuthorizationLevel)
          }
        >
          <option value="auto">{t("authorizationAuto")}</option>
          <option value="strict">{t("authorizationStrict")}</option>
          <option value="full">{t("authorizationFull")}</option>
        </select>
        <button
          type="button"
          className="icon-command"
          aria-label={t("theme")}
          onClick={onTheme}
        >
          {theme === "light" ? (
            <Moon size={15} aria-hidden="true" />
          ) : (
            <Sun size={15} aria-hidden="true" />
          )}
        </button>
        <button
          type="button"
          className="icon-command"
          aria-label={t("language")}
          onClick={onLocale}
        >
          <Languages size={15} aria-hidden="true" />
          <span>{locale === "zh-CN" ? "EN" : "ZH"}</span>
        </button>
        <button
          type="button"
          className="command danger"
          onClick={onStop}
          style={{ visibility: hasActiveRun ? "visible" : "hidden" }}
          tabIndex={hasActiveRun ? 0 : -1}
          aria-hidden={!hasActiveRun}
        >
          <CircleStop size={14} aria-hidden="true" />
          <span>{t("stop")}</span>
        </button>
      </div>
    </header>
  );
}

function ModelSelector({
  providers,
  activeProvider,
  activeModel,
  onModelChange,
}: {
  providers: ProviderDraft[];
  activeProvider?: string;
  activeModel?: string;
  onModelChange: (provider: string, model: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const [expandedProviders, setExpandedProviders] = useState<Set<string>>(
    () => new Set(activeProvider ? [activeProvider] : []),
  );
  const containerRef = useRef<HTMLDivElement>(null);

  const displayLabel = activeProvider
    ? `${activeProvider} / ${activeModel || "default"}`
    : t("selectModel");

  const toggleProvider = useCallback((name: string) => {
    setExpandedProviders((prev) => {
      const next = new Set(prev);
      if (next.has(name)) next.delete(name);
      else next.add(name);
      return next;
    });
  }, []);

  useEffect(() => {
    function handleClickOutside(event: MouseEvent) {
      if (
        containerRef.current &&
        !containerRef.current.contains(event.target as Node)
      ) {
        setOpen(false);
      }
    }
    if (open) {
      document.addEventListener("mousedown", handleClickOutside);
    }
    return () => document.removeEventListener("mousedown", handleClickOutside);
  }, [open]);

  return (
    <div className="model-selector" ref={containerRef}>
      <button
        type="button"
        className="model-selector-trigger"
        onClick={() => setOpen((prev) => !prev)}
        aria-haspopup="listbox"
        aria-expanded={open}
      >
        <span className="model-selector-label">{displayLabel}</span>
        <ChevronDown size={14} aria-hidden="true" />
      </button>
      {open && (
        <div className="model-selector-dropdown" role="listbox">
          {providers.length === 0 && (
            <div className="model-selector-empty">{t("noModels")}</div>
          )}
          {providers.map((provider) => (
            <div key={provider.name} className="model-selector-group">
              <button
                type="button"
                className="model-selector-group-header"
                onClick={() => toggleProvider(provider.name)}
              >
                <span>{provider.name}</span>
                <ChevronDown
                  size={12}
                  aria-hidden="true"
                  style={{
                    transform: expandedProviders.has(provider.name)
                      ? "rotate(180deg)"
                      : "rotate(0deg)",
                    transition: "transform 0.15s",
                  }}
                />
              </button>
              {expandedProviders.has(provider.name) && (
                <div className="model-selector-options">
                  {provider.models.length === 0 ? (
                    <button
                      type="button"
                      className={
                        activeProvider === provider.name && !activeModel
                          ? "model-selector-option active"
                          : "model-selector-option"
                      }
                      onClick={() => {
                        onModelChange(provider.name, "");
                        setOpen(false);
                      }}
                      role="option"
                      aria-selected={
                        activeProvider === provider.name && !activeModel
                      }
                    >
                      default
                    </button>
                  ) : (
                    provider.models.map((model) => {
                      const isActive =
                        activeProvider === provider.name &&
                        activeModel === model.name;
                      return (
                        <button
                          key={model.name}
                          type="button"
                          className={
                            isActive
                              ? "model-selector-option active"
                              : "model-selector-option"
                          }
                          onClick={() => {
                            onModelChange(provider.name, model.name);
                            setOpen(false);
                          }}
                          role="option"
                          aria-selected={isActive}
                        >
                          {model.name}
                        </button>
                      );
                    })
                  )}
                </div>
              )}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
