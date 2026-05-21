import { t } from "../../../i18n";
import { Button } from "../../../components/ui";
import type { RunTraceStep } from "../domain/run-trace";

export type RunTracePermissionActionHandler = (
  requestId: string,
  allow: boolean,
  alwaysAllowSession: boolean,
) => void;

export function RunTracePermissionActions({
  step,
  onPermissionAction,
}: {
  step: RunTraceStep;
  onPermissionAction?: RunTracePermissionActionHandler;
}) {
  if (!step.canAct || !step.permissionRequestId || !onPermissionAction) {
    return null;
  }

  const target = step.target || step.title;
  const requestId = step.permissionRequestId;
  return (
    <span className="run-trace-actions">
      <Button
        type="button"
        size="sm"
        variant="secondary"
        aria-label={`${t("runTraceApproveStep")} ${target}`}
        onClick={() => onPermissionAction(requestId, true, false)}
      >
        {t("allow")}
      </Button>
      <Button
        type="button"
        size="sm"
        variant="secondary"
        aria-label={`${t("runTraceApproveStepForSession")} ${target}`}
        onClick={() => onPermissionAction(requestId, true, true)}
      >
        {t("sessionAllow")}
      </Button>
      <Button
        type="button"
        size="sm"
        variant="danger"
        aria-label={`${t("runTraceRejectStep")} ${target}`}
        onClick={() => onPermissionAction(requestId, false, false)}
      >
        {t("deny")}
      </Button>
    </span>
  );
}
