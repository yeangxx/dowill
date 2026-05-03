interface StreamingTextProps {
  text: string;
}

/**
 * Renders streaming assistant text during active generation.
 * Intentionally simple — no code-block parsing — because:
 * 1. The text is temporary; the final ChatMessage renders full markdown.
 * 2. Parsing code fences mid-stream causes span→pre DOM remounts (visual flash).
 */
export function StreamingText({ text }: StreamingTextProps) {
  if (!text) return null;
  return (
    <div className="streaming-text-body">
      {text}
      <span className="streaming-cursor" />
    </div>
  );
}
