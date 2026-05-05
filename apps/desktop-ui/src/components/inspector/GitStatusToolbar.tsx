import { t } from "../../i18n";

export function GitStatusToolbar({
  branch,
  ahead,
  behind,
  onRefresh,
}: {
  branch: string;
  ahead: number;
  behind: number;
  onRefresh: () => void;
}) {
  return (
    <div className="gc-branch-bar">
      <span className="gc-branch-name">
        <span className="gc-branch-icon" aria-hidden="true">
          ⑂
        </span>
        {branch}
      </span>
      {(ahead > 0 || behind > 0) && (
        <span className="gc-sync-info">
          {ahead > 0 && <span className="gc-ahead">↑{ahead}</span>}
          {behind > 0 && <span className="gc-behind">↓{behind}</span>}
        </span>
      )}
      <button
        type="button"
        className="gc-icon-btn"
        onClick={onRefresh}
        title={t("refreshStatus")}
      >
        ↻
      </button>
    </div>
  );
}
