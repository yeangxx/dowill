/** Detect the format of output text */
export function detectFormat(
  text: string,
): "json" | "csv" | "table" | "diff" | "plain" {
  const trimmed = text.trim();

  // JSON
  if (
    (trimmed.startsWith("{") && trimmed.endsWith("}")) ||
    (trimmed.startsWith("[") && trimmed.endsWith("]"))
  ) {
    try {
      JSON.parse(trimmed);
      return "json";
    } catch {
      // not valid JSON
    }
  }

  // Diff
  if (
    trimmed.startsWith("diff --git") ||
    trimmed.startsWith("---") ||
    /^@@\s/.test(trimmed.split("\n")[0] || "")
  ) {
    return "diff";
  }

  // CSV: at least 2 lines with consistent comma-separated fields
  const lines = trimmed.split("\n").filter((l) => l.trim());
  if (lines.length >= 2) {
    const firstCols = lines[0].split(",").length;
    const secondCols = lines[1].split(",").length;
    if (firstCols >= 2 && firstCols === secondCols) {
      // Check most lines have same column count
      const consistent = lines
        .slice(0, 5)
        .every((l) => l.split(",").length === firstCols);
      if (consistent) return "csv";
    }
  }

  // Table (aligned columns with spacing)
  if (lines.length >= 2 && /\s{2,}/.test(lines[0])) {
    return "table";
  }

  return "plain";
}

/** Format JSON with indentation */
export function formatJson(text: string): string {
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}

/** Format CSV as an aligned table */
export function formatCsv(text: string): string {
  const lines = text.split("\n").filter((l) => l.trim());
  if (lines.length === 0) return text;

  const rows = lines.map((l) => l.split(",").map((c) => c.trim()));
  const colWidths = rows[0].map((_, colIdx) =>
    Math.max(...rows.map((r) => (r[colIdx] || "").length)),
  );

  return rows
    .map((row, rowIdx) => {
      const line = row
        .map((cell, i) => cell.padEnd(colWidths[i] || 0))
        .join("  ");
      // Add separator after header
      if (rowIdx === 0) {
        const sep = colWidths.map((w) => "─".repeat(w)).join("──");
        return line + "\n" + sep;
      }
      return line;
    })
    .join("\n");
}

/** Highlight error/warning lines in output */
export function highlightLine(
  text: string,
): Array<{ start: number; end: number; kind: "error" | "warning" | "info" }> {
  const highlights: Array<{
    start: number;
    end: number;
    kind: "error" | "warning" | "info";
  }> = [];

  const lines = text.split("\n");
  let offset = 0;
  for (const line of lines) {
    const lineEnd = offset + line.length;
    const lower = line.toLowerCase();

    if (
      lower.includes("error") ||
      lower.includes("fatal") ||
      lower.includes("failed") ||
      lower.includes("panic")
    ) {
      highlights.push({ start: offset, end: lineEnd, kind: "error" });
    } else if (
      lower.includes("warning") ||
      lower.includes("warn") ||
      lower.includes("deprecated")
    ) {
      highlights.push({ start: offset, end: lineEnd, kind: "warning" });
    } else if (lower.includes("note:") || lower.includes("info:")) {
      highlights.push({ start: offset, end: lineEnd, kind: "info" });
    }

    offset = lineEnd + 1; // +1 for the \n
  }

  return highlights;
}

/** Check if text looks like natural language (not a shell command) */
export function isNaturalLanguage(input: string): boolean {
  if (/[\u4e00-\u9fff]/.test(input)) return true;
  if (
    /^[a-zA-Z]/.test(input) &&
    input.split(/\s+/).length > 3 &&
    !/[|;&$`>]/.test(input)
  ) {
    return true;
  }
  return false;
}

/** Count lines in text */
export function lineCount(text: string): number {
  return text.split("\n").length;
}
