import { z } from "zod";

export const dynamicToolSettingsSchema = z
  .object({
    enableDynamicToolCreation: z.boolean(),
    generatedToolsRootPath: z.string(),
    generatedToolsLoadMode: z.enum([
      "manual",
      "validated_only",
      "auto_low_risk",
    ]),
    allowTemporaryTools: z.boolean(),
    allowPersistentTools: z.boolean(),
    temporaryToolTTLHours: z
      .number({
        invalid_type_error: "Temporary tool TTL must be a positive integer.",
        required_error: "Temporary tool TTL must be a positive integer.",
      })
      .finite("Temporary tool TTL must be a positive integer.")
      .int("Temporary tool TTL must be a positive integer.")
      .positive("Temporary tool TTL must be a positive integer."),
    cleanupTemporaryToolsOnExit: z.boolean(),
    requireValidationBeforeLoad: z.boolean(),
  })
  .superRefine((value, ctx) => {
    const needsRoot =
      value.enableDynamicToolCreation ||
      value.allowPersistentTools ||
      value.generatedToolsRootPath.trim().length > 0;
    if (needsRoot && value.generatedToolsRootPath.trim().length === 0) {
      ctx.addIssue({
        code: z.ZodIssueCode.custom,
        path: ["generatedToolsRootPath"],
        message: "Generated tools directory is required.",
      });
    }
    if (
      value.enableDynamicToolCreation &&
      !value.allowTemporaryTools &&
      !value.allowPersistentTools
    ) {
      ctx.addIssue({
        code: z.ZodIssueCode.custom,
        path: ["allowTemporaryTools"],
        message: "Enable temporary or persistent tools.",
      });
    }
  });

export type DynamicToolSettingsForm = z.infer<
  typeof dynamicToolSettingsSchema
>;
