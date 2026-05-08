import { useState, useEffect, useCallback, useRef } from "react";
import { t } from "../../i18n";
import type {
  GitStatus,
  GitStatusEntry,
  GitLogEntry,
  GitDiffResult,
  GitCommitFile,
} from "../../types";
import type { ApiClient } from "../../ipc";
import { api as defaultApi } from "../../ipc";
import { DiffView } from "./DiffView";
import { Button, IconButton, Input, Textarea } from "../ui";

/* ------------------------------------------------------------------ */
/*  Status letter → color class                                         */
/* ------------------------------------------------------------------ */
function statusColorClass(code: string): string {
  if (code === "A" || code === "?") return "gs-added";
  if (code === "D") return "gs-deleted";
  return "gs-modified";
}

/* ================================================================== */
/*  ChangesPanel                                                       */
/* ================================================================== */
export function ChangesPanel({
  gitStatus,
  onGitAdd,
  onGitUnstage,
  onGitRestore,
  onGitCommit,
  onRefreshGitStatus,
  api = defaultApi,
}: {
  currentFile: string;
  review: {
    path: string;
    draft: string;
    hash: string;
    diff: string;
    dirty: boolean;
    saving: boolean;
    error: string;
  };
  fileItems: { id: string; title: string; detail: string }[];
  checkpoints: { id: string; label: string }[];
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
  onRefreshGitStatus?: () => Promise<void>;
  /** @internal Injected for testing */
  api?: ApiClient;
}) {
  /* -- layout state ---------------------------------------------------- */
  const layoutRef = useRef<HTMLDivElement | null>(null);
  const [leftFlex, setLeftFlex] = useState(35);
  const splitDragRef = useRef<{ startX: number; startFlex: number } | null>(
    null,
  );

  /* -- panel tab ------------------------------------------------------- */
  const [activeTab, setActiveTab] = useState<"changes" | "log">("changes");

  /* -- commit state ---------------------------------------------------- */
  const [commitMsg, setCommitMsg] = useState("");
  const [aiBusy, setAiBusy] = useState(false);

  /* -- diff viewer state ----------------------------------------------- */
  const [diffResult, setDiffResult] = useState<GitDiffResult | null>(null);
  const [diffBusy, setDiffBusy] = useState(false);

  /* -- log state ------------------------------------------------------- */
  const [logEntries, setLogEntries] = useState<GitLogEntry[]>([]);
  const [logBusy, setLogBusy] = useState(false);
  const [logSearch, setLogSearch] = useState("");
  const [selectedCommit, setSelectedCommit] = useState<string | null>(null);
  const [commitDiff, setCommitDiff] = useState("");
  const [commitDiffBusy, setCommitDiffBusy] = useState(false);
  const [commitFiles, setCommitFiles] = useState<GitCommitFile[]>([]);
  const [commitFilesBusy, setCommitFilesBusy] = useState(false);
  const [selectedCommitFile, setSelectedCommitFile] = useState<string | null>(
    null,
  );

  /* -- status refresh key (for triggering reload) ---------------------- */
  const [refreshKey, setRefreshKey] = useState(0);

  /* -- refresh git status on mount so directory tree is always fresh -- */
  useEffect(() => {
    if (onRefreshGitStatus) {
      void onRefreshGitStatus();
    }
  }, []);

  /* -- load log when tab switches to "log" ----------------------------- */
  useEffect(() => {
    if (activeTab !== "log") return;
    let cancelled = false;
    setLogBusy(true);
    api
      .gitLogEntries(100)
      .then((result: { entries: GitLogEntry[] }) => {
        if (!cancelled) setLogEntries(result.entries);
      })
      .catch(() => {
        if (!cancelled) setLogEntries([]);
      })
      .finally(() => {
        if (!cancelled) setLogBusy(false);
      });
    return () => {
      cancelled = true;
    };
  }, [activeTab, refreshKey, api]);

  /* -- view file diff -------------------------------------------------- */
  const viewDiff = useCallback(
    async (path: string, staged: boolean) => {
      setDiffBusy(true);
      setDiffResult(null);
      try {
        const result = await api.gitDiff(path, staged);
        setDiffResult(result);
      } catch {
        setDiffResult(null);
      } finally {
        setDiffBusy(false);
      }
    },
    [api],
  );

  /* -- view commit diff: load files list, then show all-or-selected diff */
  const viewCommitDiff = useCallback(
    async (hash: string) => {
      setSelectedCommit(hash);
      setCommitDiff("");
      setSelectedCommitFile(null);
      setCommitFiles([]);
      setCommitFilesBusy(true);
      setCommitDiffBusy(true);
      try {
        // Load the file list for this commit
        const detail = await api.gitCommitFiles(hash);
        setCommitFiles(detail.files);
        setCommitFilesBusy(false);
        // Also load the full diff by default
        const result = await api.gitShowDiff(hash);
        setCommitDiff(result.diff);
      } catch {
        setCommitFiles([]);
        setCommitDiff("");
      } finally {
        setCommitFilesBusy(false);
        setCommitDiffBusy(false);
      }
    },
    [api],
  );

  /* -- view single file diff within a commit --------------------------- */
  const viewCommitFileDiff = useCallback(
    async (hash: string, filePath: string) => {
      setSelectedCommitFile(filePath);
      setCommitDiffBusy(true);
      setCommitDiff("");
      try {
        const result = await api.gitShowFileDiff(hash, filePath);
        setCommitDiff(result.diff);
      } catch {
        setCommitDiff("");
      } finally {
        setCommitDiffBusy(false);
      }
    },
    [api],
  );

  /* -- show all files diff in a commit --------------------------------- */
  const viewCommitAllDiff = useCallback(async () => {
    if (!selectedCommit) return;
    setSelectedCommitFile(null);
    setCommitDiffBusy(true);
    setCommitDiff("");
    try {
      const result = await api.gitShowDiff(selectedCommit);
      setCommitDiff(result.diff);
    } catch {
      setCommitDiff("");
    } finally {
      setCommitDiffBusy(false);
    }
  }, [api, selectedCommit]);

  /* -- handle commit --------------------------------------------------- */
  const handleCommit = useCallback(() => {
    if (!commitMsg.trim()) return;
    onGitCommit(commitMsg.trim());
    setCommitMsg("");
    // trigger a refresh after a small delay so git status updates
    setTimeout(() => setRefreshKey((k) => k + 1), 500);
  }, [commitMsg, onGitCommit]);

  /* -- AI generate commit message -------------------------------------- */
  const handleAiGenerate = useCallback(async () => {
    if (aiBusy) return;
    setAiBusy(true);
    try {
      const msg = await api.generateCommitMessage();
      if (msg.trim()) setCommitMsg(msg.trim());
    } catch {
      // silently ignore — user can try again or type manually
    } finally {
      setAiBusy(false);
    }
  }, [aiBusy, api]);

  /* -- handle stage all ------------------------------------------------ */
  const handleStageAll = useCallback(() => {
    if (!gitStatus) return;
    for (const e of gitStatus.unstaged) {
      onGitAdd(e.path);
    }
    for (const p of gitStatus.untracked) {
      onGitAdd(p);
    }
  }, [gitStatus, onGitAdd]);

  /* -- handle unstage all ---------------------------------------------- */
  const handleUnstageAll = useCallback(() => {
    if (!gitStatus) return;
    for (const e of gitStatus.staged) {
      onGitUnstage(e.path);
    }
  }, [gitStatus, onGitUnstage]);

  /* -- batch stage a directory ------------------------------------------ */
  const batchStageDir = useCallback(
    (dir: string, section: "staged" | "unstaged" | "untracked") => {
      if (!gitStatus) return;
      const prefix = dir === "." ? "" : dir + "/";
      const paths: string[] =
        section === "staged"
          ? gitStatus.staged
              .filter((e) => e.path === dir || e.path.startsWith(prefix))
              .map((e) => e.path)
          : section === "untracked"
            ? gitStatus.untracked.filter(
                (p) => p === dir || p.startsWith(prefix),
              )
            : gitStatus.unstaged
                .filter((e) => e.path === dir || e.path.startsWith(prefix))
                .map((e) => e.path);
      for (const p of paths) onGitAdd(p);
    },
    [gitStatus, onGitAdd],
  );

  /* -- batch unstage a directory ---------------------------------------- */
  const batchUnstageDir = useCallback(
    (dir: string) => {
      if (!gitStatus) return;
      const prefix = dir === "." ? "" : dir + "/";
      const paths = gitStatus.staged
        .filter((e) => e.path === dir || e.path.startsWith(prefix))
        .map((e) => e.path);
      for (const p of paths) onGitUnstage(p);
    },
    [gitStatus, onGitUnstage],
  );

  /* -- batch discard a directory ---------------------------------------- */
  const batchDiscardDir = useCallback(
    (dir: string) => {
      if (!gitStatus) return;
      const prefix = dir === "." ? "" : dir + "/";
      const paths = gitStatus.unstaged
        .filter((e) => e.path === dir || e.path.startsWith(prefix))
        .map((e) => e.path);
      for (const p of paths) onGitRestore(p, false);
    },
    [gitStatus, onGitRestore],
  );

  /* -- split-pane drag ------------------------------------------------- */
  const handleSplitDragStart = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      splitDragRef.current = { startX: e.clientX, startFlex: leftFlex };
      const onMove = (ev: MouseEvent) => {
        const info = splitDragRef.current;
        if (!info || !layoutRef.current) return;
        const totalW = layoutRef.current.getBoundingClientRect().width;
        if (totalW <= 0) return;
        const delta = ev.clientX - info.startX;
        const pct = Math.min(
          60,
          Math.max(20, info.startFlex + (delta / totalW) * 100),
        );
        setLeftFlex(pct);
      };
      const onUp = () => {
        splitDragRef.current = null;
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
      };
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    },
    [leftFlex],
  );

  /* -- derived state --------------------------------------------------- */
  const isRepo = gitStatus?.is_repo ?? false;
  const branch = gitStatus?.branch ?? "";
  const ahead = gitStatus?.ahead ?? 0;
  const behind = gitStatus?.behind ?? 0;
  const staged: GitStatusEntry[] = gitStatus?.staged ?? [];
  const unstaged: GitStatusEntry[] = gitStatus?.unstaged ?? [];
  const untracked: string[] = gitStatus?.untracked ?? [];
  const hasChanges =
    staged.length > 0 || unstaged.length > 0 || untracked.length > 0;
  const hasStaged = staged.length > 0;

  /* ================================================================ */
  /*  RENDER                                                           */
  /* ================================================================ */

  if (!isRepo) {
    return (
      <div className="gc-layout">
        <div
          className="gc-empty"
          style={{ margin: "auto", textAlign: "center", padding: 40 }}
        >
          <div style={{ fontSize: 40, marginBottom: 16, opacity: 0.5 }}>⑂</div>
          <div style={{ fontWeight: 600, marginBottom: 8 }}>
            {t("notGitRepo")}
          </div>
          <div className="muted">{t("notGitRepoDesc")}</div>
        </div>
      </div>
    );
  }

  return (
    <div className="gc-layout" ref={layoutRef}>
      {/* ---- left pane: status / log ---- */}
      <div className="gc-left" style={{ flex: `0 0 ${leftFlex}%` }}>
        {/* ---- branch header ---- */}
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
          <IconButton
            type="button"
            size="sm"
            className="gc-icon-btn"
            onClick={() => setRefreshKey((k) => k + 1)}
            title={t("refreshStatus")}
          >
            ↻
          </IconButton>
        </div>

        {/* ---- tabs ---- */}
        <div className="gc-tabs">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            selected={activeTab === "changes"}
            className={activeTab === "changes" ? "gc-tab active" : "gc-tab"}
            onClick={() => setActiveTab("changes")}
          >
            {t("changes")}
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            selected={activeTab === "log"}
            className={activeTab === "log" ? "gc-tab active" : "gc-tab"}
            onClick={() => setActiveTab("log")}
          >
            {t("commitHistory")}
          </Button>
        </div>

        {/* ---- tab content (scrollable) ---- */}
        <div className="gc-scroll-region">
          {activeTab === "changes" ? (
            <>
              <GitTreeSection
                title={t("stagedChanges")}
                count={staged.length}
                section="staged"
                entries={staged}
                expandedDefault
                activeDiff={diffResult?.path ?? null}
                diffBusy={diffBusy}
                onDiff={(path) => viewDiff(path, true)}
                onStageDir={(dir) => batchStageDir(dir, "staged")}
                onUnstageDir={batchUnstageDir}
                onDiscardDir={undefined}
                onStage={(p) => onGitAdd(p)}
                onUnstage={onGitUnstage}
                onDiscard={undefined}
                headerAction={{
                  label: t("unstageAll"),
                  onClick: handleUnstageAll,
                }}
              />

              <GitTreeSection
                title={t("unstagedChanges")}
                count={unstaged.length}
                section="unstaged"
                entries={unstaged}
                expandedDefault={false}
                activeDiff={diffResult?.path ?? null}
                diffBusy={diffBusy}
                onDiff={(path) => viewDiff(path, false)}
                onStageDir={(dir) => batchStageDir(dir, "unstaged")}
                onUnstageDir={undefined}
                onDiscardDir={batchDiscardDir}
                onStage={onGitAdd}
                onUnstage={undefined}
                onDiscard={(p) => onGitRestore(p, false)}
                headerAction={{
                  label: t("stageAll"),
                  onClick: handleStageAll,
                }}
              />

              <GitTreeSection
                title={t("untrackedFiles")}
                count={untracked.length}
                section="untracked"
                entries={untracked.map((p) => ({ path: p, status: "?" }))}
                expandedDefault={false}
                activeDiff={null}
                diffBusy={false}
                onDiff={() => {}}
                onStageDir={(dir) => batchStageDir(dir, "untracked")}
                onUnstageDir={undefined}
                onDiscardDir={undefined}
                onStage={onGitAdd}
                onUnstage={undefined}
                onDiscard={undefined}
              />

              {!hasChanges && (
                <div className="gc-empty">{t("nothingToCommit")}</div>
              )}
            </>
          ) : (
            /* ---- commit log ---- */
            <>
              {/* search bar */}
              <div className="gc-log-search">
                <Input
                  type="text"
                  className="gc-log-search-input"
                  placeholder={t("searchCommits")}
                  value={logSearch}
                  onChange={(e) => setLogSearch(e.target.value)}
                />
                {logSearch && (
                  <IconButton
                    type="button"
                    size="sm"
                    className="gc-log-search-clear"
                    onClick={() => setLogSearch("")}
                    aria-label={t("clear")}
                  >
                    ×
                  </IconButton>
                )}
              </div>

              {logBusy ? (
                <div className="gc-empty">{t("loading")}</div>
              ) : (
                (() => {
                  const q = logSearch.trim().toLowerCase();
                  const filtered = q
                    ? logEntries.filter(
                        (e) =>
                          e.hash.toLowerCase().includes(q) ||
                          e.hash_full.toLowerCase().includes(q) ||
                          e.message.toLowerCase().includes(q) ||
                          e.author.toLowerCase().includes(q),
                      )
                    : logEntries;
                  return filtered.length === 0 ? (
                    <div className="gc-empty">
                      {q ? t("noResults") : t("noCommits")}
                    </div>
                  ) : (
                    <ul className="gc-log-list">
                      {filtered.map((entry) => (
                        <li
                          key={entry.hash}
                          className={
                            selectedCommit === entry.hash
                              ? "gc-log-item active"
                              : "gc-log-item"
                          }
                          onClick={() => viewCommitDiff(entry.hash)}
                          role="button"
                          tabIndex={0}
                        >
                          <span className="gc-log-hash">{entry.hash}</span>
                          <span className="gc-log-msg">{entry.message}</span>
                          <span className="gc-log-meta">
                            <span className="gc-log-author">
                              {entry.author}
                            </span>
                            <span className="gc-log-date">
                              {formatRelativeDate(entry.date)}
                            </span>
                          </span>
                        </li>
                      ))}
                    </ul>
                  );
                })()
              )}
            </>
          )}
        </div>

        {/* ---- commit input (fixed at bottom, only on changes tab) ---- */}
        {activeTab === "changes" && (
          <div className="gc-commit-bar">
            <Textarea
              className="gc-commit-input"
              placeholder={t("commitMessage")}
              value={commitMsg}
              onChange={(e) => setCommitMsg(e.target.value)}
              rows={2}
            />
            <div className="gc-commit-actions">
              <Button
                type="button"
                variant="secondary"
                size="sm"
                className="gc-ai-btn"
                onClick={() => void handleAiGenerate()}
                disabled={aiBusy || !hasStaged}
              >
                {aiBusy ? t("aiGenerating") : t("aiGenerate")}
              </Button>
              <Button
                type="button"
                variant="primary"
                size="sm"
                className="gc-commit-btn"
                onClick={handleCommit}
                disabled={!commitMsg.trim() || !hasStaged}
              >
                {t("commit")}
              </Button>
            </div>
          </div>
        )}
      </div>

      {/* ---- resize handle ---- */}
      <div className="gc-split-handle" onMouseDown={handleSplitDragStart} />

      {/* ---- right pane: diff viewer ---- */}
      <div className="gc-right">
        {activeTab === "changes" ? (
          <>
            {diffBusy ? (
              <div className="gc-empty">{t("loading")}</div>
            ) : diffResult ? (
              <div className="gc-diff-panel">
                <div className="gc-diff-header">
                  <span className="gc-diff-title">
                    {diffResult.path || t("allChanges")}
                  </span>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className="gc-text-btn"
                    onClick={() => setDiffResult(null)}
                  >
                    {t("close")}
                  </Button>
                </div>
                <div className="gc-diff-scroll">
                  <DiffView diff={diffResult.diff} />
                </div>
              </div>
            ) : (
              <div className="gc-placeholder">
                <span className="muted">{t("selectFileToDiff")}</span>
              </div>
            )}
          </>
        ) : (
          /* log tab diff view */
          <>
            {!selectedCommit ? (
              <div className="gc-placeholder">
                <span className="muted">{t("selectFileToDiff")}</span>
              </div>
            ) : commitFilesBusy ? (
              <div className="gc-empty">{t("loading")}</div>
            ) : (
              <div className="gc-diff-panel">
                {/* header with commit info and file tabs */}
                <div className="gc-diff-header">
                  <span className="gc-diff-title">
                    {t("commitDetails")}
                    <span className="gc-diff-hash"> {selectedCommit}</span>
                  </span>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className="gc-text-btn"
                    onClick={() => {
                      setCommitDiff("");
                      setSelectedCommit(null);
                      setCommitFiles([]);
                      setSelectedCommitFile(null);
                    }}
                  >
                    {t("close")}
                  </Button>
                </div>

                {/* file selector tabs */}
                {commitFiles.length > 1 && (
                  <div className="gc-file-tabs">
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      selected={selectedCommitFile === null}
                      className={
                        selectedCommitFile === null
                          ? "gc-file-tab active"
                          : "gc-file-tab"
                      }
                      onClick={() => viewCommitAllDiff()}
                    >
                      {t("showAllFiles")}
                    </Button>
                    {commitFiles.map((f) => (
                      <Button
                        key={f.path}
                        type="button"
                        variant="ghost"
                        size="sm"
                        selected={selectedCommitFile === f.path}
                        className={
                          selectedCommitFile === f.path
                            ? "gc-file-tab active"
                            : "gc-file-tab"
                        }
                        onClick={() =>
                          viewCommitFileDiff(selectedCommit, f.path)
                        }
                      >
                        <span
                          className={`gc-status-badge ${statusColorClass(f.status)}`}
                        >
                          {f.status}
                        </span>
                        <span className="gc-file-tab-name" title={f.path}>
                          {f.path.includes("/")
                            ? f.path.slice(f.path.lastIndexOf("/") + 1)
                            : f.path}
                        </span>
                      </Button>
                    ))}
                  </div>
                )}

                {/* diff content */}
                {commitDiffBusy ? (
                  <div className="gc-empty">{t("loading")}</div>
                ) : commitDiff ? (
                  <div className="gc-diff-scroll">
                    <DiffView diff={commitDiff} />
                  </div>
                ) : null}
              </div>
            )}
          </>
        )}
      </div>
    </div>
  );
}

