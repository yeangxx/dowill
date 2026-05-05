import { t } from "../../i18n";
import type { GitCommitFile, GitLogEntry } from "../../types";
import { DiffView } from "./DiffView";
import { statusColorClass } from "./gitStatus";

export function CommitHistoryPanel({
  logSearch,
  onLogSearchChange,
  logBusy,
  logEntries,
  selectedCommit,
  onSelectCommit,
}: {
  logSearch: string;
  onLogSearchChange: (value: string) => void;
  logBusy: boolean;
  logEntries: GitLogEntry[];
  selectedCommit: string | null;
  onSelectCommit: (hash: string) => void;
}) {
  return (
    <>
      <div className="gc-log-search">
        <input
          type="text"
          className="gc-log-search-input"
          placeholder={t("searchCommits")}
          value={logSearch}
          onChange={(e) => onLogSearchChange(e.target.value)}
        />
        {logSearch && (
          <button
            type="button"
            className="gc-log-search-clear"
            onClick={() => onLogSearchChange("")}
            aria-label={t("clear")}
          >
            ×
          </button>
        )}
      </div>

      {logBusy ? (
        <div className="gc-empty">{t("loading")}</div>
      ) : (
        <CommitHistoryList
          logSearch={logSearch}
          logEntries={logEntries}
          selectedCommit={selectedCommit}
          onSelectCommit={onSelectCommit}
        />
      )}
    </>
  );
}

function CommitHistoryList({
  logSearch,
  logEntries,
  selectedCommit,
  onSelectCommit,
}: {
  logSearch: string;
  logEntries: GitLogEntry[];
  selectedCommit: string | null;
  onSelectCommit: (hash: string) => void;
}) {
  const q = logSearch.trim().toLowerCase();
  const filtered = q
    ? logEntries.filter(
        (entry) =>
          entry.hash.toLowerCase().includes(q) ||
          entry.hash_full.toLowerCase().includes(q) ||
          entry.message.toLowerCase().includes(q) ||
          entry.author.toLowerCase().includes(q),
      )
    : logEntries;

  if (filtered.length === 0) {
    return <div className="gc-empty">{q ? t("noResults") : t("noCommits")}</div>;
  }

  return (
    <ul className="gc-log-list">
      {filtered.map((entry) => (
        <li
          key={entry.hash}
          className={
            selectedCommit === entry.hash ? "gc-log-item active" : "gc-log-item"
          }
          onClick={() => onSelectCommit(entry.hash)}
          role="button"
          tabIndex={0}
        >
          <span className="gc-log-hash">{entry.hash}</span>
          <span className="gc-log-msg">{entry.message}</span>
          <span className="gc-log-meta">
            <span className="gc-log-author">{entry.author}</span>
            <span className="gc-log-date">
              {formatRelativeDate(entry.date)}
            </span>
          </span>
        </li>
      ))}
    </ul>
  );
}

export function CommitDiffPanel({
  selectedCommit,
  commitFiles,
  commitFilesBusy,
  selectedCommitFile,
  commitDiff,
  commitDiffBusy,
  onClose,
  onShowAllFiles,
  onShowCommitFile,
}: {
  selectedCommit: string | null;
  commitFiles: GitCommitFile[];
  commitFilesBusy: boolean;
  selectedCommitFile: string | null;
  commitDiff: string;
  commitDiffBusy: boolean;
  onClose: () => void;
  onShowAllFiles: () => void;
  onShowCommitFile: (hash: string, path: string) => void;
}) {
  if (!selectedCommit) {
    return (
      <div className="gc-placeholder">
        <span className="muted">{t("selectFileToDiff")}</span>
      </div>
    );
  }

  if (commitFilesBusy) {
    return <div className="gc-empty">{t("loading")}</div>;
  }

  return (
    <div className="gc-diff-panel">
      <div className="gc-diff-header">
        <span className="gc-diff-title">
          {t("commitDetails")}
          <span className="gc-diff-hash"> {selectedCommit}</span>
        </span>
        <button type="button" className="gc-text-btn" onClick={onClose}>
          {t("close")}
        </button>
      </div>

      {commitFiles.length > 1 && (
        <div className="gc-file-tabs">
          <button
            type="button"
            className={
              selectedCommitFile === null ? "gc-file-tab active" : "gc-file-tab"
            }
            onClick={onShowAllFiles}
          >
            {t("showAllFiles")}
          </button>
          {commitFiles.map((file) => (
            <button
              key={file.path}
              type="button"
              className={
                selectedCommitFile === file.path
                  ? "gc-file-tab active"
                  : "gc-file-tab"
              }
              onClick={() => onShowCommitFile(selectedCommit, file.path)}
            >
              <span
                className={`gc-status-badge ${statusColorClass(file.status)}`}
              >
                {file.status}
              </span>
              <span className="gc-file-tab-name" title={file.path}>
                {file.path.includes("/")
                  ? file.path.slice(file.path.lastIndexOf("/") + 1)
                  : file.path}
              </span>
            </button>
          ))}
        </div>
      )}

      {commitDiffBusy ? (
        <div className="gc-empty">{t("loading")}</div>
      ) : commitDiff ? (
        <div className="gc-diff-scroll">
          <DiffView diff={commitDiff} />
        </div>
      ) : null}
    </div>
  );
}

function formatRelativeDate(isoDate: string): string {
  try {
    const date = new Date(isoDate);
    const now = new Date();
    const diffMs = now.getTime() - date.getTime();
    const seconds = Math.floor(diffMs / 1000);
    const minutes = Math.floor(seconds / 60);
    const hours = Math.floor(minutes / 60);
    const days = Math.floor(hours / 24);

    if (days > 30) {
      return date.toLocaleDateString();
    }
    if (days > 0) {
      return `${days}d ago`;
    }
    if (hours > 0) {
      return `${hours}h ago`;
    }
    if (minutes > 0) {
      return `${minutes}m ago`;
    }
    return "just now";
  } catch {
    return isoDate;
  }
}
