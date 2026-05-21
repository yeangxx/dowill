import type React from "react";
import { FileText, FolderTree, GitBranch, Terminal } from "lucide-react";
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
import { Panel } from "../common/Panel";
import { TaskProgress } from "../inspector/TaskProgress";
import { TabButton, Tabs } from "../ui";
import { ArtifactRefActions } from "./ArtifactRefActions";
import { AgentAvatar } from "./ChatMessage";
import { RunDiagnosticsView } from "./RunDiagnosticsView";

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
  const steps = plan?.steps ?? [];
  const overviewDetail = runSummary.detail;
  const summaryTitle = runSummary.title;
  const summaryEyebrow = runSummary.eyebrow;
  const summaryStatusLabel = runSummary.statusLabel;
  const recentActivity = (userActivityView.operations.length > 0
    ? userActivityView.operations
    : userActivityView.milestones)
    .slice(-6)
    .reverse();
  const changedFiles = timelineItems
    .filter((item) => item.kind === "file")
    .slice(-6)
    .reverse();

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
      <section className="overview-board">
        <Panel title={t("taskProgress")} className="progress-card">
          <TaskProgress
            runView={runView}
            verification={verification}
            plan={plan}
          />
        </Panel>
        <Panel title={t("currentStep")} className="overview-card current-step-card">
          <div className="current-heading">
            <div>
              <span className="current-heading-eyebrow">{summaryEyebrow}</span>
              <strong>{summaryTitle}</strong>
              <p>{overviewDetail}</p>
            </div>
            <span className={`current-pill current-pill-${runView.status}`}>
              {summaryStatusLabel}
            </span>
          </div>
          {steps.length > 0 ? (
            <div className="subtask-list">
              {steps.map((step) => (
                <div key={step.id} className={`subtask-row ${step.status}`}>
                  <span className="subtask-dot" aria-hidden="true" />
                  <span>{step.title}</span>
                  <small>{step.status}</small>
                </div>
              ))}
            </div>
          ) : (
            <div className="muted">{t("noPlan")}</div>
          )}
        </Panel>
        <Panel title={t("taskProgress")} className="overview-card">
          {recentActivity.length === 0 ? (
            <div className="muted">{t("empty")}</div>
          ) : (
            <div className="activity-list">
              {recentActivity.map((item, index) => (
                <div
                  key={`${item.id}-${index}`}
                  className={`activity-row ${item.status ?? ""}`}
                >
                  <span className="activity-pin" aria-hidden="true" />
                  <div>
                    <strong>{item.title}</strong>
                    <small>{item.detail}</small>
                  </div>
                </div>
              ))}
            </div>
          )}
        </Panel>
        <Panel title={t("executionDetails")} className="overview-card">
          <details className="technical-details">
            <summary>{t("showTechnicalDetails")}</summary>
            <RunDiagnosticsView diagnostics={runtimeDiagnostics} />
            {timelineItems.length === 0 ? (
              <div className="muted">{t("empty")}</div>
            ) : (
              <div className="debug-timeline">
                {timelineItems
                  .slice()
                  .reverse()
                  .map((item) => (
                    <div key={item.id} className="debug-timeline-row">
                      <strong>{item.title}</strong>
                      <small>{debugItemDetail(item)}</small>
                      <ArtifactRefActions refs={item.artifact_refs ?? []} />
                    </div>
                  ))}
              </div>
            )}
          </details>
        </Panel>
        <Panel title={t("filesChanged")} className="overview-card">
          {changedFiles.length === 0 ? (
            <div className="muted">{t("noFilesChanged")}</div>
          ) : (
            <div className="file-change-list">
              {changedFiles.map((item) => (
                <div key={item.id} className="file-change-row">
                  <FileText size={14} aria-hidden="true" />
                  <span>{item.title}</span>
                  <small>{item.status ?? t("tracked")}</small>
                </div>
              ))}
            </div>
          )}
        </Panel>
      </section>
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

function debugItemDetail(item: RunTimelineItem) {
  return [
    item.type,
    item.command,
    item.status,
    item.exit_code !== undefined ? `exit ${item.exit_code}` : "",
    item.detail,
  ]
    .filter(Boolean)
    .join(" - ");
}
