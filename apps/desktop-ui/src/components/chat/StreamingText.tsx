import { useRef, useEffect, useMemo } from "react";
import ReactMarkdown from "react-markdown";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";
import { MermaidDiagram } from "./MermaidDiagram";
import { CodeBlock } from "./CodeBlock";
import type React from "react";

/** Minimal shape for reading props off a React-like element. */
interface ElementLike {
  type?: unknown;
  props: {
    className?: string;
    children?: React.ReactNode;
    [key: string]: unknown;
  };
}

interface StreamingTextProps {
  text: string;
}

/**
 * Renders streaming assistant text with live markdown rendering.
 *
 * The key insight is that we pass the raw streaming text directly to
 * ReactMarkdown.  This gives us real-time rendered markdown as tokens
 * arrive, rather than showing raw markdown source during streaming.
 *
 * For code blocks that are still being written (open fence but no close
 * fence yet), we strip the incomplete code block so ReactMarkdown doesn't
 * produce broken output.  The cursor signals "more is coming".
 */
export function StreamingText({ text }: StreamingTextProps) {
  const scrollAnchorRef = useRef<HTMLSpanElement>(null);

  // Keep the cursor visible by scrolling it into view as new text arrives.
  useEffect(() => {
    scrollAnchorRef.current?.scrollIntoView({ block: "nearest" });
  }, [text]);

  // Strip any trailing unclosed code fence so the markdown parser
  // doesn't choke on a half-written block.
  const renderable = useMemo(() => trimTrailingOpenFence(text), [text]);

  if (!text) return null;

  return (
    <div className="streaming-text-body markdown-message">
      <ReactMarkdown
        remarkPlugins={[remarkGfm, remarkBreaks]}
        components={{
          a: ({ href, children }) => (
            <a href={href} target="_blank" rel="noreferrer">
              {children}
            </a>
          ),
          pre: ({ children }) => {
            const codeElement = extractCodeChild(children);
            if (codeElement) {
              const { code, language } = codeElement;
              if (language === "mermaid" && looksComplete(code)) {
                return <MermaidDiagram code={code} />;
              }
              if (language !== "mermaid") {
                return (
                  <CodeBlock code={code} language={language || undefined} />
                );
              }
            }
            return <pre className="inline-code">{children}</pre>;
          },
          code: ({ className, children, ...rest }) => {
            const lang = className?.replace("language-", "") ?? "";
            const codeText = String(children).replace(/\n$/, "");
            // During streaming, a mermaid block might be incomplete.
            if (lang === "mermaid" && looksComplete(codeText)) {
              return <MermaidDiagram code={codeText} />;
            }
            if (!className) {
              return <code {...rest}>{children}</code>;
            }
            return <code className={className}>{children}</code>;
          },
        }}
      >
        {renderable}
      </ReactMarkdown>
      <span className="streaming-cursor" ref={scrollAnchorRef} />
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
 * If the text ends with an open code fence (``` without a matching close),
 * remove everything from the opening fence onward so the remaining text is
 * valid markdown.  This prevents ReactMarkdown from rendering a broken
 * code-block while the LLM is still writing it.
 */
function trimTrailingOpenFence(text: string): string {
  // Quick check: if there's no backtick fence at all, return as-is.
  if (!text.includes("```")) return text;

  // Count open/close fences. Each ``` on its own line is a fence boundary.
  // An even count means all fences are closed; odd means one is still open.
  const lines = text.split("\n");
  let fenceCount = 0;
  for (const line of lines) {
    if (line.startsWith("```")) {
      fenceCount++;
    }
  }

  if (fenceCount % 2 === 0) return text;

  // Find the last opening fence and trim from there.
  let lastOpenIdx = -1;
  for (let i = lines.length - 1; i >= 0; i--) {
    if (lines[i].startsWith("```")) {
      lastOpenIdx = i;
      break;
    }
  }

  if (lastOpenIdx <= 0) return text;

  return lines.slice(0, lastOpenIdx).join("\n");
}

/**
 * Quick heuristic: a mermaid diagram definition looks "complete enough" to
 * render if it contains at least one arrow/line keyword and doesn't end
 * mid-word.  This prevents rendering partial diagrams that would error out.
 */
function looksComplete(code: string): boolean {
  const trimmed = code.trim();
  if (trimmed.length < 20) return false;
  // Must contain at least one mermaid keyword
  const keywords = [
    "->>",
    "-->>",
    "->",
    "-->",
    "sequenceDiagram",
    "flowchart",
    "graph",
    "classDiagram",
    "erDiagram",
    "gantt",
    "pie",
  ];
  return keywords.some((kw) => trimmed.includes(kw));
}
