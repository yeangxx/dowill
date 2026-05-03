export function StreamingText({ text }: { text: string }) {
  const lines = text.split("\n");
  return (
    <>
      {lines.map((line, i) => {
        if (line.startsWith("```") && i < lines.length - 1) {
          const endIdx = lines.findIndex(
            (l, j) => j > i && l.startsWith("```"),
          );
          if (endIdx > i) {
            const code = lines.slice(i + 1, endIdx).join("\n");
            return (
              <pre
                key={i}
                className="json"
                style={{
                  margin: "8px 0",
                  whiteSpace: "pre-wrap",
                  fontSize: 13,
                }}
              >
                {code}
              </pre>
            );
          }
        }
        if (line.startsWith("```")) return null;
        return (
          <span key={i}>
            {line}
            {i < lines.length - 1 && "\n"}
          </span>
        );
      })}
      <span className="streaming-cursor" />
    </>
  );
}
