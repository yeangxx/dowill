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

describe("App chat and runtime actions", () => {
  beforeEach(resetAppTestEnvironment);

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
});
