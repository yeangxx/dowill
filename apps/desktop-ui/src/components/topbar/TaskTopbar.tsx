import {
  CircleStop,
  Languages,
  Moon,
  Save,
  Search,
  Sun,
} from "lucide-react";
import { t } from "../../i18n";
import type {
  AgentRunView,
  DesktopAppState,
  LocaleMode,
  PermissionMode,
} from "../../types";

export function TaskTopbar({
  app,
  runView,
  modelDraft,
  permissionDraft,
  onModelDraft,
  onPermissionDraft,
  onSave,
  onStop,
  onTheme,
  onLocale,
  busy,
  theme,
  locale,
}: {
  app?: DesktopAppState;
  runView: AgentRunView;
  modelDraft: string;
  permissionDraft: PermissionMode;
  onModelDraft: (value: string) => void;
  onPermissionDraft: (value: PermissionMode) => void;
  onSave: () => void;
  onStop: () => void;
  onTheme: () => void;
  onLocale: () => void;
  busy: boolean;
  theme: string;
  locale: LocaleMode;
}) {
  const title = app?.current_session_id
    ? `${runView.title} · ${app.current_session_id.slice(0, 8)}`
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
        <label className="topbar-search">
          <Search size={14} aria-hidden="true" />
          <span className="sr-only">{t("search")}</span>
          <input
            aria-label={t("model")}
            value={modelDraft}
            onChange={(event) => onModelDraft(event.target.value)}
          />
        </label>
        <select
          aria-label={t("permissionMode")}
          value={permissionDraft}
          onChange={(event) =>
            onPermissionDraft(event.target.value as PermissionMode)
          }
        >
          <option value="ask">ask</option>
          <option value="plan">plan</option>
          <option value="auto">auto</option>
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
          <span>{locale === "zh-CN" ? "EN" : "中"}</span>
        </button>
        <button
          type="button"
          className="command"
          onClick={onSave}
          disabled={busy}
        >
          <Save size={14} aria-hidden="true" />
          <span>{t("save")}</span>
        </button>
        <button type="button" className="command danger" onClick={onStop}>
          <CircleStop size={14} aria-hidden="true" />
          <span>{t("stop")}</span>
        </button>
      </div>
    </header>
  );
}
