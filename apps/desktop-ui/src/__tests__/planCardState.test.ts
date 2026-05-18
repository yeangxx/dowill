import { describe, expect, it } from "vitest";
import { planCardCanSubmitClarification } from "../planCardState";
import type { PlanCardView } from "../types";

function clarificationCard(
  overrides: Partial<PlanCardView> = {},
): PlanCardView {
  return {
    key: "run-1",
    sessionId: "session-1",
    runId: "run-1",
    planId: "plan-1",
    revision: 1,
    goal: "Create the document",
    status: "running",
    approvalRequired: false,
    clarification: {
      id: "clarify-1",
      question: "Confirm details",
      items: [],
    },
    steps: [],
    actionable: true,
    actionRef: {
      sessionId: "session-1",
      runId: "run-1",
      planId: "plan-1",
      revision: 1,
      clarificationId: "clarify-1",
    },
    ...overrides,
  };
}

describe("planCardCanSubmitClarification", () => {
  it("allows stable non-terminal clarification cards even when projected status is running", () => {
    expect(planCardCanSubmitClarification(clarificationCard())).toBe(true);
    expect(
      planCardCanSubmitClarification(
        clarificationCard({
          actionRef: {
            sessionId: "session-1",
            runId: "run-1",
            planId: "plan-1",
            revision: 1,
          },
        }),
      ),
    ).toBe(true);
  });

  it("rejects terminal or identity-incomplete clarification cards", () => {
    expect(
      planCardCanSubmitClarification(
        clarificationCard({ status: "cancelled" }),
      ),
    ).toBe(false);
    expect(
      planCardCanSubmitClarification(
        clarificationCard({ actionRef: undefined }),
      ),
    ).toBe(false);
  });
});
