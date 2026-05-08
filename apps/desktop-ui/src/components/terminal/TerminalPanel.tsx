import { useState, useCallback, useMemo } from "react";
import {
  Activity,
  Columns2,
  Gauge,
  History,
  Star,
  TriangleAlert,
  X,
} from "lucide-react";
import { t } from "../../i18n";
import type {
  FileEntry,
  GitStatus,
  ErrorDiagnostic,
  TermBookmark,
  TermCommandEntry,
  TermMetrics,
} from "../../types";
import type { ApiClient } from "../../ipc";
import { useTerminalEngine } from "./useTerminalEngine";
import { TerminalTabBar } from "./TerminalTabBar";
import { TerminalSplitView } from "./TerminalSplitView";
import { TerminalStatusBar } from "./TerminalStatusBar";
import { TerminalQuickBar } from "./TerminalQuickBar";
import { TerminalHistory } from "./TerminalHistory";
import { TerminalDiagnostics } from "./TerminalDiagnostics";
import { TerminalProcessManager } from "./TerminalProcessManager";
import { TerminalMonitor } from "./TerminalMonitor";
import { Button, IconButton } from "../ui";
import "../../styles/terminal.css";

interface TerminalPanelProps {
  currentDirectory: string;
  gitStatus?: GitStatus;
  files: FileEntry[];
  activeRun: boolean;
  errorDiagnostic?: ErrorDiagnostic;
  api?: ApiClient;
}

type SidePanel = "history" | "processes" | "monitor" | "bookmarks" | null;

