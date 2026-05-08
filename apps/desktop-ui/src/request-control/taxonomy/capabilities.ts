import type { CapabilityDescriptor } from "../types/schemas";

export const DEFAULT_CAPABILITIES: CapabilityDescriptor[] = [
  {
    id: "workspace.file_read",
    name: "Read workspace files",
    kind: "file_system",
    inputKinds: ["file", "code", "document", "data"],
    actions: ["read", "search", "extract"],
    tags: ["workspace", "read"],
    reusable: true,
  },
  {
    id: "workspace.code_edit",
    name: "Edit workspace code",
    kind: "code_edit",
    inputKinds: ["code", "file", "module", "function", "selection", "project"],
    actions: ["edit", "fix", "refactor", "create", "configure"],
    tags: ["workspace", "mutation"],
    reusable: true,
  },
  {
    id: "workspace.command",
    name: "Run project commands",
    kind: "shell",
    inputKinds: ["command", "project"],
    actions: ["run", "test"],
    tags: ["workspace", "verification"],
    reusable: true,
  },
  {
    id: "web.fetch",
    name: "Read and search web resources",
    kind: "web",
    inputKinds: ["webpage"],
    actions: ["read", "search", "extract", "summarize"],
    tags: ["web", "search"],
    reusable: true,
  },
  {
    id: "document.reader",
    name: "Read common local documents",
    kind: "document",
    inputKinds: ["document"],
    actions: ["read", "extract", "summarize"],
    tags: ["pdf", "docx", "markdown", "document"],
    reusable: true,
  },
  {
    id: "dynamic.tool_factory",
    name: "Generate validated local tools",
    kind: "tool_creation",
    inputKinds: ["data", "document", "webpage"],
    actions: ["generate_tool"],
    tags: ["dynamic-tools", "validation"],
    reusable: true,
  },
];

export function mergeCapabilities(
  provided: CapabilityDescriptor[],
): CapabilityDescriptor[] {
  const byId = new Map<string, CapabilityDescriptor>();
  for (const capability of DEFAULT_CAPABILITIES) {
    byId.set(capability.id, capability);
  }
  for (const capability of provided) {
    byId.set(capability.id, capability);
  }
  return Array.from(byId.values());
}

