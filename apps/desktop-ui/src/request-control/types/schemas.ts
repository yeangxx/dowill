import { z } from "zod";

export const intentKindSchema = z.enum([
  "code_edit",
  "existing_capability",
  "discussion",
  "clarification",
  "information_lookup",
  "artifact_read",
  "command_execution",
  "planning_design",
  "review",
  "dynamic_tool_creation",
  "unknown",
]);

export type IntentKind = z.infer<typeof intentKindSchema>;

export const flowKindSchema = z.enum([
  "code_edit",
  "existing_capability",
  "discussion",
  "clarification",
  "dynamic_tool_creation",
]);

export type FlowKind = z.infer<typeof flowKindSchema>;

export const artifactKindSchema = z.enum([
  "code",
  "file",
  "function",
  "module",
  "project",
  "webpage",
  "document",
  "data",
  "selection",
  "command",
  "unknown",
]);

export type ArtifactKind = z.infer<typeof artifactKindSchema>;

export const actionKindSchema = z.enum([
  "create",
  "edit",
  "fix",
  "refactor",
  "read",
  "search",
  "extract",
  "summarize",
  "run",
  "test",
  "review",
  "compare",
  "design",
  "delete",
  "configure",
  "generate_tool",
  "unknown",
]);

export type ActionKind = z.infer<typeof actionKindSchema>;

export const signalPolaritySchema = z.enum(["positive", "negative", "neutral"]);
export type SignalPolarity = z.infer<typeof signalPolaritySchema>;

export const signalSourceSchema = z.enum([
  "intent",
  "actionability",
  "artifact",
  "execution_preference",
  "capability",
  "ambiguity",
  "risk",
  "toolability",
  "context",
  "policy",
]);

export type SignalSource = z.infer<typeof signalSourceSchema>;

export const evidenceSignalSchema = z.object({
  id: z.string(),
  source: signalSourceSchema,
  label: z.string(),
  strength: z.number().min(0).max(1),
  polarity: signalPolaritySchema,
  weight: z.number(),
  contribution: z.number(),
  evidence: z.array(z.string()),
});

export type EvidenceSignal = z.infer<typeof evidenceSignalSchema>;

export const artifactTargetSchema = z.object({
  kind: artifactKindSchema,
  reference: z.string(),
  operation: actionKindSchema.optional(),
  confidence: z.number().min(0).max(1),
  evidenceSignalIds: z.array(z.string()),
});

export type ArtifactTarget = z.infer<typeof artifactTargetSchema>;

export const actionTargetSchema = z.object({
  action: actionKindSchema,
  object: z.string().optional(),
  confidence: z.number().min(0).max(1),
  evidenceSignalIds: z.array(z.string()),
});

export type ActionTarget = z.infer<typeof actionTargetSchema>;

export const userExpectationSchema = z.object({
  mode: z.enum([
    "direct_execution",
    "best_effort_execution",
    "discuss_first",
    "compare_options",
    "explain_only",
    "unknown",
  ]),
  confidence: z.number().min(0).max(1),
  evidenceSignalIds: z.array(z.string()),
});

export type UserExpectation = z.infer<typeof userExpectationSchema>;

export const capabilityDescriptorSchema = z.object({
  id: z.string(),
  name: z.string(),
  kind: z.enum([
    "code_edit",
    "file_system",
    "web",
    "document",
    "data",
    "shell",
    "tool_creation",
    "custom",
  ]),
  description: z.string().optional(),
  inputKinds: z.array(artifactKindSchema).default([]),
  actions: z.array(actionKindSchema).default([]),
  tags: z.array(z.string()).default([]),
  reusable: z.boolean().default(true),
});

export type CapabilityDescriptor = z.infer<typeof capabilityDescriptorSchema>;

