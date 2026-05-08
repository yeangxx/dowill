import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { StatusIndicator } from "../components/chat/StatusIndicator";
import type { RunTimelineItem } from "../types";

function item(type: string, kind: RunTimelineItem["kind"], detail: string): RunTimelineItem {
  return {
    id: type,
    type,
    kind,
    title: "DoWill is working...",
    detail,
    payload: {},
  };
}

describe("StatusIndicator", () => {
  it("keeps model-only runs visible after the response completes", () => {
    render(
      <StatusIndicator
        timelineItems={[
          item("run_started", "runtime", "simple request"),
          item("usage_updated", "model", "tokens used"),
          item("done", "model", "final answer"),
        ]}
      />,
    );

    expect(screen.getByText("Activity timeline")).toBeInTheDocument();
    expect(screen.getByText(/final answer/)).toBeInTheDocument();
  });
});
