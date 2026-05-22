import type { RuntimeEvent } from "./types";

type JsonObject = Record<string, unknown>;

export function normalizeRuntimeEvents(events: RuntimeEvent[]): RuntimeEvent[] {
  return events.map(normalizeRuntimeEvent).filter(shouldRetainRuntimeEvent);
}

export function normalizeRuntimeEvent(event: RuntimeEvent): RuntimeEvent {
  if (event.type === "engine_call_finished") {
    return {
      ...event,
      payload: {
        ...event.payload,
        result: normalizeEngineResult(objectValue(event.payload.result)),
      },
    };
  }

  return event;
}

export function shouldRetainRuntimeEvent(event: RuntimeEvent): boolean {
  return !isSemanticNoopRuntimeEvent(event);
}

export function isSemanticNoopRuntimeEvent(event: RuntimeEvent): boolean {
  if (event.type !== "engine_call_delta") {
    return false;
  }
  const payload = event.payload as Record<string, unknown>;
  return (
    isEmptyDelta(payload.name_delta ?? payload.nameDelta) &&
    isEmptyDelta(payload.arguments_delta ?? payload.argumentsDelta)
  );
}

export function eventRunId(event: RuntimeEvent): string | undefined {
  return stringValue(event.run_id) ??
    stringValue(event.payload.run_id) ??
    stringValue(event.payload.runId);
}

export function engineCall(event: RuntimeEvent): JsonObject | undefined {
  return objectValue(event.payload.engine_call);
}

export function engineCallId(event: RuntimeEvent): string | undefined {
  const call = engineCall(event);
  return stringValue(event.payload.engine_call_id) ??
    stringValue(call?.id) ??
    stringValue(call?.call_id);
}

export function engineCallName(event: RuntimeEvent): string | undefined {
  return stringValue(engineCall(event)?.name);
}

export function engineCallArguments(event: RuntimeEvent): unknown {
  return engineCall(event)?.arguments;
}

export function engineCallCommand(event: RuntimeEvent): string | undefined {
  return stringValue(objectValue(engineCallArguments(event))?.command);
}

export function engineCallTarget(event: RuntimeEvent): string | undefined {
  const args = objectValue(engineCallArguments(event));
  return firstString(
    args?.path,
    args?.target,
    args?.query,
    args?.url,
  );
}

export function engineResult(event: RuntimeEvent): JsonObject | undefined {
  return objectValue(event.payload.result);
}

export function engineResultStatus(event: RuntimeEvent): string | undefined {
  const status = stringValue(engineResult(event)?.status);
  return status?.toLowerCase();
}

export function engineResultOutput(event: RuntimeEvent): string | undefined {
  const result = engineResult(event);
  return result ? engineResultOutputFromResult(result) : undefined;
}

export function engineResultError(event: RuntimeEvent): string | undefined {
  const result = engineResult(event);
  return result ? engineResultErrorFromResult(result) : undefined;
}

export function engineResultCommand(event: RuntimeEvent): string | undefined {
  const result = engineResult(event);
  return result ? engineResultCommandFromResult(result) : undefined;
}

export function engineResultExitCode(event: RuntimeEvent): number | undefined {
  const result = engineResult(event);
  return result ? engineResultExitCodeFromResult(result) : undefined;
}

export function engineResultFileChanges(event: RuntimeEvent): JsonObject[] {
  const result = engineResult(event);
  return result ? engineResultFileChangesFromResult(result) : [];
}

export function engineResultArtifactRefs(event: RuntimeEvent): JsonObject[] {
  const result = engineResult(event);
  return result ? engineResultArtifactRefsFromResult(result) : [];
}

export function engineResultPath(event: RuntimeEvent): string | undefined {
  const result = engineResult(event);
  return result ? engineResultPathFromResult(result) : undefined;
}

export function engineResultHasFileChange(event: RuntimeEvent): boolean {
  const result = engineResult(event);
  if (!result) return false;
  return engineResultFileChangesFromResult(result).length > 0 ||
    hasKind(result.artifacts, "file_change") ||
    hasKind(result.effects, "write_file");
}

export function engineResultFailed(event: RuntimeEvent): boolean {
  const status = engineResultStatus(event);
  const exitCode = engineResultExitCode(event);
  return status === "error" ||
    status === "blocked" ||
    status === "cancelled" ||
    Boolean(engineResultError(event)) ||
    (exitCode !== undefined && exitCode !== 0);
}

function normalizeEngineResult(result: JsonObject | undefined): JsonObject | undefined {
  if (!result) return result;

  const fileChanges = engineResultFileChangesFromResult(result);

  return {
    ...result,
    success: stringValue(result.status)?.toLowerCase() === "ok",
    output: engineResultOutputFromResult(result),
    error_message: engineResultErrorFromResult(result),
    command: engineResultCommandFromResult(result),
    exit_code: engineResultExitCodeFromResult(result),
    file_changes: fileChanges,
    artifact_refs: engineResultArtifactRefsFromResult(result),
    path: engineResultPathFromResult(result),
  };
}