export const backendTaskPreviewSchema = z.object({
  primaryGoal: z.enum(["modify", "understand", "answer", "extend"]),
  target: z.string().optional(),
  targetKind: z.string().optional(),
  constraints: z.array(z.string()).default([]),
  missingContext: z.array(z.string()).default([]),
  nextAction: z.string().optional(),
  allowDynamicTool: z.boolean().default(false),
  doneWhen: z.string().optional(),
  dynamicToolRegistered: z.boolean().default(false),
  dynamicToolEnabled: z.boolean().default(false),
  dynamicToolEligible: z.boolean().default(false),
  capabilityGap: z.boolean().default(false),
  needsWebResearch: z.boolean().default(false),
  needsSkillDraft: z.boolean().default(false),
  needsToolDraft: z.boolean().default(false),
  dynamicToolConfigDisabled: z.boolean().default(false),
  executionGraphTriggered: z.boolean().default(false),
  executionGraphReasons: z.array(z.string()).default([]),
  executionGraphStatus: z.string().optional(),
  executionGraphCurrentNode: z.string().optional(),
  executionGraphNodes: z.array(z.string()).default([]),
  executionGraphEvidenceCount: z.number().int().nonnegative().default(0),
  executionGraphDraftCount: z.number().int().nonnegative().default(0),
  executionGraphBlockerCount: z.number().int().nonnegative().default(0),
  codeStepRunnerTriggered: z.boolean().default(false),
  codeStepRunnerReasons: z.array(z.string()).default([]),
  codeStepRunnerStatus: z.string().optional(),
  codeStepRunnerCurrentStage: z.string().optional(),
  codeStepRunnerCompletedSteps: z.number().int().nonnegative().default(0),
  codeStepRunnerEvidenceCount: z.number().int().nonnegative().default(0),
  codeStepRunnerFileChangeCount: z.number().int().nonnegative().default(0),
  codeStepRunnerTestResultCount: z.number().int().nonnegative().default(0),
  codeStepRunnerContinuationsLeft: z.number().int().nonnegative().default(0),
  exposedTools: z.array(z.string()).default([]),
  hiddenDynamicTools: z.array(z.string()).default([]),
  unknowns: z.array(z.string()).default([]),
});

export type BackendTaskPreview = z.infer<typeof backendTaskPreviewSchema>;

export const requestContextSchema = z.object({
  projectOpen: z.boolean().default(false),
  projectPath: z.string().optional(),
  activeFilePath: z.string().optional(),
  openFilePaths: z.array(z.string()).default([]),
  hasSelection: z.boolean().default(false),
  selectionLanguage: z.string().optional(),
  isEditingSession: z.boolean().default(false),
  availableCapabilities: z.array(capabilityDescriptorSchema).default([]),
  existingTools: z.array(capabilityDescriptorSchema).default([]),
  recentUserGoals: z.array(z.string()).default([]),
  recentExecutionFailures: z.array(z.string()).default([]),
  dynamicToolCreation: z
    .object({
      enabled: z.boolean().default(true),
      allowTemporaryTools: z.boolean().default(true),
      allowPersistentTools: z.boolean().default(false),
      requireValidationBeforeLoad: z.boolean().default(true),
      maxCreationRisk: z.enum(["low", "medium", "high"]).default("medium"),
    })
    .default({}),
  backendPreview: backendTaskPreviewSchema.optional(),
});

export type RequestContext = z.infer<typeof requestContextSchema>;

export const executionReadinessSchema = z.object({
  status: z.enum(["ready", "best_effort", "needs_clarification", "blocked"]),
  score: z.number().min(0).max(1),
  missingInputs: z.array(z.string()),
  blockers: z.array(z.string()),
  bestEffortPossible: z.boolean(),
});

export type ExecutionReadiness = z.infer<typeof executionReadinessSchema>;

export const capabilitySufficiencySchema = z.object({
  status: z.enum(["sufficient", "partial", "insufficient", "unknown"]),
  score: z.number().min(0).max(1),
  requiredCapabilities: z.array(z.string()),
  matchedCapabilities: z.array(z.string()),
  missingCapabilities: z.array(z.string()),
  reasons: z.array(z.string()),
});

export type CapabilitySufficiency = z.infer<typeof capabilitySufficiencySchema>;

export const capabilityGapSchema = z.object({
  exists: z.boolean(),
  gapType: z.enum([
    "none",
    "parser",
    "extractor",
    "adapter",
    "automation",
    "integration",
    "context",
    "permission",
    "unknown",
  ]),
  description: z.string().optional(),
  missingCapability: z.string().optional(),
  repeatabilityScore: z.number().min(0).max(1),
  evidenceSignalIds: z.array(z.string()),
});

export type CapabilityGap = z.infer<typeof capabilityGapSchema>;

export const toolCreationSuitabilitySchema = z.object({
  score: z.number().min(0).max(1),
  expectedReusability: z.enum(["none", "low", "medium", "high"]),
  expectedLifetime: z.enum(["none", "one_time", "session", "project", "long_lived"]),
  reasons: z.array(z.string()),
  rejectionReasons: z.array(z.string()),
});

export type ToolCreationSuitability = z.infer<typeof toolCreationSuitabilitySchema>;

