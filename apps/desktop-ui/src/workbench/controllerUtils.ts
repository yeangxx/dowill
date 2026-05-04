import type { PendingAttachment, ThemeMode } from "../types";

export function attachmentFromPath(path: string): PendingAttachment {
  const normalized = path.replaceAll("\\", "/");
  const name = normalized.split("/").filter(Boolean).at(-1) ?? path;
  return { path, name };
}

export function isActiveRunError(error: unknown) {
  const message = error instanceof Error ? error.message : String(error);
  const lower = message.toLowerCase();
  return (
    lower.includes("active run") ||
    lower.includes("already has an active") ||
    lower.includes("already in progress")
  );
}

export function isNearScrollBottom(el: HTMLElement, threshold = 160) {
  return el.scrollHeight - el.scrollTop - el.clientHeight < threshold;
}

export async function syncNativeWindowTheme(theme: ThemeMode) {
  try {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().setTheme(theme);
  } catch {
    // Browser tests and unsupported shells do not expose Tauri window APIs.
  }
}
