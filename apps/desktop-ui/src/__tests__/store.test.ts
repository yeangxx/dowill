import { describe, expect, it, vi, beforeEach } from "vitest";
import {
  applyRuntimeEvent,
  createInitialState,
  getInitialTheme,
  persistTheme,
  workbenchReducer,
} from "../store";
import type { RuntimeEvent } from "../types";

describe("workbench state", () => {
  beforeEach(() => {
    localStorage.clear();
    document.documentElement.dataset.theme = "";
  });

  it("appends runtime events and tracks permission resolution", () => {
    const request: RuntimeEvent = {
      type: "permission_request",
      payload: { id: "perm-1", action: "write", risk: "write" },
    };
    const resolved: RuntimeEvent = {
      type: "permission_resolved",
      payload: { request_id: "perm-1" },
    };
    const blocked = applyRuntimeEvent(createInitialState("light"), request);
    expect(blocked.pendingPermission).toEqual(request);
    expect(blocked.activeInspectorTab).toBe("plan");

    const cleared = applyRuntimeEvent(blocked, resolved);
    expect(cleared.pendingPermission).toBeUndefined();
    expect(cleared.timeline).toHaveLength(2);
  });

  it("drops stale permission prompts after a terminal event", () => {
    const request: RuntimeEvent = {
      type: "permission_request",
      payload: { id: "perm-1", action: "write", risk: "write" },
    };
    const blocked = workbenchReducer(createInitialState("light"), {
      type: "runtime_event",
      event: request,
    });
    const stopped = workbenchReducer(blocked, {
      type: "runtime_event",
      event: { type: "cancelled", payload: { message: "Stopped" } },
    });
    const state = workbenchReducer(createInitialState("light"), {
      type: "set_snapshot",
      snapshot: {
        messages: [],
        checkpoints: [],
        events: [
          request,
          { type: "cancelled", payload: { message: "Stopped" } },
        ],
      },
    });

    expect(stopped.pendingPermission).toBeUndefined();
    expect(state.pendingPermission).toBeUndefined();
  });

  it("stores visible runtime errors but keeps user cancellation out of the error banner", () => {
    const failed = workbenchReducer(createInitialState("light"), {
      type: "runtime_event",
      event: {
        type: "error",
        payload: { envelope: { code: "tool_failed", message: "Tool failed" } },
      },
    });
    expect(failed.error).toBe("tool_failed: Tool failed");

    const cancelled = workbenchReducer(failed, {
      type: "runtime_event",
      event: { type: "cancelled", payload: { message: "Stopped" } },
    });
    expect(cancelled.error).toBe("");
    expect(cancelled.errorDiagnostic).toBeUndefined();
    expect(cancelled.pendingPermission).toBeUndefined();

    const interrupted = workbenchReducer(cancelled, {
      type: "runtime_event",
      event: {
        type: "interrupted",
        payload: { envelope: { code: "model", message: "stream failed" } },
      },
    });
    expect(interrupted.error).toBe("model: stream failed");
  });

  it("does not restore stale permission prompts when authorization_level is full", () => {
    const request: RuntimeEvent = {
      type: "permission_request",
      payload: { id: "perm-1", action: "write", risk: "write" },
    };
    // Simulate bootstrap with full authorization and an unresolved permission in history.
    const state = workbenchReducer(createInitialState("light"), {
      type: "bootstrap",
      app: {
        app_name: "OpenD",
        app_version: "0.1.0",
        app_identifier: "com.opend",
        project_path: "/tmp/project",
        permission_mode: "ask",
        authorization_level: "full",
        model: "test",
        logs_dir: "/tmp/logs",
        crash_dir: "/tmp/crash",
      } as any,
      snapshot: {
        messages: [],
        checkpoints: [],
        events: [request],
      },
      sessions: [],
      files: [],
      logs: [],
    });
    expect(state.pendingPermission).toBeUndefined();
  });

  it("restores stale permission prompts when authorization_level is not full", () => {
    const request: RuntimeEvent = {
      type: "permission_request",
      payload: { id: "perm-1", action: "write", risk: "write" },
    };
    const state = workbenchReducer(createInitialState("light"), {
      type: "bootstrap",
      app: {
        app_name: "OpenD",
        app_version: "0.1.0",
        app_identifier: "com.opend",
        project_path: "/tmp/project",
        permission_mode: "ask",
        authorization_level: "auto",
        model: "test",
        logs_dir: "/tmp/logs",
        crash_dir: "/tmp/crash",
      } as any,
      snapshot: {
        messages: [],
        checkpoints: [],
        events: [request],
      },
      sessions: [],
      files: [],
      logs: [],
    });
    expect(state.pendingPermission).toEqual(request);
  });

  it("uses localStorage theme overrides and persists toggles", () => {
    localStorage.setItem("opend.theme", "dark");
    expect(getInitialTheme()).toBe("dark");

    persistTheme("light");
    expect(localStorage.getItem("opend.theme")).toBe("light");
    expect(document.documentElement.dataset.theme).toBe("light");
  });

  it("falls back to matchMedia when no theme override exists", () => {
    vi.stubGlobal("matchMedia", vi.fn().mockReturnValue({ matches: false }));
    expect(getInitialTheme()).toBe("light");

    vi.stubGlobal("matchMedia", vi.fn().mockReturnValue({ matches: true }));
    expect(getInitialTheme()).toBe("dark");
    vi.unstubAllGlobals();
  });
});
