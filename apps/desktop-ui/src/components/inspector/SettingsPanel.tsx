import { t } from "../../i18n";
import type { DesktopAppState, PermissionMode } from "../../types";
import { Panel } from "../common/Panel";

export function SettingsPanel({
  app,
  modelDraft,
  permissionDraft,
  onModelDraft,
  onPermissionDraft,
  onSave,
}: {
  app?: DesktopAppState;
  modelDraft: string;
  permissionDraft: PermissionMode;
  onModelDraft: (value: string) => void;
  onPermissionDraft: (value: PermissionMode) => void;
  onSave: () => void;
}) {
  return (
    <Panel title={t("settings")}>
      <label className="field">
        <span>{t("model")}</span>
        <input
          value={modelDraft}
          onChange={(event) => onModelDraft(event.target.value)}
        />
      </label>
      <label className="field">
        <span>{t("permissionMode")}</span>
        <select
          value={permissionDraft}
          onChange={(event) =>
            onPermissionDraft(event.target.value as PermissionMode)
          }
        >
          <option value="ask">{t("permissionAsk")}</option>
          <option value="plan">{t("permissionPlan")}</option>
          <option value="auto">{t("permissionAuto")}</option>
        </select>
      </label>
      <div className="settings-grid">
        <span>{t("project")}</span>
        <strong>{app?.project_path ?? "<none>"}</strong>
        <span>{t("logs")}</span>
        <strong>{app?.logs_dir ?? "<none>"}</strong>
        <span>{t("version")}</span>
        <strong>{app?.app_version ?? "<none>"}</strong>
      </div>
      <button type="button" className="command" onClick={onSave}>
        {t("save")}
      </button>
    </Panel>
  );
}