function engineResultOutputFromResult(result: JsonObject): string | undefined {
  const artifacts = arrayValue(result.artifacts).map(objectValue);
  const textArtifact = artifacts.find((artifact) => artifact?.kind === "text");
  const commandOutput = objectValue(
    artifacts.find((artifact) => artifact?.kind === "command")?.output,
  );
  return stringValue(result.summary) ??
    stringValue(textArtifact?.text) ??
    stringValue(commandOutput?.stdout) ??
    stringValue(commandOutput?.stderr) ??
    stringValue(result.output);
}

function engineResultErrorFromResult(result: JsonObject): string | undefined {
  return stringValue(objectValue(result.error)?.message) ??
    stringValue(result.error_message);
}

function engineResultCommandFromResult(result: JsonObject): string | undefined {
  const data = objectValue(result.data);
  const executeEffect = arrayValue(result.effects)
    .map(objectValue)
    .find((effect) => effect?.kind === "execute_command");
  return stringValue(executeEffect?.command) ??
    stringValue(data?.command) ??
    stringValue(result.command);
}

function engineResultExitCodeFromResult(result: JsonObject): number | undefined {
  const artifacts = arrayValue(result.artifacts).map(objectValue);
  const commandArtifact = artifacts.find((artifact) => artifact?.kind === "command");
  const commandOutput = objectValue(commandArtifact?.output);
  const executeEffect = arrayValue(result.effects)
    .map(objectValue)
    .find((effect) => effect?.kind === "execute_command");
  return numberValue(commandOutput?.exit_code) ??
    numberValue(executeEffect?.exit_code) ??
    numberValue(result.exit_code);
}

function engineResultFileChangesFromResult(result: JsonObject): JsonObject[] {
  const artifacts = arrayValue(result.artifacts).map(objectValue);
  const effects = arrayValue(result.effects).map(objectValue);
  const derived = [
    ...artifacts
      .filter((artifact): artifact is JsonObject => artifact?.kind === "file_change")
      .map((artifact) => objectValue(artifact.change))
      .filter((change): change is JsonObject => Boolean(change)),
    ...effects
      .filter((effect): effect is JsonObject => effect?.kind === "write_file")
      .map((effect) => objectValue(effect.change))
      .filter((change): change is JsonObject => Boolean(change)),
  ];
  if (derived.length > 0) {
    return derived;
  }
  return arrayValue(result.file_changes)
    .map(objectValue)
    .filter((change): change is JsonObject => Boolean(change));
}

function engineResultArtifactRefsFromResult(result: JsonObject): JsonObject[] {
  const refs: JsonObject[] = [];
  const artifacts = arrayValue(result.artifacts).map(objectValue);
  for (const artifact of artifacts) {
    if (!artifact) continue;
    if (artifact.kind === "artifact_ref") {
      pushArtifactRef(refs, artifact);
    }
    if (artifact.kind === "command") {
      const output = objectValue(artifact.output);
      pushArtifactRef(refs, objectValue(output?.stdout_ref));
      pushArtifactRef(refs, objectValue(output?.stderr_ref));
    }
    if (artifact.kind === "file_change") {
      pushArtifactRef(refs, objectValue(objectValue(artifact.change)?.diff_ref));
    }
    if (artifact.kind === "diff") {
      pushArtifactRef(refs, objectValue(artifact.diff_ref));
    }
  }
  pushArtifactRef(refs, objectValue(objectValue(result.data)?.artifact_ref));
  return refs;
}

function engineResultPathFromResult(result: JsonObject): string | undefined {
  const data = objectValue(result.data);
  const fileChanges = engineResultFileChangesFromResult(result);
  const diffArtifact = arrayValue(result.artifacts)
    .map(objectValue)
    .find((artifact) => artifact?.kind === "diff");
  const readEffect = arrayValue(result.effects)
    .map(objectValue)
    .find((effect) => effect?.kind === "read_path");
  return stringValue(data?.path) ??
    stringValue(fileChanges[0]?.path) ??
    stringValue(diffArtifact?.path) ??
    stringValue(readEffect?.path) ??
    stringValue(result.path);
}

function objectValue(value: unknown): JsonObject | undefined {
  return value && typeof value === "object" && !Array.isArray(value)
    ? value as JsonObject
    : undefined;
}

function arrayValue(value: unknown): unknown[] {
  return Array.isArray(value) ? value : [];
}

function stringValue(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() ? value : undefined;
}

function isEmptyDelta(value: unknown): boolean {
  return value === undefined ||
    value === null ||
    (typeof value === "string" && value.length === 0);
}

function numberValue(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

function firstString(...values: unknown[]): string | undefined {
  for (const value of values) {
    const text = stringValue(value);
    if (text) return text;
  }
  return undefined;
}

function pushArtifactRef(refs: JsonObject[], value: JsonObject | undefined) {
  if (!value || !stringValue(value.uri)) return;
  if (refs.some((ref) => ref.uri === value.uri)) return;
  const reference = { ...value };
  delete reference.kind;
  refs.push(reference);
}

function hasKind(value: unknown, kind: string): boolean {
  return arrayValue(value).some((item) => objectValue(item)?.kind === kind);
}
