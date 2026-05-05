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

describe("App settings", () => {
  beforeEach(resetAppTestEnvironment);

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
});