export const riskFlagSchema = z.object({
  kind: z.enum([
    "destructive_write",
    "public_api_change",
    "security",
    "secret_exposure",
    "external_side_effect",
    "high_cost",
    "irreversible",
    "unknown",
  ]),
  severity: z.enum(["low", "medium", "high"]),
  reason: z.string(),
  requiresConfirmation: z.boolean(),
});

export type RiskFlag = z.infer<typeof riskFlagSchema>;

export const taskCandidateSchema = z.object({
  intent: intentKindSchema,
  flow: flowKindSchema,
  confidence: z.number().min(0).max(1),
  rationale: z.string(),
  evidenceSignalIds: z.array(z.string()),
});

export type TaskCandidate = z.infer<typeof taskCandidateSchema>;

export const recommendedFlowCandidateSchema = z.object({
  flow: flowKindSchema,
  score: z.number().min(0).max(1),
  reasons: z.array(z.string()),
  blockers: z.array(z.string()),
});

export type RecommendedFlowCandidate = z.infer<
  typeof recommendedFlowCandidateSchema
>;

export const requestAnalysisResultSchema = z.object({
  normalizedUserRequest: z.string(),
  primaryIntent: intentKindSchema,
  secondaryIntents: z.array(intentKindSchema),
  taskCandidates: z.array(taskCandidateSchema),
  executionReadiness: executionReadinessSchema,
  artifactTargets: z.array(artifactTargetSchema),
  actionTargets: z.array(actionTargetSchema),
  userExpectation: userExpectationSchema,
  ambiguityScore: z.number().min(0).max(1),
  capabilitySufficiency: capabilitySufficiencySchema,
  capabilityGap: capabilityGapSchema,
  reuseLikelihood: z.number().min(0).max(1),
  toolCreationSuitability: toolCreationSuitabilitySchema,
  riskFlags: z.array(riskFlagSchema),
  clarificationNeeded: z.boolean(),
  recommendedFlowCandidates: z.array(recommendedFlowCandidateSchema),
  confidence: z.number().min(0).max(1),
  evidenceSignals: z.array(evidenceSignalSchema),
  reasoningSummary: z.array(z.string()),
});

export type RequestAnalysisResult = z.infer<typeof requestAnalysisResultSchema>;

export const toolCreationDecisionSchema = z.object({
  shouldCreateTool: z.boolean(),
  capabilityGapType: capabilityGapSchema.shape.gapType,
  creationJustification: z.array(z.string()),
  expectedReusability: toolCreationSuitabilitySchema.shape.expectedReusability,
  expectedLifetime: toolCreationSuitabilitySchema.shape.expectedLifetime,
  existingAlternatives: z.array(z.string()),
  triggerThresholdPassed: z.boolean(),
  riskAssessment: z.object({
    level: z.enum(["low", "medium", "high"]),
    reasons: z.array(z.string()),
    mitigations: z.array(z.string()),
  }),
  rejectionReasons: z.array(z.string()),
  score: z.number().min(0).max(1),
});

export type ToolCreationDecision = z.infer<typeof toolCreationDecisionSchema>;

export const decisionResultSchema = z.object({
  selectedFlow: flowKindSchema,
  shouldExecuteDirectly: z.boolean(),
  shouldReuseExistingCapability: z.boolean(),
  requiresClarification: z.boolean(),
  shouldCreateTool: z.boolean(),
  confidence: z.number().min(0).max(1),
  toolCreationDecision: toolCreationDecisionSchema,
  audit: z.object({
    selectedReasons: z.array(z.string()),
    rejectedAlternatives: z.array(
      z.object({
        flow: flowKindSchema,
        reasons: z.array(z.string()),
      }),
    ),
    vetoes: z.array(
      z.object({
        flow: flowKindSchema,
        reason: z.string(),
      }),
    ),
    scores: z.record(flowKindSchema, z.number()),
    fallbackReasons: z.array(z.string()),
  }),
});

export type DecisionResult = z.infer<typeof decisionResultSchema>;

export const flowExecutionStepSchema = z.object({
  id: z.string(),
  label: z.string(),
  description: z.string(),
  requiredCapabilityIds: z.array(z.string()).default([]),
});

export type FlowExecutionStep = z.infer<typeof flowExecutionStepSchema>;

export const routedTaskSchema = z.object({
  flow: flowKindSchema,
  analysis: requestAnalysisResultSchema,
  decision: decisionResultSchema,
  plan: z.object({
    title: z.string(),
    objective: z.string(),
    steps: z.array(flowExecutionStepSchema),
    handoff: z.string(),
  }),
  observability: z.object({
    traceId: z.string(),
    logs: z.array(z.string()),
  }),
});

export type RoutedTask = z.infer<typeof routedTaskSchema>;
