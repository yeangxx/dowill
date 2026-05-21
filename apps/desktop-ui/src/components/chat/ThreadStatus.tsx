import { t } from "../../i18n";
import type { AgentRunView } from "../../types";
import { ErrorDiagnosticView, isErrorDiagnostic } from "./ErrorDiagnosticView";

export function ThreadStatus({
  error,
  errorDiagnostic,
  runView,
}: {
  error: string;
  errorDiagnostic: unknown;
  runView: AgentRunView;
}) {
  return (
    <>
      {error && (
        <div className="thread-error">
          <strong>{error}</strong>
          {isErrorDiagnostic(errorDiagnostic) ? (
            <ErrorDiagnosticView diagnostic={errorDiagnostic} />
          ) : null}
        </div>
      )}
      {!error && runView.status === "cancelled" ? (
        <div className="thread-notice" role="status">
          <strong>{t("conversationStoppedTitle")}</strong>
          <span>{runView.summary || t("conversationStoppedDetail")}</span>
        </div>
      ) : null}
    </>
  );
}
