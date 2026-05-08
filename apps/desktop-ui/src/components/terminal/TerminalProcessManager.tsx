import { t } from "../../i18n";
import type { TermProcess } from "../../types";
import { Button, IconButton } from "../ui";

interface TerminalProcessManagerProps {
  processes: TermProcess[];
  onClose: () => void;
  onStop?: (id: string) => void;
  onRestart?: (id: string) => void;
}

function formatDuration(ms: number): string {
  const sec = Math.floor(ms / 1000);
  if (sec < 60) return `${sec}s`;
  const min = Math.floor(sec / 60);
  if (min < 60) return `${min}m ${sec % 60}s`;
  const hr = Math.floor(min / 60);
  return `${hr}h ${min % 60}m`;
}

export function TerminalProcessManager({
  processes,
  onClose,
  onStop,
  onRestart,
}: TerminalProcessManagerProps) {
  return (
    <div className="term-side-panel">
      <div className="term-side-header">
        <span className="term-side-title">{t("termProcessManager")}</span>
        <IconButton
          type="button"
          size="sm"
          className="term-side-close"
          onClick={onClose}
        >
          ×
        </IconButton>
      </div>
      <div className="term-side-body">
        {processes.length === 0 ? (
          <div className="muted term-side-empty">{t("termNoProcesses")}</div>
        ) : (
          processes.map((proc) => (
            <div key={proc.id} className="term-proc-item">
              <div className="term-proc-main">
                <span className="term-proc-cmd">{proc.command}</span>
                <span
                  className={`term-proc-status term-proc-status-${proc.status}`}
                >
                  {proc.status}
                </span>
              </div>
              <div className="term-proc-meta">
                <span>
                  {t("termPid")}: {proc.pid}
                </span>
                <span>
                  {t("termRunningFor")}:{" "}
                  {formatDuration(Date.now() - proc.startTime)}
                </span>
                <span className="term-proc-cwd">{proc.cwd}</span>
              </div>
              <div className="term-proc-actions">
                {onStop && proc.status === "running" && (
                  <Button
                    type="button"
                    variant="danger"
                    size="sm"
                    className="term-proc-btn term-proc-stop"
                    onClick={() => onStop(proc.id)}
                  >
                    {t("termStopProcess")}
                  </Button>
                )}
                {onRestart && proc.status === "exited" && (
                  <Button
                    type="button"
                    variant="secondary"
                    size="sm"
                    className="term-proc-btn term-proc-restart"
                    onClick={() => onRestart(proc.id)}
                  >
                    {t("termRestartProcess")}
                  </Button>
                )}
              </div>
            </div>
          ))
        )}
      </div>
    </div>
  );
}
