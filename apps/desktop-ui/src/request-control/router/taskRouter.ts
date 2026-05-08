import { DecisionEngine } from "../decision/decisionEngine";
import { RequestAnalyzer } from "../analyzer/requestAnalyzer";
import { CodeEditFlow } from "../flows/codeEditFlow";
import { ClarificationFlow } from "../flows/clarificationFlow";
import { DiscussionFlow } from "../flows/discussionFlow";
import { DynamicToolCreationFlow } from "../flows/dynamicToolCreationFlow";
import { ExistingCapabilityFlow } from "../flows/existingCapabilityFlow";
import type { FlowContract } from "../flows/contracts";
import type { SystemPolicy } from "../policies/systemPolicy";
import {
  type DecisionResult,
  type FlowKind,
  type RequestAnalysisResult,
  type RequestContext,
  type RoutedTask,
  requestContextSchema,
  routedTaskSchema,
} from "../types/schemas";
import {
  createTraceId,
  MemoryRequestControlLogger,
  type RequestControlLogger,
} from "../observability/logger";

export interface RequestControlPlaneOptions {
  analyzer?: RequestAnalyzer;
  decisionEngine?: DecisionEngine;
  flows?: FlowContract[];
  logger?: RequestControlLogger;
  traceIdFactory?: () => string;
}

export interface ProcessRequestInput {
  userRequest: string;
  context?: Partial<RequestContext>;
  policy?: Partial<SystemPolicy>;
}

export interface ProcessRequestOutput {
  analysis: RequestAnalysisResult;
  decision: DecisionResult;
  routedTask: RoutedTask;
}

export class TaskRouter {
  private readonly analyzer: RequestAnalyzer;
  private readonly decisionEngine: DecisionEngine;
  private readonly flows: Map<FlowKind, FlowContract>;
  private readonly logger: RequestControlLogger;
  private readonly traceIdFactory: () => string;

  constructor(options: RequestControlPlaneOptions = {}) {
    this.analyzer = options.analyzer ?? new RequestAnalyzer();
    this.decisionEngine = options.decisionEngine ?? new DecisionEngine();
    this.flows = new Map(
      (options.flows ?? [
        new CodeEditFlow(),
        new ExistingCapabilityFlow(),
        new DiscussionFlow(),
        new ClarificationFlow(),
        new DynamicToolCreationFlow(),
      ]).map((flow) => [flow.kind, flow]),
    );
    this.logger = options.logger ?? new MemoryRequestControlLogger();
    this.traceIdFactory = options.traceIdFactory ?? createTraceId;
  }

  process(input: ProcessRequestInput): ProcessRequestOutput {
    const context = requestContextSchema.parse(input.context ?? {});
    const traceId = this.traceIdFactory();

    const analysis = this.analyzer.analyze(input.userRequest, context);
    this.logger.log({
      kind: "analysis",
      message: "Request analysis completed.",
      details: {
        traceId,
        primaryIntent: analysis.primaryIntent,
        confidence: analysis.confidence,
        readiness: analysis.executionReadiness.status,
        capability: analysis.capabilitySufficiency.status,
      },
    });

    const decision = this.decisionEngine.decide(analysis, context, input.policy);
    this.logger.log({
      kind: "decision",
      message: "Request flow decision completed.",
      details: {
        traceId,
        selectedFlow: decision.selectedFlow,
        confidence: decision.confidence,
        scores: decision.audit.scores,
        vetoes: decision.audit.vetoes,
      },
    });

    const flow = this.flows.get(decision.selectedFlow);
    if (!flow) {
      throw new Error(`No flow registered for ${decision.selectedFlow}.`);
    }

    const plan = flow.buildPlan(analysis, decision, context);
    const routedTask = routedTaskSchema.parse({
      flow: decision.selectedFlow,
      analysis,
      decision,
      plan,
      observability: {
        traceId,
        logs: [
          ...analysis.reasoningSummary.map((line) => `analysis:${line}`),
          ...decision.audit.selectedReasons.map((line) => `decision:${line}`),
          ...decision.audit.rejectedAlternatives.map(
            (item) => `rejected:${item.flow}:${item.reasons.join(" | ")}`,
          ),
        ],
      },
    });

    this.logger.log({
      kind: "routing",
      message: "Request routed to flow.",
      details: {
        traceId,
        flow: routedTask.flow,
        planTitle: routedTask.plan.title,
      },
    });

    return { analysis, decision, routedTask };
  }
}

export function createRequestControlPlane(
  options: RequestControlPlaneOptions = {},
): TaskRouter {
  return new TaskRouter(options);
}

