import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { StatusIndicator } from "../components/chat/StatusIndicator";
import { persistLocale } from "../i18n";
import type { UserActivityItem, UserActivityView } from "../types";

function item(type: string, kind: UserActivityItem["kind"], detail: string): UserActivityItem {
  return {
    id: type,
    type,
    kind,
    title: "DoWill is working...",
    detail,
  };
}

function view(items: UserActivityItem[], current = items.at(-1)): UserActivityView {
  return {
    current: {
      title: current?.title ?? "DoWill is working...",
      detail: current?.detail ?? "",
      status: current?.status ?? "running",
    },
    milestones: items,
    operations: items,
    operationSummary: items.map((next) => next.detail).filter(Boolean).join(" · "),
    metrics: {
      inspectedCount: 0,
      projectInspectCount: 0,
      fileReadCount: 0,
      codeSearchCount: 0,
      webSearchCount: 0,
      webPageCount: 0,
      toolCount: 0,
      commandCount: 0,
      operationCount: items.length,
      changedFileCount: 0,
      verificationCount: 0,
      permissionCount: 0,
    },
    status: current?.status ?? "running",
    debugCount: items.length,
  };
}

describe("StatusIndicator", () => {
  beforeEach(() => {
    localStorage.clear();
    persistLocale("en-US");
  });

  it("keeps model-only runs visible after the response completes", () => {
    render(
      <StatusIndicator
        activityView={view([
          item("run_started", "progress", "simple request"),
          item("done", "complete", "final answer"),
        ])}
      />,
    );

    expect(screen.getByText("Task progress")).toBeInTheDocument();
    expect(screen.getByText(/final answer/)).toBeInTheDocument();
  });

  it("does not render raw technical output in the user progress card", () => {
    render(
      <StatusIndicator
        activityView={view([
          item("engine_call_finished", "progress", ""),
        ])}
      />,
    );

    expect(screen.queryByText(/stdout|stderr|raw output/i)).not.toBeInTheDocument();
  });

  it("summarizes the precise current state in the collapsed row", () => {
    render(
      <StatusIndicator
        activityView={view(
          [item("activity-inspected", "progress", "57 actions")],
          {
            ...item("engine_call_started", "progress", "57 actions"),
            title: "Inspecting project",
            status: "running",
          },
        )}
      />,
    );

    expect(screen.getByText("Task progress")).toBeInTheDocument();
    expect(screen.getByText(/Inspecting project - 57 actions/)).toBeInTheDocument();
  });

  it("shows user-level operations in the expanded timeline", () => {
    render(
      <StatusIndicator
        activityView={view(
          [
            {
              ...item("cmd-1", "command", "npm run test"),
              title: "Command completed",
              status: "passed",
            },
            {
              ...item("file-1", "file", "src/App.tsx"),
              title: "Files changed",
              status: "done",
            },
          ],
          {
            ...item("cmd-running", "command", "npm run build"),
            title: "Running command",
            status: "running",
          },
        )}
        pending
      />,
    );

    expect(screen.getByText(/Running command - npm run build/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /Task progress/ }));
    expect(screen.getByText("npm run test")).toBeInTheDocument();
    expect(screen.getByText("src/App.tsx")).toBeInTheDocument();
  });
});
