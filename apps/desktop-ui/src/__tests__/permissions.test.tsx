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

describe("App permissions", () => {
  beforeEach(resetAppTestEnvironment);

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
});
