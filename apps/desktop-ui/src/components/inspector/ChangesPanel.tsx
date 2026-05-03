import { useState } from "react";
import { t } from "../../i18n";
import type {
  Checkpoint,
  FileReviewState,
  GitStatus,
  RunTimelineItem,
} from "../../types";
import { List, Panel } from "../common/Panel";
import { DiffView } from "./DiffView";

export function ChangesPanel({
  currentFile,
  review,
  fileItems,
  checkpoints,
  gitStatus,
  onFileDraft,
  onPreviewDiff,
  onSaveFile,
  onRestoreCheckpoint,
  onGitAdd,
  onGitUnstage,
  onGitRestore,
  onGitCommit,
  onGitDiff,
}: {
  currentFile: string;
  review: FileReviewState;
  fileItems: RunTimelineItem[];
  checkpoints: Checkpoint[];
  gitStatus?: GitStatus;
  onFileDraft: (value: string) => void;
  onPreviewDiff: () => void;
  onSaveFile: () => void;
  onRestoreCheckpoint: (id: string) => void;
  onGitAdd: (path: string) => void;
  onGitUnstage: (path: string) => void;
  onGitRestore: (path: string, staged: boolean) => void;
  onGitCommit: (message: string) => void;
  onGitDiff: (path: string, staged: boolean) => void;
}) {
  const [commitMessage, setCommitMessage] = useState("");
  const [gitDiffText, setGitDiffText] = useState("");
  const [gitDiffPath, setGitDiffPath] = useState("");

  const hasGitChanges =
    gitStatus &&
    gitStatus.is_repo &&
    (gitStatus.staged.length > 0 ||
      gitStatus.unstaged.length > 0 ||
      gitStatus.untracked.length > 0);

  return (
    <>
      {gitStatus?.is_repo && (
        <Panel title={`Git · ${gitStatus.branch}`} className="git-panel">
          {gitStatus.ahead > 0 || gitStatus.behind > 0 ? (
            <div className="git-sync-info">
              {gitStatus.ahead > 0 && (
                <span className="git-ahead">↑{gitStatus.ahead}</span>
              )}
              {gitStatus.behind > 0 && (
                <span className="git-behind">↓{gitStatus.behind}</span>
              )}
            </div>
          ) : null}

          {gitStatus.staged.length > 0 && (
            <div className="git-section">
              <div className="git-section-title">{t("staged")}</div>
              {gitStatus.staged.map((entry) => (
                <div key={`staged-${entry.path}`} className="git-file">
                  <span className="git-status staged">{entry.status}</span>
                  <span className="git-path">{entry.path}</span>
                  <div className="git-actions">
                    <button
                      type="button"
                      className="git-action"
                      onClick={() => onGitDiff(entry.path, true)}
                    >
                      {t("diff")}
                    </button>
                    <button
                      type="button"
                      className="git-action"
                      onClick={() => onGitUnstage(entry.path)}
                    >
                      {t("unstage")}
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}

          {gitStatus.unstaged.length > 0 && (
            <div className="git-section">
              <div className="git-section-title">{t("unstaged")}</div>
              {gitStatus.unstaged.map((entry) => (
                <div key={`unstaged-${entry.path}`} className="git-file">
                  <span className="git-status unstaged">{entry.status}</span>
                  <span className="git-path">{entry.path}</span>
                  <div className="git-actions">
                    <button
                      type="button"
                      className="git-action"
                      onClick={() => onGitDiff(entry.path, false)}
                    >
                      {t("diff")}
                    </button>
                    <button
                      type="button"
                      className="git-action"
                      onClick={() => onGitAdd(entry.path)}
                    >
                      {t("stage")}
                    </button>
                    <button
                      type="button"
                      className="git-action"
                      onClick={() => onGitRestore(entry.path, false)}
                    >
                      {t("discard")}
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}

          {gitStatus.untracked.length > 0 && (
            <div className="git-section">
              <div className="git-section-title">{t("untracked")}</div>
              {gitStatus.untracked.map((path) => (
                <div key={`untracked-${path}`} className="git-file">
                  <span className="git-status untracked">?</span>
                  <span className="git-path">{path}</span>
                  <div className="git-actions">
                    <button
                      type="button"
                      className="git-action"
                      onClick={() => onGitAdd(path)}
                    >
                      {t("stage")}
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}

          {!hasGitChanges && (
            <div className="git-empty">{t("noGitChanges")}</div>
          )}

          {gitStatus.staged.length > 0 && (
            <div className="git-commit">
              <input
                type="text"
                className="git-commit-input"
                placeholder={t("commitMessage")}
                value={commitMessage}
                onChange={(e) => setCommitMessage(e.target.value)}
              />
              <button
                type="button"
                className="command"
                onClick={() => {
                  if (commitMessage.trim()) {
                    onGitCommit(commitMessage.trim());
                    setCommitMessage("");
                  }
                }}
                disabled={!commitMessage.trim()}
              >
                {t("commit")}
              </button>
            </div>
          )}

          {gitDiffText && (
            <div className="git-diff-panel">
              <div className="git-diff-header">
                <span>{gitDiffPath || t("diff")}</span>
                <button
                  type="button"
                  className="git-action"
                  onClick={() => {
                    setGitDiffText("");
                    setGitDiffPath("");
                  }}
                >
                  {t("close")}
                </button>
              </div>
              <DiffView diff={gitDiffText} />
            </div>
          )}
        </Panel>
      )}

      {!gitStatus?.is_repo && gitStatus && (
        <Panel title="Git" className="git-panel">
          <div className="git-empty">{t("notGitRepo")}</div>
        </Panel>
      )}

      <Panel title={t("changes")} className="changes-events">
        <List
          items={fileItems}
          empty={t("empty")}
          render={(item) => (
            <div key={item.id} className="event">
              <div className="item-title">{item.title}</div>
              <div className="item-meta">{item.detail}</div>
            </div>
          )}
        />
      </Panel>
      <Panel title={t("fileReview")} className="review-panel">
        <div className="review-header review-header-sticky">
          <div>
            <div className="item-title">{currentFile || t("editor")}</div>
            <div className="item-meta">hash: {review.hash || "<none>"}</div>
          </div>
          <div className="review-status">
            <span className="label">{t("saveState")}</span>
            <span
              className={
                review.dirty ? "status-pill status-running" : "status-pill"
              }
            >
              {review.dirty ? t("dirty") : t("clean")}
            </span>
          </div>
        </div>
        {review.error ? (
          <div className="error inline-error">{review.error}</div>
        ) : null}
        <textarea
          className="file-content"
          spellCheck={false}
          value={review.draft}
          onChange={(event) => onFileDraft(event.target.value)}
        />
        <div className="row">
          <button
            type="button"
            className="command"
            onClick={onPreviewDiff}
            disabled={!currentFile}
          >
            {t("diff")}
          </button>
          <button
            type="button"
            className="command"
            onClick={onSaveFile}
            disabled={!currentFile || review.saving}
          >
            {t("save")}
          </button>
        </div>
        {review.diff ? (
          <DiffView diff={review.diff} />
        ) : (
          <div className="diff-empty">{t("noDiff")}</div>
        )}
      </Panel>
      <Panel title={t("checkpoints")}>
        <List
          items={checkpoints}
          empty={t("empty")}
          render={(checkpoint) => (
            <button
              key={checkpoint.id}
              type="button"
              className="item"
              onClick={() => onRestoreCheckpoint(checkpoint.id)}
            >
              <span className="item-title">
                {checkpoint.label || checkpoint.id.slice(0, 8)}
              </span>
              <span className="item-meta">
                {checkpoint.trigger} / {checkpoint.message_count} msg
              </span>
            </button>
          )}
        />
      </Panel>
    </>
  );
}
