import { useState } from "react";
import { Copy, Check, Download, ChevronDown, ChevronUp } from "lucide-react";
import { Button, IconButton } from "../ui";

interface CodeBlockProps {
  code: string;
  language?: string;
  filename?: string;
  collapsibleThreshold?: number;
}

const LANG_TO_EXT: Record<string, string> = {
  python: "py",
  javascript: "js",
  typescript: "ts",
  bash: "sh",
  sql: "sql",
  rust: "rs",
  go: "go",
  json: "json",
  html: "html",
  css: "css",
  yaml: "yml",
  toml: "toml",
};

function getDownloadFilename(language?: string, filename?: string): string {
  if (filename) return filename;
  if (language && language in LANG_TO_EXT) return `code.${LANG_TO_EXT[language]}`;
  return "code.txt";
}

export function CodeBlock({
  code,
  language,
  filename,
  collapsibleThreshold = 40,
}: CodeBlockProps) {
  const [copied, setCopied] = useState(false);
  const [expanded, setExpanded] = useState(false);

  const lines = code.split("\n");
  const lineCount = lines.length;
  const isCollapsible = lineCount > collapsibleThreshold;
  const displayedCode = isCollapsible && !expanded
    ? lines.slice(0, collapsibleThreshold).join("\n")
    : code;

  const handleCopy = () => {
    navigator.clipboard.writeText(code).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    });
  };

  const handleDownload = () => {
    const blob = new Blob([code], { type: "text/plain;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = getDownloadFilename(language, filename);
    document.body.appendChild(anchor);
    anchor.click();
    document.body.removeChild(anchor);
    URL.revokeObjectURL(url);
  };

  const codeClassName = language ? `language-${language}` : undefined;

  return (
    <div className="codeblock-card">
      <div className="codeblock-header">
        <span className="codeblock-filename">{filename ?? "Code"}</span>
        {language && (
          <span className="codeblock-lang">{language.toUpperCase()}</span>
        )}
        <div className="codeblock-actions">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="codeblock-action-btn"
            onClick={handleCopy}
            title={copied ? "Copied!" : "Copy"}
          >
            {copied ? <Check size={14} /> : <Copy size={14} />}
            {copied ? "Copied!" : "Copy"}
          </Button>
          <IconButton
            type="button"
            size="sm"
            className="codeblock-action-btn"
            onClick={handleDownload}
            title="Download"
          >
            <Download size={14} />
          </IconButton>
        </div>
      </div>
      <div className={`codeblock-body${isCollapsible && !expanded ? " codeblock-collapsed" : ""}`}>
        <pre className="inline-code">
          <code className={codeClassName}>{displayedCode}</code>
        </pre>
        {isCollapsible && !expanded && (
          <div className="codeblock-expand-overlay" />
        )}
      </div>
      {isCollapsible && (
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="codeblock-expand-btn"
          onClick={() => setExpanded((prev) => !prev)}
        >
          {expanded ? (
            <>
              <ChevronUp size={14} />
              Collapse
            </>
          ) : (
            <>
              <ChevronDown size={14} />
              Expand ({lineCount} lines)
            </>
          )}
        </Button>
      )}
    </div>
  );
}
