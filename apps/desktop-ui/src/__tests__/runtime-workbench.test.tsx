import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { EngineSurfacePanel, RuntimeInspector } from "../features/runtime-workbench";
import type { RunTraceView } from "../features/chat-runtime";
import { persistLocale } from "../i18n";
import type { RuntimeSurface } from "../types";

function runtimeSurface(): RuntimeSurface {
  return {
    capability_summary: {
      capabilities_enabled: false,
      runtime_mode: "observe",
      configured_root: undefined,
      loaded_capability_count: 0,
      active_candidate_count: 0,
      approval_required: true,
      sandboxed: true,
      synthesizer_guard_enabled: true,
      raw_logs_visible: false,
      raw_tool_arguments_visible: false,
      diagnostics: [],
    },
    engines: [
      {
        id: "file",
        kind: "file",
        display_name: "File Engine",
        version: "0.1.0",
        capabilities: ["file.read"],
        permission_profile: ["read"],
        side_effects: ["read"],
        health: "healthy",
      },
      {
        id: "command",
        kind: "command",
        display_name: "Command Engine",
        version: "0.1.0",
        capabilities: ["command.execute"],
        permission_profile: ["execute"],
        side_effects: ["execute"],
        health: "healthy",
      },
    ],
    tools: [
      {
        name: "read_file",
        description: "Read a file.",
        output_schema: { type: "object" },
        permission_level: "read",
        visibility: "user",
        side_effects: ["read"],
        capability_tags: ["project.read"],
        owner: "file",
        owner_kind: "file",
        owner_display_name: "File Engine",
      },
      {
        name: "run_command",
        description: "Run a command.",
        output_schema: { type: "object" },
        permission_level: "execute",
        visibility: "user",
        side_effects: ["execute"],
        capability_tags: ["command.execute"],
        owner: "command",
        owner_kind: "command",
        owner_display_name: "Command Engine",
      },
    ],
    conflicts: [],
    internal_actions: [
      {
        name: "data.refine",
        owner: "data",
        owner_kind: "data",
        owner_display_name: "Data Engine",
      },
    ],
  };
}

function runTrace(): RunTraceView {
  return {
    runId: "run-1",
    active: true,
    retained: false,
    summary: {
      title: "Inspect project",
      detail: "Reading README.md",
      status: "running",
      count: 2,
    },
    steps: [
      {
        id: "step-read",
        runId: "run-1",
        kind: "read",
        status: "done",
        title: "read_file",
        target: "README.md",
        detail: "File Engine",
        eventIds: ["event-1"],
        canAct: false,
        actions: [],
      },
    ],
    permissions: [
      {
        id: "permission-1",
        runId: "run-1",
        kind: "permission",
        status: "blocked",
        title: "Waiting for permission",
        target: "run_command",
        detail: "execute",
        eventIds: ["event-2"],
        permissionRequestId: "perm-1",
        canAct: true,
        actions: [],
      },
    ],
    debugEvents: [],
  };
}

describe("runtime workbench", () => {
  beforeEach(() => {
    persistLocale("en-US");
  });

  it("shows engine ownership and permission badges", () => {
    render(<EngineSurfacePanel surface={runtimeSurface()} trace={runTrace()} />);

    expect(screen.getAllByText("File Engine").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Command Engine").length).toBeGreaterThan(0);
    expect(screen.getByText("read_file")).toBeInTheDocument();
    expect(screen.getByText("run_command")).toBeInTheDocument();
    expect(screen.getAllByText("execute").length).toBeGreaterThan(0);
  });

  it("keeps run trace actions available in the inspector", () => {
    const onPermissionAction = vi.fn();
    render(
      <RuntimeInspector
        activeTab="plan"
        onTabChange={() => {}}
        runTrace={runTrace()}
        streamingText="Preparing final answer"
        runInProgress
        runtimeSurface={runtimeSurface()}
        filesPanel={<div>Files panel</div>}
        changesPanel={<div>Changes panel</div>}
        terminalPanel={<div>Terminal panel</div>}
        onPermissionAction={onPermissionAction}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: /Approve trace step run_command/ }));
    expect(onPermissionAction).toHaveBeenCalledWith("perm-1", true, false);
  });

  it("switches inspector tabs without removing panel content contracts", () => {
    const onTabChange = vi.fn();
    render(
      <RuntimeInspector
        activeTab="engines"
        onTabChange={onTabChange}
        runTrace={runTrace()}
        streamingText=""
        runInProgress={false}
        runtimeSurface={runtimeSurface()}
        filesPanel={<div>Files panel</div>}
        changesPanel={<div>Changes panel</div>}
        terminalPanel={<div>Terminal panel</div>}
      />,
    );

    expect(screen.getAllByText("File Engine").length).toBeGreaterThan(0);
    fireEvent.click(screen.getByRole("button", { name: /Files/ }));
    expect(onTabChange).toHaveBeenCalledWith("files");
  });
});
