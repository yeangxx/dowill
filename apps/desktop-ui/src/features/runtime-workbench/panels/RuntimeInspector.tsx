import type React from "react";
import {
  Activity,
  ChevronLeft,
  ChevronRight,
  Cpu,
  FolderTree,
  GitBranch,
  Terminal,
} from "lucide-react";
import { useState } from "react";
import { t } from "../../../i18n";
import type { InspectorTab, RuntimeSurface } from "../../../types";
import { Badge, IconButton, TabButton, Tabs, Tooltip } from "../../../components/ui";
import type { RunTraceView } from "../../chat-runtime";
import { RunTraceDetails } from "../../chat-runtime";
import { EngineSurfacePanel } from "./EngineSurfacePanel";

type RuntimeInspectorTab = Extract<
  InspectorTab,
  "plan" | "engines" | "files" | "changes" | "terminal"
>;

function inspectorTabs(): {
  tab: RuntimeInspectorTab;
  label: string;
  icon: React.ReactNode;
}[] {
  return [
    { tab: "plan", label: t("taskProgress"), icon: <Activity size={15} aria-hidden="true" /> },
    { tab: "engines", label: t("engines"), icon: <Cpu size={15} aria-hidden="true" /> },
    { tab: "files", label: t("files"), icon: <FolderTree size={15} aria-hidden="true" /> },
    { tab: "changes", label: t("changes"), icon: <GitBranch size={15} aria-hidden="true" /> },
    { tab: "terminal", label: t("terminal"), icon: <Terminal size={15} aria-hidden="true" /> },
  ];
}

export function RuntimeInspector({
  activeTab,
  onTabChange,
  runTrace,
  streamingText,
  runInProgress,
  runtimeSurface,
  filesPanel,
  changesPanel,
  terminalPanel,
  onPermissionAction,
}: {
  activeTab: RuntimeInspectorTab;
  onTabChange: (tab: RuntimeInspectorTab) => void;
  runTrace: RunTraceView;
  streamingText: string;
  runInProgress: boolean;
  runtimeSurface?: RuntimeSurface;
  filesPanel: React.ReactNode;
  changesPanel: React.ReactNode;
  terminalPanel: React.ReactNode;
  onPermissionAction?: (
    requestId: string,
    allow: boolean,
    alwaysAllowSession: boolean,
  ) => void;
}) {
  const [collapsed, setCollapsed] = useState(false);
  const active = normalizeInspectorTab(activeTab);

  if (collapsed) {
    return (
      <aside className="runtime-inspector runtime-inspector-collapsed" aria-label={t("inspector")}>
        <Tooltip label={t("inspector")}>
          <IconButton
            aria-label={t("inspector")}
            onClick={() => setCollapsed(false)}
            variant="secondary"
          >
            <ChevronLeft size={17} aria-hidden="true" />
          </IconButton>
        </Tooltip>
      </aside>
    );
  }

  return (
    <aside className="runtime-inspector" aria-label={t("inspector")}>
      <div className="runtime-inspector-header">
        <div>
          <span className="runtime-inspector-kicker">{t("inspector")}</span>
          <h2>{activeInspectorTitle(active)}</h2>
        </div>
        <Tooltip label={t("close")}>
          <IconButton
            aria-label={t("close")}
            onClick={() => setCollapsed(true)}
            variant="ghost"
            size="sm"
          >
            <ChevronRight size={16} aria-hidden="true" />
          </IconButton>
        </Tooltip>
      </div>

      <Tabs className="runtime-inspector-tabs" aria-label={t("inspector")}>
        {inspectorTabs().map((tab) => (
          <TabButton
            key={tab.tab}
            active={active === tab.tab}
            onClick={() => onTabChange(tab.tab)}
          >
            {tab.icon}
            <span>{tab.label}</span>
          </TabButton>
        ))}
      </Tabs>

      <div className="runtime-inspector-body">
        {active === "plan" ? (
          <ProgressPanel
            runTrace={runTrace}
            streamingText={streamingText}
            runInProgress={runInProgress}
            onPermissionAction={onPermissionAction}
          />
        ) : active === "engines" ? (
          <EngineSurfacePanel surface={runtimeSurface} trace={runTrace} />
        ) : active === "files" ? (
          filesPanel
        ) : active === "changes" ? (
          changesPanel
        ) : (
          terminalPanel
        )}
      </div>
    </aside>
  );
}

function ProgressPanel({
  runTrace,
  streamingText,
  runInProgress,
  onPermissionAction,
}: {
  runTrace: RunTraceView;
  streamingText: string;
  runInProgress: boolean;
  onPermissionAction?: (
    requestId: string,
    allow: boolean,
    alwaysAllowSession: boolean,
  ) => void;
}) {
  const hasTrace =
    runTrace.steps.length > 0 ||
    runTrace.permissions.length > 0 ||
    Boolean(runTrace.finalStep) ||
    streamingText.trim().length > 0;

  return (
    <div className="runtime-progress-panel">
      <div className="runtime-progress-summary">
        <span>{runTrace.summary.title || (runInProgress ? t("running") : t("idle"))}</span>
        <Badge tone={runInProgress ? "accent" : "neutral"}>
          {runTrace.summary.status}
        </Badge>
      </div>
      {runTrace.summary.detail ? (
        <p className="runtime-progress-detail">{runTrace.summary.detail}</p>
      ) : null}
      {hasTrace ? (
        <RunTraceDetails
          trace={runTrace}
          progressStreamingText={streamingText}
          onPermissionAction={onPermissionAction}
        />
      ) : (
        <div className="runtime-empty-state">
          <Activity size={18} aria-hidden="true" />
          <span>{t("noPlan")}</span>
        </div>
      )}
    </div>
  );
}

function activeInspectorTitle(tab: RuntimeInspectorTab) {
  if (tab === "plan") return t("taskProgress");
  if (tab === "engines") return t("engines");
  if (tab === "files") return t("files");
  if (tab === "changes") return t("changes");
  return t("terminal");
}

function normalizeInspectorTab(tab: RuntimeInspectorTab): RuntimeInspectorTab {
  return tab === "plan" || tab === "engines" || tab === "files" ||
    tab === "changes" || tab === "terminal"
    ? tab
    : "plan";
}
