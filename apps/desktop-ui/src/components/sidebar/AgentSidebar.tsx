import { useState } from "react";
import {
  Code2,
  PanelRight,
} from "lucide-react";
import { t } from "../../i18n";
import type { AgentRunView, DesktopAppState } from "../../types";
import { Panel } from "../common/Panel";
import { Button } from "../ui";

export function AgentSidebar({
  app,
  runView,
  sessionCount,
  onSettings,
}: {
  app?: DesktopAppState;
  runView: AgentRunView;
  sessionCount: number;
  onSettings: () => void;
}) {
  const [expanded, setExpanded] = useState(false);
  return (
    <aside
      className={`agent-sidebar ${expanded ? "expanded" : "collapsed"}`}
      aria-label={t("agentPanel")}
    >
      <Button
        type="button"
        variant="secondary"
        fullWidth
        className="agent-sidebar-toggle"
        aria-label="DoWill"
        aria-expanded={expanded}
        onClick={() => setExpanded((value) => !value)}
      >
        <PanelRight size={17} aria-hidden="true" />
        <span className={`agent-status ${runView.status}`} aria-hidden="true" />
        <span className="agent-sidebar-toggle-label">DoWill</span>
      </Button>
      <div
        className="agent-sidebar-content"
        aria-hidden={!expanded}
        inert={!expanded}
      >
        <Panel title={t("agent")}>
          <div className="agent-identity">
            <span className="agent-logo">
              <img src="/logo.svg" alt="" aria-hidden="true" />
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
          <Button
            type="button"
            variant="secondary"
            align="start"
            fullWidth
            className="full-command"
            onClick={onSettings}
          >
            <Code2 size={14} aria-hidden="true" />
            <span>{t("editInstructions")}</span>
          </Button>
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
