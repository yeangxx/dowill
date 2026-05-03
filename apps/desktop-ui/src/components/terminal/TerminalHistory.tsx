import { t } from "../../i18n";
import type { TermCommandEntry } from "../../types";

interface TerminalHistoryProps {
  entries: TermCommandEntry[];
  searchValue: string;
  onSearchChange: (value: string) => void;
  onSelect: (command: string) => void;
  onClose: () => void;
  onToggleBookmark?: (cmdId: string) => void;
}

export function TerminalHistory({
  entries,
  searchValue,
  onSearchChange,
  onSelect,
  onClose,
  onToggleBookmark,
}: TerminalHistoryProps) {
  return (
    <div className="term-history-panel">
      <div className="term-history-header">
        <input
          className="term-history-search"
          type="text"
          value={searchValue}
          onChange={(e) => onSearchChange(e.target.value)}
          placeholder={t("termSearchHistory")}
          autoFocus
          spellCheck={false}
        />
        <button type="button" className="term-history-close" onClick={onClose}>
          ×
        </button>
      </div>
      <div className="term-history-list">
        {entries.length === 0 ? (
          <div className="muted term-history-empty">{t("termNoHistory")}</div>
        ) : (
          entries.map((entry) => (
            <button
              key={entry.id}
              type="button"
              className="term-history-item"
              onClick={() => onSelect(entry.command)}
            >
              <span className="term-history-cmd">{entry.command}</span>
              <span className="term-history-meta">
                <span>{entry.cwd}</span>
                {entry.exitCode !== 0 && (
                  <span className="term-history-exit">
                    exit {entry.exitCode}
                  </span>
                )}
                {typeof entry.durationMs === "number" && (
                  <span>{entry.durationMs}ms</span>
                )}
                <span>{new Date(entry.timestamp).toLocaleTimeString()}</span>
                {onToggleBookmark && (
                  <button
                    type="button"
                    className={`term-history-bookmark ${entry.bookmarked ? "active" : ""}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      onToggleBookmark(entry.id);
                    }}
                    title={entry.bookmarked ? "★" : "☆"}
                  >
                    {entry.bookmarked ? "★" : "☆"}
                  </button>
                )}
              </span>
              {entry.nlSource && (
                <span className="term-history-nl muted">
                  NL: {entry.nlSource}
                </span>
              )}
            </button>
          ))
        )}
      </div>
    </div>
  );
}
