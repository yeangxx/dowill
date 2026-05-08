import { useCallback, useRef, useEffect, useState } from "react";
import { t } from "../../i18n";
import type { TermOutputLine } from "../../types";
import { formatJson, formatCsv, lineCount } from "./outputFormatter";
import { Button, IconButton } from "../ui";

interface TerminalOutputProps {
  lines: TermOutputLine[];
  onToggleCollapse: (lineId: string) => void;
  onDrop: (e: React.DragEvent) => void;
}

function renderFormattedText(
  text: string,
  fmt: TermOutputLine["format"],
): string {
  switch (fmt) {
    case "json":
      return formatJson(text);
    case "csv":
      return formatCsv(text);
    default:
      return text;
  }
}

function OutputBlock({
  line,
  onToggleCollapse,
}: {
  line: TermOutputLine;
  onToggleCollapse: (id: string) => void;
}) {
  const [copied, setCopied] = useState(false);

  const handleCopy = useCallback(() => {
    navigator.clipboard
      .writeText(line.text)
      .then(() => {
        setCopied(true);
        setTimeout(() => setCopied(false), 1500);
      })
      .catch(() => {});
  }, [line.text]);

  const rendered = renderFormattedText(line.text, line.format);
  const lineCountVal = lineCount(rendered);
  const isLong = lineCountVal > 8;
  const showCollapsed = line.collapsed && isLong;

  const className = [
    "term-out-block",
    `term-out-${line.type}`,
    line.format ? `term-out-fmt-${line.format}` : "",
    showCollapsed ? "term-out-collapsed" : "",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <div className={className}>
      <div className="term-out-header">
        {line.type === "command" && (
          <span className="term-out-prompt" aria-hidden="true">
            ›
          </span>
        )}
        {line.type === "stderr" && (
          <span className="term-out-badge term-out-badge-error">✕</span>
        )}
        {line.type === "system" && (
          <span className="term-out-badge term-out-badge-info">ℹ</span>
        )}
        {line.collapsible && isLong && (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="term-out-collapse-btn"
            onClick={() => onToggleCollapse(line.id)}
          >
            {showCollapsed
              ? `${t("termOutputExpand")} (${lineCountVal} ${t("termOutputLines")})`
              : t("termOutputCollapse")}
          </Button>
        )}
        {line.type !== "command" && (
          <IconButton
            type="button"
            size="sm"
            className="term-out-copy-btn"
            onClick={handleCopy}
            title={t("termOutputCopy")}
          >
            {copied ? "✓" : "⎘"}
          </IconButton>
        )}
      </div>
      <pre
        className={`term-out-pre ${line.format === "diff" ? "term-out-diff" : ""}`}
      >
        {showCollapsed
          ? rendered.split("\n").slice(0, 6).join("\n") + "\n…"
          : rendered}
      </pre>
    </div>
  );
}

export function TerminalOutput({
  lines,
  onToggleCollapse,
  onDrop,
}: TerminalOutputProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const [dragOver, setDragOver] = useState(false);

  // Auto-scroll to bottom when new lines arrive
  useEffect(() => {
    const el = scrollRef.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
    }
  }, [lines.length]);

  const handleDragOver = useCallback((e: React.DragEvent) => {
    e.preventDefault();
    setDragOver(true);
  }, []);

  const handleDragLeave = useCallback(() => {
    setDragOver(false);
  }, []);

  const handleDrop = useCallback(
    (e: React.DragEvent) => {
      setDragOver(false);
      onDrop(e);
    },
    [onDrop],
  );

  return (
    <div
      ref={scrollRef}
      className={`term-output ${dragOver ? "term-output-dragover" : ""}`}
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
    >
      {lines.length === 0 && (
        <div className="term-output-empty">
          <span className="muted">{t("termDragHint")}</span>
        </div>
      )}
      {lines.map((line) => (
        <OutputBlock
          key={line.id}
          line={line}
          onToggleCollapse={onToggleCollapse}
        />
      ))}
    </div>
  );
}