export function TerminalPanel({
  currentDirectory,
  gitStatus,
  files,
  activeRun,
  errorDiagnostic,
  api,
}: TerminalPanelProps) {
  const engine = useTerminalEngine({
    cwd: currentDirectory,
    gitStatus,
    files,
    errorDiagnostic,
    api,
  });

  const [historySearch, setHistorySearch] = useState("");
  const [sidePanel, setSidePanel] = useState<SidePanel>(null);

  const activeSplit = engine.activeSplit;
  const activeTab = activeSplit?.tabs.find(
    (t) => t.id === activeSplit.activeTabId,
  );

  const allHistory = useMemo<TermCommandEntry[]>(() => {
    const entries: TermCommandEntry[] = [];
    for (const split of engine.splits) {
      for (const tab of split.tabs) {
        entries.push(...tab.history);
      }
    }
    return entries.sort((a, b) => b.timestamp - a.timestamp);
  }, [engine.splits]);

  const filteredHistory = useMemo(() => {
    if (!historySearch.trim()) return allHistory;
    const lower = historySearch.toLowerCase();
    return allHistory.filter((e) => e.command.toLowerCase().includes(lower));
  }, [allHistory, historySearch]);

  const handleQuickCommand = useCallback(
    (cmd: string) => {
      if (activeSplit && activeTab) {
        engine.executeCommand(cmd, activeSplit.id, activeTab.id);
      }
    },
    [activeSplit, activeTab, engine.executeCommand],
  );

  const handleApplyDiagCommand = useCallback(
    (cmd: string) => {
      if (activeSplit && activeTab) {
        engine.executeCommand(cmd, activeSplit.id, activeTab.id);
      }
    },
    [activeSplit, activeTab, engine.executeCommand],
  );

  const handleToggleBookmark = useCallback(
    (cmdId: string) => {
      if (activeSplit && activeTab) {
        engine.toggleBookmark(activeSplit.id, activeTab.id, cmdId);
      }
    },
    [activeSplit, activeTab, engine.toggleBookmark],
  );

  const processCount = engine.simulatedProcesses.filter(
    (p) => p.status === "running",
  ).length;

  const errorCount = engine.diagnostics.filter(
    (d) => d.severity === "error",
  ).length;
  const warningCount = engine.diagnostics.filter(
    (d) => d.severity === "warning",
  ).length;

  return (
    <div className="term-panel">
      {/* Toolbar */}
      <div className="term-toolbar">
        {engine.splits.map((split) => (
          <TerminalTabBar
            key={split.id}
            splitId={split.id}
            tabs={split.tabs}
            activeTabId={split.activeTabId}
            onAddTab={engine.addTab}
            onCloseTab={engine.closeTab}
            onSelectTab={engine.selectTab}
            isActive={split.id === engine.activeSplitId}
            onFocus={() => engine.setActiveSplitId(split.id)}
          />
        ))}
        <div className="term-toolbar-actions">
          <IconButton
            type="button"
            size="sm"
            className="term-tool-btn"
            onClick={() => engine.splitRight()}
            title={t("termSplitRight")}
          >
            <Columns2 size={14} aria-hidden="true" />
          </IconButton>
          <IconButton
            type="button"
            size="sm"
            selected={engine.diagOpen}
            className={`term-tool-btn ${engine.diagOpen ? "active" : ""}`}
            onClick={() => engine.setDiagOpen(!engine.diagOpen)}
            title={t("termDiagnostics")}
          >
            <TriangleAlert size={14} aria-hidden="true" />
            {(errorCount > 0 || warningCount > 0) && (
              <span className="term-diag-badge">
                {errorCount + warningCount}
              </span>
            )}
          </IconButton>
          <IconButton
            type="button"
            size="sm"
            selected={sidePanel === "history"}
            className={`term-tool-btn ${sidePanel === "history" ? "active" : ""}`}
            onClick={() =>
              setSidePanel(sidePanel === "history" ? null : "history")
            }
            title={t("termSearchHistory")}
          >
            <History size={14} aria-hidden="true" />
          </IconButton>
          <IconButton
            type="button"
            size="sm"
            selected={sidePanel === "processes"}
            className={`term-tool-btn ${sidePanel === "processes" ? "active" : ""}`}
            onClick={() =>
              setSidePanel(sidePanel === "processes" ? null : "processes")
            }
            title={t("termProcessManager")}
          >
            <Activity size={14} aria-hidden="true" />
          </IconButton>
          <IconButton
            type="button"
            size="sm"
            selected={sidePanel === "monitor"}
            className={`term-tool-btn ${sidePanel === "monitor" ? "active" : ""}`}
            onClick={() =>
              setSidePanel(sidePanel === "monitor" ? null : "monitor")
            }
            title={t("termMonitor")}
          >
            <Gauge size={14} aria-hidden="true" />
          </IconButton>
          <IconButton
            type="button"
            size="sm"
            selected={sidePanel === "bookmarks"}
            className={`term-tool-btn ${sidePanel === "bookmarks" ? "active" : ""}`}
            onClick={() =>
              setSidePanel(sidePanel === "bookmarks" ? null : "bookmarks")
            }
            title={t("termBookmarks")}
          >
            <Star size={14} aria-hidden="true" />
          </IconButton>
        </div>
      </div>

      {/* Terminal body with splits */}
      <div
        className={`term-body ${engine.splits.length > 1 ? "term-body-split" : ""}`}
      >
        {engine.splits.map((split) => (
          <TerminalSplitView
            key={split.id}
            split={split}
            isActive={split.id === engine.activeSplitId}
            getCompletions={engine.getCompletions}
            onSubmitCommand={engine.executeCommand}
            onToggleCollapse={engine.toggleCollapse}
            onAddTab={engine.addTab}
            onCloseTab={engine.closeTab}
            onSelectTab={engine.selectTab}
            onFocus={() => engine.setActiveSplitId(split.id)}
            onClose={
              engine.splits.length > 1
                ? () => engine.closeSplit(split.id)
                : undefined
            }
            onDrop={engine.handleDrop}
            onNlInput={engine.handleNlInput}
          />
        ))}
      </div>

      {/* NL suggestion bar */}
      {engine.nlSuggestions.length > 0 && (
        <div className="term-nl-bar">
          <span className="term-nl-draft">{engine.nlDraft}</span>
          <div className="term-nl-suggestions">
            {engine.nlSuggestions.map((suggestion, i) => (
              <Button
                key={i}
                type="button"
                variant="secondary"
                size="sm"
                className="term-nl-suggestion"
                onClick={() => engine.applyNlCommand(suggestion)}
              >
                {t("termNlApply")}: {suggestion}
              </Button>
            ))}
          </div>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="term-nl-cancel"
            onClick={() => {
              engine.handleNlInput("");
            }}
          >
            {t("termNlCancel")}
          </Button>
        </div>
      )}

      {/* Quick command bar */}
      <TerminalQuickBar
        commands={engine.quickCommands}
        onCommand={handleQuickCommand}
      />

      {/* Status bar */}
      <TerminalStatusBar
        cwd={activeTab?.cwd || currentDirectory}
        gitBranch={gitStatus?.branch}
        gitAhead={gitStatus?.ahead}
        gitBehind={gitStatus?.behind}
        processCount={processCount}
        activeRun={activeRun}
        metrics={engine.latestMetrics}
      />

      {/* Side panels */}
      {sidePanel === "history" && (
        <TerminalHistory
          entries={filteredHistory}
          searchValue={historySearch}
          onSearchChange={setHistorySearch}
          onSelect={(cmd: string) => {
            handleQuickCommand(cmd);
            setSidePanel(null);
          }}
          onClose={() => setSidePanel(null)}
          onToggleBookmark={handleToggleBookmark}
        />
      )}

      {sidePanel === "processes" && (
        <TerminalProcessManager
          processes={engine.simulatedProcesses}
          onClose={() => setSidePanel(null)}
        />
      )}

      {sidePanel === "monitor" && (
        <TerminalMonitor
          metrics={engine.latestMetrics}
          onClose={() => setSidePanel(null)}
        />
      )}

      {sidePanel === "bookmarks" && (
        <TerminalBookmarksPanel
          bookmarks={engine.bookmarks}
          onRestore={engine.restoreBookmark}
          onDelete={engine.deleteBookmark}
          onClose={() => setSidePanel(null)}
        />
      )}

      {/* Diagnostics overlay */}
      {engine.diagOpen && (
        <TerminalDiagnostics
          diagnostics={engine.diagnostics}
          onClose={() => engine.setDiagOpen(false)}
          onApplyCommand={handleApplyDiagCommand}
        />
      )}
    </div>
  );
}

