import { useEffect, useRef, useState, useId } from "react";

interface MermaidDiagramProps {
  code: string;
}

/**
 * Renders a Mermaid diagram from raw diagram code.
 * Uses a stable per-instance ID so re-renders don't generate new IDs.
 * Falls back to a plain <pre> if rendering fails.
 */
export function MermaidDiagram({ code }: MermaidDiagramProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const instanceId = useId().replace(/:/g, "_");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;

    async function render() {
      if (!containerRef.current) return;
      try {
        const mermaid = await import("mermaid");
        mermaid.default.initialize({
          startOnLoad: false,
          theme: document.documentElement.dataset.theme === "light" ? "default" : "dark",
          securityLevel: "loose",
          fontFamily: "inherit",
        });

        const { svg } = await mermaid.default.render(
          `mermaid-${instanceId}`,
          code.trim(),
        );
        if (!cancelled && containerRef.current) {
          containerRef.current.innerHTML = svg;
          setError(null);
        }
      } catch (err) {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : String(err));
        }
      }
    }

    render();
    return () => {
      cancelled = true;
    };
  }, [code, instanceId]);

  if (error) {
    return (
      <pre className="inline-code mermaid-error">
        <code>{code}</code>
        <span className="mermaid-error-note">Mermaid render failed: {error}</span>
      </pre>
    );
  }

  return <div ref={containerRef} className="mermaid-diagram" />;
}
