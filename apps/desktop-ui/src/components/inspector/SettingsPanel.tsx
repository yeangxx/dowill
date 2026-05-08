import { t } from "../../i18n";
import type { DesktopAppState, PermissionMode } from "../../types";
import { Panel } from "../common/Panel";
import { Button, Input, Select } from "../ui";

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
        <Input
          value={modelDraft}
          onChange={(event) => onModelDraft(event.target.value)}
        />
      </label>
      <label className="field">
        <span>{t("permissionMode")}</span>
        <Select
          value={permissionDraft}
          onChange={(event) =>
            onPermissionDraft(event.target.value as PermissionMode)
          }
        >
          <option value="ask">{t("permissionAsk")}</option>
          <option value="plan">{t("permissionPlan")}</option>
          <option value="auto">{t("permissionAuto")}</option>
        </Select>
      </label>
      <div className="settings-grid">
        <span>{t("project")}</span>
        <strong>{app?.project_path ?? "<none>"}</strong>
        <span>{t("logs")}</span>
        <strong>{app?.logs_dir ?? "<none>"}</strong>
        <span>{t("version")}</span>
        <strong>{app?.app_version ?? "<none>"}</strong>
      </div>
      <Button type="button" variant="primary" onClick={onSave}>
        {t("save")}
      </Button>
    </Panel>
  );
}
