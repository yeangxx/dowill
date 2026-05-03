import { t } from "../../i18n";
import type { RunTimelineItem } from "../../types";
import { List, Panel } from "../common/Panel";

export function TerminalPanel({ items }: { items: RunTimelineItem[] }) {
  const entries = items.slice(-80).reverse();
  return (
    <Panel title={t("terminal")} className="terminal-panel">
      <List
        items={entries}
        empty={t("empty")}
        render={(item) => (
          <div
            key={item.id}
            className={`terminal-row terminal-${item.kind} ${item.status ? `terminal-status-${item.status}` : ""}`}
          >
            <span className="terminal-marker" aria-hidden="true" />
            <div className="terminal-main">
              <div className="terminal-title">
                <span className="item-title">{item.title}</span>
                {item.status ? (
                  <span className={`status-pill status-${item.status}`}>
                    {item.status}
                  </span>
                ) : null}
              </div>
              <div className="terminal-meta">
                <span>{item.kind}</span>
                {item.cwd ? <span>{item.cwd}</span> : null}
                {typeof item.exit_code === "number" ? (
                  <span>exit {item.exit_code}</span>
                ) : null}
                {typeof item.duration_ms === "number" ? (
                  <span>{item.duration_ms}ms</span>
                ) : null}
              </div>
              <pre className="json terminal-detail">{item.detail}</pre>
            </div>
          </div>
        )}
      />
    </Panel>
  );
}
