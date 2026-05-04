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

describe("App files panel", () => {
  beforeEach(resetAppTestEnvironment);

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
      directSaveFile: vi
        .fn()
        .mockResolvedValueOnce({
          path: "src/App.tsx",
          content: "new",
          hash: "hash-2",
        })
        .mockResolvedValueOnce({
          path: "src/App.tsx",
          content: "newer",
          hash: "hash-3",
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
    const savedEditor = await screen.findByDisplayValue("new");
    fireEvent.change(savedEditor, { target: { value: "newer" } });
    fireEvent.click(screen.getAllByRole("button", { name: /Save|淇濆瓨/ }).at(-1)!);
    await waitFor(() =>
      expect(api.directSaveFile).toHaveBeenLastCalledWith(
        "src/App.tsx",
        "newer",
        "hash-2",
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
    expect(await screen.findByText(/hash mismatch/)).toBeInTheDocument();
    // The editor should still show the user's draft after a save error.
    expect(await screen.findByDisplayValue("new")).toBeInTheDocument();
  });
});
