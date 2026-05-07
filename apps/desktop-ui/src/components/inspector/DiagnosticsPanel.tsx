import type { ApiClient } from "../../ipc";
import { t } from "../../i18n";
import { List, Panel } from "../common/Panel";

export function DiagnosticsPanel({
  report,
  onRefresh,
  onTest,
  onCalibrate,
}: {
  report: ReturnType<ApiClient["getModelDiagnostics"]> extends Promise<infer T>
    ? T | undefined
    : never;
  onRefresh: () => void;
  onTest: () => Promise<unknown>;
  onCalibrate: () => Promise<unknown>;
}) {
  return (
    <Panel title={t("diagnostics")}>
      {!report ? (
        <div className="muted">{t("empty")}</div>
      ) : (
        <>
          <div className="item-meta">
            {t("diagnosticProvider")}: {report.active_provider ?? `<${t("none")}>`}
          </div>
          <div className="item-meta">{t("diagnosticModel")}: {report.resolved_model}</div>
          <div className="item-meta">
            {t("diagnosticApiBase")}: {report.api_base ?? `<${t("defaultValue")}>`}
          </div>
          <div className="item-meta">
            {t("diagnosticProtocol")}: {report.request_protocol}
          </div>
          <div className="item-meta">
            {t("diagnosticRequestUrl")}: {report.request_url ?? `<${t("none")}>`}
          </div>
          <div className="item-meta">
            {t("diagnosticCredentialProvider")}: {report.effective_credential_provider}
          </div>
          <div className="item-meta">
            {t("credentialSource")}: {report.credential_source}
          </div>
          <div className="item-meta">
            {t("diagnosticAuthStrategy")}: {report.auth_strategy}
          </div>
          <List
            items={report.diagnostics}
            empty={t("empty")}
            render={(diagnostic) => (
              <div
                key={`${diagnostic.severity}-${diagnostic.code}`}
                className="event"
              >
                <div className="item-title">
                  {diagnostic.severity}: {diagnostic.code}
                </div>
                <div className="item-meta">{diagnostic.summary}</div>
                <div className="muted">{diagnostic.recommended_fix}</div>
              </div>
            )}
          />
        </>
      )}
      <div className="row">
        <button type="button" className="command" onClick={onRefresh}>
          {t("refresh")}
        </button>
        <button type="button" className="command" onClick={() => void onTest()}>
          {t("testConnection")}
        </button>
        <button
          type="button"
          className="command"
          onClick={() => void onCalibrate()}
        >
          {t("calibrate")}
        </button>
      </div>
    </Panel>
  );
}
