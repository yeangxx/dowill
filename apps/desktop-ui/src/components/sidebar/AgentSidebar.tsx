import { useState } from "react";
import {
  Bot,
  Code2,
  FileText,
  Hammer,
  PanelRight,
  RefreshCw,
  TestTube2,
  Wrench,
} from "lucide-react";
import { t } from "../../i18n";
import type { AgentRunView, DesktopAppState } from "../../types";
import { Panel } from "../common/Panel";

export function AgentSidebar({
  app,
  runView,
  sessionCount,
  busy,
  onAction,
  onSettings,
}: {
  app?: DesktopAppState;
  runView: AgentRunView;
  sessionCount: number;
  busy: boolean;
  onAction: (message: string) => Promise<void>;
  onSettings: () => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const actions = [
    {
      label: t("runTests"),
      icon: <TestTube2 size={15} aria-hidden="true" />,
      prompt:
        "Run the narrowest relevant verification gates for the current task. Report the exact commands and results.",
    },
    {
      label: t("fixIssues"),
      icon: <Wrench size={15} aria-hidden="true" />,
      prompt:
        "Investigate the current failures or issues, implement the smallest safe fix, and verify it.",
    },
    {
      label: t("refactor"),
      icon: <Hammer size={15} aria-hidden="true" />,
      prompt:
        "Refactor the current implementation conservatively without changing public behavior. Keep the change reviewable.",
    },
    {
      label: t("addTests"),
      icon: <TestTube2 size={15} aria-hidden="true" />,
      prompt:
        "Add focused tests for the current behavior or recent change. Keep the tests aligned with existing patterns.",
    },
    {
      label: t("docs"),
      icon: <FileText size={15} aria-hidden="true" />,
      prompt:
        "Update the relevant documentation for the current user-facing or developer-facing behavior.",
    },
    {
      label: t("optimize"),
      icon: <RefreshCw size={15} aria-hidden="true" />,
      prompt:
        "Look for a small, measurable optimization in the current task area and explain the tradeoffs before changing it.",
    },
  ];
  return (
    <aside
      className={`agent-sidebar ${expanded ? "expanded" : "collapsed"}`}
      aria-label={t("agentPanel")}
    >
      <button
        type="button"
        className="agent-sidebar-toggle"
        aria-label={expanded ? t("close") : undefined}
        aria-expanded={expanded}
        onClick={() => setExpanded((value) => !value)}
      >
        <PanelRight size={17} aria-hidden="true" />
        <span className={`agent-status ${runView.status}`} aria-hidden="true" />
        <span>DoWill</span>
      </button>
      <div
        className="agent-sidebar-content"
        aria-hidden={!expanded}
        inert={!expanded}
      >
        <Panel title={t("agent")}>
          <div className="agent-identity">
            <span className="agent-logo">
              <Bot size={22} aria-hidden="true" />
            </span>
            <div>
              <strong>DoWill-1</strong>
              <span>{app?.model ?? runView.title}</span>
            </div>
            <span
              className={`agent-status ${runView.status}`}
              aria-hidden="true"
            />
          </div>
          <p>{t("agentDescription")}</p>
          <div className="agent-state-grid">
            <span>{t("activeModel")}</span>
            <strong>{app?.model ?? "<none>"}</strong>
            <span>{t("permissionMode")}</span>
            <strong>{app?.permission_mode ?? "<none>"}</strong>
            <span>{t("sessions")}</span>
            <strong>{sessionCount}</strong>
          </div>
          <button
            type="button"
            className="command full-command"
            onClick={onSettings}
          >
            <Code2 size={14} aria-hidden="true" />
            <span>{t("editInstructions")}</span>
          </button>
        </Panel>
        <Panel title={t("actions")}>
          <div className="action-grid">
            {actions.map((action) => (
              <button
                key={action.label}
                type="button"
                className="action-button"
                disabled={busy}
                onClick={() => void onAction(action.prompt)}
              >
                {action.icon}
                <span>{action.label}</span>
              </button>
            ))}
          </div>
        </Panel>
        <Panel title={t("context")}>
          <div className="context-grid">
            <span>{t("repository")}</span>
            <strong>{app?.project_path ?? "<none>"}</strong>
            <span>{t("logs")}</span>
            <strong>{app?.logs_dir ?? "<none>"}</strong>
            <span>{t("version")}</span>
            <strong>{app?.app_version ?? "<none>"}</strong>
          </div>
        </Panel>
      </div>
    </aside>
  );
}
