import { render } from "@testing-library/react";
import { vi } from "vitest";
import { App } from "../../App";
import type { ApiClient } from "../../ipc";
import type { ProviderSettingsSnapshot } from "../../types";

export { App };
export type { RuntimeEvent } from "../../types";

export const appState = {
  app_name: "OpenD",
  app_version: "0.1.0",
  app_identifier: "dev.opend",
  project_path: "F:/workspace/home/doWill",
  current_session_id: "session-1",
  active_run: false,
  model: "gpt-test",
  permission_mode: "ask" as const,
  logs_dir: "logs",
  crash_dir: "crashes",
};

export function resetAppTestEnvironment() {
  localStorage.clear();
  document.documentElement.lang = "en-US";
  document.documentElement.dataset.theme = "";
}

export function modelSettingsSnapshot(): ProviderSettingsSnapshot {
  return {
    scope: "global",
    config_path: "C:/Users/imyyy/.opend/config.yaml",
    global_config_path: "C:/Users/imyyy/.opend/config.yaml",
    project_config_path: "F:/workspace/home/doWill/.opend/config.yaml",
    active_provider: "default",
    active_model: "gpt-test",
    context: { max_file_size: 1_000_000 },
    providers: [
      {
        name: "default",
        kind: "openai-compatible",
        credential_provider: "env",
        api_base: "https://api.example.test/v1",
        api_key_present: true,
        models: [
          {
            name: "gpt-test",
            temperature: 0.2,
            max_tokens: 4096,
          },
        ],
      },
    ],
  };
}

export function createApi(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    getAppState: vi.fn().mockResolvedValue(appState),
    listSessions: vi.fn().mockResolvedValue([]),
    listProjectSessions: vi.fn().mockResolvedValue([]),
    listFiles: vi.fn().mockResolvedValue([]),
    getSessionSnapshot: vi
      .fn()
      .mockResolvedValue({ messages: [], checkpoints: [], events: [] }),
    getSessionHistory: vi.fn(),
    listLogs: vi.fn().mockResolvedValue([]),
    sendMessage: vi.fn().mockResolvedValue(undefined),
    newSession: vi.fn().mockResolvedValue("session-2"),
    resumeSession: vi.fn().mockResolvedValue("session-1"),
    readFile: vi.fn(),
    previewMutation: vi.fn(),
    applyMutation: vi.fn(),
    previewDiff: vi.fn(),
    saveFile: vi.fn(),
    directSaveFile: vi
      .fn()
      .mockResolvedValue({ path: "", content: "", hash: "" }),
    updateSettings: vi.fn().mockResolvedValue(appState),
    getProviderSettings: vi.fn().mockResolvedValue(modelSettingsSnapshot()),
    saveProviderSettings: vi.fn().mockResolvedValue(appState),
    testProviderSettings: vi.fn().mockResolvedValue("ok"),
    getModelDiagnostics: vi.fn().mockResolvedValue({
      resolved_model: "gpt-test",
      temperature: "0.2",
      max_tokens: 4096,
      credential_source: "env",
      providers: [],
      diagnostics: [],
    }),
    applyModelCalibration: vi.fn().mockResolvedValue({
      resolved_model: "gpt-test",
      temperature: "0.2",
      max_tokens: 4096,
      credential_source: "env",
      providers: [],
      diagnostics: [],
    }),
    explainError: vi.fn().mockResolvedValue({
      category: "test",
      summary: "summary",
      likely_cause: "cause",
      recommended_fix: "fix",
    }),
    getTaskPlan: vi.fn(),
    createTaskPlan: vi.fn().mockResolvedValue({
      goal: "test",
      updated_at: "2026-05-01T00:00:00Z",
      steps: [],
    }),
    clearTaskPlan: vi.fn().mockResolvedValue(undefined),
    revertCheckpoint: vi.fn(),
    readLogFile: vi.fn(),
    respondPermission: vi.fn().mockResolvedValue(undefined),
    stopGeneration: vi.fn().mockResolvedValue(undefined),
    openProject: vi.fn().mockResolvedValue({
      app_name: "OpenD",
      app_version: "0.1.0",
      app_identifier: "dev.opend",
      project_path: "F:/workspace/home/next",
      active_run: false,
      model: "gpt-test",
      permission_mode: "ask",
      logs_dir: "logs",
      crash_dir: "crashes",
    }),
    ...overrides,
  } as ApiClient;
}

export function renderApp(api: ApiClient = createApi()) {
  return render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);
}
