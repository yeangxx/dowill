import { t } from "../../i18n";
import type { TermMetrics } from "../../types";
import { IconButton } from "../ui";

interface TerminalMonitorProps {
  metrics: TermMetrics;
  onClose: () => void;
}

function MetricBar({
  label,
  value,
  max,
  unit,
}: {
  label: string;
  value: number;
  max: number;
  unit: string;
}) {
  const pct = Math.min(100, Math.round((value / max) * 100));
  const color =
    pct > 80
      ? "var(--color-intent-danger)"
      : pct > 50
        ? "var(--color-intent-warning)"
        : "var(--color-intent-accent)";

  return (
    <div className="term-monitor-metric">
      <div className="term-monitor-label">
        <span>{label}</span>
        <span className="term-monitor-value">
          {value}
          {unit}
        </span>
      </div>
      <div className="term-monitor-bar-track">
        <div
          className="term-monitor-bar-fill"
          style={{ width: `${pct}%`, background: color }}
        />
      </div>
    </div>
  );
}

export function TerminalMonitor({ metrics, onClose }: TerminalMonitorProps) {
  return (
    <div className="term-side-panel">
      <div className="term-side-header">
        <span className="term-side-title">{t("termMonitor")}</span>
        <IconButton
          type="button"
          size="sm"
          className="term-side-close"
          onClick={onClose}
        >
          ×
        </IconButton>
      </div>
      <div className="term-side-body term-monitor-body">
        <MetricBar
          label={t("termCpu")}
          value={metrics.cpuPercent}
          max={100}
          unit="%"
        />
        <MetricBar
          label={t("termMemory")}
          value={metrics.memMB}
          max={1024}
          unit="MB"
        />
      </div>
    </div>
  );
}