/* ================================================================== */
/*  GitTreeSection — a section (staged/unstaged/untracked) with tree    */
/* ================================================================== */
function GitTreeSection({
  title,
  count,
  section,
  entries,
  expandedDefault,
  activeDiff,
  diffBusy,
  onDiff,
  onStageDir,
  onUnstageDir,
  onDiscardDir,
  onStage,
  onUnstage,
  onDiscard,
  headerAction,
}: {
  title: string;
  count: number;
  section: "staged" | "unstaged" | "untracked";
  entries: GitStatusEntry[];
  expandedDefault: boolean;
  activeDiff: string | null;
  diffBusy: boolean;
  onDiff: (path: string) => void;
  onStageDir: (dir: string) => void;
  onUnstageDir: ((dir: string) => void) | undefined;
  onDiscardDir: ((dir: string) => void) | undefined;
  onStage: ((path: string) => void) | undefined;
  onUnstage: ((path: string) => void) | undefined;
  onDiscard: ((path: string) => void) | undefined;
  headerAction?: { label: string; onClick: () => void };
}) {
  if (count === 0) return null;

  /* -- build directory tree ------------------------------------------- */
  const tree = buildDirTree(entries);

  return (
    <div className="gc-section">
      <div className="gc-section-head">
        <span className="gc-section-title">
          {title} ({count})
        </span>
        {headerAction && (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="gc-text-btn"
            onClick={headerAction.onClick}
          >
            {headerAction.label}
          </Button>
        )}
      </div>
      <DirNode
        node={tree}
        depth={0}
        section={section}
        expandedDefault={expandedDefault}
        activeDiff={activeDiff}
        diffBusy={diffBusy}
        onDiff={onDiff}
        onStageDir={onStageDir}
        onUnstageDir={onUnstageDir}
        onDiscardDir={onDiscardDir}
        onStage={onStage}
        onUnstage={onUnstage}
        onDiscard={onDiscard}
      />
    </div>
  );
}

