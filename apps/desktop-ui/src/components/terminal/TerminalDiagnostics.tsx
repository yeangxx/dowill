import { t } from "../../i18n";
import type { TermDiagnostic } from "../../types";
import { Button, IconButton } from "../ui";

interface TerminalDiagnosticsProps {
  diagnostics: TermDiagnostic[];
  onClose: () => void;
  onApplyCommand?: (cmd: string) => void;
}

function severityLabel(severity: string): string {
  switch (severity) {
    case "error":
      return t("termErrorSeverity");
    case "warning":
      return t("termWarningSeverity");
    default:
      return t("termInfoSeverity");
  }
}

export function TerminalDiagnostics({
  diagnostics,
  onClose,
  onApplyCommand,
}: TerminalDiagnosticsProps) {
  const errorCount = diagnostics.filter((d) => d.severity === "error").length;
  const warningCount = diagnostics.filter(
    (d) => d.severity === "warning",
  ).length;

  return (
    <div className="term-diag-panel">
      <div className="term-diag-header">
        <span className="term-diag-title">{t("termDiagnostics")}</span>
        <div className="term-diag-summary">
          {errorCount > 0 && (
            <span className="term-diag-count term-diag-errors">
              {errorCount} {t("termErrorSeverity")}
            </span>
          )}
          {warningCount > 0 && (
            <span className="term-diag-count term-diag-warnings">
              {warningCount} {t("termWarningSeverity")}
            </span>
          )}
        </div>
        <IconButton
          type="button"
          size="sm"
          className="term-diag-close"
          onClick={onClose}
        >
          ×
        </IconButton>
      </div>
      <div className="term-diag-list">
        {diagnostics.length === 0 ? (
          <div className="muted term-diag-empty">{t("termNoDiagnostics")}</div>
        ) : (
          diagnostics.map((diag) => (
            <div
              key={diag.id}
              className={`term-diag-item term-diag-${diag.severity}`}
            >
              <div className="term-diag-item-header">
                <span
                  className={`term-diag-severity term-diag-severity-${diag.severity}`}
                >
                  {severityLabel(diag.severity)}
                </span>
                <span className="term-diag-source">{diag.source}</span>
                <span className="term-diag-time">
                  {new Date(diag.timestamp).toLocaleTimeString()}
                </span>
              </div>
              <div className="term-diag-message">{diag.message}</div>
              {diag.detail && (
                <pre className="term-diag-detail">{diag.detail}</pre>
              )}
              {diag.suggestedCommand && onApplyCommand && (
                <div className="term-diag-suggest">
                  <span className="term-diag-suggest-label">
                    {t("termDiagSuggest")}:
                  </span>
                  <code className="term-diag-suggest-cmd">
                    {diag.suggestedCommand}
                  </code>
                  <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    className="term-diag-apply"
                    onClick={() => onApplyCommand(diag.suggestedCommand!)}
                  >
                    {t("termDiagApply")}
                  </Button>
                </div>
              )}
            </div>
          ))
        )}
      </div>
    </div>
  );
}
