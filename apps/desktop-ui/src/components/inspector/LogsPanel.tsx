import { t } from "../../i18n";
import type { LogEntry } from "../../types";
import { List, Panel } from "../common/Panel";

export function LogsPanel({
  logs,
  selectedPath,
  content,
  onOpen,
}: {
  logs: LogEntry[];
  selectedPath: string;
  content: string;
  onOpen: (path: string) => void;
}) {
  return (
    <Panel title={t("logs")}>
      <List
        items={logs}
        empty={t("empty")}
        render={(log) => (
          <button
            key={log.path}
            type="button"
            className={selectedPath === log.path ? "item selected" : "item"}
            onClick={() => onOpen(log.path)}
          >
            <span className="item-title">
              {log.kind}: {log.name}
            </span>
          </button>
        )}
      />
      {content ? <pre className="log-content">{content}</pre> : null}
    </Panel>
  );
}
