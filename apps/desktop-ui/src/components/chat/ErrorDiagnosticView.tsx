import { t } from "../../i18n";
import type { ErrorDiagnostic } from "../../types";

export function ErrorDiagnosticView({
  diagnostic,
}: {
  diagnostic: ErrorDiagnostic;
}) {
  return (
    <div className="error-diagnostic">
      <p>{diagnostic.summary}</p>
      <div>
        <span>{t("likelyCause")}</span>
        <strong>{diagnostic.likely_cause}</strong>
      </div>
      <div>
        <span>{t("recommendedFix")}</span>
        <strong>{diagnostic.recommended_fix}</strong>
      </div>
    </div>
  );
}

export function isErrorDiagnostic(value: unknown): value is ErrorDiagnostic {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as ErrorDiagnostic).summary === "string" &&
    typeof (value as ErrorDiagnostic).likely_cause === "string" &&
    typeof (value as ErrorDiagnostic).recommended_fix === "string"
  );
}
