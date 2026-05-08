import { t } from "../../i18n";
import type { TermQuickCommand } from "../../types";
import { Button } from "../ui";

interface TerminalQuickBarProps {
  commands: TermQuickCommand[];
  onCommand: (command: string) => void;
}

export function TerminalQuickBar({
  commands,
  onCommand,
}: TerminalQuickBarProps) {
  if (commands.length === 0) return null;

  return (
    <div className="term-quick-bar">
      <span className="term-quick-label">{t("termQuickCommands")}</span>
      <div className="term-quick-actions">
        {commands.map((cmd) => (
          <Button
            key={cmd.id}
            type="button"
            variant="secondary"
            size="sm"
            className={`term-quick-btn ${cmd.detected ? "term-quick-detected" : ""}`}
            onClick={() => onCommand(cmd.command)}
            title={cmd.command}
          >
            {cmd.icon && <span aria-hidden="true">{cmd.icon}</span>}
            {cmd.label}
          </Button>
        ))}
      </div>
    </div>
  );
}
