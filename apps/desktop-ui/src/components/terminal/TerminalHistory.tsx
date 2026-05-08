import { Star, X } from "lucide-react";
import { t } from "../../i18n";
import type { TermCommandEntry } from "../../types";
import { Button, IconButton, Input } from "../ui";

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
        <Input
          className="term-history-search"
          type="text"
          value={searchValue}
          onChange={(e) => onSearchChange(e.target.value)}
          placeholder={t("termSearchHistory")}
          autoFocus
          spellCheck={false}
        />
        <IconButton
          type="button"
          size="sm"
          className="term-history-close"
          onClick={onClose}
          aria-label={t("close")}
        >
          <X size={13} aria-hidden="true" />
        </IconButton>
      </div>
      <div className="term-history-list">
        {entries.length === 0 ? (
          <div className="muted term-history-empty">{t("termNoHistory")}</div>
        ) : (
          entries.map((entry) => (
            <div key={entry.id} className="term-history-item">
              <Button
                type="button"
                variant="ghost"
                align="start"
                fullWidth
                className="term-history-main"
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
                </span>
                {entry.nlSource && (
                  <span className="term-history-nl muted">
                    NL: {entry.nlSource}
                  </span>
                )}
              </Button>
              {onToggleBookmark && (
                <IconButton
                  type="button"
                  size="sm"
                  className={`term-history-bookmark ${entry.bookmarked ? "active" : ""}`}
                  onClick={() => onToggleBookmark(entry.id)}
                  title={t("termBookmarks")}
                >
                  <Star
                    size={12}
                    aria-hidden="true"
                    fill={entry.bookmarked ? "currentColor" : "none"}
                  />
                </IconButton>
              )}
            </div>
          ))
        )}
      </div>
    </div>
  );
}
