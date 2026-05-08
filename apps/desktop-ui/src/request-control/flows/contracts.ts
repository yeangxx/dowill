import type {
  DecisionResult,
  FlowExecutionStep,
  RequestAnalysisResult,
  RequestContext,
} from "../types/schemas";

export interface FlowPlan {
  title: string;
  objective: string;
  steps: FlowExecutionStep[];
  handoff: string;
}

export interface FlowContract {
  readonly kind: DecisionResult["selectedFlow"];
  buildPlan(
    analysis: RequestAnalysisResult,
    decision: DecisionResult,
    context: RequestContext,
  ): FlowPlan;
}

