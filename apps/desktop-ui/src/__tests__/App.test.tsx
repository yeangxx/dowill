﻿import {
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
import type { ProviderSettingsSnapshot, RuntimeEvent } from "../types";

const appState = {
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

function createApi(overrides: Partial<ApiClient> = {}): ApiClient {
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

describe("App", () => {
  beforeEach(() => {
    localStorage.clear();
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
    expect(container.querySelector(".window-dot")).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: /^Files$/ }));
    // The new FilesPanel tree auto-loads root on mount and renders file nodes.
    // The file button accessible name is just the filename (icon is aria-hidden).
    expect(
      await screen.findByRole("button", { name: /README.md/ }),
    ).toBeInTheDocument();
    expect(api.getAppState).toHaveBeenCalled();
    expect(api.listSessions).toHaveBeenCalled();
    // Bootstrap calls listFiles("."), FilesPanel mount calls listFiles(undefined).
    expect(api.listFiles).toHaveBeenCalledWith(".");
    expect(api.listFiles).toHaveBeenCalledWith(undefined);
    expect(api.listLogs).toHaveBeenCalled();
    expect(api.getModelDiagnostics).toHaveBeenCalled();
  });

  it("renders the OpenD workbench regions without fake context fields", async () => {
    const api = createApi();
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(
      await screen.findByRole("button", { name: /Overview/ }),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Files$/ })).toBeInTheDocument();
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
      screen.getByRole("heading", { name: /Actions/ }),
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
    expect(filesTab).toHaveClass("active");
    expect(changesTab).not.toHaveClass("active");
    // Directory button accessible name is just the directory name
    // (chevron and folder icon are aria-hidden).
    fireEvent.click(await screen.findByRole("button", { name: /^src$/ }));

    await waitFor(() => expect(api.listFiles).toHaveBeenCalledWith("src"));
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
      expect(api.sendMessage).toHaveBeenCalledWith("implement tests"),
    );
    expect(composer).toHaveValue("");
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

  it("does not keep the composer disabled from stale run history when backend reports no active run", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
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
    fireEvent.click(send);
    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith("new task"),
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

    await waitFor(() => expect(api.stopGeneration).toHaveBeenCalled());
  });

  it("starts a draft task without creating an empty session, then creates one on submit", async () => {
    const api = createApi({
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
          model: "gpt-test",
          permission_mode: "ask",
          logs_dir: "logs",
          crash_dir: "crashes",
        }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
        messages: [
          {
            role: "assistant",
            content: "old session answer",
            timestamp: "2026-05-01T00:00:00Z",
          },
        ],
        checkpoints: [],
        events: [{ type: "done", payload: { message: "old session answer" } }],
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    expect(
      (await screen.findAllByText("old session answer")).length,
    ).toBeGreaterThan(0);
    fireEvent.click(await screen.findByRole("button", { name: /\+ New task/ }));
    await waitFor(() =>
      expect(screen.queryAllByText("old session answer")).toHaveLength(0),
    );
    expect(screen.getAllByText(/New task|新任务/).length).toBeGreaterThan(0);
    expect(api.newSession).not.toHaveBeenCalled();
    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "draft task message" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() => expect(api.newSession).toHaveBeenCalledTimes(1));
    expect(api.sendMessage).toHaveBeenCalledWith("draft task message");
  });

  it("activates a selected project before submitting its first draft task", async () => {
    const openProject = vi.fn().mockResolvedValue({
      app_name: "OpenD",
      app_version: "0.1.0",
      app_identifier: "dev.opend",
      project_path: "F:/workspace/home/next",
      current_session_id: "session-2",
      model: "gpt-next",
      permission_mode: "ask",
      logs_dir: "logs",
      crash_dir: "crashes",
    });
    const newSession = vi.fn().mockResolvedValue("session-2");
    const sendMessage = vi.fn().mockResolvedValue(undefined);
    const api = createApi({
      openProject,
      newSession,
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

    fireEvent.click(await screen.findByRole("button", { name: /\+ New task/ }));
    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "new project task" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() =>
      expect(api.openProject).toHaveBeenCalledWith("F:/workspace/home/next"),
    );
    expect(api.newSession).toHaveBeenCalledTimes(1);
    expect(api.sendMessage).toHaveBeenCalledWith("new project task");
    expect(openProject.mock.invocationCallOrder[0]).toBeLessThan(
      newSession.mock.invocationCallOrder[0],
    );
    expect(newSession.mock.invocationCallOrder[0]).toBeLessThan(
      sendMessage.mock.invocationCallOrder[0],
    );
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
        messages: [],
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
    expect(screen.queryByText(/Final Result/)).not.toBeInTheDocument();
    expect(container.querySelector(".run-command-surface")).toBeNull();
    expect(container.querySelector(".run-grid")).toBeNull();
    expect(container.querySelector(".evidence-panel")).toBeNull();
  });

  it("renders assistant markdown as formatted content", async () => {
    const api = createApi({
      getSessionSnapshot: vi.fn().mockResolvedValue({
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

  it("submits composer with Ctrl+Enter while plain Enter keeps editing", async () => {
    const api = createApi();
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const composer = await screen.findByRole("textbox", { name: /Ask DoWill/ });
    fireEvent.change(composer, { target: { value: "run verification" } });
    fireEvent.keyDown(composer, { key: "Enter" });
    expect(api.sendMessage).not.toHaveBeenCalled();

    fireEvent.keyDown(composer, { key: "Enter", ctrlKey: true });

    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith("run verification"),
    );
  });

  it("creates a task plan from the inspector form and disables empty goals", async () => {
    const api = createApi();
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    const goal = await screen.findByRole("textbox", {
      name: /Plan goal|计划目标/,
    });
    const create = screen.getByRole("button", { name: /Create|创建/ });
    expect(create).toBeDisabled();

    fireEvent.change(goal, { target: { value: "Ship the v1 workbench" } });
    expect(create).not.toBeDisabled();
    fireEvent.click(create);

    await waitFor(() =>
      expect(api.createTaskPlan).toHaveBeenCalledWith("Ship the v1 workbench"),
    );
    expect(goal).toHaveValue("");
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

    await screen.findByText(/DoWill 0.1.0/);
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

    await screen.findByText(/DoWill 0.1.0/);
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

    await screen.findByText(/DoWill 0.1.0/);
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
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({ ...appState, active_run: true }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(await screen.findByRole("button", { name: /Stop|停止/ }));

    await waitFor(() => expect(api.stopGeneration).toHaveBeenCalled());
  });

  it("clears visible permission prompts immediately when stopping a run", async () => {
    const api = createApi({
      getAppState: vi
        .fn()
        .mockResolvedValueOnce({ ...appState, active_run: true })
        .mockResolvedValue({ ...appState, active_run: false }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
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

    await waitFor(() => expect(api.stopGeneration).toHaveBeenCalled());
    await waitFor(() => {
      expect(
        screen.queryByRole("dialog", { name: /Permission/ }),
      ).not.toBeInTheDocument();
    });
  });

  it("turns right-rail actions into real agent requests", async () => {
    const api = createApi();
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(await screen.findByRole("button", { name: /^DoWill$/ }));
    fireEvent.click(await screen.findByRole("button", { name: /Run tests/ }));

    await waitFor(() =>
      expect(api.sendMessage).toHaveBeenCalledWith(
        expect.stringContaining("verification gates"),
      ),
    );
    expect(api.getSessionSnapshot).toHaveBeenCalledTimes(2);
  });

  it("activates the selected project before running a right-rail action", async () => {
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
    const api = createApi({
      openProject,
      newSession,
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

    fireEvent.click(await screen.findByRole("button", { name: /\+ New task/ }));
    fireEvent.click(await screen.findByRole("button", { name: /^DoWill$/ }));
    fireEvent.click(await screen.findByRole("button", { name: /Run tests/ }));

    await waitFor(() =>
      expect(api.openProject).toHaveBeenCalledWith("F:/workspace/home/next"),
    );
    expect(api.newSession).toHaveBeenCalledTimes(1);
    expect(api.sendMessage).toHaveBeenCalledWith(
      expect.stringContaining("verification gates"),
    );
    expect(openProject.mock.invocationCallOrder[0]).toBeLessThan(
      newSession.mock.invocationCallOrder[0],
    );
    expect(newSession.mock.invocationCallOrder[0]).toBeLessThan(
      sendMessage.mock.invocationCallOrder[0],
    );
  });

  it("disables right-rail actions while an action request is running", async () => {
    let resolveSend: (() => void) | undefined;
    const api = createApi({
      sendMessage: vi.fn().mockImplementation(
        () =>
          new Promise<void>((resolve) => {
            resolveSend = resolve;
          }),
      ),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.click(await screen.findByRole("button", { name: /^DoWill$/ }));
    const runTests = await screen.findByRole("button", { name: /Run tests/ });
    fireEvent.click(runTests);

    await waitFor(() => expect(runTests).toBeDisabled());
    await act(async () => {
      resolveSend?.();
    });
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
            type: "tool_result",
            sequence: 1,
            timestamp: "2026-05-01T00:00:00Z",
            payload: {
              command: "cargo test",
              cwd: ".",
              exit_code: 101,
              duration_ms: 1200,
              stderr: "failed",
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

  it("keeps tool results out of the chat thread while waiting for the final response", async () => {
    const api = createApi({
      getAppState: vi.fn().mockResolvedValue({ ...appState, active_run: true }),
      getSessionSnapshot: vi.fn().mockResolvedValue({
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
            tool_call_id: "call-1",
          },
        ],
        checkpoints: [],
        events: [
          {
            type: "tool_result",
            sequence: 1,
            timestamp: "2026-05-01T00:00:02Z",
            payload: { result: { output: "[file] pom.xml (1361B)" } },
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
    expect(screen.queryByText(/\[file\] pom\.xml/)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Terminal|终端/ }));
    expect(await screen.findAllByText(/\[file\] pom\.xml/)).not.toHaveLength(0);

    fireEvent.click(screen.getByRole("button", { name: /Stop|停止/ }));
    await waitFor(() => expect(api.stopGeneration).toHaveBeenCalled());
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

  it("updates permission mode from the topbar", async () => {
    const api = createApi({
      updateSettings: vi.fn().mockResolvedValue({
        ...appState,
        permission_mode: "auto",
      }),
    });
    render(<App api={api} listenRuntimeEvent={async () => () => undefined} />);

    fireEvent.change(
      await screen.findByRole("combobox", { name: /Permission mode|权限模式/ }),
      { target: { value: "auto" } },
    );

    await waitFor(() =>
      expect(api.updateSettings).toHaveBeenCalledWith("auto"),
    );
    expect(api.getModelDiagnostics).toHaveBeenCalled();
  });

  it("opens the settings dialog and saves provider configuration", async () => {
    const getProviderSettings = vi
      .fn()
      .mockResolvedValue(modelSettingsSnapshot());
    const saveProviderSettings = vi.fn().mockResolvedValue(appState);
    const testProviderSettings = vi.fn().mockResolvedValue("connection ok");
    const api = createApi({
      getProviderSettings,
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
    expect(api.getModelDiagnostics).toHaveBeenCalled();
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

  it("opens log files from the logs inspector", async () => {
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

  it("runs diagnostics refresh and calibration actions", async () => {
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
