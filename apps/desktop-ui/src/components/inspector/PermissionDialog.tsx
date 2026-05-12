import { selectPermissionReview } from "../../features/chat-runtime";
import { t } from "../../i18n";
import type { RuntimeEvent } from "../../types";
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
