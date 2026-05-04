import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  App,
  appState,
  createApi,
  modelSettingsSnapshot,
  resetAppTestEnvironment,
} from "./helpers/appTestHarness";
import type { RuntimeEvent } from "./helpers/appTestHarness";

describe("App bootstrap and project shell", () => {
  beforeEach(resetAppTestEnvironment);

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
});
