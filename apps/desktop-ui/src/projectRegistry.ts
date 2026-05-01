export interface ProjectRegistryEntry {
  path: string;
  updatedAt: string;
}

const projectRegistryStorageKey = "opend.projects";

export function loadProjectRegistry(): ProjectRegistryEntry[] {
  if (typeof localStorage === "undefined") return [];
  try {
    const parsed = JSON.parse(
      localStorage.getItem(projectRegistryStorageKey) ?? "[]",
    ) as ProjectRegistryEntry[];
    return Array.isArray(parsed)
      ? parsed
          .filter(
            (item) => typeof item?.path === "string" && item.path.length > 0,
          )
          .slice(0, 12)
      : [];
  } catch {
    return [];
  }
}

export function persistProjectRegistry(projects: ProjectRegistryEntry[]) {
  localStorage.setItem(
    projectRegistryStorageKey,
    JSON.stringify(projects.slice(0, 12)),
  );
}

