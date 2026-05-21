import { selectPermissionReview } from "../../features/chat-runtime";
import { t } from "../../i18n";
import type { PermissionReview, RuntimeEvent } from "../../types";
import { Button } from "../ui";

export function PermissionDialog({
  event,
  onRespond,
}: {
  event?: RuntimeEvent;
  onRespond: (allow: boolean, alwaysAllowSession: boolean) => void;
}) {
  if (!event) return null;
  const review = selectPermissionReview(event);
  if (!review) return null;
  return (
    <div
      className={
        review.dangerous
          ? "permission permission-popover dangerous-permission"
          : "permission permission-popover"
      }
      role="dialog"
      aria-label={t("permission")}
      aria-modal="false"
    >
      <div className="permission-head">
        <div className="permission-copy">
          <div className="permission-kicker">{t("permission")}</div>
          <h2>{review.action}</h2>
          {review.affected && (
            <p className="permission-target">{review.affected}</p>
          )}
          {review.reason && (
            <p className="permission-reason">{review.reason}</p>
          )}
          {!review.affected && !review.reason && (
            <p>{t("permissionReviewPrompt")}</p>
          )}
        </div>
        <span className={review.dangerous ? "risk high-risk" : "risk"}>
          {review.dangerous ? t("riskDangerous") : review.risk}
        </span>
      </div>
      <PermissionMetadata review={review} />
      <details className="permission-payload">
        <summary>{t("showTechnicalDetails")}</summary>
        <pre className="json">{JSON.stringify(review.payload, null, 2)}</pre>
      </details>
      <div className="permission-actions">
        <Button
          type="button"
          variant="danger"
          onClick={() => onRespond(false, false)}
        >
          {t("deny")}
        </Button>
        <Button
          type="button"
          variant="secondary"
          onClick={() => onRespond(true, true)}
        >
          {t("sessionAllow")}
        </Button>
        <Button
          type="button"
          variant="primary"
          onClick={() => onRespond(true, false)}
        >
          {t("allow")}
        </Button>
      </div>
    </div>
  );
}

function PermissionMetadata({ review }: { review: PermissionReview }) {
  const rows = [
    review.engine ? [t("engines"), review.engine] : undefined,
    review.toolName ? [t("tools"), review.toolName] : undefined,
    review.capabilities.length
      ? [t("capabilities"), review.capabilities.join(", ")]
      : undefined,
    review.sideEffects.length
      ? [t("sideEffects"), review.sideEffects.join(", ")]
      : undefined,
  ].filter(Boolean) as [string, string][];
  const stepRows = permissionPlanStepRows(review);
  if (rows.length === 0 && stepRows.length === 0) return null;
  return (
    <>
      {rows.length > 0 ? <PermissionGrid rows={rows} /> : null}
      {stepRows.length > 0 ? <PermissionGrid rows={stepRows} /> : null}
    </>
  );
}

function PermissionGrid({ rows }: { rows: [string, string][] }) {
  return (
    <dl className="permission-grid">
      {rows.map(([label, value]) => (
        <FragmentPair key={label} label={label} value={value} />
      ))}
    </dl>
  );
}

function FragmentPair({
  label,
  value,
}: {
  label: string;
  value: string;
}) {
  return (
    <>
      <dt>{label}</dt>
      <dd>
        <strong>{value}</strong>
      </dd>
    </>
  );
}

function permissionPlanStepRows(review: PermissionReview): [string, string][] {
  const step = review.planStep;
  if (!step) return [];
  return [
    step.title ? [t("plan"), step.title] : undefined,
    step.targetRefs.length
      ? [t("planStepTarget"), step.targetRefs.join(", ")]
      : undefined,
    step.allowedToolGroups.length
      ? [t("planStepTools"), step.allowedToolGroups.join(", ")]
      : undefined,
    step.allowedCapabilityTags.length
      ? [t("capabilities"), step.allowedCapabilityTags.join(", ")]
      : undefined,
    step.expectedEffects.length
      ? [t("planStepExpected"), step.expectedEffects.join("; ")]
      : undefined,
    step.doneWhen.length
      ? [t("planStepDoneWhen"), step.doneWhen.join("; ")]
      : undefined,
    step.risk ? [t("risk"), step.risk] : undefined,
  ].filter(Boolean) as [string, string][];
}
