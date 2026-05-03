import type { SessionSummary } from "./types";
import {
  normalizeProjectPath,
  cleanDisplayPath,
  pathToRegistryKey,
} from "./projectRegistry";

export { normalizeProjectPath, cleanDisplayPath, pathToRegistryKey };

const sessionTitleMaxLength = 42;

export function sessionTitle(session: SessionSummary) {
  const title = cleanSessionTitle(session.first_message);
  if (title) return title;
  return session.message_count > 0
    ? "Untitled conversation"
    : "New conversation";
}

function cleanSessionTitle(text?: string) {
  const title = (text ?? "")
    .replaceAll("\\u2022", " ")
    .replace(/```[\s\S]*?```/g, " ")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/^\s*[-*+>]+\s*/gm, "")
    .replace(/^#+\s*/gm, "")
    .replace(/\s+/g, " ")
    .trim();
  if (!title) return "";
  if (title.length <= sessionTitleMaxLength) return title;
  return `${title.slice(0, sessionTitleMaxLength - 1).trimEnd()}…`;
}

export function parentDirectory(path: string) {
  const normalized = path.replace(/\\/g, "/").replace(/\/+$/, "");
  if (!normalized || normalized === "." || normalized === "/") return undefined;
  const index = normalized.lastIndexOf("/");
  if (index <= 0) return ".";
  return normalized.slice(0, index);
}

export function shortPath(path?: string) {
  if (!path) return "<none>";
  const parts = path.replace(/\\/g, "/").split("/");
  return parts.slice(-2).join("/");
}

export function findSessionById(
  sessionsByPath: Record<string, SessionSummary[]>,
  id: string,
) {
  for (const sessions of Object.values(sessionsByPath)) {
    const session = sessions.find((item) => item.id === id);
    if (session) return session;
  }
  return undefined;
}
