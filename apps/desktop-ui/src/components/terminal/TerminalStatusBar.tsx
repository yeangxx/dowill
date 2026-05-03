import { t } from "../../i18n";

interface TerminalStatusBarProps {
  cwd: string;
  gitBranch?: string;
  gitAhead?: number;
  gitBehind?: number;
  processCount: number;
  activeRun: boolean;
  metrics?: { cpuPercent: number; memMB: number };
}

export function TerminalStatusBar({
  cwd,
  gitBranch,
  gitAhead,
  gitBehind,
  processCount,
  activeRun,
  metrics,
}: TerminalStatusBarProps) {
  return (
    <div className="term-status-bar">
      <div className="term-status-left">
        <span className="term-status-item term-status-dir" title={cwd}>
          <span className="term-status-icon" aria-hidden="true">
            📁
          </span>
          <span className="term-status-text">{cwd}</span>
        </span>
        {gitBranch && (
          <span className="term-status-item term-status-git">
            <span className="term-status-icon" aria-hidden="true">
              🔀
            </span>
            <span className="term-status-text">
              {gitBranch}
              {(gitAhead ?? 0) > 0 && (
                <span className="term-status-ahead"> ↑{gitAhead}</span>
              )}
              {(gitBehind ?? 0) > 0 && (
                <span className="term-status-behind"> ↓{gitBehind}</span>
              )}
            </span>
          </span>
        )}
      </div>
      <div className="term-status-right">
        <span className="term-status-item term-status-process">
          <span className="term-status-icon" aria-hidden="true">
            ⚙️
          </span>
          <span className="term-status-text">
            {t("termStatusBarProcess")}: {processCount}
          </span>
        </span>
        {metrics && (
          <span className="term-status-item term-status-metrics">
            <span className="term-status-text">
              {t("termCpu")}: {metrics.cpuPercent}% | {t("termMemory")}:{" "}
              {metrics.memMB}MB
            </span>
          </span>
        )}
        <span
          className={`term-status-item term-status-run ${activeRun ? "term-status-running" : "term-status-idle"}`}
        >
          <span
            className={`term-status-dot ${activeRun ? "term-status-dot-active" : ""}`}
          />
          <span className="term-status-text">
            {activeRun ? t("termStatusBarRunning") : t("termStatusBarIdle")}
          </span>
        </span>
      </div>
    </div>
  );
}
