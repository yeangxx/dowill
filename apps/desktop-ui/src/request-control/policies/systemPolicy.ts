export interface SystemPolicy {
  executionFirst: boolean;
  preferCodeEdit: boolean;
  preferExistingCapabilities: boolean;
  discussionRequiresExplicitSignal: boolean;
  clarificationThreshold: number;
  bestEffortThreshold: number;
  dynamicToolCreation: {
    enabled: boolean;
    threshold: number;
    requireExplicitGap: boolean;
    requireReuseCheck: boolean;
    maxRisk: "low" | "medium" | "high";
  };
}

export const DEFAULT_SYSTEM_POLICY: SystemPolicy = {
  executionFirst: true,
  preferCodeEdit: true,
  preferExistingCapabilities: true,
  discussionRequiresExplicitSignal: true,
  clarificationThreshold: 0.72,
  bestEffortThreshold: 0.48,
  dynamicToolCreation: {
    enabled: true,
    threshold: 0.68,
    requireExplicitGap: true,
    requireReuseCheck: true,
    maxRisk: "medium",
  },
};

export function mergeSystemPolicy(
  override: Partial<SystemPolicy> = {},
): SystemPolicy {
  return {
    ...DEFAULT_SYSTEM_POLICY,
    ...override,
    dynamicToolCreation: {
      ...DEFAULT_SYSTEM_POLICY.dynamicToolCreation,
      ...override.dynamicToolCreation,
    },
  };
}

