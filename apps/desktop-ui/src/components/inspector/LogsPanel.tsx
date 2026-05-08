import { t } from "../../i18n";
import type { LogEntry } from "../../types";
import { List, Panel } from "../common/Panel";
import { Button } from "../ui";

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
          <Button
            key={log.path}
            type="button"
            variant="secondary"
            align="start"
            fullWidth
            selected={selectedPath === log.path}
            className="item ui-button-stack"
            onClick={() => onOpen(log.path)}
          >
            <span className="item-title">
              {log.kind}: {log.name}
            </span>
          </Button>
        )}
      />
      {content ? <pre className="log-content">{content}</pre> : null}
    </Panel>
  );
}
