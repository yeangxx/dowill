export function statusColorClass(code: string): string {
  if (code === "A" || code === "?") return "gs-added";
  if (code === "D") return "gs-deleted";
  return "gs-modified";
}
