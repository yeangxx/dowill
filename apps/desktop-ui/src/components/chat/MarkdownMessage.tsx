import type React from "react";
import ReactMarkdown from "react-markdown";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";
import { MermaidDiagram } from "./MermaidDiagram";
import { CodeBlock } from "./CodeBlock";
import { TableCard } from "./TableCard";

/** Minimal shape for reading props off a React-like element. */
interface ElementLike {
  type?: unknown;
  props: {
    className?: string;
    children?: React.ReactNode;
    [key: string]: unknown;
  };
}

export function MarkdownMessage({ text }: { text: string }) {
  if (!text) return null;
  return (
    <div className="markdown-message">
      <ReactMarkdown
        remarkPlugins={[remarkGfm, remarkBreaks]}
        components={{
          a: ({ href, children }) => (
            <a href={href} target="_blank" rel="noreferrer">
              {children}
            </a>
          ),
          pre: ({ children }) => {
            // Extract code content from children
            const codeElement = extractCodeChild(children);
            if (codeElement) {
              const { code, language } = codeElement;
              if (language === "mermaid") {
                return <MermaidDiagram code={code} />;
              }
              return <CodeBlock code={code} language={language || undefined} />;
            }
            // Fallback: render as simple pre
            return <pre className="inline-code">{children}</pre>;
          },
          code: ({ className, children, node, ...rest }) => {
            const lang = className?.replace("language-", "") ?? "";
            const codeText = String(children).replace(/\n$/, "");
            // If inside a <pre>, the pre handler above takes care of it.
            // This branch handles inline code only.
            if (!className) {
              return <code {...rest}>{children}</code>;
            }
            // Standalone code block not wrapped in <pre> (shouldn't happen
            // with standard markdown, but handle gracefully)
            return <code className={className}>{children}</code>;
          },
          table: ({ children }) => {
            const rows = extractTableRows(children);
            if (rows.length > 0) {
              return <TableCard rows={rows} />;
            }
            return <table>{children}</table>;
          },
        }}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
}

/**
 * Extract the code string and language from a <pre><code> children tree.
 */
function extractCodeChild(
  children: React.ReactNode,
): { code: string; language: string } | null {
  if (!children) return null;

  const childArray = Array.isArray(children) ? children : [children];
  for (const child of childArray) {
    if (typeof child === "object" && child !== null && "props" in child) {
      const el = child as ElementLike;
      const className: string = el.props?.className ?? "";
      const lang = className.replace("language-", "");
      const codeText = String(el.props?.children ?? "").replace(/\n$/, "");
      if (codeText) {
        return { code: codeText, language: lang };
      }
    }
  }
  return null;
}

/**
 * Extract text content from React table children into a string[][] structure.
 */
function extractTableRows(children: React.ReactNode): string[][] {
  const rows: string[][] = [];

  function walk(node: React.ReactNode) {
    if (Array.isArray(node)) {
      node.forEach(walk);
      return;
    }
    if (typeof node === "object" && node !== null && "props" in node) {
      const el = node as ElementLike;
      const type = typeof el.type === "string" ? el.type : "";

      if (type === "tr") {
        const cells: string[] = [];
        walkCells(el.props.children, cells);
        if (cells.length > 0) rows.push(cells);
        return;
      }

      if (type === "thead" || type === "tbody" || type === "tfoot") {
        walk(el.props.children);
        return;
      }
    }
  }

  function walkCells(node: React.ReactNode, cells: string[]) {
    if (Array.isArray(node)) {
      node.forEach((n) => walkCells(n, cells));
      return;
    }
    if (typeof node === "object" && node !== null && "props" in node) {
      const el = node as ElementLike;
      const type = typeof el.type === "string" ? el.type : "";
      if (type === "td" || type === "th") {
        cells.push(extractText(el.props.children));
        return;
      }
      walkCells(el.props.children, cells);
    }
  }

  function extractText(node: React.ReactNode): string {
    if (typeof node === "string") return node;
    if (typeof node === "number") return String(node);
    if (Array.isArray(node)) return node.map(extractText).join("");
    if (typeof node === "object" && node !== null && "props" in node) {
      return extractText((node as ElementLike).props.children);
    }
    return "";
  }

  walk(children);
  return rows;
}
