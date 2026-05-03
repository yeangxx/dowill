import ReactMarkdown from "react-markdown";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";
import { MermaidDiagram } from "./MermaidDiagram";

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
          pre: ({ children }) => <pre className="inline-code">{children}</pre>,
          code: ({ className, children, ...rest }) => {
            const lang = className?.replace("language-", "") ?? "";
            const codeText = String(children).replace(/\n$/, "");
            if (lang === "mermaid") {
              return <MermaidDiagram code={codeText} />;
            }
            // Inline code (no language) falls through to default <code>
            if (!className) {
              return <code {...rest}>{children}</code>;
            }
            return <code className={className}>{children}</code>;
          },
        }}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
}
