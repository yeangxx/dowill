import { ChevronDown, CircleStop, Languages, Moon, Sun } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { t } from "../../i18n";
import type {
  AgentRunView,
  AuthorizationLevel,
  DesktopAppState,
  LocaleMode,
  PermissionMode,
  ProviderDraft,
  ThemeMode,
} from "../../types";
import { shortPath } from "../../utils";
import { Button, IconButton, Select } from "../ui";

export function TaskTopbar({
  app,
  runView,
  permissionDraft,
  authorizationDraft,
  providers,
  activeProvider,
  activeModel,
  busy,
  hasActiveRun,
  onPermissionMode,
  onAuthorizationLevel,
  onModelChange,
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
  busy: boolean;
  hasActiveRun: boolean;
  onPermissionMode: (value: PermissionMode) => void;
  onAuthorizationLevel: (value: AuthorizationLevel) => void;
  onModelChange: (provider: string, model: string) => void;
  onStop: () => void;
  onTheme: (value: ThemeMode) => void;
  onLocale: (value: LocaleMode) => void;
  theme: ThemeMode;
  locale: LocaleMode;
}) {
  const title = app?.project_path
    ? shortPath(app.project_path)
    : t("openDWorkbench");

  return (
    <header className="task-topbar">
      <div className="task-title-wrap">
        <span className="task-title-stack">
          <h1>{title}</h1>
          {app?.project_path ? (
            <small className="task-project-path">{app.project_path}</small>
          ) : null}
        </span>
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
        <Select
          className="topbar-control topbar-select topbar-select-permission"
          aria-label={t("permissionMode")}
          value={permissionDraft}
          onChange={(event) =>
            onPermissionMode(event.target.value as PermissionMode)
          }
        >
          <option value="ask">{t("permissionAsk")}</option>
          <option value="plan">{t("permissionPlan")}</option>
          <option value="auto">{t("permissionAuto")}</option>
        </Select>
        <Select
          className="topbar-control topbar-select topbar-select-authorization"
          aria-label={t("authorizationLevel")}
          value={authorizationDraft}
          onChange={(event) =>
            onAuthorizationLevel(event.target.value as AuthorizationLevel)
          }
        >
          <option value="auto">{t("authorizationAuto")}</option>
          <option value="strict">{t("authorizationStrict")}</option>
          <option value="full">{t("authorizationFull")}</option>
        </Select>
        <IconButton
          type="button"
          className="topbar-control topbar-icon-button"
          variant="secondary"
          aria-label={t("theme")}
          onClick={() => onTheme(theme === "light" ? "dark" : "light")}
        >
          {theme === "light" ? (
            <Moon size={15} aria-hidden="true" />
          ) : (
            <Sun size={15} aria-hidden="true" />
          )}
        </IconButton>
        <Button
          type="button"
          variant="secondary"
          size="sm"
          className="topbar-control topbar-language-button"
          aria-label={t("language")}
          onClick={() => onLocale(locale === "zh-CN" ? "en-US" : "zh-CN")}
        >
          <Languages size={15} aria-hidden="true" />
          <span>{locale === "zh-CN" ? "EN" : "ZH"}</span>
        </Button>
        <Button
          type="button"
          variant="danger"
          size="sm"
          className="topbar-control topbar-stop-button"
          onClick={onStop}
          style={{ visibility: hasActiveRun ? "visible" : "hidden" }}
          tabIndex={hasActiveRun ? 0 : -1}
          aria-hidden={!hasActiveRun}
        >
          <CircleStop size={14} aria-hidden="true" />
          <span>{t("stop")}</span>
        </Button>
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

  useEffect(() => {
    if (!activeProvider) return;
    setExpandedProviders((prev) => {
      if (prev.has(activeProvider)) return prev;
      const next = new Set(prev);
      next.add(activeProvider);
      return next;
    });
  }, [activeProvider]);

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
      <Button
        type="button"
        className="topbar-control model-selector-trigger"
        variant="secondary"
        size="sm"
        onClick={() => setOpen((prev) => !prev)}
        aria-haspopup="listbox"
        aria-expanded={open}
      >
        <span className="model-selector-label" title={displayLabel}>
          {displayLabel}
        </span>
        <ChevronDown size={14} aria-hidden="true" />
      </Button>
      {open && (
        <div className="model-selector-dropdown" role="listbox">
          {providers.length === 0 && (
            <div className="model-selector-empty">{t("noModels")}</div>
          )}
          {providers.map((provider) => (
            <div key={provider.name} className="model-selector-group">
              <Button
                type="button"
                variant="ghost"
                size="sm"
                align="between"
                fullWidth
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
                  }}
                />
              </Button>
              {expandedProviders.has(provider.name) && (
                <div className="model-selector-options">
                  {provider.models.length === 0 ? (
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      align="start"
                      fullWidth
                      selected={activeProvider === provider.name && !activeModel}
                      className="model-selector-option"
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
                    </Button>
                  ) : (
                    provider.models.map((model) => {
                      const isActive =
                        activeProvider === provider.name &&
                        activeModel === model.name;
                      return (
                        <Button
                          key={model.name}
                          type="button"
                          variant="ghost"
                          size="sm"
                          align="start"
                          fullWidth
                          selected={isActive}
                          className="model-selector-option"
                          onClick={() => {
                            onModelChange(provider.name, model.name);
                            setOpen(false);
                          }}
                          role="option"
                          aria-selected={isActive}
                        >
                          {model.name}
                        </Button>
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
