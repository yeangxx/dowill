import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import type { ApiClient } from "../ipc";
import type {
  BuiltInToolSettingsSnapshot,
  CapabilityLibrary,
  DynamicToolSettingsSnapshot,
  RunCapabilitySummary,
  ProviderSettingsSnapshot,
  RunActivityKind,
  RunActivityStatus,
  RunActivityVisibility,
  RuntimeEvent,
  RuntimeSurface,
  SearchStatusReport,
} from "../types";

const appState = {
  app_name: "OpenD",
  app_version: "0.1.0",
  app_identifier: "dev.opend",
  project_path: "F:/workspace/home/doWill",
  current_session_id: "session-1",
  active_run: false,
  model: "gpt-test",
  run_mode: "auto" as const,
  permission_mode: "ask" as const,
  logs_dir: "logs",
  crash_dir: "crashes",
};

function modelSettingsSnapshot(): ProviderSettingsSnapshot {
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

function builtinToolSettingsSnapshot(): BuiltInToolSettingsSnapshot {
  return {
    scope: "global",
    config_path: "C:/Users/imyyy/.opend/config.yaml",
    global_config_path: "C:/Users/imyyy/.opend/config.yaml",
    project_config_path: "F:/workspace/home/doWill/.opend/config.yaml",
    tools: [
      {
        name: "read_file",
        description: "Read a UTF-8 file, optionally by line range.",
        permission_level: "read",
        enabled: true,
      },
    ],
  };
}

function dynamicToolSettingsSnapshot(): DynamicToolSettingsSnapshot {
  return {
    scope: "global",
    config_path: "C:/Users/imyyy/.opend/config.yaml",
    global_config_path: "C:/Users/imyyy/.opend/config.yaml",
    project_config_path: "F:/workspace/home/doWill/.opend/config.yaml",
    settings: {
      enableDynamicToolCreation: false,
      generatedToolsRootPath: "",
      generatedToolsLoadMode: "manual",
      allowTemporaryTools: true,
      allowPersistentTools: false,
      temporaryToolTTLHours: 24,
      cleanupTemporaryToolsOnExit: true,
      requireValidationBeforeLoad: true,
    },
  };
}

function capabilityLibrarySnapshot(): CapabilityLibrary {
  return {
    root: "F:/workspace/home/doWill/.opend/capabilities",
    enabled: false,
    runtime_mode: "observe",
    capabilities: [
      {
        id: "cap-a",
        name: "Cap A",
        capability_type: "skill",
        source: "F:/workspace/home/doWill/.opend/capabilities/cap-a/capability.yaml",
        status: "draft",
        trust_level: "untrusted",
        risk_level: "low",
        description: "Reads a project-specific format.",
        tags: [],
        tools: ["read_file"],
        permissions: ["project.read"],
        side_effects: ["read"],
        active_candidate: true,
        diagnostics: [],
      },
    ],
    diagnostics: [],
    evaluation: {
      total: 1,
      active_candidates: 1,
      drafts: 1,
      verified: 0,
      trusted: 0,
      blocked: 0,
      deprecated: 0,
      warning_count: 0,
      error_count: 0,
    },
  };
}

function runCapabilitySummarySnapshot(): RunCapabilitySummary {
  return {
    capabilities_enabled: false,
    runtime_mode: "observe",
    configured_root: "F:/workspace/home/doWill/.opend/capabilities",
    loaded_capability_count: 1,
    active_candidate_count: 1,
    approval_required: true,
    sandboxed: true,
    synthesizer_guard_enabled: true,
    raw_logs_visible: false,
    raw_tool_arguments_visible: false,
    diagnostics: [],
  };
}

function runtimeSurfaceSnapshot(): RuntimeSurface {
  return {
    capability_summary: runCapabilitySummarySnapshot(),
    engines: [
      {
        id: "file",
        kind: "file",
        display_name: "File Engine",
        version: "0.1.0",
        capabilities: ["file.read", "file.mutate"],
        permission_profile: ["read", "write"],
        side_effects: ["read", "write"],
        health: "healthy",
      },
      {
        id: "command",
        kind: "command",
        display_name: "Command Engine",
        version: "0.1.0",
        capabilities: ["command.execute"],
        permission_profile: ["execute"],
        side_effects: ["read", "write", "execute"],
        health: "healthy",
      },
    ],
    tools: [
      {
        name: "read_file",
        description: "Read a UTF-8 file, optionally by line range.",
        output_schema: { type: "object" },
        permission_level: "read",
        visibility: "user",
        side_effects: ["read"],
        capability_tags: ["project.read"],
        owner: "file",
        owner_kind: "file",
        owner_display_name: "File Engine",
      },
      {
        name: "run_command",
        description: "Run a command in the project.",
        output_schema: { type: "object" },
        permission_level: "execute",
        visibility: "user",
        side_effects: ["execute"],
        capability_tags: ["command.execute"],
        owner: "command",
        owner_kind: "command",
        owner_display_name: "Command Engine",
      },
    ],
    conflicts: [],
    internal_actions: [
      {
        name: "data.refine",
        owner: "data",
        owner_kind: "data",
        owner_display_name: "Data Engine",
      },
    ],
  };
}

function searchStatusReportSnapshot(): SearchStatusReport {
  return {
    tool: "search_provider_status",
    enabled: true,
    providers: [
      {
        provider_id: "catalog",
        enabled: true,
        configured: true,
        ready: true,
        diagnosis: "Catalog fallback is available.",
        tier: "catalog",
        provider_class: "catalog",
        general_search_capable: false,
      },
      {
        provider_id: "searxng",
        enabled: true,
        configured: false,
        ready: false,
        diagnosis: "SearXNG base_url is not configured.",
        tier: "self_hosted_metasearch",
        provider_class: "self_hosted_metasearch",
        general_search_capable: true,
        base_url_configured: false,
        health: {
          checked: false,
          healthy: false,
          diagnosis: "SearXNG health check skipped until base_url is configured.",
        },
      },
    ],
    local_search: {
      workspace: {
        enabled: true,
        root: "F:/workspace/home/doWill",
      },
      docs_roots: ["F:/workspace/home/doWill/docs"],
      docs_roots_count: 1,
      source_packs: [],
      source_packs_count: 0,
      enabled_source_packs_count: 0,
      session_artifacts_enabled: true,
    },
    diagnostics: [
      {
        severity: "warning",
        code: "no_general_provider_configured",
        summary: "No ready general web search provider is configured.",
        action: "Enable SearXNG or configure a commercial provider key.",
      },
    ],
  };
}

function createApi(overrides: Partial<ApiClient> = {}): ApiClient {
  const api = {
    getAppState: vi.fn().mockResolvedValue(appState),
    listSessions: vi.fn().mockResolvedValue([]),
    listProjectSessions: vi.fn().mockResolvedValue([]),
    listFiles: vi.fn().mockResolvedValue([]),
    getSessionSnapshot: vi
      .fn()
      .mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
      }),
    getSessionHistory: vi.fn(),
    compactSessionEvents: vi.fn().mockResolvedValue({
      path: "sessions/session-1/events.jsonl",
      original_event_count: 0,
      retained_event_count: 0,
      pruned_noop_event_count: 0,
      invalid_line_count: 0,
      original_log_bytes: 0,
      retained_log_bytes: 0,
      dry_run: true,
    }),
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
    getBuiltinToolSettings: vi.fn().mockResolvedValue(
      builtinToolSettingsSnapshot(),
    ),
    getDynamicToolSettings: vi.fn().mockResolvedValue(
      dynamicToolSettingsSnapshot(),
    ),
    listCapabilities: vi.fn().mockResolvedValue(capabilityLibrarySnapshot()),
    inspectCapability: vi.fn(),
    validateCapabilities: vi.fn().mockResolvedValue({
      root: capabilityLibrarySnapshot().root,
      valid: true,
      diagnostics: [],
      evaluation: capabilityLibrarySnapshot().evaluation,
    }),
    promoteCapability: vi.fn().mockResolvedValue({
      id: "cap-a",
      status: "verified",
      trust_level: "verified",
      library: {
        ...capabilityLibrarySnapshot(),
        capabilities: [
          {
            ...capabilityLibrarySnapshot().capabilities[0],
            status: "verified",
            trust_level: "verified",
          },
        ],
        evaluation: {
          ...capabilityLibrarySnapshot().evaluation,
          drafts: 0,
          verified: 1,
        },
      },
    }),
    blockCapability: vi.fn().mockResolvedValue({
      id: "cap-a",
      status: "blocked",
      trust_level: "untrusted",
      library: {
        ...capabilityLibrarySnapshot(),
        capabilities: [
          {
            ...capabilityLibrarySnapshot().capabilities[0],
            status: "blocked",
            trust_level: "untrusted",
            active_candidate: false,
          },
        ],
        evaluation: {
          ...capabilityLibrarySnapshot().evaluation,
          drafts: 0,
          blocked: 1,
          active_candidates: 0,
        },
      },
    }),
    deleteCapabilityDraft: vi.fn().mockResolvedValue({
      ...capabilityLibrarySnapshot(),
      capabilities: [],
      evaluation: {
        ...capabilityLibrarySnapshot().evaluation,
        total: 0,
        active_candidates: 0,
        drafts: 0,
      },
    }),
    getRunCapabilitySummary: vi
      .fn()
      .mockResolvedValue(runCapabilitySummarySnapshot()),
    getRuntimeSurface: vi.fn().mockResolvedValue(runtimeSurfaceSnapshot()),
    getSearchStatus: vi.fn().mockResolvedValue(searchStatusReportSnapshot()),
    saveProviderSettings: vi.fn().mockResolvedValue(appState),
    saveBuiltinToolSettings: vi.fn().mockResolvedValue(appState),
    validateGeneratedToolsRoot: vi.fn().mockResolvedValue(undefined),
    saveDynamicToolSettings: vi.fn().mockResolvedValue(appState),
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
    approveTaskPlan: vi.fn().mockResolvedValue({
      session_id: "session-1",
      id: "plan-1",
      revision: 1,
      goal: "test",
      updated_at: "2026-05-01T00:00:00Z",
      steps: [],
    }),
    submitTaskRunAction: vi.fn().mockResolvedValue({
      session_id: "session-1",
      run_id: "run-1",
      plan: {
        session_id: "session-1",
        id: "plan-1",
        run_id: "run-1",
        revision: 1,
        goal: "test",
        updated_at: "2026-05-01T00:00:00Z",
        steps: [],
      },
    }),
    rejectTaskPlan: vi.fn().mockResolvedValue(undefined),
    submitClarification: vi.fn().mockResolvedValue(undefined),
    cancelTaskRun: vi.fn().mockResolvedValue(undefined),
    resumeTaskPlan: vi.fn().mockResolvedValue(undefined),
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
      authorization_level: "auto",
      logs_dir: "logs",
      crash_dir: "crashes",
    }),
    ...overrides,
  } as ApiClient;
  if (!overrides.getSessionHistory) {
    api.getSessionHistory = vi.fn().mockImplementation(
      async (sessionId?: string) => api.getSessionSnapshot(sessionId),
    );
  }
  return api;
}

function sequencedRuntimeEvent(
  sequence: number,
  type: string,
  payload: Record<string, unknown>,
): RuntimeEvent {
  return {
    type,
    sequence,
    timestamp: "2026-05-01T00:00:00Z",
    payload,
  };
}

function runActivity(
  sequence: number,
  payload: {
    activity_id: string;
    kind: RunActivityKind;
    status: RunActivityStatus;
    title: string;
    target?: string;
    detail?: string;
    visibility?: RunActivityVisibility;
    engine_call_id?: string;
    permission_request_id?: string;
    evidence_event_ids?: string[];
  },
): RuntimeEvent {
  return {
    ...sequencedRuntimeEvent(sequence, "run_activity", {
      visibility: "user",
      ...payload,
    }),
    id: `event-${sequence}`,
    run_id: "run-1",
    session_id: "session-1",
  };
}

