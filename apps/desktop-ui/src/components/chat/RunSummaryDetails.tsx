import type React from "react";
import { FolderTree, GitBranch, Terminal } from "lucide-react";
import { t } from "../../i18n";
import type {
  RuntimeRunDiagnostics,
  RunSummaryViewState,
} from "../../features/chat-runtime";
import type {
  AgentRunView,
  InspectorTab,
  RunTimelineItem,
  TaskPlan,
  UserActivityView,
} from "../../types";
import { TabButton, Tabs } from "../ui";
import { AgentAvatar } from "./ChatMessage";

export type RuntimeHeaderTab = Extract<
  InspectorTab,
  "files" | "changes" | "terminal"
>;

export function RunSummaryDetails({
  runView,
  runSummary,
  runInProgress,
  verification,
  plan,
  userActivityView,
  timelineItems,
  runtimeDiagnostics,
  headerInspectorTab,
  onInspectorTabChange,
}: {
  runView: AgentRunView;
  runSummary: RunSummaryViewState;
  runInProgress: boolean;
  verification: AgentRunView["verification"];
  plan?: TaskPlan;
  userActivityView: UserActivityView;
  timelineItems: RunTimelineItem[];
  runtimeDiagnostics?: RuntimeRunDiagnostics;
  headerInspectorTab?: RuntimeHeaderTab;
  onInspectorTabChange?: (tab: RuntimeHeaderTab | "plan") => void;
}) {
  const summaryTitle = runSummary.title;
  const summaryStatusLabel = runSummary.statusLabel;

  return (
    <details className={`run-details run-details-${runView.status}`}>
      <summary>
        <span className="run-summary-avatar-wrap" aria-hidden="true">
          <span className={`run-status-dot run-status-${runView.status}`} />
          <AgentAvatar
            className={`run-summary-avatar ${runInProgress ? "is-breathing" : ""}`}
          />
        </span>
        <span className="run-summary-main">
          <strong>{summaryTitle}</strong>
        </span>
        <RuntimeHeaderTabs
          activeTab={headerInspectorTab}
          onSelect={(tab) => onInspectorTabChange?.(tab)}
        />
        <span className="run-summary-side">
          <span className={`run-summary-status run-summary-status-${runView.status}`}>
            {summaryStatusLabel}
          </span>
        </span>
      </summary>
    </details>
  );
}

function RuntimeHeaderTabs({
  activeTab,
  onSelect,
}: {
  activeTab?: RuntimeHeaderTab;
  onSelect: (tab: RuntimeHeaderTab) => void;
}) {
  return (
    <Tabs className="run-summary-tabs" aria-label={t("inspector")}>
      {runtimeHeaderTabs().map((tab) => (
        <TabButton
          key={tab.tab}
          active={activeTab === tab.tab}
          className="run-summary-tab"
          onClick={(event) => {
            event.preventDefault();
            event.stopPropagation();
            onSelect(tab.tab);
          }}
        >
          {tab.icon}
          <span>{tab.label}</span>
        </TabButton>
      ))}
    </Tabs>
  );
}

function runtimeHeaderTabs(): {
  tab: RuntimeHeaderTab;
  label: string;
  icon: React.ReactNode;
}[] {
  return [
    { tab: "files", label: t("files"), icon: <FolderTree size={14} aria-hidden="true" /> },
    { tab: "changes", label: t("changes"), icon: <GitBranch size={14} aria-hidden="true" /> },
    { tab: "terminal", label: t("terminal"), icon: <Terminal size={14} aria-hidden="true" /> },
  ];
}