/** Internal bookmarks side panel */
function TerminalBookmarksPanel({
  bookmarks,
  onRestore,
  onDelete,
  onClose,
}: {
  bookmarks: TermBookmark[];
  onRestore: (bookmark: TermBookmark) => void;
  onDelete: (id: string) => void;
  onClose: () => void;
}) {
  return (
    <div className="term-side-panel">
      <div className="term-side-panel-header">
        <span className="term-side-panel-title">{t("termBookmarks")}</span>
        <IconButton
          type="button"
          size="sm"
          className="term-side-panel-close"
          onClick={onClose}
        >
          <X size={13} aria-hidden="true" />
        </IconButton>
      </div>
      <div className="term-side-panel-body">
        {bookmarks.length === 0 ? (
          <div className="muted term-side-panel-empty">
            {t("termNoBookmarks")}
          </div>
        ) : (
          bookmarks.map((bm) => (
            <div key={bm.id} className="term-bookmark-item">
              <div className="term-bookmark-header">
                <span className="term-bookmark-label">{bm.label}</span>
                <span className="term-bookmark-cwd muted">{bm.cwd}</span>
              </div>
              <div className="term-bookmark-commands">
                {bm.commands.map((cmd, i) => (
                  <code key={i} className="term-bookmark-cmd">
                    {cmd}
                  </code>
                ))}
              </div>
              <div className="term-bookmark-meta">
                <span className="muted">
                  {new Date(bm.createdAt).toLocaleString()}
                </span>
              </div>
              <div className="term-bookmark-actions">
                <Button
                  type="button"
                  variant="secondary"
                  size="sm"
                  className="term-bookmark-btn"
                  onClick={() => onRestore(bm)}
                >
                  {t("termRestoreBookmark")}
                </Button>
                <Button
                  type="button"
                  variant="danger"
                  size="sm"
                  className="term-bookmark-btn term-bookmark-delete"
                  onClick={() => onDelete(bm.id)}
                >
                  {t("termDeleteBookmark")}
                </Button>
              </div>
            </div>
          ))
        )}
      </div>
    </div>
  );
}
