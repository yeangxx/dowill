import { useCallback } from "react";
import { t } from "../../i18n";
import type { TermSplit, TermCompletionItem } from "../../types";
import { TerminalTabBar } from "./TerminalTabBar";
import { TerminalOutput } from "./TerminalOutput";
import { TerminalInput } from "./TerminalInput";
import { IconButton } from "../ui";

interface TerminalSplitViewProps {
  split: TermSplit;
  isActive: boolean;
  getCompletions: (input: string) => TermCompletionItem[];
  onSubmitCommand: (command: string, splitId: string, tabId: string) => void;
  onToggleCollapse: (splitId: string, tabId: string, lineId: string) => void;
  onAddTab: (splitId: string) => void;
  onCloseTab: (splitId: string, tabId: string) => void;
  onSelectTab: (splitId: string, tabId: string) => void;
  onFocus: () => void;
  onClose?: () => void;
  onDrop?: (e: React.DragEvent, splitId: string, tabId: string) => void;
  onNlInput: (text: string) => void;
}

export function TerminalSplitView({
  split,
  isActive,
  getCompletions,
  onSubmitCommand,
  onToggleCollapse,
  onAddTab,
  onCloseTab,
  onSelectTab,
  onFocus,
  onClose,
  onDrop,
  onNlInput,
}: TerminalSplitViewProps) {
  const activeTab = split.tabs.find((t) => t.id === split.activeTabId);

  const handleSubmit = useCallback(
    (command: string) => {
      if (activeTab) {
        onSubmitCommand(command, split.id, activeTab.id);
      }
    },
    [activeTab, split.id, onSubmitCommand],
  );

  const handleToggleCollapse = useCallback(
    (lineId: string) => {
      if (activeTab) {
        onToggleCollapse(split.id, activeTab.id, lineId);
      }
    },
    [activeTab, split.id, onToggleCollapse],
  );

  const handleDrop = useCallback(
    (e: React.DragEvent) => {
      if (activeTab) {
        onDrop?.(e, split.id, activeTab.id);
      }
    },
    [activeTab, split.id, onDrop],
  );

  return (
    <div
      className={`term-split ${isActive ? "term-split-active" : ""}`}
      onClick={onFocus}
    >
      <TerminalTabBar
        splitId={split.id}
        tabs={split.tabs}
        activeTabId={split.activeTabId}
        onAddTab={onAddTab}
        onCloseTab={onCloseTab}
        onSelectTab={onSelectTab}
        isActive={isActive}
        onFocus={onFocus}
      />
      <div className="term-split-content">
        {activeTab ? (
          <TerminalOutput
            lines={activeTab.lines}
            onToggleCollapse={handleToggleCollapse}
            onDrop={handleDrop}
          />
        ) : (
          <div className="muted term-empty">{t("empty")}</div>
        )}
      </div>
      <TerminalInput
        onSubmit={handleSubmit}
        getCompletions={getCompletions}
        onNlInput={onNlInput}
      />
      {onClose && (
        <IconButton
          type="button"
          size="sm"
          className="term-split-close"
          onClick={onClose}
          aria-label={t("termCloseSplit")}
        >
          ×
        </IconButton>
      )}
    </div>
  );
}
