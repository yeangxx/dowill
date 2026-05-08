export type RequestControlLogKind = "analysis" | "decision" | "routing";

export interface RequestControlLogEntry {
  kind: RequestControlLogKind;
  message: string;
  details?: Record<string, unknown>;
}

export interface RequestControlLogger {
  log(entry: RequestControlLogEntry): void;
}

export class MemoryRequestControlLogger implements RequestControlLogger {
  private readonly entries: RequestControlLogEntry[] = [];

  log(entry: RequestControlLogEntry): void {
    this.entries.push(entry);
  }

  snapshot(): RequestControlLogEntry[] {
    return [...this.entries];
  }

  lines(): string[] {
    return this.entries.map((entry) => {
      const suffix = entry.details ? ` ${JSON.stringify(entry.details)}` : "";
      return `[${entry.kind}] ${entry.message}${suffix}`;
    });
  }
}

export function createTraceId(prefix = "rcp"): string {
  const random =
    typeof crypto !== "undefined" && "randomUUID" in crypto
      ? crypto.randomUUID()
      : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
  return `${prefix}_${random}`;
}

