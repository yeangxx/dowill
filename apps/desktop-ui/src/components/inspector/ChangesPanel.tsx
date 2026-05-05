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
import { CommitDiffPanel, CommitHistoryPanel } from "./CommitHistoryPanel";
import { DiffView } from "./DiffView";
import { GitStatusToolbar } from "./GitStatusToolbar";
import { GitTreeSection } from "./GitTreeSection";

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
        <GitStatusToolbar
          branch={branch}
          ahead={ahead}
          behind={behind}
          onRefresh={() => setRefreshKey((k) => k + 1)}
        />

        {/* ---- tabs ---- */}
        <div className="gc-tabs">
          <button
            type="button"
            className={activeTab === "changes" ? "gc-tab active" : "gc-tab"}
            onClick={() => setActiveTab("changes")}
          >
            {t("changes")}
          </button>
          <button
            type="button"
            className={activeTab === "log" ? "gc-tab active" : "gc-tab"}
            onClick={() => setActiveTab("log")}
          >
            {t("commitHistory")}
          </button>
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
            <CommitHistoryPanel
              logSearch={logSearch}
              onLogSearchChange={setLogSearch}
              logBusy={logBusy}
              logEntries={logEntries}
              selectedCommit={selectedCommit}
              onSelectCommit={viewCommitDiff}
            />
          )}
        </div>

        {/* ---- commit input (fixed at bottom, only on changes tab) ---- */}
        {activeTab === "changes" && (
          <div className="gc-commit-bar">
            <textarea
              className="gc-commit-input"
              placeholder={t("commitMessage")}
              value={commitMsg}
              onChange={(e) => setCommitMsg(e.target.value)}
              rows={2}
            />
            <div className="gc-commit-actions">
              <button
                type="button"
                className="gc-ai-btn"
                onClick={() => void handleAiGenerate()}
                disabled={aiBusy || !hasStaged}
              >
                {aiBusy ? t("aiGenerating") : t("aiGenerate")}
              </button>
              <button
                type="button"
                className="gc-commit-btn"
                onClick={handleCommit}
                disabled={!commitMsg.trim() || !hasStaged}
              >
                {t("commit")}
              </button>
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
                  <button
                    type="button"
                    className="gc-text-btn"
                    onClick={() => setDiffResult(null)}
                  >
                    {t("close")}
                  </button>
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
          <CommitDiffPanel
            selectedCommit={selectedCommit}
            commitFiles={commitFiles}
            commitFilesBusy={commitFilesBusy}
            selectedCommitFile={selectedCommitFile}
            commitDiff={commitDiff}
            commitDiffBusy={commitDiffBusy}
            onClose={() => {
              setCommitDiff("");
              setSelectedCommit(null);
              setCommitFiles([]);
              setSelectedCommitFile(null);
            }}
            onShowAllFiles={viewCommitAllDiff}
            onShowCommitFile={viewCommitFileDiff}
          />
        )}
      </div>
    </div>
  );
}
