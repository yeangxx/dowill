import type { TermCompletionItem } from "../../types";
import { Button } from "../ui";

interface TerminalCompletionProps {
  items: TermCompletionItem[];
  activeIndex: number;
  onSelect: (text: string) => void;
}

function kindIcon(kind: TermCompletionItem["kind"]): string {
  switch (kind) {
    case "history":
      return "⏱";
    case "file":
      return "📄";
    case "flag":
      return "⚑";
    case "path":
      return "📂";
    default:
      return "›";
  }
}

export function TerminalCompletion({
  items,
  activeIndex,
  onSelect,
}: TerminalCompletionProps) {
  return (
    <div className="term-completion">
      {items.map((item, idx) => (
        <Button
          key={`${item.kind}-${item.text}`}
          type="button"
          variant="ghost"
          align="start"
          fullWidth
          selected={idx === activeIndex}
          className={`term-completion-item ${idx === activeIndex ? "term-completion-active" : ""}`}
          onClick={() => onSelect(item.text)}
        >
          <span className="term-completion-icon" aria-hidden="true">
            {kindIcon(item.kind)}
          </span>
          <span className="term-completion-text">{item.text}</span>
          {item.detail && (
            <span className="term-completion-detail">{item.detail}</span>
          )}
          <span className="term-completion-kind">{item.kind}</span>
        </Button>
      ))}
    </div>
  );
}
