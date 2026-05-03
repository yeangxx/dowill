export interface ProjectRegistryEntry {
  path: string;
  updatedAt: string;
}

const projectRegistryStorageKey = "opend.projects";

/** Normalize a project path for consistent comparison.
 *
 *  Handles:
 *  - Windows UNC local prefix (\\?\) produced by std::fs::canonicalize
 *  - Windows UNC network prefix (\\?\UNC\)
 *  - Trailing slashes
 *  - Backslash to forward slash
 *  - Case-insensitive comparison
 */
export function normalizeProjectPath(path: string): string {
  return (
    path
      // Strip \\?\UNC\  \u2192 //server/share (network path)
      .replace(/^\\\\\?\\UNC\\/, "//")
      // Strip \\?\ prefix from local paths
      .replace(/^\\\\\?\\/, "")
      .replace(/[\\/]+$/, "")
      .replace(/\\/g, "/")
      .toLowerCase()
  );
}

/** Produce the canonical key used for registry lookups and deduplication. */
export function pathToRegistryKey(path: string): string {
  return normalizeProjectPath(path);
}

export function loadProjectRegistry(): ProjectRegistryEntry[] {
  if (typeof localStorage === "undefined") return [];
  try {
    const parsed = JSON.parse(
      localStorage.getItem(projectRegistryStorageKey) ?? "[]",
    ) as ProjectRegistryEntry[];
    if (!Array.isArray(parsed)) return [];
    // Clean UNC prefixes and deduplicate by normalized path,
    // keeping the first occurrence of each unique path.
    const seen = new Set<string>();
    const cleaned = parsed
      .filter((item) => typeof item?.path === "string" && item.path.length > 0)
      .map(
        (item) =>
          ({
            ...item,
            path: cleanDisplayPath(item.path),
          }) as ProjectRegistryEntry,
      );
    return cleaned.filter((item) => {
      const key = normalizeProjectPath(item.path);
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    });
  } catch {
    return [];
  }
}

/** Strip the Windows UNC literal prefix from a path so it looks
 *  like a normal path the user would recognise and type.
 *  Handles:
 *  - \\\\?\\C:\\foo  \u2192 C:/foo  (local path)
 *  - \\\\?\\UNC\\server\\share \u2192 //server/share (network path)
 *  Also normalises backslashes to forward slashes. */
export function cleanDisplayPath(path: string): string {
  let cleaned = path
    .replace(/^\\\\\?\\UNC\\/, "//")
    .replace(/^\\\\\?\\/, "")
    .replace(/\\/g, "/");
  return cleaned;
}

export function persistProjectRegistry(projects: ProjectRegistryEntry[]) {
  localStorage.setItem(
    projectRegistryStorageKey,
    JSON.stringify(projects.slice(0, 12)),
  );
}
