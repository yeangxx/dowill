import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { RunTraceInline } from "../features/chat-runtime/components/RunTraceInline";
import type { RunTraceView } from "../features/chat-runtime/domain/run-trace";
import { persistLocale, t } from "../i18n";

function blockedTrace(overrides: Partial<RunTraceView> = {}): RunTraceView {
  return {
    runId: "run-1",
    summary: {
      title: "Plan awaiting approval",
      detail: "",
      status: "blocked",
      count: 1,
    },
    steps: [],
    permissions: [],
    debugEvents: [],
    active: false,
    retained: true,
    ...overrides,
  };
}

describe("RunTraceInline", () => {
  it("does not label non-permission blocked summaries as permission approvals", () => {
    persistLocale("en-US");

    render(<RunTraceInline trace={blockedTrace()} />);

    expect(screen.getByText("Plan awaiting approval")).toBeTruthy();
    expect(screen.queryByText(/DoWill needs your approval/)).toBeNull();
  });

  it("keeps the permission approval prefix for real permission requests", () => {
    persistLocale("en-US");

    render(
      <RunTraceInline
        trace={blockedTrace({
          summary: {
            title: "Waiting for permission",
            detail: "src/main.rs",
            status: "blocked",
            count: 1,
          },
          permissions: [{
            id: "permission:perm-1",
            runId: "run-1",
            kind: "permission",
            status: "blocked",
            title: "Waiting for permission",
            target: "src/main.rs",
            detail: "",
            eventIds: ["event-1"],
            permissionRequestId: "perm-1",
            canAct: true,
            actions: [],
          }],
        })}
      />,
    );

    expect(screen.getByText(`${t("agentWaitingPermission")} - Waiting for permission`)).toBeTruthy();
  });
});
