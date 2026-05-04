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

describe("App logs and diagnostics", () => {
  beforeEach(resetAppTestEnvironment);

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