/* ================================================================== */
/*  DirNode — a directory node (collapsible, with batch actions)        */
/* ================================================================== */
function DirNode({
  node,
  depth,
  section,
  expandedDefault,
  activeDiff,
  diffBusy,
  onDiff,
  onStageDir,
  onUnstageDir,
  onDiscardDir,
  onStage,
  onUnstage,
  onDiscard,
}: {
  node: DirTreeNode;
  depth: number;
  section: string;
  expandedDefault: boolean;
  activeDiff: string | null;
  diffBusy: boolean;
  onDiff: (path: string) => void;
  onStageDir: (dir: string) => void;
  onUnstageDir: ((dir: string) => void) | undefined;
  onDiscardDir: ((dir: string) => void) | undefined;
  onStage: ((path: string) => void) | undefined;
  onUnstage: ((path: string) => void) | undefined;
  onDiscard: ((path: string) => void) | undefined;
}) {
  const [open, setOpen] = useState(expandedDefault && depth === 0);
  const dirName = node.dir;
  const totalFiles = countAllFiles(node);

  // For root node (dir="."), don't render a directory row
  const isRoot = depth === 0 && dirName === ".";

  const dirActions = (
    <div className="gc-dir-actions">
      {onUnstageDir && (
        <Button
          type="button"
          variant="secondary"
          size="sm"
          className="gc-file-action"
          onClick={(e) => {
            e.stopPropagation();
            onUnstageDir(dirName);
          }}
        >
          {t("unstage")}
        </Button>
      )}
      {section !== "staged" && onStageDir && (
        <Button
          type="button"
          variant="secondary"
          size="sm"
          className="gc-file-action"
          onClick={(e) => {
            e.stopPropagation();
            onStageDir(dirName);
          }}
        >
          {t("stage")}
        </Button>
      )}
      {onDiscardDir && (
        <Button
          type="button"
          variant="danger"
          size="sm"
          className="gc-file-action gc-action-danger"
          onClick={(e) => {
            e.stopPropagation();
            onDiscardDir(dirName);
          }}
        >
          {t("discard")}
        </Button>
      )}
    </div>
  );

  // Sort subdirectories alphabetically
  const subDirs = Object.entries(node.children).sort(([a], [b]) =>
    a.localeCompare(b),
  );
  // Sort files alphabetically
  const files = [...node.files].sort((a, b) => a.path.localeCompare(b.path));

  return (
    <>
      {!isRoot && (
        <div
          className="gc-dir-row"
          style={{ paddingLeft: depth * 16 }}
          onClick={() => setOpen((v) => !v)}
          role="button"
          tabIndex={0}
        >
          <span className="gc-dir-chevron" aria-hidden="true">
            {open ? "▼" : "▶"}
          </span>
          <span className="gc-dir-name">
            {dirName.includes("/")
              ? dirName.slice(dirName.lastIndexOf("/") + 1)
              : dirName}
          </span>
          <span className="gc-dir-count">{totalFiles}</span>
          {dirActions}
        </div>
      )}

      {(isRoot || open) && (
        <div style={{ paddingLeft: isRoot ? 0 : 16 }}>
          {/* files in this directory */}
          {files.map((f) => (
            <div
              key={f.path}
              className={`gc-file-row ${activeDiff === f.path && diffBusy ? "gc-file-loading" : ""} ${activeDiff === f.path ? "gc-file-active" : ""}`}
              onClick={() => onDiff(f.path)}
              role="button"
              tabIndex={0}
            >
              <span
                className={`gc-status-badge ${statusColorClass(f.status)}`}
                onClick={(e) => e.stopPropagation()}
              >
                {f.status}
              </span>
              <span className="gc-file-path" title={f.path}>
                {isRoot ? f.path : f.path.slice(dirName.length + 1)}
              </span>
              <div className="gc-file-actions">
                {onUnstage && (
                  <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    className="gc-file-action"
                    onClick={(e) => {
                      e.stopPropagation();
                      onUnstage(f.path);
                    }}
                  >
                    {t("unstage")}
                  </Button>
                )}
                {section !== "staged" && onStage && (
                  <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    className="gc-file-action"
                    onClick={(e) => {
                      e.stopPropagation();
                      onStage(f.path);
                    }}
                  >
                    {t("stage")}
                  </Button>
                )}
                {onDiscard && (
                  <Button
                    type="button"
                    variant="danger"
                    size="sm"
                    className="gc-file-action gc-action-danger"
                    onClick={(e) => {
                      e.stopPropagation();
                      onDiscard(f.path);
                    }}
                  >
                    {t("discard")}
                  </Button>
                )}
              </div>
            </div>
          ))}

          {/* sub-directories */}
          {subDirs.map(([name, child]) => (
            <DirNode
              key={name}
              node={child}
              depth={depth + 1}
              section={section}
              expandedDefault={expandedDefault}
              activeDiff={activeDiff}
              diffBusy={diffBusy}
              onDiff={onDiff}
              onStageDir={onStageDir}
              onUnstageDir={onUnstageDir}
              onDiscardDir={onDiscardDir}
              onStage={onStage}
              onUnstage={onUnstage}
              onDiscard={onDiscard}
            />
          ))}
        </div>
      )}
    </>
  );
}

/* ================================================================== */
/*  Directory tree helpers                                             */
/* ================================================================== */
interface DirTreeNode {
  dir: string;
  files: GitStatusEntry[];
  children: Record<string, DirTreeNode>;
}

function buildDirTree(entries: GitStatusEntry[]): DirTreeNode {
  const root: DirTreeNode = { dir: ".", files: [], children: {} };
  for (const entry of entries) {
    const parts = entry.path.split("/");
    let node = root;
    // Walk/create intermediate directory nodes
    for (let i = 0; i < parts.length - 1; i++) {
      const seg = parts.slice(0, i + 1).join("/");
      if (!node.children[seg]) {
        node.children[seg] = { dir: seg, files: [], children: {} };
      }
      node = node.children[seg];
    }
    // If it's a file at root (no subdirs), push to root
    if (parts.length === 1) {
      root.files.push(entry);
    } else {
      node.files.push(entry);
    }
  }
  return root;
}

function countAllFiles(node: DirTreeNode): number {
  let n = node.files.length;
  for (const child of Object.values(node.children)) {
    n += countAllFiles(child);
  }
  return n;
}

/* ================================================================== */
/*  formatRelativeDate — "2 hours ago", "3 days ago" etc.              */
/* ================================================================== */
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