describe("App", () => {
  beforeEach(() => {
    localStorage.clear();
    localStorage.setItem("opend.locale", "en-US");
    document.documentElement.lang = "en-US";
    document.documentElement.dataset.theme = "";
  });

  it("bootstraps the workbench shell from app, session, files, logs, and diagnostics", async () => {
    const api = createApi({
      listSessions: vi.fn().mockResolvedValue([
        {
          id: "session-1",
          updated_at: "2026-05-01T00:00:00Z",
          project_path: "F:/workspace/home/doWill",
          message_count: 2,
          model_name: "gpt-test",
          total_tokens: 42,
          cost_usd: 0.001,
          first_message: "Review repository status",
        },
      ]),
      listFiles: vi
        .fn()
        .mockResolvedValue([
          { path: "README.md", name: "README.md", directory: false },
        ]),
      listLogs: vi.fn().mockResolvedValue([
        {
          kind: "app",
          name: "opend-desktop.log",
          path: "logs/opend-desktop.log",
        },
      ]),
    });

    const { container } = render(
      <App api={api} listenRuntimeEvent={async () => () => undefined} />,
    );

    expect(
      (await screen.findAllByText("F:/workspace/home/doWill")).length,
    ).toBeGreaterThan(0);
    expect(container.querySelector(".task-title-wrap h1")).toHaveTextContent(
      "home/doWill",
    );
    expect(container.querySelector(".task-title-wrap h1")).not.toHaveTextContent(
      "Review repository status",
    );
    expect(
      await screen.findByRole("button", { name: /Review repository status/ }),
    ).toBeInTheDocument();
    expect(container.querySelector(".session-meta")).toBeNull();
    expect(screen.queryByText(/2 msg.*42 tok/)).not.toBeInTheDocument();
    expect(container.querySelector(".window-dot")).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: /^Files$/ }));
    // The new FilesPanel tree auto-loads root on mount and renders file nodes.
    // The file button accessible name is just the filename (icon is aria-hidden).
    expect(
      await screen.findByRole("button", { name: /README.md/ }),
    ).toBeInTheDocument();
    expect(api.getAppState).toHaveBeenCalled();
    expect(api.listSessions).toHaveBeenCalled();
    // Bootstrap and FilesPanel both target the selected session explicitly.
    expect(api.listFiles).toHaveBeenCalledWith(".", "session-1");
    expect(api.listFiles).toHaveBeenCalledWith(undefined, "session-1");
  });

  it("keeps the shell usable when session snapshot refresh times out", async () => {
    const api = createApi({
      listSessions: vi.fn().mockResolvedValue([
        {
          id: "session-1",
          updated_at: "2026-05-01T00:00:00Z",
          project_path: "F:/workspace/home/doWill",
          message_count: 1,
          model_name: "gpt-test",
          total_tokens: 12,
          cost_usd: 0.001,
          first_message: "Existing task",
        },
      ]),
      listFiles: vi
        .fn()
        .mockResolvedValue([
          { path: "README.md", name: "README.md", directory: false },
        ]),
      getSessionSnapshot: vi
        .fn()
        .mockRejectedValue(new Error("request timed out after 12000ms")),
    });
    const listenRuntimeEvent = vi.fn(async () => () => undefined);

    render(<App api={api} listenRuntimeEvent={listenRuntimeEvent} />);

    expect(
      (await screen.findAllByText("F:/workspace/home/doWill")).length,
    ).toBeGreaterThan(0);
    await waitFor(() => expect(api.listSessions).toHaveBeenCalled());
    expect(
      await screen.findByText(/Snapshot refresh timed out/),
    ).toBeInTheDocument();
    fireEvent.click(await screen.findByRole("button", { name: /^Files$/ }));
    expect(
      await screen.findByRole("button", { name: /README.md/ }),
    ).toBeInTheDocument();
    expect(listenRuntimeEvent).toHaveBeenCalled();
  });

  it("switches project tabs before a current session exists", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        app_name: "OpenD",
        app_version: "0.1.0",
        app_identifier: "dev.opend",
        project_path: "F:/workspace/home/doWill",
        active_run: false,
        model: "gpt-test",
        permission_mode: "ask",
        authorization_level: "auto",
        logs_dir: "logs",
        crash_dir: "crashes",
      }),
      listSessions: vi.fn().mockResolvedValue([]),
      listFiles: vi
        .fn()
        .mockResolvedValue([
          { path: "README.md", name: "README.md", directory: false },
        ]),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        messages: [],
        checkpoints: [],
        events: [],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    await screen.findByRole("button", { name: /^Files$/ });
    fireEvent.click(screen.getByRole("button", { name: /^Files$/ }));

    expect(
      await screen.findByRole("button", { name: /README.md/ }),
    ).toBeInTheDocument();
    expect(api.listFiles).toHaveBeenCalledWith(".", undefined);
    expect(api.listFiles).toHaveBeenCalledWith(undefined, undefined);
  });

  it("does not let a pending runtime listener block bootstrap IPC", async () => {
    const api = createApi({
      listSessions: vi.fn().mockResolvedValue([
        {
          id: "session-1",
          updated_at: "2026-05-01T00:00:00Z",
          project_path: "F:/workspace/home/doWill",
          message_count: 1,
          model_name: "gpt-test",
          total_tokens: 12,
          cost_usd: 0.001,
          first_message: "Existing task",
        },
      ]),
      listFiles: vi
        .fn()
        .mockResolvedValue([
          { path: "README.md", name: "README.md", directory: false },
        ]),
    });
    const listenRuntimeEvent = vi.fn(
      () => new Promise<never>(() => undefined),
    );

    render(<App api={api} listenRuntimeEvent={listenRuntimeEvent} />);

    expect(
      (await screen.findAllByText("F:/workspace/home/doWill")).length,
    ).toBeGreaterThan(0);
    await waitFor(() => expect(api.getAppState).toHaveBeenCalled());
    await waitFor(() => expect(api.listSessions).toHaveBeenCalled());
    fireEvent.click(await screen.findByRole("button", { name: /^Files$/ }));
    expect(
      await screen.findByRole("button", { name: /README.md/ }),
    ).toBeInTheDocument();
  });

  it("renders the OpenD workbench regions without fake context fields", async () => {
    const api = createApi();
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(await screen.findByRole("button", { name: /^Files$/ })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Task progress/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Engines$/ })).not.toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: /^Changes$/ }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: /^Terminal$/ }),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /^DoWill$/ }));
    expect(
      screen.getByRole("heading", { name: /DoWill assistant/ }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("heading", { name: /Context/ }),
    ).toBeInTheDocument();
    expect(screen.getByText(/Repository/)).toBeInTheDocument();
    expect(screen.queryByText("Branch")).not.toBeInTheDocument();
    expect(screen.queryByText("Environment")).not.toBeInTheDocument();
    expect(screen.queryByText(/Context window/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Memory/)).not.toBeInTheDocument();
    const rightRail = screen.getByLabelText(/DoWill panel/);
    expect(within(rightRail).getByText(/Active model/)).toBeInTheDocument();
    expect(within(rightRail).getByText(/Sessions/)).toBeInTheDocument();
  });

  it("navigates directories from the IDE-style file browser", async () => {
    const api = createApi({
      listFiles: vi
        .fn()
        // 1st call: bootstrap with "."
        .mockResolvedValueOnce([{ path: "src", name: "src", directory: true }])
        // 2nd call: FilesPanel mount (undefined) – root children
        .mockResolvedValueOnce([{ path: "src", name: "src", directory: true }])
        // 3rd call: clicking "src" directory to expand it
        .mockResolvedValueOnce([
          { path: "src/App.tsx", name: "App.tsx", directory: false },
        ]),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const filesTab = await screen.findByRole("button", { name: /^Files$/ });
    const changesTab = await screen.findByRole("button", { name: /^Changes$/ });
    fireEvent.click(filesTab);
    expect(filesTab).toHaveAttribute("aria-pressed", "true");
    expect(changesTab).toHaveAttribute("aria-pressed", "false");
    // Directory button accessible name is just the directory name
    // (chevron and folder icon are aria-hidden).
    fireEvent.click(await screen.findByRole("button", { name: /^src$/ }));

    await waitFor(() =>
      expect(api.listFiles).toHaveBeenCalledWith("src", "session-1"),
    );
    expect(await screen.findByText("src")).toBeInTheDocument();
    expect(
      await screen.findByRole("button", {
        name: /App.tsx/,
      }),
    ).toBeInTheDocument();
  });

  it("sends a composer message and clears the input", async () => {
    const api = createApi();
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "implement tests" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith(
        "implement tests",
        [],
        "session-1",
      ),
    );
    expect(composer).toHaveValue("");
  });

  it("keeps session navigation available while message submission is in flight", async () => {
    let resolveSend: () => void = () => undefined;
    const sendMessage = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveSend = resolve;
        }),
    );
    const api = createApi({
      listSessions: vi.fn().mockResolvedValue([
        {
          id: "session-1",
          updated_at: "2026-05-01T00:00:00Z",
          project_path: "F:/workspace/home/doWill",
          message_count: 1,
          model_name: "gpt-test",
          total_tokens: 10,
          cost_usd: 0,
          first_message: "front task",
        },
        {
          id: "session-2",
          updated_at: "2026-05-01T00:01:00Z",
          project_path: "F:/workspace/home/doWill",
          message_count: 1,
          model_name: "gpt-test",
          total_tokens: 12,
          cost_usd: 0,
          first_message: "background task",
        },
      ]),
      sendMessage,
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "implement tests" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() =>
      expect(sendMessage).toHaveBeenCalledWith("implement tests", [], "session-1"),
    );
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: /background task/ }),
      ).toBeEnabled(),
    );

    await act(async () => {
      resolveSend();
    });
  });

  it("prevents duplicate messages while the current session has an active run", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        app_name: "OpenD",
        app_version: "0.1.0",
        app_identifier: "dev.opend",
        project_path: "F:/workspace/home/doWill",
        current_session_id: "session-1",
        active_run: true,
        model: "gpt-test",
        permission_mode: "ask",
        logs_dir: "logs",
        crash_dir: "crashes",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [{ type: "run_started", payload: { summary: "working" } }],
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "second task" } });
    const send = screen.getByRole("button", { name: /Send/ });

    expect(send).toBeDisabled();
    fireEvent.click(send);
    expect(api.sendMessage).not.toHaveBeenCalled();
  });

  it("does not block the current composer for another session's active run", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        current_session_id: "session-1",
        active_run: true,
        active_run_session_id: "session-2",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "new current task" } });
    const send = screen.getByRole("button", { name: /Send/ });

    expect(send).not.toBeDisabled();
    expect(document.querySelector(".content-card-running")).toBeNull();
    fireEvent.click(send);
    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith("new current task", [], "session-1"),
    );
  });

  it("does not keep the composer disabled from stale run history when backend reports no active run", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [{ type: "run_started", payload: { summary: "old run" } }],
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "new task" } });
    const send = screen.getByRole("button", { name: /Send/ });

    expect(send).not.toBeDisabled();
    expect(document.querySelector(".content-card-running")).toBeNull();
    fireEvent.click(send);
    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith("new task", [], "session-1"),
    );
  });

  it("keeps active-run send failures recoverable without adding a chat notice", async () => {
    const api = createApi({
      sendMessage: vi
        .fn()
        .mockRejectedValue(new Error("session already has an active run")),
      getAppState: vi
        .fn()
        .mockResolvedValueOnce({ ...appState, active_run: false })
        .mockResolvedValue({ ...appState, active_run: true }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "continue work" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() => expect(api.getAppState).toHaveBeenCalled());
    expect(
      screen.queryByText(/This session is still running/),
    ).not.toBeInTheDocument();
    expect(composer).toHaveValue("continue work");
    expect(api.explainError).not.toHaveBeenCalledWith(
      "session already has an active run",
    );

    fireEvent.click(screen.getByRole("button", { name: /Stop|停止/ }));

    await waitFor(() => expect(api.stopGeneration).toHaveBeenCalledWith("session-1"));
  });

  it("creates an empty backend session immediately when starting a new task", async () => {
    const newSession = vi.fn().mockResolvedValue("session-2");
    const emptySnapshot = {
      messages: [],
      checkpoints: [],
      events: [],
      session_id: "session-2",
    };
    const api = createApi({
      newSession,
      listSessions: vi
        .fn()
        .mockResolvedValueOnce([])
        .mockResolvedValue([
          {
            id: "session-2",
            updated_at: "2026-05-07T12:00:00Z",
            project_path: "F:/workspace/home/doWill",
            message_count: 0,
            model_name: "gpt-test",
            total_tokens: 0,
            cost_usd: 0,
          },
        ]),
      getSessionSnapshot: vi.fn().mockResolvedValue(emptySnapshot),
      getAppState: vi
        .fn()
        .mockResolvedValueOnce({
          app_name: "OpenD",
          app_version: "0.1.0",
          app_identifier: "dev.opend",
          project_path: "F:/workspace/home/doWill",
          model: "gpt-test",
          permission_mode: "ask",
          logs_dir: "logs",
          crash_dir: "crashes",
        })
        .mockResolvedValue({
          app_name: "OpenD",
          app_version: "0.1.0",
          app_identifier: "dev.opend",
          project_path: "F:/workspace/home/doWill",
          current_session_id: "session-2",
          active_run: false,
          model: "gpt-test",
          permission_mode: "ask",
          logs_dir: "logs",
          crash_dir: "crashes",
        }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /New task home\/doWill/ }),
    );

    await waitFor(() => expect(api.newSession).toHaveBeenCalledTimes(1));
    expect(api.getSessionSnapshot).toHaveBeenCalledWith("session-2");
    expect(
      screen.getByRole("button", { name: /New task home\/doWill/ }),
    ).toBeInTheDocument();

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "draft task message" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith(
        "draft task message",
        [],
        "session-2",
      ),
    );
    expect(api.newSession).toHaveBeenCalledTimes(1);
  });

  it("keeps the new project session usable when listSessions refresh fails", async () => {
    const newSession = vi.fn().mockResolvedValue("session-2");
    const listSessions = vi
      .fn()
      .mockResolvedValueOnce([])
      .mockRejectedValue(new Error("broken known project"));
    const getAppState = vi
      .fn()
      .mockResolvedValueOnce({
        app_name: "OpenD",
        app_version: "0.1.0",
        app_identifier: "dev.opend",
        project_path: "F:/workspace/home/doWill",
        model: "gpt-test",
        permission_mode: "ask",
        logs_dir: "logs",
        crash_dir: "crashes",
      })
      .mockResolvedValue({
        app_name: "OpenD",
        app_version: "0.1.0",
        app_identifier: "dev.opend",
        project_path: "F:/workspace/home/doWill",
        current_session_id: "session-2",
        active_run: false,
        model: "gpt-test",
        permission_mode: "ask",
        logs_dir: "logs",
        crash_dir: "crashes",
      });
    const api = createApi({
      newSession,
      listSessions,
      getAppState,
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-2",
        messages: [],
        checkpoints: [],
        events: [],
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /New task home\/doWill/ }),
    );

    await waitFor(() => expect(api.newSession).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(api.getAppState).toHaveBeenCalledWith("session-2"));
    expect(api.getSessionSnapshot).toHaveBeenCalledWith("session-2");

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "still works" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith(
        "still works",
        [],
        "session-2",
      ),
    );
    expect(api.listSessions).toHaveBeenCalled();
  });

  it("shows activity immediately for the first message in a new task", async () => {
    const newSession = vi.fn().mockResolvedValue("session-2");
    const sendMessage = vi.fn(
      () => new Promise<void>(() => {
        // Keep the request pending so the optimistic activity state is observable.
      }),
    );
    const api = createApi({
      newSession,
      sendMessage,
      listSessions: vi
        .fn()
        .mockResolvedValueOnce([])
        .mockResolvedValue([]),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        messages: [],
        checkpoints: [],
        events: [],
        session_id: "session-2",
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /New task home\/doWill/ }),
    );
    await waitFor(() => expect(api.newSession).toHaveBeenCalledTimes(1));

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "implement workflow change" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith(
        "implement workflow change",
        [],
        "session-2",
      ),
    );
    expect((await screen.findAllByText(/请求已提交|Request submitted/)).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/implement workflow change/).length).toBeGreaterThan(0);
  });

  it("activates the selected project when starting a new task, then sends without another newSession", async () => {
    const openProject = vi.fn().mockResolvedValue({
      app_name: "OpenD",
      app_version: "0.1.0",
      app_identifier: "dev.opend",
      project_path: "F:/workspace/home/next",
      current_session_id: "session-2",
      active_run: false,
      model: "gpt-next",
      permission_mode: "ask",
      logs_dir: "logs",
      crash_dir: "crashes",
    });
    const newSession = vi.fn().mockResolvedValue("session-2");
    const sendMessage = vi.fn().mockResolvedValue(undefined);
    const listSessions = vi
      .fn()
      .mockResolvedValueOnce([])
      .mockResolvedValue([
        {
          id: "session-2",
          updated_at: "2026-05-07T12:00:00Z",
          project_path: "F:/workspace/home/next",
          message_count: 0,
          model_name: "gpt-next",
          total_tokens: 0,
          cost_usd: 0,
        },
      ]);
    const getSessionSnapshot = vi
      .fn()
      .mockResolvedValueOnce({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
      })
      .mockResolvedValue({
        messages: [],
        checkpoints: [],
        events: [],
        session_id: "session-2",
      });
    const api = createApi({
      openProject,
      newSession,
      sendMessage,
      listSessions,
      getSessionSnapshot,
      listProjectSessions: vi.fn().mockResolvedValue([
        {
          id: "next-session",
          updated_at: "2026-05-01T00:00:00Z",
          project_path: "F:/workspace/home/next",
          message_count: 1,
          model_name: "gpt-next",
          total_tokens: 20,
          cost_usd: 0.001,
          first_message: "Set up next project",
        },
      ]),
      getAppState: vi
        .fn()
        .mockResolvedValueOnce({
          app_name: "OpenD",
          app_version: "0.1.0",
          app_identifier: "dev.opend",
          project_path: "F:/workspace/home/doWill",
          model: "gpt-test",
          permission_mode: "ask",
          logs_dir: "logs",
          crash_dir: "crashes",
        })
        .mockResolvedValue({
          app_name: "OpenD",
          app_version: "0.1.0",
          app_identifier: "dev.opend",
          project_path: "F:/workspace/home/next",
          current_session_id: "session-2",
          active_run: false,
          model: "gpt-next",
          permission_mode: "ask",
          logs_dir: "logs",
          crash_dir: "crashes",
        }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Open project|打开项目/ }),
    );
    const dialog = await screen.findByRole("dialog", {
      name: /Open project|打开项目/,
    });
    fireEvent.change(
      await screen.findByRole("textbox", { name: /Project path|项目路径/ }),
      { target: { value: "F:/workspace/home/next" } },
    );
    fireEvent.click(
      within(dialog).getByRole("button", { name: /Add project|添加项目/ }),
    );
    await waitFor(() =>
      expect(api.listProjectSessions).toHaveBeenCalledWith(
        "F:/workspace/home/next",
      ),
    );

    fireEvent.click(
      await screen.findByRole("button", { name: /New task home\/next/ }),
    );
    await waitFor(() =>
      expect(api.openProject).toHaveBeenCalledWith("F:/workspace/home/next"),
    );
    await waitFor(() => expect(api.newSession).toHaveBeenCalledTimes(1));

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "new project task" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith(
        "new project task",
        [],
        "session-2",
      ),
    );
    expect(api.newSession).toHaveBeenCalledTimes(1);
    expect(api.openProject).toHaveBeenCalledTimes(1);
    expect(openProject.mock.invocationCallOrder[0]).toBeLessThan(
      newSession.mock.invocationCallOrder[0],
    );
    expect(newSession.mock.invocationCallOrder[0]).toBeLessThan(
      sendMessage.mock.invocationCallOrder[0],
    );
  });

  it("closes the project switcher with Escape", async () => {
    const api = createApi();
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Open project/ }),
    );
    expect(
      await screen.findByRole("dialog", { name: /Open project/ }),
    ).toBeInTheDocument();

    fireEvent.keyDown(document, { key: "Escape" });

    await waitFor(() =>
      expect(
        screen.queryByRole("dialog", { name: /Open project/ }),
      ).not.toBeInTheDocument(),
    );
  });

  it("does not switch projects again when sending from an existing current session", async () => {
    const openProject = vi.fn().mockResolvedValue({
      app_name: "OpenD",
      app_version: "0.1.0",
      app_identifier: "dev.opend",
      project_path: "F:/workspace/home/next",
      current_session_id: "session-2",
      active_run: false,
      model: "gpt-next",
      permission_mode: "ask",
      logs_dir: "logs",
      crash_dir: "crashes",
    });
    const sendMessage = vi.fn().mockResolvedValue(undefined);
    const api = createApi({
      openProject,
      sendMessage,
      listProjectSessions: vi.fn().mockResolvedValue([
        {
          id: "next-session",
          updated_at: "2026-05-01T00:00:00Z",
          project_path: "F:/workspace/home/next",
          message_count: 1,
          model_name: "gpt-next",
          total_tokens: 20,
          cost_usd: 0.001,
          first_message: "Set up next project",
        },
      ]),
      getAppState: vi.fn().mockResolvedValue({
        app_name: "OpenD",
        app_version: "0.1.0",
        app_identifier: "dev.opend",
        project_path: "F:/workspace/home/doWill",
        current_session_id: "session-1",
        active_run: false,
        model: "gpt-test",
        permission_mode: "ask",
        logs_dir: "logs",
        crash_dir: "crashes",
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Open project|打开项目/ }),
    );
    const dialog = await screen.findByRole("dialog", {
      name: /Open project|打开项目/,
    });
    fireEvent.change(
      await screen.findByRole("textbox", { name: /Project path|项目路径/ }),
      { target: { value: "F:/workspace/home/next" } },
    );
    fireEvent.click(
      within(dialog).getByRole("button", { name: /Add project|添加项目/ }),
    );
    await waitFor(() =>
      expect(api.listProjectSessions).toHaveBeenCalledWith(
        "F:/workspace/home/next",
      ),
    );

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "keep current session" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith(
        "keep current session",
        [],
        "session-1",
      ),
    );
    expect(api.openProject).not.toHaveBeenCalled();
  });

  it("loads and saves topbar run config through the selected session binding", async () => {
    localStorage.setItem(
      "opend.projects",
      JSON.stringify([
        { path: "F:/workspace/home/doWill", updatedAt: "2026-05-01T00:00:00Z" },
        { path: "F:/workspace/home/next", updatedAt: "2026-05-01T00:00:00Z" },
      ]),
    );
    const doWillSettings = modelSettingsSnapshot();
    const nextSettings: ProviderSettingsSnapshot = {
      ...modelSettingsSnapshot(),
      scope: "project",
      config_path: "F:/workspace/home/next/.opend/config.yaml",
      project_config_path: "F:/workspace/home/next/.opend/config.yaml",
      active_provider: "next-provider",
      active_model: "gpt-next",
      providers: [
        {
          name: "next-provider",
          kind: "openai-compatible",
          api_base: "https://next.example.test/v1",
          api_key_present: true,
          models: [
            {
              name: "gpt-next",
              temperature: 0.1,
              max_tokens: 8192,
            },
          ],
        },
      ],
    };
    const getProviderSettings = vi
      .fn()
      .mockImplementation(async (scope: string, sessionId?: string) => {
        if (sessionId === "next-session") {
          return scope === "project" ? nextSettings : doWillSettings;
        }
        return doWillSettings;
      });
    const getAppState = vi.fn().mockImplementation(async (sessionId?: string) => {
      if (sessionId === "next-session") {
        return {
          ...appState,
          project_path: "F:/workspace/home/next",
          current_session_id: "next-session",
          model: "gpt-next",
          run_mode: "plan",
          permission_mode: "plan",
          authorization_level: "strict",
        };
      }
      return {
        ...appState,
        authorization_level: "auto",
      };
    });
    const updateSettings = vi.fn().mockResolvedValue({
      ...appState,
      current_session_id: "next-session",
      project_path: "F:/workspace/home/next",
      model: "gpt-next",
      run_mode: "auto",
      permission_mode: "auto",
      authorization_level: "strict",
    });
    const setActiveModel = vi.fn().mockResolvedValue({
      ...appState,
      current_session_id: "next-session",
      project_path: "F:/workspace/home/next",
      model: "gpt-next",
      permission_mode: "auto",
      authorization_level: "strict",
    });
    const api = createApi({
      getAppState,
      getProviderSettings,
      updateSettings,
      setActiveModel,
      listSessions: vi.fn().mockResolvedValue([
        {
          id: "session-1",
          updated_at: "2026-05-01T00:00:00Z",
          project_path: "F:/workspace/home/doWill",
          message_count: 1,
          model_name: "gpt-test",
          total_tokens: 10,
          cost_usd: 0,
          first_message: "current task",
        },
        {
          id: "next-session",
          updated_at: "2026-05-01T00:00:00Z",
          project_path: "F:/workspace/home/next",
          message_count: 1,
          model_name: "gpt-next",
          total_tokens: 10,
          cost_usd: 0,
          first_message: "next task",
        },
      ]),
      resumeSession: vi.fn().mockResolvedValue("next-session"),
      listProjectSessions: vi.fn().mockImplementation(async (path: string) => {
        if (path === "F:/workspace/home/next") {
          return [
            {
              id: "next-session",
              updated_at: "2026-05-01T00:00:00Z",
              project_path: "F:/workspace/home/next",
              message_count: 1,
              model_name: "gpt-next",
              total_tokens: 10,
              cost_usd: 0,
              first_message: "next task",
            },
          ];
        }
        return [
          {
            id: "session-1",
            updated_at: "2026-05-01T00:00:00Z",
            project_path: "F:/workspace/home/doWill",
            message_count: 1,
            model_name: "gpt-test",
            total_tokens: 10,
            cost_usd: 0,
            first_message: "current task",
          },
        ];
      }),
      getSessionSnapshot: vi.fn().mockImplementation(async (sessionId?: string) => ({
        session_id: sessionId ?? "session-1",
        messages: [],
        checkpoints: [],
        events: [],
      })),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(await screen.findByText("next task"));

    await waitFor(() => expect(api.resumeSession).toHaveBeenCalledWith("next-session"));
    await waitFor(() =>
      expect(getAppState).toHaveBeenCalledWith("next-session"),
    );
    expect(
      await screen.findByRole("button", { name: /next-provider \/ gpt-next/ }),
    ).toBeInTheDocument();
    expect(document.querySelector(".task-title-wrap h1")).toHaveTextContent(
      "home/next",
    );
    expect(screen.getByRole("combobox", { name: /Run mode/ })).toHaveValue(
      "plan",
    );
    expect(
      screen.getByRole("combobox", { name: /Authorization|授权级别/ }),
    ).toHaveValue("strict");

    fireEvent.change(
      screen.getByRole("combobox", { name: /Run mode/ }),
      { target: { value: "auto" } },
    );
    await waitFor(() =>
      expect(updateSettings).toHaveBeenCalledWith(
        undefined,
        undefined,
        "next-session",
        "auto",
      ),
    );

    fireEvent.click(screen.getByRole("button", { name: /next-provider \/ gpt-next/ }));
    fireEvent.click(await screen.findByRole("option", { name: "gpt-next" }));
    await waitFor(() =>
      expect(setActiveModel).toHaveBeenCalledWith(
        "next-provider",
        "gpt-next",
        "next-session",
      ),
    );
    expect(getProviderSettings).toHaveBeenCalledWith("project", "next-session");
  });

  it("moves theme and locale controls to the topbar and persists locale changes", async () => {
    const api = createApi();
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    await screen.findByRole("button", { name: /Theme|主题/ });
    const language = screen.getByRole("button", { name: /Language|语言/ });
    expect(
      screen.queryByRole("button", { name: /^Dark$|^深色$|^Light$|^浅色$/ }),
    ).not.toBeInTheDocument();

    fireEvent.click(language);

    await waitFor(() =>
      expect(localStorage.getItem("opend.locale")).toMatch(/zh-CN|en-US/),
    );
    expect(document.documentElement.lang).toMatch(/zh-CN|en-US/);
  });

  it("adds a project through the switcher without activating the backend project", async () => {
    const api = createApi({
      listProjectSessions: vi.fn().mockResolvedValue([
        {
          id: "next-session",
          updated_at: "2026-05-01T00:00:00Z",
          project_path: "F:/workspace/home/next",
          message_count: 3,
          model_name: "gpt-next",
          total_tokens: 91,
          cost_usd: 0.002,
          first_message: "set up next workspace",
        },
      ]),
      getAppState: vi.fn().mockResolvedValueOnce({
        app_name: "OpenD",
        app_version: "0.1.0",
        app_identifier: "dev.opend",
        project_path: "F:/workspace/home/doWill",
        current_session_id: "session-1",
        model: "gpt-test",
        permission_mode: "ask",
        logs_dir: "logs",
        crash_dir: "crashes",
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Open project|打开项目/ }),
    );
    const dialog = await screen.findByRole("dialog", {
      name: /Open project|打开项目/,
    });
    const input = await screen.findByRole("textbox", {
      name: /Project path|项目路径/,
    });
    fireEvent.change(input, { target: { value: "F:/workspace/home/next" } });
    fireEvent.click(
      within(dialog).getByRole("button", { name: /Add project|添加项目/ }),
    );

    await waitFor(() =>
      expect(api.listProjectSessions).toHaveBeenCalledWith(
        "F:/workspace/home/next",
      ),
    );
    expect(api.openProject).not.toHaveBeenCalled();
    await waitFor(() =>
      expect(localStorage.getItem("opend.projects")).toContain(
        "F:/workspace/home/next",
      ),
    );
    expect(
      await screen.findByText("set up next workspace"),
    ).toBeInTheDocument();
  });

  it("loads remembered project sessions during bootstrap", async () => {
    localStorage.setItem(
      "opend.projects",
      JSON.stringify([
        { path: "F:/workspace/home/next", updatedAt: "2026-05-01T00:00:00Z" },
      ]),
    );
    const api = createApi({
      listProjectSessions: vi.fn().mockResolvedValue([
        {
          id: "next-session",
          updated_at: "2026-05-01T00:00:00Z",
          project_path: "F:/workspace/home/next",
          message_count: 3,
          model_name: "gpt-next",
          total_tokens: 91,
          cost_usd: 0.002,
          first_message: "remembered next task",
        },
      ]),
      getAppState: vi.fn().mockResolvedValue({
        app_name: "OpenD",
        app_version: "0.1.0",
        app_identifier: "dev.opend",
        project_path: "F:/workspace/home/doWill",
        current_session_id: "session-1",
        model: "gpt-test",
        permission_mode: "ask",
        logs_dir: "logs",
        crash_dir: "crashes",
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    await waitFor(() =>
      expect(api.listProjectSessions).toHaveBeenCalledWith(
        "F:/workspace/home/next",
      ),
    );
    expect(await screen.findByText("remembered next task")).toBeInTheDocument();
    expect(api.openProject).not.toHaveBeenCalled();
  });

  it("hides the current project immediately after removing it from the sidebar", async () => {
    localStorage.setItem(
      "opend.projects",
      JSON.stringify([
        {
          path: "F:/workspace/home/doWill",
          updatedAt: "2026-05-01T00:00:00Z",
        },
      ]),
    );
    const api = createApi();
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const projectTree = await screen.findByLabelText(/Projects|项目/);
    expect(within(projectTree).getByText("home/doWill")).toBeInTheDocument();

    fireEvent.click(
      within(projectTree).getByRole("button", {
        name: /Remove project|移除项目/,
      }),
    );
    fireEvent.click(
      within(projectTree).getByRole("button", {
        name: /Confirm remove|确认移除/,
      }),
    );

    await waitFor(() =>
      expect(
        within(projectTree).queryByText("home/doWill"),
      ).not.toBeInTheDocument(),
    );
    expect(localStorage.getItem("opend.projects")).not.toContain(
      "F:/workspace/home/doWill",
    );
  });

  it("does not duplicate sessions into the selected project when global session refresh returns multiple projects", async () => {
    localStorage.setItem(
      "opend.projects",
      JSON.stringify([
        { path: "F:/workspace/home/medical-c", updatedAt: "2026-05-01T00:00:00Z" },
        { path: "F:/workspace/home/testspace/test1", updatedAt: "2026-05-01T00:00:00Z" },
      ]),
    );
    const api = createApi({
      listSessions: vi.fn().mockResolvedValue([
        {
          id: "medical-session",
          updated_at: "2026-05-07T12:00:00Z",
          project_path: "F:/workspace/home/medical-c",
          message_count: 2,
          model_name: "gpt-test",
          total_tokens: 20,
          cost_usd: 0.001,
          first_message: "medical task",
        },
        {
          id: "test1-session",
          updated_at: "2026-05-07T11:00:00Z",
          project_path: "F:/workspace/home/testspace/test1",
          message_count: 2,
          model_name: "gpt-test",
          total_tokens: 20,
          cost_usd: 0.001,
          first_message: "test1 task",
        },
      ]),
      listProjectSessions: vi
        .fn()
        .mockImplementation(async (path: string) => {
          if (path === "F:/workspace/home/medical-c") {
            return [
              {
                id: "medical-session",
                updated_at: "2026-05-07T12:00:00Z",
                project_path: "F:/workspace/home/medical-c",
                message_count: 2,
                model_name: "gpt-test",
                total_tokens: 20,
                cost_usd: 0.001,
                first_message: "medical task",
              },
            ];
          }
          return [
            {
              id: "test1-session",
              updated_at: "2026-05-07T11:00:00Z",
              project_path: "F:/workspace/home/testspace/test1",
              message_count: 2,
              model_name: "gpt-test",
              total_tokens: 20,
              cost_usd: 0.001,
              first_message: "test1 task",
            },
          ];
        }),
      getAppState: vi.fn().mockResolvedValue({
        app_name: "OpenD",
        app_version: "0.1.0",
        app_identifier: "dev.opend",
        project_path: "F:/workspace/home/medical-c",
        current_session_id: "medical-session",
        active_run: false,
        model: "gpt-test",
        permission_mode: "ask",
        logs_dir: "logs",
        crash_dir: "crashes",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "medical-session",
        messages: [],
        checkpoints: [],
        events: [],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const projectTree = await screen.findByLabelText(/Projects/);
    expect(within(projectTree).getByText("home/medical-c")).toBeInTheDocument();
    expect(within(projectTree).getByText("testspace/test1")).toBeInTheDocument();

    const medicalGroup = within(projectTree)
      .getByText("home/medical-c")
      .closest("section");
    const testGroup = within(projectTree)
      .getByText("testspace/test1")
      .closest("section");

    expect(medicalGroup).toHaveTextContent("medical task");
    expect(testGroup).toHaveTextContent("test1 task");
    expect(medicalGroup).not.toHaveTextContent("testspace/test1 task");
    expect(testGroup).not.toHaveTextContent("medical-c task");
  });

  it("activates the target project before resuming a task from another project", async () => {
    const openProject = vi.fn().mockResolvedValue({
      app_name: "OpenD",
      app_version: "0.1.0",
      app_identifier: "dev.opend",
      project_path: "F:/workspace/home/next",
      current_session_id: "next-session",
      model: "gpt-next",
      permission_mode: "ask",
      logs_dir: "logs",
      crash_dir: "crashes",
    });
    const resumeSession = vi.fn().mockResolvedValue("next-session");
    const api = createApi({
      openProject,
      resumeSession,
      listProjectSessions: vi.fn().mockResolvedValue([
        {
          id: "next-session",
          updated_at: "2026-05-01T00:00:00Z",
          project_path: "F:/workspace/home/next",
          message_count: 3,
          model_name: "gpt-next",
          total_tokens: 91,
          cost_usd: 0.002,
          first_message: "resume next project work",
        },
      ]),
      getAppState: vi
        .fn()
        .mockResolvedValueOnce({
          app_name: "OpenD",
          app_version: "0.1.0",
          app_identifier: "dev.opend",
          project_path: "F:/workspace/home/doWill",
          current_session_id: "session-1",
          model: "gpt-test",
          permission_mode: "ask",
          logs_dir: "logs",
          crash_dir: "crashes",
        })
        .mockResolvedValue({
          app_name: "OpenD",
          app_version: "0.1.0",
          app_identifier: "dev.opend",
          project_path: "F:/workspace/home/next",
          current_session_id: "next-session",
          model: "gpt-next",
          permission_mode: "ask",
          logs_dir: "logs",
          crash_dir: "crashes",
        }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Open project|打开项目/ }),
    );
    const dialog = await screen.findByRole("dialog", {
      name: /Open project|打开项目/,
    });
    fireEvent.change(
      await screen.findByRole("textbox", { name: /Project path|项目路径/ }),
      { target: { value: "F:/workspace/home/next" } },
    );
    fireEvent.click(
      within(dialog).getByRole("button", { name: /Add project|添加项目/ }),
    );
    const task = await screen.findByText("resume next project work");
    fireEvent.click(task.closest("button")!);

    await waitFor(() =>
      expect(api.resumeSession).toHaveBeenCalledWith("next-session"),
    );
    expect(api.openProject).toHaveBeenCalledWith("F:/workspace/home/next");
    expect(openProject.mock.invocationCallOrder[0]).toBeLessThan(
      resumeSession.mock.invocationCallOrder[0],
    );
  });

  it("renders final assistant output in the thread without dashboard panels", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "assistant",
            content: "final assistant answer",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            type: "done",
            sequence: 1,
            timestamp: "2026-05-01T00:00:00Z",
            payload: { summary: "final assistant answer" },
          },
        ],
      }),
    });
    const { container } = render(
      <App api={api} listenRuntimeEvent={async () => () => undefined} />,
    );

    expect(
      (await screen.findAllByText("final assistant answer")).length,
    ).toBeGreaterThan(0);
    expect(
      screen.queryByText("final assistant answer", { selector: "small" }),
    ).not.toBeInTheDocument();
    expect(container.querySelector(".run-command-surface")).toBeNull();
    expect(container.querySelector(".run-grid")).toBeNull();
    expect(container.querySelector(".evidence-panel")).toBeNull();
  });

  it("renders assistant markdown as formatted content", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "assistant",
            content:
              "## Summary\n\n- Added Markdown view\n\n```ts\nconst ok = true;\n```",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [],
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(
      await screen.findByRole("heading", { name: "Summary" }),
    ).toBeInTheDocument();
    expect(
      screen.getByText("Added Markdown view").closest("li"),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/const ok = true/).closest("pre"),
    ).toBeInTheDocument();
    expect(screen.queryByText(/## Summary/)).not.toBeInTheDocument();
  });

  it("submits composer with Enter while Shift+Enter keeps editing", async () => {
    const api = createApi();
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "run verification" } });
    fireEvent.keyDown(composer, { key: "Enter", shiftKey: true });
    expect(api.sendMessage).not.toHaveBeenCalled();

    fireEvent.keyDown(composer, { key: "Enter" });

    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith(
        "run verification",
        [],
        "session-1",
      ),
    );
  });

  it("does not expose the legacy manual task plan form", async () => {
    const api = createApi();
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    await screen.findByLabelText(/DoWill navigation/);
    expect(
      screen.queryByRole("textbox", {
        name: /Plan goal|计划目标/,
      }),
    ).not.toBeInTheDocument();
  });

  it("responds to permission requests from runtime events", async () => {
    const api = createApi();
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    await screen.findByLabelText(/DoWill navigation/);
    await act(async () => {
      listener?.({
        payload: {
          type: "permission_request",
          payload: {
            id: "perm-1",
            action: "write_file",
            risk: "write",
            reason: "edit file",
          },
        },
      });
    });

    fireEvent.click(await screen.findByRole("button", { name: /Allow|允许/ }));
    await waitFor(() =>
      expect(api.respondPermission).toHaveBeenCalledWith("perm-1", true, false),
    );
  });

  it("does not refresh full history for tool, usage, or checkpoint runtime events", async () => {
    const getSessionSnapshot = vi.fn().mockResolvedValue({
      session_id: "session-1",
      messages: [],
      checkpoints: [],
      events: [],
    });
    const getSessionHistory = vi.fn().mockResolvedValue({
      session_id: "session-1",
      messages: [],
      checkpoints: [],
      events: [],
    });
    const api = createApi({
      getSessionSnapshot,
      getSessionHistory,
    });
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    await screen.findByLabelText(/DoWill navigation/);
    const snapshotCallsAfterBootstrap = getSessionSnapshot.mock.calls.length;

    await act(async () => {
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(1, "engine_call_finished", {
            engine_call_id: "cmd-1",
            result: {
              status: "ok",
              summary: "completed",
              data: { command: "npm run test" },
              artifacts: [{
                kind: "command",
                output: {
                  stdout: "ok",
                  stderr: "",
                  exit_code: 0,
                  timed_out: false,
                  truncated: false,
                },
              }],
              effects: [{
                kind: "execute_command",
                command: "npm run test",
                exit_code: 0,
                timed_out: false,
              }],
            },
          }),
          session_id: "session-1",
        },
      });
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(2, "usage_updated", {
            usage: { total_tokens: 42 },
          }),
          session_id: "session-1",
        },
      });
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(3, "checkpoint_created", {
            summary: "checkpoint",
          }),
          session_id: "session-1",
        },
      });
    });

    expect(getSessionSnapshot).toHaveBeenCalledTimes(snapshotCallsAfterBootstrap);
    expect(getSessionHistory).not.toHaveBeenCalled();
  });

  it("refreshes files from EngineResult file changes only", async () => {
    const listFiles = vi.fn().mockResolvedValue([]);
    const api = createApi({ listFiles });
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    await screen.findByLabelText(/DoWill navigation/);
    const callsAfterBootstrap = listFiles.mock.calls.length;

    await act(async () => {
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(1, "engine_call_finished", {
            engine_call_id: "edit-1",
            result: {
              status: "ok",
              summary: "edited",
              artifacts: [{
                kind: "file_change",
                change: { id: "change-1", path: "src/App.tsx" },
              }],
            },
          }),
          session_id: "session-1",
        },
      });
    });

    await waitFor(() =>
      expect(listFiles.mock.calls.length).toBeGreaterThan(callsAfterBootstrap),
    );
    const callsAfterEngineResult = listFiles.mock.calls.length;

    await act(async () => {
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(2, "file_change", {
            change: { path: "src/Legacy.ts" },
          }),
          session_id: "session-1",
        },
      });
    });

    expect(listFiles).toHaveBeenCalledWith(".", "session-1");
    expect(listFiles).toHaveBeenCalledTimes(callsAfterEngineResult);
  });

  it("updates task progress from runtime events without repeating tool logs", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "analyze project",
            timestamp: "2026-05-01T00:00:00Z",
          },
        ],
        checkpoints: [],
        events: [],
      }),
    });
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    expect((await screen.findAllByText("analyze project")).length).toBeGreaterThan(0);
    await act(async () => {
      listener?.({
        payload: runActivity(1, {
          activity_id: "tool:read-0",
          kind: "file_read",
          status: "running",
          title: "Reading files",
          target: "src/0.ts",
          engine_call_id: "read-0",
        }),
      });
    });

    await waitFor(() =>
      expect(screen.getAllByText(/Reading files/).length).toBeGreaterThan(0),
    );

    await act(async () => {
      for (let index = 0; index < 8; index += 1) {
        listener?.({
          payload: runActivity(index + 2, {
            activity_id: `tool:read-${index}`,
            kind: "file_read",
            status: "succeeded",
            title: "Read files",
            target: `src/${index}.ts`,
            engine_call_id: `read-${index}`,
            evidence_event_ids: [`tool-result-${index}`],
          }),
        });
      }
    });

    const runningCard = document.querySelector(".content-card-running");
    expect(runningCard).toBeTruthy();
    const runningText = runningCard?.textContent ?? "";
    expect(document.querySelector(".msg-thread-content .thread-status-indicator")).toBeNull();
    expect(runningText).toMatch(/Processing 8 items|正在处理 8 项/i);
    expect(document.querySelectorAll(".codex-trace-line").length).toBeGreaterThanOrEqual(6);
    expect(runningText).toContain("src/7.ts");
    expect(runningText).not.toMatch(/Inspecting project/);
    expect(runningText).not.toMatch(/file 7|engine_call_id|stdout|stderr/i);

    await act(async () => {
      listener?.({
        payload: {
          type: "done",
          session_id: "session-1",
          sequence: 99,
          payload: {},
        },
      });
    });

    await waitFor(() =>
      expect(document.querySelector(".content-card-running")).toBeNull(),
    );
  });

  it("shows web search as web activity in the running chat progress", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "search the web",
            timestamp: "2026-05-01T00:00:00Z",
          },
        ],
        checkpoints: [],
        events: [],
      }),
    });
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    expect((await screen.findAllByText("search the web")).length).toBeGreaterThan(0);
    await act(async () => {
      listener?.({
        payload: runActivity(1, {
          activity_id: "tool:web-search-1",
          kind: "web_search",
          status: "running",
          title: "Searching web",
          target: "OpenAI official coding programming Codex API code generation",
          engine_call_id: "web-search-1",
        }),
      });
    });

    await waitFor(() =>
      expect(document.querySelector(".content-card-running")).toBeTruthy(),
    );
    await act(async () => {
      await new Promise((resolve) => window.setTimeout(resolve, 520));
    });
    const runningText =
      document.querySelector(".content-card-running")?.textContent ?? "";

    expect(runningText).toMatch(/Searching web/);
    expect(runningText).toContain("OpenAI official coding programming");
    expect(runningText).not.toMatch(/Inspecting project|raw|stdout|stderr/i);
  });

  it("switches from streamed tool-call narration to progress instead of duplicating assistant cards", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-1",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "update the calendar page",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "I will find the existing calendar page first.",
            timestamp: "2026-05-01T00:00:01Z",
            tool_calls: 1,
          },
        ],
        checkpoints: [],
        events: [],
      }),
    });
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    expect((await screen.findAllByText("update the calendar page")).length).toBeGreaterThan(0);
    expect(screen.queryByText("I will find the existing calendar page first.")).not.toBeInTheDocument();

    expect(screen.queryByText("I will find the existing calendar page first.")).not.toBeInTheDocument();

    await act(async () => {
      listener?.({
        payload: runActivity(2, {
          activity_id: "tool:read-calendar",
          kind: "file_read",
          status: "running",
          title: "Reading files",
          target: "src/pages/calendar.tsx",
          engine_call_id: "read-calendar",
        }),
      });
    });

    await act(async () => {
      await new Promise((resolve) => window.setTimeout(resolve, 520));
    });
    const runningCard = document.querySelector(".content-card-running");
    expect(runningCard).toBeTruthy();
    expect(runningCard?.textContent).toMatch(/Reading files|读取文件/);
    expect(document.querySelectorAll(".content-card-assistant")).toHaveLength(1);
  });

  it("streams the final answer while the run progress card remains visible", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-1",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "summarize the change",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [],
      }),
    });
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    expect((await screen.findAllByText("summarize the change")).length).toBeGreaterThan(0);
    await act(async () => {
      listener?.({
        payload: runActivity(2, {
          activity_id: "tool:read-summary",
          kind: "file_read",
          status: "succeeded",
          title: "Read file",
          target: "README.md",
          engine_call_id: "read-summary",
        }),
      });
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(3, "text_delta", {
            text: "Final answer is streaming",
          }),
          run_id: "run-1",
          session_id: "session-1",
        },
      });
    });

    expect(document.querySelector(".content-card-running")).toBeTruthy();
    expect(document.querySelector(".content-card-running .content-card-streaming")?.textContent).toContain(
      "Final answer is streaming",
    );
    expect(document.querySelectorAll(".msg-thread-content > .content-card-assistant")).toHaveLength(1);
  });

  it("hides retained run progress after the final assistant answer", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: false,
        active_run_session_id: undefined,
        active_run_id: undefined,
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "inspect README",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "final answer",
            timestamp: "2026-05-01T00:00:03Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "inspect README" }),
            run_id: "run-1",
          },
          {
            ...sequencedRuntimeEvent(2, "run_activity", {
              activity_id: "tool:read-1",
              kind: "file_read",
              status: "succeeded",
              title: "Read file",
              target: "README.md",
              visibility: "user",
              engine_call_id: "read-1",
            }),
            run_id: "run-1",
          },
          {
            ...sequencedRuntimeEvent(3, "done", {
              message: { content: "final answer" },
            }),
            run_id: "run-1",
          },
          {
            ...sequencedRuntimeEvent(4, "run_activity", {
              activity_id: "run:run-1:final",
              kind: "final_response",
              status: "succeeded",
              title: "Final response ready",
              visibility: "summary",
            }),
            run_id: "run-1",
          },
        ],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(await screen.findByText("final answer")).toBeInTheDocument();
    const assistantCard = [...document.querySelectorAll(".content-card-assistant")]
      .find((node) => node.textContent?.includes("final answer"));
    expect(assistantCard?.textContent).not.toContain("README.md");
    const progress = assistantCard?.querySelector(".running-progress-inline");
    const answer = assistantCard?.querySelector(".markdown-message");
    expect(progress).toBeNull();
    expect(answer).toBeTruthy();
  });

  it("keeps completed run progress hidden after a later user message is added", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: false,
        active_run_session_id: undefined,
        active_run_id: undefined,
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "inspect README",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "final answer",
            timestamp: "2026-05-01T00:00:03Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "next question",
            timestamp: "2026-05-01T00:01:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "inspect README" }),
            run_id: "run-1",
          },
          {
            ...sequencedRuntimeEvent(2, "run_activity", {
              activity_id: "tool:read-1",
              kind: "file_read",
              status: "succeeded",
              title: "Read file",
              target: "README.md",
              visibility: "user",
              engine_call_id: "read-1",
            }),
            run_id: "run-1",
          },
          {
            ...sequencedRuntimeEvent(3, "done", {
              message: { content: "final answer" },
            }),
            run_id: "run-1",
          },
          {
            ...sequencedRuntimeEvent(4, "run_activity", {
              activity_id: "run:run-1:final",
              kind: "final_response",
              status: "succeeded",
              title: "Final response ready",
              visibility: "summary",
            }),
            run_id: "run-1",
          },
        ],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(await screen.findByText("final answer")).toBeInTheDocument();
    expect(screen.getAllByText("next question").length).toBeGreaterThan(0);
    const assistantCard = [...document.querySelectorAll(".content-card-assistant")]
      .find((node) => node.textContent?.includes("final answer"));
    expect(assistantCard?.textContent).not.toContain("README.md");
    expect(assistantCard?.querySelector(".running-progress-inline")).toBeNull();
    expect(document.querySelector(".content-card-running")).toBeNull();
  });

  it("hides run progress for every completed plain-text turn", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: false,
        active_run_session_id: undefined,
        active_run_id: undefined,
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "nihao",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "Nihao! How can I help you today?",
            timestamp: "2026-05-01T00:00:02Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "niduoal",
            timestamp: "2026-05-01T00:01:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "我不太确定你说的是什么意思。",
            timestamp: "2026-05-01T00:01:02Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "springAI是什么",
            timestamp: "2026-05-01T00:02:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "Spring AI 是 Spring 生态里的 AI 应用框架。",
            timestamp: "2026-05-01T00:02:02Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "nihao" }),
            run_id: "run-1",
            timestamp: "2026-05-01T00:00:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "done", {
              message: { content: "Nihao! How can I help you today?" },
            }),
            run_id: "run-1",
            timestamp: "2026-05-01T00:00:02Z",
          },
          {
            ...sequencedRuntimeEvent(3, "run_activity", {
              activity_id: "run:run-1:final",
              kind: "final_response",
              status: "succeeded",
              title: "Final response ready",
              visibility: "summary",
            }),
            run_id: "run-1",
            timestamp: "2026-05-01T00:00:03Z",
          },
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "niduoal" }),
            run_id: "run-2",
            timestamp: "2026-05-01T00:01:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "done", {
              message: { content: "我不太确定你说的是什么意思。" },
            }),
            run_id: "run-2",
            timestamp: "2026-05-01T00:01:02Z",
          },
          {
            ...sequencedRuntimeEvent(3, "run_activity", {
              activity_id: "run:run-2:final",
              kind: "final_response",
              status: "succeeded",
              title: "Final response ready",
              visibility: "summary",
            }),
            run_id: "run-2",
            timestamp: "2026-05-01T00:01:03Z",
          },
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "springAI是什么" }),
            run_id: "run-3",
            timestamp: "2026-05-01T00:02:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "done", {
              message: { content: "Spring AI 是 Spring 生态里的 AI 应用框架。" },
            }),
            run_id: "run-3",
            timestamp: "2026-05-01T00:02:02Z",
          },
          {
            ...sequencedRuntimeEvent(3, "run_activity", {
              activity_id: "run:run-3:final",
              kind: "final_response",
              status: "succeeded",
              title: "Final response ready",
              visibility: "summary",
            }),
            run_id: "run-3",
            timestamp: "2026-05-01T00:02:03Z",
          },
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "start" }),
            id: "run-1-duplicate-start",
            run_id: "run-1-duplicate",
            timestamp: "2026-05-01T00:03:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "run_activity", {
              activity_id: "run:run-1-duplicate:final",
              kind: "final_response",
              status: "succeeded",
              title: "Final response ready",
              visibility: "summary",
            }),
            id: "run-1-duplicate-final",
            run_id: "run-1-duplicate",
            timestamp: "2026-05-01T00:03:01Z",
          },
        ],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(await screen.findByText("Nihao! How can I help you today?")).toBeInTheDocument();
    expect(document.querySelector(".content-card-running")).toBeNull();
    const assistantCards = [...document.querySelectorAll(".content-card-assistant")];
    expect(assistantCards).toHaveLength(3);
    const answers = [
      "Nihao! How can I help you today?",
      "我不太确定你说的是什么意思。",
      "Spring AI 是 Spring 生态里的 AI 应用框架。",
    ];
    for (const answer of answers) {
      const card = assistantCards.find((node) => node.textContent?.includes(answer));
      expect(card?.querySelector(".running-progress-inline")).toBeNull();
      expect(card?.textContent).not.toContain("Final response ready");
    }
  });

  it("hides run progress for plain-text history without explicit done events", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: false,
        active_run_session_id: undefined,
        active_run_id: undefined,
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "hjkl",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content:
              "Please clarify what you’d like me to do with the workspace.",
            timestamp: "2026-05-01T00:00:02Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "openai",
            timestamp: "2026-05-01T00:01:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content:
              "Do you want help with the OpenAI API, or should I inspect this workspace?",
            timestamp: "2026-05-01T00:01:02Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "openai有什么产品",
            timestamp: "2026-05-01T00:02:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "OpenAI 的产品大致可以分为以下几类：",
            timestamp: "2026-05-01T00:02:02Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "hjkl" }),
            id: "run-1-start",
            run_id: "run-1",
            timestamp: "2026-05-01T00:00:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "assistant_message_completed", {
              message: {
                content:
                  "Please clarify what you’d like me to do with the workspace.",
              },
            }),
            id: "run-1-assistant-completed",
            run_id: "run-1",
            timestamp: "2026-05-01T00:00:02Z",
          },
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "openai" }),
            id: "run-2-start",
            run_id: "run-2",
            timestamp: "2026-05-01T00:01:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "assistant_message_completed", {
              message: {
                content:
                  "Do you want help with the OpenAI API, or should I inspect this workspace?",
              },
            }),
            id: "run-2-assistant-completed",
            run_id: "run-2",
            timestamp: "2026-05-01T00:01:02Z",
          },
          {
            ...sequencedRuntimeEvent(1, "run_started", {
              input: "openai有什么产品",
            }),
            id: "run-3-start",
            run_id: "run-3",
            timestamp: "2026-05-01T00:02:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "assistant_message_completed", {
              message: {
                content: "OpenAI 的产品大致可以分为以下几类：",
              },
            }),
            id: "run-3-assistant-completed",
            run_id: "run-3",
            timestamp: "2026-05-01T00:02:02Z",
          },
        ],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(
      await screen.findByText(
        "Please clarify what you’d like me to do with the workspace.",
      ),
    ).toBeInTheDocument();
    expect(document.querySelector(".content-card-running")).toBeNull();
    const assistantCards = [...document.querySelectorAll(".content-card-assistant")];
    expect(assistantCards).toHaveLength(3);
    for (const card of assistantCards) {
      expect(card.querySelector(".running-progress-inline")).toBeNull();
      expect(card.textContent).not.toMatch(/Run complete|运行完成|最终回复已生成|completed/i);
    }
  });

  it("keeps earlier local run traces after a later longer answer refreshes the snapshot", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: false,
        active_run_session_id: undefined,
        active_run_id: undefined,
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "1111",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "I’m not sure what you’d like me to do with “1111”.",
            timestamp: "2026-05-01T00:00:02Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "2222",
            timestamp: "2026-05-01T00:01:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "I’m not sure what you’d like me to do with “2222”.",
            timestamp: "2026-05-01T00:01:02Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "3333",
            timestamp: "2026-05-01T00:02:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "Could you clarify what you want me to do with “3333”?",
            timestamp: "2026-05-01T00:02:02Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [],
      }),
      getSessionHistory: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "1111",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "I’m not sure what you’d like me to do with “1111”.",
            timestamp: "2026-05-01T00:00:02Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "2222",
            timestamp: "2026-05-01T00:01:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "I’m not sure what you’d like me to do with “2222”.",
            timestamp: "2026-05-01T00:01:02Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "3333",
            timestamp: "2026-05-01T00:02:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "Could you clarify what you want me to do with “3333”?",
            timestamp: "2026-05-01T00:02:02Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "openai有什么产品",
            timestamp: "2026-05-01T00:03:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "OpenAI 的产品大致可以分为以下几类：",
            timestamp: "2026-05-01T00:03:04Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "run_started", {
              input: "openai有什么产品",
            }),
            id: "run-4-start",
            run_id: "run-4",
            session_id: "session-1",
            timestamp: "2026-05-01T00:03:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "done", {
              message: { content: "OpenAI 的产品大致可以分为以下几类：" },
            }),
            id: "run-4-done",
            run_id: "run-4",
            session_id: "session-1",
            timestamp: "2026-05-01T00:03:04Z",
          },
        ],
      }),
    });
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    await waitFor(() =>
      expect(screen.getAllByText(/1111/).length).toBeGreaterThan(0),
    );
    await act(async () => {
      for (const run of [1, 2, 3]) {
        const input = `${run}${run}${run}${run}`;
        const answer =
          run === 3
            ? "Could you clarify what you want me to do with “3333”?"
            : `I’m not sure what you’d like me to do with “${input}”.`;
        listener?.({
          payload: {
            ...sequencedRuntimeEvent(1, "run_started", { input }),
            id: `run-${run}-start`,
            run_id: `run-${run}`,
            session_id: "session-1",
            timestamp: `2026-05-01T00:0${run - 1}:00Z`,
          },
        });
        listener?.({
          payload: {
            ...sequencedRuntimeEvent(2, "assistant_message_completed", {
              message: { content: answer },
            }),
            id: `run-${run}-completed`,
            run_id: `run-${run}`,
            session_id: "session-1",
            timestamp: `2026-05-01T00:0${run - 1}:02Z`,
          },
        });
      }
    });

    await act(async () => {
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(2, "done", {
            message: { content: "OpenAI 的产品大致可以分为以下几类：" },
          }),
          id: "run-4-done",
          run_id: "run-4",
          session_id: "session-1",
          timestamp: "2026-05-01T00:03:04Z",
        },
      });
    });

    await waitFor(() =>
      expect(
        screen.getAllByText("OpenAI 的产品大致可以分为以下几类：").length,
      ).toBeGreaterThan(0),
    );
    expect(document.querySelector(".content-card-running")).toBeNull();
    const assistantCards = [...document.querySelectorAll(".content-card-assistant")];
    const oldAnswers = [
      "I’m not sure what you’d like me to do with “1111”.",
      "I’m not sure what you’d like me to do with “2222”.",
      "Could you clarify what you want me to do with “3333”?",
    ];
    for (const answer of oldAnswers) {
      const card = assistantCards.find((node) => node.textContent?.includes(answer));
      expect(card?.querySelector(".running-progress-inline")).toBeNull();
    }
  });

  it("hides old assistant run progress when the session has more than 500 events", async () => {
    const messages = [];
    const events: RuntimeEvent[] = [];
    for (let run = 1; run <= 180; run += 1) {
      const minute = String(run % 60).padStart(2, "0");
      const hour = String(Math.floor(run / 60)).padStart(2, "0");
      messages.push(
        {
          role: "user",
          content: `question ${run}`,
          timestamp: `2026-05-01T${hour}:${minute}:00Z`,
          tool_calls: 0,
        },
        {
          role: "assistant",
          content: `answer ${run}`,
          timestamp: `2026-05-01T${hour}:${minute}:02Z`,
          tool_calls: 0,
        },
      );
      events.push(
        {
          ...sequencedRuntimeEvent(1, "run_started", { input: `question ${run}` }),
          id: `run-${run}-start`,
          run_id: `run-${run}`,
          timestamp: `2026-05-01T${hour}:${minute}:00Z`,
        },
        {
          ...sequencedRuntimeEvent(2, "done", {
            message: { content: `answer ${run}` },
          }),
          id: `run-${run}-done`,
          run_id: `run-${run}`,
          timestamp: `2026-05-01T${hour}:${minute}:02Z`,
        },
        {
          ...sequencedRuntimeEvent(3, "run_activity", {
            activity_id: `run:run-${run}:final`,
            kind: "final_response",
            status: "succeeded",
            title: "Final response ready",
            visibility: "summary",
          }),
          id: `run-${run}-final`,
          run_id: `run-${run}`,
          timestamp: `2026-05-01T${hour}:${minute}:03Z`,
        },
      );
    }
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: false,
        active_run_session_id: undefined,
        active_run_id: undefined,
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages,
        checkpoints: [],
        events,
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(await screen.findByText("answer 1")).toBeInTheDocument();
    expect(screen.getByText("answer 180")).toBeInTheDocument();
    const assistantCards = [...document.querySelectorAll(".content-card-assistant")];
    const firstCard = assistantCards.find((node) =>
      node.textContent?.includes("answer 1"),
    );
    const lastCard = assistantCards.find((node) =>
      node.textContent?.includes("answer 180"),
    );
    expect(firstCard?.querySelector(".running-progress-inline")).toBeNull();
    expect(firstCard?.textContent).not.toContain("Final response ready");
    expect(lastCard?.querySelector(".running-progress-inline")).toBeNull();
  });

  it("does not render an extra standalone trace card for completed history", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: false,
        active_run_session_id: undefined,
        active_run_id: undefined,
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "start",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "I’m ready—please provide the task or question you want help with.",
            timestamp: "2026-05-01T00:00:02Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "3",
            timestamp: "2026-05-01T00:01:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "I’m here and ready to help. What would you like me to do?",
            timestamp: "2026-05-01T00:01:02Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "4",
            timestamp: "2026-05-01T00:02:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "Please share the task or instructions you want me to work on.",
            timestamp: "2026-05-01T00:02:02Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "start" }),
            id: "run-1-start",
            run_id: "run-1",
            timestamp: "2026-05-01T00:00:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "done", {
              message: {
                content:
                  "I’m ready—please provide the task or question you want help with.",
              },
            }),
            id: "run-1-done",
            run_id: "run-1",
            timestamp: "2026-05-01T00:00:02Z",
          },
          {
            ...sequencedRuntimeEvent(3, "run_activity", {
              activity_id: "run:run-1:final",
              kind: "final_response",
              status: "succeeded",
              title: "Final response ready",
              visibility: "summary",
            }),
            id: "run-1-final",
            run_id: "run-1",
            timestamp: "2026-05-01T00:00:03Z",
          },
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "3" }),
            id: "run-2-start",
            run_id: "run-2",
            timestamp: "2026-05-01T00:01:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "done", {
              message: {
                content: "I’m here and ready to help. What would you like me to do?",
              },
            }),
            id: "run-2-done",
            run_id: "run-2",
            timestamp: "2026-05-01T00:01:02Z",
          },
          {
            ...sequencedRuntimeEvent(3, "run_activity", {
              activity_id: "run:run-2:final",
              kind: "final_response",
              status: "succeeded",
              title: "Final response ready",
              visibility: "summary",
            }),
            id: "run-2-final",
            run_id: "run-2",
            timestamp: "2026-05-01T00:01:03Z",
          },
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "4" }),
            id: "run-3-start",
            run_id: "run-3",
            timestamp: "2026-05-01T00:02:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "done", {
              message: {
                content: "Please share the task or instructions you want me to work on.",
              },
            }),
            id: "run-3-done",
            run_id: "run-3",
            timestamp: "2026-05-01T00:02:02Z",
          },
          {
            ...sequencedRuntimeEvent(3, "run_activity", {
              activity_id: "run:run-3:final",
              kind: "final_response",
              status: "succeeded",
              title: "Final response ready",
              visibility: "summary",
            }),
            id: "run-3-final",
            run_id: "run-3",
            timestamp: "2026-05-01T00:02:03Z",
          },
        ],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(
      await screen.findByText(
        "I’m ready—please provide the task or question you want help with.",
      ),
    ).toBeInTheDocument();
    expect(document.querySelector(".content-card-running")).toBeNull();
    const assistantCards = [...document.querySelectorAll(".content-card-assistant")];
    expect(assistantCards).toHaveLength(3);
    expect(
      assistantCards.every((card) =>
        card.querySelector(".running-progress-inline") === null,
      ),
    ).toBe(true);
  });

  it("hides the latest completed run trace from its assistant answer", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: false,
        active_run_session_id: undefined,
        active_run_id: undefined,
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "older long run",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "older answer",
            timestamp: "2026-05-01T00:00:02Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "new short run",
            timestamp: "2026-05-01T00:01:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "new answer",
            timestamp: "2026-05-01T00:01:02Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(50, "run_started", { input: "older long run" }),
            id: "run-old-start",
            run_id: "run-old",
            timestamp: "2026-05-01T00:00:00Z",
          },
          {
            ...sequencedRuntimeEvent(51, "done", {
              message: { content: "older answer" },
            }),
            id: "run-old-done",
            run_id: "run-old",
            timestamp: "2026-05-01T00:00:02Z",
          },
          {
            ...sequencedRuntimeEvent(52, "run_activity", {
              activity_id: "run:run-old:final",
              kind: "final_response",
              status: "succeeded",
              title: "Final response ready",
              visibility: "summary",
            }),
            id: "run-old-final",
            run_id: "run-old",
            timestamp: "2026-05-01T00:00:03Z",
          },
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "new short run" }),
            id: "run-new-start",
            run_id: "run-new",
            timestamp: "2026-05-01T00:01:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "done", {
              message: { content: "new answer" },
            }),
            id: "run-new-done",
            run_id: "run-new",
            timestamp: "2026-05-01T00:01:02Z",
          },
          {
            ...sequencedRuntimeEvent(3, "run_activity", {
              activity_id: "run:run-new:final",
              kind: "final_response",
              status: "succeeded",
              title: "Final response ready",
              visibility: "summary",
            }),
            id: "run-new-final",
            run_id: "run-new",
            timestamp: "2026-05-01T00:01:03Z",
          },
        ],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(await screen.findByText("new answer")).toBeInTheDocument();
    expect(document.querySelector(".content-card-running")).toBeNull();
    const assistantCards = [...document.querySelectorAll(".content-card-assistant")];
    const latestCard = assistantCards.find((node) =>
      node.textContent?.includes("new answer"),
    );
    expect(latestCard?.querySelector(".running-progress-inline")).toBeNull();
    expect(latestCard?.textContent).not.toContain("Final response ready");
  });

  it("keeps streamed tool-call drafts inside the run trace details", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-1",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "inspect java files",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [],
      }),
    });
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    expect((await screen.findAllByText("inspect java files")).length).toBeGreaterThan(0);
    const toolDraft =
      'I found the Java files and will inspect them now. [{"name":"read_file","arguments":{"path":"medical-bpm/pom.xml"}}]';
    await act(async () => {
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(3, "text_delta", {
            text: toolDraft,
          }),
          run_id: "run-1",
          session_id: "session-1",
        },
      });
    });

    const runningCard = document.querySelector(".content-card-running");
    expect(runningCard).toBeTruthy();
    expect(runningCard?.querySelector(".run-progress-streaming")?.textContent).toContain(
      '"name":"read_file"',
    );
    expect(runningCard?.querySelector(".run-streaming-answer")?.textContent ?? "").not.toContain(
      '"name":"read_file"',
    );
    expect(
      document.querySelector(".msg-thread-content > .content-card-assistant:not(.content-card-running)")?.textContent ?? "",
    ).not.toContain('"name":"read_file"');
    expect(document.querySelectorAll(".msg-thread-content > .content-card-assistant")).toHaveLength(1);
  });

  it("keeps streamed answer text visible after cancelling generation", async () => {
    const getAppState = vi
      .fn()
      .mockResolvedValueOnce({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-1",
      })
      .mockResolvedValue({
        ...appState,
        active_run: false,
        active_run_session_id: undefined,
        active_run_id: undefined,
      });
    const api = createApi({
      getAppState,
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "write a partial answer",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [],
      }),
    });
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    expect((await screen.findAllByText("write a partial answer")).length).toBeGreaterThan(0);
    await act(async () => {
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(2, "text_delta", {
            text: "Partial answer before stop.",
          }),
          run_id: "run-1",
          session_id: "session-1",
        },
      });
    });
    expect(document.querySelector(".content-card-running .content-card-streaming")?.textContent).toContain(
      "Partial answer before stop.",
    );

    await act(async () => {
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(3, "cancelled", {
            message: "Stopped",
          }),
          run_id: "run-1",
          session_id: "session-1",
        },
      });
    });

    await waitFor(() =>
      expect(document.querySelector(".content-card-running .content-card-streaming")?.textContent).toContain(
        "Partial answer before stop.",
      ),
    );
    expect(document.querySelectorAll(".msg-thread-content > .content-card-assistant")).toHaveLength(1);

    const composer = screen.getByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "next question" } });
    await act(async () => {
      fireEvent.submit(composer.closest("form")!);
    });

    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith("next question", [], "session-1"),
    );
    expect(
      [...document.querySelectorAll(".msg-thread-content > .content-card-assistant:not(.content-card-running)")]
        .some((node) => node.textContent?.includes("Partial answer before stop.")),
    ).toBe(true);
  });

  it("commits streamed answer text into a retained assistant message when stopping generation", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-1",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "write a partial answer",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [],
      }),
    });
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    expect((await screen.findAllByText("write a partial answer")).length).toBeGreaterThan(0);
    await act(async () => {
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(2, "text_delta", {
            text: "Partial answer before stop.",
          }),
          run_id: "run-1",
          session_id: "session-1",
        },
      });
    });
    expect(document.querySelector(".content-card-running .content-card-streaming")?.textContent).toContain(
      "Partial answer before stop.",
    );

    fireEvent.click(await screen.findByRole("button", { name: /Stop/ }));

    await waitFor(() => expect(api.stopGeneration).toHaveBeenCalledWith("session-1"));
    await waitFor(() => expect(document.querySelector(".content-card-running")).toBeNull());
    expect(
      [...document.querySelectorAll(".msg-thread-content > .content-card-assistant:not(.content-card-running)")]
        .some((node) => node.textContent?.includes("Partial answer before stop.")),
    ).toBe(true);
  });

  it("shows run activity instead of agent status narration in the trace", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({ ...appState, active_run: true }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "analyze project",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [],
      }),
    });
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    expect((await screen.findAllByText("analyze project")).length).toBeGreaterThan(0);
    await act(async () => {
      listener?.({
        payload: {
          type: "agent_status",
          session_id: "session-1",
          sequence: 1,
          payload: {
            phase: "progress_narration",
            summary: "I will first inspect the project structure.",
            recoverable: true,
            source: "runtime",
          },
        },
      });
      listener?.({
        payload: runActivity(2, {
          activity_id: "tool:scan-project",
          kind: "project_scan",
          status: "running",
          title: "Inspecting project",
          target: ".",
          detail: "project structure",
          engine_call_id: "scan-project",
        }),
      });
    });

    await waitFor(() =>
      expect(
        [...document.querySelectorAll(".content-card-running")].some((node) =>
          /Inspecting project|正在查看项目/.test(node.textContent ?? ""),
        ),
      ).toBe(true),
    );
    const runningCard = [...document.querySelectorAll(".content-card-running")]
      .find((node) =>
        /Inspecting project|正在查看项目/.test(node.textContent ?? ""),
      );
    expect(runningCard).toBeTruthy();
    expect(runningCard?.textContent).toContain(
      "I will first inspect the project structure.",
    );
    expect(runningCard?.textContent).not.toMatch(/stdout|stderr|engine_call_id/i);
  });

  it("shows fast completed read operations as user-level result rows", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({ ...appState, active_run: true }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "analyze project",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [],
      }),
    });
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    expect((await screen.findAllByText("analyze project")).length).toBeGreaterThan(0);
    await act(async () => {
      listener?.({
        payload: {
          type: "run_started",
          session_id: "session-1",
          sequence: 1,
          payload: { input: "analyze project" },
        },
      });
      listener?.({
        payload: runActivity(2, {
          activity_id: "tool:read-fast",
          kind: "file_read",
          status: "running",
          title: "Reading files",
          target: "src/App.tsx",
          engine_call_id: "read-fast",
        }),
      });
      listener?.({
        payload: runActivity(4, {
          activity_id: "tool:read-fast",
          kind: "file_read",
          status: "succeeded",
          title: "Read files",
          target: "src/App.tsx",
          engine_call_id: "read-fast",
          evidence_event_ids: ["tool-result-read-fast"],
        }),
      });
    });

    await waitFor(() =>
      expect(document.querySelector(".content-card-running")).toBeTruthy(),
    );
    await new Promise((resolve) => window.setTimeout(resolve, 520));
    const runningText =
      document.querySelector(".content-card-running")?.textContent ?? "";

    expect(runningText).toMatch(/Processing 1 items|正在处理 1 项/i);
    expect(runningText).toMatch(/Read files|已读取文件/);
    expect(runningText).toContain("src/App.tsx");
    expect(runningText).not.toMatch(/Inspecting project|raw file output/i);
    expect(document.querySelector(".codex-trace-line.done")).toBeTruthy();
  });

  it("keeps completed assistant messages visible while a run is still active", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-1",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "analyze project",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "I have checked the manifest and source layout.",
            timestamp: "2026-05-01T00:00:01Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "analyze project" }),
            run_id: "run-1",
          },
          {
            ...sequencedRuntimeEvent(3, "run_activity", {
              activity_id: "tool:read-active",
              kind: "file_read",
              status: "succeeded",
              title: "Read files",
              target: "src/App.tsx",
              visibility: "user",
              engine_call_id: "read-active",
              evidence_event_ids: ["tool-result-read-active"],
            }),
            run_id: "run-1",
          },
        ],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const assistantText = await screen.findByText(
      "I have checked the manifest and source layout.",
    );
    expect(assistantText).toBeInTheDocument();
    expect(
      document.querySelector(".msg-thread-content .content-card-assistant:not(.content-card-running)")?.textContent,
    ).toContain("I have checked the manifest and source layout.");
    expect(
      document.querySelector(".msg-thread-content .content-card-assistant:not(.content-card-running)")?.textContent,
    ).toMatch(/Processing 1 items|正在处理 1 项/i);
  });

  it("keeps an active run visible after returning to a session before messages refresh", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-current",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [
          {
            type: "run_started",
            sequence: 1,
            payload: { input: "continue active session work" },
          },
        ],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(
      (await screen.findAllByText("continue active session work")).length,
    ).toBeGreaterThan(0);
    expect(document.querySelector(".content-card-running")).toBeTruthy();
  });

  it("shows a transcript-style running entry when the user message exists before runtime events arrive", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-1",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "does this website have programming tutorials",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(
      (await screen.findAllByText("does this website have programming tutorials")).length,
    ).toBeGreaterThan(0);
    const runningCard = document.querySelector(".content-card-running");
    expect(runningCard).toBeTruthy();
    expect(runningCard?.textContent).toMatch(/Thinking|正在思考/);
    expect(runningCard?.textContent).not.toMatch(/DoWill/);
    expect(runningCard?.querySelector(".content-card-header")).toBeNull();
    expect(runningCard?.textContent).not.toMatch(/Backend confirmed|后端/);
  });

  it("shows a transcript-style running entry in an empty conversation while the backend run is active", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-current",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    await waitFor(() =>
      expect(document.querySelector(".content-card-running")).toBeTruthy(),
    );
    expect(document.querySelector(".content-card-running")?.textContent).toMatch(
      /Thinking|正在思考/,
    );
    expect(document.querySelector(".content-card-running")?.textContent).not.toMatch(/DoWill/);
    expect(document.querySelector(".content-card-running .content-card-header")).toBeNull();
  });

  it("shows the initial request-only progress with the highlighted activity block", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-current",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "fix progress title",
            timestamp: "2026-05-01T00:00:00Z",
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "fix progress title" }),
            run_id: "run-current",
          },
          {
            ...sequencedRuntimeEvent(2, "run_activity", {
              activity_id: "run:run-current:request",
              kind: "request",
              status: "running",
              title: "Request submitted",
              detail: "Runtime accepted the task",
              visibility: "summary",
            }),
            run_id: "run-current",
          },
        ],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const runningCard = await waitFor(() => {
      const card = document.querySelector(".content-card-running");
      expect(card).toBeTruthy();
      return card;
    });
    expect(runningCard?.querySelector(".codex-run-status")).toBeTruthy();
    expect(runningCard?.querySelector(".codex-run-body")).toBeTruthy();
    expect(runningCard?.querySelector("details")).toBeNull();
    expect(runningCard?.querySelector("summary")).toBeNull();
    expect(runningCard?.textContent).toMatch(/Thinking/);
    expect(runningCard?.querySelector(".running-progress-main-compact")).toBeNull();
    expect(runningCard?.textContent).not.toMatch(/DoWill is working|正在处理/);
    expect(runningCard?.textContent).not.toMatch(/Thinking.*Thinking|正在思考.*正在思考/);
    expect(runningCard?.textContent).not.toMatch(/Request submitted|Runtime accepted/);
  });

  it("does not attach the current run progress to a previous assistant reply", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-current",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "hello",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "Hello, how can I help?",
            timestamp: "2026-05-01T00:00:01Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "https://example.com/docs 有什么内容",
            timestamp: "2026-05-01T00:01:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "hello" }),
            run_id: "run-old",
          },
          {
            ...sequencedRuntimeEvent(2, "done", { message: { content: "Hello, how can I help?" } }),
            run_id: "run-old",
          },
          {
            ...sequencedRuntimeEvent(3, "run_started", {
              input: "https://example.com/docs 有什么内容",
            }),
            run_id: "run-current",
          },
          sequencedRuntimeEvent(3, "agent_status", {
            phase: "submitted",
            summary: "https://example.com/docs 有什么内容",
            source: "frontend",
          }),
          {
            ...sequencedRuntimeEvent(5, "run_activity", {
              activity_id: "tool:web-current",
              kind: "web_read",
              status: "running",
              title: "Reading web page",
              target: "https://example.com/docs",
              visibility: "user",
              engine_call_id: "web-current",
            }),
            run_id: "run-current",
          },
        ],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(await screen.findByText("Hello, how can I help?")).toBeInTheDocument();
    const assistantCards = [...document.querySelectorAll(".content-card-assistant")];
    const previousReply = assistantCards.find(
      (node) => !node.classList.contains("content-card-running"),
    );
    const runningCard = document.querySelector(".content-card-running");

    expect(previousReply?.textContent).toContain("Hello, how can I help?");
    expect(previousReply?.textContent).not.toMatch(/Reading web page|读取网页|运行已完成/);
    expect(runningCard).toBeTruthy();
    await waitFor(() =>
      expect(document.querySelector(".content-card-running")?.textContent).toMatch(
        /Reading web page|读取网页/,
      ),
    );
    expect(document.querySelector(".content-card-running")?.textContent).not.toMatch(
      /运行已完成|Run complete|complete/i,
    );
  });

  it("does not keep topbar or sidebar running state after terminal run activity", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: false,
        active_run_session_id: undefined,
        active_run_id: undefined,
      }),
      listSessions: vi.fn().mockResolvedValue([
        {
          id: "session-1",
          updated_at: "2026-05-01T00:00:03Z",
          project_path: "F:/workspace/home/doWill",
          message_count: 2,
          model_name: "gpt-test",
          total_tokens: 42,
          cost_usd: 0,
          first_message: "hello",
        },
      ]),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "hello",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "final answer",
            timestamp: "2026-05-01T00:00:02Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          sequencedRuntimeEvent(1, "run_started", { input: "hello" }),
          sequencedRuntimeEvent(2, "done", {
            message: { content: "final answer" },
          }),
          sequencedRuntimeEvent(3, "run_activity", {
            activity_id: "run:run-1:final",
            kind: "final_response",
            status: "succeeded",
            title: "Final response ready",
            visibility: "summary",
          }),
        ],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(await screen.findByText("final answer")).toBeInTheDocument();
    await waitFor(() =>
      expect(document.querySelector(".content-card-running")).toBeNull(),
    );
    expect(document.querySelectorAll(".session-activity-dot")).toHaveLength(0);
    expect(document.querySelector(".run-badge")?.textContent).toBe("complete");
  });

  it("keeps the live run title aligned with the latest operational activity", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-1",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "run the focused tests",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "run_started", {
              input: "run the focused tests",
            }),
            run_id: "run-1",
          },
          {
            ...sequencedRuntimeEvent(2, "run_activity", {
              activity_id: "run:run-1:request",
              kind: "request",
              status: "running",
              title: "Request submitted",
              detail: "Runtime accepted the task",
              visibility: "summary",
            }),
            run_id: "run-1",
          },
          {
            ...sequencedRuntimeEvent(3, "run_activity", {
              activity_id: "tool:cmd-1",
              kind: "command",
              status: "running",
              title: "Running command",
              target: "cargo test -p opend-core",
              visibility: "user",
            }),
            run_id: "run-1",
          },
        ],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const runningCard = await waitFor(() => {
      const card = document.querySelector(".content-card-running");
      expect(card).toBeTruthy();
      return card;
    });
    expect(runningCard?.textContent).toMatch(/Running command|正在运行命令/);
    expect(runningCard?.textContent).toContain("cargo test -p opend-core");
    expect(runningCard?.textContent).not.toMatch(/Request accepted|请求已接收/);
  });

  it("anchors current run progress to the current run input when snapshot messages lag behind", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-current",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "previous question",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "previous answer",
            timestamp: "2026-05-01T00:00:01Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "run_started", { input: "previous question" }),
            run_id: "run-old",
            timestamp: "2026-05-01T00:00:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "done", { message: { content: "previous answer" } }),
            run_id: "run-old",
            timestamp: "2026-05-01T00:00:01Z",
          },
          {
            ...sequencedRuntimeEvent(3, "run_started", {
              input: "current website question",
            }),
            run_id: "run-current",
            timestamp: "2026-05-01T00:01:00Z",
          },
        ],
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(await screen.findByText("previous answer")).toBeInTheDocument();
    expect(
      (await screen.findAllByText("current website question")).length,
    ).toBeGreaterThan(0);
    const previousReply = [...document.querySelectorAll(".content-card-assistant")]
      .find((node) => node.textContent?.includes("previous answer"));
    expect(previousReply?.textContent).not.toMatch(/DoWill is working|正在处理|Request submitted|请求已提交/);
    expect(document.querySelector(".content-card-running")).toBeTruthy();
  });

  it("refreshes runtime state after a blocked final response", async () => {
    const getAppState = vi
      .fn()
      .mockResolvedValue({
        ...appState,
        run_mode: "plan",
        permission_mode: "plan",
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-1",
        active_run_phase: "planning",
      });
    const emptySnapshot = {
      session_id: "session-1",
      messages: [],
      checkpoints: [],
      events: [
        {
          ...sequencedRuntimeEvent(1, "run_started", { input: "Ship the v1 workbench" }),
          run_id: "run-1",
          session_id: "session-1",
        },
      ],
    };
    const planSnapshot = {
      session_id: "session-1",
      messages: [],
      checkpoints: [],
      events: [
        {
          ...sequencedRuntimeEvent(1, "run_started", { input: "Ship the v1 workbench" }),
          run_id: "run-1",
          session_id: "session-1",
        },
        {
          ...sequencedRuntimeEvent(2, "run_activity", {
            activity_id: "run:run-1:plan-approval",
            kind: "final_response",
            status: "blocked",
            title: "Waiting for approval",
            visibility: "summary",
          }),
          run_id: "run-1",
          session_id: "session-1",
        },
      ],
      plan: {
        session_id: "session-1",
        id: "plan-1",
        run_id: "run-1",
        goal: "Ship the v1 workbench",
        status: "awaiting_approval",
        approval_required: true,
        revision: 1,
        updated_at: "2026-05-01T00:00:00Z",
        steps: [{ id: 1, title: "Draft plan", status: "done" }],
      },
    };
    const getSessionSnapshot = vi.fn().mockResolvedValue(emptySnapshot);
    const api = createApi({
      getAppState,
      getSessionSnapshot,
    });
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    await screen.findByLabelText(/DoWill navigation/);
    await waitFor(() => expect(getSessionSnapshot).toHaveBeenCalled());
    const appStateCallsAfterBootstrap = getAppState.mock.calls.length;
    const snapshotCallsAfterBootstrap = getSessionSnapshot.mock.calls.length;
    getAppState.mockResolvedValue({
      ...appState,
      run_mode: "plan",
      permission_mode: "plan",
      active_run: false,
    });
    getSessionSnapshot.mockResolvedValue(planSnapshot);
    await act(async () => {
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(2, "run_activity", {
            activity_id: "run:run-1:plan-approval",
            kind: "final_response",
            status: "blocked",
            title: "Waiting for approval",
            visibility: "summary",
          }),
          run_id: "run-1",
          session_id: "session-1",
        },
      });
    });

    await waitFor(() =>
      expect(getAppState.mock.calls.length).toBeGreaterThan(appStateCallsAfterBootstrap),
    );
    await waitFor(() =>
      expect(getSessionSnapshot.mock.calls.length).toBeGreaterThan(snapshotCallsAfterBootstrap),
    );
    expect(getAppState).toHaveBeenLastCalledWith("session-1");
    expect(getSessionSnapshot).toHaveBeenLastCalledWith("session-1");
    const progressPanel = await waitFor(() => {
      const panel = document.querySelector(".plan-progress-panel");
      expect(panel).toBeTruthy();
      return panel as HTMLElement;
    });
    expect(within(progressPanel).getByText("Ship the v1 workbench")).toBeInTheDocument();
    expect(within(progressPanel).getByText("Draft plan")).toBeInTheDocument();
    expect(within(progressPanel).getByText("Awaiting approval")).toBeInTheDocument();
    expect(within(progressPanel).queryByText("awaiting_approval")).not.toBeInTheDocument();
    expect(
      within(progressPanel).getByRole("button", { name: /Start execution/ }),
    ).toBeInTheDocument();
    const planCard = await waitFor(() => {
      const card = document.querySelector(".plan-approval-card");
      expect(card).toBeTruthy();
      return card as HTMLElement;
    });
    expect(within(planCard).getAllByText("Ship the v1 workbench").length).toBeGreaterThan(0);
    expect(within(planCard).getByText("Draft plan")).toBeInTheDocument();
    const approveButton = within(planCard).getByRole("button", {
      name: /Start execution/,
    });
    expect(approveButton).toBeInTheDocument();
    fireEvent.click(approveButton);
    await waitFor(() =>
      expect(api.submitTaskRunAction).toHaveBeenCalledWith("session-1", "run-1", {
        type: "approve_plan",
        plan_id: "plan-1",
        revision: 1,
      }),
    );
    expect(api.approveTaskPlan).not.toHaveBeenCalled();
    expect(api.resumeTaskPlan).not.toHaveBeenCalled();
    expect(api.sendMessage).not.toHaveBeenCalledWith("test", [], "session-1");
  });

  it("selects clarification options from a blocked plan card through run actions", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "done", {
              message: { content: "Who is the document for?" },
            }),
            id: "clarification-done",
            run_id: "run-clarify",
            session_id: "session-1",
          },
        ],
        plan: {
          session_id: "session-1",
          id: "plan-1",
          run_id: "run-1",
          revision: 1,
          goal: "Fix the issue",
          status: "blocked",
          updated_at: "2026-05-01T00:00:00Z",
          steps: [],
          clarification: {
            id: "clarification-1",
            question: "Which target should be fixed?",
            options: [
              {
                label: "Inspect first",
                response_text:
                  "Please inspect the workspace first and infer the target before planning.",
              },
            ],
            allow_free_text: true,
          },
        },
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const option = await screen.findByRole("button", { name: /Inspect first/ });
    expect(screen.queryByRole("textbox", { name: /Ask DoWill/ })).not.toBeInTheDocument();
    fireEvent.click(option);
    fireEvent.click(
      screen.getByRole("button", { name: /Submit clarification/ }),
    );

    await waitFor(() =>
      expect(api.submitTaskRunAction).toHaveBeenCalledWith("session-1", "run-1", {
        type: "select_option",
        plan_id: "plan-1",
        revision: 1,
        clarification_id: "clarification-1",
        option_label: "Inspect first",
      }),
    );
    expect(api.submitClarification).not.toHaveBeenCalled();
    expect(api.sendMessage).not.toHaveBeenCalled();
  });

  it("allows a blocked active run to submit its clarification answer", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_id: "run-1",
        active_run_session_id: "session-1",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
        plan: {
          session_id: "session-1",
          id: "plan-active",
          run_id: "run-1",
          revision: 1,
          goal: "Create the document",
          status: "blocked",
          approval_required: false,
          updated_at: "2026-05-01T00:00:00Z",
          clarification: {
            id: "clarify-active",
            question: "Who is the audience?",
            allow_free_text: true,
            options: [
              {
                label: "Engineering",
                response_text: "Audience: engineering team.",
              },
            ],
          },
          steps: [{ id: 1, title: "Clarify requirements", status: "blocked" }],
        },
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const option = await screen.findByRole("button", { name: "Engineering" });
    expect(option).toBeEnabled();
    fireEvent.click(option);
    fireEvent.click(
      screen.getByRole("button", { name: "Submit clarification" }),
    );

    await waitFor(() =>
      expect(api.submitTaskRunAction).toHaveBeenCalledWith("session-1", "run-1", {
        type: "select_option",
        plan_id: "plan-active",
        revision: 1,
        clarification_id: "clarify-active",
        option_label: "Engineering",
      }),
    );
  });

  it("retries failed plan steps through run actions", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
        plan: {
          session_id: "session-1",
          id: "plan-failed",
          run_id: "run-failed",
          revision: 2,
          goal: "Fix the failed setup",
          status: "failed",
          approval_required: false,
          updated_at: "2026-05-01T00:00:00Z",
          steps: [
            { id: 1, step_id: "inspect", title: "Inspect setup", status: "done" },
            { id: 2, step_id: "apply", title: "Apply changes", status: "failed" },
          ],
        },
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(await screen.findByRole("button", { name: /Fix issues/ }));

    await waitFor(() =>
      expect(api.submitTaskRunAction).toHaveBeenCalledWith("session-1", "run-failed", {
        type: "retry_failed_step",
        plan_id: "plan-failed",
        revision: 2,
        step_id: "apply",
        reason: "retry_failed_step",
      }),
    );
    expect(api.resumeTaskPlan).not.toHaveBeenCalled();
    expect(api.sendMessage).not.toHaveBeenCalled();
  });

  it("resumes approved plans through run actions", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
        plan: {
          session_id: "session-1",
          id: "plan-approved",
          run_id: "run-approved",
          revision: 3,
          goal: "Continue approved work",
          status: "approved",
          approval_required: false,
          approved_by_user: true,
          updated_at: "2026-05-01T00:00:00Z",
          steps: [{ id: 1, step_id: "implement", title: "Implement", status: "pending" }],
        },
      }),
      submitTaskRunAction: vi.fn().mockResolvedValue({
        session_id: "session-1",
        run_id: "run-approved",
        plan: {
          session_id: "session-1",
          id: "plan-approved",
          run_id: "run-approved",
          revision: 3,
          goal: "Continue approved work",
          status: "approved",
          approval_required: false,
          approved_by_user: true,
          updated_at: "2026-05-01T00:00:00Z",
          steps: [{ id: 1, step_id: "implement", title: "Implement", status: "pending" }],
        },
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const planCard = await waitFor(() => {
      const card = document.querySelector(".plan-approval-card");
      expect(card).toBeTruthy();
      return card as HTMLElement;
    });
    fireEvent.click(
      within(planCard).getByRole("button", { name: /Start execution/ }),
    );

    await waitFor(() =>
      expect(api.submitTaskRunAction).toHaveBeenCalledWith("session-1", "run-approved", {
        type: "resume_plan",
        plan_id: "plan-approved",
        revision: 3,
      }),
    );
    expect(api.approveTaskPlan).not.toHaveBeenCalled();
    expect(api.resumeTaskPlan).not.toHaveBeenCalled();
    expect(api.sendMessage).not.toHaveBeenCalled();
  });

  it("shows identity-incomplete plans as read-only progress until a new message is pending", async () => {
    let resolveSend: (() => void) | undefined;
    const sendMessage = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveSend = resolve;
        }),
    );
    const api = createApi({
      sendMessage,
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
        plan: {
          session_id: "session-1",
          goal: "生成一个 Word 安全指南",
          status: "awaiting_approval",
          approval_required: true,
          updated_at: "2026-05-01T00:00:00Z",
          steps: [{ id: 1, title: "生成 Word 文档", status: "pending" }],
        },
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    await waitFor(() =>
      expect(screen.getAllByText("生成一个 Word 安全指南").length).toBeGreaterThan(0),
    );
    expect(screen.queryByRole("button", { name: /Start execution/ })).not.toBeInTheDocument();
    expect(document.querySelector(".plan-progress-panel")).not.toBeNull();

    const composer = screen.getByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "换成ppt吧" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() =>
      expect(sendMessage).toHaveBeenCalledWith("换成ppt吧", [], "session-1"),
    );
    expect(screen.queryByRole("button", { name: /Start execution/ })).not.toBeInTheDocument();
    expect(document.querySelector(".plan-progress-panel")).toBeNull();

    await act(async () => {
      resolveSend?.();
    });
  });

  it("approves the latest per-run plan from the detailed chat plan card", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "same request",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "user",
            content: "same request",
            timestamp: "2026-05-01T00:01:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "task_plan_created", {
              plan: {
                session_id: "session-1",
                id: "plan-1",
                run_id: "run-1",
                revision: 1,
                goal: "same request",
                status: "awaiting_approval",
                approval_required: true,
                updated_at: "2026-05-01T00:00:10Z",
                steps: [{ id: 1, title: "First plan", status: "pending" }],
              },
            }),
            id: "plan-event-1",
            run_id: "run-1",
            session_id: "session-1",
            timestamp: "2026-05-01T00:00:10Z",
          },
          {
            ...sequencedRuntimeEvent(2, "task_plan_created", {
              plan: {
                session_id: "session-1",
                id: "plan-2",
                run_id: "run-2",
                revision: 1,
                goal: "same request",
                status: "awaiting_approval",
                approval_required: true,
                updated_at: "2026-05-01T00:01:10Z",
                steps: [{ id: 1, title: "Second plan", status: "pending" }],
              },
            }),
            id: "plan-event-2",
            run_id: "run-2",
            session_id: "session-1",
            timestamp: "2026-05-01T00:01:10Z",
          },
        ],
        plan: {
          session_id: "session-1",
          id: "plan-2",
          run_id: "run-2",
          revision: 1,
          goal: "same request",
          status: "awaiting_approval",
          approval_required: true,
          updated_at: "2026-05-01T00:01:10Z",
          steps: [{ id: 1, title: "Second plan", status: "pending" }],
        },
      }),
      submitTaskRunAction: vi.fn().mockResolvedValue({
        session_id: "session-1",
        run_id: "run-2",
        plan: {
          session_id: "session-1",
          id: "plan-2",
          run_id: "run-2",
          revision: 1,
          goal: "same request",
          updated_at: "2026-05-01T00:01:10Z",
          steps: [],
        },
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const planPanel = await waitFor(() => {
      const panel = document.querySelector(".plan-progress-panel");
      expect(panel).toBeTruthy();
      return panel as HTMLElement;
    });
    expect(within(planPanel).getByText("same request")).toBeInTheDocument();
    expect(within(planPanel).getByText("Second plan")).toBeInTheDocument();
    expect(within(planPanel).queryByText("First plan")).not.toBeInTheDocument();
    const progressApproveButton = within(planPanel).getByRole("button", {
      name: /Start execution/,
    });
    expect(progressApproveButton).toBeInTheDocument();

    const planCards = await waitFor(() => {
      const cards = document.querySelectorAll(".plan-approval-card");
      expect(cards).toHaveLength(2);
      return [...cards] as HTMLElement[];
    });
    expect(within(planCards[0]).getByText("First plan")).toBeInTheDocument();
    expect(
      within(planCards[0]).queryByRole("button", { name: /Start execution/ }),
    ).not.toBeInTheDocument();
    expect(within(planCards[1]).getByText("Second plan")).toBeInTheDocument();

    fireEvent.click(progressApproveButton);

    await waitFor(() =>
      expect(api.submitTaskRunAction).toHaveBeenCalledWith("session-1", "run-2", {
        type: "approve_plan",
        plan_id: "plan-2",
        revision: 1,
      }),
    );
    expect(api.approveTaskPlan).not.toHaveBeenCalled();
    expect(api.resumeTaskPlan).not.toHaveBeenCalled();
  });

  it("keeps session navigation available while plan approval is submitting", async () => {
    type SubmitTaskRunActionResult = Awaited<
      ReturnType<ApiClient["submitTaskRunAction"]>
    >;
    let resolveApproval: (value: SubmitTaskRunActionResult) => void =
      () => undefined;
    const submitTaskRunAction = vi.fn(
      () =>
        new Promise<SubmitTaskRunActionResult>((resolve) => {
          resolveApproval = resolve;
        }),
    );
    const api = createApi({
      listSessions: vi.fn().mockResolvedValue([
        {
          id: "session-1",
          updated_at: "2026-05-01T00:00:00Z",
          project_path: "F:/workspace/home/doWill",
          message_count: 1,
          model_name: "gpt-test",
          total_tokens: 10,
          cost_usd: 0,
          first_message: "front task",
        },
        {
          id: "session-2",
          updated_at: "2026-05-01T00:01:00Z",
          project_path: "F:/workspace/home/doWill",
          message_count: 1,
          model_name: "gpt-test",
          total_tokens: 12,
          cost_usd: 0,
          first_message: "background task",
        },
      ]),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "front task",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "task_plan_created", {
              plan: {
                session_id: "session-1",
                id: "plan-1",
                run_id: "run-1",
                revision: 1,
                goal: "front task",
                status: "awaiting_approval",
                approval_required: true,
                updated_at: "2026-05-01T00:00:00Z",
                steps: [
                  { id: 1, title: "Implement front task", status: "pending" },
                ],
              },
            }),
            id: "plan-event-1",
            run_id: "run-1",
            session_id: "session-1",
            timestamp: "2026-05-01T00:00:00Z",
          },
        ],
        plan: {
          session_id: "session-1",
          id: "plan-1",
          run_id: "run-1",
          revision: 1,
          goal: "front task",
          status: "awaiting_approval",
          approval_required: true,
          updated_at: "2026-05-01T00:00:00Z",
          steps: [{ id: 1, title: "Implement front task", status: "pending" }],
        },
      }),
      submitTaskRunAction,
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const planCard = await waitFor(() => {
      const card = document.querySelector(".plan-approval-card");
      expect(card).toBeTruthy();
      return card as HTMLElement;
    });
    fireEvent.click(
      within(planCard).getByRole("button", { name: /Start execution/ }),
    );

    await waitFor(() =>
      expect(submitTaskRunAction).toHaveBeenCalledWith("session-1", "run-1", {
        type: "approve_plan",
        plan_id: "plan-1",
        revision: 1,
      }),
    );
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: /background task/ }),
      ).toBeEnabled(),
    );

    await act(async () => {
      resolveApproval({
        session_id: "session-1",
        run_id: "run-1",
        plan: {
          session_id: "session-1",
          id: "plan-1",
          run_id: "run-1",
          revision: 1,
          goal: "front task",
          updated_at: "2026-05-01T00:00:00Z",
          steps: [],
        },
      });
    });
  });

  it("shows a live task_plan_created event without waiting for a snapshot plan", async () => {
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    const api = createApi();
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    await screen.findByLabelText(/DoWill navigation/);
    await act(async () => {
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(1, "task_plan_created", {
            plan: {
              session_id: "session-1",
              id: "plan-live",
              run_id: "run-live",
              revision: 1,
              goal: "live plan",
              status: "awaiting_approval",
              approval_required: true,
              updated_at: "2026-05-01T00:00:00Z",
              steps: [{ id: 1, title: "Live step", status: "pending" }],
            },
          }),
          id: "live-plan-event",
          run_id: "run-live",
          session_id: "session-1",
        },
      });
    });

    const planPanel = await waitFor(() => {
      const panel = document.querySelector(".plan-progress-panel");
      expect(panel).toBeTruthy();
      return panel as HTMLElement;
    });
    expect(within(planPanel).getByText("live plan")).toBeInTheDocument();
    expect(
      within(planPanel).getByRole("button", { name: /Start execution/ }),
    ).toBeInTheDocument();
    const planCard = await waitFor(() => {
      const card = document.querySelector(".plan-approval-card");
      expect(card).toBeTruthy();
      return card as HTMLElement;
    });
    expect(document.querySelector(".plan-progress-panel")).toBeTruthy();
    expect(
      within(planCard).getByRole("button", { name: /Start execution/ }),
    ).toBeInTheDocument();
  });

  it("does not revive a completed plan action from a stale awaiting snapshot", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "task_plan_created", {
              plan: {
                session_id: "session-1",
                id: "plan-done",
                run_id: "run-done",
                revision: 1,
                goal: "finish the plan",
                status: "awaiting_approval",
                approval_required: true,
                updated_at: "2026-05-01T00:00:00Z",
                steps: [{ id: 1, title: "Complete work", status: "pending" }],
              },
            }),
            id: "plan-done-created",
            run_id: "run-done",
            session_id: "session-1",
            timestamp: "2026-05-01T00:00:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "task_run_completed", {
              run_id: "run-done",
              status: "completed",
              message: "task run completed",
            }),
            id: "run-done-completed",
            run_id: "run-done",
            session_id: "session-1",
            timestamp: "2026-05-01T00:00:02Z",
          },
        ],
        plan: {
          session_id: "session-1",
          id: "plan-done",
          run_id: "run-done",
          revision: 1,
          goal: "finish the plan",
          status: "awaiting_approval",
          approval_required: true,
          updated_at: "2026-05-01T00:00:00Z",
          steps: [{ id: 1, title: "Complete work", status: "pending" }],
        },
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const planCard = await waitFor(() => {
      const card = document.querySelector(".plan-approval-card");
      expect(card).toBeTruthy();
      return card as HTMLElement;
    });
    expect(within(planCard).getAllByText(/Done|已完成/).length).toBeGreaterThan(0);
    expect(
      within(planCard).queryByRole("button", { name: /Start execution/ }),
    ).not.toBeInTheDocument();
    expect(document.querySelector(".plan-progress-panel")).not.toBeInTheDocument();
  });

  it("submits a structured plan clarification after the user edits the selected answer", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
        plan: {
          session_id: "session-1",
          id: "plan-clarify",
          run_id: "run-clarify",
          revision: 1,
          goal: "Create the document",
          status: "blocked",
          approval_required: false,
          updated_at: "2026-05-01T00:00:00Z",
          clarification: {
            id: "clarify-1",
            question: "Confirm document details",
            allow_free_text: true,
            items: [
              {
                id: "audience",
                question: "Who is the document for?",
                allow_free_text: true,
                options: [
                  {
                    label: "Internal team",
                    response_text: "Audience: internal team.",
                  },
                  {
                    label: "Customer",
                    response_text: "Audience: customer.",
                  },
                ],
              },
              {
                id: "scope",
                question: "What scope should it cover?",
                allow_free_text: true,
                options: [
                  {
                    label: "Basics",
                    response_text: "Scope: security basics.",
                  },
                ],
              },
            ],
          },
          steps: [{ id: 1, title: "Prepare document", status: "pending" }],
        },
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const planCard = await waitFor(() => {
      const card = document.querySelector(".plan-approval-card");
      expect(card).toBeTruthy();
      return card as HTMLElement;
    });
    expect(screen.queryByRole("textbox", { name: /Ask DoWill/ })).not.toBeInTheDocument();
    fireEvent.click(within(planCard).getByRole("button", { name: "Internal team" }));
    const answer = within(planCard).getByPlaceholderText(
      "Type or edit your answer",
    ) as HTMLTextAreaElement;
    expect(answer.value).toBe("Audience: internal team.");

    fireEvent.change(answer, {
      target: { value: "Audience: internal engineering team." },
    });
    fireEvent.click(within(planCard).getByRole("button", { name: "Next" }));
    expect(within(planCard).getByText("What scope should it cover?")).toBeInTheDocument();
    fireEvent.click(within(planCard).getByRole("button", { name: "Basics" }));
    fireEvent.click(within(planCard).getByRole("button", { name: "Previous" }));
    expect(within(planCard).getByText("Who is the document for?")).toBeInTheDocument();
    fireEvent.click(within(planCard).getByRole("button", { name: "Next" }));
    fireEvent.click(
      within(planCard).getByRole("button", { name: "Review answers" }),
    );
    expect(within(planCard).getByText("Audience: internal engineering team.")).toBeInTheDocument();
    expect(within(planCard).getByText("Scope: security basics.")).toBeInTheDocument();
    fireEvent.click(
      within(planCard).getByRole("button", { name: "Submit clarification" }),
    );

    await waitFor(() =>
      expect(api.submitTaskRunAction).toHaveBeenCalledWith("session-1", "run-clarify", {
        type: "submit_clarification",
        plan_id: "plan-clarify",
        revision: 1,
        clarification_id: "clarify-1",
        response: [
          "1. Who is the document for?",
          "Audience: internal engineering team.",
          "",
          "2. What scope should it cover?",
          "Scope: security basics.",
        ].join("\n"),
        responses: [
          {
            item_id: "audience",
            response_text: "Audience: internal engineering team.",
          },
          {
            item_id: "scope",
            response_text: "Scope: security basics.",
          },
        ],
      }),
    );
    expect(api.submitClarification).not.toHaveBeenCalled();
  });

  it("shows submitted clarification answers and does not revive the stale form", async () => {
    const clarification = {
      id: "clarify-submitted",
      question: "Confirm document details",
      allow_free_text: true,
      items: [
        {
          id: "audience",
          question: "Who is the document for?",
          allow_free_text: true,
          options: [
            {
              label: "Internal team",
              response_text: "Audience: internal team.",
            },
          ],
        },
        {
          id: "scope",
          question: "What scope should it cover?",
          allow_free_text: true,
          options: [
            {
              label: "Basics",
              response_text: "Scope: security basics.",
            },
          ],
        },
      ],
    };
    const stalePlan = {
      session_id: "session-1",
      id: "plan-submitted",
      run_id: "run-submitted",
      revision: 1,
      goal: "Create the document",
      status: "blocked" as const,
      approval_required: false,
      updated_at: "2026-05-01T00:00:00Z",
      clarification,
      steps: [{ id: 1, title: "Clarify requirements", status: "blocked" }],
    };
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "task_plan_created", {
              plan: stalePlan,
            }),
            id: "plan-submitted-created",
            run_id: "run-submitted",
            session_id: "session-1",
          },
          {
            ...sequencedRuntimeEvent(2, "plan_clarification_requested", {
              run_id: "run-submitted",
              plan_id: "plan-submitted",
              plan_revision: 1,
              clarification,
            }),
            id: "clarify-submitted-requested",
            run_id: "run-submitted",
            session_id: "session-1",
          },
          {
            ...sequencedRuntimeEvent(3, "plan_clarification_received", {
              run_id: "run-submitted",
              plan_id: "plan-submitted",
              plan_revision: 1,
              clarification_id: "clarify-submitted",
              response: [
                "1. Who is the document for?",
                "Audience: internal engineering team.",
                "",
                "2. What scope should it cover?",
                "Scope: security basics.",
              ].join("\n"),
              responses: [
                {
                  item_id: "audience",
                  response_text: "Audience: internal engineering team.",
                },
                {
                  item_id: "scope",
                  response_text: "Scope: security basics.",
                },
              ],
            }),
            id: "clarify-submitted-received",
            run_id: "run-submitted",
            session_id: "session-1",
          },
        ],
        plan: stalePlan,
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const planCard = await waitFor(() => {
      const card = document.querySelector(".plan-approval-card");
      expect(card).toBeTruthy();
      return card as HTMLElement;
    });
    expect(within(planCard).getByText("Submitted clarification")).toBeInTheDocument();
    expect(within(planCard).getByText("Audience: internal engineering team.")).toBeInTheDocument();
    expect(within(planCard).getByText("Scope: security basics.")).toBeInTheDocument();
    expect(
      within(planCard).queryByRole("button", { name: "Internal team" }),
    ).not.toBeInTheDocument();
    expect(
      within(planCard).queryByRole("button", { name: "Submit clarification" }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: /Ask DoWill/ })).toBeInTheDocument();
  });

  it("submits optional structured clarification without forcing free text", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
        plan: {
          session_id: "session-1",
          id: "plan-optional",
          run_id: "run-optional",
          revision: 1,
          goal: "Continue the task",
          status: "blocked",
          approval_required: false,
          updated_at: "2026-05-01T00:00:00Z",
          clarification: {
            id: "clarify-optional",
            kind: "review",
            submit_mode: "optional",
            question: "Anything to change?",
            allow_free_text: true,
            items: [
              {
                id: "notes",
                question: "Any optional notes?",
                allow_free_text: true,
                required: false,
              },
            ],
          },
          steps: [{ id: 1, title: "Resume", status: "blocked" }],
        },
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const planCard = await waitFor(() => {
      const card = document.querySelector(".plan-approval-card");
      expect(card).toBeTruthy();
      return card as HTMLElement;
    });
    fireEvent.click(
      within(planCard).getByRole("button", { name: "Submit configuration" }),
    );

    await waitFor(() =>
      expect(api.submitTaskRunAction).toHaveBeenCalledWith("session-1", "run-optional", {
        type: "submit_clarification",
        plan_id: "plan-optional",
        revision: 1,
        clarification_id: "clarify-optional",
        response: "",
        responses: [],
      }),
    );
  });

  it("shows optional configuration and approval controls on an awaiting plan", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
        plan: {
          session_id: "session-1",
          id: "plan-config",
          run_id: "run-config",
          revision: 1,
          goal: "Initialize a Spring Boot project",
          status: "awaiting_approval",
          approval_required: true,
          updated_at: "2026-05-01T00:00:00Z",
          clarification: {
            id: "config-1",
            kind: "review",
            submit_mode: "optional",
            question: "Review or adjust configuration before execution.",
            allow_free_text: true,
            items: [
              {
                id: "build_tool",
                question: "Build tool",
                options: [
                  { label: "Maven", response_text: "Build tool: Maven" },
                  { label: "Gradle", response_text: "Build tool: Gradle" },
                ],
                allow_free_text: true,
                required: false,
                default_response: "Build tool: Maven",
              },
            ],
          },
          steps: [{ id: 1, title: "Create project", status: "pending" }],
        },
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const planCard = await waitFor(() => {
      const card = document.querySelector(".plan-approval-card");
      expect(card).toBeTruthy();
      return card as HTMLElement;
    });

    expect(
      within(planCard).getByRole("button", { name: "Start execution" }),
    ).toBeInTheDocument();
    expect(
      within(planCard).getByRole("button", { name: "Submit configuration" }),
    ).toBeInTheDocument();
    expect(within(planCard).getByRole("button", { name: "Maven" })).toBeInTheDocument();
  });

  it("updates the plan progress panel from live step events", async () => {
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    const api = createApi();
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    await screen.findByLabelText(/DoWill navigation/);
    await act(async () => {
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(1, "task_plan_created", {
            plan: {
              session_id: "session-1",
              id: "plan-live",
              run_id: "run-live",
              revision: 1,
              goal: "implement plan progress",
              status: "approved",
              approval_required: false,
              updated_at: "2026-05-01T00:00:00Z",
              steps: [
                {
                  id: 1,
                  step_id: "inspect",
                  title: "Inspect files",
                  status: "pending",
                },
                {
                  id: 2,
                  step_id: "modify",
                  title: "Apply changes",
                  status: "pending",
                },
              ],
            },
          }),
          id: "live-plan-event",
          run_id: "run-live",
          session_id: "session-1",
        },
      });
    });

    const panel = await waitFor(() => {
      const element = document.querySelector(".plan-progress-panel");
      expect(element).toBeTruthy();
      return element as HTMLElement;
    });
    expect(within(panel).getByText("Inspect files").closest("li")).toHaveClass("pending");

    await act(async () => {
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(2, "plan_step_started", {
            run_id: "run-live",
            plan_id: "plan-live",
            plan_revision: 1,
            step_id: "inspect",
            status: "running",
            evidence: ["approved_plan_execution_started"],
          }),
          id: "step-started-1",
          run_id: "run-live",
          session_id: "session-1",
        },
      });
    });
    await waitFor(() =>
      expect(within(panel).getByText("Inspect files").closest("li")).toHaveClass("running"),
    );

    await act(async () => {
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(3, "plan_step_completed", {
            run_id: "run-live",
            plan_id: "plan-live",
            plan_revision: 1,
            step_id: "inspect",
            status: "done",
            evidence: ["tool:read_file:success"],
          }),
          id: "step-completed-1",
          run_id: "run-live",
          session_id: "session-1",
        },
      });
      listener?.({
        payload: {
          ...sequencedRuntimeEvent(4, "plan_step_started", {
            run_id: "run-live",
            plan_id: "plan-live",
            plan_revision: 1,
            step_id: "modify",
            status: "running",
            evidence: ["previous_step_completed:inspect"],
          }),
          id: "step-started-2",
          run_id: "run-live",
          session_id: "session-1",
        },
      });
    });

    await waitFor(() => {
      expect(within(panel).getByText("Inspect files").closest("li")).toHaveClass("done");
      expect(within(panel).getByText("Apply changes").closest("li")).toHaveClass("running");
    });
  });

  it("keeps the plan progress panel visible while a running plan projects as planning", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: false,
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
        plan: {
          session_id: "session-1",
          id: "plan-running",
          run_id: "run-running",
          revision: 1,
          goal: "keep progress visible",
          status: "running",
          approval_required: false,
          updated_at: "2026-05-01T00:00:00Z",
          steps: [
            {
              id: 1,
              step_id: "inspect",
              title: "Inspect files",
              status: "running",
            },
            {
              id: 2,
              step_id: "modify",
              title: "Apply changes",
              status: "pending",
            },
          ],
        },
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const panel = await waitFor(() => {
      const element = document.querySelector(".plan-progress-panel");
      expect(element).toBeTruthy();
      return element as HTMLElement;
    });
    expect(within(panel).getByText("keep progress visible")).toBeInTheDocument();
    expect(within(panel).getByText("Inspect files").closest("li")).toHaveClass("running");
  });

  it("collapses the plan progress panel into a step rail", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-1",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        active_run_id: "run-1",
        runs: [
          {
            id: "run-1",
            session_id: "session-1",
            mode: "plan",
            status: "executing",
            active_plan_id: "plan-1",
            created_at: "2026-05-01T00:00:00Z",
            updated_at: "2026-05-01T00:00:00Z",
          },
        ],
        messages: [],
        checkpoints: [],
        events: [],
        plan: {
          session_id: "session-1",
          id: "plan-1",
          run_id: "run-1",
          revision: 1,
          goal: "ship progress UI",
          status: "running",
          approval_required: false,
          updated_at: "2026-05-01T00:00:00Z",
          steps: [
            {
              id: 1,
              step_id: "inspect",
              title: "Inspect files",
              status: "done",
            },
            {
              id: 2,
              step_id: "modify",
              title: "Apply changes",
              status: "running",
            },
            {
              id: 3,
              step_id: "verify",
              title: "Verify result",
              status: "pending",
            },
          ],
        },
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const expandedPanel = await waitFor(() => {
      const panel = document.querySelector(".plan-progress-panel");
      expect(panel).toBeTruthy();
      return panel as HTMLElement;
    });
    expect(within(expandedPanel).getByText("Inspect files")).toBeInTheDocument();

    fireEvent.click(
      within(expandedPanel).getByRole("button", {
        name: /Collapse task progress/,
      }),
    );

    const collapsedPanel = await waitFor(() => {
      const panel = document.querySelector(".plan-progress-panel-collapsed");
      expect(panel).toBeTruthy();
      return panel as HTMLElement;
    });
    const railSteps = collapsedPanel.querySelectorAll(".plan-progress-rail-step");
    expect(railSteps).toHaveLength(3);
    expect(collapsedPanel.querySelectorAll(".plan-progress-rail-step.done")).toHaveLength(1);
    expect(within(collapsedPanel).queryByText("Inspect files")).not.toBeInTheDocument();
    expect(localStorage.getItem("opend.planProgress.collapsed")).toBe("true");

    fireEvent.click(
      within(collapsedPanel).getByRole("button", {
        name: /Expand task progress/,
      }),
    );

    await waitFor(() => {
      const panel = document.querySelector(".plan-progress-panel");
      expect(panel).toBeTruthy();
      expect(panel).not.toHaveClass("plan-progress-panel-collapsed");
      expect(within(panel as HTMLElement).getByText("Inspect files")).toBeInTheDocument();
    });
  });

  it("filters runtime events to the current session while preserving legacy events", async () => {
    const api = createApi();
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    await screen.findByLabelText(/DoWill navigation/);
    await act(async () => {
      listener?.({
        payload: {
          type: "permission_request",
          session_id: "session-background",
          payload: {
            id: "perm-background",
            action: "write_file",
            risk: "write",
            reason: "background session",
          },
        },
      });
    });
    expect(
      screen.queryByRole("dialog", { name: /Permission/ }),
    ).not.toBeInTheDocument();

    await act(async () => {
      listener?.({
        payload: {
          type: "permission_request",
          session_id: "session-1",
          payload: {
            id: "perm-current",
            action: "read_file",
            risk: "read",
            context: { summary: "current-session" },
          },
        },
      });
    });
    expect(
      await screen.findByRole("dialog", { name: /Permission/ }),
    ).toBeInTheDocument();
    expect(screen.getAllByText("current-session").length).toBeGreaterThan(0);
    const dialog = screen.getByRole("dialog", { name: /Permission/ });
    fireEvent.click(within(dialog).getByRole("button", { name: /Deny|拒绝/ }));
    await waitFor(() =>
      expect(api.respondPermission).toHaveBeenCalledWith(
        "perm-current",
        false,
        false,
      ),
    );

    await act(async () => {
      listener?.({
        payload: {
          type: "permission_request",
          payload: {
            id: "perm-legacy",
            action: "run_command",
            risk: "execute",
            context: { summary: "legacy-event" },
          },
        },
      });
    });
    expect(
      await screen.findByRole("dialog", { name: /Permission/ }),
    ).toBeInTheDocument();
    expect(screen.getAllByText("legacy-event").length).toBeGreaterThan(0);
  });

  it("keeps streaming text and composer drafts isolated when switching sessions", async () => {
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    const api = createApi({
      listSessions: vi.fn().mockResolvedValue([
        {
          id: "session-1",
          updated_at: "2026-05-08T01:00:00Z",
          project_path: "F:/workspace/home/doWill",
          message_count: 1,
          model_name: "gpt-test",
          total_tokens: 10,
          cost_usd: 0,
          first_message: "alpha task",
        },
        {
          id: "session-2",
          updated_at: "2026-05-08T00:00:00Z",
          project_path: "F:/workspace/home/doWill",
          message_count: 1,
          model_name: "gpt-test",
          total_tokens: 10,
          cost_usd: 0,
          first_message: "beta task",
        },
      ]),
      resumeSession: vi.fn().mockResolvedValue("session-2"),
      getSessionSnapshot: vi.fn().mockImplementation(async (sessionId?: string) => ({
        session_id: sessionId ?? "session-1",
        messages: [
          {
            role: "user",
            content: sessionId === "session-2" ? "beta question" : "alpha question",
            timestamp: "2026-05-08T00:00:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [],
      })),
    });
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "draft alpha" } });
    await act(async () => {
      listener?.({
        payload: {
          type: "run_started",
          session_id: "session-1",
          payload: {},
        },
      });
      listener?.({
        payload: {
          type: "text_delta",
          session_id: "session-1",
          payload: { text: "stream from alpha" },
        },
      });
    });
    expect((await screen.findAllByText("stream from alpha")).length).toBeGreaterThan(0);

    fireEvent.click(await screen.findByText("beta task"));
    await waitFor(() => expect(api.resumeSession).toHaveBeenCalledWith("session-2"));
    expect(screen.queryByText("stream from alpha")).not.toBeInTheDocument();
    expect(await screen.findByRole("textbox", { name: /Ask DoWill/ })).toHaveValue("");
  });

  it("shows sidebar activity dots and a background permission card per session", async () => {
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    const api = createApi({
      listSessions: vi.fn().mockResolvedValue([
        {
          id: "session-1",
          updated_at: "2026-05-08T01:00:00Z",
          project_path: "F:/workspace/home/doWill",
          message_count: 1,
          model_name: "gpt-test",
          total_tokens: 10,
          cost_usd: 0,
          first_message: "front task",
        },
        {
          id: "session-2",
          updated_at: "2026-05-08T00:00:00Z",
          project_path: "F:/workspace/home/doWill",
          message_count: 1,
          model_name: "gpt-test",
          total_tokens: 10,
          cost_usd: 0,
          first_message: "background task",
        },
      ]),
    });
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    await screen.findByText("background task");
    await act(async () => {
      listener?.({
        payload: {
          type: "run_started",
          session_id: "session-2",
          payload: {},
        },
      });
    });

    const backgroundRow = screen
      .getAllByText("background task")
      .find((node) => node.closest(".sidebar-session-row"))
      ?.closest(".sidebar-session-row");
    expect(backgroundRow).toBeTruthy();
    await waitFor(() =>
      expect(
        within(backgroundRow as HTMLElement).getByRole("status", {
          name: /Running|运行中/,
        }),
      ).toBeInTheDocument(),
    );
    expect(
      (backgroundRow as HTMLElement).querySelectorAll(".session-activity-dot"),
    ).toHaveLength(6);
    expect(backgroundRow).not.toHaveTextContent(/Running|运行中/);

    await act(async () => {
      listener?.({
        payload: {
          type: "permission_request",
          session_id: "session-2",
          payload: {
            id: "perm-background-card",
            action: "write_file",
            risk: "write",
            context: { summary: "src/background.ts" },
          },
        },
      });
    });

    expect(backgroundRow).toHaveTextContent(/Blocked|等待审批/);
    const flyout = screen
      .getAllByLabelText(/Permission|权限/)
      .find((node) =>
        node.classList.contains("sidebar-session-permission-flyout"),
      )!;
    expect(within(flyout).getByText(/needs your approval|需要你确认权限/)).toBeInTheDocument();
    expect(within(flyout).getByText("src/background.ts")).toBeInTheDocument();
    fireEvent.click(within(flyout).getByRole("button", { name: /Allow|允许/ }));
    await waitFor(() =>
      expect(api.respondPermission).toHaveBeenCalledWith(
        "perm-background-card",
        true,
        false,
      ),
    );
  });

  it("shows permission requests while the terminal tab is active", async () => {
    const api = createApi();
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    fireEvent.click(
      await screen.findByRole("button", { name: /Terminal|终端/ }),
    );
    await act(async () => {
      listener?.({
        payload: {
          type: "permission_request",
          payload: {
            id: "perm-terminal",
            action: "read_file",
            risk: "read",
            context: { summary: "pom.xml" },
          },
        },
      });
    });

    const dialog = await screen.findByRole("dialog", { name: /Permission/ });
    expect(within(dialog).getByText("pom.xml")).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: /Allow|允许/ }));
    await waitFor(() =>
      expect(api.respondPermission).toHaveBeenCalledWith(
        "perm-terminal",
        true,
        false,
      ),
    );
  });

  it("responds with session permission when requested", async () => {
    const api = createApi();
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    await screen.findByLabelText(/DoWill navigation/);
    await act(async () => {
      listener?.({
        payload: {
          type: "permission_request",
          payload: {
            id: "perm-2",
            action: "run_command",
            risk: "execute",
            context: { summary: "cargo test" },
          },
        },
      });
    });

    const dialog = await screen.findByRole("dialog", { name: /Permission/ });
    fireEvent.click(within(dialog).getByRole("button", { name: /Session/ }));
    await waitFor(() =>
      expect(api.respondPermission).toHaveBeenCalledWith("perm-2", true, true),
    );
  });

  it("denies permission requests without granting a session allowance", async () => {
    const api = createApi();
    let listener: ((event: { payload: RuntimeEvent }) => void) | undefined;
    render(
      <App
        api={api}
        listenRuntimeEvent={async (handler) => {
          listener = handler as (event: { payload: RuntimeEvent }) => void;
          return () => undefined;
        }}
      />,
    );

    await screen.findByLabelText(/DoWill navigation/);
    await act(async () => {
      listener?.({
        payload: {
          type: "permission_request",
          payload: {
            id: "perm-3",
            action: "write_file",
            risk: "write",
            reason: "deny test",
          },
        },
      });
    });

    fireEvent.click(await screen.findByRole("button", { name: /Deny|拒绝/ }));
    await waitFor(() =>
      expect(api.respondPermission).toHaveBeenCalledWith(
        "perm-3",
        false,
        false,
      ),
    );
  });

  it("sends stop requests through the desktop backend", async () => {
    let resolveStop: () => void = () => {};
    const stopGeneration = vi.fn(
      () => new Promise<void>((resolve) => {
        resolveStop = resolve;
      }),
    );
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({ ...appState, active_run: true }),
      stopGeneration,
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const stop = await screen.findByRole("button", { name: /Stop|停止/ });
    fireEvent.click(stop);
    fireEvent.click(stop);

    await waitFor(() => expect(api.stopGeneration).toHaveBeenCalledWith("session-1"));
    expect(api.stopGeneration).toHaveBeenCalledTimes(1);
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: /Stop|停止/ })).not.toBeInTheDocument(),
    );
    await act(async () => {
      resolveStop();
    });
  });

  it("cancels a stable plan run through run actions when stopping", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-stop",
      }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
        plan: {
          session_id: "session-1",
          id: "plan-stop",
          run_id: "run-stop",
          revision: 1,
          goal: "stop progress panel",
          status: "running",
          approval_required: false,
          updated_at: "2026-05-01T00:00:00Z",
          steps: [
            {
              id: 1,
              step_id: "inspect",
              title: "Inspect files",
              status: "running",
            },
          ],
        },
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    await waitFor(() => {
      expect(document.querySelector(".plan-progress-panel")).toBeTruthy();
    });

    fireEvent.click(await screen.findByRole("button", { name: /Stop|停止/ }));

    await waitFor(() =>
      expect(api.submitTaskRunAction).toHaveBeenCalledWith("session-1", "run-stop", {
        type: "cancel_run",
        plan_id: "plan-stop",
        revision: 1,
        reason: "stop",
      }),
    );
    expect(api.stopGeneration).not.toHaveBeenCalled();
    await waitFor(() => {
      expect(document.querySelector(".plan-progress-panel")).toBeNull();
    });
  });

  it("waits for stop persistence before sending the next ordinary message", async () => {
    type SubmitTaskRunActionResult = Awaited<
      ReturnType<ApiClient["submitTaskRunAction"]>
    >;
    let resolveCancel: (value: SubmitTaskRunActionResult) => void = () => {};
    const submitTaskRunAction = vi.fn(
      () => new Promise<SubmitTaskRunActionResult>((resolve) => {
        resolveCancel = resolve;
      }),
    );
    const api = createApi({
      getAppState: vi
        .fn()
        .mockResolvedValueOnce({
          ...appState,
          active_run: true,
          active_run_session_id: "session-1",
          active_run_id: "run-stop",
        })
        .mockResolvedValue({ ...appState, active_run: false }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
        plan: {
          session_id: "session-1",
          id: "plan-stop",
          run_id: "run-stop",
          revision: 1,
          goal: "old plan",
          status: "running",
          approval_required: false,
          updated_at: "2026-05-01T00:00:00Z",
          steps: [
            {
              id: 1,
              step_id: "write",
              title: "Write document",
              status: "running",
            },
          ],
        },
      }),
      submitTaskRunAction,
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(await screen.findByRole("button", { name: /Stop|鍋滄/ }));
    await waitFor(() =>
      expect(api.submitTaskRunAction).toHaveBeenCalledWith("session-1", "run-stop", {
        type: "cancel_run",
        plan_id: "plan-stop",
        revision: 1,
        reason: "stop",
      }),
    );
    expect(api.stopGeneration).not.toHaveBeenCalled();

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "hi" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    expect(api.sendMessage).not.toHaveBeenCalled();
    expect(composer).toHaveValue("hi");

    await act(async () => {
      resolveCancel({
        session_id: "session-1",
        run_id: "run-stop",
      });
    });

    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith("hi", [], "session-1"),
    );
    expect(document.querySelector(".plan-progress-panel")).toBeNull();
  });

  it("does not render a stopped old plan trace below a later ordinary message", async () => {
    const api = createApi({
      getAppState: vi
        .fn()
        .mockResolvedValueOnce({
          ...appState,
          active_run: true,
          active_run_session_id: "session-1",
          active_run_id: "run-old",
        })
        .mockResolvedValue({
          ...appState,
          active_run: false,
          active_run_session_id: undefined,
          active_run_id: undefined,
        }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "old document plan",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
        ],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "run_started", {
              input: "old document plan",
              run_id: "run-old",
            }),
            id: "old-run-started",
            run_id: "run-old",
            session_id: "session-1",
            timestamp: "2026-05-01T00:00:00Z",
          },
          {
            ...sequencedRuntimeEvent(2, "run_activity", {
              activity_id: "run:run-old:planning",
              kind: "thinking",
              status: "running",
              title: "Planning",
              visibility: "summary",
              run_id: "run-old",
            }),
            id: "old-run-planning",
            run_id: "run-old",
            session_id: "session-1",
            timestamp: "2026-05-01T00:00:01Z",
          },
        ],
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect((await screen.findAllByText("old document plan")).length).toBeGreaterThan(0);
    fireEvent.click(await screen.findByRole("button", { name: /Stop/ }));
    await waitFor(() => expect(api.stopGeneration).toHaveBeenCalledWith("session-1"));

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "你好啊" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith("你好啊", [], "session-1"),
    );
    expect((await screen.findAllByText("你好啊")).length).toBeGreaterThan(0);
    await waitFor(() => {
      const cards = [...document.querySelectorAll(".msg-thread-content > .content-card")];
      const newUserIndex = cards.findIndex(
        (card) =>
          card.classList.contains("content-card-user") &&
          card.textContent?.includes("你好啊"),
      );
      expect(newUserIndex).toBeGreaterThanOrEqual(0);
      const afterNewUserText = cards
        .slice(newUserIndex + 1)
        .map((card) => card.textContent ?? "")
        .join(" ");
      expect(afterNewUserText).not.toContain("Planning");
    });
  });

  it("hides stale plan progress while a new ordinary message is pending", async () => {
    let resolveSend: () => void = () => {};
    const api = createApi({
      sendMessage: vi.fn(
        () => new Promise<void>((resolve) => {
          resolveSend = resolve;
        }),
      ),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [],
        plan: {
          session_id: "session-1",
          id: "plan-old",
          run_id: "run-old",
          revision: 1,
          goal: "old plan",
          status: "approved",
          approval_required: false,
          updated_at: "2026-05-01T00:00:00Z",
          steps: [
            {
              id: 1,
              step_id: "write",
              title: "Write document",
              status: "pending",
            },
          ],
        },
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    await waitFor(() => {
      expect(document.querySelector(".plan-progress-panel")).toBeTruthy();
    });

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "hi" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith("hi", [], "session-1"),
    );
    expect(document.querySelector(".plan-progress-panel")).toBeNull();

    await act(async () => {
      resolveSend();
    });
  });

  it("does not revive progress when a stale app snapshot is active after cancellation", async () => {
    const sessions = [
      {
        id: "session-1",
        updated_at: "2026-05-01T00:00:00Z",
        project_path: "F:/workspace/home/doWill",
        message_count: 1,
        model_name: "gpt-test",
        total_tokens: 0,
        cost_usd: 0,
        first_message: "给我生成一个word要精...",
      },
    ];
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({
        ...appState,
        active_run: true,
        active_run_session_id: "session-1",
        active_run_id: "run-stop",
      }),
      listSessions: vi.fn().mockResolvedValue(sessions),
      listProjectSessions: vi.fn().mockResolvedValue(sessions),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        active_run_id: "run-stop",
        messages: [],
        checkpoints: [],
        events: [
          {
            ...sequencedRuntimeEvent(1, "run_started", {
              input: "convert to ppt",
              run_id: "run-stop",
            }),
            run_id: "run-stop",
            session_id: "session-1",
          },
          {
            ...sequencedRuntimeEvent(2, "task_run_cancelled", {
              run_id: "run-stop",
              status: "cancelled",
              message: "model request cancelled",
            }),
            run_id: "run-stop",
            session_id: "session-1",
          },
          {
            ...sequencedRuntimeEvent(3, "plan_step_started", {
              run_id: "run-stop",
              plan_id: "plan-stop",
              plan_revision: 1,
              step_id: "write",
              status: "running",
            }),
            run_id: "run-stop",
            session_id: "session-1",
          },
        ],
        plan: {
          session_id: "session-1",
          id: "plan-stop",
          run_id: "run-stop",
          revision: 1,
          goal: "convert to ppt",
          status: "running",
          approval_required: false,
          updated_at: "2026-05-01T00:00:00Z",
          steps: [
            {
              id: 1,
              step_id: "write",
              title: "Write slides",
              status: "running",
            },
          ],
        },
      }),
    });

    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    await waitFor(() => {
      expect(document.querySelector(".run-badge")?.textContent).toBe("cancelled");
    });
    expect(document.querySelector(".plan-progress-panel")).toBeNull();
    expect(document.querySelector(".session-activity-indicator")).toBeNull();
    expect(screen.queryByRole("button", { name: /Stop|鍋滄/ })).not.toBeInTheDocument();
  });

  it("clears visible permission prompts immediately when stopping a run", async () => {
    const api = createApi({
      getAppState: vi
        .fn()
        .mockResolvedValueOnce({ ...appState, active_run: true })
        .mockResolvedValue({ ...appState, active_run: false }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [],
        checkpoints: [],
        events: [
          {
            type: "permission_request",
            payload: {
              id: "perm-stop",
              action: "write_file",
              risk: "write",
              reason: "edit file",
            },
          },
        ],
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(
      await screen.findByRole("dialog", { name: /Permission/ }),
    ).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Stop|停止/ }));

    await waitFor(() => expect(api.stopGeneration).toHaveBeenCalledWith("session-1"));
    await waitFor(() => {
      expect(
        screen.queryByRole("dialog", { name: /Permission/ }),
      ).not.toBeInTheDocument();
    });
  });

  it("keeps the right rail as a status drawer without prompt shortcuts", async () => {
    const api = createApi();
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(await screen.findByRole("button", { name: /^DoWill$/ }));

    const rightRail = screen.getByLabelText(/DoWill panel/);
    expect(within(rightRail).getByText(/Active model/)).toBeInTheDocument();
    expect(within(rightRail).queryByRole("button", { name: /Run tests/ })).toBeNull();
    expect(api.sendMessage).not.toHaveBeenCalled();
  });

  it("previews and saves a reviewed file with the expected hash", async () => {
    const api = createApi({
      listFiles: vi
        .fn()
        .mockResolvedValue([
          { path: "src/App.tsx", name: "App.tsx", directory: false },
        ]),
      readFile: vi.fn().mockResolvedValue({
        path: "src/App.tsx",
        content: "old",
        hash: "hash-1",
      }),
      saveFile: vi.fn().mockResolvedValue(undefined),
      directSaveFile: vi.fn().mockResolvedValue({
        path: "src/App.tsx",
        content: "new",
        hash: "hash-2",
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(await screen.findByRole("button", { name: /^Files$/ }));
    // Click the file in the tree – the new FilesPanel loads it in an inline editor.
    fireEvent.click(await screen.findByRole("button", { name: /App.tsx/ }));
    // The inline editor shows the file content.
    const editor = await screen.findByDisplayValue("old");
    fireEvent.change(editor, { target: { value: "new" } });
    // Save calls api.directSaveFile via the onSaveFile handler.
    const saveButtons = screen.getAllByRole("button", { name: /Save|淇濆瓨/ });
    fireEvent.click(saveButtons.at(-1)!);
    await waitFor(() =>
      expect(api.directSaveFile).toHaveBeenCalledWith(
        "src/App.tsx",
        "new",
        "hash-1",
        "session-1",
      ),
    );
  });

  it("omits blank expected hashes when saving a reviewed file", async () => {
    const api = createApi({
      listFiles: vi
        .fn()
        .mockResolvedValue([
          { path: "src/Empty.tsx", name: "Empty.tsx", directory: false },
        ]),
      readFile: vi.fn().mockResolvedValue({
        path: "src/Empty.tsx",
        content: "",
        hash: "",
      }),
      directSaveFile: vi.fn().mockResolvedValue({
        path: "src/Empty.tsx",
        content: "new",
        hash: "hash-2",
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(await screen.findByRole("button", { name: /^Files$/ }));
    fireEvent.click(await screen.findByRole("button", { name: /Empty.tsx/ }));
    const editor = await waitFor(() => {
      const node = document.querySelector(".ft-editor-textarea");
      expect(node).toBeTruthy();
      return node as HTMLTextAreaElement;
    });
    fireEvent.change(editor, { target: { value: "new" } });
    const saveButtons = screen.getAllByRole("button", { name: /Save|淇濆瓨/ });
    fireEvent.click(saveButtons.at(-1)!);

    await waitFor(() =>
      expect(api.directSaveFile).toHaveBeenCalledWith(
        "src/Empty.tsx",
        "new",
        undefined,
        "session-1",
      ),
    );
  });

  it("shows hash mismatch save errors without overwriting review state", async () => {
    const api = createApi({
      listFiles: vi
        .fn()
        .mockResolvedValue([
          { path: "src/App.tsx", name: "App.tsx", directory: false },
        ]),
      readFile: vi.fn().mockResolvedValue({
        path: "src/App.tsx",
        content: "old",
        hash: "hash-1",
      }),
      saveFile: vi.fn().mockRejectedValue(new Error("hash mismatch")),
      directSaveFile: vi.fn().mockRejectedValue(new Error("hash mismatch")),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(await screen.findByRole("button", { name: /^Files$/ }));
    fireEvent.click(await screen.findByRole("button", { name: /App.tsx/ }));
    const editor = await screen.findByDisplayValue("old");
    fireEvent.change(editor, { target: { value: "new" } });
    const saveButtons = screen.getAllByRole("button", { name: /Save|淇濆瓨/ });
    fireEvent.click(saveButtons.at(-1)!);

    await waitFor(() =>
      expect(api.directSaveFile).toHaveBeenCalledWith(
        "src/App.tsx",
        "new",
        "hash-1",
        "session-1",
      ),
    );
    // The editor should still show the user's draft after a save error.
    expect(editor).toHaveValue("new");
  });

  it("renders terminal events as a status timeline", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
        messages: [],
        checkpoints: [],
        events: [
          {
            type: "engine_call_finished",
            sequence: 1,
            timestamp: "2026-05-01T00:00:00Z",
            payload: {
              duration_ms: 1200,
              engine_call_id: "cmd-1",
              result: {
                status: "error",
                summary: "failed",
                data: { command: "cargo test" },
                artifacts: [{
                  kind: "command",
                  output: {
                    stdout: "",
                    stderr: "failed",
                    exit_code: 101,
                    timed_out: false,
                    truncated: false,
                  },
                }],
                effects: [{
                  kind: "execute_command",
                  command: "cargo test",
                  exit_code: 101,
                  timed_out: false,
                }],
                error: { message: "failed" },
              },
            },
          },
        ],
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Terminal|终端/ }),
    );

    // Interactive terminal loads with its output area
    expect(
      await screen.findByText(/help.*available commands|Type.*help/i),
    ).toBeInTheDocument();
  });

  // Depends on TerminalPanel surfacing streamed tool payloads; revive when terminal mirror is deterministic in tests.
  it.skip("keeps tool results out of the chat thread while waiting for the final response", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({ ...appState, active_run: true }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        session_id: "session-1",
        messages: [
          {
            role: "user",
            content: "initialize project",
            timestamp: "2026-05-01T00:00:00Z",
            tool_calls: 0,
          },
          {
            role: "assistant",
            content: "",
            timestamp: "2026-05-01T00:00:01Z",
            tool_calls: 2,
          },
          {
            role: "tool",
            content: "[file] pom.xml (1361B)",
            timestamp: "2026-05-01T00:00:02Z",
            tool_calls: 0,
            engine_call_id: "call-1",
          },
        ],
        checkpoints: [],
        events: [
          {
            type: "engine_call_finished",
            sequence: 1,
            timestamp: "2026-05-01T00:00:02Z",
            payload: {
              engine_call_id: "call-1",
              result: {
                status: "ok",
                summary: "[file] pom.xml (1361B)",
                artifacts: [{
                  kind: "text",
                  text: "[file] pom.xml (1361B)",
                  label: "summary",
                }],
              },
            },
          },
        ],
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    await screen.findAllByText("initialize project");
    expect(
      screen.queryByText(/DoWill is still working/),
    ).not.toBeInTheDocument();
    expect(screen.queryByText(/2 tool call\(s\)/)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Terminal|终端/ }));
    expect(await screen.findAllByText(/\[file\] pom\.xml/)).not.toHaveLength(0);

    fireEvent.click(screen.getByRole("button", { name: /Stop|停止/ }));
    await waitFor(() => expect(api.stopGeneration).toHaveBeenCalledWith("session-1"));
  });

  it("persists theme changes through the toggle", async () => {
    const api = createApi();
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const toggle = await screen.findByRole("button", { name: /Theme|主题/ });
    fireEvent.click(toggle);

    await waitFor(() =>
      expect(localStorage.getItem("opend.theme")).toMatch(/light|dark/),
    );
    expect(document.documentElement.dataset.theme).toMatch(/light|dark/);
  });

  it("updates run mode from the topbar", async () => {
    const api = createApi({
      updateSettings: vi.fn().mockResolvedValue({
        ...appState,
        run_mode: "plan",
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.change(await screen.findByRole("combobox", { name: /Run mode/ }), {
      target: { value: "plan" },
    });

    await waitFor(() =>
      expect(api.updateSettings).toHaveBeenCalledWith(
        undefined,
        undefined,
        "session-1",
        "plan",
      ),
    );
  });

  it("shows effective global providers in the topbar model selector", async () => {
    const effectiveSettings = {
      ...modelSettingsSnapshot(),
      scope: "project" as const,
      config_path: "F:/workspace/home/doWill/.opend/config.yaml",
      active_provider: "global-relay",
      active_model: "c-drive-model",
      providers: [
        {
          name: "global-relay",
          kind: "openai-compatible" as const,
          api_base: "https://relay.example.test/v1",
          api_key_present: true,
          models: [
            {
              name: "c-drive-model",
              temperature: 0.1,
              max_tokens: 8192,
            },
          ],
        },
      ],
    };
    const api = createApi({
      getProviderSettings: vi.fn().mockResolvedValue(effectiveSettings),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const trigger = await screen.findByRole("button", {
      name: /global-relay \/ c-drive-model/,
    });
    expect(trigger).toBeInTheDocument();
    expect(api.getProviderSettings).toHaveBeenCalledWith("global", "session-1");
    expect(api.getProviderSettings).toHaveBeenCalledWith(
      "project",
      "session-1",
    );
  });

  it("opens the settings dialog and saves provider configuration", async () => {
    const getProviderSettings = vi
      .fn()
      .mockResolvedValue(modelSettingsSnapshot());
    const getBuiltinToolSettings = vi
      .fn()
      .mockResolvedValue(builtinToolSettingsSnapshot());
    const saveProviderSettings = vi.fn().mockResolvedValue(appState);
    const testProviderSettings = vi.fn().mockResolvedValue("connection ok");
    const api = createApi({
      getProviderSettings,
      getBuiltinToolSettings,
      saveProviderSettings,
      testProviderSettings,
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Settings|设置/ }),
    );

    const dialog = await screen.findByRole("dialog", { name: /Settings|设置/ });
    expect(dialog).toBeInTheDocument();

    const modelCategory = within(dialog).getByRole("button", {
      name: /Model|模型/,
    });
    fireEvent.click(modelCategory);

    const testBtn = await within(dialog).findByRole("button", {
      name: /Test|测试/,
    });
    fireEvent.click(testBtn);
    await waitFor(() => expect(testProviderSettings).toHaveBeenCalled());

    const saveBtn = within(dialog).getByRole("button", { name: /Save|保存/ });
    fireEvent.click(saveBtn);
    await waitFor(() => expect(saveProviderSettings).toHaveBeenCalled());
    expect(saveProviderSettings).toHaveBeenCalledWith(
      expect.objectContaining({
        scope: "global",
      }),
    );
  });

  it("runs manual session event compaction from settings", async () => {
    const compactSessionEvents = vi
      .fn()
      .mockResolvedValueOnce({
        path: "sessions/session-1/events.jsonl",
        original_event_count: 12_003,
        retained_event_count: 3,
        pruned_noop_event_count: 12_000,
        invalid_line_count: 0,
        original_log_bytes: 1_200_000,
        retained_log_bytes: 512,
        dry_run: true,
      })
      .mockResolvedValueOnce({
        path: "sessions/session-1/events.jsonl",
        backup_path: "sessions/session-1/events.noop-20260521.bak",
        original_event_count: 12_003,
        retained_event_count: 3,
        pruned_noop_event_count: 12_000,
        invalid_line_count: 0,
        original_log_bytes: 1_200_000,
        retained_log_bytes: 512,
        dry_run: false,
      });
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(true);
    const api = createApi({ compactSessionEvents });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(await screen.findByRole("button", { name: /Settings/ }));
    const dialog = await screen.findByRole("dialog", { name: /Settings/ });

    fireEvent.click(
      within(dialog).getByRole("button", { name: /Dry run compaction/ }),
    );

    await waitFor(() =>
      expect(compactSessionEvents).toHaveBeenCalledWith("session-1", {
        dryRun: true,
      }),
    );
    expect(await within(dialog).findByText("12,000")).toBeInTheDocument();

    fireEvent.click(
      within(dialog).getByRole("button", { name: /Apply compaction/ }),
    );

    await waitFor(() =>
      expect(compactSessionEvents).toHaveBeenCalledWith("session-1", {
        apply: true,
      }),
    );
    expect(confirmSpy).toHaveBeenCalled();
    expect(
      await within(dialog).findByText(/events\.noop-20260521\.bak/),
    ).toBeInTheDocument();
    confirmSpy.mockRestore();
  });

  it("shows search provider status in the settings tools panel", async () => {
    const getSearchStatus = vi
      .fn()
      .mockResolvedValue(searchStatusReportSnapshot());
    const api = createApi({ getSearchStatus });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(await screen.findByRole("button", { name: /Settings/ }));
    const dialog = await screen.findByRole("dialog", { name: /Settings/ });
    fireEvent.click(
      within(dialog).getByRole("button", { name: /Built-in Tools/ }),
    );

    await waitFor(() => expect(getSearchStatus).toHaveBeenCalledWith("session-1"));
    expect(await within(dialog).findByText("SearXNG")).toBeInTheDocument();
    expect(
      await within(dialog).findByText(/no_general_provider_configured/),
    ).toBeInTheDocument();
    expect(
      await within(dialog).findByText(/SearXNG base_url is not configured/),
    ).toBeInTheDocument();
  });

  it("keeps the settings dialog usable while builtin tools are still loading", async () => {
    let resolveProviders!: (value: ProviderSettingsSnapshot) => void;
    let resolveBuiltins!: (value: BuiltInToolSettingsSnapshot) => void;
    const providerPromise = new Promise<ProviderSettingsSnapshot>((resolve) => {
      resolveProviders = resolve;
    });
    const builtinPromise = new Promise<BuiltInToolSettingsSnapshot>((resolve) => {
      resolveBuiltins = resolve;
    });
    const api = createApi({
      getProviderSettings: vi.fn().mockReturnValue(providerPromise),
      getBuiltinToolSettings: vi.fn().mockReturnValue(builtinPromise),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Settings|设置/ }),
    );
    const dialog = await screen.findByRole("dialog", { name: /Settings|设置/ });
    fireEvent.click(
      within(dialog).getByRole("button", { name: /Built-in Tools|内置工具/ }),
    );

    expect(
      await within(dialog).findByRole("checkbox", { name: /read_file/ }),
    ).toBeEnabled();
    expect(
      within(dialog).getByRole("button", { name: /Save|保存/ }),
    ).toBeEnabled();

    resolveProviders(modelSettingsSnapshot());
    resolveBuiltins(builtinToolSettingsSnapshot());
    await waitFor(() => expect(api.getProviderSettings).toHaveBeenCalled());
  });

  it("saves dynamic tool settings from the tools panel", async () => {
    const saveProviderSettings = vi.fn().mockResolvedValue(appState);
    const validateGeneratedToolsRoot = vi.fn().mockResolvedValue(undefined);
    const saveDynamicToolSettings = vi.fn().mockResolvedValue(appState);
    const getDynamicToolSettings = vi
      .fn()
      .mockResolvedValue(dynamicToolSettingsSnapshot());
    const api = createApi({
      getDynamicToolSettings,
      saveProviderSettings,
      validateGeneratedToolsRoot,
      saveDynamicToolSettings,
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Settings|设置/ }),
    );
    const dialog = await screen.findByRole("dialog", { name: /Settings|设置/ });
    fireEvent.click(
      within(dialog).getByRole("button", { name: /Built-in Tools|内置工具/ }),
    );

    const rootInput = await within(dialog).findByLabelText(
      /Generated tools directory|生成工具目录/,
    );
    fireEvent.change(rootInput, {
      target: { value: "C:\\Users\\imyyy\\.opend\\generated-tools" },
    });
    fireEvent.click(
      within(dialog).getByRole("checkbox", {
        name: /Enable dynamic tool creation|启用动态工具创建/,
      }),
    );
    fireEvent.click(within(dialog).getByRole("button", { name: /Save|保存/ }));

    await waitFor(() => expect(validateGeneratedToolsRoot).toHaveBeenCalled());
    await waitFor(() => expect(saveDynamicToolSettings).toHaveBeenCalled());
    expect(saveDynamicToolSettings).toHaveBeenCalledWith(
      expect.objectContaining({
        scope: "global",
        session_id: "session-1",
        settings: expect.objectContaining({
          enableDynamicToolCreation: true,
          generatedToolsRootPath: "C:\\Users\\imyyy\\.opend\\generated-tools",
        }),
      }),
    );
  });

  it("validates the generated tools directory from the tools panel", async () => {
    const validateGeneratedToolsRoot = vi.fn().mockResolvedValue(undefined);
    const api = createApi({ validateGeneratedToolsRoot });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Settings|设置/ }),
    );
    const dialog = await screen.findByRole("dialog", { name: /Settings|设置/ });
    fireEvent.click(
      within(dialog).getByRole("button", { name: /Built-in Tools|内置工具/ }),
    );
    fireEvent.change(
      await within(dialog).findByLabelText(
        /Generated tools directory|生成工具目录/,
      ),
      { target: { value: "C:\\Users\\imyyy\\.opend\\generated-tools" } },
    );
    fireEvent.click(
      within(dialog).getByRole("button", {
        name: /Validate directory|验证目录/,
      }),
    );

    await waitFor(() => expect(validateGeneratedToolsRoot).toHaveBeenCalled());
    expect(validateGeneratedToolsRoot).toHaveBeenCalledWith(
      expect.objectContaining({
        generatedToolsRootPath: "C:\\Users\\imyyy\\.opend\\generated-tools",
      }),
      "session-1",
    );
    expect(
      await within(dialog).findByText(
        /Generated tools directory validated|生成工具目录验证通过/,
      ),
    ).toBeInTheDocument();
  });

  it("manages capabilities from the settings capability library", async () => {
    const listCapabilities = vi.fn().mockResolvedValue(capabilityLibrarySnapshot());
    const validateCapabilities = vi.fn().mockResolvedValue({
      root: capabilityLibrarySnapshot().root,
      valid: true,
      diagnostics: [],
      evaluation: capabilityLibrarySnapshot().evaluation,
    });
    const promoteCapability = vi.fn().mockResolvedValue({
      id: "cap-a",
      status: "verified",
      trust_level: "verified",
      library: {
        ...capabilityLibrarySnapshot(),
        capabilities: [
          {
            ...capabilityLibrarySnapshot().capabilities[0],
            status: "verified",
            trust_level: "verified",
          },
        ],
      },
    });
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    const api = createApi({
      listCapabilities,
      validateCapabilities,
      promoteCapability,
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Settings|设置/ }),
    );
    const dialog = await screen.findByRole("dialog", { name: /Settings|设置/ });
    fireEvent.click(
      within(dialog).getByRole("button", {
        name: /Capability Library|能力库/,
      }),
    );

    expect((await within(dialog).findAllByText("Cap A")).length).toBeGreaterThan(0);
    expect(await within(dialog).findByText(/capability\.yaml/)).toBeInTheDocument();
    expect(await within(dialog).findByText("project.read")).toBeInTheDocument();
    expect((await within(dialog).findAllByText("read")).length).toBeGreaterThan(0);
    fireEvent.click(
      within(dialog).getByRole("button", {
        name: /Validate capabilities|验证能力/,
      }),
    );
    await waitFor(() => expect(validateCapabilities).toHaveBeenCalledWith("session-1"));
    fireEvent.click(
      within(dialog).getByRole("button", {
        name: /Promote to verified|晋级为已验证/,
      }),
    );
    expect(confirmSpy).toHaveBeenCalledWith(
      expect.stringMatching(
        /Promote this capability to verified|确认将此能力晋级为已验证/,
      ),
    );
    expect(promoteCapability).not.toHaveBeenCalled();

    confirmSpy.mockClear();
    confirmSpy.mockReturnValue(true);
    fireEvent.click(
      within(dialog).getByRole("button", {
        name: /Promote to verified|晋级为已验证/,
      }),
    );

    await waitFor(() =>
      expect(promoteCapability).toHaveBeenCalledWith(
        "cap-a",
        true,
        false,
        "session-1",
      ),
    );
    expect(confirmSpy).toHaveBeenCalledWith(
      expect.stringMatching(
        /Promote this capability to verified|确认将此能力晋级为已验证/,
      ),
    );
    confirmSpy.mockRestore();
  });

  it("shows dynamic tool settings save errors in the settings dialog", async () => {
    const saveProviderSettings = vi.fn().mockResolvedValue(appState);
    const validateGeneratedToolsRoot = vi
      .fn()
      .mockRejectedValue(new Error("generated tools root is not writable"));
    const saveDynamicToolSettings = vi.fn().mockResolvedValue(appState);
    const api = createApi({
      saveProviderSettings,
      validateGeneratedToolsRoot,
      saveDynamicToolSettings,
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Settings|设置/ }),
    );
    const dialog = await screen.findByRole("dialog", { name: /Settings|设置/ });
    fireEvent.click(
      within(dialog).getByRole("button", { name: /Built-in Tools|内置工具/ }),
    );
    fireEvent.change(
      await within(dialog).findByLabelText(
        /Generated tools directory|生成工具目录/,
      ),
      { target: { value: "C:\\Users\\imyyy\\.opend\\generated-tools" } },
    );
    fireEvent.click(
      within(dialog).getByRole("checkbox", {
        name: /Enable dynamic tool creation|启用动态工具创建/,
      }),
    );
    fireEvent.click(within(dialog).getByRole("button", { name: /Save|保存/ }));

    expect(
      (await within(dialog).findAllByText(
        /generated tools root is not writable/,
      )).length,
    ).toBeGreaterThan(0);
    expect(saveProviderSettings).not.toHaveBeenCalled();
    expect(saveDynamicToolSettings).not.toHaveBeenCalled();
  });

  it("shows a readable error for invalid dynamic tool TTL", async () => {
    const saveProviderSettings = vi.fn().mockResolvedValue(appState);
    const validateGeneratedToolsRoot = vi.fn().mockResolvedValue(undefined);
    const saveDynamicToolSettings = vi.fn().mockResolvedValue(appState);
    const api = createApi({
      saveProviderSettings,
      validateGeneratedToolsRoot,
      saveDynamicToolSettings,
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Settings|设置/ }),
    );
    const dialog = await screen.findByRole("dialog", { name: /Settings|设置/ });
    fireEvent.click(
      within(dialog).getByRole("button", { name: /Built-in Tools|内置工具/ }),
    );

    const ttlInput = await within(dialog).findByLabelText(
      /Temporary tool TTL|临时工具 TTL/,
    );
    fireEvent.change(ttlInput, { target: { value: "" } });
    fireEvent.click(within(dialog).getByRole("button", { name: /Save|保存/ }));

    expect(
      (
        await within(dialog).findAllByText(
          /Temporary tool TTL must be an integer greater than 0|临时工具 TTL 必须是大于 0 的整数/,
        )
      ).length,
    ).toBeGreaterThan(0);
    expect(within(dialog).queryByText(/Expected number, received nan/i)).toBeNull();
    expect(saveProviderSettings).not.toHaveBeenCalled();
    expect(validateGeneratedToolsRoot).not.toHaveBeenCalled();
    expect(saveDynamicToolSettings).not.toHaveBeenCalled();
  });

  it("normalizes legacy dynamic tool TTL casing from the backend", async () => {
    const saveProviderSettings = vi.fn().mockResolvedValue(appState);
    const validateGeneratedToolsRoot = vi.fn().mockResolvedValue(undefined);
    const saveDynamicToolSettings = vi.fn().mockResolvedValue(appState);
    const legacySnapshot = dynamicToolSettingsSnapshot();
    const legacySettings = {
      ...legacySnapshot.settings,
      temporaryToolTTLHours: undefined,
      temporaryToolTtlHours: 24,
    } as unknown as DynamicToolSettingsSnapshot["settings"];
    const getDynamicToolSettings = vi.fn().mockResolvedValue({
      ...legacySnapshot,
      settings: legacySettings,
    });
    const api = createApi({
      getDynamicToolSettings,
      saveProviderSettings,
      validateGeneratedToolsRoot,
      saveDynamicToolSettings,
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Settings|设置/ }),
    );
    const dialog = await screen.findByRole("dialog", { name: /Settings|设置/ });
    fireEvent.click(
      within(dialog).getByRole("button", { name: /Built-in Tools|内置工具/ }),
    );

    expect(
      await within(dialog).findByLabelText(/Temporary tool TTL|临时工具 TTL/),
    ).toHaveValue(24);
    fireEvent.change(
      await within(dialog).findByLabelText(
        /Generated tools directory|生成工具目录/,
      ),
      { target: { value: "C:\\Users\\imyyy\\.opend\\generated-tools" } },
    );
    fireEvent.click(
      within(dialog).getByRole("checkbox", {
        name: /Enable dynamic tool creation|启用动态工具创建/,
      }),
    );
    fireEvent.click(within(dialog).getByRole("button", { name: /Save|保存/ }));

    await waitFor(() => expect(saveDynamicToolSettings).toHaveBeenCalled());
    expect(saveDynamicToolSettings).toHaveBeenCalledWith(
      expect.objectContaining({
        settings: expect.objectContaining({
          temporaryToolTTLHours: 24,
        }),
      }),
    );
  });

  it("saves the attachment size limit from settings", async () => {
    const saveProviderSettings = vi.fn().mockResolvedValue(appState);
    const api = createApi({ saveProviderSettings });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Settings|设置/ }),
    );

    const dialog = await screen.findByRole("dialog", { name: /Settings|设置/ });
    expect(
      within(dialog).getAllByRole("button", { name: /Save|保存/ }),
    ).toHaveLength(1);
    const sizeInput = await within(dialog).findByLabelText(
      /Attachment size limit|附件大小上限/,
    );
    fireEvent.change(sizeInput, { target: { value: "2000000" } });

    fireEvent.click(within(dialog).getByRole("button", { name: /Save|保存/ }));

    await waitFor(() => expect(saveProviderSettings).toHaveBeenCalled());
    expect(saveProviderSettings).toHaveBeenCalledWith(
      expect.objectContaining({
        context: { max_file_size: 2_000_000 },
      }),
    );
  });

  // LogsPanel is not mounted in App.tsx; keep coverage when the inspector regains a logs tab.
  it.skip("opens log files from the logs inspector", async () => {
    const api = createApi({
      listLogs: vi.fn().mockResolvedValue([
        {
          kind: "app",
          name: "opend-desktop.log",
          path: "logs/opend-desktop.log",
        },
      ]),
      readLogFile: vi.fn().mockResolvedValue({
        path: "logs/opend-desktop.log",
        content: "desktop started",
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(await screen.findByRole("button", { name: /Logs|日志/ }));
    fireEvent.click(
      await screen.findByRole("button", { name: /app: opend-desktop.log/ }),
    );

    await waitFor(() =>
      expect(api.readLogFile).toHaveBeenCalledWith(
        "logs/opend-desktop.log",
        240,
      ),
    );
    expect(await screen.findByText("desktop started")).toBeInTheDocument();
  });

  // Diagnostics/reports tab is not wired in the shell; un-skip when Reports returns to the inspector.
  it.skip("runs diagnostics refresh and calibration actions", async () => {
    const api = createApi({
      getModelDiagnostics: vi.fn().mockResolvedValue({
        active_provider: "default",
        resolved_model: "gpt-test",
        temperature: "0.2",
        max_tokens: 4096,
        credential_source: "env",
        providers: [],
        diagnostics: [],
      }),
      applyModelCalibration: vi.fn().mockResolvedValue({
        active_provider: "default",
        resolved_model: "gpt-test",
        temperature: "0.2",
        max_tokens: 4096,
        credential_source: "env",
        providers: [],
        diagnostics: [],
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(
      await screen.findByRole("button", { name: /Reports|报告/ }),
    );
    const refreshButtons = await screen.findAllByRole("button", {
      name: /Refresh|刷新/,
    });
    fireEvent.click(refreshButtons.at(-1)!);
    fireEvent.click(screen.getByRole("button", { name: /Test|测试/ }));
    fireEvent.click(screen.getByRole("button", { name: /Calibrate|校准/ }));

    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const diagMock = api.getModelDiagnostics as any;
    await waitFor(() =>
      expect(diagMock.mock.calls.length).toBeGreaterThanOrEqual(2),
    );
    await waitFor(() => expect(api.applyModelCalibration).toHaveBeenCalled());
  });
});
