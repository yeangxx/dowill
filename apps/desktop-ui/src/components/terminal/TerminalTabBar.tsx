import { Plus, X } from "lucide-react";
import { t } from "../../i18n";
import type { TermTab } from "../../types";
import { Button, IconButton } from "../ui";

interface TerminalTabBarProps {
  splitId: string;
  tabs: TermTab[];
  activeTabId: string;
  onAddTab: (splitId: string) => void;
  onCloseTab: (splitId: string, tabId: string) => void;
  onSelectTab: (splitId: string, tabId: string) => void;
  isActive: boolean;
  onFocus: () => void;
}

export function TerminalTabBar({
  splitId,
  tabs,
  activeTabId,
  onAddTab,
  onCloseTab,
  onSelectTab,
  isActive,
  onFocus,
}: TerminalTabBarProps) {
  return (
    <div
      className={`term-tab-bar ${isActive ? "term-tab-bar-active" : ""}`}
      onClick={onFocus}
    >
      {tabs.map((tab) => (
        <div
          key={tab.id}
          className={`term-tab ${tab.id === activeTabId ? "term-tab-active" : ""}`}
        >
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="term-tab-label"
            onClick={() => onSelectTab(splitId, tab.id)}
          >
            {tab.label}
          </Button>
          {tabs.length > 1 && (
            <IconButton
              type="button"
              size="sm"
              className="term-tab-close"
              onClick={(e) => {
                e.stopPropagation();
                onCloseTab(splitId, tab.id);
              }}
              aria-label={t("termCloseTab")}
            >
              <X size={12} aria-hidden="true" />
            </IconButton>
          )}
        </div>
      ))}
      <IconButton
        type="button"
        size="sm"
        className="term-tab-add"
        onClick={() => onAddTab(splitId)}
        aria-label={t("termNewTab")}
      >
        <Plus size={13} aria-hidden="true" />
      </IconButton>
    </div>
  );
}
